//! P3-10: the tenant's own API key, used by the server to run relay jobs itself. This is the model proxy:
//! the key is read from the vault for each call and dropped after it. The request has no tools.
use library_core::{
    BoxFuture, ModelFailure, ModelRequest, QuarantineModel, RequestCtx, SecretReader,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelApi {
    Anthropic,
    /// OpenAI and xAI share the chat completions shape.
    OpenAiCompatible,
}

pub struct CompanyModel {
    pub api: ModelApi,
    pub base_url: String,
    pub model: String,
    pub secret_id: Uuid,
    pub secrets: Arc<dyn SecretReader>,
}

impl CompanyModel {
    pub fn for_provider(
        provider: &str,
        model: String,
        secret_id: Uuid,
        secrets: Arc<dyn SecretReader>,
    ) -> Option<Self> {
        let (api, base) = match provider {
            "anthropic" => (ModelApi::Anthropic, "https://api.anthropic.com"),
            "openai" => (ModelApi::OpenAiCompatible, "https://api.openai.com"),
            "xai" => (ModelApi::OpenAiCompatible, "https://api.x.ai"),
            _ => return None,
        };
        Some(Self {
            api,
            base_url: base.into(),
            model,
            secret_id,
            secrets,
        })
    }

    /// The request body. Built here, in one place, so a test can pin that it never carries tools.
    pub fn body(&self, req: &ModelRequest) -> Value {
        match self.api {
            ModelApi::Anthropic => json!({
                "model": self.model, "max_tokens": req.max_output_tokens, "system": req.system,
                "messages": [{"role": "user", "content": format!("{}\n\nOutput schema (JSON Schema):\n{}", req.user, req.output_schema)}],
            }),
            ModelApi::OpenAiCompatible => json!({
                "model": self.model, "max_tokens": req.max_output_tokens,
                "messages": [{"role": "system", "content": req.system}, {"role": "user", "content": req.user}],
                "response_format": {"type": "json_schema", "json_schema": {"name": "extraction", "schema": req.output_schema, "strict": false}},
            }),
        }
    }
}

fn answer(api: ModelApi, v: &Value) -> Option<String> {
    match api {
        ModelApi::Anthropic => v.pointer("/content/0/text")?.as_str().map(str::to_string),
        ModelApi::OpenAiCompatible => v
            .pointer("/choices/0/message/content")?
            .as_str()
            .map(str::to_string),
    }
}

impl QuarantineModel for CompanyModel {
    fn complete<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        req: ModelRequest,
    ) -> BoxFuture<'a, Result<String, ModelFailure>> {
        Box::pin(async move {
            let key = self
                .secrets
                .read(ctx, self.secret_id)
                .await
                .map_err(|_| ModelFailure::Unavailable)?;
            let key = String::from_utf8(key.to_vec()).map_err(|_| ModelFailure::Unavailable)?;
            let body = self.body(&req);
            let (api, base) = (self.api, self.base_url.trim_end_matches('/').to_string());
            tokio::task::spawn_blocking(move || {
                let agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(120)))
                    .http_status_as_error(false)
                    .build()
                    .new_agent();
                let r = match api {
                    ModelApi::Anthropic => agent
                        .post(format!("{base}/v1/messages"))
                        .header("x-api-key", &key)
                        .header("anthropic-version", "2023-06-01")
                        .send_json(&body),
                    ModelApi::OpenAiCompatible => agent
                        .post(format!("{base}/v1/chat/completions"))
                        .header("authorization", format!("Bearer {key}"))
                        .send_json(&body),
                };
                drop(zeroize::Zeroizing::new(key));
                let mut r = r.map_err(|_| ModelFailure::Unavailable)?;
                let status = r.status().as_u16();
                let v: Value = r
                    .body_mut()
                    .read_json()
                    .map_err(|_| ModelFailure::Unavailable)?;
                match status {
                    200..=299 => answer(api, &v).ok_or(ModelFailure::Refused),
                    413 => Err(ModelFailure::TooLong),
                    _ => Err(ModelFailure::Unavailable),
                }
            })
            .await
            .map_err(|_| ModelFailure::Unavailable)?
        })
    }
}
