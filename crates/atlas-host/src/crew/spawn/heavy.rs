//! `EndHeavy` (#710): end a crewmate's holder of a slot of the crew's heavy queue (`/var/lib/atlas-cm/heavy`) when hostd
//! says it passed its limit.
//!
//! The queue is a sticky, world-writable directory: any crewmate can take a slot (`flock` on `slot-<i>.lock`) and keep
//! it, with `atlas run --heavy` or with its own code, and with one slot that stops every other crewmate's builds.
//! hostd decides *who* has held a slot too long; the helper is the only process that can end another user's process, so
//! it **proves everything itself** and signals nothing it cannot prove:
//!
//! 1. the user is a provisioned crewmate (checked by `validate`) that is not root and not the helper's own user;
//! 2. `/proc/<pid>` is owned by that user's uid;
//! 3. `/proc/locks` lists `pid` as the holder of a `FLOCK` on the inode of `<crew root>/heavy/slot-<slot>.lock`, a plain
//!    file (never a link) in a real directory.
//!
//! Then SIGTERM to the pid (the runner of `atlas run --heavy` forwards it to its job), and after [`GRACE`] SIGKILL to it
//! and to the processes that were below it when the signal was sent (a process whose start time changed is a recycled
//! pid and is left alone). Never a process group, never a pid it did not see.

use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use super::limits::{flocks, major_minor};
use super::protocol::Response;
use super::server::Config;

/// The queue directory below the crewmates' parent directory (`atlas_core::heavy::shared_dir`).
pub const QUEUE_DIR: &str = "heavy";
/// How long a holder has to finish after SIGTERM.
const GRACE: Duration = Duration::from_secs(10);
/// The most processes one holder's tree may have for the helper to follow it.
const MAX_TREE: usize = 4096;
/// Slots a queue can have: `atlas_core::heavy` counts them by cores and memory, far below this.
const MAX_SLOT: u32 = 1024;

/// What the helper proved about a holder: the process and when it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub started: u64,
}

/// `pid`, its parent and its start time, from the text of `/proc/<pid>/stat` (`pid (comm) S ppid ... starttime ...`; the
/// name may hold spaces and parentheses, so the fields start after the last `)`).
pub fn stat_of(text: &str) -> Option<(u32, u64)> {
    let rest = text.rsplit_once(')')?.1;
    let f: Vec<&str> = rest.split_whitespace().collect();
    // f[0] is the state, f[1] the parent, f[19] the start time (field 22 of the file).
    Some((f.get(1)?.parse().ok()?, f.get(19)?.parse().ok()?))
}

/// Prove that `pid` is a process of the user with `uid` that holds the flock of `slot-<slot>.lock` in `queue`, by the
/// files of the `proc` directory (`/proc`). Pure over its arguments, so every refusal is a test.
pub fn prove(proc: &Path, queue: &Path, uid: u32, pid: u32, slot: u32) -> Result<Holder, String> {
    if pid <= 1 {
        return Err(format!("refusing pid {pid}"));
    }
    if slot >= MAX_SLOT {
        return Err(format!("slot {slot} is out of range"));
    }
    let dir = proc.join(pid.to_string());
    let owner = std::fs::metadata(&dir)
        .map_err(|_| format!("pid {pid} is not running"))?
        .uid();
    if owner != uid {
        return Err(format!("pid {pid} is not a process of that crewmate"));
    }
    // The directory and the file are what the crew's provisioning made; a link in their place is not.
    let queue_meta = std::fs::symlink_metadata(queue)
        .map_err(|e| format!("the heavy queue directory {}: {e}", queue.display()))?;
    if !queue_meta.is_dir() {
        return Err("the heavy queue is not a directory".into());
    }
    let slot_file = queue.join(format!("slot-{slot}.lock"));
    let meta = std::fs::symlink_metadata(&slot_file)
        .map_err(|e| format!("{}: {e}", slot_file.display()))?;
    if !meta.is_file() {
        return Err(format!("{} is not a plain file", slot_file.display()));
    }
    let (major, minor) = major_minor(meta.dev());
    let locks = std::fs::read_to_string(proc.join("locks"))
        .map_err(|e| format!("cannot read the lock table: {e}"))?;
    if !flocks(&locks)
        .iter()
        .any(|l| l.pid == pid && l.inode == meta.ino() && (l.major, l.minor) == (major, minor))
    {
        return Err(format!("pid {pid} does not hold the lock of slot {slot}"));
    }
    let stat =
        std::fs::read_to_string(dir.join("stat")).map_err(|_| format!("pid {pid} is gone"))?;
    let (_, started) = stat_of(&stat).ok_or("cannot read the process's start time")?;
    Ok(Holder { pid, started })
}

