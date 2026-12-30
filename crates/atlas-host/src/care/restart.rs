//! The automatic restart of a sick hostd (#1570), only when it loses no running terminal: the keeper holds every
//! one of them and a supervisor of the service starts the next hostd.
//!
//! Called on the watchdog's thread: the runtime, or a part of hostd, may be stuck, so every lock here is tried for a
//! while and never waited for.

use std::path::{Path, PathBuf};
use std::sync::Weak;
#[cfg(unix)]
use std::time::Duration;

use super::health::Sickness;
use super::{Care, LOCK_WAIT, now_ms};
use crate::server::Hub;

/// No more than this in [`WINDOW_MS`]: a hostd that keeps getting sick is left running for a person to look at.
const MOST: usize = 3;
const WINDOW_MS: u64 = 3_600_000;

fn supervisor_file(dir: &Path) -> PathBuf {
    dir.join("hostd.supervisor")
}

/// This process supervises `dir`: whatever hostd serves it, started by it or not (a live upgrade), is started again
/// when it dies.
pub(crate) fn name_supervisor(dir: &Path) {
    let pid = std::process::id();
    let start = atlas_core::procs::start_time(pid).unwrap_or(0);
    // Without the file a sick hostd stays: nothing is lost.
    let _ = std::fs::write(supervisor_file(dir), format!("{pid} {start}"));
}

/// Whether a process that would start the next hostd of `dir` is there.
pub(crate) fn supervised(dir: &Path) -> bool {
    let Ok(named) = std::fs::read_to_string(supervisor_file(dir)) else {
        return false;
    };
    let mut named = named.split_whitespace();
    let pid = named.next().and_then(|p| p.parse().ok());
    let start: Option<u64> = named.next().and_then(|s| s.parse().ok());
    // The start time: a pid is used again.
    pid.zip(start)
        .is_some_and(|(pid, start)| atlas_core::procs::start_time(pid) == Some(start))
}

/// A stamp ahead of the clock (it went back) counts as just now.
fn recent(at: u64, now: u64) -> bool {
    now.saturating_sub(at) < WINDOW_MS
}

impl Care {
    /// Put a restart on disk, also when whoever holds the record is stuck. `false`: it could not be, and a restart
    /// that is not counted has no limit.
    fn record_restart(&self, dir: &Path, now: u64) -> bool {
        let held = self.report.try_lock_for(LOCK_WAIT);
        let mut report = match &held {
            Some(r) => (**r).clone(),
            None => super::read(dir).unwrap_or_default(),
        };
        report.restarts.retain(|at| recent(*at, now));
        report.restarts.push(now);
        report.run.panicked = true;
        self.save(&report).is_ok()
    }
}

pub(crate) fn if_safe(hub: &Weak<Hub>, why: Sickness) {
    #[cfg(unix)]
    if let Some(hub) = hub.upgrade() {
        let kept = match door(&hub, why) {
            // Held until the process ends: no terminal is started that nobody would hold.
            Ok(_door) => {
                if hub.care.record_restart(&hub.dir, now_ms()) {
                    exit(why)
                }
                // i18n-ignore: log
                "the restart cannot be recorded"
            }
            Err(kept) => kept,
        };
        // i18n-ignore: log
        eprintln!("atlas hostd: unwell ({why:?}) and left running: {kept}");
    }
    #[cfg(windows)]
    let _ = (hub, why, supervised, Care::record_restart, MOST, now_ms);
}

/// Whether this hostd may be ended: `Ok` closes the door new terminals come through, `Err` says why it stays.
#[cfg(unix)]
fn door(hub: &Hub, why: Sickness) -> Result<parking_lot::RwLockWriteGuard<'_, ()>, &'static str> {
    if !supervised(&hub.dir) {
        // i18n-ignore: log
        return Err("no supervisor would start the next one");
    }
    // It is leaving, and what it would record is the successor's now.
    if hub.crew.handoff.is_over() {
        // i18n-ignore: log
        return Err("its successor serves");
    }
    let now = now_ms();
    let restarts = super::read(&hub.dir).map_or_else(Vec::new, |r| r.restarts);
    if restarts.iter().filter(|at| recent(**at, now)).count() >= MOST {
        // i18n-ignore: log
        return Err("it was restarted too often in the last hour");
    }
    // A runtime that still answers lets turns go on; a stuck one does not.
    if why == Sickness::TooLarge
        && (hub.chat.try_running(LOCK_WAIT) != Some(false)
            || hub.crew.runners.try_any_running(LOCK_WAIT) != Some(false))
    {
        // i18n-ignore: log
        return Err("a turn is running, or may be");
    }
    let Some(door) = hub.spawning.try_write_for(LOCK_WAIT) else {
        // i18n-ignore: log
        return Err("a terminal is being started");
    };
    let Some(sessions) = hub.sessions.try_lock_for(LOCK_WAIT) else {
        // i18n-ignore: log
        return Err("its terminals cannot be listed");
    };
    let live: Vec<String> = sessions
        .values()
        .filter(|s| s.may_be_live(LOCK_WAIT))
        .map(|s| s.id.clone())
        .collect();
    drop(sessions);
    let Ok(held) = crate::keeper::Keeper::at(&hub.dir).list() else {
        // i18n-ignore: log
        return Err("the keeper does not answer");
    };
    if live.iter().any(|id| !held.iter().any(|e| e.id == *id)) {
        // i18n-ignore: log
        return Err("a terminal would end with it: the keeper does not hold it");
    }
    Ok(door)
}

/// End this process where it stands.
#[cfg(unix)]
fn exit(why: Sickness) -> ! {
    // i18n-ignore: log
    eprintln!("atlas hostd: unwell ({why:?}): restarting; the keeper holds the terminals");
    // The log is written by another thread.
    std::thread::sleep(Duration::from_millis(200));
    // Without running anything of the process, which a stuck one could hang in.
    atlas_core::sys::suite::exit_now(70)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_clock_that_went_back_keeps_the_limit() {
        assert!(recent(10 * WINDOW_MS, WINDOW_MS));
        assert!(!recent(1, WINDOW_MS + 1));
    }

    // A restart that waited on a stuck part would never come.
    #[test]
    fn a_record_held_by_someone_stuck_stops_neither_the_watchdog_nor_the_count() {
        let d = tempfile::tempdir().unwrap();
        let care = Care::open(d.path());
        std::fs::create_dir_all(d.path().join("hostd")).unwrap();
        let _stuck = care.report.lock();
        care.stuck(1, None);
        care.beat(2);
        assert!(care.record_restart(d.path(), 7));
        assert_eq!(super::super::read(d.path()).unwrap().restarts, [7]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_terminal_being_started_keeps_the_hostd_running_and_a_refusal_opens_the_door_again() {
        let d = tempfile::tempdir().unwrap();
        let hub = Hub::scratch(d.path()).unwrap();
        assert_eq!(
            door(&hub, Sickness::Stuck).err(),
            Some("no supervisor would start the next one")
        );
        name_supervisor(d.path());
        let starting = hub.spawning.read();
        assert_eq!(
            door(&hub, Sickness::Stuck).err(),
            Some("a terminal is being started")
        );
        drop(starting);
        assert_eq!(
            door(&hub, Sickness::Stuck).err(),
            Some("the keeper does not answer")
        );
        assert!(hub.spawning.try_read().is_some());
    }
}
