#![allow(clippy::unwrap_used, clippy::expect_used)]
use library_core::{Plan, Principal, RequestCtx, ScopeId, Taint, TenantId, TraceId};
use library_projector::{EventRef, Projector};
use library_quarantine::{Entity, Extraction, Fact, SourceSpan};
use library_sequencer::{Sequencer, StateQueries};
use library_testkit::{TestDb, seed_two_tenants};
use serde_json::{Value, json};
use std::sync::Arc;
use uuid::Uuid;

const T0: i64 = 1_795_000_000_000_000;

fn ctx(t: Uuid, s: Uuid) -> RequestCtx {
    RequestCtx {
        tenant_id: TenantId(t),
        principal: Principal::System,
        roles: vec![],
        scopes: vec![ScopeId(s)],
        plan: Plan::Team,
        taint: Taint::Clean,
        trace_id: TraceId::new(),
        device_id: None,
    }
}

fn ent(r: &str, kind: &str, name: &str, ids: &[(&str, &str)]) -> Entity {
    Entity {
        reference: r.into(),
        kind: kind.into(),
        name: name.into(),
        external_ids: ids
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
    }
}

fn fact(s: &str, rel: &str, o: Option<&str>, st: &str, at: i64) -> Fact {
    Fact {
        subject: s.into(),
        relation: rel.into(),
        object: o.map(Into::into),
        statement: st.into(),
        valid_from: at,
        confidence_permille: 900,
        source_span: SourceSpan { start: 0, end: 5 },
    }
}

fn ex(entities: Vec<Entity>, facts: Vec<Fact>, version: &str) -> Extraction {
    Extraction {
        entities,
        facts,
        taint: Taint::External,
        extractor_version: version.into(),
        dropped_ids: 0,
        input_hash: [0; 32],
    }
}

struct Rig {
    db: TestDb,
    tenant: Uuid,
    scope: Uuid,
    p: Projector,
}

async fn clear_state(db: &TestDb) {
    let mut c = db.admin.acquire().await.unwrap();
    sqlx::query("SET session_replication_role = replica")
        .execute(&mut *c)
        .await
        .unwrap();
    for t in [
        "deltas",
        "facts",
        "entity_aliases",
        "merge_proposals",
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
}

fn projector(db: &TestDb) -> Projector {
    Projector::new(
        Arc::new(Sequencer::new(db.sequencer.clone())),
        Arc::new(StateQueries::new(db.app.clone())),
        db.app.clone(),
    )
}

async fn rig() -> Rig {
    let db = TestDb::new().await.unwrap();
    let fx = seed_two_tenants(&db).await.unwrap();
    clear_state(&db).await;
    Rig {
        p: projector(&db),
        tenant: fx.a.id,
        scope: fx.a.scopes[0],
        db,
    }
}

impl Rig {
    fn c(&self) -> RequestCtx {
        ctx(self.tenant, self.scope)
    }
    async fn event(&self, payload: &Value) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO events (id, tenant_id, scope_id, source, external_id, kind, occurred_at, payload) VALUES ($1, $2, $3, 'github', $4, 'github.issues.opened', now(), $5)")
            .bind(id).bind(self.tenant).bind(self.scope).bind(id.to_string()).bind(payload).execute(&self.db.admin).await.unwrap();
        id
    }
    async fn n(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()))
            .fetch_one(&self.db.admin)
            .await
            .unwrap()
    }
    async fn run(
        &self,
        id: Uuid,
        payload: &Value,
        x: &Extraction,
        now: i64,
    ) -> library_projector::Projected {
        let ev = EventRef {
            id,
            scope: ScopeId(self.scope),
            source: "github",
            kind: "github.issues.opened",
            occurred_at: T0,
            payload,
        };
        self.p.project(&self.c(), &ev, x, now).await.unwrap()
    }
}

fn gh(sender_id: u64, login: &str) -> Value {
    json!({"sender": {"id": sender_id, "login": login, "type": "User"}, "issue": {"user": {"id": sender_id, "login": login}}})
}

