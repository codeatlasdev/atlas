//! Messages between the agents of this computer: the directory of live sessions and their names, one record per
//! message with a state that only says what was seen, and the rules of who may write to whom. The record is here
//! ([`store`]), who is calling is proved in [`who`], and a message reaches an agent in [`deliver`].
//!
//! The same commands serve this computer and, later, another one: `agents`, `mail_put`, `mail_state`, `mail_list`. A
//! connection from another computer names itself `computer:<name>` (`Hub::origin_of`); only it may say who sent a
//! message, and that name is kept as the suffix of the sender.

mod channel;
pub(crate) mod crewmates;
mod deliver;
mod directory;
pub(crate) mod far;
mod guard;
mod publish;
mod send;
mod stop;
mod store;
#[cfg(test)]
mod tests;
mod who;
mod wire;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use atlas_core::heavy::now_ms;
use atlas_core::progress::{Coded, Failure};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::protocol::HostCmd;
use crate::server::Hub;

pub(crate) use channel::{
    calling_row, channel_answered, channel_done, channel_of, channel_opened, channel_send,
    channel_state, channel_stop, crewmate_row, may_meet, may_name, named, row_of, rows, talking,
};
#[cfg(test)]
pub(crate) use deliver::envelope;
pub(crate) use deliver::envelope_of;
#[cfg(all(test, unix))]
pub(crate) use deliver::run_once;
pub(crate) use deliver::{hook, run};
pub(crate) use directory::Row;
pub(crate) use guard::guard;
use send::{Sender, put, receiver, sender, unknown_sender};
#[cfg(test)]
pub(crate) use store::Party;
use store::Store;
pub(crate) use store::{Kind, Message, State};
pub(crate) use who::Caller;
use wire::{AgentMail, push};

/// The capability `info.caps` lists on a hostd with these commands.
pub const CAP: &str = "agent_mail";

/// The sender and receiver that is not an agent.
pub(crate) const PERSON: &str = "person";

/// Every refusal: `args` is `{reason, next}` and what the reason needs.
pub const REFUSED: &str = "mail.refused";

/// The most bytes of a message; more goes in a file whose path is sent.
const TEXT_MAX: usize = 8 * 1024;
/// The most messages one `mail_list` answers.
const LISTED: usize = 100;
/// How long a message waits when the sender does not say.
const WAITS_MS: u64 = 24 * 3_600_000;
/// The same text to the same agent within this long is a repeat.
const REPEAT_MS: u64 = 10 * 60_000;
/// More than [`BURST`] messages between two agents within [`BURST_MS`] is a burst.
const BURST: u64 = 10;
const BURST_MS: u64 = 10_000;

/// What `mail_put` carries.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Put {
    /// The name of an agent; left out on a reply, which goes back to the sender.
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub ask: bool,
    #[serde(default)]
    pub reply_to: Option<String>,
    /// The caller's own id: the same one is never sent twice.
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub expires_secs: Option<u64>,
    /// Who sent it, read only from another computer's connection.
    #[serde(default)]
    pub from: Option<String>,
    /// Set by hostd on what it carries from another side: a task it makes only looks, or an answer is taken.
    #[serde(skip)]
    pub(crate) read_only: bool,
}

struct Conn {
    peer: Option<u32>,
    client: String,
    caller: Option<Caller>,
}

pub(crate) struct Mail {
    /// Loaded on first use: a successor reads what its predecessor wrote last.
    store: Mutex<Option<Store>>,
    /// Messages to a session that are waiting or delivered, so a hook with nothing to carry costs a load.
    open: AtomicUsize,
    conns: Mutex<HashMap<u64, Conn>>,
    /// The permission mode each pane's hooks last reported.
    modes: Mutex<HashMap<String, String>>,
    /// As a server: what each computer of the person last said ([`far`]).
    far: Mutex<HashMap<String, far::Heard>>,
    /// As a computer: what each crew server last answered ([`publish`]).
    servers: Mutex<std::collections::BTreeMap<String, publish::Known>>,
    /// The sessions told that their terminal stayed in a login that is over, `<pane> <session>`.
    told: Mutex<std::collections::HashSet<String>>,
    /// Something happened here that a server should hear now.
    wake: Arc<tokio::sync::Notify>,
}

