use library_core::{Plan, Role};

/// Which link a method travels on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    /// Desktop app to its local node, over stdio.
    AppToNode,
    /// Local node to the gateway, over WSS.
    NodeToGateway,
}

/// Who may call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// No credentials needed (the token itself is the credential).
    Public,
    /// Any signed-in member.
    Member,
    /// Only the listed roles.
    Roles(&'static [Role]),
    /// Server-internal: never callable from a node or the app.
    Server,
}

/// Whether the call names a scope the caller must hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeRule {
    None,
    /// Params carry a `scope_id` the caller must hold right now.
    Own,
}

#[derive(Debug, Clone, Copy)]
pub struct MethodDecl {
    pub name: &'static str,
    pub link: Link,
    pub access: Access,
    pub scope: ScopeRule,
    /// Lowest plan that may call it.
    pub plan: Plan,
    /// Writes require an idempotency key.
    pub write: bool,
    pub purpose: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub struct PushDecl {
    pub name: &'static str,
    pub purpose: &'static str,
}

impl MethodDecl {
    /// The node dispatches this whole group to the optional programming workspace.
    /// Permission decisions currently apply only to interactive coding sessions.
    pub fn requires_programming_workspace(&self) -> bool {
        self.link == Link::AppToNode
            && (self.name.starts_with("local.workspace.")
                || self.name.starts_with("local.fs.")
                || self.name.starts_with("local.terminal.")
                || self.name.starts_with("local.agent.")
                || self.name == "local.permissions.decide")
    }
}

impl PushDecl {
    pub fn requires_programming_workspace(&self) -> bool {
        matches!(
            self.name,
            "permission.requested" | "agent.update" | "terminal.output" | "terminal.exited"
        )
    }
}

const ADMIN: Access = Access::Roles(&[Role::Admin]);
const ADMIN_LEAD: Access = Access::Roles(&[Role::Admin, Role::DepartmentLead]);
const LEAD: Access = Access::Roles(&[Role::DepartmentLead]);
const LEADERS: Access = Access::Roles(&[Role::ProductLeader, Role::CSuite]);
const LEADERS_LEAD: Access =
    Access::Roles(&[Role::ProductLeader, Role::CSuite, Role::DepartmentLead]);
const APPROVERS: Access = Access::Roles(&[Role::DepartmentLead, Role::ProductLeader, Role::CSuite]);
const AUDITORS: Access = Access::Roles(&[Role::Admin, Role::CSuite]);

const fn m(
    name: &'static str,
    link: Link,
    access: Access,
    scope: ScopeRule,
    plan: Plan,
    write: bool,
    purpose: &'static str,
) -> MethodDecl {
    MethodDecl {
        name,
        link,
        access,
        scope,
        plan,
        write,
        purpose,
    }
}

use Link::{AppToNode as A, NodeToGateway as G};
use Plan::{Business as BIZ, Starter as S, Team as T};
use ScopeRule::{None as NS, Own as OS};

/// Every method of protocol v1. The README's API section describes each one.
pub const METHODS: &[MethodDecl] = &[
    // App to node
    m(
        "node.info",
        A,
        Access::Public,
        NS,
        S,
        false,
        "Node name, version, protocol version, platform and programming workspace availability",
    ),
    m(
        "session.state",
        A,
        Access::Public,
        NS,
        S,
        false,
        "Whether a member is signed in on this device",
    ),
    m(
        "session.dev_sign_in",
        A,
        Access::Public,
        NS,
        S,
        true,
        "Development sign-in by email against a server started with LIBRARY_DEV_SIGNIN=1 (params: email, name)",
    ),
    m(
        "session.sign_out",
        A,
        Access::Public,
        NS,
        S,
        true,
        "Sign out on this device: the session and tokens are removed from the keychain",
    ),
    m(
        "remote.call",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Forward one gateway method (params: method, params, idempotency_key); the node holds the session, so the app never sees a token or the network",
    ),
    m(
        "local.ask",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Answer from the replica, offline-capable, with citations",
    ),
    m(
        "local.context",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Cited slices from the replica for a run started by this member",
    ),
    m(
        "local.sync_status",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Per-scope sequence, root check and lag",
    ),
    m(
        "local.runs",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Runs executing in this node, with steps and budgets",
    ),
    m(
        "local.permissions.decide",
        A,
        Access::Member,
        NS,
        S,
        true,
        "Allow once, allow by rule, or deny a coding agent's permission request",
    ),
    m(
        "local.permissions.rules.list",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Standing permission rules per project",
    ),
    m(
        "local.permissions.rules.set",
        A,
        Access::Member,
        NS,
        S,
        true,
        "Create or change a standing permission rule",
    ),
    m(
        "local.permissions.rules.revoke",
        A,
        Access::Member,
        NS,
        S,
        true,
        "Remove a standing permission rule",
    ),
    m(
        "local.workspace.open",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Open a folder as the project; called by the app's main process after the member picks it, never by the renderer",
    ),
    m(
        "local.workspace.current",
        A,
        Access::Member,
        NS,
        S,
        false,
        "The open project's folder and name, or null",
    ),
    m(
        "local.fs.list",
        A,
        Access::Member,
        NS,
        S,
        false,
        "One folder's entries inside the project (folders first; .git left out)",
    ),
    m(
        "local.fs.read",
        A,
        Access::Member,
        NS,
        S,
        false,
        "A text file inside the project, up to 1 MiB",
    ),
    m(
        "local.fs.write",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Save a text file inside the project",
    ),
    m(
        "local.terminal.open",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Start the member's shell in the project folder; output arrives as terminal.output",
    ),
    m(
        "local.terminal.input",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Keystrokes or a paste for a terminal",
    ),
    m(
        "local.terminal.resize",
        A,
        Access::Member,
        NS,
        S,
        false,
        "A terminal's new size in columns and rows",
    ),
    m(
        "local.terminal.close",
        A,
        Access::Member,
        NS,
        S,
        false,
        "End a terminal's shell",
    ),
    m(
        "local.agent.providers",
        A,
        Access::Member,
        NS,
        S,
        false,
        "The coding CLIs on this computer, their sign-in state and models",
    ),
    m(
        "local.agent.start",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Start a coding session (Kiro or Grok) in the project, with a model",
    ),
    m(
        "local.agent.prompt",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Send the member's message; the turn streams as agent.update",
    ),
    m(
        "local.agent.cancel",
        A,
        Access::Member,
        NS,
        S,
        false,
        "Stop the current turn and withdraw its open questions",
    ),
    m(
        "local.agent.close",
        A,
        Access::Member,
        NS,
        S,
        false,
        "End a coding session and its CLI",
    ),
    // Node to gateway
    m(
        "session.whoami",
        G,
        Access::Member,
        NS,
        S,
        false,
        "Tenant, roles, scopes and plan for this device",
    ),
    m(
        "session.refresh",
        G,
        Access::Public,
        NS,
        S,
        true,
        "Exchange a refresh token for a new pair",
    ),
    m(
        "sync.subscribe",
        G,
        Access::Member,
        OS,
        S,
        false,
        "Send applied sequence and root; receive missing deltas, then live ones",
    ),
    m(
        "sync.snapshot",
        G,
        Access::Member,
        OS,
        S,
        false,
        "Short-lived link to the latest snapshot of a scope",
    ),
    m(
        "sync.key",
        G,
        Access::Member,
        OS,
        S,
        false,
        "Current scope key, wrapped to the device's public key",
    ),
    m(
        "org.departments.list",
        G,
        ADMIN,
        NS,
        S,
        false,
        "Departments, folds and members",
    ),
    m(
        "org.departments.upsert",
        G,
        ADMIN,
        NS,
        S,
        true,
        "Create or change departments, folds and members",
    ),
    m(
        "plugins.catalog",
        G,
        Access::Member,
        NS,
        S,
        false,
        "Standard plugins with departments and sign-in mode",
    ),
    m(
        "connections.list",
        G,
        ADMIN_LEAD,
        NS,
        S,
        false,
        "List plugin connections",
    ),
    m(
        "connections.start",
        G,
        ADMIN_LEAD,
        OS,
        S,
        true,
        "Start a sign-in in any of the four modes",
    ),
    m(
        "connections.revoke",
        G,
        ADMIN_LEAD,
        OS,
        S,
        true,
        "Disconnect a plugin",
    ),
    m(
        "connections.oauth_client.set",
        G,
        ADMIN,
        NS,
        T,
        true,
        "Store a customer-owned app's client id, secret and signing secret",
    ),
    m(
        "connections.setup_kit",
        G,
        ADMIN,
        NS,
        T,
        false,
        "Slack manifest link or Google gcloud script for this tenant",
    ),
    m(
        "mcp.add",
        G,
        ADMIN_LEAD,
        OS,
        T,
        true,
        "Add any MCP server by URL; runs discovery and sign-in",
    ),
    m(
        "tools.pending",
        G,
        ADMIN,
        NS,
        S,
        false,
        "New or changed tool definitions awaiting review",
    ),
    m(
        "tools.review",
        G,
        ADMIN,
        NS,
        S,
        true,
        "Approve a tool definition with a tier, or block it",
    ),
    m(
        "brain.status",
        G,
        LEADERS,
        NS,
        BIZ,
        false,
        "God's eye status across the caller's scopes",
    ),
    m(
        "brain.ask",
        G,
        LEADERS,
        NS,
        BIZ,
        false,
        "God's eye cited answers across the caller's scopes",
    ),
    m(
        "brain.brief",
        G,
        LEADERS_LEAD,
        NS,
        T,
        false,
        "Latest brief for the caller or a department",
    ),
    m(
        "brain.context",
        G,
        Access::Server,
        OS,
        S,
        false,
        "Cited slices for a run within a token budget",
    ),
    m(
        "brain.merges.pending",
        G,
        LEAD,
        OS,
        T,
        false,
        "Entity merge proposals awaiting review",
    ),
    m(
        "brain.merges.decide",
        G,
        LEAD,
        OS,
        T,
        true,
        "Accept or reject an entity merge",
    ),
    m(
        "playbooks.list",
        G,
        LEAD,
        OS,
        T,
        false,
        "Read playbook items",
    ),
    m(
        "playbooks.edit",
        G,
        LEAD,
        OS,
        T,
        true,
        "Edit, pin or delete a playbook item",
    ),
    m(
        "playbooks.approve",
        G,
        LEAD,
        OS,
        T,
        true,
        "Approve a pending playbook item",
    ),
    m(
        "skills.list",
        G,
        ADMIN,
        NS,
        T,
        false,
        "Built-in and tenant skill packs",
    ),
    m(
        "skills.upsert",
        G,
        ADMIN,
        NS,
        T,
        true,
        "Create or change a tenant skill pack",
    ),
    m(
        "tasks.create",
        G,
        LEADERS,
        NS,
        T,
        true,
        "Create a cross-department task",
    ),
    m(
        "tasks.get",
        G,
        Access::Member,
        NS,
        T,
        false,
        "One task with items, progress and artifacts",
    ),
    m(
        "tasks.list",
        G,
        Access::Member,
        NS,
        T,
        false,
        "Tasks in the caller's scopes",
    ),
    m(
        "signoffs.pending",
        G,
        LEAD,
        NS,
        T,
        false,
        "Sign-offs waiting on the caller's department",
    ),
    m(
        "signoffs.decide",
        G,
        LEAD,
        OS,
        T,
        true,
        "Approve or reject for the caller's department",
    ),
    m(
        "runs.start",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Start an agent run",
    ),
    m(
        "runs.get",
        G,
        Access::Member,
        NS,
        S,
        false,
        "A run with its steps, traces and budgets",
    ),
    m(
        "runs.cancel",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Cancel a run",
    ),
    m(
        "runs.lease",
        G,
        Access::Server,
        NS,
        S,
        true,
        "Acquire, renew or release an artifact lease",
    ),
    m(
        "model.call",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Model proxy with the tenant's key, budget-checked",
    ),
    m(
        "approvals.pending",
        G,
        APPROVERS,
        NS,
        S,
        false,
        "Gated actions waiting for a decision",
    ),
    m(
        "approvals.decide",
        G,
        APPROVERS,
        NS,
        S,
        true,
        "Approve or deny a gated side effect from its preview",
    ),
    m(
        "actions.undo",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Reverse an action where the plugin supports it",
    ),
    m(
        "proposals.list",
        G,
        APPROVERS,
        NS,
        BIZ,
        false,
        "Ambient notifications, questions and proposals",
    ),
    m(
        "proposals.decide",
        G,
        APPROVERS,
        OS,
        BIZ,
        true,
        "Act on an ambient proposal",
    ),
    m(
        "triggers.list",
        G,
        ADMIN_LEAD,
        NS,
        BIZ,
        false,
        "Ambient trigger rules",
    ),
    m(
        "triggers.upsert",
        G,
        ADMIN_LEAD,
        OS,
        BIZ,
        true,
        "Create or change an ambient trigger rule",
    ),
    m(
        "audit.query",
        G,
        AUDITORS,
        NS,
        T,
        false,
        "Read the tenant's audit log",
    ),
    m(
        "evals.results",
        G,
        ADMIN,
        NS,
        S,
        false,
        "Latest eval runs per suite",
    ),
    m(
        "dispatch.call",
        G,
        Access::Member,
        NS,
        S,
        true,
        "One plugin tool call with step id and idempotency key",
    ),
    m(
        "relay.claim",
        G,
        Access::Member,
        OS,
        S,
        true,
        "Claim an offered relay job; returns the sealed envelope",
    ),
    m(
        "relay.heartbeat",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Keep a claimed relay job alive",
    ),
    m(
        "relay.complete",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Return a signed relay result",
    ),
    m(
        "relay.fail",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Give a relay job back with a reason",
    ),
    m(
        "relay.settings.get",
        G,
        Access::Member,
        NS,
        S,
        false,
        "The member's relay share, hours and allowed providers",
    ),
    m(
        "relay.settings.set",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Change the member's relay share, hours and allowed providers",
    ),
    m(
        "relay.providers.set",
        G,
        ADMIN,
        OS,
        S,
        true,
        "Providers allowed to take relay jobs for a scope",
    ),
    m(
        "usage.report",
        G,
        Access::Member,
        NS,
        S,
        true,
        "Batched usage per day and provider",
    ),
    m(
        "usage.query",
        G,
        Access::Member,
        NS,
        S,
        false,
        "Usage for the member, a department or the tenant, by role",
    ),
];

/// Notifications on the gateway and app links.
pub const PUSHES: &[PushDecl] = &[
    PushDecl {
        name: "sync.delta",
        purpose: "A numbered delta for a scope",
    },
    PushDecl {
        name: "scope.revoked",
        purpose: "The member lost a scope; delete its partition",
    },
    PushDecl {
        name: "key.rotated",
        purpose: "A scope key rotated",
    },
    PushDecl {
        name: "task.updated",
        purpose: "A task changed state",
    },
    PushDecl {
        name: "signoff.requested",
        purpose: "A department sign-off is waiting",
    },
    PushDecl {
        name: "approval.requested",
        purpose: "A gated action is waiting for approval",
    },
    PushDecl {
        name: "run.updated",
        purpose: "A run changed state",
    },
    PushDecl {
        name: "lease.changed",
        purpose: "An artifact lease changed hands",
    },
    PushDecl {
        name: "brief.ready",
        purpose: "A brief was refreshed",
    },
    PushDecl {
        name: "proposal.created",
        purpose: "An ambient proposal was created",
    },
    PushDecl {
        name: "tool.changed",
        purpose: "A tool definition changed and is blocked",
    },
    PushDecl {
        name: "connection.expired",
        purpose: "A plugin connection needs sign-in again",
    },
    PushDecl {
        name: "relay.offer",
        purpose: "A relay job this device may claim",
    },
    PushDecl {
        name: "permission.requested",
        purpose: "A coding agent asks for a permission (app link)",
    },
    PushDecl {
        name: "agent.update",
        purpose: "A coding session's text, tool calls, plan and turn end (app link)",
    },
    PushDecl {
        name: "terminal.output",
        purpose: "Output from a terminal, base64 (app link)",
    },
    PushDecl {
        name: "terminal.exited",
        purpose: "A terminal's shell ended (app link)",
    },
];

pub fn find(name: &str) -> Option<&'static MethodDecl> {
    METHODS.iter().find(|m| m.name == name)
}
