//! What a task that a restart interrupted does about the calls the journal left open (`crew::journal`, D2).
//!
//! Before the agent runs again ([`before_run`]): an external call that started and never ended, which the agent
//! cannot check and which does harm done twice (`gh api -X POST`, `ssh`, a deploy script), parks the task on a
//! `TaskAction::UncertainCall` card. The owner says it happened or it did not; the answer is recorded in the
//! journal, so the question is asked once. A call the agent can check is not asked about: its prompt says so
//! ([`note_for`]), with how to check it, and the journal records that the agent was told.

use std::collections::HashSet;
use std::sync::Arc;

use super::action::{answer_uncertain, finish_unanswered, park_task};
use super::outcome::{broadcast_task, persist};
use crate::crew::journal::{self, Of, recovery};
use crate::crew::store::{Crewmate, Task, TaskAction, TaskState, UNCERTAIN_REASON, UncertainCall};
use crate::server::Hub;

/// The card for `calls`.
pub(crate) fn card(calls: &[&journal::Call]) -> TaskAction {
    TaskAction::UncertainCall {
        reason: UNCERTAIN_REASON.to_string(),
        calls: calls
            .iter()
            .map(|c| UncertainCall {
                call_id: c.call_id.clone(),
                tool: c.tool.clone(),
                summary: c.summary.clone().unwrap_or_default(),
            })
            .collect(),
    }
}

/// Park a restarted task on the calls nothing can check, and wait for the owner. `Some(ids)`: the task goes on (the
/// ids of the calls the owner answered about); `None`: it ended (cancelled, or nobody answered).
pub(super) async fn before_run(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
) -> Option<HashSet<String>> {
    if !task.resumed {
        return Some(HashSet::new());
    }
    let calls = journal::read(&hub.crew.store, &crewmate.id, &task.id);
    let open = recovery::open(&calls);
    let parked = recovery::parked(&open);
    let Some(hub_arc) = hub.crew.hub_arc().filter(|_| !parked.is_empty()) else {
        return Some(HashSet::new());
    };
    let ids: HashSet<String> = parked.iter().map(|c| c.call_id.clone()).collect();
    // Nobody can say whether they happened in Full bypass: the task goes on and the agent is told so (`note_for`).
    let what: Vec<String> = parked
        .iter()
        .map(|c| c.summary.clone().unwrap_or_default())
        .collect();
    if crate::crew::full_bypass::overrides(hub, crewmate, task, "uncertain_call", &what) {
        return Some(HashSet::new());
    }
    let action = card(&parked);
    // Registered before the card can be seen: an answer that arrives with the first look at it is taken.
    let rx = hub.crew.wait_action(task.id.clone());
    park_task(hub, crewmate, task, action.clone());
    match answer(&hub_arc, crewmate, task, &action, rx).await {
        Some(()) => {
            // Asked once: running again, queued behind nothing the owner had not already waited for.
            task.action = None;
            task.state = TaskState::Queued;
            let _ = persist(hub, &crewmate.id, task);
            broadcast_task(hub, &crewmate.id, task);
            Some(ids)
        }
        None => {
            finish_unanswered(hub, crewmate, task);
            None
        }
    }
}

async fn answer(
    hub: &Arc<Hub>,
    crewmate: &Crewmate,
    task: &Task,
    action: &TaskAction,
    rx: tokio::sync::oneshot::Receiver<String>,
) -> Option<()> {
    let TaskAction::UncertainCall { calls, .. } = action else {
        return None;
    };
    answer_uncertain(hub, &crewmate.id, &task.id, calls, rx)
        .await
        .map(|_| ())
}

/// What the agent is told about the external calls of this task, to append to its prompt. `rerun`: it starts from
/// the task's prompt and remembers nothing (a terminal agent, or a headless one without its session), so it is also
/// told what already happened. The open calls it is told about are recorded as told.
pub(super) fn note_for(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &Task,
    rerun: bool,
    decided: &HashSet<String>,
) -> String {
    let calls = journal::read(&hub.crew.store, &crewmate.id, &task.id);
    let mut note = recovery::note(&calls, rerun, decided);
    if !recovery::parked(&recovery::open(&calls)).is_empty()
        && crate::crew::full_bypass::is_full(hub, crewmate, task)
    {
        note.push_str(crate::crew::full_bypass::UNCERTAIN_NOTE);
    }
    let told: Vec<&str> = recovery::open(&calls)
        .iter()
        .map(|c| c.call_id.as_str())
        .collect();
    hub.crew.journal.settle(
        &hub.crew.store,
        Of {
            crewmate: &crewmate.id,
            task: &task.id,
        },
        &told,
        journal::CHECKED,
    );
    note
}
