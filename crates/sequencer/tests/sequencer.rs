#![allow(clippy::unwrap_used, clippy::expect_used)]
use library_core::{
    ErrorCode, Kind, Op, Plan, Principal, RequestCtx, ScopeId, Taint, TenantId, TraceId,
    state::{genesis_root, next_root},
};
use library_sequencer::{DeltaFeed, Sequencer};
use library_testkit::{Fixture, TestDb, seed_two_tenants};
use serde_json::{Map, Value, json};
use std::sync::Arc;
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
    seq: Arc<Sequencer>,
    event: Uuid,
}

async fn rig() -> Rig {
    let db = TestDb::new().await.unwrap();
    let fx = seed_two_tenants(&db).await.unwrap();
    // The fixture puts one row in every table; these tests start from empty state.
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
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {t}")))
            .execute(&mut *c)
            .await
            .unwrap();
    }
    drop(c);
    let event: Uuid = sqlx::query_scalar("SELECT id FROM events WHERE scope_id = $1 LIMIT 1")
        .bind(fx.a.scopes[0])
        .fetch_one(&db.admin)
        .await
        .unwrap();
    let seq = Arc::new(Sequencer::new(db.sequencer.clone()));
    Rig { db, fx, seq, event }
}

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn entity(id: Uuid, name: &str) -> Op {
    Op::Create {
        kind: Kind::Entity,
        id,
        data: obj(json!({"kind": "person", "name": name, "external_ids": {"github": "1"}})),
    }
}

fn fact(id: Uuid, subject: Uuid, object: Option<Uuid>, event: Uuid) -> Op {
    Op::Create {
        kind: Kind::Fact,
        id,
        data: obj(json!({
            "subject_id": subject, "relation": "opened", "object_id": object, "statement": "Ana opened PR 12",
            "valid_from": 1_795_000_000_000_000i64, "source_event_id": event, "extractor_version": "extract-v1+abc",
            "confidence_permille": 900, "taint": "external"
        })),
    }
}

impl Rig {
    fn a(&self) -> RequestCtx {
        ctx(self.fx.a.id, &self.fx.a.scopes)
    }
    fn s0(&self) -> ScopeId {
        ScopeId(self.fx.a.scopes[0])
    }
    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()))
            .fetch_one(&self.db.admin)
            .await
            .unwrap()
    }
    async fn done(self) {
        self.db.drop_db().await.unwrap();
    }
}

#[tokio::test]
async fn deltas_are_numbered_per_scope_and_each_root_follows_from_the_last() {
    let r = rig().await;
    let (s0, s1) = (r.s0(), ScopeId(r.fx.a.scopes[1]));
    let mut root = genesis_root(s0);
    for n in 1..=3 {
        let c = r
            .seq
            .commit_ops(&r.a(), s0, vec![entity(Uuid::new_v4(), "Ana")])
            .await
            .unwrap();
        assert_eq!(c.seq, n);
        let stored = Sequencer::deltas_after(&r.db.app, &r.a(), s0, n - 1, 1)
            .await
            .unwrap();
        root = next_root(&root, &stored[0].delta).unwrap();
        assert_eq!(
            c.state_root, root,
            "the root is recomputable from the stored delta alone"
        );
    }
    // Another scope has its own numbering and its own genesis.
    let c = r
        .seq
        .commit_ops(&r.a(), s1, vec![entity(Uuid::new_v4(), "Ben")])
        .await
        .unwrap();
    assert_eq!(c.seq, 1);
    assert_eq!(
        Sequencer::verify_chain(&r.db.app, &r.a(), s0)
            .await
            .unwrap(),
        Ok((3, root))
    );
    r.done().await;
}

#[tokio::test]
async fn a_delta_writes_its_rows_and_its_number_together_or_not_at_all() {
    let r = rig().await;
    let (p, pr) = (Uuid::new_v4(), Uuid::new_v4());
    r.seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![
                entity(p, "Ana"),
                entity(pr, "PR 12"),
                fact(Uuid::new_v4(), p, Some(pr), r.event),
            ],
        )
        .await
        .unwrap();
    assert_eq!(
        (
            r.count("SELECT count(*) FROM entities").await,
            r.count("SELECT count(*) FROM facts").await
        ),
        (2, 1)
    );
    let (conf, seq): (f32, i64) = sqlx::query_as("SELECT confidence, seq FROM facts")
        .fetch_one(&r.db.admin)
        .await
        .unwrap();
    assert_eq!((conf, seq), (0.9, 1));
    // The second op points at an entity that does not exist: nothing of this delta survives.
    let e = r
        .seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![
                entity(Uuid::new_v4(), "Cleo"),
                fact(Uuid::new_v4(), Uuid::new_v4(), None, r.event),
            ],
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert_eq!(r.count("SELECT count(*) FROM entities").await, 2);
    assert_eq!(
        r.count("SELECT count(*) FROM deltas").await,
        1,
        "no number was used up"
    );
    assert_eq!(
        r.seq
            .commit_ops(&r.a(), r.s0(), vec![entity(Uuid::new_v4(), "Cleo")])
            .await
            .unwrap()
            .seq,
        2
    );
    r.done().await;
}

