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

/// Whether `task` gets a worktree of its own (confined by the helper's write sandbox) and not the crewmate's own tree (`<dir>/work`, the
/// clone itself, which no sandbox can confine): a task that has one already (a restart) keeps it; a Git project's task that does not
/// resume where it was gets one when its crewmate runs several tasks at once, or when another task holds the only tree
/// (`suspend::tree_taken`). The one decision of `prompt::prepare_work_dir`, made once, where the worker takes the task from its queue
/// ([`decide`]): it is not made again with a limit the owner changed in between (#1004, N6).
pub(super) fn gets_own_tree(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &crate::crew::store::Task,
) -> bool {
    let iso = hub.crew.store.isolated(&crewmate.id);
    let main = project::task_tree(&hub.crew.dir, &crewmate.id, None, iso.as_ref());
    let own_existed =
        project::task_tree(&hub.crew.dir, &crewmate.id, Some(&task.id), iso.as_ref()) != main;
    let resume =
        task.resumed || super::recover::recovered_wait(task) || super::suspend::is_resume(task);
    own_existed
        || (matches!(crewmate.project, Some(ProjectRef::Git { .. }))
            && !resume
            && (tasks_at_once(hub, &crewmate.id) > 1
                // A task suspended at a held call keeps the crewmate's own tree: this one works in a tree of its own.
                || super::suspend::tree_taken(hub, &crewmate.id, &task.id)))
}

