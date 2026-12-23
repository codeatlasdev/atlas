//! Did a result reach you (#1221): one line per person and channel on the task a message was about (`Task::deliveries`).
//! A line holds codes and times only, never the message: what was said is the task's `result` or card.

use serde::{Deserialize, Serialize};

use crate::server::Hub;

/// What happened to the latest message about a task, for one person on one channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    Sent,
    Failed,
    /// Waits: quiet hours, or a burst window that will tell it with the others.
    Held,
    /// There was nowhere to send it.
    Skipped,
    #[serde(other)]
    Unknown,
}

/// Why it is not simply `sent`.
pub(crate) mod reason {
    /// Telegram 403: the person blocked the bot or left the chat.
    pub const BLOCKED: &str = "blocked";
    pub const RATE_LIMITED: &str = "rate_limited";
    /// Any other 4xx.
    pub const REJECTED: &str = "rejected";
    pub const SERVER: &str = "server";
    pub const NETWORK: &str = "network";
    pub const NO_CHAT: &str = "no_chat";
    pub const NO_PHONE: &str = "no_phone";
    /// The phone is connected: it sees the change live and gets no push.
    pub const CONNECTED: &str = "connected";
    /// The same phone was pushed the same kind a moment ago.
    pub const RECENT: &str = "recent";
    /// Push is turned off on this server (`ATLAS_PUSH_RELAY=off`).
    pub const OFF: &str = "off";
    /// The relay no longer accepts the phone's token.
    pub const EXPIRED: &str = "expired";
    pub const QUIET_HOURS: &str = "quiet_hours";
    pub const FOLDED: &str = "folded";
}

/// The most times one message is sent again after a network error, a server error or (Telegram) a 429 with a wait.
/// Another 4xx is final.
pub(crate) const RETRIES: u32 = 2;

/// The wait before the `n`th of those sends after a network or server error: 1 s, then 2 s.
pub(crate) async fn backoff(n: u32) {
    let first = if cfg!(test) { 10 } else { 1000 };
    tokio::time::sleep(std::time::Duration::from_millis(
        first << n.saturating_sub(1),
    ))
    .await;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivery {
    /// `owner`, or a member's id.
    pub who: String,
    /// `telegram` or `push`.
    pub channel: String,
    pub state: DeliveryState,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The HTTP status of a refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// When a held message goes, or when a rate limit ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<u64>,
    /// How many reports the one message stood for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

impl Delivery {
    pub(crate) fn new(who: &str, channel: &str, state: DeliveryState, why: Option<&str>) -> Self {
        Self {
            who: who.to_string(),
            channel: channel.to_string(),
            state,
            at: crate::crew::notify::now(),
            reason: why.map(str::to_string),
            status: None,
            until: None,
            count: None,
        }
    }
}

/// Put `d` on each of `task_ids`, in place of the line of the same person and channel, and tell the clients.
pub(crate) fn record(hub: &Hub, crewmate_id: &str, task_ids: &[String], d: &Delivery) {
    for id in task_ids.iter().filter(|id| !id.is_empty()) {
        let stored = hub.crew.store.update_task(crewmate_id, id, |t| {
            match t
                .deliveries
                .iter_mut()
                .find(|x| x.who == d.who && x.channel == d.channel)
            {
                Some(x) => *x = d.clone(),
                None => t.deliveries.push(d.clone()),
            }
            Ok(())
        });
        match stored {
            Ok(Some((task, ()))) => {
                hub.broadcast_task(crewmate_id, &task);
                if let Some(hub) = hub.crew.hub_arc() {
                    hub.crew.attention.poke(hub.clone());
                }
            }
            Ok(None) => {}
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: cannot record a delivery of task {id}: {e}");
            }
        }
    }
}
