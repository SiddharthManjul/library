//! A client for the Agent Client Protocol: JSON-RPC, one message per line, over a child process's stdio.
//! Ported from the shape of T3 Code's ACP runtime (MIT); this one only does what Library needs.
//!
//! Library's client advertises no file or terminal capability. In locked mode it refuses every request the
//! agent makes of it, and records it, so a locked run can tell that its lock did not hold. In interactive mode
//! (a member's coding session) permission requests and session updates go to the caller instead, who asks
//! the member; file and terminal requests are still refused.
use super::ProviderError;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    process::Child,
    sync::{mpsc, oneshot},
    time::timeout,
};

/// The protocol version both Kiro V3 and Grok answer with.
pub const PROTOCOL_VERSION: u64 = 1;
/// The longest a single message line may be. A CLI that sends more is cut off, not buffered.
const MAX_LINE_BYTES: usize = 8 * 1024 * 1024;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, ProviderError>>>>>;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What the agent did that a locked run must never see.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Observed {
    /// `tool_call` updates seen.
    pub tool_calls: u32,
    /// Methods the agent called on the client (permission requests, file or terminal access).
    pub client_requests: Vec<String>,
}

impl Observed {
    /// True when the agent used or asked for anything at all.
    pub fn any(&self) -> bool {
        self.tool_calls > 0 || !self.client_requests.is_empty()
    }
}

/// A `session/update` the client cares about.
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    Message(String),
    ToolCall,
    Other,
}

pub fn parse_update(params: &Value) -> Option<(String, Update)> {
    let session = params.get("sessionId")?.as_str()?.to_string();
    let u = params.get("update")?;
    let kind = u.get("sessionUpdate")?.as_str()?;
    Some((
        session,
        match kind {
            "agent_message_chunk" => match u.pointer("/content/text").and_then(Value::as_str) {
                Some(t) => Update::Message(t.to_string()),
                None => Update::Other,
            },
            "tool_call" => Update::ToolCall,
            _ => Update::Other,
        },
    ))
}

/// What an interactive session hands to its owner.
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    /// A `session/update`'s params, as the agent sent them.
    Update(Value),
    /// `session/request_permission`: answer it with [`AcpClient::respond`] and this id.
    Permission { id: Value, params: Value },
}

/// The outcome of one prompt turn.
#[derive(Debug, Clone, PartialEq)]
pub struct PromptResult {
    pub stop_reason: String,
    /// The agent's message text, chunks joined.
    pub text: String,
    /// The response's `_meta`, where Grok reports usage.
    pub meta: Value,
}

pub struct AcpClient {
    out: mpsc::UnboundedSender<String>,
    pending: Pending,
    next_id: AtomicU64,
    updates: tokio::sync::Mutex<mpsc::UnboundedReceiver<(String, Update)>>,
    observed: Arc<Mutex<Observed>>,
    /// The newest option list the agent announced for each session (`config_option_update`).
    options: Arc<Mutex<HashMap<String, Value>>>,
    child: Mutex<Child>,
}

/// Reads one line, refusing to hold more than `MAX_LINE_BYTES`. `None` at end of input or on an oversized line.
async fn read_line<R: AsyncRead + Unpin>(r: &mut BufReader<R>, buf: &mut Vec<u8>) -> Option<()> {
    buf.clear();
    loop {
        let chunk = r.fill_buf().await.ok()?;
        if chunk.is_empty() {
            return None;
        }
        let (take, done) = match chunk.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (chunk.len(), false),
        };
        if buf.len() + take > MAX_LINE_BYTES {
            return None;
        }
        buf.extend_from_slice(&chunk[..take]);
        r.consume(take);
        if done {
            return Some(());
        }
    }
}

