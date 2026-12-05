#![allow(clippy::unwrap_used, clippy::expect_used)]
use library_core::{
    Kind, ObjectStore, Op, Plan, Principal, RequestCtx, ScopeId, Taint, TenantId, TraceId,
};
use library_sequencer::{FsStore, Sequencer, Snapshot};
use library_testkit::{Fixture, TestDb, seed_two_tenants};
use serde_json::json;
use uuid::Uuid;

fn ctx(tenant: Uuid, scopes: &[Uuid]) -> RequestCtx {
    RequestCtx {
        tenant_id: TenantId(tenant),
        principal: Principal::System,
        roles: vec![],
        scopes: scopes.iter().copied().map(ScopeId).collect(),
        plan: Plan::Team,
        taint: Taint::Clean,
        trace_id: TraceId::new(),
        device_id: None,
    }
}

struct Rig {
    db: TestDb,
    fx: Fixture,
    seq: Sequencer,
    store: FsStore,
    dir: std::path::PathBuf,
}

async fn rig() -> Rig {
    let db = TestDb::new().await.unwrap();
    let fx = seed_two_tenants(&db).await.unwrap();
    let mut c = db.admin.acquire().await.unwrap();
    sqlx::query("SET session_replication_role = replica")
        .execute(&mut *c)
        .await
        .unwrap();
    for t in [
        "deltas",
        "facts",
        "entity_aliases",
        "entities",
        "community_summaries",
        "playbook_items",
        "snapshots",
        "scope_heads",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {t}")))
            .execute(&mut *c)
            .await
            .unwrap();
    }
    drop(c);
    let dir = std::env::temp_dir().join(format!("snap-{}", Uuid::new_v4().simple()));
    Rig {
        seq: Sequencer::new(db.sequencer.clone()),
        store: FsStore::new(&dir),
        dir,
        db,
        fx,
    }
}

fn ent(name: &str) -> Op {
    Op::Create {
        kind: Kind::Entity,
        id: Uuid::new_v4(),
        data: json!({"kind": "person", "name": name})
            .as_object()
            .unwrap()
            .clone(),
    }
}

impl Rig {
    fn a(&self) -> RequestCtx {
        ctx(self.fx.a.id, &self.fx.a.scopes)
    }
    fn s0(&self) -> ScopeId {
        ScopeId(self.fx.a.scopes[0])
    }
    async fn done(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        self.db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn a_snapshot_holds_the_state_at_the_head_and_is_recorded_with_its_hash_and_root() {
    let r = rig().await;
    for n in ["Ana", "Ben", "Cleo"] {
        r.seq
            .commit_ops(&r.a(), r.s0(), vec![ent(n)])
            .await
            .unwrap();
    }
    let head = Sequencer::verify_chain(&r.db.app, &r.a(), r.s0())
        .await
        .unwrap()
        .unwrap();
    let s = r
        .seq
        .snapshot(&r.a(), r.s0(), &r.store)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((s.seq, s.state_root), head);
    let bytes = r.store.get(&s.key).await.unwrap();
    assert!(Snapshot::check(&s, &bytes));
    for n in ["Ana", "Ben", "Cleo"] {
        assert!(
            bytes.windows(n.len()).any(|w| w == n.as_bytes()),
            "{n} is in the snapshot"
        );
    }
    // Nothing new: no second snapshot.
    assert!(
        r.seq
            .snapshot(&r.a(), r.s0(), &r.store)
            .await
            .unwrap()
            .is_none()
    );
    // What replicas are told matches what was cut, and a changed byte is caught.
    assert_eq!(
        Sequencer::latest_snapshot(&r.db.app, &r.a(), r.s0())
            .await
            .unwrap(),
        Some(s.clone())
    );
    let mut bad = bytes.clone();
    bad[bytes.len() / 2] ^= 1;
    assert!(!Snapshot::check(&s, &bad));
    assert!(s.key.starts_with(&format!(
        "tenants/{}/scopes/{}/snapshots/",
        r.fx.a.id, r.fx.a.scopes[0]
    )));
    r.done().await;
}

#[tokio::test]
async fn snapshots_are_cut_after_5000_deltas_or_a_day_with_anything_pending() {
    let r = rig().await;
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![ent("Ana")])
        .await
        .unwrap();
    // One fresh delta: not due under the real day, due once it has waited past the window.
    assert_eq!(
        r.seq
            .snapshot_due(&r.store, library_sequencer::SNAPSHOT_AFTER_SECS)
            .await
            .unwrap(),
        0
    );
    sqlx::query("UPDATE scope_heads SET pending_since = now() - interval '25 hours'")
        .execute(&r.db.admin)
        .await
        .unwrap();
    assert_eq!(
        r.seq
            .snapshot_due(&r.store, library_sequencer::SNAPSHOT_AFTER_SECS)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        r.seq.snapshot_due(&r.store, 0).await.unwrap(),
        0,
        "nothing pending after the cut"
    );
    // 5,000 deltas past the last snapshot: due at once, however recent.
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![ent("Ben")])
        .await
        .unwrap();
    sqlx::query("UPDATE scope_heads SET snapshot_seq = head_seq - 5000")
        .execute(&r.db.admin)
        .await
        .unwrap();
    assert_eq!(
        r.seq
            .snapshot_due(&r.store, library_sequencer::SNAPSHOT_AFTER_SECS)
            .await
            .unwrap(),
        1
    );
    let (snap, pending): (i64, Option<String>) =
        sqlx::query_as("SELECT snapshot_seq, pending_since::text FROM scope_heads")
            .fetch_one(&r.db.admin)
            .await
            .unwrap();
    assert_eq!((snap, pending), (2, None));
    r.done().await;
}

