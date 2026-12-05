//! Wakes subscribers when a delta commits. The notice holds ids only; the delta is read through RLS.
use library_core::{LibraryError, ScopeId, TenantId};
use sqlx::{PgPool, postgres::PgListener};

pub const DELTA_CHANNEL: &str = "library_deltas";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    pub tenant_id: TenantId,
    pub scope_id: ScopeId,
    pub seq: i64,
}

pub struct DeltaFeed {
    listener: PgListener,
}

impl DeltaFeed {
    pub async fn connect(pool: &PgPool) -> Result<Self, LibraryError> {
        let mut listener = PgListener::connect_with(pool)
            .await
            .map_err(crate::store::db)?;
        listener
            .listen(DELTA_CHANNEL)
            .await
            .map_err(crate::store::db)?;
        Ok(Self { listener })
    }

    pub async fn next(&mut self) -> Result<Notice, LibraryError> {
        loop {
            let n = self.listener.recv().await.map_err(crate::store::db)?;
            let Ok(v) = serde_json::from_str::<serde_json::Value>(n.payload()) else {
                continue;
            };
            let id = |k: &str| {
                v.get(k)
                    .and_then(|x| x.as_str())
                    .and_then(|s| s.parse::<uuid::Uuid>().ok())
            };
            if let (Some(t), Some(s), Some(seq)) = (
                id("tenant_id"),
                id("scope_id"),
                v.get("seq").and_then(|x| x.as_i64()),
            ) {
                return Ok(Notice {
                    tenant_id: TenantId(t),
                    scope_id: ScopeId(s),
                    seq,
                });
            }
        }
    }
}
