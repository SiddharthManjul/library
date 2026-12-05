//! Signed webhooks that follow Standard Webhooks: custom event sources and SEP-3415 servers in webhook mode.
use crate::envelope::{Envelope, strip_nul};
use library_core::{ScopeId, TenantId};
use serde_json::Value;

pub struct Parts<'a> {
    pub source: &'a str,
    pub tenant: TenantId,
    pub scope: ScopeId,
    pub connection_id: Option<uuid::Uuid>,
    pub webhook_id: &'a str,
    pub timestamp_secs: i64,
}

/// `kind` is `{source}.{type}` when the body names a plain type, else `{source}.event`.
pub fn normalise(p: Parts<'_>, mut body: Value) -> Option<Envelope> {
    let ty = body
        .get("type")
        .and_then(Value::as_str)
        .filter(|t| {
            !t.is_empty()
                && t.len() <= 64
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
        })
        .unwrap_or("event");
    let kind = format!("{}.{ty}", p.source);
    strip_nul(&mut body);
    let Value::Object(payload) = body else {
        return None;
    };
    Some(Envelope {
        tenant_id: p.tenant,
        scope_id: p.scope,
        connection_id: p.connection_id,
        source: p.source.to_string(),
        external_id: p.webhook_id.to_string(),
        kind,
        occurred_at: p.timestamp_secs.checked_mul(1_000_000)?,
        payload,
    })
}
