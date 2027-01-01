//! What an engine does, as events: the one vocabulary the crew's runs (`crew::run_events`) and the project chats
//! (`chat`) both speak. Pure types and the small readings of an engine's frames; who stores and pushes them is theirs.

mod plan;

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

pub(crate) use plan::{PlanItem, from_call, from_omp};

/// The longest final reply an event carries, in characters.
pub(crate) const MAX_TEXT: usize = 2000;
/// The longest assignment of a sub-agent an event carries, in characters.
pub(crate) const MAX_BRIEF: usize = 4000;
/// The longest summary kept.
pub(crate) const MAX_SUMMARY: usize = 200;

/// One event of a task's run. Serialized as `{"type": ..., ...}`: the `event` of a `crew_run` push.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum RunEvent {
    ToolStarted {
        call_id: String,
        tool: String,
        summary: Option<String>,
        /// What the call does, whatever the engine names its tool: `read`, `edit`, `write`, `run`, `search`, `fetch`,
        /// `browse`, `delegate`, `plan`. Absent for any other.
        #[serde(skip_serializing_if = "Option::is_none")]
        verb: Option<&'static str>,
        /// What it does it to, when that is not the `summary` (a search: its words, not the folder).
        #[serde(skip_serializing_if = "Option::is_none")]
        object: Option<String>,
        /// The call (of a sub-agent's delegating tool) this one runs inside; absent for the agent's own calls.
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    ToolEnded {
        call_id: String,
        tool: String,
        /// `null`: the engine did not say how the call ended.
        ok: Option<bool>,
        /// `null`: the start was not seen.
        duration_ms: Option<u64>,
        summary: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        /// The files the call changed, with the line counts its input shows. Paths and counts only, never lines.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        files: Vec<FileDelta>,
    },
    ApprovalHeld {
        req: String,
        tool: String,
        /// Unix seconds: when a call nobody answered is denied.
        expires_at: u64,
    },
    ApprovalResolved {
        req: String,
        /// `allow`, `deny` or `timeout`.
        decision: String,
        /// Who decided: `person`, `policy`, `mode`, `grant` (the audit's `source`); `none` for a timeout.
        source: String,
    },
    Phase {
        phase: &'static str,
        /// With `waiting`: what the task waits on. `card`: parked on a card, the agent's turn is over. `call`, `question`
        /// and `child`: the turn is still open, held on a tool call, a question of the agent or a delegated task. Absent
        /// for every other phase and for a client that knows nothing of it.
        #[serde(skip_serializing_if = "Option::is_none")]
        on: Option<&'static str>,
    },
    Text {
        text: String,
    },
    /// The agent's checklist as it stands (a whole snapshot, see [`plan`]).
    Plan {
        items: Vec<PlanItem>,
    },
    /// The engine is waiting out a provider error before trying again (Claude's `system/api_retry`): a client says "rate
    /// limited, retrying in 40 s" or "plan limit, resets 14:00" instead of a spinner.
    Retrying {
        why: String,
        attempt: u64,
        max: u64,
        delay_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        resets_at: Option<u64>,
    },
    /// The engine of a running task has sent no event for `secs` seconds: a client says so instead of a spinner.
    Stalled {
        secs: u64,
    },
    /// A message of the agent that is complete. `id` is the `message_id` of its `crew_text` chunks.
    Message {
        id: String,
        /// Secrets scrubbed, at most [`MAX_TEXT`] characters.
        text: String,
        truncated: bool,
        /// The turn's answer: said only by an engine adapter that knows the turn ended with it.
        last: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    /// The model started or stopped thinking. Never the thought.
    Reasoning {
        id: String,
        done: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        ms: Option<u64>,
    },
    /// A sub-agent, a delegated task or background work of the run, one event per change of state; the same `id`
    /// replaces.
    Child {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
        kind: ChildKind,
        /// Who does it: the crewmate's or the sub-agent's name.
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The whole assignment the sub-agent was given, at most [`MAX_BRIEF`] characters.
        #[serde(skip_serializing_if = "Option::is_none")]
        brief: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
        /// The child's own run, when it has one to open (`crew_run_since`).
        #[serde(skip_serializing_if = "Option::is_none")]
        task: Option<ChildTask>,
        state: ItemState,
        #[serde(skip_serializing_if = "Option::is_none")]
        result: Option<String>,
    },
    /// Something that happened to the run that is not a step: `compaction`, `retry_fallback`, `session_restarted`,
    /// `dialog_cancelled`. The client writes the words from `code` and `params`.
    Notice {
        code: String,
        params: BTreeMap<String, String>,
    },
    /// A picture of the task, by reference (`picture`): never its bytes.
    Picture {
        /// SHA-256 of the file: the same picture is one picture. Absent with a `state`.
        #[serde(skip_serializing_if = "Option::is_none")]
        hash: Option<String>,
        /// What `crewmate_attachment` asks for it by; absent with a `state`.
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// `too_big` or `failed`: the call had a picture that is not kept.
        #[serde(skip_serializing_if = "Option::is_none")]
        state: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mime: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        bytes: u64,
        /// `person` (sent with the task), `browser` (a capture or a browser tool), `read` (a file the agent read),
        /// `tool` (any other tool's result).
        origin: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
        /// The page, file or device it is of: two pictures of one target can be compared.
        #[serde(skip_serializing_if = "Option::is_none")]
        target: Option<String>,
        /// The call it came from, or that was running when it arrived.
        #[serde(skip_serializing_if = "Option::is_none")]
        call_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        parent: Option<String>,
    },
    /// How full the model's context is, in tokens.
    Context {
        used: u64,
        max: u64,
    },
}

/// One file a call changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FileDelta {
    pub path: String,
    pub op: FileOp,
    /// Absent: the call's input does not show it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub removed: Option<u32>,
}

