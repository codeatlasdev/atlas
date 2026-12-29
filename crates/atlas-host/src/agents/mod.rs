//! Coding-agent state per terminal pane, fed by lifecycle hooks.
//!
//! Lives in hostd (not the app) so the state survives the window closing and
//! every client (desktop, mobile) sees the same thing. Hooks reach it through
//! the loopback HTTP server in [`hook_server`]; clients get `agent_status`
//! pushes and the `agent_*` commands.

pub mod history;
pub(crate) mod hook_auth;
pub mod hook_server;
pub mod integrations;
pub(crate) mod launch;
pub mod place;
pub(crate) use launch::plan as launch_plan;
#[cfg(all(test, unix))]
pub(crate) use launch::{TEST_BIN_LOCK as LAUNCH_TEST_BIN_LOCK, set_test_bin as launch_test_bin};
pub mod push;
pub(crate) mod reader;
#[cfg(test)]
mod reader_tests;
pub(crate) mod serve;
mod summary;
#[cfg(test)]
mod tests;
mod timeline;
pub mod tree;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{broadcast, oneshot};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Idle,
    Working,
    Blocked,
    Waiting,
    Done,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct AgentStatus {
    pub state: State,
    pub agent: String,
    pub session_id: Option<String>,
    pub session_file: Option<String>,
    pub model: Option<String>,
    pub prompt: Option<String>,
    pub last_message: Option<String>,
    pub updated_at: u64,
    pub state_started_at: u64,
    pub worktree_id: Option<String>,
    pub tab_id: Option<String>,
    /// The folder its session runs in, as the hooks report it.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The git checkout it last changed something in ([`place`]): where it works now, wherever its tab was opened.
    #[serde(default)]
    pub work_dir: Option<String>,
    /// The branch checked out there when the agent was last heard from.
    #[serde(default)]
    pub work_branch: Option<String>,
    /// The session's title as the agent named it (omp's `title` entry), for lists.
    #[serde(default)]
    pub title: Option<String>,
}

/// An unchanged agent is still heard from this often: the desktop trusts hooks over a terminal's title
/// while `updated_at` is under 5 s old (`HOOK_GRACE_MS` in `agents.svelte.ts`), so this stays well below it.
pub const HEARTBEAT_MS: u64 = 1_000;

impl AgentStatus {
    /// Everything a client shows is equal (`updated_at` is the heartbeat, not a change; `state_started_at`
    /// only moves with `state`).
    fn same_view(&self, o: &Self) -> bool {
        self.state == o.state
            && self.agent == o.agent
            && self.session_id == o.session_id
            && self.session_file == o.session_file
            && self.model == o.model
            && self.prompt == o.prompt
            && self.last_message == o.last_message
            && self.worktree_id == o.worktree_id
            && self.tab_id == o.tab_id
            && self.work_dir == o.work_dir
            && self.work_branch == o.work_branch
            && self.title == o.title
    }
}

/// How far an `allow` reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApproveScope {
    /// This one call (the default and the primary answer): a single answer never grants standing access.
    #[default]
    Once,
    /// The same kind of call for the rest of this task, never another task.
    Task,
}

/// The longest transcript an audit entry keeps (characters).
pub const MAX_TRANSCRIPT: usize = 200;

/// The answer to a prompt: who gave it and what it says.
#[derive(Debug, Clone)]
pub struct Answer {
    pub allow: bool,
    /// Who answered: `desktop`, `phone:<node>`, `telegram:<chat>`.
    pub by: String,
    pub scope: ApproveScope,
    /// What the person wrote with the answer: the agent gets it (`crew::approval`).
    pub comment: Option<String>,
    /// What decided: `person`, or `mode` / `grant` when hostd re-decided a waiting call itself.
    pub source: &'static str,
    /// The transcript this answer was spoken as (`via: voice` in the audit), at most [`MAX_TRANSCRIPT`] characters.
    pub voice: Option<String>,
    /// The answer named the call it was given for (`action_hash`) and it was the call that waited: the audit and
    /// the approval record say so, so an answer bound to nothing is visible.
    pub hash_bound: bool,
}

impl Answer {
    /// A person's plain answer: this call only, no comment.
    pub fn person(allow: bool, by: &str) -> Self {
        Self {
            allow,
            by: by.to_string(),
            scope: ApproveScope::Once,
            comment: None,
            source: "person",
            voice: None,
            hash_bound: false,
        }
    }
}

/// What of a tool's input or output an event may carry: the most a field is charged by `hook_server::parsed_cost`, which is
/// about a third of the memory it holds. The events live in a ring of 256 that a slow receiver (the audit's writer) keeps
/// after the call was answered and its body released, so what is put in them is bounded: each event holds at most two such
/// fields (an input and an output of one body), about 1.4 MiB each, which makes the ring at most about 700 MiB.
pub(crate) const EVENT_FIELD_COST: usize = 4 * 1024 * 1024;

