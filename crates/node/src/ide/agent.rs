//! A member's coding sessions: Kiro or Grok over ACP, working in the opened project with their own tools.
//!
//! Permission follows the README (Coding agents' own tools): reading and editing files inside the project
//! is allowed without asking; everything else (shell commands, files outside the project, network, deletes)
//! is put to the member as a `permission.requested` notification and waits for `local.permissions.decide`.
//! What the agent says and does reaches the app as `agent.update` notifications. Session text is never logged.
use super::{Events, event, workspace::Workspace};
use crate::providers::{
    Harness, ProviderError,
    acp::{AcpClient, Inbound},
    grok, kiro,
};
use library_core::{ErrorCode, LibraryError};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(60);
/// The longest one turn may run before it is cancelled.
const TURN: Duration = Duration::from_secs(2 * 60 * 60);
/// At most this many coding sessions at once.
const MAX_SESSIONS: usize = 8;
/// Tool output and diffs are cut to this many characters before they reach the app.
const MAX_TEXT: usize = 20_000;
/// The provider list is read again after this long.
const PROVIDERS_TTL: Duration = Duration::from_secs(300);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn err(e: ProviderError) -> LibraryError {
    let code = match e {
        ProviderError::NotInstalled | ProviderError::SignedOut => ErrorCode::Unavailable,
        ProviderError::Rejected => ErrorCode::InvalidParams,
        _ => ErrorCode::Unavailable,
    };
    LibraryError::new(
        code,
        match e {
            ProviderError::NotInstalled => "That CLI is not installed on this computer.",
            ProviderError::SignedOut => "That CLI is not signed in. Sign in to it, then try again.",
            ProviderError::Rejected => "The CLI did not accept that model or setting.",
            ProviderError::Timeout => "The CLI did not answer in time.",
            _ => "The CLI stopped answering.",
        },
    )
}

fn gone() -> LibraryError {
    LibraryError::new(ErrorCode::NotFound, "That agent session has ended.")
}

/// Cuts text to `MAX_TEXT` characters on a character boundary.
fn cut(s: &str) -> String {
    match s.char_indices().nth(MAX_TEXT) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[derive(Default, Clone)]
struct Tool {
    kind: Option<String>,
    paths: Vec<PathBuf>,
}

struct Session {
    client: AcpClient,
    session: String,
    root: Workspace,
    /// Our request id -> the agent's JSON-RPC id, for permission requests waiting on the member.
    pending: Mutex<HashMap<String, Value>>,
    tools: Mutex<HashMap<String, Tool>>,
    busy: AtomicBool,
}

#[derive(Default)]
pub struct Agents {
    next: AtomicU64,
    open: Mutex<HashMap<u64, Arc<Session>>>,
    providers: tokio::sync::Mutex<Option<(Instant, Value)>>,
}

fn harness(name: &str) -> Result<Harness, LibraryError> {
    match name {
        "kiro" => Ok(Harness::KiroAcp),
        "grok" => Ok(Harness::GrokAcp),
        _ => Err(LibraryError::new(
            ErrorCode::InvalidParams,
            "Choose Kiro or Grok.",
        )),
    }
}

/// A path from a tool call: a plain path or a `file://` URL.
fn tool_path(s: &str) -> PathBuf {
    let s = s.strip_prefix("file://").unwrap_or(s);
    // `file:///C:/x` on Windows leaves `/C:/x`.
    let s = if cfg!(windows) && s.len() > 2 && s.as_bytes()[0] == b'/' && s.as_bytes()[2] == b':' {
        &s[1..]
    } else {
        s
    };
    PathBuf::from(s)
}

fn locations(v: &Value) -> Vec<PathBuf> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|l| l.get("path")?.as_str().map(tool_path))
                .collect()
        })
        .unwrap_or_default()
}

