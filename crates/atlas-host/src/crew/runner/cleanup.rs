//! What happens between two tasks of a crewmate: the clean-up of the one that ended (its gate, its services, its
//! tree) and what the next one is told it waits for meanwhile (`Stage`).

use std::sync::Arc;
use std::time::Duration;

use super::outcome::{self, broadcast_task};
use super::{CrewmateRunner, Running, tree};
use crate::crew::store::{CrewStore, Crewmate, Stage, Task, TaskState};
use crate::crew::{events, now_s};
use crate::server::Hub;

macro_rules! stage_codes {
    ($($name:ident = $code:literal),+ $(,)?) => {
        /// Every step a queued task can be said to be on (`Stage::code`). Each client words each one: the list is
        /// written to `testdata/crew/crew_task_words.json`, which their tests walk.
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(crate) enum StageCode {
            $($name),+
        }

        impl StageCode {
            #[cfg(test)]
            pub(crate) const ALL: &[Self] = &[$(Self::$name),+];

            pub(crate) const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$name => $code),+
                }
            }
        }
    };
}

stage_codes! {
    CleaningPrevious = "cleaning_previous",
    CleanupStuck = "cleanup_stuck",
    PreviousGate = "previous_gate",
    CheckingEngine = "checking_engine",
    GettingProject = "getting_project",
    PreparingWorkspace = "preparing_workspace",
    ServerBusy = "server_busy",
    GroupBusy = "group_busy",
}

/// The clean-up of a task whose turn has ended.
pub(super) struct Closing {
    /// What the next task is told it waits for.
    pub(super) code: StageCode,
    /// It had a tree of its own: the next task starts beside this clean-up.
    pub(super) side: bool,
}

impl CrewmateRunner {
    /// The tasks of `running` another one has to wait for: all but the clean-ups that run beside it.
    pub(super) fn in_the_way(&self) -> usize {
        self.running.len() - self.closing.values().filter(|c| c.side).count()
    }
}

/// Set what a queued task is waiting on (`Stage`); the time it began stays while the code does.
pub(super) fn set_stage(task: &mut Task, code: StageCode, after: Option<&str>) -> bool {
    let code = code.as_str();
    if task.state != TaskState::Queued
        || task
            .stage
            .as_ref()
            .is_some_and(|s| s.code == code && s.after.as_deref() == after)
    {
        return false;
    }
    let since = task
        .stage
        .as_ref()
        .filter(|s| s.code == code)
        .map_or_else(now_s, |s| s.since);
    task.stage = Some(Stage {
        code: code.to_string(),
        since,
        after: after.map(str::to_string),
    });
    true
}

/// A step of a start that takes this long is told: a quick one is over before anybody could read it.
pub(super) const SLOW_START: Duration = Duration::from_secs(1);

/// Note the step of its start `task` is on.
pub(super) fn say_stage(hub: &Hub, crewmate_id: &str, task_id: &str, code: StageCode) {
    if let Some(r) = hub.crew.runners.0.lock().get_mut(crewmate_id) {
        r.doing.insert(task_id.to_string(), code);
    }
}

/// Beside a run, publish the step its start is stuck on. Never ends: the run it stands beside does.
pub(super) async fn tell_start(hub: &Hub, crewmate_id: &str, task_id: &str) {
    loop {
        tokio::time::sleep(SLOW_START).await;
        let code = hub
            .crew
            .runners
            .0
            .lock()
            .get(crewmate_id)
            .and_then(|r| r.doing.get(task_id).copied());
        if let Some(code) = code {
            publish_stage(hub, crewmate_id, task_id, code, None);
        }
    }
}

/// [`set_stage`] on the stored task, told when it changed.
fn publish_stage(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    code: StageCode,
    after: Option<&str>,
) {
    if let Ok(Some((task, true))) = hub
        .crew
        .store
        .update_task(crewmate_id, task_id, |t| Ok(set_stage(t, code, after)))
    {
        broadcast_task(hub, crewmate_id, &task);
    }
}

/// Tell the task next in the queue which clean-up it waits for.
pub(super) fn say_held(hub: &Hub, crewmate_id: &str) {
    let held = hub.crew.runners.0.lock().get(crewmate_id).and_then(|r| {
        let next = r.queue.front()?.id.clone();
        let (after, c) = r.closing.iter().find(|(_, c)| !c.side)?;
        Some((next, after.clone(), c.code))
    });
    if let Some((next, after, code)) = held {
        publish_stage(hub, crewmate_id, &next, code, Some(&after));
    }
}

/// Note that `task_id` is being cleaned up after, and wake the worker: what waits behind it says so, and what does
/// not have to wait starts.
fn set_closing(hub: &Hub, crewmate_id: &str, task_id: &str, code: StageCode) {
    if let Some(r) = hub.crew.runners.0.lock().get_mut(crewmate_id) {
        let side = r.decided.get(task_id) == Some(&true);
        r.closing
            .insert(task_id.to_string(), Closing { code, side });
        r.notify.notify_one();
    }
}