/// `(bytes, sha256)` of what an event's `tool_input_omitted` (or `tool_output_omitted`) says was left out of it, else `None`.
/// The field is hostd's: [`put`] writes it and nothing an agent sends reaches the top level of an event, so it is the one
/// thing a consumer asks. It never reads inside `tool_input`: an agent writes that, and an input that looks like an omission
/// is an input.
pub(crate) fn omitted<'a>(event: &'a Value, key: &str) -> Option<(u64, &'a str)> {
    let o = event.get(key)?.as_object()?;
    Some((o.get("bytes")?.as_u64()?, o.get("sha256")?.as_str()?))
}

/// What [`put`] writes in place of `value` when it is too large for an event: `{"bytes": n, "sha256": hex}`, the digest being
/// the one the audit keeps of an output (`audit::output_digest`: the text of a string, the compact JSON of anything else), so
/// a record made from it names the same bytes the whole would have. A string is charged at [`COPIES`] times its length and is
/// never scanned as if it were JSON (its commas and brackets are text); anything else by what it parses to.
fn omission(value: &Value) -> Option<Value> {
    use sha2::{Digest, Sha256};
    let own;
    let bytes: &[u8] = match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => return None,
        Value::String(s) => {
            if hook_server::COPIES * s.len() <= EVENT_FIELD_COST {
                return None;
            }
            s.as_bytes()
        }
        other => {
            own = serde_json::to_vec(other).unwrap_or_default();
            if hook_server::parsed_cost(&own) <= EVENT_FIELD_COST {
                return None;
            }
            &own
        }
    };
    Some(json!({"bytes": bytes.len(), "sha256": hex::encode(Sha256::digest(bytes))}))
}

/// Put `value` into `event` as `key`: itself when it is small, else `key: null` and `<key>_omitted: {bytes, sha256}`.
/// `true` when it was left out.
pub(crate) fn put(event: &mut Value, key: &str, value: &Value) -> bool {
    match omission(value) {
        None => {
            event[key] = value.clone();
            false
        }
        Some(o) => {
            event[key] = Value::Null;
            event[format!("{key}_omitted")] = o;
            true
        }
    }
}

/// The longest tool name an event carries, in characters (an ellipsis included).
const TOOL_NAME_MAX: usize = 128;

/// A tool name as an event carries it: a string cut at [`TOOL_NAME_MAX`] characters, the last one an ellipsis (`…`) when it was
/// cut, else `null`. What an agent sent as a name is data of its own choosing and lives in the ring of events after the call: it
/// is never copied whole, and never as anything but text.
fn tool_name(p: &Value) -> Value {
    p["tool_name"].as_str().map_or(Value::Null, |s| {
        let mut name: String = s.chars().take(TOOL_NAME_MAX).collect();
        if s.chars().nth(TOOL_NAME_MAX).is_some() {
            name.pop();
            name.push('…');
        }
        Value::String(name)
    })
}

/// A prompt waiting for a remote answer: (pane, its `agent_approval` event, answer channel, the call's whole input when the
/// event left it out because it was too large). The answer carries who gave it (`desktop`, `phone:<node>`, `telegram:<chat>`):
/// the crew audit records it. The whole input lives here, charged to the call that waits, and not in the ring of events; it is
/// shared, so a read takes a handle and never copies it under the lock.
type Pending = (String, Value, oneshot::Sender<Answer>, Option<Arc<Value>>);

/// A prompt [`AgentHub::open`] announced, to wait on with [`AgentHub::wait`].
pub struct Prompt {
    /// Its request id, as in the `agent_approval` push.
    pub req: String,
    pane: String,
    rx: oneshot::Receiver<Answer>,
}

impl Prompt {
    /// The answer, or `None` when the prompt went away unanswered (`forget`, or the hub itself). Cancel safe: the
    /// prompt can be asked again.
    pub async fn answer(&mut self) -> Option<Answer> {
        (&mut self.rx).await.ok()
    }
}

type CrewmateAnswerFn = Box<dyn Fn(&str) -> bool + Send>;

