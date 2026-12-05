#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests may unwrap; production code may not
//! The programming workspace: project files stay inside the project, terminals run a real shell, and a
//! coding agent's permission requests follow the README (edits inside the project go ahead; the rest asks).
use library_core::ErrorCode;
use library_node::{
    ide::{Ide, agent::Agents, terminal::Terminals, workspace::Workspace},
    providers::{Harness, process::Scratch},
};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::mpsc;

fn project() -> (Scratch, Workspace) {
    let dir = Scratch::new().unwrap();
    std::fs::create_dir_all(dir.0.join("src/inner")).unwrap();
    std::fs::create_dir_all(dir.0.join(".git")).unwrap();
    std::fs::write(dir.0.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(dir.0.join("README.md"), "# hi\n").unwrap();
    std::fs::write(dir.0.join("blob.bin"), [0u8, 1, 2]).unwrap();
    let w = Workspace::open(dir.0.to_str().unwrap()).unwrap();
    (dir, w)
}

#[test]
fn a_project_lists_folders_first_and_hides_git() {
    let (_d, w) = project();
    let names: Vec<(String, String)> = w
        .list("")
        .unwrap()
        .into_iter()
        .map(|e| (e.name, e.path))
        .collect();
    assert_eq!(
        names,
        vec![
            ("src".into(), "src".into()),
            ("blob.bin".into(), "blob.bin".into()),
            ("README.md".into(), "README.md".into()),
        ]
    );
    let inner: Vec<String> = w.list("src").unwrap().into_iter().map(|e| e.path).collect();
    assert_eq!(inner, vec!["src/inner", "src/main.rs"]);
}

#[test]
fn files_are_read_and_saved_inside_the_project_only() {
    let (d, w) = project();
    assert_eq!(w.read("src/main.rs").unwrap(), "fn main() {}\n");
    w.write("src/main.rs", "fn main() { println!(\"hi\"); }\n")
        .unwrap();
    assert!(
        std::fs::read_to_string(d.0.join("src/main.rs"))
            .unwrap()
            .contains("println")
    );
    w.write("src/new.rs", "// new\n").unwrap();
    assert_eq!(w.read("src/new.rs").unwrap(), "// new\n");
    for bad in [
        "../outside.txt",
        "src/../../outside.txt",
        "/etc/passwd",
        "C:\\Windows\\win.ini",
        "..\\x",
    ] {
        assert!(w.read(bad).is_err(), "{bad}");
        assert!(w.write(bad, "x").is_err(), "{bad}");
        assert!(w.list(bad).is_err(), "{bad}");
    }
    assert!(!d.0.parent().unwrap().join("outside.txt").exists());
    assert_eq!(
        w.read("blob.bin").unwrap_err().code,
        ErrorCode::InvalidParams
    );
    assert_eq!(
        w.write("no/such/dir/x.rs", "x").unwrap_err().code,
        ErrorCode::NotFound
    );
    assert_eq!(w.read("missing.rs").unwrap_err().code, ErrorCode::NotFound);
}

#[cfg(unix)]
#[test]
fn a_symlink_that_leads_out_of_the_project_is_refused() {
    let (d, w) = project();
    let outside = Scratch::new().unwrap();
    std::fs::write(outside.0.join("secret.txt"), "secret").unwrap();
    std::os::unix::fs::symlink(&outside.0, d.0.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.0.join("secret.txt"), d.0.join("secret-link")).unwrap();
    assert!(w.read("link/secret.txt").is_err());
    assert!(w.read("secret-link").is_err());
    assert!(w.write("secret-link", "overwritten").is_err());
    assert!(w.write("link/new.txt", "x").is_err());
    assert!(w.list("link").is_err());
    assert_eq!(
        std::fs::read_to_string(outside.0.join("secret.txt")).unwrap(),
        "secret"
    );
    assert!(!outside.0.join("new.txt").exists());
}

async fn wait_for(rx: &mut mpsc::UnboundedReceiver<Value>, pred: impl Fn(&Value) -> bool) -> Value {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let v = rx.recv().await.expect("events closed");
            if pred(&v) {
                return v;
            }
        }
    })
    .await
    .expect("event did not arrive")
}