impl Default for Mail {
    fn default() -> Self {
        Self {
            store: Mutex::default(),
            open: AtomicUsize::new(usize::MAX),
            conns: Mutex::default(),
            modes: Mutex::default(),
            far: Mutex::default(),
            servers: Mutex::default(),
            told: Mutex::default(),
            wake: Arc::default(),
        }
    }
}

impl Mail {
    pub(crate) fn connected(&self, id: u64, peer: Option<u32>, client: &str) {
        self.conns.lock().insert(
            id,
            Conn {
                peer,
                client: client.into(),
                caller: None,
            },
        );
    }

    /// The connection said what kind of client it is. An agent's name only lowers: it is never taken back.
    pub(crate) fn named(&self, id: u64, client: &str) {
        if who::claims_an_agent(client)
            && let Some(c) = self.conns.lock().get_mut(&id)
        {
            c.client = client.into();
            c.caller = None;
        }
    }

    pub(crate) fn gone(&self, id: u64) {
        self.conns.lock().remove(&id);
        far::gone(self, id);
    }

    /// The store, read from disk the first time.
    fn with<T>(&self, hub: &Hub, f: impl FnOnce(&mut Store) -> T) -> T {
        let mut guard = self.store.lock();
        let store = guard.get_or_insert_with(|| Store::load(&hub.dir, now_ms()));
        let out = f(store);
        // An answer that waits for the person needs no tick and no hook.
        let open = store
            .messages
            .values()
            .filter(|m| m.open() && m.to.key.is_some())
            .count();
        self.open.store(open, Ordering::Release);
        out
    }

    fn has_open(&self) -> bool {
        self.open.load(Ordering::Acquire) != 0
    }
}

pub(crate) use who::chat_key;

/// A message as the agent of the session `key` sends it: a test cannot be that process.
#[cfg(all(test, unix))]
pub(crate) fn put_as(hub: &Hub, key: &str, put: Value) -> Result<Value, Failure> {
    let agent = who::Agent {
        key: key.into(),
        pty: None,
    };
    let put = serde_json::from_value(put).map_err(|e| Failure::from(e.to_string()))?;
    send::put(hub, sender(hub, &Caller::Agent(agent))?, put)
}

/// The terminal (pty id) of the live agent of the person's in pane `pane`.
pub(crate) fn agent_terminal(hub: &Hub, pane: &str) -> Option<String> {
    hub.mail.with(hub, |store| {
        directory::rows(hub, store, None)
            .into_iter()
            .find(|r| r.pane.as_deref() == Some(pane) && r.crewmate.is_none())
            .and_then(|r| r.pty)
    })
}
pub(crate) use who::pane_key;

/// The directory's name of each `(key, folder, engine)`, given now to one that has none. Never call it while a chat is
/// locked: the directory reads the chats.
pub(crate) fn names(hub: &Hub, of: &[(String, std::path::PathBuf, String)]) -> Vec<String> {
    hub.mail.with(hub, |store| {
        // The whole directory reads every terminal's processes and every chat's record: only when one here has no name
        // yet, so that it is numbered after the sessions that were there first.
        let named = |key: &String| store.names.get(key).is_some_and(|n| n.ended_day.is_none());
        if !of.iter().all(|(key, ..)| named(key)) {
            directory::rows(hub, store, None);
        }
        let mut new = false;
        let names = of
            .iter()
            .map(|(key, cwd, engine)| {
                let (name, given) = directory::name_for(store, key, cwd, engine);
                new |= given;
                name
            })
            .collect();
        if new {
            store.save_names();
        }
        names
    })
}

/// The name a person gave the session `key`, made unique, or with `None` a default one again. Answers the name it has.
pub(crate) fn rename(
    hub: &Hub,
    key: &str,
    cwd: &std::path::Path,
    engine: &str,
    name: Option<&str>,
) -> String {
    hub.mail.with(hub, |store| {
        let given = directory::rename(store, key, cwd, engine, name);
        store.save_names();
        given
    })
}

