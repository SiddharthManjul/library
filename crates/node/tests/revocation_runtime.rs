//! R1 exercises the real sync loop, local RPC and encrypted replicas. Only the
//! gateway is scripted. Each case runs in its own process so the debug-only
//! disk-encryption override and data directory never affect another test.
#![cfg(debug_assertions)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use library_core::{
    Delta, ErrorCode, Kind, LibraryError, Op, Plan, Role, ScopeId, TenantId, UserId,
    state::{genesis_root, next_root},
};
use library_node::{
    device::DeviceKeys,
    keychain::MemoryStore,
    link::{ConnectError, Connection, Link, Transport, now_secs},
    providers::process::Scratch,
    rpc::Node,
    runtime::sync_loop,
    session::StoredSession,
};
use library_protocol::{RpcRequest, RpcResponse, TokenPairWire, WhoAmI, relay::seal};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    process::Command,
    sync::{Notify, mpsc},
    task::JoinHandle,
};
use uuid::Uuid;

struct Call {
    request: RpcRequest,
    replies: mpsc::UnboundedSender<String>,
}
impl Call {
    fn reply(self, result: Result<Value, LibraryError>) {
        let id = self.request.id;
        let response = match result {
            Ok(v) => RpcResponse::ok(id, v),
            Err(e) => RpcResponse::err(id, e),
        };
        assert!(
            self.replies
                .send(serde_json::to_string(&response).unwrap())
                .is_ok()
        );
    }
}

struct Gateway(mpsc::UnboundedSender<Call>);
struct Socket {
    calls: mpsc::UnboundedSender<Call>,
    tx: mpsc::UnboundedSender<String>,
    rx: mpsc::UnboundedReceiver<String>,
}
impl Transport for Gateway {
    type Conn = Socket;
    async fn connect(&self, _: &str) -> Result<Socket, ConnectError> {
        let (tx, rx) = mpsc::unbounded_channel();
        Ok(Socket {
            calls: self.0.clone(),
            tx,
            rx,
        })
    }
    async fn refresh(&self, _: &str) -> Result<TokenPairWire, LibraryError> {
        panic!("unexpected refresh")
    }
}
impl Connection for Socket {
    async fn send(&mut self, text: String) -> bool {
        self.calls
            .send(Call {
                request: serde_json::from_str(&text).unwrap(),
                replies: self.tx.clone(),
            })
            .is_ok()
    }
    async fn recv(&mut self) -> Option<String> {
        self.rx.recv().await
    }
}

struct Device {
    store: Arc<MemoryStore>,
    tenant: TenantId,
    user: UserId,
    lost: ScopeId,
    kept: ScopeId,
}

impl Device {
    fn new() -> Self {
        let this = Self {
            store: Arc::new(MemoryStore::new()),
            tenant: TenantId::new(),
            user: UserId::new(),
            lost: ScopeId::new(),
            kept: ScopeId::new(),
        };
        StoredSession {
            tenant_id: this.tenant,
            user_id: this.user,
            access: "fixture".into(),
            refresh: "fixture".into(),
            access_expires_at: now_secs() + 900,
        }
        .save(&*this.store)
        .unwrap();
        this
    }
    fn partition(&self) -> PathBuf {
        library_node::runtime::data_dir()
            .join("replicas")
            .join(self.tenant.0.to_string())
            .join(self.lost.0.to_string())
    }
    fn both(&self) -> Value {
        json!([self.lost, self.kept])
    }
    fn kept_only(&self) -> Value {
        json!([self.kept])
    }

