//! GitHub App webhooks into events.
use crate::envelope::{Envelope, strip_nul};
use library_core::{ScopeId, TenantId};
use serde_json::{Map, Value};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// Where each event type keeps its own timestamp, best first.
const TIME_FIELDS: [&str; 8] = [
    "/comment/updated_at",
    "/review/submitted_at",
    "/pull_request/updated_at",
    "/issue/updated_at",
    "/head_commit/timestamp",
    "/release/published_at",
    "/discussion/updated_at",
    "/repository/updated_at",
];

/// The installation the delivery says it is for. Only used after the signature has been checked.
pub fn installation_id(payload: &Value) -> Option<i64> {
    payload.pointer("/installation/id")?.as_i64()
}

fn occurred_at(payload: &Value, now_micros: i64) -> i64 {
    TIME_FIELDS
        .iter()
        .filter_map(|p| payload.pointer(p)?.as_str())
        .filter_map(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
        .find_map(|t| i64::try_from(t.unix_timestamp_nanos() / 1_000).ok())
        .filter(|m| *m >= 0)
        .unwrap_or(now_micros)
}

/// Kinds look like `github.pull_request.opened`. Characters outside a small safe set cannot appear.
fn safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

pub struct Parts<'a> {
    pub tenant: TenantId,
    pub scope: ScopeId,
    pub connection_id: Option<uuid::Uuid>,
    pub delivery_id: &'a str,
    pub event: &'a str,
    pub now_micros: i64,
}

pub fn normalise(p: Parts<'_>, mut payload: Value) -> Option<Envelope> {
    if !safe(p.event) {
        return None;
    }
    let kind = match payload.get("action").and_then(Value::as_str) {
        Some(a) if safe(a) => format!("github.{}.{a}", p.event),
        _ => format!("github.{}", p.event),
    };
    let occurred_at = occurred_at(&payload, p.now_micros);
    strip_nul(&mut payload);
    let Value::Object(map) = payload else {
        return None;
    };
    Some(Envelope {
        tenant_id: p.tenant,
        scope_id: p.scope,
        connection_id: p.connection_id,
        source: "github".into(),
        external_id: p.delivery_id.to_string(),
        kind,
        occurred_at,
        payload: Map::from_iter(map),
    })
}
