//! One agent's helper of any engine (`chat_delegate`): a chat of its own whose parent is the agent that asked. The
//! parent's thread shows it as one `child` event that follows it, and its result is written to the parent once, as
//! mail, which a restart of hostd does not lose.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::commands::{self, Answered, chat};
use super::driver::{BYPASS, EDITS, MANUAL, Outcome};
use super::error::{self, fail};
use super::opening;
use super::overview::{self, Status};
use super::record::{self, Record};
use super::session::Inner;
use crate::engine_events::{ChildKind, ItemState, RunEvent};
use crate::mail::Agent;
use crate::server::Hub;

/// A helper's helper's helper is the last.
const DEPTH_MAX: u8 = 3;
/// The most helpers of one agent that may be at work at once.
const LIVE_MAX: usize = 8;

/// The most of the engine's last words a record keeps, in bytes.
const LAST_MAX: usize = 6000;

fn clip_last(text: &str) -> &str {
    let mut at = text.len().min(LAST_MAX);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    &text[..at]
}

impl Inner {
    /// What the record keeps of an event: the engine's last words, and the provider limit a helper waits out.
    pub(super) fn hears(&mut self, event: &RunEvent) {
        match event {
            RunEvent::Message {
                parent: None, text, ..
            } => self.record.last = Some(clip_last(text).into()),
            RunEvent::Retrying {
                why,
                delay_ms,
                resets_at,
                ..
            } => {
                if let Some(d) = &mut self.record.delegation {
                    d.limit_long =
                        why == "usage_limit" || resets_at.is_some() || *delay_ms >= LONG_WAIT_MS;
                    d.limit = Some(why.clone());
                }
                return;
            }
            RunEvent::Phase { .. } => return,
            _ => {}
        }
        if let Some(d) = &mut self.record.delegation {
            d.limit = None;
        }
    }
}

/// A provider wait of this long is news to the agent that asked; a shorter one passes by itself.
const LONG_WAIT_MS: u64 = 60_000;

/// What makes a chat a helper.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Delegation {
    /// The session that asked: `chat:<conversation>` or `pane:<pane>:<engine>`.
    pub parent: String,
    pub client_id: String,
    pub brief: String,
    pub depth: u8,
    /// What the parent could do without asking when it asked: 0 asks, 1 edits, 2 everything.
    pub cap: u8,
    /// How many turns of the helper have ended, and how many of them the parent heard of.
    #[serde(default)]
    pub ends: u32,
    #[serde(default)]
    reported: u32,
    /// The parent owes nothing: it has the result of what it asked for, and later turns are the person's own talk with
    /// the helper. Words of the parent open it again ([`asked`]).
    #[serde(default)]
    delivered: bool,
    /// A helper of this one reported when this many of its turns had ended: its own result waits for a turn after that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    awaits: Option<u32>,
    /// How the last turn ended: `done`, `failed` or `cancelled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    why: Option<String>,
    /// The provider limit it waits out now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    /// That wait is long (a usage limit, a reset time, a minute or more): the parent's model is told, once a turn.
    #[serde(default)]
    limit_long: bool,
    /// The turn whose long wait the parent was told of.
    #[serde(default)]
    warned: u32,
    /// The last state the parent's thread was given.
    #[serde(default)]
    told: String,
}

impl Delegation {
    pub(super) fn ended(&mut self, outcome: &Outcome) {
        let (word, why) = match outcome {
            Outcome::Done => ("done", None),
            Outcome::Stopped => ("cancelled", None),
            Outcome::Failed(why) => ("failed", Some(why.clone())),
        };
        self.ends += 1;
        self.outcome = Some(word.into());
        self.why = why;
        self.limit = None;
    }
}

fn refused(code: &'static str, args: Value, why: &str) -> atlas_core::progress::Failure {
    fail(code, args, "atlas agent ls", why.to_string())
}

/// Who asks: a proven agent, or the person, who then says for which chat.
pub(super) enum Asker {
    Agent(Agent),
    Person,
}

#[derive(Debug, Default)]
pub(super) struct Request {
    pub agent: String,
    pub task: String,
    pub name: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub worktree: bool,
    pub client_id: String,
    pub conversation: Option<String>,
    pub role: Option<String>,
}

