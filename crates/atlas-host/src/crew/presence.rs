//! Who has a crewmate's chat open, and who is typing in it (#1316).
//!
//! Presence goes through hostd, never client to client: a client says where it is (`crew_presence_set {crewmate_id, typing}`)
//! and hostd pushes `crew_presence {crewmate_id, people}` to every connection the moment the people of that chat change, so
//! the other member sees a face in the header well within two seconds. Nothing is stored: it is what the live connections
//! say, and it ends with them.
//!
//! - **A client away.** A connection that closes (`Hub::remove_subscriber`) takes its presence with it at once. A client that is
//!   still connected but has stopped saying anything (a laptop asleep behind a relay that never noticed) is dropped after
//!   [`SEEN_TTL_S`]: a client repeats its message every [`HEARTBEAT_S`] while the chat is open.
//! - **Typing** is a flag that lives [`TYPING_TTL_S`] after the last message that said it. A client sends it as someone types, at
//!   most once a second, and `typing: false` (or the next message without it) ends it sooner.
//! - **People, not connections.** Someone on a desktop and a phone is one person in the list: `typing` if either is, `device`
//!   (`desktop` or `phone`) the one that spoke last. The push says it only when the list of that chat changed: a client's
//!   repeated message that changes nothing is silent.
//! - A server with no member has no presence to share: nothing is kept and nothing is pushed, and the chat reads as it did.
//!
//! The push goes to every connection whose device may read (a viewer's phone sees who is looking; it changes nothing).

use std::collections::{BTreeMap, HashMap};
use std::sync::Weak;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};

use super::author::{Author, device_of};
use crate::server::Hub;

/// How long a chat counts as open after its client last said so (seconds).
pub const SEEN_TTL_S: u64 = 25;
/// How often a client repeats where it is while the chat is open (seconds).
pub const HEARTBEAT_S: u64 = 8;
/// How long "typing" lasts after the message that said it (seconds).
pub const TYPING_TTL_S: u64 = 5;
/// How often hostd looks for presence that ran out.
const TICK: Duration = Duration::from_secs(1);

/// One person in one chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Where they are on: `desktop` or `phone`.
    pub device: String,
    pub typing: bool,
}

/// What one client said last.
struct Seat {
    crewmate_id: String,
    who: Author,
    device: String,
    seen_ms: u64,
    /// When "typing" ends (ms); 0: not typing.
    typing_until_ms: u64,
}

