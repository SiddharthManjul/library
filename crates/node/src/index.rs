//! P4-06 (full-text part): an in-memory BM25 index over the replica's opened records, built at unlock and
//! never written to disk.
use std::collections::HashMap;
use uuid::Uuid;

pub fn tokens(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

#[derive(Default)]
pub struct TextIndex {
    docs: Vec<(Uuid, usize)>,
    postings: HashMap<String, Vec<(usize, u32)>>,
    total_len: usize,
}

impl TextIndex {
    pub fn add(&mut self, id: Uuid, text: &str) {
        let toks = tokens(text);
        let doc = self.docs.len();
        let mut tf: HashMap<String, u32> = HashMap::new();
        for t in &toks {
            *tf.entry(t.clone()).or_default() += 1;
        }
        for (t, n) in tf {
            self.postings.entry(t).or_default().push((doc, n));
        }
        self.total_len += toks.len();
        self.docs.push((id, toks.len()));
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// The best `k` documents for `query` by BM25 (k1 = 1.2, b = 0.75), best first; ties by id.
    pub fn search(&self, query: &str, k: usize) -> Vec<(Uuid, f64)> {
        let n = self.docs.len() as f64;
        if n == 0.0 {
            return vec![];
        }
        let avg = self.total_len as f64 / n;
        let mut score: HashMap<usize, f64> = HashMap::new();
        let mut q = tokens(query);
        q.sort();
        q.dedup();
        for t in q {
            let Some(p) = self.postings.get(&t) else {
                continue;
            };
            let idf = ((n - p.len() as f64 + 0.5) / (p.len() as f64 + 0.5) + 1.0).ln();
            for (doc, tf) in p {
                let len = self.docs[*doc].1 as f64;
                let tf = f64::from(*tf);
                *score.entry(*doc).or_default() +=
                    idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * len / avg.max(1.0)));
            }
        }
        let mut out: Vec<(Uuid, f64)> = score
            .into_iter()
            .map(|(d, s)| (self.docs[d].0, s))
            .collect();
        out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        out.truncate(k);
        out
    }
}
