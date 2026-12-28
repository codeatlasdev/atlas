//! The agent tree of a pane: the root agent and every subagent it started, however deep,
//! each with what it is doing now, for the phone's navigation.
//!
//! omp keeps a subagent's transcript under its parent's session dir (`<s>.jsonl` →
//! `<s>/<A>.jsonl`, and `<s>/<A>/<A>.<B>.jsonl` for a child of `A`), its final report in
//! `<A>.md` and a `.<A>.jsonl.lock.os` file while its writer lives. The parent's transcript
//! says how it ended: a `custom_message` `async-result` carrying
//! `<task-result id=".." status="..">` (and `details.jobs[]`). Claude Code keeps its
//! subagents flat in `<sid>/subagents/agent-<id>.jsonl` with a `.meta.json` beside each.
//! Codex has none.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::State;
use super::history::text_of;
use super::reader::{Budget, Entry, Readers, Stat};

/// A transcript that changed this recently, without a lock file to say otherwise, is alive.
const RUNNING_WINDOW_MS: u64 = 60_000;
const TASK_CHARS: usize = 300;
const NOW_CHARS: usize = 160;
const REPORT_CHARS: usize = 600;
/// Rows of a node's own recent activity.
const RECENT_ROWS: usize = 8;
/// A gap between two transcript entries longer than this is the agent being parked, not working.
const ACTIVE_GAP_MS: u64 = 5 * 60_000;

/// `[A-Za-z0-9_-]`, non-empty: one segment of a dotted subagent id.
fn segment_ok(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// The directory holding a session's subagents: `<s>.jsonl` → `<s>/`.
fn session_dir(session_file: &str) -> &Path {
    Path::new(session_file.strip_suffix(".jsonl").unwrap_or(session_file))
}

/// The transcript of subagent `id` of `session_file`. omp ids are dotted (`A`, `A.B`):
/// every segment is validated, so an id never names a path; `A.B` lives in `<dir>/A/`.
/// Claude's are `agent-<id>` stems under `<dir>/subagents/`.
pub fn subagent_file(session_file: &str, id: &str) -> Result<String, String> {
    let dir = session_dir(session_file);
    let segs: Vec<&str> = id.split('.').collect();
    if !segs.iter().all(|s| segment_ok(s)) {
        return Err("bad subagent name".into());
    }
    let mut holder = dir.to_path_buf();
    for i in 0..segs.len() - 1 {
        holder.push(segs[..=i].join("."));
    }
    let mut candidates = vec![holder.join(format!("{id}.jsonl"))];
    if segs.len() == 1 && id.starts_with("agent-") {
        candidates.push(dir.join("subagents").join(format!("{id}.jsonl")));
    }
    candidates
        .into_iter()
        // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
        .find(|f| f.is_file())
        // Forward slashes on every OS (`atlas_core::paths::normalize`): the path goes to the phone as a stored path.
        .map(|f| {
            atlas_core::paths::normalize(&f)
                .to_string_lossy()
                .into_owned()
        })
        .ok_or_else(|| "no such subagent".into())
}

/// `s` cut to `max` chars, with `…` when cut.
fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn epoch_ms(t: SystemTime) -> Option<u64> {
    Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// `(id, status, duration)` of each `<task-result id=".." … status=".." duration="..">`.
pub fn task_results(content: &str) -> Vec<(String, String, Option<String>)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!("{name}=\"");
        let from = tag.find(&format!(" {key}"))? + 1 + key.len();
        let to = tag[from..].find('"')?;
        Some(tag[from..from + to].to_string())
    };
    content
        .split("<task-result")
        .skip(1)
        .filter_map(|rest| {
            let tag = &rest[..rest.find('>')?];
            Some((
                attr(tag, "id")?,
                attr(tag, "status")?,
                attr(tag, "duration"),
            ))
        })
        .collect()
}

