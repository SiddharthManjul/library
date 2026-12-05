//! Subscriptions and polls that ingest has to keep alive, persisted so a restart loses nothing.
use library_core::{LibraryError, RequestCtx};
use serde_json::Value;
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

/// "Never due": a webhook subscription granted no expiry, or a stream that is held open instead.
pub const NEVER: i64 = i64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// The server POSTs events to us; we renew before the grant runs out.
    Webhook,
    /// We call `events/poll` on the server's schedule.
    Poll,
    /// We hold an `events/stream` request open.
    Push,
    /// The server has no events; we list something and diff it against the last list.
    Diff,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Webhook => "webhook",
            Mode::Poll => "poll",
            Mode::Push => "push",
            Mode::Diff => "diff",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "webhook" => Mode::Webhook,
            "poll" => Mode::Poll,
            "push" => Mode::Push,
            "diff" => Mode::Diff,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sub {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub scope_id: Uuid,
    pub connection_id: Uuid,
    pub mode: Mode,
    pub name: String,
    pub arguments: Value,
    pub callback_key: Option<String>,
    pub config: Value,
    pub cursor: Option<String>,
    pub state: Value,
    pub next_run_at: i64,
    pub failures: i32,
}

pub struct NewSub {
    pub connection_id: Uuid,
    pub mode: Mode,
    pub name: String,
    pub arguments: Value,
    pub callback_key: Option<String>,
    pub config: Value,
    pub next_run_at: i64,
}

/// A webhook endpoint created together with its subscription.
pub struct NewEndpoint {
    pub route_key: String,
    pub secret_id: Uuid,
}

/// Keys sorted, no whitespace: equal values give equal text, for keys and fingerprints.
pub fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), canonical(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canonical).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}

fn db(_: sqlx::Error) -> LibraryError {
    LibraryError::internal()
}

fn sub(r: &PgRow) -> Option<Sub> {
    Some(Sub {
        id: r.get("id"),
        tenant_id: r.get("tenant_id"),
        scope_id: r.get("scope_id"),
        connection_id: r.get("connection_id"),
        mode: Mode::parse(r.get::<&str, _>("mode"))?,
        name: r.get("name"),
        arguments: r.get("arguments"),
        callback_key: r.get("callback_key"),
        config: r.get("config"),
        cursor: r.get("cursor"),
        state: r.get("state"),
        next_run_at: r.get("next_run_at"),
        failures: r.get("failures"),
    })
}

const COLS: &str = "id, tenant_id, scope_id, connection_id, mode, name, arguments, callback_key, config, cursor, state, next_run_at, failures";

pub struct Subs {
    /// Runtime role: every read and write of a subscription happens under the owner's context.
    app: PgPool,
    /// `app_ingest`: only to learn which subscriptions are due, before any tenant is known.
    scan: PgPool,
}

impl Subs {
    pub fn new(app: PgPool, scan: PgPool) -> Self {
        Self { app, scan }
    }

