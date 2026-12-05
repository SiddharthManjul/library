//! Slack Events API deliveries into events.
use crate::envelope::{Envelope, strip_nul};
use library_core::{ScopeId, TenantId};
use serde_json::Value;

/// The app and workspace a delivery claims to come from, as the endpoint key `A123:T456`.
pub fn route_key(payload: &Value) -> Option<(String, String)> {
    let app = payload.get("api_app_id")?.as_str()?;
    let team = payload.get("team_id")?.as_str()?;
    let ok =
        |s: &str| !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphanumeric());
    (ok(app) && ok(team)).then(|| (app.to_string(), format!("{app}:{team}")))
}

pub fn normalise(
    tenant: TenantId,
    scope: ScopeId,
    connection_id: Option<uuid::Uuid>,
    mut payload: Value,
) -> Option<Envelope> {
    if payload.get("type")?.as_str()? != "event_callback" {
        return None;
    }
    let external_id = payload.get("event_id")?.as_str()?.to_string();
    let seconds = payload.get("event_time")?.as_i64()?;
    let ty = payload.pointer("/event/type")?.as_str()?;
    let sub = payload.pointer("/event/subtype").and_then(Value::as_str);
    let ident = |s: &str| {
        !s.is_empty() && s.len() <= 48 && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    if !ident(ty) {
        return None;
    }
    let kind = match sub {
        Some(s) if ident(s) => format!("slack.{ty}.{s}"),
        _ => format!("slack.{ty}"),
    };
    // The legacy verification token is a credential. It never reaches the event log.
    if let Some(o) = payload.as_object_mut() {
        o.remove("token");
    }
    strip_nul(&mut payload);
    let Value::Object(map) = payload else {
        return None;
    };
    Some(Envelope {
        tenant_id: tenant,
        scope_id: scope,
        connection_id,
        source: "slack".into(),
        external_id,
        kind,
        occurred_at: seconds.checked_mul(1_000_000)?,
        payload: map,
    })
}
