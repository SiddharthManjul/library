//! The projector: quarantined extractions in, entity and fact changes out, through the sequencer.
//!
//! - Ids are derived, never random, so projecting the same events in the same order gives the same deltas,
//!   and so the same state roots (the P3 gate).
//! - Entities attach to existing ones only on official ids that the source system put in the event itself
//!   (GitHub numeric user ids, Slack user ids). An id the model read out of the text is a claim, and is
//!   dropped. A name match never attaches; it creates a merge proposal for a person to confirm.
//! - A new fact for a single-valued relation closes the open fact it contradicts (bitemporal).
//! - Projection is idempotent per (event, extractor version); a new version retracts the old version's facts.
mod official;

pub use official::{Official, official_ids};

use library_core::{
    Committed, ErrorCode, Kind, LibraryError, Op, RequestCtx, ScopeId, StateReader, StateWriter,
};
use library_quarantine::Extraction;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, sync::Arc};
use uuid::Uuid;

/// Relations that hold one value at a time: a new one ends the old.
pub const SINGLE_VALUED: [&str; 3] = ["assigned_to", "status_changed", "owns"];

const NS: Uuid = Uuid::from_u128(0x6c1b_7a2e_9d34_4f0b_8e21_5a7c_3d90_b1f4);

fn derived(parts: &[&str]) -> Uuid {
    Uuid::new_v5(&NS, parts.join("\u{1f}").as_bytes())
}

/// The event a projection reads, as ingest stored it.
pub struct EventRef<'a> {
    pub id: Uuid,
    pub scope: ScopeId,
    pub source: &'a str,
    pub kind: &'a str,
    pub occurred_at: i64,
    pub payload: &'a Value,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Projected {
    pub committed: Option<Committed>,
    pub created: usize,
    pub attached: usize,
    pub proposals: usize,
    pub facts: usize,
    pub closed: usize,
    pub retracted: usize,
    /// The event was already projected with this extractor version.
    pub already: bool,
}

pub struct Projector {
    writer: Arc<dyn StateWriter>,
    reader: Arc<dyn StateReader>,
    /// Runtime role: merge proposals are the projector's own table.
    pool: sqlx::PgPool,
}

