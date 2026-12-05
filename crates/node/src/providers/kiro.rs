//! Kiro CLI: `kiro-cli acp --agent-engine=v3 --auth-method=cli`, as T3 Code runs it.
use super::{Auth, Effort, Harness, Model, ProviderError, Status, acp::AcpClient, process};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub const BINARY: &str = "kiro-cli";
pub const ACP_ARGS: [&str; 3] = ["acp", "--agent-engine=v3", "--auth-method=cli"];
/// Kiro's own default-engine is V2, which this client does not speak: V3 is always asked for.
pub const LOCKED_AGENT: &str = "library-locked";
const WAIT: Duration = Duration::from_secs(60);

pub fn binary() -> Option<PathBuf> {
    if super::discovery_disabled() {
        return None;
    }
    // The installers put it where a GUI-launched app (or a shell opened before the install) may not
    // have it on PATH: %LOCALAPPDATA%\Kiro-Cli or %ProgramFiles%\Kiro-Cli on Windows, ~/.local/bin on Linux.
    process::resolve(BINARY, None).or_else(|| {
        let dirs: Vec<PathBuf> = if cfg!(windows) {
            ["LOCALAPPDATA", "ProgramFiles"]
                .iter()
                .filter_map(std::env::var_os)
                .map(|d| PathBuf::from(d).join("Kiro-Cli"))
                .collect()
        } else {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".local").join("bin"))
                .into_iter()
                .collect()
        };
        let path = std::env::join_paths(dirs).ok()?;
        process::resolve(BINARY, Some(&path))
    })
}

/// An agent with no tools at all and no MCP servers. With `--trust-tools=` the tools would still be
/// there and only the permission gate would stand in the way; here there is nothing to call.
pub fn locked_agent_json() -> String {
    serde_json::json!({
        "name": LOCKED_AGENT,
        "description": "Library relay: no tools",
        "prompt": "You have no tools. Answer only from the text you are given.",
        "tools": [],
        "allowedTools": [],
        "includeMcpJson": false,
    })
    .to_string()
}

/// Writes the locked agent into a job's own folder, where Kiro finds it as a workspace agent.
pub fn write_locked_agent(dir: &Path) -> std::io::Result<()> {
    let agents = dir.join(".kiro").join("agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(
        agents.join(format!("{LOCKED_AGENT}.json")),
        locked_agent_json(),
    )
}

/// `kiro-cli 3.6.2` -> `3.6.2`.
pub fn parse_version(out: &str) -> Option<String> {
    out.lines()
        .next()?
        .split_whitespace()
        .last()
        .map(str::to_string)
}

/// `kiro-cli whoami -f json`: signed out prints `{"account":null}` and exits 1.
pub fn parse_whoami(code: i32, out: &str) -> Auth {
    if code != 0 {
        return if out.contains("\"account\":null") {
            Auth::SignedOut
        } else {
            Auth::Unknown
        };
    }
    match out
        .lines()
        .next()
        .and_then(|l| serde_json::from_str::<Value>(l.trim()).ok())
    {
        Some(v) if v.get("accountType").is_some() || v.get("email").is_some() => Auth::SignedIn,
        _ => Auth::Unknown,
    }
}