#[tokio::test]
async fn the_scheduler_cuts_each_tenants_snapshot_under_its_own_tenant_and_reads_nothing_else() {
    let r = rig().await;
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![ent("Ana")])
        .await
        .unwrap();
    let b = ctx(r.fx.b.id, &r.fx.b.scopes);
    r.seq
        .commit_ops(&b, ScopeId(r.fx.b.scopes[0]), vec![ent("Ben")])
        .await
        .unwrap();
    assert_eq!(r.seq.snapshot_due(&r.store, 0).await.unwrap(), 2);
    let a_snap = Sequencer::latest_snapshot(&r.db.app, &r.a(), r.s0())
        .await
        .unwrap()
        .unwrap();
    assert!(a_snap.key.contains(&r.fx.a.id.to_string()));
    let bytes = r.store.get(&a_snap.key).await.unwrap();
    assert!(
        !bytes.windows(3).any(|w| w == b"Ben"),
        "tenant b's state is not in tenant a's snapshot"
    );
    // Tenant b's context cannot see tenant a's snapshot record or counters.
    assert!(
        Sequencer::latest_snapshot(&r.db.app, &ctx(r.fx.b.id, &[r.fx.a.scopes[0]]), r.s0())
            .await
            .unwrap()
            .is_none()
    );
    // The runtime role sees only its own counters; the sequencer's scan policy is read-only.
    let seen: i64 = {
        let mut tx = library_authz::begin(&r.db.app, &r.a()).await.unwrap();
        let n = sqlx::query_scalar("SELECT count(*) FROM scope_heads")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        n
    };
    assert_eq!(seen, 1);
    assert!(
        sqlx::query("UPDATE scope_heads SET head_seq = 0")
            .execute(&r.db.sequencer)
            .await
            .map(|x| x.rows_affected())
            .unwrap_or(0)
            == 0,
        "no context, no writes"
    );
    r.done().await;
}