    async fn start(&self) -> Running<'_> {
        let (tx, mut calls) = mpsc::unbounded_channel();
        let (link, _) = Link::new(Gateway(tx), self.store.clone()).unwrap();
        let link = Arc::new(link);
        link.connect(now_secs()).await.unwrap();
        let node = Arc::new(Node::new(link.clone()));
        let wake = Arc::new(Notify::new());
        let task = tokio::spawn(sync_loop(
            link.clone(),
            node.clone(),
            self.store.clone(),
            wake.clone(),
        ));
        wake.notify_one();
        let pending = receive(&mut calls).await;
        assert_eq!(pending.request.method, "session.whoami");
        Running {
            device: self,
            link,
            node,
            wake,
            task,
            calls,
            pending: Some(pending),
        }
    }

    fn key(&self, scope: ScopeId) -> Value {
        let device = DeviceKeys::load_or_create(&*self.store).unwrap();
        let binding = Uuid::new_v5(&scope.0, &1_i32.to_be_bytes());
        let key = if scope == self.lost { [1; 32] } else { [2; 32] };
        let sealed = seal(&device.sealing_public(), binding, &key).unwrap();
        json!({"scope_id":scope,"key_version":1,"sealed":STANDARD.encode(sealed)})
    }
}

fn subscription(scope: ScopeId, seq: i64) -> Value {
    if seq == 1 {
        return json!({"status":"ok","deltas":[]});
    }
    assert_eq!(seq, 0);
    let delta = Delta {
        scope_id: scope,
        seq: 1,
        ops: vec![Op::Create {
            kind: Kind::Entity,
            id: Uuid::new_v5(&scope.0, b"fixture"),
            data: json!({"kind":"customer","name":"lighthouse","summary":null,"external_ids":{}})
                .as_object()
                .unwrap()
                .clone(),
        }],
    };
    let root = next_root(&genesis_root(scope), &delta).unwrap();
    json!({"status":"ok","deltas":[{"seq":1,"ops":delta.ops,"state_root":hex::encode(root)}]})
}

async fn receive(calls: &mut mpsc::UnboundedReceiver<Call>) -> Call {
    tokio::time::timeout(Duration::from_secs(25), calls.recv())
        .await
        .expect("sync loop stalled")
        .expect("sync loop stopped")
}

struct Running<'a> {
    device: &'a Device,
    link: Arc<Link<Gateway>>,
    node: Arc<Node<Gateway>>,
    wake: Arc<Notify>,
    task: JoinHandle<()>,
    calls: mpsc::UnboundedReceiver<Call>,
    pending: Option<Call>,
}

impl Running<'_> {
    async fn stop(self) {
        self.task.abort();
        assert!(matches!(self.task.await,Err(e) if e.is_cancelled()));
    }

    fn begin(&mut self, scopes: Value) {
        let mut who = serde_json::to_value(WhoAmI {
            tenant_id: self.device.tenant,
            user_id: self.device.user,
            roles: vec![Role::Member],
            scopes: vec![],
            plan: Plan::Team,
        })
        .unwrap();
        who["scopes"] = scopes;
        self.pending.take().unwrap().reply(Ok(who));
        // Queue another pass. Its first request is a deterministic barrier:
        // the previous pass has finished publishing, with no arbitrary sleeps.
        self.wake.notify_one();
    }

    async fn finish(&mut self, deny_lost_key: bool) {
        let mut denied = false;
        loop {
            let call = receive(&mut self.calls).await;
            if call.request.method == "session.whoami" {
                self.pending = Some(call);
                assert_eq!(denied, deny_lost_key);
                return;
            }
            let scope: ScopeId =
                serde_json::from_value(call.request.params["scope_id"].clone()).unwrap();
            assert!(scope == self.device.lost || scope == self.device.kept);
            let response = match call.request.method.as_str() {
                "sync.key" if deny_lost_key && scope == self.device.lost => {
                    denied = true;
                    Err(LibraryError::new(
                        ErrorCode::ScopeDenied,
                        "Scope unavailable.",
                    ))
                }
                "sync.key" => Ok(self.device.key(scope)),
                "sync.subscribe" => Ok(subscription(
                    scope,
                    call.request.params["applied_seq"].as_i64().unwrap(),
                )),
                _ => panic!("unexpected gateway method"),
            };
            call.reply(response);
        }
    }

    async fn sync(&mut self, scopes: Value) {
        self.begin(scopes);
        self.finish(false).await;
    }

    async fn local(&self, method: &str, params: Value) -> RpcResponse {
        self.node
            .handle(RpcRequest {
                jsonrpc: "2.0".into(),
                id: 1,
                method: method.into(),
                params,
                idempotency_key: None,
            })
            .await
    }

    async fn visible(&self) -> Vec<ScopeId> {
        let response = self
            .local("local.context", json!({"query":"lighthouse"}))
            .await;
        response.result.expect("expected a readable Brain")["slices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| serde_json::from_value(s["scope_id"].clone()).unwrap())
            .collect()
    }

    async fn seed(&mut self) {
        self.sync(self.device.both()).await;
        let visible = self.visible().await;
        assert!(visible.contains(&self.device.lost) && visible.contains(&self.device.kept));
        assert!(self.device.partition().is_dir());
    }
}

