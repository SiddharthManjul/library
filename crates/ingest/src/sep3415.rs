//! MCP servers that publish events (SEP-3415, extension `io.modelcontextprotocol/events`).
//! Ingest builds the `events/*` requests and reads the answers. The dispatcher, the only crate that
//! calls plugins, carries them (`McpCaller`, `McpStreamer`).
use crate::{
    envelope::{Envelope, strip_nul},
    store::{Appended, EventStore, ingest_ctx},
    subs::{Mode, NEVER, NewEndpoint, NewSub, Sub, Subs},
};
use base64::{Engine, engine::general_purpose};
use library_core::{
    ErrorCode, LibraryError, McpCaller, McpError, McpStreamer, RequestCtx, ScopeId, SecretReader,
    SecretWriter, TenantId,
};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

/// How long we ask a server to keep a webhook subscription before we must renew it.
const SUGGESTED_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// A run that has not reported back after this long is picked up again.
const LEASE_SECS: i64 = 120;
const MAX_FAILURES: i32 = 10;
const MIN_POLL_SECS: i64 = 5;
const MAX_POLL_SECS: i64 = 3600;
/// Events kept from one poll response; a server that sends more gets asked again immediately.
const MAX_EVENTS_PER_POLL: usize = 200;

pub fn to_error(e: McpError) -> LibraryError {
    match e {
        McpError::MethodNotFound => {
            LibraryError::new(ErrorCode::NotFound, "That server does not publish events.")
        }
        McpError::NotFound => LibraryError::new(ErrorCode::NotFound, "That event does not exist."),
        McpError::Forbidden => {
            LibraryError::new(ErrorCode::PermissionDenied, "The server refused access.")
        }
        McpError::Invalid => {
            LibraryError::new(ErrorCode::InvalidParams, "The server rejected the request.")
        }
        McpError::Transient => {
            LibraryError::new(ErrorCode::Unavailable, "The server could not be reached.")
        }
    }
}

fn category(e: McpError) -> &'static str {
    match e {
        McpError::MethodNotFound => "unsupported",
        McpError::NotFound => "not_found",
        McpError::Forbidden => "forbidden",
        McpError::Invalid => "invalid",
        McpError::Transient => "transient",
    }
}

fn iso_to_micros(s: &str) -> Option<i64> {
    let t = OffsetDateTime::parse(s, &Rfc3339).ok()?;
    i64::try_from(t.unix_timestamp_nanos() / 1_000)
        .ok()
        .filter(|m| *m >= 0)
}

fn iso_to_secs(s: &str) -> Option<i64> {
    Some(iso_to_micros(s)? / 1_000_000)
}

/// Event names are used in kinds, so only a plain alphabet gets through.
fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// One `EventOccurrence` as an envelope. `eventId` is the dedupe key, scoped to the connection, so the same
/// upstream event reaching us by webhook, poll and stream is stored once.
pub fn occurrence_to_envelope(
    tenant: TenantId,
    scope: ScopeId,
    connection_id: Uuid,
    occ: &Value,
) -> Option<Envelope> {
    let event_id = occ.get("eventId")?.as_str()?;
    let name = occ.get("name")?.as_str()?;
    if event_id.is_empty() || event_id.len() > 200 || !plain(name) {
        return None;
    }
    let occurred_at = iso_to_micros(occ.get("timestamp")?.as_str()?)?;
    let data = occ.get("data")?.as_object()?.clone();
    let mut payload = Map::new();
    payload.insert("eventId".into(), json!(event_id));
    payload.insert("name".into(), json!(name));
    payload.insert("timestamp".into(), occ["timestamp"].clone());
    payload.insert("data".into(), Value::Object(data));
    let mut payload = Value::Object(payload);
    strip_nul(&mut payload);
    let Value::Object(payload) = payload else {
        return None;
    };
    Some(Envelope {
        tenant_id: tenant,
        scope_id: scope,
        connection_id: Some(connection_id),
        source: "sep3415".into(),
        external_id: format!("{connection_id}:{event_id}"),
        kind: format!("sep3415.{name}"),
        occurred_at,
        payload,
    })
}

