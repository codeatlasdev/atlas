//! Typed events of a task's run (N2 of the crew roadmap, #696): what `crewmate_task` could only say by sending the whole
//! task again, one event at a time, each with a number.
//!
//! ```text
//! {"ev":"crew_run","crewmate_id":"c1","task_id":"t1","seq":3,"ts":1700000000,
//!  "event":{"type":"tool_started","call_id":"toolu_01","tool":"Bash","summary":"cargo test -p atlas-host"}}
//! ```
//!
//! | `event.type`        | fields                                                       | when                               |
//! |---------------------|--------------------------------------------------------------|------------------------------------|
//! | `tool_started`      | `call_id`, `tool`, `summary`                                 | a call is about to run             |
//! | `tool_ended`        | `call_id`, `tool`, `ok`, `duration_ms`, `summary`           | it ended                           |
//! | `approval_held`     | `req`, `tool`, `expires_at`                                  | a call waits for a person          |
//! | `approval_resolved` | `req`, `decision` (`allow`, `deny`, `timeout`), `source`     | it was answered, or nobody did     |
//! | `phase`             | `phase`: `queued`, `running`, `waiting`, `done`, `failed`, `cancelled`; `on` (only with `waiting`): `card`, `call`, `question`, `child` | the task's phase changed |
//! | `text`              | `text`                                                       | the final reply, once, as it settles |
//! | `plan`              | `items`: `[{text, status}]`, `status` `pending`, `active` or `done` | the agent's checklist changed |
//! | `retrying`          | `why` (`rate_limit`, `overloaded`, `usage_limit`, …), `attempt`, `max`, `delay_ms`, `resets_at` (unix seconds, only for a usage limit whose reset the engine says) | the engine's provider refused and the engine waits to try again; the next event of the task says it moved on. Claude only for the crew; a project chat also says codex's reset |
//! | `stalled`           | `secs`                                                       | the engine of a running task has sent nothing for `secs` seconds (`runner::watchdog`); the next event of the task (a `phase: running` when only a piece of its reply came) says it moved again. Never a failure |
//!
//! * **One feed.** A tool call arrives from [`journal::feed`](crate::crew::journal::feed), the one place a terminal
//!   agent's hooks and a headless engine's stream both pass, and so reads the same for every engine: `call_id` is the
//!   engine's own (hostd makes one for a stream that has none), `ok` is `null` when the engine does not say how a call
//!   ended (a hook that reports only that it ended), `duration_ms` is `null` for a call first heard of at its end. A
//!   phase or a reply comes from the task itself, at the one place a task's change is broadcast
//!   ([`Hub::broadcast_task`](crate::server::Hub::broadcast_task)).
//! * **The plan is a snapshot.** A `plan` event is the whole checklist (at most 50 items of 160 characters, the crewmate's
//!   secrets scrubbed), so the latest one wins; the same list is not pushed twice, and an empty `items` clears it. It
//!   comes from the engine's own plan tool, normalized by [`run_plan`](crate::crew::run_plan).
//! * **Never the call itself.** `summary` is one line of at most 80 characters (the command, the path), the crewmate's
//!   secrets scrubbed first; the call's input never travels, and a held call is named by its request id and its tool
//!   only. What a held call is for is `agent_approval`, which needs the `approve` scope.
//! * **`seq`** counts a task's events from 1 with no gap, across a restart of hostd. A client that sees a number it
//!   does not expect reads `crew_run_since {id, task, seq}`: the events after `seq` as they were pushed, at most 500
//!   (`more` says there are others), from `runs/<task>.events.jsonl`, which stops growing at 512 KiB: past it events are
//!   still pushed and `crew_run_since` says `truncated`, and a client reads the task (`crewmate_tasks`) instead.
//! * **`gen`** (absent: 0) says the numbering started over. The file stops at 512 KiB but the numbers do not, so a
//!   restart of hostd that finds the file full cannot know how far the pushes got: it numbers on from the last stored
//!   line and tags every event of that run with a `gen` no earlier run had (a time in milliseconds, never repeated). A
//!   client that holds events of another `gen` and sees a number it already passed starts the task's run over from
//!   this line instead of ignoring it for ever. A client from before `gen` ignores the key, as it ignores any other.
//! * **Behind a capability.** Only a connection that asked with `push_wants {caps: ["crew_run_events"]}` is pushed
//!   them: a client from before this existed sees exactly the pushes it always did.

