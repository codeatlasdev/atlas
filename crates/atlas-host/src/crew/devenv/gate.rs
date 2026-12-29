//! The profile's gate, run by hostd through the machine-wide heavy queue (`atlas run --heavy`), so the exit code in a
//! task's review is the one the server saw and not one the agent reports.
//!
//! The agent asks for it with the `gate` tool (`crew::mcp`). hostd runs the profile's `gate` command in the task's
//! work tree as the crewmate's own user (when it has one), in the environment of its task (its secrets and its port
//! offset, so an end-to-end gate reaches the services of its own work tree), waits in the queue like every build of the
//! machine, and answers with the exit code and the tail of the output. A gate that starts with `atlas run` is
//! refused when the profile is read (`runner::profile`), so it is never wrapped twice. On a crew server the helper
//! starts it in the crew-wide heavy cgroup, outside the crewmate's agent leaf (`spawn::cgroup`, `heavy_memory_max`): a
//! gate that runs out of memory is the gate's failure, never the agent's death.
//!
//! # A run belongs to hostd, not to the agent's turn
//!
//! A gate of a cargo workspace outlives the tool-call wait of every engine (omp backgrounds a call after 60 s, codex
//! stops one after 60 s), so the `gate` tool only *starts* the run and waits at most [`WAIT`] for it: it answers with
//! the result, or with `{run_id, state: "running"}` and the agent polls `gate_status {run_id, wait: true}`. Whatever the
//! agent does, the run goes on and ends in the same place: hostd records `gate_run` in the audit and puts the result on
//! the task's review ([`finish`]), also when the task ended meanwhile. Such a task shows "gate running" in its review
//! (`ReviewGate::running`) and the review is updated when the run ends; the crewmate's worker waits for the run
//! before it releases the work tree ([`settle`]), so the next task never changes the code a gate is still checking. A
//! cancel, a pause or a wall limit of the task ends its run with it ([`Runs::cancel_task`]). A hostd that restarts
//! forgets the runs: a review it left "running" is marked failed at the next start ([`recover`]).
//!
//! # A gate is a heavy job like the agent's own (#710)
//!
//! It has the same two bounds, from the same place (`resources::heavy_bounds`): the crewmate's `heavy_hold_minutes` and the
//! end of its task's wall time, in `ATLAS_HEAVY_MAX_RUN` and `ATLAS_HEAVY_DEADLINE`. `atlas run --heavy` stops it at the
//! earlier one (exit 124), and hostd's guard (`heavy_guard`) ends its holder the same way when that did not happen; both
//! end the run through [`conclude`], which says in the review and the audit that the gate was *stopped* and by which
//! limit, never only an exit code. The memory budget is the gate's own (`heavy_memory_max`, [`conclude`]), not the
//! agent's cap; a crewmate's CPU and disk caps are on its agent's leaf and do not reach a gate, which is bounded by the
//! queue's slots instead.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::watch;

use super::atlas_exe;
use crate::crew::engine::TurnCancel;
use crate::crew::engine::launch::{Cmd, Output, output};
use crate::crew::resources::Limit;
use crate::crew::runner::isolation::Ctx;
use crate::crew::store::review::ReviewGate;
use crate::server::Hub;

/// How much of the gate's output the agent is told (the end, where a failing check says why).
const TAIL: usize = 6000;

/// The longest `gate` and `gate_status {wait: true}` hold a call before they answer `running`. Below every engine's
/// tool-call limit that backgrounds or stops a call: omp backgrounds a slow tool after 60 s (`bash.autoBackground`),
/// codex's `tool_timeout_sec` is 60 s, claude's is far longer. 45 s leaves the round trip and a slow start.
pub(crate) const WAIT: Duration = Duration::from_secs(45);

/// Test-only: the bound a test's hostd uses instead of [`WAIT`] (a gate that outlives it, without a 45 s test).
#[cfg(test)]
pub(crate) static TEST_WAIT: crate::crew::test_scope::PerRuntime<Duration> =
    crate::crew::test_scope::PerRuntime::new();

fn bound() -> Duration {
    #[cfg(test)]
    if let Some(d) = TEST_WAIT.get() {
        return d;
    }
    WAIT
}

/// How long a finished run stays answerable by `gate_status` (its review and audit line are the lasting record).
const KEEP_FINISHED: u64 = 3600;

/// The command line hostd runs for `gate`: `(program, args)`, always through the heavy queue (a gate with its own
/// `atlas run` wrapper is refused when the profile is read, `Profile::queued_gate`).
pub(crate) fn command_line(gate: &str, label: &str) -> (String, Vec<String>) {
    (
        atlas_exe(),
        ["run", "--heavy", "--label", label, "--", "sh", "-c", gate]
            .map(String::from)
            .to_vec(),
    )
}

/// The end of `text`, on a character boundary.
fn tail(text: &str) -> &str {
    let start = text.len().saturating_sub(TAIL);
    let start = (start..=text.len())
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0);
    &text[start..]
}

