//! P4-03, P4-04: the local replica of one scope. SurrealDB embedded, one store per scope on disk
//! (namespace = tenant, database = scope), so a scope is deleted by removing its folder.
//!
//! On disk, a record keeps only what graph traversal needs in the clear: ids, kinds, relation, sequence
//! numbers and times. Everything else (names, statements, summaries, sources, ids from other systems) is
//! sealed with XChaCha20-Poly1305 under the scope key, with a fresh 24-byte nonce, and with the record's
//! readable fields as associated data: changing any of them on disk makes the record fail to open, which
//! is how tampering is found. No full-text or vector index is ever defined in SurrealDB.
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use library_core::{
    Delta, Kind, Op, ScopeId, TenantId,
    state::{canonical, genesis_root, next_root},
};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use surrealdb::{
    Surreal,
    engine::local::{Db, SurrealKv},
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ReplicaError {
    #[error("the replica store failed")]
    Store,
    #[error("the replica database could not be opened")]
    Open,
    #[error("the replica database is still locked")]
    Locked,
    #[error("the replica database did not shut down cleanly")]
    Shutdown,
    #[error("a delta is out of order")]
    Gap,
    #[error("the state root does not match the server's")]
    RootMismatch,
    #[error("a record failed to open: the replica was changed on disk")]
    Tampered,
    #[error("the delta could not be applied")]
    Invalid,
}

fn store<E>(_: E) -> ReplicaError {
    ReplicaError::Store
}

// SurrealDB wraps the storage error as text. SurrealKV uses "already locked" on
// Unix, but Windows can return ERROR_LOCK_VIOLATION directly. Never log the
// underlying message (it may contain a path), or retry unrelated I/O failures.
fn open_error(error: &surrealdb::Error) -> ReplicaError {
    let message = error.to_string();
    if message.contains("already locked") || (cfg!(windows) && message.contains("(os error 33)")) {
        ReplicaError::Locked
    } else {
        ReplicaError::Open
    }
}

const TABLES: [&str; 4] = ["entity", "fact", "summary", "playbook_item"];

/// One record, opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub table: String,
    pub uid: Uuid,
    /// The fields kept in the clear.
    pub plain: Map<String, Value>,
    /// The sealed fields, opened.
    pub content: Map<String, Value>,
}

pub struct Replica {
    db: Surreal<Db>,
    dir: PathBuf,
    scope: ScopeId,
    key: Zeroizing<[u8; 32]>,
    key_version: i32,
}

fn table_of(k: Kind) -> &'static str {
    match k {
        Kind::Entity => "entity",
        Kind::Fact => "fact",
        Kind::Summary => "summary",
        Kind::PlaybookItem => "playbook_item",
    }
}

/// Which fields of each table stay readable.
fn plain_fields(table: &str) -> &'static [&'static str] {
    match table {
        "entity" => &["kind", "merged_into", "seq"],
        "fact" => &[
            "relation",
            "subject_id",
            "object_id",
            "valid_from",
            "valid_to",
            "retracted_at",
            "seq",
        ],
        "summary" => &["computed_seq"],
        _ => &["status"],
    }
}

fn aad(table: &str, uid: Uuid, plain: &Map<String, Value>) -> Vec<u8> {
    canonical(&json!({"t": table, "id": uid, "p": plain})).unwrap_or_default()
}

