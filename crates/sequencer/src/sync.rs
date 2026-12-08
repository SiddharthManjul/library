//! The server side of sync (README: Sync engine): `sync.subscribe`, `sync.snapshot`, `sync.key`, and live
//! `sync.delta` pushes. Every read goes through the caller's own row-level security.
use crate::{Sequencer, StoredDelta, store::db};
use base64::{Engine, engine::general_purpose::STANDARD};
use library_core::{
    BoxFuture, Call, DeviceId, ErrorCode, LibraryError, ObjectStore, PermissionResolver, PushSink,
    RequestCtx, RpcHandler, ScopeId, SecretReader, SecretWriter, TenantId, UserId,
};
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};
use uuid::Uuid;

/// A replica further behind than this loads a snapshot instead of catching up delta by delta.
pub const CATCH_UP_LIMIT: i64 = 2_000;

fn invalid(m: &str) -> LibraryError {
    LibraryError::new(ErrorCode::InvalidParams, m)
}

pub fn delta_json(d: &StoredDelta) -> Value {
    json!({"scope_id": d.delta.scope_id.0, "seq": d.delta.seq, "ops": d.delta.ops, "state_root": hex::encode(d.state_root)})
}

/// A subscription records interest. Its effective permissions are resolved again before delivery.
struct Subscription {
    tenant: TenantId,
    user: UserId,
    scopes: HashSet<ScopeId>,
}

// A replaced connection can still be finishing a request when its successor subscribes.
type Subs = HashMap<(DeviceId, u64), Subscription>;

pub struct SyncHandler {
    app: PgPool,
    permissions: Arc<dyn PermissionResolver>,
    store: Arc<dyn ObjectStore>,
    reader: Arc<dyn SecretReader>,
    writer: Arc<dyn SecretWriter>,
    push: Arc<dyn PushSink>,
    subs: Mutex<Subs>,
}

impl SyncHandler {
    pub fn new(
        app: PgPool,
        permissions: Arc<dyn PermissionResolver>,
        store: Arc<dyn ObjectStore>,
        reader: Arc<dyn SecretReader>,
        writer: Arc<dyn SecretWriter>,
        push: Arc<dyn PushSink>,
    ) -> Self {
        Self {
            app,
            permissions,
            store,
            reader,
            writer,
            push,
            subs: Mutex::default(),
        }
    }

    fn scope_param(ctx: &RequestCtx, p: &Value) -> Result<ScopeId, LibraryError> {
        let s = ScopeId(
            p["scope_id"]
                .as_str()
                .and_then(|s| s.parse().ok())
                .ok_or_else(|| invalid("missing scope_id"))?,
        );
        if ctx.can_read(s) {
            Ok(s)
        } else {
            Err(LibraryError::new(
                ErrorCode::ScopeDenied,
                "That scope is not available.",
            ))
        }
    }

    /// Answers with what the replica is missing, or tells it to load a snapshot. A root that does not match
    /// the server's root at the same sequence means the replica diverged: it must repair from a snapshot.
    async fn subscribe(&self, ctx: &RequestCtx, p: &Value) -> Result<Value, LibraryError> {
        let scope = Self::scope_param(ctx, p)?;
        let applied = p["applied_seq"]
            .as_i64()
            .filter(|n| *n >= 0)
            .ok_or_else(|| invalid("applied_seq"))?;
        let root = p["state_root"].as_str().unwrap_or_default();
        if applied > 0 {
            let at = Sequencer::deltas_after(&self.app, ctx, scope, applied - 1, 1).await?;
            match at.first() {
                Some(d) if hex::encode(d.state_root) == root => {}
                _ => return Ok(json!({"status": "diverged"})),
            }
        } else if root != hex::encode(library_core::state::genesis_root(scope)) {
            return Ok(json!({"status": "diverged"}));
        }
        let head =
            Sequencer::deltas_after(&self.app, ctx, scope, applied, CATCH_UP_LIMIT + 1).await?;
        if head.len() as i64 > CATCH_UP_LIMIT {
            return Ok(json!({"status": "snapshot"}));
        }
        Ok(json!({"status": "ok", "deltas": head.iter().map(delta_json).collect::<Vec<_>>()}))
    }