struct Parent {
    key: String,
    /// The name the other agents know it by.
    name: String,
    cwd: PathBuf,
    level: u8,
    depth: u8,
}

fn parent_of(
    hub: &Arc<Hub>,
    asker: Asker,
    conversation: Option<String>,
) -> Result<Parent, atlas_core::progress::Failure> {
    let conversation = match &asker {
        Asker::Agent(a) => a.key.strip_prefix("chat:").map(str::to_string),
        Asker::Person => Some(conversation.ok_or_else(|| {
            refused(
                error::FORBIDDEN,
                json!({}),
                "say which chat the helper is for (conversation)",
            )
        })?),
    };
    if let Some(conversation) = conversation {
        let chat = chat(hub, &conversation)?;
        let (cwd, agent, level, depth) = {
            let inner = chat.inner.lock();
            let r = &inner.record;
            (
                r.cwd.clone(),
                r.agent.clone(),
                crate::mail::level(&r.agent, r.mode.as_deref(), &[]),
                r.delegation.as_ref().map_or(0, |d| d.depth),
            )
        };
        let key = crate::mail::chat_key(&conversation);
        // The mail reads the chats to name them: never under the lock of one.
        let name = crate::mail::names(hub, &[(key.clone(), cwd.clone(), agent)])
            .pop()
            .unwrap_or_default();
        return Ok(Parent {
            key,
            name,
            cwd,
            level,
            depth,
        });
    }
    let Asker::Agent(agent) = asker else {
        unreachable!("a person names a chat");
    };
    let (level, cwd) = crate::mail::standing(hub, &agent).ok_or_else(|| {
        refused(
            error::FORBIDDEN,
            json!({}),
            "Atlas cannot tell which agent this is",
        )
    })?;
    let engine = agent.key.rsplit(':').next().unwrap_or_default().to_string();
    let name = crate::mail::names(hub, &[(agent.key.clone(), cwd.clone(), engine)])
        .pop()
        .unwrap_or_default();
    Ok(Parent {
        key: agent.key,
        name,
        cwd,
        level,
        depth: 0,
    })
}

/// The mode of a helper that may do at most `cap`. Never left to the engine's own settings when that could be more.
fn mode_for(engine: &str, cap: u8) -> &'static str {
    match cap {
        2 => BYPASS,
        1 if matches!(engine, "claude" | "opencode" | "omp") => EDITS,
        _ => MANUAL,
    }
}

/// The most uncommitted files an answer names.
const LEFT_MAX: usize = 20;

/// A new worktree of the repository `cwd` is in, which Atlas gets to know if it does not, and the files changed there
/// and not committed: the worktree does not have them.
async fn new_worktree(
    hub: &Hub,
    cwd: &Path,
) -> Result<(PathBuf, Vec<String>), atlas_core::progress::Failure> {
    let dir = hub.data_dir();
    let bad = |why: String| refused(error::BAD_FOLDER, json!({ "cwd": cwd }), &why);
    let Some(root) = crate::agents::place::checkout(cwd) else {
        return Err(bad(
            "this folder is not in a git repository: start the helper without a worktree".into(),
        ));
    };
    let main = crate::agents::place::main_checkout(&root).unwrap_or_else(|| root.clone());
    let project = atlas_work::worktrees::repo::register(dir, &main).map_err(bad)?;
    let mut git = tokio::process::Command::new("git");
    atlas_core::sys::CommandExt::no_window(&mut git)
        .args(["--no-optional-locks", "status", "--porcelain", "-z"])
        .current_dir(&root);
    let status = git.output().await.map_err(|e| bad(e.to_string()))?;
    let left = String::from_utf8_lossy(&status.stdout)
        .split('\0')
        .filter_map(|l| l.get(3..))
        .take(LEFT_MAX)
        .map(String::from)
        .collect();
    let made = atlas_work::worktrees::local::create(
        dir,
        &project.id,
        atlas_work::worktrees::local::CreateReq::default(),
    )
    .await
    .map_err(bad)?;
    let path = made["path"]
        .as_str()
        .or_else(|| made["worktree"]["path"].as_str())
        .ok_or_else(|| bad("the worktree was made without a folder".into()))?;
    Ok((path.into(), left))
}

