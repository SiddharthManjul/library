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

async fn setup() -> (std::path::PathBuf, Replica, Chain, Uuid, Uuid) {
    let base = std::env::temp_dir().join(format!("replica-{}", Uuid::new_v4().simple()));
    let scope = ScopeId::new();
    let r = Replica::open(&base, TenantId::new(), scope, [9u8; 32], 1)
        .await
        .unwrap();
    let mut c = Chain::new(scope);
    let (ana, f) = (Uuid::new_v4(), Uuid::new_v4());
    let (d, root) = c.next(vec![
        Op::Create { kind: Kind::Entity, id: ana, data: obj(json!({"kind": "customer", "name": "Acme Corporation", "external_ids": {"hubspot": "c-77"}})) },
        Op::Create { kind: Kind::Fact, id: f, data: obj(json!({"subject_id": ana, "relation": "status_changed", "statement": SECRET_STATEMENT, "valid_from": 5, "source_event_id": Uuid::new_v4(), "extractor_version": "v1", "confidence_permille": 800, "taint": "external", "source_ref": {"title": "Renewal thread"}})) },
    ]);
    r.apply(&d, root).await.unwrap();
    (base, r, c, ana, f)
}

#[tokio::test]
async fn deltas_apply_in_order_with_their_roots_and_content_never_reaches_the_disk_in_the_clear() {
    let (base, r, mut c, ana, f) = setup().await;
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
    // The bytes on disk: no statement, no name, no external id, no source title.
    for needle in [SECRET_STATEMENT, "Acme", "c-77", "Renewal thread"] {
        assert!(
            files_containing(&base, needle.as_bytes()).is_empty(),
            "{needle} is on disk in the clear"
        );
    }
    let _ = std::fs::remove_dir_all(base);
}

#[tokio::test]
async fn a_wrong_root_or_a_gap_is_refused_and_nothing_is_applied() {
    let (base, r, mut c, ana, _) = setup().await;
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
    let _ = std::fs::remove_dir_all(base);
}

#[tokio::test]
async fn a_record_changed_on_disk_fails_to_open_and_the_replica_reloads_from_a_snapshot() {
    let (base, r, _c, ana, _f) = setup().await;
    assert_eq!(r.verify().await.unwrap(), 2);
    // Someone with the files rewrites a readable field: the fact now claims a different subject.
    let r = {
        let dir = r.dir().to_path_buf();
        drop(r);
        let db = loop {
            match surrealdb::Surreal::new::<surrealdb::engine::local::SurrealKv>(
                dir.join("db").to_string_lossy().as_ref(),
            )
            .await
            {
                Ok(db) => break db,
                Err(_) => tokio::time::sleep(std::time::Duration::from_millis(100)).await,
            }
        };
        db.use_ns(
            dir.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_string(),
        )
        .use_db(dir.file_name().unwrap().to_string_lossy().to_string())
        .await
        .unwrap();
        db.query("UPDATE fact SET subject_id = $x")
            .bind(("x", Uuid::new_v4().to_string()))
            .await
            .unwrap();
        drop(db);
        let tenant: Uuid = dir
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .parse()
            .unwrap();
        let scope: Uuid = dir.file_name().unwrap().to_string_lossy().parse().unwrap();
        Replica::open(&base, TenantId(tenant), ScopeId(scope), [9u8; 32], 1)
            .await
            .unwrap()
    };
    assert_eq!(r.verify().await.unwrap_err(), ReplicaError::Tampered);
    // Repair: the server's snapshot replaces the partition.
    let (seq, root) = r.meta().await.unwrap();
    let scope = r.dir().file_name().unwrap().to_string_lossy().to_string();
    let snap = json!({"format": 1, "scope_id": scope, "seq": seq, "state_root": hex::encode(root),
        "entities": [{"id": ana, "kind": "customer", "name": "Acme Corporation", "summary": null, "external_ids": {}, "merged_into": null, "seq": 1}],
        "facts": [], "summaries": [], "playbook_items": []});
    let decoded = library_core::state::decode_canonical(&canonical(&snap).unwrap()).unwrap();
    r.load_snapshot(&decoded).await.unwrap();
    assert_eq!(r.verify().await.unwrap(), 1);
    assert_eq!(r.meta().await.unwrap(), (seq, root));
    let _ = std::fs::remove_dir_all(base);
}

#[tokio::test]
async fn the_wrong_scope_key_opens_nothing_and_destroy_removes_the_partition() {
    let (base, r, _c, _, _) = setup().await;
    let dir = r.dir().to_path_buf();
    let tenant: Uuid = dir
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .parse()
        .unwrap();
    let scope: Uuid = dir.file_name().unwrap().to_string_lossy().parse().unwrap();
    drop(r);
    let wrong = Replica::open(&base, TenantId(tenant), ScopeId(scope), [8u8; 32], 2)
        .await
        .unwrap();
    assert_eq!(wrong.verify().await.unwrap_err(), ReplicaError::Tampered);
    wrong.destroy().await.unwrap();
    assert!(
        !dir.exists(),
        "revocation leaves nothing of the scope on disk"
    );
    let _ = std::fs::remove_dir_all(base);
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
