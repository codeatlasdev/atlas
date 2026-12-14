//! Binding a hook call of an isolated crewmate to the task that makes it (issue #951).
//!
//! The crewmate's token says which crewmate calls; the pane key in the request says which task, and the caller wrote
//! it. For an isolated crewmate hostd therefore asks the spawn helper which live task holds the loopback connection
//! (`spawn::peer_task`: the kernel's table, then the task each holder descends from) and serves the request only when
//! that is the task the pane names. A process an ended task left behind descends from no live task, so it is refused
//! with no revocation step. The pure rules are `agents::hook_auth::bind`.
//!
//! A helper that does not advertise `peer_task` (older than this hostd, not restarted since an update) is not asked:
//! requests are served as before, and the crew audit says so once per start (`hook_binding_off`). Any other failure
//! (helper down, a reply that is an error, a connection not found, nobody or two tasks holding it) is a refusal.

use std::net::SocketAddr;

use crate::agents::hook_auth::Claim;
use crate::server::Hub;

/// What to do with a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Serve it. `bound`: the kernel said which task made the call, so the pane key it carries is a fact, not a claim
    /// (`false`: not bindable here, a crewmate that is not isolated or a helper that cannot say).
    Serve { bound: bool },
    /// `403`, with the reason code for the audit.
    #[cfg_attr(not(unix), allow(dead_code))]
    Refuse(String),
}

/// What hostd knows about the helper's ability, asked once and then only when it was missing.
#[derive(Default)]
pub(crate) struct Binder {
    #[cfg(unix)]
    mode: parking_lot::Mutex<Mode>,
    /// Lookups in flight, by crewmate.
    #[cfg(unix)]
    in_flight: std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<String, usize>>>,
    /// Calls waiting for a place among the lookups, by crewmate.
    #[cfg(unix)]
    waiting: std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<String, usize>>>,
}

/// How many calls of one crewmate may wait for a lookup place.
#[cfg(unix)]
pub(crate) const MAX_WAITING: usize = 16;

/// How long a call waits for a lookup place before it is refused.
#[cfg(unix)]
pub(crate) const MAX_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// A place among a crewmate's waiting calls, given back on drop.
#[cfg(unix)]
struct Waiting {
    id: String,
    n: std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<String, usize>>>,
}

#[cfg(unix)]
impl Drop for Waiting {
    fn drop(&mut self) {
        let mut n = self.n.lock();
        if let Some(c) = n.get_mut(&self.id) {
            *c -= 1;
            if *c == 0 {
                n.remove(&self.id);
            }
        }
    }
}

/// How many lookups of one crewmate run at once.
#[cfg(unix)]
pub(crate) const MAX_IN_FLIGHT: usize = 2;

/// A place among a crewmate's lookups, given back on drop.
#[cfg(unix)]
struct Slot {
    id: String,
    n: std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<String, usize>>>,
}

#[cfg(unix)]
impl Drop for Slot {
    fn drop(&mut self) {
        let mut n = self.n.lock();
        if let Some(c) = n.get_mut(&self.id) {
            *c -= 1;
            if *c == 0 {
                n.remove(&self.id);
            }
        }
    }
}

#[cfg(unix)]
#[derive(Default, Clone, Copy)]
enum Mode {
    #[default]
    Unknown,
    On,
    /// The helper lacks the capability; asked again after [`RECHECK`] (the operator may have restarted it).
    Off(std::time::Instant),
}

/// How often a call asks again when the helper says it is busy, and how long it waits between asks.
#[cfg(unix)]
pub(crate) const BUSY_TRIES: usize = 8;
#[cfg(unix)]
pub(crate) const BUSY_PAUSE: std::time::Duration = std::time::Duration::from_millis(25);

/// How long a call goes on asking again after a `Busy` or `Slow` answer, whatever the count: the pauses are small, a lookup
/// that answers late is not.
#[cfg(unix)]
pub(crate) const RETRY_FOR: std::time::Duration = MAX_WAIT;

/// Why a helper's answer is worth asking again for a moment: it is full, or its lookup ran out of time by a little.
#[cfg(unix)]
fn retry_reason(e: &std::io::Error) -> Option<&'static str> {
    use crate::crew::spawn::client::{is_busy, is_slow};
    if is_busy(e) {
        Some("helper_busy")
    } else if is_slow(e) {
        Some("helper_slow")
    } else {
        None
    }
}

/// How long a helper that lacks the capability is believed.
#[cfg(unix)]
const RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

/// What the kernel and the helper said about the connection of a call, asked once as the call is admitted (before its body is
/// read: what the call holds is counted for the task it came from from then on) and decided on, with the pane key the body
/// claims, by [`Lookup::verdict`].
pub(crate) struct Lookup(Found);

#[cfg_attr(not(unix), allow(dead_code))]
enum Found {
    /// Nothing to bind to: a crewmate that is not isolated, a helper that cannot say.
    NotBindable,
    /// Refused whatever the claim is (the lookup could not be made, or the helper failed).
    Refused(String),
    /// The helper's answer: `holders` processes hold the socket, `tasks` are the live tasks they descend from.
    Seen {
        user: String,
        holders: usize,
        tasks: Vec<crate::crew::spawn::protocol::TaskRef>,
    },
}

