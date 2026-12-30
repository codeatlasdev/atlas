//! Is this hostd stuck, or growing? A thread of its own watches the runtime's heartbeat and the process's footprint.
//! It reports ([`super::Care`], `--check --json`), keeps a stack sample and drops caches. Whether hostd is then
//! restarted is [`super::restart`]'s call.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use super::{Care, now_ms};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// How often the thread looks, and the runtime beats.
    pub every: Duration,
    /// A runtime silent this long is stuck.
    pub stall: Duration,
    /// Footprint over this: caches are dropped.
    pub soft: u64,
    /// Footprint over this, caches dropped: hostd should be replaced.
    pub hard: u64,
    /// How often the folder is tried for writing.
    pub disk_every: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            every: Duration::from_secs(1),
            stall: Duration::from_secs(10),
            soft: 512 << 20,
            hard: 2 << 30,
            disk_every: Duration::from_secs(10),
        }
    }
}

/// Why hostd should be replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sickness {
    Stuck,
    TooLarge,
}

/// A runtime silent for this many stalls is given up on: a restart ends the turns it was running.
const GIVE_UP: u32 = 6;
/// How many looks between two asks to replace a hostd that stays too large: what kept it running may have ended.
const ASK_AGAIN: u32 = 60;

/// How many stack samples are kept.
const SAMPLES: usize = 3;
/// How often the last beat is written for the next start to read.
const WRITE_EVERY: Duration = Duration::from_secs(10);

/// Start the heartbeat on this runtime and the thread that watches it. Both end with `care`.
pub fn watch(
    dir: &Path,
    care: &Arc<Care>,
    limits: Limits,
    on_sick: impl Fn(Sickness) + Send + 'static,
) {
    let beat = Arc::new(AtomicU64::new(now_ms()));
    let (b, c) = (beat.clone(), Arc::downgrade(care));
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(limits.every);
        while c.strong_count() > 0 {
            tick.tick().await;
            b.store(now_ms(), Ordering::Relaxed);
        }
    });
    let (dir, c) = (dir.to_path_buf(), Arc::downgrade(care));
    // i18n-ignore: thread name
    let spawned = std::thread::Builder::new()
        .name("hostd-health".into())
        .spawn(move || {
            let mut watch = Watchdog::new(limits);
            let mut written = Instant::now();
            let mut tried = Instant::now();
            // Counted in looks, not in wall time: a computer that slept did not make the runtime late.
            let mut silent = Duration::ZERO;
            let mut seen = 0;
            loop {
                std::thread::sleep(limits.every);
                let Some(care) = c.upgrade() else { return };
                let last = beat.load(Ordering::Relaxed);
                silent = if last == seen {
                    silent + limits.every
                } else {
                    Duration::ZERO
                };
                seen = last;
                let bytes = atlas_core::sys::mem_footprint(std::process::id());
                let sick = watch.look(&dir, &care, silent, bytes);
                // Not while the runtime is silent: telling the clients takes locks it may be stuck with.
                if silent.is_zero() && tried.elapsed() >= limits.disk_every {
                    tried = Instant::now();
                    care.login(atlas_core::sys::login_ended());
                    care.disk(try_write(&dir));
                }
                if written.elapsed() >= WRITE_EVERY {
                    written = Instant::now();
                    care.beat(last);
                }
                if let Some(why) = sick {
                    on_sick(why);
                }
            }
        });
    if let Err(e) = spawned {
        // i18n-ignore: log
        eprintln!("atlas hostd: no health watch: {e}");
    }
}

struct Watchdog {
    limits: Limits,
    stuck: bool,
    given_up: bool,
    large: bool,
    /// Looks while over the hard limit.
    hard: u32,
}

impl Watchdog {
    fn new(limits: Limits) -> Self {
        Self {
            limits,
            stuck: false,
            given_up: false,
            large: false,
            hard: 0,
        }
    }

    /// Why hostd should be replaced: once when it stops answering, and while it stays too large every [`ASK_AGAIN`].
    fn look(
        &mut self,
        dir: &Path,
        care: &Care,
        silent: Duration,
        bytes: Option<u64>,
    ) -> Option<Sickness> {
        let stuck = silent >= self.limits.stall;
        if stuck && !self.stuck {
            let at = now_ms();
            let sample = sample(&dir.join("hostd"), at);
            // i18n-ignore: log
            eprintln!(
                "atlas hostd: the runtime has not answered for {}s",
                silent.as_secs()
            );
            care.stuck(at, sample);
        }
        self.stuck = stuck;
        let given_up = silent >= self.limits.stall * GIVE_UP;
        let mut sick = (given_up && !self.given_up).then_some(Sickness::Stuck);
        self.given_up = given_up;
        let Some(bytes) = bytes else { return sick };
        let large = bytes >= self.limits.soft;
        if large && !self.large {
            drop_caches();
            // i18n-ignore: log
            eprintln!(
                "atlas hostd: using {} MB, over its limit: caches dropped",
                bytes >> 20
            );
            care.grew(now_ms(), bytes);
        }
        self.large = large;
        let hard = bytes >= self.limits.hard;
        if hard && self.hard.is_multiple_of(ASK_AGAIN) {
            care.grew(now_ms(), bytes);
            sick = Some(Sickness::TooLarge);
        }
        self.hard = if hard { self.hard + 1 } else { 0 };
        sick
    }
}

