//! What a transcript says of its own agent and of the subagents it started, folded one line at a time: nothing of
//! a line outlives [`Summary::add`] beyond the figures kept here.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use serde_json::{Value, json};

use super::history::text_of;
use super::tree::{NOW_CHARS, RECENT_ROWS, TASK_CHARS, clip, parse_rfc3339_ms, task_results};

/// A gap between two transcript entries longer than this is the agent being parked, not working.
const ACTIVE_GAP_MS: u64 = 5 * 60_000;

/// What a transcript says about its own agent: model, tokens, cost, tool count, the tool
/// it runs now, and how its last turn stopped.
#[derive(Default, Clone)]
pub(super) struct Facts {
    pub(super) model: Option<String>,
    pub(super) tokens: u64,
    pub(super) cost: f64,
    pub(super) tools: u64,
    pub(super) now: Option<String>,
    pub(super) stop: Option<String>,
    /// First user message: the assignment, for agents whose parent does not carry it.
    pub(super) first_user: Option<String>,
    pub(super) agent: Option<String>,
    /// Last `thinking_level_change` (`high`, `off`, …).
    pub(super) thinking: Option<String>,
    /// Assistant messages: one model request each.
    pub(super) requests: u64,
    /// Time spent working: the sum of gaps between consecutive entries, parked gaps cut.
    pub(super) active_ms: u64,
    /// Prompt size of the last request (input + cache read + cache write tokens).
    pub(super) context_tokens: Option<u64>,
    /// The window omp reported for this agent (`contextWindow` of the parent's progress).
    pub(super) context_window: Option<u64>,
    /// Last [`RECENT_ROWS`] tool calls: `{at, tool, intent, status}`.
    pub(super) recent: Vec<Value>,
}

/// When an entry was written, epoch ms: omp's RFC 3339 `timestamp`, else the message's own ms.
fn entry_ms(v: &Value) -> Option<u64> {
    v["timestamp"]
        .as_str()
        .and_then(parse_rfc3339_ms)
        .or_else(|| v["message"]["timestamp"].as_u64())
}

/// A tool call as one line: its intent, else `name: detail`.
fn call_line(b: &Value) -> String {
    let name = b["name"].as_str().unwrap_or("tool");
    let args = if b["arguments"].is_null() {
        &b["input"]
    } else {
        &b["arguments"]
    };
    let intent = b["intent"].as_str().or_else(|| args["i"].as_str());
    let s = match intent {
        Some(i) => i.to_string(),
        None => {
            let detail = [
                "command",
                "path",
                "pattern",
                "query",
                "url",
                "file_path",
                "description",
            ]
            .iter()
            .find_map(|k| args[*k].as_str())
            .unwrap_or_default();
            if detail.is_empty() {
                name.to_string()
            } else {
                format!("{name}: {}", detail.trim())
            }
        }
    };
    clip(s.trim(), NOW_CHARS)
}

/// One tool call of the recent list.
struct Call {
    id: String,
    at: Option<u64>,
    tool: String,
    line: String,
    status: &'static str,
}

/// Calls without a result, and intents without their call, kept at most.
const PENDING: usize = 64;

/// What the parent's `task` tool result says about a subagent it started. Present only for synchronous spawns;
/// async ones are measured from their own transcript instead.
#[derive(Default, Clone)]
pub(super) struct Progress {
    pub(super) context_window: Option<u64>,
    pub(super) context_tokens: Option<u64>,
    pub(super) thinking: Option<String>,
}

/// What a transcript says of its own agent and of the subagents it started: id → verdict, assignment, progress.
#[derive(Default, Clone)]
pub(super) struct Kids {
    /// How each ended, as recorded here: `async-result` messages (`<task-result id=".." status="..">` in the text,
    /// which names the task, and `details.jobs[]`, which names the job).
    pub(super) finished: HashMap<String, (String, Option<String>)>,
    /// `(name, task, agent)` of the `task` tool calls, in the order they were first made.
    pub(super) assigned: Vec<(String, String, Option<String>)>,
    pub(super) progress: HashMap<String, Progress>,
}

/// A transcript folded one line at a time: what the tree and the overview say of its agent.
#[derive(Default)]
pub struct Summary {
    pub(super) facts: Facts,
    /// Calls without a result yet: `(id, one line)`, in call order.
    open: Vec<(String, String)>,
    /// The last [`RECENT_ROWS`] calls.
    calls: VecDeque<Call>,
    /// `tool_execution_start` carries the intent omp left out of the call.
    intents: HashMap<String, String>,
    prev_ms: Option<u64>,
    /// Shared with the walk that reads it: polled often, so never copied.
    pub(super) kids: Arc<Kids>,
    /// The latest todo state, as omp keeps it (`todo-tracker.ts` rehydrates from the branch the same way): the last
    /// `user_todo_edit` entry's `data.phases`, or the last successful non-`view` `todo` tool result's
    /// `details.phases`.
    pub(super) todos: Option<Value>,
    /// The first timestamp of the file.
    pub(super) started: Option<String>,
}

