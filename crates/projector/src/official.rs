//! Ids the source system itself put in an event. These, and only these, attach entities automatically.
use serde_json::Value;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Official {
    /// (namespace, canonical id, display name, other spellings that name the same account)
    people: Vec<(String, String, Option<String>, Vec<String>)>,
}

impl Official {
    /// Matches a claimed id against the event's official ones. A GitHub login resolves to the numeric id,
    /// which is what entities are keyed on, because logins can be renamed and reused.
    pub fn resolve(&self, ns: &str, value: &str) -> Option<(String, String, Option<String>)> {
        self.people.iter().find_map(|(n, id, name, spellings)| {
            (n == ns && (id == value || spellings.iter().any(|s| s.eq_ignore_ascii_case(value))))
                .then(|| (n.clone(), id.clone(), name.clone()))
        })
    }

    pub fn len(&self) -> usize {
        self.people.len()
    }

    pub fn is_empty(&self) -> bool {
        self.people.is_empty()
    }

    fn add(&mut self, ns: &str, id: String, name: Option<String>, spellings: Vec<String>) {
        if !id.is_empty()
            && id.len() <= 64
            && !self.people.iter().any(|(n, i, _, _)| n == ns && *i == id)
        {
            self.people.push((ns.to_string(), id, name, spellings));
        }
    }
}

fn github_user(o: &mut Official, u: &Value) {
    let (Some(id), login) = (
        u.get("id").and_then(Value::as_u64),
        u.get("login").and_then(Value::as_str),
    ) else {
        return;
    };
    if u.get("type").and_then(Value::as_str) == Some("Bot") {
        return;
    }
    let login = login.map(str::to_string);
    o.add(
        "github",
        id.to_string(),
        login.clone(),
        login.into_iter().collect(),
    );
}

pub fn official_ids(source: &str, payload: &Value) -> Official {
    let mut o = Official::default();
    match source {
        "github" => {
            for p in [
                "/sender",
                "/pull_request/user",
                "/issue/user",
                "/comment/user",
                "/review/user",
                "/assignee",
                "/pull_request/merged_by",
                "/requested_reviewer",
            ] {
                if let Some(u) = payload.pointer(p) {
                    github_user(&mut o, u);
                }
            }
            for p in [
                "/pull_request/assignees",
                "/issue/assignees",
                "/pull_request/requested_reviewers",
            ] {
                for u in payload
                    .pointer(p)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    github_user(&mut o, u);
                }
            }
        }
        "slack" => {
            let valid = |s: &str| {
                s.len() <= 32
                    && s.starts_with(['U', 'W'])
                    && s.chars().all(|c| c.is_ascii_alphanumeric())
            };
            for p in ["/event/user", "/event/item_user", "/event/message/user"] {
                if let Some(u) = payload
                    .pointer(p)
                    .and_then(Value::as_str)
                    .filter(|u| valid(u))
                {
                    o.add("slack", u.to_string(), None, vec![]);
                }
            }
        }
        // MCP servers and generic webhooks issue no ids Library can trust for people.
        _ => {}
    }
    o
}
