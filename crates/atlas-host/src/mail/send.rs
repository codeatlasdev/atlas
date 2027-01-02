//! Sending a message: who the sender is, who the receiver is, and what an agent's message is refused for. Nothing limits
//! how long or how much agents talk: a runaway (a burst, the same text over and over) is only delivered later.

use atlas_core::heavy::now_ms;
use atlas_core::progress::Failure;
use serde_json::{Value, json};

use super::crewmates;
use super::directory::{self, Row};
use super::store::{Kind, Message, Party, State, Store};
use super::wire::{AgentMail, push};
use super::{
    BURST, BURST_MS, Caller, Put, REPEAT_MS, TEXT_MAX, WAITS_MS, end, refusal, refusal_with,
};
use crate::server::Hub;

/// The person, an agent with its row, or a refusal.
pub(super) enum Sender {
    Person,
    Agent(Box<Row>),
    Remote(String),
    /// A crewmate, and the keys of the rows it may see.
    Crewmate(Box<Row>, Vec<String>),
    /// Someone on the other side of `my_work`, and the keys of the rows it may write to.
    Far(Party, Vec<String>),
}

impl Sender {
    /// What an agent of this computer that sends may do without asking.
    fn level(&self) -> Option<u8> {
        match self {
            Self::Agent(row) | Self::Crewmate(row, _) => Some(row.level),
            Self::Person | Self::Remote(_) | Self::Far(..) => None,
        }
    }

    fn party(&self) -> Party {
        match self {
            Self::Person => Party::person(),
            Self::Agent(row) => Party {
                name: row.name.clone(),
                key: Some(row.key.clone()),
            },
            Self::Crewmate(row, _) => Party {
                name: row.name.clone(),
                key: Some(row.key.clone()),
            },
            Self::Far(party, _) => party.clone(),
            Self::Remote(name) => Party {
                name: name.clone(),
                key: None,
            },
        }
    }
}

pub(super) fn unknown_sender() -> Failure {
    refusal(
        "unknown_sender",
        "atlas term ls",
        "Atlas cannot tell which agent this is: run it from an agent in an Atlas terminal or chat",
    )
}

pub(super) fn sender(hub: &Hub, caller: &Caller) -> Result<Sender, Failure> {
    match caller {
        Caller::Person => Ok(Sender::Person),
        Caller::Unknown => Err(unknown_sender()),
        Caller::Agent(a) => hub
            .mail
            .with(hub, |store| {
                directory::rows(hub, store, Some(a))
                    .into_iter()
                    .find(|r| r.key == a.key)
            })
            .map(|r| Sender::Agent(Box::new(r)))
            .ok_or_else(unknown_sender),
    }
}

/// The session `who` names, or why there is none.
pub(super) fn receiver(
    hub: &Hub,
    store: &mut Store,
    rows: &[Row],
    who: &str,
) -> Result<Row, Failure> {
    // A crewmate's name is a person's word for it: `rui` is Rui.
    let mate = |r: &&Row| r.crewmate.is_some() && r.name.to_lowercase() == who.to_lowercase();
    // By its id a crewmate is addressed whatever it is called now.
    let by_id = |r: &&Row| r.crewmate.as_deref() == Some(who);
    if let Some(row) = rows.iter().find(by_id) {
        return Ok(row.clone());
    }
    if let Some(row) = rows
        .iter()
        .find(|r| r.name == who)
        .or_else(|| rows.iter().find(mate))
        .or_else(|| only_far(rows, who))
        // A name from before the rule of names, as the introduction says it.
        .or_else(|| {
            let mut said = rows
                .iter()
                .filter(|r| atlas_core::agents::clean_name(&r.name) == who);
            said.next().filter(|_| said.next().is_none())
        })
    {
        if let Some(id) = row.crewmate.as_deref()
            && crewmates::renamed(hub, id)
        {
            return Err(refusal_with(
                "renamed",
                json!({ "agent": who, "id": id }),
                &format!("atlas agent send {id} <text>"),
                "that crewmate changed its name in the last day: address it by its id",
            ));
        }
        return Ok(row.clone());
    }
    if let Some((key, named)) = store
        .names
        .iter()
        .find(|(_, n)| n.name == who && n.ended_day.is_some())
    {
        let next = directory::resume(hub, key, named);
        return Err(refusal_with(
            "ended",
            json!({ "agent": who }),
            &next,
            "that agent's session ended",
        ));
    }
    if let Some((_, computer)) = who.split_once('@') {
        return Err(refusal_with(
            "unknown_computer",
            json!({ "computer": computer }),
            "atlas machine ls",
            "Atlas knows no computer of that name",
        ));
    }
    Err(no_such_name(who))
}

