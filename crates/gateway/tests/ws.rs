#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests may unwrap; production code may not
//! The real transport: an actual server on a local port and a real WebSocket client.

mod common;

use std::time::Duration;

use common::{Env, env};
use futures_util::{SinkExt, StreamExt};
use library_gateway::router;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::{self, Message, client::IntoClientRequest, http::HeaderValue};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn serve(e: &Env) -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = router(e.gw.clone());
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap()
    });
    addr
}

fn request(
    addr: std::net::SocketAddr,
    token: Option<&str>,
    version: Option<&str>,
) -> tungstenite::http::Request<()> {
    let mut req = format!("ws://{addr}/v1/ws").into_client_request().unwrap();
    if let Some(t) = token {
        req.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {t}")).unwrap(),
        );
    }
    if let Some(v) = version {
        req.headers_mut()
            .insert("x-library-protocol", HeaderValue::from_str(v).unwrap());
    }
    req
}

async fn open(addr: std::net::SocketAddr, token: &str) -> Socket {
    tokio_tungstenite::connect_async(request(addr, Some(token), Some("1")))
        .await
        .unwrap()
        .0
}

async fn rpc(ws: &mut Socket, id: u64, method: &str, params: Value) -> Value {
    ws.send(Message::Text(
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    next_json(ws).await
}

async fn next_json(ws: &mut Socket) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("timed out waiting for the server")
            .expect("socket closed")
            .unwrap()
        {
            Message::Text(t) => return serde_json::from_str(t.as_str()).unwrap(),
            Message::Ping(_) | Message::Pong(_) => {}
            other => panic!("unexpected frame {other:?}"),
        }
    }
}