impl Lookup {
    /// Where what the call holds is counted: `Some(Some(task))` the live task of the crewmate that holds the connection,
    /// `Some(None)` a call the kernel could not attribute to one (a process an ended task left behind, a socket two tasks
    /// hold, a refusal), `None` no binding exists here (counted for the crewmate alone, as its processes are one user's).
    pub(crate) fn task(&self) -> Option<Option<&str>> {
        match &self.0 {
            Found::NotBindable => None,
            Found::Refused(_) => Some(None),
            Found::Seen { user, tasks, .. } => match tasks.as_slice() {
                [one] if one.user == *user => Some(Some(one.task.as_str())),
                _ => Some(None),
            },
        }
    }

    /// May a request that claims `claim` be served?
    pub(crate) fn verdict(self, claim: Claim<'_>) -> Verdict {
        match self.0 {
            Found::NotBindable => Verdict::Serve { bound: false },
            Found::Refused(why) => Verdict::Refuse(why),
            Found::Seen {
                user,
                holders,
                tasks,
            } => match crate::agents::hook_auth::bind(&user, claim, holders, &tasks) {
                Ok(()) => Verdict::Serve { bound: true },
                Err(r) => Verdict::Refuse(r.code().to_string()),
            },
        }
    }
}

impl Binder {
    /// Ask who made a request of crewmate `crewmate_id`'s own token over the connection `peer` -> `local`.
    #[cfg(unix)]
    pub(crate) async fn lookup(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        peer: SocketAddr,
        local: SocketAddr,
    ) -> Lookup {
        use crate::crew::spawn::client::Client;
        let store = &hub.crew.store;
        let Some((setup, iso)) = store.isolation().zip(store.isolated(crewmate_id)) else {
            // No helper: crewmates share the crew user, and there is nothing to bind to.
            return Lookup(Found::NotBindable);
        };
        let client = Client::at(&setup.socket);
        // At most `MAX_IN_FLIGHT` lookups of one crewmate at once: a crewmate's processes can post as fast as they like,
        // and every lookup holds a blocking thread of hostd and the helper's time. A call over the cap waits a moment (a
        // task that makes three tool calls at once is normal and a lookup takes milliseconds), but only a few may wait and
        // none for long: the rest are refused, so a flood from one crewmate costs that crewmate's calls only (#951, F3).
        let Some(_slot) = self.acquire(crewmate_id).await else {
            return Lookup(Found::Refused("busy".into()));
        };
        // After the place, so a helper that hangs holds at most this crewmate's few places for its 10 s, not every request.
        if !self.capable(hub, &client).await {
            return Lookup(Found::NotBindable);
        }
        let mut tries = 0;
        let started = std::time::Instant::now();
        let found = loop {
            let (c, user) = (client.clone(), iso.user.clone());
            match tokio::task::spawn_blocking(move || c.peer_task(&user, peer, local)).await {
                Ok(Ok(f)) => break f,
                // The helper runs as many lookups as it allows (every crewmate counts), or its lookup ran out of time by a
                // little: a lookup takes milliseconds, so a call tries again a few times, for [`RETRY_FOR`] at the most,
                // before it is refused (with its own reason: a full helper and a slow machine are not the same to an owner).
                Ok(Err(e)) if retry_reason(&e).is_some() => {
                    tries += 1;
                    if tries >= BUSY_TRIES || started.elapsed() >= RETRY_FOR {
                        return Lookup(Found::Refused(
                            retry_reason(&e).unwrap_or("helper_busy").into(),
                        ));
                    }
                    tokio::time::sleep(BUSY_PAUSE).await;
                }
                Ok(Err(e)) => {
                    // An older helper (one that was replaced, or that does not know the request and closes the connection)
                    // is found out by asking what it can do again on the next call. A timeout or another failure is not
                    // that: it is refused, and does not make every call after it ask again.
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionAborted | std::io::ErrorKind::InvalidData
                    ) {
                        *self.mode.lock() = Mode::Unknown;
                    }
                    return Lookup(Found::Refused(format!("helper_error: {e}")));
                }
                Err(e) => return Lookup(Found::Refused(format!("helper_error: {e}"))),
            }
        };
        Lookup(Found::Seen {
            user: iso.user,
            holders: found.holders,
            tasks: found.tasks,
        })
    }

    #[cfg(not(unix))]
    pub(crate) async fn lookup(
        &self,
        _hub: &Hub,
        _crewmate_id: &str,
        _peer: SocketAddr,
        _local: SocketAddr,
    ) -> Lookup {
        Lookup(Found::NotBindable)
    }

    /// [`Binder::slot`], waiting up to [`MAX_WAIT`] for one when the crewmate has [`MAX_IN_FLIGHT`] running, unless
    /// [`MAX_WAITING`] of its calls already wait (then `None` at once).
    #[cfg(unix)]
    async fn acquire(&self, id: &str) -> Option<Slot> {
        if let Some(s) = self.slot(id) {
            return Some(s);
        }
        let _waiting = self.waiting(id)?;
        let end = std::time::Instant::now() + MAX_WAIT;
        while std::time::Instant::now() < end {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            if let Some(s) = self.slot(id) {
                return Some(s);
            }
        }
        None
    }

    /// A place among the calls of `id` that wait for a lookup, or `None` when [`MAX_WAITING`] already do.
    #[cfg(unix)]
    fn waiting(&self, id: &str) -> Option<Waiting> {
        let mut n = self.waiting.lock();
        let c = n.entry(id.to_string()).or_default();
        if *c >= MAX_WAITING {
            return None;
        }
        *c += 1;
        Some(Waiting {
            id: id.to_string(),
            n: self.waiting.clone(),
        })
    }

    /// A place for one more lookup of `id`, or `None` when it has [`MAX_IN_FLIGHT`] running.
    #[cfg(unix)]
    fn slot(&self, id: &str) -> Option<Slot> {
        let mut n = self.in_flight.lock();
        let c = n.entry(id.to_string()).or_default();
        if *c >= MAX_IN_FLIGHT {
            return None;
        }
        *c += 1;
        Some(Slot {
            id: id.to_string(),
            n: self.in_flight.clone(),
        })
    }

    /// Whether the helper answers `PeerTask`. Asked through its `Version` reply (`caps`), never by trying the request
    /// and reading an error: a helper that does not know a request closes the connection.
    #[cfg(unix)]
    async fn capable(&self, hub: &Hub, client: &crate::crew::spawn::client::Client) -> bool {
        match *self.mode.lock() {
            Mode::On => return true,
            Mode::Off(at) if at.elapsed() < RECHECK => return false,
            _ => {}
        }
        let c = client.clone();
        let about = tokio::task::spawn_blocking(move || c.about()).await;
        let Ok(Ok(about)) = about else {
            // Down or slow: not a missing capability. Asked again next call, and the call that needs it is refused
            // by its own `peer_task` failing.
            return true;
        };
        let yes = about
            .caps
            .iter()
            .any(|c| c == crate::crew::spawn::protocol::CAP_PEER_TASK);
        let was = std::mem::replace(
            &mut *self.mode.lock(),
            if yes {
                Mode::On
            } else {
                Mode::Off(std::time::Instant::now())
            },
        );
        for w in &about.warnings {
            hub.crew.audit.record(
                None,
                "hook_binding_warning",
                serde_json::json!({ "warning": w }),
            );
        }
        if !yes && matches!(was, Mode::Unknown) {
            hub.crew.audit.record(
                None,
                "hook_binding_off",
                serde_json::json!({
                    "code": CODE_OFF,
                    "helper_version": about.version,
                    "reason": "the spawn helper does not advertise peer_task: hook calls are not bound to their task until it is restarted (atlas crew install)",
                }),
            );
        }
        yes
    }
}

