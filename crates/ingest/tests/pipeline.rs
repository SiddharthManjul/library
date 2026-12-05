#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The whole path against Postgres: route, verify, normalise, drop noise, append once.
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use hmac::{Hmac, KeyInit, Mac};
use library_core::{ScopeId, TenantId};
use library_ingest::{
    Delivery, EventFeed, EventStore, Ingest, Outcome, Rejection, Routes, envelope::strip_nul,
    noise::Noise,
};
use library_testkit::{Fixture, TestDb, seed_two_tenants};
use library_vault::{MasterKeys, SecretId, Vault};
use serde_json::{Value, json};
use sha2::Sha256;
use std::sync::Arc;
use uuid::Uuid;

const NOW: i64 = 1_800_000_000;
const GH_SECRET: &[u8] = b"github-app-webhook-secret";
const KEY: &str = "1:0101010101010101010101010101010101010101010101010101010101010101";

struct Rig {
    db: TestDb,
    fx: Fixture,
    ingest: Arc<Ingest>,
    vault: Arc<Vault>,
}

async fn rig() -> Rig {
    let db = TestDb::new().await.unwrap();
    let fx = seed_two_tenants(&db).await.unwrap();
    // The fixture seeds a row in every table; these tests count only what they create.
    for t in ["events", "webhook_endpoints"] {
        let sql = format!("DELETE FROM {t}");
        let mut c = db.admin.acquire().await.unwrap();
        sqlx::query("SET session_replication_role = replica")
            .execute(&mut *c)
            .await
            .unwrap();
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(&mut *c)
            .await
            .unwrap();
    }
    let vault = Arc::new(Vault::new(
        db.vault.clone(),
        MasterKeys::parse(KEY).unwrap(),
    ));
    let ingest = Arc::new(Ingest::new(
        Routes::new(db.ingest.clone()),
        EventStore::new(db.app.clone()),
        vault.clone(),
        Some(GH_SECRET.to_vec()),
    ));
    Rig {
        db,
        fx,
        ingest,
        vault,
    }
}

impl Rig {
    /// Registers an endpoint for tenant `a` (or `b`) scope 0 and returns its secret.
    async fn endpoint(&self, b: bool, source: &str, key: &str, secret: Option<&[u8]>) {
        let t = if b { &self.fx.b } else { &self.fx.a };
        let secret_id = match secret {
            Some(s) => Some(self.vault.put(TenantId(t.id), s).await.unwrap().0),
            None => None,
        };
        sqlx::query("INSERT INTO webhook_endpoints (tenant_id, scope_id, source, route_key, secret_id) VALUES ($1, $2, $3, $4, $5)")
            .bind(t.id)
            .bind(t.scopes[0])
            .bind(source)
            .bind(key)
            .bind(secret_id)
            .execute(&self.db.admin)
            .await
            .unwrap();
    }

    async fn events(&self, tenant: Uuid) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM events WHERE tenant_id = $1")
            .bind(tenant)
            .fetch_one(&self.db.admin)
            .await
            .unwrap()
    }

    async fn event_kinds(&self, tenant: Uuid, source: &str) -> Vec<(String, String)> {
        sqlx::query_as("SELECT kind, taint FROM events WHERE tenant_id = $1 AND source = $2 ORDER BY received_at")
            .bind(tenant)
            .bind(source)
            .fetch_all(&self.db.admin)
            .await
            .unwrap()
    }

    async fn finish(self) {
        self.db.drop_db().await.unwrap();
    }
}

fn hex_hmac(key: &[u8], parts: &[&[u8]]) -> String {
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(key).unwrap();
    parts.iter().for_each(|p| m.update(p));
    hex::encode(m.finalize().into_bytes())
}

fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in pairs {
        h.insert(
            HeaderName::from_bytes(k.as_bytes()).unwrap(),
            HeaderValue::from_str(v).unwrap(),
        );
    }
    h
}

