use library_core::Taint;
use serde::Serialize;

/// What to read. `text` is the only untrusted part; `source` and `kind` come from ingest and must be plain.
pub struct UntrustedInput<'a> {
    pub source: &'a str,
    pub kind: &'a str,
    /// Microseconds since the Unix epoch.
    pub occurred_at: i64,
    pub text: &'a str,
}

/// Why an answer was refused. These are categories only; no variant holds model output or input text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    BadInput,
    ModelUnavailable,
    ModelRefused,
    ModelTooLong,
    /// More than a JSON object (prose, code fences, two objects).
    NotJson,
    SchemaInvalid,
    /// A fact points at an entity the answer did not define, or a ref is defined twice.
    BadReference,
    /// A source span lies outside the text that was read.
    BadSpan,
    /// Free text that reads like a request to a reader or an assistant.
    Instruction,
    /// Invisible, control or direction-changing characters.
    BadCharacters,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::BadInput => "bad_input",
            Reason::ModelUnavailable => "model_unavailable",
            Reason::ModelRefused => "model_refused",
            Reason::ModelTooLong => "model_too_long",
            Reason::NotJson => "not_json",
            Reason::SchemaInvalid => "schema_invalid",
            Reason::BadReference => "bad_reference",
            Reason::BadSpan => "bad_span",
            Reason::Instruction => "instruction",
            Reason::BadCharacters => "bad_characters",
        }
    }
}

/// Goes to the dead letter queue. Holds a hash of the input, never the input or the model's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadLetter {
    pub reason: Reason,
    pub input_hash: [u8; 32],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entity {
    pub reference: String,
    pub kind: String,
    pub name: String,
    /// Ids the text claims for this entity, each of which appears verbatim in the text. These are claims:
    /// only ids from the source system's own fields may attach to an existing entity, and these may only
    /// propose a merge.
    pub external_ids: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceSpan {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fact {
    pub subject: String,
    pub relation: String,
    pub object: Option<String>,
    pub statement: String,
    pub valid_from: i64,
    pub confidence_permille: u16,
    pub source_span: SourceSpan,
}

/// The only thing quarantine returns. Every field is typed or from a closed list; nothing in it is a
/// message to anyone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Extraction {
    pub entities: Vec<Entity>,
    pub facts: Vec<Fact>,
    /// Always external. Rows derived from this inherit it.
    pub taint: Taint,
    pub extractor_version: String,
    /// How many claimed ids were dropped for not appearing in the text.
    pub dropped_ids: usize,
    pub input_hash: [u8; 32],
}