mod chat;
mod picture;

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};

use super::events;
use super::run_plan::PlanItem;
use super::store::{Task, TaskState, now_s};
use crate::protocol::PUSH_RUN_EVENTS;
use crate::server::Hub;

pub(crate) use chat::{delegated, doing};
pub(crate) use picture::{engine_file, pictured};

/// The longest a `summary` is, in characters.
pub(crate) const MAX_SUMMARY: usize = 80;
/// The longest final reply an event carries, in characters.
pub(crate) const MAX_TEXT: usize = 2000;
/// How many events `crew_run_since` returns when the client names no limit.
const DEFAULT_PAGE: usize = 200;
/// The most events one `crew_run_since` returns.
const MAX_PAGE: usize = 500;
/// How many tasks the in-memory counters hold before the settled ones are dropped (they are read back from the file).
const KEEP: usize = 4096;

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
    /// The agent's checklist as it stands (a whole snapshot, see [`run_plan`](super::run_plan)).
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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

/// The phases of a task that are over.
fn settled(phase: &str) -> bool {
    matches!(phase, "done" | "failed" | "cancelled")
}

/// What a `waiting` task waits on (`Phase::on`): `card` for a parked task (its turn is over), else what holds the live
/// turn. `None` for every other phase.
pub(crate) fn wait_of(t: &Task) -> Option<&'static str> {
    use crate::crew::store::WaitKind;
    match (t.state, &t.run.waiting_on) {
        (TaskState::WaitingAction, _) => Some("card"),
        (TaskState::Running, Some(w)) => Some(match w.kind {
            WaitKind::Approval => "call",
            WaitKind::Input => "question",
            WaitKind::Child => "child",
            WaitKind::Budget | WaitKind::Account => "card",
        }),
        _ => None,
    }
}

/// The phase a task is in: what a client shows beside it. `waiting`: parked on a card, or held on a call or a question.
pub(crate) fn phase_of(t: &Task) -> &'static str {
    match t.state {
        TaskState::Queued => "queued",
        TaskState::Running if t.run.waiting_on.is_some() => "waiting",
        TaskState::Running => "running",
        TaskState::WaitingAction => "waiting",
        TaskState::Done => "done",
        TaskState::Failed => "failed",
        TaskState::Cancelled => "cancelled",
    }
}

/// What [`RunLog::emit`] tells the in-process readers of a task's events (the AG-UI stream, `crew::agui::serve`).
#[derive(Debug, Clone)]
pub(crate) struct Fed {
    pub task_id: String,
    pub seq: u64,
    pub event: Value,
}

#[derive(Default)]
struct State {
    /// The `(gen, seq)` newest of each task that has events in this process.
    seq: HashMap<String, (u64, u64)>,
    /// The last phase pushed for each task.
    phase: HashMap<String, (&'static str, Option<&'static str>)>,
    /// The last plan pushed for each task: the same list again is not an event.
    plan: HashMap<String, Vec<PlanItem>>,
    /// What each task's run has open for the chat (`chat`).
    open: HashMap<String, chat::Open>,
}

/// The writer: numbers a task's events, stores each, and pushes it to the connections that asked.
pub(crate) struct RunLog {
    state: Mutex<State>,
    /// The same events, for readers inside this process. A reader too slow to keep up misses some and is told so.
    feed: tokio::sync::broadcast::Sender<std::sync::Arc<Fed>>,
    /// When each running task last showed a sign of life: an event, or a piece of its reply (`touch`). What `watchdog::tell_stalls`
    /// reads; a task's entry is dropped when its run ends (`forget_activity`).
    activity: Mutex<HashMap<String, std::time::Instant>>,
}

