#![allow(clippy::unwrap_used, clippy::expect_used)]
use library_core::{
    Delta, Kind, Op, ScopeId, TenantId,
    state::{canonical, genesis_root, next_root},
};
use library_node::{
    diskcrypt,
    index::TextIndex,
    replica::{Replica, ReplicaError},
};
use serde_json::{Map, Value, json};
use uuid::Uuid;

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

struct Chain {
    scope: ScopeId,
    root: [u8; 32],
    seq: i64,
}
impl Chain {
    fn new(scope: ScopeId) -> Self {
        Self {
            scope,
            root: genesis_root(scope),
            seq: 0,
        }
    }
    fn next(&mut self, ops: Vec<Op>) -> (Delta, [u8; 32]) {
        self.seq += 1;
        let d = Delta {
            scope_id: self.scope,
            seq: self.seq,
            ops,
        };
        self.root = next_root(&self.root, &d).unwrap();
        (d, self.root)
    }
}

const SECRET_STATEMENT: &str = "Acme renewal is at risk because the champion left";

fn files_containing(dir: &std::path::Path, needle: &[u8]) -> Vec<String> {
    let mut hits = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p)
            } else if std::fs::read(&p)
                .map(|b| b.windows(needle.len()).any(|w| w == needle))
                .unwrap_or(false)
            {
                hits.push(p.display().to_string())
            }
        }
    }
    hits
}

struct Partition {
    base: std::path::PathBuf,
    tenant: TenantId,
    scope: ScopeId,
}

impl Partition {
    fn assert_no_plaintext(&self) {
        for needle in [SECRET_STATEMENT, "Acme", "c-77", "Renewal thread"] {
            assert!(
                files_containing(&self.base, needle.as_bytes()).is_empty(),
                "found unencrypted fixture content on disk"
            );
        }
    }

    async fn open(&self, key: [u8; 32], version: i32) -> Result<Replica, ReplicaError> {
        Replica::open(&self.base, self.tenant, self.scope, key, version).await
    }

    fn cleanup(self) {
        std::fs::remove_dir_all(self.base).unwrap();
    }
}

async fn setup() -> (Partition, Replica, Chain, Uuid, Uuid) {
    let partition = Partition {
        base: std::env::temp_dir().join(format!("replica-{}", Uuid::new_v4().simple())),
        tenant: TenantId::new(),
        scope: ScopeId::new(),
    };
    let r = partition.open([9; 32], 1).await.unwrap();
    let mut c = Chain::new(partition.scope);
    let (ana, f) = (Uuid::new_v4(), Uuid::new_v4());
    let (d, root) = c.next(vec![
        Op::Create { kind: Kind::Entity, id: ana, data: obj(json!({"kind": "customer", "name": "Acme Corporation", "external_ids": {"hubspot": "c-77"}})) },
        Op::Create { kind: Kind::Fact, id: f, data: obj(json!({"subject_id": ana, "relation": "status_changed", "statement": SECRET_STATEMENT, "valid_from": 5, "source_event_id": Uuid::new_v4(), "extractor_version": "v1", "confidence_permille": 800, "taint": "external", "source_ref": {"title": "Renewal thread"}})) },
    ]);
    r.apply(&d, root).await.unwrap();
    (partition, r, c, ana, f)
}

#[tokio::test]
async fn deltas_apply_in_order_with_their_roots_and_content_never_reaches_the_disk_in_the_clear() {
    let (partition, r, mut c, ana, f) = setup().await;
    let (d2, root2) = c.next(vec![
        Op::Update {
            kind: Kind::Entity,
            id: ana,
            set: obj(json!({"name": "Acme Corp"})),
        },
        Op::Retract {
            kind: Kind::Fact,
            id: f,
            at: 9,
        },
    ]);
    r.apply(&d2, root2).await.unwrap();
    assert_eq!(r.meta().await.unwrap(), (2, root2));
    let facts = r.all("fact").await.unwrap();
    assert_eq!(facts[0].content["statement"], SECRET_STATEMENT);
    assert_eq!(facts[0].plain["retracted_at"], 9);
    assert_eq!(
        r.all("entity").await.unwrap()[0].content["name"],
        "Acme Corp"
    );
    // Check temporary files while open and persisted files after shutdown.
    partition.assert_no_plaintext();
    r.close().await.unwrap();
    partition.assert_no_plaintext();
    partition.cleanup();
}

