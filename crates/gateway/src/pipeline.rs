use std::{collections::HashSet, sync::Arc};

use library_authz::{PgPermissions, SessionService, TokenVerifier};
use library_core::{
    AuditRecord, AuditSink, Call, ErrorCode, LibraryError, PermissionResolver, RequestCtx,
    RpcHandler, ScopeId,
};
use library_protocol::{
    Access, Link, MethodDecl, RpcRequest, RpcResponse, TokenPairWire, WhoAmI, authorize, find,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{
    Clock, Hub, Limits, RateLimiter,
    idempotency::{self, Claim},
};

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    /// Larger messages are refused before they are parsed.
    pub max_message_bytes: usize,
    /// How long a connection may reuse its context before roles, scopes and the device are checked again.
    pub ctx_ttl_ms: i64,
    /// A write that has been "in progress" longer than this is assumed dead and may be retried.
    pub pending_timeout_s: i64,
    pub limits: Limits,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            max_message_bytes: 1024 * 1024,
            ctx_ttl_ms: 30_000,
            pending_timeout_s: 60,
            limits: Limits::default(),
        }
    }
}

/// State of one authenticated connection.
pub struct Session {
    pub ctx: RequestCtx,
    access_exp: i64,
    ctx_built_at: OffsetDateTime,
    pub(crate) generation: Option<u64>,
    /// Confirmed removals written by this socket, independently of its bounded push queue.
    pub(crate) revoked_scopes: Vec<ScopeId>,
    subscriptions: HashSet<ScopeId>,
}

pub struct Gateway {
    pub(crate) cfg: GatewayConfig,
    permissions: PgPermissions,
    app: PgPool,
    sessions: Arc<SessionService>,
    verifier: TokenVerifier,
    handler: Arc<dyn RpcHandler>,
    audit: Arc<dyn AuditSink>,
    limiter: RateLimiter,
    pub(crate) hub: Hub,
    clock: Arc<dyn Clock>,
}

fn unauthenticated() -> LibraryError {
    LibraryError::new(ErrorCode::Unauthenticated, "Sign in again to continue.")
}

fn payload_hash(params: &Value) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(params).unwrap_or_default()).into()
}

/// How a request failed: a typed library error, or "no such method" (a JSON-RPC level error).
enum Fail {
    NoMethod,
    Error(LibraryError),
}

impl From<LibraryError> for Fail {
    fn from(e: LibraryError) -> Self {
        Fail::Error(e)
    }
}

