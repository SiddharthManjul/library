//! The node's stdio JSON-RPC server. The desktop app spawns the node and speaks one JSON object per line.
//! stdout carries only protocol messages; diagnostics go to stderr and never include params.
//!
//! Requests are handled concurrently, so a slow gateway call never delays `node.info` or the next request.
//! Responses may therefore arrive in a different order; the id says which is which.

use std::{sync::Arc, time::Duration};

use library_core::{ErrorCode, LibraryError};
use library_protocol::{
    Access, Link as WireLink, LinkStatus, NodeInfo, PROTOCOL_VERSION, RpcRequest, RpcResponse,
    SessionState, find,
};
use serde_json::Value;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::mpsc,
    task::JoinSet,
};

use crate::link::{Link, LinkState, Transport};

/// A single message larger than this is refused, so a broken or hostile peer cannot exhaust memory.
/// It fits a file the editor saves (`ide::workspace::MAX_WRITE_BYTES`) after JSON escaping.
pub const MAX_LINE_BYTES: usize = 6 * 1024 * 1024;
/// How long the app waits for the gateway before the call fails with a retryable error.
pub const REMOTE_TIMEOUT: Duration = Duration::from_secs(20);
/// At most this many requests run at once; more wait their turn.
const MAX_IN_FLIGHT: usize = 64;

pub struct Node<T: Transport> {
    link: Arc<Link<T>>,
    /// The opened replicas, once the node has unlocked them.
    brain: tokio::sync::RwLock<Option<Arc<crate::brain::Brain>>>,
    /// The locked, verified model `local.ask` answers with, when the member has one.
    ask_model: tokio::sync::RwLock<Option<Arc<dyn library_core::QuarantineModel>>>,
    /// Keychain and server address for development sign-in.
    dev: tokio::sync::RwLock<Option<(Arc<dyn crate::keychain::SecretStore>, String)>>,
    /// The programming workspace: project files, terminals and coding agents.
    ide: Option<Arc<crate::ide::Ide>>,
    /// Notifications for the app, taken by [`Node::serve`].
    events: std::sync::Mutex<Option<mpsc::UnboundedReceiver<Value>>>,
}

/// The wire shape of a `remote.call` request's params.
#[derive(serde::Deserialize)]
struct RemoteCall {
    method: String,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    idempotency_key: Option<String>,
}

fn status(s: &LinkState) -> Option<LinkStatus> {
    match s {
        LinkState::SignedOut => None,
        LinkState::Online => Some(LinkStatus::Online),
        LinkState::Connecting => Some(LinkStatus::Connecting),
        LinkState::Offline => Some(LinkStatus::Offline),
        LinkState::UpdateRequired => Some(LinkStatus::UpdateRequired),
    }
}

fn to_result<V: serde::Serialize>(id: u64, v: &V) -> RpcResponse {
    match serde_json::to_value(v) {
        Ok(v) => RpcResponse::ok(id, v),
        Err(_) => RpcResponse::err(id, LibraryError::internal()),
    }
}

impl<T: Transport> Node<T> {
    pub fn new(link: Arc<Link<T>>) -> Self {
        Self::with_programming_workspace(link, None)
    }

    /// Decide once per process. No RPC or session change can enable this later.
    pub fn with_programming_workspace(link: Arc<Link<T>>, setting: Option<&str>) -> Self {
        let (ide, events) =
            if cfg!(all(development_profile, debug_assertions)) && setting == Some("1") {
                let (tx, rx) = mpsc::unbounded_channel();
                (Some(Arc::new(crate::ide::Ide::new(tx))), Some(rx))
            } else {
                (None, None)
            };
        Self {
            link,
            brain: tokio::sync::RwLock::new(None),
            ask_model: tokio::sync::RwLock::new(None),
            dev: tokio::sync::RwLock::new(None),
            ide,
            events: std::sync::Mutex::new(events),
        }
    }

    pub async fn set_brain(&self, b: Arc<crate::brain::Brain>) {
        *self.brain.write().await = Some(b);
    }

    pub async fn set_dev_sign_in(
        &self,
        store: Arc<dyn crate::keychain::SecretStore>,
        gateway: String,
    ) {
        *self.dev.write().await = Some((store, gateway));
    }

    pub async fn set_ask_model(&self, m: Arc<dyn library_core::QuarantineModel>) {
        *self.ask_model.write().await = Some(m);
    }