#[tokio::test]
async fn a_wrong_root_or_a_gap_is_refused_and_nothing_is_applied() {
    let (partition, r, mut c, ana, _) = setup().await;
    let (d2, _) = c.next(vec![Op::Update {
        kind: Kind::Entity,
        id: ana,
        set: obj(json!({"name": "Mallory Inc"})),
    }]);
    assert_eq!(
        r.apply(&d2, [0u8; 32]).await.unwrap_err(),
        ReplicaError::RootMismatch
    );
    let (d3, root3) = c.next(vec![Op::Update {
        kind: Kind::Entity,
        id: ana,
        set: obj(json!({"name": "x"})),
    }]);
    assert_eq!(
        r.apply(&d3, root3).await.unwrap_err(),
        ReplicaError::Gap,
        "delta 3 before 2"
    );
    assert_eq!(r.meta().await.unwrap().0, 1);
    assert_eq!(
        r.all("entity").await.unwrap()[0].content["name"],
        "Acme Corporation"
    );
    r.close().await.unwrap();
    partition.cleanup();
}

#[tokio::test]
async fn a_record_changed_on_disk_fails_to_open_and_the_replica_reloads_from_a_snapshot() {
    let (partition, r, _c, ana, _f) = setup().await;
    assert_eq!(r.verify().await.unwrap(), 2);
    // Someone with the files rewrites a readable field: the fact now claims a different subject.
    let path = r.dir().join("db");
    r.close().await.unwrap();
    let db = surrealdb::Surreal::new::<surrealdb::engine::local::SurrealKv>(
        path.to_string_lossy().as_ref(),
    )
    .await
    .unwrap();
    db.use_ns(partition.tenant.0.to_string())
        .use_db(partition.scope.0.to_string())
        .await
        .unwrap();
    db.query("UPDATE fact SET subject_id = $x")
        .bind(("x", Uuid::new_v4().to_string()))
        .await
        .unwrap()
        .check()
        .unwrap();
    db.shutdown().await.unwrap();
    drop(db);
    let r = partition.open([9; 32], 1).await.unwrap();
    assert_eq!(r.verify().await.unwrap_err(), ReplicaError::Tampered);
    // Repair: the server's snapshot replaces the partition.
    let (seq, root) = r.meta().await.unwrap();
    let scope = partition.scope.0.to_string();
    let snap = json!({"format": 1, "scope_id": scope, "seq": seq, "state_root": hex::encode(root),
        "entities": [{"id": ana, "kind": "customer", "name": "Acme Corporation", "summary": null, "external_ids": {}, "merged_into": null, "seq": 1}],
        "facts": [], "summaries": [], "playbook_items": []});
    let decoded = library_core::state::decode_canonical(&canonical(&snap).unwrap()).unwrap();
    r.load_snapshot(&decoded).await.unwrap();
    assert_eq!(r.verify().await.unwrap(), 1);
    assert_eq!(r.meta().await.unwrap(), (seq, root));
    r.close().await.unwrap();
    partition.cleanup();
}

#[tokio::test]
async fn the_wrong_scope_key_opens_nothing_and_destroy_removes_the_partition() {
    let (partition, r, _c, _, _) = setup().await;
    let dir = r.dir().to_path_buf();
    r.close().await.unwrap();
    let wrong = partition.open([8; 32], 2).await.unwrap();
    assert_eq!(wrong.verify().await.unwrap_err(), ReplicaError::Tampered);
    wrong.destroy().await.unwrap();
    assert!(
        !dir.exists(),
        "revocation leaves nothing of the scope on disk"
    );
    partition.cleanup();
}

#[tokio::test]
async fn a_live_partition_is_exclusive_and_reopens_immediately_after_close() {
    let (partition, r, _, _, _) = setup().await;
    let meta = r.meta().await.unwrap();
    let second = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        partition.open([9; 32], 1),
    )
    .await
    .expect("opening an already owned partition must finish");
    assert!(matches!(second, Err(ReplicaError::Locked)));
    r.close().await.unwrap();
    let reopened = partition.open([9; 32], 1).await.unwrap();
    assert_eq!(reopened.meta().await.unwrap(), meta);
    assert_eq!(reopened.verify().await.unwrap(), 2);
    reopened.close().await.unwrap();
    partition.cleanup();
}