    async fn snapshot(&self, ctx: &RequestCtx, p: &Value) -> Result<Value, LibraryError> {
        let scope = Self::scope_param(ctx, p)?;
        let Some(s) = Sequencer::latest_snapshot(&self.app, ctx, scope).await? else {
            return Ok(json!({"status": "none"}));
        };
        let mut v = json!({"status": "ok", "seq": s.seq, "state_root": hex::encode(s.state_root), "content_hash": hex::encode(s.content_hash), "size_bytes": s.size_bytes});
        match self.store.download_url(&s.key, 300) {
            Some(url) => v["url"] = json!(url),
            None => v["bytes"] = json!(STANDARD.encode(self.store.get(&s.key).await?)),
        }
        Ok(v)
    }

    /// The scope's current key, sealed to the calling device. Made on first use; the plaintext lives only in
    /// the vault and, once opened, in the device's memory.
    async fn key(&self, ctx: &RequestCtx, p: &Value) -> Result<Value, LibraryError> {
        let scope = Self::scope_param(ctx, p)?;
        let device = ctx.device_id.ok_or_else(|| invalid("no device"))?;
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let dev =
            sqlx::query("SELECT public_key FROM devices WHERE id = $1 AND revoked_at IS NULL")
                .bind(device.0)
                .fetch_optional(&mut *tx)
                .await
                .map_err(db)?
                .ok_or_else(|| {
                    LibraryError::new(
                        ErrorCode::PermissionDenied,
                        "This device cannot receive keys.",
                    )
                })?;
        let device_key: [u8; 32] = dev
            .get::<Vec<u8>, _>("public_key")
            .try_into()
            .map_err(|_| LibraryError::internal())?;
        let current = sqlx::query("SELECT key_version, secret_id FROM scope_keys WHERE scope_id = $1 AND valid_to IS NULL AND secret_id IS NOT NULL ORDER BY key_version DESC LIMIT 1")
            .bind(scope.0).fetch_optional(&mut *tx).await.map_err(db)?;
        let (version, secret) = match current {
            Some(r) => (
                r.get::<i32, _>("key_version"),
                r.get::<Uuid, _>("secret_id"),
            ),
            None => {
                tx.rollback().await.map_err(db)?;
                let (v, s) = self.new_version(ctx, scope).await?;
                tx = library_authz::begin(&self.app, ctx).await?;
                (v, s)
            }
        };
        tx.rollback().await.map_err(db)?;
        let key = self.reader.read(ctx, secret).await?;
        let binding = Uuid::new_v5(&scope.0, &version.to_be_bytes());
        let sealed = library_protocol::relay::seal(&device_key, binding, &key)
            .map_err(|_| LibraryError::internal())?;
        Ok(json!({"scope_id": scope.0, "key_version": version, "sealed": STANDARD.encode(sealed)}))
    }

