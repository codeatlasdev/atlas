//! hostd's guard of the crew's heavy queue (#710): no crewmate holds a slot of `<crewmates root>/heavy` past its limit.
//!
//! The queue is a sticky, world-writable directory every crewmate shares (#970), so any crewmate can take a slot with
//! `flock` on `slot-<i>.lock`, through `atlas run --heavy` or with its own code, and keep it. `atlas run --heavy` stops its
//! own job at `ATLAS_HEAVY_MAX_RUN` and `ATLAS_HEAVY_DEADLINE` (`crew::resources::heavy_vars`); this module is the layer
//! that does not depend on the agent: every [`TICK`] it reads who holds each slot and, for a crewmate's holder past its
//! `heavy_hold_minutes`, asks the spawn helper to end it, and when a task's wall time ends ([`end_for_task`]) it ends what
//! that task's crewmate still holds.
//!
//! **Who holds a slot** is what the kernel says: `/proc/locks` lists the pid that holds the flock of each slot file. **Whose
//! it is** is the owner of the job's record file (`jobs/<id>.json`, the user that the sticky directory let create it), never
//! the `user` text inside it; a holder with no record is the owner of its `/proc/<pid>`. Only a provisioned crewmate's
//! holder is ever ended; a person's own `atlas run --heavy` on the server is never limited. The helper proves everything
//! again before it signals (`spawn::heavy`), so a wrong attribution here ends nothing.
//!
//! hostd also makes the slot files itself, so a crewmate cannot own one, change its mode or hold a name for it: a file in a
//! sticky directory can be removed or renamed only by its owner.

use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::time::Duration;

use serde_json::{Value, json};

use super::spawn::limits::{flocks, major_minor};
use crate::server::Hub;

/// How often the queue is looked at.
#[cfg(not(test))]
pub(crate) const TICK: Duration = Duration::from_secs(10);
/// A holder hostd asked the helper to end is not asked again for this long (the helper's grace is 10 seconds).
const ASK_AGAIN_S: u64 = 30;

/// Why a holder is ended: its hold passed, or the task's wall time did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
    Hold,
    Deadline,
}

impl Limit {
    fn name(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Deadline => "deadline",
        }
    }
}

/// One holder of one slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub slot: u32,
    pub pid: u32,
    /// The account it is attributed to: the owner of its record file, else the owner of its process.
    pub uid: u32,
    /// Unix milliseconds the job got its slot (its record), `None` for a holder with no record.
    pub started_ms: Option<u64>,
    pub label: Option<String>,
    pub cwd: Option<String>,
}

/// The holders of the slot files of `queue`, from the text of `/proc/locks`. `pid_uid` is the owner of a process (a holder
/// with no record).
pub(crate) fn holders(
    queue: &Path,
    proc_locks: &str,
    pid_uid: &dyn Fn(u32) -> Option<u32>,
) -> Vec<Held> {
    let locks = flocks(proc_locks);
    // The records of the jobs: by pid, with the owner of the file.
    let mut records: HashMap<u32, (u32, Value)> = HashMap::new();
    if let Ok(rd) = std::fs::read_dir(queue.join("jobs")) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let (Ok(meta), Ok(text)) = (std::fs::symlink_metadata(&p), std::fs::read(&p)) else {
                continue;
            };
            // A link is not a record the queue wrote.
            if !meta.is_file() {
                continue;
            }
            if let Ok(v) = serde_json::from_slice::<Value>(&text)
                && v["state"] == "running"
                && let Some(pid) = v["pid"].as_u64().and_then(|n| u32::try_from(n).ok())
            {
                records.insert(pid, (meta.uid(), v));
            }
        }
    }
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(queue) else {
        return out;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let Some(slot) = name
            .to_str()
            .and_then(|n| n.strip_prefix("slot-"))
            .and_then(|n| n.strip_suffix(".lock"))
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let (maj, min) = major_minor(meta.dev());
        for l in locks
            .iter()
            .filter(|l| l.inode == meta.ino() && (l.major, l.minor) == (maj, min))
        {
            let record = records.get(&l.pid);
            let Some(uid) = record.map(|r| r.0).or_else(|| pid_uid(l.pid)) else {
                continue;
            };
            out.push(Held {
                slot,
                pid: l.pid,
                uid,
                started_ms: record.and_then(|r| r.1["started_at"].as_u64()),
                label: record.and_then(|r| r.1["label"].as_str().map(str::to_string)),
                cwd: record.and_then(|r| r.1["cwd"].as_str().map(str::to_string)),
            });
        }
    }
    out.sort_by_key(|h| (h.slot, h.pid));
    out
}

