//! A daily budget that is used up holds a task (#692, `crew::budget`).
//!
//! [`admit`] is asked once per start by `run_one`, for both runners and every origin: a task that finds a daily limit
//! of its crewmate used up parks on a [`TaskAction::Budget`] card before anything starts, and [`before_turn`] asks the
//! same before each further turn of a task that already runs (a task that asked its owner something, whose answer is
//! the next turn). Parking is the whole story of a stop: the task is `waiting_action` with `run.waiting_on =
//! {kind: "budget", ref: <limit>}`, no agent runs and no slot is held, and the owner answers `raise` (the limit that
//! stopped it gets one more allowance for the day, `budget::raise`) or `stop` (the task is cancelled). Cancelling it,
//! or hostd's two-hour wait for any card running out, ends it like any other card.
//!
//! The card is not announced as a parked card (`park_task` would tell the owner once for the card and once more for
//! the budget): the budget report is the one notification, once per crewmate per day (`budget::announce`).
//!
//! A task parked when hostd stopped is parked again when it restarts, waiting for the same answer.

use super::action::{AnswerResult, finish_unanswered, running_again, wait_on};
use super::outcome::{broadcast_task, finish_task, persist};
use crate::crew::budget::{self, Stop};
use crate::crew::now_s;
use crate::crew::run::Held;
use crate::crew::store::{Crewmate, Task, TaskAction, TaskState, WaitingOn};
use crate::server::Hub;

/// May `task` start? `true`: yes (it counts once for the day, and carries the wall-time limit it runs under). `false`:
/// it was parked and the answer, a cancel or a timeout ended it, and the runner starts nothing.
pub(super) async fn admit(hub: &Hub, crewmate: &Crewmate, task: &mut Task) -> bool {
    // Parked on a budget card when hostd stopped: the same card, the same wait, no new notice.
    if task.state == TaskState::WaitingAction
        && matches!(task.action, Some(TaskAction::Budget { .. }))
        && !hold(hub, crewmate, task, None, TaskState::Queued).await
    {
        return false;
    }
    loop {
        let now = budget::now();
        let Some(stop) = budget::exhausted(hub, &crewmate.id, now, Some(&task.id)) else {
            budget::note_started(hub, &crewmate.id, &task.id, now);
            stamp_wall(hub, crewmate, task);
            return true;
        };
        if !hold(hub, crewmate, task, Some(stop), TaskState::Queued).await {
            return false;
        }
    }
}

/// May `task`, which runs, take its next turn? `false`: it was parked and ended (see [`admit`]).
pub(super) async fn before_turn(hub: &Hub, crewmate: &Crewmate, task: &mut Task) -> bool {
    // A delegated task that spent what it was delegated with ends here: the delegating crewmate gave it no more.
    if let Some(why) = crate::crew::delegation::carve::exhausted(hub, task) {
        finish_task(hub, crewmate, task, Err(why), vec![]);
        return false;
    }
    loop {
        let Some(stop) = budget::exhausted(hub, &crewmate.id, budget::now(), Some(&task.id)) else {
            return true;
        };
        if !hold(hub, crewmate, task, Some(stop), TaskState::Running).await {
            return false;
        }
    }
}

/// The wall-time limit the task runs under: the stricter of the policy's and what the run record already says (a carve
/// W2 makes), kept on the record so a client can say what the task was stopped at.
fn stamp_wall(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    let Some(policy) = budget::limits(hub, &crewmate.id).wall_minutes_per_task else {
        return;
    };
    let b = task.run.budget.get_or_insert_with(Default::default);
    b.wall_minutes = Some(b.wall_minutes.map_or(policy, |m| m.min(policy)));
}

