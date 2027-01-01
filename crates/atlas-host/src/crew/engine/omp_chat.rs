//! What a frame of omp's RPC says that only the chat reads (`omp://rpc.md`): thinking, compaction, retries, the fallback
//! model, sub-agents (`set_subagent_subscription`) and how full the context is.

use serde_json::Value;

use super::{ToolEvent, ToolSink, classify_failure, codes};
use crate::engine_events::{ChildKind, ItemState};

/// Asked with the prompt: without it omp forwards nothing of its sub-agents.
pub(super) const SUBSCRIBE: &str =
    r#"{"id":"sub","type":"set_subagent_subscription","level":"progress"}"#;

pub(super) fn frame(val: &Value, sink: &ToolSink<'_>) {
    match val["type"].as_str() {
        Some("message_update") => match val["assistantMessageEvent"]["type"].as_str() {
            Some("thinking_start") => sink(ToolEvent::Reasoning { done: false }),
            Some("thinking_end") => sink(ToolEvent::Reasoning { done: true }),
            _ => {}
        },
        Some("auto_compaction_start") => compaction("start", sink),
        Some("auto_compaction_end") => compaction("end", sink),
        Some("auto_retry_start") => retry(val, sink),
        Some("retry_fallback_applied") => sink(ToolEvent::Notice {
            code: "retry_fallback",
            params: &[
                ("from", val["from"].as_str().unwrap_or_default()),
                ("to", val["to"].as_str().unwrap_or_default()),
            ],
        }),
        Some("subagent_lifecycle") => subagent(&val["payload"], sink),
        // The answer to the `get_state` that ends the turn.
        Some("response") if val["id"] == "g" => {
            let usage = &val["data"]["contextUsage"];
            if let (Some(used), Some(max)) =
                (usage["tokens"].as_u64(), usage["contextWindow"].as_u64())
            {
                sink(ToolEvent::Context { used, max });
            }
        }
        _ => {}
    }
}

fn compaction(state: &str, sink: &ToolSink<'_>) {
    sink(ToolEvent::Notice {
        code: "compaction",
        params: &[("state", state)],
    });
}

/// omp's own retry of a refused model call. Never said as `usage_limit`: that word makes the runner cut the turn to
/// change account, and omp handles its accounts itself.
fn retry(val: &Value, sink: &ToolSink<'_>) {
    let message = val["errorMessage"].as_str().unwrap_or_default();
    let why = match classify_failure(None, message) {
        codes::USAGE_LIMIT => "rate_limit",
        _ if message.contains("429") => "rate_limit",
        _ if message.contains("529") || message.contains("overloaded") => "overloaded",
        _ => "unknown",
    };
    sink(ToolEvent::Retrying {
        why,
        attempt: val["attempt"].as_u64().unwrap_or(0),
        max: val["maxAttempts"].as_u64().unwrap_or(0),
        delay_ms: val["delayMs"].as_u64().unwrap_or(0),
        resets_at: None,
    });
}

/// `subagent_lifecycle`: `{id, agent, description?, status: started | completed | failed | aborted}`.
fn subagent(p: &Value, sink: &ToolSink<'_>) {
    let state = match p["status"].as_str() {
        Some("started") => ItemState::Running,
        Some("completed") => ItemState::Done,
        Some("failed") => ItemState::Failed,
        Some("aborted") => ItemState::Cancelled,
        _ => return,
    };
    let Some(id) = p["id"].as_str() else { return };
    let agent = p["agent"].as_str();
    sink(ToolEvent::Child {
        id,
        parent: None,
        // `detached`: it runs on by itself while the agent goes on.
        kind: if p["detached"] == true {
            ChildKind::Background
        } else {
            ChildKind::Subagent
        },
        name: id,
        title: p["description"].as_str(),
        brief: None,
        agent,
        state,
        result: None,
    });
}
