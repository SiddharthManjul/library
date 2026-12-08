#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Sync end to end: the server's sequencer and sync handler, the node's sync client and encrypted replica.
use library_core::{
    BoxFuture, Call, DeviceId, Kind, LibraryError, Op, Plan, Principal, PushSink, RequestCtx, Role,
    RpcHandler, ScopeId, Taint, TenantId, TraceId, UserId,
};
use library_node::{
    device::DeviceKeys,
    diskcrypt::DiskEncryption,
    relay_worker::RelayApi,
    sync::{ScopeSync, SyncError},
};
use library_sequencer::{FsStore, Notice, Sequencer, SyncHandler};
use library_testkit::{Fixture, TestDb, seed_two_tenants};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Default)]
struct Pushes(Mutex<Vec<(DeviceId, String, Value)>>);
impl PushSink for Pushes {
    fn push(&self, d: DeviceId, name: &str, p: Value) -> bool {
        self.0.lock().unwrap().push((d, name.into(), p));
        true
    }

    fn push_to(&self, d: DeviceId, generation: u64, name: &str, p: Value) -> bool {
        generation == 0 && self.push(d, name, p)
    }
}

struct Direct(Arc<SyncHandler>, Mutex<RequestCtx>);
impl RelayApi for Direct {
    fn call<'a>(
        &'a self,
        method: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<Value, LibraryError>> {
        let ctx = self.1.lock().unwrap().clone();
        Box::pin(async move {
            let scope: Option<ScopeId> = serde_json::from_value(params["scope_id"].clone()).ok();
            let result = self
                .0
                .call(
                    &ctx,
                    Call {
                        method: method.into(),
                        params,
                        write: false,
                    },
                )
                .await?;
            if method == "sync.subscribe"
                && let Some(scope) = scope
            {
                self.0.subscribed(&ctx, 0, scope);
            }
            Ok(result)
        })
    }
}

const STATEMENT: &str = "The Q3 forecast was cut because Acme churned";

struct Rig {
    db: TestDb,
    fx: Fixture,
    seq: Sequencer,
    sync: Arc<SyncHandler>,
    pushes: Arc<Pushes>,
    store_dir: std::path::PathBuf,
    base: std::path::PathBuf,
}

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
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
        "merge_proposals",
        "entities",
        "community_summaries",
        "playbook_items",
        "snapshots",
        "scope_heads",
        "scope_keys",
        "devices",
        "relay_jobs",
        "replica_cursors",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {t}")))
            .execute(&mut *c)
            .await
            .unwrap();
    }
    drop(c);
    let vault = Arc::new(library_vault::Vault::new(
        db.vault.clone(),
        library_vault::MasterKeys::parse(
            "1:0101010101010101010101010101010101010101010101010101010101010101",
        )
        .unwrap(),
    ));
    let store_dir = std::env::temp_dir().join(format!("objs-{}", Uuid::new_v4().simple()));
    let pushes = Arc::new(Pushes::default());
    let sync = Arc::new(SyncHandler::new(
        db.app.clone(),
        Arc::new(library_authz::PgPermissions::new(db.auth.clone())),
        Arc::new(FsStore::new(&store_dir)),
        vault.clone(),
        vault,
        pushes.clone(),
    ));
    let base = std::env::temp_dir().join(format!("replicas-{}", Uuid::new_v4().simple()));
    Rig {
        seq: Sequencer::new(db.sequencer.clone()),
        db,
        fx,
        sync,
        pushes,
        store_dir,
        base,
    }
}

