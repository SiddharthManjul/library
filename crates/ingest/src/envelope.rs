//! The one shape every adapter produces after it has verified a delivery (`contracts/events.schema.json`).
use library_core::{ErrorCode, LibraryError, ScopeId, TenantId};
use serde_json::{Map, Value};
use uuid::Uuid;

/// Largest payload stored per event. Bigger deliveries are refused at the door, not truncated.
pub const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;

/// `poll` is the diff fallback for MCP servers without events.
pub const SOURCES: [&str; 5] = ["github", "slack", "generic", "sep3415", "poll"];

/// A verified delivery, ready to append. There is no `taint` field because it can only ever be external.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub tenant_id: TenantId,
    pub scope_id: ScopeId,
    pub connection_id: Option<Uuid>,
    pub source: String,
    /// The source's own id for this event; with the tenant and source it is the dedupe key.
    pub external_id: String,
    pub kind: String,
    /// Microseconds since the Unix epoch.
    pub occurred_at: i64,
    pub payload: Map<String, Value>,
}

fn invalid() -> LibraryError {
    LibraryError::new(ErrorCode::InvalidParams, "The event is not valid.")
}

impl Envelope {
    /// Checks the contract's limits. Errors never repeat the event's text.
    pub fn validate(&self) -> Result<(), LibraryError> {
        let ok = SOURCES.contains(&self.source.as_str())
            && (1..=256).contains(&self.external_id.chars().count())
            && (1..=128).contains(&self.kind.chars().count())
            && self.occurred_at >= 0
            && !self.external_id.contains('\0')
            && !self.kind.contains('\0');
        if !ok {
            return Err(invalid());
        }
        let size = serde_json::to_vec(&self.payload)
            .map_err(|_| invalid())?
            .len();
        if size > MAX_PAYLOAD_BYTES {
            return Err(LibraryError::new(
                ErrorCode::PayloadTooLarge,
                "The event is too large.",
            ));
        }
        Ok(())
    }

    /// The envelope as the contract describes it, for schema checks and fixtures.
    pub fn to_contract_json(&self) -> Value {
        let mut v = serde_json::json!({
            "tenant_id": self.tenant_id.0.to_string(),
            "scope_id": self.scope_id.0.to_string(),
            "source": self.source,
            "external_id": self.external_id,
            "kind": self.kind,
            "occurred_at": self.occurred_at,
            "payload": self.payload,
            "taint": "external",
        });
        if let (Some(c), Some(o)) = (self.connection_id, v.as_object_mut()) {
            o.insert("connection_id".into(), Value::String(c.to_string()));
        }
        v
    }
}

/// Postgres refuses a NUL inside JSON text. Replace it so a hostile delivery cannot turn into a 500 loop.
pub fn strip_nul(v: &mut Value) {
    match v {
        Value::String(s) if s.contains('\0') => *s = s.replace('\0', "\u{fffd}"),
        Value::Array(a) => a.iter_mut().for_each(strip_nul),
        Value::Object(o) => {
            if o.keys().any(|k| k.contains('\0')) {
                let old = std::mem::take(o);
                for (k, val) in old {
                    o.insert(k.replace('\0', "\u{fffd}"), val);
                }
            }
            o.values_mut().for_each(strip_nul);
        }
        _ => {}
    }
}
