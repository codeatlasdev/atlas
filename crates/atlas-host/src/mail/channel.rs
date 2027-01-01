//! What a channel (`crate::channels`) asks of the mail: one record per message to a member, delivered and followed like
//! any other. The person's need no rule; one that wakes a member for another's words goes by the rules of an agent's.

use atlas_core::heavy::now_ms;
use atlas_core::progress::Failure;

use super::directory::{self, Row};
use super::send::may_write;
use super::store::{Kind, Message, Party, State};
use super::{WAITS_MS, end, read, refusal};
use crate::server::Hub;

/// The row of the crewmate `id`, here or on a server of the person's.
pub(crate) fn crewmate_row(hub: &Hub, id: &str) -> Option<Row> {
    hub.mail.with(hub, |store| {
        directory::rows(hub, store, None)
            .into_iter()
            .find(|r| r.crewmate.as_deref() == Some(id))
    })
}

/// Keep a message of the channel `channel` for `to` (`(key, name)`), from the person or from the agent `from`. Replies
/// its id; the mail's tick delivers it.
pub(crate) fn channel_send(
    hub: &Hub,
    channel: &str,
    to: (&str, &str),
    from: Option<(&str, &str)>,
    text: String,
    client_id: &str,
) -> Result<String, Failure> {
    let now = now_ms();
    hub.mail.with(hub, |store| {
        let mut read_only = false;
        if let Some((from_key, _)) = from {
            let rows = directory::rows(hub, store, None);
            let row = |key: &str| rows.iter().find(|r| r.key == key);
            let (Some(from), Some(to)) = (row(from_key), row(to.0)) else {
                return Err(refusal(
                    "ended",
                    "atlas agent ls",
                    "that agent's session ended",
                ));
            };
            may_write(store, from, to)?;
            read_only = to.crewmate.is_some() && from.level < to.level;
        }
        let party = |(key, name): (&str, &str)| Party {
            name: name.into(),
            key: Some(key.into()),
        };
        let m = Message {
            id: atlas_core::sys::random_hex(4).map_err(|e| Failure::from(e.to_string()))?,
            channel: Some(channel.into()),
            client_id: Some(client_id.into()),
            from: from.map_or_else(Party::person, party),
            to: party(to),
            kind: Kind::Say,
            text,
            reply_to: None,
            sent_at: now,
            expires_at: now.saturating_add(WAITS_MS),
            state: State::Waiting,
            reason: None,
            nudged: false,
            depth: u8::from(from.is_some()),
            delivered_at: None,
            read_at: None,
            tries: 0,
            task: None,
            read_only,
        };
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
