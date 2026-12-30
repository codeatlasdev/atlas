//! How a task ends: waiting for the agent's status or exit, then recording the result, telling the
//! clients (push events, Telegram, phone notifications).

use std::sync::Arc;
use std::time::Duration;

use super::TASK_TIMEOUT;
use super::action::visible_reply;
use super::reporting;
use crate::crew::now_s;
use crate::crew::store::{CrewStore, Crewmate, Outcome, Step, Task, TaskState};
use crate::pty::Session;
use crate::server::Hub;

/// The agent's own title for what it is doing, fit for the live card. omp first titles a session with the start of
/// our instructions ("You are carlos. …") and decorates real titles with an emoji ("🏪 STORE: …"); neither belongs on
/// the card.
pub(super) fn clean_title(raw: &str) -> Option<String> {
    let t = raw
        .trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim();
    (!t.is_empty() && !t.starts_with("You are ")).then(|| t.to_string())
}

/// Steps kept on one task: the first ones; the audit keeps every call.
pub(super) const MAX_STEPS: usize = 50;

/// The first string of a tool's input: what a step names. An input too large for an event is not in it (`null`): no target.
fn step_target(tool_input: &serde_json::Value) -> Option<&str> {
    tool_input
        .as_object()
        .and_then(|m| m.values().find_map(|v| v.as_str()))
}

/// A tool call as the task's step list shows it: the tool and the first string of its input (a command, a
/// path), cut at 80 characters, under the task's title. A terminal agent's hook and a headless engine's own
/// output both become steps through this, so the two read the same.
pub(super) fn tool_step(
    hub: &Hub,
    crewmate_id: &str,
    tool_name: &str,
    tool_input: &serde_json::Value,
    group: Option<String>,
) -> Step {
    // What the chat, the phone and Telegram show: a leased value the command carried never reaches them. Scrubbed whole,
    // then cut: a value that crossed the cut would no longer match, and its first characters would be shown.
    let target = step_target(tool_input).map(|s| {
        hub.crew
            .audit
            .scrubbed_full(crewmate_id, s)
            .chars()
            .take(80)
            .collect::<String>()
    });
    let text = match target {
        Some(t) => format!("{tool_name} {t}"),
        None => tool_name.to_string(),
    };
    Step {
        ts: now_s(),
        text,
        group,
    }
}

/// Add `text` as the next step of `task` (at most [`MAX_STEPS`]) and store and tell it (`store_step`).
pub(super) fn push_step(hub: &Hub, crewmate_id: &str, task: &mut Task, text: &str) {
    if task.steps.len() >= MAX_STEPS {
        return;
    }
    let step = Step {
        ts: now_s(),
        text: text.to_string(),
        group: None,
    };
    task.steps.push(step.clone());
    store_step(hub, crewmate_id, task, &step);
}

/// Record `step`, the one just pushed on `task.steps`, and tell the clients (`crewmate_task`), so the
/// working line shows the latest step while it runs. Stored as the step alone: the whole task again for each
/// of 50 steps was 50 copies of its prompt. A task with no record yet is stored whole.
pub(crate) fn store_step(hub: &Hub, crewmate_id: &str, task: &Task, step: &Step) {
    if hub
        .crew
        .store
        .append_step(crewmate_id, &task.id, step)
        .is_err()
    {
        let _ = persist(hub, crewmate_id, task);
    }
    broadcast_task(hub, crewmate_id, task);
}