/// The most of a run's output hostd keeps in its store: the start (what was built, the first failures) and the end (the
/// summary), with what lies between left out and said so. A cargo workspace's test run prints megabytes.
const LOG_HEAD: usize = 1 << 20;
const LOG_TAIL: usize = 3 << 20;
/// How many logs of one crewmate are kept (the newest).
const LOG_KEEP: usize = 30;

/// `text` as stored: all of it when it fits, else its head and its tail around a line that says how much is missing.
fn bounded(text: &str) -> std::borrow::Cow<'_, str> {
    if text.len() <= LOG_HEAD + LOG_TAIL {
        return text.into();
    }
    let mut head = LOG_HEAD;
    while !text.is_char_boundary(head) {
        head -= 1;
    }
    let mut tail_at = text.len() - LOG_TAIL;
    while !text.is_char_boundary(tail_at) {
        tail_at += 1;
    }
    format!(
        "{}\n[... {} bytes of the output left out here ...]\n{}",
        &text[..head],
        tail_at - head,
        &text[tail_at..]
    )
    .into()
}

/// Keep the whole output of run `run_id` in `dir` (the crewmate's `gates/` folder in hostd's store, which no crewmate
/// can read) and drop the oldest logs past [`LOG_KEEP`]. `None` when there is nothing to keep or it cannot be written (said
/// on stderr: the run's result does not depend on it).
fn write_log(dir: &std::path::Path, run_id: &str, text: &str) -> Option<std::path::PathBuf> {
    if text.is_empty() {
        return None;
    }
    let path = dir.join(format!("{run_id}.log"));
    let written =
        // tree-access: hostd's own store (the crewmate's gates folder).
        std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, bounded(text).as_bytes()));
    if let Err(e) = written {
        // i18n-ignore: log
        eprintln!(
            "atlas crew: cannot keep the output of gate run {run_id} in {}: {e}",
            dir.display()
        );
        return None;
    }
    // tree-access: hostd's own store (the crewmate's gates folder).
    let mut logs: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
        // tree-access: hostd's own store (the crewmate's gates folder).
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    logs.sort();
    for (_, old) in logs.iter().rev().skip(LOG_KEEP) {
        // tree-access: hostd's own store (the crewmate's gates folder), never a path of the tree.
        let _ = std::fs::remove_file(old);
    }
    Some(path)
}

/// What a run that ended left: its verdict as the review shows it, and the end of its output.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Done {
    gate: ReviewGate,
    /// What the agent is told: the end of the output (and the path of the whole of it, once stored).
    output: String,
    /// The whole output, to store; empty for a run that left none.
    full: String,
}

/// What a run of `command` that ended as `out` says. A process the kernel killed under the heavy budget is the gate's
/// own failure ("the gate ran out of memory (cap X)"), and so is a run that was stopped at its limit (`stopped`, see
/// [`Bound`]), could not start or was cancelled: each is a run with an `error`, not an absence.
fn conclude(
    command: &str,
    out: Result<Output, String>,
    now: u64,
    stopped: Option<Limit>,
    bound: Bound,
) -> Done {
    match out {
        Ok(out) => {
            let text = format!("{}{}", out.stdout, out.stderr);
            let gate = match (out.oom, stopped) {
                (Some(oom), _) => ReviewGate::failed(
                    command.to_string(),
                    out.code,
                    crate::crew::spawn::cgroup::oom_reason(oom),
                    now,
                ),
                (None, Some(limit)) => {
                    ReviewGate::failed(command.to_string(), out.code, bound.said(limit), now)
                }
                (None, None) => ReviewGate::run(command.to_string(), out.code, now, true),
            };
            Done {
                gate,
                output: tail(&text).to_string(),
                full: text,
            }
        }
        Err(error) => Done {
            gate: ReviewGate::failed(command.to_string(), None, error, now),
            output: String::new(),
            full: String::new(),
        },
    }
}

/// One run of a task's gate.
struct Run {
    /// Order of starting, to tell the latest run of a task.
    n: u64,
    crewmate_id: String,
    task_id: String,
    command: String,
    /// The label of its job in the heavy queue (`crew <name> <task>`), which is how the guard finds the run of a holder
    /// (the guard is Unix-only).
    #[cfg_attr(not(unix), allow(dead_code))]
    label: String,
    started_at: u64,
    /// Set by the guard when it ended this run's holder (see [`Runs::note_stopped`]).
    #[cfg_attr(not(unix), allow(dead_code))]
    stopped: Arc<Mutex<Option<Limit>>>,
    cancel: TurnCancel,
    /// `None` until the run ends.
    done: watch::Receiver<Option<Done>>,
}

/// The two limits a gate's job has (`resources::heavy_bounds`): `hold_minutes` once it holds its slot, and the unix second
/// its task's time ends.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Bound {
    hold_minutes: Option<u32>,
    deadline: Option<u64>,
}