impl Rig {
    fn s0(&self) -> ScopeId {
        ScopeId(self.fx.a.scopes[0])
    }
    fn sys(&self) -> RequestCtx {
        RequestCtx {
            tenant_id: TenantId(self.fx.a.id),
            principal: Principal::System,
            roles: vec![],
            scopes: vec![self.s0()],
            plan: Plan::Team,
            taint: Taint::Clean,
            trace_id: TraceId::new(),
            device_id: None,
        }
    }
    async fn device(&self) -> (Arc<DeviceKeys>, RequestCtx) {
        let keys = Arc::new(DeviceKeys::from_seeds([5; 32], [6; 32]));
        let id: Uuid = sqlx::query_scalar("INSERT INTO devices (id, tenant_id, user_id, public_key, signing_public_key) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (tenant_id, public_key) DO UPDATE SET public_key = EXCLUDED.public_key RETURNING id").bind(Uuid::new_v4()).bind(self.fx.a.id).bind(self.fx.a.user).bind(keys.sealing_public().as_slice()).bind(keys.signing_public().as_slice()).fetch_one(&self.db.admin).await.unwrap();
        let ctx = RequestCtx {
            tenant_id: TenantId(self.fx.a.id),
            principal: Principal::User {
                user_id: UserId(self.fx.a.user),
            },
            roles: vec![Role::Member],
            scopes: vec![self.s0()],
            plan: Plan::Team,
            taint: Taint::Clean,
            trace_id: TraceId::new(),
            device_id: Some(DeviceId(id)),
        };
        (keys, ctx)
    }
    async fn client(&self) -> (ScopeSync, Arc<Direct>, RequestCtx) {
        let (keys, ctx) = self.device().await;
        let api = Arc::new(Direct(self.sync.clone(), Mutex::new(ctx.clone())));
        (
            ScopeSync::new(
                api.clone(),
                keys,
                self.base.clone(),
                TenantId(self.fx.a.id),
                self.s0(),
                DiskEncryption::On,
            ),
            api,
            ctx,
        )
    }
    async fn commit(&self, n: usize) -> Vec<Uuid> {
        let mut ids = vec![];
        for i in 0..n {
            let id = Uuid::new_v4();
            let name = format!("Customer {i}");
            self.seq
                .commit_ops(
                    &self.sys(),
                    self.s0(),
                    vec![Op::Create {
                        kind: Kind::Entity,
                        id,
                        data: obj(json!({"kind": "customer", "name": name, "summary": STATEMENT})),
                    }],
                )
                .await
                .unwrap();
            ids.push(id);
        }
        ids
    }
    async fn server_head(&self) -> (i64, [u8; 32]) {
        Sequencer::verify_chain(&self.db.app, &self.sys(), self.s0())
            .await
            .unwrap()
            .unwrap()
    }
    async fn done(self) {
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(&self.store_dir);
        self.db.drop_db().await.unwrap();
    }
}

fn disk_holds(dir: &std::path::Path, needle: &str) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p)
            } else if std::fs::read(&p)
                .map(|b| b.windows(needle.len()).any(|w| w == needle.as_bytes()))
                .unwrap_or(false)
            {
                return true;
            }
        }
    }
    false
}

#[tokio::test]
async fn a_new_replica_catches_up_to_the_servers_root_and_holds_no_plaintext() {
    let r = rig().await;
    r.commit(5).await;
    let (mut c, _, _) = r.client().await;
    let out = c.sync_once().await.unwrap();
    assert_eq!((out.applied, out.seq), (5, 5));
    assert_eq!(
        c.replica().unwrap().meta().await.unwrap(),
        r.server_head().await
    );
    assert_eq!(c.replica().unwrap().all("entity").await.unwrap().len(), 5);
    assert!(
        !disk_holds(&r.base, STATEMENT) && !disk_holds(&r.base, "Customer 3"),
        "the replica's files hold no content in the clear"
    );
    r.commit(2).await;
    assert_eq!(c.sync_once().await.unwrap().applied, 2);
    r.done().await;
}