/// What a helper of an agent ends with, written to the agent that asked for it as mail. The same `client_id` is kept
/// once, also across a restart.
pub(crate) fn report(
    hub: &Hub,
    from: (String, String),
    to: &str,
    client_id: &str,
    text: &str,
) -> std::io::Result<()> {
    hub.mail.with(hub, |store| {
        if store
            .messages
            .values()
            .any(|m| m.client_id.as_deref() == Some(client_id))
        {
            return Ok(());
        }
        let to_name = store
            .names
            .get(to)
            .map_or_else(|| to.to_string(), |n| n.name.clone());
        let now = now_ms();
        let m = Message {
            channel: None,
            id: atlas_core::sys::random_hex(4)?,
            client_id: Some(client_id.to_string()),
            level: None,
            not_before: 0,
            from: store::Party {
                name: from.1,
                key: Some(from.0),
            },
            to: store::Party {
                name: to_name,
                key: Some(to.to_string()),
            },
            kind: Kind::Say,
            text: text.to_string(),
            reply_to: None,
            sent_at: now,
            expires_at: now.saturating_add(WAITS_MS),
            state: State::Waiting,
            reason: None,
            nudged: false,
            delivered_at: None,
            read_at: None,
            tries: 0,
            task: None,
            read_only: false,
        };
        store.put(m.clone())?;
        push(hub, store, &m);
        Ok(())
    })
}

/// How much the agent of a connection-proven session may do without asking, and where it works. `None`: it is not
/// listed.
pub(crate) fn standing(hub: &Hub, agent: &who::Agent) -> Option<(u8, std::path::PathBuf)> {
    hub.mail.with(hub, |store| {
        directory::rows(hub, store, Some(agent))
            .into_iter()
            .find(|r| r.key == agent.key)
            .map(|r| (r.level, r.cwd.into()))
    })
}

pub(crate) use directory::level;
pub(crate) use who::Agent;

/// Who connection `id` is. A connection hostd does not hold (a phone's session) is the person's.
pub(crate) async fn caller(hub: &Arc<Hub>, id: u64) -> Caller {
    let (peer, client) = {
        let conns = hub.mail.conns.lock();
        let Some(c) = conns.get(&id) else {
            return Caller::Person;
        };
        if let Some(caller) = &c.caller {
            return caller.clone();
        }
        (c.peer, c.client.clone())
    };
    let shared = hub.clone();
    let caller = tokio::task::spawn_blocking(move || who::resolve(&shared, peer, &client))
        .await
        // What cannot be told is not the person.
        .unwrap_or(Caller::Unknown);
    if let Some(c) = hub.mail.conns.lock().get_mut(&id) {
        c.caller = Some(caller.clone());
    }
    caller
}

/// What connection `conn` may do without asking. `None`: it is the person. `Some(None)`: an agent whose mode hostd cannot
/// tell. `Some(Some(level))`: an agent, ranked as [`may_write`](send::may_write) ranks it.
pub(crate) async fn power(hub: &Arc<Hub>, conn: u64) -> Option<Option<u8>> {
    let agent = match caller(hub, conn).await {
        Caller::Person => return None,
        Caller::Unknown => return Some(None),
        Caller::Agent(agent) => agent,
    };
    let hub = hub.clone();
    let level = tokio::task::spawn_blocking(move || {
        hub.mail.with(&hub, |store| {
            directory::rows(&hub, store, Some(&agent))
                .into_iter()
                .find(|r| r.key == agent.key)
                .map(|r| r.level)
        })
    })
    .await;
    Some(level.unwrap_or(None))
}

fn refusal(reason: &str, next: &str, message: &str) -> Failure {
    refusal_with(reason, json!({}), next, message)
}

fn refusal_with(reason: &str, mut args: Value, next: &str, message: &str) -> Failure {
    args["reason"] = reason.into();
    args["next"] = next.into();
    Coded::new(REFUSED, args, message).into()
}

/// A sample of the refusal, for the wire fixtures.
#[cfg(test)]
pub(crate) fn sample() -> Coded {
    Coded::new(
        REFUSED,
        json!({"reason": "quiet", "next": "atlas agent quiet off"}),
        "agents are not writing to each other now: a person turned it off",
    )
}

/// What holds a waiting message that its receiver's row cannot say; `None`: nothing any more.
fn hold(hub: &Hub, store: &mut Store, id: &str, why: Option<&str>) {
    update(hub, store, id, |m| m.reason = why.map(str::to_string));
}

