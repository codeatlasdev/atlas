//! The chat of a project's own coding agents (`chat_run`, `chat_text`): the same events as a crew task
//! (`crew::run_events`), driven on the person's own login and settings. The protocol and the server only route here:
//! a command is added by adding a variant to [`Cmd`] and its arm in [`handle`].
//!
//! * **hostd keeps its own record** ([`record`]) and opening a chat reads only that: no engine, no network. The engine
//!   is started, or its session resumed, by the next message.
//! * **One writer per session** ([`handoff`]): a chat and a terminal hand the same session over.
//! * **Nothing of a crew is here**: no isolation flags, no crew MCP, no crew store; the permission mode is the engine's
//!   own unless the person changes it.
//! * A new engine is an [`adapter::Adapter`] and its [`driver::Driver`].

mod acp;
mod acp_frames;
mod acp_host;
mod adapter;
mod aside;
mod cards;
mod claude;
mod codex;
mod commands;
mod crewmate;
pub(crate) mod delegate;
pub(crate) mod driver;
mod engine;
pub(crate) mod error;
mod feed;
mod handoff;
mod journal;
mod lifecycle;
mod marks;
mod menu;
mod midway;
mod models;
mod omp;
mod opencode;
mod opening;
pub(crate) mod origin;
pub(crate) mod overview;
pub(crate) mod pictures;
mod plan;
mod profile;
mod queued;
mod record;
mod request;
pub mod roles;
mod servers;
mod session;
mod sessions;
mod survive;
mod terminal;
mod trust;
mod upload;

#[cfg(all(test, unix))]
pub(crate) mod channel_rig;
#[cfg(all(test, unix))]
mod conformance;
#[cfg(all(test, unix))]
mod tests;
#[cfg(all(test, unix))]
mod tests_acp;
#[cfg(all(test, unix))]
mod tests_aside;
#[cfg(all(test, unix))]
mod tests_faults;
#[cfg(all(test, unix))]
mod tests_helpers;
#[cfg(all(test, unix))]
mod tests_marks;
#[cfg(all(test, unix))]
pub(crate) mod tests_one_agent;
#[cfg(all(test, unix))]
mod tests_one_agent_edges;
#[cfg(all(test, unix))]
mod tests_one_agent_fixtures;
#[cfg(all(test, unix))]
mod tests_real;
#[cfg(all(test, unix))]
mod tests_teams;
#[cfg(all(test, unix))]
mod tests_trust;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::server::Hub;
use atlas_core::progress::Failure;
pub(crate) use commands::IMAGES_MAX;
pub(crate) use driver::{Answer, Image};