impl Default for RunLog {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            feed: tokio::sync::broadcast::channel(2048).0,
            activity: Mutex::default(),
        }
    }
}

impl RunLog {
    /// `task` did something now (a piece of its reply, which is no run event).
    pub(crate) fn touch(&self, task_id: &str) {
        self.activity
            .lock()
            .insert(task_id.to_string(), std::time::Instant::now());
    }

    /// When `task` last showed a sign of life.
    pub(super) fn last_activity(&self, task_id: &str) -> Option<std::time::Instant> {
        self.activity.lock().get(task_id).copied()
    }

    pub(super) fn forget_activity(&self, task_id: &str) {
        self.activity.lock().remove(task_id);
    }

    /// Push and store `event` of `task` as its next. The task is one `crewmate_id` has: a caller checks it (a pane key
    /// is the agent's own word).
    pub(crate) fn emit(&self, hub: &Hub, crewmate_id: &str, task_id: &str, mut event: RunEvent) {
        // A `stalled` is the silence being told, not the end of it.
        if !matches!(event, RunEvent::Stalled { .. }) {
            self.touch(task_id);
        }
        // Under the lock from the number to the push: two events of a task never swap on the wire.
        let mut st = self.state.lock();
        // A message held until now was not the last thing of its turn: it goes first. How full the context is, and a
        // compaction, say nothing about that: the engines tell both after the answer.
        let after_an_answer =
            matches!(&event, RunEvent::Notice { code, .. } if code == "compaction");
        if !after_an_answer
            && !matches!(event, RunEvent::Message { .. } | RunEvent::Context { .. })
            && let Some((owner, held)) =
                chat::open_of(&mut st, task_id).and_then(chat::Open::take_message)
        {
            self.write(&mut st, hub, &owner, task_id, held);
        }
        st.open
            .entry(task_id.to_string())
            .or_default()
            .adopt(&mut event);
        self.write(&mut st, hub, crewmate_id, task_id, event);
    }

