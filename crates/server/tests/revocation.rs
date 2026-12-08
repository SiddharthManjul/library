#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Change the database grant while the original WebSocket stays open. Never edit
//! a cached context or call the revocation helper on behalf of production code.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use library_authz::{SessionService, TokenSigner, build_ctx};
use library_core::{
    BoxFuture, Call, DeviceId, ErrorCode, Kind, Op, RequestCtx, RpcHandler, ScopeId, TenantId,
    UserId, state::genesis_root,
};
use library_gateway::{Clock, Gateway, GatewayConfig, ManualClock, router};
use library_node::{
    device::DeviceKeys,
    keychain::MemoryStore,
    link::{Link, LinkState},
    providers::process::Scratch,
    session::StoredSession,
    transport::GatewayTransport,
};
use library_sequencer::{FsStore, Notice};
use library_server::{Built, Pools, build, fan_out_loop};
use library_testkit::{TestDb, seed_two_tenants};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::{Notify, mpsc::UnboundedReceiver};
use uuid::Uuid;

const TIMEOUT: Duration = Duration::from_secs(10);

struct Live {
    db: TestDb,
    server: Built,
    clock: Arc<ManualClock>,
    link: Link<GatewayTransport>,
    pushes: UnboundedReceiver<(String, Value)>,
    tenant: TenantId,
    user: UserId,
    device: DeviceId,
    keys: DeviceKeys,
    lost: ScopeId,
    kept: ScopeId,
    store: Arc<FsStore>,
    _dir: Scratch,
    socket: tokio::task::JoinHandle<()>,
}

impl Live {
    async fn start() -> Self {
        Self::with_pause(None).await
    }

