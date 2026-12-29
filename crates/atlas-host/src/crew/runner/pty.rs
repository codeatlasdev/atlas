//! A task of a crewmate without an engine: the agent runs in a terminal (pane `crew:<id>:<task>`)
//! and reports through the hook endpoint; the runner watches its status and its exit.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::action::{
    answer_accepted, continuation_prompt, finish_unanswered, park_task, resolve_action,
    visible_reply,
};
use super::gate::{Gate, gate_success};
use super::outcome::{audit_task, broadcast_task, finish_task, persist, wait_for_outcome};
use super::prompt::{Prepared, load_agent_env, prepare_task};
use super::recover::recovered_wait;
use super::summary::maybe_summarize;
#[cfg(all(test, unix))]
use super::testing::TEST_PAUSE_BEFORE_REGISTER;
#[cfg(test)]
use super::testing::{
    TEST_AGENT_BIN, TEST_PAUSE_AFTER_SPAWN, TEST_PAUSE_BEFORE_SPAWN, TEST_PAUSE_BEFORE_START_PUSH,
};
use crate::crew::full_bypass::{self, Card};
use crate::crew::store::{Crewmate, Step, Task, TaskState};
use crate::crew::{now_s, pane, triggers};
use crate::paths;
use crate::protocol::{Mode, PtyCreate, Scope};
use crate::pty::Session;
use crate::server::Hub;

/// What a terminal agent is started with. An agent that can ask (claude, omp) never gets its bypass flags: hostd
/// decides each call through its hook (`crew::approval`) from the crewmate's mode, and the agent's own ask mode
/// is said explicitly (`ask_args`, `claude --permission-mode default`), so a user's settings file cannot widen it.
/// An agent that cannot ask (codex, opencode) gets its bypass flags only in `bypass`, for a task that is not a
/// stranger's text (`triggers::yolo_for`).
pub(crate) fn launch_argv(
    def: &atlas_core::agents::AgentDef,
    mode: crate::crew::store::Mode,
    task: &Task,
    prompt: &str,
) -> Vec<String> {
    let yolo = triggers::yolo_for(mode, task, def.can_ask);
    let mut argv = def.argv(yolo, Some(prompt));
    if !yolo {
        argv.splice(1..1, def.ask_args.iter().cloned());
    }
    argv
}

/// The outcome of a run that never started its agent, or whose agent the stop ended, because the daemon was stopping: not an end of the task, which stays
/// as it was stored (`running`) and is resumed by the next daemon (`runner::recover`).
const SHUTTING_DOWN: &str = "hostd is stopping";

fn stopped_by_shutdown(outcome: &Result<String, String>) -> bool {
    matches!(outcome, Err(e) if e == SHUTTING_DOWN)
}

