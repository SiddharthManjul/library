//! One path for every delivery: size limit, route, signature, normalise, noise, append, then answer.
//! The caller answers 2xx only after `handle` returns, which is after the commit.
use crate::{
    envelope::Envelope,
    generic, github,
    noise::{self, Noise},
    routes::{Endpoint, Routes},
    slack,
    store::{Appended, EventStore, ingest_ctx},
    verify::{self, VerifyError},
};
use axum::http::HeaderMap;
use library_core::{ErrorCode, ScopeId, SecretReader, TenantId};
use serde_json::Value;
use std::sync::Arc;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Largest body read per source. Slack events are small; the others share the payload cap.
pub fn body_limit(source: &str) -> usize {
    match source {
        "slack" => 256 * 1024,
        _ => crate::envelope::MAX_PAYLOAD_BYTES,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Accepted(Uuid),
    /// Seen before; answered as success so the sender stops retrying.
    Duplicate,
    /// Authentic but not worth keeping.
    Dropped(Noise),
    /// Authentic but no tenant has claimed it (for example an app installed but not yet connected).
    Unrouted,
    /// Slack's one-time URL check, or an MCP server's endpoint verification: echo this back.
    Challenge(String),
    /// A control message from an MCP server (gap, terminated) that was applied to its subscription.
    Control,
}

/// Why a delivery was refused. `Unauthorized` covers forged, stale and unknown-route alike, so the
/// answer tells a caller nothing about which part failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    Unauthorized,
    TooLarge,
    Malformed,
    /// We could not store it; the sender should retry.
    Unavailable,
}

impl Rejection {
    pub fn reason(self) -> &'static str {
        match self {
            Rejection::Unauthorized => "unauthorized",
            Rejection::TooLarge => "too_large",
            Rejection::Malformed => "malformed",
            Rejection::Unavailable => "unavailable",
        }
    }
}

pub struct Delivery<'a> {
    pub headers: &'a HeaderMap,
    pub body: &'a [u8],
    /// Seconds since the Unix epoch, from the caller's clock.
    pub now_secs: i64,
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name)?.to_str().ok()
}

impl From<VerifyError> for Rejection {
    /// A missing, malformed, wrong or stale signature all look the same to the caller.
    fn from(_: VerifyError) -> Self {
        Rejection::Unauthorized
    }
}

pub struct Ingest {
    routes: Routes,
    store: EventStore,
    secrets: Arc<dyn SecretReader>,
    github_secret: Option<Zeroizing<Vec<u8>>>,
    events: Option<Arc<crate::sep3415::Events>>,
}

impl Ingest {
    /// `github_secret` is the one webhook secret of our GitHub App (deployment config, never logged).
    pub fn new(
        routes: Routes,
        store: EventStore,
        secrets: Arc<dyn SecretReader>,
        github_secret: Option<Vec<u8>>,
    ) -> Self {
        Self {
            routes,
            store,
            secrets,
            github_secret: github_secret.map(Zeroizing::new),
            events: None,
        }
    }

    /// Lets MCP servers' control messages (gap, terminated) update their subscriptions.
    pub fn with_events(mut self, events: Arc<crate::sep3415::Events>) -> Self {
        self.events = Some(events);
        self
    }

    async fn secret_for(&self, ep: &Endpoint) -> Result<Zeroizing<Vec<u8>>, Rejection> {
        let secret_id = ep.secret_id.ok_or(Rejection::Unauthorized)?;
        let ctx = ingest_ctx(TenantId(ep.tenant_id), ScopeId(ep.scope_id));
        self.secrets
            .read(&ctx, secret_id)
            .await
            .map_err(|_| Rejection::Unavailable)
    }

    fn check_size(source: &str, body: &[u8]) -> Result<(), Rejection> {
        if body.len() > body_limit(source) {
            Err(Rejection::TooLarge)
        } else {
            Ok(())
        }
    }

    /// Noise first, then the append. Both the commit and the dedupe happen before this returns.
    async fn finish(&self, env: Envelope) -> Result<Outcome, Rejection> {
        if let Some(n) = noise::classify(&env) {
            return Ok(Outcome::Dropped(n));
        }
        let ctx = ingest_ctx(env.tenant_id, env.scope_id);
        match self.store.append(&ctx, &env).await {
            Ok(Appended::New(id)) => Ok(Outcome::Accepted(id)),
            Ok(Appended::Duplicate) => Ok(Outcome::Duplicate),
            Err(e)
                if e.code == ErrorCode::InvalidParams || e.code == ErrorCode::PayloadTooLarge =>
            {
                Err(Rejection::Malformed)
            }
            Err(_) => Err(Rejection::Unavailable),
        }
    }

