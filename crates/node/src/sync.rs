//! P4-02, P4-05: keeps one scope's replica in step with the server. Fetch the scope key (sealed to this
//! device), apply missing deltas in order checking every root, repair from a snapshot when anything does not
//! match, and delete everything when the scope is revoked.
use crate::{
    device::DeviceKeys,
    diskcrypt::DiskEncryption,
    relay_worker::RelayApi,
    replica::{Replica, ReplicaError},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use library_core::{Delta, ErrorCode, LibraryError, ScopeId, TenantId, state::decode_canonical};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    #[error("the disk holding the replica is not encrypted")]
    DiskNotEncrypted,
    #[error("the server refused: {0:?}")]
    Server(ErrorCode),
    #[error("the replica failed: {0}")]
    Replica(ReplicaError),
    #[error("the scope key could not be opened")]
    Key,
    #[error("the snapshot did not check out")]
    Snapshot,
    #[error("the server sent something unexpected")]
    Protocol,
}

impl From<LibraryError> for SyncError {
    fn from(e: LibraryError) -> Self {
        SyncError::Server(e.code)
    }
}
impl From<ReplicaError> for SyncError {
    fn from(e: ReplicaError) -> Self {
        SyncError::Replica(e)
    }
}

/// What one sync pass did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Synced {
    pub applied: usize,
    pub repaired: bool,
    pub seq: i64,
}

pub struct ScopeSync {
    api: Arc<dyn RelayApi>,
    keys: Arc<DeviceKeys>,
    base: PathBuf,
    tenant: TenantId,
    scope: ScopeId,
    disk: DiskEncryption,
    replica: Option<Replica>,
}

fn parse_delta(scope: ScopeId, v: &Value) -> Option<(Delta, [u8; 32])> {
    let ops = serde_json::from_value(v.get("ops")?.clone()).ok()?;
    let root: [u8; 32] = hex::decode(v.get("state_root")?.as_str()?)
        .ok()?
        .try_into()
        .ok()?;
    Some((
        Delta {
            scope_id: scope,
            seq: v.get("seq")?.as_i64()?,
            ops,
        },
        root,
    ))
}

impl ScopeSync {
    pub fn new(
        api: Arc<dyn RelayApi>,
        keys: Arc<DeviceKeys>,
        base: PathBuf,
        tenant: TenantId,
        scope: ScopeId,
        disk: DiskEncryption,
    ) -> Self {
        Self {
            api,
            keys,
            base,
            tenant,
            scope,
            disk,
            replica: None,
        }
    }

    pub fn replica(&self) -> Option<&Replica> {
        self.replica.as_ref()
    }

    async fn fetch_key(&self) -> Result<([u8; 32], i32), SyncError> {
        let r = self
            .api
            .call("sync.key", json!({"scope_id": self.scope.0}))
            .await?;
        let version = r["key_version"]
            .as_i64()
            .and_then(|v| i32::try_from(v).ok())
            .ok_or(SyncError::Protocol)?;
        let sealed = STANDARD
            .decode(r["sealed"].as_str().ok_or(SyncError::Protocol)?)
            .map_err(|_| SyncError::Protocol)?;
        let binding = Uuid::new_v5(&self.scope.0, &version.to_be_bytes());
        let key = self
            .keys
            .open_envelope(binding, &sealed)
            .ok_or(SyncError::Key)?;
        Ok((
            key.as_slice().try_into().map_err(|_| SyncError::Key)?,
            version,
        ))
    }

    /// Opens the replica with the current key. A new key version means the old partition is unreadable to
    /// the server's new key: it is deleted and rebuilt.
    async fn ensure_open(&mut self) -> Result<(), SyncError> {
        if !self.disk.allows_sync() {
            return Err(SyncError::DiskNotEncrypted);
        }
        let (key, version) = self.fetch_key().await?;
        if let Some(r) = &self.replica
            && r.key_version() == version
        {
            return Ok(());
        }
        if let Some(r) = self.replica.take() {
            r.destroy().await?;
        }
        // Opened, not checked: a partition written under an older key, or changed on disk, fails `verify`
        // in `sync_once` and is repaired from a snapshot there.
        self.replica =
            Some(Replica::open(&self.base, self.tenant, self.scope, key, version).await?);
        Ok(())
    }