/// `adopted`: the agent a live upgrade left running for this task (`handoff`). The run takes it up where it is: it is not
/// started again and the task is not prepared as a fresh start (its work tree is what the agent is working in).
pub(super) async fn run_one_pty(
    hub: &Hub,
    crewmate: &Crewmate,
    mut task: Task,
    adopted: Option<Arc<Session>>,
) {
    let pane_key = pane::key(&crewmate.id, &task.id);
    // A tree that is there is the agent's work in progress: prepared as a resumed task, which never resets it, and still
    // recorded as the run it is.
    let was_resumed = task.resumed;
    task.resumed |= adopted.is_some();
    let prepared = prepare_task(hub, crewmate, &mut task).await;
    task.resumed = was_resumed;
    let Some(Prepared {
        work_dir,
        prompt: full_prompt,
        ..
    }) = prepared
    else {
        if let Some(agent) = adopted {
            agent.kill().await;
        }
        return;
    };

    // The summarizer runs with the same agent env as the terminal agent.
    let agent_env = load_agent_env(&hub.dir, &crewmate.agent);

    // A refusal parked when hostd stopped is decided by the owner's answer, not by running again.
    if adopted.is_none()
        && let Some(hub_arc) = hub.crew.hub_arc()
        && super::gate::resume_refusal(&hub_arc, crewmate, &mut task).await
    {
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }

    // A task parked on an action when hostd stopped keeps waiting: the agent's last reply is the
    // `result` stored with the card, and the answer starts the next run as it would have before.
    let (outcome, steps) = if adopted.is_some() {
        run_pty_inner(
            hub,
            crewmate,
            &mut task,
            &full_prompt,
            &pane_key,
            &work_dir,
            adopted,
        )
        .await
    } else if recovered_wait(&task) {
        (Ok(task.result.clone().unwrap_or_default()), vec![])
    } else if super::uncertain::before_run(hub, crewmate, &mut task)
        .await
        .is_none()
    {
        // The calls a restart cut short were not answered (cancelled, or nobody came): the task has ended.
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    } else {
        run_pty_inner(
            hub,
            crewmate,
            &mut task,
            &full_prompt,
            &pane_key,
            &work_dir,
            None,
        )
        .await
    };
    if stopped_by_shutdown(&outcome) {
        return;
    }
    let rewaiting = recovered_wait(&task).then(|| task.action.clone()).flatten();
    let resumed_card = rewaiting.is_some();
    // Check for ATLAS_ACTION in a successful result (or the card the task was waiting on).
    if let Ok(result_text) = &outcome
        && let Some(action) =
            rewaiting.or_else(|| super::cards::parse(hub, crewmate, &task, result_text))
        && let Some(hub_arc) = hub.crew.hub_arc()
    {
        // Full bypass answers the agent's question at once (a card parked before it was switched on keeps waiting).
        let card = if resumed_card {
            Card::Park
        } else {
            full_bypass::answers_card(hub, crewmate, &task, &action)
        };
        let answered = match card {
            Card::Finish => {
                let said = visible_reply(result_text);
                finish_summarized(
                    hub,
                    crewmate,
                    &mut task,
                    Ok(said),
                    steps,
                    &agent_env,
                    &work_dir,
                )
                .await;
                triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
                return;
            }
            Card::Answer(automatic) => Some(automatic),
            Card::Park => {
                // Show what the agent said above the card while it waits (the card replaces the machine line).
                let shown = hub.crew.audit.scrubbed_full(&crewmate.id, result_text);
                task.result = Some(visible_reply(&shown)).filter(|s| !s.is_empty());
                park_task(hub, crewmate, &mut task, action.clone());
                let answer = resolve_action(&hub_arc, &crewmate.id, &task.id, &action).await;
                if let Some(a) = &answer {
                    answer_accepted(hub, crewmate, &mut task, &action, a);
                }
                answer
            }
        };
        match answered {
            Some(answer) => {
                let next = continuation_prompt(&full_prompt, result_text, &answer);
                let (outcome2, steps2) =
                    run_pty_inner(hub, crewmate, &mut task, &next, &pane_key, &work_dir, None)
                        .await;
                if stopped_by_shutdown(&outcome2) {
                    return;
                }
                finish_summarized(
                    hub, crewmate, &mut task, outcome2, steps2, &agent_env, &work_dir,
                )
                .await;
            }
            None => finish_unanswered(hub, crewmate, &mut task),
        }
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }
    finish_summarized(
        hub, crewmate, &mut task, outcome, steps, &agent_env, &work_dir,
    )
    .await;
    triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
}

/// Guard the work, shorten the reply when the crew allows it, then record the task's end.
async fn finish_summarized(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    outcome: Result<String, String>,
    steps: Vec<Step>,
    agent_env: &BTreeMap<String, String>,
    work_dir: &str,
) {
    // Whatever the agent printed, a leased value in it is `[secret:NAME]` before the guards, the summarizer, the spoken line
    // and the stored reply see it (`conversation::settle_reply` does the same for a headless turn).
    let scrub = |s: String| hub.crew.audit.scrubbed_full(&crewmate.id, &s);
    let outcome = outcome.map(scrub).map_err(scrub);
    // A run that failed or was cancelled still leaves a tree, a branch and maybe a pull request to look at (a run that
    // succeeded gets its review in the gate, before the guards).
    if outcome.is_err() {
        super::review::attach(hub, crewmate, task, work_dir).await;
    }
    let outcome = match (outcome, hub.crew.hub_arc()) {
        (Ok(result), Some(hub_arc)) => {
            match gate_success(&hub_arc, crewmate, task, result, work_dir).await {
                Gate::Finish(result) => Ok(result),
                Gate::Handled => return,
            }
        }
        (outcome, _) => outcome,
    };
    // Said before the reply is summarized (the summary has no machine line); `finish_task` decides whether it counts.
    if outcome
        .as_ref()
        .is_ok_and(|reply| super::action::is_quiet(reply))
    {
        task.outcome = Some(crate::crew::store::Outcome::Quiet);
    }
    task.spoken = match &outcome {
        Ok(reply) => super::spoken::agent_line(reply).unwrap_or_default(),
        Err(_) => String::new(),
    };
    let (final_outcome, reply_full, was_summarized) =
        maybe_summarize(hub, crewmate, &task.id, outcome, agent_env).await;
    task.reply_full = reply_full;
    task.summarized = was_summarized;
    finish_task(hub, crewmate, task, final_outcome, steps);
}

