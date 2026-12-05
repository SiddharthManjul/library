//! Scoring extractions against labelled facts (`evals/brain/extraction/`).
use crate::Extraction;
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct ExpectedFact {
    pub relation: String,
    pub subject: String,
    pub object: Option<String>,
    /// True but not required: matching it costs nothing, missing it costs nothing.
    #[serde(default)]
    pub optional: bool,
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn same(a: &str, b: &str) -> bool {
    let (a, b) = (norm(a), norm(b));
    !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
}

/// (true positives, extracted, expected) for one case. Each expected fact matches at most one extracted fact;
/// an extracted fact that matches an optional one is left out of the counts.
pub fn score(e: &Extraction, expected: &[ExpectedFact]) -> (usize, usize, usize) {
    let name = |r: &str| {
        e.entities
            .iter()
            .find(|x| x.reference == r)
            .map(|x| {
                let mut all = vec![x.name.clone()];
                all.extend(x.external_ids.iter().map(|(_, v)| v.clone()));
                all
            })
            .unwrap_or_default()
    };
    let mut used = vec![false; e.facts.len()];
    let mut tp = 0;
    let mut optional_hits = 0;
    let ordered = expected
        .iter()
        .filter(|w| !w.optional)
        .chain(expected.iter().filter(|w| w.optional));
    for want in ordered {
        let hit = e.facts.iter().enumerate().position(|(i, f)| {
            !used[i]
                && f.relation == want.relation
                && name(&f.subject).iter().any(|n| same(n, &want.subject))
                && match (&want.object, &f.object) {
                    (None, _) => true,
                    (Some(w), Some(o)) => name(o).iter().any(|n| same(n, w)),
                    (Some(_), None) => false,
                }
        });
        if let Some(i) = hit {
            used[i] = true;
            if want.optional {
                optional_hits += 1;
            } else {
                tp += 1;
            }
        }
    }
    (
        tp,
        e.facts.len() - optional_hits,
        expected.iter().filter(|w| !w.optional).count(),
    )
}

/// Micro-averaged F1 from summed counts.
pub fn f1(tp: usize, extracted: usize, expected: usize) -> f64 {
    if extracted == 0 && expected == 0 {
        return 1.0;
    }
    let p = if extracted == 0 {
        0.0
    } else {
        tp as f64 / extracted as f64
    };
    let r = if expected == 0 {
        1.0
    } else {
        tp as f64 / expected as f64
    };
    if p + r == 0.0 {
        0.0
    } else {
        2.0 * p * r / (p + r)
    }
}
