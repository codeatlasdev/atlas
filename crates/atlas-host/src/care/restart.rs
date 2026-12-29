//! The automatic restart of a sick hostd (#1570), only when it loses no running terminal: the keeper holds every
//! one of them and a supervisor of the service starts the next hostd.
//!
//! Called on the watchdog's thread: nothing here may wait on the runtime, which may be the stuck part.

use std::sync::Weak;

use super::health::Sickness;
use super::now_ms;
use crate::server::Hub;

/// The supervisor names itself here to the hostd it starts.
pub(crate) const SUPERVISOR_ENV: &str = "ATLAS_HOSTD_SUPERVISOR";
/// No more than this in [`WINDOW_MS`]: a hostd that keeps getting sick is left running for a person to look at.
const MOST: usize = 3;
const WINDOW_MS: u64 = 3_600_000;

pub(crate) fn if_safe(hub: &Weak<Hub>, why: Sickness) {
    #[cfg(unix)]
    if let Some(hub) = hub.upgrade() {
        match refusal(&hub, why) {
            Some(kept) => {
                // i18n-ignore: log
                eprintln!("atlas hostd: unwell ({why:?}) and left running: {kept}");
            }
            None => restart(&hub, why),
        }
    }
    #[cfg(windows)]
    let _ = (hub, why, SUPERVISOR_ENV, MOST, WINDOW_MS, now_ms);
}

/// Why this hostd must not be ended.
#[cfg(unix)]
fn refusal(hub: &Hub, why: Sickness) -> Option<&'static str> {
    let parent = std::os::unix::process::parent_id().to_string();
    if std::env::var(SUPERVISOR_ENV).ok() != Some(parent) {
        // i18n-ignore: log
        return Some("no supervisor would start the next one");
    }
    let now = now_ms();
    let recent = hub.care.report().restarts;
    if recent.iter().filter(|at| now - **at < WINDOW_MS).count() >= MOST {
        // i18n-ignore: log
        return Some("it was restarted too often in the last hour");
    }
    // A runtime that still answers lets turns go on; a stuck one does not.
    if why == Sickness::TooLarge && (hub.chat.running() > 0 || hub.crew.runners.any_running()) {
        // i18n-ignore: log
        return Some("a turn is running");
    }
    let Some(sessions) = hub.sessions.try_lock_for(std::time::Duration::from_secs(1)) else {
        // i18n-ignore: log
        return Some("its terminals cannot be listed");
    };
    let live: Vec<String> = sessions
        .values()
        .filter(|s| s.exited().is_none())
        .map(|s| s.id.clone())
        .collect();
    drop(sessions);
    let Ok(held) = crate::keeper::Keeper::at(&hub.dir).list() else {
        // i18n-ignore: log
        return Some("the keeper does not answer");
    };
    if live.iter().any(|id| !held.iter().any(|e| e.id == *id)) {
        // i18n-ignore: log
        return Some("a terminal would end with it: the keeper does not hold it");
    }
    None
}

/// End this process where it stands, recorded as a crash.
#[cfg(unix)]
fn restart(hub: &Hub, why: Sickness) {
    let now = now_ms();
    hub.care.update(|r| {
        r.restarts.retain(|at| now - at < WINDOW_MS);
        r.restarts.push(now);
        r.run.panicked = true;
    });
    // i18n-ignore: log
    eprintln!("atlas hostd: unwell ({why:?}): restarting; the keeper holds the terminals");
    // The log is written by another thread.
    std::thread::sleep(std::time::Duration::from_millis(200));
    // SAFETY: ends the process without running anything of it, which a stuck one could hang in.
    unsafe { libc::_exit(70) }
}
