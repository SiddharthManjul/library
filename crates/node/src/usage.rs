//! The usage meter's node side: runs and time per day, provider and job kind, reported in batches.
use crate::relay_worker::RelayApi;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex};

/// (day, provider, job kind) -> (runs, seconds)
type Counts = BTreeMap<(String, String, String), (i64, i64)>;

#[derive(Default)]
pub struct UsageMeter {
    /// (day, provider, kind) -> (runs, seconds)
    counts: Mutex<Counts>,
}

fn today() -> String {
    let d = time::OffsetDateTime::now_utc().date();
    format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
}

impl UsageMeter {
    pub fn record(&self, provider: &str, kind: &str, seconds: u64) {
        let mut c = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = c
            .entry((today(), provider.to_string(), kind.to_string()))
            .or_default();
        e.0 += 1;
        e.1 += i64::try_from(seconds).unwrap_or(i64::MAX);
    }

    /// What has been counted and not yet reported.
    pub fn pending(&self) -> Vec<Value> {
        let c = self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        c.iter().map(|((day, p, k), (runs, secs))| json!({"day": day, "provider": p, "job_kind": k, "runs": runs, "seconds": secs})).collect()
    }

    /// Sends everything counted so far. Counts are cleared only once the server has accepted them.
    pub async fn report(&self, api: &dyn RelayApi) -> bool {
        let entries = self.pending();
        if entries.is_empty() {
            return true;
        }
        if api
            .call("usage.report", json!({"entries": entries}))
            .await
            .is_ok()
        {
            let mut c = self
                .counts
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            for e in &entries {
                let key = (
                    e["day"].as_str().unwrap_or_default().to_string(),
                    e["provider"].as_str().unwrap_or_default().to_string(),
                    e["job_kind"].as_str().unwrap_or_default().to_string(),
                );
                if let Some(v) = c.get_mut(&key) {
                    v.0 -= e["runs"].as_i64().unwrap_or(0);
                    v.1 -= e["seconds"].as_i64().unwrap_or(0);
                    if v.0 <= 0 && v.1 <= 0 {
                        c.remove(&key);
                    }
                }
            }
            true
        } else {
            false
        }
    }
}
