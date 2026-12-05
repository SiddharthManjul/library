//! The programming workspace: the opened project's files, terminals and coding agents. All of it is local;
//! nothing here talks to the gateway. Notifications to the app go out through [`Events`].
pub mod agent;
pub mod terminal;
pub mod workspace;

use library_core::{ErrorCode, LibraryError};
use serde_json::{Value, json};
use std::sync::Arc;
use workspace::Workspace;

/// Notification lines for the app, written to stdout between responses.
pub type Events = tokio::sync::mpsc::UnboundedSender<Value>;

/// A JSON-RPC notification.
pub fn event(method: &str, params: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": method, "params": params})
}

pub struct Ide {
    workspace: std::sync::RwLock<Option<Workspace>>,
    terminals: terminal::Terminals,
    agents: agent::Agents,
    events: Events,
}

fn str_param<'a>(p: &'a Value, name: &str) -> Result<&'a str, LibraryError> {
    p.get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| LibraryError::new(ErrorCode::InvalidParams, "A parameter is missing."))
}

fn id_param(p: &Value, name: &str) -> Result<u64, LibraryError> {
    p.get(name)
        .and_then(Value::as_u64)
        .ok_or_else(|| LibraryError::new(ErrorCode::InvalidParams, "A parameter is missing."))
}

fn dims(p: &Value) -> (u16, u16) {
    let n = |k: &str, d: u64| p.get(k).and_then(Value::as_u64).unwrap_or(d).min(1000) as u16;
    (n("cols", 80), n("rows", 24))
}

impl Ide {
    pub fn new(events: Events) -> Self {
        Self {
            workspace: std::sync::RwLock::new(None),
            terminals: terminal::Terminals::default(),
            agents: agent::Agents::default(),
            events,
        }
    }

    fn current(&self) -> Result<Workspace, LibraryError> {
        self.workspace
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| LibraryError::new(ErrorCode::Unavailable, "Open a folder first."))
    }

    fn info(w: &Workspace) -> Value {
        json!({"root": w.root().to_string_lossy(), "name": w.name()})
    }

    /// Ends every terminal and agent (sign-out, or another folder opened).
    pub fn close_all(&self) {
        self.terminals.close_all();
        self.agents.close_all();
    }

    pub async fn handle(self: &Arc<Self>, method: &str, p: &Value) -> Result<Value, LibraryError> {
        match method {
            "local.workspace.open" => {
                let w = Workspace::open(str_param(p, "path")?)?;
                let info = Self::info(&w);
                let changed = self
                    .workspace
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .as_ref()
                    .is_none_or(|c| c.root() != w.root());
                if changed {
                    self.close_all();
                }
                *self
                    .workspace
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(w);
                Ok(info)
            }
            "local.workspace.current" => Ok(self
                .workspace
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .as_ref()
                .map(Self::info)
                .unwrap_or(Value::Null)),
            "local.fs.list" => {
                let w = self.current()?;
                let rel = p.get("path").and_then(Value::as_str).unwrap_or("");
                Ok(json!({"entries": w.list(rel)?}))
            }
            "local.fs.read" => {
                let w = self.current()?;
                Ok(json!({"text": w.read(str_param(p, "path")?)?}))
            }
            "local.fs.write" => {
                let w = self.current()?;
                w.write(str_param(p, "path")?, str_param(p, "text")?)?;
                Ok(json!({}))
            }
            "local.terminal.open" => {
                let w = self.current()?;
                let (cols, rows) = dims(p);
                let id = self
                    .terminals
                    .open(w.root(), cols, rows, self.events.clone())?;
                Ok(json!({"id": id}))
            }
            "local.terminal.input" => {
                self.terminals
                    .input(id_param(p, "id")?, str_param(p, "data")?)?;
                Ok(json!({}))
            }
            "local.terminal.resize" => {
                let (cols, rows) = dims(p);
                self.terminals.resize(id_param(p, "id")?, cols, rows)?;
                Ok(json!({}))
            }
            "local.terminal.close" => {
                self.terminals.close(id_param(p, "id")?)?;
                Ok(json!({}))
            }
            "local.agent.providers" => Ok(json!({
                "providers": self.agents.providers(p.get("refresh").and_then(Value::as_bool).unwrap_or(false)).await
            })),
            "local.agent.start" => {
                let w = self.current()?;
                let opt = |k: &str| p.get(k).and_then(Value::as_str).filter(|s| s.len() <= 200);
                self.agents
                    .start(
                        &w,
                        str_param(p, "harness")?,
                        opt("model"),
                        opt("effort"),
                        self.events.clone(),
                    )
                    .await
            }
            "local.agent.prompt" => {
                let text = str_param(p, "text")?;
                if text.trim().is_empty() || text.len() > 200_000 {
                    return Err(LibraryError::new(
                        ErrorCode::InvalidParams,
                        "Write a message first.",
                    ));
                }
                self.agents
                    .prompt(id_param(p, "id")?, text, self.events.clone())?;
                Ok(json!({}))
            }
            "local.agent.cancel" => {
                self.agents.cancel(id_param(p, "id")?)?;
                Ok(json!({}))
            }
            "local.agent.close" => {
                self.agents.close(id_param(p, "id")?)?;
                Ok(json!({}))
            }
            "local.permissions.decide" => {
                let option = str_param(p, "option_id")?;
                if option.len() > 200 {
                    return Err(LibraryError::new(
                        ErrorCode::InvalidParams,
                        "That choice is not valid.",
                    ));
                }
                self.agents.decide(
                    id_param(p, "agent_id")?,
                    str_param(p, "request_id")?,
                    option,
                )?;
                Ok(json!({}))
            }
            _ => Err(LibraryError::new(
                ErrorCode::Unavailable,
                "This is not available yet.",
            )),
        }
    }
}
