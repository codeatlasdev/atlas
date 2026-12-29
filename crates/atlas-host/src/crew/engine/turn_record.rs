//! Which processes a headless turn has running, written down while they run: `crew/<id>/turns/<task>.<pid>`. A hostd
//! that ends a turn removes the line with it; one that was killed leaves it, and the next one ends what it names before
//! it starts the task again (`runner::recover`): without that the old engine works on in the same tree until its next
//! write to the dead pipe.
//!
//! A process is signalled only when it is proven to be the turn's: a number is anyone's after a reboot, and a group's
//! once it has emptied. `<task>.starting` is written before the process is started, so that a hostd killed before it
//! could write the number down is still known to have been starting one.

use std::path::{Path, PathBuf};

use crate::crew::store::CrewStore;

const STARTING: &str = "starting";

/// How much earlier than the clock says a process may seem to have started: Linux counts whole seconds from a boot time
/// that is itself cut to the second.
const CLOCK_SLACK: u64 = 2;

pub(crate) fn dir(store: &CrewStore, crewmate_id: &str) -> PathBuf {
    store.crewmate_dir(crewmate_id).join("turns")
}

/// Written before a turn's process is started; removed once it is noted, or could not be started.
pub(super) fn intent(dir: &Path, task_id: &str, tree: &Path) -> Option<PathBuf> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let since = now.saturating_sub(CLOCK_SLACK);
    put(dir, &format!("{task_id}.{STARTING}"), since, tree)
}

/// The note of a started process, or `None` when it is already gone or cannot be written (said in the log).
pub(super) fn write(dir: &Path, task_id: &str, pid: u32, tree: &Path) -> Option<PathBuf> {
    let start = atlas_core::procs::start_time(pid)?;
    put(dir, &format!("{task_id}.{pid}"), start, tree)
}

/// A note is three lines: the boot it was written in, a start time, the tree the turn works in.
fn put(dir: &Path, name: &str, start: u64, tree: &Path) -> Option<PathBuf> {
    let path = dir.join(name);
    // tree-access: only resolves the name of the turn's tree, to compare with what the OS says a process works in
    let tree = tree.canonicalize().unwrap_or_else(|_| tree.to_path_buf());
    let note = format!(
        "{}\n{start}\n{}",
        atlas_core::sys::boot_id(),
        tree.display()
    );
    // tree-access: hostd's own record in its store, never in a crewmate's tree
    let written = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, note));
    match written {
        Ok(()) => Some(path),
        Err(e) => {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot note a turn's process in {name}: {e}");
            None
        }
    }
}

/// A turn of `task_id` whose engine was never noted may still have these processes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Held {
    pub task_id: String,
    pub pids: Vec<u32>,
}

struct Note {
    path: PathBuf,
    task_id: String,
    /// `None`: the intent, written before there was a process.
    pid: Option<u32>,
    boot: String,
    start: u64,
    tree: PathBuf,
}

/// The records of `crewmate_id`: regular files with a record's name and content. Anything else is left where it is, and
/// no link is followed.
fn notes(dir: &Path) -> Vec<Note> {
    // tree-access: hostd's own records in its store
    if !std::fs::symlink_metadata(dir).is_ok_and(|m| m.is_dir()) {
        return vec![];
    }
    // tree-access: hostd's own records in its store
    let Ok(entries) = std::fs::read_dir(dir) else {
        return vec![];
    };
    entries
        .flatten()
        // tree-access: hostd's own records; the type of the entry itself, no link followed
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| {
            let name = e.file_name();
            let (task_id, kind) = name.to_str()?.rsplit_once('.')?;
            let pid = match kind {
                STARTING => None,
                // 0 and 1 are never a turn's: signalling their group would reach everything.
                pid => Some(pid.parse().ok().filter(|&p: &u32| p > 1)?),
            };
            if !crate::crew::pane::is_plain_name(task_id) {
                return None;
            }
            // tree-access: hostd's own record in its store
            let body = std::fs::read_to_string(e.path()).ok()?;
            let mut lines = body.splitn(3, '\n');
            Some(Note {
                path: e.path(),
                task_id: task_id.to_string(),
                pid,
                boot: lines.next()?.to_string(),
                start: lines.next()?.parse().ok()?,
                tree: PathBuf::from(lines.next()?),
            })
        })
        .collect()
}

