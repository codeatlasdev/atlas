//! A hostd whose login is over moves into the one the person is in now. macOS opens a new login by itself when its
//! window server dies, often behind a locked screen, and what goes on in the old one has no window, no SSH and no
//! signing. Nothing of a process can be moved there, so hostd is replaced by one started there, with every terminal
//! open: a live upgrade whose successor is started by whoever lives in the new login. That is the supervisor of the
//! service, which launchd starts again, or an `atlas` that found this hostd stranded
//! ([`crate::service::hostd::bring_over`]).

use std::sync::{Arc, Weak};
use std::time::Duration;

use crate::pty::Session;
use crate::server::Hub;

/// How often it looks for somebody in the new login. It has nothing else to wait for: no login, no person.
const LOOK: Duration = Duration::from_secs(1);
/// After a move that failed. The old hostd goes on meanwhile.
const AGAIN: Duration = Duration::from_secs(60);

pub(crate) async fn follow(hub: Weak<Hub>) {
    if let Some(hub) = hub.upgrade() {
        hub.sessions_snapshot()
            .iter()
            .for_each(|s| s.leave_behind());
    }
    loop {
        tokio::time::sleep(LOOK).await;
        let Some(hub) = hub.upgrade() else { return };
        if hub.is_closing() || hub.crew.handoff.is_over() {
            return;
        }
        if !super::restart::supervised(&hub.dir) {
            continue;
        }
        // i18n-ignore: log
        eprintln!("atlas hostd: moving into the new login, with its terminals open");
        match crate::upgrade::into_new_login(&hub).await {
            Ok(_) => return,
            // i18n-ignore: log
            Err(e) => eprintln!("atlas hostd: still in the login that is over: {e}"),
        }
        drop(hub);
        tokio::time::sleep(AGAIN).await;
    }
}

/// How long after its start the next hostd looks at what was left behind: the agents say again how they are.
const SETTLE: Duration = Duration::from_secs(1);

/// The terminals whose program could not come along, a crewmate's excepted: its task ends it.
fn left(hub: &Hub) -> Vec<Arc<Session>> {
    let crew = |s: &Session| {
        let pane = s.meta.scope.pane_key.as_deref();
        pane.is_some_and(crate::crew::pane::is_crewmate_pane)
    };
    let mut all = hub.sessions_snapshot();
    all.retain(|s| s.left_behind() && !crew(s));
    all
}

/// Open again, here, the shells that are at rest. A program or an agent stays as it is, also one that is idle: only the
/// person ends it (`pty_list` says `login_over`).
pub(crate) fn settle(hub: &Arc<Hub>) {
    if left(hub).is_empty() {
        return;
    }
    let hub = Arc::downgrade(hub);
    tokio::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        let Some(hub) = hub.upgrade() else { return };
        for s in left(&hub) {
            let (h, t) = (hub.clone(), s.clone());
            let running = tokio::task::spawn_blocking(move || crate::close::running(&h, &t)).await;
            let at_rest = running.is_ok_and(|v| v["loses"] == false && v["name"].is_null());
            if !at_rest {
                continue;
            }
            let id = s.id.clone();
            match crate::server::back::reopen(&hub, s).await {
                // i18n-ignore: log
                Ok(()) => eprintln!("atlas hostd: shell {id} opened again in the new login"),
                // i18n-ignore: log
                Err(e) => eprintln!("atlas hostd: shell {id} stays in the old login: {e}"),
            }
        }
    });
}