    /// Starts a new key version and closes the old one. Replicas re-key when they next fetch.
    pub async fn new_version(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
    ) -> Result<(i32, Uuid), LibraryError> {
        let mut key = zeroize::Zeroizing::new([0u8; 32]);
        getrandom::fill(key.as_mut()).map_err(|_| LibraryError::internal())?;
        let secret = self.writer.write(ctx, key.as_ref()).await?;
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let v: i32 = sqlx::query_scalar(
            "SELECT coalesce(max(key_version), 0) + 1 FROM scope_keys WHERE scope_id = $1",
        )
        .bind(scope.0)
        .fetch_one(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query(
            "UPDATE scope_keys SET valid_to = now() WHERE scope_id = $1 AND valid_to IS NULL",
        )
        .bind(scope.0)
        .execute(&mut *tx)
        .await
        .map_err(db)?;
        sqlx::query("INSERT INTO scope_keys (tenant_id, scope_id, key_version, wrapped_key, secret_id) VALUES ($1, $2, $3, '\\x', $4)")
            .bind(ctx.tenant_id.0).bind(scope.0).bind(v).bind(secret).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok((v, secret))
    }

    /// Pushes a committed delta to every device subscribed to its scope, reading it under each device's
    /// own context, so a device whose member lost the scope gets nothing.
    pub async fn fan_out(&self, notice: crate::Notice) -> usize {
        let targets: Vec<_> = {
            let g = self
                .subs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.iter()
                .filter(|(_, s)| {
                    s.tenant == notice.tenant_id && s.scopes.contains(&notice.scope_id)
                })
                .map(|(connection, s)| (*connection, s.user))
                .collect()
        };
        let mut sent = 0;
        for ((device, generation), user) in targets {
            let Ok(ctx) = self
                .permissions
                .resolve(user, notice.tenant_id, device)
                .await
            else {
                continue;
            };
            if !ctx.can_read(notice.scope_id) {
                continue;
            }
            let Ok(d) =
                Sequencer::deltas_after(&self.app, &ctx, notice.scope_id, notice.seq - 1, 1).await
            else {
                continue;
            };
            if let Some(d) = d.first().filter(|d| d.delta.seq == notice.seq) {
                let payload = delta_json(d);
                let subs = self
                    .subs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if subs
                    .get(&(device, generation))
                    .is_some_and(|s| s.scopes.contains(&notice.scope_id))
                    && self.push.push_to(device, generation, "sync.delta", payload)
                {
                    sent += 1;
                }
            }
        }
        sent
    }

    /// A member lost a scope: their devices stop receiving its deltas at once and are told to delete it.
    /// Called by whatever changes membership; new calls are refused anyway because their contexts no longer
    /// hold the scope.
    pub fn revoke_scope(&self, user: UserId, scope: ScopeId) -> usize {
        let mut told = 0;
        let mut g = self
            .subs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (&(device, generation), sub) in g.iter_mut() {
            if sub.user == user
                && sub.scopes.remove(&scope)
                && self.push.push_to(
                    device,
                    generation,
                    "scope.revoked",
                    json!({"scope_id": scope.0}),
                )
            {
                told += 1;
            }
        }
        told
    }
}

impl RpcHandler for SyncHandler {
    fn subscribed(&self, ctx: &RequestCtx, generation: u64, scope: ScopeId) {
        let (Some(device), Some(user)) = (ctx.device_id, ctx.user_id()) else {
            return;
        };
        if ctx.can_read(scope) {
            let mut subs = self
                .subs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let sub = subs
                .entry((device, generation))
                .or_insert_with(|| Subscription {
                    tenant: ctx.tenant_id,
                    user,
                    scopes: HashSet::new(),
                });
            if sub.user == user && sub.tenant == ctx.tenant_id {
                sub.scopes.insert(scope);
            }
        }
    }

    fn reconciled(&self, ctx: &RequestCtx, generation: u64) {
        if let Some(device) = ctx.device_id
            && let Some(sub) = self
                .subs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_mut(&(device, generation))
        {
            sub.scopes.retain(|scope| ctx.can_read(*scope));
        }
    }

    fn unsubscribed(&self, ctx: &RequestCtx, generation: u64, scope: ScopeId) {
        if let Some(device) = ctx.device_id
            && let Some(sub) = self
                .subs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get_mut(&(device, generation))
        {
            sub.scopes.remove(&scope);
        }
    }

    fn disconnected(&self, device: DeviceId, generation: u64) {
        self.subs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&(device, generation));
    }

    fn call<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        call: Call,
    ) -> BoxFuture<'a, Result<Value, LibraryError>> {
        Box::pin(async move {
            match call.method.as_str() {
                "sync.subscribe" => self.subscribe(ctx, &call.params).await,
                "sync.snapshot" => self.snapshot(ctx, &call.params).await,
                "sync.key" => self.key(ctx, &call.params).await,
                _ => Err(LibraryError::new(ErrorCode::NotFound, "Unknown method.")),
            }
        })
    }
}
