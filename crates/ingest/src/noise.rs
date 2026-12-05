//! Events nobody should spend a model call on. They are dropped at the door and counted, never stored.
//! Duplicates are not here: the unique key already handles them.
use crate::envelope::Envelope;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Noise {
    /// Sent by a bot account.
    Bot,
    /// An emoji reaction.
    Reaction,
    /// Build and status chatter (checks, workflow runs, deployments).
    Ci,
    /// Typing indicators and similar.
    Ephemeral,
}

const GITHUB_CI_KINDS: [&str; 6] = [
    "github.check_run",
    "github.check_suite",
    "github.status",
    "github.workflow_run",
    "github.workflow_job",
    "github.deployment_status",
];

fn str_at<'a>(env: &'a Envelope, path: &[&str]) -> Option<&'a str> {
    let mut cur = env.payload.get(*path.first()?)?;
    for k in &path[1..] {
        cur = cur.get(*k)?;
    }
    cur.as_str()
}

fn present(env: &Envelope, path: &[&str]) -> bool {
    let mut cur = env.payload.get(path[0]);
    for k in &path[1..] {
        cur = cur.and_then(|v| v.get(*k));
    }
    !matches!(cur, None | Some(Value::Null))
}

pub fn classify(env: &Envelope) -> Option<Noise> {
    match env.source.as_str() {
        "github" => {
            if GITHUB_CI_KINDS
                .iter()
                .any(|k| env.kind == *k || env.kind.starts_with(&format!("{k}.")))
            {
                return Some(Noise::Ci);
            }
            let bot_type = str_at(env, &["sender", "type"]) == Some("Bot");
            let bot_login = str_at(env, &["sender", "login"]).is_some_and(|l| l.ends_with("[bot]"));
            (bot_type || bot_login).then_some(Noise::Bot)
        }
        "slack" => {
            let ty = str_at(env, &["event", "type"]);
            if matches!(ty, Some("reaction_added" | "reaction_removed")) {
                return Some(Noise::Reaction);
            }
            if matches!(ty, Some("user_typing" | "presence_change")) {
                return Some(Noise::Ephemeral);
            }
            let bot = present(env, &["event", "bot_id"])
                || str_at(env, &["event", "subtype"]) == Some("bot_message");
            bot.then_some(Noise::Bot)
        }
        _ => None,
    }
}