impl Gateway {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cfg: GatewayConfig,
        auth: PgPool,
        app: PgPool,
        sessions: Arc<SessionService>,
        handler: Arc<dyn RpcHandler>,
        audit: Arc<dyn AuditSink>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let verifier = sessions.verifier();
        Self {
            limiter: RateLimiter::new(cfg.limits),
            cfg,
            permissions: PgPermissions::new(auth),
            app,
            sessions,
            verifier,
            handler,
            audit,
            hub: Hub::new(),
            clock,
        }
    }

    pub fn hub(&self) -> &Hub {
        &self.hub
    }

    /// Check 1, at connect: the access token is genuine and unexpired, and the device, member and tenant
    /// are still allowed. Everything the connection may do afterwards comes from the context built here.
    pub async fn open(&self, bearer: &str) -> Result<Session, LibraryError> {
        let now = self.clock.now();
        let claims = self.verifier.verify(bearer, now)?;
        let ctx = self
            .permissions
            .resolve(claims.sub, claims.tid, claims.did)
            .await?;
        Ok(Session {
            ctx,
            access_exp: claims.exp,
            ctx_built_at: now,
            generation: None,
            revoked_scopes: Vec::new(),
            subscriptions: HashSet::new(),
        })
    }

    /// Refresh without a connection: a node whose access token expired while it was offline cannot open
    /// the socket, so it exchanges its refresh token over HTTPS. The token is the whole credential; the
    /// network address only rate limits, so one client hammering the endpoint cannot starve the others.
    pub async fn refresh_http(
        &self,
        refresh: &str,
        client: &str,
    ) -> Result<TokenPairWire, LibraryError> {
        self.limiter.check_key(
            &*self.clock,
            &format!("refresh:{client}"),
            crate::Limit {
                burst: 10.0,
                per_second: 0.5,
            },
        )?;
        let now = self.clock.now();
        let pair = self.sessions.refresh(refresh, now).await?;
        Ok(TokenPairWire {
            access: pair.access,
            refresh: pair.refresh,
            access_expires_at: pair.access_expires_at.unix_timestamp(),
        })
    }

    /// One message in, one response out. Never panics on bad input.
    pub async fn handle(&self, s: &mut Session, raw: &str) -> RpcResponse {
        if raw.len() > self.cfg.max_message_bytes {
            return RpcResponse::err(
                0,
                LibraryError::new(ErrorCode::PayloadTooLarge, "That message is too large."),
            );
        }
        let req: RpcRequest = match serde_json::from_str(raw) {
            Ok(r) => r,
            Err(_) => return RpcResponse::parse_error(),
        };
        let id = req.id;
        let started = std::time::Instant::now();
        let method = req.method.clone();
        let result = self.process(s, req).await;
        // Method, ids and outcome only. Params and results never reach the log.
        let outcome = match &result {
            Ok(_) => "ok".to_string(),
            Err(Fail::NoMethod) => "no_method".to_string(),
            Err(Fail::Error(e)) => format!("{:?}", e.code),
        };
        tracing::info!(target: "gateway", %method, tenant = %s.ctx.tenant_id, trace = %s.ctx.trace_id, outcome, ms = started.elapsed().as_millis() as u64, "rpc");
        match result {
            Ok(v) => RpcResponse::ok(id, v),
            Err(Fail::NoMethod) => RpcResponse::method_not_found(id),
            Err(Fail::Error(e)) => RpcResponse::err(id, e),
        }
    }

    async fn process(&self, s: &mut Session, req: RpcRequest) -> Result<Value, Fail> {
        if req.jsonrpc != "2.0" {
            return Err(LibraryError::new(
                ErrorCode::InvalidParams,
                "Only JSON-RPC 2.0 is supported.",
            )
            .into());
        }
        let decl = find(&req.method)
            .filter(|m| m.link == Link::NodeToGateway)
            .ok_or(Fail::NoMethod)?;
        let now = self.clock.now();
        let is_refresh = decl.name == "session.refresh";

        let sync_read = matches!(decl.name, "sync.subscribe" | "sync.snapshot" | "sync.key");
        self.check_live(s, is_refresh)?;
        let user = s.ctx.user_id().ok_or_else(unauthenticated)?;

        // Check 2: rate limit. A refused call costs nothing.
        self.limiter
            .check(&*self.clock, s.ctx.tenant_id, user, decl.name)?;

        if sync_read
            || decl.name == "session.whoami"
            || (now - s.ctx_built_at).whole_milliseconds() > i128::from(self.cfg.ctx_ttl_ms)
        {
            self.rebuild(s, now).await?;
            self.check_live(s, is_refresh)?;
        }

        // Check 3: role, scope and plan, as the method declares them.
        let scope = match req.params.get("scope_id") {
            Some(Value::String(v)) => Some(Uuid::parse_str(v).map(ScopeId).map_err(|_| {
                LibraryError::new(ErrorCode::InvalidParams, "scope_id is not valid.")
            })?),
            Some(_) => {
                return Err(
                    LibraryError::new(ErrorCode::InvalidParams, "scope_id is not valid.").into(),
                );
            }
            None => None,
        };
        authorize(decl, &s.ctx, scope)?;

        match decl.name {
            "session.whoami" => {
                return Ok(serde_json::to_value(WhoAmI {
                    tenant_id: s.ctx.tenant_id,
                    user_id: user,
                    roles: s.ctx.roles.clone(),
                    scopes: s.ctx.scopes.clone(),
                    plan: s.ctx.plan,
                })
                .map_err(|_| LibraryError::internal())?);
            }
            "session.refresh" => {
                return self.refresh(s, &req.params, now).await.map_err(Fail::from);
            }
            _ => {}
        }
        if matches!(decl.access, Access::Server) {
            return Err(LibraryError::new(
                ErrorCode::PermissionDenied,
                "This method is not available to devices.",
            )
            .into());
        }

        // Check 4: idempotency for writes.
        let key = if decl.write {
            let key = req.idempotency_key.as_deref().filter(|k| idempotency::valid_key(k)).ok_or_else(|| LibraryError::new(ErrorCode::InvalidParams, "This call changes something, so it needs an idempotency key of 8 to 128 letters, digits, dashes, dots, colons or underscores."))?;
            match idempotency::claim(
                &self.app,
                &s.ctx,
                key,
                decl.name,
                &req.params,
                self.cfg.pending_timeout_s,
            )
            .await?
            {
                Claim::Replay(stored) => return replay(&stored),
                Claim::Fresh => Some(key.to_string()),
            }
        } else {
            None
        };

        // Every write is on the record before it runs, so no change can happen unaudited.
        if decl.write {
            let record = AuditRecord {
                actor: format!("user:{user}"),
                action: decl.name.to_string(),
                target: scope.map(|s| format!("scope:{s}")),
                tool_hash: None,
                payload_hash: payload_hash(&req.params),
            };
            if let Err(e) = self.audit.record(&s.ctx, record).await {
                if let Some(k) = &key {
                    let _ = idempotency::release(&self.app, &s.ctx, k).await;
                }
                return Err(e.into());
            }
        }

        // Check 5: the handler.
        let call = Call {
            method: decl.name.to_string(),
            params: req.params,
            write: decl.write,
        };
        if sync_read {
            let scope = scope.ok_or_else(|| {
                LibraryError::new(ErrorCode::InvalidParams, "A scope is required.")
            })?;
            return Ok(self.sync_read(s, decl, scope, call).await?);
        }
        let outcome = self.handler.call(&s.ctx, call).await;
        if let Some(k) = key {
            match &outcome {
                Ok(v) => {
                    idempotency::finish(&self.app, &s.ctx, &k, &serde_json::json!({ "ok": v }))
                        .await?
                }
                // A failure worth retrying must not be frozen as the answer.
                Err(e) if e.retryable => idempotency::release(&self.app, &s.ctx, &k).await?,
                Err(e) => {
                    idempotency::finish(&self.app, &s.ctx, &k, &serde_json::json!({ "error": e }))
                        .await?
                }
            }
        }
        outcome.map_err(Fail::from)
    }

    async fn sync_read(
        &self,
        s: &mut Session,
        decl: &MethodDecl,
        scope: ScopeId,
        call: Call,
    ) -> Result<Value, LibraryError> {
        // Route notices before the catch-up read so a concurrent commit cannot fall between
        // reading the head and registering the subscriber. This socket drains its queue only
        // after this call finishes and only for a successfully authorized subscription.
        let provisional = s
            .generation
            .filter(|_| decl.name == "sync.subscribe" && !s.subscriptions.contains(&scope));
        if let Some(generation) = provisional {
            self.handler.subscribed(&s.ctx, generation, scope);
        }
        let result = async {
            let result = self.handler.call(&s.ctx, call).await?;
            // Vault and object-store calls may finish after the grant changes.
            self.rebuild(s, self.clock.now()).await?;
            self.check_live(s, false)?;
            authorize(decl, &s.ctx, Some(scope))?;
            Ok(result)
        }
        .await;
        if let Some(generation) = provisional {
            if result.is_ok() {
                s.subscriptions.insert(scope);
            } else {
                self.handler.unsubscribed(&s.ctx, generation, scope);
            }
        }
        result
    }

    fn check_live(&self, s: &Session, refreshing: bool) -> Result<(), LibraryError> {
        if !refreshing && self.clock.now().unix_timestamp() >= s.access_exp {
            return Err(LibraryError::new(
                ErrorCode::TokenExpired,
                "Your session expired. Refreshing it now.",
            ));
        }
        if let Some(generation) = s.generation
            && !s
                .ctx
                .device_id
                .is_some_and(|d| self.hub.is_current(d, generation))
        {
            return Err(unauthenticated());
        }
        Ok(())
    }

    pub(crate) async fn may_deliver_delta(&self, s: &mut Session, payload: &Value) -> bool {
        let Some(scope) = payload["scope_id"]
            .as_str()
            .and_then(|id| id.parse().ok())
            .map(ScopeId)
        else {
            return false;
        };
        s.subscriptions.contains(&scope)
            && self.check_live(s, false).is_ok()
            && self.rebuild(s, self.clock.now()).await.is_ok()
            && self.check_live(s, false).is_ok()
            && s.ctx.can_read(scope)
    }

    pub(crate) fn disconnected(&self, device: library_core::DeviceId, generation: u64) {
        self.handler.disconnected(device, generation);
        self.hub.unregister(device, generation);
    }

    async fn rebuild(&self, s: &mut Session, now: OffsetDateTime) -> Result<(), LibraryError> {
        let (Some(user), Some(device)) = (s.ctx.user_id(), s.ctx.device_id) else {
            return Err(unauthenticated());
        };
        match self
            .permissions
            .resolve(user, s.ctx.tenant_id, device)
            .await
        {
            Ok(mut fresh) => {
                fresh.trace_id = s.ctx.trace_id;
                if let Some(generation) = s.generation {
                    if !self.hub.is_current(device, generation) {
                        return Err(unauthenticated());
                    }
                    self.handler.reconciled(&fresh, generation);
                    s.subscriptions
                        .retain(|id| fresh.scopes.binary_search(id).is_ok());
                    s.revoked_scopes.extend(
                        s.ctx
                            .scopes
                            .iter()
                            .copied()
                            .filter(|id| fresh.scopes.binary_search(id).is_err()),
                    );
                }
                s.ctx = fresh;
                s.ctx_built_at = now;
                Ok(())
            }
            Err(e) => {
                if e.code == ErrorCode::Unauthenticated {
                    if let Some(generation) = s.generation {
                        self.handler.disconnected(device, generation);
                    }
                    self.hub.disconnect_generation(device, s.generation);
                }
                Err(e)
            }
        }
    }

    /// `session.refresh`: only this connection's own refresh token works, and the new context is rebuilt
    /// from the database so a refresh also picks up changed roles and scopes. Tokens are never stored
    /// as an idempotency response.
    async fn refresh(
        &self,
        s: &mut Session,
        params: &Value,
        now: OffsetDateTime,
    ) -> Result<Value, LibraryError> {
        let token = params
            .get("refresh")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                LibraryError::new(ErrorCode::InvalidParams, "A refresh token is required.")
            })?;
        let (Some(user), Some(device)) = (s.ctx.user_id(), s.ctx.device_id) else {
            return Err(unauthenticated());
        };
        let pair = self
            .sessions
            .refresh_for(token, Some((user, s.ctx.tenant_id, device)), now)
            .await?;
        let claims = self.verifier.verify(&pair.access, now)?;
        s.access_exp = claims.exp;
        self.rebuild(s, now).await?;
        serde_json::to_value(TokenPairWire {
            access: pair.access,
            refresh: pair.refresh,
            access_expires_at: pair.access_expires_at.unix_timestamp(),
        })
        .map_err(|_| LibraryError::internal())
    }
}

fn replay(stored: &Value) -> Result<Value, Fail> {
    if let Some(v) = stored.get("ok") {
        return Ok(v.clone());
    }
    match stored
        .get("error")
        .and_then(|e| serde_json::from_value::<LibraryError>(e.clone()).ok())
    {
        Some(e) => Err(Fail::Error(e)),
        None => Err(Fail::Error(LibraryError::internal())),
    }
}