/// What a transcript says about its own agent: model, tokens, cost, tool count, the tool
/// it runs now, and how its last turn stopped.
#[derive(Default, Clone)]
struct Facts {
    model: Option<String>,
    tokens: u64,
    cost: f64,
    tools: u64,
    now: Option<String>,
    stop: Option<String>,
    /// First user message: the assignment, for agents whose parent does not carry it.
    first_user: Option<String>,
    agent: Option<String>,
    /// Last `thinking_level_change` (`high`, `off`, …).
    thinking: Option<String>,
    /// Assistant messages: one model request each.
    requests: u64,
    /// Time spent working: the sum of gaps between consecutive entries, parked gaps cut.
    active_ms: u64,
    /// Prompt size of the last request (input + cache read + cache write tokens).
    context_tokens: Option<u64>,
    /// The window omp reported for this agent (`contextWindow` of the parent's progress).
    context_window: Option<u64>,
    /// Last [`RECENT_ROWS`] tool calls: `{at, tool, intent, status}`.
    recent: Vec<Value>,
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
struct Progress {
    context_window: Option<u64>,
    context_tokens: Option<u64>,
    thinking: Option<String>,
}

/// What a transcript says of its own agent and of the subagents it started: id → verdict, assignment, progress.
#[derive(Default, Clone)]
struct Kids {
    /// How each ended, as recorded here: `async-result` messages (`<task-result id=".." status="..">` in the text,
    /// which names the task, and `details.jobs[]`, which names the job).
    finished: HashMap<String, (String, Option<String>)>,
    /// `(name, task, agent)` of the `task` tool calls, in the order they were first made.
    assigned: Vec<(String, String, Option<String>)>,
    progress: HashMap<String, Progress>,
}

/// A transcript folded one line at a time: what the tree and the overview say of its agent.
#[derive(Default)]
pub struct Summary {
    facts: Facts,
    /// Calls without a result yet: `(id, one line)`, in call order.
    open: Vec<(String, String)>,
    /// The last [`RECENT_ROWS`] calls.
    calls: VecDeque<Call>,
    /// `tool_execution_start` carries the intent omp left out of the call.
    intents: HashMap<String, String>,
    prev_ms: Option<u64>,
    /// Shared with the walk that reads it: polled often, so never copied.
    kids: Arc<Kids>,
    /// The latest todo state, as omp keeps it (`todo-tracker.ts` rehydrates from the branch the same way): the last
    /// `user_todo_edit` entry's `data.phases`, or the last successful non-`view` `todo` tool result's
    /// `details.phases`.
    todos: Option<Value>,
    /// The first timestamp of the file.
    started: Option<String>,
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
    fn facts(&self) -> Facts {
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

/// A subagent's status from the files, before its parent's verdict: completed once its
/// report exists (omp writes it last; the `.lock.os` file lingers after the writer ends,
/// seen on disk 2026-10-25, so it never overrides a report); running while the lock is
/// there or it wrote in the last minute; else how its last turn stopped.
fn status_from_files(
    modified: Option<SystemTime>,
    reported: bool,
    locked: bool,
    is_claude: bool,
    stop: Option<&str>,
) -> &'static str {
    if !is_claude && reported {
        return "completed";
    }
    let fresh = modified.is_some_and(|t| {
        SystemTime::now()
            .duration_since(t)
            .is_ok_and(|d| (d.as_millis() as u64) < RUNNING_WINDOW_MS)
    });
    if fresh || locked {
        return "running";
    }
    match stop {
        Some("error") => "failed",
        Some("aborted") => "aborted",
        // A Claude subagent has no report file; its last turn ending is its end.
        Some("end_turn" | "stop") if is_claude => "completed",
        _ => "pending",
    }
}

fn norm_status(s: &str) -> &'static str {
    match s {
        "completed" | "done" | "success" => "completed",
        "failed" | "error" => "failed",
        "aborted" | "cancelled" | "canceled" => "aborted",
        _ => "running",
    }
}

fn duration_ms(s: &str) -> Option<u64> {
    if let Ok(ms) = s.parse::<u64>() {
        return Some(ms);
    }
    // omp renders `27m20s`, `1h2m`, `45s`.
    let mut total = 0f64;
    let mut num = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
            continue;
        }
        let n: f64 = num.parse().ok()?;
        num.clear();
        total += match c {
            'h' => n * 3_600_000.0,
            'm' => n * 60_000.0,
            's' => n * 1000.0,
            _ => return None,
        };
    }
    num.is_empty().then_some(total as u64)
}

/// A node as the phone reads it.
#[allow(clippy::too_many_arguments)]
fn node(
    id: &str,
    parent: Option<&str>,
    name: Option<String>,
    agent: Option<String>,
    status: &str,
    task: Option<String>,
    f: &Facts,
    duration: Option<u64>,
    report: Option<String>,
    updated_at: Option<u64>,
) -> Value {
    json!({
        "id": id, "parent": parent, "name": name, "agent": agent, "model": f.model,
        "status": status, "task": task.map(|t| clip(&t, TASK_CHARS)),
        "duration_ms": duration, "tokens": f.tokens, "cost": f.cost,
        "tool_count": f.tools, "now": f.now, "report": report, "updated_at": updated_at,
        "agent_type": if parent.is_some() { agent.clone() } else { None }, "thinking": f.thinking,
        "requests": f.requests, "active_ms": f.active_ms,
        "context_tokens": f.context_tokens, "context_window": f.context_window,
        "recent": f.recent,
    })
}

/// Root status from the pane's state: the agent works, or it does not.
fn root_status(state: State) -> &'static str {
    match state {
        State::Working | State::Blocked | State::Waiting => "running",
        State::Done => "completed",
        State::Idle => "idle",
    }
}

/// `{nodes: [Node]}` for the pane: the root (`id: ""`) first, then its subagents depth
/// first. `title` is the session title, `agent` the registry id (`omp`, `claude`, `codex`).
/// The root's direct subagents as `agent_history.subagents` (`{name, state: running|done,
/// updated_at, report}`): the same verdict as [`build`], never a second guess.
pub fn direct_children(tree: &Value) -> Vec<Value> {
    tree["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["parent"] == "")
        .map(|n| {
            let state = match n["status"].as_str() {
                Some("running" | "pending") => "running",
                _ => "done",
            };
            json!({"name": n["id"], "state": state, "updated_at": n["updated_at"], "report": n["report"]})
        })
        .collect()
}

pub fn build(session_file: &str, agent: &str, state: State, title: Option<String>) -> Value {
    let readers = Readers::default();
    let mut walk = Walk::new(&readers, Budget::all(), Depth::All);
    walk.session(Path::new(session_file), agent, state, title)
        .render()
}

/// How far down a walk reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Depth {
    /// The root's direct subagents.
    Direct,
    All,
    /// Every subagent, from its files and whatever was already read of it: nothing of a subagent is read.
    Listed,
}

/// One pass over the files of a session.
pub(crate) struct Walk<'a> {
    readers: &'a Readers,
    budget: Budget,
    depth: Depth,
    /// Some transcript is still being read: figures and verdicts are incomplete.
    reading: bool,
}

/// One node before it is drawn.
struct Plan {
    id: String,
    parent: String,
    /// Claude's `.meta.json`.
    meta: Option<PathBuf>,
    report: Option<PathBuf>,
    name: String,
    agent: Option<String>,
    task: Option<String>,
    status: &'static str,
    duration: Option<u64>,
    updated: Option<u64>,
    entry: Option<Arc<Mutex<Entry>>>,
    progress: Progress,
}

/// A session's tree, gathered but not yet drawn, with the stamp that says whether drawing it again would give the
/// same thing.
pub(crate) struct Tree {
    agent: String,
    pub(crate) title: Option<String>,
    root_status: &'static str,
    root_updated: Option<u64>,
    root: Option<Arc<Mutex<Entry>>>,
    subs: Vec<Plan>,
    pub reading: bool,
}