/// Tool content for the app: text and diffs only, cut to size.
fn content(v: &Value, root: &Workspace) -> Vec<Value> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| match c.get("type")?.as_str()? {
                    "diff" => Some(json!({
                        "type": "diff",
                        "file": c.get("path").and_then(Value::as_str).and_then(|p| root.relative(&tool_path(p))),
                        "old": c.get("oldText").and_then(Value::as_str).map(cut),
                        "new": c.get("newText").and_then(Value::as_str).map(cut),
                    })),
                    "content" => {
                        let t = c.pointer("/content/text")?.as_str()?;
                        (!t.is_empty()).then(|| json!({"type": "text", "text": cut(t)}))
                    }
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Session {
    fn files(&self, paths: &[PathBuf]) -> Vec<Value> {
        paths
            .iter()
            .map(|p| match self.root.relative(p) {
                Some(r) => json!({"path": r, "inside": true}),
                None => json!({"path": p.to_string_lossy(), "inside": false}),
            })
            .collect()
    }

    /// Turns one ACP update into what the app shows. `None` for updates the app does not need.
    fn translate(&self, id: u64, params: &Value) -> Option<Value> {
        if params.get("sessionId").and_then(Value::as_str) != Some(self.session.as_str()) {
            return None;
        }
        let u = params.get("update")?;
        match u.get("sessionUpdate")?.as_str()? {
            k @ ("agent_message_chunk" | "agent_thought_chunk") => {
                let text = u.pointer("/content/text")?.as_str()?;
                Some(
                    json!({"id": id, "kind": if k == "agent_message_chunk" { "message" } else { "thought" }, "text": text}),
                )
            }
            "tool_call" | "tool_call_update" => {
                let tool_id = u.get("toolCallId")?.as_str()?.to_string();
                let mut tools = lock(&self.tools);
                let t = tools.entry(tool_id.clone()).or_default();
                if let Some(k) = u.get("kind").and_then(Value::as_str) {
                    t.kind = Some(k.to_string());
                }
                let locs = locations(u.get("locations").unwrap_or(&Value::Null));
                if !locs.is_empty() {
                    t.paths = locs;
                }
                let t = t.clone();
                drop(tools);
                Some(json!({
                    "id": id,
                    "kind": "tool",
                    "tool_id": tool_id,
                    "title": u.get("title").and_then(Value::as_str),
                    "tool_kind": t.kind,
                    "status": u.get("status").and_then(Value::as_str),
                    "files": self.files(&t.paths),
                    "content": content(u.get("content").unwrap_or(&Value::Null), &self.root),
                }))
            }
            "plan" => Some(json!({
                "id": id,
                "kind": "plan",
                "entries": u.get("entries").and_then(Value::as_array).map(|a| a.iter().map(|e| json!({
                    "text": e.get("content").and_then(Value::as_str).map(cut),
                    "status": e.get("status").and_then(Value::as_str),
                })).collect::<Vec<_>>()),
            })),
            _ => None,
        }
    }

    /// Answers a permission request at once when the README allows it without asking; otherwise returns
    /// what to ask the member.
    fn permission(&self, id: u64, rpc_id: Value, params: &Value) -> Option<Value> {
        let call = params.get("toolCall").cloned().unwrap_or(Value::Null);
        let tool_id = call
            .get("toolCallId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let known = lock(&self.tools).get(&tool_id).cloned().unwrap_or_default();
        let kind = call
            .get("kind")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or(known.kind);
        let mut paths = locations(call.get("locations").unwrap_or(&Value::Null));
        if paths.is_empty() {
            paths = known.paths;
        }
        let options: Vec<Value> = params
            .get("options")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|o| {
                        Some(json!({
                            "id": o.get("optionId")?.as_str()?,
                            "name": o.get("name").and_then(Value::as_str).unwrap_or("Choose"),
                            "kind": o.get("kind").and_then(Value::as_str),
                        }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let inside = !paths.is_empty() && paths.iter().all(|p| self.root.relative(p).is_some());
        let free = matches!(kind.as_deref(), Some("read" | "edit" | "search")) && inside;
        let allow_once = options
            .iter()
            .find(|o| o["kind"] == "allow_once")
            .and_then(|o| o["id"].as_str());
        let title = call.get("title").and_then(Value::as_str).map(cut);
        if free && let Some(opt) = allow_once {
            self.client.respond(
                rpc_id,
                json!({"outcome": {"outcome": "selected", "optionId": opt}}),
            );
            return Some(event(
                "agent.update",
                json!({"id": id, "kind": "auto_allowed", "tool_id": tool_id, "title": title, "files": self.files(&paths)}),
            ));
        }
        let request_id = uuid::Uuid::new_v4().simple().to_string();
        lock(&self.pending).insert(request_id.clone(), rpc_id);
        let command = call
            .pointer("/rawInput/command")
            .and_then(Value::as_str)
            .map(cut);
        Some(event(
            "permission.requested",
            json!({
                "agent_id": id,
                "request_id": request_id,
                "tool_id": tool_id,
                "title": title,
                "tool_kind": kind,
                "command": command,
                "files": self.files(&paths),
                "options": options,
            }),
        ))
    }

    fn cancel_pending(&self) {
        for (_, rpc_id) in lock(&self.pending).drain() {
            self.client
                .respond(rpc_id, json!({"outcome": {"outcome": "cancelled"}}));
        }
    }
}

/// Reads what the agent sends until it exits, and passes it on.
async fn pump(
    id: u64,
    session: Weak<Session>,
    mut rx: tokio::sync::mpsc::UnboundedReceiver<Inbound>,
    events: Events,
) {
    while let Some(msg) = rx.recv().await {
        let Some(s) = session.upgrade() else { break };
        let out = match msg {
            Inbound::Update(p) => s.translate(id, &p).map(|v| event("agent.update", v)),
            Inbound::Permission { id: rpc_id, params } => s.permission(id, rpc_id, &params),
        };
        if let Some(v) = out
            && events.send(v).is_err()
        {
            break;
        }
    }
    let _ = events.send(event("agent.update", json!({"id": id, "kind": "closed"})));
}

impl Agents {
    /// The CLIs on this computer, whether each is signed in, and the models each offers.
    pub async fn providers(&self, refresh: bool) -> Value {
        let mut cached = self.providers.lock().await;
        if !refresh
            && let Some((at, v)) = cached.as_ref()
            && at.elapsed() < PROVIDERS_TTL
        {
            return v.clone();
        }
        let (k, g) = tokio::join!(kiro::status_with(false), grok::status());
        let v = json!([
            {"harness": "kiro", "name": "Kiro", "status": k, "asks_permission": true},
            {"harness": "grok", "name": "Grok", "status": g, "asks_permission": true},
        ]);
        *cached = Some((Instant::now(), v.clone()));
        v
    }

    /// Starts a coding session in the project.
    pub async fn start(
        &self,
        root: &Workspace,
        which: &str,
        model: Option<&str>,
        effort: Option<&str>,
        events: Events,
    ) -> Result<Value, LibraryError> {
        let h = harness(which)?;
        if lock(&self.open).len() >= MAX_SESSIONS {
            return Err(LibraryError::new(
                ErrorCode::Unavailable,
                "Close an agent session before starting another.",
            ));
        }
        let (bin, args): (_, &[&str]) = match h {
            Harness::KiroAcp => (kiro::binary(), &kiro::ACP_ARGS),
            _ => (grok::binary(), &["agent", "stdio"]),
        };
        let bin = bin.ok_or(err(ProviderError::NotInstalled))?;
        self.start_with(root, h, &bin, args, model, effort, events)
            .await
            .map(|mut v| {
                v["harness"] = json!(which);
                v
            })
    }

    /// [`Agents::start`] with the CLI given (tests drive a scripted agent this way).
    #[allow(clippy::too_many_arguments)]
    pub async fn start_with(
        &self,
        root: &Workspace,
        h: Harness,
        bin: &std::path::Path,
        args: &[&str],
        model: Option<&str>,
        effort: Option<&str>,
        events: Events,
    ) -> Result<Value, LibraryError> {
        if lock(&self.open).len() >= MAX_SESSIONS {
            return Err(LibraryError::new(
                ErrorCode::Unavailable,
                "Close an agent session before starting another.",
            ));
        }
        let (client, rx) = AcpClient::spawn_interactive(bin, args, root.root()).map_err(err)?;
        client.initialize(WAIT).await.map_err(err)?;
        if h == Harness::GrokAcp {
            client
                .authenticate("cached_token", WAIT)
                .await
                .map_err(|e| {
                    err(if e == ProviderError::Rejected {
                        ProviderError::SignedOut
                    } else {
                        e
                    })
                })?;
        }
        let new = client.new_session(root.root(), WAIT).await.map_err(err)?;
        let session =
            crate::providers::acp::session_id(&new).ok_or(err(ProviderError::Protocol))?;
        let effort_option = if h == Harness::KiroAcp {
            "effortLevel"
        } else {
            "reasoning_effort"
        };
        for (config, value) in [("model", model), (effort_option, effort)] {
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                client
                    .set_checked(&session, config, value, WAIT)
                    .await
                    .map_err(err)?;
            }
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        let s = Arc::new(Session {
            client,
            session,
            root: root.clone(),
            pending: Mutex::default(),
            tools: Mutex::default(),
            busy: AtomicBool::new(false),
        });
        tokio::spawn(pump(id, Arc::downgrade(&s), rx, events));
        lock(&self.open).insert(id, s);
        Ok(json!({"id": id, "model": model}))
    }

    fn get(&self, id: u64) -> Result<Arc<Session>, LibraryError> {
        lock(&self.open).get(&id).cloned().ok_or_else(gone)
    }

    /// Sends the member's message. The turn runs on; its end arrives as an `agent.update` of kind `turn_end`.
    pub fn prompt(&self, id: u64, text: &str, events: Events) -> Result<(), LibraryError> {
        let s = self.get(id)?;
        if s.busy.swap(true, Ordering::SeqCst) {
            return Err(LibraryError::new(
                ErrorCode::Conflict,
                "The agent is still working. Stop it or wait for it to finish.",
            ));
        }
        let text = text.to_string();
        tokio::spawn(async move {
            let r = s
                .client
                .request(
                    "session/prompt",
                    json!({"sessionId": s.session, "prompt": [{"type": "text", "text": text}]}),
                    TURN,
                )
                .await;
            s.busy.store(false, Ordering::SeqCst);
            let v = match r {
                Ok(r) => {
                    json!({"id": id, "kind": "turn_end", "stop_reason": r.get("stopReason").and_then(Value::as_str).unwrap_or("end_turn")})
                }
                Err(e) => {
                    json!({"id": id, "kind": "turn_end", "stop_reason": "error", "error": err(e).message})
                }
            };
            let _ = events.send(event("agent.update", v));
        });
        Ok(())
    }

    /// Stops the current turn. Questions still waiting on the member are withdrawn.
    pub fn cancel(&self, id: u64) -> Result<(), LibraryError> {
        let s = self.get(id)?;
        s.cancel_pending();
        s.client
            .notify("session/cancel", json!({"sessionId": s.session}));
        Ok(())
    }

    /// The member's answer to a permission request.
    pub fn decide(&self, id: u64, request_id: &str, option_id: &str) -> Result<(), LibraryError> {
        let s = self.get(id)?;
        let rpc_id = lock(&s.pending).remove(request_id).ok_or_else(|| {
            LibraryError::new(ErrorCode::NotFound, "That request was already answered.")
        })?;
        s.client.respond(
            rpc_id,
            json!({"outcome": {"outcome": "selected", "optionId": option_id}}),
        );
        Ok(())
    }

    /// Ends a session and its CLI.
    pub fn close(&self, id: u64) -> Result<(), LibraryError> {
        let s = lock(&self.open).remove(&id).ok_or_else(gone)?;
        s.cancel_pending();
        s.client.kill();
        Ok(())
    }

    pub fn close_all(&self) {
        let all: Vec<Arc<Session>> = lock(&self.open).drain().map(|(_, s)| s).collect();
        for s in all {
            s.cancel_pending();
            s.client.kill();
        }
    }
}