/// Wait for the agent a live upgrade left running for `task` (`handoff`): the same wait as a fresh run's, with nothing to start.
/// Its token and endpoint file came with it, so what it reports next is served as before.
async fn wait_adopted(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    pane_key: &str,
    session: Arc<Session>,
) -> (Result<String, String>, Vec<Step>) {
    // The agent runs, so it holds a slot like any other; it cannot wait for one (the task would show `queued`, and its hook calls
    // are refused then), so it takes one over the limit if need be.
    let _slot = super::slots::take_adopted(hub, &crewmate.id);
    let agent_rx = hub.agents.subscribe();
    let wall = crate::crew::budget::wall::guard(
        hub,
        &crewmate.id,
        &task.id,
        task.run.budget.as_ref().and_then(|b| b.wall_minutes),
    );
    // A `done` the agent posted while nobody listened (between the handoff and now) is in its stored status.
    // Only one the agent posted after it started: the pane's status can be the `done` of an earlier run of the same task (a card
    // answered, a second run on the same pane) that nothing has replaced yet.
    let finished = hub.agents.status_of(pane_key).filter(|st| {
        st.state == crate::agents::State::Done && st.updated_at > session.meta.started_ms()
    });
    let (outcome, steps) = match finished {
        Some(st) => {
            session.kill().await;
            (Ok(st.last_message.unwrap_or_default()), task.steps.clone())
        }
        None => {
            wait_for_outcome(
                hub,
                agent_rx,
                &session,
                pane_key,
                &crewmate.id,
                &crewmate.agent,
                task,
            )
            .await
        }
    };
    drop(wall);
    hub.sessions.lock().remove(&session.id);
    if outcome.is_err() && hub.is_closing() {
        return (Err(SHUTTING_DOWN.into()), vec![]);
    }
    (outcome, steps)
}