/// Whether a holder that has held its slot since `started_s` is past its `hold_minutes` (`0` is no limit).
pub(crate) fn due(now_s: u64, started_s: u64, hold_minutes: u32) -> Option<Limit> {
    (hold_minutes > 0 && now_s.saturating_sub(started_s) >= u64::from(hold_minutes) * 60)
        .then_some(Limit::Hold)
}

/// Make `slot-0.lock` ... `slot-<slots-1>.lock` in `queue` when they are missing (0644, ours): see the module's last
/// paragraph. Never touches a file that exists.
pub(crate) fn ensure_slot_files(queue: &Path, slots: usize) {
    use std::os::unix::fs::OpenOptionsExt;
    for i in 0..slots {
        let p = queue.join(format!("slot-{i}.lock"));
        if std::fs::symlink_metadata(&p).is_err() {
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o644)
                .open(&p);
        }
    }
}

/// What the guard remembers between ticks: when a holder with no record was first seen, and when a holder was last asked
/// to end.
#[derive(Debug, Default)]
pub(crate) struct Memory {
    first_seen: HashMap<u32, u64>,
    asked: HashMap<u32, u64>,
}

/// What a tick needs from the server: where the queue is and which uid is which crewmate.
struct Ground {
    queue: PathBuf,
    socket: PathBuf,
    /// uid to `(crewmate id, its user)`.
    crewmates: HashMap<u32, (String, String)>,
}

fn ground(hub: &Hub) -> Option<Ground> {
    let store = &hub.crew.store;
    let setup = store.isolation()?.clone();
    let queue = Path::new(&setup.root).join(super::spawn::heavy::QUEUE_DIR);
    // Only a directory the provisioning service made (a link, or none yet, is not the queue).
    if !std::fs::symlink_metadata(&queue).ok()?.is_dir() {
        return None;
    }
    let mut crewmates = HashMap::new();
    for dir in store.list_crewmate_dirs() {
        let Some(id) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if let Some(iso) = setup.of(&id)
            && let Ok(ids) = super::spawn::exec::lookup(&iso.user)
            && ids.uid != 0
        {
            crewmates.insert(ids.uid, (id, iso.user));
        }
    }
    Some(Ground {
        queue,
        socket: setup.socket,
        crewmates,
    })
}

fn pid_owner(pid: u32) -> Option<u32> {
    std::fs::metadata(format!("/proc/{pid}"))
        .ok()
        .map(|m| m.uid())
}

/// The audit line of an ended holder.
fn audit_stop(
    hub: &Hub,
    crewmate_id: &str,
    h: &Held,
    held_s: u64,
    limit: Limit,
    task: Option<&str>,
) {
    let mut v = json!({
        "pid": h.pid, "slot": h.slot, "held_s": held_s, "limit": limit.name(), "by": "hostd",
    });
    if let Some(t) = task {
        v["task_id"] = json!(t);
    }
    if let Some(l) = &h.label {
        v["label"] = json!(l);
    }
    hub.crew.audit.record(Some(crewmate_id), "heavy_stopped", v);
}

/// The task of crewmate `crewmate_id` that a holder in `cwd` belongs to: the task whose work tree it runs in, else the
/// crewmate's only running task.
fn task_of(hub: &Hub, crewmate_id: &str, cwd: Option<&str>) -> Option<String> {
    let running = super::runner::running_of(hub, crewmate_id);
    if let Some(cwd) = cwd {
        for t in &running {
            if cwd.contains(&format!("/tasks/{t}")) {
                return Some(t.clone());
            }
        }
    }
    (running.len() == 1).then(|| running[0].clone())
}