// Use a fresh working directory and a private, relative data root. The parent
// removes the sandbox after all child handles, including engine workers, exit.
macro_rules! isolated {
    ($name:ident, $device:ident, $body:block) => {
        #[tokio::test]
        async fn $name() {
            let Some(case) = std::env::var_os("LIBRARY_TEST_SYNC_CHILD") else {
                let scratch = Scratch::new().unwrap();
                std::fs::write(scratch.0.join("case"), stringify!($name)).unwrap();
                let mut child = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", stringify!($name), "--nocapture"])
                    .current_dir(&scratch.0)
                    .env("LIBRARY_TEST_SYNC_CHILD", stringify!($name))
                    .env("LIBRARY_TEST_SYNC_DIR", &scratch.0)
                    .env("LIBRARY_DATA_DIR", "data")
                    .env("LIBRARY_DEV_ALLOW_UNENCRYPTED_DISK", "1")
                    .env("LIBRARY_DISABLE_PROVIDERS", "1")
                    .kill_on_drop(true)
                    .spawn()
                    .unwrap();
                let status = tokio::time::timeout(Duration::from_secs(50), child.wait())
                    .await
                    .expect("isolated sync test timed out")
                    .unwrap();
                assert!(status.success(), "isolated sync regression failed");
                assert!(scratch.0.join("passed").is_file(), "child did not run the selected case");
                return;
            };
            assert_eq!(case, stringify!($name));
            let scratch = PathBuf::from(std::env::var_os("LIBRARY_TEST_SYNC_DIR").unwrap());
            assert_eq!(std::fs::canonicalize(".").unwrap(), scratch.canonicalize().unwrap());
            assert_eq!(std::fs::read_to_string("case").unwrap(), stringify!($name));
            assert_eq!(library_node::runtime::data_dir(), PathBuf::from("data"));
            std::fs::create_dir("data").unwrap();
            let $device = Device::new();
            $body
            std::fs::write("passed", b"ok").unwrap();
        }
    };
}

isolated!(
    polling_removes_only_the_lost_scope_and_allows_a_later_regrant,
    d,
    {
        let mut run = d.start().await;
        run.seed().await;
        run.sync(d.kept_only()).await;
        assert_eq!(run.visible().await, vec![d.kept]);
        assert!(!d.partition().try_exists().unwrap());
        run.seed().await;
        run.stop().await;
    }
);

isolated!(startup_removes_a_scope_lost_while_the_node_was_closed, d, {
    let mut run = d.start().await;
    run.seed().await;
    run.stop().await;
    assert!(d.partition().is_dir());
    // Reconstruct the node, link and sync loop from the same store and disk.
    // There was no notification and no in-memory list survives.
    let mut restarted = d.start().await;
    restarted.sync(d.kept_only()).await;
    assert_eq!(restarted.visible().await, vec![d.kept]);
    assert!(
        !d.partition().try_exists().unwrap(),
        "startup left the revoked partition on disk"
    );
    restarted.stop().await;
});

isolated!(malformed_scope_lists_cannot_authorize_deletion, d, {
    let mut run = d.start().await;
    run.seed().await;
    run.sync(json!([d.kept, "invalid-scope-id"])).await;
    assert!(
        d.partition().is_dir(),
        "an invalid permission reply deleted a valid partition"
    );
    run.stop().await;
});