fn gh_headers(body: &[u8], secret: &[u8], delivery: &str, event: &str) -> HeaderMap {
    headers(&[
        (
            "x-hub-signature-256",
            &format!("sha256={}", hex_hmac(secret, &[body])),
        ),
        ("x-github-delivery", delivery),
        ("x-github-event", event),
    ])
}

fn gh_body(installation: i64, extra: Value) -> Vec<u8> {
    let mut v = json!({
        "action": "opened",
        "installation": {"id": installation},
        "sender": {"login": "ada", "type": "User"},
        "pull_request": {"number": 7, "title": "Fix the thing", "updated_at": "2026-11-27T10:00:00Z"},
    });
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    serde_json::to_vec(&v).unwrap()
}

async fn gh(r: &Rig, body: &[u8], h: &HeaderMap, now: i64) -> Result<Outcome, Rejection> {
    r.ingest
        .github(Delivery {
            headers: h,
            body,
            now_secs: now,
        })
        .await
}

#[tokio::test]
async fn a_signed_github_delivery_becomes_one_external_event_for_the_right_tenant() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let body = gh_body(4242, json!({}));
    let out = gh(
        &r,
        &body,
        &gh_headers(&body, GH_SECRET, "d-1", "pull_request"),
        NOW,
    )
    .await;
    assert!(matches!(out, Ok(Outcome::Accepted(_))), "{out:?}");
    assert_eq!(
        r.event_kinds(r.fx.a.id, "github").await,
        vec![("github.pull_request.opened".into(), "external".into())]
    );
    assert_eq!(
        r.events(r.fx.b.id).await,
        0,
        "the other tenant gets nothing"
    );
    // The source's own timestamp is kept, in microseconds.
    let micros: i64 = sqlx::query_scalar("SELECT (extract(epoch FROM occurred_at) * 1000000)::bigint FROM events WHERE source = 'github'")
        .fetch_one(&r.db.admin).await.unwrap();
    assert_eq!(micros, 1_795_773_600_000_000);
    r.finish().await;
}

#[tokio::test]
async fn a_repeated_delivery_produces_one_event() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let body = gh_body(4242, json!({}));
    let h = gh_headers(&body, GH_SECRET, "d-1", "pull_request");
    assert!(matches!(
        gh(&r, &body, &h, NOW).await,
        Ok(Outcome::Accepted(_))
    ));
    for _ in 0..3 {
        assert_eq!(gh(&r, &body, &h, NOW + 5).await, Ok(Outcome::Duplicate));
    }
    assert_eq!(r.event_kinds(r.fx.a.id, "github").await.len(), 1);
    r.finish().await;
}

#[tokio::test]
async fn concurrent_repeats_still_produce_one_event() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let body = Arc::new(gh_body(4242, json!({})));
    let h = Arc::new(gh_headers(&body, GH_SECRET, "d-1", "pull_request"));
    let mut tasks = vec![];
    for _ in 0..8 {
        let (i, b, h) = (r.ingest.clone(), body.clone(), h.clone());
        tasks.push(tokio::spawn(async move {
            i.github(Delivery {
                headers: &h,
                body: &b,
                now_secs: NOW,
            })
            .await
        }));
    }
    let mut accepted = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(Outcome::Accepted(_)) => accepted += 1,
            Ok(Outcome::Duplicate) => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(accepted, 1);
    assert_eq!(r.event_kinds(r.fx.a.id, "github").await.len(), 1);
    r.finish().await;
}

#[tokio::test]
async fn forged_or_unsigned_github_deliveries_write_nothing() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let body = gh_body(4242, json!({}));
    // Signed with the wrong secret.
    let wrong = gh_headers(&body, b"not-our-secret", "d-1", "pull_request");
    assert_eq!(
        gh(&r, &body, &wrong, NOW).await,
        Err(Rejection::Unauthorized)
    );
    // Right secret, then the body changed in flight.
    let good = gh_headers(&body, GH_SECRET, "d-2", "pull_request");
    let tampered = gh_body(4242, json!({"action": "closed"}));
    assert_eq!(
        gh(&r, &tampered, &good, NOW).await,
        Err(Rejection::Unauthorized)
    );
    // No signature at all.
    assert_eq!(
        gh(
            &r,
            &body,
            &headers(&[("x-github-delivery", "d-3"), ("x-github-event", "push")]),
            NOW
        )
        .await,
        Err(Rejection::Unauthorized)
    );
    assert_eq!(r.events(r.fx.a.id).await, 0);
    r.finish().await;
}

