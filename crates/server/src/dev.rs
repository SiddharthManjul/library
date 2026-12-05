//! Development sign-in, for running Library before OAuth exists (P0-16). Only mounted when
//! `LIBRARY_DEV_SIGNIN=1`. Every email joins one demo company with two scopes and some demo facts.
//! It uses a superuser connection to create tenants and members, so it must never run in production.
use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use base64::{Engine, engine::general_purpose::STANDARD};
use library_authz::SessionService;
use library_core::{
    DeviceRegistration, Plan, Principal, RequestCtx, ScopeId, Taint, TenantId, TraceId, UserId,
};
use library_ingest::{Envelope, EventStore};
use library_projector::{EventRef, Projector};
use library_quarantine::{Entity, Extraction, Fact, SourceSpan};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

pub const DEMO_TENANT: Uuid = Uuid::from_u128(0x0000_0000_de00_4000_8000_0000_0000_0001);
pub const SCOPES: [(u128, &str); 2] = [
    (0x0000_0000_de00_4000_8000_0000_0000_0011, "Engineering"),
    (0x0000_0000_de00_4000_8000_0000_0000_0012, "Sales"),
];

pub struct Dev {
    pub admin: PgPool,
    pub sessions: Arc<SessionService>,
    pub events: EventStore,
    pub projector: Projector,
}