isolated!(a_denied_key_cannot_leave_old_records_searchable, d, {
    let mut run = d.start().await;
    run.seed().await;
    // Permission changed between whoami and the key request.
    run.begin(d.both());
    run.finish(true).await;
    assert_eq!(
        run.visible().await,
        vec![d.kept],
        "the denied scope remained searchable"
    );
    run.stop().await;
});

isolated!(access_stops_before_syncing_other_scopes, d, {
    let mut run = d.start().await;
    run.seed().await;
    run.begin(d.kept_only());
    // Hold the next network call open. Its arrival proves the new membership
    // was received, without relying on an elapsed-time threshold.
    let call = receive(&mut run.calls).await;
    assert_eq!(call.request.params["scope_id"], json!(d.kept));
    assert!(
        !run.visible().await.contains(&d.lost),
        "revoked records remained readable during unrelated sync"
    );
    run.stop().await;
});

isolated!(
    a_sync_interrupted_by_sign_out_cannot_publish_to_the_next_member,
    d,
    {
        let mut run = d.start().await;
        run.seed().await;
        run.begin(d.both());
        let old = receive(&mut run.calls).await;
        assert_eq!(old.request.method, "sync.key");
        assert!(
            run.local("session.sign_out", json!({}))
                .await
                .result
                .is_some()
        );
        let next_user = UserId::new();
        run.link
            .sign_in(StoredSession {
                tenant_id: d.tenant,
                user_id: next_user,
                access: "next".into(),
                refresh: "next".into(),
                access_expires_at: now_secs() + 900,
            })
            .await
            .unwrap();
        // The previous connection may already be closed. Even if its reply arrives,
        // the new member has no permission to read the previous member's records.
        let scope = serde_json::from_value(old.request.params["scope_id"].clone()).unwrap();
        let late = RpcResponse::ok(old.request.id, d.key(scope));
        let _ = old.replies.send(serde_json::to_string(&late).unwrap());
        run.wake.notify_one();
        loop {
            let call = receive(&mut run.calls).await;
            if call.request.method == "session.whoami" {
                break;
            }
            call.reply(Err(LibraryError::new(
                ErrorCode::ScopeDenied,
                "Scope unavailable.",
            )));
        }
        assert_eq!(run.link.identity().await, Some((d.tenant, next_user)));
        let response = run
            .local("local.context", json!({"query":"lighthouse"}))
            .await;
        if let Some(result) = response.result {
            assert!(
                result["slices"].as_array().unwrap().is_empty(),
                "old sync published records to a different member"
            );
        } else {
            assert!(
                matches!(
                    response.error.and_then(|e| e.data).map(|e| e.code),
                    Some(
                        ErrorCode::Unavailable
                            | ErrorCode::PermissionDenied
                            | ErrorCode::ScopeDenied
                            | ErrorCode::Unauthenticated
                    )
                ),
                "expected an explicit denial or an unavailable Brain"
            );
        }
        run.stop().await;
    }
);

#[cfg(windows)]
async fn check_locked_cleanup(d: &Device, restart: bool) {
    use std::os::windows::fs::OpenOptionsExt;
    let mut run = d.start().await;
    run.seed().await;
    let blocker = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(d.partition().join("locked"))
        .unwrap();
    run.sync(d.kept_only()).await;
    assert_eq!(run.visible().await, vec![d.kept]);
    assert!(
        d.partition().try_exists().unwrap(),
        "fixture must prevent deletion"
    );
    if restart {
        run.stop().await;
        run = d.start().await;
    }
    drop(blocker);
    run.sync(d.kept_only()).await;
    assert_eq!(run.visible().await, vec![d.kept]);
    assert!(
        !d.partition().try_exists().unwrap(),
        "cleanup was forgotten once the file lock cleared"
    );
    run.stop().await;
}

#[cfg(windows)]
isolated!(locked_partition_cleanup_retries_on_the_next_pass, d, {
    check_locked_cleanup(&d, false).await;
});

#[cfg(windows)]
isolated!(locked_partition_cleanup_resumes_after_restart, d, {
    check_locked_cleanup(&d, true).await;
});
