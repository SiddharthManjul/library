//! The fallback for MCP servers without events: list something on a schedule, compare it with the last
//! list, and emit one event for each item that appeared, changed or disappeared.
//!
//! The first run only records what is there (a baseline); it emits nothing, so connecting a tool does
//! not flood the brain with its whole history. The dispatcher must refuse any non-read-only tool call
//! made by this system principal; this module only ever asks to list or read.
use crate::{
    envelope::Envelope,
    sep3415::{Events, to_error},
    store::ingest_ctx,
    subs::{Mode, NewSub, Sub, canonical},
};
use library_core::{ErrorCode, LibraryError, McpError, RequestCtx, ScopeId, TenantId};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use uuid::Uuid;

const MAX_ITEMS: usize = 5000;
const METHODS: [&str; 3] = ["tools/call", "resources/list", "resources/read"];

fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// What to list and how to tell items apart.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffConfig {
    /// `tools/call`, `resources/list` or `resources/read`.
    pub method: String,
    /// Parameters for that method, for example `{"name": "list_issues", "arguments": {}}`.
    pub params: Value,
    /// JSON pointer to the array of items inside the result (`""` when the result is the array).
    pub items: String,
    /// The field of each item that identifies it.
    pub id_field: String,
    /// Label used in event kinds (`poll.<kind>.created`).
    pub kind: String,
    pub every_secs: i64,
}

impl DiffConfig {
    pub fn to_json(&self) -> Value {
        json!({"method": self.method, "params": self.params, "items": self.items, "id": self.id_field, "kind": self.kind, "every_secs": self.every_secs})
    }

    pub fn from_json(v: &Value) -> Option<Self> {
        let method = v.get("method")?.as_str()?.to_string();
        let kind = v.get("kind")?.as_str()?.to_string();
        let id_field = v.get("id")?.as_str()?.to_string();
        let items = v
            .get("items")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let every = v.get("every_secs").and_then(Value::as_i64).unwrap_or(300);
        (METHODS.contains(&method.as_str())
            && plain(&kind)
            && !id_field.is_empty()
            && id_field.len() <= 64
            && (items.is_empty() || items.starts_with('/')))
        .then(|| Self {
            method,
            params: v.get("params").cloned().unwrap_or_else(|| json!({})),
            items,
            id_field,
            kind,
            every_secs: every.clamp(30, 86_400),
        })
    }
}

/// The payload of an MCP result: structured content, else the first text block parsed as JSON, else the result itself.
fn result_body(r: &Value) -> Value {
    if let Some(s) = r.get("structuredContent") {
        return s.clone();
    }
    let text = r
        .pointer("/content/0/text")
        .or_else(|| r.pointer("/contents/0/text"))
        .and_then(Value::as_str);
    text.and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_else(|| r.clone())
}

fn fingerprint(item: &Value) -> String {
    let d = Sha256::digest(canonical(item).as_bytes());
    hex::encode(&d[..8])
}

fn item_id(item: &Value, field: &str) -> Option<String> {
    let id = match item.get(field)? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!id.is_empty() && id.len() <= 100).then_some(id)
}

/// One item that appeared, changed or disappeared.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: String,
    /// `created`, `updated` or `removed`.
    pub change: &'static str,
    pub item: Option<Value>,
    /// Fingerprint of the item as it is now (as it was, for `removed`).
    pub fingerprint: String,
}

/// What a diff produced: the changes to emit and the snapshot to remember.
pub type Diffed = (Vec<Change>, BTreeMap<String, String>);