/// The processes below `root` (children, grandchildren...) with their start times, at most [`MAX_TREE`], by reading every
/// `/proc/<pid>/stat` once.
pub fn tree_of(proc: &Path, root: u32) -> Vec<Holder> {
    let mut rows: Vec<(u32, u32, u64)> = Vec::new();
    if let Ok(dir) = std::fs::read_dir(proc) {
        for e in dir.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            if let Ok(text) = std::fs::read_to_string(e.path().join("stat"))
                && let Some((ppid, started)) = stat_of(&text)
            {
                rows.push((pid, ppid, started));
            }
        }
    }
    let mut out: Vec<Holder> = Vec::new();
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        for &(pid, ppid, started) in &rows {
            if ppid == parent && pid != root && !out.iter().any(|h| h.pid == pid) {
                if out.len() >= MAX_TREE {
                    return out;
                }
                out.push(Holder { pid, started });
                frontier.push(pid);
            }
        }
    }
    out
}

/// Whether `h` is still the process it was (a pid that was recycled has another start time).
fn same(proc: &Path, h: &Holder) -> bool {
    std::fs::read_to_string(proc.join(h.pid.to_string()).join("stat"))
        .ok()
        .and_then(|t| stat_of(&t))
        .is_some_and(|(_, s)| s == h.started)
}

/// SIGTERM now, and after `grace` SIGKILL to what is still the same process. Returns at once.
pub fn end_with(proc: &Path, holder: Holder, grace: Duration) {
    let tree = tree_of(proc, holder.pid);
    atlas_core::sys::terminate(holder.pid);
    let proc = proc.to_path_buf();
    std::thread::spawn(move || {
        std::thread::sleep(grace);
        for h in tree.iter().chain(std::iter::once(&holder)) {
            if same(&proc, h) {
                atlas_core::sys::force_kill(h.pid);
            }
        }
    });
}

