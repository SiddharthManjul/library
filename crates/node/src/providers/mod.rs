//! Provider runners: the member's own CLIs (Kiro, Grok Build), driven the way T3 Code drives them
//! (the Agent Client Protocol over a child process's stdio) and rewritten here in Rust.
//!
//! A provider has up to three harnesses. Which one may take a relay job is decided by an attack test,
//! not by what its flags claim (ADR 0014): Kiro V3 over ACP and Grok's headless mode can be locked;
//! Grok's ACP route cannot, so it is for coding work only.
pub mod acp;
pub mod grok;
pub mod kiro;
pub mod locked;
pub mod process;

use serde::Serialize;

/// Automated app launches must skip both PATH and installer-specific lookup.
/// This can only make a real CLI unavailable. Scripted fixtures use explicit paths.
pub fn discovery_disabled() -> bool {
    std::env::var("LIBRARY_DISABLE_PROVIDERS").as_deref() == Ok("1")
}

/// The CLIs Library can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Kiro,
    Grok,
}

/// How a provider is driven. Each is a separate, separately verified way to run the same CLI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    /// `kiro-cli acp --agent-engine=v3`: coding sessions, and locked relay jobs through a tool-less agent.
    KiroAcp,
    /// `grok agent stdio`: coding sessions. Its tool restrictions are not honored, so never for relay jobs.
    GrokAcp,
    /// `grok -p`: single-turn runs, lockable.
    GrokHeadless,
}

impl Harness {
    pub fn provider(self) -> Provider {
        match self {
            Harness::KiroAcp => Provider::Kiro,
            Harness::GrokAcp | Harness::GrokHeadless => Provider::Grok,
        }
    }
    /// Whether this harness can ever be locked. Whether it is, on this machine, is what verification decides.
    pub fn lockable(self) -> bool {
        !matches!(self, Harness::GrokAcp)
    }
}

/// A reasoning level a model offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Effort {
    pub id: String,
    pub label: String,
    pub is_default: bool,
}

/// One model a harness can run, as the CLI itself reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub context_tokens: Option<u64>,
    /// Empty when the model takes no reasoning setting, or the harness reports none before a session starts.
    pub efforts: Vec<Effort>,
}

/// Whether the CLI is signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    SignedIn,
    SignedOut,
    Unknown,
}

/// What a harness reported about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub harness: Harness,
    pub installed: bool,
    pub version: Option<String>,
    pub auth: Auth,
    pub models: Vec<Model>,
}

/// What a run used, as the provider reported it. Providers report different things, and nothing here is
/// converted between units: tokens and dollars for Grok, credits for Kiro.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Usage {
    pub model: Option<String>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    /// Grok's `costUsdTicks`: one tick is 1e-10 US dollars. An integer, never a float.
    pub cost_usd_ticks: Option<u64>,
    /// Kiro's metering, in millionths of a credit.
    pub credits_micro: Option<u64>,
    pub duration_ms: u64,
}

/// Why a provider call failed. Carries a category and never any text from the CLI or the job, because
/// both can hold untrusted or private text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("the CLI is not installed or could not be started")]
    NotInstalled,
    #[error("the CLI is not signed in")]
    SignedOut,
    #[error("the CLI closed its connection")]
    Closed,
    #[error("the CLI did not answer in time")]
    Timeout,
    #[error("the CLI sent something this version does not understand")]
    Protocol,
    #[error("the CLI refused the request")]
    Rejected,
    /// The run was not locked: a tool was called, the CLI asked the client for something, or it printed a
    /// warning about its lock flags. The answer is discarded.
    #[error("locked mode was not in force for this run")]
    LockBroken,
    #[error("the answer did not match the output schema")]
    BadOutput,
}