impl Replica {
    /// Opens (or creates) the replica of one scope under `base/<tenant>/<scope>`.
    pub async fn open(
        base: &Path,
        tenant: TenantId,
        scope: ScopeId,
        key: [u8; 32],
        key_version: i32,
    ) -> Result<Self, ReplicaError> {
        let dir = base.join(tenant.0.to_string()).join(scope.0.to_string());
        std::fs::create_dir_all(&dir).map_err(store)?;
        // Keep a bounded fallback for other owners. Callers replacing their own handle
        // must await close() first. Windows can report contention as a generic I/O error.
        let path = dir.join("db").to_string_lossy().into_owned();
        let mut tries = 0;
        let db = loop {
            match Surreal::new::<SurrealKv>(path.as_str())
                .await
                .map_err(|e| open_error(&e))
            {
                Ok(db) => break db,
                Err(ReplicaError::Locked) if tries < 50 => {
                    tries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Err(e) => return Err(e),
            }
        };
        db.use_ns(tenant.0.to_string())
            .use_db(scope.0.to_string())
            .await
            .map_err(store)?;
        let r = Self {
            db,
            dir,
            scope,
            key: Zeroizing::new(key),
            key_version,
        };
        r.db.query("DEFINE TABLE IF NOT EXISTS sync_meta SCHEMALESS;")
            .await
            .map_err(store)?;
        for t in TABLES {
            // A unique index on the record id only; content is never indexed by SurrealDB.
            r.db.query(format!("DEFINE TABLE IF NOT EXISTS {t} SCHEMALESS; DEFINE INDEX IF NOT EXISTS {t}_uid ON {t} FIELDS uid UNIQUE;")).await.map_err(store)?;
        }
        Ok(r)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn key_version(&self) -> i32 {
        self.key_version
    }

    fn seal(
        &self,
        table: &str,
        uid: Uuid,
        plain: &Map<String, Value>,
        content: &Map<String, Value>,
    ) -> Result<String, ReplicaError> {
        let mut nonce = [0u8; 24];
        getrandom::fill(&mut nonce).map_err(store)?;
        let body = Zeroizing::new(serde_json::to_vec(content).map_err(store)?);
        let ct = XChaCha20Poly1305::new_from_slice(self.key.as_ref())
            .map_err(store)?
            .encrypt(
                &XNonce::try_from(nonce.as_slice()).map_err(store)?,
                Payload {
                    msg: &body,
                    aad: &aad(table, uid, plain),
                },
            )
            .map_err(store)?;
        use base64::Engine;
        Ok(base64::engine::general_purpose::STANDARD.encode([nonce.as_slice(), &ct].concat()))
    }

    fn open_record(&self, table: &str, row: &Value) -> Result<Record, ReplicaError> {
        use base64::Engine;
        let uid: Uuid = row["uid"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or(ReplicaError::Tampered)?;
        let plain: Map<String, Value> = plain_fields(table)
            .iter()
            .map(|f| (f.to_string(), row.get(*f).cloned().unwrap_or(Value::Null)))
            .collect();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(row["sealed"].as_str().ok_or(ReplicaError::Tampered)?)
            .map_err(|_| ReplicaError::Tampered)?;
        if raw.len() < 24 + 16 {
            return Err(ReplicaError::Tampered);
        }
        let pt = Zeroizing::new(
            XChaCha20Poly1305::new_from_slice(self.key.as_ref())
                .map_err(store)?
                .decrypt(
                    &XNonce::try_from(&raw[..24]).map_err(|_| ReplicaError::Tampered)?,
                    Payload {
                        msg: &raw[24..],
                        aad: &aad(table, uid, &plain),
                    },
                )
                .map_err(|_| ReplicaError::Tampered)?,
        );
        let content: Map<String, Value> =
            serde_json::from_slice(&pt).map_err(|_| ReplicaError::Tampered)?;
        Ok(Record {
            table: table.into(),
            uid,
            plain,
            content,
        })
    }

    async fn get(&self, table: &str, uid: Uuid) -> Result<Option<Record>, ReplicaError> {
        let mut r = self
            .db
            .query(format!("SELECT * OMIT id FROM {table} WHERE uid = $uid"))
            .bind(("uid", uid.to_string()))
            .await
            .map_err(store)?;
        let rows: Vec<Value> = r.take(0).map_err(store)?;
        rows.first()
            .map(|row| self.open_record(table, row))
            .transpose()
    }

    async fn put(
        &self,
        table: &str,
        uid: Uuid,
        plain: Map<String, Value>,
        content: Map<String, Value>,
    ) -> Result<(), ReplicaError> {
        let sealed = self.seal(table, uid, &plain, &content)?;
        let mut row = plain;
        row.insert("uid".into(), json!(uid));
        row.insert("sealed".into(), json!(sealed));
        self.db
            .query(format!(
                "DELETE {table} WHERE uid = $uid; CREATE {table} CONTENT $row;"
            ))
            .bind(("uid", uid.to_string()))
            .bind(("row", Value::Object(row)))
            .await
            .map_err(store)?
            .check()
            .map_err(store)?;
        Ok(())
    }

    /// (applied sequence, state root). An empty replica is at the scope's genesis.
    pub async fn meta(&self) -> Result<(i64, [u8; 32]), ReplicaError> {
        let mut r = self
            .db
            .query("SELECT * OMIT id FROM sync_meta")
            .await
            .map_err(store)?;
        let rows: Vec<Value> = r.take(0).map_err(store)?;
        Ok(match rows.first() {
            Some(m) => (
                m["applied_seq"].as_i64().ok_or(ReplicaError::Tampered)?,
                hex::decode(m["state_root"].as_str().unwrap_or_default())
                    .ok()
                    .and_then(|b| b.try_into().ok())
                    .ok_or(ReplicaError::Tampered)?,
            ),
            None => (0, genesis_root(self.scope)),
        })
    }

    async fn set_meta(&self, seq: i64, root: [u8; 32]) -> Result<(), ReplicaError> {
        self.db.query("DELETE sync_meta; CREATE sync_meta CONTENT $m;").bind(("m", json!({"applied_seq": seq, "state_root": hex::encode(root), "key_version": self.key_version}))).await.map_err(store)?.check().map_err(store)?;
        Ok(())
    }

    /// Applies one delta after checking it is the next one and that it leads to `expected_root`. Ops are
    /// idempotent, so a delta interrupted half way is safely applied again.
    pub async fn apply(&self, delta: &Delta, expected_root: [u8; 32]) -> Result<(), ReplicaError> {
        let (seq, root) = self.meta().await?;
        if delta.seq != seq + 1 || delta.scope_id != self.scope {
            return Err(ReplicaError::Gap);
        }
        let next = next_root(&root, delta).map_err(|_| ReplicaError::Invalid)?;
        if next != expected_root {
            return Err(ReplicaError::RootMismatch);
        }
        for op in &delta.ops {
            self.apply_op(op, delta.seq).await?;
        }
        self.set_meta(delta.seq, next).await
    }

    fn split(table: &str, mut all: Map<String, Value>) -> (Map<String, Value>, Map<String, Value>) {
        let mut plain = Map::new();
        for f in plain_fields(table) {
            plain.insert((*f).into(), all.remove(*f).unwrap_or(Value::Null));
        }
        (plain, all)
    }

    async fn apply_op(&self, op: &Op, seq: i64) -> Result<(), ReplicaError> {
        match op {
            Op::Create { kind, id, data } => {
                let t = table_of(*kind);
                let mut all = data.clone();
                match kind {
                    Kind::Entity | Kind::Fact => {
                        all.insert("seq".into(), json!(seq));
                    }
                    Kind::Summary => {
                        all.insert("computed_seq".into(), json!(seq));
                    }
                    Kind::PlaybookItem => {
                        all.entry("status").or_insert(json!("pending"));
                    }
                }
                let (plain, content) = Self::split(t, all);
                self.put(t, *id, plain, content).await
            }
            Op::Update { kind, id, set } => {
                let t = table_of(*kind);
                let mut r = self.get(t, *id).await?.ok_or(ReplicaError::Invalid)?;
                for (k, v) in set {
                    if r.plain.contains_key(k) {
                        r.plain.insert(k.clone(), v.clone());
                    } else {
                        r.content.insert(k.clone(), v.clone());
                    }
                }
                if r.plain.contains_key("seq") {
                    r.plain.insert("seq".into(), json!(seq));
                }
                if r.plain.contains_key("computed_seq") {
                    r.plain.insert("computed_seq".into(), json!(seq));
                }
                self.put(t, *id, r.plain, r.content).await
            }
            Op::Retract { kind, id, at } => {
                let t = table_of(*kind);
                let mut r = self.get(t, *id).await?.ok_or(ReplicaError::Invalid)?;
                match kind {
                    Kind::Fact => {
                        r.plain.insert("retracted_at".into(), json!(at));
                        r.plain.insert("seq".into(), json!(seq));
                    }
                    Kind::PlaybookItem => {
                        r.plain.insert("status".into(), json!("deprecated"));
                    }
                    _ => return Err(ReplicaError::Invalid),
                }
                self.put(t, *id, r.plain, r.content).await
            }
            Op::Merge { from, into, .. } => {
                let mut e = self
                    .get("entity", *from)
                    .await?
                    .ok_or(ReplicaError::Invalid)?;
                e.plain.insert("merged_into".into(), json!(into));
                e.plain.insert("seq".into(), json!(seq));
                self.put("entity", *from, e.plain, e.content).await?;
                for f in self.all("fact").await? {
                    let (s, o) = (
                        f.plain.get("subject_id").unwrap_or(&Value::Null).as_str()
                            == Some(&from.to_string()),
                        f.plain.get("object_id").unwrap_or(&Value::Null).as_str()
                            == Some(&from.to_string()),
                    );
                    if s || o {
                        let mut p = f.plain.clone();
                        if s {
                            p.insert("subject_id".into(), json!(into));
                        }
                        if o {
                            p.insert("object_id".into(), json!(into));
                        }
                        p.insert("seq".into(), json!(seq));
                        self.put("fact", f.uid, p, f.content).await?;
                    }
                }
                Ok(())
            }
            Op::Split { into, .. } => {
                for id in into {
                    let mut e = self
                        .get("entity", *id)
                        .await?
                        .ok_or(ReplicaError::Invalid)?;
                    e.plain.insert("merged_into".into(), Value::Null);
                    e.plain.insert("seq".into(), json!(seq));
                    self.put("entity", *id, e.plain, e.content).await?;
                }
                Ok(())
            }
        }
    }

    /// Every record of a table, opened. Fails on the first record that does not open.
    pub async fn all(&self, table: &str) -> Result<Vec<Record>, ReplicaError> {
        let mut r = self
            .db
            .query(format!("SELECT * OMIT id FROM {table}"))
            .await
            .map_err(store)?;
        let rows: Vec<Value> = r.take(0).map_err(store)?;
        rows.iter()
            .map(|row| self.open_record(table, row))
            .collect()
    }

    /// Opens every record. `Err(Tampered)` means the replica must be repaired from a snapshot.
    pub async fn verify(&self) -> Result<usize, ReplicaError> {
        let mut n = 0;
        for t in TABLES {
            n += self.all(t).await?.len();
        }
        Ok(n)
    }

    /// Replaces everything with a snapshot's content (decoded from its CBOR).
    pub async fn load_snapshot(&self, snap: &Value) -> Result<(), ReplicaError> {
        if snap["scope_id"].as_str() != Some(self.scope.0.to_string().as_str())
            || snap["format"] != 1
        {
            return Err(ReplicaError::Invalid);
        }
        let seq = snap["seq"].as_i64().ok_or(ReplicaError::Invalid)?;
        let root: [u8; 32] = hex::decode(snap["state_root"].as_str().unwrap_or_default())
            .ok()
            .and_then(|b| b.try_into().ok())
            .ok_or(ReplicaError::Invalid)?;
        self.db.query("DELETE entity; DELETE fact; DELETE summary; DELETE playbook_item; DELETE sync_meta;").await.map_err(store)?.check().map_err(store)?;
        for (field, table) in [
            ("entities", "entity"),
            ("facts", "fact"),
            ("summaries", "summary"),
            ("playbook_items", "playbook_item"),
        ] {
            for row in snap[field].as_array().into_iter().flatten() {
                let Value::Object(mut all) = row.clone() else {
                    return Err(ReplicaError::Invalid);
                };
                let id: Uuid = all
                    .remove("id")
                    .and_then(|v| v.as_str().and_then(|s| s.parse().ok()))
                    .ok_or(ReplicaError::Invalid)?;
                let (plain, content) = Self::split(table, all);
                self.put(table, id, plain, content).await?;
            }
        }
        self.set_meta(seq, root).await
    }

    /// Finish background work and release the last handle before reusing the directory.
    /// Dropping the handle alone starts shutdown but does not wait for it.
    pub async fn close(self) -> Result<(), ReplicaError> {
        self.db.shutdown().await.map_err(|_| ReplicaError::Shutdown)
    }

    /// Deletes this scope's replica from disk (repair before a reload, or revocation).
    pub async fn destroy(self) -> Result<(), ReplicaError> {
        let dir = self.dir.clone();
        // Still attempt removal if shutdown reported an error, and surface either failure.
        let closed = self.close().await;
        for _ in 0..50 {
            match std::fs::remove_dir_all(&dir) {
                Ok(()) => return closed,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return closed,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            }
        }
        std::fs::remove_dir_all(&dir).map_err(store)?;
        closed
    }
}
