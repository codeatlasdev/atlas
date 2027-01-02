//! The server's half of "my crew sees what I do on this computer" (`my_work`): the person's computer says, over the
//! connection it opened, what its agents do and what it wrote; the answer is what waits for them. The state is kept in
//! memory only. A server with other members keeps and shows nothing: what a crewmate is told of these agents could reach
//! them through its task.

use std::sync::Arc;

use atlas_core::heavy::now_ms;
use atlas_core::progress::Failure;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::crewmates;
use super::directory::{Far, Row};
use super::send::{Sender, put};
use super::store::{Message, Party, State, Store};
use super::{Put, update};
use crate::server::Hub;

/// The capability of a server that takes `my_work`.
pub const CAP: &str = "my_work";

/// A computer that did not call for this long (two and a half idle pauses) is off, though its connection was not seen to
/// drop.
const QUIET_MS: u64 = 150_000;
/// How long the last state of a computer that is off is kept.
const KEPT_MS: u64 = 24 * 3_600_000;
/// The most entries one computer publishes.
const AGENTS: usize = 100;

/// What an end of a message on the other side is keyed by.
pub(super) const PREFIX: &str = "mywork:";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Computer {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

/// An agent of the person's computer: what a crewmate is told of one here, and the projects it works in.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub worktree: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub since: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub projects: Vec<String>,
}

/// How a message from the other side stands there.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Receipt {
    /// The message's id on the side that wrote it.
    pub id: String,
    pub state: String,
    #[serde(default)]
    pub why: Option<String>,
}

/// A message on its way to the other side.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Carried {
    pub id: String,
    /// The name of the agent or crewmate that wrote it; [`super::PERSON`] for the person.
    pub from: String,
    /// The id of the crewmate that wrote it, or that it is for. Empty otherwise.
    #[serde(default)]
    pub mate: String,
    /// The name of the agent it is for.
    #[serde(default)]
    pub to: String,
    pub text: String,
    #[serde(default)]
    pub ask: bool,
    /// The receiver's own id of the message this answers.
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Work {
    pub computer: Computer,
    #[serde(default)]
    pub agents: Vec<Entry>,
    #[serde(default)]
    pub mail: Vec<Carried>,
    #[serde(default)]
    pub receipts: Vec<Receipt>,
}

/// A crewmate of the server, as the computer lists it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Mate {
    pub id: String,
    pub name: String,
    pub engine: String,
    pub state: String,
    pub title: String,
    pub level: u8,
    pub projects: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Answer {
    pub accepting: bool,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub projects: Vec<String>,
    #[serde(default)]
    pub crewmates: Vec<Mate>,
    #[serde(default)]
    pub mail: Vec<Carried>,
    #[serde(default)]
    pub receipts: Vec<Receipt>,
}

/// What the server last heard of one computer.
pub(super) struct Heard {
    computer: Computer,
    agents: Vec<Entry>,
    conn: Option<u64>,
    at: u64,
    off_since: Option<u64>,
}

impl Heard {
    fn off(&self, now: u64) -> Option<u64> {
        self.off_since
            .or_else(|| (now.saturating_sub(self.at) > QUIET_MS).then_some(self.at))
    }
}

/// The connection `conn` is gone: what came over it is off from now.
pub(super) fn gone(hub: &super::Mail, conn: u64) {
    for heard in hub.far.lock().values_mut() {
        if heard.conn == Some(conn) {
            heard.conn = None;
            heard.off_since = Some(now_ms());
        }
    }
}

fn state_of(entry: &Entry, off: bool) -> &'static str {
    if off {
        return "off";
    }
    match entry.state.as_str() {
        "idle" => "idle",
        "working" => "working",
        "waiting" => "waiting",
        _ => "unknown",
    }
}

/// A computer's name as the end of an entry's.
pub(super) fn suffix(name: &str) -> String {
    let one = crate::crew::delegation::text::clean_name(&name.replace(['/', '\\', '@'], " "))
        .replace(' ', "-");
    if one.is_empty() {
        "computer".into()
    } else {
        one
    }
}

pub(super) fn key(computer: &str, agent: &str) -> String {
    format!("{PREFIX}{computer}:{agent}")
}

