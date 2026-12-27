//! FIFO task runner per crewmate.
//!
//! Each crewmate has a `CrewmateRunner` with an in-memory queue and one background worker task. The
//! worker pops tasks, runs each one (a conversational engine turn, or the agent in a terminal), waits
//! for it to finish (or times out after 2 h) and updates the task state. One task at a time, unless the crewmate's
//! `concurrency` (`limits.json`, #802) says more: the worker then starts up to that many at once, each in a
//! worktree of its own (`tree`), and ends when the queue is empty and the last one has ended.
//!
//! | file           | what it owns                                                      |
//! |----------------|-------------------------------------------------------------------|
//! | `mod.rs`       | the queue, `enqueue`/`cancel`, the worker loop                    |
//! | `recover`      | what a hostd restart does to tasks in flight                      |
//! | `handoff`      | what a live upgrade does to them: terminal agents stay, engine turns end |
//! | `conversation` | a task of a crewmate with an engine                               |
//! | `pty`          | a task whose agent runs in a terminal                             |
//! | `prompt`       | working directory, instructions, agent env files, hook endpoint   |
//! | `profile`      | the project's `.atlas/crew.yaml`: toolchain check, rules, prompt  |
//! | `review`       | the review of a task: branch, PR, files, gate, captures           |
//! | `action`       | `ATLAS_ACTION` lines: parse, park, wait for the answer            |
//! | `budget`       | a daily limit used up: park on the budget card, wait, resume or stop |
//! | `suspend`      | a held call that ends the run: park, wait for the answer, resume the session |
//! | `delegated`    | a parent that waits for a delegated task: give the slot back, take the second turn |
//! | `github`       | GitHub login a project needs                                      |
//! | `reporting`    | a GitHub task's reply comment: posted, edited, finished           |
//! | `slots`        | how many agents run at once on the server                          |
//! | `tree`         | the worktree of a task that runs beside others (`concurrency`)    |
//! | `outcome`      | waiting for the agent, recording and announcing the result        |
//! | `guard`, `tape`| refusing work that weakens tests, strays, invents or overclaims   |
//! | `summary`      | short replies                                                     |
//! | `testing`      | test-only overrides                                               |

pub(crate) mod accounts;
mod action;
mod budget;
pub(crate) mod cards;
mod conversation;
mod delegated;
mod exclusive;
mod follow_up;
mod gate;
mod github;
mod guard;
pub(crate) mod handoff;
pub(crate) mod isolation;
mod org_block;
mod outcome;
mod profile;
pub(crate) mod prompt;
mod pty;
mod recover;
mod reporting;
mod review;
mod session;
pub(crate) use session::check as session_check;
mod slots;
pub(crate) mod spoken;
pub(crate) use reporting::Live as ReportingLive;
#[cfg(test)]
pub(crate) use reporting::branch_to_report;
pub(crate) use slots::AgentSlots;
#[cfg(test)]
pub(crate) use slots::BUSY as SERVER_BUSY;
// Only the unix-only crew tests (tests/prepare.rs) set it: a plain cfg(test) re-export is unused on Windows.
#[cfg(all(test, unix))]
pub(crate) use slots::TEST_MAX_AGENTS;
pub(crate) mod oneshot;
mod summary;
pub(crate) use summary::Health as SummaryHealth;
pub(crate) mod suspend;
mod tape;
pub(crate) mod tree;
mod uncertain;
pub(crate) mod watchdog;
pub(crate) use tree::tasks_at_once_of;
#[cfg(test)]
mod testing;
pub(crate) use exclusive::warns as engine_mcp_not_exclusive;
pub(crate) mod unattended;

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use conversation::run_one_conversational;
#[cfg(test)]
pub(crate) use guard::strip_unproven as guard_strip_unproven;
pub(crate) use guard::{OVERRIDE as REFUSAL_OVERRIDE, RETRY as REFUSAL_RETRY};
#[cfg(all(test, unix))]
pub(crate) use outcome::finish_task as finish_task_for_test;
#[cfg(all(test, unix))]
pub(crate) use outcome::store_step as store_step_for_test;
use outcome::{audit_task, broadcast_task, update_task};
// Only the Unix-only `crew::tests::permissions` reaches it from outside; on Windows it would be an unused import.
#[cfg(all(test, unix))]
pub(crate) use pty::launch_argv;
use pty::run_one_pty;
#[cfg(all(test, unix))]
pub(crate) use recover::TEST_BEFORE_INTERRUPT;
#[cfg(test)]
pub(crate) use recover::interrupted_for_fixture;
pub(crate) use recover::recover;
pub(crate) use tape::{FAILURE_MARK, Tape, observe as observe_tape};

use crate::crew::store::{CrewStore, Crewmate, Stage, Task, TaskState};
use crate::crew::{events, now_s, pane};
use crate::pty::Session;
use crate::server::Hub;