/// The agent `parent` wrote to its helper `conversation`: how what it asked ends is reported again.
pub(crate) fn asked(hub: &Arc<Hub>, parent: &str, conversation: &str) {
    let Ok(helper) = chat(hub, conversation) else {
        return;
    };
    helper.with(hub, |inner, cx, _| {
        if let Some(d) = &mut inner.record.delegation
            && d.parent == parent
            && d.delivered
        {
            d.delivered = false;
            // What ended before these words is not their answer.
            d.reported = d.ends;
            inner.save(cx.hub);
        }
    });
}

/// The helper `conversation` answered a question of its parent with a reply: that is the report of it.
pub(crate) fn answered(hub: &Hub, parent: &str, conversation: &str) {
    // It answers from a turn of its own: the chat is open.
    let Some(helper) = hub.chat.open.lock().get(conversation).cloned() else {
        return;
    };
    let mut inner = helper.inner.lock();
    if let Some(d) = &mut inner.record.delegation
        && d.parent == parent
    {
        d.delivered = true;
        inner.save(hub);
    }
}

/// Whether one of `a` and `b` (session keys) is the helper of the other.
pub(crate) fn paired(hub: &Hub, a: &str, b: &str) -> bool {
    let of = |helper: &str, parent: &str| {
        helper
            .strip_prefix("chat:")
            .and_then(|c| record::load(&hub.dir, c))
            .and_then(|r| r.delegation)
            .is_some_and(|d| d.parent == parent)
    };
    of(a, b) || of(b, a)
}

/// Whether a helper of `key` works or has something to say: what `key` ends with is not its result yet.
fn waits_for_helpers(hub: &Hub, key: &str) -> bool {
    record::all(&hub.dir).iter().any(|r| {
        r.delegation.as_ref().is_some_and(|d| {
            d.parent == key
                && (r.running.is_some()
                    || (!r.queue.is_empty() && !r.paused)
                    || (d.ends > d.reported && !d.delivered))
        })
    })
}

/// `parent` was just written a result of a helper: its own waits for a turn that ends after this.
fn heard(hub: &Arc<Hub>, parent: &str) {
    let Some(Ok(parent)) = parent.strip_prefix("chat:").map(|c| chat(hub, c)) else {
        return;
    };
    parent.with(hub, |inner, cx, _| {
        if let Some(d) = &mut inner.record.delegation {
            d.awaits = Some(d.ends);
            inner.save(cx.hub);
        }
    });
}

/// What the role of `ask` says and the caller left open; the most the helper may do without asking.
fn by_role(
    parent: &Parent,
    ask: &mut Request,
) -> Result<(Option<super::roles::Role>, u8), atlas_core::progress::Failure> {
    let role = ask
        .role
        .as_deref()
        .map(|name| super::roles::load(&parent.cwd, name))
        .transpose()
        .map_err(|why| refused(error::UNSUPPORTED, json!({}), &why))?;
    // What the caller says wins; the role only lowers what the helper may do.
    let mut level = parent.level;
    if let Some(role) = &role {
        if ask.agent.is_empty() {
            ask.agent = role.engine.clone().unwrap_or_default();
        }
        ask.model = ask.model.take().or_else(|| role.model.clone());
        ask.effort = ask.effort.take().or_else(|| role.effort.clone());
        if let Some(mode) = role.chat_mode() {
            level = level.min(crate::mail::level(&ask.agent, Some(mode), &[]));
        }
    }
    if ask.agent.is_empty() {
        return Err(refused(
            error::UNSUPPORTED,
            json!({}),
            "say which engine: claude, codex, omp or opencode (or an `engine:` line in the role)",
        ));
    }
    Ok((role, level))
}

/// May `parent`, with the helpers it has, start one more?
fn room(parent: &Parent, mine: &[Record]) -> Result<(), atlas_core::progress::Failure> {
    if parent.depth >= DEPTH_MAX {
        return Err(refused(
            error::HELPER_LIMIT,
            json!({"what": "depth", "max": DEPTH_MAX}),
            "a helper of a helper of a helper starts no more",
        ));
    }
    if mine.iter().filter(|r| r.running.is_some()).count() >= LIVE_MAX {
        return Err(refused(
            error::HELPER_LIMIT,
            json!({"what": "live", "max": LIVE_MAX}),
            "this agent has as many helpers at work as it may: wait for one, or stop one",
        ));
    }
    Ok(())
}

