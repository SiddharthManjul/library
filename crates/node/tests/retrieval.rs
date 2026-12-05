#![allow(clippy::unwrap_used, clippy::expect_used)]
use library_core::{BoxFuture, ModelFailure, ModelRequest, QuarantineModel, RequestCtx, ScopeId};
use library_node::brain::{Brain, Slice};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Mutex};
use uuid::Uuid;

fn corpus() -> (Brain, HashMap<String, Uuid>, Value) {
    let v: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../evals/brain/retrieval/cases.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let mut ids = HashMap::new();
    let scope = ScopeId::new();
    let slices = v["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let id = Uuid::new_v4();
            ids.insert(d["id"].as_str().unwrap().to_string(), id);
            Slice {
                id,
                scope,
                kind: "fact",
                text: d["text"].as_str().unwrap().into(),
                source: json!({"title": d["id"]}),
                score: 0.0,
            }
        })
        .collect();
    (Brain::from_slices(slices), ids, v)
}

#[test]
fn retrieval_recall_at_10_meets_the_gate() {
    let (b, ids, v) = corpus();
    let qs = v["queries"].as_array().unwrap();
    let mut total = 0.0;
    for q in qs {
        let got: Vec<Uuid> = b
            .context(q["query"].as_str().unwrap(), 10)
            .iter()
            .map(|s| s.id)
            .collect();
        let rel: Vec<Uuid> = q["relevant"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| ids[r.as_str().unwrap()])
            .collect();
        let hit = rel.iter().filter(|r| got.contains(r)).count() as f64 / rel.len() as f64;
        total += hit;
    }
    let recall = total / qs.len() as f64;
    println!("recall@10 = {recall:.3}");
    assert!(recall >= 0.90, "recall@10 {recall:.3} is below 0.90");
}

struct Answer(Mutex<String>);
impl QuarantineModel for Answer {
    fn complete<'a>(
        &'a self,
        _: &'a RequestCtx,
        req: ModelRequest,
    ) -> BoxFuture<'a, Result<String, ModelFailure>> {
        Box::pin(async move {
            assert!(
                req.user.contains("<<<BLOCK-"),
                "context goes in marked blocks"
            );
            Ok(self.0.lock().unwrap().clone())
        })
    }
}

#[tokio::test]
async fn ask_returns_the_answer_with_the_blocks_it_cites_and_refuses_made_up_citations() {
    let (b, ids, _) = corpus();
    let m = Answer(Mutex::new(json!({"answer": "The payments migration is blocked by the vendor API outage.", "citations": [0]}).to_string()));
    let (answer, cited) = b
        .ask("what is blocking the payments migration", &m)
        .await
        .unwrap();
    assert!(answer.contains("vendor API"));
    assert_eq!(cited.len(), 1);
    assert!([ids["f08"], ids["e05"]].contains(&cited[0].id));
    *m.0.lock().unwrap() = json!({"answer": "x", "citations": [42]}).to_string();
    assert_eq!(
        b.ask("payments", &m).await.unwrap_err(),
        "cites a block it was not given"
    );
    *m.0.lock().unwrap() = "Sure! The answer is...".into();
    assert!(b.ask("payments", &m).await.is_err());
}