/// What the worker decided for `task` when it took it from the queue: whether it gets a worktree of its own. `None` for a task that
/// did not come through the worker (it is decided where it starts, [`gets_own_tree`]).
pub(super) fn decided(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<bool> {
    hub.crew
        .runners
        .0
        .lock()
        .get(crewmate_id)
        .and_then(|r| r.decided.get(task_id).copied())
}

/// Whether the decision [`gets_own_tree`] says the task works in the crewmate's own tree, for an isolated crewmate with a Git
/// project (the tree no sandbox confines): it then runs alone (#1004).
pub(super) fn uses_main_tree(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &crate::crew::store::Task,
) -> bool {
    hub.crew.store.isolated(&crewmate.id).is_some()
        && matches!(crewmate.project, Some(ProjectRef::Git { .. }))
        && !gets_own_tree(hub, crewmate, task)
}

/// Why this server cannot run several tasks of an isolated crewmate at once (#1004, round 4 M3): the tasks that have a worktree of their own
/// are confined by the spawn helper, which advertises `write_sandbox` only where the kernel has Landlock and the helper has cgroup v2
/// (`EndTask` needs a cgroup per task). Without it the tasks would run side by side unconfined, so the setting and the start of such a
/// task are refused, and `atlas crew status` says so.
#[cfg(target_os = "linux")]
pub(crate) const NO_CONFINEMENT: &str = "several tasks at once need the write sandbox between tasks, and this server's spawn helper does not offer it, or did not answer: it needs Linux 5.19 or newer with Landlock, cgroup v2 and a helper of this version (run: atlas crew update); `atlas crew status` names what is missing";

/// [`NO_CONFINEMENT`] when `crewmate_id` runs as its own Linux user and its helper answers without `write_sandbox`; `None` otherwise (a
/// crewmate that is not isolated has no helper, and one whose helper does not answer is refused elsewhere).
pub(crate) async fn confinement_missing(hub: &Hub, crewmate_id: &str) -> Option<String> {
    #[cfg(target_os = "linux")]
    if let Some((setup, _)) = hub
        .crew
        .store
        .isolation()
        .zip(hub.crew.store.isolated(crewmate_id))
    {
        let client = crate::crew::spawn::client::Client::at(&setup.socket);
        // A helper that does not answer is a helper that did not say it confines: refused, never taken as fine.
        let confines = tokio::task::spawn_blocking(move || client.about())
            .await
            .ok()
            .and_then(Result::ok)
            .is_some_and(|about| {
                about
                    .caps
                    .iter()
                    .any(|c| c == crate::crew::spawn::protocol::CAP_WRITE_SANDBOX)
            });
        return (!confines).then(|| NO_CONFINEMENT.to_string());
    }
    let _ = (hub, crewmate_id);
    None
}

/// A test's answer to [`end_task`] (what the helper says when asked to end a task), per runtime.
#[cfg(test)]
type TestEndTask = std::sync::Arc<dyn Fn(&str) -> std::io::Result<()> + Send + Sync>;
#[cfg(test)]
static TEST_END_TASK: crate::crew::test_scope::PerRuntime<TestEndTask> =
    crate::crew::test_scope::PerRuntime::new();

/// The helper ends the task (`Some(true)`), cannot (`Some(false)`), or is the real one (`None`); `seen` is told which task.
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn set_test_end_task(works: Option<bool>, seen: impl Fn(&str) + Send + Sync + 'static) {
    TEST_END_TASK.set(works.map(|ok| -> TestEndTask {
        std::sync::Arc::new(move |task| {
            seen(task);
            if ok {
                Ok(())
            } else {
                Err(std::io::Error::other("the helper cannot end the task"))
            }
        })
    }));
}

/// Ask the helper to end every process of the confined task `task_id` of an isolated crewmate, and wait until none is left: what its
/// agent started and what that left behind with `setsid` (#1004, N4). hostd's git at the end of the task, and the removal of its
/// tree, run only after this, so nothing of the task can race them. A crewmate that is not isolated, or a helper that confines no
/// task (no Landlock), has nothing to end.
async fn end_task(hub: &Hub, crewmate_id: &str, task_id: &str) -> Result<(), String> {
    #[cfg(test)]
    if let Some(f) = TEST_END_TASK.get() {
        return f(task_id).map_err(|e| e.to_string());
    }
    #[cfg(unix)]
    if let Some((setup, iso)) = hub
        .crew
        .store
        .isolation()
        .zip(hub.crew.store.isolated(crewmate_id))
    {
        let client = crate::crew::spawn::client::Client::at(&setup.socket);
        let (user, task) = (iso.user.clone(), task_id.to_string());
        return tokio::task::spawn_blocking(move || {
            let about = client.about()?;
            if !about
                .caps
                .iter()
                .any(|c| c == crate::crew::spawn::protocol::CAP_WRITE_SANDBOX)
            {
                return Ok(());
            }
            client.end_task(&user, &task)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string());
    }
    let _ = (hub, crewmate_id, task_id);
    Ok(())
}

/// The marker that an unconfined task ran in the crewmate's own tree since the crewmate's processes were last ended (a file of
/// hostd's own, so a restart of hostd keeps it).
fn unconfined_marker(hub: &Hub, crewmate_id: &str) -> std::path::PathBuf {
    hub.crew
        .store
        .crewmate_dir(crewmate_id)
        .join("unconfined-ran")
}

/// A task is about to run in the crewmate's own tree, which no sandbox confines: what it leaves running could write in the trees
/// of the confined tasks that come after it, so the crewmate's processes are ended before the first of them ([`reap_unconfined`]).
pub(super) fn mark_unconfined(hub: &Hub, crewmate_id: &str) {
    // tree-access: hostd's own marker in the store directory of the crewmate, never in a crewmate's tree
    let _ = std::fs::write(unconfined_marker(hub, crewmate_id), b"");
}

/// Whether the crewmate's processes must be ended before a confined task starts: an unconfined one ran since the last time.
pub(super) fn unconfined_ran(hub: &Hub, crewmate_id: &str) -> bool {
    // tree-access: stat of hostd's own marker
    unconfined_marker(hub, crewmate_id).exists()
}

/// End every process of the crewmate (its leaf, whatever called `setsid`) before a confined task starts, once an unconfined one ran
/// (#1004, N4). Nothing of the crewmate is running then: the unconfined task ran alone and has ended. The marker goes only when the
/// helper did it.
pub(super) async fn reap_unconfined(hub: &Hub, crewmate_id: &str) -> Result<(), String> {
    crate::crew::knowledge::taint::reap(hub, crewmate_id).map_err(|e| e.to_string())?;
    // tree-access: hostd's own marker
    let _ = std::fs::remove_file(unconfined_marker(hub, crewmate_id));
    Ok(())
}

/// End of a task: remove the worktree it had of its own, keeping what it left. Nothing for a task that had none.
pub(super) async fn release(hub: &Hub, crewmate: &Crewmate, task_id: &str) {
    let iso = hub.crew.store.isolated(&crewmate.id);
    let main = project::task_tree(&hub.crew.dir, &crewmate.id, None, iso.as_ref());
    let tree = project::task_tree(&hub.crew.dir, &crewmate.id, Some(task_id), iso.as_ref());
    if tree == main {
        return;
    }
    // Nothing of the task may run while hostd's git works in its tree: a process it left behind could swap a directory for a link
    // while the tree is removed, or move the refs hostd reads. A task that cannot be ended keeps its tree.
    if let Err(e) = end_task(hub, &crewmate.id, task_id).await {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {}: task {task_id} could not be ended ({e}); its work tree stays at {}",
            crewmate.id,
            tree.display()
        );
        hub.crew.audit.record(
            Some(&crewmate.id),
            "task_end_failed",
            serde_json::json!({"task_id": task_id, "error": e}),
        );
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