    async fn with_pause(pause: Option<(&'static str, Arc<ReadGate>)>) -> Self {
        let db = TestDb::new().await.unwrap();
        let a = seed_two_tenants(&db).await.unwrap().a;
        let tenant = TenantId(a.id);
        let user = UserId(a.user);
        let keys = DeviceKeys::from_seeds([3; 32], [4; 32]);
        let device = DeviceId(
            sqlx::query_scalar(
                "UPDATE devices SET public_key = $2, signing_public_key = $3 WHERE tenant_id = $1 RETURNING id",
            )
            .bind(a.id)
            .bind(keys.sealing_public().as_slice())
            .bind(keys.signing_public().as_slice())
            .fetch_one(&db.admin).await.unwrap(),
        );
        // New sealed scopes have no synthetic seed deltas or inherited grants.
        let (lost, kept) = (ScopeId::new(), ScopeId::new());
        for scope in [lost, kept] {
            sqlx::query(
                "INSERT INTO scopes (id,tenant_id,kind,name,sealed) VALUES ($1,$2,'department',$3,true)",
            )
            .bind(scope.0)
            .bind(a.id)
            .bind(scope.0.to_string())
            .execute(&db.admin).await.unwrap();
            grant(&db, tenant, user, scope).await;
        }
        let pools = Pools {
            app: db.app.clone(),
            auth: db.auth.clone(),
            sequencer: db.sequencer.clone(),
            vault: db.vault.clone(),
            ingest: db.ingest.clone(),
            relay: db.relay.clone(),
        };
        let vault = library_vault::Vault::new(
            db.vault.clone(),
            library_vault::MasterKeys::parse(&format!("1:{}", "01".repeat(32))).unwrap(),
        );
        let dir = Scratch::new().unwrap();
        let store = Arc::new(FsStore::new(&dir.0));
        let server = build(&pools, Arc::new(vault), store.clone());
        let clock = Arc::new(ManualClock::default());
        let sessions = Arc::new(SessionService::new(
            db.auth.clone(),
            TokenSigner::generate().unwrap(),
        ));
        let pair = sessions
            .start(user, tenant, device, clock.now())
            .await
            .unwrap();
        let handler: Arc<dyn RpcHandler> = match pause {
            Some((method, gate)) => Arc::new(PausedResponse {
                inner: server.methods.clone(),
                method,
                gate,
            }),
            None => server.methods.clone(),
        };
        let gw = Arc::new(Gateway::new(
            GatewayConfig::default(),
            db.auth.clone(),
            db.app.clone(),
            sessions,
            handler,
            Arc::new(library_audit::AuditLog::new(db.app.clone())),
            clock.clone(),
        ));
        server.push.set(gw.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = router(gw).into_make_service_with_connect_info::<std::net::SocketAddr>();
        let socket = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let (link, pushes) =
            Link::new(GatewayTransport::new(url), Arc::new(MemoryStore::new())).unwrap();
        link.sign_in(StoredSession {
            tenant_id: tenant,
            user_id: user,
            access: pair.access,
            refresh: pair.refresh,
            access_expires_at: pair.access_expires_at.unix_timestamp(),
        })
        .await
        .unwrap();
        Self {
            db,
            server,
            clock,
            link,
            pushes,
            tenant,
            user,
            device,
            keys,
            lost,
            kept,
            store,
            _dir: dir,
            socket,
        }
    }

    async fn finish(self) {
        self.link.sign_out().await;
        self.socket.abort();
        self.db.drop_db().await.unwrap();
    }

    async fn call(&self, method: &str, scope: ScopeId) -> Result<Value, ErrorCode> {
        let params = match method {
            "session.whoami" => json!({}),
            "sync.subscribe" => {
                json!({"scope_id":scope.0,"applied_seq":0,"state_root":hex::encode(genesis_root(scope))})
            }
            _ => json!({"scope_id":scope.0}),
        };
        self.link
            .call(method, params, None, TIMEOUT)
            .await
            .map_err(|e| e.code)
    }

    // Assert on a safe description of the actual reply, never its contents.
    async fn read(&self, method: &str, scope: ScopeId) -> Result<(&'static str, i64), ErrorCode> {
        let v = self.call(method, scope).await?;
        let bytes = |field: &str| STANDARD.decode(v[field].as_str().unwrap()).unwrap();
        let label = match method {
            "sync.key" => {
                let version = i32::try_from(v["key_version"].as_i64().unwrap()).unwrap();
                let binding = Uuid::new_v5(&scope.0, &version.to_be_bytes());
                let key = self
                    .keys
                    .open_envelope(binding, &bytes("sealed"))
                    .expect("device must open key");
                assert_eq!(key.len(), 32);
                ("usable scope key, version", i64::from(version))
            }
            "sync.snapshot" => {
                let snap = library_core::state::decode_canonical(&bytes("bytes")).unwrap();
                assert!(snap["scope_id"] == json!(scope.0) && snap["entities"][0].is_object());
                (
                    "decoded snapshot with entity, sequence",
                    snap["seq"].as_i64().unwrap(),
                )
            }
            "sync.subscribe" => {
                let delta = v["deltas"]
                    .as_array()
                    .unwrap()
                    .last()
                    .expect("a committed delta");
                assert!(delta["scope_id"] == json!(scope.0) && delta["ops"][0].is_object());
                (
                    "scope delta with operation, sequence",
                    delta["seq"].as_i64().unwrap(),
                )
            }
            _ => unreachable!(),
        };
        Ok(label)
    }

    async fn remove_scope(&self) {
        let changed = sqlx::query(
            "DELETE FROM scope_members WHERE tenant_id=$1 AND user_id=$2 AND scope_id=$3",
        )
        .bind(self.tenant.0)
        .bind(self.user.0)
        .bind(self.lost.0)
        .execute(&self.db.admin)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        let fresh = build_ctx(&self.db.auth, self.user, self.tenant, self.device)
            .await
            .unwrap();
        assert!(!fresh.can_read(self.lost) && fresh.can_read(self.kept));
    }

    async fn revoke_device(&self) {
        let changed =
            sqlx::query("UPDATE devices SET revoked_at=now() WHERE id=$1 AND tenant_id=$2")
                .bind(self.device.0)
                .bind(self.tenant.0)
                .execute(&self.db.admin)
                .await
                .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        assert!(
            build_ctx(&self.db.auth, self.user, self.tenant, self.device)
                .await
                .is_err()
        );
    }

    async fn commit(&self, scope: ScopeId) -> Notice {
        // A different, still-authorized writer commits after the reader loses access.
        let ctx = library_core::RequestCtx {
            tenant_id: self.tenant,
            principal: library_core::Principal::System,
            roles: vec![],
            scopes: vec![scope],
            plan: library_core::Plan::Team,
            taint: library_core::Taint::Clean,
            trace_id: library_core::TraceId::new(),
            device_id: None,
        };
        let commit = self
            .server
            .sequencer
            .commit_ops(
                &ctx,
                scope,
                vec![Op::Create {
                    kind: Kind::Entity,
                    id: Uuid::new_v4(),
                    data: json!({"kind":"person","name":"Fixture"})
                        .as_object()
                        .unwrap()
                        .clone(),
                }],
            )
            .await
            .unwrap();
        self.server
            .sequencer
            .snapshot(&ctx, scope, self.store.as_ref())
            .await
            .unwrap()
            .unwrap();
        Notice {
            tenant_id: self.tenant,
            scope_id: scope,
            seq: commit.seq,
        }
    }

    async fn publish(&self, scope: ScopeId) {
        // Drive the same fan-out entry point as the Postgres listener, without a startup race.
        self.server.sync.fan_out(self.commit(scope).await).await;
    }

    async fn next_delta(&mut self) -> ScopeId {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (name, payload) = self.pushes.recv().await.unwrap();
                if name == "sync.delta" {
                    assert!(payload["ops"][0].is_object());
                    return ScopeId(serde_json::from_value(payload["scope_id"].clone()).unwrap());
                }
            }
        })
        .await
        .expect("expected an authorized delta")
    }
}

