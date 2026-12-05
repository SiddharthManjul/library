//! Runs one raw model answer through the quarantine checks. For trying a provider by hand:
//! `cargo run -p library-quarantine --example check_answer -- <input.txt> <answer.txt>`
//! Prints the outcome category and counts, never the text itself.
use library_core::{
    BoxFuture, ModelFailure, ModelRequest, Plan, Principal, QuarantineModel, RequestCtx, ScopeId,
    Taint, TenantId, TraceId,
};
use library_quarantine::{Quarantine, UntrustedInput};
use std::sync::Arc;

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

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(input), Some(answer)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: check_answer <input.txt> <answer.txt>");
        std::process::exit(2);
    };
    let (text, raw) = match (
        std::fs::read_to_string(input),
        std::fs::read_to_string(answer),
    ) {
        (Ok(t), Ok(a)) => (t, a),
        _ => {
            eprintln!("could not read the files");
            std::process::exit(2);
        }
    };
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
    let q = Quarantine::new(Arc::new(Fixed(raw)));
    let r = q
        .extract(
            &ctx,
            &UntrustedInput {
                source: "github",
                kind: "github.pull_request.opened",
                occurred_at: 1_795_000_000_000_000,
                text: &text,
            },
        )
        .await;
    match r {
        Ok(e) => println!(
            "accepted: {} entities, {} facts, {} dropped ids, taint {:?}",
            e.entities.len(),
            e.facts.len(),
            e.dropped_ids,
            e.taint
        ),
        Err(d) => println!("refused: {}", d.reason.as_str()),
    }
}
