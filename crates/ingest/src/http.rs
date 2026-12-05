//! The public webhook endpoints. Answers carry no detail about why a delivery was refused, and nothing
//! from the body is ever logged.
use crate::service::{Delivery, Ingest, Outcome, Rejection, body_limit};
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}

fn respond(source: &'static str, r: Result<Outcome, Rejection>) -> Response {
    match r {
        Ok(Outcome::Challenge(c)) => (StatusCode::OK, c).into_response(),
        Ok(o) => {
            tracing::debug!(source, outcome = outcome_name(&o), "ingest");
            (StatusCode::OK, "ok").into_response()
        }
        Err(e) => {
            tracing::warn!(source, reason = e.reason(), "ingest refused");
            let status = match e {
                Rejection::Unauthorized => StatusCode::UNAUTHORIZED,
                Rejection::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
                Rejection::Malformed => StatusCode::BAD_REQUEST,
                Rejection::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            };
            (status, e.reason()).into_response()
        }
    }
}

fn outcome_name(o: &Outcome) -> &'static str {
    match o {
        Outcome::Accepted(_) => "accepted",
        Outcome::Duplicate => "duplicate",
        Outcome::Dropped(_) => "dropped",
        Outcome::Unrouted => "unrouted",
        Outcome::Challenge(_) => "challenge",
        Outcome::Control => "control",
    }
}

async fn github(State(s): State<Arc<Ingest>>, h: HeaderMap, body: Bytes) -> Response {
    let d = Delivery {
        headers: &h,
        body: &body,
        now_secs: now_secs(),
    };
    respond("github", s.github(d).await)
}

async fn slack(
    State(s): State<Arc<Ingest>>,
    Path(app): Path<String>,
    h: HeaderMap,
    body: Bytes,
) -> Response {
    let d = Delivery {
        headers: &h,
        body: &body,
        now_secs: now_secs(),
    };
    respond("slack", s.slack(&app, d).await)
}

async fn generic(
    State(s): State<Arc<Ingest>>,
    Path(key): Path<String>,
    h: HeaderMap,
    body: Bytes,
) -> Response {
    let d = Delivery {
        headers: &h,
        body: &body,
        now_secs: now_secs(),
    };
    respond("generic", s.standard("generic", &key, d).await)
}

async fn sep3415(
    State(s): State<Arc<Ingest>>,
    Path(key): Path<String>,
    h: HeaderMap,
    body: Bytes,
) -> Response {
    let d = Delivery {
        headers: &h,
        body: &body,
        now_secs: now_secs(),
    };
    respond("sep3415", s.standard("sep3415", &key, d).await)
}

/// Mounted by the server next to the gateway. The body limit is enforced while reading, so an oversized
/// delivery is refused before it is held in memory.
pub fn router(ingest: Arc<Ingest>) -> Router {
    let big = DefaultBodyLimit::max(body_limit("generic"));
    let small = DefaultBodyLimit::max(body_limit("slack"));
    Router::new()
        .route("/v1/ingest/github", post(github).layer(big))
        .route("/v1/ingest/slack/{app}", post(slack).layer(small))
        .route("/v1/ingest/generic/{key}", post(generic).layer(big))
        .route("/v1/ingest/sep3415/{key}", post(sep3415).layer(big))
        .with_state(ingest)
}
