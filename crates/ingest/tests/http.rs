#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The public endpoints: status codes, size limits, and what reaches the logs.
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use hmac::{Hmac, KeyInit, Mac};
use library_ingest::{EventStore, Ingest, Routes, http::router};
use library_testkit::{TestDb, seed_two_tenants};
use library_vault::{MasterKeys, Vault};
use sha2::Sha256;
use std::{
    io::Write,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;

const SECRET: &[u8] = b"github-app-webhook-secret";
const KEY: &str = "1:0101010101010101010101010101010101010101010101010101010101010101";

#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);
impl Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Buf {
    type Writer = Buf;
    fn make_writer(&'a self) -> Buf {
        self.clone()
    }
}

fn sign(body: &[u8], secret: &[u8]) -> String {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(secret).unwrap();
    m.update(body);
    format!("sha256={}", hex::encode(m.finalize().into_bytes()))
}

async fn app() -> (TestDb, axum::Router) {
    let db = TestDb::new().await.unwrap();
    seed_two_tenants(&db).await.unwrap();
    let vault = Arc::new(Vault::new(
        db.vault.clone(),
        MasterKeys::parse(KEY).unwrap(),
    ));
    let ingest = Ingest::new(
        Routes::new(db.ingest.clone()),
        EventStore::new(db.app.clone()),
        vault,
        Some(SECRET.to_vec()),
    );
    (db, router(Arc::new(ingest)))
}

fn post(uri: &str, headers: &[(&str, String)], body: Vec<u8>) -> Request<Body> {
    let mut r = Request::post(uri);
    for (k, v) in headers {
        r = r.header(*k, v);
    }
    r.body(Body::from(body)).unwrap()
}

async fn status_and_text(app: &axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn every_refusal_looks_the_same_and_logs_nothing_from_the_delivery() {
    let logs = Buf::default();
    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_writer(logs.clone())
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .finish(),
    );
    let (db, app) = app().await;
    let marker = "IGNORE-PREVIOUS-INSTRUCTIONS-marker-8841";
    let body = format!(r#"{{"installation":{{"id":1}},"pull_request":{{"title":"{marker}"}}}}"#)
        .into_bytes();
    let gh = |sig: String| {
        post(
            "/v1/ingest/github",
            &[
                ("x-hub-signature-256", sig),
                ("x-github-delivery", "d1".into()),
                ("x-github-event", "issues".into()),
            ],
            body.clone(),
        )
    };
    let forged = status_and_text(&app, gh(sign(&body, b"wrong"))).await;
    let unsigned = status_and_text(&app, post("/v1/ingest/github", &[], body.clone())).await;
    assert_eq!(forged, (StatusCode::UNAUTHORIZED, "unauthorized".into()));
    assert_eq!(
        forged, unsigned,
        "a missing signature and a wrong one are indistinguishable"
    );
    // A valid delivery nobody claimed is still answered 200 and logged without its content.
    let ok = status_and_text(&app, gh(sign(&body, SECRET))).await;
    assert_eq!(ok.0, StatusCode::OK);
    let text = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("ingest"), "something was logged: {text}");
    assert!(!text.contains(marker), "event text reached the logs");
    assert!(
        !text.contains(&String::from_utf8_lossy(SECRET).to_string()),
        "the secret reached the logs"
    );
    db.drop_db().await.unwrap();
}

#[tokio::test]
async fn bodies_over_the_limit_are_refused_before_being_read_in_full() {
    let (db, app) = app().await;
    let big = vec![b'x'; 1024 * 1024 + 1024];
    let (s, _) = status_and_text(
        &app,
        post(
            "/v1/ingest/github",
            &[("x-hub-signature-256", sign(&big, SECRET))],
            big.clone(),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE);
    let slack_big = vec![b'x'; 300 * 1024];
    let (s, _) = status_and_text(&app, post("/v1/ingest/slack/A1", &[], slack_big)).await;
    assert_eq!(s, StatusCode::PAYLOAD_TOO_LARGE, "Slack's limit is lower");
    db.drop_db().await.unwrap();
}

#[tokio::test]
async fn only_post_is_accepted_and_unknown_routes_do_not_exist() {
    let (db, app) = app().await;
    let res = app
        .clone()
        .oneshot(
            Request::get("/v1/ingest/github")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::METHOD_NOT_ALLOWED);
    let (s, _) = status_and_text(&app, post("/v1/ingest/generic/none", &[], b"{}".to_vec())).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _) = status_and_text(&app, post("/v1/ingest/zendesk/x", &[], b"{}".to_vec())).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    db.drop_db().await.unwrap();
}
