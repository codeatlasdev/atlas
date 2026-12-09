//! A task that delegated with `wait` waits for the task it delegated, then takes a second turn (#694,
//! `crew::delegation`).
//!
//! The delegating agent is told to end its turn; its `run.waiting_on = {kind: "child", ref: <child task id>}` is recorded by
//! the route (`delegation::delegate`). When the turn ends, the runner does not settle the task: [`waiting_child`] says
//! what it waits for, the slot goes back, and [`wait`] returns the prompt of the next turn when the child has ended
//! (`done`, `failed`, `cancelled` or `refused`), carrying its reply as quoted data from an agent. The task stays `running`
//! for every client (it is not parked on a person: `waiting_on` says what it waits for), nothing holds a slot, and a
//! cancel, a pause or the two-hour limit ends it as they end any task.
//!
//! The child's end reaches the waiter in three ways, none of which decides anything by itself: the wake
//! (`triggers::on_task_finished`, a cancel of a queued child, the owner's `deny`), a look every [`LOOK`] seconds for a path
//! that ends a task without telling, and the look the wait makes before it sleeps (a child that ended before the turn
//! did). What the waiter acts on is always the child's record in the store.

use std::time::Duration;

use super::TASK_TIMEOUT;
use super::outcome::{broadcast_task, finish_task, was_cancelled};
use crate::crew::delegation::{self, find_task, outcome_of};
use crate::crew::store::{Crewmate, Task, TaskState, WaitKind, WaitingOn};
use crate::server::Hub;

/// How often the wait looks at the child although nothing woke it.
const LOOK: Duration = Duration::from_secs(10);

/// The task `task_id` waits for, as the store has it (the route that recorded the delegation wrote it there).
pub(super) fn waiting_child(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<String> {
    match hub.crew.store.task(crewmate_id, task_id)?.run.waiting_on {
        Some(WaitingOn {
            kind: WaitKind::Child,
            reference,
        }) => Some(reference),
        _ => None,
    }
}

/// Stops being a waiter however the wait ends.
struct Waiter<'a> {
    hub: &'a Hub,
    task_id: String,
}

impl Drop for Waiter<'_> {
    fn drop(&mut self) {
        self.hub.crew.delegations.forget(&self.task_id);
    }
}

/// Wait until the child `child_id` of `task` has ended and return the prompt of the next turn. `None`: the wait ended the
/// task (it was cancelled, or the limit ran out) and the caller has nothing more to run.
pub(super) async fn wait(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    child_id: &str,
) -> Option<String> {
    // Taken before the first look: a wake between the look and the sleep is kept.
    let wake = hub.crew.delegations.of(&task.id);
    let _waiter = Waiter {
        hub,
        task_id: task.id.clone(),
    };
    let deadline = tokio::time::sleep(TASK_TIMEOUT);
    tokio::pin!(deadline);
    loop {
        if was_cancelled(hub, &crewmate.id, &task.id) {
            task.state = TaskState::Cancelled;
            return None;
        }
        match find_task(hub, child_id) {
            Some((owner, child)) if outcome_of(&child).is_some() => {
                let name = hub
                    .crew
                    .store
                    .load_crewmate(&owner)
                    .map_or_else(|_| owner.clone(), |c| c.name);
                clear(hub, crewmate, task);
                // Its reply is a stranger's text when the child's is: the rest of this task is under the rail.
                delegation::taint_reader(hub, &crewmate.id, &task.id, &child);
                if child.untrusted() {
                    task.no_auto = true;
                    task.run.taint = task.run.taint.take().or_else(|| child.taint());
                }
                return Some(delegation::text::follow_up(&name, &child, &owner, &|s| {
                    hub.crew.audit.scrubbed_full(&owner, s)
                }));
            }
            Some(_) => {}
            None => {
                clear(hub, crewmate, task);
                return Some(format!(
                    "The task you delegated (task {child_id}) is no longer in the log, so how it ended is not known.\n\
                     Continue your own task from here: do the work yourself, delegate it again, or say so in your reply."
                ));
            }
        }
        tokio::select! {
            biased;
            _ = &mut deadline => {
                clear(hub, crewmate, task);
                finish_task(
                    hub,
                    crewmate,
                    task,
                    Err(format!("timed out waiting for the task it delegated ({child_id})")),
                    vec![],
                );
                return None;
            }
            _ = wake.notified() => {}
            _ = tokio::time::sleep(LOOK) => {}
        }
    }
}

/// The task waits for nothing now: recorded in the store, where the runner's own writes take it from, and told to the clients.
fn clear(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    task.run.waiting_on = None;
    let stored = hub.crew.store.update_task(&crewmate.id, &task.id, |t| {
        if matches!(&t.run.waiting_on, Some(w) if w.kind == WaitKind::Child) {
            t.run.waiting_on = None;
        }
        Ok(())
    });
    if let Ok(Some((t, ()))) = stored {
        broadcast_task(hub, &crewmate.id, &t);
    }
}