/// `kiro-cli chat --list-models -f json`.
pub fn parse_models(json: &str) -> Vec<Model> {
    let Ok(v) = serde_json::from_str::<Value>(json) else {
        return vec![];
    };
    let default = v
        .get("default_model")
        .and_then(Value::as_str)
        .unwrap_or("auto")
        .to_string();
    v.get("models")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let id = m.get("model_id")?.as_str()?.to_string();
                    Some(Model {
                        name: m
                            .get("model_name")
                            .and_then(Value::as_str)
                            .unwrap_or(&id)
                            .to_string(),
                        is_default: id == default,
                        context_tokens: m.get("context_window_tokens").and_then(Value::as_u64),
                        efforts: vec![],
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The reasoning levels of the `effortLevel` option, which Kiro offers only once a model that takes one is set.
pub fn efforts_from_config(config_options: &Value) -> Vec<Effort> {
    let Some(o) = config_options.as_array().and_then(|a| {
        a.iter()
            .find(|o| o.get("id").and_then(Value::as_str) == Some("effortLevel"))
    }) else {
        return vec![];
    };
    let current = o
        .get("currentValue")
        .and_then(Value::as_str)
        .unwrap_or_default();
    o.get("options")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|e| {
                    let id = e.get("value")?.as_str()?.to_string();
                    Some(Effort {
                        label: e
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or(&id)
                            .to_string(),
                        is_default: id == current,
                        id,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The models offered by a `session/new` result's `model` option (an alternative to the CLI listing).
pub fn models_from_session(result: &Value) -> Vec<String> {
    result
        .get("configOptions")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .find(|o| o.get("id").and_then(Value::as_str) == Some("model"))
        })
        .and_then(|o| o.get("options")?.as_array().cloned())
        .map(|a| {
            a.iter()
                .filter_map(|o| o.get("value")?.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub async fn status() -> Status {
    status_with(true).await
}

/// [`status`], with or without each model's reasoning levels (reading them takes a session per model).
pub async fn status_with(efforts: bool) -> Status {
    let mut s = Status {
        harness: Harness::KiroAcp,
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
    if let Some((c, o)) =
        process::run_to_end(&bin, &["whoami", "-f", "json"], Duration::from_secs(20)).await
    {
        s.auth = parse_whoami(c, &o);
    }
    // Signed out, `--list-models` would open a browser login, so it only runs for a confirmed account.
    if s.auth == Auth::SignedIn
        && let Some((0, o)) = process::run_to_end(
            &bin,
            &["chat", "--list-models", "-f", "json"],
            Duration::from_secs(30),
        )
        .await
    {
        s.models = parse_models(&o);
        if efforts {
            efforts_for_all(&mut s.models).await;
        }
    }
    s
}

/// An open Kiro V3 session: the process, its id, and the options it offered.
pub struct Session {
    pub client: AcpClient,
    pub id: String,
    pub options: Value,
}

/// Starts a Kiro V3 session in `cwd`. `agent` picks a `mode` (the locked agent for relay jobs); `model` and
/// `effort` are set when given. Every setting is read back, and a setting Kiro did not take is an error.
pub async fn open(
    cwd: &Path,
    agent: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<Session, ProviderError> {
    let bin = binary().ok_or(ProviderError::NotInstalled)?;
    let client = AcpClient::spawn(&bin, &ACP_ARGS, cwd)?;
    client.initialize(WAIT).await?;
    let new = client.new_session(cwd, WAIT).await?;
    let id = super::acp::session_id(&new).ok_or(ProviderError::Protocol)?;
    let mut options = new.get("configOptions").cloned().unwrap_or(Value::Null);
    for (config, value) in [("mode", agent), ("model", model), ("effortLevel", effort)] {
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
        options = r.get("configOptions").cloned().unwrap_or(options);
    }
    Ok(Session {
        client,
        id,
        options,
    })
}

/// Reasoning levels for every model, read from Kiro with no prompt sent (nothing is spent). Kiro offers
/// `effortLevel` only once a model is set, in the response or in a `config_option_update` just after it.
/// Each model gets a fresh session in one Kiro process: a reused session carries the previous model's
/// level over and hides each model's own default. Every session is deleted afterwards.
pub async fn efforts_for_all(models: &mut [Model]) {
    // Four Kiro processes side by side; one takes about five seconds per model.
    let per = models.len().div_ceil(4).max(1);
    futures_util::future::join_all(models.chunks_mut(per).map(efforts_for_chunk)).await;
}

async fn efforts_for_chunk(models: &mut [Model]) {
    let (Some(bin), Ok(dir)) = (binary(), process::Scratch::new()) else {
        return;
    };
    let Ok(client) = AcpClient::spawn(&bin, &ACP_ARGS, &dir.0) else {
        return;
    };
    if client.initialize(WAIT).await.is_err() {
        return;
    }
    let mut sessions = vec![];
    for m in models.iter_mut() {
        let Some(id) = client
            .new_session(&dir.0, WAIT)
            .await
            .ok()
            .and_then(|r| super::acp::session_id(&r))
        else {
            continue;
        };
        sessions.push(id.clone());
        let Ok(r) = client.set_config(&id, "model", &m.id, WAIT).await else {
            continue;
        };
        let mut e = efforts_from_config(r.get("configOptions").unwrap_or(&Value::Null));
        for _ in 0..8 {
            if !e.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
            if let Some(o) = client.announced_options(&id) {
                e = efforts_from_config(&o);
            }
        }
        m.efforts = e;
    }
    drop(client);
    for id in sessions {
        forget_session(&dir.0, &id).await;
    }
}

/// Deletes a stored session through Kiro's own CLI, run from the folder the session belongs to (Kiro keeps
/// sessions per folder). A job's prompt is in that session, so this must happen before the folder goes.
pub async fn forget_session(cwd: &Path, session: &str) -> bool {
    let Some(bin) = binary() else { return false };
    matches!(
        process::run_capture(
            &bin,
            &["chat", "--delete-session", session],
            cwd,
            Duration::from_secs(20)
        )
        .await,
        Some((0, _, _))
    )
}