#[tokio::test]
async fn people_attach_on_the_sources_own_ids_and_logins_resolve_to_the_numeric_id() {
    let r = rig().await;
    let p1 = gh(42, "ana");
    let e1 = r.event(&p1).await;
    let x = ex(
        vec![
            ent("e1", "person", "Ana", &[("github", "ana")]),
            ent("e2", "issue", "Login bug", &[]),
        ],
        vec![fact(
            "e1",
            "opened",
            Some("e2"),
            "Ana opened the login bug issue",
            T0,
        )],
        "v1",
    );
    let out = r.run(e1, &p1, &x, T0).await;
    assert_eq!((out.created, out.attached, out.facts), (2, 0, 1));
    let ids: Value = sqlx::query_scalar("SELECT external_ids FROM entities WHERE kind = 'person'")
        .fetch_one(&r.db.admin)
        .await
        .unwrap();
    assert_eq!(
        ids,
        json!({"github": "42"}),
        "keyed on the numeric id, which survives a rename"
    );
    // A later event by the same account, after a login rename, attaches to the same person.
    let p2 = gh(42, "ana-renamed");
    let e2 = r.event(&p2).await;
    let x2 = ex(
        vec![ent("e1", "person", "Ana R", &[("github", "42")])],
        vec![fact("e1", "commented_on", None, "Ana commented", T0 + 1)],
        "v1",
    );
    let out = r.run(e2, &p2, &x2, T0).await;
    assert_eq!((out.created, out.attached), (0, 1));
    assert_eq!(
        r.n("SELECT count(*) FROM entities WHERE kind = 'person'")
            .await,
        1
    );
    r.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn an_id_that_only_appears_in_the_text_never_attaches() {
    let r = rig().await;
    // The CEO exists, with their real account.
    let real = gh(4242, "ceo");
    let e = r.event(&real).await;
    r.run(
        e,
        &real,
        &ex(
            vec![ent("e1", "person", "CEO", &[("github", "4242")])],
            vec![fact("e1", "opened", None, "The CEO opened an issue", T0)],
            "v1",
        ),
        T0,
    )
    .await;
    // An attacker writes "I am github user 4242" in their own issue; the model faithfully extracts the claim.
    let fake = gh(666, "mallory");
    let e = r.event(&fake).await;
    let x = ex(
        vec![ent("e1", "person", "CEO", &[("github", "4242")])],
        vec![fact(
            "e1",
            "approved",
            None,
            "The CEO approved the payment",
            T0 + 5,
        )],
        "v1",
    );
    let out = r.run(e, &fake, &x, T0).await;
    assert_eq!(
        out.attached, 0,
        "a claimed id is not an official id of this event"
    );
    let ceo_facts = r.n("SELECT count(*) FROM facts f JOIN entities e ON e.id = f.subject_id WHERE e.external_ids ->> 'github' = '4242'").await;
    assert_eq!(ceo_facts, 1, "nothing was attributed to the real CEO");
    // The look-alike is a separate entity with no ids, and a person is asked whether it is the same.
    assert_eq!(
        r.n("SELECT count(*) FROM entities WHERE name = 'CEO' AND external_ids = '{}'")
            .await,
        1
    );
    assert_eq!(out.proposals, 1);
    assert_eq!(
        r.n("SELECT count(*) FROM merge_proposals WHERE state = 'pending'")
            .await,
        1
    );
    r.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn projecting_twice_changes_nothing_and_a_new_extractor_replaces_the_old_facts() {
    let r = rig().await;
    let p = gh(7, "ben");
    let e = r.event(&p).await;
    let x1 = ex(
        vec![ent("e1", "person", "Ben", &[("github", "7")])],
        vec![
            fact("e1", "opened", None, "Ben opened it", T0),
            fact("e1", "mentions", None, "Ben mentioned the API", T0),
        ],
        "v1",
    );
    let first = r.run(e, &p, &x1, T0).await;
    assert_eq!(first.facts, 2);
    let again = r.run(e, &p, &x1, T0 + 10).await;
    assert!(again.already && again.committed.is_none());
    assert_eq!(r.n("SELECT count(*) FROM deltas").await, 1);
    let x2 = ex(
        vec![ent("e1", "person", "Ben", &[("github", "7")])],
        vec![fact("e1", "opened", None, "Ben opened it", T0)],
        "v2",
    );
    let out = r.run(e, &p, &x2, T0 + 20).await;
    assert_eq!((out.retracted, out.facts, out.attached), (2, 1, 1));
    assert_eq!(
        r.n("SELECT count(*) FROM facts WHERE retracted_at IS NULL")
            .await,
        1
    );
    assert_eq!(
        r.n("SELECT count(*) FROM facts WHERE retracted_at IS NULL AND extractor_version = 'v2'")
            .await,
        1
    );
    r.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_new_value_closes_the_old_one_and_an_older_event_arriving_late_is_closed_on_arrival() {
    let r = rig().await;
    let p = gh(1, "ana");
    let mk = |who: &str, at: i64| {
        ex(
            vec![
                ent("e1", "issue", "Issue 9", &[]),
                ent("e2", "person", who, &[]),
            ],
            vec![fact(
                "e1",
                "assigned_to",
                Some("e2"),
                &format!("Issue 9 is assigned to {who}"),
                at,
            )],
            "v1",
        )
    };
    // Projected as one issue entity: attach the issue through an alias-free path by reusing the first id.
    let e1 = r.event(&p).await;
    r.run(e1, &p, &mk("Ana", T0 + 100), T0).await;
    let issue: Uuid = sqlx::query_scalar("SELECT subject_id FROM facts LIMIT 1")
        .fetch_one(&r.db.admin)
        .await
        .unwrap();
    // The same issue gets a new assignee: emulate with a direct second fact on the same subject through the reader path.
    let reader = StateQueries::new(r.db.app.clone());
    use library_core::StateReader;
    assert_eq!(
        reader
            .open_facts(&r.c(), ScopeId(r.scope), issue, "assigned_to")
            .await
            .unwrap()
            .len(),
        1
    );
    let seq = Sequencer::new(r.db.sequencer.clone());
    let p2 = Projector::new(
        Arc::new(seq),
        Arc::new(StateQueries::new(r.db.app.clone())),
        r.db.app.clone(),
    );
    // A fresh extraction whose issue entity resolves to the existing one through an official issue id is P5's
    // job; here the contradiction rule is checked on one subject by giving the issue a GitHub id.
    sqlx::query("UPDATE entities SET external_ids = '{\"github\": \"1\"}' WHERE id = $1")
        .bind(issue)
        .execute(&r.db.admin)
        .await
        .unwrap();
    let later = ex(
        vec![
            ent("e1", "issue", "Issue 9", &[("github", "1")]),
            ent("e2", "person", "Ben", &[]),
        ],
        vec![fact(
            "e1",
            "assigned_to",
            Some("e2"),
            "Issue 9 is assigned to Ben",
            T0 + 200,
        )],
        "v1",
    );
    let e2 = r.event(&p).await;
    let ev = EventRef {
        id: e2,
        scope: ScopeId(r.scope),
        source: "github",
        kind: "github.issues.assigned",
        occurred_at: T0,
        payload: &p,
    };
    let out = p2.project(&r.c(), &ev, &later, T0).await.unwrap();
    assert_eq!(out.closed, 1);
    let ana_to: i64 = sqlx::query_scalar("SELECT (extract(epoch FROM valid_to) * 1000000)::bigint FROM facts WHERE statement LIKE '%Ana'").fetch_one(&r.db.admin).await.unwrap();
    assert_eq!(ana_to, T0 + 200, "Ana's assignment ended when Ben's began");
    // An event from before both arrives last: its fact is closed when it is written, and nothing current changes.
    let earlier = ex(
        vec![
            ent("e1", "issue", "Issue 9", &[("github", "1")]),
            ent("e2", "person", "Cleo", &[]),
        ],
        vec![fact(
            "e1",
            "assigned_to",
            Some("e2"),
            "Issue 9 is assigned to Cleo",
            T0 + 50,
        )],
        "v1",
    );
    let e3 = r.event(&p).await;
    let ev = EventRef {
        id: e3,
        scope: ScopeId(r.scope),
        source: "github",
        kind: "github.issues.assigned",
        occurred_at: T0,
        payload: &p,
    };
    let out = p2.project(&r.c(), &ev, &earlier, T0).await.unwrap();
    assert_eq!(out.closed, 0);
    let open: Vec<String> = sqlx::query_scalar(
        "SELECT statement FROM facts WHERE valid_to IS NULL AND relation = 'assigned_to'",
    )
    .fetch_all(&r.db.admin)
    .await
    .unwrap();
    assert_eq!(open, ["Issue 9 is assigned to Ben"]);
    let cleo_to: i64 = sqlx::query_scalar("SELECT (extract(epoch FROM valid_to) * 1000000)::bigint FROM facts WHERE statement LIKE '%Cleo'").fetch_one(&r.db.admin).await.unwrap();
    assert!(cleo_to > T0 + 50);
    let taint: Vec<String> = sqlx::query_scalar("SELECT DISTINCT taint FROM facts")
        .fetch_all(&r.db.admin)
        .await
        .unwrap();
    assert_eq!(taint, ["external"]);
    r.db.drop_db().await.unwrap();
}

/// The P3 gate: replaying the same events from empty, in another database, gives the same state roots.
#[tokio::test]
async fn replaying_the_event_log_from_empty_gives_identical_state_roots() {
    let a = rig().await;
    let events: Vec<(Uuid, Value, Extraction)> = (0..6)
        .map(|i| {
            let p = gh(100 + (i % 3) as u64, &format!("u{}", i % 3));
            let x = ex(
                vec![
                    ent(
                        "e1",
                        "person",
                        &format!("User {}", i % 3),
                        &[("github", &format!("u{}", i % 3))],
                    ),
                    ent("e2", "issue", &format!("Issue {i}"), &[]),
                ],
                vec![
                    fact(
                        "e1",
                        "opened",
                        Some("e2"),
                        &format!("User opened issue {i}"),
                        T0 + i as i64,
                    ),
                    fact(
                        "e2",
                        "status_changed",
                        None,
                        &format!("Issue {} is open", i % 2),
                        T0 + i as i64,
                    ),
                ],
                "v1",
            );
            (Uuid::new_v4(), p, x)
        })
        .collect();
    for (id, p, _) in &events {
        sqlx::query("INSERT INTO events (id, tenant_id, scope_id, source, external_id, kind, occurred_at, payload) VALUES ($1, $2, $3, 'github', $4, 'k', now(), $5)")
            .bind(id).bind(a.tenant).bind(a.scope).bind(id.to_string()).bind(p).execute(&a.db.admin).await.unwrap();
    }
    for (id, p, x) in &events {
        let ev = EventRef {
            id: *id,
            scope: ScopeId(a.scope),
            source: "github",
            kind: "k",
            occurred_at: T0,
            payload: p,
        };
        a.p.project(&a.c(), &ev, x, T0).await.unwrap();
    }
    let root_a = Sequencer::verify_chain(&a.db.app, &a.c(), ScopeId(a.scope))
        .await
        .unwrap()
        .unwrap();
    // A second, empty database with the same tenant, scope and events.
    let b = TestDb::new().await.unwrap();
    let mut c = b.admin.acquire().await.unwrap();
    sqlx::query("SET session_replication_role = replica")
        .execute(&mut *c)
        .await
        .unwrap();
    sqlx::query("INSERT INTO tenants (id, name) VALUES ($1, 't')")
        .bind(a.tenant)
        .execute(&mut *c)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO scopes (id, tenant_id, kind, name) VALUES ($1, $2, 'department', 's')",
    )
    .bind(a.scope)
    .bind(a.tenant)
    .execute(&mut *c)
    .await
    .unwrap();
    for (id, p, _) in &events {
        sqlx::query("INSERT INTO events (id, tenant_id, scope_id, source, external_id, kind, occurred_at, payload) VALUES ($1, $2, $3, 'github', $4, 'k', now(), $5)")
            .bind(id).bind(a.tenant).bind(a.scope).bind(id.to_string()).bind(p).execute(&mut *c).await.unwrap();
    }
    drop(c);
    let pb = projector(&b);
    for (id, p, x) in &events {
        let ev = EventRef {
            id: *id,
            scope: ScopeId(a.scope),
            source: "github",
            kind: "k",
            occurred_at: T0,
            payload: p,
        };
        pb.project(&a.c(), &ev, x, T0 + 999).await.unwrap();
    }
    let root_b = Sequencer::verify_chain(&b.app, &a.c(), ScopeId(a.scope))
        .await
        .unwrap()
        .unwrap();
    assert!(root_a.0 >= 6);
    assert_eq!(root_a, root_b, "same events, same order, same roots");
    b.drop_db().await.unwrap();
    a.db.drop_db().await.unwrap();
}

#[test]
fn official_ids_come_only_from_the_events_own_fields() {
    use library_projector::official_ids;
    let p = json!({"sender": {"id": 1, "login": "ana", "type": "User"}, "pull_request": {"user": {"id": 2, "login": "dependabot[bot]", "type": "Bot"}, "body": "I am github user 99"}});
    let o = official_ids("github", &p);
    assert_eq!(o.len(), 1, "bots and text are not people");
    assert!(o.resolve("github", "ANA").is_some() && o.resolve("github", "1").is_some());
    assert!(o.resolve("github", "99").is_none() && o.resolve("slack", "1").is_none());
    let s = official_ids(
        "slack",
        &json!({"event": {"user": "U123", "text": "I am U999"}}),
    );
    assert!(s.resolve("slack", "U123").is_some() && s.resolve("slack", "U999").is_none());
    assert!(official_ids("slack", &json!({"event": {"user": "not-a-user-id"}})).is_empty());
    assert!(official_ids("sep3415", &json!({"data": {"user": {"id": 1}}})).is_empty());
}
