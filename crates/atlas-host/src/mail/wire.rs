//! A message as the app, the CLI and MCP read it, and the push of each change of it.

use serde::Serialize;
use serde_json::json;

use super::directory::{self, Row};
use super::store::{Kind, Message, Party, State, Store};
use crate::server::Hub;

/// A message as the app, the CLI and MCP read it (`apps/desktop/src/lib/__fixtures__/agent-mail.json`).
#[derive(Debug, Serialize)]
pub(crate) struct AgentMail {
    id: String,
    from: String,
    to: String,
    /// The terminal or chat of each end, while it lives on this computer.
    #[serde(skip_serializing_if = "Option::is_none")]
    from_tab: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to_tab: Option<String>,
    kind: Kind,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_to: Option<String>,
    /// The crewmate task a message made, or a reply comes from.
    #[serde(skip_serializing_if = "Option::is_none")]
    task: Option<String>,
    at: u64,
    state: State,
    /// Why it waits or was refused, as a code the reader has words for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) why: Option<&'static str>,
}

/// The code of a refusal's reason, for a message that was kept.
fn why_of(reason: &str) -> Option<&'static str> {
    match reason {
        "loop" | "rate" => Some("limit"),
        "repeated" => Some("repeat"),
        "quiet" => Some("quiet"),
        "members" => Some("permission"),
        "more_power" => Some("permission"),
        "ended" => Some("ended"),
        _ => None,
    }
}

impl AgentMail {
    pub(super) fn of(m: &Message, rows: &[Row], quiet: bool) -> Self {
        let row = |p: &Party| rows.iter().find(|r| p.key.as_ref() == Some(&r.key));
        let to = row(&m.to);
        let why = match m.state {
            State::Refused => m.reason.as_deref().and_then(why_of),
            State::Waiting if quiet && !m.from.is_person() => Some("quiet"),
            State::Waiting => to.and_then(|r| match r.state {
                "waiting" => Some("permission"),
                _ if r.draft => Some("draft"),
                "working" => Some("busy"),
                _ => None,
            }),
            _ => None,
        };
        Self {
            id: m.id.clone(),
            from: m.from.name.clone(),
            to: m.to.name.clone(),
            from_tab: row(&m.from).and_then(Row::tab),
            to_tab: to.and_then(Row::tab),
            kind: m.kind,
            text: m.text.clone(),
            reply_to: m.reply_to.clone(),
            task: m.task.clone(),
            at: m.sent_at,
            state: m.state,
            why,
        }
    }
}

/// Tell the clients of a message's new state. It goes where the chats' own words go: never to a crewmate's client.
pub(super) fn push(hub: &Hub, store: &mut Store, m: &Message) {
    hub.mail.wake.notify_one();
    let rows = directory::rows(hub, store, None);
    // `ev` routes it in hostd and the desktop; `event` is the app's name for it.
    hub.broadcast_text(
        crate::protocol::PUSH_CHAT,
        json!({"ev": "agent_mail", "event": "agent_mail", "mail": AgentMail::of(m, &rows, store.quiet)})
            .to_string(),
    );
}