/// The one entry from elsewhere that `who` names without its computer: `rui` for `rui@box`.
fn only_far<'a>(rows: &'a [Row], who: &str) -> Option<&'a Row> {
    let mut found = rows.iter().filter(|r| {
        r.far.is_some()
            && r.name
                .split_once('@')
                .is_some_and(|(n, _)| n.eq_ignore_ascii_case(who))
    });
    let one = found.next()?;
    found.next().is_none().then_some(one)
}

/// What a sender is told of a name it may not write to: the same whether nobody has it or it may not be seen.
fn no_such_name(who: &str) -> Failure {
    refusal_with(
        "unknown_name",
        json!({ "agent": who }),
        "atlas agent ls",
        "no agent has that name",
    )
}

pub(super) fn members_now() -> Failure {
    refusal(
        "members",
        "atlas agent ls",
        "this crew has other members, who would read it: agents and crewmates do not write to each other while it does",
    )
}

pub(super) fn quiet_now() -> Failure {
    refusal(
        "quiet",
        "atlas agent quiet off",
        "agents are not writing to each other now: a person turned it off",
    )
}

/// Why an agent may not put words into `to` now.
pub(super) fn may_write(store: &Store, from: &Row, to: &Row) -> Result<(), Failure> {
    if store.quiet {
        return Err(quiet_now());
    }
    if from.level < to.level {
        return Err(refusal_with(
            "more_power",
            json!({ "agent": to.name }),
            "atlas agent ls",
            "that agent may do more than this one without asking: this one cannot write to it",
        ));
    }
    Ok(())
}

/// Whether the receiver of `m` may by now do more without asking than its sender could: it is then not handed over.
pub(super) fn outgrown(m: &Message, rows: &[Row]) -> bool {
    let Some(had) = m.level else { return false };
    let row = |p: &Party| rows.iter().find(|r| p.key.as_ref() == Some(&r.key));
    let from = row(&m.from).map_or(had, |r| r.level);
    row(&m.to).is_some_and(|to| from < to.level)
}

/// How long a new message between agents waits before it is delivered. Only a runaway waits: the same text to the same
/// agent again (30 s more for each time, 5 minutes at most), or more than [`BURST`] messages between the two within
/// [`BURST_MS`] (2 s more for each one over, a minute at most).
pub(super) fn held_ms(store: &Store, m: &Message, now: u64) -> u64 {
    let between = |o: &Message| {
        (o.from.is(&m.from) && o.to.is(&m.to)) || (o.from.is(&m.to) && o.to.is(&m.from))
    };
    let (mut same, mut burst) = (0_u64, 0_u64);
    for o in store
        .messages
        .values()
        .filter(|o| o.state != State::Refused && between(o))
    {
        let age = now.saturating_sub(o.sent_at);
        same += u64::from(age < REPEAT_MS && o.to.is(&m.to) && o.text == m.text);
        burst += u64::from(age < BURST_MS);
    }
    if same > 0 {
        same.min(10) * 30_000
    } else {
        burst.saturating_sub(BURST - 1).min(30) * 2_000
    }
}

