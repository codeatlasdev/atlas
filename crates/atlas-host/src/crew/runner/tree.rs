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

/// Whether `task` will work in the crewmate's own tree (`<dir>/work`, the clone itself) and not in a worktree of its own: an
/// isolated crewmate's task on a Git project that is not given one. That is a task that resumes where it was (a restart, a wait
/// for an answer) and had none, and every task of a crewmate that runs one at a time. It is not confined by the helper's write
/// sandbox (its tree is the clone: `.git/config`, hooks), so the worker never runs it beside another task of the crewmate (#1004).
/// The decision of `prompt::prepare_work_dir`, made before the task starts.
pub(super) fn uses_main_tree(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &crate::crew::store::Task,
) -> bool {
    let iso = hub.crew.store.isolated(&crewmate.id);
    if iso.is_none() || !matches!(crewmate.project, Some(ProjectRef::Git { .. })) {
        return false;
    }
    let main = project::task_tree(&hub.crew.dir, &crewmate.id, None, iso.as_ref());
    if project::task_tree(&hub.crew.dir, &crewmate.id, Some(&task.id), iso.as_ref()) != main {
        return false;
    }
    let resume =
        task.resumed || super::recover::recovered_wait(task) || super::suspend::is_resume(task);
    resume
        || !(tasks_at_once(hub, &crewmate.id) > 1
            || super::suspend::tree_taken(hub, &crewmate.id, &task.id))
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
        Ok(released) => {
            // The work kept is recorded before any report of what could not be cleaned, so a reader
            // that sees `task_branch_delete_failed` always finds the leftover already recorded.
            if let Some(branch) = released.kept {
                crate::crew::leftovers::record(
                    &hub.crew.store,
                    &git,
                    &main,
                    &crewmate.id,
                    &branch,
                    task_id,
                )
                .await;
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
            for (branch, error) in released.undeleted {
                hub.crew.audit.record(
                    Some(&crewmate.id),
                    "task_branch_delete_failed",
                    serde_json::json!({
                        "task_id": task_id,
                        "branch": branch,
                        "error": error,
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

/// Start of a task, in the tree that is already prepared (`repo`, `git` as for the checkout): take away the leftover
/// branches of the crewmate that are no longer kept (`leftovers::prune`), each audited as `leftover_pruned`. A task
/// is live while it is queued, running or waiting for an answer; once it is over, 30 days from the save is what keeps
/// its branch. A prune that fails is only logged: the task starts either way.
pub(super) async fn prune_leftovers(
    hub: &Hub,
    crewmate_id: &str,
    repo: &std::path::Path,
    git: &crate::crew::gitrun::Git,
) {
    use crate::crew::store::TaskState;
    let live = |task: &str| {
        hub.crew.store.task(crewmate_id, task).is_some_and(|t| {
            matches!(
                t.state,
                TaskState::Queued | TaskState::Running | TaskState::WaitingAction
            )
        })
    };
    match crate::crew::leftovers::prune(
        &hub.crew.store,
        git,
        repo,
        crewmate_id,
        crate::crew::store::now_s(),
        live,
    )
    .await
    {
        Ok(pruned) => {
            for p in pruned {
                hub.crew.audit.record(
                    Some(crewmate_id),
                    "leftover_pruned",
                    serde_json::json!({"task_id": p.task_id, "branch": p.branch}),
                );
            }
        }
        Err(e) => {
            // i18n-ignore: log
            eprintln!("atlas crew: crewmate {crewmate_id}: leftover branches not pruned ({e})");
        }
    }
}