#[tokio::test]
async fn a_tampered_replica_is_detected_and_repaired_from_a_snapshot() {
    let r = rig().await;
    r.commit(4).await;
    r.seq
        .snapshot(&r.sys(), r.s0(), &FsStore::new(&r.store_dir))
        .await
        .unwrap()
        .unwrap();
    r.commit(2).await;
    let (mut c, _, _) = r.client().await;
    c.sync_once().await.unwrap();
    // Corrupt one sealed record directly in the replica's store.
    let dir = c.replica().unwrap().dir().to_path_buf();
    drop(c);
    {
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
        db.use_ns(r.fx.a.id.to_string())
            .use_db(r.s0().0.to_string())
            .await
            .unwrap();
        db.query("UPDATE (SELECT * FROM entity LIMIT 1) SET kind = 'person'")
            .await
            .unwrap();
    }
    let (mut c, _, _) = r.client().await;
    let out = c.sync_once().await.unwrap();
    assert!(out.repaired, "the change on disk was found");
    assert_eq!(
        c.replica().unwrap().meta().await.unwrap(),
        r.server_head().await
    );
    assert_eq!(
        c.replica().unwrap().verify().await.unwrap(),
        6,
        "snapshot at 4, then deltas 5 and 6"
    );
    r.done().await;
}

#[tokio::test]
async fn a_diverged_root_is_repaired_and_a_bad_push_triggers_a_full_pass() {
    let r = rig().await;
    r.commit(3).await;
    let (mut c, _, _) = r.client().await;
    c.sync_once().await.unwrap();
    r.commit(1).await;
    // A forged push with the right number but a wrong root is refused and the client re-syncs properly.
    let forged = json!({"scope_id": r.s0().0, "seq": 4, "ops": [{"op": "create", "kind": "entity", "id": Uuid::new_v4(), "data": {"kind": "person", "name": "Mallory"}}], "state_root": hex::encode([0u8; 32])});
    let out = c.on_delta(&forged).await.unwrap();
    assert_eq!(out.seq, 4);
    assert_eq!(
        c.replica().unwrap().meta().await.unwrap(),
        r.server_head().await
    );
    let names: Vec<String> = c
        .replica()
        .unwrap()
        .all("entity")
        .await
        .unwrap()
        .iter()
        .map(|e| e.content["name"].as_str().unwrap().to_string())
        .collect();
    assert!(!names.contains(&"Mallory".to_string()));
    r.done().await;
}

