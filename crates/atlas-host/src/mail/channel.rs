//! What a channel (`crate::channels`) asks of the mail: one record per message to a member, delivered and followed like
//! any other. The person's need no rule; one that wakes a member for another's words goes by the rules of an agent's.

use atlas_core::heavy::now_ms;
use atlas_core::progress::Failure;

use super::directory::{self, Row};
use super::send::{hold_back, may_write, quiet_now, receiver};
use super::store::{Kind, Message, Party, State, Store};
use super::{Agent, WAITS_MS, crewmates, end, read, refusal};
use crate::server::Hub;

/// The row of the crewmate `id`, here or on a server of the person's.
pub(crate) fn crewmate_row(hub: &Hub, id: &str) -> Option<Row> {
    hub.mail.with(hub, |store| {
        directory::rows(hub, store, None)
            .into_iter()
            .find(|r| r.crewmate.as_deref() == Some(id))
    })
}

/// The directory.
pub(crate) fn rows(hub: &Hub) -> Vec<Row> {
    hub.mail
        .with(hub, |store| directory::rows(hub, store, None))
}

/// The row of the session `key`.
pub(crate) fn row_of(hub: &Hub, key: &str) -> Option<Row> {
    rows(hub).into_iter().find(|r| r.key == key)
}

/// The row of the agent that is calling, listed even before a hook of it.
pub(crate) fn calling_row(hub: &Hub, agent: &Agent) -> Option<Row> {
    hub.mail.with(hub, |store| {
        directory::rows(hub, store, Some(agent))
            .into_iter()
            .find(|r| r.key == agent.key)
    })
}

/// The agent of this computer named `who`, or why there is none.
pub(crate) fn named(hub: &Hub, who: &str) -> Result<Row, Failure> {
    hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, None);
        receiver(hub, store, &rows, who)
    })
}

/// Refused while a person keeps the agents from writing to each other.
pub(crate) fn talking(hub: &Hub) -> Result<(), Failure> {
    match hub.mail.with(hub, |store| store.quiet) {
        true => Err(quiet_now()),
        false => Ok(()),
    }
}

/// Why the crewmate of `from` may not be in one conversation with the agent of `to`; any other agent may.
pub(crate) fn may_meet(hub: &Hub, from: &str, to: &str, open: bool) -> Result<(), Failure> {
    hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, None);
        let row = |key: &str| rows.iter().find(|r| r.key == key);
        match (row(from), row(to)) {
            (Some(from), Some(to)) => crewmates::may_name(hub, store, &rows, from, to, open),
            // One that ended says nothing and reads nothing.
            _ => Ok(()),
        }
    })
}

/// Why the agent of the session `from` may not wake the one of `to`; `open`: a crewmate's task may reach the person's
/// agents.
pub(crate) fn may_name(hub: &Hub, from: &str, to: &str, open: bool) -> Result<(), Failure> {
    hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, None);
        allowed(hub, store, &rows, (from, to), open)
    })
}

fn allowed(
    hub: &Hub,
    store: &Store,
    rows: &[Row],
    (from, to): (&str, &str),
    open: bool,
) -> Result<(), Failure> {
    let row = |key: &str| rows.iter().find(|r| r.key == key);
    let (Some(from), Some(to)) = (row(from), row(to)) else {
        return Err(refusal(
            "ended",
            "atlas agent ls",
            "that agent's session ended",
        ));
    };
    crewmates::may_name(hub, store, rows, from, to, open)?;
    may_write(store, from, to)
}

/// Whether the task behind the crewmate's answer to the message `id` may reach the person's agents.
pub(crate) fn channel_opened(hub: &Hub, id: &str) -> bool {
    hub.mail.with(hub, |store| {
        let m = store.messages.get(id);
        m.and_then(|m| {
            let crewmate = m.to.key.as_deref()?.strip_prefix("crewmate:")?;
            hub.crew.store.task(crewmate, m.task.as_deref()?)
        })
        .is_some_and(|t| crewmates::opens_for(&t))
    })
}

/// The channel of the message `id`, when it was sent to the session `key`.
pub(crate) fn channel_of(hub: &Hub, id: &str, key: &str) -> Option<String> {
    hub.mail.with(hub, |store| {
        let m = store.messages.get(id)?;
        (m.to.key.as_deref() == Some(key)).then(|| m.channel.clone())?
    })
}

