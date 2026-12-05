//! `StateReader`: the reads of state tables other crates may make, through the caller's row-level security.
use crate::store::db;
use library_core::{BoxFuture, LibraryError, OpenFact, RequestCtx, ScopeId, StateReader};
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub struct StateQueries {
    /// The runtime role: reads only.
    pool: PgPool,
}

impl StateQueries {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

/// Lowercase, spacing collapsed: the form aliases are compared in.
pub fn alias_key(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl StateReader for StateQueries {
    fn entity_by_external_id<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        ns: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<Option<Uuid>, LibraryError>> {
        Box::pin(async move {
            let mut tx = library_authz::begin(&self.pool, ctx).await?;
            // Follow merged_into to the survivor (bounded: merges never form a cycle, but a bound costs nothing).
            let r: Option<Uuid> = sqlx::query_scalar(
                "WITH RECURSIVE chain(id, merged_into, depth) AS ( \
                   SELECT id, merged_into, 0 FROM entities WHERE scope_id = $1 AND external_ids ->> $2 = $3 \
                   UNION ALL SELECT e.id, e.merged_into, c.depth + 1 FROM entities e JOIN chain c ON e.id = c.merged_into WHERE c.depth < 16) \
                 SELECT id FROM chain WHERE merged_into IS NULL ORDER BY depth DESC, id LIMIT 1",
            )
            .bind(scope.0).bind(ns).bind(value)
            .fetch_optional(&mut *tx).await.map_err(db)?;
            tx.rollback().await.map_err(db)?;
            Ok(r)
        })
    }

    fn entities_by_alias<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        alias: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Uuid>, LibraryError>> {
        Box::pin(async move {
            let mut tx = library_authz::begin(&self.pool, ctx).await?;
            let r: Vec<Uuid> = sqlx::query_scalar(
                "SELECT DISTINCT e.id FROM entities e LEFT JOIN entity_aliases a ON a.entity_id = e.id \
                 WHERE e.scope_id = $1 AND e.merged_into IS NULL \
                   AND (lower(regexp_replace(e.name, '\\s+', ' ', 'g')) = $2 OR lower(regexp_replace(a.alias, '\\s+', ' ', 'g')) = $2) ORDER BY e.id LIMIT 20",
            )
            .bind(scope.0).bind(alias_key(alias))
            .fetch_all(&mut *tx).await.map_err(db)?;
            tx.rollback().await.map_err(db)?;
            Ok(r)
        })
    }

    fn open_facts<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        subject: Uuid,
        relation: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OpenFact>, LibraryError>> {
        Box::pin(async move {
            let mut tx = library_authz::begin(&self.pool, ctx).await?;
            let rows = sqlx::query("SELECT id, object_id, statement, (extract(epoch FROM valid_from) * 1000000)::bigint AS vf FROM facts WHERE scope_id = $1 AND subject_id = $2 AND relation = $3 AND valid_to IS NULL AND retracted_at IS NULL ORDER BY valid_from, id")
                .bind(scope.0).bind(subject).bind(relation)
                .fetch_all(&mut *tx).await.map_err(db)?;
            tx.rollback().await.map_err(db)?;
            Ok(rows
                .iter()
                .map(|r| OpenFact {
                    id: r.get("id"),
                    object_id: r.get("object_id"),
                    statement: r.get("statement"),
                    valid_from: r.get("vf"),
                })
                .collect())
        })
    }

    fn facts_of_event<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        event: Uuid,
    ) -> BoxFuture<'a, Result<Vec<(Uuid, String)>, LibraryError>> {
        Box::pin(async move {
            let mut tx = library_authz::begin(&self.pool, ctx).await?;
            let rows = sqlx::query("SELECT id, extractor_version FROM facts WHERE scope_id = $1 AND source_event_id = $2 AND retracted_at IS NULL ORDER BY id")
                .bind(scope.0).bind(event)
                .fetch_all(&mut *tx).await.map_err(db)?;
            tx.rollback().await.map_err(db)?;
            Ok(rows
                .iter()
                .map(|r| (r.get("id"), r.get("extractor_version")))
                .collect())
        })
    }
}