    /// Number, store and push one event; the caller holds the lock.
    fn write(&self, st: &mut State, hub: &Hub, crewmate_id: &str, task_id: &str, event: RunEvent) {
        if st.seq.len() > KEEP {
            // The numbers of tasks that ended are in their files; a task that still runs keeps its own (a full file
            // cannot give them back: it stopped storing, not numbering).
            let phases = std::mem::take(&mut st.phase);
            st.phase = phases
                .into_iter()
                .filter(|(_, (p, _))| !settled(p))
                .collect();
            let State {
                seq,
                phase,
                plan,
                open,
            } = st;
            seq.retain(|task, _| phase.contains_key(task));
            plan.retain(|task, _| phase.contains_key(task));
            open.retain(|task, _| phase.contains_key(task));
        }
        let (generation, last) = match st.seq.get(task_id) {
            Some(n) => *n,
            None => resume_from(hub, crewmate_id, task_id),
        };
        let seq = last + 1;
        let line = events::run(crewmate_id, task_id, generation, seq, now_s(), &event).to_string();
        if let Err(e) = hub.crew.store.append_run_event(crewmate_id, task_id, &line) {
            // The history must not stop the work it describes, but it must not fail silently either.
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {crewmate_id} task {task_id}: cannot store a run event: {e}"
            );
        }
        st.seq.insert(task_id.to_string(), (generation, seq));
        hub.broadcast_cap(PUSH_RUN_EVENTS, line);
        // No reader is no error: the feed is for whoever listens.
        let _ = self.feed.send(std::sync::Arc::new(Fed {
            task_id: task_id.to_string(),
            seq,
            event: serde_json::to_value(&event).unwrap_or(Value::Null),
        }));
    }

    /// Listen to every task's events from now on. Subscribe before reading the stored ones, then skip what the
    /// stored read already held (`seq`): nothing is missed in between.
    pub(crate) fn subscribe(&self) -> tokio::sync::broadcast::Receiver<std::sync::Arc<Fed>> {
        self.feed.subscribe()
    }

    /// The plan of `task` as it stands: pushed unless it is the one the task already has.
    pub(crate) fn emit_plan(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        items: Vec<PlanItem>,
    ) {
        {
            let mut st = self.state.lock();
            if st
                .plan
                .get(task_id)
                .map_or(items.is_empty(), |p| *p == items)
            {
                return;
            }
            st.plan.insert(task_id.to_string(), items.clone());
        }
        self.emit(hub, crewmate_id, task_id, RunEvent::Plan { items });
    }

    /// [`emit`](Self::emit) for a task named by a pane key, which is the agent's own word: only a task `crewmate_id`
    /// has gets events.
    pub(crate) fn emit_for_task(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        event: RunEvent,
    ) {
        if hub.crew.store.task(crewmate_id, task_id).is_some() {
            self.emit(hub, crewmate_id, task_id, event);
        }
    }

    /// A task of `crewmate_id` was broadcast: push its phase when it changed, and its final reply when it just ended.
    pub(crate) fn observe(&self, hub: &Hub, crewmate_id: &str, task: &Task) {
        self.observe_phase(hub, crewmate_id, task);
        self.pictures(hub, crewmate_id, task, None);
    }

    fn observe_phase(&self, hub: &Hub, crewmate_id: &str, task: &Task) {
        let phase = phase_of(task);
        let on = wait_of(task);
        {
            let mut st = self.state.lock();
            if st.phase.get(task.id.as_str()) == Some(&(phase, on)) {
                return;
            }
            st.phase.insert(task.id.clone(), (phase, on));
        }
        if settled(phase) {
            hub.crew.streams.forget(&task.id);
        }
        delegated(hub, crewmate_id, task);
        // The reply before the end it belongs to: a client that sees `done` has the whole run.
        if task.state == TaskState::Done
            && let Some(reply) = task
                .reply
                .as_deref()
                .or(task.result.as_deref())
                .filter(|r| !r.trim().is_empty())
        {
            let text: String = reply.chars().take(MAX_TEXT).collect();
            self.emit(hub, crewmate_id, &task.id, RunEvent::Text { text });
        }
        self.emit(hub, crewmate_id, &task.id, RunEvent::Phase { phase, on });
    }

    /// The newest number a task has, stored or not yet (`after_seq` of a text chunk).
    pub(crate) fn newest(&self, hub: &Hub, crewmate_id: &str, task_id: &str) -> u64 {
        match self.state.lock().seq.get(task_id) {
            Some((_, n)) => *n,
            None => last_stored(hub, crewmate_id, task_id).0,
        }
    }
}

/// The newest `seq` in a task's file, and whether the file is full; 0 for a task with none.
fn last_stored(hub: &Hub, crewmate_id: &str, task_id: &str) -> (u64, bool) {
    let (lines, full) = hub.crew.store.read_run_events(crewmate_id, task_id);
    let seq = lines
        .iter()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok()?["seq"].as_u64())
        .unwrap_or(0);
    (seq, full)
}

/// A `gen` no earlier run of any task used: the clock in milliseconds, and always above the last one handed out.
pub(crate) fn next_generation() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut prev = LAST.load(Ordering::Relaxed);
    loop {
        let next = now.max(prev + 1);
        match LAST.compare_exchange_weak(prev, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(p) => prev = p,
        }
    }
}

/// Where a task's numbering goes on when this process has none of it: after the last stored line. A full file stopped
/// storing before the pushes stopped, so the pushes may have gone past it and clients may hold a higher number: the
/// run is tagged with a new `gen`, and a file that is not full lost nothing, so its run keeps `gen` 0.
fn resume_from(hub: &Hub, crewmate_id: &str, task_id: &str) -> (u64, u64) {
    let (seq, full) = last_stored(hub, crewmate_id, task_id);
    (if full { next_generation() } else { 0 }, seq)
}