/// The entries of the person's computers on this server.
pub(super) fn rows(hub: &Hub) -> Vec<Row> {
    let mut heard = hub.mail.far.lock();
    if heard.is_empty() {
        return Vec::new();
    }
    // Someone else joined: forget at once.
    if crewmates::others(hub) {
        heard.clear();
        return Vec::new();
    }
    let now = now_ms();
    heard.retain(|_, h| h.off(now).is_none_or(|at| now.saturating_sub(at) < KEPT_MS));
    heard
        .values()
        .flat_map(|h| {
            let off = h.off(now);
            let computer = suffix(&h.computer.name);
            h.agents.iter().map(move |a| Row {
                name: format!("{}@{computer}", a.name),
                key: key(&h.computer.id, &a.name),
                engine: a.engine.clone(),
                worktree: a.worktree.clone(),
                cwd: String::new(),
                state: state_of(a, off.is_some()),
                now: off.map(off_note).unwrap_or_else(|| a.title.clone()),
                needs: None,
                level: 0,
                pane: None,
                pty: None,
                conversation: None,
                draft: false,
                crewmate: None,
                title: a.title.clone(),
                since: off.unwrap_or(a.since),
                far: Some(Box::new(Far {
                    computer: h.computer.name.clone(),
                    keys: a.projects.clone(),
                    files: a.files.clone(),
                    off_since: off,
                })),
            })
        })
        .collect()
}

/// `since 19:10, computer off`: nothing is said to have ended.
pub(super) fn off_note(since: u64) -> String {
    let at = crate::crew::routing::clock(since / 1000);
    format!("since {at}, computer off")
}

/// The projects the crewmates and groups here work in.
fn wanted(hub: &Hub) -> (Vec<String>, Vec<Mate>) {
    let mut projects = Vec::new();
    let mut mates = Vec::new();
    for row in crewmates::rows(hub) {
        let Some(c) = row
            .crewmate
            .as_deref()
            .and_then(|id| hub.crew.store.load_crewmate(id).ok())
        else {
            continue;
        };
        let keys = crewmates::keys_of_crewmate(&c);
        projects.extend(keys.iter().cloned());
        mates.push(Mate {
            id: c.id,
            name: row.name,
            engine: row.engine,
            state: row.state.into(),
            title: row.title,
            level: row.level,
            projects: keys,
        });
    }
    for group in hub.crew.store.list_groups() {
        projects.extend(
            group
                .projects
                .iter()
                .filter_map(|url| atlas_core::repo::key(url)),
        );
    }
    projects.sort();
    projects.dedup();
    (projects, mates)
}

fn state_name(s: State) -> &'static str {
    match s {
        State::Waiting => "waiting",
        State::Delivered => "delivered",
        State::Read => "read",
        State::Answered => "answered",
        State::Refused => "refused",
        State::Expired => "expired",
    }
}

fn rank(s: State) -> u8 {
    match s {
        State::Waiting => 0,
        State::Delivered => 1,
        State::Read => 2,
        State::Answered | State::Refused | State::Expired => 3,
    }
}

/// How the messages that came from the other side (`client_id` starts with `from`) stand here.
pub(super) fn receipts(store: &Store, from: &str) -> Vec<Receipt> {
    let since = now_ms().saturating_sub(KEPT_MS);
    store
        .messages
        .values()
        .filter(|m| m.sent_at >= since && m.state != State::Waiting)
        .filter_map(|m| {
            Some(Receipt {
                id: m.client_id.as_deref()?.strip_prefix(from)?.to_string(),
                state: state_name(m.state).into(),
                why: m.reason.clone(),
            })
        })
        .collect()
}

/// Take the receipts of messages written here for the other side (their receiver's key starts with `to`). A state only
/// moves forward.
pub(super) fn apply(hub: &Hub, store: &mut Store, to: &str, receipts: &[Receipt]) {
    for r in receipts {
        let state = match r.state.as_str() {
            "delivered" => State::Delivered,
            "read" => State::Read,
            "answered" => State::Answered,
            "refused" => State::Refused,
            "expired" => State::Expired,
            _ => continue,
        };
        let ours = store.messages.get(&r.id).is_some_and(|m| {
            m.to.key.as_deref().is_some_and(|k| k.starts_with(to)) && rank(m.state) < rank(state)
        });
        if !ours {
            continue;
        }
        update(hub, store, &r.id, |m| {
            m.state = state;
            m.reason.clone_from(&r.why);
            let now = now_ms();
            if state != State::Refused && state != State::Expired {
                m.delivered_at.get_or_insert(now);
            }
            if matches!(state, State::Read | State::Answered) {
                m.read_at.get_or_insert(now);
            }
        });
    }
}

/// The message `id` answers, by the id the other side knows it by: it came from there with `client_id` `from<theirs>`.
pub(super) fn their_id(store: &Store, id: Option<&str>, from: &str) -> Option<String> {
    Some(
        store
            .messages
            .get(id?)?
            .client_id
            .as_deref()?
            .strip_prefix(from)?
            .to_string(),
    )
}

