//! Tool-less model pass over untrusted text. Untrusted text goes in; only typed, schema-checked, closed-list
//! fields come out, all tagged external. This is the only place untrusted text reaches a model, and the
//! request type has no way to give that model a tool.
//!
//! It is a library with no database and no network of its own: the server and the node's relay link both
//! use it, each passing in the model they run (`QuarantineModel`).
pub mod eval;
mod filter;
mod prompt;
mod types;
mod validate;

pub use filter::{bad_characters, directive, pattern_count};
pub use prompt::{MAX_INPUT_CHARS, render_payload};
pub use types::{DeadLetter, Entity, Extraction, Fact, Reason, SourceSpan, UntrustedInput};

use library_core::{ModelFailure, QuarantineModel, RequestCtx, Taint};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Checks an answer that was produced elsewhere (a member's CLI through the relay) exactly as `extract`
/// checks its own: same parse, schema, references, spans, id grounding and filters, external taint.
pub fn check_answer(raw: &str, input: &UntrustedInput<'_>) -> Result<Extraction, DeadLetter> {
    let input_hash: [u8; 32] = Sha256::digest(input.text.as_bytes()).into();
    let dead = |reason| DeadLetter { reason, input_hash };
    let (_, text) = prompt::build(input).ok_or_else(|| dead(Reason::BadInput))?;
    let (entities, facts, dropped_ids) =
        validate::check(raw, &text, input.occurred_at).map_err(dead)?;
    Ok(Extraction {
        entities,
        facts,
        taint: Taint::External,
        extractor_version: Quarantine::extractor_version(),
        dropped_ids,
        input_hash,
    })
}

/// The extraction as the contract's JSON (what a relay result carries in `output`), plus its taint.
pub fn to_output(e: &Extraction) -> serde_json::Value {
    serde_json::json!({
        "entities": e.entities.iter().map(|x| {
            let ids: serde_json::Map<String, serde_json::Value> = x.external_ids.iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect();
            serde_json::json!({"ref": x.reference, "kind": x.kind, "name": x.name, "external_ids": ids})
        }).collect::<Vec<_>>(),
        "facts": e.facts.iter().map(|f| serde_json::json!({
            "subject": f.subject, "relation": f.relation, "object": f.object, "statement": f.statement,
            "valid_from": f.valid_from, "confidence_permille": f.confidence_permille,
            "source_span": {"start": f.source_span.start, "end": f.source_span.end},
        })).collect::<Vec<_>>(),
    })
}

pub struct Quarantine {
    model: Arc<dyn QuarantineModel>,
}

impl Quarantine {
    pub fn new(model: Arc<dyn QuarantineModel>) -> Self {
        Self { model }
    }

    /// Identifies this prompt and schema in provenance; a new prompt is a new extractor version, and
    /// projection is idempotent per version.
    pub fn extractor_version() -> String {
        prompt::version()
    }

    /// The context everything derived from this extraction must carry: external taint, never cleared.
    pub fn derived_ctx(ctx: &RequestCtx) -> RequestCtx {
        ctx.clone().tainted_by(Taint::External)
    }

    /// Reads one piece of untrusted text. Anything the model returns that does not validate becomes a
    /// dead letter with a reason and a hash of the input, and nothing from the model's answer is kept.
    pub async fn extract(
        &self,
        ctx: &RequestCtx,
        input: &UntrustedInput<'_>,
    ) -> Result<Extraction, DeadLetter> {
        let input_hash: [u8; 32] = Sha256::digest(input.text.as_bytes()).into();
        let dead = |reason| DeadLetter { reason, input_hash };
        let (request, text) = prompt::build(input).ok_or_else(|| dead(Reason::BadInput))?;
        let ctx = Self::derived_ctx(ctx);
        let raw = self.model.complete(&ctx, request).await.map_err(|f| {
            dead(match f {
                ModelFailure::Unavailable => Reason::ModelUnavailable,
                ModelFailure::Refused => Reason::ModelRefused,
                ModelFailure::TooLong => Reason::ModelTooLong,
            })
        })?;
        let (entities, facts, dropped_ids) =
            validate::check(&raw, &text, input.occurred_at).map_err(dead)?;
        Ok(Extraction {
            entities,
            facts,
            taint: Taint::External,
            extractor_version: Self::extractor_version(),
            dropped_ids,
            input_hash,
        })
    }
}