/// The HTTP status and error code a refused upgrade returns.
async fn refused(
    addr: std::net::SocketAddr,
    token: Option<&str>,
    version: Option<&str>,
) -> (u16, String) {
    match tokio_tungstenite::connect_async(request(addr, token, version)).await {
        Err(tungstenite::Error::Http(resp)) => {
            let body: Value = serde_json::from_slice(resp.body().as_deref().unwrap_or(b"{}"))
                .unwrap_or(Value::Null);
            (
                resp.status().as_u16(),
                body["error"]["data"]["code"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            )
        }
        other => panic!(
            "expected a refused upgrade, got {:?}",
            other.map(|_| "connected")
        ),
    }
}

#[tokio::test]
async fn a_member_connects_and_calls_methods_over_the_socket() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    let mut ws = open(addr, &c.pair.access).await;
    let r = rpc(&mut ws, 1, "session.whoami", json!({})).await;
    assert_eq!(r["id"], 1);
    assert_eq!(r["result"]["user_id"], c.user.0.to_string());
    let w = rpc(&mut ws, 2, "usage.report", json!({})).await;
    assert_eq!(
        w["error"]["data"]["code"], "invalid_params",
        "a write without a key is refused over the wire too"
    );
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_upgrade_is_refused_without_valid_credentials_or_a_matching_version() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    assert_eq!(
        refused(addr, Some(&c.pair.access), None).await,
        (426, "version_mismatch".into())
    );
    assert_eq!(
        refused(addr, Some(&c.pair.access), Some("2")).await,
        (426, "version_mismatch".into())
    );
    assert_eq!(
        refused(addr, Some(&c.pair.access), Some("one")).await,
        (426, "version_mismatch".into())
    );
    assert_eq!(
        refused(addr, None, Some("1")).await,
        (401, "unauthenticated".into())
    );
    assert_eq!(
        refused(addr, Some("v1.garbage.garbage"), Some("1")).await,
        (401, "unauthenticated".into())
    );
    assert_eq!(
        refused(
            addr,
            Some("lrt1_refresh_tokens_are_not_access_tokens"),
            Some("1")
        )
        .await,
        (401, "unauthenticated".into())
    );
    e.clock.advance_ms(16 * 60 * 1000);
    assert_eq!(
        refused(addr, Some(&c.pair.access), Some("1")).await,
        (401, "token_expired".into())
    );
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_revoked_device_cannot_connect() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    sqlx::query("UPDATE devices SET revoked_at = now() WHERE id = $1")
        .bind(c.device.0)
        .execute(&e.db.admin)
        .await
        .unwrap();
    assert_eq!(
        refused(addr, Some(&c.pair.access), Some("1")).await,
        (401, "unauthenticated".into())
    );
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_token_travels_in_a_header_never_in_the_url() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    // A token in the query string is ignored: the connection is refused as unauthenticated.
    let url = format!("ws://{addr}/v1/ws?access_token={}", c.pair.access);
    let mut req = url.into_client_request().unwrap();
    req.headers_mut()
        .insert("x-library-protocol", HeaderValue::from_static("1"));
    match tokio_tungstenite::connect_async(req).await {
        Err(tungstenite::Error::Http(r)) => assert_eq!(r.status().as_u16(), 401),
        _ => panic!("a token in the URL must not authenticate"),
    }
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn notifications_are_pushed_on_the_same_socket() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    let mut ws = open(addr, &c.pair.access).await;
    rpc(&mut ws, 1, "session.whoami", json!({})).await; // the connection is registered once the first message is served
    let allowed = json!({"scope_id": e.fx.a.scopes[0]});
    assert!(rpc(&mut ws, 2, "sync.subscribe", allowed).await["result"].is_object());
    let hub = e.gw.hub();
    assert!(hub.notify(c.device, "sync.delta", json!({"seq": 1})));
    assert!(hub.notify(
        c.device,
        "sync.delta",
        json!({"scope_id": e.fx.b.scopes[0], "seq": 2})
    ));
    assert!(hub.notify(
        c.device,
        "sync.delta",
        json!({ "scope_id": e.fx.a.scopes[0], "seq": 5 })
    ));
    let n = next_json(&mut ws).await;
    assert_eq!(n["method"], "sync.delta");
    assert_eq!(n["params"]["seq"], 5);
    assert!(n.get("id").is_none(), "a notification has no id");
    assert!(
        !e.gw
            .hub()
            .notify(library_core::DeviceId::new(), "sync.delta", json!({})),
        "an unknown device gets nothing"
    );
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn queued_deltas_are_checked_after_the_scope_grant_changes() {
    let e = env().await;
    let c = e.connect(false).await;
    let mut ws = open(serve(&e).await, &c.pair.access).await;
    let [lost, kept] = e.fx.a.scopes;
    for (id, scope) in [(1, lost), (2, kept)] {
        let reply = rpc(&mut ws, id, "sync.subscribe", json!({"scope_id":scope})).await;
        assert!(reply["result"].is_object());
    }
    // Hold the socket in an unrelated RPC. Both pushes are already in its queue
    // when the grant changes. Only draining that queue can refresh its permissions.
    let (reply, ()) = tokio::join!(
        rpc(&mut ws, 3, "plugins.catalog", json!({"pause":true})),
        async {
            tokio::time::timeout(Duration::from_secs(5), e.handler.entered.notified())
                .await
                .unwrap();
            for scope in [lost, kept] {
                assert!(
                    e.gw.hub()
                        .notify(c.device, "sync.delta", json!({"scope_id":scope}))
                );
            }
            let removed = sqlx::query(
                "DELETE FROM scope_members WHERE tenant_id=$1 AND user_id=$2 AND scope_id=$3",
            )
            .bind(c.tenant.0)
            .bind(c.user.0)
            .bind(lost)
            .execute(&e.db.admin)
            .await
            .unwrap();
            assert_eq!(removed.rows_affected(), 1);
            e.handler.resume.notify_one();
        },
    );
    assert!(reply["result"].is_object());
    let mut notices = Vec::new();
    for _ in 0..2 {
        let event = next_json(&mut ws).await;
        notices.push((event["method"].clone(), event["params"]["scope_id"].clone()));
    }
    assert!(notices.contains(&(json!("scope.revoked"), json!(lost))));
    assert!(notices.contains(&(json!("sync.delta"), json!(kept))));
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn failed_subscriptions_leave_only_previously_active_interests() {
    let e = env().await;
    let c = e.connect(false).await;
    let mut ws = open(serve(&e).await, &c.pair.access).await;
    let [active, inactive] = e.fx.a.scopes;
    assert!(
        rpc(&mut ws, 1, "sync.subscribe", json!({"scope_id":active})).await["result"].is_object()
    );
    for (id, scope) in [(2, active), (3, inactive)] {
        let failed = rpc(
            &mut ws,
            id,
            "sync.subscribe",
            json!({"scope_id":scope, "fail":"permanent"}),
        )
        .await;
        assert_eq!(failed["error"]["data"]["code"], "not_found");
    }
    let hub = e.gw.hub();
    for scope in [inactive, active] {
        assert!(hub.notify(c.device, "sync.delta", json!({"scope_id":scope})));
    }
    let delivered = next_json(&mut ws).await;
    assert_eq!(delivered["method"], "sync.delta");
    assert_eq!(delivered["params"]["scope_id"], json!(active));
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn an_unavailable_permission_lookup_withholds_sync_until_it_recovers() {
    let e = env().await;
    let c = e.connect(false).await;
    let mut ws = open(serve(&e).await, &c.pair.access).await;
    let before = rpc(&mut ws, 1, "session.whoami", json!({})).await;
    let params = json!({"scope_id": e.fx.a.scopes[0]});
    assert!(rpc(&mut ws, 4, "sync.subscribe", params.clone()).await["result"].is_object());
    // Disable one resolver read in this disposable database without changing any membership.
    sqlx::query("REVOKE SELECT ON scope_members FROM app_auth")
        .execute(&e.db.owner)
        .await
        .unwrap();
    let refused = rpc(&mut ws, 2, "sync.snapshot", params.clone()).await;
    assert_eq!(refused["error"]["data"]["code"], "internal");
    let hub = e.gw.hub();
    assert!(hub.notify(c.device, "sync.delta", params.clone()));
    assert!(hub.notify(c.device, "task.updated", json!({})));
    assert_eq!(next_json(&mut ws).await["method"], "task.updated");
    sqlx::query("GRANT SELECT ON scope_members TO app_auth")
        .execute(&e.db.owner)
        .await
        .unwrap();
    let after = rpc(&mut ws, 3, "session.whoami", json!({})).await;
    assert_eq!(after["result"]["scopes"], before["result"]["scopes"]);
    assert!(after["result"]["scopes"].is_array());
    assert!(hub.notify(c.device, "sync.delta", params));
    assert_eq!(next_json(&mut ws).await["method"], "sync.delta");
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn a_second_connection_from_the_same_device_replaces_the_first() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    let mut first = open(addr, &c.pair.access).await;
    rpc(&mut first, 1, "session.whoami", json!({})).await;
    let mut second = open(addr, &c.pair.access).await;
    rpc(&mut second, 1, "session.whoami", json!({})).await;
    // The first is told to go away.
    let end = tokio::time::timeout(Duration::from_secs(5), first.next())
        .await
        .unwrap();
    assert!(matches!(
        end,
        Some(Ok(Message::Close(_))) | None | Some(Err(_))
    ));
    // The second keeps working, and the first one's cleanup did not remove its registration.
    assert!(e.gw.hub().notify(c.device, "task.updated", json!({})));
    assert_eq!(next_json(&mut second).await["method"], "task.updated");
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn disconnecting_a_device_closes_its_socket() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    let mut ws = open(addr, &c.pair.access).await;
    rpc(&mut ws, 1, "session.whoami", json!({})).await;
    assert!(e.gw.hub().disconnect(c.device));
    let end = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .unwrap();
    assert!(matches!(
        end,
        Some(Ok(Message::Close(_))) | None | Some(Err(_))
    ));
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn binary_frames_and_oversized_messages_close_the_connection() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    let mut ws = open(addr, &c.pair.access).await;
    ws.send(Message::Binary(vec![1, 2, 3].into()))
        .await
        .unwrap();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None | Some(Err(_))
    ));

    let mut big = open(addr, &c.pair.access).await;
    let huge = json!({ "jsonrpc": "2.0", "id": 1, "method": "plugins.catalog", "params": { "pad": "x".repeat(2 * 1024 * 1024) } }).to_string();
    let _ = big.send(Message::Text(huge.into())).await;
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), big.next())
            .await
            .unwrap(),
        Some(Ok(Message::Close(_))) | None | Some(Err(_))
    ));
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn one_tenants_connection_cannot_see_another_tenants_data() {
    let e = env().await;
    let addr = serve(&e).await;
    let (a, b) = (e.connect(false).await, e.connect(true).await);
    let (mut wa, mut wb) = (
        open(addr, &a.pair.access).await,
        open(addr, &b.pair.access).await,
    );
    let (ra, rb) = (
        rpc(&mut wa, 1, "session.whoami", json!({})).await,
        rpc(&mut wb, 1, "session.whoami", json!({})).await,
    );
    assert_ne!(ra["result"]["tenant_id"], rb["result"]["tenant_id"]);
    let own = e.fx.a.scopes[0].to_string();
    let foreign = rpc(&mut wb, 2, "sync.snapshot", json!({ "scope_id": own })).await;
    assert_eq!(foreign["error"]["data"]["code"], "scope_denied");
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn the_health_endpoint_answers_without_credentials() {
    let e = env().await;
    let addr = serve(&e).await;
    let body = reqwest_free_get(addr, "/healthz").await;
    assert!(body.starts_with("HTTP/1.1 200"), "{body}");
    e.db.drop_db().await.unwrap();
}

/// A bare HTTP GET over TCP, to avoid pulling in an HTTP client for one check.
async fn reqwest_free_get(addr: std::net::SocketAddr, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    out
}

/// `POST /v1/session/refresh` with a raw body; returns the status line's code and the parsed JSON body.
async fn post_refresh(addr: std::net::SocketAddr, body: &str) -> (u16, Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "POST /v1/session/refresh HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    let status = out.split_whitespace().nth(1).unwrap().parse().unwrap();
    let json = out
        .split("\r\n\r\n")
        .nth(1)
        .map(|b| serde_json::from_str(b.trim()).unwrap_or(Value::Null))
        .unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn a_node_that_was_offline_past_the_access_token_can_still_refresh_over_http() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    e.clock.advance_ms(2 * 60 * 60 * 1000); // two hours offline: the access token is long dead
    assert_eq!(
        refused(addr, Some(&c.pair.access), Some("1")).await.1,
        "token_expired"
    );
    let (status, pair) =
        post_refresh(addr, &json!({ "refresh": c.pair.refresh }).to_string()).await;
    assert_eq!(status, 200, "{pair}");
    // The new access token opens the socket again.
    let mut ws = open(addr, pair["access"].as_str().unwrap()).await;
    assert_eq!(
        rpc(&mut ws, 1, "session.whoami", json!({})).await["result"]["user_id"],
        c.user.0.to_string()
    );
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn http_refresh_rotates_and_a_reused_token_ends_the_family() {
    let e = env().await;
    let addr = serve(&e).await;
    let c = e.connect(false).await;
    let (_, first) = post_refresh(addr, &json!({ "refresh": c.pair.refresh }).to_string()).await;
    let newest = first["refresh"].as_str().unwrap().to_string();
    assert_ne!(newest, c.pair.refresh);
    let (status, replay) =
        post_refresh(addr, &json!({ "refresh": c.pair.refresh }).to_string()).await;
    assert_eq!(
        (status, replay["error"]["data"]["code"].as_str()),
        (401, Some("unauthenticated"))
    );
    let (status, after) = post_refresh(addr, &json!({ "refresh": newest }).to_string()).await;
    assert_eq!(
        (status, after["error"]["data"]["code"].as_str()),
        (401, Some("unauthenticated")),
        "the stolen-token family is dead"
    );
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn http_refresh_refuses_bad_input_without_echoing_it() {
    let e = env().await;
    let addr = serve(&e).await;
    for body in [
        "",
        "not json",
        "{}",
        "[]",
        r#"{"refresh": 5}"#,
        &format!(r#"{{"refresh": "{}"}}"#, "x".repeat(5000)),
    ] {
        let (status, _) = post_refresh(addr, body).await;
        assert!(
            matches!(status, 400 | 401 | 413 | 415 | 422),
            "{body:.30} -> {status}"
        );
    }
    let secret = "lrt1_thisIsNotARealTokenButLooksLikeOne123456";
    let (status, resp) = post_refresh(addr, &json!({ "refresh": secret }).to_string()).await;
    assert_eq!(status, 401);
    assert!(
        !resp.to_string().contains(secret),
        "the response must not echo the token: {resp}"
    );
    e.db.drop_db().await.unwrap();
}

#[tokio::test]
async fn http_refresh_is_rate_limited_per_address_and_refusals_cost_the_next_caller_nothing() {
    let e = env().await;
    let addr = serve(&e).await;
    let mut limited = 0;
    for _ in 0..14 {
        let (status, body) = post_refresh(
            addr,
            &json!({ "refresh": "lrt1_guess_guess_guess_guess" }).to_string(),
        )
        .await;
        if status == 429 {
            limited += 1;
            assert_eq!(body["error"]["data"]["retryable"], true);
        }
    }
    assert!(
        limited >= 3,
        "guessing tokens is throttled, got {limited} refusals"
    );
    e.clock.advance_ms(30_000);
    let c = e.connect(false).await;
    let (status, _) = post_refresh(addr, &json!({ "refresh": c.pair.refresh }).to_string()).await;
    assert_eq!(status, 200, "the limit recovers over time");
    e.db.drop_db().await.unwrap();
}