/// Whether hostd's folder takes a write.
fn try_write(dir: &Path) -> std::io::Result<()> {
    atlas_core::fs::write_atomic(
        &dir.join("hostd").join(".probe"),
        b"ok",
        atlas_core::fs::Mode::OwnerOnly,
    )
}

/// What can be read again from disk, and the allocator's free pages.
fn drop_caches() {
    crate::crew::drop_caches();
    atlas_core::sys::release_memory();
}

/// Keep what every thread is doing now in `<dir>/stuck-<ms>.txt`.
fn sample(dir: &Path, at_ms: u64) -> Option<PathBuf> {
    std::fs::create_dir_all(dir).ok()?;
    let file = dir.join(format!("stuck-{at_ms}.txt"));
    if !stacks(&file) {
        return None;
    }
    let mut kept: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("stuck-"))
        .collect();
    kept.sort();
    for old in kept.iter().rev().skip(SAMPLES) {
        let _ = std::fs::remove_file(dir.join(old));
    }
    Some(file)
}

#[cfg(target_os = "macos")]
fn stacks(file: &Path) -> bool {
    std::process::Command::new("/usr/bin/sample")
        .arg(std::process::id().to_string())
        .args(["1", "-mayDie", "-file"])
        .arg(file)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Without a debugger: each thread's name, state and the kernel function it waits in.
#[cfg(target_os = "linux")]
fn stacks(file: &Path) -> bool {
    let Ok(tasks) = std::fs::read_dir("/proc/self/task") else {
        return false;
    };
    let mut out = String::new();
    for t in tasks.filter_map(Result::ok) {
        let read = |n: &str| std::fs::read_to_string(t.path().join(n)).unwrap_or_default();
        let state = read("status")
            .lines()
            .find(|l| l.starts_with("State:"))
            .unwrap_or_default()
            .to_string();
        out.push_str(&format!(
            "{:?} {} wchan={} {state}\n",
            t.file_name(),
            read("comm").trim(),
            read("wchan"),
        ));
    }
    std::fs::write(file, out).is_ok()
}

#[cfg(windows)]
fn stacks(_file: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_that_cannot_be_written_is_recorded_once_until_it_can() {
        let d = tempfile::tempdir().unwrap();
        let care = Care::open(d.path());
        let full = || Err(std::io::Error::from(std::io::ErrorKind::StorageFull));
        care.disk(full());
        let first = care.report().unwritable.expect("recorded");
        care.disk(full());
        assert_eq!(care.report().unwritable.unwrap().at_ms, first.at_ms, "once");
        care.disk(Ok(()));
        assert_eq!(care.report().unwritable, None, "recovers by itself");
    }

    #[test]
    fn a_login_that_ended_stays_ended_until_another_hostd_begins() {
        let d = tempfile::tempdir().unwrap();
        let care = Care::open(d.path());
        care.login(false);
        assert!(!care.report().login_ended);
        care.login(true);
        care.login(false);
        assert!(care.report().login_ended, "this process never gets it back");
        let next = Care::open(d.path());
        next.begin(false, d.path(), Vec::new);
        assert!(!next.report().login_ended);
    }

    #[test]
    fn a_silent_runtime_and_a_large_footprint_are_each_reported_once() {
        let d = tempfile::tempdir().unwrap();
        let care = Care::open(d.path());
        let limits = Limits {
            stall: Duration::from_secs(2),
            soft: 100,
            hard: 200,
            ..Limits::default()
        };
        let mut w = Watchdog::new(limits);
        w.look(d.path(), &care, Duration::from_secs(1), Some(99));
        assert!(care.report().stuck.is_none() && care.report().memory.is_none());
        w.look(d.path(), &care, Duration::from_secs(2), Some(150));
        let first = care.report();
        let (stuck, memory) = (first.stuck.unwrap(), first.memory.unwrap());
        assert_eq!(memory.bytes, 150);
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let text = std::fs::read_to_string(stuck.sample.unwrap()).unwrap();
            assert!(!text.is_empty());
        }
        w.look(d.path(), &care, Duration::from_secs(9), Some(150));
        assert_eq!(
            care.report().stuck.unwrap().at_ms,
            stuck.at_ms,
            "once per episode"
        );
    }

    // A turn that was running when hostd grew too large ends; the restart must be asked for again.
    #[test]
    fn a_hostd_that_stays_too_large_is_asked_again() {
        let d = tempfile::tempdir().unwrap();
        let care = Care::default();
        let limits = Limits::default();
        let mut watch = Watchdog::new(limits);
        let asked = (0..=ASK_AGAIN)
            .filter(|_| {
                watch
                    .look(d.path(), &care, Duration::ZERO, Some(limits.hard))
                    .is_some()
            })
            .count();
        assert_eq!(asked, 2);
    }
}