async fn grant(db: &TestDb, tenant: TenantId, user: UserId, scope: ScopeId) {
    sqlx::query(
        "INSERT INTO scope_members (tenant_id,user_id,scope_id,scope_role) VALUES ($1,$2,$3,'member')",
    )
    .bind(tenant.0)
    .bind(user.0)
    .bind(scope.0)
    .execute(&db.admin).await.unwrap();
}

async fn expect_immediate_denial(method: &str) {
    let r = Live::start().await;
    r.publish(r.lost).await;
    r.read(method, r.lost).await.unwrap();
    r.remove_scope().await;
    r.publish(r.lost).await;
    // Freeze time inside the gateway cache interval. Never wait for expiry.
    let result = r.read(method, r.lost).await;
    let kept = r.read("sync.key", r.kept).await.is_ok();
    r.finish().await;
    assert_eq!(
        result,
        Err(ErrorCode::ScopeDenied),
        "{method} must reject the removed scope"
    );
    assert!(kept, "the other scope must remain usable");
}

#[tokio::test]
async fn removed_scope_cannot_receive_a_key() {
    expect_immediate_denial("sync.key").await;
}

#[tokio::test]
async fn removed_scope_cannot_download_a_snapshot() {
    expect_immediate_denial("sync.snapshot").await;
}

#[tokio::test]
async fn removed_scope_cannot_subscribe_again() {
    expect_immediate_denial("sync.subscribe").await;
}

#[tokio::test]
async fn whoami_reports_the_current_grants_on_an_open_socket() {
    let r = Live::start().await;
    r.remove_scope().await;
    let who = r.call("session.whoami", r.lost).await.unwrap();
    let scopes = who["scopes"].as_array().unwrap();
    let current = !scopes.contains(&json!(r.lost.0)) && scopes.contains(&json!(r.kept.0));
    r.finish().await;
    assert!(
        current,
        "whoami returned stale permissions after a committed removal"
    );
}

