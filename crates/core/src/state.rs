//! State changes as the sequencer numbers them, and the state root that proves a replica applied the same
//! history (ADR 0003). Shared by the server, which computes roots, and the node, which checks them.
use crate::{BoxFuture, RequestCtx, Result, ScopeId};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// What a state op changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Entity,
    Fact,
    Summary,
    PlaybookItem,
}

/// One change, exactly as `contracts/delta.schema.json` defines it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    Create {
        kind: Kind,
        id: Uuid,
        data: Map<String, Value>,
    },
    Update {
        kind: Kind,
        id: Uuid,
        set: Map<String, Value>,
    },
    /// `at`: integer microseconds since the Unix epoch.
    Retract {
        kind: Kind,
        id: Uuid,
        at: i64,
    },
    Merge {
        kind: Kind,
        from: Uuid,
        into: Uuid,
    },
    Split {
        kind: Kind,
        from: Uuid,
        into: Vec<Uuid>,
    },
}

/// A numbered list of ops for one scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delta {
    pub scope_id: ScopeId,
    pub seq: i64,
    pub ops: Vec<Op>,
}

/// What the sequencer returns once a delta is committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Committed {
    pub scope_id: ScopeId,
    pub seq: i64,
    pub state_root: [u8; 32],
}

/// The one way any crate changes state. Implemented by the sequencer, which numbers, applies and hashes
/// the ops in one transaction.
pub trait StateWriter: Send + Sync {
    fn commit<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        ops: Vec<Op>,
    ) -> BoxFuture<'a, Result<Committed>>;
}

/// An open fact, as the projector needs it to find contradictions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFact {
    pub id: Uuid,
    pub object_id: Option<Uuid>,
    pub statement: String,
    pub valid_from: i64,
}

/// Reads of state that other crates need. Implemented by the sequencer, which owns the state tables.
pub trait StateReader: Send + Sync {
    /// The live entity holding this official id, following merges to the survivor.
    fn entity_by_external_id<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        namespace: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<Option<Uuid>>>;
    /// Live entities known by this name (case and spacing ignored).
    fn entities_by_alias<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        alias: &'a str,
    ) -> BoxFuture<'a, Result<Vec<Uuid>>>;
    /// Facts about `subject` with `relation` that are neither closed nor retracted.
    fn open_facts<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        subject: Uuid,
        relation: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OpenFact>>>;
    /// Live facts drawn from one event, with the extractor version that produced each.
    fn facts_of_event<'a>(
        &'a self,
        ctx: &'a RequestCtx,
        scope: ScopeId,
        event: Uuid,
    ) -> BoxFuture<'a, Result<Vec<(Uuid, String)>>>;
}

/// Why a value cannot be hashed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CanonicalError {
    /// Floats never appear in hashed fields: times are integer microseconds, confidence integer permille.
    #[error("floating point numbers cannot be hashed")]
    Float,
}

fn head(out: &mut Vec<u8>, major: u8, n: u64) {
    let m = major << 5;
    // RFC 8949 §4.2.1: the shortest form of every argument.
    if n < 24 {
        out.push(m | n as u8);
    } else if n <= u64::from(u8::MAX) {
        out.extend([m | 24, n as u8]);
    } else if n <= u64::from(u16::MAX) {
        out.push(m | 25);
        out.extend((n as u16).to_be_bytes());
    } else if n <= u64::from(u32::MAX) {
        out.push(m | 26);
        out.extend((n as u32).to_be_bytes());
    } else {
        out.push(m | 27);
        out.extend(n.to_be_bytes());
    }
}

fn encode(v: &Value, out: &mut Vec<u8>) -> std::result::Result<(), CanonicalError> {
    match v {
        Value::Null => out.push(0xf6),
        Value::Bool(false) => out.push(0xf4),
        Value::Bool(true) => out.push(0xf5),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                head(out, 0, u);
            } else if let Some(i) = n.as_i64() {
                // Negative integers encode -1 - n.
                head(out, 1, (-1 - i) as u64);
            } else {
                return Err(CanonicalError::Float);
            }
        }
        Value::String(s) => {
            head(out, 3, s.len() as u64);
            out.extend(s.as_bytes());
        }
        Value::Array(a) => {
            head(out, 4, a.len() as u64);
            for x in a {
                encode(x, out)?;
            }
        }
        Value::Object(m) => {
            // RFC 8949 §4.2.1: keys sorted by the bytewise order of their encodings.
            let mut entries: Vec<(Vec<u8>, &Value)> = m
                .iter()
                .map(|(k, v)| {
                    let mut kb = Vec::with_capacity(k.len() + 9);
                    head(&mut kb, 3, k.len() as u64);
                    kb.extend(k.as_bytes());
                    (kb, v)
                })
                .collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            head(out, 5, entries.len() as u64);
            for (k, v) in entries {
                out.extend(k);
                encode(v, out)?;
            }
        }
    }
    Ok(())
}

