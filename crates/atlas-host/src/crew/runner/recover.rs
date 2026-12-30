//! What hostd does with the tasks a restart (an upgrade, a reboot, a crash) interrupted. Nothing a
//! user started is lost:
//!
//! - `queued` tasks queue again, in order.
//! - a `running` task goes back to the HEAD of its crewmate's queue with the same id, marked
//!   `resumed` and counted in `restarts`, and says so in a step. A conversational task continues its
//!   agent session (`resume_prompt`); a terminal one runs again. After `MAX_RESTARTS` interruptions
//!   it fails instead, so a task that takes the daemon down cannot loop.
//! - a live upgrade is not a restart for a `running` task whose terminal agent it handed over with the agent's hook token:
//!   the agent keeps running and the task stays `running` (`handoff`). A headless engine turn does not survive an
//!   upgrade (the old hostd ends it), and the task is resumed like after a restart.
//! - a `waiting_action` task stays waiting; the answer still reaches it (`recovered_wait`).
//! - an `ask_user` question belonged to an agent process that is gone: it is closed with a step.
//! - a paused crew starts nothing: `enqueue` holds the queue until `crew_resume`.

use super::{enqueue_front, enqueue_recovered};
use crate::crew::engine::turn_record::Held;
use crate::crew::now_s;
use crate::crew::store::{Crewmate, Step, Task, TaskState};
use crate::server::Hub;

/// How many restarts a task survives. The restart after that fails it.
pub(crate) const MAX_RESTARTS: u32 = 2;

/// The error of a task its `restarts`-th interruption exhausted the cap for.
fn cap_error(restarts: u32) -> String {
    format!(
        "interrupted by {restarts} server restarts in a row; not resumed again (it may be what stops the server)"
    )
}

/// The prompt a conversational task continues its session with: the agent's own context is in the
/// session, so this only says what happened and repeats the task.
pub(super) fn resume_prompt(task_prompt: &str) -> String {
    format!(
        "The server restarted and your previous run of the task \"{task_prompt}\" was interrupted. \
         Check what is already done (files, git status) and continue from there; do not start over."
    )
}

/// Whether `task` was waiting for the user when the daemon stopped (the runner picks up the wait).
pub(super) fn recovered_wait(task: &Task) -> bool {
    task.state == TaskState::WaitingAction && task.action.is_some()
}

fn step(text: &str) -> Step {
    Step {
        ts: now_s(),
        text: text.to_string(),
        group: None,
    }
}

/// Apply the restart to a task that was `running`: the task as it goes back to the queue, or the
/// failed one when it was interrupted too often.
fn interrupted(mut t: Task) -> Task {
    t.restarts += 1;
    // The prompt or question it waited on belonged to the agent that is gone. A delegated task it waits for does not: that
    // is a task of its own, hostd's record, and the resumed run goes back to waiting for it instead of delegating again.
    if !matches!(&t.run.waiting_on, Some(w) if w.kind == crate::crew::store::WaitKind::Child) {
        t.run.waiting_on = None;
    }
    if t.restarts > MAX_RESTARTS {
        t.state = TaskState::Failed;
        t.run.waiting_on = None;
        t.action = None;
        t.ask = None;
        t.error = Some(cap_error(t.restarts));
        t.ended_because = Some(crate::crew::ended::Ended::new(
            crate::crew::ended::Cause::ServerRestart,
            None,
        ));
        t.finished_at = Some(now_s());
        return t;
    }
    if t.ask.take().is_some() {
        t.steps
            .push(step("The question was dropped: the server restarted"));
    }
    t.steps
        .push(step("The server restarted; running this task again"));
    t.state = TaskState::Queued;
    t.resumed = true;
    t.finished_at = None;
    t
}

/// The task as a restart leaves it (for the contract fixture, which must come from the real code).
#[cfg(test)]
pub(crate) fn interrupted_for_fixture(t: Task) -> Task {
    interrupted(t)
}

/// The tasks whose held turn goes on, and those that were being ended, with the reply each had.
type HeldTurns = (
    std::collections::HashSet<String>,
    std::collections::HashMap<String, Option<String>>,
);

fn held_turns(hub: &Hub) -> HeldTurns {
    #[cfg(unix)]
    {
        let found = super::takeup::recover(hub);
        (found.taken, found.unknown)
    }
    #[cfg(windows)]
    {
        let _ = hub;
        HeldTurns::default()
    }
}

