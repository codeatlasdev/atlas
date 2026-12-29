//! Which processes a headless turn has running, written down while they run: `crew/<id>/turns/<task>.<pid>`, holding
//! the process's start time (a pid alone can be anyone's by the time it is read). A hostd that ends a turn removes the
//! line with it; one that was killed leaves it, and the next one ends what it names before it starts the task again
//! (`runner::recover`): without that the old engine works on in the same tree until its next write to the dead pipe.

use std::path::{Path, PathBuf};

use crate::crew::store::CrewStore;

pub(crate) fn dir(store: &CrewStore, crewmate_id: &str) -> PathBuf {
    store.crewmate_dir(crewmate_id).join("turns")
}

/// The file written, or `None` when the process is already gone or the line cannot be written (said in the log).
pub(super) fn write(dir: &Path, task_id: &str, pid: u32) -> Option<PathBuf> {
    let start = atlas_core::procs::start_time(pid)?;
    let path = dir.join(format!("{task_id}.{pid}"));
    // tree-access: hostd's own record in its store, never in a crewmate's tree
    let written =
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, start.to_string()));
    match written {
        Ok(()) => Some(path),
        Err(e) => {
            // i18n-ignore: log
            eprintln!("atlas crew: task {task_id}: cannot note its process {pid}: {e}");
            None
        }
    }
}

/// End what an earlier hostd left running for this crewmate, whatever became of the task: each noted process that is
/// still the one noted, with its group, and what is left of the group when its leader is gone (a group's id is nobody
/// else's while it has members).
pub(crate) fn end_all(store: &CrewStore, crewmate_id: &str) {
    // tree-access: hostd's own record in its store
    let Ok(entries) = std::fs::read_dir(dir(store, crewmate_id)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.rsplit_once('.'))
            .and_then(|(_, p)| p.parse::<u32>().ok())
        else {
            continue;
        };
        // tree-access: hostd's own record in its store
        let noted = std::fs::read_to_string(entry.path())
            .ok()
            .and_then(|s| s.parse::<u64>().ok());
        let now = atlas_core::procs::start_time(pid);
        if noted.is_some() && (now.is_none() || now == noted) {
            atlas_core::sys::kill_tree(pid);
        }
        // tree-access: hostd's own record in its store
        let _ = std::fs::remove_file(entry.path());
    }
}
