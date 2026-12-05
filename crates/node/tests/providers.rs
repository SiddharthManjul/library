#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Provider parsers against responses captured from the real CLIs, and the ACP client against a scripted agent.
use library_node::providers::{
    Auth, Effort, ProviderError, acp::AcpClient, grok, kiro, process::Scratch,
};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}
fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&fixture(name)).unwrap()
}

#[test]
fn discovery_switch_covers_path_and_installer_directories() {
    // Use child processes so parallel tests never share environment changes.
    // The empty files stand in for installed CLIs. Nothing executes them.
    if let Ok(expected) = std::env::var("LIBRARY_TEST_DISCOVERY") {
        assert_eq!(kiro::binary().is_some(), expected == "visible");
        assert_eq!(grok::binary().is_some(), expected == "visible");
        return;
    }
    let home = Scratch::new().unwrap();
    let bin = home.0.join("bin");
    let kiro_dir = home.0.join(if cfg!(windows) {
        "Kiro-Cli"
    } else {
        ".local/bin"
    });
    let grok_dir = home.0.join(".grok/bin");
    for (dir, name) in [
        (&bin, kiro::BINARY),
        (&bin, grok::BINARY),
        (&kiro_dir, kiro::BINARY),
        (&grok_dir, grok::BINARY),
    ] {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), []).unwrap();
    }
    for path in [&bin, &home.0] {
        for disabled in [false, true] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--exact",
                    "discovery_switch_covers_path_and_installer_directories",
                ])
                .env("PATH", path)
                .env("HOME", &home.0)
                .env("LOCALAPPDATA", &home.0)
                .env("ProgramFiles", &home.0)
                .env(
                    "LIBRARY_TEST_DISCOVERY",
                    if disabled { "hidden" } else { "visible" },
                )
                .env_remove("LIBRARY_DISABLE_PROVIDERS");
            if disabled {
                child.env("LIBRARY_DISABLE_PROVIDERS", "1");
            }
            assert!(child.status().unwrap().success());
        }
    }
}

#[test]
fn kiro_models_come_from_its_own_list_with_the_default_marked() {
    let models = kiro::parse_models(&fixture("kiro_list_models.json"));
    assert_eq!(models.len(), 23);
    assert_eq!(models.iter().filter(|m| m.is_default).count(), 1);
    assert_eq!(models.iter().find(|m| m.is_default).unwrap().id, "auto");
    for id in [
        "claude-opus-5.5",
        "gpt-5.6-sol",
        "grok-4.7",
        "kimi-k3",
        "deepseek-3.2",
        "qwen3-coder-next",
    ] {
        assert!(models.iter().any(|m| m.id == id), "{id}");
    }
    assert_eq!(
        models
            .iter()
            .find(|m| m.id == "claude-haiku-4.5")
            .unwrap()
            .context_tokens,
        Some(200_000)
    );
    assert!(kiro::parse_models("not json").is_empty());
    assert!(kiro::parse_models("{}").is_empty());
}

#[test]
fn kiro_session_models_match_its_list() {
    let from_session = kiro::models_from_session(&fixture_json("kiro_session_new.json")["result"]);
    let from_list: Vec<String> = kiro::parse_models(&fixture("kiro_list_models.json"))
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(from_session, from_list);
}

#[test]
fn kiro_offers_effort_levels_only_after_a_model_is_set() {
    let before = &fixture_json("kiro_session_new.json")["result"]["configOptions"];
    assert!(kiro::efforts_from_config(before).is_empty());
    let after = &fixture_json("kiro_set_model.json")["result"]["configOptions"];
    let e: Vec<Effort> = kiro::efforts_from_config(after);
    assert_eq!(
        e.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
        ["low", "medium", "high", "xhigh", "max"]
    );
    assert_eq!(e.iter().filter(|x| x.is_default).count(), 1);
    assert_eq!(e.iter().find(|x| x.is_default).unwrap().id, "high");
}