impl<'a> Walk<'a> {
    pub(crate) fn new(readers: &'a Readers, budget: Budget, depth: Depth) -> Self {
        Self {
            readers,
            budget,
            depth,
            reading: false,
        }
    }

    fn read(&mut self, file: &Path, stat: Stat, timeline: bool) -> Option<Arc<Mutex<Entry>>> {
        let (entry, reading) = self
            .readers
            .refresh(file, stat, timeline, &mut self.budget)
            .ok()?;
        self.reading |= reading;
        Some(entry)
    }

    /// The root transcript and every subagent under it.
    pub(crate) fn session(
        &mut self,
        file: &Path,
        agent: &str,
        state: State,
        title: Option<String>,
    ) -> Tree {
        // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
        let stat = std::fs::metadata(file).ok().map(|m| Stat::of(&m));
        let root = stat.and_then(|s| self.read(file, s, true));
        let kids = root
            .as_ref()
            .map(|e| e.lock().sum.kids.clone())
            .unwrap_or_default();
        let dir = session_dir(file.to_str().unwrap_or_default()).to_path_buf();
        let mut subs = Vec::new();
        match agent {
            "omp" => self.omp_children(&dir, "", &kids, &mut subs),
            "claude" => self.claude_children(&dir, &mut subs),
            _ => {}
        }
        Tree {
            agent: agent.to_string(),
            title,
            root_status: root_status(state),
            root_updated: stat.and_then(|s| s.modified).and_then(epoch_ms),
            root,
            subs,
            reading: self.reading,
        }
    }

    /// The entry of a subagent's transcript: read, or in a listing only what is already known.
    fn child(&mut self, file: &Path, stat: Stat) -> Option<Arc<Mutex<Entry>>> {
        if self.depth == Depth::Listed {
            return self.readers.peek(file);
        }
        self.read(file, stat, false)
    }

    /// The children of `parent_id` (`""` = root), whose transcripts sit in `holder`; recurses
    /// into each child's own directory.
    fn omp_children(&mut self, holder: &Path, parent_id: &str, parent: &Kids, out: &mut Vec<Plan>) {
        let listing = Listing::of(holder, |stem| {
            // A child of `A` is `A.B`, one segment more than its parent.
            let want = if parent_id.is_empty() {
                stem.split('.').count() == 1
            } else {
                stem.strip_prefix(parent_id)
                    .and_then(|r| r.strip_prefix('.'))
                    .is_some_and(|r| !r.contains('.'))
            };
            want && !stem.starts_with('_') && stem.split('.').all(segment_ok)
        });
        let mut ids: Vec<(Option<Stat>, String)> = listing
            .transcripts
            .into_iter()
            .map(|(stem, stat)| (Some(stat), stem))
            .collect();
        // Spawn order is unknown on disk; newest transcript first reads best on a phone.
        ids.sort_by(|a, b| {
            let at = |s: &Option<Stat>| s.and_then(|s| s.modified).and_then(epoch_ms);
            at(&b.0).cmp(&at(&a.0)).then_with(|| a.1.cmp(&b.1))
        });
        // Subagents announced by a `task` call whose transcript is not on disk yet.
        for (name, _, _) in &parent.assigned {
            let full = if parent_id.is_empty() {
                name.clone()
            } else {
                format!("{parent_id}.{name}")
            };
            if !ids.iter().any(|(_, s)| *s == full) && segment_ok(name) {
                ids.push((None, full));
            }
        }
        let tasks: HashMap<&str, (&str, Option<&str>)> = parent
            .assigned
            .iter()
            .map(|(n, t, a)| (n.as_str(), (t.as_str(), a.as_deref())))
            .collect();
        for (stat, id) in ids {
            let short = id.rsplit('.').next().unwrap_or(&id).to_string();
            let file = holder.join(format!("{id}.jsonl"));
            let entry = stat.and_then(|s| self.child(&file, s));
            let (stop, first_user, own_agent, started, kids) =
                entry.as_ref().map_or_else(Default::default, |e| {
                    let e = e.lock();
                    let s = &e.sum;
                    (
                        s.facts.stop.clone(),
                        s.facts.first_user.clone(),
                        s.facts.agent.clone(),
                        s.started.clone(),
                        s.kids.clone(),
                    )
                });
            let (task, agent) = tasks.get(short.as_str()).copied().unzip();
            let task = task
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .or(first_user);
            let reported = listing.reports.contains(&id);
            let verdict = parent
                .finished
                .get(&short)
                .or_else(|| parent.finished.get(&id));
            let (status, mut duration) = match verdict {
                Some((s, d)) => (norm_status(s), d.as_deref().and_then(duration_ms)),
                None => match stat {
                    None => ("pending", None),
                    Some(s) => (
                        status_from_files(
                            s.modified,
                            reported,
                            listing.locks.contains(&id),
                            false,
                            stop.as_deref(),
                        ),
                        None,
                    ),
                },
            };
            let updated = stat.and_then(|s| s.modified).and_then(epoch_ms);
            // Without the parent's figure, how long the transcript has been written to.
            if duration.is_none() {
                duration = started.and_then(|start: String| elapsed_ms(&start, updated));
            }
            out.push(Plan {
                id: id.clone(),
                parent: parent_id.to_string(),
                meta: None,
                report: reported.then(|| holder.join(format!("{id}.md"))),
                progress: parent.progress.get(&short).cloned().unwrap_or_default(),
                name: short,
                agent: agent.flatten().map(str::to_string).or(own_agent),
                task,
                status,
                duration,
                updated,
                entry,
            });
            // Its own children, in `<holder>/<id>/`.
            if self.depth != Depth::Direct
                && (listing.dirs.contains(&id) || !kids.assigned.is_empty())
            {
                self.omp_children(&holder.join(&id), &id, &kids, out);
            }
        }
    }