/// Park `task` on the card of `stop` (`None`: it is parked already, from before a restart), wait for the answer and act
/// on it. `true`: raised, the task is `resume` again (`Queued` before it started, `Running` between two turns).
async fn hold(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    stop: Option<Stop>,
    resume: TaskState,
) -> bool {
    // A limit is not a question: Full bypass does not raise it, and does not wait for anybody to. The task ends here.
    if let Some(stop) = &stop
        && crate::crew::full_bypass::is_full(hub, crewmate, task)
    {
        crate::crew::full_bypass::audit(
            hub,
            &crewmate.id,
            &task.id,
            "budget_stop",
            serde_json::json!({"limit": stop.limit.name()}),
        );
        budget::audit_reached(hub, &crewmate.id, &task.id, stop, false);
        budget::announce(hub, crewmate, &task.id, stop, budget::now());
        stopped(hub, crewmate, task);
        return false;
    }
    // Registered before the card can be seen: an answer that arrives with the first look at it is taken.
    let rx = hub.crew.wait_action(task.id.clone());
    if let Some(stop) = &stop {
        park(hub, crewmate, task, stop);
        budget::audit_reached(hub, &crewmate.id, &task.id, stop, true);
    }
    let Some(TaskAction::Budget { limit, .. }) = &task.action else {
        return false;
    };
    // Cleared however the wait ends (an answer, a cancel, a timeout).
    let _held = Held::new(hub, &crewmate.id, &task.id, WaitingOn::budget(limit));
    if let Some(stop) = &stop {
        budget::announce(hub, crewmate, &task.id, stop, budget::now());
    }
    let Some(hub_arc) = hub.crew.hub_arc() else {
        return false;
    };
    match wait_on(&hub_arc, &crewmate.id, &task.id, rx).await {
        AnswerResult::Answer(a) if a == budget::RAISE => {
            task.action = None;
            if resume == TaskState::Running {
                running_again(hub, crewmate, task);
            } else {
                task.state = resume;
                let _ = persist(hub, &crewmate.id, task);
                broadcast_task(hub, &crewmate.id, task);
            }
            true
        }
        AnswerResult::Answer(a) if a == budget::STOP => {
            stopped(hub, crewmate, task);
            false
        }
        _ => {
            finish_unanswered(hub, crewmate, task);
            false
        }
    }
}

/// Park `task` on the card of `stop`: the state, the card and what it waits on are one write, so no client sees a parked
/// task that waits on nothing.
fn park(hub: &Hub, crewmate: &Crewmate, task: &mut Task, stop: &Stop) {
    let wait = WaitingOn::budget(stop.limit.name());
    task.state = TaskState::WaitingAction;
    task.action = Some(stop.card());
    task.waiting_for = None;
    task.run.waiting_on = Some(wait.clone());
    let stored = hub.crew.store.update_task(&crewmate.id, &task.id, |t| {
        t.state = TaskState::WaitingAction;
        t.action = task.action.clone();
        t.waiting_for = None;
        t.run.waiting_on = Some(wait);
        Ok(())
    });
    match stored {
        Ok(Some((t, ()))) => hub.broadcast_task(&crewmate.id, &t),
        // A task with no record yet is stored whole, with what it waits on.
        _ => {
            let _ = persist(hub, &crewmate.id, task);
            broadcast_task(hub, &crewmate.id, task);
        }
    }
}

/// The owner stopped `task` on its budget card: cancelled, with the reason and its stable name. Recorded in the store
/// first, which is the word `finish_task` takes for a cancelled task (the same way a cancel is).
fn stopped(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    let error = atlas_i18n::t_in!(hub.crew.telegram.lang(), "cmd_hostd_budget_stopped");
    let _ = hub.crew.store.update_task(&crewmate.id, &task.id, |t| {
        t.state = TaskState::Cancelled;
        t.finished_at = Some(now_s());
        t.error = Some(error.clone());
        t.error_code = Some(budget::CODE_STOPPED.to_string());
        t.run.waiting_on = None;
        Ok(())
    });
    task.action = None;
    task.run.waiting_on = None;
    finish_task(hub, crewmate, task, Err(error), vec![]);
}