    /// Creates the subscription, and for webhooks its endpoint, in one transaction.
    pub async fn create(
        &self,
        ctx: &RequestCtx,
        scope: Uuid,
        new: NewSub,
        endpoint: Option<NewEndpoint>,
    ) -> Result<Uuid, LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        if let Some(e) = &endpoint {
            sqlx::query("INSERT INTO webhook_endpoints (tenant_id, scope_id, connection_id, source, route_key, secret_id) VALUES ($1, $2, $3, 'sep3415', $4, $5)")
                .bind(ctx.tenant_id.0)
                .bind(scope)
                .bind(new.connection_id)
                .bind(&e.route_key)
                .bind(e.secret_id)
                .execute(&mut *tx)
                .await
                .map_err(db)?;
        }
        let id: Uuid = sqlx::query_scalar("INSERT INTO event_subscriptions (tenant_id, scope_id, connection_id, mode, name, arguments, arguments_key, callback_key, config, next_run_at) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) RETURNING id")
            .bind(ctx.tenant_id.0)
            .bind(scope)
            .bind(new.connection_id)
            .bind(new.mode.as_str())
            .bind(&new.name)
            .bind(sqlx::types::Json(&new.arguments))
            .bind(canonical(&new.arguments))
            .bind(&new.callback_key)
            .bind(sqlx::types::Json(&new.config))
            .bind(new.next_run_at)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(d) if d.is_unique_violation() => LibraryError::new(
                    library_core::ErrorCode::Conflict,
                    "Already subscribed to that.",
                ),
                _ => db(e),
            })?;
        tx.commit().await.map_err(db)?;
        Ok(id)
    }

    pub async fn get(&self, ctx: &RequestCtx, id: Uuid) -> Result<Option<Sub>, LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let r = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM event_subscriptions WHERE id = $1 AND status = 'active'"
        )))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        tx.rollback().await.map_err(db)?;
        Ok(r.as_ref().and_then(sub))
    }

    /// Subscriptions due at `now`, oldest first. Across tenants; the caller then acts under each one's own context.
    pub async fn due(&self, now: i64, limit: i64) -> Result<Vec<(Uuid, Uuid, Uuid)>, LibraryError> {
        let rows = sqlx::query("SELECT id, tenant_id, scope_id FROM event_subscriptions WHERE status = 'active' AND next_run_at <= $1 ORDER BY next_run_at LIMIT $2")
            .bind(now)
            .bind(limit)
            .fetch_all(&self.scan)
            .await
            .map_err(db)?;
        Ok(rows
            .iter()
            .map(|r| (r.get("id"), r.get("tenant_id"), r.get("scope_id")))
            .collect())
    }

    /// Takes the subscription for one run by pushing its next run `lease_secs` away. Only one caller wins,
    /// so two server replicas never run the same subscription at once.
    pub async fn claim(
        &self,
        ctx: &RequestCtx,
        id: Uuid,
        now: i64,
        lease_secs: i64,
    ) -> Result<Option<Sub>, LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let r = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE event_subscriptions SET next_run_at = $3 WHERE id = $1 AND status = 'active' AND next_run_at <= $2 RETURNING {COLS}"
        )))
        .bind(id)
        .bind(now)
        .bind(now.saturating_add(lease_secs))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(r.as_ref().and_then(sub))
    }

    /// Records a good run. `state` replaces the stored diff snapshot when given.
    pub async fn ran(
        &self,
        ctx: &RequestCtx,
        id: Uuid,
        cursor: Option<&str>,
        state: Option<&Value>,
        next_run_at: i64,
    ) -> Result<(), LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        sqlx::query("UPDATE event_subscriptions SET cursor = COALESCE($2, cursor), state = COALESCE($3, state), next_run_at = $4, failures = 0, last_error = NULL, seq = seq + 1 WHERE id = $1")
            .bind(id)
            .bind(cursor)
            .bind(state.map(sqlx::types::Json))
            .bind(next_run_at)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    /// Records a failed run with a backoff, or gives up after `max_failures`. `reason` is a category, never server text.
    pub async fn failed(
        &self,
        ctx: &RequestCtx,
        id: Uuid,
        reason: &str,
        now: i64,
        max_failures: i32,
    ) -> Result<(), LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        sqlx::query("UPDATE event_subscriptions SET failures = failures + 1, last_error = $2, next_run_at = $3 + LEAST(3600, 30 * (1::bigint << LEAST(failures, 7))), status = CASE WHEN failures + 1 >= $4 THEN 'failed' ELSE status END WHERE id = $1")
            .bind(id)
            .bind(reason)
            .bind(now)
            .bind(max_failures)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    /// Ends a subscription for good (server said so, access revoked, or we unsubscribed).
    pub async fn terminate(
        &self,
        ctx: &RequestCtx,
        id: Uuid,
        reason: &str,
    ) -> Result<(), LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        sqlx::query("UPDATE event_subscriptions SET status = 'terminated', last_error = $2, next_run_at = $3 WHERE id = $1")
            .bind(id)
            .bind(reason)
            .bind(NEVER)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        sqlx::query("DELETE FROM webhook_endpoints WHERE source = 'sep3415' AND route_key = (SELECT callback_key FROM event_subscriptions WHERE id = $1)")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(())
    }

    /// The vault id of the signing secret of the endpoint a subscription delivers to.
    pub async fn secret_for(&self, ctx: &RequestCtx, key: &str) -> Result<Uuid, LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let id: Option<Option<Uuid>> = sqlx::query_scalar(
            "SELECT secret_id FROM webhook_endpoints WHERE source = 'sep3415' AND route_key = $1",
        )
        .bind(key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        tx.rollback().await.map_err(db)?;
        id.flatten().ok_or_else(LibraryError::internal)
    }

    /// Looks up an active subscription by the callback key of the endpoint a delivery arrived on.
    pub async fn by_callback(
        &self,
        ctx: &RequestCtx,
        key: &str,
    ) -> Result<Option<Sub>, LibraryError> {
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let r = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {COLS} FROM event_subscriptions WHERE callback_key = $1 AND status = 'active'"
        )))
        .bind(key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        tx.rollback().await.map_err(db)?;
        Ok(r.as_ref().and_then(sub))
    }
}
