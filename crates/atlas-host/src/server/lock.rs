//! One daemon per directory: the lock on its pid file, held for its life.

#[cfg(unix)]
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::time::Duration;

use anyhow::{Result, anyhow};

use crate::paths;

/// Hold an exclusive `flock` on the pid file for the daemon's lifetime.
///
/// The lock can outlive its daemon: a process that inherited the fd (before received fds were
/// close-on-exec, every child of a daemon that had taken over) keeps it after the daemon dies.
/// Then no hostd is behind the lock and it is orphaned: rather than refusing forever
/// (1.5.0-alpha.8, "another atlas hostd is running" on every start), we move that pid file aside
/// and lock a fresh one. A held lock is orphaned only when the pid file stably names a process that
/// is no atlas hostd ([`lock_is_orphaned`]); anything unclear counts as a running hostd (#300).
pub(crate) fn lock_pid(dir: &Path) -> Result<std::fs::File> {
    let path = paths::pid(dir);
    if let Some(f) = try_lock(&path)? {
        return write_pid(f);
    }
    if !lock_is_orphaned(dir) {
        return Err(another_running(dir));
    }
    recover_orphaned_lock(dir, &path)
}

/// How long a starting daemon waits for the one it finds ending (it ends its terminals before it frees the socket
/// and the lock: a terminal that ignores `TERM` takes a few seconds).
const PREDECESSOR_WAIT: Duration = Duration::from_secs(15);

/// [`lock_pid`] for a daemon that was started on the heels of a stop (`atlas hostd --stop`, `--restart`, a unit's
/// restart, a script): a held lock whose owner is an atlas hostd that no longer answers is a daemon on its way out, so
/// the lock is retried for [`PREDECESSOR_WAIT`] instead of refused. One that answers, and any lock that is not a
/// hostd's, is refused at once as before.
///
/// A refusal is only the word of the moment `lock_pid` looked: the old daemon may have exited since (finding its
/// process takes a `ps`, as long as a loaded machine makes it), and the lock is free now. So an owner that is no
/// hostd any more is looked at once more by `lock_pid` before the refusal stands.
pub(super) async fn lock_pid_after_predecessor(dir: &Path) -> Result<std::fs::File> {
    let until = tokio::time::Instant::now() + PREDECESSOR_WAIT;
    let mut owner_gone = false;
    loop {
        let refused = match lock_pid(dir) {
            Ok(f) => return Ok(f),
            Err(e) => e,
        };
        if crate::client::live_hostd_pid(dir).is_none() {
            if std::mem::replace(&mut owner_gone, true) {
                return Err(refused);
            }
            continue;
        }
        owner_gone = false;
        let answers = tokio::time::Instant::now() >= until
            || crate::client::HostClient::connect_dir_within(
                dir,
                "start",
                Duration::from_millis(500),
            )
            .await
            .is_ok();
        if answers {
            return Err(refused);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Pid file reads before an unclear state is taken for a live owner, and the wait between them.
const PID_READS: u32 = 5;
const PID_READ_EVERY: Duration = Duration::from_millis(40);

/// The pid file of a held lock names no atlas hostd. The pid lives in the locked file itself
/// ([`write_pid`] truncates it, then writes), so the file is briefly empty or still names the previous
/// owner while a daemon that just took the lock starts up: an empty or unparsable file is never read
/// as "orphaned", and a dead pid must be read twice in a row before it counts. Unclear for
/// [`PID_READS`] reads: the owner is alive.
fn lock_is_orphaned(dir: &Path) -> bool {
    let mut dead = None;
    for read in 0..PID_READS {
        if read > 0 {
            std::thread::sleep(PID_READ_EVERY);
        }
        let pid: Option<u32> = std::fs::read_to_string(paths::pid(dir))
            .ok()
            .and_then(|t| t.trim().parse().ok());
        match pid {
            Some(_) if crate::client::live_hostd_pid(dir).is_some() => return false,
            Some(p) if dead == Some(p) => return true,
            Some(p) => dead = Some(p),
            None => dead = None,
        }
    }
    false
}

/// Unix: the lock fd can be inherited by a process that outlives its daemon, so a held lock with no live
/// hostd is orphaned: move the pid file aside and lock a fresh one.
#[cfg(unix)]
fn recover_orphaned_lock(dir: &Path, path: &Path) -> Result<std::fs::File> {
    // Serialize recoveries: two starters must not both move the file aside and lock a copy each.
    let guard = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("hostd.pid.recover"))?;
    // SAFETY: valid fd owned by `guard`; blocking until the other recovery is done.
    unsafe { libc::flock(guard.as_raw_fd(), libc::LOCK_EX) };
    // Re-check under the guard: an earlier recovery may already hold a fresh pid file.
    if let Some(f) = try_lock(path)? {
        return write_pid(f);
    }
    if !lock_is_orphaned(dir) {
        return Err(another_running(dir));
    }
    std::fs::rename(path, dir.join("hostd.pid.orphaned"))?;
    match try_lock(path)? {
        Some(f) => write_pid(f),
        None => Err(another_running(dir)),
    }
}

/// Windows: a locked file cannot be moved aside, so there is no recovery: a held lock is reported as a running hostd.
#[cfg(windows)]
fn recover_orphaned_lock(dir: &Path, _path: &Path) -> Result<std::fs::File> {
    Err(another_running(dir))
}

fn another_running(dir: &Path) -> anyhow::Error {
    // i18n-ignore: startup refusal of the daemon: it goes to hostd.log (the daemon is detached), which maintainers and bug reports read in English
    anyhow!("another atlas hostd is running ({})", dir.display())
}

/// Open (create) `path` and take a non-blocking exclusive lock (`flock`, `LockFileEx`); `None` when it is held.
pub(super) fn try_lock(path: &Path) -> Result<Option<std::fs::File>> {
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    Ok(atlas_core::sys::try_lock(&f)?.then_some(f))
}

fn write_pid(f: std::fs::File) -> Result<std::fs::File> {
    use std::io::Write;
    f.set_len(0)?;
    (&f).write_all(std::process::id().to_string().as_bytes())?;
    Ok(f)
}