/// Set until when the new message `m` waits ([`held_ms`]); how long that is.
pub(super) fn hold_back(store: &Store, m: &mut Message, now: u64) -> u64 {
    let held = held_ms(store, m, now);
    if held > 0 {
        m.not_before = now.saturating_add(held);
    }
    held
}

/// The answer to a `client_id` that was already sent: the same message, nothing new.
fn sent_before(
    hub: &Hub,
    store: &mut Store,
    put: &Put,
    from: &Party,
    sees: Option<&Vec<String>>,
) -> Option<Value> {
    let id = put.client_id.as_deref()?;
    let m = store
        .messages
        .values()
        .find(|m| {
            m.client_id.as_deref() == Some(id)
                && m.from.is(from)
                && m.state != State::Refused
                && sees.is_none_or(|sees| m.to.key.as_ref().is_some_and(|k| sees.contains(k)))
        })?
        .clone();
    let mail = AgentMail::of(&m, &directory::rows(hub, store, None), store.quiet);
    Some(json!({"id": m.id, "state": m.state, "to": m.to.name, "mail": mail, "again": true}))
}

/// The text can be sent; the message it answers, when it answers one.
fn checked(store: &Store, put: &Put, from: &Party) -> Result<Option<Message>, Failure> {
    if put.text.trim().is_empty() {
        return Err(refusal(
            "empty",
            "atlas agent send <who> <text>",
            "a message needs a text",
        ));
    }
    if put.text.len() > TEXT_MAX {
        return Err(refusal(
            "too_long",
            "atlas agent send <who> <path of the file>",
            "a message holds 8 KB: write it to a file and send its path",
        ));
    }
    let Some(id) = &put.reply_to else {
        return Ok(None);
    };
    store
        .messages
        .get(id)
        .filter(|m| m.to.is(from))
        .cloned()
        .map(Some)
        .ok_or_else(|| {
            refusal(
                "no_message",
                "atlas agent inbox",
                "there is no such message to answer",
            )
        })
}

/// Who gets it, and its row when it is a session.
fn addressee(
    hub: &Hub,
    store: &mut Store,
    rows: &[Row],
    put: &Put,
    parent: Option<&Message>,
) -> Result<(Party, Option<Row>), Failure> {
    match (parent, &put.to) {
        // An answer goes back to whoever asked, the person included.
        (Some(m), None) if m.from.key.is_none() || m.from.is_far_person() => {
            Ok((m.from.clone(), None))
        }
        (Some(m), None) => {
            let row = match rows.iter().find(|r| Some(&r.key) == m.from.key.as_ref()) {
                Some(row) => row.clone(),
                None => receiver(hub, store, rows, &m.from.name)?,
            };
            Ok((m.from.clone(), Some(row)))
        }
        (_, Some(who)) => {
            let row = receiver(hub, store, rows, who)?;
            let party = Party {
                name: row.name.clone(),
                key: Some(row.key.clone()),
            };
            Ok((party, Some(row)))
        }
        (None, None) => Err(refusal("unknown_name", "atlas agent ls", "say which agent")),
    }
}

/// The record of what `put` sends, waiting.
fn new_message(put: &Put, from: Party, to: Party, now: u64) -> Result<Message, Failure> {
    Ok(Message {
        channel: None,
        id: atlas_core::sys::random_hex(4).map_err(|e| Failure::from(e.to_string()))?,
        client_id: put.client_id.clone(),
        level: None,
        not_before: 0,
        from,
        to,
        kind: if put.ask { Kind::Ask } else { Kind::Say },
        text: put.text.clone(),
        reply_to: put.reply_to.clone(),
        sent_at: now,
        expires_at: now.saturating_add(
            put.expires_secs
                .map_or(WAITS_MS, |s| s.saturating_mul(1000)),
        ),
        state: State::Waiting,
        reason: None,
        nudged: false,
        delivered_at: None,
        read_at: None,
        tries: 0,
        task: None,
        read_only: false,
    })
}

