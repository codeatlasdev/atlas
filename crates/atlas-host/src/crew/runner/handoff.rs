//! The tasks in flight when a live upgrade hands hostd over (`crate::upgrade`).
//!
//! What moves and what does not:
//!
//! - A **terminal** agent of a crewmate that is not its own Linux user keeps running: its pty moves to the new hostd with the
//!   session, and so does its hook token (`task_hooks`), so the agent's next call is served as before. The new hostd's recovery
//!   does not end it or queue its task again; the task's worker takes the agent up where it is ([`Handoff::take_adopted`],
//!   `pty::wait_adopted`).
//! - A **headless engine turn** is a child of the old hostd's runner, and `process::exit` skips `kill_on_drop`. The old hostd
//!   ends each turn's process group before it leaves ([`end_turns`]), starts nothing and writes nothing from then on, and the
//!   task stays `running`: the new hostd's recovery resumes it from the engine's session.
//!
//! Every hostd holds back what could touch a task before its recovery has looked at it ([`Handoff::is_holding`]): no worker
//! starts and a cancel is kept for after. A task that started before it would be `running` in the store, and recovery would take
//! it for one the last hostd left and run it again. After a plain restart nothing else applies: every agent died with hostd and
//! every running task is resumed (`recover`).

#[cfg(unix)]
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;

use crate::crew::store::Crewmate;
use crate::pty::Session;
use crate::server::Hub;

use super::{audit_task, cancelled, end_cancelled, update_task};
use crate::crew::store::{CrewStore, TaskState};

/// How long the old hostd waits for the turns it ended to be gone before it lets the successor go on.
#[cfg(unix)]
const TURNS_END_MAX: Duration = Duration::from_secs(5);

/// How long the successor waits for the old hostd to let go of the handoff (its turns ended) before recovery starts anyway.
pub(crate) const HOLD_MAX: Duration = Duration::from_secs(10);

/// The kill of a task cancelled while the successor held recovery back: the cancel is in the store already, the agent goes once
/// recovery has run.
struct Pending {
    crewmate: String,
    task: String,
}

/// Test-only: runs inside [`Handoff::defer_kill`] after it saw the hold, before it keeps the kill: where the end of the hold can land.
#[cfg(test)]
pub(crate) static TEST_IN_DEFER: parking_lot::Mutex<Option<Arc<dyn Fn() + Send + Sync>>> =
    parking_lot::Mutex::new(None);

/// Hostd's side of a live upgrade, for the crew: nothing here is used by a hostd that was not handed over or is not handing over.
#[derive(Default)]
pub(crate) struct Handoff {
    /// Set by the old hostd once the successor serves: it starts no turn and writes nothing from here on.
    over: AtomicBool,
    /// Set from the start of the crew (in a successor, from the moment it takes the handoff) until recovery has run: nothing
    /// starts a worker.
    holding: AtomicBool,
    /// The terminal agents recovery found alive for a running task, by task id, until the worker takes them up.
    adopted: Mutex<std::collections::HashMap<String, Arc<Session>>>,
    /// The headless turns recovery took up from the keeper (`takeup`), by task id, until the worker takes them up.
    #[cfg(unix)]
    turns: Mutex<std::collections::HashMap<String, super::takeup::TakenTurn>>,
    /// Every task whose turn this hostd took up: a call it held before the restart is asked again as that call.
    took_up: Mutex<std::collections::HashSet<String>>,
    /// The tasks recovery queued as it found them, until the one that made each comes to queue it too: a message that
    /// arrived while hostd started is in the store a moment before its maker queues it.
    recovered: Mutex<std::collections::HashSet<String>>,
    /// What recovery waits for: the old hostd letting go of the handoff, which it does once its turns ended.
    hold: Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    /// The kills of the cancels received while holding. Its lock also orders [`Handoff::defer_kill`] and the end of the hold, so a
    /// kill is never left behind.
    pending: Mutex<Vec<Pending>>,
}

impl Handoff {
    /// The successor serves: this hostd is on its way out.
    pub(crate) fn is_over(&self) -> bool {
        self.over.load(Ordering::SeqCst)
    }

    /// The recovery of this hostd has not run yet.
    pub(crate) fn is_holding(&self) -> bool {
        self.holding.load(Ordering::SeqCst)
    }

    /// The agent recovery left running for `task`, if it still waits for its worker.
    pub(crate) fn take_adopted(&self, task: &str) -> Option<Arc<Session>> {
        self.adopted.lock().remove(task)
    }

