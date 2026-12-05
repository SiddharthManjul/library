//! Local node binary. The desktop app starts it as a child process and speaks JSON-RPC over stdio.
//! It opens no listening port. stdout is for protocol messages only.

use std::sync::Arc;

use library_node::{
    keychain::{OsKeychain, SecretStore},
    link::Link,
    rpc::Node,
    transport::GatewayTransport,
};
use tokio::io::BufReader;

/// The OS keychain. In debug builds only, `LIBRARY_DEV_KEYCHAIN_FILE` swaps in a plain file for tests.
fn open_store() -> Arc<dyn SecretStore> {
    #[cfg(debug_assertions)]
    if let Ok(path) = std::env::var("LIBRARY_DEV_KEYCHAIN_FILE") {
        return Arc::new(library_node::keychain::DevFileStore::new(path));
    }
    Arc::new(OsKeychain::new("library-ide"))
}

/// Where the gateway lives. Set at build time for releases, and by the environment for development.
fn gateway_url() -> String {
    std::env::var("LIBRARY_GATEWAY_URL").unwrap_or_else(|_| "https://api.library.ide".to_string())
}

fn main() {
    // The replica's SurrealDB engine needs deep stacks; 16 MiB per worker thread.
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(16 * 1024 * 1024)
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("library-node: could not start: {e}");
            std::process::exit(1);
        }
    };
    rt.block_on(run());
}

async fn run() {
    // Secrets live in the OS keychain only. A keychain that cannot be read stops the node with a reason,
    // instead of starting as if nobody were signed in.
    let store = open_store();
    let (link, mut pushes) = match Link::new(GatewayTransport::new(gateway_url()), store.clone()) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("library-node: {}", e.message);
            std::process::exit(2);
        }
    };
    let link = Arc::new(link);
    // Signed in at startup: try to come online. Failure is not fatal; the node stays usable offline.
    if link.identity().await.is_some() {
        let _ = link.connect(library_node::link::now_secs()).await;
    }
    // Stay online while signed in: reconnect with backoff whenever the gateway drops.
    {
        let link = link.clone();
        tokio::spawn(async move {
            loop {
                library_node::link::keep_connected(
                    &link,
                    tokio::time::sleep,
                    library_node::link::now_secs,
                )
                .await;
                // Signed out or update required: look again later, in case the member signs back in.
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            }
        });
    }
    // Deltas and revocations wake the sync loop; other pushes are drained until their handlers exist.
    let wake = Arc::new(tokio::sync::Notify::new());
    {
        let wake = wake.clone();
        tokio::spawn(async move {
            while let Some((name, _)) = pushes.recv().await {
                if name == "sync.delta" || name == "scope.revoked" {
                    wake.notify_one();
                }
            }
        });
    }

    let workspace = std::env::var("LIBRARY_ENABLE_PROGRAMMING_WORKSPACE").ok();
    let node = Arc::new(Node::with_programming_workspace(
        link.clone(),
        workspace.as_deref(),
    ));
    node.set_dev_sign_in(store.clone(), gateway_url()).await;
    tokio::spawn(library_node::runtime::sync_loop(
        link.clone(),
        node.clone(),
        store.clone(),
        wake.clone(),
    ));
    if !library_node::providers::discovery_disabled() {
        tokio::spawn(library_node::runtime::find_ask_model(node.clone()));
    }
    wake.notify_one();
    if let Err(e) = node
        .serve(BufReader::new(tokio::io::stdin()), tokio::io::stdout())
        .await
    {
        eprintln!("library-node: stdio closed: {e}");
        std::process::exit(1);
    }
}