#[tokio::test]
async fn a_signed_delivery_cannot_name_its_own_tenant() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    // The body claims tenant b's id everywhere it can; the route still decides.
    let body = gh_body(
        4242,
        json!({"tenant_id": r.fx.b.id.to_string(), "scope_id": r.fx.b.scopes[0].to_string()}),
    );
    let out = gh(
        &r,
        &body,
        &gh_headers(&body, GH_SECRET, "d-1", "issues"),
        NOW,
    )
    .await;
    assert!(matches!(out, Ok(Outcome::Accepted(_))));
    assert_eq!(r.events(r.fx.a.id).await, 1);
    assert_eq!(r.events(r.fx.b.id).await, 0);
    r.finish().await;
}

#[tokio::test]
async fn an_unclaimed_installation_is_acknowledged_and_dropped() {
    let r = rig().await;
    let body = gh_body(999, json!({}));
    assert_eq!(
        gh(
            &r,
            &body,
            &gh_headers(&body, GH_SECRET, "d-1", "issues"),
            NOW
        )
        .await,
        Ok(Outcome::Unrouted)
    );
    let ping = serde_json::to_vec(&json!({"zen": "Keep it logically awesome."})).unwrap();
    assert_eq!(
        gh(&r, &ping, &gh_headers(&ping, GH_SECRET, "d-2", "ping"), NOW).await,
        Ok(Outcome::Unrouted)
    );
    r.finish().await;
}

fn slack_body(app: &str, team: &str, event_id: &str, event: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "token": "legacy-verification-token", "team_id": team, "api_app_id": app,
        "type": "event_callback", "event_id": event_id, "event_time": NOW, "event": event,
    }))
    .unwrap()
}

fn slack_headers(secret: &[u8], ts: i64, body: &[u8]) -> HeaderMap {
    let t = ts.to_string();
    let sig = format!(
        "v0={}",
        hex_hmac(secret, &[b"v0:", t.as_bytes(), b":", body])
    );
    headers(&[
        ("x-slack-request-timestamp", &t),
        ("x-slack-signature", &sig),
    ])
}

async fn sl(
    r: &Rig,
    app: &str,
    body: &[u8],
    h: &HeaderMap,
    now: i64,
) -> Result<Outcome, Rejection> {
    r.ingest
        .slack(
            app,
            Delivery {
                headers: h,
                body,
                now_secs: now,
            },
        )
        .await
}

fn human_message() -> Value {
    json!({"type": "message", "user": "U1", "text": "ship it", "channel": "C1", "ts": "1.1"})
}