#[tokio::test]
async fn concurrent_writers_never_share_or_skip_a_number() {
    let r = rig().await;
    let mut set = tokio::task::JoinSet::new();
    for i in 0..24 {
        let (s, c) = (r.seq.clone(), r.a());
        let scope = ScopeId(r.fx.a.scopes[i % 2]);
        set.spawn(async move {
            s.commit_ops(&c, scope, vec![entity(Uuid::new_v4(), "x")])
                .await
                .map(|c| (c.scope_id, c.seq))
        });
    }
    let mut got: Vec<(ScopeId, i64)> = vec![];
    while let Some(x) = set.join_next().await {
        got.push(x.unwrap().unwrap());
    }
    for s in r.fx.a.scopes {
        let mut nums: Vec<i64> = got
            .iter()
            .filter(|(x, _)| x.0 == s)
            .map(|(_, n)| *n)
            .collect();
        nums.sort_unstable();
        assert_eq!(nums, (1..=12).collect::<Vec<_>>());
        assert!(
            Sequencer::verify_chain(&r.db.app, &r.a(), ScopeId(s))
                .await
                .unwrap()
                .is_ok()
        );
    }
    r.done().await;
}

#[tokio::test]
async fn writes_never_leave_the_deltas_own_scope_or_tenant() {
    let r = rig().await;
    let other_scope = ScopeId(r.fx.a.scopes[1]);
    let e = Uuid::new_v4();
    r.seq
        .commit_ops(&r.a(), other_scope, vec![entity(e, "Ana")])
        .await
        .unwrap();
    // Updating it through scope 0 finds nothing: a delta cannot reach into another scope.
    let up = Op::Update {
        kind: Kind::Entity,
        id: e,
        set: obj(json!({"name": "Mallory"})),
    };
    assert_eq!(
        r.seq
            .commit_ops(&r.a(), r.s0(), vec![up.clone()])
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    // A context without the scope is refused before anything runs.
    let narrow = ctx(r.fx.a.id, &[r.fx.a.scopes[0]]);
    assert_eq!(
        r.seq
            .commit_ops(&narrow, other_scope, vec![up])
            .await
            .unwrap_err()
            .code,
        ErrorCode::ScopeDenied
    );
    // Tenant b's context naming tenant a's scope is refused too, and row-level security would stop it anyway.
    let b_claims_a = ctx(r.fx.b.id, &[r.fx.a.scopes[0]]);
    assert!(
        r.seq
            .commit_ops(&b_claims_a, r.s0(), vec![entity(Uuid::new_v4(), "x")])
            .await
            .is_err()
    );
    assert_eq!(
        r.count("SELECT count(*) FROM entities WHERE name = 'Mallory'")
            .await,
        0
    );
    assert_eq!(
        r.count(&format!(
            "SELECT count(*) FROM deltas WHERE scope_id = '{}'",
            r.fx.a.scopes[0]
        ))
        .await,
        0
    );
    r.done().await;
}

#[tokio::test]
async fn bad_changes_are_refused_by_shape_before_they_are_numbered() {
    let r = rig().await;
    let id = Uuid::new_v4();
    let cases: Vec<(Vec<Op>, ErrorCode)> = vec![
        (vec![], ErrorCode::InvalidParams),
        (
            vec![Op::Create {
                kind: Kind::Entity,
                id,
                data: obj(json!({"kind": "person", "name": "x", "role": "admin"})),
            }],
            ErrorCode::InvalidParams,
        ),
        (
            vec![Op::Create {
                kind: Kind::Entity,
                id,
                data: obj(json!({"kind": "system_prompt", "name": "x"})),
            }],
            ErrorCode::InvalidParams,
        ),
        (
            vec![Op::Create {
                kind: Kind::Entity,
                id,
                data: obj(json!({"kind": "person", "name": "x", "external_ids": {"score": 0.5}})),
            }],
            ErrorCode::InvalidParams,
        ),
        (
            vec![Op::Create {
                kind: Kind::Entity,
                id,
                data: obj(json!({"kind": "person", "name": ""})),
            }],
            ErrorCode::InvalidParams,
        ),
        (
            vec![Op::Retract {
                kind: Kind::Entity,
                id,
                at: 1,
            }],
            ErrorCode::InvalidParams,
        ),
        (
            vec![Op::Merge {
                kind: Kind::Entity,
                from: id,
                into: id,
            }],
            ErrorCode::InvalidParams,
        ),
        (
            (0..1001).map(|_| entity(Uuid::new_v4(), "x")).collect(),
            ErrorCode::InvalidParams,
        ),
    ];
    for (ops, code) in cases {
        assert_eq!(
            r.seq
                .commit_ops(&r.a(), r.s0(), ops)
                .await
                .unwrap_err()
                .code,
            code
        );
    }
    assert_eq!(r.count("SELECT count(*) FROM deltas").await, 0);
    // A duplicate id is a conflict, not a second row.
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![entity(id, "x")])
        .await
        .unwrap();
    assert_eq!(
        r.seq
            .commit_ops(&r.a(), r.s0(), vec![entity(id, "x")])
            .await
            .unwrap_err()
            .code,
        ErrorCode::Conflict
    );
    r.done().await;
}