fn obj(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

impl Projector {
    pub fn new(
        writer: Arc<dyn StateWriter>,
        reader: Arc<dyn StateReader>,
        pool: sqlx::PgPool,
    ) -> Self {
        Self {
            writer,
            reader,
            pool,
        }
    }

    /// Projects one extraction. `now` is when this runs (microseconds); it is used only to retract facts of
    /// an older extractor version, which a replay from empty never has.
    pub async fn project(
        &self,
        ctx: &RequestCtx,
        ev: &EventRef<'_>,
        ex: &Extraction,
        now: i64,
    ) -> Result<Projected, LibraryError> {
        let ctx = &ctx.clone().tainted_by(ex.taint);
        // Two projectors racing on the same new official entity: the loser's delta conflicts and re-plans.
        for _ in 0..3 {
            match self.try_project(ctx, ev, ex, now).await {
                Err(e) if e.code == ErrorCode::Conflict => continue,
                other => return other,
            }
        }
        Err(LibraryError::new(
            ErrorCode::Conflict,
            "The projection kept conflicting; try again.",
        ))
    }

    async fn try_project(
        &self,
        ctx: &RequestCtx,
        ev: &EventRef<'_>,
        ex: &Extraction,
        now: i64,
    ) -> Result<Projected, LibraryError> {
        let (scope, eid) = (ev.scope, ev.id.to_string());
        let version = ex.extractor_version.as_str();
        let mut out = Projected::default();
        let existing = self.reader.facts_of_event(ctx, scope, ev.id).await?;
        let derived_entity = |r: &str| derived(&["entity", &eid, version, r]);
        if existing.iter().any(|(_, v)| v == version) {
            out.already = true;
            return Ok(out);
        }
        let mut ops: Vec<Op> = vec![];
        for (id, v) in &existing {
            if v != version {
                ops.push(Op::Retract {
                    kind: Kind::Fact,
                    id: *id,
                    at: now,
                });
                out.retracted += 1;
            }
        }
        let official = official_ids(ev.source, ev.payload);
        let mut by_ref: HashMap<&str, Uuid> = HashMap::new();
        let mut proposals: Vec<(Uuid, Uuid)> = vec![];
        let mut planned: HashMap<Uuid, ()> = HashMap::new();
        for e in &ex.entities {
            // Only an id the source itself issued for this event counts; a model's reading of the text does not.
            let verified = e
                .external_ids
                .iter()
                .find_map(|(ns, v)| official.resolve(ns, v));
            let id = match verified {
                Some((ns, value, name)) => match self
                    .reader
                    .entity_by_external_id(ctx, scope, &ns, &value)
                    .await?
                {
                    Some(found) => {
                        out.attached += 1;
                        found
                    }
                    None => {
                        let id = derived(&["official", &scope.0.to_string(), &ns, &value]);
                        if planned.insert(id, ()).is_none() {
                            ops.push(Op::Create { kind: Kind::Entity, id, data: obj(json!({
                                "kind": e.kind, "name": name.unwrap_or_else(|| e.name.clone()), "external_ids": {ns: value}, "aliases": [e.name], "alias_source": ev.source,
                            })) });
                            out.created += 1;
                        }
                        id
                    }
                },
                None => {
                    let id = derived_entity(&e.reference);
                    for other in self.reader.entities_by_alias(ctx, scope, &e.name).await? {
                        proposals.push((other, id));
                    }
                    ops.push(Op::Create {
                        kind: Kind::Entity,
                        id,
                        data: obj(json!({"kind": e.kind, "name": e.name})),
                    });
                    out.created += 1;
                    id
                }
            };
            by_ref.insert(e.reference.as_str(), id);
        }
        let mut closing: Vec<Op> = vec![];
        for (i, f) in ex.facts.iter().enumerate() {
            let (Some(subject), object) = (
                by_ref.get(f.subject.as_str()).copied(),
                f.object.as_deref().and_then(|o| by_ref.get(o).copied()),
            ) else {
                continue; // quarantine already refused unresolved refs; this is belt and braces
            };
            let id = derived(&["fact", &eid, version, &i.to_string()]);
            let mut valid_to: Option<i64> = None;
            if SINGLE_VALUED.contains(&f.relation.as_str()) {
                for old in self
                    .reader
                    .open_facts(ctx, scope, subject, &f.relation)
                    .await?
                {
                    if old.object_id == object && old.statement == f.statement {
                        continue; // the same thing said again: not a contradiction
                    }
                    if old.valid_from <= f.valid_from {
                        closing.push(Op::Update {
                            kind: Kind::Fact,
                            id: old.id,
                            set: obj(json!({"valid_to": f.valid_from})),
                        });
                        out.closed += 1;
                    } else {
                        // This event describes an earlier state: it ended when the newer fact began.
                        valid_to = Some(old.valid_from);
                    }
                }
            }
            let mut data = json!({
                "subject_id": subject, "relation": f.relation, "object_id": object, "statement": f.statement,
                "valid_from": f.valid_from, "source_event_id": ev.id, "extractor_version": version,
                "confidence_permille": f.confidence_permille, "taint": "external",
                "source_ref": {"source": ev.source, "kind": ev.kind, "occurred_at": ev.occurred_at, "span": [f.source_span.start, f.source_span.end]},
            });
            if let (Some(t), Some(o)) = (valid_to, data.as_object_mut()) {
                o.insert("valid_to".into(), json!(t));
            }
            ops.push(Op::Create {
                kind: Kind::Fact,
                id,
                data: obj(data),
            });
            out.facts += 1;
        }
        ops.extend(closing);
        if ops.is_empty() {
            return Ok(out);
        }
        out.committed = Some(self.writer.commit(ctx, scope, ops).await?);
        out.proposals = self.propose(ctx, scope, &proposals).await?;
        Ok(out)
    }

    async fn propose(
        &self,
        ctx: &RequestCtx,
        scope: ScopeId,
        pairs: &[(Uuid, Uuid)],
    ) -> Result<usize, LibraryError> {
        if pairs.is_empty() {
            return Ok(0);
        }
        let mut tx = library_authz::begin(&self.pool, ctx).await?;
        for (a, b) in pairs {
            sqlx::query("INSERT INTO merge_proposals (tenant_id, scope_id, entity_a, entity_b, score) VALUES ($1, $2, $3, $4, 0.5)")
                .bind(ctx.tenant_id.0).bind(scope.0).bind(a).bind(b)
                .execute(&mut *tx).await.map_err(|_| LibraryError::internal())?;
        }
        tx.commit().await.map_err(|_| LibraryError::internal())?;
        Ok(pairs.len())
    }
}