    /// Claude Code's subagents: flat, `agent-<id>.jsonl` with a `.meta.json` (`description`).
    fn claude_children(&mut self, dir: &Path, out: &mut Vec<Plan>) {
        let holder = dir.join("subagents");
        let listing = Listing::of(&holder, |stem| {
            stem.starts_with("agent-") && segment_ok(stem)
        });
        let mut found = listing.transcripts;
        found.sort_by(|a, b| {
            let at = |s: &Stat| s.modified.and_then(epoch_ms);
            at(&b.1).cmp(&at(&a.1)).then_with(|| a.0.cmp(&b.0))
        });
        for (id, stat) in found {
            let entry = self.child(&holder.join(format!("{id}.jsonl")), stat);
            let (stop, first_user) = entry.as_ref().map_or_else(Default::default, |e| {
                let e = e.lock();
                (e.sum.facts.stop.clone(), e.sum.facts.first_user.clone())
            });
            out.push(Plan {
                meta: Some(holder.join(format!("{id}.meta.json"))),
                report: None,
                parent: String::new(),
                name: String::new(),
                agent: None,
                task: first_user,
                status: status_from_files(
                    stat.modified,
                    false,
                    listing.locks.contains(&id),
                    true,
                    stop.as_deref(),
                ),
                duration: None,
                updated: stat.modified.and_then(epoch_ms),
                entry,
                progress: Progress::default(),
                id,
            });
        }
    }
}

/// What one directory of a session holds, from a single listing.
#[derive(Default)]
struct Listing {
    transcripts: Vec<(String, Stat)>,
    /// Ids with a final report (`<id>.md`), with a writer's lock, and with children of their own.
    reports: HashSet<String>,
    locks: HashSet<String>,
    dirs: HashSet<String>,
}

impl Listing {
    fn of(dir: &Path, wanted: impl Fn(&str) -> bool) -> Self {
        let mut l = Self::default();
        // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(file) = e.file_name().into_string() else {
                continue;
            };
            if let Some(stem) = file.strip_suffix(".jsonl") {
                if !stem.starts_with('.')
                    && wanted(stem)
                    && let Ok(m) = e.metadata()
                {
                    l.transcripts.push((stem.to_string(), Stat::of(&m)));
                }
            } else if let Some(stem) = file.strip_suffix(".md") {
                l.reports.insert(stem.to_string());
            } else if let Some(id) = file
                .strip_prefix('.')
                .and_then(|f| f.strip_suffix(".jsonl.lock.os"))
            {
                l.locks.insert(id.to_string());
            } else if e.file_type().is_ok_and(|t| t.is_dir()) {
                l.dirs.insert(file);
            }
        }
        l
    }
}