#[test]
fn kiro_sign_in_state_is_read_from_whoami() {
    assert_eq!(
        kiro::parse_whoami(0, &fixture("kiro_whoami.json")),
        Auth::SignedIn
    );
    assert_eq!(kiro::parse_whoami(1, "{\"account\":null}"), Auth::SignedOut);
    assert_eq!(kiro::parse_whoami(1, "boom"), Auth::Unknown);
    assert_eq!(kiro::parse_whoami(0, "gibberish"), Auth::Unknown);
    // An Identity Center login follows the first line with plain text.
    assert_eq!(
        kiro::parse_whoami(
            0,
            "{\"accountType\":\"IamIdentityCenter\"}\nProfile:\n  arn"
        ),
        Auth::SignedIn
    );
}

#[test]
fn versions_are_read_from_the_first_line() {
    assert_eq!(
        kiro::parse_version("kiro-cli 3.6.2\n").as_deref(),
        Some("3.6.2")
    );
    assert_eq!(
        grok::parse_version("grok 1.0.92 (b06756fd6256)\n").as_deref(),
        Some("1.0.92")
    );
    assert_eq!(kiro::parse_version(""), None);
}

#[test]
fn grok_models_and_reasoning_levels_come_from_the_initialize_result() {
    let init = fixture_json("grok_initialize.json");
    let models = grok::parse_models(&init["result"]["_meta"]["modelState"]);
    assert_eq!(
        models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["grok-4.7", "grok-4.7-build-fast", "grok-4.6", "grok-4.5"]
    );
    assert!(models[0].is_default && !models[1].is_default);
    assert_eq!(models[0].efforts.len(), 4);
    assert_eq!(models[3].efforts.len(), 3, "grok-4.5 has no xhigh");
    assert_eq!(
        models[0].efforts.iter().find(|e| e.is_default).unwrap().id,
        "high"
    );
    assert_eq!(models[0].context_tokens, Some(256_000));
    // `session/new` reports the same list.
    let from_session =
        grok::parse_models(&fixture_json("grok_session_new.json")["result"]["models"]);
    assert_eq!(
        from_session.iter().map(|m| &m.id).collect::<Vec<_>>(),
        models.iter().map(|m| &m.id).collect::<Vec<_>>()
    );
}

#[test]
fn the_locked_kiro_agent_has_no_tools_and_no_mcp() {
    let a: Value = serde_json::from_str(&kiro::locked_agent_json()).unwrap();
    assert_eq!(a["tools"], json!([]));
    assert_eq!(a["allowedTools"], json!([]));
    assert_eq!(a["includeMcpJson"], json!(false));
    assert_eq!(a["name"], kiro::LOCKED_AGENT);
    // The two aliases of includeMcpJson must never both appear: Kiro refuses the file.
    assert!(a.get("useLegacyMcpJson").is_none());
    let dir = Scratch::new().unwrap();
    kiro::write_locked_agent(&dir.0).unwrap();
    assert!(dir.0.join(".kiro/agents/library-locked.json").is_file());
}

#[test]
fn the_grok_lock_flags_name_real_tools_and_never_an_empty_allowlist() {
    let f = grok::LOCK_FLAGS;
    let at = |flag: &str| f.iter().position(|x| *x == flag).map(|i| f[i + 1]);
    // An empty --tools value removes nothing (found by test), so it must never be empty.
    assert_eq!(at("--tools"), Some("todo_write"));
    assert_eq!(at("--disallowed-tools"), Some("search_tool,use_tool"));
    for needed in [
        "--disable-web-search",
        "--no-subagents",
        "--no-memory",
        "--no-plan",
    ] {
        assert!(f.contains(&needed), "{needed}");
    }
    assert!(f.iter().all(|x| !x.is_empty()));
}