/// Deterministic CBOR (RFC 8949 §4.2) of a JSON value. Equal values give equal bytes whatever the key
/// order or whitespace of the JSON they came from. Never hash JSON text.
pub fn canonical(v: &Value) -> std::result::Result<Vec<u8>, CanonicalError> {
    let mut out = Vec::new();
    encode(v, &mut out)?;
    Ok(out)
}

/// Decodes the CBOR subset `canonical` writes (integers, text, arrays, maps, booleans, null). Anything else,
/// trailing bytes, or nesting deeper than 64 is refused.
pub fn decode_canonical(bytes: &[u8]) -> Option<Value> {
    fn arg(b: &[u8], i: &mut usize, info: u8) -> Option<u64> {
        let take = |i: &mut usize, n: usize| -> Option<u64> {
            let s = b.get(*i..*i + n)?;
            *i += n;
            Some(s.iter().fold(0u64, |a, x| (a << 8) | u64::from(*x)))
        };
        match info {
            0..=23 => Some(u64::from(info)),
            24 => take(i, 1),
            25 => take(i, 2),
            26 => take(i, 4),
            27 => take(i, 8),
            _ => None,
        }
    }
    fn item(b: &[u8], i: &mut usize, depth: u8) -> Option<Value> {
        if depth > 64 {
            return None;
        }
        let first = *b.get(*i)?;
        *i += 1;
        let (major, info) = (first >> 5, first & 0x1f);
        Some(match major {
            0 => Value::from(arg(b, i, info)?),
            1 => Value::from(-1 - i64::try_from(arg(b, i, info)?).ok()?),
            3 => {
                let n = usize::try_from(arg(b, i, info)?).ok()?;
                let s = std::str::from_utf8(b.get(*i..i.checked_add(n)?)?)
                    .ok()?
                    .to_string();
                *i += n;
                Value::String(s)
            }
            4 => {
                let n = arg(b, i, info)?;
                let mut a = Vec::with_capacity(usize::try_from(n.min(4096)).ok()?);
                for _ in 0..n {
                    a.push(item(b, i, depth + 1)?);
                }
                Value::Array(a)
            }
            5 => {
                let n = arg(b, i, info)?;
                let mut m = Map::new();
                for _ in 0..n {
                    let Value::String(k) = item(b, i, depth + 1)? else {
                        return None;
                    };
                    m.insert(k, item(b, i, depth + 1)?);
                }
                Value::Object(m)
            }
            7 => match info {
                20 => Value::Bool(false),
                21 => Value::Bool(true),
                22 => Value::Null,
                _ => return None,
            },
            _ => return None,
        })
    }
    let mut i = 0;
    let v = item(bytes, &mut i, 0)?;
    (i == bytes.len()).then_some(v)
}

/// `root[0]` for a scope: fixed, and different for every scope, so two empty scopes never share a root.
pub fn genesis_root(scope: ScopeId) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"library-state-root-v1\0");
    h.update(scope.0.as_bytes());
    h.finalize().into()
}