/// `pid:<n>` is the agent that process belongs to: how an engine's own messaging names another session (omp's
/// `agent://<pid>`). Any other name is left as it is.
fn by_process(hub: &Hub, who: &str) -> Option<String> {
    let pid = who.strip_prefix("pid:")?.parse().ok()?;
    let super::Caller::Agent(agent) = super::who::resolve(hub, Some(pid), "agent:pid") else {
        return None;
    };
    hub.mail.with(hub, |store| {
        directory::rows(hub, store, None)
            .into_iter()
            .find(|r| r.key == agent.key)
            .map(|r| r.name)
    })
}

pub(super) fn put(hub: &Hub, sender: Sender, mut put: Put) -> Result<Value, Failure> {
    let now = now_ms();
    if let Some(name) = put.to.as_deref().and_then(|to| by_process(hub, to)) {
        put.to = Some(name);
    }
    let from = sender.party();
    // The answer to a channel's message goes in the channel, not to whoever the message says it is from.
    if let (Sender::Agent(me), Some(id)) = (&sender, &put.reply_to)
        && let Some(channel) = super::channel_of(hub, id, &me.key)
    {
        return crate::channels::replied(hub, &channel, id, &me.key, &put.text);
    }
    // An answer of a chat to the one that asked it: (that one's key, the chat).
    let mut answered = None;
    let out = hub.mail.with(hub, |store| {
        // A crewmate is told again only of what it may still see: a repeated id is no way to look.
        let again = match &sender {
            Sender::Crewmate(_, sees) => Some(sees),
            _ => None,
        };
        if let Some(sent) = sent_before(hub, store, &put, &from, again) {
            return Ok(sent);
        }
        let parent = checked(store, &put, &from)?;
        let rows = rows_with_named(hub, store, &put, parent.as_ref());
        let (to, row) = seen_addressee(hub, store, &sender, &rows, &put, parent.as_ref())?;
        if to.is(&from) {
            return Err(refusal(
                "own",
                "atlas agent ls",
                "that is this agent itself",
            ));
        }
        let by_agent = !matches!(sender, Sender::Person);
        let mut m = new_message(&put, from.clone(), to, now)?;
        // A question, or an answer, to a crewmate that may do more: its task only looks.
        m.read_only = put.read_only
            || matches!(&sender, Sender::Agent(me) if row.as_ref().is_some_and(|r| {
                r.crewmate.is_some() && me.level < r.level && (put.ask || parent.is_some())
            }));
        let answer = answers(parent.as_ref(), &m);
        let verdict = may_send(hub, store, &sender, row.as_ref(), &m, answer);
        if let Err(refused) = verdict {
            keep_refused(hub, store, &mut m, &refused, now);
            return Err(refused);
        }
        if !answer && !m.read_only {
            m.level = sender.level();
        }
        // The one answer to an open question is what the asker waits for: never held.
        let held = if by_agent && !answer {
            hold_back(store, &mut m, now)
        } else {
            0
        };
        store
            .put(m.clone())
            .map_err(|e| Failure::from(format!("cannot keep the message: {e}")))?;
        push(hub, store, &m);
        if answer
            && let (Some(to), Some(Some(from))) = (
                &m.to.key,
                m.from.key.as_ref().map(|k| k.strip_prefix("chat:")),
            )
        {
            answered = Some((to.clone(), from.to_string()));
        }
        if let Some(parent) = parent {
            end(hub, store, &parent.id, State::Answered, None);
        }
        let mail = AgentMail::of(&m, &rows, store.quiet);
        let mut out = json!({"id": m.id, "state": m.state, "to": m.to.name, "mail": mail});
        if held > 0 {
            out["slowed_secs"] = held.div_ceil(1000).into();
        }
        Ok(out)
    });
    if out.is_ok()
        && let Some((to, from)) = answered
    {
        crate::chat::delegate::answered(hub, &to, &from);
    }
    out
}