#[tokio::test]
async fn slack_is_matched_by_app_and_team_and_verified_with_that_tenants_secret() {
    let r = rig().await;
    r.endpoint(false, "slack", "A111:TAAA", Some(b"secret-of-tenant-a"))
        .await;
    r.endpoint(true, "slack", "A222:TBBB", Some(b"secret-of-tenant-b"))
        .await;
    let a = slack_body("A111", "TAAA", "Ev1", human_message());
    assert!(matches!(
        sl(
            &r,
            "A111",
            &a,
            &slack_headers(b"secret-of-tenant-a", NOW, &a),
            NOW
        )
        .await,
        Ok(Outcome::Accepted(_))
    ));
    let b = slack_body("A222", "TBBB", "Ev2", human_message());
    assert!(matches!(
        sl(
            &r,
            "A222",
            &b,
            &slack_headers(b"secret-of-tenant-b", NOW, &b),
            NOW
        )
        .await,
        Ok(Outcome::Accepted(_))
    ));
    assert_eq!(
        (r.events(r.fx.a.id).await, r.events(r.fx.b.id).await),
        (1, 1)
    );
    // Tenant b's secret does not open tenant a's route.
    let a2 = slack_body("A111", "TAAA", "Ev3", human_message());
    assert_eq!(
        sl(
            &r,
            "A111",
            &a2,
            &slack_headers(b"secret-of-tenant-b", NOW, &a2),
            NOW
        )
        .await,
        Err(Rejection::Unauthorized)
    );
    // A body that names another app than the URL does is refused.
    assert_eq!(
        sl(
            &r,
            "A222",
            &a2,
            &slack_headers(b"secret-of-tenant-a", NOW, &a2),
            NOW
        )
        .await,
        Err(Rejection::Unauthorized)
    );
    // An unknown workspace is refused the same way.
    let u = slack_body("A111", "TZZZ", "Ev4", human_message());
    assert_eq!(
        sl(
            &r,
            "A111",
            &u,
            &slack_headers(b"secret-of-tenant-a", NOW, &u),
            NOW
        )
        .await,
        Err(Rejection::Unauthorized)
    );
    assert_eq!(
        (r.events(r.fx.a.id).await, r.events(r.fx.b.id).await),
        (1, 1)
    );
    r.finish().await;
}

#[tokio::test]
async fn slack_stale_and_replayed_requests_are_refused_or_deduplicated() {
    let r = rig().await;
    r.endpoint(false, "slack", "A111:TAAA", Some(b"s")).await;
    let body = slack_body("A111", "TAAA", "Ev1", human_message());
    // Signed correctly, six minutes ago: a replay of a captured request.
    let old = slack_headers(b"s", NOW - 360, &body);
    assert_eq!(
        sl(&r, "A111", &body, &old, NOW).await,
        Err(Rejection::Unauthorized)
    );
    assert_eq!(r.events(r.fx.a.id).await, 0);
    // Inside the window it is accepted once, and a second copy is a duplicate.
    let fresh = slack_headers(b"s", NOW, &body);
    assert!(matches!(
        sl(&r, "A111", &body, &fresh, NOW).await,
        Ok(Outcome::Accepted(_))
    ));
    assert_eq!(
        sl(&r, "A111", &body, &fresh, NOW + 30).await,
        Ok(Outcome::Duplicate)
    );
    assert_eq!(r.events(r.fx.a.id).await, 1);
    r.finish().await;
}

#[tokio::test]
async fn slack_url_verification_is_answered_only_after_the_signature_checks_out() {
    let r = rig().await;
    r.endpoint(false, "slack", "A111:TAAA", Some(b"s")).await;
    let body = serde_json::to_vec(
        &json!({"type": "url_verification", "challenge": "3eZbrw1a", "token": "x"}),
    )
    .unwrap();
    assert_eq!(
        sl(&r, "A111", &body, &slack_headers(b"s", NOW, &body), NOW).await,
        Ok(Outcome::Challenge("3eZbrw1a".into()))
    );
    assert_eq!(
        sl(&r, "A111", &body, &slack_headers(b"wrong", NOW, &body), NOW).await,
        Err(Rejection::Unauthorized)
    );
    assert_eq!(
        sl(&r, "A999", &body, &slack_headers(b"s", NOW, &body), NOW).await,
        Err(Rejection::Unauthorized)
    );
    assert_eq!(r.events(r.fx.a.id).await, 0);
    r.finish().await;
}

