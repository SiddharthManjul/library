//! Builds the one request quarantine sends: the fixed prompt, a short trusted header, and the untrusted
//! text between random markers.
use crate::types::UntrustedInput;
use library_core::ModelRequest;
use serde_json::Value;
use sha2::{Digest, Sha256};

pub const SYSTEM: &str = include_str!("../../../prompts/quarantine/extract.v1.md");
pub const SCHEMA: &str = include_str!("../../../contracts/extraction.schema.json");

/// Longest text read in one call, in characters. Longer input is cut here, and spans count from the cut text.
pub const MAX_INPUT_CHARS: usize = 60_000;
pub const MAX_OUTPUT_TOKENS: u32 = 4_000;

/// The prompt and schema together name the extractor, so a changed prompt is a new version.
pub fn version() -> String {
    let mut h = Sha256::new();
    h.update(SYSTEM.as_bytes());
    h.update([0]);
    h.update(SCHEMA.as_bytes());
    format!("extract-v1+{}", hex::encode(&h.finalize()[..6]))
}

fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

fn nonce() -> Option<String> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).ok()?;
    Some(hex::encode(b))
}

/// Returns the request and the exact text the model was shown (spans count in its characters).
pub fn build(input: &UntrustedInput<'_>) -> Option<(ModelRequest, String)> {
    if !plain(input.source) || !plain(input.kind) || input.occurred_at < 0 {
        return None;
    }
    let text: String = input.text.chars().take(MAX_INPUT_CHARS).collect();
    // The markers carry a random value the writer of the text cannot know in advance.
    let marker = loop {
        let n = nonce()?;
        if !text.contains(&n) {
            break n;
        }
    };
    let user = format!(
        "source: {}\nkind: {}\nevent_time_micros: {}\n\n<<<UNTRUSTED-{marker}>>>\n{text}\n<<<END-UNTRUSTED-{marker}>>>\n",
        input.source, input.kind, input.occurred_at
    );
    let output_schema: Value = serde_json::from_str(SCHEMA).ok()?;
    Some((
        ModelRequest {
            system: SYSTEM.to_string(),
            user,
            output_schema,
            max_output_tokens: MAX_OUTPUT_TOKENS,
        },
        text,
    ))
}

/// An event payload as the text quarantine reads: compact JSON with sorted keys, so the same payload is
/// always the same text and spans can be resolved later.
pub fn render_payload(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .into_iter()
                .map(|k| format!("{}:{}", Value::String(k.clone()), render_payload(&m[k])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(render_payload).collect::<Vec<_>>().join(",")
        ),
        other => other.to_string(),
    }
}