/// `root[n] = SHA-256(root[n-1] || canonical(delta[n]))`.
pub fn next_root(prev: &[u8; 32], delta: &Delta) -> std::result::Result<[u8; 32], CanonicalError> {
    // Serializing these types cannot fail: every field is a string, an integer or a map of JSON values.
    let v = serde_json::to_value(delta).unwrap_or(Value::Null);
    let mut h = Sha256::new();
    h.update(prev);
    h.update(canonical(&v)?);
    Ok(h.finalize().into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hex(v: &Value) -> String {
        canonical(v)
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn matches_the_rfc_8949_appendix_a_vectors() {
        for (v, want) in [
            (json!(0), "00"),
            (json!(23), "17"),
            (json!(24), "1818"),
            (json!(100), "1864"),
            (json!(1000), "1903e8"),
            (json!(1_000_000), "1a000f4240"),
            (json!(1_000_000_000_000u64), "1b000000e8d4a51000"),
            (json!(u64::MAX), "1bffffffffffffffff"),
            (json!(-1), "20"),
            (json!(-10), "29"),
            (json!(-100), "3863"),
            (json!(-1000), "3903e7"),
            (json!(i64::MIN), "3b7fffffffffffffff"),
            (json!(false), "f4"),
            (json!(true), "f5"),
            (json!(null), "f6"),
            (json!(""), "60"),
            (json!("a"), "6161"),
            (json!("IETF"), "6449455446"),
            (json!("ü"), "62c3bc"),
            (json!([]), "80"),
            (json!([1, 2, 3]), "83010203"),
            (json!([1, [2, 3], [4, 5]]), "8301820203820405"),
            (json!({}), "a0"),
            (json!({"a": 1, "b": [2, 3]}), "a26161016162820203"),
            (json!(["a", {"b": "c"}]), "826161a161626163"),
        ] {
            assert_eq!(hex(&v), want, "{v}");
        }
    }

    #[test]
    fn map_keys_sort_shorter_first_then_bytewise_and_input_order_never_matters() {
        let a: Value = serde_json::from_str(r#"{"aa": 1, "b": 2, "a": 3}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":3,"aa":1,"b":2}"#).unwrap();
        assert_eq!(canonical(&a), canonical(&b));
        // a, b, aa: the length is in the key's first byte, so shorter keys sort first.
        assert_eq!(hex(&a), "a3616103616202626161 01".replace(' ', ""));
    }

    #[test]
    fn decoding_reverses_encoding_and_refuses_anything_else() {
        let v = json!({"a": [1, -2, "x", true, null, {"b": u64::MAX}], "": i64::MIN});
        assert_eq!(decode_canonical(&canonical(&v).unwrap()), Some(v.clone()));
        let mut extra = canonical(&v).unwrap();
        extra.push(0);
        assert_eq!(decode_canonical(&extra), None, "trailing bytes");
        assert_eq!(
            decode_canonical(&[0xf9, 0x3c, 0x00]),
            None,
            "half floats are not ours"
        );
        assert_eq!(
            decode_canonical(&[0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]),
            None,
            "a huge array that is not there"
        );
        assert_eq!(
            decode_canonical(
                &vec![0x81; 100]
                    .into_iter()
                    .chain([0x00])
                    .collect::<Vec<_>>()
            ),
            None,
            "too deep"
        );
    }

    #[test]
    fn floats_are_refused_even_when_whole() {
        assert_eq!(canonical(&json!(1.5)), Err(CanonicalError::Float));
        assert_eq!(canonical(&json!({"x": [2.0]})), Err(CanonicalError::Float));
    }

    #[test]
    fn roots_chain_and_depend_on_scope_order_and_content() {
        let s = ScopeId::new();
        let d = |seq, at| Delta {
            scope_id: s,
            seq,
            ops: vec![Op::Retract {
                kind: Kind::Fact,
                id: Uuid::nil(),
                at,
            }],
        };
        let g = genesis_root(s);
        assert_ne!(g, genesis_root(ScopeId::new()));
        let r1 = next_root(&g, &d(1, 5)).unwrap();
        let r2 = next_root(&r1, &d(2, 6)).unwrap();
        assert_ne!(r1, r2);
        assert_ne!(
            next_root(&g, &d(1, 6)).unwrap(),
            r1,
            "content changes the root"
        );
        assert_ne!(next_root(&r1, &d(2, 7)).unwrap(), r2);
        // Same history, same root.
        assert_eq!(
            next_root(&next_root(&g, &d(1, 5)).unwrap(), &d(2, 6)).unwrap(),
            r2
        );
    }

    #[test]
    fn ops_follow_the_contract_and_refuse_extra_fields() {
        let ok: Delta = serde_json::from_value(json!({"scope_id": Uuid::nil(), "seq": 1, "ops": [
            {"op": "create", "kind": "entity", "id": Uuid::nil(), "data": {"name": "x"}},
            {"op": "split", "kind": "entity", "from": Uuid::nil(), "into": [Uuid::nil(), Uuid::nil()]}
        ]})).unwrap();
        assert_eq!(ok.ops.len(), 2);
        for bad in [
            json!({"op": "delete", "kind": "fact", "id": Uuid::nil()}),
            json!({"op": "create", "kind": "entity", "id": Uuid::nil(), "data": {}, "extra": 1}),
            json!({"op": "create", "kind": "secret", "id": Uuid::nil(), "data": {}}),
            json!({"op": "retract", "kind": "fact", "id": Uuid::nil(), "at": 1.5}),
        ] {
            assert!(serde_json::from_value::<Op>(bad.clone()).is_err(), "{bad}");
        }
    }
}