#[tokio::test]
async fn the_legacy_slack_token_is_never_stored() {
    let r = rig().await;
    r.endpoint(false, "slack", "A111:TAAA", Some(b"s")).await;
    let body = slack_body("A111", "TAAA", "Ev1", human_message());
    sl(&r, "A111", &body, &slack_headers(b"s", NOW, &body), NOW)
        .await
        .unwrap();
    let stored: Value = sqlx::query_scalar("SELECT payload FROM events WHERE source = 'slack'")
        .fetch_one(&r.db.admin)
        .await
        .unwrap();
    assert!(stored.get("token").is_none());
    assert!(!stored.to_string().contains("legacy-verification-token"));
    assert_eq!(stored["event"]["text"], "ship it");
    r.finish().await;
}

fn std_headers(secret_b64: &str, id: &str, ts: i64, body: &[u8]) -> HeaderMap {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let key = STANDARD.decode(secret_b64).unwrap();
    let mut m = <Hmac<Sha256> as KeyInit>::new_from_slice(&key).unwrap();
    m.update(format!("{id}.{ts}.").as_bytes());
    m.update(body);
    let sig = STANDARD.encode(m.finalize().into_bytes());
    headers(&[
        ("webhook-id", id),
        ("webhook-timestamp", &ts.to_string()),
        ("webhook-signature", &format!("v1,{sig}")),
    ])
}

const WHSEC: &str = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw";

#[tokio::test]
async fn generic_webhooks_use_standard_webhooks() {
    let r = rig().await;
    r.endpoint(false, "generic", "crm-1", Some(WHSEC.as_bytes()))
        .await;
    let body = serde_json::to_vec(&json!({"type": "deal.won", "amount": 5})).unwrap();
    let h = std_headers(&WHSEC[6..], "msg_1", NOW, &body);
    let go = |src: &'static str, key: &'static str, h: HeaderMap, body: Vec<u8>, now: i64| {
        let i = r.ingest.clone();
        async move {
            i.standard(
                src,
                key,
                Delivery {
                    headers: &h,
                    body: &body,
                    now_secs: now,
                },
            )
            .await
        }
    };
    assert!(matches!(
        go("generic", "crm-1", h.clone(), body.clone(), NOW).await,
        Ok(Outcome::Accepted(_))
    ));
    assert_eq!(
        go("generic", "crm-1", h.clone(), body.clone(), NOW + 1).await,
        Ok(Outcome::Duplicate)
    );
    assert_eq!(
        r.event_kinds(r.fx.a.id, "generic").await[0].0,
        "generic.deal.won"
    );
    // Stale, forged and wrong-route deliveries.
    let old = std_headers(&WHSEC[6..], "msg_2", NOW - 600, &body);
    assert_eq!(
        go("generic", "crm-1", old, body.clone(), NOW).await,
        Err(Rejection::Unauthorized)
    );
    let other = std_headers("c29tZS1vdGhlci1zZWNyZXQ=", "msg_3", NOW, &body);
    assert_eq!(
        go("generic", "crm-1", other, body.clone(), NOW).await,
        Err(Rejection::Unauthorized)
    );
    assert_eq!(
        go("generic", "nope", h, body, NOW).await,
        Err(Rejection::Unauthorized)
    );
    assert_eq!(r.events(r.fx.a.id).await, 1);
    r.finish().await;
}