pub struct AgentHub {
    /// The session readers every client shares, and who watches what ([`serve`]).
    pub(crate) sessions: serve::Sessions,
    panes: Mutex<HashMap<String, AgentStatus>>,
    /// The panes whose agent said its session is over: what they last reported is no longer running there.
    ended: Mutex<std::collections::HashSet<String>>,
    /// `agent|cwd` → pane key, for hooks that arrive without one (Codex runs
    /// hooks in a shared daemon that lacks the terminal's env).
    by_cwd: Mutex<HashMap<String, String>>,
    /// Hook server port (0 until bound).
    pub port: Mutex<u16>,
    /// The token of the global hook endpoint, for writing the file again (a handover that failed, `upgrade::hand_over`).
    pub token: Mutex<String>,
    /// Push events for clients (`agent_status`, `agent_approval`, `agent_approval_done`).
    tx: broadcast::Sender<Value>,
    /// Permission prompts waiting for a remote answer: `req` → (pane, the `agent_approval`
    /// event as pushed, answer channel). The event is kept so a client that subscribes
    /// after the push can still list it.
    pending: Mutex<HashMap<String, Pending>>,
    /// For crewmate panes: callback that returns true when telegram or push tokens can receive approvals.
    crewmate_pane_can_answer: Mutex<Option<CrewmateAnswerFn>>,
    /// Prompts raised by ANOTHER hostd that this one mirrors (the lab lane, [`crate::lab`]):
    /// `req` → its `agent_approval` event. Listed and pushed like a local one, but answered
    /// through that daemon, so there is no answer channel here.
    mirrored: Mutex<HashMap<String, Value>>,
    /// Pane → when its last `agent_status` was pushed (ms), for the [`HEARTBEAT_MS`] throttle.
    pushed: Mutex<HashMap<String, u64>>,
    /// Who answered each recent prompt and when (unix seconds), written in the same critical section that takes the prompt
    /// away: the one that lost a race reads here whom it lost to (`settled_by`). Oldest first, at most [`SETTLED_KEPT`].
    settled: Mutex<std::collections::VecDeque<(String, String, u64)>>,
}

/// How many answered prompts [`AgentHub::settled_by`] remembers.
const SETTLED_KEPT: usize = 256;

impl Default for AgentHub {
    fn default() -> Self {
        Self {
            sessions: serve::Sessions::default(),
            panes: Mutex::default(),
            ended: Mutex::default(),
            by_cwd: Mutex::default(),
            port: Mutex::new(0),
            token: Mutex::new(String::new()),
            tx: broadcast::channel(256).0,
            pending: Mutex::default(),
            crewmate_pane_can_answer: Mutex::new(None),
            mirrored: Mutex::default(),
            pushed: Mutex::default(),
            settled: Mutex::default(),
        }
    }
}

impl AgentHub {
    /// What a successor daemon needs to keep every agent: per-pane state and the cwd
    /// bindings. Pending prompts stay behind: their hook connection is to this process.
    pub fn snapshot(&self) -> Value {
        json!({"panes": *self.panes.lock(), "by_cwd": *self.by_cwd.lock()})
    }

