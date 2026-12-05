//! Snapshots: a scope's whole state at one sequence number, so a new or broken replica loads it instead of
//! replaying every delta. Cut every 5,000 deltas, or 24 hours after the first delta it would not yet hold.
use crate::store::{Sequencer, db};
use library_core::{
    LibraryError, ObjectStore, Plan, Principal, RequestCtx, ScopeId, Taint, TenantId, TraceId,
    state::canonical,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;

pub const SNAPSHOT_AFTER_DELTAS: i64 = 5_000;
pub const SNAPSHOT_AFTER_SECS: i64 = 24 * 60 * 60;
/// The encoding of a snapshot's content. A new layout gets a new number.
pub const FORMAT: i64 = 1;

/// A stored snapshot, as a replica is told about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRef {
    pub scope_id: ScopeId,
    pub seq: i64,
    pub key: String,
    pub state_root: [u8; 32],
    pub content_hash: [u8; 32],
    pub size_bytes: i64,
}

/// The decoded content, for checks and tests.
pub struct Snapshot;

impl Snapshot {
    /// Checks downloaded bytes against what the database recorded. A replica does this before loading.
    pub fn check(r: &SnapshotRef, bytes: &[u8]) -> bool {
        <[u8; 32]>::from(Sha256::digest(bytes)) == r.content_hash
            && bytes.len() as i64 == r.size_bytes
    }
}

/// The state as JSON with no floats and no server-local times: microseconds, permille, sorted by id.
/// `recorded_at` is left out: it is when this server wrote the row, which a replay cannot reproduce.
const STATE_SQL: &str = r#"
SELECT
 (SELECT coalesce(jsonb_agg(jsonb_build_object(
    'id', id, 'kind', kind, 'name', name, 'summary', summary, 'external_ids', external_ids,
    'merged_into', merged_into, 'seq', seq) ORDER BY id), '[]') FROM entities WHERE scope_id = $1) AS entities,
 (SELECT coalesce(jsonb_agg(jsonb_build_object(
    'id', id, 'subject_id', subject_id, 'relation', relation, 'object_id', object_id, 'statement', statement,
    'valid_from', (extract(epoch FROM valid_from) * 1000000)::bigint,
    'valid_to', (extract(epoch FROM valid_to) * 1000000)::bigint,
    'retracted_at', (extract(epoch FROM retracted_at) * 1000000)::bigint,
    'source_event_id', source_event_id, 'source_ref', source_ref, 'extractor_version', extractor_version,
    'confidence_permille', round(confidence * 1000)::int, 'taint', taint, 'seq', seq) ORDER BY id), '[]')
  FROM facts WHERE scope_id = $1) AS facts,
 (SELECT coalesce(jsonb_agg(jsonb_build_object(
    'id', id, 'community_key', community_key, 'member_ids', to_jsonb(member_ids), 'summary', summary,
    'citations', citations, 'computed_seq', computed_seq) ORDER BY id), '[]')
  FROM community_summaries WHERE scope_id = $1) AS summaries,
 (SELECT coalesce(jsonb_agg(jsonb_build_object(
    'id', id, 'department', department, 'content', content, 'helpful', helpful, 'harmful', harmful,
    'status', status, 'source_run_id', source_run_id) ORDER BY id), '[]')
  FROM playbook_items WHERE scope_id = $1) AS playbook_items
"#;

fn system_ctx(tenant: TenantId, scope: ScopeId) -> RequestCtx {
    RequestCtx {
        tenant_id: tenant,
        principal: Principal::System,
        roles: vec![],
        scopes: vec![scope],
        plan: Plan::Starter,
        taint: Taint::Clean,
        trace_id: TraceId::new(),
        device_id: None,
    }
}