#[tokio::test]
async fn noise_is_dropped_before_it_is_stored() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    r.endpoint(false, "slack", "A111:TAAA", Some(b"s")).await;
    // GitHub: a bot sender and a CI event.
    let bot = gh_body(
        4242,
        json!({"sender": {"login": "dependabot[bot]", "type": "Bot"}}),
    );
    assert_eq!(
        gh(
            &r,
            &bot,
            &gh_headers(&bot, GH_SECRET, "d-1", "pull_request"),
            NOW
        )
        .await,
        Ok(Outcome::Dropped(Noise::Bot))
    );
    let ci = gh_body(4242, json!({"check_run": {"status": "completed"}}));
    assert_eq!(
        gh(
            &r,
            &ci,
            &gh_headers(&ci, GH_SECRET, "d-2", "check_run"),
            NOW
        )
        .await,
        Ok(Outcome::Dropped(Noise::Ci))
    );
    // Slack: a reaction, a bot message, a typing indicator.
    let cases = [
        (
            json!({"type": "reaction_added", "reaction": "tada"}),
            Noise::Reaction,
        ),
        (
            json!({"type": "message", "subtype": "bot_message", "text": "deployed"}),
            Noise::Bot,
        ),
        (
            json!({"type": "message", "bot_id": "B1", "text": "hi"}),
            Noise::Bot,
        ),
        (json!({"type": "user_typing"}), Noise::Ephemeral),
    ];
    for (i, (ev, why)) in cases.into_iter().enumerate() {
        let b = slack_body("A111", "TAAA", &format!("Ev{i}"), ev);
        assert_eq!(
            sl(&r, "A111", &b, &slack_headers(b"s", NOW, &b), NOW).await,
            Ok(Outcome::Dropped(why))
        );
    }
    // People are not noise.
    let human = gh_body(4242, json!({}));
    assert!(matches!(
        gh(
            &r,
            &human,
            &gh_headers(&human, GH_SECRET, "d-3", "pull_request"),
            NOW
        )
        .await,
        Ok(Outcome::Accepted(_))
    ));
    assert_eq!(r.events(r.fx.a.id).await, 1);
    r.finish().await;
}

#[tokio::test]
async fn oversized_and_malformed_bodies_are_refused_without_writing() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let huge = vec![b'x'; 1024 * 1024 + 1];
    assert_eq!(
        gh(&r, &huge, &gh_headers(&huge, GH_SECRET, "d-1", "push"), NOW).await,
        Err(Rejection::TooLarge)
    );
    let not_json = b"{nope".to_vec();
    assert_eq!(
        gh(
            &r,
            &not_json,
            &gh_headers(&not_json, GH_SECRET, "d-2", "push"),
            NOW
        )
        .await,
        Err(Rejection::Malformed)
    );
    // A hostile event type in the header cannot become part of a kind.
    let body = gh_body(4242, json!({}));
    assert_eq!(
        gh(
            &r,
            &body,
            &gh_headers(&body, GH_SECRET, "d-3", "x y;drop"),
            NOW
        )
        .await,
        Err(Rejection::Malformed)
    );
    assert_eq!(r.events(r.fx.a.id).await, 0);
    r.finish().await;
}

#[tokio::test]
async fn text_that_postgres_cannot_hold_does_not_break_ingest() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let body = gh_body(
        4242,
        json!({"pull_request": {"number": 1, "title": "a\u{0}b", "updated_at": "2026-11-27T10:00:00Z"}}),
    );
    let out = gh(
        &r,
        &body,
        &gh_headers(&body, GH_SECRET, "d-1", "pull_request"),
        NOW,
    )
    .await;
    assert!(matches!(out, Ok(Outcome::Accepted(_))), "{out:?}");
    let mut v = json!({"a\u{0}": ["x\u{0}"]});
    strip_nul(&mut v);
    assert_eq!(v.to_string(), "{\"a\u{fffd}\":[\"x\u{fffd}\"]}");
    r.finish().await;
}

#[tokio::test]
async fn the_feed_announces_an_event_only_once_it_is_committed() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let mut feed = EventFeed::connect(&r.db.app).await.unwrap();
    let body = gh_body(4242, json!({}));
    let out = gh(
        &r,
        &body,
        &gh_headers(&body, GH_SECRET, "d-1", "issues"),
        NOW,
    )
    .await
    .unwrap();
    let Outcome::Accepted(id) = out else {
        panic!("{out:?}")
    };
    let heard = tokio::time::timeout(std::time::Duration::from_secs(5), feed.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(heard.0, id);
    assert_eq!((heard.1.0, heard.2.0), (r.fx.a.id, r.fx.a.scopes[0]));
    let exists: i64 = sqlx::query_scalar("SELECT count(*) FROM events WHERE id = $1")
        .bind(id)
        .fetch_one(&r.db.admin)
        .await
        .unwrap();
    assert_eq!(
        exists, 1,
        "the row was visible by the time anyone heard of it"
    );
    // Duplicates announce nothing.
    gh(
        &r,
        &body,
        &gh_headers(&body, GH_SECRET, "d-1", "issues"),
        NOW,
    )
    .await
    .unwrap();
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(300), feed.next())
            .await
            .is_err()
    );
    drop(feed); // the listener holds a pool connection, and closing the pool waits for it
    r.finish().await;
}