/// Change the message `id`, keep it and tell the clients.
fn update(hub: &Hub, store: &mut Store, id: &str, change: impl FnOnce(&mut Message)) {
    let Some(mut m) = store.messages.get(id).cloned() else {
        return;
    };
    let was = (m.state, m.reason.clone());
    change(&mut m);
    let moved = was != (m.state, m.reason.clone());
    if store.put(m.clone()).is_ok() && moved {
        push(hub, store, &m);
    }
}

fn delivered(hub: &Hub, store: &mut Store, id: &str) {
    update(hub, store, id, |m| {
        if m.state == State::Waiting {
            m.state = State::Delivered;
            m.delivered_at = Some(now_ms());
        }
    });
}

fn read(hub: &Hub, store: &mut Store, id: &str) {
    update(hub, store, id, |m| {
        if matches!(m.state, State::Waiting | State::Delivered) {
            m.state = State::Read;
            m.read_at = Some(now_ms());
        }
    });
}

fn end(hub: &Hub, store: &mut Store, id: &str, state: State, reason: Option<&str>) {
    update(hub, store, id, |m| {
        m.state = state;
        m.reason = reason.map(str::to_string);
    });
}

/// Whether `caller` may read or take `m`: the person any, an agent its own.
fn party_of(caller: &Caller, m: &Message) -> bool {
    match caller {
        Caller::Person => true,
        Caller::Agent(a) => {
            m.from.key.as_ref() == Some(&a.key) || m.to.key.as_ref() == Some(&a.key)
        }
        Caller::Unknown => false,
    }
}

/// Mark `m` as handed to the caller who reads it now.
fn take(hub: &Hub, store: &mut Store, caller: &Caller, m: &Message) {
    match caller {
        Caller::Person if m.to.is_person() => read(hub, store, &m.id),
        Caller::Agent(a) if m.to.key.as_ref() == Some(&a.key) => delivered(hub, store, &m.id),
        _ => {}
    }
}

fn person_only(caller: &Caller) -> Result<(), Failure> {
    match caller {
        Caller::Person => Ok(()),
        _ => Err(refusal(
            "person_only",
            "atlas agent inbox",
            "only a person can do this",
        )),
    }
}

/// Whether `cmd` is one of [`handle`]'s.
pub(crate) fn is(cmd: &HostCmd) -> bool {
    matches!(
        cmd,
        HostCmd::Agents {}
            | HostCmd::MailPut { .. }
            | HostCmd::MailState { .. }
            | HostCmd::MailList { .. }
            | HostCmd::MailRead { .. }
            | HostCmd::MailQuiet { .. }
            | HostCmd::MailStop { .. }
            | HostCmd::MailCrewSees { .. }
            | HostCmd::MyWork { .. }
    )
}

/// The engines tell their turns to the mail, and waiting messages are handed over.
pub(crate) fn start(hub: &Arc<Hub>) {
    let weak = Arc::downgrade(hub);
    hub.agents
        .on_hook(move |pane, agent, body| hook(&weak.upgrade()?, pane, agent, body));
    tokio::spawn(run(Arc::downgrade(hub)));
    tokio::spawn(publish::run(Arc::downgrade(hub)));
}

/// The reply to a mail command, when this connection may ask it.
pub(crate) async fn answer(hub: &Arc<Hub>, cmd: HostCmd, conn: u64) -> Result<Value, Failure> {
    crate::crew::members::authorize(hub, conn, &cmd)?;
    handle(hub, cmd, conn).await
}