#[tokio::test]
async fn the_folder_store_never_writes_outside_its_folder() {
    let dir = std::env::temp_dir().join(format!("fs-{}", Uuid::new_v4().simple()));
    let s = FsStore::new(&dir);
    for bad in [
        "",
        "/etc/passwd",
        "../x",
        "a/../../x",
        "a//b",
        "a/./b",
        "a\\b",
        "a b",
        "a/%2e%2e/b",
    ] {
        assert!(s.put(bad, b"x".to_vec()).await.is_err(), "{bad:?}");
    }
    s.put("tenants/x/a.cbor", b"hello".to_vec()).await.unwrap();
    assert_eq!(s.get("tenants/x/a.cbor").await.unwrap(), b"hello");
    assert!(s.get("tenants/x/missing").await.is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_snapshot_holds_only_its_own_scope_even_within_one_tenant() {
    let r = rig().await;
    // The context holds both scopes, as a member of both would; scope 1 might be sealed (finance, HR).
    let s1 = r.fx.a.scopes[1];
    let event: Uuid = sqlx::query_scalar("SELECT id FROM events WHERE scope_id = $1 LIMIT 1")
        .bind(s1)
        .fetch_one(&r.db.admin)
        .await
        .unwrap();
    let person = Uuid::new_v4();
    let obj = |v: serde_json::Value| v.as_object().unwrap().clone();
    r.seq.commit_ops(&r.a(), ScopeId(s1), vec![
        Op::Create { kind: Kind::Entity, id: person, data: obj(json!({"kind": "person", "name": "SealedPayroll"})) },
        Op::Create { kind: Kind::Fact, id: Uuid::new_v4(), data: obj(json!({"subject_id": person, "relation": "owns", "statement": "SealedFact", "valid_from": 1, "source_event_id": event, "extractor_version": "v", "confidence_permille": 500})) },
        Op::Create { kind: Kind::Summary, id: Uuid::new_v4(), data: obj(json!({"community_key": "k", "summary": "SealedSummary"})) },
        Op::Create { kind: Kind::PlaybookItem, id: Uuid::new_v4(), data: obj(json!({"department": "hr", "content": "SealedLesson"})) },
    ]).await.unwrap();
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![ent("Ana")])
        .await
        .unwrap();
    let s = r
        .seq
        .snapshot(&r.a(), r.s0(), &r.store)
        .await
        .unwrap()
        .unwrap();
    let bytes = r.store.get(&s.key).await.unwrap();
    assert!(bytes.windows(3).any(|w| w == b"Ana"));
    for leak in [
        "SealedPayroll",
        "SealedFact",
        "SealedSummary",
        "SealedLesson",
    ] {
        assert!(
            !bytes.windows(leak.len()).any(|w| w == leak.as_bytes()),
            "{leak} leaked into another scope's snapshot"
        );
    }
    r.done().await;
}

/// A store that takes its time, to show writers are not held up by an upload.
struct Slow(FsStore);
impl ObjectStore for Slow {
    fn put<'a>(
        &'a self,
        key: &'a str,
        bytes: Vec<u8>,
    ) -> library_core::BoxFuture<'a, Result<(), library_core::LibraryError>> {
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            self.0.put(key, bytes).await
        })
    }
    fn get<'a>(
        &'a self,
        key: &'a str,
    ) -> library_core::BoxFuture<'a, Result<Vec<u8>, library_core::LibraryError>> {
        self.0.get(key)
    }
}

#[tokio::test]
async fn a_slow_upload_does_not_hold_up_the_tenants_writers() {
    let r = rig().await;
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![ent("Ana")])
        .await
        .unwrap();
    let slow = Slow(FsStore::new(&r.dir));
    let (seq, a, s0) = (&r.seq, r.a(), r.s0());
    let snap = seq.snapshot(&a, s0, &slow);
    let write = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let t = std::time::Instant::now();
        seq.commit_ops(&a, s0, vec![ent("Ben")]).await.unwrap();
        t.elapsed()
    };
    let (snapshot, waited) = tokio::join!(snap, write);
    let snapshot = snapshot.unwrap().unwrap();
    assert!(
        waited < std::time::Duration::from_secs(1),
        "a write waited {waited:?} for an upload"
    );
    assert_eq!(
        snapshot.seq, 1,
        "the snapshot holds the state it read, not the later write"
    );
    let (snap_seq, pending): (i64, bool) =
        sqlx::query_as("SELECT snapshot_seq, pending_since IS NOT NULL FROM scope_heads")
            .fetch_one(&r.db.admin)
            .await
            .unwrap();
    assert_eq!(
        (snap_seq, pending),
        (1, true),
        "the later delta is still waiting for a snapshot"
    );
    r.done().await;
}