async fn read_loop<R: AsyncRead + Unpin>(
    stdout: R,
    pending: Pending,
    observed: Arc<Mutex<Observed>>,
    options: Arc<Mutex<HashMap<String, Value>>>,
    updates: mpsc::UnboundedSender<(String, Update)>,
    out: mpsc::UnboundedSender<String>,
    forward: Option<mpsc::UnboundedSender<Inbound>>,
) {
    let mut r = BufReader::new(stdout);
    let mut buf = Vec::new();
    while read_line(&mut r, &mut buf).await.is_some() {
        let Ok(msg) = serde_json::from_slice::<Value>(&buf) else {
            continue; // not protocol (a banner, a log line); never echoed
        };
        let method = msg.get("method").and_then(Value::as_str);
        let id = msg.get("id").cloned();
        match (method, id) {
            // A response to one of our requests.
            (None, Some(id)) => {
                let Some(n) = id.as_u64() else { continue };
                if let Some(tx) = lock(&pending).remove(&n) {
                    let _ = tx.send(if msg.get("error").is_some() {
                        Err(ProviderError::Rejected)
                    } else {
                        Ok(msg.get("result").cloned().unwrap_or(Value::Null))
                    });
                }
            }
            // An interactive session's owner answers permission requests itself.
            (Some("session/request_permission"), Some(id)) if forward.is_some() => {
                lock(&observed)
                    .client_requests
                    .push("session/request_permission".into());
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                if let Some(f) = &forward
                    && f.send(Inbound::Permission {
                        id: id.clone(),
                        params,
                    })
                    .is_err()
                {
                    let _ = out.send(json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}}).to_string());
                }
            }
            // The agent asks the client for something. Always refused, and noted.
            (Some(m), Some(id)) => {
                lock(&observed).client_requests.push(m.to_string());
                let reply = if m == "session/request_permission" {
                    json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": {"outcome": "cancelled"}}})
                } else {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}})
                };
                let _ = out.send(reply.to_string());
            }
            (Some("session/update"), None) => {
                if let Some(p) = msg.get("params")
                    && p.pointer("/update/sessionUpdate").and_then(Value::as_str)
                        == Some("config_option_update")
                    && let (Some(sid), Some(o)) = (
                        p.get("sessionId").and_then(Value::as_str),
                        p.pointer("/update/configOptions"),
                    )
                {
                    lock(&options).insert(sid.to_string(), o.clone());
                }
                if let Some((session, u)) = msg.get("params").and_then(parse_update) {
                    if u == Update::ToolCall {
                        lock(&observed).tool_calls += 1;
                    }
                    // An interactive owner reads the raw update instead; nobody drains this queue then.
                    if forward.is_none() {
                        let _ = updates.send((session, u));
                    }
                }
                if let (Some(f), Some(p)) = (&forward, msg.get("params")) {
                    let _ = f.send(Inbound::Update(p.clone()));
                }
            }
            // Vendor notifications (`_kiro/...`, `_x.ai/...`) carry nothing Library needs.
            _ => {}
        }
    }
    // The CLI is gone: nothing waiting for an answer will get one.
    for (_, tx) in lock(&pending).drain() {
        let _ = tx.send(Err(ProviderError::Closed));
    }
}

impl AcpClient {
    /// Starts the CLI and its reader tasks in locked mode. `args` is the full argument list after the binary.
    pub fn spawn(binary: &Path, args: &[&str], cwd: &Path) -> Result<Self, ProviderError> {
        Self::start(binary, args, cwd, None)
    }

    /// Starts the CLI for a member's own coding session: permission requests and updates come out of the
    /// returned receiver, and the owner answers with [`AcpClient::respond`].
    pub fn spawn_interactive(
        binary: &Path,
        args: &[&str],
        cwd: &Path,
    ) -> Result<(Self, mpsc::UnboundedReceiver<Inbound>), ProviderError> {
        let (tx, rx) = mpsc::unbounded_channel();
        Ok((Self::start(binary, args, cwd, Some(tx))?, rx))
    }