#[tokio::test]
async fn connected_subscriber_learns_about_the_removed_scope() {
    let mut r = Live::start().await;
    r.call("sync.subscribe", r.lost).await.unwrap();
    r.call("sync.subscribe", r.kept).await.unwrap();
    r.remove_scope().await;
    r.clock.advance_ms(GatewayConfig::default().ctx_ttl_ms + 1);
    let who = r.call("session.whoami", r.lost).await.unwrap();
    assert!(!who["scopes"].as_array().unwrap().contains(&json!(r.lost.0)));
    r.publish(r.kept).await;
    // Require both events in either order. The retained scope proves the socket
    // is still receiving updates even if the revocation never arrives.
    let (mut notified, mut receiving) = (false, false);
    let _ = tokio::time::timeout(TIMEOUT, async {
        while !(notified && receiving) {
            let (name, payload) = r.pushes.recv().await.unwrap();
            notified |= name == "scope.revoked" && payload["scope_id"] == json!(r.lost.0);
            receiving |= name == "sync.delta" && payload["scope_id"] == json!(r.kept.0);
        }
    })
    .await;
    r.finish().await;
    assert!(receiving, "the retained scope must still receive updates");
    assert!(
        notified,
        "no revocation arrived despite fresh permissions and a working socket"
    );
}

#[tokio::test]
async fn live_deltas_stop_even_after_the_gateway_has_observed_the_removal() {
    let mut r = Live::start().await;
    r.call("sync.subscribe", r.lost).await.unwrap();
    r.call("sync.subscribe", r.kept).await.unwrap();
    r.publish(r.lost).await;
    assert_eq!(r.next_delta().await, r.lost);
    r.remove_scope().await;
    r.clock.advance_ms(GatewayConfig::default().ctx_ttl_ms + 1);
    let denied = r.call("sync.key", r.lost).await.err();
    assert_eq!(denied, Some(ErrorCode::ScopeDenied));
    // The retained scope's delivery is an ordered barrier on the same socket.
    // A timeout or a disconnected socket cannot make this test pass.
    r.publish(r.lost).await;
    r.publish(r.kept).await;
    let next = r.next_delta().await;
    let kept = r.kept;
    r.finish().await;
    assert!(
        next == kept,
        "the revoked subscription delivered a new delta over the WebSocket"
    );
}

#[tokio::test]
async fn refreshed_permissions_preserve_other_scopes_and_honor_regrant() {
    let r = Live::start().await;
    r.remove_scope().await;
    r.clock.advance_ms(GatewayConfig::default().ctx_ttl_ms + 1);
    let denied = r.call("sync.key", r.lost).await.err();
    let kept = r.read("sync.key", r.kept).await.is_ok();
    grant(&r.db, r.tenant, r.user, r.lost).await;
    r.clock.advance_ms(GatewayConfig::default().ctx_ttl_ms + 1);
    let restored = r.read("sync.key", r.lost).await.is_ok();
    r.finish().await;
    assert_eq!(denied, Some(ErrorCode::ScopeDenied));
    assert!(kept && restored);
}

async fn expect_device_denial(method: &str) {
    let r = Live::start().await;
    r.publish(r.lost).await;
    r.read(method, r.lost).await.unwrap();
    r.revoke_device().await;
    r.publish(r.lost).await;
    let result = r.read(method, r.lost).await;
    // A server can disconnect a revoked device. A timeout on a live socket
    // is not a denial. Confirm the device cannot reconnect either.
    let disconnected = result == Err(ErrorCode::Unavailable)
        && r.link.state().await == LinkState::Offline
        && r.link
            .connect(r.clock.now().unix_timestamp())
            .await
            .is_err()
        && r.link.state().await == LinkState::SignedOut;
    r.finish().await;
    assert!(
        disconnected
            || matches!(
                result,
                Err(ErrorCode::PermissionDenied | ErrorCode::Unauthenticated)
            ),
        "the revoked device must lose {method}, got {result:?}"
    );
}

#[tokio::test]
async fn revoked_device_cannot_receive_another_key() {
    expect_device_denial("sync.key").await;
}

#[tokio::test]
async fn revoked_device_cannot_fetch_deltas_on_its_existing_socket() {
    expect_device_denial("sync.subscribe").await;
}

