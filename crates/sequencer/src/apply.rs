//! Turns one op into rows. Every kind takes a closed set of fields with checked types, and every write is
//! confined to the delta's own scope: an op naming a row elsewhere fails, and so does the whole delta.
use crate::store::{db, invalid};
use library_core::{ErrorCode, Kind, LibraryError, Op, RequestCtx, ScopeId};
use serde_json::{Map, Value};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

type Tx<'a> = Transaction<'static, Postgres>;

fn not_found() -> LibraryError {
    LibraryError::new(
        ErrorCode::NotFound,
        "A change refers to something that does not exist in this scope.",
    )
}

struct Fields<'a>(&'a Map<String, Value>);

impl<'a> Fields<'a> {
    /// Refuses any key outside `allowed`, so a typo or an injected field never passes silently.
    fn only(m: &'a Map<String, Value>, allowed: &[&str]) -> Result<Self, LibraryError> {
        if m.keys().all(|k| allowed.contains(&k.as_str())) {
            Ok(Self(m))
        } else {
            Err(invalid("A change has a field this kind does not take."))
        }
    }
    fn text(&self, k: &str, max: usize) -> Result<Option<String>, LibraryError> {
        match self.0.get(k) {
            None => Ok(None),
            Some(Value::String(s)) if !s.is_empty() && s.chars().count() <= max => {
                Ok(Some(s.clone()))
            }
            Some(_) => Err(invalid("A text field is empty, too long or not text.")),
        }
    }
    fn req_text(&self, k: &str, max: usize) -> Result<String, LibraryError> {
        self.text(k, max)?
            .ok_or_else(|| invalid("A required field is missing."))
    }
    fn uuid(&self, k: &str) -> Result<Option<Uuid>, LibraryError> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => s
                .parse()
                .map(Some)
                .map_err(|_| invalid("An id is not valid.")),
            Some(_) => Err(invalid("An id is not valid.")),
        }
    }
    fn int(&self, k: &str, lo: i64, hi: i64) -> Result<Option<i64>, LibraryError> {
        match self.0.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_i64()
                .filter(|n| (lo..=hi).contains(n))
                .map(Some)
                .ok_or_else(|| invalid("A number is out of range.")),
        }
    }
    fn object(&self, k: &str) -> Result<Option<Value>, LibraryError> {
        match self.0.get(k) {
            None => Ok(None),
            Some(v @ Value::Object(_)) => Ok(Some(v.clone())),
            Some(_) => Err(invalid("A field must be an object.")),
        }
    }
    fn array(&self, k: &str) -> Result<Option<Value>, LibraryError> {
        match self.0.get(k) {
            None => Ok(None),
            Some(v @ Value::Array(_)) => Ok(Some(v.clone())),
            Some(_) => Err(invalid("A field must be a list.")),
        }
    }
    fn uuids(&self, k: &str) -> Result<Option<Vec<Uuid>>, LibraryError> {
        match self.0.get(k) {
            None => Ok(None),
            Some(Value::Array(a)) => a
                .iter()
                .map(|x| {
                    x.as_str()
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| invalid("An id is not valid."))
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some),
            Some(_) => Err(invalid("A field must be a list of ids.")),
        }
    }
}

const MAX_TIME: i64 = 253_402_300_799_999_999; // 9999-12-31, in microseconds
const ENTITY_KINDS: [&str; 9] = [
    "person",
    "repo",
    "pull_request",
    "issue",
    "channel",
    "project",
    "decision",
    "customer",
    "document",
];
const PLAYBOOK_STATUS: [&str; 3] = ["pending", "active", "deprecated"];

fn ts(us: i64) -> String {
    format!("TIMESTAMPTZ 'epoch' + ({us}::bigint * INTERVAL '1 microsecond')")
}

async fn exec(
    tx: &mut Tx<'_>,
    q: sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments>,
) -> Result<u64, LibraryError> {
    q.execute(&mut **tx)
        .await
        .map(|r| r.rows_affected())
        .map_err(|e| match &e {
            sqlx::Error::Database(d) if d.is_unique_violation() => {
                LibraryError::new(ErrorCode::Conflict, "That already exists.")
            }
            sqlx::Error::Database(d) if d.is_foreign_key_violation() => not_found(),
            sqlx::Error::Database(d) if d.is_check_violation() => {
                invalid("A change breaks a rule of its kind.")
            }
            _ => db(e),
        })
}