/// `chat_delegate`.
pub(super) async fn start(hub: &Arc<Hub>, asker: Asker, ask: Request) -> Answered {
    commands::check_message(&ask.client_id, &ask.task, 0)?;
    let parent = parent_of(hub, asker, ask.conversation.clone())?;
    let mut ask = ask;
    let (role, level) = by_role(&parent, &mut ask)?;
    let _one = hub.chat.delegating.lock().await;
    let mine: Vec<Record> = record::all(&hub.dir)
        .into_iter()
        .filter(|r| {
            r.delegation
                .as_ref()
                .is_some_and(|d| d.parent == parent.key)
        })
        .collect();
    let answer = |conversation: &str, cwd: &Path, agent: &str| {
        let key = crate::mail::chat_key(conversation);
        let name = crate::mail::names(hub, &[(key.clone(), cwd.to_path_buf(), agent.to_string())])
            .pop()
            .unwrap_or_default();
        json!({"id": key, "conversation": conversation, "name": name})
    };
    // Asked twice, started once.
    if let Some(r) = mine.iter().find(|r| {
        r.delegation
            .as_ref()
            .is_some_and(|d| d.client_id == ask.client_id)
    }) {
        return Ok(answer(&r.conversation, &r.cwd, &r.agent));
    }
    room(&parent, &mine)?;
    commands::startable(hub, &ask.agent)?;
    let (cwd, left) = if ask.worktree {
        new_worktree(hub, &parent.cwd).await?
    } else {
        (parent.cwd.clone(), Vec::new())
    };
    let conversation = opening::create(
        hub,
        Some(ask.agent.clone()),
        Some(cwd.clone()),
        None,
        "agent:delegate",
    )?;
    let name = ask.name.as_deref().map(str::trim).filter(|n| !n.is_empty());
    let instructions = role
        .as_ref()
        .map(|r| r.instructions.as_str())
        .filter(|i| !i.is_empty());
    if name.is_some() || instructions.is_some() {
        let (name, instructions) = (name.map(Into::into), instructions.map(Into::into));
        super::profile::set(hub, &conversation, name, None, instructions)
            .inspect_err(|_| record::remove(&hub.dir, &conversation))?;
    }
    let helper = chat(hub, &conversation)?;
    let sent = helper.with(hub, |inner, cx, out| {
        inner.record.mode = Some(mode_for(&ask.agent, level).into());
        if ask.model.is_some() {
            inner.record.model = ask.model.clone();
            inner.record.effort = None;
        }
        if ask.effort.is_some() {
            inner.record.effort = ask.effort.clone();
        }
        inner.record.delegation = Some(Delegation {
            parent: parent.key.clone(),
            client_id: ask.client_id.clone(),
            brief: ask.task.clone(),
            depth: parent.depth + 1,
            cap: level,
            ..Delegation::default()
        });
        commands::may_start(cx.hub, inner)?;
        let message = super::driver::Message {
            client_id: ask.client_id.clone(),
            text: ask.task.clone(),
            images: Vec::new(),
            about: None,
            shown: Some(Box::new(super::origin::Shown {
                text: ask.task.clone(),
                from: Some(super::origin::From::new(
                    super::origin::Role::Parent,
                    &parent.name,
                )),
            })),
        };
        inner.start_turn(cx, message, out)
    });
    if let Err(failure) = sent {
        hub.chat.open.lock().remove(&conversation);
        record::remove(&hub.dir, &conversation);
        return Err(failure);
    }
    let mut made = answer(&conversation, &cwd, &ask.agent);
    if !left.is_empty() {
        made["uncommitted"] = left.into();
    }
    Ok(made)
}

/// Report what changed of the helper `conversation` to its parent, soon: the caller may hold the chat.
pub(super) fn settle_soon(hub: &Arc<Hub>, conversation: String) {
    let hub = hub.clone();
    tokio::spawn(async move { settle(&hub, &conversation).await });
}