    /// One full pass: check the replica, catch up, repair if anything does not add up.
    pub async fn sync_once(&mut self) -> Result<Synced, SyncError> {
        self.ensure_open().await?;
        let mut out = Synced::default();
        if self
            .replica
            .as_ref()
            .ok_or(SyncError::Protocol)?
            .verify()
            .await
            .is_err()
        {
            self.repair().await?;
            out.repaired = true;
        }
        for _ in 0..4 {
            let r = self.replica.as_ref().ok_or(SyncError::Protocol)?;
            let (seq, root) = r.meta().await?;
            let resp = self.api.call("sync.subscribe", json!({"scope_id": self.scope.0, "applied_seq": seq, "state_root": hex::encode(root)})).await?;
            match resp["status"].as_str() {
                Some("ok") => {
                    let mut ok = true;
                    for d in resp["deltas"].as_array().into_iter().flatten() {
                        let (delta, root) =
                            parse_delta(self.scope, d).ok_or(SyncError::Protocol)?;
                        if r.apply(&delta, root).await.is_err() {
                            ok = false;
                            break;
                        }
                        out.applied += 1;
                    }
                    if ok {
                        out.seq = r.meta().await?.0;
                        return Ok(out);
                    }
                    self.repair().await?;
                    out.repaired = true;
                }
                Some("snapshot" | "diverged") => {
                    self.repair().await?;
                    out.repaired = true;
                }
                _ => return Err(SyncError::Protocol),
            }
        }
        Err(SyncError::Protocol)
    }

    /// Throws the partition away and reloads it: from the newest snapshot if there is one, else from empty.
    pub async fn repair(&mut self) -> Result<(), SyncError> {
        let (key, version) = self.fetch_key().await?;
        if let Some(r) = self.replica.take() {
            r.destroy().await?;
        }
        let r = Replica::open(&self.base, self.tenant, self.scope, key, version).await?;
        let s = self
            .api
            .call("sync.snapshot", json!({"scope_id": self.scope.0}))
            .await?;
        if s["status"] == "ok" {
            let bytes = match (s["bytes"].as_str(), s["url"].as_str()) {
                (Some(b), _) => STANDARD.decode(b).map_err(|_| SyncError::Snapshot)?,
                (None, Some(url)) => download(url.to_string()).await.ok_or(SyncError::Snapshot)?,
                _ => return Err(SyncError::Snapshot),
            };
            let want = s["content_hash"].as_str().unwrap_or_default();
            if hex::encode(Sha256::digest(&bytes)) != want {
                return Err(SyncError::Snapshot);
            }
            let content = decode_canonical(&bytes).ok_or(SyncError::Snapshot)?;
            if content["state_root"] != s["state_root"] || content["seq"] != s["seq"] {
                return Err(SyncError::Snapshot);
            }
            r.load_snapshot(&content).await?;
        }
        self.replica = Some(r);
        Ok(())
    }

    /// A live `sync.delta` push. Anything out of step triggers a full pass instead.
    pub async fn on_delta(&mut self, push: &Value) -> Result<Synced, SyncError> {
        if let (Some(r), Some((delta, root))) = (&self.replica, parse_delta(self.scope, push))
            && r.apply(&delta, root).await.is_ok()
        {
            return Ok(Synced {
                applied: 1,
                repaired: false,
                seq: delta.seq,
            });
        }
        self.sync_once().await
    }

    /// `scope.revoked`: the partition and its key go, and nothing more is fetched for it.
    pub async fn revoke(mut self) -> Result<(), SyncError> {
        if let Some(r) = self.replica.take() {
            r.destroy().await?;
        }
        let dir = self
            .base
            .join(self.tenant.0.to_string())
            .join(self.scope.0.to_string());
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }
}

async fn download(url: String) -> Option<Vec<u8>> {
    tokio::task::spawn_blocking(move || {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(120)))
            .build()
            .new_agent();
        let mut r = agent.get(&url).call().ok()?;
        r.body_mut()
            .with_config()
            .limit(512 * 1024 * 1024)
            .read_to_vec()
            .ok()
    })
    .await
    .ok()?
}