/// Its receiver answered the message `id` in the channel.
pub(crate) fn channel_answered(hub: &Hub, id: &str) {
    hub.mail.with(hub, |store| {
        end(hub, store, id, State::Answered, None);
    });
}

/// Keep a message of the channel `channel` for `to` (`(key, name)`), from the person or from the agent `from`
/// (`(key, name, open)`). Replies its id; the mail's tick delivers it.
pub(crate) fn channel_send(
    hub: &Hub,
    channel: &str,
    to: (&str, &str),
    from: Option<(&str, &str, bool)>,
    text: String,
    client_id: &str,
) -> Result<String, Failure> {
    let now = now_ms();
    hub.mail.with(hub, |store| {
        let mut read_only = false;
        let mut level = None;
        if let Some((from_key, _, open)) = from {
            let rows = directory::rows(hub, store, None);
            allowed(hub, store, &rows, (from_key, to.0), open)?;
            let level_of = |key: &str| rows.iter().find(|r| r.key == key).map(|r| r.level);
            read_only = to.0.starts_with("crewmate:") && level_of(from_key) < level_of(to.0);
            level = level_of(from_key).filter(|_| !read_only);
        }
        let party = |(key, name): (&str, &str)| Party {
            name: name.into(),
            key: Some(key.into()),
        };
        let mut m = Message {
            id: atlas_core::sys::random_hex(4).map_err(|e| Failure::from(e.to_string()))?,
            channel: Some(channel.into()),
            client_id: Some(client_id.into()),
            from: from.map_or_else(Party::person, |(key, name, _)| party((key, name))),
            to: party(to),
            kind: Kind::Say,
            text,
            reply_to: None,
            sent_at: now,
            expires_at: now.saturating_add(WAITS_MS),
            state: State::Waiting,
            reason: None,
            nudged: false,
            level,
            not_before: 0,
            delivered_at: None,
            read_at: None,
            tries: 0,
            task: None,
            read_only,
        };
        if from.is_some() {
            hold_back(store, &mut m, now);
        }
        let id = m.id.clone();
        store
            .put(m)
            .map_err(|e| Failure::from(format!("cannot keep the message: {e}")))?;
        hub.mail.wake.notify_one();
        Ok(id)
    })
}

/// How a channel's message stands.
pub(crate) struct Sent {
    /// Still on its way or being worked on.
    pub open: bool,
    /// The receiver has it.
    pub read: bool,
    pub why: Option<String>,
    /// The words of a reply to it (a crewmate's answer).
    pub reply: Option<String>,
}

pub(crate) fn channel_state(hub: &Hub, id: &str) -> Option<Sent> {
    hub.mail.with(hub, |store| {
        let reply = store
            .messages
            .values()
            .find(|m| m.reply_to.as_deref() == Some(id))
            .map(|m| m.text.clone());
        let m = store.messages.get(id)?;
        Some(Sent {
            open: m.open(),
            read: matches!(m.state, State::Read | State::Answered),
            why: m.reason.clone(),
            reply,
        })
    })
}

/// The turn that took it ended.
pub(crate) fn channel_done(hub: &Hub, id: &str, done: bool) {
    hub.mail.with(hub, |store| {
        if done {
            super::delivered(hub, store, id);
            read(hub, store, id);
        } else if store.messages.get(id).is_some_and(Message::open) {
            end(hub, store, id, State::Refused, Some("failed"));
        }
    });
}

/// The person took it back. A crewmate's task of it is cancelled.
pub(crate) fn channel_stop(hub: &Hub, id: &str) {
    let task = hub.mail.with(hub, |store| {
        let m = store.messages.get(id).filter(|m| m.open())?.clone();
        end(hub, store, id, State::Refused, Some("stopped"));
        let crewmate = m.to.key?.strip_prefix("crewmate:")?.to_string();
        Some((crewmate, m.task?))
    });
    if let Some((crewmate, task)) = task
        && let Err(e) = crate::crew::handlers::tasks::cancel(hub, crewmate, task, None)
    {
        // i18n-ignore: log
        eprintln!("atlas hostd: channel stop: {e}");
    }
}