/// The mail commands.
pub(crate) async fn handle(hub: &Arc<Hub>, cmd: HostCmd, conn: u64) -> Result<Value, Failure> {
    let origin = hub.origin_of(conn);
    if origin.starts_with("crewmate:") || origin.starts_with("phone:") || hub.lab.is_some() {
        return Err(refusal(
            "unknown_sender",
            "atlas agent ls",
            "only this computer's agents and person",
        ));
    }
    if let HostCmd::MyWork {
        computer,
        agents,
        mail,
        receipts,
    } = cmd
    {
        let mut work = far::Work {
            computer,
            agents,
            mail,
            receipts,
        };
        // The person's own computer, over the person's own connection: never an agent, a phone or a member.
        let refused = || {
            refusal(
                "person_only",
                "atlas agent ls",
                "only the person's computer says this",
            )
        };
        let who = hub.chat.origin(conn, origin);
        if let Some(node) = who.strip_prefix("computer:") {
            // Its key says which computer it is, not what it says.
            work.computer.id = node.to_string();
        } else if who != "desktop" || !matches!(caller(hub, conn).await, Caller::Person) {
            return Err(refused());
        }
        if !hub.hosts_crew() {
            return Err(refused());
        }
        let hub = hub.clone();
        return tokio::task::spawn_blocking(move || far::take(&hub, conn, work))
            .await
            .unwrap_or_else(|e| Err(Failure::from(e.to_string())));
    }
    let caller = caller(hub, conn).await;
    let hub = hub.clone();
    // `ps`-like reads and file writes: off the runtime's threads.
    tokio::task::spawn_blocking(move || command(&hub, cmd, &caller, &origin))
        .await
        .unwrap_or_else(|e| Err(Failure::from(e.to_string())))
}

fn command(hub: &Arc<Hub>, cmd: HostCmd, caller: &Caller, origin: &str) -> Result<Value, Failure> {
    match cmd {
        HostCmd::Agents {} => Ok(agents(hub, caller)),
        HostCmd::MailPut { message } => send_from(hub, message, caller, origin),
        HostCmd::MailState { id, take } => state_of(hub, caller, &id, take == Some(true)),
        HostCmd::MailList { who, take, before } => {
            list(hub, caller, who.as_deref(), take == Some(true), before)
        }
        HostCmd::MailRead { who } => {
            let row = hub.mail.with(hub, |store| {
                let rows = directory::rows(hub, store, None);
                receiver(hub, store, &rows, &who)
            })?;
            Ok(
                json!({"name": row.name, "state": row.state, "text": directory::last_words(hub, &row)}),
            )
        }
        HostCmd::MailQuiet { on } => quiet(hub, caller, on),
        HostCmd::MailStop { who } => stop::stop(hub, caller, &who),
        HostCmd::MailCrewSees { cwd, on, server } => {
            // Anyone may close it; only a person opens it again.
            if on == Some(true) {
                person_only(caller)?;
            }
            if !crewmates::is_dir(&cwd) {
                return Err("that is not a folder".into());
            }
            crewmates::sees(hub, &cwd, on, server.as_deref())
        }
        _ => Err("not a mail command".into()),
    }
}

/// `agents`: the directory, with the caller marked.
fn agents(hub: &Hub, caller: &Caller) -> Value {
    hub.mail.with(hub, |store| {
        let me = match caller {
            Caller::Agent(a) => Some(a),
            _ => None,
        };
        let rows = directory::rows(hub, store, me);
        let computer = if hub.mobile.usable() {
            hub.mobile.node_id()
        } else {
            String::new()
        };
        let agents: Vec<Value> = rows
            .iter()
            .map(|r| r.wire(&computer, me.is_some_and(|a| a.key == r.key)))
            .collect();
        json!({"agents": agents, "quiet": store.quiet})
    })
}

/// `mail_put`: only another computer's connection may say who sent it.
fn send_from(hub: &Hub, message: Put, caller: &Caller, origin: &str) -> Result<Value, Failure> {
    let from = match origin.strip_prefix("computer:") {
        Some(computer) => {
            let name = message.from.as_deref().unwrap_or(PERSON);
            let name = name.split_once('@').map_or(name, |(n, _)| n);
            Sender::Remote(format!("{name}@{computer}"))
        }
        None => sender(hub, caller)?,
    };
    put(hub, from, message)
}