/// The machine reason of the audit line when the helper cannot bind.
#[cfg(unix)]
pub(crate) const CODE_OFF: &str = "crew.hook_binding.off";

/// The machine reason of the audit line of a refused request.
pub(crate) const CODE_REFUSED: &str = "crew.hook_binding.refused";

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    // F3: one crewmate cannot have more than `MAX_IN_FLIGHT` lookups running; another crewmate is not counted against it,
    // and a place comes back when a lookup ends.
    #[test]
    fn a_crewmate_has_at_most_two_lookups_in_flight_and_the_others_are_not_counted() {
        let b = Binder::default();
        let a1 = b.slot("a").unwrap();
        let a2 = b.slot("a").unwrap();
        assert!(b.slot("a").is_none(), "a third lookup of one crewmate");
        assert!(b.slot("b").is_some(), "another crewmate's is its own");
        drop(a1);
        let a3 = b.slot("a").unwrap();
        assert!(b.slot("a").is_none());
        drop((a2, a3));
        assert!(
            b.in_flight.lock().get("a").is_none(),
            "nothing is kept for a crewmate with none running"
        );
    }

    // A burst of calls from one task (three tool calls at once) is served, not refused: calls over the cap wait for a place.
    // Only [`MAX_WAITING`] may wait, and for [`MAX_WAIT`] at most: a flood is refused.
    #[tokio::test]
    async fn a_burst_waits_for_a_place_and_a_flood_is_refused() {
        let b = Binder::default();
        let (a1, a2) = (b.slot("a").unwrap(), b.slot("a").unwrap());
        // A third call waits and gets the place a running lookup gives back.
        let third = b.acquire("a");
        let release = async {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            drop(a1);
        };
        let (got, ()) = tokio::join!(third, release);
        let _a3 = got.expect("a call over the cap waits for a place");
        // MAX_WAITING calls already waiting: the next is refused at once, without waiting.
        let waiters: Vec<_> = (0..MAX_WAITING).map(|_| b.waiting("a").unwrap()).collect();
        let t = std::time::Instant::now();
        assert!(b.acquire("a").await.is_none());
        assert!(
            t.elapsed() < std::time::Duration::from_millis(500),
            "refused at once"
        );
        drop(waiters);
        assert!(b.waiting.lock().get("a").is_none());
        drop(a2);
    }
}
