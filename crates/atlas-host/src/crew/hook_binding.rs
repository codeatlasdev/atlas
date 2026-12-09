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
    /// Serve it: bound to its task, or not bindable here.
    Serve,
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

/// How long a helper that lacks the capability is believed.
#[cfg(unix)]
const RECHECK: std::time::Duration = std::time::Duration::from_secs(30);

impl Binder {
    /// Whether a request of crewmate `crewmate_id`'s own token, made over the connection `peer` -> `local`, may be
    /// served as the task `claim` names.
    #[cfg(unix)]
    pub(crate) async fn check(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        claim: Claim<'_>,
        peer: SocketAddr,
        local: SocketAddr,
    ) -> Verdict {
        use crate::crew::spawn::client::Client;
        let store = &hub.crew.store;
        let Some((setup, iso)) = store.isolation().zip(store.isolated(crewmate_id)) else {
            // No helper: crewmates share the crew user, and there is nothing to bind to.
            return Verdict::Serve;
        };
        let client = Client::at(&setup.socket);
        if !self.capable(hub, &client).await {
            return Verdict::Serve;
        }
        // At most `MAX_IN_FLIGHT` lookups of one crewmate at once: a crewmate's processes can post as fast as they like,
        // and every lookup holds a blocking thread of hostd and the helper's time. What is over the cap is refused, so a
        // flood from one crewmate costs that crewmate's calls only (#951, F3 of the review).
        let Some(_slot) = self.slot(crewmate_id) else {
            return Verdict::Refuse("busy".into());
        };
        let (c, user) = (client.clone(), iso.user.clone());
        let found = match tokio::task::spawn_blocking(move || c.peer_task(&user, peer, local)).await
        {
            Ok(Ok(f)) => f,
            Ok(Err(e)) => return Verdict::Refuse(format!("helper_error: {e}")),
            Err(e) => return Verdict::Refuse(format!("helper_error: {e}")),
        };
        match crate::agents::hook_auth::bind(&iso.user, claim, found.holders, &found.tasks) {
            Ok(()) => Verdict::Serve,
            Err(r) => Verdict::Refuse(r.code().to_string()),
        }
    }

    #[cfg(not(unix))]
    pub(crate) async fn check(
        &self,
        _hub: &Hub,
        _crewmate_id: &str,
        _claim: Claim<'_>,
        _peer: SocketAddr,
        _local: SocketAddr,
    ) -> Verdict {
        Verdict::Serve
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
}