impl Bound {
    /// Which limit ended a run that started at `started_at` and ended at `now` with `code`: `atlas run --heavy` answers
    /// [`atlas_core::heavy::EXIT_LIMIT`] when it stops its job, and a gate that exits 124 by itself, sooner than either
    /// limit, is not mistaken for it. The hold counts from the slot, so a run that waited in the queue has run less than
    /// `now - started_at`: this never claims a hold that was not reached.
    fn hit(&self, code: Option<i32>, started_at: u64, now: u64) -> Option<Limit> {
        if code != Some(atlas_core::heavy::EXIT_LIMIT) {
            return None;
        }
        if self.deadline.is_some_and(|d| now >= d) {
            return Some(Limit::Deadline);
        }
        self.hold_minutes
            .filter(|m| now.saturating_sub(started_at) >= u64::from(*m) * 60)
            .map(|_| Limit::Hold)
    }

    /// What a run says when it was stopped by `limit`.
    fn said(&self, limit: Limit) -> String {
        match (limit, self.hold_minutes) {
            (Limit::Hold, Some(m)) => format!(
                "the gate was stopped: it held its slot of the heavy queue for {m} minutes (heavy_hold_minutes); raise \
                 heavy_hold_minutes if the gate needs longer"
            ),
            (Limit::Hold, None) => "the gate was stopped: it held its slot of the heavy queue past its limit (heavy_hold_minutes)".into(),
            (Limit::Deadline, _) => "the gate was stopped: the task ran out of its time (wall_minutes_per_task)".into(),
        }
    }
}

impl Run {
    fn running(&self) -> bool {
        // A sender that went away without a result (the run's task panicked) is not a run that goes on.
        self.done.has_changed().is_ok() && self.done.borrow().is_none()
    }
}

/// Test only: a run of `task` of `crewmate` that goes on until the returned guard is dropped (what `gate_status` with `wait`
/// holds a call for).
#[cfg(all(test, unix))]
pub(crate) fn register_running_for_test(
    runs: &Runs,
    crewmate: &str,
    task: &str,
    id: &str,
) -> Box<dyn std::any::Any + Send> {
    let (tx, rx) = watch::channel::<Option<Done>>(None);
    runs.insert(
        id.to_string(),
        Run {
            n: 0,
            crewmate_id: crewmate.to_string(),
            task_id: task.to_string(),
            command: "gate".to_string(),
            label: "test".to_string(),
            started_at: crate::crew::now_s(),
            stopped: Default::default(),
            cancel: TurnCancel::new(),
            done: rx,
        },
    );
    Box::new(tx)
}

/// The runs of the gate of every task, by run id (`CrewHub::gates`).
#[derive(Default)]
pub(crate) struct Runs {
    all: Mutex<HashMap<String, Run>>,
    next: AtomicU64,
}

impl Runs {
    fn insert(&self, id: String, mut run: Run) {
        run.n = self.next.fetch_add(1, Ordering::Relaxed);
        let now = crate::crew::now_s();
        let mut all = self.all.lock();
        all.retain(|_, r| r.running() || now.saturating_sub(r.started_at) < KEEP_FINISHED);
        all.insert(id, run);
    }

    /// The id of the run of `task_id` that has not ended.
    fn running_of(&self, task_id: &str) -> Option<String> {
        self.all
            .lock()
            .iter()
            .find(|(_, r)| r.task_id == task_id && r.running())
            .map(|(id, _)| id.clone())
    }

    /// The id of the latest run of `task_id`, ended or not.
    fn latest_of(&self, task_id: &str) -> Option<String> {
        self.all
            .lock()
            .iter()
            .filter(|(_, r)| r.task_id == task_id)
            .max_by_key(|(_, r)| r.n)
            .map(|(id, _)| id.clone())
    }

    /// What the latest run of `task_id` left, when it ended.
    fn finished_for(&self, task_id: &str) -> Option<ReviewGate> {
        let all = self.all.lock();
        let (_, run) = all
            .iter()
            .filter(|(_, r)| r.task_id == task_id)
            .max_by_key(|(_, r)| r.n)?;
        let done = run.done.borrow().clone();
        done.map(|d| d.gate)
    }

    /// The guard ended the holder labelled `label` of crewmate `crewmate_id` at `limit`: when that is a gate's job, the run
    /// says so when it ends. The id of the task whose gate it is.
    #[cfg(unix)]
    pub(crate) fn note_stopped(
        &self,
        crewmate_id: &str,
        label: Option<&str>,
        limit: Limit,
    ) -> Option<String> {
        let label = label?;
        let all = self.all.lock();
        let run = all
            .values()
            .find(|r| r.crewmate_id == crewmate_id && r.label == label && r.running())?;
        *run.stopped.lock() = Some(limit);
        Some(run.task_id.clone())
    }

    /// End the runs of `task_id` that go on (the task was cancelled, paused or ran out of time).
    pub(crate) fn cancel_task(&self, task_id: &str) {
        for run in self.all.lock().values() {
            if run.task_id == task_id && run.running() {
                run.cancel.fire();
            }
        }
    }
}

