//! Chats in `agents_overview` (`chats: true`), and what a change of one tells: the `agent_session` push, the phone's
//! notification and, for a helper, its parent.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::delegate::{self, Delegation};
use super::record::{self, Record};
use super::session::Inner;
use crate::agents::serve::row_id;
use crate::agents::{State, push};
use crate::protocol::PUSH_CHAT;
use crate::server::Hub;

/// An idle chat nobody wrote to for this long is not in the overview.
const LISTED_MS: u64 = 7 * 24 * 3_600_000;
const LISTED_MAX: usize = 60;
/// How long the overview waits for one busy chat before it reads the record instead.
const GLANCE: Duration = Duration::from_millis(200);

/// What an open chat does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    Idle,
    Working,
    /// A question of the engine waits for the person.
    Question,
    /// A call waits for the person's leave.
    Approval,
}

impl Status {
    /// As a list says it.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Question | Self::Approval => "waiting",
        }
    }

    fn state(self) -> State {
        match self {
            Self::Idle => State::Idle,
            Self::Working => State::Working,
            Self::Question => State::Waiting,
            Self::Approval => State::Blocked,
        }
    }

    pub(super) fn needs(self) -> Option<&'static str> {
        match self {
            Self::Approval => Some("approval"),
            Self::Question => Some("question"),
            _ => None,
        }
    }

    /// The turn of `record` runs, or one will without anybody doing anything.
    fn of_record(record: &Record) -> Self {
        if record.running.is_some() || (!record.queue.is_empty() && !record.paused) {
            Self::Working
        } else {
            Self::Idle
        }
    }
}

pub(super) fn status(inner: &Inner) -> Status {
    if inner.asks.values().any(|a| !a.question) {
        Status::Approval
    } else if !inner.asks.is_empty() {
        Status::Question
    } else {
        Status::of_record(&inner.record)
    }
}

/// What a change of is told to clients.
pub(super) fn signature(inner: &Inner) -> (u64, Status) {
    let r = &inner.record;
    let mut h = DefaultHasher::new();
    (r.queue.len(), &r.title, &r.agent, r.released, &r.last).hash(&mut h);
    inner.background.len().hash(&mut h);
    if let Some(p) = &r.profile {
        p.wire().to_string().hash(&mut h);
    }
    if let Some(d) = &r.delegation {
        (d.ends, &d.limit).hash(&mut h);
    }
    (h.finish(), status(inner))
}

/// Tell what changed in this chat since the last time. Called with the chat locked: nothing here waits for another.
pub(super) fn notice(hub: &Arc<Hub>, inner: &mut Inner) {
    let (sig, status) = signature(inner);
    if inner.shown == (sig, status) {
        return;
    }
    let was = std::mem::replace(&mut inner.shown, (sig, status)).1;
    let conversation = inner.record.conversation.clone();
    changed(hub, &conversation, &format!("{sig:x}-{status:?}"));
    if was != status {
        notify(hub, inner, status);
    }
    if inner.record.delegation.is_some() {
        delegate::settle_soon(hub, conversation);
    }
}

/// The push that says a chat's row changed.
pub(super) fn changed(hub: &Hub, conversation: &str, rev: &str) {
    // No `id`: on this wire a line with one is a reply.
    let ev = json!({"ev": "agent_session", "conversation": conversation, "rev": rev});
    hub.broadcast_cap(PUSH_CHAT, ev.to_string());
}

/// The phone notification of a chat that finished or needs the person, under the rules of a terminal's.
fn notify(hub: &Hub, inner: &Inner, status: Status) {
    let Some(send) = hub.chat.push.get() else {
        return;
    };
    let pane = format!("chat:{}", inner.record.conversation);
    let Some(kind) = hub
        .chat
        .tracker
        .lock()
        .on_status(&pane, status.state(), feed_now())
    else {
        return;
    };
    // A helper's end is its parent's news, not the person's.
    if kind == push::KIND_DONE && inner.record.delegation.is_some() {
        return;
    }
    let tokens = push::audience(&hub.crew.push_tokens.lock(), &hub.mobile.live_node_ids());
    if tokens.is_empty() {
        return;
    }
    let name = inner
        .record
        .profile
        .as_ref()
        .and_then(|p| p.name.as_deref());
    let title = push::title_for(
        name.unwrap_or(&inner.record.agent),
        Some(&inner.record.cwd.to_string_lossy()),
    );
    (send.0)(tokens, push::PushMsg { kind, pane, title });
}

fn feed_now() -> u64 {
    super::feed::now().as_millis() as u64
}

/// One chat as the overview reads it.
struct Seen {
    record: Record,
    status: Status,
    /// Helpers of the engine's own that still run.
    native: usize,
}

fn see(hub: &Hub) -> Vec<Seen> {
    let open: HashMap<_, _> = hub.chat.open.lock().clone();
    let since = std::time::SystemTime::now() - Duration::from_millis(LISTED_MS);
    let mut out = Vec::new();
    for entry in std::fs::read_dir(record::root(&hub.dir))
        .into_iter()
        .flatten()
        .flatten()
    {
        let Ok(conversation) = entry.file_name().into_string() else {
            continue;
        };
        if let Some(inner) = open
            .get(&conversation)
            .and_then(|c| c.inner.try_lock_for(GLANCE))
        {
            out.push(Seen {
                status: status(&inner),
                native: inner.background.len(),
                record: inner.record.clone(),
            });
            continue;
        }
        let fresh = std::fs::metadata(entry.path().join("record.json"))
            .and_then(|m| m.modified())
            .is_ok_and(|t| t >= since);
        if let Some(record) = (fresh || open.contains_key(&conversation))
            .then(|| record::load(&hub.dir, &conversation))
            .flatten()
        {
            out.push(Seen {
                status: Status::of_record(&record),
                native: 0,
                record,
            });
        }
    }
    out
}