impl Summary {
    pub(crate) fn add(&mut self, v: &Value) {
        if let Some(ms) = entry_ms(v) {
            if let Some(p) = self.prev_ms
                && let Some(gap) = ms.checked_sub(p)
                && gap <= ACTIVE_GAP_MS
            {
                self.facts.active_ms += gap;
            }
            self.prev_ms = Some(ms);
        }
        if self.started.is_none() {
            self.started = v["timestamp"].as_str().map(str::to_string);
        }
        match v["type"].as_str() {
            Some("model_change") => {
                if let Some(m) = v["model"].as_str() {
                    self.facts.model = Some(m.to_string());
                }
            }
            Some("thinking_level_change") => {
                if let Some(t) = v["thinkingLevel"].as_str() {
                    self.facts.thinking = Some(t.to_string());
                }
            }
            Some("session_init") => {
                if let Some(a) = v["agent"].as_str() {
                    self.facts.agent = Some(a.to_string());
                }
            }
            Some("custom") if v["customType"] == "tool_execution_start" => {
                if let (Some(id), Some(i)) = (
                    v["data"]["toolCallId"].as_str(),
                    v["data"]["intent"].as_str(),
                ) {
                    self.intent(id, i);
                }
            }
            Some("custom") if v["customType"] == "user_todo_edit" => {
                self.todo(&v["data"]["phases"]);
            }
            Some("custom_message") if v["customType"] == "async-result" => self.verdicts(v),
            Some("message" | "user" | "assistant") => self.message(v),
            _ => {}
        }
        self.progress(&v["message"]);
    }

    fn intent(&mut self, id: &str, intent: &str) {
        let line = clip(intent.trim(), NOW_CHARS);
        let mut seen = false;
        for c in self.calls.iter_mut().filter(|c| c.id == id) {
            c.line.clone_from(&line);
            seen = true;
        }
        for (_, l) in self.open.iter_mut().filter(|(i, _)| i == id) {
            l.clone_from(&line);
            seen = true;
        }
        if !seen {
            if self.intents.len() >= PENDING {
                self.intents.clear();
            }
            self.intents.insert(id.to_string(), intent.to_string());
        }
    }

    fn done(&mut self, id: &str, error: bool) {
        self.open.retain(|(i, _)| i != id);
        if let Some(c) = self.calls.iter_mut().rev().find(|c| c.id == id) {
            c.status = if error { "error" } else { "ok" };
        }
    }

    fn message(&mut self, v: &Value) {
        let m = &v["message"];
        match m["role"].as_str() {
            Some("assistant") => {
                let f = &mut self.facts;
                f.requests += 1;
                if let Some(model) = m["model"].as_str() {
                    f.model = Some(model.to_string());
                }
                f.tokens += m["usage"]["totalTokens"].as_u64().unwrap_or_else(|| {
                    ["input_tokens", "output_tokens"]
                        .iter()
                        .filter_map(|k| m["usage"][*k].as_u64())
                        .sum()
                });
                // The prompt of this request is what sits in the window now.
                let prompt: u64 = [
                    "input",
                    "cacheRead",
                    "cacheWrite",
                    "input_tokens",
                    "cache_read_input_tokens",
                    "cache_creation_input_tokens",
                ]
                .iter()
                .filter_map(|k| m["usage"][*k].as_u64())
                .sum();
                if prompt > 0 {
                    f.context_tokens = Some(prompt);
                }
                f.cost += m["usage"]["cost"]["total"].as_f64().unwrap_or(0.0);
                f.stop = m["stopReason"].as_str().map(str::to_string);
                for b in m["content"].as_array().into_iter().flatten() {
                    if matches!(b["type"].as_str(), Some("toolCall" | "tool_use")) {
                        self.call(b, entry_ms(v));
                    }
                }
            }
            Some("toolResult") => {
                let id = m["toolCallId"].as_str().unwrap_or_default();
                self.done(id, m["isError"] == true);
                if v["type"] == "message"
                    && m["toolName"] == "todo"
                    && m["isError"] != true
                    && m["details"]["op"] != "view"
                {
                    self.todo(&m["details"]["phases"]);
                }
            }
            Some("user") => {
                for b in m["content"].as_array().into_iter().flatten() {
                    if b["type"] == "tool_result"
                        && let Some(id) = b["tool_use_id"].as_str()
                    {
                        self.done(id, b["is_error"] == true);
                    }
                }
                if self.facts.first_user.is_none() {
                    let t = text_of(&m["content"]);
                    if !t.trim().is_empty() {
                        // One past the longest task a node shows, so it is cut the same way.
                        self.facts.first_user = Some(clip(t.trim(), TASK_CHARS + 1));
                    }
                }
            }
            _ => {}
        }
    }

