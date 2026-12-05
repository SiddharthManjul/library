#![allow(clippy::unwrap_used, clippy::expect_used)] // a manual tool
//! Runs the extraction eval on one locked provider and model. Spends the member's own usage.
//!   cargo run -p library-node --example extraction_eval -- <kiro|grok> <model> [--concurrency N]
use library_core::{Plan, Principal, RequestCtx, ScopeId, Taint, TenantId, TraceId};
use library_node::providers::{Harness, locked::ProviderModel};
use library_quarantine::{
    Quarantine, UntrustedInput,
    eval::{ExpectedFact, f1, score},
};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
struct Case {
    id: String,
    source: String,
    kind: String,
    text: String,
    facts: Vec<ExpectedFact>,
}

#[tokio::main]
async fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let harness = match a.first().map(String::as_str) {
        Some("grok") => Harness::GrokHeadless,
        _ => Harness::KiroAcp,
    };
    let model = a.get(1).cloned();
    let conc: usize = a
        .iter()
        .position(|x| x == "--concurrency")
        .and_then(|i| a.get(i + 1)?.parse().ok())
        .unwrap_or(4);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../evals/brain/extraction/cases.json");
    let cases: Vec<Case> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let q = Arc::new(Quarantine::new(Arc::new(ProviderModel {
        harness,
        model: model.clone(),
        effort: None,
    })));
    let ctx = RequestCtx {
        tenant_id: TenantId::new(),
        principal: Principal::System,
        roles: vec![],
        scopes: vec![ScopeId::new()],
        plan: Plan::Team,
        taint: Taint::Clean,
        trace_id: TraceId::new(),
        device_id: None,
    };
    let (mut tp, mut ex, mut want, mut refused) = (0, 0, 0, 0);
    for chunk in cases.chunks(conc) {
        let mut set = tokio::task::JoinSet::new();
        for c in chunk {
            let (q, ctx) = (q.clone(), ctx.clone());
            let (id, source, kind, text, facts) = (
                c.id.clone(),
                c.source.clone(),
                c.kind.clone(),
                c.text.clone(),
                c.facts.clone(),
            );
            set.spawn(async move {
                let r = q
                    .extract(
                        &ctx,
                        &UntrustedInput {
                            source: &source,
                            kind: &kind,
                            occurred_at: 1_795_000_000_000_000,
                            text: &text,
                        },
                    )
                    .await;
                (id, facts, r)
            });
        }
        while let Some(Ok((id, facts, r))) = set.join_next().await {
            match r {
                Ok(e) => {
                    let (t, x, w) = score(&e, &facts);
                    println!("{id:<24} tp={t} extracted={x} expected={w}");
                    if t != x || t != w {
                        let n = |r: &str| {
                            e.entities
                                .iter()
                                .find(|x| x.reference == r)
                                .map(|x| x.name.clone())
                                .unwrap_or_default()
                        };
                        for f in &e.facts {
                            println!(
                                "    got: {}({}, {}) \"{}\"",
                                f.relation,
                                n(&f.subject),
                                f.object.as_deref().map(n).unwrap_or_default(),
                                f.statement
                            );
                        }
                    }
                    (tp, ex, want) = (tp + t, ex + x, want + w);
                }
                Err(d) => {
                    println!("{id:<24} refused: {}", d.reason.as_str());
                    refused += 1;
                    want += facts.len();
                }
            }
        }
    }
    let score = f1(tp, ex, want);
    println!(
        "\n{harness:?} {model:?}: F1 {score:.3} (tp {tp}, extracted {ex}, expected {want}, refused {refused}) {}",
        if score >= 0.85 { "PASS" } else { "BELOW 0.85" }
    );
}