/// Spawn a PTY for the agent and wait for completion; returns (outcome, steps).
/// Sets task state to Running, stores and broadcasts the update. `adopted`: the agent is already running, it is only waited for.
async fn run_pty_inner(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    full_prompt: &str,
    pane_key: &str,
    work_dir: &str,
    adopted: Option<Arc<Session>>,
) -> (Result<String, String>, Vec<Step>) {
    if let Some(session) = adopted {
        return wait_adopted(hub, crewmate, task, pane_key, session).await;
    }
    super::say_stage(
        hub,
        &crewmate.id,
        &task.id,
        super::StageCode::PreparingWorkspace,
    );
    let ctx = super::isolation::Ctx::of(hub, &crewmate.id);
    if let Err(e) = ctx.prepare(hub, &crewmate.id) {
        return (
            Err(format!("cannot prepare the crewmate's runtime files: {e}")),
            vec![],
        );
    }
    if let Err(e) = crate::crew::containers::ensure(hub, &crewmate.id).await {
        return (Err(e), vec![]);
    }
    // Resolve the agent definition.
    let Some(agent_def) = atlas_core::agents::get(&crewmate.agent) else {
        return (Err(format!("unknown agent '{}'", crewmate.agent)), vec![]);
    };

    // A slot for the agent (a task waiting for a person holds none), and the store's word before anything starts: a
    // task cancelled while it was preparing or waiting for a slot never gets its agent (#292). `finish_task` records
    // it as cancelled, the store's state winning over this error. The slot is held until the agent has ended.
    let Some(_slot) = super::slots::take(hub, crewmate, task).await else {
        return (Err("cancelled before the agent started".into()), vec![]);
    };
    // The agent is told its permission mode first (`crew::approval::fragment`); a terminal agent has no other
    // channel than its prompt, so a mode changed later reaches it with the next task.
    // A terminal agent starts from the prompt each run and remembers nothing: what the journal says about the external
    // calls of earlier runs goes after it (`runner::uncertain`), but only on the first run of a resumed task.
    // A continuation after a card (a second `run_pty_inner`) has no open calls to report and must not mark
    // calls `checked` on every ATLAS_ACTION card turn.
    hub.crew.journal.forget(&task.id);
    let note = if task.resumed {
        super::uncertain::note_for(hub, crewmate, task, true, &Default::default())
    } else {
        String::new()
    };
    let prompt = format!(
        "{}{full_prompt}{note}",
        crate::crew::approval::prelude(hub, &crewmate.id, pane_key)
    );
    // The bypass flags of an agent that cannot ask follow the narrowest mode of the lineage a delegated task came down.
    let mode = crate::crew::delegation::lineage::narrow_mode(crewmate.mode, Some(&*task));
    // In tests a fake binary can be injected; production always uses the agent def.
    let own_argv = || {
        let mut argv = launch_argv(agent_def, mode, task, &prompt);
        if crewmate.agent == "omp" {
            let mut extra =
                crate::crew::engine::omp::overlay_args(&ctx.runtime_dir(hub, &crewmate.id));
            extra.extend(["--cwd".into(), work_dir.to_string()]);
            argv.splice(1..1, extra);
        }
        argv
    };
    #[cfg(test)]
    let argv = match TEST_AGENT_BIN.get().filter(|_| ctx.isolated().is_none()) {
        // An isolated agent is an engine by name, found by the helper in its own directories. The fake gets the prompt
        // as its argument, as the real agent does, so a test can read what the agent was told.
        Some(bin) => vec![bin, prompt.clone()],
        None => own_argv(),
    };
    #[cfg(not(test))]
    let argv = own_argv();

    // Build PtyCreate, started in the crewmate's project (prepare_work_dir), never in hostd's own directory.
    let mut req = PtyCreate {
        cwd: work_dir.to_string(),
        argv,
        env: BTreeMap::from([("ATLAS_HOOK_DECISION_SECS".to_string(), "1800".to_string())]),
        cols: 120,
        rows: 40,
        scope: Scope {
            pane_key: Some(pane_key.to_string()),
            ..Default::default()
        },
        title: Some(format!("crew:{}", crewmate.name)),
        mode: Mode::Pty,
    };

    if crewmate.agent == "omp" {
        let dir = ctx.runtime_dir(hub, &crewmate.id);
        if let Err(e) = crate::crew::engine::launch::start_outside(&mut req.env, &dir) {
            return (Err(e), vec![]);
        }
    }

    // Per-agent env overrides from <dir>/agent-env/<agent>.env.
    req.env.extend(load_agent_env(&hub.dir, &crewmate.agent));

    // The agent reports to an endpoint of its own (a token that opens only its routes: the crewmate's, or this task's
    // when the crewmate is not isolated); the request's values win over `hook_env`'s defaults, which name the global one.
    req.env.extend(ctx.agent_env(hub, &crewmate.id, &task.id));
    // The task's port offset, when its repository lists services: whatever the agent starts is on ports of its own.
    req.env.extend(hub.crew.devenv.env(&task.id));
    // What bounds a heavy-queue job of this agent (`atlas run --heavy`, #710).
    req.env.extend(crate::crew::resources::heavy_env(
        hub,
        &crewmate.id,
        &task.id,
        task.run.budget.as_ref().and_then(|b| b.wall_minutes),
    ));
    // Git through the GitHub App (helper and bot identity, never a token).
    req.env
        .extend(crate::crew::github::app::agent_env(hub, &crewmate.id, pane_key).await);
    // Inject hook endpoint env vars (must come after crewmate env so ATLAS_* always wins).
    crate::server::hook_env(hub, &mut req);

    // Listen before the agent exists: an agent can report its end (or its title) in the first
    // milliseconds, and a status sent before the subscription is gone; the exit that follows
    // would then fail a finished task as "agent exited (code 0)".
    let agent_rx = hub.agents.subscribe();

    // Running, and audited as started, before the agent exists: its first tool call can reach the audit
    // within milliseconds of the spawn, and must come after `task_started`. If that cannot be stored
    // there is no honest "running" to show, and no agent is started.
    task.state = TaskState::Running;
    task.started_at = Some(now_s());
    task.pane = Some(pane_key.to_string());
    if let Err(msg) = persist(hub, &crewmate.id, task) {
        return (Err(msg), vec![]);
    }
    audit_task(hub, &crewmate.id, "task_started", task);
    #[cfg(test)]
    let pause = TEST_PAUSE_BEFORE_START_PUSH.get();
    #[cfg(test)]
    if let Some(pause) = pause {
        tokio::time::sleep(pause).await;
    }
    broadcast_task(hub, &crewmate.id, task);
    // The store's word right before the agent exists: `persist` keeps a stored cancel (the runner's `running` is not
    // written over it), so a task cancelled while it prepared or waited for a slot is still cancelled here and no
    // agent is spawned for it (#292).
    if super::outcome::was_cancelled(hub, &crewmate.id, &task.id) {
        return (Err("cancelled before the agent started".into()), vec![]);
    }
    #[cfg(test)]
    let pause = TEST_PAUSE_BEFORE_SPAWN.get();
    #[cfg(test)]
    if let Some(pause) = pause {
        tokio::time::sleep(pause).await;
    }

    // The daemon is stopping: start nothing. The task stays `running` as stored and the next daemon resumes it.
    if hub.is_closing() || hub.crew.handoff.is_over() {
        return (Err(SHUTTING_DOWN.into()), vec![]);
    }
    // The agent runs from here, under the task's wall-time limit (`budget::wall`: it ends the agent through the session).
    // Watched from before the spawn, so a clock that passes the limit while the agent starts is seen by the guard.
    let wall = crate::crew::budget::wall::guard(
        hub,
        &crewmate.id,
        &task.id,
        task.run.budget.as_ref().and_then(|b| b.wall_minutes),
    );
    // Spawn the pty and register its session as one step towards a live upgrade: the agent runs from the spawn on, and
    // its first hook call can be served before the registration; a handover that took the sessions in between left it out
    // (`handed_off: 0`, the pty closed with the old hostd, #1202). Never held across an await.
    let spawning = hub.spawning.read();
    let scroll = paths::scrollback_dir(&hub.dir);
    #[cfg(unix)]
    let spawned = Session::spawn_as(req, &scroll, ctx.as_user());
    #[cfg(not(unix))]
    let spawned = Session::spawn(req, &scroll);
    let session = match spawned {
        Ok(s) => s,
        Err(e) => return (Err(format!("spawn failed: {e:#}")), vec![]),
    };

    let pty_id = session.id.clone();
    #[cfg(all(test, unix))]
    if let Some(pause) = TEST_PAUSE_BEFORE_REGISTER.get() {
        std::thread::sleep(pause);
    }
    // Registered unless the daemon began stopping while the agent was starting: nothing would kill it then (`kill_all`
    // already took the sessions it knows), so it is ended here and the task is left `running` for the next daemon.
    let registered = hub.register_session(pty_id.clone(), session.clone());
    drop(spawning);
    if !registered || hub.crew.handoff.is_over() {
        session.kill().await;
        return (Err(SHUTTING_DOWN.into()), vec![]);
    }
    #[cfg(test)]
    let pause = *TEST_PAUSE_AFTER_SPAWN.lock();
    #[cfg(test)]
    if let Some(pause) = pause {
        tokio::time::sleep(pause).await;
    }
    // The limit that was reached before the session was registered found nothing to kill (as a cancel does, below).
    if crate::crew::budget::wall::stopped(hub, &task.id) {
        session.kill().await;
    }
    // A cancel that landed between the check above and the session's registration found nothing to kill: the
    // store has it, so the agent is stopped here rather than left running over a cancelled task.
    if super::outcome::was_cancelled(hub, &crewmate.id, &task.id) {
        session.kill().await;
        hub.sessions.lock().remove(&pty_id);
        return (Err("cancelled before the agent started".into()), vec![]);
    }

    // Wait for completion (the task's wall-time limit watches it: `wall` above).
    let (outcome, steps) = wait_for_outcome(
        hub,
        agent_rx,
        &session,
        pane_key,
        &crewmate.id,
        &crewmate.agent,
        task,
    )
    .await;
    drop(wall);

    // Clean up session.
    hub.sessions.lock().remove(&pty_id);

    // An agent that died while the daemon was stopping was ended by the stop (`kill_all`, which sets `closing` before it
    // signals anything): that is not the end of its task. Written `failed`, the task would not be resumed.
    if outcome.is_err() && hub.is_closing() {
        return (Err(SHUTTING_DOWN.into()), vec![]);
    }

    (outcome, steps)
}