/// Compares the current items with the remembered ones. The first run (no snapshot yet) reports no changes.
pub fn changes(cfg: &DiffConfig, body: &Value, previous: &Value) -> Result<Diffed, McpError> {
    let list = if cfg.items.is_empty() {
        Some(body)
    } else {
        body.pointer(&cfg.items)
    };
    let arr = list.and_then(Value::as_array).ok_or(McpError::Invalid)?;
    if arr.len() > MAX_ITEMS {
        return Err(McpError::Invalid);
    }
    let mut now_map = BTreeMap::new();
    let mut bodies = BTreeMap::new();
    for item in arr {
        if let Some(id) = item_id(item, &cfg.id_field) {
            now_map.insert(id.clone(), fingerprint(item));
            bodies.insert(id, item.clone());
        }
    }
    let baseline = previous.get("ready") != Some(&Value::Bool(true));
    let prev: BTreeMap<String, String> = previous
        .get("items")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let mut out = vec![];
    if !baseline {
        for (id, fp) in &now_map {
            let change = match prev.get(id) {
                None => "created",
                Some(old) if old != fp => "updated",
                _ => continue,
            };
            out.push(Change {
                id: id.clone(),
                change,
                item: bodies.get(id).cloned(),
                fingerprint: fp.clone(),
            });
        }
        for (id, old) in &prev {
            if !now_map.contains_key(id) {
                out.push(Change {
                    id: id.clone(),
                    change: "removed",
                    item: None,
                    fingerprint: old.clone(),
                });
            }
        }
    }
    Ok((out, now_map))
}
fn envelope(sub: &Sub, cfg: &DiffConfig, c: &Change, now_micros: i64) -> Envelope {
    let (id, change, fp) = (c.id.as_str(), c.change, c.fingerprint.as_str());
    let item = c.item.clone();
    // A version of an item is one event: replaying the same diff yields the same key.
    let external_id = if change == "removed" {
        format!("{}:{}:{id}:removed:{fp}", sub.connection_id, sub.name)
    } else {
        format!("{}:{}:{id}:{fp}", sub.connection_id, sub.name)
    };
    let mut payload = Map::new();
    payload.insert("change".into(), json!(change));
    payload.insert("id".into(), json!(id));
    if let Some(mut item) = item {
        crate::envelope::strip_nul(&mut item);
        payload.insert("item".into(), item);
    }
    Envelope {
        tenant_id: TenantId(sub.tenant_id),
        scope_id: ScopeId(sub.scope_id),
        connection_id: Some(sub.connection_id),
        source: "poll".into(),
        external_id,
        kind: format!("poll.{}.{change}", cfg.kind),
        occurred_at: now_micros,
        payload,
    }
}

pub(crate) async fn run(
    ev: &Events,
    ctx: &RequestCtx,
    sub: &Sub,
    now: i64,
) -> Result<(), McpError> {
    let cfg = DiffConfig::from_json(&sub.config).ok_or(McpError::Invalid)?;
    let result = ev
        .call_mcp(ctx, sub.connection_id, &cfg.method, cfg.params.clone())
        .await?;
    let body = result_body(&result);
    let (events, snapshot) = changes(&cfg, &body, &sub.state)?;
    let ictx = ingest_ctx(TenantId(sub.tenant_id), ScopeId(sub.scope_id));
    for c in events {
        let env = envelope(sub, &cfg, &c, now.saturating_mul(1_000_000));
        match ev.store_event(&ictx, &env).await {
            Ok(_) => {}
            // One oversized or odd item must not stop the rest, or the whole list would never advance.
            Err(e)
                if matches!(
                    e.code,
                    ErrorCode::InvalidParams | ErrorCode::PayloadTooLarge
                ) => {}
            Err(_) => return Err(McpError::Transient),
        }
    }
    // The snapshot moves only after the events are stored, so a crash replays them (and dedupe drops repeats).
    let state = json!({"ready": true, "items": snapshot});
    ev.subs
        .ran(
            ctx,
            sub.id,
            None,
            Some(&state),
            now.saturating_add(cfg.every_secs),
        )
        .await
        .map_err(|_| McpError::Transient)
}

impl Events {
    /// Starts watching a list on a server that has no events. Nothing is emitted until the second run.
    pub async fn add_diff(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        connection: Uuid,
        name: &str,
        cfg: &DiffConfig,
        now: i64,
    ) -> Result<Uuid, LibraryError> {
        if !plain(name) || DiffConfig::from_json(&cfg.to_json()).is_none() {
            return Err(to_error(McpError::Invalid));
        }
        self.subs
            .create(
                ctx,
                scope.0,
                NewSub {
                    connection_id: connection,
                    mode: Mode::Diff,
                    name: name.to_string(),
                    arguments: json!({}),
                    callback_key: None,
                    config: cfg.to_json(),
                    next_run_at: now,
                },
                None,
            )
            .await
    }
}