/// Poll agent status events and pty exit to determine the task outcome. `agent_rx` must be
/// subscribed before the agent was spawned. `engine` is the agent's engine: a run that stays silent is looked at
/// (`watchdog`): on its sign-in screen the task fails as `crew.engine.needs_signin`.
pub(super) async fn wait_for_outcome(
    hub: &Hub,
    mut agent_rx: tokio::sync::broadcast::Receiver<serde_json::Value>,
    session: &Arc<Session>,
    pane_key: &str,
    crewmate_id: &str,
    engine: &str,
    task: &mut Task,
) -> (Result<String, String>, Vec<Step>) {
    let deadline = tokio::time::sleep(TASK_TIMEOUT);
    tokio::pin!(deadline);
    let mut watch = super::watchdog::Watch::new();
    // Steps from before a restart ("the server restarted") stay above the run's own.
    let mut steps: Vec<Step> = task.steps.clone();

    loop {
        tokio::select! {
            biased;
            _ = &mut deadline => {
                session.kill().await;
                return (Err("timed out after 2 h".to_string()), steps);
            }
            ev = agent_rx.recv() => {
                if let Ok(v) = &ev
                    && v["pane_key"].as_str() == Some(pane_key)
                {
                    watch.touch();
                }
                match ev {
                    Ok(v) if v["ev"] == "agent_status"
                        && v["pane_key"].as_str() == Some(pane_key) =>
                    {
                        // The task the agent set itself ("DANFE: Add DANFE and XML download to portal"), shown on
                        // the live card so the user sees what it is doing, not just "Working".
                        if let Some(title) = v["status"]["title"].as_str().and_then(clean_title)
                            && task.title.as_deref() != Some(title.as_str())
                        {
                            task.title = Some(title);
                            let _ = persist(hub, crewmate_id, task);
                            broadcast_task(hub, crewmate_id, task);
                        }
                        let state = v["status"]["state"].as_str().unwrap_or("");
                        if state == "done" {
                            let result = v["status"]["last_message"]
                                .as_str()
                                .unwrap_or("")
                                .to_string();
                            session.kill().await;
                            return (Ok(result), steps);
                        }
                    }
                    Ok(v) if v["ev"] == "agent_step"
                        && v["pane_key"].as_str() == Some(pane_key) =>
                    {
                        if steps.len() < MAX_STEPS {
                            let step = tool_step(
                                hub,
                                crewmate_id,
                                v["tool_name"].as_str().unwrap_or("?"),
                                &v["tool_input"],
                                task.title.clone(),
                            );
                            steps.push(step.clone());
                            task.steps = steps.clone();
                            store_step(hub, crewmate_id, task, &step);
                            reporting::progress(hub, &task.id, &steps).await;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        return (Err("agent hub closed".to_string()), steps);
                    }
                    // Other panes' events overflowed the channel: this pane's `done` may be among the
                    // dropped ones, and its exit would then fail the task. The stored status is current.
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        if let Some(st) = hub.agents.status_of(pane_key)
                            && st.state == crate::agents::State::Done
                        {
                            session.kill().await;
                            return (Ok(st.last_message.unwrap_or_default()), steps);
                        }
                    }
                    _ => {}
                }
            }
            _ = tokio::time::sleep(Duration::from_millis(250)) => {
                let quiet = watch.poll();
                if quiet.look
                    && session.exited().is_none()
                    && crate::crew::engine_login::on_login_screen(engine, &session.read_text(40))
                {
                    let why = crate::crew::engine_login::note_login_screen(hub, crewmate_id, engine);
                    task.error_code = Some(crate::crew::engine_login::NEEDS_SIGNIN.to_string());
                    session.kill().await;
                    return (Err(why), steps);
                }
                #[cfg(test)]
                if let Some(look) = super::testing::TEST_BEFORE_EXIT_CHECK.get() {
                    look(&|| session.exited().is_some());
                }
                if let Some(code) = session.exited() {
                    // The hook that reports the end is answered only after its event is sent: an agent that has exited
                    // since the look at the channel above may have its `done` queued there, which is read before the
                    // exit is the verdict.
                    if !agent_rx.is_empty() {
                        continue;
                    }
                    // Said in words: an OOM kill is a bare "exit 137" otherwise, and the owner
                    // needs to know which setting to raise (#296).
                    let s = session.clone();
                    let oom = tokio::task::spawn_blocking(move || s.oom())
                        .await
                        .ok()
                        .flatten();
                    if let Some(oom) = oom {
                        return (Err(crate::crew::spawn::cgroup::oom_reason(oom)), steps);
                    }
                    return (Err(format!(
                        "agent exited (code {})",
                        code.map_or_else(|| "?".to_string(), |c| c.to_string())
                    )), steps);
                }
            }
        }
    }
}