    async fn local(&self, id: u64, method: &str, p: &Value) -> RpcResponse {
        let Some(brain) = self.brain.read().await.clone() else {
            return RpcResponse::err(
                id,
                LibraryError::new(
                    ErrorCode::Unavailable,
                    "The local brain is still unlocking.",
                ),
            );
        };
        let cite = |s: &crate::brain::Slice| serde_json::json!({"id": s.id, "scope_id": s.scope.0, "kind": s.kind, "text": s.text, "source": s.source, "score": s.score});
        match method {
            "local.sync_status" => to_result(id, &brain.sync_status()),
            "local.context" => {
                let Some(q) = p["query"]
                    .as_str()
                    .filter(|q| !q.trim().is_empty() && q.len() <= 2000)
                else {
                    return RpcResponse::err(
                        id,
                        LibraryError::new(ErrorCode::InvalidParams, "A query is needed."),
                    );
                };
                let k = p["k"].as_u64().unwrap_or(10).clamp(1, 50) as usize;
                to_result(
                    id,
                    &serde_json::json!({"slices": brain.context(q, k).iter().map(cite).collect::<Vec<_>>(), "taint": "external"}),
                )
            }
            _ => {
                let Some(q) = p["question"]
                    .as_str()
                    .filter(|q| !q.trim().is_empty() && q.len() <= 2000)
                else {
                    return RpcResponse::err(
                        id,
                        LibraryError::new(ErrorCode::InvalidParams, "A question is needed."),
                    );
                };
                let Some(model) = self.ask_model.read().await.clone() else {
                    return RpcResponse::err(
                        id,
                        LibraryError::new(
                            ErrorCode::Unavailable,
                            "No verified model is set up for answers.",
                        ),
                    );
                };
                match brain.ask(q, model.as_ref()).await {
                    Ok((answer, cited)) => to_result(
                        id,
                        &serde_json::json!({"answer": answer, "citations": cited.iter().map(cite).collect::<Vec<_>>(), "taint": "external"}),
                    ),
                    Err(_) => RpcResponse::err(
                        id,
                        LibraryError::new(
                            ErrorCode::Unavailable,
                            "No answer could be checked against its sources.",
                        ),
                    ),
                }
            }
        }
    }

    /// Answers one request. Unknown methods, methods meant for another link and methods that need a
    /// session all fail with a typed error; nothing panics on bad input.
    pub async fn handle(&self, req: RpcRequest) -> RpcResponse {
        let id = req.id;
        if req.jsonrpc != "2.0" {
            return RpcResponse::err(
                id,
                LibraryError::new(ErrorCode::InvalidParams, "Only JSON-RPC 2.0 is supported."),
            );
        }
        let Some(decl) = find(&req.method).filter(|m| m.link == WireLink::AppToNode) else {
            return RpcResponse::method_not_found(id);
        };
        let signed_in = self.link.identity().await.is_some();
        if matches!(decl.access, Access::Member | Access::Roles(_)) && !signed_in {
            return RpcResponse::err(
                id,
                LibraryError::new(ErrorCode::Unauthenticated, "Sign in to continue."),
            );
        }
        match req.method.as_str() {
            "node.info" => to_result(
                id,
                &NodeInfo {
                    name: "library-node".into(),
                    version: env!("CARGO_PKG_VERSION").into(),
                    protocol: PROTOCOL_VERSION,
                    platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
                    programming_workspace: self.ide.is_some(),
                },
            ),
            "session.state" => to_result(id, &self.session_state().await),
            "remote.call" => self.remote(id, req.params).await,
            "session.dev_sign_in" => {
                let Some((store, base)) = self.dev.read().await.clone() else {
                    return RpcResponse::err(
                        id,
                        LibraryError::new(
                            ErrorCode::Unavailable,
                            "Development sign-in is not set up.",
                        ),
                    );
                };
                let (email, name) = (
                    req.params["email"].as_str().unwrap_or_default(),
                    req.params["name"].as_str().unwrap_or_default(),
                );
                match crate::devsign::sign_in(&self.link, store.as_ref(), &base, email, name).await
                {
                    Ok(()) => to_result(id, &self.session_state().await),
                    Err(e) => RpcResponse::err(id, e),
                }
            }
            "session.sign_out" => {
                if let Some(ide) = &self.ide {
                    ide.close_all();
                }
                self.link.sign_out().await;
                *self.brain.write().await = None;
                to_result(id, &self.session_state().await)
            }
            m @ ("local.sync_status" | "local.context" | "local.ask") => {
                self.local(id, m, &req.params).await
            }
            m if decl.requires_programming_workspace() => {
                let Some(ide) = &self.ide else {
                    return RpcResponse::err(
                        id,
                        LibraryError::new(
                            ErrorCode::Unavailable,
                            "The programming workspace is disabled.",
                        ),
                    );
                };
                match ide.handle(m, &req.params).await {
                    Ok(v) => RpcResponse::ok(id, v),
                    Err(e) => RpcResponse::err(id, e),
                }
            }
            _ => RpcResponse::err(
                id,
                LibraryError::new(ErrorCode::Unavailable, "This is not available yet."),
            ),
        }
    }