    /// Take over a predecessor's [`snapshot`](Self::snapshot); anything unreadable is
    /// skipped (an older daemon sends nothing).
    pub fn restore(&self, v: &Value) {
        if let Ok(p) = serde_json::from_value::<HashMap<String, AgentStatus>>(v["panes"].clone()) {
            self.panes.lock().extend(p);
        }
        if let Ok(b) = serde_json::from_value::<HashMap<String, String>>(v["by_cwd"].clone()) {
            self.by_cwd.lock().extend(b);
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Map one lifecycle event to the next state (`None` = keep).
pub fn normalize(cur: Option<State>, p: &Value) -> Option<State> {
    let ev = p["event"].as_str().unwrap_or_default();
    match ev {
        "tool_approval_requested" | "permission_request" => Some(State::Blocked),
        "tool_call" if p["tool_name"] == "ask" => Some(State::Waiting),
        "agent_end" | "stop" if p["will_continue"] != true => Some(State::Done),
        "session_shutdown" | "session_end" => Some(State::Idle),
        // An approval prompt holds Blocked until it resolves or a new turn starts.
        "tool_execution_start" | "tool_execution_end" | "message_end"
            if cur == Some(State::Blocked) =>
        {
            None
        }
        "before_agent_start"
        | "agent_start"
        | "tool_execution_start"
        | "tool_execution_end"
        | "message_end"
        | "tool_approval_resolved"
        | "user_prompt_submit"
        | "pre_tool_use"
        | "post_tool_use" => Some(State::Working),
        _ => None,
    }
}

/// A subagent's transcript lives under its parent's session dir (`<parent>.jsonl` →
/// `<parent>/<Name>.jsonl`, nested ones deeper).
fn is_subagent_file(parent: Option<&str>, file: Option<&str>) -> bool {
    let (Some(parent), Some(file)) = (parent, file) else {
        return false;
    };
    let dir = parent.strip_suffix(".jsonl").unwrap_or(parent);
    file.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// `/private/tmp/x/` and `/tmp/x` are the same directory on macOS.
fn norm_cwd(p: &str) -> String {
    let p = p.trim_end_matches('/');
    p.strip_prefix("/private").unwrap_or(p).to_string()
}

/// Whether a phone may type into an agent in `state`: idle or done, always; while the agent
/// works only as steering (`steer`) and only for omp, which queues a message typed mid-turn
/// for the running turn. Claude Code and Codex would take it as the next prompt or garble
/// the turn, so they keep the old rule. `Err` is the refusal text.
pub fn send_allowed(state: State, agent: &str, steer: bool) -> Result<(), &'static str> {
    match state {
        State::Idle | State::Done => Ok(()),
        _ if steer && agent == "omp" => Ok(()),
        _ => Err("agent is working"),
    }
}

impl AgentHub {
    pub fn bind(&self, pane: &str, agent: &str, cwd: &str) {
        self.by_cwd
            .lock()
            .insert(format!("{agent}|{}", norm_cwd(cwd)), pane.to_string());
    }

    pub fn apply(&self, agent: &str, body: &Value) -> Option<(String, AgentStatus)> {
        self.apply_at(agent, body, now_ms())
    }

    /// [`apply`](Self::apply) at an explicit time (ms), so the push throttle is testable without a clock.
    ///
    /// omp posts every tool event, so most hooks change nothing a client shows. The stored status
    /// always takes the event (`updated_at` stays fresh for `agent_status_all`), but the `agent_status`
    /// push, which costs the desktop a Tauri event, store writes and sidebar/tray recomputation and
    /// every phone a frame, goes out when something visible changed or, as the liveness heartbeat the
    /// desktop's title fallback reads from `updated_at`, once per [`HEARTBEAT_MS`] per pane (#110).
    pub fn apply_at(&self, agent: &str, body: &Value, now: u64) -> Option<(String, AgentStatus)> {
        let pane = match body["pane_key"].as_str() {
            Some(p) => p.to_string(),
            None => {
                let cwd = norm_cwd(body["payload"]["cwd"].as_str()?);
                self.by_cwd.lock().get(&format!("{agent}|{cwd}"))?.clone()
            }
        };
        let p = &body["payload"];
        // The filesystem is read before the lock: which checkout this event speaks of.
        let cwd = p["cwd"].as_str().filter(|s| !s.is_empty());
        let here = cwd.and_then(|c| place::checkout(Path::new(c)));
        // Without the session's folder no path of the event is opened: that is how a crewmate's arrives (`scrub`).
        let touched = cwd
            .and_then(
                |cwd| match (p["work_path"].as_str(), p["shell_path"].as_str()) {
                    (Some(path), _) => Some((PathBuf::from(path), false)),
                    (None, Some(path)) => Some((PathBuf::from(path), true)),
                    _ => place::target(p["tool_name"].as_str()?, &p["tool_input"], Some(cwd)),
                },
            )
            .and_then(|(path, shell)| Some((place::checkout(&path)?, shell)));
        let mut panes = self.panes.lock();
        let known = panes.contains_key(&pane);
        let st = panes.entry(pane.clone()).or_insert_with(|| AgentStatus {
            state: State::Idle,
            agent: agent.to_string(),
            session_id: None,
            session_file: None,
            model: None,
            prompt: None,
            last_message: None,
            updated_at: now,
            state_started_at: now,
            worktree_id: None,
            tab_id: None,
            cwd: None,
            work_dir: None,
            work_branch: None,
            title: None,
        });
        let before = st.clone();
        let str_of = |k: &str| p[k].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        st.worktree_id = body["worktree_id"]
            .as_str()
            .map(str::to_string)
            .or(st.worktree_id.take());
        st.tab_id = body["tab_id"]
            .as_str()
            .map(str::to_string)
            .or(st.tab_id.take());
        let file = str_of("session_file");
        // omp runs this extension in its subagents too, in the same terminal: their hooks
        // carry the parent's pane key and a session file inside the parent's session dir.
        // They must not rename, retarget or finish the pane; only a prompt that needs the
        // human (an approval) gets through.
        let sub = is_subagent_file(st.session_file.as_deref(), file.as_deref());
        if sub {
            if normalize(Some(st.state), p) == Some(State::Blocked) && st.state != State::Blocked {
                st.state = State::Blocked;
                st.state_started_at = now;
            }
        } else {
            if matches!(
                p["event"].as_str(),
                Some("session_end" | "session_shutdown")
            ) {
                self.ended.lock().insert(pane.clone());
            } else {
                self.ended.lock().remove(&pane);
            }
            // The session's own folder moved (`cd`, EnterWorktree, `/move`): the agent is there now. The same
            // folder again says nothing, so work it does elsewhere keeps the pane there.
            if let Some(cwd) = cwd
                && st.cwd.as_deref() != Some(cwd)
            {
                st.cwd = Some(cwd.to_string());
                if let Some(dir) = &here {
                    st.work_dir = Some(dir.to_string_lossy().into_owned());
                }
            }
            if let Some((dir, shell)) = &touched
                && (!shell
                    || st
                        .work_dir
                        .as_deref()
                        .is_some_and(|w| place::same_repo(Path::new(w), dir)))
            {
                st.work_dir = Some(dir.to_string_lossy().into_owned());
            }
            st.work_branch = st
                .work_dir
                .as_deref()
                .and_then(|d| place::branch(Path::new(d)));
            st.session_id = str_of("session_id").or(st.session_id.take());
            if file.is_some() && file != st.session_file {
                st.title = None;
            }
            st.session_file = file.or(st.session_file.take());
            st.model = str_of("model").or(st.model.take());
            if let Some(pr) = str_of("prompt") {
                st.prompt = Some(pr);
            }
            if let Some(t) = str_of("text") {
                // A crewmate's whole answer comes from here; 2000 chars cut long replies mid-sentence and split the trailing
                // ATLAS_ACTION line, which then showed raw instead of becoming a card. Still bounded for the phone.
                st.last_message = Some(t.chars().take(32_000).collect());
            }
            if let Some(next) = normalize(Some(st.state), p)
                && next != st.state
            {
                st.state = next;
                st.state_started_at = now;
            }
            if let Some(f) = &st.session_file
                && (st.title.is_none() || matches!(p["event"].as_str(), Some("agent_end" | "stop")))
            {
                st.title = history::title(f).or(st.title.take());
            }
        }
        st.updated_at = now;
        let changed = !known || !before.same_view(st);
        let out = (pane, st.clone());
        drop(panes);
        let payload_ev = p["event"].as_str().unwrap_or("");
        // One step per tool call: Claude/Codex send pre/post_tool_use, omp sends `tool_call` (its tool_execution_*
        // events are the same call again and are not counted).
        if matches!(payload_ev, "pre_tool_use" | "post_tool_use" | "tool_call") {
            let mut ev = json!({"ev": "agent_step", "pane_key": out.0, "tool_name": tool_name(p)});
            put(&mut ev, "tool_input", &p["tool_input"]);
            // What the tool printed, when the hook reports it (Claude's `post_tool_use` sends `tool_response`).
            put(&mut ev, "tool_output", &p["tool_response"]);
            let _ = self.tx.send(ev);
        }
        // omp reports what a tool printed when it ends (`tool_execution_end`), apart from the call it reported
        // earlier (`tool_call`): not a step of its own, so it travels as its own event for the crew's guards.
        if payload_ev == "tool_execution_end" {
            let mut ev = json!({
                "ev": "agent_tool_output",
                "pane_key": out.0,
                "tool_name": tool_name(p),
                // Only a bool: anything else an agent sent is not a verdict.
                "is_error": p["is_error"].as_bool(),
            });
            put(&mut ev, "tool_output", &p["tool_output"]);
            let _ = self.tx.send(ev);
        }
        if changed || self.heartbeat_due(&out.0, now) {
            self.push_status(&out.0, &out.1, now);
        }
        Some(out)
    }

    /// This pane has not been pushed for a full [`HEARTBEAT_MS`] (never pushed counts as due).
    fn heartbeat_due(&self, pane: &str, now: u64) -> bool {
        self.pushed
            .lock()
            .get(pane)
            .is_none_or(|last| now.saturating_sub(*last) >= HEARTBEAT_MS)
    }

    /// The pane's program exited: back to Idle (the pane stays listed).
    pub fn idle(&self, pane: &str) -> Option<AgentStatus> {
        let mut panes = self.panes.lock();
        let st = panes.get_mut(pane)?;
        st.state = State::Idle;
        st.state_started_at = now_ms();
        let st = st.clone();
        drop(panes);
        // Its program is gone: the overview lists it no more (a new hook brings it back).
        self.ended.lock().insert(pane.to_string());
        self.push_status(pane, &st, now_ms());
        Some(st)
    }

    /// Push one `agent_status` at `now` (ms) and restart the pane's heartbeat clock. Every push goes
    /// through here, so [`apply_at`](Self::apply_at)'s throttle also sees the `idle` pushes.
    fn push_status(&self, pane: &str, st: &AgentStatus, now: u64) {
        self.pushed.lock().insert(pane.to_string(), now);
        let _ = self
            .tx
            .send(json!({"ev": "agent_status", "pane_key": pane, "status": st}));
    }

    /// Push events (one JSON object each, with `ev`) for every connected client.
    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    /// Wait up to `wait` for a remote answer to a permission prompt in `pane`.
    /// `None` at once unless `someone_can_answer` (a connected phone with `approve`).
    pub async fn ask(
        &self,
        pane: &str,
        agent: &str,
        payload: &Value,
        wait: Duration,
        someone_can_answer: bool,
    ) -> Option<bool> {
        let prompt = self.open(pane, agent, payload, someone_can_answer, None, None, None)?;
        self.wait(prompt, wait).await.map(|a| a.allow)
    }

    #[allow(clippy::too_many_arguments)]
    /// Hold a permission prompt for an answer: announce it (`agent_approval`) and list it. `None` at once
    /// unless someone can answer (`someone_can_answer`: a connected phone with `approve`; crewmate panes can
    /// also be answered by telegram or push). `rail` names the rail that forced the question (it is asked even
    /// where the mode would have allowed it), for the clients to say so; `rule` is the policy rule that did. Finish with [`wait`](Self::wait).
    pub fn open(
        &self,
        pane: &str,
        agent: &str,
        payload: &Value,
        someone_can_answer: bool,
        rail: Option<&str>,
        rule: Option<Value>,
        extra: Option<Value>,
    ) -> Option<Prompt> {
        self.open_as(
            None,
            pane,
            agent,
            payload,
            someone_can_answer,
            rail,
            rule,
            extra,
        )
    }

    /// [`open`](Self::open) under the request id `req`: a prompt that was open before a restart, announced again with
    /// the id every client and every Telegram button already knows (`crew::suspend`).
    #[allow(clippy::too_many_arguments)]
    pub fn open_as(
        &self,
        req: Option<&str>,
        pane: &str,
        agent: &str,
        payload: &Value,
        someone_can_answer: bool,
        rail: Option<&str>,
        rule: Option<Value>,
        extra: Option<Value>,
    ) -> Option<Prompt> {
        let is_crewmate = crate::crew::pane::is_crewmate_pane(pane);
        let crewmate_can = is_crewmate
            && self
                .crewmate_pane_can_answer
                .lock()
                .as_deref()
                .is_some_and(|f| f(pane));
        if !someone_can_answer && !crewmate_can {
            return None;
        }
        let req = match req {
            Some(r) => r.to_string(),
            None => crate::paths::random_hex(6).ok()?,
        };
        let (otx, orx) = oneshot::channel();
        let mut event = json!({
            "ev": "agent_approval",
            "pane_key": pane,
            "agent": agent,
            "req": req,
            "tool_name": tool_name(payload),
        });
        // A call too large for the ring keeps its whole input here, with the prompt, while it waits.
        let whole = put(&mut event, "tool_input", &payload["tool_input"])
            .then(|| Arc::new(payload["tool_input"].clone()));
        if let Some(rail) = rail {
            event["rail"] = json!(rail);
        }
        // The policy rule that forced the question (`crew::policy::Hit::event`): `{id, label, reason, scope}`.
        if let Some(rule) = rule {
            event["rule"] = rule;
        }
        // What binds an answer to this call and when the wait ends (`crew::approval_records`): `action_hash`,
        // `expires_at`, and `reasked_after_restart` / `reasked_of` for a call a restart interrupted.
        if let Some(Value::Object(extra)) = extra {
            event.as_object_mut().expect("an object").extend(extra);
        }
        self.pending
            .lock()
            .insert(req.clone(), (pane.to_string(), event.clone(), otx, whole));
        let _ = self.tx.send(event);
        Some(Prompt {
            req,
            pane: pane.to_string(),
            rx: orx,
        })
    }

    /// Wait up to `wait` for the answer to `prompt` and announce how it ended (`agent_approval_done`). `None`:
    /// nobody answered in time.
    pub async fn wait(&self, mut prompt: Prompt, wait: Duration) -> Option<Answer> {
        let res = tokio::time::timeout(wait, prompt.answer())
            .await
            .ok()
            .flatten();
        self.finish(&prompt, &res);
        res
    }

    /// The wait on `prompt` is over, with `res`: it is not pending any more and clients are told how it ended
    /// (`agent_approval_done`: `decision` is allow, deny or timeout; `by` is `none` for a timeout).
    pub fn finish(&self, prompt: &Prompt, res: &Option<Answer>) {
        self.pending.lock().remove(&prompt.req);
        let (decision, by, source) = match res {
            Some(a) => (
                if a.allow { "allow" } else { "deny" },
                a.by.as_str(),
                a.source,
            ),
            None => ("timeout", "none", "timeout"),
        };
        let _ = self.tx.send(json!({
            "ev": "agent_approval_done", "req": prompt.req, "pane_key": prompt.pane, "decision": decision, "by": by,
            "source": source,
        }));
    }

    /// Whether a person can answer a prompt of crewmate pane `pane` right now through a channel that is not a client
    /// connection (a linked Telegram chat, a phone that can receive it).
    pub fn crewmate_can_answer(&self, pane: &str) -> bool {
        crate::crew::pane::is_crewmate_pane(pane)
            && self
                .crewmate_pane_can_answer
                .lock()
                .as_deref()
                .is_some_and(|f| f(pane))
    }

    /// The prompt `req` now waits with nothing running (`crew::runner::suspend`): its event says so, and is announced again
    /// so every client shows it as it is.
    pub fn mark_suspended(&self, req: &str) {
        let mut p = self.pending.lock();
        let Some((_, ev, _, _)) = p.get_mut(req) else {
            return;
        };
        ev["suspended"] = json!(true);
        let _ = self.tx.send(ev.clone());
    }

    /// Take `req` away without an answer (its task was cancelled): its waiter sees the prompt go, clients are told it ended.
    pub fn forget(&self, req: &str) {
        let Some((pane, _, _, _)) = self.pending.lock().remove(req) else {
            return;
        };
        let _ = self.tx.send(json!({
            "ev": "agent_approval_done", "req": req, "pane_key": pane, "decision": "deny", "by": "none",
            "source": "cancelled",
        }));
    }

    /// Answer a pending prompt from the desktop (or any client that is not named). A `req` that is
    /// unknown, expired or belongs to another pane is refused, so a stale tap can never answer a
    /// newer prompt.
    pub fn approve(&self, pane: &str, req: &str, allow: bool) -> Result<(), String> {
        self.approve_as(pane, req, allow, "desktop")
    }

    /// [`approve`](Self::approve) naming who answered: `phone:<node id>`, `telegram:<chat id>`, `desktop`.
    pub fn approve_as(&self, pane: &str, req: &str, allow: bool, by: &str) -> Result<(), String> {
        self.answer(pane, req, Answer::person(allow, by))
    }

    /// Answer a pending prompt with everything a person can say: allow or deny, how far an allow reaches
    /// (`scope`) and a comment the agent gets. Same refusals as [`approve`](Self::approve).
    pub fn answer(&self, pane: &str, req: &str, answer: Answer) -> Result<(), String> {
        let mut p = self.pending.lock();
        match p.get(req) {
            Some((owner, _, _, _)) if owner == pane => {}
            _ => return Err("no such pending request".into()),
        }
        let (_, _, tx, _) = p.remove(req).expect("checked above");
        {
            let mut settled = self.settled.lock();
            if settled.len() >= SETTLED_KEPT {
                settled.pop_front();
            }
            settled.push_back((req.to_string(), answer.by.clone(), crate::crew::now_s()));
        }
        tx.send(answer)
            .map_err(|_| "no such pending request".to_string())
    }

    /// Who answered the prompt `req` and when (unix seconds), while it is among the last [`SETTLED_KEPT`]: `by` is the
    /// connection that answered (`desktop`, `phone:<node>`, `telegram:<chat>`).
    pub fn settled_by(&self, req: &str) -> Option<(String, u64)> {
        self.settled
            .lock()
            .iter()
            .rev()
            .find(|(r, _, _)| r == req)
            .map(|(_, by, at)| (by.clone(), *at))
    }

    /// The whole input of the call `req` of `pane` waits on, for a client that is to answer it: what its event left out because
    /// it was too large (`tool_input_omitted`), else the input the event carries. Read-only. An error once the prompt is not
    /// waiting (answered, expired, cancelled) or is another pane's, like [`answer`](Self::answer).
    pub fn approval_input(&self, pane: &str, req: &str) -> Result<Arc<Value>, String> {
        match self.pending.lock().get(req) {
            Some((owner, ev, _, whole)) if owner == pane => Ok(whole
                .clone()
                .unwrap_or_else(|| Arc::new(ev["tool_input"].clone()))),
            _ => Err("no such pending request".into()),
        }
    }

    /// Whether an answer may go ahead as far as the input of the call `req` waits on is concerned: an allow of a call whose event
    /// left the input out (`tool_input_omitted`) must carry the `input_sha256` of what was left out, which a client sends once it
    /// has read the input (`agent_approval_input`) and put it on screen; a client that did not is refused with
    /// `crew.approval.input_unseen` and the call keeps waiting. A deny never needs it, nor does a call whose event holds its
    /// input. A request that is not waiting passes: the answer itself says what is wrong with it.
    pub fn check_input_proof(
        &self,
        req: &str,
        allow: bool,
        input_sha256: Option<&str>,
    ) -> Result<(), atlas_core::progress::Coded> {
        if !allow {
            return Ok(());
        }
        let held = self.pending.lock();
        match held
            .get(req)
            .and_then(|(_, ev, _, _)| omitted(ev, "tool_input_omitted"))
        {
            Some((_, sha)) if input_sha256 != Some(sha) => {
                Err(crate::crew::approval::input_unseen())
            }
            _ => Ok(()),
        }
    }

    /// The rail that holds the pending call `req` (`rail` of its `agent_approval` event), `None` when no rail does or it is not
    /// waiting: what a member's Allow needs the owner for (`crew::members::check_approve`).
    pub fn rail_of(&self, req: &str) -> Option<String> {
        self.pending
            .lock()
            .get(req)
            .and_then(|(_, ev, _, _)| ev["rail"].as_str().map(str::to_string))
    }

    /// Whether the call `req` waits on has an input its event left out (`tool_input_omitted`): a person who cannot read it
    /// (Telegram, a voice) must not allow it.
    pub fn input_omitted(&self, req: &str) -> bool {
        self.pending
            .lock()
            .get(req)
            .is_some_and(|(_, ev, _, _)| omitted(ev, "tool_input_omitted").is_some())
    }

    /// Whether an answer that names `action_hash` is for the call `req` waits on: `crew.approval.stale` when it is
    /// another. A request that is not waiting (or has no hash, a terminal agent's) passes: the answer itself says
    /// what is wrong with it.
    pub fn check_action_hash(
        &self,
        req: &str,
        action_hash: Option<&str>,
    ) -> Result<(), atlas_core::progress::Coded> {
        let Some(given) = action_hash else {
            return Ok(());
        };
        let held = self.pending.lock();
        match held
            .get(req)
            .and_then(|(_, ev, _, _)| ev["action_hash"].as_str())
        {
            Some(h) if h != given => Err(crate::crew::approval::stale()),
            _ => Ok(()),
        }
    }

    /// End a pending prompt hostd itself decided now (the mode changed, a task grant covers it): same as
    /// [`answer`](Self::answer) without a pane check. `false` when it was no longer waiting.
    pub fn resolve(&self, req: &str, answer: Answer) -> bool {
        let Some((_, _, tx, _)) = self.pending.lock().remove(req) else {
            return false;
        };
        tx.send(answer).is_ok()
    }

    /// Prompts still waiting, as the `agent_approval` events that announced them (this daemon's
    /// own, and the ones it mirrors).
    pub fn pending_approvals(&self) -> Vec<Value> {
        let mut all: Vec<Value> = self
            .pending
            .lock()
            .values()
            .map(|(_, ev, _, _)| ev.clone())
            .collect();
        all.extend(self.mirrored.lock().values().cloned());
        all
    }

    /// Mirror one pane's status from the daemon this one follows (the lab lane): stored and
    /// pushed as `agent_status`. An older update never replaces a newer one, so events that
    /// were buffered while the seed was read cannot roll a pane back.
    pub fn mirror_status(&self, pane: &str, st: AgentStatus) {
        let mut panes = self.panes.lock();
        if panes
            .get(pane)
            .is_some_and(|cur| cur.updated_at > st.updated_at)
        {
            return;
        }
        panes.insert(pane.to_string(), st.clone());
        drop(panes);
        self.push_status(pane, &st, now_ms());
    }

    /// Replace everything with the followed daemon's snapshot (`agent_status_all`): panes that
    /// are gone there are gone here (a status push has no removal event, so this is how they
    /// leave), and prompts it no longer holds are dropped (their `agent_approval_done` is
    /// pushed, so a phone clears them).
    pub fn mirror_all(&self, panes: HashMap<String, AgentStatus>, approvals: Vec<Value>) {
        self.panes.lock().retain(|k, _| panes.contains_key(k));
        for (pane, st) in panes {
            self.mirror_status(&pane, st);
        }
        let keep: Vec<String> = approvals
            .iter()
            .filter_map(|e| e["req"].as_str().map(str::to_string))
            .collect();
        let stale: Vec<(String, Value)> = self
            .mirrored
            .lock()
            .iter()
            .filter(|(r, _)| !keep.contains(r))
            .map(|(r, e)| (r.clone(), e.clone()))
            .collect();
        for (req, ev) in stale {
            self.mirror_approval_done(&req, ev["pane_key"].as_str().unwrap_or_default());
        }
        for ev in approvals {
            self.mirror_approval(ev);
        }
    }

    /// A prompt raised by the followed daemon: list it and push it.
    pub fn mirror_approval(&self, ev: Value) {
        let Some(req) = ev["req"].as_str() else {
            return;
        };
        if self
            .mirrored
            .lock()
            .insert(req.to_string(), ev.clone())
            .is_none()
        {
            let _ = self.tx.send(ev);
        }
    }

    /// The followed daemon's prompt `req` was answered, timed out or withdrawn.
    pub fn mirror_approval_done(&self, req: &str, pane: &str) {
        if self.mirrored.lock().remove(req).is_some() {
            let _ = self
                .tx
                .send(json!({"ev": "agent_approval_done", "req": req, "pane_key": pane}));
        }
    }

    pub fn session_file(&self, pane: &str) -> Option<String> {
        self.panes.lock().get(pane)?.session_file.clone()
    }

    pub fn state_of(&self, pane: &str) -> Option<State> {
        self.panes.lock().get(pane).map(|s| s.state)
    }

    /// The session an agent is running in `pane`: none once it said it ended.
    pub(crate) fn running_session(&self, pane: &str) -> Option<String> {
        if self.ended.lock().contains(pane) {
            return None;
        }
        self.panes.lock().get(pane)?.session_id.clone()
    }

    pub fn status_of(&self, pane: &str) -> Option<AgentStatus> {
        self.panes.lock().get(pane).cloned()
    }

    pub fn all(&self) -> HashMap<String, AgentStatus> {
        self.panes.lock().clone()
    }

    /// What the agent of `pane` last said, unless its session ended or its program exited.
    pub(crate) fn live_status(&self, pane: &str) -> Option<AgentStatus> {
        if self.ended.lock().contains(pane) {
            return None;
        }
        self.status_of(pane)
    }

    /// The panes whose agent still runs: neither its session ended nor its program exited.
    pub(crate) fn live(&self) -> Vec<(String, AgentStatus)> {
        let ended = self.ended.lock().clone();
        self.panes
            .lock()
            .iter()
            .filter(|(pane, _)| !ended.contains(*pane))
            .map(|(pane, st)| (pane.clone(), st.clone()))
            .collect()
    }

    pub fn set_crewmate_pane_can_answer(&self, f: CrewmateAnswerFn) {
        *self.crewmate_pane_can_answer.lock() = Some(f);
    }
}
