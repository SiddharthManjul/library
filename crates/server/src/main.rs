//! The server binary. Configuration comes from the environment; secrets are never logged.
//!   LIBRARY_LISTEN (default 127.0.0.1:8080), LIBRARY_PUBLIC_URL,
//!   DATABASE_URL_APP, _AUTH, _SEQUENCER, _VAULT, _INGEST, _RELAY (one per database role),
//!   LIBRARY_MASTER_KEYS (vault), LIBRARY_TOKEN_SEED (64 hex chars, access-token signing key),
//!   LIBRARY_GITHUB_WEBHOOK_SECRET (optional),
//!   LIBRARY_R2_ENDPOINT, LIBRARY_R2_BUCKET, LIBRARY_R2_ACCESS_KEY, LIBRARY_R2_SECRET_KEY, or LIBRARY_OBJECT_DIR.
use library_core::{AuditSink, ObjectStore};
use library_server::{Pools, build, extraction_loop, fan_out_loop, snapshot_loop};
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;

fn env(k: &str) -> Result<String, String> {
    std::env::var(k).map_err(|_| format!("{k} is not set"))
}

async fn pool(k: &str) -> Result<sqlx::PgPool, String> {
    PgPoolOptions::new()
        .max_connections(16)
        .connect_lazy(&env(k)?)
        .map_err(|_| format!("{k} is not a valid database URL"))
}

async fn run() -> Result<(), String> {
    let p = Pools {
        app: pool("DATABASE_URL_APP").await?,
        auth: pool("DATABASE_URL_AUTH").await?,
        sequencer: pool("DATABASE_URL_SEQUENCER").await?,
        vault: pool("DATABASE_URL_VAULT").await?,
        ingest: pool("DATABASE_URL_INGEST").await?,
        relay: pool("DATABASE_URL_RELAY").await?,
    };
    let keys = library_vault::MasterKeys::from_env()
        .map_err(|_| "LIBRARY_MASTER_KEYS is missing or malformed".to_string())?;
    let vault = Arc::new(library_vault::Vault::new(p.vault.clone(), keys));
    let store: Arc<dyn ObjectStore> = match std::env::var("LIBRARY_R2_ENDPOINT") {
        Ok(ep) => Arc::new(library_sequencer::S3Store::new(
            &ep,
            &env("LIBRARY_R2_BUCKET")?,
            "auto",
            &env("LIBRARY_R2_ACCESS_KEY")?,
            env("LIBRARY_R2_SECRET_KEY")?,
        )),
        Err(_) => Arc::new(library_sequencer::FsStore::new(env("LIBRARY_OBJECT_DIR")?)),
    };
    let seed: [u8; 32] = hex::decode(env("LIBRARY_TOKEN_SEED")?)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or("LIBRARY_TOKEN_SEED must be 64 hex characters")?;
    let b = build(&p, vault.clone(), store.clone());
    let sessions = Arc::new(library_authz::SessionService::new(
        p.auth.clone(),
        library_authz::TokenSigner::from_seed(seed),
    ));
    let sessions_for_dev = sessions.clone();
    let audit: Arc<dyn AuditSink> = Arc::new(library_audit::AuditLog::new(p.app.clone()));
    let gw = Arc::new(library_gateway::Gateway::new(
        library_gateway::GatewayConfig::default(),
        p.auth.clone(),
        p.app.clone(),
        sessions,
        b.methods.clone(),
        audit,
        Arc::new(library_gateway::SystemClock),
    ));
    b.push.set(gw.clone());
    let ingest = Arc::new(library_ingest::Ingest::new(
        library_ingest::Routes::new(p.ingest.clone()),
        library_ingest::EventStore::new(p.app.clone()),
        vault,
        std::env::var("LIBRARY_GITHUB_WEBHOOK_SECRET")
            .ok()
            .map(String::into_bytes),
    ));
    tokio::spawn(fan_out_loop(p.app.clone(), b.sync.clone()));
    tokio::spawn(extraction_loop(
        p.app.clone(),
        b.relay.clone(),
        b.push.clone(),
    ));
    tokio::spawn(snapshot_loop(b.sequencer.clone(), store));
    let mut routes = library_gateway::router(gw).merge(library_ingest::http::router(ingest));
    if std::env::var("LIBRARY_DEV_SIGNIN").as_deref() == Ok("1") {
        tracing::warn!("development sign-in is on: anyone who can reach this server can sign in");
        let admin = pool("DATABASE_URL_DEV_ADMIN").await?;
        let dev = library_server::dev::Dev {
            admin,
            sessions: sessions_for_dev.clone(),
            events: library_ingest::EventStore::new(p.app.clone()),
            projector: library_projector::Projector::new(
                b.sequencer.clone(),
                Arc::new(library_sequencer::StateQueries::new(p.app.clone())),
                p.app.clone(),
            ),
        };
        routes = routes.merge(library_server::dev::router(Arc::new(dev)));
    }
    let app = routes.into_make_service_with_connect_info::<std::net::SocketAddr>();
    let addr = std::env::var("LIBRARY_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|_| format!("cannot listen on {addr}"))?;
    tracing::info!(addr = %addr, "library-server listening");
    axum::serve(listener, app)
        .await
        .map_err(|_| "the server stopped".to_string())
}

#[tokio::main]
async fn main() {
    // Every log line passes the redactor; a redactor that cannot load withholds lines rather than leak.
    library_telemetry::init_tracing(std::io::stderr, true);
    if let Err(e) = run().await {
        eprintln!("library-server: {e}");
        std::process::exit(1);
    }
}