/// One look at the queue: end every crewmate's holder past its hold. Blocking (files, one socket call per ended holder).
fn tick_blocking(hub: &Hub, now_s: u64, mem: &mut Memory, only: Option<(&str, Limit)>) -> usize {
    let Some(g) = ground(hub) else {
        return 0;
    };
    let locks = std::fs::read_to_string("/proc/locks").unwrap_or_default();
    let client = super::spawn::client::Client::at(&g.socket);
    let mut seen = Vec::new();
    let mut ended = 0;
    for h in holders(&g.queue, &locks, &pid_owner) {
        let Some((crewmate_id, user)) = g.crewmates.get(&h.uid) else {
            continue;
        };
        seen.push(h.pid);
        // How long it has held its slot: its record's start, else since hostd first saw it.
        let started_s = h.started_ms.map_or_else(
            || *mem.first_seen.entry(h.pid).or_insert(now_s),
            |ms| ms / 1000,
        );
        let limit = match only {
            // The task's wall time ended: everything of that crewmate's task that holds a slot goes.
            Some((cm, l)) if cm == crewmate_id => Some(l),
            Some(_) => None,
            None => {
                let hold = super::resources::effective_of(&hub.crew.store, crewmate_id)
                    .heavy_hold_minutes
                    .value;
                due(now_s, started_s, hold)
            }
        };
        let Some(limit) = limit else {
            continue;
        };
        if mem
            .asked
            .get(&h.pid)
            .is_some_and(|t| now_s.saturating_sub(*t) < ASK_AGAIN_S)
        {
            continue;
        }
        mem.asked.insert(h.pid, now_s);
        match client.end_heavy(user, h.pid, h.slot) {
            Ok(()) => {
                ended += 1;
                // A gate's job is the task's own run: it says it was stopped, and its task is exact.
                let task = hub
                    .crew
                    .gates
                    .note_stopped(crewmate_id, h.label.as_deref(), limit)
                    .or_else(|| task_of(hub, crewmate_id, h.cwd.as_deref()));
                audit_stop(
                    hub,
                    crewmate_id,
                    &h,
                    now_s.saturating_sub(started_s),
                    limit,
                    task.as_deref(),
                );
            }
            // The helper refused (it could not prove the holder): nothing was signalled; said in the log.
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: the heavy queue holder {} of {crewmate_id} was not ended: {e}",
                    h.pid
                );
            }
        }
    }
    // Forget holders that are gone.
    mem.asked.retain(|k, _| seen.contains(k));
    mem.first_seen.retain(|k, _| seen.contains(k));
    ended
}

/// Start the guard: a tick every [`TICK`] on a server that has isolation and a heavy queue.
#[cfg(not(test))]
pub(crate) fn start(hub: std::sync::Weak<Hub>) {
    tokio::spawn(async move {
        let mut mem = Memory::default();
        let mut tick = tokio::time::interval(TICK);
        loop {
            tick.tick().await;
            let Some(h) = hub.upgrade() else {
                return;
            };
            if h.crew.store.isolation().is_none() {
                continue;
            }
            let slots = atlas_core::heavy::slots();
            let hh = h.clone();
            mem = tokio::task::spawn_blocking(move || {
                if let Some(g) = ground(&hh) {
                    ensure_slot_files(&g.queue, slots);
                }
                tick_blocking(&hh, super::now_s(), &mut mem, None);
                mem
            })
            .await
            .unwrap_or_default();
        }
    });
}

