//! What the node does on its own once a member is signed in: keep every scope's replica in sync, rebuild the
//! local brain from them, and find a verified, locked model for answers.
use crate::{
    brain::Brain,
    device::DeviceKeys,
    diskcrypt,
    keychain::SecretStore,
    link::{Link, LinkState, Transport},
    providers::{Harness, locked},
    relay_worker::RelayApi,
    rpc::Node,
    sync::ScopeSync,
};
use library_core::{ScopeId, TenantId};
use serde_json::json;
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Notify;

/// Where this member's replicas live: `LIBRARY_DATA_DIR`, else the OS's per-user data folder.
pub fn data_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LIBRARY_DATA_DIR") {
        return PathBuf::from(d);
    }
    if cfg!(windows) {
        if let Some(l) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(l).join("Library");
        }
    } else if let Some(x) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(x).join("library");
    } else if let Some(h) = std::env::var_os("HOME") {
        return PathBuf::from(h)
            .join(".local")
            .join("share")
            .join("library");
    }
    std::env::temp_dir().join("library")
}

/// Syncs every scope the member holds, every 20 seconds and whenever `wake` is notified (a delta arrived).
pub async fn sync_loop<T: Transport + Send + Sync + 'static>(
    link: Arc<Link<T>>,
    node: Arc<Node<T>>,
    store: Arc<dyn SecretStore>,
    wake: Arc<Notify>,
) {
    let base = data_dir().join("replicas");
    let mut syncs: HashMap<ScopeId, ScopeSync> = HashMap::new();
    let mut tenant: Option<TenantId> = None;
    loop {
        tokio::select! {
            () = wake.notified() => {}
            () = tokio::time::sleep(Duration::from_secs(20)) => {}
        }
        if link.state().await != LinkState::Online {
            continue;
        }
        let Ok(who) = link
            .call("session.whoami", json!({}), None, Duration::from_secs(10))
            .await
        else {
            continue;
        };
        let Some(t) = who["tenant_id"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .map(TenantId)
        else {
            continue;
        };
        if tenant != Some(t) {
            syncs.clear(); // another member signed in on this device
            tenant = Some(t);
        }
        let scopes: Vec<ScopeId> = who["scopes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str()?.parse().ok().map(ScopeId))
            .collect();
        let Ok(keys) = DeviceKeys::load_or_create(store.as_ref()) else {
            continue;
        };
        let keys = Arc::new(keys);
        let _ = std::fs::create_dir_all(&base);
        let disk = diskcrypt::check(&base).await;
        for s in &scopes {
            let api: Arc<dyn RelayApi> = link.clone();
            let sync = syncs.entry(*s).or_insert_with(|| {
                ScopeSync::new(api, keys.clone(), base.clone(), t, *s, disk.clone())
            });
            if let Err(e) = sync.sync_once().await {
                tracing::warn!(scope = %s.0, error = %e, "scope sync failed");
            }
        }
        let gone: Vec<ScopeId> = syncs
            .keys()
            .filter(|s| !scopes.contains(s))
            .copied()
            .collect();
        for s in gone {
            if let Some(sync) = syncs.remove(&s) {
                let _ = sync.revoke().await;
            }
        }
        let replicas: Vec<(ScopeId, &crate::replica::Replica)> = syncs
            .iter()
            .filter_map(|(s, y)| y.replica().map(|r| (*s, r)))
            .collect();
        node.set_brain(Arc::new(Brain::build(&replicas).await))
            .await;
    }
}

/// Finds a provider that passes the locked-mode attack test and sets it as the model for `local.ask`.
/// `LIBRARY_ASK_MODEL` picks one (`kiro:claude-haiku-5.5`, `grok:grok-4.7-build-fast`); otherwise Kiro, then Grok.
pub async fn find_ask_model<T: Transport + Send + Sync + 'static>(node: Arc<Node<T>>) {
    let wanted = std::env::var("LIBRARY_ASK_MODEL").ok();
    let candidates: Vec<(Harness, Option<String>)> =
        match wanted.as_deref().and_then(|w| w.split_once(':')) {
            Some(("grok", m)) => vec![(Harness::GrokHeadless, Some(m.to_string()))],
            Some((_, m)) => vec![(Harness::KiroAcp, Some(m.to_string()))],
            None => vec![
                (Harness::KiroAcp, Some("claude-haiku-5.5".into())),
                (Harness::GrokHeadless, Some("grok-4.7-build-fast".into())),
            ],
        };
    for (h, m) in candidates {
        if locked::verify(h, m.as_deref(), None).await.is_ok() {
            tracing::info!(harness = ?h, "answers will use a verified locked provider");
            node.set_ask_model(Arc::new(locked::ProviderModel {
                harness: h,
                model: m,
                effort: None,
            }))
            .await;
            return;
        }
    }
    tracing::warn!("no provider passed the locked-mode test; local.ask is off");
}
