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
        let c = client.clone();
        let found = match tokio::task::spawn_blocking(move || c.peer_task(peer, local)).await {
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