/// Stop what an ended task started, trying until it stops: nothing that would share its tree starts before that.
/// `false` when this hostd gave up (it is stopping or handing over, or the crewmate was deleted): the services may run.
async fn stop_services(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    let began = std::time::Instant::now();
    let mut told = false;
    while let Err(error) = crate::crew::devenv::release(hub, task_id).await {
        if hub.is_closing()
            || hub.crew.handoff.is_over()
            || hub.crew.store.load_crewmate(crewmate_id).is_err()
        {
            return false;
        }
        if !told {
            told = true;
            crate::crew::devenv::stop_failed(hub, crewmate_id, task_id, &error);
            let text = atlas_i18n::t_in!(hub.crew.telegram.lang(), "cmd_hostd_cleanup_stuck");
            if let Some(mut task) = hub.crew.store.task(crewmate_id, task_id) {
                outcome::push_step(hub, crewmate_id, &mut task, &text);
            }
            set_closing(hub, crewmate_id, task_id, StageCode::CleanupStuck);
            hub.broadcast(events::crewmate_updated(crewmate_id));
        }
        if began.elapsed() >= crate::crew::devenv::give_up() {
            stop_holding(hub, crewmate_id, task_id);
        }
        tokio::time::sleep(crate::crew::devenv::down_limit()).await;
    }
    true
}

/// The services of an ended task would not stop for [`devenv::GIVE_UP`](crate::crew::devenv::GIVE_UP): the next task
/// no longer waits (its ports differ, the ended task's entry stays), the retries go on. Once: afterwards it is `side`.
fn stop_holding(hub: &Hub, crewmate_id: &str, task_id: &str) {
    let held = hub
        .crew
        .runners
        .0
        .lock()
        .get_mut(crewmate_id)
        .is_some_and(|r| {
            let Some(c) = r.closing.get_mut(task_id).filter(|c| !c.side) else {
                return false;
            };
            c.side = true;
            if r.main.as_deref() == Some(task_id) {
                r.main = None;
            }
            r.notify.notify_one();
            true
        });
    if !held {
        return;
    }
    let minutes = crate::crew::devenv::GIVE_UP.as_secs() / 60;
    hub.crew.audit.record(
        Some(crewmate_id),
        "devenv_stop_gave_up",
        serde_json::json!({"task_id": task_id, "minutes": minutes}),
    );
    let text = atlas_i18n::t_in!(
        hub.crew.telegram.lang(),
        "cmd_hostd_cleanup_gave_up",
        minutes = minutes
    );
    if let Some(mut task) = hub.crew.store.task(crewmate_id, task_id) {
        outcome::push_step(hub, crewmate_id, &mut task, &text);
    }
}

/// A stack a previous hostd left of a task that had ended: it is stopped here, and what would share
/// its tree waits as it does behind any stuck clean-up. `side`: it has a tree of its own.
pub(crate) fn hold_cleanup(hub: Arc<Hub>, crewmate_id: String, task_id: String, side: bool) {
    hub.crew
        .runners
        .0
        .lock()
        .entry(crewmate_id.clone())
        .or_insert_with(CrewmateRunner::new)
        .running
        .push(task_id.clone());
    if let Some(r) = hub.crew.runners.0.lock().get_mut(&crewmate_id) {
        r.decided.insert(task_id.clone(), side);
    }
    let guard = Running {
        hub: hub.clone(),
        crewmate_id: crewmate_id.clone(),
        task_id: task_id.clone(),
    };
    set_closing(&hub, &crewmate_id, &task_id, StageCode::CleaningPrevious);
    tokio::spawn(async move {
        let _running = guard;
        stop_services(&hub, &crewmate_id, &task_id).await;
    });
}

/// Whether `task_id` is over and only being cleaned up after: a cancel then leaves how it ended.
pub(super) fn ended(hub: &Hub, store: &CrewStore, crewmate_id: &str, task_id: &str) -> bool {
    let closing = hub
        .crew
        .runners
        .0
        .lock()
        .get(crewmate_id)
        .is_some_and(|r| r.closing.contains_key(task_id));
    closing
        && store.task(crewmate_id, task_id).is_some_and(|t| {
            matches!(
                t.state,
                TaskState::Done | TaskState::Failed | TaskState::Cancelled
            )
        })
}

/// What follows the turn of `task_id`: its gate ends, what it started stops, its tree goes (not a `parked` task's).
pub(super) async fn clean_up(hub: &Arc<Hub>, crewmate: &Crewmate, task_id: &str, parked: bool) {
    // A gate the agent left running outlives its turn (hostd records it, `devenv::gate`): the tree it checks
    // stays as it is, and the crewmate's next task waits, until it ends.
    let cleanup = async {
        let gate = crate::crew::devenv::gate::running(hub, task_id);
        let code = if gate {
            StageCode::PreviousGate
        } else {
            StageCode::CleaningPrevious
        };
        set_closing(hub, &crewmate.id, task_id, code);
        crate::crew::devenv::gate::settle(hub, task_id).await;
        if gate {
            set_closing(hub, &crewmate.id, task_id, StageCode::CleaningPrevious);
        }
        // What it started in its work tree stops first (any end), then the tree itself goes. A parked task's
        // services stop too: nothing of it runs while it waits, and the resumed run adopts the profile again.
        let stopped = stop_services(hub, &crewmate.id, task_id).await;
        if !parked && stopped {
            // The worktree a task of its own had goes with it, before the next one may take its place.
            tree::release(hub, crewmate, task_id).await;
        }
    };
    tokio::pin!(cleanup);
    // A clean-up over before anybody could read it is not announced; a slow one says the crewmate
    // stopped working.
    tokio::select! {
        () = &mut cleanup => {}
        () = tokio::time::sleep(SLOW_START) => {
            hub.broadcast(events::crewmate_updated(&crewmate.id));
            cleanup.await;
        }
    }
}