#[tokio::test]
async fn any_edit_to_stored_history_is_found_at_the_delta_it_touched() {
    let r = rig().await;
    for _ in 0..5 {
        r.seq
            .commit_ops(&r.a(), r.s0(), vec![entity(Uuid::new_v4(), "Ana")])
            .await
            .unwrap();
    }
    let s = r.fx.a.scopes[0];
    sqlx::query("UPDATE deltas SET ops = jsonb_set(ops, '{0,data,name}', '\"Mallory\"') WHERE scope_id = $1 AND seq = 3").bind(s).execute(&r.db.admin).await.unwrap();
    assert_eq!(
        Sequencer::verify_chain(&r.db.app, &r.a(), r.s0())
            .await
            .unwrap(),
        Err(3)
    );
    // Key order and whitespace in stored JSON do not matter; only content does.
    sqlx::query("UPDATE deltas SET ops = jsonb_set(ops, '{0,data,name}', '\"Ana\"') WHERE scope_id = $1 AND seq = 3").bind(s).execute(&r.db.admin).await.unwrap();
    assert!(
        Sequencer::verify_chain(&r.db.app, &r.a(), r.s0())
            .await
            .unwrap()
            .is_ok()
    );
    sqlx::query("DELETE FROM deltas WHERE scope_id = $1 AND seq = 4")
        .bind(s)
        .execute(&r.db.admin)
        .await
        .unwrap();
    assert_eq!(
        Sequencer::verify_chain(&r.db.app, &r.a(), r.s0())
            .await
            .unwrap(),
        Err(4),
        "a gap is found too"
    );
    r.done().await;
}

#[tokio::test]
async fn merges_move_facts_and_splits_undo_the_merge() {
    let r = rig().await;
    let (a, b, pr) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    let f = Uuid::new_v4();
    r.seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![
                entity(a, "Ana"),
                entity(b, "Ana S."),
                entity(pr, "PR"),
                fact(f, b, Some(pr), r.event),
            ],
        )
        .await
        .unwrap();
    r.seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![Op::Merge {
                kind: Kind::Entity,
                from: b,
                into: a,
            }],
        )
        .await
        .unwrap();
    let subject: Uuid = sqlx::query_scalar("SELECT subject_id FROM facts WHERE id = $1")
        .bind(f)
        .fetch_one(&r.db.admin)
        .await
        .unwrap();
    assert_eq!(subject, a);
    // A merged entity cannot be written to, merged again, or given new facts.
    assert!(
        r.seq
            .commit_ops(
                &r.a(),
                r.s0(),
                vec![Op::Update {
                    kind: Kind::Entity,
                    id: b,
                    set: obj(json!({"name": "z"}))
                }]
            )
            .await
            .is_err()
    );
    assert!(
        r.seq
            .commit_ops(&r.a(), r.s0(), vec![fact(Uuid::new_v4(), b, None, r.event)])
            .await
            .is_err()
    );
    r.seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![Op::Split {
                kind: Kind::Entity,
                from: a,
                into: vec![b, pr],
            }],
        )
        .await
        .unwrap_err();
    r.seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![Op::Split {
                kind: Kind::Entity,
                from: a,
                into: vec![b],
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        r.count(&format!(
            "SELECT count(*) FROM entities WHERE id = '{b}' AND merged_into IS NULL"
        ))
        .await,
        1
    );
    r.done().await;
}

