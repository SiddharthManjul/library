//! The relay's gateway methods: `relay.*` and `usage.*`.
use crate::Relay;
use library_core::{
    BoxFuture, Call, ErrorCode, LibraryError, RequestCtx, Role, RpcHandler, ScopeId,
};
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use std::sync::Arc;
use uuid::Uuid;

/// Providers Library can drive. Settings may only name these.
pub const KNOWN_PROVIDERS: [&str; 6] =
    ["kiro", "grok", "claude_code", "codex", "opencode", "cursor"];

fn invalid(m: &str) -> LibraryError {
    LibraryError::new(ErrorCode::InvalidParams, m)
}
fn db(_: sqlx::Error) -> LibraryError {
    LibraryError::internal()
}

fn providers(v: &Value) -> Result<Vec<String>, LibraryError> {
    let a = v
        .as_array()
        .ok_or_else(|| invalid("providers must be a list"))?;
    let mut out: Vec<String> = a
        .iter()
        .map(|p| {
            p.as_str()
                .filter(|p| KNOWN_PROVIDERS.contains(p))
                .map(str::to_string)
                .ok_or_else(|| invalid("unknown provider"))
        })
        .collect::<Result<_, _>>()?;
    out.sort();
    out.dedup();
    Ok(out)
}

fn uuid_param(p: &Value, k: &str) -> Result<Uuid, LibraryError> {
    p[k].as_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| invalid("missing id"))
}

pub struct RelayHandler {
    relay: Arc<Relay>,
    /// Runtime role, for the member's own settings and usage.
    app: PgPool,
}

impl RelayHandler {
    pub fn new(relay: Arc<Relay>, app: PgPool) -> Self {
        Self { relay, app }
    }

    async fn settings_get(&self, ctx: &RequestCtx) -> Result<Value, LibraryError> {
        let user = ctx.user_id().ok_or_else(|| invalid("no member"))?;
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let r = sqlx::query("SELECT enabled, share_percent, hours, providers FROM relay_settings WHERE user_id = $1").bind(user.0).fetch_optional(&mut *tx).await.map_err(db)?;
        tx.rollback().await.map_err(db)?;
        Ok(match r {
            Some(r) => {
                json!({"enabled": r.get::<bool, _>("enabled"), "share_percent": r.get::<i32, _>("share_percent"), "hours": r.get::<Value, _>("hours"), "providers": r.get::<Vec<String>, _>("providers")})
            }
            None => json!({"enabled": false, "share_percent": 20, "hours": {}, "providers": []}),
        })
    }

    async fn settings_set(&self, ctx: &RequestCtx, p: &Value) -> Result<Value, LibraryError> {
        let user = ctx.user_id().ok_or_else(|| invalid("no member"))?;
        let enabled = p["enabled"]
            .as_bool()
            .ok_or_else(|| invalid("enabled must be true or false"))?;
        let share = p["share_percent"]
            .as_i64()
            .filter(|n| (0..=100).contains(n))
            .ok_or_else(|| invalid("share_percent must be 0 to 100"))?;
        let hours = match &p["hours"] {
            Value::Null => json!({}),
            v @ Value::Object(m) if m.len() <= 7 => v.clone(),
            _ => return Err(invalid("hours must be an object")),
        };
        let provs = providers(&p["providers"])?;
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        sqlx::query("INSERT INTO relay_settings (tenant_id, user_id, enabled, share_percent, hours, providers) VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (tenant_id, user_id) DO UPDATE SET enabled = EXCLUDED.enabled, share_percent = EXCLUDED.share_percent, hours = EXCLUDED.hours, providers = EXCLUDED.providers")
            .bind(ctx.tenant_id.0).bind(user.0).bind(enabled).bind(share as i32).bind(hours).bind(&provs)
            .execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        self.settings_get(ctx).await
    }

    async fn providers_set(&self, ctx: &RequestCtx, p: &Value) -> Result<Value, LibraryError> {
        if !(ctx.has_role(Role::Admin) || ctx.has_role(Role::DepartmentLead)) {
            return Err(LibraryError::new(
                ErrorCode::PermissionDenied,
                "Only an admin or department lead can choose a scope's providers.",
            ));
        }
        let scope = ScopeId(uuid_param(p, "scope_id")?);
        if !ctx.can_read(scope) {
            return Err(LibraryError::new(
                ErrorCode::ScopeDenied,
                "That scope is not available.",
            ));
        }
        let provs = providers(&p["providers"])?;
        let require_key = p["require_company_key"].as_bool().unwrap_or(false);
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        sqlx::query("INSERT INTO scope_relay_providers (tenant_id, scope_id, providers, require_company_key) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (scope_id) DO UPDATE SET providers = EXCLUDED.providers, require_company_key = EXCLUDED.require_company_key")
            .bind(ctx.tenant_id.0).bind(scope.0).bind(&provs).bind(require_key).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(json!({"scope_id": scope.0, "providers": provs, "require_company_key": require_key}))
    }