/// `gate`: start the task's gate, or join the run that goes on, and answer with it (see [`answer`]). `args.wait`
/// (default true) holds the call up to [`WAIT`]; `false` answers `running` at once.
pub(crate) async fn call(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task_id: &str,
    args: &Value,
) -> Result<Value, String> {
    let id = match hub.crew.gates.running_of(task_id) {
        Some(id) => id,
        None => start(hub, crewmate_id, task_id)?,
    };
    answer(hub, &id, args["wait"].as_bool().unwrap_or(true)).await
}

/// `gate_status {run_id?, wait?}`: how a run stands (the task's latest when `run_id` is absent). `wait: true` holds the
/// call up to [`WAIT`] for it to end.
pub(crate) async fn status(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task_id: &str,
    args: &Value,
) -> Result<Value, String> {
    let id = match args["run_id"].as_str().filter(|s| !s.trim().is_empty()) {
        Some(id) => id.to_string(),
        None => hub.crew.gates.latest_of(task_id).ok_or(
            "gate_status: this task has not started the gate: call the gate tool first".to_string(),
        )?,
    };
    let known = hub
        .crew
        .gates
        .all
        .lock()
        .get(&id)
        .is_some_and(|r| r.crewmate_id == crewmate_id && r.task_id == task_id);
    if !known {
        return Err(format!(
            "gate_status: this task has no gate run {id} (a run is forgotten after an hour, or when the server restarts): call the gate tool again"
        ));
    }
    answer(hub, &id, args["wait"].as_bool().unwrap_or(false)).await
}

/// How run `id` stands: `{run_id, state: "finished", command, exit_code, passed, heavy, error, output}` when it ended,
/// else `{run_id, state: "running", command, started_at, elapsed_s, next}`. With `wait`, a run that goes on is awaited
/// up to [`bound`] first.
async fn answer(hub: &Hub, id: &str, wait: bool) -> Result<Value, String> {
    let (mut rx, command, started_at) = {
        let all = hub.crew.gates.all.lock();
        let run = all.get(id).ok_or_else(|| {
            format!("gate_status: this task has no gate run {id}: call the gate tool again")
        })?;
        (run.done.clone(), run.command.clone(), run.started_at)
    };
    if wait && rx.borrow().is_none() {
        let _ = tokio::time::timeout(bound(), rx.wait_for(Option::is_some)).await;
    }
    let done = rx.borrow().clone();
    Ok(match done {
        Some(d) => json!({
            "run_id": id,
            "state": "finished",
            "command": d.gate.command,
            "exit_code": d.gate.exit_code,
            "passed": d.gate.passed(),
            "heavy": true,
            "error": d.gate.error,
            "output": d.output,
        }),
        None => json!({
            "run_id": id,
            "state": "running",
            "command": command,
            "started_at": started_at,
            "elapsed_s": crate::crew::now_s().saturating_sub(started_at),
            "next": format!(
                "the gate is still running and the server keeps it going, also after your turn ends: call gate_status with \
                 run_id {id} and wait true until its state is finished, then report its exit code. Do not call the work done \
                 on a gate that has not finished"
            ),
        }),
    })
}

/// Start the gate of `task_id` (a task of `crewmate_id`) and answer its run id. The run is registered, and the task's
/// review says it runs, before this returns.
fn start(hub: &Arc<Hub>, crewmate_id: &str, task_id: &str) -> Result<String, String> {
    let Some(entry) = hub
        .crew
        .devenv
        .entry(task_id)
        .filter(|e| e.crewmate_id == crewmate_id)
    else {
        return Err(format!(
            "gate: this task has no project profile ({}) to take a gate from",
            crate::crew::profile::PATH
        ));
    };
    let Some(gate) = entry.gate.clone() else {
        return Err(format!(
            "gate: the project profile ({}) names no gate command",
            crate::crew::profile::PATH
        ));
    };
    let name = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map(|c| c.name)
        .unwrap_or_default();
    let label = format!("crew {name} {task_id}");
    let (program, args) = command_line(&gate, &label);
    let mut cmd = Cmd::new(&program, &entry.work);
    cmd.args(args);
    // What the task's own commands run with: the crewmate's secrets and the task's port offset.
    for (k, v) in hub.crew.store.secret_env(crewmate_id) {
        cmd.env(k, v);
    }
    for (k, v) in hub.crew.devenv.env(task_id) {
        cmd.env(k, v);
    }
    // A gate is a heavy job of the task: bounded like the agent's own (#710).
    let wall_minutes = hub
        .crew
        .store
        .task(crewmate_id, task_id)
        .and_then(|t| t.run.budget.and_then(|b| b.wall_minutes));
    let (hold_minutes, deadline) =
        crate::crew::resources::heavy_bounds(hub, crewmate_id, task_id, wall_minutes);
    for (k, v) in crate::crew::resources::heavy_vars(hold_minutes, deadline) {
        cmd.env(k, v);
    }
    let bound = Bound {
        hold_minutes,
        deadline,
    };
    let stopped = Arc::new(Mutex::new(None));
    let id = format!(
        "g-{}",
        atlas_core::sys::random_hex(6).map_err(|e| format!("gate: {e}"))?
    );
    // The run's own handle: the turn's ends with the turn, and the run must not.
    let cancel = TurnCancel::new();
    let started_at = crate::crew::now_s();
    let (tx, rx) = watch::channel(None);
    hub.crew
        .devenv
        .set_gate_run(hub, task_id, ReviewGate::running(gate.clone(), started_at));
    hub.crew.gates.insert(
        id.clone(),
        Run {
            n: 0,
            crewmate_id: crewmate_id.to_string(),
            task_id: task_id.to_string(),
            command: gate.clone(),
            label,
            started_at,
            stopped: stopped.clone(),
            cancel: cancel.clone(),
            done: rx,
        },
    );
    let (hub, crewmate_id, task_id, run_id) = (
        hub.clone(),
        crewmate_id.to_string(),
        task_id.to_string(),
        id.clone(),
    );
    tokio::spawn(async move {
        let out = output(&Ctx::of(&hub, &crewmate_id).exec(), cmd, &cancel, "gate").await;
        let now = crate::crew::now_s();
        // Stopped at a limit: what the guard saw, else what the exit code and the clock say.
        let limit = stopped.lock().take().or_else(|| {
            out.as_ref()
                .ok()
                .and_then(|o| bound.hit(o.code, started_at, now))
        });
        let mut done = conclude(&gate, out, now, limit, bound);
        // The whole output stays in hostd's store; the agent is told the end of it and where the rest is.
        let dir = hub.crew.store.crewmate_dir(&crewmate_id).join("gates");
        if let Some(path) = write_log(&dir, &run_id, &done.full) {
            let path = path.to_string_lossy().into_owned();
            done.output = format!("{}\n[full output: {path}]", done.output);
            done.gate.log = Some(path);
        }
        done.full = String::new();
        // Recorded before anyone waiting is told: a `gate_status` that says finished finds the audit line and the review.
        finish(&hub, &crewmate_id, &task_id, &run_id, &done.gate);
        let _ = tx.send(Some(done));
    });
    Ok(id)
}