/// The first `max` bytes of a small file beside a transcript.
fn head_of(path: &Path, max: u64) -> Option<String> {
    let mut buf = Vec::new();
    // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
    std::fs::File::open(path)
        .ok()?
        .take(max)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

impl Tree {
    /// Changes whenever [`render`](Self::render) would give something else.
    pub(crate) fn stamp(&self) -> u64 {
        let mut h = DefaultHasher::new();
        let read = |e: &Option<Arc<Mutex<Entry>>>| e.as_ref().map(|e| e.lock().stamp());
        (
            self.root_status,
            &self.title,
            self.root_updated,
            read(&self.root),
            self.reading,
        )
            .hash(&mut h);
        for p in &self.subs {
            (
                &p.id,
                &p.parent,
                p.status,
                p.updated,
                p.duration,
                p.report.is_some(),
                read(&p.entry),
            )
                .hash(&mut h);
        }
        h.finish()
    }

    /// What of the subagents a history shows: who, how each is, and since when.
    pub(crate) fn stamp_of_children(&self) -> u64 {
        let mut h = DefaultHasher::new();
        for p in &self.subs {
            (&p.id, p.status, p.updated, p.report.is_some()).hash(&mut h);
        }
        h.finish()
    }

    /// `[running, waiting, done, failed]` among the subagents.
    pub(crate) fn counts(&self) -> [usize; 4] {
        let mut n = [0; 4];
        for p in &self.subs {
            n[match p.status {
                "running" => 0,
                "completed" => 2,
                "failed" | "aborted" => 3,
                _ => 1,
            }] += 1;
        }
        n
    }

    /// `{nodes: [...]}`, root first.
    pub(crate) fn render(&self) -> Value {
        let root_facts = self.root.as_ref().map(|e| e.lock().sum.facts());
        let mut rf = root_facts.unwrap_or_default();
        if self.root_status != "running" {
            rf.now = None;
        }
        let mut root = node(
            "",
            None,
            self.title.clone(),
            Some(self.agent.clone()),
            self.root_status,
            None,
            &rf,
            None,
            None,
            self.root_updated,
        );
        root["todos"] = self
            .root
            .as_ref()
            .filter(|_| self.agent == "omp")
            .and_then(|e| e.lock().sum.todos.clone())
            .unwrap_or(Value::Null);
        let mut nodes = vec![root];
        nodes.extend(self.subs.iter().map(Plan::render));
        json!({"nodes": nodes})
    }
}

impl Plan {
    fn render(&self) -> Value {
        let mut f = self
            .entry
            .as_ref()
            .map(|e| e.lock().sum.facts())
            .unwrap_or_default();
        // Omp's own figures, when the parent kept them, beat what the transcript implies.
        f.context_window = self.progress.context_window.or(f.context_window);
        f.context_tokens = self.progress.context_tokens.or(f.context_tokens);
        if f.thinking.is_none() {
            f.thinking.clone_from(&self.progress.thinking);
        }
        let report = self
            .report
            .as_ref()
            .and_then(|p| head_of(p, 4 * REPORT_CHARS as u64 + 256))
            .map(|r| clip(r.trim(), REPORT_CHARS));
        let meta: Value = self
            .meta
            .as_ref()
            .and_then(|p| head_of(p, 64 << 10))
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let claude = self.meta.is_some();
        let (name, agent) = if claude {
            (
                meta["description"].as_str().map(str::to_string),
                meta["agentType"].as_str().map(str::to_string),
            )
        } else {
            (Some(self.name.clone()), self.agent.clone())
        };
        let task = meta["description"]
            .as_str()
            .map(str::to_string)
            .or_else(|| self.task.clone());
        let mut n = node(
            &self.id,
            Some(&self.parent),
            name,
            agent,
            self.status,
            task,
            &f,
            self.duration,
            report,
            self.updated,
        );
        if self.status != "running" {
            n["now"] = Value::Null;
        }
        n
    }
}

/// Milliseconds from an RFC 3339 `start` to `end_ms` (epoch ms).
fn elapsed_ms(start: &str, end_ms: Option<u64>) -> Option<u64> {
    let start = parse_rfc3339_ms(start)?;
    end_ms?.checked_sub(start)
}

/// `2026-10-25T19:27:48.388Z` → epoch ms (UTC only: omp writes nothing else).
fn parse_rfc3339_ms(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, sec) = (t.next()??, t.next()??, t.next()??);
    let ms: i64 = format!("{frac:0<3}")[..3].parse().ok()?;
    // Days since 1970-01-01 (Howard Hinnant's civil-from-days, inverted).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, lines: &[Value]) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(
            p,
            lines
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
    }

    fn assistant(content: Value, usage: Value, stop: &str) -> Value {
        json!({"type": "message", "message": {"role": "assistant", "content": content,
               "model": "cc/claude-sonnet-5-5", "usage": usage, "stopReason": stop}})
    }

    fn usage(total: u64, cost: f64) -> Value {
        json!({"input": total / 2, "output": total / 2, "totalTokens": total,
               "cost": {"total": cost}})
    }

    fn task_call(names: &[(&str, &str)]) -> Value {
        let tasks: Vec<Value> = names
            .iter()
            .map(|(n, t)| json!({"name": n, "agent": "scout", "task": t}))
            .collect();
        assistant(
            json!([{"type": "toolCall", "id": "t1", "name": "task",
                    "arguments": {"context": "# Goal", "tasks": tasks}}]),
            usage(10, 0.01),
            "toolUse",
        )
    }

    fn async_result(id: &str, status: &str) -> Value {
        json!({"type": "custom_message", "customType": "async-result", "display": true,
               "content": format!("<system-notice>\nBackground job {id} has completed.\n<task-result id=\"{id}\" agent=\"scout\" status=\"{status}\" duration=\"1m5s\">\n\n<output>x</output>\n</task-result>")})
    }

    /// A parent with two subagents, one of which spawned a child of its own.
    fn omp_session() -> (tempfile::TempDir, String) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("2026_abc.jsonl");
        write(
            &root,
            &[
                json!({"type": "session", "id": "abc"}),
                task_call(&[("Scout", "map hostd"), ("Fixer", "edit it")]),
            ],
        );
        let dir = tmp.path().join("2026_abc");
        write(
            &dir.join("Scout.jsonl"),
            &[
                json!({"type": "model_change", "model": "codeatlas/cc/claude-haiku-5-5",
                       "role": "subagent:Scout"}),
                task_call(&[("Deep", "go deeper")]),
            ],
        );
        write(
            &dir.join("Scout").join("Scout.Deep.jsonl"),
            &[assistant(
                json!([{"type": "text", "text": "ok"}]),
                usage(100, 0.5),
                "stop",
            )],
        );
        write(&dir.join("Fixer.jsonl"), &[]);
        (tmp, root.to_string_lossy().into_owned())
    }

    fn by_id<'a>(v: &'a Value, id: &str) -> &'a Value {
        v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap_or_else(|| panic!("no node {id}: {v}"))
    }

    #[test]
    fn nested_subagents_get_dotted_ids_and_parent_links() {
        let (_t, f) = omp_session();
        let v = build(&f, "omp", State::Working, Some("Title".into()));
        let ids: Vec<&str> = v["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids[0], "");
        let mut rest = ids[1..].to_vec();
        rest.sort();
        assert_eq!(rest, ["Fixer", "Scout", "Scout.Deep"]);
        let root = by_id(&v, "");
        assert_eq!(
            (
                root["parent"].is_null(),
                root["name"].as_str(),
                root["status"].as_str()
            ),
            (true, Some("Title"), Some("running"))
        );
        assert_eq!(by_id(&v, "Scout")["parent"], "");
        assert_eq!(by_id(&v, "Fixer")["parent"], "");
        assert_eq!(by_id(&v, "Scout.Deep")["parent"], "Scout");
        assert_eq!(by_id(&v, "Scout.Deep")["name"], "Deep");
        // The assignment comes from the spawning `task` call.
        assert_eq!(by_id(&v, "Scout")["task"], "map hostd");
        assert_eq!(by_id(&v, "Scout.Deep")["task"], "go deeper");
        assert_eq!(by_id(&v, "Scout")["agent"], "scout");
        // The last assistant message's model wins over the `model_change` before it.
        assert_eq!(by_id(&v, "Scout")["model"], "cc/claude-sonnet-5-5");
        assert_eq!(by_id(&v, "Fixer")["model"], Value::Null);
    }

    #[test]
    fn root_status_maps_the_pane_state() {
        let (_t, f) = omp_session();
        for (st, want) in [
            (State::Working, "running"),
            (State::Blocked, "running"),
            (State::Waiting, "running"),
            (State::Done, "completed"),
            (State::Idle, "idle"),
        ] {
            assert_eq!(by_id(&build(&f, "omp", st, None), "")["status"], want);
        }
        assert!(by_id(&build(&f, "omp", State::Idle, None), "")["name"].is_null());
    }

    /// The parent's `async-result` is the verdict, whatever the files and lock say.
    #[test]
    fn an_async_result_overrides_the_lock_and_names_failures() {
        let (_t, f) = omp_session();
        let dir = Path::new(&f).with_extension("");
        std::fs::write(dir.join(".Scout.jsonl.lock.os"), "").unwrap();
        let v = build(&f, "omp", State::Working, None);
        assert_eq!(by_id(&v, "Scout")["status"], "running");
        // Append the verdicts to the parent.
        let mut text = std::fs::read_to_string(&f).unwrap();
        for e in [
            async_result("Scout", "failed"),
            async_result("Fixer", "aborted"),
        ] {
            text.push('\n');
            text.push_str(&e.to_string());
        }
        std::fs::write(&f, text).unwrap();
        let v = build(&f, "omp", State::Working, None);
        assert_eq!(by_id(&v, "Scout")["status"], "failed");
        assert_eq!(by_id(&v, "Scout")["duration_ms"], 65_000);
        assert_eq!(by_id(&v, "Fixer")["status"], "aborted");
        assert!(by_id(&v, "Scout")["now"].is_null());
    }

    #[test]
    fn a_job_entry_decides_when_the_text_has_no_task_result() {
        let (_t, f) = omp_session();
        let mut text = std::fs::read_to_string(&f).unwrap();
        text.push('\n');
        text.push_str(
            &json!({"type": "custom_message", "customType": "async-result", "content": "done",
                    "details": {"jobs": [{"jobId": "Fixer", "type": "task", "status": "completed",
                                          "durationMs": 4200}]}})
            .to_string(),
        );
        std::fs::write(&f, text).unwrap();
        let n = build(&f, "omp", State::Idle, None);
        assert_eq!(by_id(&n, "Fixer")["status"], "completed");
        assert_eq!(by_id(&n, "Fixer")["duration_ms"], 4200);
    }

    #[test]
    fn running_by_lock_completed_by_report_pending_without_a_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(
            &root,
            &[task_call(&[
                ("Locked", "a"),
                ("Reported", "b"),
                ("Failing", "c"),
                ("Queued", "d"),
            ])],
        );
        let dir = tmp.path().join("s");
        for n in ["Locked", "Reported", "Failing"] {
            write(&dir.join(format!("{n}.jsonl")), &[]);
        }
        std::fs::write(dir.join(".Locked.jsonl.lock.os"), "").unwrap();
        std::fs::write(dir.join("Reported.md"), "all good").unwrap();
        write(
            &dir.join("Failing.jsonl"),
            &[assistant(json!([]), usage(2, 0.0), "error")],
        );
        // Old enough that mtime alone no longer says "running".
        let old = SystemTime::now() - std::time::Duration::from_secs(3600);
        for n in ["Reported", "Failing"] {
            std::fs::File::options()
                .write(true)
                .open(dir.join(format!("{n}.jsonl")))
                .unwrap()
                .set_modified(old)
                .unwrap();
        }
        let v = build(&root.to_string_lossy(), "omp", State::Working, None);
        assert_eq!(by_id(&v, "Locked")["status"], "running");
        assert_eq!(by_id(&v, "Reported")["status"], "completed");
        assert_eq!(by_id(&v, "Reported")["report"], "all good");
        assert_eq!(by_id(&v, "Failing")["status"], "failed");
        assert_eq!(by_id(&v, "Queued")["status"], "pending");
    }

    /// Regression (2026-10-25, on disk): omp leaves `.<Name>.jsonl.lock.os` behind after a
    /// subagent ends, so five finished subagents of one session would read as running
    /// forever. A report is terminal, whatever the lock and a fresh mtime say.
    #[test]
    fn a_report_wins_over_a_lingering_lock_and_a_fresh_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(&root, &[task_call(&[("Done", "a")])]);
        let dir = tmp.path().join("s");
        write(&dir.join("Done.jsonl"), &[]);
        std::fs::write(dir.join(".Done.jsonl.lock.os"), "").unwrap();
        std::fs::write(dir.join("Done.md"), "ok").unwrap();
        let v = build(&root.to_string_lossy(), "omp", State::Working, None);
        assert_eq!(by_id(&v, "Done")["status"], "completed");
    }

    #[test]
    fn a_stale_transcript_without_report_or_lock_uses_its_stop_reason() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(&root, &[]);
        let dir = tmp.path().join("s");
        write(
            &dir.join("Cut.jsonl"),
            &[assistant(json!([]), usage(2, 0.0), "aborted")],
        );
        std::fs::File::options()
            .write(true)
            .open(dir.join("Cut.jsonl"))
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(3600))
            .unwrap();
        let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
        assert_eq!(by_id(&v, "Cut")["status"], "aborted");
    }

    #[test]
    fn tokens_cost_and_tools_are_summed_from_the_nodes_own_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(&root, &[assistant(json!([]), usage(1000, 1.0), "stop")]);
        write(
            &tmp.path().join("s").join("A.jsonl"),
            &[
                assistant(
                    json!([{"type": "toolCall", "id": "1", "name": "read", "arguments": {"path": "a"}}]),
                    usage(100, 0.25),
                    "toolUse",
                ),
                json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "1"}}),
                assistant(
                    json!([{"type": "toolCall", "id": "2", "name": "bash", "arguments": {"command": "ls"}}]),
                    usage(50, 0.5),
                    "toolUse",
                ),
                json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "2"}}),
            ],
        );
        let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
        let a = by_id(&v, "A");
        assert_eq!(
            (a["tokens"].as_u64(), a["tool_count"].as_u64()),
            (Some(150), Some(2))
        );
        assert!((a["cost"].as_f64().unwrap() - 0.75).abs() < 1e-9);
        // The root's own figures do not include its children's.
        assert_eq!(by_id(&v, "")["tokens"], 1000);
    }

    /// `now` is the intent of the call that has no result yet; none once it has one.
    #[test]
    fn now_is_the_open_tool_call() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(&root, &[task_call(&[("A", "x")])]);
        let a = tmp.path().join("s").join("A.jsonl");
        std::fs::create_dir_all(a.parent().unwrap()).unwrap();
        std::fs::write(tmp.path().join("s").join(".A.jsonl.lock.os"), "").unwrap();
        let open = assistant(
            json!([
                {"type": "toolCall", "id": "1", "name": "read", "arguments": {"path": "a.rs"}},
                {"type": "toolCall", "id": "2", "name": "bash", "arguments": {"command": "cargo test"}},
            ]),
            usage(2, 0.0),
            "toolUse",
        );
        let res1 = json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "1"}});
        write(&a, &[open.clone(), res1.clone()]);
        let v = build(&root.to_string_lossy(), "omp", State::Working, None);
        assert_eq!(by_id(&v, "A")["now"], "bash: cargo test");
        // omp's `tool_execution_start` supplies the intent the call lacks.
        let start = json!({"type": "custom", "customType": "tool_execution_start",
                           "data": {"toolCallId": "2", "toolName": "bash", "intent": "Running the host tests"}});
        write(&a, &[open.clone(), res1.clone(), start]);
        let v = build(&root.to_string_lossy(), "omp", State::Working, None);
        assert_eq!(by_id(&v, "A")["now"], "Running the host tests");
        let res2 = json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "2"}});
        write(&a, &[open, res1, res2]);
        let v = build(&root.to_string_lossy(), "omp", State::Working, None);
        assert!(by_id(&v, "A")["now"].is_null());
    }

    #[test]
    fn the_task_is_clipped() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(&root, &[task_call(&[("A", &"x".repeat(1000))])]);
        let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
        assert_eq!(
            by_id(&v, "A")["task"].as_str().unwrap().chars().count(),
            TASK_CHARS + 1
        );
    }

    #[test]
    fn omps_side_files_are_not_nodes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(&root, &[]);
        write(&tmp.path().join("s").join("__advisor.jsonl"), &[]);
        let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
        assert_eq!(v["nodes"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn claude_subagents_are_listed_flat_under_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("sid.jsonl");
        write(&root, &[]);
        let subs = tmp.path().join("sid").join("subagents");
        write(
            &subs.join("agent-ab12.jsonl"),
            &[
                json!({"type": "fork-context-ref", "agentId": "ab12"}),
                json!({"type": "assistant", "message": {"role": "assistant", "model": "claude-sonnet-4.6",
                       "content": [{"type": "tool_use", "id": "u1", "name": "Grep", "input": {"pattern": "fn main"}}],
                       "usage": {"input_tokens": 10, "output_tokens": 5}}}),
            ],
        );
        std::fs::write(
            subs.join("agent-ab12.meta.json"),
            json!({"agentType": "fork", "description": "Refatorar renderers"}).to_string(),
        )
        .unwrap();
        let v = build(&root.to_string_lossy(), "claude", State::Working, None);
        let n = by_id(&v, "agent-ab12");
        assert_eq!(n["parent"], "");
        assert_eq!(n["name"], "Refatorar renderers");
        assert_eq!(n["agent"], "fork");
        assert_eq!(n["model"], "claude-sonnet-4.6");
        assert_eq!(n["tokens"], 15);
        assert_eq!(n["status"], "running");
        assert_eq!(n["now"], "Grep: fn main");
        // Codex has no subagents: the root alone.
        assert_eq!(
            build(&root.to_string_lossy(), "codex", State::Idle, None)["nodes"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn subagent_paths_resolve_for_nested_ids_and_refuse_escapes() {
        let (_t, f) = omp_session();
        assert!(
            subagent_file(&f, "Scout")
                .unwrap()
                .ends_with("2026_abc/Scout.jsonl")
        );
        assert!(
            subagent_file(&f, "Scout.Deep")
                .unwrap()
                .ends_with("2026_abc/Scout/Scout.Deep.jsonl")
        );
        for bad in [
            "..",
            "../2026_abc",
            "Scout/../Scout",
            "a/b",
            "",
            ".",
            "Scout.",
            ".Scout",
            "Scout..Deep",
            "Scout.Deep.",
            "x\\y",
            "Missing",
            "Scout.Missing",
            "Scout.Deep.Deeper",
            "Fixer.Deep",
        ] {
            assert!(subagent_file(&f, bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn claude_subagent_paths_resolve_by_stem_only() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("sid.jsonl");
        write(&root, &[]);
        write(
            &tmp.path()
                .join("sid")
                .join("subagents")
                .join("agent-ab12.jsonl"),
            &[],
        );
        let f = root.to_string_lossy();
        assert!(
            subagent_file(&f, "agent-ab12")
                .unwrap()
                .ends_with("subagents/agent-ab12.jsonl")
        );
        for bad in [
            "agent-zz",
            "subagents",
            "agent-ab12/../x",
            "agent-ab12.jsonl",
        ] {
            assert!(subagent_file(&f, bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn durations_and_timestamps_parse() {
        assert_eq!(duration_ms("27m20s"), Some(1_640_000));
        assert_eq!(duration_ms("1h2m"), Some(3_720_000));
        assert_eq!(duration_ms("45s"), Some(45_000));
        assert_eq!(duration_ms("4200"), Some(4200));
        assert_eq!(duration_ms("soon"), None);
        assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:01.500Z"), Some(1500));
        assert_eq!(
            parse_rfc3339_ms("2026-10-25T19:27:48.388Z"),
            Some(1_792_956_468_388)
        );
        assert_eq!(parse_rfc3339_ms("not a date"), None);
    }

    /// What the hub shows per agent, read from its own transcript: model requests, time spent
    /// working (parked gaps cut), the last request's prompt as context, thinking level, and the
    /// last tool calls with their outcome.
    #[test]
    fn hub_figures_come_from_the_nodes_own_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(
            &root,
            &[
                json!({"type": "session", "id": "a"}),
                task_call(&[("Scout", "map")]),
            ],
        );
        let ts = |sec: u64| format!("2026-10-25T10:{:02}:{:02}.000Z", sec / 60, sec % 60);
        let at = |v: Value, t: &str| {
            let mut v = v;
            v["timestamp"] = json!(t);
            v
        };
        let calls: Vec<Value> = (0..10)
            .map(|i| json!({"type": "toolCall", "id": format!("c{i}"), "name": "read",
                            "arguments": {"path": format!("f{i}.rs"), "i": format!("Reading f{i}")}}))
            .collect();
        let mut asst1 = assistant(Value::Array(calls), usage(100, 0.1), "toolUse");
        asst1["message"]["usage"] = json!({"input": 10, "cacheRead": 5000, "cacheWrite": 200,
                                           "output": 30, "totalTokens": 5240, "cost": {"total": 0.1}});
        let result = |id: &str, err: bool| json!({"type": "message", "message": {"role": "toolResult", "toolCallId": id, "isError": err}});
        write(
            &tmp.path().join("s").join("Scout.jsonl"),
            &[
                at(
                    json!({"type": "thinking_level_change", "thinkingLevel": "high"}),
                    &ts(0),
                ),
                at(json!({"type": "session_init", "agent": "scout"}), &ts(0)),
                at(asst1, &ts(10)),
                at(result("c8", true), &ts(20)),
                at(result("c9", false), &ts(30)),
                // Parked for 20 minutes: not working time.
                at(
                    assistant(
                        json!([{"type": "text", "text": "done"}]),
                        usage(10, 0.0),
                        "stop",
                    ),
                    &ts(30 + 20 * 60),
                ),
            ],
        );
        let v = build(&root.to_string_lossy(), "omp", State::Working, None);
        let n = by_id(&v, "Scout");
        assert_eq!(n["thinking"], "high");
        assert_eq!(n["agent_type"], "scout");
        assert_eq!(n["requests"], 2);
        assert_eq!(n["active_ms"], 30_000);
        // The prompt of the LAST request (`usage(10)` → input 5), not the biggest one.
        assert_eq!(n["context_tokens"], 5);
        assert_eq!(n["context_window"], Value::Null);
        let recent = n["recent"].as_array().unwrap();
        assert_eq!(recent.len(), RECENT_ROWS);
        assert_eq!(recent[0]["intent"], "Reading f2");
        assert_eq!(recent[7]["intent"], "Reading f9");
        assert_eq!(
            (recent[6]["status"].as_str(), recent[7]["status"].as_str()),
            (Some("error"), Some("ok"))
        );
        assert_eq!(recent[0]["status"], "running");
        assert_eq!(recent[7]["tool"], "read");
        assert!(recent[7]["at"].as_u64().is_some());
        // The root has no agent type and carries todos (null here).
        assert_eq!(by_id(&v, "")["agent_type"], Value::Null);
        assert_eq!(by_id(&v, "")["todos"], Value::Null);
    }

    /// A synchronous spawn leaves omp's own figures in the parent's `task` result; they win.
    #[test]
    fn the_parents_progress_supplies_the_context_window() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        write(
            &root,
            &[
                task_call(&[("Scout", "map")]),
                json!({"type": "message", "message": {"role": "toolResult", "toolName": "task",
                    "details": {"progress": [{"id": "Scout", "contextWindow": 1_000_000,
                        "contextTokens": 292_000, "resolvedThinkingLevel": "medium"}]}}}),
            ],
        );
        write(
            &tmp.path().join("s").join("Scout.jsonl"),
            &[assistant(json!([]), usage(10, 0.0), "stop")],
        );
        let v = build(&root.to_string_lossy(), "omp", State::Idle, None);
        let n = by_id(&v, "Scout");
        assert_eq!(
            (n["context_window"].as_u64(), n["context_tokens"].as_u64()),
            (Some(1_000_000), Some(292_000))
        );
        assert_eq!(n["thinking"], "medium");
    }

    /// The root carries omp's latest todo state: a user edit or a todo result, a `view` never.
    #[test]
    fn the_root_carries_the_latest_todo_phases() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("s.jsonl");
        let phases = |a: &str, b: &str| {
            json!([{"name": "Build", "tasks": [{"content": "one", "status": a}, {"content": "two", "status": b}]},
                   {"name": "Ship", "tasks": [{"content": "three", "status": "pending"}]}])
        };
        let result = |op: &str, phases: Value, err: bool| {
            json!({"type": "message", "message": {"role": "toolResult", "toolName": "todo",
                   "isError": err, "details": {"op": op, "phases": phases}}})
        };
        write(
            &root,
            &[
                result("init", phases("in_progress", "pending"), false),
                result("update", phases("completed", "in_progress"), false),
                // Not canonical: a view and a failed call.
                result("view", phases("pending", "pending"), false),
                result("update", phases("pending", "pending"), true),
            ],
        );
        let t = build(&root.to_string_lossy(), "omp", State::Working, None);
        let todos = &by_id(&t, "")["todos"];
        assert_eq!(
            (todos["done"].as_u64(), todos["total"].as_u64()),
            (Some(1), Some(3))
        );
        assert_eq!(todos["phases"][0]["name"], "Build");
        assert_eq!(todos["phases"][0]["tasks"][1]["status"], "in_progress");
        // A later user edit wins.
        let mut lines: Vec<Value> = std::fs::read_to_string(&root)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        lines.push(json!({"type": "custom", "customType": "user_todo_edit",
                          "data": {"phases": phases("completed", "completed")}}));
        write(&root, &lines);
        let t = build(&root.to_string_lossy(), "omp", State::Working, None);
        assert_eq!(by_id(&t, "")["todos"]["done"], 2);
        // Other agents never have todos.
        let t = build(&root.to_string_lossy(), "claude", State::Working, None);
        assert_eq!(by_id(&t, "")["todos"], Value::Null);
    }
}
