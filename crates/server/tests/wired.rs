#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The server as `main` wires it: real gateway and WebSocket, the method dispatcher, sync and relay handlers.
use library_authz::{SessionService, TokenSigner};
use library_core::{
    AuditSink, DeviceId, Kind, Op, Plan, Principal, RequestCtx, ScopeId, Taint, TenantId, TraceId,
    UserId,
};
use library_gateway::{Gateway, GatewayConfig, router};
use library_node::{
    keychain::MemoryStore,
    link::{Link, now_secs},
    session::StoredSession,
    transport::GatewayTransport,
};
use library_server::{Pools, build};
use library_testkit::{TestDb, seed_two_tenants};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use time::OffsetDateTime;

#[tokio::test]
async fn a_node_reaches_sync_and_relay_through_the_real_gateway() {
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
        "scope_heads",
        "scope_keys",
        "relay_settings",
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
    let dir = std::env::temp_dir().join(format!("wired-{}", uuid::Uuid::new_v4().simple()));
    let pools = Pools {
        app: db.app.clone(),
        auth: db.auth.clone(),
        sequencer: db.sequencer.clone(),
        vault: db.vault.clone(),
        ingest: db.ingest.clone(),
        relay: db.relay.clone(),
    };
    let b = build(
        &pools,
        vault,
        Arc::new(library_sequencer::FsStore::new(&dir)),
    );
    let sessions = Arc::new(SessionService::new(
        db.auth.clone(),
        TokenSigner::generate().unwrap(),
    ));
    let audit: Arc<dyn AuditSink> = Arc::new(library_audit::AuditLog::new(db.app.clone()));
    let gw = Arc::new(Gateway::new(
        GatewayConfig::default(),
        db.auth.clone(),
        db.app.clone(),
        sessions.clone(),
        b.methods.clone(),
        audit,
        Arc::new(library_gateway::SystemClock),
    ));
    b.push.set(gw.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(gw.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    // A member of scope 0 with the seeded device.
    sqlx::query("INSERT INTO scope_members (tenant_id, scope_id, user_id, scope_role) VALUES ($1, $2, $3, 'member') ON CONFLICT DO NOTHING").bind(fx.a.id).bind(fx.a.scopes[0]).bind(fx.a.user).execute(&db.admin).await.unwrap();
    let device: uuid::Uuid = sqlx::query_scalar("SELECT id FROM devices WHERE tenant_id = $1")
        .bind(fx.a.id)
        .fetch_one(&db.admin)
        .await
        .unwrap();
    let keys = library_node::device::DeviceKeys::from_seeds([3; 32], [4; 32]);
    sqlx::query("UPDATE devices SET public_key = $2, signing_public_key = $3 WHERE id = $1")
        .bind(device)
        .bind(keys.sealing_public().as_slice())
        .bind(keys.signing_public().as_slice())
        .execute(&db.admin)
        .await
        .unwrap();
    let pair = sessions
        .start(
            UserId(fx.a.user),
            TenantId(fx.a.id),
            DeviceId(device),
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
    let l = Link::new(
        GatewayTransport::new(format!("http://{addr}")),
        Arc::new(MemoryStore::new()),
    )
    .unwrap()
    .0;
    l.sign_in(StoredSession {
        tenant_id: TenantId(fx.a.id),
        user_id: UserId(fx.a.user),
        access: pair.access,
        refresh: pair.refresh,
        access_expires_at: now_secs() + 900,
    })
    .await
    .unwrap();
    // A delta to catch up on.
    let sys = RequestCtx {
        tenant_id: TenantId(fx.a.id),
        principal: Principal::System,
        roles: vec![],
        scopes: vec![ScopeId(fx.a.scopes[0])],
        plan: Plan::Team,
        taint: Taint::Clean,
        trace_id: TraceId::new(),
        device_id: None,
    };
    b.sequencer
        .commit_ops(
            &sys,
            ScopeId(fx.a.scopes[0]),
            vec![Op::Create {
                kind: Kind::Entity,
                id: uuid::Uuid::new_v4(),
                data: json!({"kind": "person", "name": "Ana"})
                    .as_object()
                    .unwrap()
                    .clone(),
            }],
        )
        .await
        .unwrap();
    let genesis = hex::encode(library_core::state::genesis_root(ScopeId(fx.a.scopes[0])));
    let sub = l
        .call(
            "sync.subscribe",
            json!({"scope_id": fx.a.scopes[0], "applied_seq": 0, "state_root": genesis}),
            None,
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    assert_eq!(sub["status"], "ok");
    assert_eq!(sub["deltas"].as_array().unwrap().len(), 1);
    let key = l
        .call(
            "sync.key",
            json!({"scope_id": fx.a.scopes[0]}),
            None,
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    assert_eq!(key["key_version"], 1);
    let sealed = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        key["sealed"].as_str().unwrap(),
    )
    .unwrap();
    let binding = uuid::Uuid::new_v5(&fx.a.scopes[0], &1i32.to_be_bytes());
    assert_eq!(
        keys.open_envelope(binding, &sealed).unwrap().len(),
        32,
        "the device opens its 32-byte scope key"
    );
    let settings = l
        .call(
            "relay.settings.get",
            json!({}),
            None,
            Duration::from_secs(10),
        )
        .await
        .unwrap();
    assert_eq!(settings["enabled"], false);
    // The dispatcher refuses what belongs to no handler, and the gateway's checks still apply.
    assert!(
        l.call(
            "sync.subscribe",
            json!({"scope_id": fx.b.scopes[0], "applied_seq": 0, "state_root": genesis}),
            None,
            Duration::from_secs(10)
        )
        .await
        .is_err(),
        "another tenant's scope"
    );
    let _ = std::fs::remove_dir_all(dir);
    db.drop_db().await.unwrap();
}
