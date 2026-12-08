//! Boundary traits. Crates talk to each other only through these, never through each other's tables.

use std::{future::Future, pin::Pin};

use crate::{RequestCtx, Result};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Resolves current permissions for an authenticated device, member and tenant.
pub trait PermissionResolver: Send + Sync {
    fn resolve(
        &self,
        user: crate::UserId,
        tenant: crate::TenantId,
        device: crate::DeviceId,
    ) -> BoxFuture<'_, Result<RequestCtx>>;
}

/// What a handler receives for one call that passed the gateway's checks.
#[derive(Debug, Clone)]
pub struct Call {
    pub method: String,
    pub params: serde_json::Value,
    /// True when the method writes; the idempotency key has already been claimed.
    pub write: bool,
}

/// Implemented by the crates that own methods (work, registry, connections and so on). The gateway has
/// already checked role, plan, scope, rate limit and idempotency before it calls this.
pub trait RpcHandler: Send + Sync {
    fn call<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        call: Call,
    ) -> BoxFuture<'a, Result<serde_json::Value>>;

    /// Route notices during catch-up. The socket releases them only after final authorization.
    fn subscribed(&self, _ctx: &RequestCtx, _generation: u64, _scope: crate::ScopeId) {}

    /// Cancel a newly requested subscription when catch-up or authorization fails.
    fn unsubscribed(&self, _ctx: &RequestCtx, _generation: u64, _scope: crate::ScopeId) {}

    /// Drop interests that the current device no longer has permission to read.
    fn reconciled(&self, _ctx: &RequestCtx, _generation: u64) {}

    /// Release only interests belonging to the connection that ended.
    fn disconnected(&self, _device: crate::DeviceId, _generation: u64) {}
}

/// One thing worth remembering forever. The details are hashed, never stored, so the audit log holds
/// no secrets and no personal data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRecord {
    pub actor: String,
    pub action: String,
    pub target: Option<String>,
    pub tool_hash: Option<[u8; 32]>,
    pub payload_hash: [u8; 32],
}

/// Implemented by the audit crate. The gateway records every successful write through it.
pub trait AuditSink: Send + Sync {
    fn record<'a>(&'a self, ctx: &'a RequestCtx, record: AuditRecord) -> BoxFuture<'a, Result<()>>;
}

/// Reads one tenant secret in plaintext. Implemented by the vault; callers (ingest, for webhook signing
/// secrets) hold the value only as long as the check takes and drop it, which wipes it.
pub trait SecretReader: Send + Sync {
    fn read<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        secret_id: uuid::Uuid,
    ) -> BoxFuture<'a, Result<zeroize::Zeroizing<Vec<u8>>>>;
}

/// Why a call to an MCP server failed, in the terms the event adapters need.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpError {
    /// The server does not offer the method (JSON-RPC -32601), for example no events extension.
    MethodNotFound,
    /// The event, tool or subscription does not exist (-32023).
    NotFound,
    /// Access was refused or revoked (-32024).
    Forbidden,
    /// The request was rejected as invalid (-32602 and friends).
    Invalid,
    /// Network trouble, a timeout or a server error. Worth retrying later.
    Transient,
}

/// Calls one connection's MCP server. Implemented by the dispatcher, the only crate that calls plugins;
/// ingest builds the `events/*` requests and reads the answers but never opens a connection itself.
pub trait McpCaller: Send + Sync {
    fn call<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        connection_id: uuid::Uuid,
        method: &'a str,
        params: serde_json::Value,
    ) -> BoxFuture<'a, std::result::Result<serde_json::Value, McpError>>;
}

/// Stores a new tenant secret and returns its id. Implemented by the vault.
pub trait SecretWriter: Send + Sync {
    fn write<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        plaintext: &'a [u8],
    ) -> BoxFuture<'a, Result<uuid::Uuid>>;
}

/// Messages from one open `events/stream` request, as JSON-RPC notification objects
/// (`{"method": "notifications/events/...", "params": {...}}`). `None` means the stream ended.
pub trait McpMessages: Send {
    fn next<'a>(&'a mut self) -> BoxFuture<'a, Option<serde_json::Value>>;
}

/// Opens a long-lived request to an MCP server. Implemented by the dispatcher beside `McpCaller`.
pub trait McpStreamer: Send + Sync {
    fn open<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        connection_id: uuid::Uuid,
        method: &'a str,
        params: serde_json::Value,
    ) -> BoxFuture<'a, std::result::Result<Box<dyn McpMessages>, McpError>>;
}

/// One quarantine call. There is deliberately no field for tools, functions or any other capability:
/// a request that carries none cannot ask a model to use one.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ModelRequest {
    /// The fixed prompt from `prompts/quarantine/`.
    pub system: String,
    /// Trusted metadata, then the untrusted text inside delimited blocks.
    pub user: String,
    /// The JSON schema the answer must satisfy, for providers that can enforce one.
    pub output_schema: serde_json::Value,
    pub max_output_tokens: u32,
}

/// Why a quarantine call produced no answer. No variant carries text from the model or the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFailure {
    Unavailable,
    Refused,
    TooLong,
}

/// The model behind quarantine: the company API key on the server, or a locked-mode relay job on a
/// member's CLI. Only the quarantine crate calls it with untrusted text.
pub trait QuarantineModel: Send + Sync {
    fn complete<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        req: ModelRequest,
    ) -> BoxFuture<'a, std::result::Result<String, ModelFailure>>;
}

/// Where snapshots and backups live: R2 in production, a folder in development and tests. Keys are
/// chosen by the caller and never contain user text.
pub trait ObjectStore: Send + Sync {
    fn put<'a>(&'a self, key: &'a str, bytes: Vec<u8>) -> BoxFuture<'a, Result<()>>;
    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<u8>>>;
    /// A short-lived URL a node can download the object from directly, when the store has one.
    fn download_url(&self, _key: &str, _expires_secs: u32) -> Option<String> {
        None
    }
}

/// Sends a push to one connected device. Implemented by the gateway's hub.
pub trait PushSink: Send + Sync {
    fn push(&self, device: crate::DeviceId, name: &str, payload: serde_json::Value) -> bool;

    /// Deliver only to this registration. Sinks without connection tracking decline delivery.
    fn push_to(
        &self,
        _device: crate::DeviceId,
        _generation: u64,
        _name: &str,
        _payload: serde_json::Value,
    ) -> bool {
        false
    }
}
