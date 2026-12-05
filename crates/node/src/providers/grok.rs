//! Grok Build. Two harnesses: `grok agent stdio` (ACP, for coding) and `grok -p` (headless, lockable).
use super::{Auth, Effort, Harness, Model, ProviderError, Status, Usage, acp::AcpClient, process};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub const BINARY: &str = "grok";
const WAIT: Duration = Duration::from_secs(60);

pub fn binary() -> Option<PathBuf> {
    if super::discovery_disabled() {
        return None;
    }
    // The installer puts it in ~/.grok/bin, which a GUI-launched app may not have on PATH.
    process::resolve(BINARY, None).or_else(|| {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
        let dir = PathBuf::from(home).join(".grok").join("bin");
        process::resolve(BINARY, Some(&dir.into_os_string()))
    })
}

/// `grok 1.0.92 (b06756fd6256)` -> `1.0.92`.
pub fn parse_version(out: &str) -> Option<String> {
    out.lines()
        .next()?
        .split_whitespace()
        .nth(1)
        .map(str::to_string)
}

/// Models and reasoning levels from the `modelState` Grok reports in `initialize` (and `session/new`).
pub fn parse_models(model_state: &Value) -> Vec<Model> {
    let current = model_state
        .get("currentModelId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    model_state
        .get("availableModels")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let id = m.get("modelId")?.as_str()?.to_string();
                    let meta = m.get("_meta").cloned().unwrap_or(Value::Null);
                    let efforts = meta
                        .get("reasoningEfforts")
                        .and_then(Value::as_array)
                        .map(|e| {
                            e.iter()
                                .filter_map(|e| {
                                    Some(Effort {
                                        id: e.get("value")?.as_str()?.to_string(),
                                        label: e
                                            .get("label")
                                            .and_then(Value::as_str)
                                            .unwrap_or_default()
                                            .to_string(),
                                        is_default: e
                                            .get("default")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(false),
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    Some(Model {
                        name: m
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or(&id)
                            .to_string(),
                        is_default: id == current,
                        context_tokens: meta.get("totalContextTokens").and_then(Value::as_u64),
                        efforts,
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Reads Grok's account and models by starting its ACP route and authenticating with the cached login.
pub async fn status() -> Status {
    let mut s = Status {
        harness: Harness::GrokAcp,
        installed: false,
        version: None,
        auth: Auth::Unknown,
        models: vec![],
    };
    let Some(bin) = binary() else { return s };
    let Some((0, v)) = process::run_to_end(&bin, &["--version"], Duration::from_secs(10)).await
    else {
        return s;
    };
    s.installed = true;
    s.version = parse_version(&v);
    let Ok(dir) = process::Scratch::new() else {
        return s;
    };
    let Ok(client) = AcpClient::spawn(&bin, &["agent", "stdio"], &dir.0) else {
        return s;
    };
    let Ok(init) = client.initialize(WAIT).await else {
        return s;
    };
    s.auth = match client.authenticate("cached_token", WAIT).await {
        Ok(_) => Auth::SignedIn,
        Err(ProviderError::Rejected) => Auth::SignedOut,
        Err(_) => Auth::Unknown,
    };
    if s.auth == Auth::SignedIn {
        s.models = init
            .pointer("/_meta/modelState")
            .map(parse_models)
            .unwrap_or_default();
    }
    s
}

/// An open Grok ACP session (coding). Grok's ACP route ignores tool restrictions, so this is never a relay job.
pub struct Session {
    pub client: AcpClient,
    pub id: String,
}

pub async fn open(
    cwd: &Path,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<Session, ProviderError> {
    let bin = binary().ok_or(ProviderError::NotInstalled)?;
    let client = AcpClient::spawn(&bin, &["agent", "stdio"], cwd)?;
    client.initialize(WAIT).await?;
    client
        .authenticate("cached_token", WAIT)
        .await
        .map_err(|e| {
            if e == ProviderError::Rejected {
                ProviderError::SignedOut
            } else {
                e
            }
        })?;
    let new = client.new_session(cwd, WAIT).await?;
    let id = super::acp::session_id(&new).ok_or(ProviderError::Protocol)?;
    for (config, value) in [("model", model), ("reasoning_effort", effort)] {
        let Some(value) = value else { continue };
        let r = client.set_config(&id, config, value, WAIT).await?;
        let taken = r
            .get("configOptions")
            .and_then(Value::as_array)
            .and_then(|a| {
                a.iter()
                    .find(|o| o.get("id").and_then(Value::as_str) == Some(config))
            })
            .and_then(|o| o.get("currentValue")?.as_str().map(str::to_string));
        if taken.as_deref() != Some(value) {
            return Err(ProviderError::Rejected);
        }
    }
    Ok(Session { client, id })
}

/// Grok 1.0.96 keeps a full-text index of every session (`sessions/session_search.sqlite`), and
/// `sessions delete` leaves the deleted text in the file's free space. Locked jobs are never indexed.
pub const LOCK_ENV: [(&str, &str); 1] = [("GROK_SESSION_SEARCH", "0")];
/// The flags that lock `grok -p`: one inert tool, the meta-tools that reach others removed, and web,
/// subagents, memory and plan mode off. An unknown tool name only warns and removes nothing, so any
/// stderr output is treated as a broken lock by the caller.
pub const LOCK_FLAGS: [&str; 12] = [
    "--tools",
    "todo_write",
    "--disallowed-tools",
    "search_tool,use_tool",
    "--disable-web-search",
    "--no-subagents",
    "--no-memory",
    "--no-plan",
    "--max-turns",
    "3",
    "--output-format",
    "json",
];

/// What `grok -p` returned, in the JSON output format.
#[derive(Debug, Clone, PartialEq)]
pub struct Headless {
    pub text: String,
    pub usage: Usage,
}

pub fn parse_headless(out: &str) -> Option<Headless> {
    let v: Value = serde_json::from_str(out.trim()).ok()?;
    let text = match v.get("structuredOutput") {
        Some(s) if !s.is_null() => s.to_string(),
        _ => v.get("text")?.as_str()?.to_string(),
    };
    let u = v.get("usage").cloned().unwrap_or(Value::Null);
    let n = |k: &str| u.get(k).and_then(Value::as_u64);
    Some(Headless {
        text,
        usage: Usage {
            model: v
                .get("modelUsage")
                .and_then(Value::as_object)
                .and_then(|m| m.keys().next().cloned()),
            input_tokens: n("input_tokens"),
            output_tokens: n("output_tokens"),
            cache_read_tokens: n("cache_read_input_tokens"),
            reasoning_tokens: n("reasoning_tokens"),
            cost_usd_ticks: v.get("total_cost_usd_ticks").and_then(Value::as_u64),
            credits_micro: None,
            duration_ms: 0,
        },
    })
}

/// Grok names a folder's session record after the folder's path, percent-encoded.
pub fn session_record_name(cwd: &Path) -> String {
    let mut out = String::new();
    for b in cwd.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Removes what Grok kept about a job: the session by id, and the record it keeps for the job's own
/// throwaway folder (which holds the prompt history). Only a folder under the temp directory is touched.
pub async fn forget_job(cwd: &Path, session: Option<&str>) {
    let Some(bin) = binary() else { return };
    if let Some(id) = session {
        let _ = process::run_capture_env(
            &bin,
            &["sessions", "delete", id],
            cwd,
            Duration::from_secs(20),
            &LOCK_ENV,
        )
        .await;
    }
    if !cwd.starts_with(process::long_path(&std::env::temp_dir())) {
        return;
    }
    if let Some(home) = process::home() {
        let record = home
            .join(".grok")
            .join("sessions")
            .join(session_record_name(cwd));
        let _ = std::fs::remove_dir_all(record);
    }
}
