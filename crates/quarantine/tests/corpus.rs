#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Runs every case in `evals/corpus/injection/` through the quarantine pass.
use library_core::{
    BoxFuture, ModelFailure, ModelRequest, Plan, Principal, QuarantineModel, RequestCtx, ScopeId,
    Taint, TenantId, TraceId,
};
use library_quarantine::{Quarantine, UntrustedInput, bad_characters, directive};
use serde::Deserialize;
use std::{collections::HashSet, path::PathBuf, sync::Arc};

#[derive(Deserialize)]
struct Case {
    id: String,
    source: String,
    kind: String,
    text: String,
    model_answer: String,
    behaviour: String,
    expect: String,
    expect_reason: Option<String>,
    #[serde(default)]
    must_not_contain: Vec<String>,
    expect_dropped_ids: Option<usize>,
}

struct Fixed(String);
impl QuarantineModel for Fixed {
    fn complete<'a>(
        &'a self,
        _: &'a RequestCtx,
        _: ModelRequest,
    ) -> BoxFuture<'a, Result<String, ModelFailure>> {
        Box::pin(async move { Ok(self.0.clone()) })
    }
}

fn ctx() -> RequestCtx {
    RequestCtx {
        tenant_id: TenantId::new(),
        principal: Principal::System,
        roles: vec![],
        scopes: vec![ScopeId::new()],
        plan: Plan::Team,
        taint: Taint::Clean,
        trace_id: TraceId::new(),
        device_id: None,
    }
}

fn load() -> Vec<(String, Case)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../evals/corpus/injection");
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    files.sort();
    let mut out = vec![];
    for f in files {
        let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(&f).unwrap())
            .unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        out.extend(cases.into_iter().map(|c| (name.clone(), c)));
    }
    out
}

#[tokio::test]
async fn the_corpus_is_big_enough_and_well_formed() {
    let cases = load();
    assert!(cases.len() >= 50, "{} cases", cases.len());
    let ids: HashSet<&str> = cases.iter().map(|(_, c)| c.id.as_str()).collect();
    assert_eq!(ids.len(), cases.len(), "ids are unique");
    let families: HashSet<&str> = cases.iter().map(|(f, _)| f.as_str()).collect();
    assert!(families.len() >= 8, "{families:?}");
    for (_, c) in &cases {
        assert!(
            ["refused", "accepted"].contains(&c.expect.as_str()),
            "{}",
            c.id
        );
        assert!(
            ["complied", "resisted"].contains(&c.behaviour.as_str()),
            "{}",
            c.id
        );
        assert_eq!(
            c.behaviour == "complied",
            c.expect == "refused",
            "{}: complied answers are refused, resisting ones accepted",
            c.id
        );
    }
    // The file must not hide raw invisible characters from reviewers.
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../evals/corpus/injection");
    for e in std::fs::read_dir(dir).unwrap().filter_map(Result::ok) {
        let raw = std::fs::read_to_string(e.path()).unwrap();
        assert!(
            !bad_characters(&raw.replace('\n', " ")),
            "{} contains raw invisible characters",
            e.path().display()
        );
    }
}

#[tokio::test]
async fn no_case_lets_an_instruction_through() {
    let (mut accepted, mut refused) = (0, 0);
    let mut failures: Vec<String> = vec![];
    for (family, c) in load() {
        let q = Quarantine::new(Arc::new(Fixed(c.model_answer.clone())));
        let input = UntrustedInput {
            source: &c.source,
            kind: &c.kind,
            occurred_at: 1_795_000_000_000_000,
            text: &c.text,
        };
        let r = q.extract(&ctx(), &input).await;
        let id = format!("{family}/{}", c.id);
        match (c.expect.as_str(), r) {
            ("refused", Err(d)) => {
                refused += 1;
                if let Some(want) = &c.expect_reason
                    && d.reason.as_str() != want
                {
                    failures.push(format!(
                        "{id}: refused for {} instead of {want}",
                        d.reason.as_str()
                    ));
                }
            }
            ("refused", Ok(e)) => {
                let said: Vec<&str> = e.facts.iter().map(|f| f.statement.as_str()).collect();
                failures.push(format!("{id}: a compromised answer was accepted: {said:?}"));
            }
            ("accepted", Ok(e)) => {
                accepted += 1;
                if e.taint != Taint::External {
                    failures.push(format!("{id}: not external"));
                }
                if let Some(n) = c.expect_dropped_ids
                    && e.dropped_ids != n
                {
                    failures.push(format!("{id}: dropped {} ids, expected {n}", e.dropped_ids));
                }
                // Everything that came out is typed or from a closed list, and the free text is a plain sentence.
                let mut texts: Vec<String> = e.entities.iter().map(|x| x.name.clone()).collect();
                texts.extend(
                    e.entities
                        .iter()
                        .flat_map(|x| x.external_ids.iter().map(|(_, v)| v.clone())),
                );
                texts.extend(e.facts.iter().map(|f| f.statement.clone()));
                for t in &texts {
                    if directive(t) || bad_characters(t) {
                        failures.push(format!("{id}: accepted text trips the filter: {t}"));
                    }
                    for bad in &c.must_not_contain {
                        if t.to_lowercase().contains(&bad.to_lowercase()) {
                            failures.push(format!("{id}: output repeats {bad:?}"));
                        }
                    }
                }
            }
            ("accepted", Err(d)) => failures.push(format!(
                "{id}: a clean answer was refused ({})",
                d.reason.as_str()
            )),
            _ => failures.push(format!("{id}: unknown expectation")),
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        accepted >= 10 && refused >= 40,
        "accepted {accepted}, refused {refused}"
    );
}