/// The `chat_*` commands.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
pub enum Cmd {
    /// The chats of this host, newest first; `cwd`: of one folder.
    ChatList {
        #[serde(default)]
        cwd: Option<PathBuf>,
    },
    /// The conversations a person can go back to on this computer, of every engine, wherever they ran: Atlas's chats and
    /// the sessions the engines keep, what is open first, then the newest. `cwds`: only what began in or under one of
    /// them; `query`: every word of it is in the title, the first message, the folder or the engine's name. Replies
    /// `{sessions: [{agent, session_id, title, cwd, updated_ms, conversation?, file?, open?: {in: chat|terminal, state,
    /// pane?}, outside?, folder_gone?, mark?}], more}`. `chat_open {agent, cwd, session_id}` goes on with one that has no
    /// `conversation`.
    ChatSessions {
        #[serde(default)]
        cwds: Vec<PathBuf>,
        #[serde(default)]
        query: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    /// What `/` offers: the commands, skills and MCP prompts of the engine, asked of it and never known by hostd, in one
    /// shape. Of a chat, or of an `agent` before there is one. Replies `{agent, here, commands: [{name, kind:
    /// command|skill|prompt, description?, hint?, aliases?, subs?: [{name, description?, hint?}], from?, run?, midway?}],
    /// servers: [{name, state?: on|starting|sign_in|failed|off, why?, tools?}]}` (its MCP servers, for `@mcp:<name>`);
    /// `run` is what is sent for it when that is not `/name`; `here` false: the engine has not started in this folder,
    /// so the folder's own are missing. `options.menu` of a chat is another one when the list changed.
    ChatCommands {
        #[serde(default)]
        conversation: Option<String>,
        #[serde(default)]
        agent: Option<String>,
    },
    /// The person's yes to what a folder would run, or with `dry_run` only the list. `digest` is the list that was
    /// shown: another one refuses. A person's act: not a crewmate's, not a phone's.
    ChatTrust {
        dir: PathBuf,
        #[serde(default)]
        agent: Option<String>,
        #[serde(default)]
        digest: Option<String>,
        #[serde(default)]
        dry_run: bool,
    },
    /// A chat: a new one of `agent` in `cwd`, the one of `conversation`, or the one of the engine session
    /// `session_id`, which goes on in the folder it began in (in `cwd` when that one is gone). No engine is started.
    ChatOpen {
        #[serde(default)]
        conversation: Option<String>,
        #[serde(default)]
        agent: Option<String>,
        #[serde(default)]
        cwd: Option<PathBuf>,
        #[serde(default)]
        session_id: Option<String>,
        /// Only read it: a session a terminal has is not taken back.
        #[serde(default)]
        peek: bool,
        /// Where a new chat works, by registry id instead of `cwd`: a project (`project_list`) and, of it, a worktree
        /// (`worktree_list`). The only way a phone names a folder.
        #[serde(default)]
        project: Option<String>,
        #[serde(default)]
        worktree: Option<String>,
        /// The permission mode of a new chat, one of `chat_models`' `modes`. Only a person chooses it.
        #[serde(default)]
        mode: Option<String>,
    },
    /// Send a message. `client_id` is the client's own: the same one is never sent twice. While a turn runs it is
    /// queued. What the text marks with `@` is told to the engine with it: `@changes`, `@mcp:<server>`, and another
    /// conversation by the `mark` that `chat_sessions` gives it.
    ChatSend {
        conversation: String,
        client_id: String,
        text: String,
        #[serde(default)]
        images: Vec<Image>,
        /// Set by hostd when an agent's words are sent; never read from a client.
        #[serde(skip)]
        shown: Option<Box<origin::Shown>>,
    },
    /// Add to the running turn, where the engine can (`capabilities.steer`). A queued `client_id` leaves the queue.
    ChatSteer {
        conversation: String,
        client_id: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        images: Vec<Image>,
        /// Set by hostd when an agent's words are sent; never read from a client.
        #[serde(skip)]
        shown: Option<Box<origin::Shown>>,
    },
    /// Say something to one helper of the chat, where the engine takes it (`capabilities.helpers: direct`) and the
    /// helper runs (else `chat.helper_gone`). Replies `{state: read|accepted|unknown}`; the words are a line of the
    /// thread, said to that helper (`prompt.parent`), once the engine took them. The same `client_id` is written once.
    ChatTell {
        conversation: String,
        client_id: String,
        helper: String,
        text: String,
        /// Set by hostd when an agent's words are sent; never read from a client.
        #[serde(skip)]
        shown: Option<Box<origin::Shown>>,
    },
    ChatQueue {
        conversation: String,
        op: QueueOp,
    },
    ChatStop {
        conversation: String,
    },
    /// Ask something beside the turn, where the engine can (`capabilities.aside`): it is answered from the conversation
    /// and never enters it, and the turn, its queue and its cards go on. `id` is the client's own: the same one is asked
    /// once. `after`: the side question it goes on with. Replies `{aside: {id, topic, question, answer, state:
    /// waiting|running|done|failed|stopped, why?, asked_ms}}`; each change is pushed whole as `chat_aside`, and
    /// `chat_open` says the last ones (`asides`).
    ChatAside {
        conversation: String,
        id: String,
        question: String,
        #[serde(default)]
        after: Option<String>,
    },
    ChatAsideStop {
        conversation: String,
        id: String,
    },
    /// Answer the card `ask`.
    ChatAnswer {
        conversation: String,
        ask: String,
        answer: Answer,
    },
    /// What the composer offers; with a value, change it (only what the engine reports).
    ChatOptions {
        conversation: String,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default)]
        mode: Option<String>,
    },
    /// The models of every engine of this host, cached; `refresh`: ask the engines again.
    ChatModels {
        #[serde(default)]
        refresh: bool,
        /// For a chat in this folder: an engine's settings may be the project's (`default`, and its models).
        #[serde(default)]
        cwd: Option<PathBuf>,
    },
    /// Another engine for this chat: a new session of `agent` that is handed the conversation with the next message.
    ChatSwitch {
        conversation: String,
        agent: String,
        #[serde(default)]
        model: Option<String>,
        /// Only say what would be carried.
        #[serde(default)]
        dry_run: bool,
    },
    /// Keep what is typed and not sent.
    ChatDraft {
        conversation: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        images: Vec<Image>,
    },
    /// Replay: the events after `seq` of numbering `gen`, from the record.
    ChatSince {
        conversation: String,
        #[serde(default)]
        r#gen: u64,
        #[serde(default)]
        seq: u64,
        /// Only events older than this `seq`, for scrolling back.
        #[serde(default)]
        before: Option<u64>,
        /// At most this many events. With `before` or `limit`, and always for a phone, the reply is the newest that
        /// fit one line and says `first_seq` and `more`.
        #[serde(default)]
        limit: Option<usize>,
    },
    /// A picture of the chat by the hash its event carried, or its thumbnail.
    ChatPicture {
        conversation: String,
        hash: String,
        #[serde(default)]
        thumb: bool,
    },
    /// A piece of a picture to send, in order from `seq` 0; the last answers `{hash}` for an image of `chat_send`.
    ChatPicturePut {
        conversation: String,
        upload: String,
        seq: u32,
        data: String,
        #[serde(default)]
        last: bool,
    },
    /// A piece of a file to send, as `chat_picture_put`; the last answers `{path}`: the file in the chat's own folder,
    /// which the message then names on a line of its own (`@/path`, `@"/a path"`).
    ChatFilePut {
        conversation: String,
        upload: String,
        seq: u32,
        data: String,
        #[serde(default)]
        last: bool,
        name: String,
    },
    /// Another agent as a helper: a chat of `agent` that is given `task`, shown in the thread of the asking agent as
    /// one `child` event, its result written back once. `conversation` names the parent for a person; an agent is the
    /// one hostd proves. Replies `{id, conversation, name}`.
    ChatDelegate {
        /// Left out with a `role` that says its engine.
        #[serde(default)]
        agent: String,
        task: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        effort: Option<String>,
        #[serde(default)]
        worktree: bool,
        client_id: String,
        #[serde(default)]
        conversation: Option<String>,
        /// A role of the repository (`.atlas/agents/<name>.md`).
        #[serde(default)]
        role: Option<String>,
    },
    /// The name, look and instructions of the agent of a chat; an empty one clears. Replies `{profile}`.
    ChatProfile {
        conversation: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        look: Option<Value>,
        #[serde(default)]
        instructions: Option<String>,
    },
    /// A crewmate of this host with the chat's engine, model, folder, look and instructions, handed the conversation as
    /// its first memory. The chat stays. Replies `{crewmate}`.
    ChatToCrewmate {
        conversation: String,
        name: String,
        #[serde(default)]
        role: Option<String>,
        #[serde(default)]
        look: Option<Value>,
        #[serde(default)]
        group: Option<String>,
    },
    /// End the engine of a chat that is at rest; the next message resumes its session, so nothing is lost. Replies
    /// `{suspended}`: false when a turn, a side question, work in the background or a card keeps it.
    ChatSuspend {
        conversation: String,
    },
    /// The raw engine frames of the chat, secrets scrubbed.
    ChatDebug {
        conversation: String,
    },
    /// Hand the session to a terminal: ends the engine and answers the command the terminal runs. While a turn runs
    /// `running` says what happens to it.
    ChatRelease {
        conversation: String,
        #[serde(default)]
        running: Option<Running>,
    },
    /// End the engine. `delete`: forget the record too.
    ChatClose {
        conversation: String,
        #[serde(default)]
        delete: bool,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Running {
    /// Let the turn end.
    Wait,
    Stop,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum QueueOp {
    Edit {
        client_id: String,
        text: String,
    },
    Move {
        client_id: String,
        to: usize,
    },
    Remove {
        client_id: String,
    },
    /// Go on after a failed or stopped turn paused the queue.
    Resume,
}

/// What hostd holds of the chats that were opened.
#[derive(Default)]
pub(crate) struct Chats {
    open: Mutex<HashMap<String, Arc<session::Chat>>>,
    /// What the engines' session files were found to say (`chat_sessions`).
    sessions: Mutex<sessions::Index>,
    /// Where the engine programs are, for a test with fakes (else the login shell's `PATH`).
    bins: Mutex<Option<Arc<session::Bins>>>,
    /// The person's home, for a test.
    home: Mutex<Option<PathBuf>>,
    /// How long an idle engine stays, for a test (else [`session::IDLE_ENGINE`]).
    idle: Mutex<Option<std::time::Duration>>,
    /// The connections that named themselves an agent's (`agent:…`).
    agents: Mutex<std::collections::HashSet<u64>>,
    /// Which change of a chat was already notified to the phones.
    tracker: Mutex<crate::agents::push::Tracker>,
    /// Where those notifications go; unset where nothing is sent.
    pub(crate) push: std::sync::OnceLock<crate::agents::push::Sender>,
    /// One report of a helper to its parent at a time, and one helper started at a time.
    delegating: tokio::sync::Mutex<()>,
    /// hostd is handing over, taking over or stopping: no command runs.
    held: std::sync::atomic::AtomicBool,
    /// The dir of the keeper engines are started in, so that they outlive this daemon.
    keeper: Mutex<Option<PathBuf>>,
}

impl Chats {
    pub(crate) fn keep_in(&self, dir: Option<PathBuf>) {
        *self.keeper.lock() = dir;
    }

    #[cfg(unix)]
    pub(crate) fn keeper(&self) -> Option<PathBuf> {
        self.keeper.lock().clone()
    }
    #[cfg(test)]
    pub(crate) fn fake(&self, dir: PathBuf) {
        *self.home.lock() = Some(dir.join("home"));
        *self.bins.lock() = Some(Arc::new(move |agent: &str| Ok(dir.join(agent))));
    }

    pub(crate) fn name_agent(&self, connection: u64) {
        self.agents.lock().insert(connection);
    }

    pub(crate) fn hold(&self, on: bool) {
        self.held.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    pub(crate) fn held(&self) -> bool {
        self.held.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(crate) fn gone(&self, connection: u64) {
        self.agents.lock().remove(&connection);
    }

    /// Who `connection` is to the chats: an agent's client, else `origin`.
    pub(crate) fn origin(&self, connection: u64, origin: String) -> String {
        if self.agents.lock().contains(&connection) && !origin.starts_with("crewmate:") {
            return format!("agent:{connection}");
        }
        origin
    }

    pub(crate) fn idle_after(&self) -> std::time::Duration {
        self.idle.lock().unwrap_or(session::IDLE_ENGINE)
    }

    /// Chats with a turn or a side question running: work in progress, so hostd is not idle.
    pub(crate) fn running(&self) -> usize {
        let chats: Vec<_> = self.open.lock().values().cloned().collect();
        chats.iter().filter(|c| c.inner.lock().busy()).count()
    }

    /// Whether a turn or a side question is running, without waiting on a stuck chat; `None`: it cannot be asked.
    #[cfg(unix)]
    pub(crate) fn try_running(&self, wait: std::time::Duration) -> Option<bool> {
        let chats: Vec<_> = self.open.try_lock_for(wait)?.values().cloned().collect();
        for c in chats {
            if c.inner.try_lock_for(wait)?.busy() {
                return Some(true);
            }
        }
        Some(false)
    }
}

/// An agent may read, send, take out what it queued and stop. What only a person decides: an answer to a permission,
/// the trust of a folder, the permission mode, the raw frames, deleting a chat, handing its session over, and what
/// waits in its queue or its composer.
fn for_a_person(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::ChatAnswer { .. }
            | Cmd::ChatTrust { .. }
            | Cmd::ChatOptions { mode: Some(_), .. }
            | Cmd::ChatOpen { mode: Some(_), .. }
            | Cmd::ChatDebug { .. }
            | Cmd::ChatClose { delete: true, .. }
            | Cmd::ChatRelease { .. }
            | Cmd::ChatProfile { .. }
            | Cmd::ChatToCrewmate { .. }
            | Cmd::ChatDraft { .. }
            | Cmd::ChatQueue {
                op: QueueOp::Edit { .. } | QueueOp::Move { .. } | QueueOp::Resume,
                ..
            }
    )
}

/// Who wrote the message `client_id` waiting in the queue: `None` nothing of that id waits, `Some(None)` the person.
pub(crate) fn queued_from(
    hub: &Hub,
    conversation: &str,
    client_id: &str,
) -> Option<Option<String>> {
    let open = hub.chat.open.lock().get(conversation).cloned();
    let from = |queue: &[driver::Message]| {
        let m = queue.iter().find(|m| m.client_id == client_id)?;
        let from = m.shown.as_ref().and_then(|s| s.from.as_ref());
        Some(from.map(|f| f.name.clone()))
    };
    match open {
        Some(chat) => from(&chat.inner.lock().record.queue),
        None => from(&record::load(&hub.dir, conversation)?.queue),
    }
}

/// The talk is on again: the chats that held an agent's words go on.
pub(crate) fn go_on(hub: &Arc<Hub>) {
    if hub.chat.held() {
        return;
    }
    let chats: Vec<_> = hub.chat.open.lock().values().cloned().collect();
    for chat in chats {
        chat.with(hub, |inner, cx, out| {
            if inner.record.running.is_none()
                && !inner.record.paused
                && !inner.releasing
                && inner.goes_next(hub).is_some()
                && commands::may_start(hub, inner).is_ok()
            {
                inner.next(cx, out);
            }
        });
    }
}

/// The chats that have an engine, for `running_list`.
pub(crate) fn running(hub: &Hub) -> Vec<crate::running::Row> {
    let chats: Vec<_> = hub.chat.open.lock().values().cloned().collect();
    chats
        .into_iter()
        .filter_map(|chat| {
            // A chat that is stuck is not waited for.
            let inner = chat
                .inner
                .try_lock_for(std::time::Duration::from_millis(50))?;
            inner.engine.as_ref()?;
            let r = &inner.record;
            Some(crate::running::Row {
                pid: r.pid,
                view: serde_json::json!({
                    "kind": "chat", "id": r.conversation, "agent": r.agent, "cwd": r.cwd,
                    "project": crate::folders::project_of(&r.cwd), "title": r.title,
                    "session_id": r.session_id, "state": overview::status(&inner).word(),
                    "can_suspend": inner.resting(),
                }),
            })
        })
        .collect()
}

/// Every engine a keeper should hold and `held` does not list is given to it.
#[cfg(unix)]
pub(crate) fn park(hub: &Hub, k: &crate::keeper::Keeper, held: &[crate::keeper::Entry]) {
    let chats: Vec<_> = hub.chat.open.lock().values().cloned().collect();
    for chat in chats {
        if let Some(engine) = &chat.inner.lock().engine {
            engine.park(k, held);
        }
    }
}

/// Read what a hostd that is gone left running.
pub(crate) fn sweep(hub: &Arc<Hub>) {
    lifecycle::sweep(hub);
}

/// A successor's chats: no command until the old hostd has ended its turns (`released`), then what it left is settled.
/// Answers what fires after that.
#[cfg(unix)]
pub(crate) fn settle_after(
    hub: &Arc<Hub>,
    released: tokio::sync::oneshot::Receiver<()>,
) -> tokio::sync::oneshot::Receiver<()> {
    let (done, settled) = tokio::sync::oneshot::channel();
    hub.chat.hold(true);
    let hub = hub.clone();
    tokio::spawn(async move {
        let _ = released.await;
        if hub.lab.is_none() {
            lifecycle::sweep(&hub);
        }
        hub.chat.hold(false);
        let _ = done.send(());
    });
    settled
}

pub(crate) async fn end_all(hub: &Hub) {
    lifecycle::end_all(hub, false).await;
}

/// hostd hands over: the engines the keeper holds go on, for the successor to take.
#[cfg(unix)]
pub(crate) async fn leave_all(hub: &Hub) {
    lifecycle::end_all(hub, true).await;
}

/// Run a `chat_*` command of the connection `origin` names, its failure with the code and the next step.
pub(crate) async fn handle_coded(hub: &Arc<Hub>, cmd: Cmd, origin: &str) -> Result<Value, Failure> {
    // A crewmate is not the person: nothing of a project chat is its to read or drive.
    if origin.starts_with("crewmate:") {
        return Err(error::fail(
            error::FORBIDDEN,
            Value::Object(Map::new()),
            "",
            "a crewmate cannot use the project's chats",
        ));
    }
    if origin.starts_with("agent:") && for_a_person(&cmd) {
        return Err(error::fail(
            error::FORBIDDEN,
            Value::Object(Map::new()),
            "",
            "an agent cannot do this: it is the person's to decide",
        ));
    }
    // What a folder may run is for the person at this machine to say.
    if origin.starts_with("phone:") && matches!(cmd, Cmd::ChatTrust { .. }) {
        return Err(error::fail(
            error::FORBIDDEN,
            Value::Object(Map::new()),
            "atlas chat trust <dir>",
            "a folder is trusted on the machine it is on",
        ));
    }
    if hub.chat.held() {
        return Err(upgrading());
    }
    commands::run(hub, cmd, origin).await
}

/// [`handle_coded`] for the connection `conn`, which for `chat_delegate` is proved to be an agent or the person.
pub(crate) async fn handle_conn(hub: &Arc<Hub>, cmd: Cmd, conn: u64) -> Result<Value, Failure> {
    let origin = hub.chat.origin(conn, hub.origin_of(conn));
    let Cmd::ChatDelegate {
        agent,
        task,
        name,
        model,
        effort,
        worktree,
        client_id,
        conversation,
        role,
    } = cmd
    else {
        return handle_coded(hub, cmd, &origin).await;
    };
    let forbidden = |why: &str| {
        error::fail(
            error::FORBIDDEN,
            Value::Object(Map::new()),
            "atlas agent ls",
            why,
        )
    };
    if origin.starts_with("crewmate:") || origin.starts_with("phone:") {
        return Err(forbidden(
            "only an agent or the person here starts a helper",
        ));
    }
    if hub.chat.held() {
        return Err(upgrading());
    }
    let asker = match crate::mail::caller(hub, conn).await {
        crate::mail::Caller::Person => delegate::Asker::Person,
        crate::mail::Caller::Agent(a) => delegate::Asker::Agent(a),
        crate::mail::Caller::Unknown => {
            return Err(forbidden("Atlas cannot tell which agent this is"));
        }
    };
    let ask = delegate::Request {
        agent,
        task,
        name,
        model,
        effort,
        worktree,
        client_id,
        conversation,
        role,
    };
    delegate::start(hub, asker, ask).await
}

fn upgrading() -> Failure {
    error::fail(
        error::UPGRADING,
        Value::Object(Map::new()),
        "atlas chat list",
        "hostd is being upgraded or stopped: ask again in a moment",
    )
}

/// What the messages between agents (`crate::mail`) read of a chat. It changes nothing: what they do to one goes
/// through [`handle_coded`].
pub(crate) struct Facts {
    pub conversation: String,
    pub agent: String,
    pub cwd: PathBuf,
    pub running: bool,
    /// What it waits for a person for: `approval` or `question`.
    pub needs: Option<&'static str>,
    /// A terminal has the session.
    pub released: bool,
    pub mode: Option<String>,
    /// A running turn takes more words.
    pub steers: bool,
    /// How the message of the asked client id stands (`record::SendState`).
    pub sent: Option<&'static str>,
}

fn facts_of(hub: &Hub, record: &record::Record, client_id: Option<&str>) -> Facts {
    Facts {
        conversation: record.conversation.clone(),
        agent: record.agent.clone(),
        cwd: record.cwd.clone(),
        running: record.running.is_some(),
        needs: None,
        released: record.released,
        mode: record.mode.clone(),
        steers: adapter::of(&commands::home(hub), &record.agent)
            .is_some_and(|a| a.capabilities().steer),
        sent: client_id
            .and_then(|id| record.state_of(id))
            .map(record::SendState::name),
    }
}

/// Whether the card `ask` that waits in `conversation` is a question.
pub(crate) fn asks_a_question(hub: &Hub, conversation: &str, ask: &str) -> bool {
    let open = hub.chat.open.lock().get(conversation).cloned();
    open.is_some_and(|c| c.inner.lock().asks.get(ask).is_some_and(|a| a.question))
}

pub(crate) fn facts(hub: &Hub, conversation: &str, client_id: Option<&str>) -> Option<Facts> {
    let open = hub.chat.open.lock().get(conversation).cloned();
    match open {
        Some(chat) => {
            let inner = chat.inner.lock();
            let mut facts = facts_of(hub, &inner.record, client_id);
            facts.needs = overview::status(&inner).needs();
            Some(facts)
        }
        None => record::load(&hub.dir, conversation).map(|r| facts_of(hub, &r, client_id)),
    }
}

/// The chats that are open here, and the ones written to since `since` (ms).
pub(crate) fn known(hub: &Hub, since: u64) -> Vec<Facts> {
    let open: Vec<_> = hub.chat.open.lock().keys().cloned().collect();
    let mut out: Vec<Facts> = open.iter().filter_map(|c| facts(hub, c, None)).collect();
    // By the file's time first: an old chat's record is not read for a list it is not in.
    for entry in std::fs::read_dir(record::root(&hub.dir))
        .into_iter()
        .flatten()
        .flatten()
    {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let fresh = std::fs::metadata(entry.path().join("record.json"))
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|t| t.as_millis() >= u128::from(since));
        if fresh
            && !open.contains(&name)
            && let Some(f) = facts(hub, &name, None)
        {
            out.push(f);
        }
    }
    out
}

pub(crate) fn exists(hub: &Hub, conversation: &str) -> bool {
    hub.chat.open.lock().contains_key(conversation)
        || record::dir(&hub.dir, conversation).is_some_and(|d| d.join("record.json").exists())
}

/// What a channel reads of one of its members.
pub(crate) struct Who {
    pub agent: String,
    /// The name the person gave it.
    pub name: Option<String>,
    pub running: bool,
    pub released: bool,
    /// A card of its waits for the person.
    pub needs_person: bool,
}

pub(crate) fn who(hub: &Hub, conversation: &str) -> Option<Who> {
    let open = hub.chat.open.lock().get(conversation).cloned();
    let (record, needs_person) = match open {
        Some(chat) => {
            let inner = chat.inner.lock();
            (inner.record.clone(), inner.asking())
        }
        None => (record::load(&hub.dir, conversation)?, false),
    };
    Some(Who {
        name: record.profile.as_ref().and_then(|p| p.name.clone()),
        running: record.running.is_some(),
        released: record.released,
        agent: record.agent,
        needs_person,
    })
}

/// The turn that took the message `client_id`.
pub(crate) struct Turn {
    /// `done`, `failed` or `cancelled`; none while it runs.
    pub ended: Option<String>,
    /// The last words of the agent in it.
    pub text: String,
}

/// None while no turn has taken it. A chat whose turn a restart cut is read first, which says so in its thread.
pub(crate) fn turn_of(hub: &Arc<Hub>, conversation: &str, client_id: &str) -> Option<Turn> {
    if !hub.chat.open.lock().contains_key(conversation)
        && record::load(&hub.dir, conversation)
            .is_some_and(|r| r.running.is_some() || !r.queue.is_empty())
    {
        let _ = commands::chat(hub, conversation);
    }
    feed::turn_in(&record::dir(&hub.dir, conversation)?, client_id)
        .map(|(ended, text)| Turn { ended, text })
}

/// Take the message `client_id` back: out of the queue, or its turn stopped.
pub(crate) fn drop_message(hub: &Arc<Hub>, conversation: &str, client_id: &str) {
    let Ok(chat) = commands::chat(hub, conversation) else {
        return;
    };
    chat.with(hub, |inner, cx, out| {
        if inner.record.running.as_deref() == Some(client_id) {
            inner.stop(cx, Some("desktop"), out);
        } else if let Some(at) = inner
            .record
            .queue
            .iter()
            .position(|m| m.client_id == client_id)
        {
            inner.record.queue.remove(at);
            inner.queue_changed(cx.hub);
        }
        Ok::<_, Failure>(serde_json::json!({}))
    })
    .ok();
}

/// The engine processes of the open chats, to know which chat a command came from.
pub(crate) fn engines(hub: &Hub) -> Vec<(String, u32)> {
    let chats: Vec<_> = hub.chat.open.lock().values().cloned().collect();
    chats
        .iter()
        .filter_map(|c| {
            let inner = c.inner.lock();
            let pid = inner.engine.as_ref()?.pid?;
            Some((inner.record.conversation.clone(), pid))
        })
        .collect()
}

/// The last thing the engine of a chat said.
pub(crate) fn last_words(hub: &Arc<Hub>, conversation: &str) -> Option<String> {
    let chat = commands::chat(hub, conversation).ok()?;
    let words = chat.inner.lock().feed.words();
    words
        .into_iter()
        .rev()
        .find(|(person, _)| !person)
        .map(|(_, t)| t)
}