#[derive(Default)]
struct ReadGate {
    entered: Notify,
    release: Notify,
}

struct PausedResponse {
    inner: Arc<dyn RpcHandler>,
    method: &'static str,
    gate: Arc<ReadGate>,
}

impl RpcHandler for PausedResponse {
    fn subscribed(&self, ctx: &RequestCtx, generation: u64, scope: ScopeId) {
        self.inner.subscribed(ctx, generation, scope);
    }
    fn unsubscribed(&self, ctx: &RequestCtx, generation: u64, scope: ScopeId) {
        self.inner.unsubscribed(ctx, generation, scope);
    }
    fn reconciled(&self, ctx: &RequestCtx, generation: u64) {
        self.inner.reconciled(ctx, generation);
    }
    fn disconnected(&self, device: DeviceId, generation: u64) {
        self.inner.disconnected(device, generation);
    }
    fn call<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        call: Call,
    ) -> BoxFuture<'a, library_core::Result<Value>> {
        Box::pin(async move {
            let pause = call.method == self.method;
            let result = self.inner.call(ctx, call).await?;
            if pause {
                self.gate.entered.notify_one();
                tokio::time::timeout(TIMEOUT, self.gate.release.notified())
                    .await
                    .expect("reply gate timed out");
            }
            Ok(result)
        })
    }
}

#[tokio::test]
async fn snapshot_response_uses_current_access_after_the_store_read() {
    let gate = Arc::new(ReadGate::default());
    let r = Live::with_pause(Some(("sync.snapshot", gate.clone()))).await;
    r.publish(r.lost).await;
    let (result, ()) = tokio::join!(r.call("sync.snapshot", r.lost), async {
        tokio::time::timeout(TIMEOUT, gate.entered.notified())
            .await
            .expect("the authorized request completed the snapshot read");
        r.remove_scope().await;
        gate.release.notify_one();
    },);
    r.finish().await;
    assert_eq!(result.err(), Some(ErrorCode::ScopeDenied));
}

#[tokio::test]
async fn initial_subscription_delivers_a_commit_after_the_catchup_read() {
    let gate = Arc::new(ReadGate::default());
    let mut r = Live::with_pause(Some(("sync.subscribe", gate.clone()))).await;
    let (reply, enqueued) = tokio::join!(r.call("sync.subscribe", r.kept), async {
        tokio::time::timeout(TIMEOUT, gate.entered.notified())
            .await
            .expect("the catch-up read completed");
        let notice = r.commit(r.kept).await;
        let enqueued = r.server.sync.fan_out(notice).await;
        gate.release.notify_one();
        enqueued
    });
    assert_eq!(reply.unwrap()["deltas"], json!([]));
    assert_eq!(enqueued, 1);
    let delivered = r.next_delta().await;
    let kept = r.kept;
    r.finish().await;
    assert_eq!(delivered, kept);
}

#[tokio::test]
async fn postgres_listener_delivers_only_currently_authorized_subscriptions() {
    let mut r = Live::start().await;
    r.call("sync.subscribe", r.lost).await.unwrap();
    r.call("sync.subscribe", r.kept).await.unwrap();
    let listener = tokio::spawn(fan_out_loop(r.db.app.clone(), r.server.sync.clone()));
    // LISTEN takes effect on commit. Observe the listener's idle connection in
    // this isolated database before issuing the first real sequencer commit.
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let ready: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND state='idle' AND query ILIKE 'listen%library_deltas%')",
            )
            .fetch_one(&r.db.admin).await.unwrap();
            if ready { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.expect("the database listener became ready");
    r.commit(r.lost).await;
    let first = r.next_delta().await;
    r.remove_scope().await;
    r.commit(r.lost).await;
    r.commit(r.kept).await;
    let next = r.next_delta().await;
    listener.abort();
    let _ = listener.await;
    let (lost, kept) = (r.lost, r.kept);
    r.finish().await;
    assert_eq!(first, lost);
    assert_eq!(next, kept);
}
