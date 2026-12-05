//! Finding out which tenant a delivery belongs to. The answer comes from `webhook_endpoints`, which only
//! authenticated members can write; nothing inside the delivery is trusted to name its own tenant.
use library_core::LibraryError;
use sqlx::{PgPool, Row};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub scope_id: Uuid,
    pub connection_id: Option<Uuid>,
    pub secret_id: Option<Uuid>,
}

pub struct Routes {
    pool: PgPool,
}

fn row(r: &sqlx::postgres::PgRow) -> Endpoint {
    Endpoint {
        id: r.get("id"),
        tenant_id: r.get("tenant_id"),
        scope_id: r.get("scope_id"),
        connection_id: r.get("connection_id"),
        secret_id: r.get("secret_id"),
    }
}

impl Routes {
    /// `pool` connects as `app_ingest`, which can read this one table and nothing else.
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn find(&self, source: &str, key: &str) -> Result<Option<Endpoint>, LibraryError> {
        let r = sqlx::query("SELECT id, tenant_id, scope_id, connection_id, secret_id FROM webhook_endpoints WHERE source = $1 AND route_key = $2")
            .bind(source)
            .bind(key)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| LibraryError::internal())?;
        Ok(r.as_ref().map(row))
    }

    /// The first endpoint (oldest first) whose key starts with `prefix`. Used only for Slack's one-time
    /// URL verification, which carries an app id but no team id.
    pub async fn find_by_prefix(
        &self,
        source: &str,
        prefix: &str,
    ) -> Result<Option<Endpoint>, LibraryError> {
        let like = format!(
            "{}%",
            prefix
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );
        let r = sqlx::query("SELECT id, tenant_id, scope_id, connection_id, secret_id FROM webhook_endpoints WHERE source = $1 AND route_key LIKE $2 ORDER BY created_at, id LIMIT 1")
            .bind(source)
            .bind(like)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| LibraryError::internal())?;
        Ok(r.as_ref().map(row))
    }
}