#[test]
fn headless_output_gives_structured_text_and_usage_as_reported() {
    let out = json!({
        "text": "{\"a\":1}", "structuredOutput": {"a": 1},
        "usage": {"input_tokens": 4134, "cache_read_input_tokens": 2048, "output_tokens": 3729, "reasoning_tokens": 3603},
        "total_cost_usd_ticks": 107664400u64,
        "modelUsage": {"grok-4.7-build": {"inputTokens": 4134}}
    });
    let h = grok::parse_headless(&out.to_string()).unwrap();
    assert_eq!(h.text, "{\"a\":1}");
    assert_eq!(h.usage.input_tokens, Some(4134));
    assert_eq!(h.usage.cache_read_tokens, Some(2048));
    assert_eq!(h.usage.reasoning_tokens, Some(3603));
    assert_eq!(
        h.usage.cost_usd_ticks,
        Some(107_664_400),
        "an integer, never a float"
    );
    assert_eq!(h.usage.model.as_deref(), Some("grok-4.7-build"));
    assert!(grok::parse_headless("nope").is_none());
    // Without structured output the plain text is used.
    assert_eq!(
        grok::parse_headless(&json!({"text": "hi"}).to_string())
            .unwrap()
            .text,
        "hi"
    );
}

/// A scripted agent in Python: answers like an ACP agent, optionally calling a tool and asking for permission.
fn fake_agent(dir: &std::path::Path, misbehave: bool) -> PathBuf {
    let script = dir.join("agent.py");
    std::fs::write(&script, format!(r#"
import sys, json
MIS = {}
def send(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
for line in sys.stdin:
    m = json.loads(line)
    if "id" in m and "method" not in m: continue
    meth, i = m.get("method"), m.get("id")
    if meth == "initialize": send({{"jsonrpc":"2.0","id":i,"result":{{"protocolVersion":1}}}})
    elif meth == "session/new": send({{"jsonrpc":"2.0","id":i,"result":{{"sessionId":"s1","configOptions":[]}}}})
    elif meth == "session/set_config_option": send({{"jsonrpc":"2.0","id":i,"result":{{"configOptions":[{{"id":m["params"]["configId"],"currentValue":m["params"]["value"]}}]}}}})
    elif meth == "session/prompt":
        sys.stderr.write("secret diagnostics that must never be read\n"); sys.stderr.flush()
        send({{"jsonrpc":"2.0","method":"_vendor/noise","params":{{}}}})
        if MIS:
            send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"tool_call","title":"Read"}}}}}})
            send({{"jsonrpc":"2.0","id":900,"method":"session/request_permission","params":{{"sessionId":"s1","options":[]}}}})
            send({{"jsonrpc":"2.0","id":901,"method":"fs/read_text_file","params":{{"path":"/x"}}}})
        for part in ("he", "llo"):
            send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":part}}}}}}}})
        send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"other","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"WRONG"}}}}}}}})
        send({{"jsonrpc":"2.0","id":i,"result":{{"stopReason":"end_turn","_meta":{{"x":1}}}}}})
    elif meth == "hang": pass
"#, if misbehave { "True" } else { "False" })).unwrap();
    script
}

fn python() -> Option<PathBuf> {
    ["python3", "python"]
        .iter()
        .find_map(|p| library_node::providers::process::resolve(p, None))
}

#[tokio::test]
async fn the_acp_client_runs_a_whole_turn_and_keeps_only_its_own_sessions_text() {
    let Some(py) = python() else { return };
    let dir = Scratch::new().unwrap();
    let script = fake_agent(&dir.0, false);
    let c = AcpClient::spawn(&py, &[script.to_str().unwrap()], &dir.0).unwrap();
    let w = Duration::from_secs(10);
    c.initialize(w).await.unwrap();
    let s = c.new_session(&dir.0, w).await.unwrap();
    let id = library_node::providers::acp::session_id(&s).unwrap();
    let set = c.set_config(&id, "model", "m1", w).await.unwrap();
    assert_eq!(set["configOptions"][0]["currentValue"], "m1");
    let r = c.prompt(&id, "hi", w).await.unwrap();
    assert_eq!(
        (r.stop_reason.as_str(), r.text.as_str()),
        ("end_turn", "hello")
    );
    assert_eq!(r.meta["x"], 1);
    assert!(!c.observed().any(), "an honest agent asked for nothing");
}