#[derive(Default)]
pub(crate) struct Presence {
    /// By connection and who it speaks as (a relay carries several phones on one connection).
    seats: Mutex<HashMap<(u64, String), Seat>>,
    /// What was last pushed for each chat that had people in it.
    pushed: Mutex<HashMap<String, Vec<Person>>>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Presence {
    /// The people of the chat of `crewmate_id` at `now_ms`, one per person, by id.
    fn people(&self, crewmate_id: &str, now_ms: u64) -> Vec<Person> {
        let seats = self.seats.lock();
        let mut mine: Vec<&Seat> = seats
            .values()
            .filter(|s| s.crewmate_id == crewmate_id)
            .collect();
        mine.sort_by(|a, b| (a.who.id.as_str(), a.seen_ms).cmp(&(b.who.id.as_str(), b.seen_ms)));
        let mut out: BTreeMap<&str, Person> = BTreeMap::new();
        for s in mine {
            let typing = s.typing_until_ms > now_ms;
            out.entry(s.who.id.as_str())
                .and_modify(|p| {
                    p.typing |= typing;
                    // The sort puts the latest word last.
                    p.device.clone_from(&s.device);
                })
                .or_insert_with(|| Person {
                    id: s.who.id.clone(),
                    name: s.who.name.clone(),
                    device: s.device.clone(),
                    typing,
                });
        }
        out.into_values().collect()
    }

    /// Every chat somebody has open, with its people.
    fn rooms(&self, now_ms: u64) -> Vec<Value> {
        let ids: std::collections::BTreeSet<String> = self
            .seats
            .lock()
            .values()
            .map(|s| s.crewmate_id.clone())
            .collect();
        ids.into_iter()
            .map(|id| {
                let people = self.people(&id, now_ms);
                json!({"crewmate_id": id, "people": people})
            })
            .filter(|r| r["people"].as_array().is_some_and(|p| !p.is_empty()))
            .collect()
    }
}

/// `crew_presence_set`: connection `conn` (speaking as `origin`) has the chat of `crewmate_id` open, or none (`None`), and is
/// typing in it or not. Replies `{people, heartbeat_s}`: who is in that chat now, so a client that has just opened it knows at once,
/// and how often to repeat the message.
pub(crate) fn set(
    hub: &Hub,
    conn: u64,
    origin: &str,
    crewmate_id: Option<String>,
    typing: bool,
) -> Result<Value, String> {
    if !hub.crew.members.active() {
        return Ok(json!({"people": [], "heartbeat_s": HEARTBEAT_S}));
    }
    let p = &hub.crew.presence;
    let key = (conn, origin.to_string());
    let now = now_ms();
    let before = p.seats.lock().get(&key).map(|s| s.crewmate_id.clone());
    match &crewmate_id {
        None => {
            p.seats.lock().remove(&key);
        }
        Some(id) => {
            if !hub.crew.store.list_crewmates().iter().any(|c| &c.id == id) {
                return Err(format!("crewmate {id} not found"));
            }
            let who = Author::member(hub, origin);
            let device = device_of(hub, origin)
                .filter(|d| *d != "telegram")
                .unwrap_or("desktop")
                .to_string();
            let seat = Seat {
                crewmate_id: id.clone(),
                who,
                device,
                seen_ms: now,
                typing_until_ms: if typing { now + TYPING_TTL_S * 1000 } else { 0 },
            };
            p.seats.lock().insert(key, seat);
        }
    }
    // Tell the chat that changed, and the one that was left.
    let mut changed: Vec<String> = crewmate_id.iter().cloned().collect();
    if let Some(b) = before
        && !changed.contains(&b)
    {
        changed.push(b);
    }
    for id in &changed {
        publish(hub, id, now);
    }
    let people = crewmate_id.map_or_else(Vec::new, |id| p.people(&id, now));
    Ok(json!({"people": people, "heartbeat_s": HEARTBEAT_S}))
}

/// `crew_presence`: every chat somebody has open.
pub(crate) fn read(hub: &Hub) -> Value {
    json!({"rooms": hub.crew.presence.rooms(now_ms())})
}

/// Push the people of `crewmate_id` when they are not what was last pushed for it.
fn publish(hub: &Hub, crewmate_id: &str, now: u64) {
    let p = &hub.crew.presence;
    let people = p.people(crewmate_id, now);
    {
        let mut pushed = p.pushed.lock();
        let last = pushed
            .get(crewmate_id)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if last == people.as_slice() {
            return;
        }
        if people.is_empty() {
            pushed.remove(crewmate_id);
        } else {
            pushed.insert(crewmate_id.to_string(), people.clone());
        }
    }
    hub.broadcast(crate::crew::events::presence(crewmate_id, &people));
}

/// A connection ended: its presence goes with it.
pub(crate) fn gone(hub: &Hub, conn: u64) {
    let p = &hub.crew.presence;
    let left: Vec<String> = {
        let mut seats = p.seats.lock();
        let keys: Vec<(u64, String)> = seats.keys().filter(|(c, _)| *c == conn).cloned().collect();
        keys.into_iter()
            .filter_map(|k| seats.remove(&k))
            .map(|s| s.crewmate_id)
            .collect()
    };
    let now = now_ms();
    for id in left.iter().collect::<std::collections::BTreeSet<_>>() {
        publish(hub, id, now);
    }
}

/// Drop what ran out at `now_ms` (a client that stopped saying where it is, typing that was not repeated) and push the chats it
/// changed. `start` runs it every second; a test calls it with a clock of its own.
pub(crate) fn sweep(hub: &Hub, now_ms: u64) {
    let p = &hub.crew.presence;
    let mut changed: std::collections::BTreeSet<String> = Default::default();
    {
        let mut seats = p.seats.lock();
        seats.retain(|_, s| {
            let alive = s.seen_ms + SEEN_TTL_S * 1000 > now_ms;
            if !alive {
                changed.insert(s.crewmate_id.clone());
            }
            alive
        });
        for s in seats.values_mut() {
            if s.typing_until_ms != 0 && s.typing_until_ms <= now_ms {
                s.typing_until_ms = 0;
                changed.insert(s.crewmate_id.clone());
            }
        }
    }
    for id in changed {
        publish(hub, &id, now_ms);
    }
}

/// Run [`sweep`] until hostd stops.
pub(crate) fn start(hub: Weak<Hub>) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let Some(h) = hub.upgrade() else { return };
            if !h.crew.presence.seats.lock().is_empty() {
                sweep(&h, now_ms());
            }
        }
    });
}