/// A task's wall time ended (`budget::wall`): end what its crewmate still holds in the queue, now. Never waits.
pub(crate) fn end_for_task(hub: &Hub, crewmate_id: &str) {
    let Some(hub) = hub.crew.hub_arc() else {
        return;
    };
    let id = crewmate_id.to_string();
    tokio::task::spawn_blocking(move || {
        tick_blocking(
            &hub,
            super::now_s(),
            &mut Memory::default(),
            Some((&id, Limit::Deadline)),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> u32 {
        atlas_core::sys::uid()
    }

    fn lock_line(pid: u32, m: &std::fs::Metadata) -> String {
        let (maj, min) = major_minor(m.dev());
        format!(
            "1: FLOCK  ADVISORY  WRITE {pid} {maj:02x}:{min:02x}:{} 0 EOF\n",
            m.ino()
        )
    }

    fn queue(t: &Path) -> PathBuf {
        let q = t.join("heavy");
        std::fs::create_dir_all(q.join("jobs")).unwrap();
        std::fs::write(q.join("slot-0.lock"), "").unwrap();
        std::fs::write(q.join("slot-1.lock"), "").unwrap();
        q
    }

    fn record(q: &Path, id: &str, pid: u32, user: &str, started_ms: u64) {
        std::fs::write(
            q.join("jobs").join(format!("{id}.json")),
            json!({"id": id, "pid": pid, "label": "cargo", "command": "cargo build", "cwd": "/var/lib/atlas-cm/x/tasks/t9",
                   "project": "p", "state": "running", "queued_at": started_ms, "started_at": started_ms, "slot": 0, "user": user})
            .to_string(),
        )
        .unwrap();
    }

    // The attribution is what the kernel recorded: the file's owner, not the text a job wrote about itself.
    #[test]
    fn a_holder_belongs_to_the_owner_of_its_record_not_to_the_user_it_claims() {
        let t = tempfile::tempdir().unwrap();
        let q = queue(t.path());
        let m = std::fs::metadata(q.join("slot-0.lock")).unwrap();
        record(&q, "1-4242", 4242, "atlas-cm-someoneelse", 5_000);
        let h = holders(&q, &lock_line(4242, &m), &|_| Some(me() + 1));
        assert_eq!(h.len(), 1, "{h:?}");
        assert_eq!(
            h[0].uid,
            me(),
            "the record file is ours; the process owner and the claim are not used"
        );
        assert_eq!(
            (h[0].slot, h[0].pid, h[0].started_ms),
            (0, 4242, Some(5_000))
        );
        assert_eq!(h[0].label.as_deref(), Some("cargo"));
    }

    #[test]
    fn a_holder_with_no_record_is_the_owner_of_its_process_and_a_waiter_or_other_lock_is_nobodys() {
        let t = tempfile::tempdir().unwrap();
        let q = queue(t.path());
        let m = std::fs::metadata(q.join("slot-1.lock")).unwrap();
        let h = holders(&q, &lock_line(777, &m), &|pid| (pid == 777).then_some(1234));
        assert_eq!(
            h,
            vec![Held {
                slot: 1,
                pid: 777,
                uid: 1234,
                started_ms: None,
                label: None,
                cwd: None
            }]
        );
        // A process that is gone (no owner) has nothing to end.
        assert!(holders(&q, &lock_line(777, &m), &|_| None).is_empty());
        // A waiter ("->"), a POSIX lock and a lock on another file are not holders of a slot.
        let w = lock_line(777, &m).replace("1: FLOCK", "1: -> FLOCK");
        assert!(holders(&q, &w, &|_| Some(1)).is_empty());
        let p = lock_line(777, &m).replace("FLOCK", "POSIX");
        assert!(holders(&q, &p, &|_| Some(1)).is_empty());
        let other = std::fs::metadata(t.path()).unwrap();
        assert!(holders(&q, &lock_line(777, &other), &|_| Some(1)).is_empty());
    }

    #[test]
    fn a_hold_passes_at_its_minutes_and_zero_is_no_limit() {
        assert_eq!(due(1000 + 3600, 1000, 60), Some(Limit::Hold));
        assert_eq!(due(1000 + 3599, 1000, 60), None);
        assert_eq!(due(10_000_000, 1000, 0), None);
        // A clock that went back never ends anyone.
        assert_eq!(due(500, 1000, 1), None);
    }

    #[test]
    fn the_slot_files_are_made_once_and_never_touched_when_they_exist() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let q = t.path().join("heavy");
        std::fs::create_dir_all(&q).unwrap();
        std::fs::write(q.join("slot-0.lock"), "mine").unwrap();
        ensure_slot_files(&q, 3);
        assert_eq!(
            std::fs::read_to_string(q.join("slot-0.lock")).unwrap(),
            "mine"
        );
        let mode = std::fs::metadata(q.join("slot-2.lock"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o644);
        assert!(!q.join("slot-3.lock").exists());
    }
}
