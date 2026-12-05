//! The append-only `events` table. This crate is its only writer.
use crate::envelope::Envelope;
use library_core::{ErrorCode, LibraryError, Principal, RequestCtx, Taint};
use sqlx::{PgPool, postgres::PgListener};
use uuid::Uuid;

/// Postgres channel that carries the ids of each newly committed event, its tenant and its scope (ids only,
/// never the content).
pub const EVENT_CHANNEL: &str = "library_events";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appended {
    New(Uuid),
    /// The source delivered this event before; nothing was written.
    Duplicate,
}

pub struct EventStore {
    pool: PgPool,
}

fn db(_: sqlx::Error) -> LibraryError {
    LibraryError::internal()
}

impl EventStore {
    /// `pool` connects as the runtime role.
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Writes the event once. The unique key `(tenant_id, source, external_id)` drops repeats, and the
    /// notification goes out with the commit, so anything listening sees only events that exist.
    pub async fn append(&self, ctx: &RequestCtx, env: &Envelope) -> Result<Appended, LibraryError> {
        env.validate()?;
        if ctx.tenant_id != env.tenant_id || !ctx.can_read(env.scope_id) {
            return Err(LibraryError::new(
                ErrorCode::ScopeDenied,
                "That scope is not available.",
            ));
        }
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let id: Option<Uuid> = sqlx::query_scalar(
            "INSERT INTO events (tenant_id, scope_id, connection_id, source, external_id, kind, occurred_at, payload, taint) \
             VALUES ($1, $2, $3, $4, $5, $6, TIMESTAMPTZ 'epoch' + ($7::bigint * INTERVAL '1 microsecond'), $8, 'external') \
             ON CONFLICT (tenant_id, source, external_id) DO NOTHING RETURNING id",
        )
        .bind(env.tenant_id.0)
        .bind(env.scope_id.0)
        .bind(env.connection_id)
        .bind(&env.source)
        .bind(&env.external_id)
        .bind(&env.kind)
        .bind(env.occurred_at)
        .bind(sqlx::types::Json(&env.payload))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let Some(id) = id else {
            tx.rollback().await.map_err(db)?;
            return Ok(Appended::Duplicate);
        };
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(EVENT_CHANNEL)
            .bind(format!("{id} {} {}", env.tenant_id.0, env.scope_id.0))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(Appended::New(id))
    }
}

/// The context ingest acts under: the tenant and scope its endpoint belongs to, no user, and external taint.
pub fn ingest_ctx(env_tenant: library_core::TenantId, scope: library_core::ScopeId) -> RequestCtx {
    RequestCtx {
        tenant_id: env_tenant,
        principal: Principal::System,
        roles: vec![],
        scopes: vec![scope],
        plan: library_core::Plan::Starter,
        taint: Taint::External,
        trace_id: library_core::TraceId::new(),
        device_id: None,
    }
}

/// Wakes up when a new event commits. Processing starts here, after the webhook has been answered.
pub struct EventFeed {
    listener: PgListener,
}

impl EventFeed {
    pub async fn connect(pool: &PgPool) -> Result<Self, LibraryError> {
        let mut listener = PgListener::connect_with(pool).await.map_err(db)?;
        listener.listen(EVENT_CHANNEL).await.map_err(db)?;
        Ok(Self { listener })
    }

    /// The next committed event: (event id, tenant, scope).
    pub async fn next(
        &mut self,
    ) -> Result<(Uuid, library_core::TenantId, library_core::ScopeId), LibraryError> {
        loop {
            let n = self.listener.recv().await.map_err(db)?;
            let mut it = n.payload().split(' ').map(|p| p.parse::<Uuid>());
            if let (Some(Ok(id)), Some(Ok(t)), Some(Ok(s))) = (it.next(), it.next(), it.next()) {
                return Ok((id, library_core::TenantId(t), library_core::ScopeId(s)));
            }
        }
    }
}