/// A run ended: the task's entry, the audit (`gate_run`) and the review of the task, whether it ended meanwhile or not.
fn finish(hub: &Hub, crewmate_id: &str, task_id: &str, run_id: &str, gate: &ReviewGate) {
    hub.crew.devenv.set_gate_run(hub, task_id, gate.clone());
    hub.crew.audit.record(
        Some(crewmate_id),
        "gate_run",
        json!({
            "task_id": task_id,
            "run_id": run_id,
            "command": gate.command,
            "exit_code": gate.exit_code,
            "heavy": true,
            "error": gate.error,
            "log": gate.log,
        }),
    );
    fill_review(hub, crewmate_id, task_id, gate);
}

/// Put `gate` on the review of the stored task when that review says its gate runs, and tell the clients.
fn fill_review(hub: &Hub, crewmate_id: &str, task_id: &str, gate: &ReviewGate) {
    let waits = |t: &crate::crew::store::Task| {
        t.review
            .as_ref()
            .and_then(|r| r.gate.as_ref())
            .is_some_and(|g| g.running)
    };
    if !hub
        .crew
        .store
        .task(crewmate_id, task_id)
        .is_some_and(|t| waits(&t))
    {
        return;
    }
    let stored = hub.crew.store.update_task(crewmate_id, task_id, |t| {
        match t
            .review
            .as_mut()
            .filter(|r| r.gate.as_ref().is_some_and(|g| g.running))
        {
            Some(review) => {
                review.gate = Some(gate.clone());
                Ok(true)
            }
            None => Ok(false),
        }
    });
    if let Ok(Some((task, true))) = stored {
        hub.broadcast_task(crewmate_id, &task);
    }
}

impl Runs {
    /// The result of the gate when the runner's copy of `task` says that gate runs and the run has ended.
    fn ended_gate_of(&self, task: &crate::crew::store::Task) -> Option<ReviewGate> {
        let waits = task
            .review
            .as_ref()
            .and_then(|r| r.gate.as_ref())
            .is_some_and(|g| g.running);
        if waits {
            self.finished_for(&task.id)
        } else {
            None
        }
    }

    /// `task` as clients should hear it: the runner's copy, with the result of a gate that ended after the review was
    /// built.
    fn reconciled(&self, task: &crate::crew::store::Task) -> Option<crate::crew::store::Task> {
        let gate = self.ended_gate_of(task)?;
        let mut fixed = task.clone();
        fixed.review.as_mut()?.gate = Some(gate);
        Some(fixed)
    }
}

/// The runner stored `task` with a review whose gate runs: when that run ended before this store, the result is put
/// on it now (the run's own [`fill_review`] found no review to fill yet).
pub(crate) fn reconcile(hub: &Hub, crewmate_id: &str, task: &crate::crew::store::Task) {
    if let Some(gate) = hub.crew.gates.ended_gate_of(task) {
        fill_review(hub, crewmate_id, &task.id, &gate);
    }
}