impl Sequencer {
    /// Cuts a snapshot of the scope's state at its head, if the head is past the last snapshot. The state is
    /// read under the tenant's write lock, so it is exactly the state at that sequence; the lock is released
    /// before the upload, so writers wait only for the read.
    pub async fn snapshot(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        store: &dyn ObjectStore,
    ) -> Result<Option<SnapshotRef>, LibraryError> {
        let mut tx = library_authz::begin(self.pool(), ctx).await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(crate::tenant_lock_key(ctx.tenant_id))
            .execute(&mut *tx)
            .await
            .map_err(db)?;
        let Some(head) = sqlx::query("SELECT h.head_seq, h.snapshot_seq, d.state_root FROM scope_heads h JOIN deltas d ON d.scope_id = h.scope_id AND d.seq = h.head_seq WHERE h.scope_id = $1")
            .bind(scope.0)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db)?
        else {
            return Ok(None);
        };
        let (seq, done): (i64, i64) = (head.get("head_seq"), head.get("snapshot_seq"));
        if seq <= done {
            return Ok(None);
        }
        let root: [u8; 32] = head
            .get::<Vec<u8>, _>("state_root")
            .try_into()
            .map_err(|_| LibraryError::internal())?;
        let rows = sqlx::query(STATE_SQL)
            .bind(scope.0)
            .fetch_one(&mut *tx)
            .await
            .map_err(db)?;
        let content = json!({
            "format": FORMAT,
            "scope_id": scope.0,
            "seq": seq,
            "state_root": hex::encode(root),
            "entities": rows.get::<Value, _>("entities"),
            "facts": rows.get::<Value, _>("facts"),
            "summaries": rows.get::<Value, _>("summaries"),
            "playbook_items": rows.get::<Value, _>("playbook_items"),
        });
        let bytes = canonical(&content).map_err(|_| LibraryError::internal())?;
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        // The hash is in the key, so an object is never overwritten with different bytes.
        let key = format!(
            "tenants/{}/scopes/{}/snapshots/{seq:012}-{}.cbor",
            ctx.tenant_id.0,
            scope.0,
            hex::encode(&hash[..8])
        );
        let size = bytes.len() as i64;
        // The state is read; release the tenant's write lock before the slow part, the upload.
        tx.rollback().await.map_err(db)?;
        store.put(&key, bytes).await?;
        let mut tx = library_authz::begin(self.pool(), ctx).await?;
        sqlx::query("INSERT INTO snapshots (tenant_id, scope_id, seq, r2_key, state_root, content_hash, size_bytes) VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (scope_id, seq) DO NOTHING")
            .bind(ctx.tenant_id.0).bind(scope.0).bind(seq).bind(&key).bind(root.as_slice()).bind(hash.as_slice()).bind(size)
            .execute(&mut *tx).await.map_err(db)?;
        // Deltas may have landed during the upload: only clear `pending_since` if this snapshot is still the head.
        sqlx::query("UPDATE scope_heads SET snapshot_seq = GREATEST(snapshot_seq, $2), pending_since = CASE WHEN head_seq <= $2 THEN NULL ELSE pending_since END WHERE scope_id = $1")
            .bind(scope.0).bind(seq).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(Some(SnapshotRef {
            scope_id: scope,
            seq,
            key,
            state_root: root,
            content_hash: hash,
            size_bytes: size,
        }))
    }

    /// The newest snapshot of a scope, read through the caller's row-level security.
    pub async fn latest_snapshot(
        pool: &sqlx::PgPool,
        ctx: &RequestCtx,
        scope: ScopeId,
    ) -> Result<Option<SnapshotRef>, LibraryError> {
        let mut tx = library_authz::begin(pool, ctx).await?;
        let r = sqlx::query("SELECT seq, r2_key, state_root, content_hash, size_bytes FROM snapshots WHERE scope_id = $1 ORDER BY seq DESC LIMIT 1")
            .bind(scope.0).fetch_optional(&mut *tx).await.map_err(db)?;
        tx.rollback().await.map_err(db)?;
        r.map(|r| {
            Ok(SnapshotRef {
                scope_id: scope,
                seq: r.get("seq"),
                key: r.get("r2_key"),
                state_root: r
                    .get::<Vec<u8>, _>("state_root")
                    .try_into()
                    .map_err(|_| LibraryError::internal())?,
                content_hash: r
                    .get::<Vec<u8>, _>("content_hash")
                    .try_into()
                    .map_err(|_| LibraryError::internal())?,
                size_bytes: r.get("size_bytes"),
            })
        })
        .transpose()
    }

    /// Scopes due a snapshot: 5,000 deltas past the last one, or any delta waiting longer than `after_secs`.
    /// Reads only counters, across tenants; each snapshot is then cut under its own tenant's context.
    pub async fn snapshot_due(
        &self,
        store: &dyn ObjectStore,
        after_secs: i64,
    ) -> Result<usize, LibraryError> {
        let due = sqlx::query("SELECT tenant_id, scope_id FROM scope_heads WHERE head_seq - snapshot_seq >= $1 OR (head_seq > snapshot_seq AND pending_since <= now() - make_interval(secs => $2)) ORDER BY pending_since LIMIT 100")
            .bind(SNAPSHOT_AFTER_DELTAS)
            .bind(after_secs as f64)
            .fetch_all(self.pool())
            .await
            .map_err(db)?;
        let mut cut = 0;
        for r in due {
            let (t, s) = (TenantId(r.get("tenant_id")), ScopeId(r.get("scope_id")));
            if self.snapshot(&system_ctx(t, s), s, store).await?.is_some() {
                cut += 1;
            }
        }
        Ok(cut)
    }
}