/// Whether `pid` is a process of the turn: its environment names the task's pane (only Linux can read it), or it
/// started no earlier than the turn and works in the turn's tree.
fn proven(pid: u32, pane: &str, note: &Note) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    atlas_core::procs::env_var(pid, "ATLAS_PANE_KEY").as_deref() == Some(pane)
        || (!note.tree.as_os_str().is_empty()
            && atlas_core::procs::start_time(pid).is_some_and(|s| s >= note.start)
            && atlas_core::procs::cwd(pid).is_some_and(|c| c.starts_with(&note.tree)))
}

/// End what a noted process left: itself and its group while it is still the one noted; else, one by one, the members of
/// its group that are proven to be the turn's.
fn end(pid: u32, pane: &str, note: &Note) {
    match atlas_core::procs::start_time(pid) {
        Some(start) if start == note.start => atlas_core::sys::kill_tree(pid),
        // The clock was set since: the start no longer matches, but its own environment names the task (Linux).
        Some(_) if atlas_core::procs::env_var(pid, "ATLAS_PANE_KEY").as_deref() == Some(pane) => {
            atlas_core::sys::kill_tree(pid);
        }
        // The number is another process's: the turn's group had emptied before it was given out again.
        Some(_) => {}
        None => {
            for member in atlas_core::procs::group(pid) {
                if proven(member, pane, note) {
                    atlas_core::sys::force_kill(member);
                } else {
                    // i18n-ignore: log
                    eprintln!(
                        "atlas crew: task {}: process {member} of the old turn's group {pid} is not proven to be of the turn: left running",
                        note.task_id
                    );
                }
            }
        }
    }
}

#[cfg(unix)]
/// The engine of `task_id` is gone: end the members of its group that are proven to be of its turn, and drop its note.
pub(super) fn end_left(dir: &Path, crewmate_id: &str, task_id: &str) {
    let boot = atlas_core::sys::boot_id();
    let pane = crate::crew::pane::key(crewmate_id, task_id);
    for note in notes(dir).iter().filter(|n| n.task_id == task_id) {
        if let Some(pid) = note.pid
            && atlas_core::sys::same_boot(&note.boot, &boot)
        {
            end(pid, &pane, note);
        }
        // tree-access: hostd's own record in its store
        let _ = std::fs::remove_file(&note.path);
    }
}

/// End what an earlier hostd left running for this crewmate, whatever became of the task. What is returned could not be
/// ended because it is only guessed: a process of a turn that was starting and was never noted.
pub(crate) fn end_all(
    store: &CrewStore,
    crewmate_id: &str,
    keep: &std::collections::HashSet<String>,
) -> Vec<Held> {
    let boot = atlas_core::sys::boot_id();
    let (mut notes, stale): (Vec<Note>, Vec<Note>) = notes(&dir(store, crewmate_id))
        .into_iter()
        // A turn this hostd takes up (`held`) goes on, and its note stays for the hostd after it.
        .filter(|n| !keep.contains(&n.task_id))
        .partition(|n| !boot.is_empty() && atlas_core::sys::same_boot(&n.boot, &boot));
    // The noted processes first: an intent left beside one of them says nothing more.
    notes.sort_by_key(|n| n.pid.is_none());
    let mut noted = std::collections::HashSet::new();
    let mut held = vec![];
    for note in &notes {
        let pane = crate::crew::pane::key(crewmate_id, &note.task_id);
        if let Some(pid) = note.pid {
            noted.insert(note.task_id.as_str());
            end(pid, &pane, note);
        } else if !noted.contains(note.task_id.as_str()) {
            let pids: Vec<u32> = atlas_core::procs::table()
                .into_iter()
                .map(|p| p.pid)
                .filter(|&p| proven(p, &pane, note))
                .collect();
            if !pids.is_empty() {
                held.push(Held {
                    task_id: note.task_id.clone(),
                    pids,
                });
            }
        }
    }
    for note in notes.iter().chain(&stale) {
        // tree-access: hostd's own record in its store
        let _ = std::fs::remove_file(&note.path);
    }
    held
}

#[cfg(all(test, unix))]
#[path = "turn_record/tests.rs"]
mod tests;