/// Audit a task's lifecycle step (`task_queued`, `task_started`, `task_finished`): the task's source and a
/// prompt excerpt when it enters, its end state and error when it leaves.
pub(super) fn audit_task(hub: &Hub, crewmate_id: &str, kind: &str, task: &Task) {
    let mut f = serde_json::json!({"task_id": task.id, "source": task.source});
    // The member who made the task, on a server with members.
    if let Some(creator) = &task.creator {
        f["actor"] = creator.to_value();
    }
    match kind {
        "task_finished" => {
            f["state"] = serde_json::json!(task.state);
            f["error"] = serde_json::json!(task.error);
            if let Some(outcome) = task.outcome {
                f["outcome"] = serde_json::json!(outcome);
            }
        }
        _ => f["prompt"] = serde_json::json!(task.prompt),
    }
    hub.crew.audit.record(Some(crewmate_id), kind, f);
    // A task a stranger's text led to marks its crewmate's writes. The end is not handled here: this is called inside the
    // task log's lock on a cancel (`runner::cancel_with`), and clearing the mark reads that log (`taint::task_ended`).
    if kind == "task_started" {
        crate::crew::knowledge::taint::task_started(hub, crewmate_id, task);
    }
    // The memory a task changes is traced to it: compared with what hostd last saw, at its start and its end.
    match kind {
        "task_started" => hub.crew.audit.memory_baseline(crewmate_id),
        "task_finished" => hub.crew.audit.memory_after_task(
            crewmate_id,
            &task.id,
            &hub.crew.runners.running_tasks(crewmate_id),
        ),
        _ => {}
    }
}