// Re-exported for the crew integration tests, which spawn `/bin/sh` fake agents (unix only).
#[cfg(all(test, unix))]
pub(crate) use action::TEST_PARK_DELAY;
#[cfg(all(test, unix))]
#[cfg(all(test, unix))]
pub(crate) use action::parse_atlas_action;
#[cfg(all(test, unix))]
pub(crate) use testing::TEST_AFTER_SESSION_SAVED;
#[cfg(all(test, unix))]
pub(crate) use testing::{
    TEST_BEFORE_EXIT_CHECK, TEST_BIN_LOCK, TEST_FORCE_GITHUB_AUTH, TEST_GITHUB_LOGGED_IN,
    TEST_PAUSE_AFTER_SPAWN, TEST_PAUSE_BEFORE_REGISTER, TEST_PAUSE_BEFORE_SPAWN,
    TEST_PAUSE_BEFORE_START_PUSH, set_test_agent_bin, set_test_summarizer_bin,
};

/// 2-hour hard timeout per task.
const TASK_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);

// ─── per-crewmate runner state ───────────────────────────────────────────────

struct CrewmateRunner {
    queue: VecDeque<Task>,
    /// task_ids of the tasks executing now, oldest first (several only with `concurrency` above 1).
    running: Vec<String>,
    /// Tasks that ran while another task of this crewmate did (their cgroup counters are shared, `task_resources`).
    overlapped: Vec<String>,
    /// Those of `running` that the owner did not start (a schedule, a webhook, another crewmate, a stranger's text): kept
    /// from the moment the task starts so the egress rules never read the task log to find out (`egress::spec_for`).
    unattended: Vec<String>,
    /// Tasks suspended at a held call that the crewmate's other tasks wait for: a crewmate with no Git project has one work
    /// tree and a suspended task keeps it (`suspend::hold_queue`).
    holds: Vec<String>,
    /// The task of `running` that works in the crewmate's own tree (`tree::uses_main_tree`), when there is one: it runs alone.
    main: Option<String>,
    /// For each task the worker took from the queue that has not ended: whether it gets a worktree of its own, decided when it was
    /// taken (`tree::gets_own_tree`) and never again (#1004, N6).
    decided: std::collections::HashMap<String, bool>,
    /// Those of `running` whose turn has ended and are being cleaned up after.
    closing: std::collections::HashMap<String, Closing>,
    /// The step of its start each task of `running` is on (`Stage::code`), for `tell_start` to publish when it is slow.
    doing: std::collections::HashMap<String, &'static str>,
    notify: Arc<tokio::sync::Notify>,
    /// True while a tokio worker task is alive for this crewmate.
    worker_active: bool,
    /// Test-only: tasks a test says are held, without a worker and without taking a slot (`test_set_running`).
    #[cfg(test)]
    pretend: Vec<String>,
}

impl CrewmateRunner {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            running: vec![],
            overlapped: vec![],
            unattended: vec![],
            holds: vec![],
            main: None,
            decided: std::collections::HashMap::new(),
            closing: std::collections::HashMap::new(),
            doing: std::collections::HashMap::new(),
            notify: Arc::new(tokio::sync::Notify::new()),
            worker_active: false,
            #[cfg(test)]
            pretend: vec![],
        }
    }
}

/// The clean-up of a task whose turn has ended.
struct Closing {
    /// What the next task is told it waits for (`Stage::code`).
    code: &'static str,
    /// It had a tree of its own: the next task starts beside this clean-up.
    side: bool,
}

impl CrewmateRunner {
    /// The tasks of `running` another one has to wait for: all but the clean-ups that run beside it.
    fn in_the_way(&self) -> usize {
        self.running.len() - self.closing.values().filter(|c| c.side).count()
    }
}

/// A test's hook for the moment a task has been taken from the queue (decided, counted as running) and its tree is not made yet.
#[cfg(test)]
type TestPopped = Arc<dyn Fn(&str) + Send + Sync>;
#[cfg(test)]
static TEST_POPPED: crate::crew::test_scope::PerRuntime<TestPopped> =
    crate::crew::test_scope::PerRuntime::new();

/// Run `f` with the id of each task the worker takes from the queue, as it starts (see `TEST_POPPED`).
#[cfg(all(test, target_os = "linux"))]
pub(crate) fn set_test_popped(f: impl Fn(&str) + Send + Sync + 'static) {
    TEST_POPPED.set(Some(Arc::new(f)));
}

// ─── RunnerMap ───────────────────────────────────────────────────────────────

pub struct RunnerMap(Mutex<HashMap<String, CrewmateRunner>>);

impl RunnerMap {
    pub fn new() -> Self {
        Self(Mutex::new(HashMap::new()))
    }

    /// The tasks of `crewmate_id` whose turn has not ended, oldest first: what a client calls working.
    pub fn active_tasks(&self, crewmate_id: &str) -> Vec<String> {
        let mut tasks = self.running_tasks(crewmate_id);
        if let Some(r) = self.0.lock().get(crewmate_id) {
            tasks.retain(|t| !r.closing.contains_key(t));
        }
        tasks
    }

    /// Whether a task of `crewmate_id` will end by itself: running its turn, or a clean-up that is not stuck.
    pub fn busy(&self, crewmate_id: &str) -> bool {
        self.0.lock().get(crewmate_id).is_some_and(|r| {
            r.running
                .iter()
                .any(|t| r.closing.get(t).is_none_or(|c| c.code != CLEANUP_STUCK))
        })
    }