    #[cfg(unix)]
    pub(super) fn hold_turn(&self, task: &str, taken: super::takeup::TakenTurn) {
        self.took_up.lock().insert(task.to_string());
        self.turns.lock().insert(task.to_string(), taken);
    }

    #[cfg(unix)]
    pub(super) fn take_turn(&self, task: &str) -> Option<super::takeup::TakenTurn> {
        self.turns.lock().remove(task)
    }

    /// The `(crewmate, task)` of every taken up turn no worker has yet.
    #[cfg(unix)]
    pub(super) fn waiting_turns(&self) -> Vec<(String, String)> {
        self.turns
            .lock()
            .iter()
            .map(|(task, t)| (t.crewmate.clone(), task.clone()))
            .collect()
    }

    pub(super) fn note_queued(&self, task: &str) {
        self.recovered.lock().insert(task.to_string());
    }

    /// Whether recovery queued `task` already; its maker is told once.
    pub(super) fn queued_by_recovery(&self, task: &str) -> bool {
        self.recovered.lock().remove(task)
    }

    pub(crate) fn took_up(&self, task: &str) -> bool {
        self.took_up.lock().contains(task)
    }

    /// Nothing starts a worker until recovery has run ([`end_hold`]).
    pub(crate) fn begin_hold(&self) {
        self.holding.store(true, Ordering::SeqCst);
    }

    /// Recovery waits for `released` before it looks at the store (the successor's side, until the old hostd has ended its turns).
    #[cfg(unix)]
    pub(crate) fn hold_recovery(&self, released: tokio::sync::oneshot::Receiver<()>) {
        self.begin_hold();
        *self.hold.lock() = Some(released);
    }