    pub async fn github(&self, d: Delivery<'_>) -> Result<Outcome, Rejection> {
        Self::check_size("github", d.body)?;
        let secret = self.github_secret.as_ref().ok_or(Rejection::Unavailable)?;
        verify::github(secret, d.body, header(d.headers, "x-hub-signature-256"))?;
        let payload: Value = serde_json::from_slice(d.body).map_err(|_| Rejection::Malformed)?;
        let (Some(event), Some(delivery_id)) = (
            header(d.headers, "x-github-event"),
            header(d.headers, "x-github-delivery"),
        ) else {
            return Err(Rejection::Malformed);
        };
        let Some(installation) = github::installation_id(&payload) else {
            // App-level events such as `ping` carry no installation.
            return Ok(Outcome::Unrouted);
        };
        let Some(ep) = self
            .routes
            .find("github", &installation.to_string())
            .await
            .map_err(|_| Rejection::Unavailable)?
        else {
            return Ok(Outcome::Unrouted);
        };
        let env = github::normalise(
            github::Parts {
                tenant: TenantId(ep.tenant_id),
                scope: ScopeId(ep.scope_id),
                connection_id: ep.connection_id,
                delivery_id,
                event,
                now_micros: d.now_secs.saturating_mul(1_000_000),
            },
            payload,
        )
        .ok_or(Rejection::Malformed)?;
        self.finish(env).await
    }

    /// `url_app` is the Slack app id in the request URL; the body must agree with it.
    pub async fn slack(&self, url_app: &str, d: Delivery<'_>) -> Result<Outcome, Rejection> {
        Self::check_size("slack", d.body)?;
        let payload: Value = serde_json::from_slice(d.body).map_err(|_| Rejection::Malformed)?;
        let is_challenge = payload.get("type").and_then(Value::as_str) == Some("url_verification");
        let ep = if is_challenge {
            let prefix = format!("{url_app}:");
            self.routes.find_by_prefix("slack", &prefix).await
        } else {
            let (app, key) = slack::route_key(&payload).ok_or(Rejection::Unauthorized)?;
            if app != url_app {
                return Err(Rejection::Unauthorized);
            }
            self.routes.find("slack", &key).await
        }
        .map_err(|_| Rejection::Unavailable)?
        .ok_or(Rejection::Unauthorized)?;
        let secret = self.secret_for(&ep).await?;
        verify::slack(
            &secret,
            header(d.headers, "x-slack-request-timestamp"),
            header(d.headers, "x-slack-signature"),
            d.body,
            d.now_secs,
        )?;
        drop(secret);
        if is_challenge {
            let c = payload
                .get("challenge")
                .and_then(Value::as_str)
                .filter(|c| c.len() <= 256)
                .ok_or(Rejection::Malformed)?;
            return Ok(Outcome::Challenge(c.to_string()));
        }
        let Some(env) = slack::normalise(
            TenantId(ep.tenant_id),
            ScopeId(ep.scope_id),
            ep.connection_id,
            payload,
        ) else {
            // Authentic Slack traffic of a kind we do not read (app_rate_limited and the like).
            return Ok(Outcome::Unrouted);
        };
        self.finish(env).await
    }

    /// `source` is `generic` or `sep3415`; `key` is the endpoint key from the URL.
    pub async fn standard(
        &self,
        source: &'static str,
        key: &str,
        d: Delivery<'_>,
    ) -> Result<Outcome, Rejection> {
        Self::check_size(source, d.body)?;
        let ep = self
            .routes
            .find(source, key)
            .await
            .map_err(|_| Rejection::Unavailable)?
            .ok_or(Rejection::Unauthorized)?;
        let secret = self.secret_for(&ep).await?;
        let webhook_id = header(d.headers, "webhook-id");
        let ts = header(d.headers, "webhook-timestamp");
        verify::standard_webhooks(
            &secret,
            webhook_id,
            ts,
            header(d.headers, "webhook-signature"),
            d.body,
            d.now_secs,
        )?;
        drop(secret);
        let (Some(webhook_id), Some(ts)) = (webhook_id, ts.and_then(|t| t.parse::<i64>().ok()))
        else {
            return Err(Rejection::Malformed);
        };
        let body: Value = serde_json::from_slice(d.body).map_err(|_| Rejection::Malformed)?;
        if source == "sep3415" {
            return self.sep3415(&ep, key, &body).await;
        }
        let env = generic::normalise(
            generic::Parts {
                source,
                tenant: TenantId(ep.tenant_id),
                scope: ScopeId(ep.scope_id),
                connection_id: ep.connection_id,
                webhook_id,
                timestamp_secs: ts,
            },
            body,
        )
        .ok_or(Rejection::Malformed)?;
        self.finish(env).await
    }

    /// A verified delivery from an MCP server with events: an occurrence, or a control message.
    async fn sep3415(&self, ep: &Endpoint, key: &str, body: &Value) -> Result<Outcome, Rejection> {
        use crate::sep3415::{Delivery as D, classify, occurrence_to_envelope};
        let connection = ep.connection_id.ok_or(Rejection::Malformed)?;
        match classify(body).ok_or(Rejection::Malformed)? {
            D::Event(occ) => {
                let env = occurrence_to_envelope(
                    TenantId(ep.tenant_id),
                    ScopeId(ep.scope_id),
                    connection,
                    &occ,
                )
                .ok_or(Rejection::Malformed)?;
                self.finish(env).await
            }
            D::Verification(c) => Ok(Outcome::Challenge(c)),
            d @ (D::Gap(_) | D::Terminated) => {
                if let Some(ev) = &self.events {
                    let ctx = ingest_ctx(TenantId(ep.tenant_id), ScopeId(ep.scope_id));
                    ev.control(&ctx, key, &d)
                        .await
                        .map_err(|_| Rejection::Unavailable)?;
                }
                Ok(Outcome::Control)
            }
            D::Other => Ok(Outcome::Control),
        }
    }
}