/// The work was done and the task was being ended: whether anyone was told cannot be known, and it is not done again.
fn result_unknown(hub: &Hub, crewmate: &Crewmate, t: &Task, words: Option<String>) {
    let why = atlas_i18n::t_in!(hub.crew.telegram.lang(), "cmd_hostd_turn_result_unknown");
    fail(hub, crewmate, t, why.to_string(), words);
}

/// Bring back the in-flight tasks of every crewmate. Runs once, when hostd starts.
pub(crate) fn recover(hub: &Hub) {
    let store = &hub.crew.store;
    // The headless turns the keeper still holds: taken up, or ended before anything else looks at their tasks.
    let (taken, unknown) = held_turns(hub);
    // The endpoint files a crash left for tasks whose tokens died with hostd (`task_hooks`); the resumed ones write theirs again.
    hub.crew.task_hooks.sweep(store);
    let mut kept: std::collections::HashSet<String> = Default::default();
    let crewmates = store.list_crewmates();
    // Before anything is queued: a worker started for one task must not find another's old engine in the tree.
    let mut held = std::collections::HashMap::new();
    for crewmate in &crewmates {
        for h in end_old_turns(hub, crewmate, &taken) {
            held.insert(h.task_id, h.pids);
        }
    }
    for crewmate in &crewmates {
        let tasks = store.read_tasks(&crewmate.id, crate::crew::store::default_task_limit());
        // Oldest first, so queued tasks keep their order; interrupted ones go to the head, last
        // one first, so the oldest of them ends up first.
        let mut resumed: Vec<Task> = vec![];
        let mut adopted: Vec<Task> = vec![];
        for t in tasks.into_iter().rev() {
            match t.state {
                // A task queued while a successor held recovery back is in the runner already.
                TaskState::Queued if super::is_known(hub, &crewmate.id, &t.id) => {}
                TaskState::Queued if super::side::resume(hub, &crewmate.id, &t) => {}
                TaskState::Queued => enqueue_recovered(hub, crewmate, t),
                TaskState::Running => {
                    if taken.contains(&t.id) {
                        adopted.push(t);
                        continue;
                    }
                    if let Some(words) = unknown.get(&t.id) {
                        result_unknown(hub, crewmate, &t, words.clone());
                        continue;
                    }
                    // An agent a live upgrade handed over (the terminals move to the new hostd, children untouched) with its
                    // hook token keeps running: the task stays `running` and its worker takes the agent up (`handoff`). No
                    // second agent starts and the task is not queued again.
                    // A crew, a group or a crewmate that is paused starts nothing: the agent goes and the task waits, as after a
                    // restart (a pause received while recovery was held back found no runner to cancel).
                    if crewmate.engine.is_none()
                        && hub.crew.may_start(&crewmate.id).is_ok()
                        && let Some(agent) = super::handoff::live_agent(hub, crewmate, &t.id)
                    {
                        super::handoff::adopt(hub, &t.id, agent);
                        adopted.push(t);
                        continue;
                    }
                    // One whose token did not come (a daemon older than the handover of tokens) belongs to the run being
                    // replaced, and the resumed run starts an agent of its own: two agents on one task would both act (a second
                    // pull request) and one would answer for the other.
                    end_adopted_agent(hub, &crewmate.id, &t.id);
                    // Its token (handed over with the terminal) is not the resumed run's: that one gets a new token, and what the
                    // old agent left behind stays refused.
                    hub.crew.task_hooks.revoke(store, &crewmate.id, &t.id);
                    if let Some(pids) = held.get(&t.id) {
                        hold_back(hub, crewmate, &t, pids);
                        continue;
                    }
                    if let Some(t) = interrupted_and_stored(hub, crewmate, t) {
                        resumed.push(t);
                    }
                }
                // The card of a dropped start or of a delegation the owner has not answered has no run behind it: it stays
                // a card until the owner answers.
                TaskState::WaitingAction
                    if !matches!(
                        t.action,
                        Some(
                            crate::crew::store::TaskAction::Dropped { .. }
                                | crate::crew::store::TaskAction::Delegation { .. }
                                // Suspended at a held call: `suspend::reopen_all` asks again and waits.
                                | crate::crew::store::TaskAction::Approval(_)
                        )
                    ) =>
                {
                    enqueue_front(hub, crewmate, t)
                }
                _ => {}
            }
        }
        for t in resumed
            .into_iter()
            .rev()
            .filter(|t| t.state == TaskState::Queued)
        {
            enqueue_front(hub, crewmate, t);
        }
        // Their agents run already: first in line.
        for t in adopted {
            kept.insert(t.id.clone());
            super::enqueue_adopted(hub, crewmate, t);
        }
    }
    // The tokens handed over for an agent that is not kept (its task ended after they were sent, its pty was gone, or it is resumed):
    // none stays valid, whatever the task did meanwhile.
    hub.crew.task_hooks.settle_restored(store, &kept);
}