#[test]
fn bm25_ranks_the_matching_documents_first() {
    let mut ix = TextIndex::default();
    let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    ix.add(a, "Acme renewal is at risk");
    ix.add(b, "The login bug was fixed");
    ix.add(
        c,
        "Renewal call with Acme moved to Friday, Acme champion left",
    );
    let r = ix.search("acme renewal", 10);
    assert_eq!(r.len(), 2);
    assert!(r.iter().all(|(id, _)| *id != b));
    assert_eq!(ix.search("nothing here", 10), vec![]);
}

mod revocation {
    use super::*;
    use library_core::{BoxFuture, LibraryError};
    use library_node::{device::DeviceKeys, relay_worker::RelayApi, sync::ScopeSync};
    use std::sync::Arc;

    struct Offline;

    impl RelayApi for Offline {
        fn call<'a>(&'a self, _: &'a str, _: Value) -> BoxFuture<'a, Result<Value, LibraryError>> {
            panic!("deleting a known revoked partition must not require the gateway")
        }
    }

    // After a restart there is no open Replica handle, even when its files remain.
    fn unopened(p: &Partition) -> ScopeSync {
        ScopeSync::new(
            Arc::new(Offline),
            Arc::new(DeviceKeys::from_seeds([1; 32], [2; 32])),
            p.base.clone(),
            p.tenant,
            p.scope,
            diskcrypt::DiskEncryption::On,
        )
    }

    #[tokio::test]
    async fn repeated_offline_cleanup_removes_only_the_revoked_partition() {
        let (p, replica, _, _, _) = setup().await;
        let dir = replica.dir().to_owned();
        replica.close().await.unwrap();
        let sibling = dir.parent().unwrap().join(ScopeId::new().0.to_string());
        std::fs::create_dir(&sibling).unwrap();
        std::fs::write(sibling.join("keep"), b"fixture").unwrap();
        unopened(&p).revoke().await.unwrap();
        assert!(!dir.try_exists().unwrap());
        unopened(&p).revoke().await.unwrap();
        assert!(sibling.join("keep").is_file());
        p.cleanup();
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_locked_partition_must_not_be_reported_as_deleted() {
        use std::os::windows::fs::OpenOptionsExt;

        let (p, replica, _, _, _) = setup().await;
        let dir = replica.dir().to_owned();
        replica.close().await.unwrap();
        // Deny Windows delete sharing for one file, as another process can do.
        let held = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(dir.join("held"))
            .unwrap();
        let result = unopened(&p).revoke().await;
        let remains = dir.try_exists().unwrap();
        drop(held);
        unopened(&p).revoke().await.unwrap();
        assert!(!dir.try_exists().unwrap());
        p.cleanup();
        assert!(remains, "the fixture did not prevent deletion");
        assert!(
            result.is_err(),
            "revocation reported success while locked files remained"
        );
    }
}

#[test]
fn disk_encryption_values_are_read_strictly() {
    use diskcrypt::{DiskEncryption, windows_value};
    assert_eq!(windows_value("1\r\n"), DiskEncryption::On);
    assert_eq!(windows_value("6"), DiskEncryption::On);
    assert_eq!(windows_value("2"), DiskEncryption::Off);
    assert!(
        matches!(windows_value("7"), DiskEncryption::Unknown(_)),
        "undocumented values never count as on"
    );
    assert!(matches!(windows_value(""), DiskEncryption::Unknown(_)));
    let mi =
        "22 1 8:3 / / rw - ext4 /dev/sda3 rw\n30 22 253:0 / /home rw - ext4 /dev/mapper/home rw\n";
    assert_eq!(
        diskcrypt::linux_device_of(mi, std::path::Path::new("/home/a/replica")).as_deref(),
        Some("253:0")
    );
    assert_eq!(
        diskcrypt::linux_device_of(mi, std::path::Path::new("/var/x")).as_deref(),
        Some("8:3")
    );
    assert!(
        !DiskEncryption::Off.allows_sync()
            || std::env::var("LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK").as_deref() == Ok("1")
    );
}