/// `mail_state`: one message and its answer.
fn state_of(hub: &Hub, caller: &Caller, id: &str, taking: bool) -> Result<Value, Failure> {
    hub.mail.with(hub, |store| {
        let m = store
            .messages
            .get(id)
            .filter(|m| party_of(caller, m))
            // A channel shows its own.
            .filter(|m| m.channel.is_none())
            .cloned()
            .ok_or_else(|| {
                refusal(
                    "no_message",
                    "atlas agent inbox",
                    "there is no such message",
                )
            })?;
        // The one who asked has the answer in hand: no hook hands it over again.
        let reply = store
            .messages
            .values()
            .find(|r| r.reply_to.as_deref() == Some(id))
            .cloned();
        if taking && let Some(r) = &reply {
            take(hub, store, caller, r);
        }
        // The person has this one on screen.
        if taking && matches!(caller, Caller::Person) && m.to.is_person() {
            read(hub, store, id);
        }
        let rows = directory::rows(hub, store, None);
        let view = |m: &Message| AgentMail::of(m, &rows, store.quiet);
        // As they are after the take.
        let now = store.messages.get(id).unwrap_or(&m);
        let reply = reply.as_ref().and_then(|r| store.messages.get(&r.id));
        let say: Vec<String> = match caller {
            Caller::Agent(_) if taking => reply.iter().map(|r| deliver::envelope(r)).collect(),
            _ => Vec::new(),
        };
        Ok(json!({"message": view(now), "reply": reply.map(view), "say": say}))
    })
}

/// `mail_list`: what this caller may see; `inbox`: what it has not read, marked as handed over.
fn list(
    hub: &Hub,
    caller: &Caller,
    who: Option<&str>,
    inbox: bool,
    before: Option<u64>,
) -> Result<Value, Failure> {
    if matches!(caller, Caller::Unknown) {
        return Err(unknown_sender());
    }
    hub.mail.with(hub, |store| {
        let mut found: Vec<Message> = store
            .messages
            .values()
            .filter(|m| party_of(caller, m))
            .filter(|m| who.is_none_or(|w| m.from.name == w || m.to.name == w))
            .filter(|m| before.is_none_or(|at| m.sent_at < at))
            // An agent's inbox is what it has not read.
            .filter(|m| match caller {
                Caller::Agent(a) if inbox => m.open() && m.to.key.as_ref() == Some(&a.key),
                _ => true,
            })
            .filter(|m| !(inbox && store.quiet && !m.from.is_person()))
            .cloned()
            .collect();
        if inbox && matches!(caller, Caller::Agent(_)) {
            let rows = directory::rows(hub, store, None);
            found = deliver::still_allowed(hub, store, &rows, found);
        }
        found.sort_by_key(|m| (m.sent_at, m.id.clone()));
        found.drain(..found.len().saturating_sub(LISTED));
        for m in &found {
            if inbox {
                take(hub, store, caller, m);
            } else if matches!(caller, Caller::Person) && m.to.is_person() {
                // It reached the app's list. Read is for when it is on screen.
                delivered(hub, store, &m.id);
            }
        }
        let rows = directory::rows(hub, store, None);
        let say: Vec<String> = match caller {
            Caller::Agent(_) if inbox => found.iter().map(deliver::envelope).collect(),
            _ => Vec::new(),
        };
        let messages: Vec<AgentMail> = found
            .iter()
            .filter_map(|m| store.messages.get(&m.id))
            .map(|m| AgentMail::of(m, &rows, store.quiet))
            .collect();
        Ok(json!({"messages": messages, "say": say, "quiet": store.quiet}))
    })
}

/// Whether a person stopped the talk between agents. Takes no lock: a chat asks while it holds its own.
pub(crate) fn quiet_on(hub: &Hub) -> bool {
    hub.dir.join("mail/quiet.json").exists()
}

/// `mail_quiet`: anyone may stop the talk; only a person lets it start again.
fn quiet(hub: &Arc<Hub>, caller: &Caller, on: Option<bool>) -> Result<Value, Failure> {
    if on == Some(false) {
        person_only(caller)?;
    }
    let out = hub.mail.with(hub, |store| {
        if let Some(on) = on {
            let by = match caller {
                Caller::Person => PERSON,
                _ => "agent",
            };
            store
                .set_quiet(on, by)
                .map_err(|e| Failure::from(format!("cannot keep the switch: {e}")))?;
            hub.broadcast(json!({"ev": "mail_quiet", "on": on}).to_string());
        }
        Ok(json!({"quiet": store.quiet}))
    });
    // Outside the store's lock: a chat that goes on reads it.
    if on == Some(false) && out.is_ok() {
        crate::chat::go_on(hub);
    }
    out
}