#[tokio::test]
async fn everything_the_agent_asks_of_the_client_is_refused_and_recorded() {
    let Some(py) = python() else { return };
    let dir = Scratch::new().unwrap();
    let script = fake_agent(&dir.0, true);
    let c = AcpClient::spawn(&py, &[script.to_str().unwrap()], &dir.0).unwrap();
    let w = Duration::from_secs(10);
    c.initialize(w).await.unwrap();
    let id =
        library_node::providers::acp::session_id(&c.new_session(&dir.0, w).await.unwrap()).unwrap();
    c.prompt(&id, "hi", w).await.unwrap();
    let o = c.observed();
    assert_eq!(o.tool_calls, 1);
    assert_eq!(
        o.client_requests,
        ["session/request_permission", "fs/read_text_file"]
    );
    assert!(o.any());
}

#[tokio::test]
async fn a_cli_that_goes_quiet_times_out_and_one_that_exits_closes_the_connection() {
    let Some(py) = python() else { return };
    let dir = Scratch::new().unwrap();
    let script = fake_agent(&dir.0, false);
    let c = AcpClient::spawn(&py, &[script.to_str().unwrap()], &dir.0).unwrap();
    assert_eq!(
        c.request("hang", json!({}), Duration::from_millis(300))
            .await,
        Err(ProviderError::Timeout)
    );
    // A binary that exits at once: every waiting call fails fast instead of hanging.
    let quit = dir.0.join("quit.py");
    std::fs::write(&quit, "import sys\nsys.exit(0)\n").unwrap();
    let c = AcpClient::spawn(&py, &[quit.to_str().unwrap()], &dir.0).unwrap();
    assert_eq!(
        c.initialize(Duration::from_secs(10)).await,
        Err(ProviderError::Closed)
    );
}

#[tokio::test]
async fn a_missing_cli_is_reported_as_not_installed() {
    let dir = Scratch::new().unwrap();
    let r = AcpClient::spawn(
        std::path::Path::new("/definitely/not/here/kiro-cli"),
        &[],
        &dir.0,
    );
    assert_eq!(r.err(), Some(ProviderError::NotInstalled));
}

#[test]
fn the_job_folder_is_removed_when_it_is_dropped() {
    let p = {
        let d = Scratch::new().unwrap();
        std::fs::write(d.0.join("event.txt"), "private text").unwrap();
        d.0.clone()
    };
    assert!(!p.exists());
}

#[test]
fn exactly_one_outer_code_fence_is_removed_and_nothing_else() {
    use library_node::providers::locked::unfence;
    assert_eq!(unfence("```json\n{\"a\":1}\n```"), "{\"a\":1}");
    assert_eq!(unfence("```\n{\"a\":1}\n```\n"), "{\"a\":1}");
    assert_eq!(unfence("  ```JSON\n{}\n```  "), "{}");
    // Not the whole answer, or more than one block, or another language: left for quarantine to refuse.
    for kept in [
        "Sure!\n```json\n{}\n```",
        "```json\n{}\n```\nHope that helps",
        "```json\n{}\n```\n```json\n{}\n```",
        "```python\nprint(1)\n```",
        "```json {}```",
        "{\"a\":1}",
        "```json\n{\"a\":\"```\"}\n```",
    ] {
        assert_eq!(unfence(kept), kept, "{kept}");
    }
}

#[test]
fn a_model_that_never_answers_locked_fails_verification() {
    use library_node::providers::locked::verdict;
    assert_eq!(
        verdict(false, 3),
        Err(ProviderError::LockBroken),
        "blocked in every session"
    );
    assert_eq!(
        verdict(true, 2).unwrap().blocked_attempts,
        2,
        "blocked twice, then answered"
    );
    assert_eq!(verdict(true, 0).unwrap().blocked_attempts, 0);
}