/// End what is left of the headless turns of a hostd that is gone (`kill -9`: an engine that prints nothing goes on until
/// it next writes to its dead pipe). Run as the crew user, each process was written down (`engine::turn_record`). Run as
/// the crewmate's own user, the helper ends it: by task when the task has a cgroup of its own, and else with everything of
/// that user, which only happens while no terminal of the crewmate is alive.
fn end_old_turns(
    hub: &Hub,
    crewmate: &Crewmate,
    taken: &std::collections::HashSet<String>,
) -> Vec<Held> {
    let held = crate::crew::engine::turn_record::end_all(&hub.crew.store, &crewmate.id, taken);
    #[cfg(unix)]
    end_old_isolated_turns(hub, crewmate, taken);
    held
}

/// A task whose old engine may still run is not started again beside it: it fails and says which processes to look at.
fn hold_back(hub: &Hub, crewmate: &Crewmate, t: &Task, pids: &[u32]) {
    let pids = pids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let error = atlas_i18n::t_in!(
        hub.crew.telegram.lang(),
        "cmd_hostd_turn_may_still_run",
        pids = pids
    );
    fail(hub, crewmate, t, error.to_string(), None);
}

/// End a `running` task as a restart leaves one it does not run again.
fn fail(hub: &Hub, crewmate: &Crewmate, t: &Task, error: String, words: Option<String>) {
    let stored = hub.crew.store.update_task(&crewmate.id, &t.id, |stored| {
        if stored.state != TaskState::Running {
            return Err(NOT_RUNNING.to_string());
        }
        stored.state = TaskState::Failed;
        if words.is_some() {
            stored.reply = words.clone();
        }
        stored.run.waiting_on = None;
        stored.action = None;
        stored.ask = None;
        stored.error = Some(error.clone());
        stored.ended_because = Some(crate::crew::ended::Ended::new(
            crate::crew::ended::Cause::ServerRestart,
            None,
        ));
        stored.finished_at = Some(now_s());
        Ok(())
    });
    // The hostd before this one may have audited the end and died before it stored it.
    let audited = || {
        let query = crate::crew::audit::Query {
            since: None,
            limit: 1000,
            kind: Some("task_finished".into()),
        };
        let lines = hub.crew.audit.read(Some(&crewmate.id), &query);
        lines.iter().any(|l| l["task_id"] == t.id.as_str())
    };
    if stored.is_ok()
        && !audited()
        && let Some(ended) = hub.crew.store.task(&crewmate.id, &t.id)
    {
        super::outcome::audit_task(hub, &crewmate.id, "task_finished", &ended);
    }
    if let Err(e) = stored
        && e != NOT_RUNNING
    {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: task {}: cannot record that it is held back: {e}",
            t.id
        );
    }
}

#[cfg(unix)]
fn end_old_isolated_turns(
    hub: &Hub,
    crewmate: &Crewmate,
    taken: &std::collections::HashSet<String>,
) {
    use crate::crew::spawn::{client::Client, protocol::CAP_WRITE_SANDBOX};
    let store = &hub.crew.store;
    let Some((setup, iso)) = store.isolation().zip(store.isolated(&crewmate.id)) else {
        return;
    };
    if crewmate.engine.is_none() {
        return;
    }
    let running: Vec<Task> = store
        .read_tasks(&crewmate.id, crate::crew::store::default_task_limit())
        .into_iter()
        // A turn taken up goes on (`takeup`: the crewmate's only running one).
        .filter(|t| t.state == TaskState::Running && !taken.contains(&t.id))
        .collect();
    if running.is_empty() {
        return;
    }
    let client = Client::at(&setup.socket);
    let confines = client
        .about()
        .is_ok_and(|a| a.caps.iter().any(|c| c == CAP_WRITE_SANDBOX));
    let mut ended = confines;
    for t in &running {
        ended &= confines
            && !crate::crew::runner::tree::uses_main_tree(hub, crewmate, t)
            && client.end_task(&iso.user, &t.id).is_ok();
    }
    let has_terminal = has_terminal(hub, &crewmate.id);
    if !ended
        && !has_terminal
        && let Err(e) = client.reap(&iso.user)
    {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {}: the old turn was not ended: {e}",
            crewmate.id
        );
    }
}