    /// Keep the kill of the agent of `task` for after recovery. `false` when nothing is held back any more (the caller kills now).
    pub(crate) fn defer_kill(&self, crewmate: &str, task: &str) -> bool {
        let mut pending = self.pending.lock();
        if !self.is_holding() {
            return false;
        }
        #[cfg(test)]
        {
            let hook = TEST_IN_DEFER.lock().clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        pending.push(Pending {
            crewmate: crewmate.to_string(),
            task: task.to_string(),
        });
        true
    }
}

/// The terminal agent of `task` a live upgrade handed over, when it is still running and its token came with it: only the agent of
/// a crewmate that is not its own Linux user holds a per-task token (`task_hooks`) that travels. An isolated crewmate's agent
/// reports to the fixed hook port its firewall names, which the old hostd still holds while the successor binds (the successor
/// serves on another one until the old hostd has gone and moves to the fixed one then, `hook_server::move_to`), so its calls
/// arrive late or not at all: recovery ends it and the task is resumed, as after a restart.
pub(super) fn live_agent(hub: &Hub, crewmate: &Crewmate, task: &str) -> Option<Arc<Session>> {
    let pane = crate::crew::pane::key(&crewmate.id, task);
    let session = hub
        .sessions
        .lock()
        .values()
        .find(|s| s.meta.scope.pane_key.as_deref() == Some(&pane) && s.exited().is_none())
        .cloned()?;
    hub.crew
        .task_hooks
        .holds(&crewmate.id, task)
        .then_some(session)
}

/// Remember `session` as the agent of `task` that its worker takes up (`recover`).
pub(super) fn adopt(hub: &Hub, task: &str, session: Arc<Session>) {
    hub.crew
        .handoff
        .adopted
        .lock()
        .insert(task.to_string(), session);
}

/// The hook tokens that go to the successor with the terminals: the tasks whose agent is alive in a pty that moves.
#[cfg(unix)]
pub(crate) fn tokens_to_hand(hub: &Hub) -> serde_json::Value {
    let panes: HashSet<String> = hub
        .sessions
        .lock()
        .values()
        .filter(|s| s.exited().is_none())
        .filter_map(|s| s.meta.scope.pane_key.clone())
        .collect();
    hub.crew
        .task_hooks
        .snapshot(|crewmate, task| panes.contains(&crate::crew::pane::key(crewmate, task)))
}

/// The successor serves: end every headless engine turn this hostd runs, and wait until their processes are gone. `process::exit`
/// skips `kill_on_drop`, so a turn left to the exit would run on as an orphan with no token and no tripwire while the successor
/// resumes its task in a turn of its own. Each ending is audited (`agent_ended`, `reason: upgrade`). From here this hostd writes
/// nothing to the store and starts no turn: the task stays `running` in the store and the successor's recovery resumes it.
///
/// The turns are fired again and again until none is registered: one that was between its checks when this began registers a
/// moment later (it also looks at the switch itself, `Turn::run`), and the end of a helper-run turn is confirmed (`launch::ending`).
#[cfg(unix)]
pub(crate) async fn end_turns(hub: &Hub) {
    hub.crew.handoff.over.store(true, Ordering::SeqCst);
    hub.crew.store.freeze();
    let crewmates = hub.crew.store.list_crewmates();
    let mut audited: HashSet<String> = HashSet::new();
    let deadline = tokio::time::Instant::now() + TURNS_END_MAX;
    let mut quiet = 0;
    loop {
        let turns: Vec<(String, crate::crew::engine::TurnCancel)> = hub
            .crew
            .turn_cancels
            .lock()
            .iter()
            .map(|(task, cancel)| (task.clone(), cancel.clone()))
            .collect();
        for (task, cancel) in &turns {
            // The keeper holds this one: the successor takes it up.
            if cancel.is_held() {
                cancel.leave();
                continue;
            }
            if audited.insert(task.clone()) {
                let owner = crewmates
                    .iter()
                    .find(|c| hub.crew.runners.running_tasks(&c.id).contains(task));
                hub.crew.audit.record(
                    owner.map(|c| c.id.as_str()),
                    "agent_ended",
                    serde_json::json!({"task_id": task, "reason": "upgrade"}),
                );
            }
            cancel.fire();
        }
        let unstarted = handoff_turns(hub);
        if turns.iter().all(|(task, _)| unstarted.contains(task))
            && crate::crew::engine::launch::ending() == 0
        {
            // Twice in a row: a turn that passed its check just before the switch registers within a few milliseconds.
            quiet += 1;
            if quiet >= 3 {
                return;
            }
        } else {
            quiet = 0;
        }
        if tokio::time::Instant::now() >= deadline {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The taken up turns no worker runs: left as they are, their handles never go.
#[cfg(unix)]
fn handoff_turns(hub: &Hub) -> HashSet<String> {
    hub.crew
        .handoff
        .waiting_turns()
        .into_iter()
        .map(|(_, task)| task)
        .collect()
}

/// A cancel of a task no runner knows while hostd has not recovered yet (it is queued, on a card, or its
/// agent runs): the store takes the cancel at once, and recovery then leaves the task alone. The kill of a running agent waits for
/// recovery (`handoff`). `false` when nothing is held back or the task is not one the store holds as unfinished.
pub(super) fn cancel_held(
    hub: &Hub,
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    reason: Option<&str>,
) -> bool {
    if !hub.crew.handoff.is_holding() {
        return false;
    }
    let Some(stored) = store.task(crewmate_id, task_id) else {
        return false;
    };
    if !matches!(
        stored.state,
        TaskState::Running | TaskState::Queued | TaskState::WaitingAction
    ) {
        return false;
    }
    update_task(hub, store, crewmate_id, task_id, |t| {
        cancelled(t, reason);
        audit_task(hub, crewmate_id, "task_finished", t);
    });
    crate::crew::knowledge::taint::task_ended(hub, crewmate_id, task_id);
    if stored.state == TaskState::Running && !hub.crew.handoff.defer_kill(crewmate_id, task_id) {
        end_cancelled(hub, crewmate_id, task_id);
    }
    true
}

/// [`recover`](super::recover) now, or once the old hostd has let go of the handoff when this one was handed over (its turns
/// are ended by then: a task resumed earlier would run beside its old turn). The cancels received meanwhile are applied after.
pub(crate) fn recover_when_free(hub: &Arc<Hub>) {
    let released = hub.crew.handoff.hold.lock().take();
    match released {
        None => {
            super::recover(hub);
            end_hold(hub);
        }
        Some(rx) => {
            let hub = hub.clone();
            tokio::spawn(async move {
                // A hold that is dropped (the confirmation failed) is a release too: never wait for what cannot come.
                let _ = tokio::time::timeout(HOLD_MAX, rx).await;
                super::recover(&hub);
                end_hold(&hub);
            });
        }
    }
}

/// Recovery has run: workers may start, the cancels kept meanwhile apply, and every crewmate with a queue gets its worker.
pub(crate) fn end_hold(hub: &Arc<Hub>) {
    let handoff = &hub.crew.handoff;
    let pending: Vec<Pending> = {
        let mut pending = handoff.pending.lock();
        handoff.holding.store(false, Ordering::SeqCst);
        std::mem::take(&mut *pending)
    };
    for p in pending {
        super::end_cancelled(hub, &p.crewmate, &p.task);
    }
    super::resume_all(hub);
}