/// Whether the overview lists it: something waits, or it was used lately and is not a chat nobody wrote in.
fn matters(seen: &Seen, now: u64) -> bool {
    let r = &seen.record;
    let used = r.title.is_some() || !r.ledger.is_empty() || r.resumable;
    seen.status != Status::Idle
        || !r.queue.is_empty()
        || (used && now.saturating_sub(r.updated_ms) < LISTED_MS)
}

/// The `[running, waiting, done, failed]` of the helpers delegated by `parent` (a session key).
fn delegated(all: &[Seen], parent: &str) -> [usize; 4] {
    let mut n = [0; 4];
    for s in all {
        let Some(d) = s.record.delegation.as_ref().filter(|d| d.parent == parent) else {
            continue;
        };
        match s.status {
            Status::Working => n[0] += 1,
            Status::Question | Status::Approval => n[1] += 1,
            Status::Idle => match d.outcome.as_deref() {
                Some("failed") => n[3] += 1,
                Some(_) => n[2] += 1,
                None => {}
            },
        }
    }
    n
}

fn add_subs(row: &mut Value, n: [usize; 4]) {
    for (key, more) in ["running", "waiting", "done", "failed"].into_iter().zip(n) {
        let have = row["subs"][key].as_u64().unwrap_or(0);
        row["subs"][key] = json!(have + more as u64);
    }
}

fn with_look(row: &mut Value, record: &Record) {
    if let Some(p) = &record.profile {
        let wire = p.wire();
        if let Some(look) = wire.get("look") {
            row["look"] = look.clone();
        }
        row["profile"] = wire;
    }
}

fn parent_of(row: &mut Value, d: Option<&Delegation>) {
    if let Some(d) = d {
        row["parent"] = row_id(&d.parent).into();
    }
}

/// Today's overview (`reply`, of the terminals) with the chats of this host, each row named and with an id.
/// A chat whose session a terminal holds is that terminal's row.
pub(crate) fn merge(hub: &Hub, mut reply: Value, rev: Option<&str>) -> Value {
    let all = see(hub);
    let mut rows = match reply["agents"].take() {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    };
    let mut held = Vec::new();
    let mut named: Vec<(String, PathBuf, String)> = Vec::new();
    for row in &mut rows {
        let pane = row["pane"].as_str().unwrap_or_default().to_string();
        let engine = row["agent"].as_str().unwrap_or_default().to_string();
        let status = hub.agents.status_of(&pane);
        let session = status.as_ref().and_then(|s| s.session_id.clone());
        let cwd = status
            .and_then(|s| s.work_dir.or(s.cwd))
            .unwrap_or_default();
        let key = crate::mail::pane_key(&pane, &engine);
        row["id"] = pane.into();
        row["kind"] = "terminal".into();
        add_subs(row, delegated(&all, &key));
        if let Some(chat) = all.iter().find(|s| {
            session.is_some() && s.record.agent == engine && s.record.session_id == session
        }) {
            held.push(chat.record.conversation.clone());
            row["conversation"] = chat.record.conversation.clone().into();
            parent_of(row, chat.record.delegation.as_ref());
            with_look(row, &chat.record);
        }
        named.push((key, cwd.into(), engine));
    }
    let now = feed_now();
    let mut chats: Vec<&Seen> = all
        .iter()
        .filter(|s| !held.contains(&s.record.conversation) && matters(s, now))
        .collect();
    chats.sort_by_key(|s| std::cmp::Reverse(s.record.updated_ms));
    chats.truncate(LISTED_MAX);
    let mut places: HashMap<PathBuf, (Option<String>, Option<String>)> = HashMap::new();
    for s in chats {
        let r = &s.record;
        let key = crate::mail::chat_key(&r.conversation);
        let (project, worktree) = places
            .entry(r.cwd.clone())
            .or_insert_with(|| crate::agents::serve::place_of(&r.cwd.to_string_lossy()))
            .clone();
        let mut row = json!({
            "id": key, "kind": "chat", "conversation": r.conversation, "agent": r.agent,
            "title": r.title, "project": project, "worktree": worktree, "state": s.status.state(),
            "since_ms": r.updated_ms, "model": r.model, "now": null,
            "last": r.last.as_deref().map(|t| t.trim().chars().take(200).collect::<String>()),
            "needs": s.status.needs(), "queued": r.queue.len(),
            "subs": {"running": s.native, "waiting": 0, "done": 0, "failed": 0},
        });
        add_subs(&mut row, delegated(&all, &key));
        parent_of(&mut row, r.delegation.as_ref());
        with_look(&mut row, r);
        named.push((key, r.cwd.clone(), r.agent.clone()));
        rows.push(row);
    }
    for (row, name) in rows.iter_mut().zip(crate::mail::names(hub, &named)) {
        row["name"] = name.into();
    }
    let mut h = DefaultHasher::new();
    let rows = Value::Array(rows);
    rows.to_string().hash(&mut h);
    let stamp = format!("{:x}", h.finish());
    if rev == Some(stamp.as_str()) {
        return json!({"unchanged": true, "rev": stamp});
    }
    json!({"rev": stamp, "agents": rows})
}