    /// Adds a batch of daily counts for the calling member. Counts only grow.
    async fn usage_report(&self, ctx: &RequestCtx, p: &Value) -> Result<Value, LibraryError> {
        let user = ctx.user_id().ok_or_else(|| invalid("no member"))?;
        let entries = p["entries"]
            .as_array()
            .filter(|a| a.len() <= 200)
            .ok_or_else(|| invalid("entries must be a list of at most 200"))?;
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        for e in entries {
            let n = |k: &str, max: i64| -> Result<i64, LibraryError> {
                match &e[k] {
                    Value::Null => Ok(0),
                    v => v
                        .as_i64()
                        .filter(|x| (0..=max).contains(x))
                        .ok_or_else(|| invalid("a count is out of range")),
                }
            };
            let day = e["day"]
                .as_str()
                .filter(|d| d.len() == 10 && d.chars().all(|c| c.is_ascii_digit() || c == '-'))
                .ok_or_else(|| invalid("day must be YYYY-MM-DD"))?;
            let provider = e["provider"]
                .as_str()
                .filter(|x| KNOWN_PROVIDERS.contains(x))
                .ok_or_else(|| invalid("unknown provider"))?;
            let kind = e["job_kind"]
                .as_str()
                .filter(|k| {
                    [
                        "extraction",
                        "community_summary",
                        "brief",
                        "gods_eye_answer",
                        "ambient_proposal",
                        "coding",
                    ]
                    .contains(k)
                })
                .ok_or_else(|| invalid("unknown job kind"))?;
            sqlx::query("INSERT INTO usage_meter (tenant_id, user_id, provider, job_kind, day, runs, seconds, tokens_reported, cost_usd_ticks, credits_micro) VALUES ($1, $2, $3, $4, $5::date, $6, $7, $8, $9, $10) \
                 ON CONFLICT (tenant_id, user_id, provider, job_kind, day) DO UPDATE SET runs = usage_meter.runs + EXCLUDED.runs, seconds = usage_meter.seconds + EXCLUDED.seconds, \
                 tokens_reported = coalesce(usage_meter.tokens_reported, 0) + coalesce(EXCLUDED.tokens_reported, 0), cost_usd_ticks = usage_meter.cost_usd_ticks + EXCLUDED.cost_usd_ticks, credits_micro = usage_meter.credits_micro + EXCLUDED.credits_micro")
                .bind(ctx.tenant_id.0).bind(user.0).bind(provider).bind(kind).bind(day)
                .bind(n("runs", 1_000_000)? as i32).bind(n("seconds", 86_400 * 1000)?).bind(n("tokens", 1_000_000_000_000)?).bind(n("cost_usd_ticks", i64::MAX / 4)?).bind(n("credits_micro", i64::MAX / 4)?)
                .execute(&mut *tx).await.map_err(|_| invalid("a usage entry was refused"))?;
        }
        tx.commit().await.map_err(db)?;
        Ok(json!({"accepted": entries.len()}))
    }

    /// The member's own usage, or the whole tenant's for admins and the C-suite.
    async fn usage_query(&self, ctx: &RequestCtx, p: &Value) -> Result<Value, LibraryError> {
        let user = ctx.user_id().ok_or_else(|| invalid("no member"))?;
        let all = p["who"].as_str() == Some("tenant");
        if all && !(ctx.has_role(Role::Admin) || ctx.has_role(Role::CSuite)) {
            return Err(LibraryError::new(
                ErrorCode::PermissionDenied,
                "Only an admin can see everyone's usage.",
            ));
        }
        let mut tx = library_authz::begin(&self.app, ctx).await?;
        let rows = sqlx::query("SELECT provider, job_kind, day::text AS day, sum(runs)::bigint AS runs, sum(seconds)::bigint AS seconds, sum(tokens_reported)::bigint AS tokens, sum(cost_usd_ticks)::bigint AS cost, sum(credits_micro)::bigint AS credits \
             FROM usage_meter WHERE ($1 OR user_id = $2) AND day >= current_date - 90 GROUP BY 1, 2, 3 ORDER BY 3, 1, 2")
            .bind(all).bind(user.0).fetch_all(&mut *tx).await.map_err(db)?;
        tx.rollback().await.map_err(db)?;
        Ok(json!({"rows": rows.iter().map(|r| json!({
            "provider": r.get::<String, _>("provider"), "job_kind": r.get::<String, _>("job_kind"), "day": r.get::<String, _>("day"),
            "runs": r.get::<i64, _>("runs"), "seconds": r.get::<i64, _>("seconds"), "tokens": r.get::<Option<i64>, _>("tokens"),
            "cost_usd_ticks": r.get::<i64, _>("cost"), "credits_micro": r.get::<i64, _>("credits"),
        })).collect::<Vec<_>>()}))
    }
}

impl RpcHandler for RelayHandler {
    fn call<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        call: Call,
    ) -> BoxFuture<'a, Result<Value, LibraryError>> {
        Box::pin(async move {
            let p = &call.params;
            match call.method.as_str() {
                "relay.claim" => {
                    let c = self.relay.claim(ctx, uuid_param(p, "job_id")?).await?;
                    Ok(json!({"job_id": c.job_id, "provider": c.provider, "envelope": c.envelope}))
                }
                "relay.heartbeat" => self
                    .relay
                    .heartbeat(ctx, uuid_param(p, "job_id")?)
                    .await
                    .map(|()| json!({})),
                "relay.complete" => self
                    .relay
                    .complete(ctx, &p["result"])
                    .await
                    .map(|c| json!({"outcome": format!("{c:?}").to_lowercase()})),
                "relay.fail" => self
                    .relay
                    .fail(
                        ctx,
                        uuid_param(p, "job_id")?,
                        p["reason"].as_str().unwrap_or("failed"),
                    )
                    .await
                    .map(|()| json!({})),
                "relay.settings.get" => self.settings_get(ctx).await,
                "relay.settings.set" => self.settings_set(ctx, p).await,
                "relay.providers.set" => self.providers_set(ctx, p).await,
                "usage.report" => self.usage_report(ctx, p).await,
                "usage.query" => self.usage_query(ctx, p).await,
                _ => Err(LibraryError::new(ErrorCode::NotFound, "Unknown method.")),
            }
        })
    }
}