/// `task` as clients should hear it: the runner's copy, with the result of a gate that ended after the review was built.
pub(crate) fn reconciled(
    hub: &Hub,
    task: &crate::crew::store::Task,
) -> Option<crate::crew::store::Task> {
    hub.crew.gates.reconciled(task)
}

/// Whether a run of the gate of `task_id` has not ended.
pub(crate) fn running(hub: &Hub, task_id: &str) -> bool {
    hub.crew.gates.running_of(task_id).is_some()
}

/// Wait until the runs of `task_id` have ended. The crewmate's worker calls it after the task ended and before the work
/// tree is released: a gate checks the tree it started in, and the next task of the crewmate must not change it.
pub(crate) async fn settle(hub: &Hub, task_id: &str) {
    loop {
        let rx = {
            let all = hub.crew.gates.all.lock();
            all.values()
                .find(|r| r.task_id == task_id && r.running())
                .map(|r| r.done.clone())
        };
        let Some(mut rx) = rx else { return };
        if rx.wait_for(Option::is_some).await.is_err() {
            return;
        }
    }
}

/// Start of hostd: a review that still says its gate runs belongs to a hostd that stopped, and nothing will ever finish
/// it. It becomes a failed run that says so.
pub(crate) fn recover(hub: &Hub) {
    let store = &hub.crew.store;
    for dir in store.list_crewmate_dirs() {
        let Some(id) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        for task in store.read_tasks(&id, 100) {
            let Some(g) = task
                .review
                .as_ref()
                .and_then(|r| r.gate.as_ref())
                .filter(|g| g.running)
            else {
                continue;
            };
            let gate = ReviewGate::failed(
                g.command.clone(),
                None,
                "hostd restarted before the gate ended".to_string(),
                crate::crew::now_s(),
            );
            fill_review(hub, &id, &task.id, &gate);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The queue is what keeps five gates from starting at once: the gate tool always goes through it.
    #[test]
    fn a_gate_goes_through_the_heavy_queue_once() {
        let (_, args) = command_line("bun run check", "crew x");
        assert_eq!(
            args,
            [
                "run",
                "--heavy",
                "--label",
                "crew x",
                "--",
                "sh",
                "-c",
                "bun run check"
            ]
        );
    }

    #[test]
    fn the_output_the_agent_reads_is_the_end_of_it() {
        let text = format!("{}é{}", "x".repeat(TAIL), "FAILED");
        let t = tail(&text);
        assert!(t.ends_with("FAILED") && t.len() <= TAIL + 1, "{}", t.len());
    }

    fn out(code: Option<i32>, oom: Option<crate::crew::spawn::cgroup::Oom>) -> Output {
        Output {
            code,
            stdout: "building\n".into(),
            stderr: String::new(),
            oom,
        }
    }

    // #992: the kernel killed the gate for memory. The review and the audit say the gate ran out of memory and under
    // which cap; they never say the agent did, and the run is not a pass whatever exit code the dead process had.
    #[test]
    fn a_gate_the_kernel_killed_for_memory_says_so_and_never_passes() {
        use crate::crew::spawn::cgroup::{CapSource, Oom};
        let oom = Oom {
            cap: 5 << 30,
            source: CapSource::Heavy,
            shared: false,
        };
        let d = conclude(
            "cargo clippy",
            Ok(out(Some(137), Some(oom))),
            7,
            None,
            Bound::default(),
        );
        assert_eq!(
            d.gate.error.as_deref(),
            Some("the gate ran out of memory (cap 5 GiB); raise heavy_memory_max")
        );
        assert!(!d.gate.passed());
        assert_eq!(
            (d.gate.exit_code, d.gate.ran_at, d.gate.running),
            (Some(137), 7, false)
        );
        // Even a kill that left exit 0 (an `sh -c` that swallowed it) is no pass.
        assert!(
            !conclude("x", Ok(out(Some(0), Some(oom))), 7, None, Bound::default())
                .gate
                .passed()
        );
    }

    #[test]
    fn a_run_that_could_not_start_or_was_cancelled_is_a_failed_run_with_its_reason() {
        let d = conclude(
            "x",
            Err("gate: cancelled".into()),
            9,
            None,
            Bound::default(),
        );
        assert_eq!(d.gate.error.as_deref(), Some("gate: cancelled"));
        assert!(d.gate.ran && !d.gate.passed() && d.gate.exit_code.is_none());
        assert!(
            conclude("x", Ok(out(Some(0), None)), 9, None, Bound::default())
                .gate
                .passed()
        );
        assert!(
            !conclude("x", Ok(out(Some(3), None)), 9, None, Bound::default())
                .gate
                .passed()
        );
        assert!(
            !conclude("x", Ok(out(None, None)), 9, None, Bound::default())
                .gate
                .passed()
        );
    }

    // #710: a gate is a heavy job of its task and ends at the same limits as the agent's own. What the review and the audit
    // say is that it was stopped, and by which limit, never only an exit code; a gate that exits 124 by itself before either
    // limit, and any other code, is an ordinary run.
    #[test]
    fn a_gate_that_ends_at_its_hold_or_its_tasks_time_is_a_stopped_run_never_a_plain_exit_code() {
        let limit = atlas_core::heavy::EXIT_LIMIT;
        let bound = Bound {
            hold_minutes: Some(60),
            deadline: Some(10_000),
        };
        assert_eq!(bound.hit(Some(limit), 100, 100 + 3600), Some(Limit::Hold));
        assert_eq!(bound.hit(Some(limit), 100, 100 + 3599), None);
        // The task's time ended: that is the limit that ended it, though the hold passed too.
        assert_eq!(bound.hit(Some(limit), 100, 10_000), Some(Limit::Deadline));
        // `atlas run --heavy` answers 124 only for its limits; a SIGTERM's 143 is the guard's, told by its mark.
        assert_eq!(bound.hit(Some(143), 100, 100 + 7200), None);
        assert_eq!(bound.hit(None, 100, 100 + 7200), None);
        assert_eq!(Bound::default().hit(Some(limit), 0, 1 << 40), None);

        let held = conclude(
            "cargo test",
            Ok(out(Some(limit), None)),
            4000,
            Some(Limit::Hold),
            bound,
        );
        assert_eq!(
            held.gate.error.as_deref(),
            Some(
                "the gate was stopped: it held its slot of the heavy queue for 60 minutes (heavy_hold_minutes); raise \
                 heavy_hold_minutes if the gate needs longer"
            )
        );
        assert!(!held.gate.passed());
        assert_eq!(held.gate.exit_code, Some(limit));
        // A stop that left exit 0 (a gate that trapped the signal) is no pass either.
        let trapped = conclude("x", Ok(out(Some(0), None)), 1, Some(Limit::Deadline), bound);
        assert!(!trapped.gate.passed());
        assert_eq!(
            trapped.gate.error.as_deref(),
            Some("the gate was stopped: the task ran out of its time (wall_minutes_per_task)")
        );
        // Memory outranks: a kernel kill under the heavy budget is said as the gate's out-of-memory, whatever else.
        let oom = crate::crew::spawn::cgroup::Oom {
            cap: 5 << 30,
            source: crate::crew::spawn::cgroup::CapSource::Heavy,
            shared: false,
        };
        let d = conclude(
            "x",
            Ok(out(Some(137), Some(oom))),
            1,
            Some(Limit::Hold),
            bound,
        );
        assert!(
            d.gate
                .error
                .as_deref()
                .unwrap()
                .contains("ran out of memory"),
            "{:?}",
            d.gate.error
        );
    }

    // The guard finds the run of a holder by the label of its job and the crewmate; another crewmate's job of the same
    // label, a run that ended and a holder with no label are not it.
    #[cfg(unix)]
    #[test]
    fn the_guard_marks_only_the_running_gate_of_the_holders_crewmate_and_label() {
        let runs = Runs::default();
        let (mine, _tx_a) = run_of("t1", 0, None);
        let stopped = mine.stopped.clone();
        let (ended, _tx_b) = run_of("t2", 0, Some(ReviewGate::run("x".into(), Some(0), 1, true)));
        runs.insert("g-1".into(), mine);
        runs.insert("g-2".into(), ended);
        assert_eq!(runs.note_stopped("c", None, Limit::Hold), None);
        assert_eq!(
            runs.note_stopped("other", Some("crew c t1"), Limit::Hold),
            None
        );
        assert_eq!(runs.note_stopped("c", Some("crew c t2"), Limit::Hold), None);
        assert_eq!(*stopped.lock(), None);
        assert_eq!(
            runs.note_stopped("c", Some("crew c t1"), Limit::Hold)
                .as_deref(),
            Some("t1")
        );
        assert_eq!(*stopped.lock(), Some(Limit::Hold));
    }

    /// A run of `task` that ended with `gate` (`None`: it goes on), as the registry holds it.
    fn run_of(task: &str, n: u64, gate: Option<ReviewGate>) -> (Run, watch::Sender<Option<Done>>) {
        let (tx, rx) = watch::channel(gate.map(|gate| Done {
            gate,
            output: String::new(),
            full: String::new(),
        }));
        let run = Run {
            n,
            crewmate_id: "c".into(),
            task_id: task.into(),
            command: "x".into(),
            label: format!("crew c {task}"),
            started_at: crate::crew::now_s(),
            stopped: Arc::default(),
            cancel: TurnCancel::new(),
            done: rx,
        };
        (run, tx)
    }

    fn task_saying(task: &str, gate: ReviewGate) -> crate::crew::store::Task {
        let mut t = crate::crew::store::Task::new("test", "work");
        t.id = task.into();
        t.review = Some(crate::crew::store::review::Review {
            gate: Some(gate),
            ..Default::default()
        });
        t
    }

    // The race `reconcile` exists for: the runner built the review while the gate ran, and the run ended before the task was
    // recorded. What clients hear and what is stored is the run's result, never "running" for ever; a task whose review
    // does not say its gate runs, or whose latest run still goes on, is left as it is.
    #[test]
    fn a_review_that_says_running_gets_the_result_of_a_run_that_ended() {
        let runs = Runs::default();
        let passed = ReviewGate::run("x".into(), Some(0), 5, true);
        let (ended, _tx_a) = run_of("t1", 0, Some(passed.clone()));
        runs.insert("g-a".into(), ended);
        let waiting = task_saying("t1", ReviewGate::running("x".into(), 1));
        let fixed = runs.reconciled(&waiting).expect("the run ended");
        assert_eq!(fixed.review.unwrap().gate, Some(passed));
        // The review of a gate that is not running is not touched, nor is another task's.
        assert!(
            runs.reconciled(&task_saying(
                "t1",
                ReviewGate::run("x".into(), Some(1), 2, true)
            ))
            .is_none()
        );
        assert!(
            runs.reconciled(&task_saying("t2", ReviewGate::running("x".into(), 1)))
                .is_none()
        );
        // A newer run that goes on is the task's gate now: the old result is not put over it.
        let (going, _tx_b) = run_of("t1", 0, None);
        runs.insert("g-b".into(), going);
        assert!(runs.reconciled(&waiting).is_none());
        assert_eq!(runs.running_of("t1").as_deref(), Some("g-b"));
        assert_eq!(runs.latest_of("t1").as_deref(), Some("g-b"));
    }

    // A task that is cancelled ends its gate; one that only finished does not. A run whose sender went away without a
    // result (its task panicked) is not "running": `settle` would wait on it for ever.
    #[tokio::test]
    async fn cancelling_a_task_fires_the_handle_of_its_running_runs_only() {
        let runs = Runs::default();
        let (mine, _tx_a) = run_of("t1", 0, None);
        let mine_cancel = mine.cancel.clone();
        let (other, _tx_b) = run_of("t2", 0, None);
        let other_cancel = other.cancel.clone();
        let (ended, _tx_c) = run_of("t1", 0, Some(ReviewGate::run("x".into(), Some(0), 1, true)));
        let ended_cancel = ended.cancel.clone();
        runs.insert("g-1".into(), mine);
        runs.insert("g-2".into(), other);
        runs.insert("g-3".into(), ended);
        runs.cancel_task("t1");
        tokio::time::timeout(Duration::from_secs(5), mine_cancel.fired())
            .await
            .expect("the running run of the task is cancelled");
        assert!(
            tokio::time::timeout(Duration::from_millis(100), other_cancel.fired())
                .await
                .is_err(),
            "another task's run is not"
        );
        assert!(
            tokio::time::timeout(Duration::from_millis(100), ended_cancel.fired())
                .await
                .is_err(),
            "nor is one that ended"
        );
        let (orphan, tx) = run_of("t3", 0, None);
        runs.insert("g-4".into(), orphan);
        drop(tx);
        assert!(runs.running_of("t3").is_none());
    }

    // #992: the failing line of a long gate is far above the 6000 characters the agent is told. It is in the log hostd keeps,
    // and the log is named in what the agent reads.
    #[test]
    fn a_failing_line_outside_the_tail_is_in_the_stored_log() {
        let text = format!(
            "error: test failed: a_wrong_sudo_password\nassertion `left == right` failed\n{}ok\n",
            "line of passing output\n".repeat(2000)
        );
        assert!(
            !tail(&text).contains("a_wrong_sudo_password"),
            "the tail must not reach it"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = write_log(&dir.path().join("gates"), "g-1", &text).expect("a log");
        let kept = std::fs::read_to_string(&path).unwrap();
        assert_eq!(kept, text, "a run that fits is kept whole");
        assert!(kept.contains("error: test failed: a_wrong_sudo_password"));
        assert!(
            write_log(&dir.path().join("gates"), "g-2", "").is_none(),
            "no output, no log"
        );
    }

    #[test]
    fn a_log_past_its_bound_keeps_the_head_and_the_tail_and_says_what_it_left_out() {
        let text = format!(
            "FIRST failure\n{}LAST summary\n",
            "x".repeat(LOG_HEAD + LOG_TAIL + 5000)
        );
        let kept = bounded(&text);
        assert!(kept.len() < LOG_HEAD + LOG_TAIL + 200, "{}", kept.len());
        assert!(kept.starts_with("FIRST failure") && kept.ends_with("LAST summary\n"));
        assert!(kept.contains("bytes of the output left out here"));
        // A cut inside a multi-byte character still gives valid text.
        let wide = "é".repeat((LOG_HEAD + LOG_TAIL) / 2 + 7);
        assert!(bounded(&wide).contains("left out"));
    }

    #[test]
    fn only_the_newest_logs_of_a_crewmate_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..LOG_KEEP + 5 {
            write_log(dir.path(), &format!("g-{i:03}"), "out").unwrap();
            std::thread::sleep(Duration::from_millis(15));
        }
        let mut names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.len(), LOG_KEEP);
        assert_eq!(names[0], "g-005.log");
        assert_eq!(names.last().unwrap(), &format!("g-{:03}.log", LOG_KEEP + 4));
    }
}