fn one(n: u64) -> Result<(), LibraryError> {
    if n == 1 { Ok(()) } else { Err(not_found()) }
}

/// Names an entity is also known by. They only ever propose merges, never attach on their own.
async fn aliases(
    tx: &mut Tx<'_>,
    t: Uuid,
    s: Uuid,
    id: Uuid,
    f: &Fields<'_>,
) -> Result<(), LibraryError> {
    let Some(Value::Array(list)) = f.0.get("aliases") else {
        return Ok(());
    };
    let source = f
        .text("alias_source", 32)?
        .unwrap_or_else(|| "extraction".into());
    if list.len() > 20 {
        return Err(invalid("Too many aliases."));
    }
    for a in list {
        let Some(a) = a
            .as_str()
            .filter(|a| !a.is_empty() && a.chars().count() <= 200)
        else {
            return Err(invalid("An alias is empty or too long."));
        };
        exec(tx, sqlx::query("INSERT INTO entity_aliases (tenant_id, scope_id, entity_id, alias, source) VALUES ($1, $2, $3, $4, $5) ON CONFLICT (entity_id, alias) DO NOTHING")
            .bind(t).bind(s).bind(id).bind(a).bind(&source)).await?;
    }
    Ok(())
}

pub(crate) async fn op(
    tx: &mut Tx<'_>,
    ctx: &RequestCtx,
    scope: ScopeId,
    seq: i64,
    op: &Op,
) -> Result<(), LibraryError> {
    let (t, s) = (ctx.tenant_id.0, scope.0);
    match op {
        Op::Create {
            kind: Kind::Entity,
            id,
            data,
        } => {
            let f = Fields::only(
                data,
                &[
                    "kind",
                    "name",
                    "summary",
                    "external_ids",
                    "aliases",
                    "alias_source",
                ],
            )?;
            let kind = f.req_text("kind", 32)?;
            if !ENTITY_KINDS.contains(&kind.as_str()) {
                return Err(invalid("Unknown entity kind."));
            }
            let q = sqlx::query("INSERT INTO entities (id, tenant_id, scope_id, kind, name, summary, external_ids, seq) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
                .bind(id).bind(t).bind(s).bind(kind).bind(f.req_text("name", 200)?).bind(f.text("summary", 2000)?)
                .bind(f.object("external_ids")?.unwrap_or_else(|| Value::Object(Map::new()))).bind(seq);
            one(exec(tx, q).await?)?;
            aliases(tx, t, s, *id, &f).await
        }
        Op::Update {
            kind: Kind::Entity,
            id,
            set,
        } => {
            let f = Fields::only(
                set,
                &["name", "summary", "external_ids", "aliases", "alias_source"],
            )?;
            let q = sqlx::query("UPDATE entities SET name = COALESCE($3, name), summary = COALESCE($4, summary), external_ids = COALESCE($5, external_ids), seq = $6 WHERE id = $1 AND scope_id = $2 AND merged_into IS NULL")
                .bind(id).bind(s).bind(f.text("name", 200)?).bind(f.text("summary", 2000)?).bind(f.object("external_ids")?).bind(seq);
            one(exec(tx, q).await?)?;
            aliases(tx, t, s, *id, &f).await
        }
        Op::Merge {
            kind: Kind::Entity,
            from,
            into,
        } => {
            if from == into {
                return Err(invalid("An entity cannot merge into itself."));
            }
            let target = sqlx::query(
                "SELECT 1 FROM entities WHERE id = $1 AND scope_id = $2 AND merged_into IS NULL",
            )
            .bind(into)
            .bind(s);
            one(exec(tx, target).await?)?;
            let q = sqlx::query("UPDATE entities SET merged_into = $3, seq = $4 WHERE id = $1 AND scope_id = $2 AND merged_into IS NULL").bind(from).bind(s).bind(into).bind(seq);
            one(exec(tx, q).await?)?;
            // Facts follow the surviving entity.
            exec(tx, sqlx::query("UPDATE facts SET subject_id = $2, seq = $4 WHERE subject_id = $1 AND scope_id = $3").bind(from).bind(into).bind(s).bind(seq)).await?;
            exec(tx, sqlx::query("UPDATE facts SET object_id = $2, seq = $4 WHERE object_id = $1 AND scope_id = $3").bind(from).bind(into).bind(s).bind(seq)).await?;
            Ok(())
        }
        Op::Split {
            kind: Kind::Entity,
            from,
            into,
        } => {
            // Undoes merges: each listed entity must have been merged into `from`, and becomes itself again.
            // Facts stay where the merge put them; moving any back is an explicit update op.
            for e in into {
                let q = sqlx::query("UPDATE entities SET merged_into = NULL, seq = $4 WHERE id = $1 AND scope_id = $2 AND merged_into = $3").bind(e).bind(s).bind(from).bind(seq);
                one(exec(tx, q).await?)?;
            }
            Ok(())
        }
        Op::Create {
            kind: Kind::Fact,
            id,
            data,
        } => {
            let f = Fields::only(
                data,
                &[
                    "subject_id",
                    "relation",
                    "object_id",
                    "statement",
                    "valid_from",
                    "valid_to",
                    "source_event_id",
                    "source_ref",
                    "extractor_version",
                    "confidence_permille",
                    "taint",
                ],
            )?;
            let taint = f.text("taint", 16)?.unwrap_or_else(|| "external".into());
            let from = f
                .int("valid_from", 0, MAX_TIME)?
                .ok_or_else(|| invalid("A fact needs valid_from."))?;
            let to = f.int("valid_to", 0, MAX_TIME)?;
            if to.is_some_and(|to| to < from) {
                return Err(invalid("A fact cannot end before it starts."));
            }
            let sql = format!(
                "INSERT INTO facts (id, tenant_id, scope_id, subject_id, relation, object_id, statement, valid_from, valid_to, source_event_id, source_ref, extractor_version, confidence, taint, seq) \
                 SELECT $1, $2, $3, $4, $5, $6, $7, {}, {}, $8, $9, $10, $11::real / 1000, $12, $13 \
                 WHERE EXISTS (SELECT 1 FROM entities WHERE id = $4 AND scope_id = $3 AND merged_into IS NULL) AND ($6::uuid IS NULL OR EXISTS (SELECT 1 FROM entities WHERE id = $6 AND scope_id = $3 AND merged_into IS NULL))",
                ts(from),
                to.map(ts).unwrap_or_else(|| "NULL".into())
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(id)
                .bind(t)
                .bind(s)
                .bind(
                    f.uuid("subject_id")?
                        .ok_or_else(|| invalid("A fact needs a subject."))?,
                )
                .bind(f.req_text("relation", 64)?)
                .bind(f.uuid("object_id")?)
                .bind(f.req_text("statement", 500)?)
                .bind(
                    f.uuid("source_event_id")?
                        .ok_or_else(|| invalid("A fact needs its source event."))?,
                )
                .bind(
                    f.object("source_ref")?
                        .unwrap_or_else(|| Value::Object(Map::new())),
                )
                .bind(f.req_text("extractor_version", 64)?)
                .bind(
                    f.int("confidence_permille", 0, 1000)?
                        .ok_or_else(|| invalid("A fact needs a confidence."))?
                        as i32,
                )
                .bind(taint)
                .bind(seq);
            one(exec(tx, q).await?)
        }
        Op::Update {
            kind: Kind::Fact,
            id,
            set,
        } => {
            let f = Fields::only(set, &["valid_to", "confidence_permille"])?;
            let to = f.int("valid_to", 0, MAX_TIME)?;
            let sql = format!(
                "UPDATE facts SET valid_to = COALESCE({}, valid_to), confidence = COALESCE($3::real / 1000, confidence), seq = $4 WHERE id = $1 AND scope_id = $2 AND retracted_at IS NULL{}",
                to.map(ts).unwrap_or_else(|| "NULL".into()),
                to.map(|t| format!(" AND valid_from <= {}", ts(t)))
                    .unwrap_or_default()
            );
            let q = sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(id)
                .bind(s)
                .bind(f.int("confidence_permille", 0, 1000)?.map(|c| c as i32))
                .bind(seq);
            one(exec(tx, q).await?)
        }
        Op::Retract {
            kind: Kind::Fact,
            id,
            at,
        } => {
            if !(0..=MAX_TIME).contains(at) {
                return Err(invalid("A time is out of range."));
            }
            let sql = format!(
                "UPDATE facts SET retracted_at = {}, seq = $3 WHERE id = $1 AND scope_id = $2 AND retracted_at IS NULL",
                ts(*at)
            );
            one(exec(
                tx,
                sqlx::query(sqlx::AssertSqlSafe(sql))
                    .bind(id)
                    .bind(s)
                    .bind(seq),
            )
            .await?)
        }
        Op::Create {
            kind: Kind::Summary,
            id,
            data,
        } => {
            let f = Fields::only(
                data,
                &["community_key", "member_ids", "summary", "citations"],
            )?;
            let q = sqlx::query("INSERT INTO community_summaries (id, tenant_id, scope_id, community_key, member_ids, summary, citations, computed_seq) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
                .bind(id).bind(t).bind(s).bind(f.req_text("community_key", 128)?).bind(f.uuids("member_ids")?.unwrap_or_default())
                .bind(f.req_text("summary", 4000)?).bind(f.array("citations")?.unwrap_or_else(|| Value::Array(vec![]))).bind(seq);
            one(exec(tx, q).await?)
        }
        Op::Update {
            kind: Kind::Summary,
            id,
            set,
        } => {
            let f = Fields::only(set, &["member_ids", "summary", "citations"])?;
            let q = sqlx::query("UPDATE community_summaries SET member_ids = COALESCE($3, member_ids), summary = COALESCE($4, summary), citations = COALESCE($5, citations), computed_seq = $6 WHERE id = $1 AND scope_id = $2")
                .bind(id).bind(s).bind(f.uuids("member_ids")?).bind(f.text("summary", 4000)?).bind(f.array("citations")?).bind(seq);
            one(exec(tx, q).await?)
        }
        Op::Create {
            kind: Kind::PlaybookItem,
            id,
            data,
        } => {
            let f = Fields::only(data, &["department", "content", "status", "source_run_id"])?;
            let status = f.text("status", 16)?.unwrap_or_else(|| "pending".into());
            if !PLAYBOOK_STATUS.contains(&status.as_str()) {
                return Err(invalid("Unknown playbook status."));
            }
            let q = sqlx::query("INSERT INTO playbook_items (id, tenant_id, scope_id, department, content, status, source_run_id) VALUES ($1, $2, $3, $4, $5, $6, $7)")
                .bind(id).bind(t).bind(s).bind(f.req_text("department", 64)?).bind(f.req_text("content", 2000)?).bind(status).bind(f.uuid("source_run_id")?);
            one(exec(tx, q).await?)
        }
        Op::Update {
            kind: Kind::PlaybookItem,
            id,
            set,
        } => {
            let f = Fields::only(set, &["content", "status", "helpful", "harmful"])?;
            let status = f.text("status", 16)?;
            if status
                .as_deref()
                .is_some_and(|x| !PLAYBOOK_STATUS.contains(&x))
            {
                return Err(invalid("Unknown playbook status."));
            }
            let q = sqlx::query("UPDATE playbook_items SET content = COALESCE($3, content), status = COALESCE($4, status), helpful = COALESCE($5, helpful), harmful = COALESCE($6, harmful) WHERE id = $1 AND scope_id = $2")
                .bind(id).bind(s).bind(f.text("content", 2000)?).bind(status)
                .bind(f.int("helpful", 0, i64::from(i32::MAX))?.map(|n| n as i32)).bind(f.int("harmful", 0, i64::from(i32::MAX))?.map(|n| n as i32));
            one(exec(tx, q).await?)
        }
        Op::Retract {
            kind: Kind::PlaybookItem,
            id,
            ..
        } => one(exec(
            tx,
            sqlx::query(
                "UPDATE playbook_items SET status = 'deprecated' WHERE id = $1 AND scope_id = $2",
            )
            .bind(id)
            .bind(s),
        )
        .await?),
        _ => Err(invalid("That change is not supported for this kind.")),
    }
}