pub(crate) fn finish_task(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    outcome: Result<String, String>,
    steps: Vec<Step>,
) {
    // A hostd that handed over ends no task, whatever the outcome (an `Ok` that was in its gate or its summary when the successor
    // took over included): nothing is written and nothing is announced (no comment, notification, audit line or chained task), the
    // successor resumes the task and its run is the only completion (`handoff`).
    if hub.crew.handoff.is_over() {
        return;
    }
    #[cfg(unix)]
    super::takeup::settle(hub, &crewmate.id, task);
    task.finished_at = Some(now_s());
    // Every ending lands here: the commands of this run are no evidence for any other. What they created on GitHub
    // is kept first (`crew::created`): the tape is the only place that says so.
    crate::crew::created::note(hub, &crewmate.id, &task.id);
    // A push refused for lack of the workflow permission is said in the result, with what allows it.
    let refused = crate::crew::github::workflows::note(hub, &crewmate.id, &task.id);
    let outcome = match refused {
        Some(note) => outcome
            .map(|r| format!("{r}\n\n{note}"))
            .map_err(|e| format!("{e}\n\n{note}")),
        None => outcome,
    };
    hub.crew.tape.forget(&task.id);
    hub.crew.journal.forget(&task.id);
    // Its leases end with it (`crew::secrets`): a read after this is a new one, decided and audited again.
    hub.crew.secrets.end_task(&task.id);
    // Its hook token ends with it (`crew::task_hooks`): what it left running is refused from here on.
    hub.crew
        .task_hooks
        .revoke(&hub.crew.store, &crewmate.id, &task.id);
    // Its grants end with it: the next task asks again.
    hub.crew
        .approvals
        .forget(&crate::crew::pane::key(&crewmate.id, &task.id));
    // A caller with no steps of its own (a conversational turn) keeps the ones the task has.
    if !steps.is_empty() {
        task.steps = steps;
    }
    // Set when `wall_minutes_per_task` ended the agent (`budget::wall`); the run time of a task is not kept past its end.
    let wall_stop = hub.crew.budget.take_wall_stop(&task.id);
    hub.crew.budget.forget_spent(&task.id);
    // A cancel (or a pause) records `cancelled` in the store and then ends the agent, so the run that
    // reaches here holds a copy of the task that still says `running`. The store's word wins, with its
    // reason: otherwise the agent's death overwrote it as `failed` (#324) and Telegram and GitHub
    // heard "failed" for a task the owner stopped.
    if let Some(stored) = cancelled_in_store(hub, &crewmate.id, &task.id) {
        task.state = TaskState::Cancelled;
        task.error = stored.error;
        task.error_code = stored.error_code;
        task.ended_because = stored.ended_because;
    } else {
        match outcome {
            Ok(result) => {
                task.state = TaskState::Done;
                // Every path ends here, so the machine line never reaches what people read (desktop, phone, Telegram),
                // and neither does a secret the agent printed (exact values: `Audit::scrubbed_full`).
                let result = hub.crew.audit.scrubbed_full(&crewmate.id, &result);
                task.result = Some(visible_reply(&result));
                // Without a `spoken:` line of the agent's own, a client reads the first sentences.
                if task.spoken.is_empty() {
                    task.spoken =
                        super::spoken::first_sentences(task.result.as_deref().unwrap_or_default());
                }
            }
            Err(e) => {
                // Don't overwrite Cancelled state.
                if task.state != TaskState::Cancelled {
                    task.state = TaskState::Failed;
                    // The wall limit killed the agent: the ending says so, not "cancelled" or "exited".
                    let e = match wall_stop {
                        Some(minutes) => {
                            task.error_code = Some(crate::crew::budget::CODE_WALL_TIME.to_string());
                            crate::crew::budget::wall::message(hub, minutes)
                        }
                        None => {
                            // Every engine and terminal run ends its hard limit with these words; a client says its own.
                            if task.error_code.is_none() && e.ends_with("timed out after 2 h") {
                                task.error_code =
                                    Some(crate::crew::engine::codes::TIMEOUT.to_string());
                            }
                            // A kernel kill of a crewmate that runs several tasks at once is not known to be this
                            // task's: the report says so and names the others (`cgroup::oom_reason`).
                            let others: Vec<String> = hub
                                .crew
                                .runners
                                .0
                                .lock()
                                .get(&crewmate.id)
                                .map(|r| {
                                    r.running
                                        .iter()
                                        .filter(|t| **t != task.id)
                                        .cloned()
                                        .collect()
                                })
                                .unwrap_or_default();
                            crate::crew::spawn::cgroup::with_concurrent_tasks(e, &others)
                        }
                    };
                    let e = hub.crew.audit.scrubbed_full(&crewmate.id, &e);
                    // The engine saying its sign-in is gone flips it to needs_signin (`engine_login`), so the
                    // phone's settings row and the action card offer "Sign in here" before the next task.
                    let engine = crewmate
                        .engine
                        .as_ref()
                        .map_or(crewmate.agent.as_str(), |e| e.kind.as_str());
                    super::super::engine_login::note_task_failure(
                        hub,
                        &crewmate.id,
                        engine,
                        super::accounts::current(task),
                        &e,
                    );
                    task.error = Some(e);
                }
            }
        }
    }
    // The agent's quiet ending counts only for a task that is `done` and an automation that said it may be quiet
    // (`quiet_ok`): from any other it is just the end of a task, announced like the others.
    if task.outcome == Some(Outcome::Quiet)
        && !(task.state == TaskState::Done && quiet_allowed(hub, &crewmate.id, task))
    {
        task.outcome = None;
    }
    match task.state {
        TaskState::Failed => {
            let minutes = wall_stop;
            let ended = crate::crew::ended::of(hub, &crewmate.id, task, minutes);
            task.ended_because = Some(ended);
        }
        TaskState::Done => task.ended_because = None,
        _ => {}
    }
    hub.crew.refusals.forget(&task.id);
    audit_task(hub, &crewmate.id, "task_finished", task);
    crate::crew::knowledge::taint::task_ended(hub, &crewmate.id, &task.id);
    // The result is announced even when it cannot be stored: the clients and Telegram still hear it,
    // and `persist` logged why the log lacks it.
    let _ = persist(hub, &crewmate.id, task);
    broadcast_task(hub, &crewmate.id, task);
    // A task that came from GitHub tells its issue how it ended (done, failed or cancelled).
    reporting::finish(hub, task);

    // One path for every ending: the policy decides who hears it (a quiet end reaches nobody by default).
    if let Some(report) = crate::crew::notify::Report::outcome(&crewmate.id, &crewmate.name, task) {
        crate::crew::notify::notify(hub, report);
    }
}

/// Whether the automation that started `task` may end quietly (`quiet_ok`, as stored now).
fn quiet_allowed(hub: &Hub, crewmate_id: &str, task: &Task) -> bool {
    let Some(trigger_id) = task.trigger_id.as_deref() else {
        return false;
    };
    hub.crew.store.load_crewmate(crewmate_id).is_ok_and(|c| {
        c.triggers
            .iter()
            .any(|t| t.id == trigger_id && t.gate.quiet_ok)
    })
}