    fn start(
        binary: &Path,
        args: &[&str],
        cwd: &Path,
        forward: Option<mpsc::UnboundedSender<Inbound>>,
    ) -> Result<Self, ProviderError> {
        let mut child = super::process::command(binary, args, cwd)
            .spawn()
            .map_err(|_| ProviderError::NotInstalled)?;
        let mut stdin = child.stdin.take().ok_or(ProviderError::Closed)?;
        let stdout = child.stdout.take().ok_or(ProviderError::Closed)?;
        let stderr = child.stderr.take().ok_or(ProviderError::Closed)?;
        let pending: Pending = Arc::default();
        let observed: Arc<Mutex<Observed>> = Arc::default();
        let options: Arc<Mutex<HashMap<String, Value>>> = Arc::default();
        let (up_tx, up_rx) = mpsc::unbounded_channel();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
        // stderr is drained and dropped: it can hold anything, and an unread pipe would stall the CLI.
        tokio::spawn(async move {
            let mut r = BufReader::new(stderr);
            let mut sink = Vec::new();
            while read_line(&mut r, &mut sink).await.is_some() {}
        });
        tokio::spawn(async move {
            while let Some(line) = out_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                    || stdin.flush().await.is_err()
                {
                    break;
                }
            }
        });
        tokio::spawn(read_loop(
            stdout,
            pending.clone(),
            observed.clone(),
            options.clone(),
            up_tx,
            out_tx.clone(),
            forward,
        ));
        Ok(Self {
            out: out_tx,
            pending,
            next_id: AtomicU64::new(1),
            updates: tokio::sync::Mutex::new(up_rx),
            observed,
            options,
            child: Mutex::new(child),
        })
    }

    fn send_request(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(u64, oneshot::Receiver<Result<Value, ProviderError>>), ProviderError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(id, tx);
        let line = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if self.out.send(line.to_string()).is_err() {
            lock(&self.pending).remove(&id);
            return Err(ProviderError::Closed);
        }
        Ok((id, rx))
    }

    /// One request and its answer.
    pub async fn request(
        &self,
        method: &str,
        params: Value,
        wait: Duration,
    ) -> Result<Value, ProviderError> {
        let (id, rx) = self.send_request(method, params)?;
        match timeout(wait, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(ProviderError::Closed),
            Err(_) => {
                lock(&self.pending).remove(&id);
                Err(ProviderError::Timeout)
            }
        }
    }

    /// Ends the CLI now, without waiting for the client to be dropped.
    pub fn kill(&self) {
        let _ = lock(&self.child).start_kill();
    }

    /// Answers a request the agent made of the client (an interactive session's permission request).
    pub fn respond(&self, id: Value, result: Value) {
        let _ = self
            .out
            .send(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string());
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self
            .out
            .send(json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string());
    }

    /// The newest option list announced for a session, if any update has arrived.
    pub fn announced_options(&self, session: &str) -> Option<Value> {
        lock(&self.options).get(session).cloned()
    }

    /// Everything the agent has done that a locked run must not allow, so far.
    pub fn observed(&self) -> Observed {
        lock(&self.observed).clone()
    }

    /// `initialize` with no file or terminal capability, so the agent has nothing to ask the client for.
    pub async fn initialize(&self, wait: Duration) -> Result<Value, ProviderError> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                "clientInfo": {"name": "library", "version": env!("CARGO_PKG_VERSION")},
            }),
            wait,
        )
        .await
    }

    pub async fn authenticate(
        &self,
        method_id: &str,
        wait: Duration,
    ) -> Result<Value, ProviderError> {
        self.request("authenticate", json!({"methodId": method_id}), wait)
            .await
    }

    /// Opens a session in `cwd` with no MCP servers. Returns the whole result (session id, models, options).
    pub async fn new_session(&self, cwd: &Path, wait: Duration) -> Result<Value, ProviderError> {
        self.request(
            "session/new",
            json!({"cwd": cwd.to_string_lossy(), "mcpServers": []}),
            wait,
        )
        .await
    }

    /// Sets one session option (`mode`, `model`, `effortLevel`, `reasoning_effort`); returns the full updated list.
    pub async fn set_config(
        &self,
        session: &str,
        config_id: &str,
        value: &str,
        wait: Duration,
    ) -> Result<Value, ProviderError> {
        self.request(
            "session/set_config_option",
            json!({"sessionId": session, "configId": config_id, "value": value}),
            wait,
        )
        .await
    }

    /// Sets one option and checks the agent took it. Returns the full updated option list.
    pub async fn set_checked(
        &self,
        session: &str,
        config_id: &str,
        value: &str,
        wait: Duration,
    ) -> Result<Value, ProviderError> {
        let r = self.set_config(session, config_id, value, wait).await?;
        let taken = r
            .get("configOptions")
            .and_then(Value::as_array)
            .and_then(|a| {
                a.iter()
                    .find(|o| o.get("id").and_then(Value::as_str) == Some(config_id))
            })
            .and_then(|o| o.get("currentValue")?.as_str().map(str::to_string));
        if taken.as_deref() != Some(value) {
            return Err(ProviderError::Rejected);
        }
        Ok(r)
    }

    /// Sends one prompt and gathers the agent's message until the turn ends. On timeout the turn is cancelled.
    pub async fn prompt(
        &self,
        session: &str,
        text: &str,
        wait: Duration,
    ) -> Result<PromptResult, ProviderError> {
        let (id, mut rx) = self.send_request(
            "session/prompt",
            json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]}),
        )?;
        let mut updates = self.updates.lock().await;
        let mut message = String::new();
        let deadline = tokio::time::Instant::now() + wait;
        let result = loop {
            tokio::select! {
                r = &mut rx => break r.map_err(|_| ProviderError::Closed).and_then(|r| r),
                u = updates.recv() => match u {
                    Some((s, Update::Message(t))) if s == session => message.push_str(&t),
                    Some(_) => {}
                    None => break Err(ProviderError::Closed),
                },
                () = tokio::time::sleep_until(deadline) => {
                    lock(&self.pending).remove(&id);
                    self.notify("session/cancel", json!({"sessionId": session}));
                    break Err(ProviderError::Timeout);
                }
            }
        }?;
        // Chunks that arrived just before the response are already queued.
        while let Ok((s, u)) = updates.try_recv() {
            if let (true, Update::Message(t)) = (s == session, u) {
                message.push_str(&t);
            }
        }
        Ok(PromptResult {
            stop_reason: result
                .get("stopReason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            text: message,
            meta: result.get("_meta").cloned().unwrap_or(Value::Null),
        })
    }
}

/// The session id from a `session/new` result.
pub fn session_id(result: &Value) -> Option<String> {
    result.get("sessionId")?.as_str().map(str::to_string)
}
