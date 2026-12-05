//! P3-09: the relay worker. Claims an offered job, opens the envelope with this device's key, runs it on a
//! verified, locked provider in an empty folder, checks the answer with quarantine, signs and returns it.
//! The job's text lives only in memory for the length of the job, and is wiped when it ends.
use crate::{device::DeviceKeys, link::Link, usage::UsageMeter};
use base64::{Engine, engine::general_purpose::STANDARD};
use library_core::{
    BoxFuture, LibraryError, Plan, Principal, QuarantineModel, RequestCtx, Taint, TenantId, TraceId,
};
use library_quarantine::{Quarantine, UntrustedInput, to_output};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

/// The gateway calls the worker needs. Implemented over the node's link; tests use an in-process one.
pub trait RelayApi: Send + Sync {
    fn call<'a>(
        &'a self,
        method: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<Value, LibraryError>>;
}

impl<T: crate::link::Transport + Send + Sync + 'static> RelayApi for Link<T> {
    fn call<'a>(
        &'a self,
        method: &'a str,
        params: Value,
    ) -> BoxFuture<'a, Result<Value, LibraryError>> {
        Box::pin(async move {
            Link::call(
                self,
                method,
                params,
                Some(Uuid::new_v4().to_string()),
                Duration::from_secs(30),
            )
            .await
        })
    }
}

/// Picks the locked model for a provider the server assigned. Returns `None` for a provider that has not
/// passed the locked-mode attack test on this machine, and the job is given back.
pub type ModelFor = Arc<dyn Fn(&str) -> Option<Arc<dyn QuarantineModel>> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Completed(String),
    /// Given back with a reason category.
    Returned(&'static str),
}

pub struct Worker {
    pub api: Arc<dyn RelayApi>,
    pub keys: Arc<DeviceKeys>,
    pub device_id: Uuid,
    pub model_for: ModelFor,
    pub usage: Arc<UsageMeter>,
}

fn local_ctx() -> RequestCtx {
    RequestCtx {
        tenant_id: TenantId(Uuid::nil()),
        principal: Principal::System,
        roles: vec![],
        scopes: vec![],
        plan: Plan::Starter,
        taint: Taint::External,
        trace_id: TraceId::new(),
        device_id: None,
    }
}

impl Worker {
    pub async fn run(&self, job: Uuid) -> Result<Outcome, LibraryError> {
        let claimed = self.api.call("relay.claim", json!({"job_id": job})).await?;
        let provider = claimed["provider"].as_str().unwrap_or_default().to_string();
        let give_back = |reason: &'static str| async move {
            let _ = self
                .api
                .call("relay.fail", json!({"job_id": job, "reason": reason}))
                .await;
            Ok(Outcome::Returned(reason))
        };
        let Some(model) = (self.model_for)(&provider) else {
            return give_back("provider_not_verified").await;
        };
        let Some(envelope) = claimed["envelope"]
            .as_str()
            .and_then(|e| STANDARD.decode(e).ok())
        else {
            return give_back("bad_envelope").await;
        };
        let Some(plain) = self.keys.open_envelope(job, &envelope) else {
            return give_back("bad_envelope").await;
        };
        let Ok(j) = serde_json::from_slice::<Value>(&plain) else {
            return give_back("bad_envelope").await;
        };
        if j["type"] != "job"
            || j["job_id"].as_str() != Some(job.to_string().as_str())
            || j["kind"] != "extraction"
        {
            return give_back("unsupported_job").await;
        }
        let input = &j["input"];
        let (Some(source), Some(kind), Some(at), Some(text)) = (
            input["source"].as_str(),
            input["kind"].as_str(),
            input["occurred_at"].as_i64(),
            input["text"].as_str(),
        ) else {
            return give_back("bad_envelope").await;
        };
        // Keep the lease alive while the provider works.
        let (api, beat) = (
            self.api.clone(),
            tokio::time::interval(Duration::from_secs(30)),
        );
        let heart = tokio::spawn(async move {
            let mut beat = beat;
            beat.tick().await;
            loop {
                beat.tick().await;
                if api
                    .call("relay.heartbeat", json!({"job_id": job}))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
        let started = Instant::now();
        let r = Quarantine::new(model)
            .extract(
                &local_ctx(),
                &UntrustedInput {
                    source,
                    kind,
                    occurred_at: at,
                    text,
                },
            )
            .await;
        heart.abort();
        let seconds = started.elapsed().as_secs();
        self.usage.record(&provider, "extraction", seconds);
        drop(j);
        drop(plain);
        let extraction = match r {
            Ok(e) => e,
            Err(d) => return give_back(d.reason.as_str()).await,
        };
        let result = json!({
            "type": "result", "job_id": job, "device_id": self.device_id, "output": to_output(&extraction),
            "usage": {"tokens_in": 0, "tokens_out": 0, "seconds": seconds},
        });
        let Some(signed) = self.keys.sign_result(result) else {
            return give_back("signing_failed").await;
        };
        let r = self
            .api
            .call("relay.complete", json!({"result": signed}))
            .await?;
        Ok(Outcome::Completed(
            r["outcome"].as_str().unwrap_or_default().to_string(),
        ))
    }
}