/// The directory, with the chat this message names when it was left out: one nobody used in a day is still written to
/// and answered by its name.
fn rows_with_named(hub: &Hub, store: &mut Store, put: &Put, parent: Option<&Message>) -> Vec<Row> {
    let mut rows = directory::rows(hub, store, None);
    let named = put.to.as_deref().or(parent.map(|q| q.from.name.as_str()));
    if let Some(who) = named
        && !rows.iter().any(|r| r.name == who)
    {
        rows.extend(directory::unlisted_chat(hub, store, who));
    }
    rows
}

/// [`addressee`], among what this sender may write to.
fn seen_addressee(
    hub: &Hub,
    store: &mut Store,
    sender: &Sender,
    rows: &[Row],
    put: &Put,
    parent: Option<&Message>,
) -> Result<(Party, Option<Row>), Failure> {
    let only = |sees: &[String]| -> Vec<Row> {
        rows.iter()
            .filter(|r| sees.contains(&r.key))
            .cloned()
            .collect()
    };
    match sender {
        // What it may not see it may not write to, and no refusal says it exists.
        Sender::Crewmate(_, sees) => addressee(hub, store, &only(sees), put, parent)
            .map_err(|_| no_such_name(put.to.as_deref().unwrap_or_default())),
        // It opens a talk only with what it was told of; an answer goes back where its question came from.
        Sender::Far(_, sees) if parent.is_none() => addressee(hub, store, &only(sees), put, None),
        _ => addressee(hub, store, rows, put, parent),
    }
}

/// Whether `m` is the one answer to a question: by the one it was asked of, to the one that asked. What each of the two
/// may do does not stop it; the reader is told it is data ([`super::deliver::envelope`]).
fn answers(question: Option<&Message>, m: &Message) -> bool {
    m.kind == Kind::Say
        && question.is_some_and(|q| {
            q.kind == Kind::Ask
                && !matches!(q.state, State::Answered | State::Refused)
                && q.to.is(&m.from)
                && q.from.is(&m.to)
        })
}

/// Whether this sender may write this message to this row now.
fn may_send(
    hub: &Hub,
    store: &Store,
    sender: &Sender,
    row: Option<&Row>,
    m: &Message,
    answer: bool,
) -> Result<(), Failure> {
    let me = match sender {
        Sender::Person => return Ok(()),
        Sender::Agent(me) | Sender::Crewmate(me, _) => Some(me),
        Sender::Remote(_) | Sender::Far(..) => None,
    };
    let crewmate =
        matches!(sender, Sender::Crewmate(..)) || row.is_some_and(|r| r.crewmate.is_some());
    if crewmate && crewmates::others(hub) {
        return Err(members_now());
    }
    if store.quiet {
        return Err(quiet_now());
    }
    if let (Some(me), Some(row)) = (me, row)
        && !m.read_only
        && !answer
    {
        may_write(store, me, row)?;
    }
    Ok(())
}

/// The person sees what was stopped, once per pair and reason in ten minutes: a loop does not fill the list.
fn keep_refused(hub: &Hub, store: &mut Store, m: &mut Message, refused: &Failure, now: u64) {
    let Failure::Coded(refused) = refused else {
        return;
    };
    let Some(reason) = refused.args.get("reason").and_then(Value::as_str) else {
        return;
    };
    let said = store.messages.values().any(|o| {
        o.state == State::Refused
            && o.from.is(&m.from)
            && o.to.is(&m.to)
            && o.reason.as_deref() == Some(reason)
            && now.saturating_sub(o.sent_at) < REPEAT_MS
    });
    if said {
        return;
    }
    m.state = State::Refused;
    m.reason = Some(reason.to_string());
    if store.put(m.clone()).is_ok() {
        push(hub, store, m);
    }
}
