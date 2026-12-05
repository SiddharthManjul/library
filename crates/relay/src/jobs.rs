use base64::{Engine, engine::general_purpose::STANDARD};
use library_core::{BoxFuture, ErrorCode, LibraryError, RequestCtx, ScopeId};
use library_quarantine::{Extraction, UntrustedInput, check_answer, render_payload};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};
use std::{collections::HashSet, sync::Arc};
use uuid::Uuid;

pub const CLAIM_LEASE_SECS: i64 = 120;
pub const MAX_ATTEMPTS: i32 = 3;
/// Results that agree on fewer than half their facts count as a disagreement.
const AGREE_AT: f64 = 0.5;

fn db(_: sqlx::Error) -> LibraryError {
    LibraryError::internal()
}
fn denied() -> LibraryError {
    LibraryError::new(
        ErrorCode::PermissionDenied,
        "This device may not take that job.",
    )
}
fn bad_result() -> LibraryError {
    LibraryError::new(ErrorCode::InvalidParams, "The result was refused.")
}

/// What happens to a checked extraction: the server wires this to the projector.
/// A checked extraction and the event it came from.
pub struct Accepted<'a> {
    pub scope: ScopeId,
    pub event: Uuid,
    pub source: &'a str,
    pub kind: &'a str,
    pub occurred_at: i64,
    pub payload: &'a Value,
    pub extraction: &'a Extraction,
}

/// What happens to a checked extraction: the server wires this to the projector.
pub trait Accept: Send + Sync {
    fn accept<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        a: Accepted<'a>,
    ) -> BoxFuture<'a, Result<(), LibraryError>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    pub job_id: Uuid,
    pub provider: String,
    /// The job sealed to the device's X25519 key, base64.
    pub envelope: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completed {
    Projected,
    /// A sampled re-run that matched the original.
    Agreed,
    /// A sampled re-run that did not: the original device is paused and its recent results go to review.
    Disagreed,
}

/// The text quarantine reads for an event: its payload, rendered the same way every time.
pub fn render_event(payload: &Value) -> String {
    render_payload(payload)
}

/// How far two extractions agree: Jaccard over (relation, subject name, object name), names compared loosely.
pub fn agreement(a: &Value, b: &Value) -> f64 {
    fn triples(v: &Value) -> HashSet<(String, String, String)> {
        let names: std::collections::HashMap<&str, String> = v["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                Some((
                    e["ref"].as_str()?,
                    e["name"]
                        .as_str()?
                        .to_lowercase()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" "),
                ))
            })
            .collect();
        v["facts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let s = names.get(f["subject"].as_str()?)?.clone();
                let o = f["object"]
                    .as_str()
                    .and_then(|o| names.get(o))
                    .cloned()
                    .unwrap_or_default();
                Some((f["relation"].as_str()?.to_string(), s, o))
            })
            .collect()
    }
    let (x, y) = (triples(a), triples(b));
    if x.is_empty() && y.is_empty() {
        return 1.0;
    }
    x.intersection(&y).count() as f64 / x.union(&y).count() as f64
}

struct NewJob<'a> {
    scope: ScopeId,
    kind: &'a str,
    refs: Value,
    key: &'a str,
    cause: &'a str,
    sample_of: Option<Uuid>,
}

pub struct Relay {
    /// `app_relay`.
    pool: PgPool,
    accept: Arc<dyn Accept>,
    /// Share of completed jobs re-run on a second device, in percent.
    sample_percent: u8,
}

impl Relay {
    pub fn new(pool: PgPool, accept: Arc<dyn Accept>) -> Self {
        Self {
            pool,
            accept,
            sample_percent: 5,
        }
    }

    pub fn with_sample_percent(mut self, p: u8) -> Self {
        self.sample_percent = p.min(100);
        self
    }

    /// Queues an extraction of one event, once per (event, extractor version).
    pub async fn enqueue_extraction(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        event: Uuid,
        cause: &str,
    ) -> Result<Uuid, LibraryError> {
        let key = format!(
            "extract:{event}:{}",
            library_quarantine::Quarantine::extractor_version()
        );
        self.enqueue(
            ctx,
            NewJob {
                scope,
                kind: "extraction",
                refs: json!([{"event": event}]),
                key: &key,
                cause,
                sample_of: None,
            },
        )
        .await
    }