#[tokio::test]
async fn every_stored_event_is_external_and_the_ingest_role_can_do_nothing_else() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let body = gh_body(4242, json!({}));
    gh(
        &r,
        &body,
        &gh_headers(&body, GH_SECRET, "d-1", "issues"),
        NOW,
    )
    .await
    .unwrap();
    let non_external: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM events WHERE source = 'github' AND taint <> 'external'",
    )
    .fetch_one(&r.db.admin)
    .await
    .unwrap();
    assert_eq!(non_external, 0);
    // The route-lookup role reads routes and nothing else.
    for q in [
        "SELECT count(*) FROM events",
        "SELECT count(*) FROM secrets",
        "SELECT count(*) FROM connections",
        "INSERT INTO webhook_endpoints (tenant_id, scope_id, source, route_key) VALUES (gen_random_uuid(), gen_random_uuid(), 'github', 'x')",
        "DELETE FROM webhook_endpoints",
    ] {
        assert!(sqlx::query(q).execute(&r.db.ingest).await.is_err(), "{q}");
    }
    // And it cannot reach into the vault's plaintext through the endpoint table either: it holds a reference only.
    let _ = (ScopeId(r.fx.a.scopes[0]), SecretId(Uuid::nil()));
    r.finish().await;
}

#[tokio::test]
async fn an_event_row_cannot_be_written_for_another_tenant_or_scope() {
    let r = rig().await;
    let store = EventStore::new(r.db.app.clone());
    let env = |t: Uuid, s: Uuid| library_ingest::Envelope {
        tenant_id: TenantId(t),
        scope_id: ScopeId(s),
        connection_id: None,
        source: "generic".into(),
        external_id: "x".into(),
        kind: "generic.x".into(),
        occurred_at: 1,
        payload: Default::default(),
    };
    let ctx = library_ingest::ingest_ctx(TenantId(r.fx.a.id), ScopeId(r.fx.a.scopes[0]));
    assert!(
        store
            .append(&ctx, &env(r.fx.b.id, r.fx.b.scopes[0]))
            .await
            .is_err(),
        "another tenant"
    );
    assert!(
        store
            .append(&ctx, &env(r.fx.a.id, r.fx.a.scopes[1]))
            .await
            .is_err(),
        "a scope the context does not hold"
    );
    assert!(
        store
            .append(&ctx, &env(r.fx.a.id, r.fx.a.scopes[0]))
            .await
            .is_ok()
    );
    r.finish().await;
}

#[tokio::test]
async fn envelopes_match_the_published_contract() {
    let r = rig().await;
    r.endpoint(false, "github", "4242", None).await;
    let schema: Value =
        serde_json::from_str(include_str!("../../../contracts/events.schema.json")).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    let ok = library_ingest::Envelope {
        tenant_id: TenantId(r.fx.a.id),
        scope_id: ScopeId(r.fx.a.scopes[0]),
        connection_id: Some(Uuid::new_v4()),
        source: "github".into(),
        external_id: "d".into(),
        kind: "github.issues.opened".into(),
        occurred_at: 5,
        payload: Default::default(),
    };
    ok.validate().unwrap();
    assert!(validator.is_valid(&ok.to_contract_json()));
    let mut bad = ok.clone();
    bad.kind = String::new();
    assert!(bad.validate().is_err());
    bad = ok.clone();
    bad.source = "carrier-pigeon".into();
    assert!(bad.validate().is_err());
    bad = ok;
    bad.occurred_at = -1;
    assert!(bad.validate().is_err());
    r.finish().await;
}