fn snapshot(hub: &Arc<Hub>, conversation: &str) -> Option<(Record, Status)> {
    let chat = chat(hub, conversation).ok()?;
    let inner = chat.inner.lock();
    Some((inner.record.clone(), overview::status(&inner)))
}

/// The helper as one line of its parent's thread.
fn show(
    hub: &Arc<Hub>,
    record: &Record,
    d: &Delegation,
    name: &str,
    (state, result): (ItemState, Option<String>),
) {
    let parent = d.parent.strip_prefix("chat:");
    let Some(parent) = parent.and_then(|c| chat(hub, c).ok()) else {
        return;
    };
    let brief = d.brief.chars().take(crate::engine_events::MAX_BRIEF);
    let event = RunEvent::Child {
        id: record.conversation.clone(),
        parent: None,
        kind: ChildKind::Delegation,
        name: name.to_string(),
        title: record.title.clone(),
        brief: Some(brief.collect()),
        agent: Some(record.agent.clone()),
        task: None,
        state,
        result,
    };
    let extra = Map::from_iter([("chat".to_string(), record.conversation.clone().into())]);
    parent.with(hub, |inner, cx, _| inner.emit(cx.hub, event, extra));
}

/// What the parent is written when a turn of its helper ends.
fn words(name: &str, agent: &str, state: ItemState, result: Option<&str>) -> String {
    match state {
        ItemState::Done => format!(
            "Your helper {name} ({agent}) finished.\n\n{}",
            result.unwrap_or("(it said nothing)")
        ),
        ItemState::Failed => format!(
            "Your helper {name} ({agent}) failed: {}",
            result.unwrap_or("no reason was given")
        ),
        ItemState::Waiting => format!(
            "Your helper {name} ({agent}) is waiting at its provider's limit ({}). It goes on by itself; stop it if you \
             cannot wait.",
            result.unwrap_or("no reason was given")
        ),
        _ => format!("Your helper {name} ({agent}) was stopped."),
    }
}

fn waits_for_person(name: &str, agent: &str, status: Status) -> String {
    let what = if status == Status::Approval {
        "a permission"
    } else {
        "an answer"
    };
    format!(
        "Your helper {name} ({agent}) is waiting for {what} from your person, who gives it in Atlas. Tell them; do not \
         wait in a loop."
    )
}

/// Tell the parent what its helper `conversation` is doing, and once a turn of it ends, how it ended.
pub(super) async fn settle(hub: &Arc<Hub>, conversation: &str) {
    // A hostd that hands over or takes over tells nothing: one of the two owns the mail.
    if hub.chat.held() {
        return;
    }
    let _one = hub.chat.delegating.lock().await;
    let Some((record, status)) = snapshot(hub, conversation) else {
        return;
    };
    let Some(d) = record.delegation.clone() else {
        return;
    };
    let key = crate::mail::chat_key(conversation);
    // A lead that says it waits for its workers has no result yet.
    let held = status == Status::Idle
        && d.outcome.as_deref() == Some("done")
        && (d.awaits.is_some_and(|at| d.ends <= at) || waits_for_helpers(hub, &key));
    let state = match status {
        _ if held => ItemState::Running,
        Status::Approval | Status::Question => ItemState::Waiting,
        Status::Working if d.limit.is_some() => ItemState::Waiting,
        Status::Working => ItemState::Running,
        Status::Idle => match d.outcome.as_deref() {
            Some("done") => ItemState::Done,
            Some("failed") => ItemState::Failed,
            Some(_) => ItemState::Cancelled,
            None => return,
        },
    };
    let ended = matches!(
        state,
        ItemState::Done | ItemState::Failed | ItemState::Cancelled
    );
    let result = match state {
        ItemState::Done => record.last.clone(),
        ItemState::Failed => d.why.clone(),
        ItemState::Waiting => match status {
            Status::Approval => Some("permission".into()),
            Status::Question => Some("answer".into()),
            _ => d.limit.clone(),
        },
        _ => None,
    };
    let name = crate::mail::names(
        hub,
        &[(key.clone(), record.cwd.clone(), record.agent.clone())],
    )
    .pop()
    .unwrap_or_default();
    let told = format!("{state:?}:{}", result.as_deref().unwrap_or_default());
    let news = d.told != told;
    if news {
        show(hub, &record, &d, &name, (state, result.clone()));
    }
    let report = ended && d.ends > d.reported && !d.delivered;
    let person = matches!(status, Status::Approval | Status::Question);
    let warn = state == ItemState::Waiting
        && (person || d.limit.is_some() && d.limit_long)
        && d.warned <= d.ends;
    if report || warn {
        let text = if warn && person {
            waits_for_person(&name, &record.agent, status)
        } else {
            words(&name, &record.agent, state, result.as_deref())
        };
        let waits = if warn { "-waiting" } else { "" };
        let id = format!("delegate-{conversation}-{}{waits}", d.ends);
        if let Err(e) = crate::mail::report(hub, (key, name), &d.parent, &id, &text) {
            // i18n-ignore: log
            eprintln!("atlas chat {conversation}: cannot report to the parent: {e}");
            return;
        }
        heard(hub, &d.parent);
    }
    if !news && !report && !warn {
        return;
    }
    if let Ok(helper) = chat(hub, conversation) {
        helper.with(hub, |inner, cx, _| {
            if let Some(now) = &mut inner.record.delegation {
                now.told = told;
                if warn {
                    now.warned = d.ends + 1;
                }
                if report {
                    now.reported = d.ends;
                    now.delivered = state == ItemState::Done;
                }
                inner.save(cx.hub);
            }
        });
    }
}