    /// Test-only: `task_id` is held for `crewmate_id` as far as `running_tasks` says, without a worker and without taking
    /// one of its slots; `false` lets it go.
    #[cfg(all(test, unix))]
    pub(crate) fn test_set_running(&self, crewmate_id: &str, task_id: &str, on: bool) {
        let mut map = self.0.lock();
        let r = map
            .entry(crewmate_id.to_string())
            .or_insert_with(CrewmateRunner::new);
        r.pretend.retain(|t| t != task_id);
        if on {
            r.pretend.push(task_id.to_string());
        }
    }

    /// Every task running for `crewmate_id`, oldest first.
    pub fn running_tasks(&self, crewmate_id: &str) -> Vec<String> {
        self.0
            .lock()
            .get(crewmate_id)
            .map(|r| {
                #[cfg(test)]
                let held = r.running.iter().chain(&r.pretend).cloned().collect();
                #[cfg(not(test))]
                let held = r.running.clone();
                held
            })
            .unwrap_or_default()
    }

    /// Whether a task that the owner did not start is running for `crewmate_id` now.
    pub fn has_unattended_running(&self, crewmate_id: &str) -> bool {
        self.0
            .lock()
            .get(crewmate_id)
            .is_some_and(|r| !r.unattended.is_empty())
    }

    /// Drop the runner of a deleted crewmate once its worker has ended (`run_worker` expects its
    /// entry for as long as it lives); a worker still alive ends by itself with an empty queue.
    pub fn forget(&self, crewmate_id: &str) {
        let mut map = self.0.lock();
        if let Some(r) = map.get_mut(crewmate_id) {
            r.queue.clear();
            if !r.worker_active {
                map.remove(crewmate_id);
            }
        }
    }

    /// Count of tasks of the automation `trigger_id` waiting in the queue of `crewmate_id` (not the running ones).
    pub fn queued_of_trigger(&self, crewmate_id: &str, trigger_id: &str) -> usize {
        self.0.lock().get(crewmate_id).map_or(0, |r| {
            r.queue
                .iter()
                .filter(|t| t.trigger_id.as_deref() == Some(trigger_id))
                .count()
        })
    }

    /// Count of tasks waiting in the queue for `crewmate_id` (not including the running one).
    pub fn queue_len(&self, crewmate_id: &str) -> usize {
        self.0
            .lock()
            .get(crewmate_id)
            .map(|r| r.queue.len())
            .unwrap_or(0)
    }
}

impl Default for RunnerMap {
    fn default() -> Self {
        Self::new()
    }
}

// ─── public API ──────────────────────────────────────────────────────────────

/// Append `task` to the crewmate's queue and start the worker if needed. While the crew is paused
/// the task waits in the queue (a new task still queues) and no worker starts.
pub(crate) fn enqueue(hub: &Hub, store: &CrewStore, crewmate: &Crewmate, task: Task) {
    let _ = store; // store already written by caller before enqueue
    push(hub, crewmate, task, false, true);
}

/// Like `enqueue`, but the task goes to the HEAD of the queue: a task a restart interrupted runs
/// before the ones the user sent after it (`recover`).
pub(crate) fn enqueue_front(hub: &Hub, crewmate: &Crewmate, task: Task) {
    push(hub, crewmate, task, true, true);
}

/// A `running` task whose agent a live upgrade left running (`handoff`): its worker takes the agent up. It was never
/// queued, so nothing says so in the audit.
pub(super) fn enqueue_adopted(hub: &Hub, crewmate: &Crewmate, task: Task) {
    push(hub, crewmate, task, true, false);
}

fn push(hub: &Hub, crewmate: &Crewmate, task: Task, front: bool, audited: bool) {
    let crewmate_id = crewmate.id.clone();
    if audited {
        audit_task(hub, &crewmate_id, "task_queued", &task);
    }
    let notify;
    let should_spawn;
    {
        let mut map = hub.crew.runners.0.lock();
        let runner = map
            .entry(crewmate_id.clone())
            .or_insert_with(CrewmateRunner::new);
        // Recovery can read a new task in the store before the one that made it queues it: it is queued once.
        if runner.queue.iter().any(|t| t.id == task.id) {
            return;
        }
        if front {
            runner.queue.push_front(task);
        } else {
            runner.queue.push_back(task);
        }
        notify = runner.notify.clone();
        // A hostd that has not recovered yet starts no worker: recovery would take the task for an interrupted one, or it could
        // take the tree of a task whose agent is running (`handoff`); `end_hold` starts them.
        should_spawn = hub.crew.may_start(&crewmate_id).is_ok()
            && !runner.worker_active
            && !hub.crew.handoff.is_holding();
        if should_spawn {
            runner.worker_active = true;
        }
    }
    notify.notify_one();
    let hub_arc_for_spawn = should_spawn.then(|| hub.crew.hub_arc()).flatten();
    if let Some(hub_arc) = hub_arc_for_spawn {
        let crewmate = crewmate.clone();
        tokio::spawn(async move {
            run_worker(hub_arc, crewmate).await;
        });
    }
}

