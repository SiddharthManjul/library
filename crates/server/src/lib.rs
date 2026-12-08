//! Wires every crate into one server: the gateway with its method handlers, the webhook routes, and the
//! background loops (delta fan-out, snapshots, event subscriptions, extraction jobs, relay offers).
pub mod dev;

use library_core::{
    BoxFuture, Call, DeviceId, ErrorCode, LibraryError, ObjectStore, PushSink, RequestCtx,
    RpcHandler, ScopeId, TenantId,
};
use library_gateway::Gateway;
use library_projector::{EventRef, Projector};
use library_relay::{Accept, Accepted, Relay, RelayHandler};
use library_sequencer::{DeltaFeed, Sequencer, StateQueries, SyncHandler};
use serde_json::Value;
use sqlx::PgPool;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

/// Sends a method to the crate that owns it, by name.
pub struct Methods {
    pub relay: Arc<RelayHandler>,
    pub sync: Arc<SyncHandler>,
}

impl RpcHandler for Methods {
    fn subscribed(&self, ctx: &RequestCtx, generation: u64, scope: ScopeId) {
        self.sync.subscribed(ctx, generation, scope);
    }

    fn reconciled(&self, ctx: &RequestCtx, generation: u64) {
        self.sync.reconciled(ctx, generation);
    }

    fn unsubscribed(&self, ctx: &RequestCtx, generation: u64, scope: ScopeId) {
        self.sync.unsubscribed(ctx, generation, scope);
    }

    fn disconnected(&self, device: DeviceId, generation: u64) {
        self.sync.disconnected(device, generation);
    }

    fn call<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        call: Call,
    ) -> BoxFuture<'a, Result<Value, LibraryError>> {
        let m = call.method.as_str();
        if m.starts_with("relay.") || m.starts_with("usage.") {
            self.relay.call(ctx, call)
        } else if m.starts_with("sync.") {
            self.sync.call(ctx, call)
        } else {
            Box::pin(async {
                Err(LibraryError::new(
                    ErrorCode::Unavailable,
                    "This is not available yet.",
                ))
            })
        }
    }
}

/// Pushes through the gateway's hub once the gateway exists (handlers are built before it).
#[derive(Default)]
pub struct LatePush(OnceLock<Arc<Gateway>>);
impl LatePush {
    pub fn set(&self, gw: Arc<Gateway>) {
        let _ = self.0.set(gw);
    }
}
impl PushSink for LatePush {
    fn push_to(&self, device: DeviceId, generation: u64, name: &str, payload: Value) -> bool {
        self.0
            .get()
            .is_some_and(|g| g.hub().push_to(device, generation, name, payload))
    }

    fn push(&self, d: DeviceId, name: &str, payload: Value) -> bool {
        self.0
            .get()
            .is_some_and(|g| g.hub().notify(d, name, payload))
    }
}

/// The projector as the relay's sink for checked extractions.
pub struct ProjectAccept(pub Projector);
impl Accept for ProjectAccept {
    fn accept<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        a: Accepted<'a>,
    ) -> BoxFuture<'a, Result<(), LibraryError>> {
        Box::pin(async move {
            let ev = EventRef {
                id: a.event,
                scope: a.scope,
                source: a.source,
                kind: a.kind,
                occurred_at: a.occurred_at,
                payload: a.payload,
            };
            self.0
                .project(ctx, &ev, a.extraction, a.occurred_at)
                .await
                .map(|_| ())
        })
    }
}

fn system(tenant: TenantId, scope: ScopeId) -> RequestCtx {
    RequestCtx {
        tenant_id: tenant,
        principal: library_core::Principal::System,
        roles: vec![],
        scopes: vec![scope],
        plan: library_core::Plan::Starter,
        taint: library_core::Taint::Clean,
        trace_id: library_core::TraceId::new(),
        device_id: None,
    }
}

/// Every committed delta goes to subscribed devices.
pub async fn fan_out_loop(pool: PgPool, sync: Arc<SyncHandler>) {
    loop {
        let Ok(mut feed) = DeltaFeed::connect(&pool).await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        while let Ok(n) = feed.next().await {
            sync.fan_out(n).await;
        }
    }
}

/// Every new event becomes an extraction job, then is offered to eligible devices.
pub async fn extraction_loop(app: PgPool, relay: Arc<Relay>, push: Arc<dyn PushSink>) {
    loop {
        let Ok(mut feed) = library_ingest::EventFeed::connect(&app).await else {
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        };
        while let Ok((event, t, s)) = feed.next().await {
            let ctx = system(t, s);
            if relay
                .enqueue_extraction(&ctx, s, event, "event arrived")
                .await
                .is_ok()
                && let Ok(offers) = relay.offers(&ctx, s).await
            {
                for (job, devices) in offers {
                    for d in devices {
                        push.push(
                            DeviceId(d),
                            "relay.offer",
                            serde_json::json!({"job_id": job}),
                        );
                    }
                }
            }
        }
    }
}

/// Snapshots every minute for scopes that are due.
pub async fn snapshot_loop(seq: Arc<Sequencer>, store: Arc<dyn ObjectStore>) {
    loop {
        let _ = seq
            .snapshot_due(store.as_ref(), library_sequencer::SNAPSHOT_AFTER_SECS)
            .await;
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Builds the method handlers and the projector-backed relay from the role pools.
pub struct Pools {
    pub app: PgPool,
    pub auth: PgPool,
    pub sequencer: PgPool,
    pub vault: PgPool,
    pub ingest: PgPool,
    pub relay: PgPool,
}

pub struct Built {
    pub methods: Arc<Methods>,
    pub relay: Arc<Relay>,
    pub sync: Arc<SyncHandler>,
    pub sequencer: Arc<Sequencer>,
    pub push: Arc<LatePush>,
}

pub fn build(p: &Pools, vault: Arc<library_vault::Vault>, store: Arc<dyn ObjectStore>) -> Built {
    let sequencer = Arc::new(Sequencer::new(p.sequencer.clone()));
    let projector = Projector::new(
        sequencer.clone(),
        Arc::new(StateQueries::new(p.app.clone())),
        p.app.clone(),
    );
    let relay = Arc::new(Relay::new(
        p.relay.clone(),
        Arc::new(ProjectAccept(projector)),
    ));
    let push = Arc::new(LatePush::default());
    let sync = Arc::new(SyncHandler::new(
        p.app.clone(),
        Arc::new(library_authz::PgPermissions::new(p.auth.clone())),
        store,
        vault.clone(),
        vault,
        push.clone(),
    ));
    let methods = Arc::new(Methods {
        relay: Arc::new(RelayHandler::new(relay.clone(), p.app.clone())),
        sync: sync.clone(),
    });
    Built {
        methods,
        relay,
        sync,
        sequencer,
        push,
    }
}