/// The helper's answer to `EndHeavy`.
pub fn end(cfg: &Config, user: &str, pid: u32, slot: u32) -> Response {
    let refuse = |reason: String| Response::Error { reason };
    let ids = match (cfg.resolve)(user) {
        Ok(i) => i,
        Err(e) => return refuse(e.to_string()),
    };
    // Never root, and never the helper's own user (the test rig resolves a crewmate to the runner's own account).
    if ids.uid == 0 || ids.uid == atlas_core::sys::euid() {
        return refuse(format!("refusing to end a process of uid {}", ids.uid));
    }
    let queue = Path::new(&cfg.cm_root).join(QUEUE_DIR);
    match prove(Path::new("/proc"), &queue, ids.uid, pid, slot) {
        Ok(holder) => {
            end_with(Path::new("/proc"), holder, GRACE);
            Response::Done
        }
        Err(why) => refuse(why),
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    /// A fake `/proc` with one process `pid` owned by the current user, and the lock table `locks`.
    fn proc(t: &Path, pid: u32, ppid: u32, locks: &str) -> std::path::PathBuf {
        let p = t.join("proc");
        std::fs::create_dir_all(p.join(pid.to_string())).unwrap();
        std::fs::write(
            p.join(pid.to_string()).join("stat"),
            format!("{pid} (atlas run) S {ppid} 1 1 0 0 0 0 0 0 0 0 0 0 0 20 0 1 0 777 1 1\n"),
        )
        .unwrap();
        std::fs::write(p.join("locks"), locks).unwrap();
        p
    }

    fn queue(t: &Path) -> (std::path::PathBuf, std::fs::Metadata) {
        let q = t.join("heavy");
        std::fs::create_dir_all(&q).unwrap();
        std::fs::write(q.join("slot-0.lock"), "").unwrap();
        let m = std::fs::metadata(q.join("slot-0.lock")).unwrap();
        (q, m)
    }

    fn lock_line(pid: u32, m: &std::fs::Metadata) -> String {
        let (maj, min) = major_minor(m.dev());
        format!(
            "1: FLOCK  ADVISORY  WRITE {pid} {maj:02x}:{min:02x}:{} 0 EOF\n",
            m.ino()
        )
    }

    fn me() -> u32 {
        atlas_core::sys::uid()
    }

    #[test]
    fn a_holder_that_holds_the_flock_of_that_slot_is_proved() {
        let t = tempfile::tempdir().unwrap();
        let (q, m) = queue(t.path());
        let p = proc(t.path(), 4242, 1, &lock_line(4242, &m));
        let h = prove(&p, &q, me(), 4242, 0).unwrap();
        assert_eq!(
            h,
            Holder {
                pid: 4242,
                started: 777
            }
        );
    }

    // The helper is root: a wrong pid is a root signal at the wrong process. Each refusal below names a way hostd's word
    // could be wrong (a recycled pid, another crewmate's job, a process that holds nothing) and nothing is signalled.
    #[test]
    fn the_helper_refuses_what_it_cannot_prove() {
        let t = tempfile::tempdir().unwrap();
        let (q, m) = queue(t.path());
        let p = proc(t.path(), 4242, 1, &lock_line(4242, &m));
        let refused = |r: Result<Holder, String>, why: &str| {
            let e = r.unwrap_err();
            assert!(e.contains(why), "{e}");
        };
        // Not the crewmate's process: another uid owns the pid.
        refused(
            prove(&p, &q, me() + 1, 4242, 0),
            "not a process of that crewmate",
        );
        // Not running.
        refused(prove(&p, &q, me(), 9999, 0), "not running");
        // Holds no lock: another pid holds the slot, or none does.
        std::fs::write(p.join("locks"), lock_line(5000, &m)).unwrap();
        refused(
            prove(&p, &q, me(), 4242, 0),
            "does not hold the lock of slot 0",
        );
        std::fs::write(p.join("locks"), "").unwrap();
        refused(
            prove(&p, &q, me(), 4242, 0),
            "does not hold the lock of slot 0",
        );
        // The right pid holds a lock, but on another file (another inode).
        std::fs::write(q.join("slot-1.lock"), "").unwrap();
        let other = std::fs::metadata(q.join("slot-1.lock")).unwrap();
        std::fs::write(p.join("locks"), lock_line(4242, &other)).unwrap();
        refused(
            prove(&p, &q, me(), 4242, 0),
            "does not hold the lock of slot 0",
        );
        // A waiter is not a holder.
        std::fs::write(
            p.join("locks"),
            lock_line(4242, &m).replace("1: FLOCK", "1: -> FLOCK"),
        )
        .unwrap();
        refused(
            prove(&p, &q, me(), 4242, 0),
            "does not hold the lock of slot 0",
        );
        // A POSIX lock on the same inode is not a flock.
        std::fs::write(
            p.join("locks"),
            lock_line(4242, &m).replace("FLOCK", "POSIX"),
        )
        .unwrap();
        refused(
            prove(&p, &q, me(), 4242, 0),
            "does not hold the lock of slot 0",
        );
        // Pid 1 and 0, and a slot that is not one.
        refused(prove(&p, &q, me(), 1, 0), "refusing pid 1");
        refused(prove(&p, &q, me(), 0, 0), "refusing pid 0");
        refused(prove(&p, &q, me(), 4242, 4096), "out of range");
        // A link in place of the slot file or the directory is refused.
        std::fs::write(p.join("locks"), lock_line(4242, &m)).unwrap();
        std::fs::remove_file(q.join("slot-0.lock")).unwrap();
        symlink(q.join("slot-1.lock"), q.join("slot-0.lock")).unwrap();
        refused(prove(&p, &q, me(), 4242, 0), "not a plain file");
        let link = t.path().join("heavy-link");
        symlink(&q, &link).unwrap();
        refused(prove(&p, &link, me(), 4242, 0), "not a directory");
    }

    #[test]
    fn the_tree_below_a_holder_is_followed_and_the_holder_itself_is_not_in_it() {
        let t = tempfile::tempdir().unwrap();
        let (_, m) = queue(t.path());
        let p = proc(t.path(), 100, 1, &lock_line(100, &m));
        for (pid, ppid) in [(101, 100), (102, 101), (103, 1), (104, 100)] {
            std::fs::create_dir_all(p.join(pid.to_string())).unwrap();
            std::fs::write(
                p.join(pid.to_string()).join("stat"),
                // A name with a space and a parenthesis must not move the fields.
                format!("{pid} (a b) c) S {ppid} 1 1 0 0 0 0 0 0 0 0 0 0 0 20 0 1 0 {pid} 1 1\n"),
            )
            .unwrap();
        }
        let mut pids: Vec<u32> = tree_of(&p, 100).iter().map(|h| h.pid).collect();
        pids.sort_unstable();
        assert_eq!(pids, vec![101, 102, 104]);
    }

    #[test]
    fn a_stat_line_with_parentheses_in_the_name_still_gives_parent_and_start() {
        assert_eq!(
            stat_of("7 (we ird) name) S 3 1 1 0 0 0 0 0 0 0 0 0 0 0 20 0 1 0 98765 1 1\n"),
            Some((3, 98765))
        );
        assert_eq!(stat_of("garbage"), None);
    }

    // The end of a holder that ignores SIGTERM: killed after the grace with what it started, and a process whose pid was
    // recycled (another start time) is left alone. Real processes and the real `/proc`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_holder_that_ignores_sigterm_is_killed_after_the_grace_with_its_children() {
        use std::time::{Duration, Instant};
        let mut holder = std::process::Command::new("sh")
            // The loop keeps the shell alive when its child is killed (the recycled-pid step kills only the child).
            .args([
                "-c",
                "trap '' TERM; sleep 600 & while :; do wait; sleep 0.1; done",
            ])
            .spawn()
            .unwrap();
        let pid = holder.id();
        let proc = Path::new("/proc");
        // The shell has to have started its child before the tree is read.
        let t = Instant::now();
        while tree_of(proc, pid).is_empty() {
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "the shell never started its child"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let kids: Vec<u32> = tree_of(proc, pid).iter().map(|h| h.pid).collect();
        let started =
            stat_of(&std::fs::read_to_string(proc.join(pid.to_string()).join("stat")).unwrap())
                .unwrap()
                .1;
        // A holder whose recorded start time is not the process's (a recycled pid) is not signalled.
        end_with(
            proc,
            Holder {
                pid,
                started: started + 1,
            },
            Duration::from_millis(100),
        );
        std::thread::sleep(Duration::from_millis(500));
        assert!(
            holder.try_wait().unwrap().is_none(),
            "a process with another start time was killed"
        );
        end_with(proc, Holder { pid, started }, Duration::from_millis(300));
        let t = Instant::now();
        let st = loop {
            if let Some(st) = holder.try_wait().unwrap() {
                break st;
            }
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "the holder survived its grace"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            st.signal(),
            Some(9),
            "ignoring SIGTERM, it ends by SIGKILL: {st:?}"
        );
        let t = Instant::now();
        while kids.iter().any(|k| proc.join(k.to_string()).exists()) {
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "a child of the holder survived"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