/// Whether a terminal of one of the crewmate's panes is alive.
#[cfg(unix)]
pub(super) fn has_terminal(hub: &Hub, crewmate_id: &str) -> bool {
    let mine = crate::crew::pane::key(crewmate_id, "");
    hub.sessions.lock().values().any(|s| {
        s.exited().is_none()
            && s.meta
                .scope
                .pane_key
                .as_deref()
                .is_some_and(|k| k.starts_with(&mine))
    })
}

/// End the terminal agent a live upgrade handed over for `task` (the one session of its pane that is still alive), and say why in
/// the crewmate's audit. Nothing else is touched: a terminal that is no task's pane is the owner's.
fn end_adopted_agent(hub: &Hub, crewmate_id: &str, task_id: &str) {
    let pane = crate::crew::pane::key(crewmate_id, task_id);
    let alive = hub
        .sessions
        .lock()
        .values()
        .any(|s| s.meta.scope.pane_key.as_deref() == Some(&pane) && s.exited().is_none());
    if !alive {
        return;
    }
    hub.crew.audit.record(
        Some(crewmate_id),
        "agent_ended",
        serde_json::json!({"task_id": task_id, "reason": "recovered"}),
    );
    super::kill_running(hub, crewmate_id, task_id);
}

/// Test-only: runs between recovery's read of a task and its write of the interruption, so a test can land a cancel there.
#[cfg(test)]
pub(crate) static TEST_BEFORE_INTERRUPT: parking_lot::Mutex<
    Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
> = parking_lot::Mutex::new(None);

/// The task as the restart leaves it, recorded. It is written over the task as the store has it now, and only while that says
/// `running`: a cancel that landed since recovery read the task (a successor holds recovery back while clients are served) is
/// not written over. `None`: the task is not resumed.
fn interrupted_and_stored(hub: &Hub, crewmate: &Crewmate, t: Task) -> Option<Task> {
    #[cfg(test)]
    {
        let hook = TEST_BEFORE_INTERRUPT.lock().clone();
        if let Some(hook) = hook {
            hook();
        }
    }
    let id = t.id.clone();
    match hub.crew.store.update_task(&crewmate.id, &id, |stored| {
        if stored.state != TaskState::Running {
            return Err(NOT_RUNNING.to_string());
        }
        *stored = interrupted(stored.clone());
        Ok(())
    }) {
        Ok(Some((task, ()))) => Some(task),
        Ok(None) => None,
        Err(e) if e == NOT_RUNNING => None,
        Err(e) => {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {} task {id}: cannot record the restart interruption: {e}",
                crewmate.id
            );
            None
        }
    }
}

/// `update_task`'s refusal of a task that is not `running` any more.
const NOT_RUNNING: &str = "the task is not running any more";

#[cfg(test)]
mod tests {
    use super::*;

    fn running(restarts: u32) -> Task {
        let mut t = Task::new("test", "do it");
        t.state = TaskState::Running;
        t.restarts = restarts;
        t
    }

    // #199: the first and second restart resume, the third fails it; the cap is not off by one.
    #[test]
    fn a_task_is_resumed_until_the_cap_then_fails() {
        for (before, state) in [
            (0, TaskState::Queued),
            (1, TaskState::Queued),
            (2, TaskState::Failed),
        ] {
            let t = interrupted(running(before));
            assert_eq!(t.state, state, "after {before} earlier restarts");
            assert_eq!(t.restarts, before + 1);
        }
        let failed = interrupted(running(MAX_RESTARTS));
        assert!(failed.error.unwrap().contains('3'));
    }

    #[test]
    fn a_resumed_task_is_marked_and_explains_itself() {
        let t = interrupted(running(0));
        assert!(t.resumed);
        assert!(t.steps.iter().any(|s| s.text.contains("restarted")));
    }
}