#[tokio::test]
async fn live_deltas_reach_subscribed_devices_and_stop_when_the_scope_is_revoked() {
    let r = rig().await;
    r.commit(1).await;
    let (mut c, api, ctx) = r.client().await;
    c.sync_once().await.unwrap();
    let c2 = r
        .seq
        .commit_ops(
            &r.sys(),
            r.s0(),
            vec![Op::Create {
                kind: Kind::Entity,
                id: Uuid::new_v4(),
                data: obj(json!({"kind": "person", "name": "Ben"})),
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        r.sync
            .fan_out(Notice {
                tenant_id: TenantId(r.fx.a.id),
                scope_id: r.s0(),
                seq: c2.seq
            })
            .await,
        1
    );
    let push = r.pushes.0.lock().unwrap().last().unwrap().clone();
    assert_eq!(push.1, "sync.delta");
    assert_eq!(
        c.on_delta(&push.2).await.unwrap(),
        library_node::sync::Synced {
            applied: 1,
            repaired: false,
            seq: 2
        }
    );
    // The member loses the scope.
    assert_eq!(r.sync.revoke_scope(UserId(r.fx.a.user), r.s0()), 1);
    assert_eq!(
        r.pushes.0.lock().unwrap().last().unwrap().1,
        "scope.revoked"
    );
    let c3 = r
        .seq
        .commit_ops(
            &r.sys(),
            r.s0(),
            vec![Op::Create {
                kind: Kind::Entity,
                id: Uuid::new_v4(),
                data: obj(json!({"kind": "person", "name": "Cleo"})),
            }],
        )
        .await
        .unwrap();
    assert_eq!(
        r.sync
            .fan_out(Notice {
                tenant_id: TenantId(r.fx.a.id),
                scope_id: r.s0(),
                seq: c3.seq
            })
            .await,
        0,
        "no more deltas"
    );
    let dir = c.replica().unwrap().dir().to_path_buf();
    c.revoke().await.unwrap();
    assert!(!dir.exists(), "the partition is gone");
    // The key stops: a context without the scope gets nothing.
    let mut revoked = ctx.clone();
    revoked.scopes.clear();
    *api.1.lock().unwrap() = revoked;
    let (_, again_ctx) = (0, api.1.lock().unwrap().clone());
    assert!(
        r.sync
            .call(
                &again_ctx,
                Call {
                    method: "sync.key".into(),
                    params: json!({"scope_id": r.s0().0}),
                    write: false
                }
            )
            .await
            .is_err()
    );
    r.done().await;
}

#[tokio::test]
async fn keys_are_sealed_to_the_device_and_rotation_rebuilds_the_replica_under_the_new_key() {
    let r = rig().await;
    r.commit(2).await;
    let (mut c, _, ctx) = r.client().await;
    c.sync_once().await.unwrap();
    assert_eq!(c.replica().unwrap().key_version(), 1);
    // Another device's keys cannot open what was sealed to this one.
    let k = r
        .sync
        .call(
            &ctx,
            Call {
                method: "sync.key".into(),
                params: json!({"scope_id": r.s0().0}),
                write: false,
            },
        )
        .await
        .unwrap();
    let sealed = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        k["sealed"].as_str().unwrap(),
    )
    .unwrap();
    let binding = Uuid::new_v5(&r.s0().0, &1i32.to_be_bytes());
    assert!(
        DeviceKeys::from_seeds([7; 32], [8; 32])
            .open_envelope(binding, &sealed)
            .is_none()
    );
    r.sync.new_version(&r.sys(), r.s0()).await.unwrap();
    let out = c.sync_once().await.unwrap();
    assert_eq!(c.replica().unwrap().key_version(), 2);
    assert_eq!(out.seq, 2);
    assert_eq!(c.replica().unwrap().verify().await.unwrap(), 2);
    r.done().await;
}

#[tokio::test]
async fn nothing_syncs_to_a_disk_that_is_not_encrypted() {
    let r = rig().await;
    r.commit(1).await;
    let (keys, ctx) = r.device().await;
    let api = Arc::new(Direct(r.sync.clone(), Mutex::new(ctx)));
    let mut c = ScopeSync::new(
        api,
        keys,
        r.base.clone(),
        TenantId(r.fx.a.id),
        r.s0(),
        DiskEncryption::Off,
    );
    if std::env::var("LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK").as_deref() != Ok("1") {
        assert_eq!(
            c.sync_once().await.unwrap_err(),
            SyncError::DiskNotEncrypted
        );
        assert!(!r.base.exists(), "nothing was written");
    }
    r.done().await;
}

#[tokio::test]
async fn a_snapshot_that_does_not_match_its_recorded_hash_is_never_loaded() {
    let r = rig().await;
    r.commit(3).await;
    let snap = r
        .seq
        .snapshot(&r.sys(), r.s0(), &FsStore::new(&r.store_dir))
        .await
        .unwrap()
        .unwrap();
    // Someone swaps the object in storage for a valid-looking snapshot with other content.
    let mut forged =
        library_core::state::decode_canonical(&std::fs::read(r.store_dir.join(&snap.key)).unwrap())
            .unwrap();
    forged["entities"] = json!([{"id": Uuid::new_v4(), "kind": "person", "name": "Mallory", "summary": null, "external_ids": {}, "merged_into": null, "seq": 1}]);
    std::fs::write(
        r.store_dir.join(&snap.key),
        library_core::state::canonical(&forged).unwrap(),
    )
    .unwrap();
    let (mut c, _, _) = r.client().await;
    assert_eq!(c.repair().await.unwrap_err(), SyncError::Snapshot);
    r.done().await;
}