/// What a webhook body turned out to be.
#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    Event(Value),
    /// Proof of intent: echo the nonce.
    Verification(String),
    /// Events were skipped; resume from this cursor.
    Gap(String),
    Terminated,
    /// A control type we do not know. Acknowledged and ignored.
    Other,
}

pub fn classify(body: &Value) -> Option<Delivery> {
    match body.get("type") {
        None => Some(Delivery::Event(body.clone())),
        Some(Value::String(t)) => Some(match t.as_str() {
            "verification" => Delivery::Verification(
                body.get("challenge")
                    .and_then(Value::as_str)
                    .filter(|c| c.len() <= 256)?
                    .to_string(),
            ),
            "gap" => Delivery::Gap(body.get("cursor").and_then(Value::as_str)?.to_string()),
            "terminated" => Delivery::Terminated,
            _ => Delivery::Other,
        }),
        Some(_) => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventType {
    pub name: String,
    pub delivery: Vec<String>,
}

pub fn parse_event_types(result: &Value) -> Vec<EventType> {
    result
        .get("events")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let name = e.get("name")?.as_str()?;
                    plain(name).then(|| EventType {
                        name: name.to_string(),
                        delivery: e
                            .get("delivery")
                            .and_then(Value::as_array)
                            .map(|d| {
                                d.iter()
                                    .filter_map(|m| m.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn random_b64(n: usize, url: bool) -> Result<String, LibraryError> {
    let mut buf = vec![0u8; n];
    getrandom::fill(&mut buf).map_err(|_| LibraryError::internal())?;
    Ok(if url {
        general_purpose::URL_SAFE_NO_PAD.encode(buf)
    } else {
        general_purpose::STANDARD.encode(buf)
    })
}

/// When to renew: before the grant runs out, with room to retry a few times.
pub fn renew_at(refresh_before: Option<&str>, now: i64) -> i64 {
    let Some(deadline) = refresh_before.and_then(iso_to_secs) else {
        return if refresh_before.is_none() { NEVER } else { now };
    };
    let margin = ((deadline - now) / 5).max(30);
    (deadline - margin).max(now)
}

pub struct Events {
    pub(crate) subs: Arc<Subs>,
    mcp: Arc<dyn McpCaller>,
    streamer: Option<Arc<dyn McpStreamer>>,
    reader: Arc<dyn SecretReader>,
    writer: Arc<dyn SecretWriter>,
    store: Arc<EventStore>,
    /// Public base URL of this server, for callback URLs (`https://api.library.ide`).
    callback_base: String,
}

impl Events {
    pub fn new(
        subs: Arc<Subs>,
        mcp: Arc<dyn McpCaller>,
        reader: Arc<dyn SecretReader>,
        writer: Arc<dyn SecretWriter>,
        store: Arc<EventStore>,
        callback_base: String,
    ) -> Self {
        Self {
            subs,
            mcp,
            streamer: None,
            reader,
            writer,
            store,
            callback_base,
        }
    }

    pub fn with_streamer(mut self, s: Arc<dyn McpStreamer>) -> Self {
        self.streamer = Some(s);
        self
    }

    /// The event types a connection's server publishes, or `NotFound` when it has no events extension.
    pub async fn list(
        &self,
        ctx: &RequestCtx,
        connection: Uuid,
    ) -> Result<Vec<EventType>, LibraryError> {
        let r = self
            .mcp
            .call(ctx, connection, "events/list", json!({}))
            .await
            .map_err(to_error)?;
        Ok(parse_event_types(&r))
    }

    /// Subscribes to one event type. Webhook delivery is the default when the server offers it.
    pub async fn subscribe(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        connection: Uuid,
        event: &EventType,
        arguments: Value,
        now: i64,
    ) -> Result<Uuid, LibraryError> {
        let mode = ["webhook", "poll", "push"]
            .into_iter()
            .find(|m| event.delivery.iter().any(|d| d == m))
            .ok_or_else(|| {
                LibraryError::new(ErrorCode::InvalidParams, "No supported delivery mode.")
            })?;
        match mode {
            "webhook" => {
                self.subscribe_webhook(ctx, scope, connection, &event.name, arguments, now)
                    .await
            }
            "poll" => {
                self.subs
                    .create(
                        ctx,
                        scope.0,
                        NewSub {
                            connection_id: connection,
                            mode: Mode::Poll,
                            name: event.name.clone(),
                            arguments,
                            callback_key: None,
                            config: json!({}),
                            next_run_at: now,
                        },
                        None,
                    )
                    .await
            }
            _ => {
                if self.streamer.is_none() {
                    return Err(LibraryError::new(
                        ErrorCode::InvalidParams,
                        "Streaming is not available.",
                    ));
                }
                self.subs
                    .create(
                        ctx,
                        scope.0,
                        NewSub {
                            connection_id: connection,
                            mode: Mode::Push,
                            name: event.name.clone(),
                            arguments,
                            callback_key: None,
                            config: json!({}),
                            next_run_at: NEVER,
                        },
                        None,
                    )
                    .await
            }
        }
    }

    async fn subscribe_webhook(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        connection: Uuid,
        name: &str,
        arguments: Value,
        now: i64,
    ) -> Result<Uuid, LibraryError> {
        let route_key = random_b64(24, true)?;
        let secret = format!("whsec_{}", random_b64(32, false)?);
        let secret_id = self.writer.write(ctx, secret.as_bytes()).await?;
        let id = self
            .subs
            .create(
                ctx,
                scope.0,
                NewSub {
                    connection_id: connection,
                    mode: Mode::Webhook,
                    name: name.to_string(),
                    arguments,
                    callback_key: Some(route_key.clone()),
                    config: json!({}),
                    next_run_at: NEVER,
                },
                Some(NewEndpoint {
                    route_key,
                    secret_id,
                }),
            )
            .await?;
        let sub = self
            .subs
            .get(ctx, id)
            .await?
            .ok_or_else(LibraryError::internal)?;
        match self.webhook_call(ctx, &sub, &secret, now).await {
            Ok((cursor, next)) => {
                self.subs
                    .ran(ctx, id, cursor.as_deref(), None, next.max(now))
                    .await?;
                Ok(id)
            }
            Err(e) => {
                // Nothing is left half set up: no endpoint, no subscription.
                self.subs.terminate(ctx, id, "subscribe_failed").await?;
                Err(to_error(e))
            }
        }
    }

    /// `events/subscribe`, used for the first call and for each renewal. Returns the server's cursor and the next renewal time.
    async fn webhook_call(
        &self,
        ctx: &RequestCtx,
        sub: &Sub,
        secret: &str,
        now: i64,
    ) -> Result<(Option<String>, i64), McpError> {
        let key = sub.callback_key.as_deref().ok_or(McpError::Invalid)?;
        let params = json!({
            "name": sub.name,
            "arguments": sub.arguments,
            "delivery": {
                "mode": "webhook",
                "url": format!("{}/v1/ingest/sep3415/{key}", self.callback_base.trim_end_matches('/')),
                "secret": secret,
            },
            "cursor": sub.cursor,
            "maxAgeMs": 300_000,
            "ttlMs": SUGGESTED_TTL_MS,
        });
        let r = self
            .mcp
            .call(ctx, sub.connection_id, "events/subscribe", params)
            .await?;
        let cursor = r.get("cursor").and_then(Value::as_str).map(str::to_string);
        let next = match r.get("refreshBefore") {
            Some(Value::String(s)) => renew_at(Some(s), now),
            Some(Value::Null) | None => NEVER,
            Some(_) => return Err(McpError::Invalid),
        };
        Ok((cursor, next))
    }

    /// Ends a subscription at the server (webhook only) and locally.
    pub async fn unsubscribe(&self, ctx: &RequestCtx, id: Uuid) -> Result<(), LibraryError> {
        let sub = self
            .subs
            .get(ctx, id)
            .await?
            .ok_or_else(|| LibraryError::new(ErrorCode::NotFound, "No such subscription."))?;
        if sub.mode == Mode::Webhook
            && let Some(key) = &sub.callback_key
        {
            let params = json!({
                "name": sub.name,
                "arguments": sub.arguments,
                "delivery": {"url": format!("{}/v1/ingest/sep3415/{key}", self.callback_base.trim_end_matches('/'))},
            });
            match self
                .mcp
                .call(ctx, sub.connection_id, "events/unsubscribe", params)
                .await
            {
                Ok(_) | Err(McpError::NotFound) => {}
                Err(e) => return Err(to_error(e)),
            }
        }
        self.subs.terminate(ctx, id, "unsubscribed").await
    }

    /// Applies what a control envelope says. `Event` bodies are not handled here.
    pub async fn control(
        &self,
        ctx: &RequestCtx,
        key: &str,
        d: &Delivery,
    ) -> Result<(), LibraryError> {
        let Some(sub) = self.subs.by_callback(ctx, key).await? else {
            return Ok(());
        };
        match d {
            Delivery::Gap(cursor) => {
                self.subs
                    .ran(ctx, sub.id, Some(cursor), None, sub.next_run_at)
                    .await
            }
            Delivery::Terminated => {
                self.subs
                    .terminate(ctx, sub.id, "terminated_by_server")
                    .await
            }
            _ => Ok(()),
        }
    }

    /// Appends each occurrence once. Returns how many were new.
    async fn append_all(&self, sub: &Sub, occurrences: &[Value]) -> Result<usize, LibraryError> {
        let ctx = ingest_ctx(TenantId(sub.tenant_id), ScopeId(sub.scope_id));
        let mut fresh = 0;
        for occ in occurrences.iter().take(MAX_EVENTS_PER_POLL) {
            // A malformed occurrence is skipped, not fatal: the rest of the batch still counts.
            let Some(env) = occurrence_to_envelope(
                TenantId(sub.tenant_id),
                ScopeId(sub.scope_id),
                sub.connection_id,
                occ,
            ) else {
                continue;
            };
            if let Appended::New(_) = self.store.append(&ctx, &env).await? {
                fresh += 1;
            }
        }
        Ok(fresh)
    }

    /// Runs everything due at `now`: renewals, polls and list diffs. Returns how many subscriptions ran.
    pub async fn run_due(&self, now: i64) -> Result<usize, LibraryError> {
        let mut ran = 0;
        for (id, tenant, scope) in self.subs.due(now, 100).await? {
            let ctx = ingest_ctx(TenantId(tenant), ScopeId(scope));
            let Some(sub) = self.subs.claim(&ctx, id, now, LEASE_SECS).await? else {
                continue; // another replica has it
            };
            ran += 1;
            if let Err(e) = self.run_one(&ctx, &sub, now).await {
                tracing::warn!(mode = sub.mode.as_str(), code = ?e.code, "event subscription run failed");
            }
        }
        Ok(ran)
    }

    async fn run_one(&self, ctx: &RequestCtx, sub: &Sub, now: i64) -> Result<(), LibraryError> {
        let outcome = match sub.mode {
            Mode::Webhook => self.renew(ctx, sub, now).await,
            Mode::Poll => self.poll(ctx, sub, now).await,
            Mode::Diff => crate::diff::run(self, ctx, sub, now).await,
            Mode::Push => Ok(()),
        };
        match outcome {
            Ok(()) => Ok(()),
            Err(e @ (McpError::Forbidden | McpError::NotFound | McpError::MethodNotFound)) => {
                self.subs.terminate(ctx, sub.id, category(e)).await
            }
            Err(e) => {
                self.subs
                    .failed(ctx, sub.id, category(e), now, MAX_FAILURES)
                    .await
            }
        }
    }

    async fn renew(&self, ctx: &RequestCtx, sub: &Sub, now: i64) -> Result<(), McpError> {
        let endpoint_secret = self
            .endpoint_secret(ctx, sub)
            .await
            .map_err(|_| McpError::Transient)?;
        let secret = String::from_utf8_lossy(&endpoint_secret).into_owned();
        let (cursor, next) = self.webhook_call(ctx, sub, &secret, now).await?;
        self.subs
            .ran(ctx, sub.id, cursor.as_deref(), None, next.max(now))
            .await
            .map_err(|_| McpError::Transient)
    }

    /// The signing secret of a subscription's endpoint, through the vault.
    async fn endpoint_secret(
        &self,
        ctx: &RequestCtx,
        sub: &Sub,
    ) -> Result<zeroize::Zeroizing<Vec<u8>>, LibraryError> {
        let key = sub
            .callback_key
            .as_deref()
            .ok_or_else(LibraryError::internal)?;
        let secret_id = self.subs.secret_for(ctx, key).await?;
        self.reader.read(ctx, secret_id).await
    }

    async fn poll(&self, ctx: &RequestCtx, sub: &Sub, now: i64) -> Result<(), McpError> {
        let params = json!({"name": sub.name, "arguments": sub.arguments, "cursor": sub.cursor, "maxAgeMs": 300_000});
        let r = self
            .mcp
            .call(ctx, sub.connection_id, "events/poll", params)
            .await?;
        let events = r
            .get("events")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.append_all(sub, &events)
            .await
            .map_err(|_| McpError::Transient)?;
        let cursor = r.get("cursor").and_then(Value::as_str);
        let more = r.get("hasMore").and_then(Value::as_bool).unwrap_or(false);
        let wait = r
            .get("nextPollMs")
            .and_then(Value::as_i64)
            .map_or(30, |ms| (ms / 1000).clamp(MIN_POLL_SECS, MAX_POLL_SECS));
        let next = if more { now } else { now.saturating_add(wait) };
        // The cursor moves only after the events it covers are stored, so a crash replays rather than skips.
        self.subs
            .ran(ctx, sub.id, cursor, None, next)
            .await
            .map_err(|_| McpError::Transient)
    }

    /// Reads one open `events/stream` until it ends or `max_events` have been seen, storing each event.
    /// Returns the number of new events. The caller reopens it from the stored cursor.
    pub async fn drain_stream(
        &self,
        ctx: &RequestCtx,
        id: Uuid,
        max_events: usize,
    ) -> Result<usize, LibraryError> {
        let sub = self
            .subs
            .get(ctx, id)
            .await?
            .ok_or_else(|| LibraryError::new(ErrorCode::NotFound, "No such subscription."))?;
        let streamer = self.streamer.as_ref().ok_or_else(|| {
            LibraryError::new(ErrorCode::InvalidParams, "Streaming is not available.")
        })?;
        let params = json!({"name": sub.name, "arguments": sub.arguments, "cursor": sub.cursor, "maxAgeMs": 300_000});
        let mut stream = streamer
            .open(ctx, sub.connection_id, "events/stream", params)
            .await
            .map_err(to_error)?;
        let (mut seen, mut fresh, mut cursor) = (0usize, 0usize, sub.cursor.clone());
        while seen < max_events {
            let Some(msg) = stream.next().await else {
                break;
            };
            let method = msg
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let params = msg.get("params").cloned().unwrap_or(Value::Null);
            match method {
                "notifications/events/event" => {
                    seen += 1;
                    fresh += self.append_all(&sub, std::slice::from_ref(&params)).await?;
                    if let Some(c) = params.get("cursor").and_then(Value::as_str) {
                        cursor = Some(c.to_string());
                    }
                }
                "notifications/events/active" | "notifications/events/heartbeat" => {
                    if let Some(c) = params.get("cursor").and_then(Value::as_str) {
                        cursor = Some(c.to_string());
                    }
                }
                "notifications/events/terminated" => {
                    self.subs.terminate(ctx, id, "terminated_by_server").await?;
                    return Ok(fresh);
                }
                _ => {}
            }
        }
        self.subs
            .ran(ctx, id, cursor.as_deref(), None, NEVER)
            .await?;
        Ok(fresh)
    }

    /// Used by the diff runner.
    pub(crate) async fn call_mcp(
        &self,
        ctx: &RequestCtx,
        connection: Uuid,
        method: &str,
        params: Value,
    ) -> Result<Value, McpError> {
        self.mcp.call(ctx, connection, method, params).await
    }

    pub(crate) async fn store_event(
        &self,
        ctx: &RequestCtx,
        env: &Envelope,
    ) -> Result<Appended, LibraryError> {
        self.store.append(ctx, env).await
    }
}