/// `CrewRunSince`: the events of a task after `seq`, as they were pushed.
pub(crate) fn since(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    seq: u64,
    limit: Option<usize>,
) -> Result<Value, String> {
    if hub.crew.store.task(crewmate_id, task_id).is_none() {
        return Err(format!("task {task_id} not found"));
    }
    let limit = limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let (lines, full) = hub.crew.store.read_run_events(crewmate_id, task_id);
    let mut events = vec![];
    let mut more = false;
    for v in lines
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        if v["seq"].as_u64().is_none_or(|s| s <= seq) {
            continue;
        }
        if events.len() < limit {
            events.push(v);
        } else {
            more = true;
            break;
        }
    }
    Ok(json!({
        "events": events,
        "last_seq": hub.crew.runs.newest(hub, crewmate_id, task_id),
        "more": more,
        "truncated": full,
    }))
}

/// What a call is for, in a line a person reads: its command or its path, never the call. The first string of the
/// input that names the target (`command`, `file_path`, ...), else the first string it has.
pub(crate) fn target_of(input: &Value) -> Option<String> {
    const KEYS: [&str; 7] = [
        "command",
        "cmd",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
    ];
    let m = input.as_object()?;
    KEYS.iter()
        .find_map(|k| m.get(*k).and_then(Value::as_str))
        .or_else(|| m.values().find_map(Value::as_str))
        .map(str::to_string)
}

/// The `summary` of a call: [`target_of`], the crewmate's secrets scrubbed from all of it before it is cut (a secret
/// cut at the limit would no longer match what is scrubbed), one line, at most [`MAX_SUMMARY`] characters.
pub(crate) fn summary(hub: &Hub, crewmate_id: &str, input: &Value) -> Option<String> {
    let target = target_of(input)?;
    let scrubbed = hub.crew.audit.scrubbed(crewmate_id, &target);
    let one: String = scrubbed
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one: String = one.trim().chars().take(MAX_SUMMARY).collect();
    (!one.is_empty()).then_some(one)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_target_is_the_command_or_the_path_before_any_other_string() {
        // Alphabetical or insertion order: the same answer.
        let call = json!({"description": "List files", "command": "ls -1"});
        assert_eq!(target_of(&call).as_deref(), Some("ls -1"));
        let edit = json!({"new_string": "fn main() {}", "file_path": "src/lib.rs"});
        assert_eq!(target_of(&edit).as_deref(), Some("src/lib.rs"));
        // No known key: the first string; none at all: nothing.
        assert_eq!(
            target_of(&json!({"service": "api", "n": 3})).as_deref(),
            Some("api")
        );
        assert_eq!(target_of(&json!({"n": 3})), None);
        assert_eq!(target_of(&Value::Null), None);
    }

    #[test]
    fn a_phase_is_waiting_while_a_task_holds_on_a_card_a_call_or_a_question() {
        use crate::crew::store::WaitingOn;
        let mut t = Task::new("test", "p");
        assert_eq!(phase_of(&t), "queued");
        t.state = TaskState::Running;
        assert_eq!(phase_of(&t), "running");
        t.run.waiting_on = Some(WaitingOn::approval("r1"));
        assert_eq!(phase_of(&t), "waiting");
        t.run.waiting_on = None;
        t.state = TaskState::WaitingAction;
        assert_eq!(phase_of(&t), "waiting");
        for (state, phase) in [
            (TaskState::Done, "done"),
            (TaskState::Failed, "failed"),
            (TaskState::Cancelled, "cancelled"),
        ] {
            t.state = state;
            assert_eq!(phase_of(&t), phase);
            assert!(settled(phase));
        }
        assert!(!settled("running") && !settled("waiting") && !settled("queued"));
    }
}