/// Whether `path` names a file. omp also writes to addresses: a message to another agent (`agent://Name`), a page of its
/// own (`local://plan.md`).
pub(crate) fn is_file(path: &str) -> bool {
    !path.contains("://") || path.starts_with("file://")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FileOp {
    Added,
    Edited,
    Deleted,
    Renamed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChildKind {
    Subagent,
    Delegation,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ItemState {
    Running,
    Waiting,
    Done,
    Failed,
    Cancelled,
    Unknown,
}

/// Where a delegated child runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ChildTask {
    pub crewmate_id: String,
    pub task_id: String,
}

/// The verb and, when it is not the call's summary, the object of a call of `tool` with `input`: what the chat's live row
/// says without knowing an engine's tool names.
pub(crate) fn doing(tool: &str, input: &Value) -> (Option<&'static str>, Option<Value>) {
    let verb = match tool.strip_prefix("mcp__atlas__").unwrap_or(tool) {
        "Read" | "read" | "NotebookRead" | "view_image" => "read",
        "Edit" | "MultiEdit" | "NotebookEdit" | "edit" | "apply_patch" | "patch" => "edit",
        "Write" | "write" => "write",
        "Bash" | "bash" | "shell" | "exec" => "run",
        "Grep" | "grep" | "Glob" | "glob" | "WebSearch" | "web_search" => "search",
        "WebFetch" | "webfetch" => "fetch",
        "browser" | "capture" | "prove_ui" => "browse",
        "Task" | "Agent" | "task" | "delegate" => "delegate",
        "TodoWrite" | "todowrite" | "todo" | "update_plan" => "plan",
        _ => return (None, None),
    };
    let of = |keys: &[&str]| keys.iter().find_map(|k| input[*k].as_str());
    let object = match verb {
        "search" => of(&["pattern", "query"]),
        "browse" => of(&["url", "route"]),
        _ => None,
    };
    (
        Some(verb),
        object.map(|o| serde_json::json!({ "query": o })),
    )
}

/// The assignment of a sub-agent as its event carries it: bounded, `None` when blank.
pub(crate) fn brief(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.chars().take(MAX_BRIEF).collect())
}

/// One line, bounded.
pub(crate) fn summarize(text: &str) -> String {
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one = one.trim();
    if one.chars().count() <= MAX_SUMMARY {
        return one.to_string();
    }
    let cut: String = one.chars().take(MAX_SUMMARY).collect();
    format!("{cut}...")
}

/// When the usage limit an `api_retry` line waits out resets, in unix seconds, where claude says it.
pub(crate) fn usage_reset(retry: &Value) -> Option<u64> {
    retry["usage_limit"]["resets_at"].as_u64()
}

/// When codex's used-up windows open again, in unix seconds: the latest of them, and nothing when no window of the
/// snapshot (`rateLimits`) is full or says when.
pub(crate) fn codex_reset(limits: &Value) -> Option<u64> {
    ["primary", "secondary"]
        .iter()
        .map(|field| &limits[*field])
        .filter(|w| w["usedPercent"].as_f64().is_some_and(|used| used >= 100.0))
        .filter_map(|w| w["resetsAt"].as_u64())
        .max()
}