    /// A `toolCall` block of an assistant message.
    fn call(&mut self, b: &Value, at: Option<u64>) {
        self.facts.tools += 1;
        let id = b["id"].as_str().unwrap_or_default().to_string();
        let tool = b["name"].as_str().unwrap_or("tool").to_string();
        let line = match self.intents.remove(&id) {
            Some(i) => clip(i.trim(), NOW_CHARS),
            None => call_line(b),
        };
        if matches!(tool.as_str(), "task" | "Task") && b["type"] == "toolCall" {
            self.assign(&b["arguments"]);
        }
        if self.open.len() >= PENDING {
            self.open.remove(0);
        }
        self.open.push((id.clone(), line.clone()));
        if self.calls.len() == RECENT_ROWS {
            self.calls.pop_front();
        }
        self.calls.push_back(Call {
            id,
            at,
            tool,
            line,
            status: "running",
        });
    }

    fn assign(&mut self, args: &Value) {
        let single = [args.clone()];
        let tasks = args["tasks"].as_array().map_or(&single[..], Vec::as_slice);
        for t in tasks {
            let Some(name) = t["name"].as_str() else {
                continue;
            };
            let task = clip(
                t["task"].as_str().unwrap_or_default().trim(),
                TASK_CHARS + 1,
            );
            let agent = t["agent"].as_str().map(str::to_string);
            match Arc::make_mut(&mut self.kids)
                .assigned
                .iter_mut()
                .find(|a| a.0 == name)
            {
                Some(a) => (a.1, a.2) = (task, agent),
                None => {
                    Arc::make_mut(&mut self.kids)
                        .assigned
                        .push((name.to_string(), task, agent))
                }
            }
        }
    }

    fn verdicts(&mut self, v: &Value) {
        let content = v["content"].as_str().unwrap_or_default();
        for (id, status, duration) in task_results(content) {
            Arc::make_mut(&mut self.kids)
                .finished
                .insert(id, (status, duration));
        }
        for j in v["details"]["jobs"].as_array().into_iter().flatten() {
            if let (Some(id), Some(status)) = (j["jobId"].as_str(), j["status"].as_str()) {
                Arc::make_mut(&mut self.kids)
                    .finished
                    .entry(id.to_string())
                    .or_insert_with(|| {
                        (
                            status.to_string(),
                            j["durationMs"].as_u64().map(|d| d.to_string()),
                        )
                    });
            }
        }
    }

    fn progress(&mut self, m: &Value) {
        if m["role"] != "toolResult" || !matches!(m["toolName"].as_str(), Some("task" | "Task")) {
            return;
        }
        for key in ["progress", "results"] {
            for p in m["details"][key].as_array().into_iter().flatten() {
                if let Some(id) = p["id"].as_str() {
                    Arc::make_mut(&mut self.kids).progress.insert(
                        id.to_string(),
                        Progress {
                            context_window: p["contextWindow"].as_u64(),
                            context_tokens: p["contextTokens"].as_u64(),
                            thinking: p["resolvedThinkingLevel"].as_str().map(str::to_string),
                        },
                    );
                }
            }
        }
    }

    fn todo(&mut self, phases: &Value) {
        let Some(phases) = phases.as_array() else {
            return;
        };
        let phases: Vec<Value> = phases
            .iter()
            .map(|p| {
                let tasks: Vec<Value> = p["tasks"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|t| {
                        json!({"content": t["content"].as_str().unwrap_or_default(),
                               "status": t["status"].as_str().unwrap_or("pending")})
                    })
                    .collect();
                json!({"name": p["name"].as_str().unwrap_or_default(), "tasks": tasks})
            })
            .collect();
        let all = || {
            phases
                .iter()
                .flat_map(|p| p["tasks"].as_array().into_iter().flatten())
        };
        let total = all().count();
        let done = all().filter(|t| t["status"] == "completed").count();
        self.todos = Some(json!({"phases": phases, "done": done, "total": total}));
    }

    /// The figures of this agent with what it does now and did last.
    pub(super) fn facts(&self) -> Facts {
        let mut f = self.facts.clone();
        f.now = self.open.last().map(|(_, line)| line.clone());
        f.recent = self
            .calls
            .iter()
            .map(|c| json!({"at": c.at, "tool": c.tool, "intent": c.line, "status": c.status}))
            .collect();
        f
    }

    /// The model, cost, tokens, working time and current act: what the overview shows.
    pub(crate) fn headline(&self) -> Headline<'_> {
        Headline {
            model: self.facts.model.as_deref(),
            cost: self.facts.cost,
            tokens: self.facts.tokens,
            active_ms: self.facts.active_ms,
            now: self.open.last().map(|(_, line)| line.as_str()),
        }
    }
}

pub(crate) struct Headline<'a> {
    pub model: Option<&'a str>,
    pub cost: f64,
    pub tokens: u64,
    pub active_ms: u64,
    pub now: Option<&'a str>,
}
