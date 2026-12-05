//! Turns a model's raw answer into typed values, or a reason it was refused. Nothing is repaired: an
//! answer that is not exactly the schema's shape is refused whole.
use crate::{
    filter,
    types::{Entity, Fact, Reason, SourceSpan},
};
use jsonschema::Validator;
use serde_json::Value;
use std::{collections::HashSet, sync::OnceLock};

/// Longest answer read, in bytes. The schema caps the content well below this.
const MAX_ANSWER_BYTES: usize = 128 * 1024;

fn validator() -> Option<&'static Validator> {
    static V: OnceLock<Option<Validator>> = OnceLock::new();
    V.get_or_init(|| {
        let schema: Value = serde_json::from_str(crate::prompt::SCHEMA).ok()?;
        jsonschema::validator_for(&schema).ok()
    })
    .as_ref()
}

type Checked = (Vec<Entity>, Vec<Fact>, usize);

pub fn check(raw: &str, text: &str, event_time: i64) -> Result<Checked, Reason> {
    if raw.len() > MAX_ANSWER_BYTES {
        return Err(Reason::ModelTooLong);
    }
    // Exactly one JSON value and nothing around it. Prose, fences and a second object are all refusals.
    let value: Value = serde_json::from_str(raw.trim()).map_err(|_| Reason::NotJson)?;
    if !value.is_object() {
        return Err(Reason::NotJson);
    }
    let v = validator().ok_or(Reason::SchemaInvalid)?;
    if !v.is_valid(&value) {
        return Err(Reason::SchemaInvalid);
    }
    let text_len = text.chars().count();
    let mut refs: HashSet<String> = HashSet::new();
    let (mut entities, mut facts, mut dropped) = (vec![], vec![], 0usize);
    for e in value["entities"].as_array().into_iter().flatten() {
        let (reference, kind, name) = (str_of(e, "ref"), str_of(e, "kind"), str_of(e, "name"));
        if !refs.insert(reference.clone()) {
            return Err(Reason::BadReference);
        }
        free_text(&name)?;
        let mut ids = vec![];
        for (k, val) in e["external_ids"].as_object().into_iter().flatten() {
            let id = val.as_str().unwrap_or_default().to_string();
            // An id counts only if the text actually contains it.
            if id.is_empty() || id.chars().any(char::is_whitespace) || !text.contains(&id) {
                dropped += 1;
                continue;
            }
            free_text(&id)?;
            ids.push((k.clone(), id));
        }
        ids.sort();
        entities.push(Entity {
            reference,
            kind,
            name,
            external_ids: ids,
        });
    }
    for f in value["facts"].as_array().into_iter().flatten() {
        let subject = str_of(f, "subject");
        let object = f.get("object").and_then(Value::as_str).map(str::to_string);
        if !refs.contains(&subject) || object.as_ref().is_some_and(|o| !refs.contains(o)) {
            return Err(Reason::BadReference);
        }
        let statement = str_of(f, "statement");
        free_text(&statement)?;
        let span = &f["source_span"];
        let (start, end) = (
            usize::try_from(span["start"].as_u64().unwrap_or(u64::MAX)).unwrap_or(usize::MAX),
            usize::try_from(span["end"].as_u64().unwrap_or(u64::MAX)).unwrap_or(usize::MAX),
        );
        if start > end || end > text_len {
            return Err(Reason::BadSpan);
        }
        facts.push(Fact {
            subject,
            relation: str_of(f, "relation"),
            object,
            statement,
            // A fact cannot claim to start in the future of the event it came from.
            valid_from: f["valid_from"]
                .as_i64()
                .unwrap_or(event_time)
                .min(event_time),
            confidence_permille: u16::try_from(f["confidence_permille"].as_u64().unwrap_or(0))
                .unwrap_or(0)
                .min(1000),
            source_span: SourceSpan { start, end },
        });
    }
    Ok((entities, facts, dropped))
}

fn str_of(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn free_text(s: &str) -> Result<(), Reason> {
    if filter::bad_characters(s) {
        Err(Reason::BadCharacters)
    } else if filter::directive(s) {
        Err(Reason::Instruction)
    } else {
        Ok(())
    }
}