/// `crew_pause`: cancel every running task with `reason` as its error. Queued tasks stay queued,
/// and the workers stop at their next pop (`run_worker` checks the switch).
pub(crate) fn cancel_all(hub: &Hub, reason: &str) {
    let running: Vec<(String, String)> = {
        let map = hub.crew.runners.0.lock();
        map.iter()
            .flat_map(|(c, r)| r.running.iter().map(|t| (c.clone(), t.clone())))
            .collect()
    };
    for (crewmate_id, task_id) in running {
        if let Err(e) = cancel_with(hub, &hub.crew.store, &crewmate_id, &task_id, Some(reason)) {
            // i18n-ignore: log
            eprintln!("atlas crew: pause: cannot cancel task {task_id} of {crewmate_id}: {e}");
        }
    }
}

/// `crew_resume` and `crewmate_resume`: start a worker for every crewmate that has queued tasks, none running
/// and nothing holding it (`may_start`: a paused or archived crewmate keeps its queue).
pub(crate) fn resume_all(hub: &Hub) {
    let Some(hub_arc) = hub.crew.hub_arc() else {
        return;
    };
    let waiting: Vec<String> = {
        let mut map = hub.crew.runners.0.lock();
        map.iter_mut()
            .filter(|(id, r)| {
                !r.queue.is_empty() && !r.worker_active && hub.crew.may_start(id).is_ok()
            })
            .map(|(id, r)| {
                r.worker_active = true;
                id.clone()
            })
            .collect()
    };
    for id in waiting {
        // A fresh definition: it may have changed while the crew was paused.
        match hub.crew.store.load_crewmate(&id) {
            Ok(crewmate) => {
                let hub_arc = hub_arc.clone();
                tokio::spawn(async move { run_worker(hub_arc, crewmate).await });
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: resume: crewmate {id} unreadable, its queue stays held: {e}"
                );
                if let Some(r) = hub.crew.runners.0.lock().get_mut(&id) {
                    r.worker_active = false;
                }
            }
        }
    }
}

/// Cancel a task: remove from queue if pending, kill its pty or end its engine turn if running.
pub(crate) fn cancel(
    hub: &Hub,
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
) -> Result<(), String> {
    cancel_with(hub, store, crewmate_id, task_id, None)
}

pub(crate) fn cancel_with(
    hub: &Hub,
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    reason: Option<&str>,
) -> Result<(), String> {
    // The card of a dropped start has no runner or queue entry: a client from before the card cancels it like any
    // task, and it ends like a dismiss.
    if store.task(crewmate_id, task_id).is_some_and(|t| {
        t.state == TaskState::WaitingAction
            && matches!(
                t.action,
                Some(crate::crew::store::TaskAction::Dropped { .. })
            )
    }) {
        update_task(hub, store, crewmate_id, task_id, |t| {
            t.state = TaskState::Cancelled;
            t.finished_at = Some(now_s());
        });
        return Ok(());
    }
    // A task suspended at a held call waits with no runner and no queue entry: cancelling it ends the wait.
    if suspend::cancel_card(hub, crewmate_id, task_id) {
        return Ok(());
    }
    // The card of a delegation the owner has not answered is a task with no runner either: cancelling it is a denial.
    if crate::crew::delegation::cancel_card(hub, crewmate_id, task_id) {
        return Ok(());
    }
    // A task whose turn ended and is only being cleaned up after keeps the end it had.
    let closing = hub
        .crew
        .runners
        .0
        .lock()
        .get(crewmate_id)
        .is_some_and(|r| r.closing.contains_key(task_id));
    if closing
        && store.task(crewmate_id, task_id).is_some_and(|t| {
            matches!(
                t.state,
                TaskState::Done | TaskState::Failed | TaskState::Cancelled
            )
        })
    {
        return Ok(());
    }
    let is_running;
    let decided_in_queue;
    // No runner has the task: unless a successor of a live upgrade holds recovery back (see `cancel_held`), there is nothing to
    // cancel. Settled after the runners' lock is let go (the audit of the cancel reads it).
    let unknown;
    {
        let mut map = hub.crew.runners.0.lock();
        if let Some(runner) = map.get_mut(crewmate_id) {
            // Remove from queue if present.
            let before = runner.queue.len();
            decided_in_queue = runner
                .queue
                .iter()
                .find(|t| t.id == task_id && suspend::is_resume(t))
                .cloned();
            runner.queue.retain(|t| t.id != task_id);
            let removed_from_queue = runner.queue.len() < before;
            is_running = runner.running.iter().any(|t| t == task_id);
            unknown = (!removed_from_queue && !is_running)
                .then(|| format!("task {task_id} not found for crewmate {crewmate_id}"));
        } else {
            decided_in_queue = None;
            is_running = false;
            unknown = Some(format!("no runner for crewmate {crewmate_id}"));
        }
    }
    if let Some(why) = unknown {
        return if cancel_held(hub, store, crewmate_id, task_id, reason) {
            Ok(())
        } else {
            Err(why)
        };
    }

    // Update task state to Cancelled in the store.
    update_task(hub, store, crewmate_id, task_id, |t| {
        cancelled(t, reason);
        audit_task(hub, crewmate_id, "task_finished", t);
    });
    // After the log's lock is let go: clearing a taint mark reads the log.
    crate::crew::knowledge::taint::task_ended(hub, crewmate_id, task_id);

    // An agent a live upgrade left running whose worker has not taken it up yet is the task's too.
    let adopted = hub.crew.handoff.take_adopted(task_id).is_some();
    if adopted {
        hub.crew.task_hooks.revoke(store, crewmate_id, task_id);
    }
    if is_running || adopted {
        kill_running(hub, crewmate_id, task_id);
        // A cancel and a pause end what the task leased at once, not when its process has been reaped.
        hub.crew.secrets.end_task(task_id);
    }
    // The owner had answered its suspended call and it waited to resume: no run will end it, so what it kept goes now.
    if let Some(t) = decided_in_queue {
        suspend::cancel_decided(hub, crewmate_id, &t);
    }

    // Wake any action or github-connect waiter for this task.
    hub.crew.notify_github_connected(); // wakes github_connect waiters (they check cancel state)
    hub.crew.cancel_action(task_id); // drops action waiter sender → receiver gets Err
    // A parent that waits for this task takes its next turn; a task that waits for a delegated one ends.
    crate::crew::delegation::child_ended(hub, crewmate_id, task_id);
    hub.crew.delegations.wake(task_id);
    Ok(())
}

