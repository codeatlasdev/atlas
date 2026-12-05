//! The worktree of a task that runs beside others of its crewmate (#802): whether a task gets one, and its end.
//!
//! A crewmate with `concurrency` 1 (the default) works in its one tree and every task starts clean at its base
//! (`project::start_task`). With `concurrency` above 1 and a Git project, each task works in a worktree of its own made
//! from the crewmate's clone at the task's base (`project::add_task_tree`), so no task sees another's branch or
//! uncommitted changes, and it is removed when the task ends, what it left kept on a leftover branch.

use crate::crew::project;
use crate::crew::store::{Crewmate, ProjectRef};
use crate::server::Hub;

/// [`tasks_at_once`] from the store alone (the memory cap and the settings sum have no hub in hand).
pub(crate) fn tasks_at_once_of(store: &crate::crew::store::CrewStore, crewmate_id: &str) -> usize {
    let git = store
        .load_crewmate(crewmate_id)
        .is_ok_and(|c| matches!(c.project, Some(ProjectRef::Git { .. })));
    if git {
        store.crewmate_limits(crewmate_id).tasks_at_once()
    } else {
        1
    }
}

/// How many tasks of `crewmate_id` run at once now: its `concurrency` (`limits.json`), and 1 for a crewmate with no Git
/// project (a folder or none has no worktree to give each task). Read from the store on every call, so a change applies
/// to the next task that starts.
pub(crate) fn tasks_at_once(hub: &Hub, crewmate_id: &str) -> usize {
    tasks_at_once_of(&hub.crew.store, crewmate_id)
}

/// End of a task: remove the worktree it had of its own, keeping what it left. Nothing for a task that had none.
pub(super) async fn release(hub: &Hub, crewmate: &Crewmate, task_id: &str) {
    let iso = hub.crew.store.isolated(&crewmate.id);
    let main = project::task_tree(&hub.crew.dir, &crewmate.id, None, iso.as_ref());
    let tree = project::task_tree(&hub.crew.dir, &crewmate.id, Some(task_id), iso.as_ref());
    if tree == main {
        return;
    }
    let git = hub.crew.store.git_in(&tree);
    match project::remove_task_tree(&main, &tree, &crewmate.id, task_id, &git).await {
        Ok(kept) => {
            if let Some(branch) = kept {
                hub.crew.audit.record(
                    Some(&crewmate.id),
                    "leftover_saved",
                    serde_json::json!({
                        "task_id": task_id,
                        "branch": branch,
                        "left_by": task_id,
                    }),
                );
            }
        }
        Err(e) => {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {}: the work tree of task {task_id} could not be removed ({e}); it stays at {}",
                crewmate.id,
                tree.display()
            );
        }
    }
}