    async fn session_state(&self) -> SessionState {
        match (self.link.identity().await, status(&self.link.state().await)) {
            (Some((tenant_id, user_id)), Some(link)) => SessionState::SignedIn {
                tenant_id,
                user_id,
                link,
            },
            _ => SessionState::SignedOut,
        }
    }

    async fn remote(&self, id: u64, params: Value) -> RpcResponse {
        let call: RemoteCall = match serde_json::from_value(params) {
            Ok(c) => c,
            Err(_) => {
                return RpcResponse::err(
                    id,
                    LibraryError::new(ErrorCode::InvalidParams, "A method is required."),
                );
            }
        };
        // Only methods that exist on the gateway link, and never the ones the node must keep to itself.
        let Some(decl) = find(&call.method).filter(|m| m.link == WireLink::NodeToGateway) else {
            return RpcResponse::method_not_found(id);
        };
        if matches!(decl.access, Access::Server) || decl.name == "session.refresh" {
            return RpcResponse::err(
                id,
                LibraryError::new(
                    ErrorCode::PermissionDenied,
                    "The app cannot call this method.",
                ),
            );
        }
        match self
            .link
            .call(
                &call.method,
                call.params,
                call.idempotency_key,
                REMOTE_TIMEOUT,
            )
            .await
        {
            Ok(v) => RpcResponse::ok(id, v),
            Err(e) => RpcResponse::err(id, e),
        }
    }

    /// Serves requests until the input closes. Returns how many were handled.
    pub async fn serve<R, W>(self: Arc<Self>, mut input: R, output: W) -> std::io::Result<u64>
    where
        R: AsyncBufRead + AsyncRead + Unpin + Send,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        // One writer task, so concurrent responses and notifications never interleave inside a line.
        let (tx, mut rx) = mpsc::channel::<RpcResponse>(MAX_IN_FLIGHT);
        let mut events = self
            .events
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        let writer = tokio::spawn(async move {
            let mut out = output;
            loop {
                let line = tokio::select! {
                    r = rx.recv() => match r {
                        Some(resp) => serde_json::to_vec(&resp),
                        None => break,
                    },
                    Some(e) = async { match events.as_mut() { Some(ev) => ev.recv().await, None => None } } => serde_json::to_vec(&e),
                };
                let Ok(mut line) = line else { continue };
                line.push(b'\n');
                if out.write_all(&line).await.is_err() || out.flush().await.is_err() {
                    break;
                }
            }
        });
        let (mut handled, mut tasks, mut line) = (0u64, JoinSet::new(), Vec::new());
        loop {
            line.clear();
            // Read at most one byte past the limit so an oversized line is detected without buffering it all.
            let n = (&mut input)
                .take(MAX_LINE_BYTES as u64 + 1)
                .read_until(b'\n', &mut line)
                .await?;
            if n == 0 {
                break;
            }
            handled += 1;
            if line.len() > MAX_LINE_BYTES {
                discard_rest_of_line(&mut input, line.last() == Some(&b'\n')).await?;
                let _ = tx
                    .send(RpcResponse::err(
                        0,
                        LibraryError::new(ErrorCode::PayloadTooLarge, "That message is too large."),
                    ))
                    .await;
                continue;
            }
            match serde_json::from_slice::<RpcRequest>(&line) {
                Ok(req) => {
                    while tasks.len() >= MAX_IN_FLIGHT {
                        tasks.join_next().await;
                    }
                    let (node, tx) = (self.clone(), tx.clone());
                    tasks.spawn(async move {
                        let _ = tx.send(node.handle(req).await).await;
                    });
                }
                Err(_) => {
                    let _ = tx.send(RpcResponse::parse_error()).await;
                }
            }
        }
        // Input closed: let every request that is still running answer before the writer stops.
        while tasks.join_next().await.is_some() {}
        drop(tx);
        let _ = writer.await;
        Ok(handled)
    }
}

async fn discard_rest_of_line<R: AsyncBufRead + Unpin>(
    input: &mut R,
    already_ended: bool,
) -> std::io::Result<()> {
    if already_ended {
        return Ok(());
    }
    let mut sink = Vec::new();
    loop {
        sink.clear();
        let n = (&mut *input)
            .take(64 * 1024)
            .read_until(b'\n', &mut sink)
            .await?;
        if n == 0 || sink.last() == Some(&b'\n') {
            return Ok(());
        }
    }
}