/// Why `put` refused, as the code a message keeps.
pub(super) fn reason_of(refused: &Failure) -> String {
    match refused {
        Failure::Coded(c) => c.args["reason"].as_str().unwrap_or("failed").into(),
        Failure::Text(_) => "failed".into(),
    }
}

/// Put what the computer wrote for the crewmates, with the refusals of what was not taken.
fn take_mail(hub: &Hub, computer: &Computer, mail: &[Carried]) -> Vec<Receipt> {
    // A computer writes to the crewmates, to nobody else here.
    let sees: Vec<String> = crewmates::rows(hub).into_iter().map(|r| r.key).collect();
    let from = format!("{}:", computer.id);
    let mut refused = Vec::new();
    for c in mail {
        let name = if c.from == super::PERSON {
            super::PERSON
        } else {
            c.from.as_str()
        };
        let party = Party {
            name: format!("{name}@{}", suffix(&computer.name)),
            key: Some(key(&computer.id, name)),
        };
        let message = Put {
            to: c.reply_to.is_none().then(|| c.mate.clone()),
            text: c.text.clone(),
            ask: c.ask,
            reply_to: c.reply_to.clone(),
            client_id: Some(format!("{from}{}", c.id)),
            read_only: c.read_only,
            ..Default::default()
        };
        if let Err(e) = put(hub, Sender::Far(party, sees.clone()), message) {
            let why = reason_of(&e);
            // Passes: it is tried again.
            if why != "quiet" {
                refused.push(Receipt {
                    id: c.id.clone(),
                    state: "refused".into(),
                    why: Some(why),
                });
            }
        }
    }
    refused
}

/// `my_work`: keep what the computer says, take what it wrote, answer what waits for it.
pub(super) fn take(hub: &Arc<Hub>, conn: u64, mut work: Work) -> Result<Value, Failure> {
    let id = work.computer.id.clone();
    if id.is_empty() || id.contains(':') {
        return Err("a computer needs an id".into());
    }
    if crewmates::others(hub) {
        hub.mail.far.lock().clear();
        let closed = Answer {
            why: Some("members".into()),
            ..Default::default()
        };
        return Ok(json!(closed));
    }
    let (projects, crewmates) = wanted(hub);
    work.agents.truncate(AGENTS);
    // Kept only as far as a crewmate here may be told.
    for a in &mut work.agents {
        a.projects.retain(|p| projects.contains(p));
        a.name = atlas_core::agents::clean_name(&a.name);
    }
    work.agents.retain(|a| !a.projects.is_empty());
    hub.mail.far.lock().insert(
        id.clone(),
        Heard {
            computer: work.computer.clone(),
            agents: work.agents,
            conn: Some(conn),
            at: now_ms(),
            off_since: None,
        },
    );
    let refused = take_mail(hub, &work.computer, &work.mail);
    let prefix = format!("{PREFIX}{id}:");
    let from = format!("{id}:");
    hub.mail.with(hub, |store| {
        apply(hub, store, &prefix, &work.receipts);
        let now = now_ms();
        let mut waiting: Vec<&Message> = store
            .messages
            .values()
            .filter(|m| m.state == State::Waiting && m.expires_at > now && m.not_before <= now)
            .filter(|m| !store.quiet || m.from.is_person())
            .filter(|m| m.to.key.as_deref().is_some_and(|k| k.starts_with(&prefix)))
            .collect();
        waiting.sort_by_key(|m| (m.sent_at, m.id.clone()));
        let mail = waiting
            .into_iter()
            .map(|m| Carried {
                id: m.id.clone(),
                from: m.from.name.clone(),
                mate: m
                    .from
                    .key
                    .as_deref()
                    .and_then(|k| k.strip_prefix("crewmate:"))
                    .unwrap_or_default()
                    .into(),
                to: m
                    .to
                    .key
                    .as_deref()
                    .and_then(|k| k.strip_prefix(&prefix))
                    .unwrap_or_default()
                    .into(),
                text: m.text.clone(),
                ask: m.kind == super::Kind::Ask,
                reply_to: their_id(store, m.reply_to.as_deref(), &from),
                read_only: m.read_only,
            })
            .collect();
        let mut back = receipts(store, &from);
        back.extend(refused);
        Ok(json!(Answer {
            accepting: true,
            why: None,
            projects,
            crewmates,
            mail,
            receipts: back,
        }))
    })
}