#[tokio::test]
async fn a_terminal_runs_the_members_shell_in_the_project() {
    use base64::Engine as _;
    let (d, _w) = project();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let t = Terminals::default();
    let id = t.open(&d.0, 100, 30, tx).unwrap();
    // The typed text never contains the answer, so finding it means the shell ran the command.
    let cmd = if cfg!(windows) {
        "Write-Output (40+2)\r"
    } else {
        "echo $((40+2))\n"
    };
    t.input(id, cmd).unwrap();
    t.resize(id, 120, 40).unwrap();
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut seen = String::new();
    tokio::time::timeout(Duration::from_secs(30), async {
        while !seen.contains("42") {
            let v = rx.recv().await.unwrap();
            if v["method"] == "terminal.output" && v["params"]["id"] == id {
                seen.push_str(&String::from_utf8_lossy(
                    &b64.decode(v["params"]["data"].as_str().unwrap()).unwrap(),
                ));
            }
        }
    })
    .await
    .expect("the shell did not answer");
    t.close(id).unwrap();
    wait_for(&mut rx, |v| {
        v["method"] == "terminal.exited" && v["params"]["id"] == id
    })
    .await;
    assert!(
        t.input(id, "x").is_err(),
        "a closed terminal takes no input"
    );
}

/// A scripted coding agent: edits a file inside the project, then asks to run a shell command, and reports
/// what the client answered to each permission request.
fn coding_agent(dir: &std::path::Path, root: &std::path::Path) -> PathBuf {
    let script = dir.join("coder.py");
    let inside = root.join("src").join("main.rs");
    let outside = dir.join("elsewhere.txt");
    std::fs::write(
        &script,
        format!(
            r#"
import sys, json
INSIDE, OUTSIDE = {inside:?}, {outside:?}
def send(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def update(u): send({{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s1","update":u}}}})
OPTS = [{{"optionId":"accept","name":"Allow","kind":"allow_once"}},{{"optionId":"reject","name":"Deny","kind":"reject_once"}}]
def ask(i, tool, extra):
    tc = {{"toolCallId": tool, "title": "t"}}; tc.update(extra)
    send({{"jsonrpc":"2.0","id":i,"method":"session/request_permission","params":{{"sessionId":"s1","toolCall":tc,"options":OPTS}}}})
    while True:
        r = json.loads(sys.stdin.readline())
        if r.get("id") == i and "method" not in r: return r["result"]["outcome"]
prompt_id = None
for line in sys.stdin:
    m = json.loads(line)
    meth, i = m.get("method"), m.get("id")
    if meth == "initialize": send({{"jsonrpc":"2.0","id":i,"result":{{"protocolVersion":1}}}})
    elif meth == "session/new": send({{"jsonrpc":"2.0","id":i,"result":{{"sessionId":"s1","configOptions":[]}}}})
    elif meth == "session/cancel": pass
    elif meth == "session/prompt":
        update({{"sessionUpdate":"tool_call","toolCallId":"e1","title":"Edit","kind":"edit","status":"pending","locations":[{{"path":INSIDE}}]}})
        a = ask(900, "e1", {{}})
        update({{"sessionUpdate":"tool_call_update","toolCallId":"e1","status":"completed","content":[{{"type":"diff","path":INSIDE,"oldText":"a","newText":"b"}}]}})
        update({{"sessionUpdate":"tool_call","toolCallId":"e2","title":"Edit outside","kind":"edit","status":"pending","locations":[{{"path":OUTSIDE}}]}})
        b = ask(901, "e2", {{}})
        update({{"sessionUpdate":"tool_call","toolCallId":"x1","title":"Run","kind":"execute","status":"pending"}})
        c = ask(902, "x1", {{"rawInput": {{"command": "cargo test"}}}})
        update({{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":json.dumps([a, b, c])}}}})
        send({{"jsonrpc":"2.0","id":i,"result":{{"stopReason":"end_turn"}}}})
"#
        ),
    )
    .unwrap();
    script
}

fn python() -> Option<PathBuf> {
    ["python3", "python"]
        .iter()
        .find_map(|p| library_node::providers::process::resolve(p, None))
}

#[tokio::test]
async fn edits_inside_the_project_go_ahead_and_everything_else_asks_the_member() {
    let Some(py) = python() else { return };
    let (d, w) = project();
    let tools = Scratch::new().unwrap();
    let script = coding_agent(&tools.0, &d.0);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let agents = Agents::default();
    let started = agents
        .start_with(
            &w,
            Harness::KiroAcp,
            &py,
            &[script.to_str().unwrap()],
            None,
            None,
            tx.clone(),
        )
        .await
        .unwrap();
    let id = started["id"].as_u64().unwrap();
    agents.prompt(id, "fix it", tx.clone()).unwrap();
    assert!(
        agents.prompt(id, "again", tx.clone()).is_err(),
        "one turn at a time"
    );

    let auto = wait_for(&mut rx, |v| v["params"]["kind"] == "auto_allowed").await;
    assert_eq!(
        auto["params"]["files"][0],
        json!({"path": "src/main.rs", "inside": true})
    );
    let diff = wait_for(&mut rx, |v| {
        v["params"]["tool_id"] == "e1" && v["params"]["status"] == "completed"
    })
    .await;
    assert_eq!(diff["params"]["content"][0]["file"], "src/main.rs");

    // An edit outside the project is the member's call.
    let outside = wait_for(&mut rx, |v| v["method"] == "permission.requested").await;
    assert_eq!(outside["params"]["tool_id"], "e2");
    assert_eq!(outside["params"]["files"][0]["inside"], false);
    let req = outside["params"]["request_id"]
        .as_str()
        .unwrap()
        .to_string();
    agents.decide(id, &req, "reject").unwrap();
    assert!(
        agents.decide(id, &req, "accept").is_err(),
        "a request is answered once"
    );

    // So is a shell command, shown with the exact command.
    let run = wait_for(&mut rx, |v| v["method"] == "permission.requested").await;
    assert_eq!(run["params"]["command"], "cargo test");
    assert_eq!(run["params"]["options"][0]["id"], "accept");
    agents
        .decide(id, run["params"]["request_id"].as_str().unwrap(), "accept")
        .unwrap();

    let said = wait_for(&mut rx, |v| v["params"]["kind"] == "message").await;
    let outcomes: Value = serde_json::from_str(said["params"]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        outcomes,
        json!([
            {"outcome": "selected", "optionId": "accept"},
            {"outcome": "selected", "optionId": "reject"},
            {"outcome": "selected", "optionId": "accept"},
        ])
    );
    let end = wait_for(&mut rx, |v| v["params"]["kind"] == "turn_end").await;
    assert_eq!(end["params"]["stop_reason"], "end_turn");
    agents.close(id).unwrap();
    wait_for(&mut rx, |v| v["params"]["kind"] == "closed").await;
    assert!(agents.prompt(id, "hello?", tx).is_err());
}

#[tokio::test]
async fn nothing_works_before_a_folder_is_open_and_opening_needs_a_real_folder() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let ide = Arc::new(Ide::new(tx));
    for m in ["local.fs.list", "local.terminal.open", "local.agent.start"] {
        assert_eq!(
            ide.handle(m, &json!({"harness": "kiro"}))
                .await
                .unwrap_err()
                .code,
            ErrorCode::Unavailable,
            "{m}"
        );
    }
    assert_eq!(
        ide.handle("local.workspace.current", &json!({}))
            .await
            .unwrap(),
        Value::Null
    );
    assert!(
        ide.handle("local.workspace.open", &json!({"path": "relative/dir"}))
            .await
            .is_err()
    );
    let (d, _w) = project();
    let info = ide
        .handle(
            "local.workspace.open",
            &json!({"path": d.0.to_str().unwrap()}),
        )
        .await
        .unwrap();
    assert_eq!(info["name"], d.0.file_name().unwrap().to_str().unwrap());
    let listed = ide.handle("local.fs.list", &json!({})).await.unwrap();
    assert_eq!(listed["entries"][0]["kind"], "dir");
    assert!(
        ide.handle("local.agent.start", &json!({"harness": "vim"}))
            .await
            .is_err()
    );
}
