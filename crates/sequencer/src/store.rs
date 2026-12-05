use crate::apply;
use library_core::{
    BoxFuture, Committed, Delta, ErrorCode, LibraryError, Op, RequestCtx, ScopeId, StateWriter,
    state::{canonical, genesis_root, next_root},
};
use sqlx::{PgPool, Row};

/// Ops in one delta. A batch larger than this is split by its caller.
pub const MAX_OPS: usize = 1_000;
/// Canonical bytes in one delta.
pub const MAX_DELTA_BYTES: usize = 1024 * 1024;

pub(crate) fn db(_: sqlx::Error) -> LibraryError {
    LibraryError::internal()
}

pub(crate) fn invalid(msg: &str) -> LibraryError {
    LibraryError::new(ErrorCode::InvalidParams, msg)
}

/// A delta as stored, for readers that catch up.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredDelta {
    pub delta: Delta,
    pub state_root: [u8; 32],
}

pub struct Sequencer {
    /// Connects as `app_sequencer`, the only role that may write state tables.
    pool: PgPool,
}

fn root_of(bytes: Vec<u8>) -> Result<[u8; 32], LibraryError> {
    bytes.try_into().map_err(|_| LibraryError::internal())
}

/// Two writers for one tenant never interleave: every commit for a tenant takes this lock first.
pub fn tenant_lock_key(tenant: library_core::TenantId) -> i64 {
    let b = tenant.0.as_bytes();
    i64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

impl Sequencer {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub(crate) fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Numbers, applies and hashes one delta in one transaction. Nothing is written unless all of it is.
    pub async fn commit_ops(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        ops: Vec<Op>,
    ) -> Result<Committed, LibraryError> {
        if !ctx.can_read(scope) {
            return Err(LibraryError::new(
                ErrorCode::ScopeDenied,
                "That scope is not available.",
            ));
        }
        if ops.is_empty() || ops.len() > MAX_OPS {
            return Err(invalid("A delta holds between 1 and 1000 changes."));
        }
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(tenant_lock_key(ctx.tenant_id))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let head = sqlx::query(
            "SELECT seq, state_root FROM deltas WHERE scope_id = $1 ORDER BY seq DESC LIMIT 1",
        )
        .bind(scope.0)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db)?;
        let (prev_seq, prev_root) = match head {
            Some(r) => (r.get::<i64, _>("seq"), root_of(r.get("state_root"))?),
            None => (0, genesis_root(scope)),
        };
        let delta = Delta {
            scope_id: scope,
            seq: prev_seq + 1,
            ops,
        };
        let json = serde_json::to_value(&delta.ops).map_err(|_| LibraryError::internal())?;
        let bytes =
            canonical(&json).map_err(|_| invalid("Changes cannot contain fractional numbers."))?;
        if bytes.len() > MAX_DELTA_BYTES {
            return Err(LibraryError::new(
                ErrorCode::PayloadTooLarge,
                "The change is too large.",
            ));
        }
        let root = next_root(&prev_root, &delta)
            .map_err(|_| invalid("Changes cannot contain fractional numbers."))?;
        for op in &delta.ops {
            apply::op(&mut tx, ctx, scope, delta.seq, op).await?;
        }
        sqlx::query("INSERT INTO deltas (tenant_id, scope_id, seq, ops, state_root) VALUES ($1, $2, $3, $4, $5)")
            .bind(ctx.tenant_id.0)
            .bind(scope.0)
            .bind(delta.seq)
            .bind(sqlx::types::Json(&json))
            .bind(root.as_slice())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        sqlx::query("INSERT INTO scope_heads (tenant_id, scope_id, head_seq, pending_since) VALUES ($1, $2, $3, now()) \
             ON CONFLICT (scope_id) DO UPDATE SET head_seq = EXCLUDED.head_seq, pending_since = COALESCE(scope_heads.pending_since, now())")
            .bind(ctx.tenant_id.0)
            .bind(scope.0)
            .bind(delta.seq)
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        // Ids only: listeners read the delta itself through their own row-level security.
        let notice = serde_json::json!({"tenant_id": ctx.tenant_id.0, "scope_id": scope.0, "seq": delta.seq});
        sqlx::query("SELECT pg_notify($1, $2)")
            .bind(crate::DELTA_CHANNEL)
            .bind(notice.to_string())
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(Committed {
            scope_id: scope,
            seq: delta.seq,
            state_root: root,
        })
    }

    /// Deltas after `after_seq`, in order, at most `limit`. Works on any pool whose role may read deltas.
    pub async fn deltas_after(
        pool: &PgPool,
        ctx: &RequestCtx,
        scope: ScopeId,
        after_seq: i64,
        limit: i64,
    ) -> Result<Vec<StoredDelta>, LibraryError> {
        if !ctx.can_read(scope) {
            return Err(LibraryError::new(
                ErrorCode::ScopeDenied,
                "That scope is not available.",
            ));
        }
        let mut tx = library_authz::begin(pool, ctx).await?;
        let rows = sqlx::query("SELECT seq, ops, state_root FROM deltas WHERE scope_id = $1 AND seq > $2 ORDER BY seq LIMIT $3")
            .bind(scope.0)
            .bind(after_seq)
            .bind(limit.clamp(1, 10_000))
            .fetch_all(&mut *tx)
            .await
            .map_err(db)?;
        tx.rollback().await.map_err(db)?;
        rows.iter()
            .map(|r| {
                let ops: serde_json::Value = r.get("ops");
                Ok(StoredDelta {
                    delta: Delta {
                        scope_id: scope,
                        seq: r.get("seq"),
                        ops: serde_json::from_value(ops).map_err(|_| LibraryError::internal())?,
                    },
                    state_root: root_of(r.get("state_root"))?,
                })
            })
            .collect()
    }

    /// Recomputes every root of a scope from its stored ops. Returns the last sequence number and root, or
    /// the first sequence number whose stored root or numbering does not follow from the history before it.
    pub async fn verify_chain(
        pool: &PgPool,
        ctx: &RequestCtx,
        scope: ScopeId,
    ) -> Result<Result<(i64, [u8; 32]), i64>, LibraryError> {
        let (mut seq, mut root) = (0, genesis_root(scope));
        loop {
            let batch = Self::deltas_after(pool, ctx, scope, seq, 1_000).await?;
            if batch.is_empty() {
                return Ok(Ok((seq, root)));
            }
            for d in batch {
                if d.delta.seq != seq + 1 {
                    return Ok(Err(seq + 1));
                }
                let want = next_root(&root, &d.delta).map_err(|_| LibraryError::internal())?;
                if want != d.state_root {
                    return Ok(Err(d.delta.seq));
                }
                (seq, root) = (d.delta.seq, want);
            }
        }
    }
}

impl StateWriter for Sequencer {
    fn commit<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        ops: Vec<Op>,
    ) -> BoxFuture<'a, Result<Committed, LibraryError>> {
        Box::pin(self.commit_ops(ctx, scope, ops))
    }
}