#[tokio::test]
async fn facts_are_retracted_once_and_cannot_end_before_they_start() {
    let r = rig().await;
    let (p, f) = (Uuid::new_v4(), Uuid::new_v4());
    r.seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![entity(p, "Ana"), fact(f, p, None, r.event)],
        )
        .await
        .unwrap();
    let early = Op::Update {
        kind: Kind::Fact,
        id: f,
        set: obj(json!({"valid_to": 1})),
    };
    assert!(r.seq.commit_ops(&r.a(), r.s0(), vec![early]).await.is_err());
    let close = Op::Update {
        kind: Kind::Fact,
        id: f,
        set: obj(json!({"valid_to": 1_796_000_000_000_000i64})),
    };
    r.seq.commit_ops(&r.a(), r.s0(), vec![close]).await.unwrap();
    let retract = Op::Retract {
        kind: Kind::Fact,
        id: f,
        at: 1_797_000_000_000_000,
    };
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![retract.clone()])
        .await
        .unwrap();
    assert_eq!(
        r.seq
            .commit_ops(&r.a(), r.s0(), vec![retract])
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    r.done().await;
}

#[tokio::test]
async fn subscribers_hear_of_a_delta_only_after_it_commits_and_learn_only_its_number() {
    let r = rig().await;
    let mut feed = DeltaFeed::connect(&r.db.app).await.unwrap();
    let c = r
        .seq
        .commit_ops(&r.a(), r.s0(), vec![entity(Uuid::new_v4(), "Ana")])
        .await
        .unwrap();
    let n = tokio::time::timeout(std::time::Duration::from_secs(5), feed.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (n.tenant_id.0, n.scope_id, n.seq),
        (r.fx.a.id, r.s0(), c.seq)
    );
    // A failed delta announces nothing.
    let _ = r
        .seq
        .commit_ops(
            &r.a(),
            r.s0(),
            vec![fact(Uuid::new_v4(), Uuid::new_v4(), None, r.event)],
        )
        .await;
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), feed.next())
            .await
            .is_err()
    );
    drop(feed);
    r.done().await;
}

#[tokio::test]
async fn the_runtime_role_cannot_commit_and_other_tenants_cannot_read_deltas() {
    let r = rig().await;
    r.seq
        .commit_ops(&r.a(), r.s0(), vec![entity(Uuid::new_v4(), "Ana")])
        .await
        .unwrap();
    let as_app = Sequencer::new(r.db.app.clone());
    assert!(
        as_app
            .commit_ops(&r.a(), r.s0(), vec![entity(Uuid::new_v4(), "x")])
            .await
            .is_err(),
        "app_rw may not write state"
    );
    let b_sees = Sequencer::deltas_after(
        &r.db.app,
        &ctx(r.fx.b.id, &[r.fx.a.scopes[0]]),
        r.s0(),
        0,
        10,
    )
    .await
    .unwrap();
    assert!(
        b_sees.is_empty(),
        "row-level security hides tenant a's deltas from tenant b"
    );
    r.done().await;
}

#[tokio::test]
async fn a_commit_waits_while_another_writer_holds_the_tenants_lock() {
    let r = rig().await;
    let mut holder = r.db.admin.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(library_sequencer::tenant_lock_key(TenantId(r.fx.a.id)))
        .execute(&mut *holder)
        .await
        .unwrap();
    let (s, c, scope) = (r.seq.clone(), r.a(), r.s0());
    let pending = tokio::spawn(async move {
        s.commit_ops(&c, scope, vec![entity(Uuid::new_v4(), "Ana")])
            .await
    });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        !pending.is_finished(),
        "a second writer for the same tenant must wait"
    );
    holder.rollback().await.unwrap();
    assert_eq!(pending.await.unwrap().unwrap().seq, 1);
    // Another tenant is not held up.
    let mut holder = r.db.admin.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(library_sequencer::tenant_lock_key(TenantId(r.fx.a.id)))
        .execute(&mut *holder)
        .await
        .unwrap();
    let b = ctx(r.fx.b.id, &r.fx.b.scopes);
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        r.seq.commit_ops(
            &b,
            ScopeId(r.fx.b.scopes[0]),
            vec![entity(Uuid::new_v4(), "Ben")],
        ),
    )
    .await
    .unwrap()
    .unwrap();
    holder.rollback().await.unwrap();
    r.done().await;
}