/// The helpers of the session `key`, and theirs.
fn helpers(all: &[Record], key: &str) -> Vec<String> {
    let mut parents = vec![key.to_string()];
    let mut out = Vec::new();
    while let Some(parent) = parents.pop() {
        for r in all {
            if r.delegation.as_ref().is_some_and(|d| d.parent == parent)
                && !out.contains(&r.conversation)
            {
                out.push(r.conversation.clone());
                parents.push(crate::mail::chat_key(&r.conversation));
            }
        }
    }
    out
}

/// The parent was stopped: its helpers at work are too, and say nothing back, which would start it again.
pub(super) fn stop_helpers(hub: &Arc<Hub>, conversation: &str, by: &str) {
    let key = crate::mail::chat_key(conversation);
    for id in helpers(&record::all(&hub.dir), &key) {
        stop_quietly(hub, &id, by, true);
    }
}

/// Stop the turn of `conversation` and keep what waits; `unsaid`: its parent is not told of this end. Whether there was
/// anything to stop.
fn stop_quietly(hub: &Arc<Hub>, conversation: &str, by: &str, unsaid: bool) -> bool {
    let Ok(chat) = chat(hub, conversation) else {
        return false;
    };
    chat.with(hub, |inner, cx, out| {
        if inner.record.running.is_none() && inner.record.queue.is_empty() {
            return false;
        }
        inner.record.paused = !inner.record.queue.is_empty();
        if unsaid && let Some(d) = &mut inner.record.delegation {
            // Its next end is the one this stop makes.
            d.reported = d.ends + 1;
        }
        inner.stop(cx, Some(by), out);
        inner.save(cx.hub);
        true
    })
}

/// Whether `conversation` is a helper of the session `key`, or of one of its helpers.
pub(crate) fn descends(hub: &Hub, key: &str, conversation: &str) -> bool {
    helpers(&record::all(&hub.dir), key)
        .iter()
        .any(|c| c == conversation)
}

/// `atlas agent stop` of a chat and of its helpers. An agent that stops its helper is not told what it did.
pub(crate) fn stop_one(hub: &Arc<Hub>, conversation: &str, by_agent: bool) -> bool {
    let by = if by_agent { "agent:stop" } else { "desktop" };
    stop_helpers(hub, conversation, by);
    stop_quietly(hub, conversation, by, by_agent)
}

/// The helpers a hostd that is gone left unreported.
pub(super) fn sweep(hub: &Arc<Hub>, all: &[Record]) {
    for r in all {
        if r.delegation
            .as_ref()
            .is_some_and(|d| d.ends > d.reported && !d.delivered)
        {
            settle_soon(hub, r.conversation.clone());
        }
    }
}