type Reply = Result<Json<Value>, (StatusCode, &'static str)>;

fn bad(_: impl std::fmt::Debug) -> (StatusCode, &'static str) {
    (StatusCode::BAD_REQUEST, "bad request")
}
fn fail(_: impl std::fmt::Debug) -> (StatusCode, &'static str) {
    (StatusCode::INTERNAL_SERVER_ERROR, "failed")
}

fn email_ok(e: &str) -> bool {
    e.len() <= 200 && e.contains('@') && !e.contains(char::is_whitespace)
}

impl Dev {
    async fn ensure_company(&self) -> Result<(), sqlx::Error> {
        let mut tx = self.admin.begin().await?;
        sqlx::query("INSERT INTO tenants (id, name) VALUES ($1, 'Demo company') ON CONFLICT (id) DO NOTHING").bind(DEMO_TENANT).execute(&mut *tx).await?;
        for (id, name) in SCOPES {
            sqlx::query("INSERT INTO scopes (id, tenant_id, kind, name) VALUES ($1, $2, 'department', $3) ON CONFLICT (id) DO NOTHING").bind(Uuid::from_u128(id)).bind(DEMO_TENANT).bind(name).execute(&mut *tx).await?;
        }
        tx.commit().await
    }

    /// Step 1: the member, by email. Returns the ids the device must sign over to register.
    async fn member(&self, email: &str, name: &str) -> Result<(Uuid, Uuid), sqlx::Error> {
        self.ensure_company().await?;
        let mut tx = self.admin.begin().await?;
        let user: Uuid = sqlx::query_scalar("INSERT INTO users (id, email, display_name) VALUES (gen_random_uuid(), $1, $2) ON CONFLICT (email) DO UPDATE SET display_name = EXCLUDED.display_name RETURNING id")
            .bind(email).bind(name).fetch_one(&mut *tx).await?;
        sqlx::query("INSERT INTO memberships (tenant_id, user_id, role) VALUES ($1, $2, 'admin') ON CONFLICT DO NOTHING").bind(DEMO_TENANT).bind(user).execute(&mut *tx).await?;
        for (id, _) in SCOPES {
            sqlx::query("INSERT INTO scope_members (tenant_id, scope_id, user_id, scope_role) VALUES ($1, $2, $3, 'lead') ON CONFLICT DO NOTHING").bind(DEMO_TENANT).bind(Uuid::from_u128(id)).bind(user).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok((DEMO_TENANT, user))
    }

    /// Demo content, once: a few signed-looking events projected into facts through the real sequencer.
    async fn seed(&self) {
        let ctx = |s: Uuid| RequestCtx {
            tenant_id: TenantId(DEMO_TENANT),
            principal: Principal::System,
            roles: vec![],
            scopes: vec![ScopeId(s)],
            plan: Plan::Team,
            taint: Taint::External,
            trace_id: TraceId::new(),
            device_id: None,
        };
        let demo: [(usize, &str, &str, &str, &str, &str); 6] = [
            (
                0,
                "github",
                "github.pull_request.opened",
                "ana",
                "opened",
                "Fix checkout timeout for customers in Europe",
            ),
            (
                0,
                "github",
                "github.pull_request.closed",
                "omar",
                "merged",
                "Add billing export",
            ),
            (
                0,
                "slack",
                "slack.message",
                "priya",
                "owns",
                "Onboarding redesign",
            ),
            (
                0,
                "slack",
                "slack.message",
                "ben",
                "decided",
                "Move the analytics dashboard launch to March 12",
            ),
            (
                1,
                "slack",
                "slack.message",
                "cleo",
                "mentions",
                "Acme renewal is at risk because their champion left",
            ),
            (
                1,
                "github",
                "github.issues.opened",
                "dev",
                "opened",
                "Initech asks for SSO with Okta before renewing",
            ),
        ];
        for (i, (scope_i, source, kind, who, rel, what)) in demo.iter().enumerate() {
            let scope = Uuid::from_u128(SCOPES[*scope_i].0);
            let payload = json!({"demo": true, "actor": who, "subject": what});
            let env = Envelope {
                tenant_id: TenantId(DEMO_TENANT),
                scope_id: ScopeId(scope),
                connection_id: None,
                source: (*source).into(),
                external_id: format!("demo-{i}"),
                kind: (*kind).into(),
                occurred_at: 1_795_000_000_000_000 + i as i64 * 3_600_000_000,
                payload: payload.as_object().cloned().unwrap_or_default(),
            };
            let Ok(library_ingest::Appended::New(event)) =
                self.events.append(&ctx(scope), &env).await
            else {
                continue;
            };
            let ex = Extraction {
                entities: vec![
                    Entity {
                        reference: "e1".into(),
                        kind: "person".into(),
                        name: (*who).into(),
                        external_ids: vec![],
                    },
                    Entity {
                        reference: "e2".into(),
                        kind: if *source == "github" {
                            "pull_request".into()
                        } else {
                            "project".into()
                        },
                        name: (*what).into(),
                        external_ids: vec![],
                    },
                ],
                facts: vec![Fact {
                    subject: "e1".into(),
                    relation: (*rel).into(),
                    object: Some("e2".into()),
                    statement: format!("{who} {rel} {what}"),
                    valid_from: env.occurred_at,
                    confidence_permille: 900,
                    source_span: SourceSpan { start: 0, end: 10 },
                }],
                taint: Taint::External,
                extractor_version: "demo-v1".into(),
                dropped_ids: 0,
                input_hash: [0; 32],
            };
            let ev = EventRef {
                id: event,
                scope: ScopeId(scope),
                source,
                kind,
                occurred_at: env.occurred_at,
                payload: &payload,
            };
            let _ = self
                .projector
                .project(&ctx(scope), &ev, &ex, env.occurred_at)
                .await;
        }
    }
}

async fn sign_in(State(d): State<Arc<Dev>>, Json(b): Json<Value>) -> Reply {
    let email = b["email"]
        .as_str()
        .filter(|e| email_ok(e))
        .ok_or((StatusCode::BAD_REQUEST, "email"))?;
    let name = b["name"]
        .as_str()
        .filter(|n| !n.is_empty() && n.len() <= 100)
        .unwrap_or(email);
    let (tenant, user) = d.member(email, name).await.map_err(fail)?;
    d.seed().await;
    Ok(Json(json!({"tenant_id": tenant, "user_id": user})))
}

async fn register(State(d): State<Arc<Dev>>, Json(b): Json<Value>) -> Reply {
    let tenant = TenantId(
        b["tenant_id"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or((StatusCode::BAD_REQUEST, "tenant"))?,
    );
    let user = UserId(
        b["user_id"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or((StatusCode::BAD_REQUEST, "user"))?,
    );
    let bytes = |k: &str| -> Option<Vec<u8>> { STANDARD.decode(b[k].as_str()?).ok() };
    let reg = DeviceRegistration {
        x25519_public: bytes("x25519_public")
            .and_then(|v| v.try_into().ok())
            .ok_or((StatusCode::BAD_REQUEST, "x25519"))?,
        ed25519_public: bytes("ed25519_public")
            .and_then(|v| v.try_into().ok())
            .ok_or((StatusCode::BAD_REQUEST, "ed25519"))?,
        proof: bytes("proof")
            .and_then(|v| v.try_into().ok())
            .ok_or((StatusCode::BAD_REQUEST, "proof"))?,
    };
    let now = time::OffsetDateTime::now_utc();
    let device = library_authz::devices::register(&d.admin, tenant, user, &reg, now)
        .await
        .map_err(bad)?;
    let pair = d
        .sessions
        .start(user, tenant, device, now)
        .await
        .map_err(fail)?;
    Ok(Json(
        json!({"device_id": device.0, "access": pair.access, "refresh": pair.refresh, "access_expires_at": pair.access_expires_at.unix_timestamp()}),
    ))
}

pub fn router(d: Arc<Dev>) -> Router {
    Router::new()
        .route("/v1/dev/sign-in", post(sign_in))
        .route("/v1/dev/register", post(register))
        .with_state(d)
}
