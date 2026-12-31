//! What a line of claude's stream says that only the chat reads: thinking on and off, sub-agents and the calls they
//! make, compaction, and how full the context is. The shapes are those of the Claude Agent SDK's published message types
//! and of the Messages API's stream events.

use std::collections::BTreeMap;

use serde_json::Value;

use super::{ToolEvent, ToolSink, tool_result_text};
use crate::engine_events::{ChildKind, ItemState, brief};

/// The tools that start a sub-agent.
const AGENT_TOOLS: [&str; 2] = ["Task", "Agent"];

struct Sub {
    parent: Option<String>,
    name: String,
    title: Option<String>,
    brief: Option<String>,
    agent: Option<String>,
    kind: ChildKind,
}

impl Sub {
    fn tell(&self, id: &str, state: ItemState, result: Option<&str>, sink: &ToolSink<'_>) {
        sink(ToolEvent::Child {
            id,
            parent: self.parent.as_deref(),
            kind: self.kind,
            name: &self.name,
            title: self.title.as_deref(),
            brief: self.brief.as_deref(),
            agent: self.agent.as_deref(),
            state,
            result,
        });
    }
}

#[derive(Default)]
pub(super) struct Chat {
    /// The content block of the message being streamed that is a thought.
    thinking: Option<u64>,
    subs: BTreeMap<String, Sub>,
    /// Tokens in the context after the agent's last model call.
    used: u64,
    model: Option<String>,
}

impl Chat {
    /// A `stream_event` line: a thought of the agent itself starting or ending.
    pub(super) fn partial(&mut self, line: &str, sink: &ToolSink<'_>) {
        // Every text delta of the reply passes here: parse only what can open or close a block.
        if !line.contains("content_block_st") {
            return;
        }
        let Ok(ev) = serde_json::from_str::<Value>(line) else {
            return;
        };
        if !ev["parent_tool_use_id"].is_null() {
            return;
        }
        let event = &ev["event"];
        match event["type"].as_str() {
            Some("content_block_start")
                if matches!(
                    event["content_block"]["type"].as_str(),
                    Some("thinking" | "redacted_thinking")
                ) =>
            {
                self.thinking = event["index"].as_u64();
                sink(ToolEvent::Reasoning { done: false });
            }
            Some("content_block_stop")
                if self.thinking.is_some() && self.thinking == event["index"].as_u64() =>
            {
                self.thinking = None;
                sink(ToolEvent::Reasoning { done: true });
            }
            _ => {}
        }
    }

    /// Any other line. Called before the line's tool calls are reported, so a sub-agent's call is known to be one.
    pub(super) fn line(&mut self, line: &str, sink: &ToolSink<'_>) {
        let Ok(ev) = serde_json::from_str::<Value>(line) else {
            return;
        };
        match ev["type"].as_str() {
            Some("assistant") => self.assistant(&ev, sink),
            Some("user") => self.results(&ev, sink),
            Some("system") => match ev["subtype"].as_str() {
                Some("init") => self.model = ev["model"].as_str().map(str::to_string),
                Some("status") if ev["status"] == "compacting" => compaction("start", sink),
                Some("compact_boundary") => compaction("end", sink),
                _ => {}
            },
            Some("result") => self.context(&ev, sink),
            _ => {}
        }
    }

    fn assistant(&mut self, ev: &Value, sink: &ToolSink<'_>) {
        let parent = ev["parent_tool_use_id"].as_str();
        if parent.is_none() {
            let u = &ev["message"]["usage"];
            let used: u64 = [
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "output_tokens",
            ]
            .iter()
            .filter_map(|k| u[*k].as_u64())
            .sum();
            if used > 0 {
                self.used = used;
            }
        }
        let blocks = ev["message"]["content"].as_array().into_iter().flatten();
        for b in blocks.filter(|b| b["type"] == "tool_use") {
            let id = b["id"].as_str().unwrap_or_default();
            if let Some(parent) = parent {
                sink(ToolEvent::CallParent { call: id, parent });
            }
            if !AGENT_TOOLS.contains(&b["name"].as_str().unwrap_or_default()) {
                continue;
            }
            let input = &b["input"];
            let agent = input["subagent_type"].as_str().map(str::to_string);
            let sub = Sub {
                parent: parent.map(str::to_string),
                name: agent.clone().unwrap_or_else(|| "agent".to_string()),
                title: input["description"].as_str().map(str::to_string),
                brief: input["prompt"].as_str().and_then(brief),
                agent,
                kind: if input["run_in_background"] == true {
                    ChildKind::Background
                } else {
                    ChildKind::Subagent
                },
            };
            sub.tell(id, ItemState::Running, None, sink);
            self.subs.insert(id.to_string(), sub);
        }
    }

    fn results(&mut self, ev: &Value, sink: &ToolSink<'_>) {
        let blocks = ev["message"]["content"].as_array().into_iter().flatten();
        for b in blocks.filter(|b| b["type"] == "tool_result") {
            let id = b["tool_use_id"].as_str().unwrap_or_default();
            let Some(sub) = self.subs.remove(id) else {
                continue;
            };
            if b["is_error"] == true {
                sub.tell(
                    id,
                    ItemState::Failed,
                    Some(&tool_result_text(&b["content"])),
                    sink,
                );
            } else if sub.kind == ChildKind::Background {
                // The result only says it was started; the turn's process ends before it does.
                sub.tell(id, ItemState::Unknown, None, sink);
            } else {
                sub.tell(
                    id,
                    ItemState::Done,
                    Some(&tool_result_text(&b["content"])),
                    sink,
                );
            }
        }
    }

    /// The `result` line names each model's window (`modelUsage.<model>.contextWindow`).
    fn context(&self, ev: &Value, sink: &ToolSink<'_>) {
        let Some(models) = ev["modelUsage"].as_object() else {
            return;
        };
        let window = |m: &Value| m["contextWindow"].as_u64();
        let max = self
            .model
            .as_deref()
            .and_then(|m| models.get(m))
            .and_then(window)
            // A sub-agent's smaller model is listed too: the agent's own is the largest.
            .or_else(|| models.values().filter_map(window).max());
        if let Some(max) = max
            && self.used > 0
        {
            sink(ToolEvent::Context {
                used: self.used,
                max,
            });
        }
    }
}

fn compaction(state: &str, sink: &ToolSink<'_>) {
    sink(ToolEvent::Notice {
        code: "compaction",
        params: &[("state", state)],
    });
}