/// Append `task`'s current state to the crewmate's task log, keeping what hook routes recorded on the
/// stored task meanwhile (`CrewStore::append_runner_state`). A failure is never silent: it is logged
/// with the crewmate and task id (`atlas crew logs`) and returned as the message a failed task shows.
pub(super) fn persist(hub: &Hub, crewmate_id: &str, task: &Task) -> Result<(), String> {
    hub.crew
        .store
        .append_runner_state(crewmate_id, task)
        .map_err(|e| {
            let msg = format!(
                "cannot record task state to {}: {e}",
                hub.crew.store.tasks_path(crewmate_id).display()
            );
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {crewmate_id} task {}: {msg} (state {:?})",
                task.id, task.state
            );
            msg
        })?;
    // The review was built while a gate still ran, and that run may have ended before this record: its own update found no
    // review to fill. The result goes on the record now.
    crate::crew::devenv::gate::reconcile(hub, crewmate_id, task);
    Ok(())
}

/// Record that `task` is now running. When that cannot be stored the task fails with the error
/// (clients are told over the push event) and `false` is returned: the caller must stop, or not
/// start, the agent. Without this the task showed "running" with nothing behind it on disk.
pub(super) fn persist_running(hub: &Hub, crewmate_id: &str, task: &mut Task) -> bool {
    let stored = persist(hub, crewmate_id, task);
    if let Err(msg) = &stored {
        task.state = TaskState::Failed;
        task.error = Some(msg.clone());
        task.finished_at = Some(now_s());
        audit_task(hub, crewmate_id, "task_finished", task);
        crate::crew::knowledge::taint::task_ended(hub, crewmate_id, &task.id);
    } else {
        audit_task(hub, crewmate_id, "task_started", task);
    }
    broadcast_task(hub, crewmate_id, task);
    stored.is_ok()
}

/// Whether the user cancelled this task (a cancel records `Cancelled` in the store while a waiter sleeps).
pub(super) fn was_cancelled(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    cancelled_in_store(hub, crewmate_id, task_id).is_some()
}

/// The stored task when its last recorded state is `Cancelled` (the log's last line for an id wins).
fn cancelled_in_store(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<Task> {
    hub.crew
        .store
        .task(crewmate_id, task_id)
        .filter(|t| t.state == TaskState::Cancelled)
}

pub(super) fn broadcast_task(hub: &Hub, crewmate_id: &str, task: &Task) {
    // The runner's copy does not carry what the hook routes recorded since (the question the task waits on, what it waits
    // on): pushed as it is, a step during a wait said `phase running` and no question (#1340).
    let held = hub.crew.store.with_hook_fields(crewmate_id, task);
    let task = held.as_ref().unwrap_or(task);
    // The review of a task that ended while its gate ran says so; a gate that ended since is what clients hear.
    let fixed = crate::crew::devenv::gate::reconciled(hub, task);
    hub.broadcast_task(crewmate_id, fixed.as_ref().unwrap_or(task));
}

pub(super) fn update_task(
    hub: &Hub,
    store: &CrewStore,
    crewmate_id: &str,
    task_id: &str,
    f: impl FnOnce(&mut Task),
) {
    // Find the task in the store (last state).
    if let Some(mut t) = store.task(crewmate_id, task_id) {
        f(&mut t);
        if let Err(msg) = persist(hub, crewmate_id, &t) {
            t.error.get_or_insert(msg);
        }
        broadcast_task(hub, crewmate_id, &t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real titles from omp on the test ship: the first one is the start of our prompt, the next carries an emoji.
    #[test]
    fn live_card_title_drops_the_prompt_echo_and_the_emoji() {
        assert_eq!(clean_title("You are carlos. Something else"), None);
        assert_eq!(
            clean_title("🏪 STORE: Resumir propósito do apps/store").as_deref(),
            Some("STORE: Resumir propósito do apps/store")
        );
        assert_eq!(
            clean_title("DANFE: Add DANFE and XML download").as_deref(),
            Some("DANFE: Add DANFE and XML download")
        );
        assert_eq!(clean_title("  "), None);
    }
}