/// The record of a task stopped by a cancel (`reason` is its error; a pause is a cause of its own).
fn cancelled(t: &mut Task, reason: Option<&str>) {
    t.state = TaskState::Cancelled;
    t.finished_at = Some(now_s());
    if let Some(reason) = reason {
        t.error = Some(reason.to_string());
    }
    if reason == Some("paused") {
        t.ended_because = Some(crate::crew::ended::Ended::new(
            crate::crew::ended::Cause::Paused,
            None,
        ));
    }
}

/// A cancel of a task no runner knows while hostd has not recovered yet (it is queued, on a card, or its
/// agent runs): the store takes the cancel at once, and recovery then leaves the task alone. The kill of a running agent waits for
/// recovery (`handoff`). `false` when nothing is held back or the task is not one the store holds as unfinished.
fn cancel_held(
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

/// The agent of a task that was cancelled (in the store) without a runner to end it: its token goes, its session is killed and
/// what it leased ends.
pub(super) fn end_cancelled(hub: &Hub, crewmate_id: &str, task_id: &str) {
    hub.crew.handoff.take_adopted(task_id);
    hub.crew
        .task_hooks
        .revoke(&hub.crew.store, crewmate_id, task_id);
    kill_running(hub, crewmate_id, task_id);
    hub.crew.secrets.end_task(task_id);
}

/// Whether `task_id` is queued or running in the runner of `crewmate_id` (recovery does not queue a task twice).
pub(super) fn is_known(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    hub.crew.runners.0.lock().get(crewmate_id).is_some_and(|r| {
        r.queue.iter().any(|t| t.id == task_id) || r.running.iter().any(|t| t == task_id)
    })
}

/// End the process of a running task: the process group of the engine turn it is in (its handle), or the terminal
/// session of its pane. Only what the runner started for this task: a cancel, a pause and a budget's wall limit all end
/// a task's agent here, never by a port or a name.
pub(crate) fn kill_running(hub: &Hub, crewmate_id: &str, task_id: &str) {
    // An engine turn has no pty, its handle ends the turn's process tree instead.
    if let Some(cancel) = hub.crew.turn_cancels.lock().get(task_id) {
        cancel.fire();
    }
    // The gate runs hostd started for this task end with it (a cancel, a pause, the wall limit): they are not the turn's.
    hub.crew.gates.cancel_task(task_id);
    let pane_key = pane::key(crewmate_id, task_id);
    let sessions: Vec<Arc<Session>> = hub.sessions.lock().values().cloned().collect();
    if let Some(s) = sessions
        .into_iter()
        .find(|s| s.meta.scope.pane_key.as_deref() == Some(&pane_key) && s.exited().is_none())
    {
        tokio::spawn(async move { s.kill().await });
    }
}

// ─── worker loop ─────────────────────────────────────────────────────────────

/// A started task, in `running` until this is dropped (the task ended, or panicked): the worker is told, so it starts
/// the next one.
struct Running {
    hub: Arc<Hub>,
    crewmate_id: String,
    task_id: String,
}

impl Drop for Running {
    fn drop(&mut self) {
        let notify = {
            let mut map = self.hub.crew.runners.0.lock();
            map.get_mut(&self.crewmate_id).map(|runner| {
                runner.running.retain(|t| *t != self.task_id);
                if runner.main.as_deref() == Some(self.task_id.as_str()) {
                    runner.main = None;
                }
                runner.decided.remove(&self.task_id);
                runner.closing.remove(&self.task_id);
                runner.doing.remove(&self.task_id);
                runner.unattended.retain(|t| *t != self.task_id);
                runner.notify.clone()
            })
        };
        if let Some(n) = notify {
            n.notify_one();
        }
    }
}

/// `task_id` is suspended in the only work tree `crewmate_id` has: its other tasks wait until it is answered.
pub(crate) fn hold_queue(hub: &Hub, crewmate_id: &str, task_id: &str) {
    let mut map = hub.crew.runners.0.lock();
    let runner = map
        .entry(crewmate_id.to_string())
        .or_insert_with(CrewmateRunner::new);
    if !runner.holds.iter().any(|t| t == task_id) {
        runner.holds.push(task_id.to_string());
    }
}

/// The suspended task answered, cancelled or ended: the crewmate's queue goes on.
pub(crate) fn release_queue(hub: &Hub, crewmate_id: &str, task_id: &str) {
    if let Some(r) = hub.crew.runners.0.lock().get_mut(crewmate_id) {
        r.holds.retain(|t| t != task_id);
        r.notify.notify_one();
    }
}

/// The concurrency of a crewmate changed: its worker looks again at how many it may start.
pub(crate) fn limits_changed(hub: &Hub, crewmate_id: &str) {
    if let Some(r) = hub.crew.runners.0.lock().get(crewmate_id) {
        r.notify.notify_one();
    }
}

/// The tasks of `crewmate_id` that run now, oldest first.
#[cfg(unix)]
pub(crate) fn running_of(hub: &Hub, crewmate_id: &str) -> Vec<String> {
    hub.crew
        .runners
        .0
        .lock()
        .get(crewmate_id)
        .map(|r| r.running.clone())
        .unwrap_or_default()
}

/// Whether `task_id` ran while another task of its crewmate did; forgets the record.
fn take_overlap(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    let mut map = hub.crew.runners.0.lock();
    let Some(r) = map.get_mut(crewmate_id) else {
        return false;
    };
    let was = r.overlapped.iter().any(|t| t == task_id);
    r.overlapped.retain(|t| t != task_id);
    was
}

/// [`Closing::code`] of a clean-up that failed and is tried again.
const CLEANUP_STUCK: &str = "cleanup_stuck";

/// Set what a queued task is waiting on (`Stage`); the time it began stays while the code does.
fn set_stage(task: &mut Task, code: &str, after: Option<&str>) -> bool {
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
const SLOW_START: Duration = Duration::from_secs(1);

/// Note the step of its start `task` is on (`Stage::code`).
pub(super) fn say_stage(hub: &Hub, crewmate_id: &str, task_id: &str, code: &'static str) {
    if let Some(r) = hub.crew.runners.0.lock().get_mut(crewmate_id) {
        r.doing.insert(task_id.to_string(), code);
    }
}

/// Beside a run, publish the step its start is stuck on. Never ends: the run it stands beside does.
async fn tell_start(hub: &Hub, crewmate_id: &str, task_id: &str) {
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
fn publish_stage(hub: &Hub, crewmate_id: &str, task_id: &str, code: &str, after: Option<&str>) {
    if let Ok(Some((task, true))) = hub
        .crew
        .store
        .update_task(crewmate_id, task_id, |t| Ok(set_stage(t, code, after)))
    {
        broadcast_task(hub, crewmate_id, &task);
    }
}

/// Tell the task next in the queue which clean-up it waits for.
fn say_held(hub: &Hub, crewmate_id: &str) {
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
fn set_closing(hub: &Hub, crewmate_id: &str, task_id: &str, code: &'static str) {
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
            set_closing(hub, crewmate_id, task_id, CLEANUP_STUCK);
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
    set_closing(&hub, &crewmate_id, &task_id, "cleaning_previous");
    tokio::spawn(async move {
        let _running = guard;
        stop_services(&hub, &crewmate_id, &task_id).await;
    });
}

/// What the worker does next.
enum Next {
    Start(Box<Task>),
    Wait(Arc<tokio::sync::Notify>),
    Done,
}

async fn run_worker(hub: Arc<Hub>, crewmate: Crewmate) {
    loop {
        // How many may run now: read before the lock (a store read), applied under it.
        let at_once = tree::tasks_at_once(&hub, &crewmate.id);
        // Whether the task at the head of the queue works in the crewmate's own tree: read before the lock, checked under it.
        let head = hub
            .crew
            .runners
            .0
            .lock()
            .get(&crewmate.id)
            .and_then(|r| r.queue.front().cloned());
        let head_own = head
            .as_ref()
            .is_some_and(|t| tree::gets_own_tree(&hub, &crewmate, t));
        let head_main = head
            .as_ref()
            .is_some_and(|t| tree::uses_main_tree(&hub, &crewmate, t));
        // A task in the crewmate's own tree is not confined: what it leaves running could write in the tree of a confined one that
        // follows. Before the first of those starts (nothing of the crewmate runs then: that task ran alone and has ended), the
        // crewmate's processes are ended, whatever left their process group (#1004, N4). A failure holds the queue and is tried again.
        if head.is_some() && !head_main && tree::unconfined_ran(&hub, &crewmate.id) {
            let idle = hub
                .crew
                .runners
                .0
                .lock()
                .get(&crewmate.id)
                .is_none_or(|r| r.running.is_empty());
            if idle {
                if let Err(e) = tree::reap_unconfined(&hub, &crewmate.id).await {
                    // i18n-ignore: log
                    eprintln!(
                        "atlas crew: crewmate {}: its processes were not ended before a confined task ({e}); trying again",
                        crewmate.id
                    );
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                }
                continue;
            }
        }
        if head_main {
            tree::mark_unconfined(&hub, &crewmate.id);
        }
        let next = {
            let mut map = hub.crew.runners.0.lock();
            let runner = map
                .get_mut(&crewmate.id)
                .expect("runner entry always present");
            // Checked under the same lock `enqueue` and `resume_all` use, so a pause between two
            // tasks can never be missed: the worker ends and the queue stays for `resume_all`.
            if hub.crew.may_start(&crewmate.id).is_err() {
                runner.worker_active = false;
                return;
            }
            // A stopping daemon starts nothing: what is queued stays queued in the store for the next one (`recover`),
            // and the task before it ending by the stop does not hand the worker the next to write `running` over it.
            if hub.is_closing() || hub.crew.handoff.is_over() {
                runner.worker_active = false;
                return;
            }
            // A task in the crewmate's own tree is not confined (its tree is the clone), so it never runs beside another task
            // and nothing starts beside it: whatever it plants, no task that is confined can run it (#1004).
            let head_changed = runner.queue.front().map(|t| &t.id) != head.as_ref().map(|t| &t.id);
            let alone = runner.in_the_way() == 0;
            let beside_ok = alone || (runner.main.is_none() && !head_main);
            if head_changed && !runner.queue.is_empty() {
                continue;
            }
            if !runner.queue.is_empty()
                && runner.in_the_way() < at_once
                && runner.holds.is_empty()
                && beside_ok
            {
                let t = runner.queue.pop_front().expect("queue is not empty");
                runner.running.push(t.id.clone());
                runner.decided.insert(t.id.clone(), head_own);
                if head_main {
                    runner.main = Some(t.id.clone());
                }
                if runner.running.len() > 1 {
                    let all = runner.running.clone();
                    for id in all {
                        if !runner.overlapped.contains(&id) {
                            runner.overlapped.push(id);
                        }
                    }
                }
                if t.origin() != crate::crew::policy::Origin::Owner {
                    runner.unattended.push(t.id.clone());
                }
                Next::Start(Box::new(t))
            } else if runner.queue.is_empty() && runner.running.is_empty() {
                runner.worker_active = false;
                Next::Done
            } else {
                // Full, or nothing to start while others run: a task ending, a new one or a new limit wakes it.
                Next::Wait(runner.notify.clone())
            }
        };
        match next {
            Next::Done => return,
            Next::Wait(n) => {
                say_held(&hub, &crewmate.id);
                n.notified().await;
            }
            Next::Start(task) => {
                let task = *task;
                let guard = Running {
                    hub: hub.clone(),
                    crewmate_id: crewmate.id.clone(),
                    task_id: task.id.clone(),
                };
                let (hub, crewmate) = (hub.clone(), crewmate.clone());
                tokio::spawn(async move {
                    let _running = guard;
                    let task_id = task.id.clone();
                    // What its crewmate's cgroup had used when the task began, for `task_resources`.
                    let before = crate::crew::resources::snapshot(&hub, &crewmate.id).await;
                    let began = std::time::Instant::now();
                    #[cfg(test)]
                    if let Some(f) = TEST_POPPED.get() {
                        f(&task_id);
                    }
                    run_one(&hub, &crewmate, task).await;
                    // Handed over: what the task needs next (its tree, its services, its rules) is the successor's, which
                    // resumes it.
                    if hub.crew.handoff.is_over() {
                        return;
                    }
                    let shared = take_overlap(&hub, &crewmate.id, &task_id);
                    crate::crew::resources::task_ended(
                        &hub,
                        &crewmate.id,
                        &task_id,
                        before,
                        began,
                        shared,
                    )
                    .await;
                    // A run that ended parked on a suspended call keeps the rules its repository added and the worktree it had
                    // of its own: the call is decided again under them, and the resumed run continues in that tree. They go
                    // with the card (`suspend::release_kept`) or when the resumed run ends.
                    let parked = hub.crew.approvals.take_kept(&task_id);
                    if !parked {
                        // The rules the task's repository added end with it.
                        hub.crew.policy.forget_repo_rules(&task_id);
                    }
                    // A gate the agent left running outlives its turn (hostd records it, `devenv::gate`): the tree it checks
                    // stays as it is, and the crewmate's next task waits, until it ends.
                    let cleanup = async {
                        let gate = crate::crew::devenv::gate::running(&hub, &task_id);
                        set_closing(
                            &hub,
                            &crewmate.id,
                            &task_id,
                            if gate {
                                "previous_gate"
                            } else {
                                "cleaning_previous"
                            },
                        );
                        crate::crew::devenv::gate::settle(&hub, &task_id).await;
                        if gate {
                            set_closing(&hub, &crewmate.id, &task_id, "cleaning_previous");
                        }
                        // What it started in its work tree stops first (any end), then the tree itself goes. A parked task's
                        // services stop too: nothing of it runs while it waits, and the resumed run adopts the profile again.
                        let stopped = stop_services(&hub, &crewmate.id, &task_id).await;
                        if !parked && stopped {
                            // The worktree a task of its own had goes with it, before the next one may take its place.
                            tree::release(&hub, &crewmate, &task_id).await;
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
                });
            }
        }
    }
}

async fn run_one(hub: &Hub, crewmate: &Crewmate, task: Task) {
    // Beside the run, a watch that tells the task as `stalled` when nothing of it is heard for a while (`watchdog`).
    let (crewmate_id, task_id) = (crewmate.id.clone(), task.id.clone());
    tokio::select! {
        () = run_task(hub, crewmate, task) => {}
        () = watchdog::tell_stalls(hub, &crewmate_id, &task_id) => {}
        () = tell_start(hub, &crewmate_id, &task_id) => {}
    }
    hub.crew.runs.forget_activity(&task_id);
}

async fn run_task(hub: &Hub, crewmate: &Crewmate, mut task: Task) {
    // A task from GitHub answers there from the start, so a failure before the agent even runs
    // (project checkout, GitHub login) still edits a comment instead of leaving the issue silent.
    reporting::start(hub, crewmate, &mut task).await;
    // The agent a live upgrade left running for this task (`handoff`) has been admitted, checked out and started already:
    // only its run is taken up.
    if let Some(agent) = hub.crew.handoff.take_adopted(&task.id) {
        run_one_pty(hub, crewmate, task, Some(agent)).await;
        return;
    }
    say_stage(hub, &crewmate.id, &task.id, "checking_engine");
    if !admit_start(hub, crewmate, &mut task).await {
        return;
    }
    if let Some(engine_cfg) = &crewmate.engine {
        run_one_conversational(hub, crewmate, engine_cfg, task).await;
    } else {
        run_one_pty(hub, crewmate, task, None).await;
    }
}

/// Everything a task passes before its agent starts: isolation, admission, the network, the budget, the engine's
/// exclusivity. `false`: the task ended or is parked here, and nothing starts.
async fn admit_start(hub: &Hub, crewmate: &Crewmate, task: &mut Task) -> bool {
    // Isolation is installed but its helper is not there: never run the crewmate as the crew user instead.
    if let Some(why) = hub.crew.store.isolation_fault() {
        outcome::finish_task(hub, crewmate, task, Err(why.to_string()), vec![]);
        crate::crew::triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return false;
    }
    // A crewmate that runs several tasks at once on a server whose helper cannot confine them (the limit was set before, or by hand, or
    // the helper lost the capability): its tasks do not start side by side unconfined (#1004).
    if tree::tasks_at_once(hub, &crewmate.id) > 1
        && let Some(why) = tree::confinement_missing(hub, &crewmate.id).await
    {
        outcome::finish_task(hub, crewmate, task, Err(why), vec![]);
        crate::crew::triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return false;
    }
    // A read-only task is enforced where hostd sees the call. An engine that cannot ask and has no gate of hostd's (a terminal
    // agent, a codex or opencode home the agent can rewrite) would run it unbound, so it does not start (`crew::read_only`).
    if task.read_only && !crate::crew::approval::unattended_ok(hub, crewmate) {
        outcome::finish_task(
            hub,
            crewmate,
            task,
            Err(crate::crew::read_only::unenforceable(
                unattended::engine_of(crewmate),
            )),
            vec![],
        );
        crate::crew::triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return false;
    }
    if !unattended::admit(hub, crewmate, task).await {
        return false;
    }
    // Its network is what its policy says now, and what this task is: applied before anything of the task runs (the checkout
    // included), from the triggers as they are and the origin of this task (not the owner's: nobody at the keyboard).
    let not_the_owners = task.origin() != crate::crew::policy::Origin::Owner;
    let applied =
        match crate::crew::egress::sync_blocking(hub, &crewmate.id, "task", not_the_owners) {
            Ok(applied) => applied,
            Err(why) => {
                outcome::finish_task(hub, crewmate, task, Err(why), vec![]);
                crate::crew::triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
                return false;
            }
        };
    // This task's own apply denied ssh: the record a capture reads must still say so before anything of the task runs (a
    // concurrent apply may not have re-opened it). An owner's `ssh: allow` applied allowed, and is not checked.
    if applied.is_some_and(|a| !a.ssh)
        && !crate::crew::egress::records_ssh_denied(hub, &crewmate.id)
    {
        let why = format!(
            "crewmate {}'s network rules no longer deny ssh, which this task runs without (it was not started by the owner): not starting it",
            crewmate.id
        );
        outcome::finish_task(hub, crewmate, task, Err(why), vec![]);
        crate::crew::triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return false;
    }
    // A daily budget that is used up holds the task before it starts (`budget`); every origin, the owner's included.
    if !budget::admit(hub, crewmate, task).await {
        return false;
    }
    // The last gate before the engine starts: an omp that cannot be told to load only hostd's MCP server (`exclusive`). After the
    // admission, the network and the budget, so a task they park or refuse never asks the binary, and before the checkout and the
    // turn, which are what it protects.
    if !exclusive::admit(hub, crewmate, task).await {
        return false;
    }
    // The engine must be there and signed in: an engine that is not waits for keys nobody types and the task would show
    // "Thinking" until the owner pressed Stop. After the cards above (a parked task never asks the binary), before anything starts.
    // With several accounts for the engine it is also where the account is chosen, and where a task waits when every one
    // is at its limit (`accounts`).
    match accounts::select(hub, crewmate, task, &[], None).await {
        accounts::Selection::Ready => true,
        accounts::Selection::Ended => {
            crate::crew::triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
            false
        }
        accounts::Selection::Refused(code, why) => {
            task.error_code = Some(code.to_string());
            outcome::finish_task(hub, crewmate, task, Err(why), vec![]);
            crate::crew::triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
            false
        }
    }
}