    async fn enqueue(&self, ctx: &RequestCtx, j: NewJob<'_>) -> Result<Uuid, LibraryError> {
        let NewJob {
            scope,
            kind,
            refs,
            key,
            cause,
            sample_of,
        } = j;
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let id: Uuid = sqlx::query_scalar("INSERT INTO relay_jobs (tenant_id, scope_id, kind, input_refs, cause, idempotency_key, sample_of) VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (tenant_id, idempotency_key) DO UPDATE SET idempotency_key = EXCLUDED.idempotency_key RETURNING id")
            .bind(ctx.tenant_id.0).bind(scope.0).bind(kind).bind(refs).bind(cause.chars().take(200).collect::<String>()).bind(key).bind(sample_of)
            .fetch_one(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(id)
    }

    /// Devices that may take a job in `scope`, each with the providers it may use there. A device qualifies
    /// when it is not revoked or paused, its member belongs to the scope and has opted in, and the member's
    /// providers meet the scope's. A scope that requires the company key has none.
    pub async fn eligible(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        exclude: Option<Uuid>,
    ) -> Result<Vec<(Uuid, Vec<String>)>, LibraryError> {
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let rows = sqlx::query(
            "SELECT d.id, ARRAY(SELECT unnest(rs.providers) INTERSECT SELECT unnest(sp.providers) ORDER BY 1) AS providers \
             FROM devices d JOIN scope_members m ON m.user_id = d.user_id AND m.scope_id = $1 \
             JOIN relay_settings rs ON rs.user_id = d.user_id AND rs.tenant_id = d.tenant_id AND rs.enabled AND rs.share_percent > 0 \
             JOIN scope_relay_providers sp ON sp.scope_id = $1 AND NOT sp.require_company_key \
             WHERE d.tenant_id = $2 AND d.revoked_at IS NULL AND d.relay_paused_at IS NULL AND ($3::uuid IS NULL OR d.id <> $3) ORDER BY d.id",
        )
        .bind(scope.0).bind(ctx.tenant_id.0).bind(exclude)
        .fetch_all(&mut *tx).await.map_err(db)?;
        tx.rollback().await.map_err(db)?;
        Ok(rows
            .iter()
            .map(|r| (r.get::<Uuid, _>("id"), r.get::<Vec<String>, _>("providers")))
            .filter(|(_, p)| !p.is_empty())
            .collect())
    }

    /// Queued jobs in a scope and the devices each may be offered to. Marks them offered.
    pub async fn offers(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
    ) -> Result<Vec<(Uuid, Vec<Uuid>)>, LibraryError> {
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let jobs = sqlx::query("UPDATE relay_jobs j SET state = 'offered' WHERE scope_id = $1 AND (state = 'queued' OR (state = 'claimed' AND lease_until < now())) \
             RETURNING id, (SELECT claimed_by_device FROM relay_jobs o WHERE o.id = j.sample_of) AS exclude")
            .bind(scope.0).fetch_all(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        let mut out = vec![];
        for j in jobs {
            let devices = self
                .eligible(ctx, scope, j.get("exclude"))
                .await?
                .into_iter()
                .map(|(d, _)| d)
                .collect();
            out.push((j.get("id"), devices));
        }
        Ok(out)
    }

    /// The claiming device's context: the tenant, the member, their scopes, and `device_id` set.
    pub async fn claim(&self, ctx: &RequestCtx, job: Uuid) -> Result<Claimed, LibraryError> {
        let device = ctx.device_id.ok_or_else(denied)?;
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let Some(j) = sqlx::query("SELECT scope_id, kind, input_refs, idempotency_key, schema_version, cause, sample_of, (SELECT claimed_by_device FROM relay_jobs o WHERE o.id = relay_jobs.sample_of) AS exclude \
             FROM relay_jobs WHERE id = $1 AND (state IN ('queued','offered') OR (state = 'claimed' AND lease_until < now())) FOR UPDATE")
            .bind(job).fetch_optional(&mut *tx).await.map_err(db)?
        else {
            return Err(LibraryError::new(ErrorCode::Conflict, "That job is no longer available."));
        };
        let scope = ScopeId(j.get("scope_id"));
        if !ctx.can_read(scope) {
            return Err(denied());
        }
        let Some((_, providers)) = self
            .eligible(ctx, scope, j.get("exclude"))
            .await?
            .into_iter()
            .find(|(d, _)| *d == device.0)
        else {
            return Err(denied());
        };
        let provider = providers[0].clone();
        let device_key: Vec<u8> =
            sqlx::query_scalar("SELECT public_key FROM devices WHERE id = $1")
                .bind(device.0)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
        let device_key: [u8; 32] = device_key
            .try_into()
            .map_err(|_| LibraryError::internal())?;
        let event: Uuid = j.get::<Value, _>("input_refs")[0]["event"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(LibraryError::internal)?;
        let ev = sqlx::query("SELECT source, kind, (extract(epoch FROM occurred_at) * 1000000)::bigint AS at, payload FROM events WHERE id = $1 AND scope_id = $2")
            .bind(event).bind(scope.0).fetch_one(&mut *tx).await.map_err(db)?;
        let plaintext = zeroize::Zeroizing::new(serde_json::to_vec(&json!({
            "type": "job", "job_id": job, "scope_id": scope.0, "kind": j.get::<String, _>("kind"),
            "idempotency_key": j.get::<String, _>("idempotency_key"), "schema_version": j.get::<i32, _>("schema_version"),
            "cause": j.get::<Option<String>, _>("cause").unwrap_or_default(),
            "capsule": {"prefix": "", "summaries": []},
            "input": {"source": ev.get::<String, _>("source"), "kind": ev.get::<String, _>("kind"), "occurred_at": ev.get::<i64, _>("at"), "text": render_event(&ev.get::<Value, _>("payload"))},
        })).map_err(|_| LibraryError::internal())?);
        let envelope = library_protocol::relay::seal(&device_key, job, &plaintext)
            .map_err(|_| LibraryError::internal())?;
        sqlx::query("UPDATE relay_jobs SET state = 'claimed', claimed_by_device = $2, provider = $3, attempts = attempts + 1, lease_until = now() + make_interval(secs => $4) WHERE id = $1")
            .bind(job).bind(device.0).bind(&provider).bind(CLAIM_LEASE_SECS as f64).execute(&mut *tx).await.map_err(db)?;
        tx.commit().await.map_err(db)?;
        Ok(Claimed {
            job_id: job,
            provider,
            envelope: STANDARD.encode(envelope),
        })
    }

    pub async fn heartbeat(&self, ctx: &RequestCtx, job: Uuid) -> Result<(), LibraryError> {
        let device = ctx.device_id.ok_or_else(denied)?;
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let n = sqlx::query("UPDATE relay_jobs SET lease_until = now() + make_interval(secs => $3) WHERE id = $1 AND state = 'claimed' AND claimed_by_device = $2 AND lease_until >= now()")
            .bind(job).bind(device.0).bind(CLAIM_LEASE_SECS as f64).execute(&mut *tx).await.map_err(db)?.rows_affected();
        tx.commit().await.map_err(db)?;
        if n == 1 {
            Ok(())
        } else {
            Err(LibraryError::new(
                ErrorCode::Conflict,
                "That job's lease has ended.",
            ))
        }
    }

    pub async fn fail(
        &self,
        ctx: &RequestCtx,
        job: Uuid,
        reason: &str,
    ) -> Result<(), LibraryError> {
        let device = ctx.device_id.ok_or_else(denied)?;
        let reason: String = reason
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .take(40)
            .collect();
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let n = sqlx::query("UPDATE relay_jobs SET state = CASE WHEN attempts >= $3 THEN 'failed' ELSE 'queued' END, claimed_by_device = NULL, lease_until = NULL, fail_reason = $4 WHERE id = $1 AND state = 'claimed' AND claimed_by_device = $2")
            .bind(job).bind(device.0).bind(MAX_ATTEMPTS).bind(reason).execute(&mut *tx).await.map_err(db)?.rows_affected();
        tx.commit().await.map_err(db)?;
        if n == 1 { Ok(()) } else { Err(denied()) }
    }

    /// Checks a signed result and, for an original job, projects it. The device must hold the job's live lease.
    pub async fn complete(
        &self,
        ctx: &RequestCtx,
        result: &Value,
    ) -> Result<Completed, LibraryError> {
        let device = ctx.device_id.ok_or_else(denied)?;
        let job: Uuid = result["job_id"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(bad_result)?;
        if result["type"] != "result"
            || result["device_id"].as_str() != Some(device.0.to_string().as_str())
        {
            return Err(bad_result());
        }
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        let Some(j) = sqlx::query("SELECT j.scope_id, j.input_refs, j.sample_of, d.signing_public_key FROM relay_jobs j JOIN devices d ON d.id = j.claimed_by_device \
             WHERE j.id = $1 AND j.state = 'claimed' AND j.claimed_by_device = $2 AND j.lease_until >= now() FOR UPDATE OF j")
            .bind(job).bind(device.0).fetch_optional(&mut *tx).await.map_err(db)?
        else {
            return Err(denied());
        };
        let key: [u8; 32] = j
            .get::<Vec<u8>, _>("signing_public_key")
            .try_into()
            .map_err(|_| LibraryError::internal())?;
        library_protocol::relay::verify_result(&key, result).map_err(|_| bad_result())?;
        let scope = ScopeId(j.get("scope_id"));
        let event: Uuid = j.get::<Value, _>("input_refs")[0]["event"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or_else(LibraryError::internal)?;
        let ev = sqlx::query("SELECT source, kind, (extract(epoch FROM occurred_at) * 1000000)::bigint AS at, payload FROM events WHERE id = $1 AND scope_id = $2")
            .bind(event).bind(scope.0).fetch_one(&mut *tx).await.map_err(db)?;
        let (source, kind, at, payload): (String, String, i64, Value) = (
            ev.get("source"),
            ev.get("kind"),
            ev.get("at"),
            ev.get("payload"),
        );
        let text = render_event(&payload);
        // The same checks as quarantine's own model call: schema, closed lists, refs, spans, grounded ids, filters.
        let output = result.get("output").ok_or_else(bad_result)?;
        let extraction = check_answer(
            &output.to_string(),
            &UntrustedInput {
                source: &source,
                kind: &kind,
                occurred_at: at,
                text: &text,
            },
        )
        .map_err(|_| bad_result())?;
        let hash: [u8; 32] = Sha256::digest(
            library_protocol::relay::result_message(result).map_err(|_| bad_result())?,
        )
        .into();
        let canonical_output = library_quarantine::to_output(&extraction);
        sqlx::query("UPDATE relay_jobs SET state = 'completed', output = $2, result_hash = $3, signature = $4, completed_at = now(), lease_until = NULL WHERE id = $1")
            .bind(job).bind(&canonical_output).bind(hash.as_slice()).bind(result["signature"].as_str().unwrap_or_default().as_bytes())
            .execute(&mut *tx).await.map_err(db)?;
        let sample_of: Option<Uuid> = j.get("sample_of");
        let outcome = match sample_of {
            Some(original) => {
                let (orig_output, orig_device): (Option<Value>, Option<Uuid>) = sqlx::query_as(
                    "SELECT output, claimed_by_device FROM relay_jobs WHERE id = $1",
                )
                .bind(original)
                .fetch_one(&mut *tx)
                .await
                .map_err(db)?;
                if agreement(&orig_output.unwrap_or(Value::Null), &canonical_output) >= AGREE_AT {
                    Completed::Agreed
                } else {
                    if let Some(d) = orig_device {
                        sqlx::query("UPDATE devices SET relay_paused_at = now() WHERE id = $1")
                            .bind(d)
                            .execute(&mut *tx)
                            .await
                            .map_err(db)?;
                        sqlx::query("UPDATE relay_jobs SET needs_review = true WHERE claimed_by_device = $1 AND state = 'completed' AND completed_at > now() - interval '7 days' AND sample_of IS NULL")
                            .bind(d).execute(&mut *tx).await.map_err(db)?;
                    }
                    Completed::Disagreed
                }
            }
            None => Completed::Projected,
        };
        tx.commit().await.map_err(db)?;
        if outcome == Completed::Projected {
            self.accept
                .accept(
                    ctx,
                    Accepted {
                        scope,
                        event,
                        source: &source,
                        kind: &kind,
                        occurred_at: at,
                        payload: &payload,
                        extraction: &extraction,
                    },
                )
                .await?;
            if (job.as_bytes()[15] as u16 * 100 / 256) < u16::from(self.sample_percent) {
                self.enqueue(
                    ctx,
                    NewJob {
                        scope,
                        kind: "extraction",
                        refs: json!([{"event": event}]),
                        key: &format!("sample:{job}"),
                        cause: "sampled re-run",
                        sample_of: Some(job),
                    },
                )
                .await?;
            }
        }
        Ok(outcome)
    }
}
