//! A task of a crewmate with an `engine` (omp, claude, codex, opencode): one conversational turn
//! per run, the session kept between turns. An `ATLAS_ACTION` in the reply parks the task until the
//! user answers, then a second turn carries the answer.

use std::collections::BTreeMap;

use super::action::{answer_accepted, finish_unanswered, park_task, resolve_action, running_again};
use super::gate::{Gate, gate_success};
use super::isolation::Ctx;
use super::outcome::{
    MAX_STEPS, finish_task, persist_running, store_step, tool_step, was_cancelled,
};
use super::prompt::{Prepared, load_agent_env, prepare_task};
use super::recover::{recovered_wait, resume_prompt};
use super::summary::maybe_summarize;
use crate::crew::engine::turn_record;
use crate::crew::full_bypass::{self, Card};
use crate::crew::store::{Crewmate, EngineConfig, Task, TaskState};
use crate::crew::{engine, now_s, pane, triggers};
use crate::server::Hub;

/// The longest a step name a remote agent sends is kept as the task's title, in characters.
const MAX_TITLE: usize = 80;

pub(super) async fn run_one_conversational(
    hub: &Hub,
    crewmate: &Crewmate,
    engine_cfg: &EngineConfig,
    mut task: Task,
) {
    let pane_key = pane::key(&crewmate.id, &task.id);
    let Some(Prepared {
        work_dir,
        prompt: full_prompt,
        standing,
        request,
    }) = prepare_task(hub, crewmate, &mut task).await
    else {
        return;
    };
    // An engine with a system prompt of its own gets the rules there and only the request as the conversation: claude at every
    // run; omp only when this task's first turn starts its session, since omp keeps the system prompt a session began with (the
    // session a `continue` task starts from, or an inherited one, carries an earlier task's).
    let in_system = match engine::system_prompt(&engine_cfg.kind) {
        Some("every") => true,
        Some("new_session") => {
            let s = stored_session(hub, crewmate, &task);
            s.session_id.is_none() && s.session_file.is_none()
        }
        _ => false,
    };
    let (standing, full_prompt) = if in_system {
        (standing, request)
    } else {
        (String::new(), full_prompt)
    };

    // How this crewmate runs: its own Linux user or the crew user. One answer for the whole task.
    super::say_stage(hub, &crewmate.id, &task.id, "preparing_workspace");
    let ctx = Ctx::of(hub, &crewmate.id);
    if let Err(e) = ctx.prepare(hub, &crewmate.id) {
        let msg = format!("cannot prepare the crewmate's runtime files: {e}");
        finish_task(hub, crewmate, &mut task, Err(msg), vec![]);
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }
    // Containers, when the owner turned them on for this crewmate: the daemon is up before its first command needs it.
    if let Err(e) = crate::crew::containers::ensure(hub, &crewmate.id).await {
        finish_task(hub, crewmate, &mut task, Err(e), vec![]);
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }
    let (hook_port, hook_token) = ctx.hook_endpoint(hub, &crewmate.id, &task.id);

    // The engines that can ask (claude, omp) are always launched in ask mode, with no bypass flag, and hostd decides
    // each call from the crewmate's current mode (`crew::approval`). So are codex and opencode, through hostd's gate
    // (`engine::gate`, R16): every call is decided, and a stranger's text (GitHub, webhook; unless its trigger said
    // `allow_auto`) runs only where the agent cannot remove that gate (`approval::unattended_ok`), with every call held.
    // An engine hostd does not see (an unknown kind) always runs unattended: that task is refused, and so is any task
    // when the crew does not allow Bypass.
    let decides = engine::decides(&engine_cfg.kind);
    let refusal = if task.untrusted() && !crate::crew::approval::unattended_ok(hub, crewmate) {
        Some(format!(
            "{} cannot ask for approval here, and this task came from text anyone can write (a GitHub event or a webhook); \
             set allow_auto on the trigger to run it without approval",
            engine_cfg.kind
        ))
    } else if !decides && !hub.crew.store.load_crew_settings().allow_bypass {
        Some(format!(
            "{} has no approval channel: it always runs unattended, and this crew does not allow Bypass",
            engine_cfg.kind
        ))
    } else {
        None
    };
    if let Some(msg) = refusal {
        finish_task(hub, crewmate, &mut task, Err(msg), vec![]);
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }

    // A refusal parked when hostd stopped is decided by the owner's answer, not by running again.
    if let Some(hub_arc) = hub.crew.hub_arc()
        && super::gate::resume_refusal(&hub_arc, crewmate, &mut task).await
    {
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }

    // A task parked on an action when hostd stopped keeps waiting (it is not running again),
    // EXCEPT for an `UncertainCall` card: a second restart while that card is open must still
    // go through `before_run` so the agent gets the note and any newly-open calls are handled
    // (conversation.rs without this would run `answer_action_turn` with no task prompt at all).
    let waiting = recovered_wait(&task)
        && !matches!(
            task.action,
            Some(crate::crew::store::TaskAction::UncertainCall { .. })
        );
    // A restart left external calls open that nothing can check: the owner says whether they happened (`uncertain`).
    let decided = if waiting {
        Default::default()
    } else {
        match super::uncertain::before_run(hub, crewmate, &mut task).await {
            Some(decided) => decided,
            None => {
                triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
                return;
            }
        }
    };
    // The task waits in the queue with the owner's decision on a call it was suspended at: its session continues.
    let mut resume = super::suspend::resume_from_card(hub, crewmate, &mut task).await;
    // Held until the turn starts: a run that ends before it audits the ticket as unused.
    let tickets = super::suspend::TicketGuard::new(
        hub,
        &crewmate.id,
        &task.id,
        resume.as_mut().and_then(|r| r.ticket.take()),
    );
    // A slot for the agent, then mark running. A task cancelled while it prepared or waited for a slot never gets
    // its agent: the store has the cancel (#292). If running cannot be stored the task is failed (clients told) and
    // nothing starts.
    let mut slot: Option<super::slots::Slot> = None;
    if !waiting {
        let Some(s) = super::slots::take(hub, crewmate, &mut task).await else {
            finish_task(
                hub,
                crewmate,
                &mut task,
                Err("cancelled before the agent started".into()),
                vec![],
            );
            triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
            return;
        };
        slot = Some(s);
        task.state = TaskState::Running;
        task.started_at = Some(now_s());
        task.pane = Some(pane_key.clone());
        if !persist_running(hub, &crewmate.id, &mut task) {
            triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
            return;
        }
    }

    // For omp: write the approval extension before engine::run_turn, whatever the mode (hostd decides every call,
    // so omp never gets `--auto-approve`); even if TEST_ENGINE_BIN bypasses the real omp, the file must exist for
    // the test.
    if engine_cfg.kind == "omp" {
        let ext_path = ctx.runtime_dir(hub, &crewmate.id).join("omp-approval.ts");
        let _ =
            engine::omp::write_approval_extension_pub(&ext_path, hook_port, &hook_token, &pane_key);
    }

    let turn = Turn {
        hub,
        crewmate,
        engine_cfg,
        work_dir: &work_dir,
        pane_key: &pane_key,
        hook: (hook_port, &hook_token),
        ctx: &ctx,
        pinned: parking_lot::Mutex::new(resume.as_ref().map(|r| r.session.clone())),
        tickets: &tickets,
        standing: &standing,
        ran_tool: Default::default(),
        limit_resets: Default::default(),
        switched: Default::default(),
        #[cfg(unix)]
        taken: Default::default(),
    };
    // A task parked on an action when hostd stopped goes straight back to waiting for the answer;
    // one a restart interrupted mid-turn continues the stored session instead of starting over.
    if waiting {
        let action = task.action.clone().expect("recovered_wait has an action");
        answer_action_turn(&turn, &mut task, &action, None).await;
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }
    // A task a restart cut short while it waited for a delegated task goes straight back to waiting for it: its first
    // turn already delegated, and another would not know that.
    if task.resumed && super::delegated::waiting_child(hub, &crewmate.id, &task.id).is_some() {
        finish_turn(&turn, &mut task, None, &mut slot).await;
        drop(slot);
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }
    let continues_session = resume.is_some()
        || (task.resumed && {
            let s = stored_session(hub, crewmate, &task);
            s.session_id.is_some() || s.session_file.is_some()
        });
    // What the journal says about the external calls of earlier runs: after the prompt (never before the task text).
    let note = super::uncertain::note_for(hub, crewmate, &task, !continues_session, &decided);
    let first = if let Some(r) = &resume {
        format!("{}{note}", r.prompt)
    } else if continues_session {
        format!("{}{note}", resume_prompt(&task.prompt))
    } else {
        format!("{full_prompt}{note}")
    };
    let ran = turn.run(&mut task, &first, &mut slot).await;
    conclude(&turn, task, ran, slot).await;
}

/// A turn an earlier hostd began, whose engine the keeper held: its output so far is read again, and it goes on.
#[cfg(unix)]
pub(super) async fn run_taken_up(
    hub: &Hub,
    crewmate: &Crewmate,
    engine_cfg: &EngineConfig,
    mut task: Task,
    taken: super::takeup::TakenTurn,
) {
    let super::takeup::TakenTurn {
        record,
        kept,
        cancel,
        slot,
        ..
    } = taken;
    let pane_key = pane::key(&crewmate.id, &task.id);
    let ctx = Ctx::of(hub, &crewmate.id);
    let (hook_port, hook_token) = ctx.hook_endpoint(hub, &crewmate.id, &task.id);
    let tickets = super::suspend::TicketGuard::new(hub, &crewmate.id, &task.id, None);
    let (work_dir, standing) = (record.work_dir.clone(), record.standing.clone());
    // The minutes it already ran count against its wall limit.
    hub.crew
        .budget
        .add_wall(&task.id, now_s().saturating_sub(record.started));
    let turn = Turn {
        hub,
        crewmate,
        engine_cfg,
        work_dir: &work_dir,
        pane_key: &pane_key,
        hook: (hook_port, &hook_token),
        ctx: &ctx,
        pinned: parking_lot::Mutex::new(Some(record.session.clone())),
        tickets: &tickets,
        standing: &standing,
        ran_tool: Default::default(),
        limit_resets: Default::default(),
        switched: Default::default(),
        taken: parking_lot::Mutex::new(Some((record, kept, cancel))),
    };
    let mut slot = Some(slot);
    // Read only by what starts a turn anew (a conversation the engine lost, another account).
    let prompt = resume_prompt(&task.prompt);
    let ran = turn.run(&mut task, &prompt, &mut slot).await;
    conclude(&turn, task, ran, slot).await;
}

/// What follows a task's first turn in this hostd: a card, the reply, or the failure.
async fn conclude(
    turn: &Turn<'_>,
    mut task: Task,
    ran: Result<(String, BTreeMap<String, String>), String>,
    mut slot: Option<super::slots::Slot>,
) {
    let (hub, crewmate, work_dir) = (turn.hub, turn.crewmate, turn.work_dir);
    // This hostd handed over: the task is the successor's, and nothing of it is recorded or sent from here.
    if hub.crew.handoff.is_over() {
        return;
    }
    // The task waited for an engine account and ended there (stopped, cancelled): it is recorded, nothing more runs.
    if matches!(&ran, Err(e) if e == super::accounts::ENDED) {
        drop(slot);
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }
    // The run ended at a held call that waits for the owner with nothing running: the task is parked on its card.
    match super::suspend::after_turn(hub, crewmate, &mut task, &mut slot).await {
        super::suspend::After::No => {}
        super::suspend::After::Parked => return,
        super::suspend::After::Ended => {
            triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
            return;
        }
    }
    match ran {
        Ok((reply, env)) => {
            // Check for ATLAS_ACTION in the reply.
            let action = super::cards::parse(hub, crewmate, &task, &reply);
            match (action, hub.crew.hub_arc()) {
                (Some(action), Some(_)) => {
                    match full_bypass::answers_card(hub, crewmate, &task, &action) {
                        // Full bypass asks nobody and the agent has asked enough: what it said is the result.
                        Card::Finish => {
                            let said = super::action::visible_reply(&reply);
                            finish_turn(turn, &mut task, Some((said, env)), &mut slot).await
                        }
                        card => {
                            // Parked on a person, or answered at once (Full bypass): the slot goes back, so another
                            // crewmate's agent can run meanwhile.
                            drop(slot.take());
                            let answered = match card {
                                Card::Answer(a) => Some(a),
                                _ => {
                                    park_task(hub, crewmate, &mut task, action.clone());
                                    None
                                }
                            };
                            answer_action_turn(turn, &mut task, &action, answered).await;
                        }
                    }
                }
                _ => finish_turn(turn, &mut task, Some((reply, env)), &mut slot).await,
            }
        }
        Err(e) => {
            super::review::attach(hub, crewmate, &mut task, work_dir).await;
            finish_task(hub, crewmate, &mut task, Err(e), vec![]);
        }
    }
    drop(slot);
    triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
}

/// The error of a turn that did not start because this hostd has handed over (never recorded: the successor resumes the task).
const HANDING_OVER: &str = "hostd is handing over to a new version";

/// The step a person reads in the chat when the engine could not continue the task's conversation and a new one starts.
const SESSION_RESTARTED_STEP: &str =
    "The earlier conversation of this task could not be continued, so I started a new one";

/// What the agent is told when its conversation could not be continued and a new one starts: it has no memory of the task.
const FRESH_SESSION_NOTE: &str = "Your earlier conversation for this task could not be continued, so you are starting it again with no memory of it. \
Read the task again and check what is already done (files, git status) before you go on.\n\n";

/// The engine session of `task`: its own, or, for a task that already ran before sessions were kept per task, the crewmate's old
/// one. A task with no file yet whose mode is `continue` starts from a copy of an earlier task's (`session::seed`), saved as its own.
fn stored_session(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &Task,
) -> crate::crew::store::CrewmateSession {
    let store = &hub.crew.store;
    let legacy = task.resumed || task.action.is_some();
    if legacy || store.has_task_session(&crewmate.id, &task.id) {
        return store.load_task_session(&crewmate.id, &task.id, legacy);
    }
    super::session::seed(hub, crewmate, task).unwrap_or_default()
}

/// What one engine turn of this task needs, so the first turn and the one after an answered action
/// are the same call.
struct Turn<'a> {
    hub: &'a Hub,
    crewmate: &'a Crewmate,
    engine_cfg: &'a EngineConfig,
    work_dir: &'a str,
    pane_key: &'a str,
    hook: (u16, &'a str),
    ctx: &'a Ctx,
    /// The session the next turn runs in instead of the crewmate's stored one: a task continuing after a suspended call.
    pinned: parking_lot::Mutex<Option<crate::crew::store::CrewmateSession>>,
    /// The ticket of a task resuming after an allowed call, handed to the turn when it starts.
    tickets: &'a super::suspend::TicketGuard<'a>,
    /// The standing rules of the task for an engine that takes a system prompt (`TurnCtx::standing`); empty otherwise.
    standing: &'a str,
    /// Whether the attempt in progress ran a tool call: a turn that did is never repeated on another account.
    ran_tool: std::sync::atomic::AtomicBool,
    /// When the engine said the plan resets (unix seconds), from the last attempt's `retrying` event.
    limit_resets: parking_lot::Mutex<Option<u64>>,
    /// Whether the account of this attempt is not the one the task was on when `run` began (a move because a plan was used up):
    /// a conversation that cannot continue on the new account is said as that, not as a lost session.
    switched: std::sync::atomic::AtomicBool,
    /// The turn taken up from the keeper, until the attempt that is it.
    #[cfg(unix)]
    taken: parking_lot::Mutex<
        Option<(
            crate::crew::engine::held::Record,
            crate::crew::engine::held::Kept,
            engine::TurnCancel,
        )>,
    >,
}

impl Turn<'_> {
    /// Store `session` as the task's own (`sessions/<task>.json`); a file that cannot be written is said in the log, the next
    /// turn would start a new conversation.
    fn save_session(&self, task: &str, session: crate::crew::store::CrewmateSession) {
        if let Err(e) = self
            .hub
            .crew
            .store
            .save_task_session(&self.crewmate.id, task, &session)
        {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {} ({task}): cannot save the session: {e}",
                self.crewmate.id
            );
        }
    }

    /// [`Self::run_once`], and what a failure of it says to the task: its stable code (`Task::error_code`, set from the
    /// engine's coded error, [`engine::codes`]), and a conversation the engine could not continue (a session file gone after a
    /// reinstall, a model renamed) started again once, said in the task, instead of failing every turn of it.
    async fn run(
        &self,
        task: &mut Task,
        prompt: &str,
        slot: &mut Option<super::slots::Slot>,
    ) -> Result<(String, BTreeMap<String, String>), String> {
        use std::sync::atomic::Ordering;
        let (hub, crewmate) = (self.hub, self.crewmate);
        // The accounts that failed this turn: a failed turn that ran no tool call goes again on the next one (`accounts`).
        let mut tried: Vec<String> = vec![];
        let before = super::accounts::current(task).to_string();
        loop {
            // With several accounts for the engine the account is chosen again before every turn: one that came back is
            // used again, one at its limit is passed over, and a task waits here when none is left.
            if crate::crew::engine_accounts::pick::pool(hub, crewmate).is_some_and(|p| p.several())
                && !self.is_taken_up()
            {
                match super::accounts::select(hub, crewmate, task, &tried, Some(&mut *slot)).await {
                    super::accounts::Selection::Ready => {}
                    super::accounts::Selection::Refused(code, text) => {
                        task.error_code = Some(code.to_string());
                        return Err(text);
                    }
                    super::accounts::Selection::Ended => return Err(super::accounts::ENDED.into()),
                }
            }
            self.switched.store(
                !tried.is_empty() || super::accounts::current(task) != before,
                Ordering::Relaxed,
            );
            self.ran_tool.store(false, Ordering::Relaxed);
            *self.limit_resets.lock() = None;
            let ran = self.run_recovering(task, prompt).await;
            if let Err(e) = &ran
                && super::accounts::failed(
                    hub,
                    crewmate,
                    task,
                    e,
                    self.ran_tool.load(Ordering::Relaxed),
                    *self.limit_resets.lock(),
                )
            {
                let account = super::accounts::current(task).to_string();
                if engine::split_code(e).0 == Some(engine::codes::USAGE_LIMIT) {
                    crate::crew::plan_usage::after_limit(hub, crewmate, &account).await;
                }
                tried.push(account);
                continue;
            }
            return ran.map_err(|e| {
                let (code, message) = engine::split_code(&e);
                if let Some(code) = code {
                    task.error_code = Some(code.to_string());
                }
                message.to_string()
            });
        }
    }

    /// The next attempt is the engine that already runs.
    fn is_taken_up(&self) -> bool {
        #[cfg(unix)]
        {
            self.taken.lock().is_some()
        }
        #[cfg(windows)]
        {
            false
        }
    }

    /// [`Self::run_once`] with the recovery of a conversation the engine could not continue: started again once, said in the task.
    async fn run_recovering(
        &self,
        task: &mut Task,
        prompt: &str,
    ) -> Result<(String, BTreeMap<String, String>), String> {
        let had_session = {
            let s = self
                .pinned
                .lock()
                .clone()
                .unwrap_or_else(|| stored_session(self.hub, self.crewmate, task));
            s.session_id.is_some() || s.session_file.is_some()
        };
        let mut ran = self.run_once(task, prompt, false).await;
        if had_session
            && let Err(e) = &ran
            && engine::split_code(e).0 == Some(engine::codes::SESSION_LOST)
        {
            // What the engine said is for the audit; the step is read by the person in the chat.
            self.hub.crew.audit.record(
                Some(&self.crewmate.id),
                "session_restarted",
                serde_json::json!({"task_id": task.id, "why": engine::split_code(e).1.chars().take(160).collect::<String>()}),
            );
            if task.steps.len() < MAX_STEPS {
                // A session started on the account the task left cannot continue on the new one: it says so by name.
                let text = match &task.run.account {
                    Some(a) if self.switched.load(std::sync::atomic::Ordering::Relaxed) => {
                        atlas_i18n::t_in!(
                            self.hub.crew.telegram.lang(),
                            "cmd_hostd_account_new_conversation",
                            account = if a.label.is_empty() {
                                self.engine_cfg.kind.clone()
                            } else {
                                format!("{} \"{}\"", self.engine_cfg.kind, a.label)
                            }
                        )
                    }
                    _ => SESSION_RESTARTED_STEP.to_string(),
                };
                let step = crate::crew::store::Step {
                    ts: now_s(),
                    text,
                    group: None,
                };
                task.steps.push(step.clone());
                store_step(self.hub, &self.crewmate.id, task, &step);
            }
            // The dead id leaves the task's file now, not when the new session ends: a crash or a hand-over meanwhile must not
            // resume it again (the new id replaces this as soon as the engine prints it, `ToolEvent::Session`).
            self.save_session(&task.id, crate::crew::store::CrewmateSession::default());
            let fresh = format!("{FRESH_SESSION_NOTE}{prompt}");
            let runs = &self.hub.crew.runs;
            runs.notice(
                self.hub,
                &self.crewmate.id,
                &task.id,
                "session_restarted",
                &[],
            );
            ran = self.run_once(task, &fresh, true).await;
        }
        ran
    }

    /// Run `prompt` as one turn on the task's stored session (`fresh`: on a new one), save the new session and the usage, and
    /// return `(reply, env the turn ran with)`. Each tool call the engine's output reports while the turn
    /// runs becomes a step of `task`, a `tool_call` audit line and a `crewmate_task` push, as a terminal
    /// agent's hook does; the steps stay on `task` however the turn ends.
    async fn run_once(
        &self,
        task: &mut Task,
        prompt: &str,
        fresh: bool,
    ) -> Result<(String, BTreeMap<String, String>), String> {
        let (hub, crewmate) = (self.hub, self.crewmate);
        // A hostd that handed over starts no turn: it would be orphaned by the exit while the successor resumes the task.
        if hub.crew.handoff.is_over() {
            return Err(HANDING_OVER.into());
        }
        #[cfg(unix)]
        let taken = self.taken.lock().take();
        let pinned = self.pinned.lock().take();
        let session = if fresh {
            crate::crew::store::CrewmateSession::default()
        } else {
            pinned.unwrap_or_else(|| stored_session(hub, crewmate, task))
        };
        // A turn that starts a conversation (the task's first, or one started over) has nothing stored to resume: the id the
        // engine names is stored at once, so a hostd that goes down during the turn continues it instead of starting again.
        let new_conversation = session.session_id.is_none() && session.session_file.is_none();
        // Crewmate secrets (secrets.json) win over the per-agent env file (`or_insert`): the file is
        // where the provider setup puts a custom provider key, so every engine can reach it without a
        // per-crewmate secret.
        let mut env = hub.crew.store.secret_env(&crewmate.id);
        for (k, v) in load_agent_env(&hub.dir, &crewmate.agent) {
            env.entry(k).or_insert(v);
        }
        // Git through the GitHub App (helper and bot identity, never a token): hostd's, so it wins over a secret.
        env.extend(crate::crew::github::app::agent_env(hub, &crewmate.id, self.pane_key).await);
        // The task's port offset, when its repository lists services: whatever the agent starts is on ports of its own.
        env.extend(hub.crew.devenv.env(&task.id));
        // What bounds a heavy-queue job of this agent: the end of the task's wall time and the hold a slot may have
        // (`atlas run --heavy`, #710).
        env.extend(crate::crew::resources::heavy_env(
            hub,
            &crewmate.id,
            &task.id,
            task.run.budget.as_ref().and_then(|b| b.wall_minutes),
        ));
        // Where hostd is for this crewmate, and its container daemon: hostd's own, they win over a secret.
        env.extend(self.ctx.extra_env(hub, &crewmate.id));
        // The engine account that carries the task (`engine_accounts`): its directory and key win over a secret of the
        // crewmate's (the default account is no environment at all, as it always was). Only for the turn: never stored.
        let account = super::accounts::current(task);
        if account != crate::crew::engine_accounts::DEFAULT {
            let (Some(a), Some(support)) = (
                hub.crew.engine_accounts.get(account),
                crate::crew::engine_login::find(&self.engine_cfg.kind),
            ) else {
                return Err(format!(
                    "the engine account of this task ({account}) was removed: send the task again"
                ));
            };
            env.extend(
                hub.crew
                    .engine_accounts
                    .env_for(support, &a, self.ctx.isolated())?,
            );
        }
        // What the engine's stream says the agent ran, for the guards (`runner::tape`).
        let task_id = self
            .pane_key
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .to_string();
        // Registered for the length of the turn: a cancel or a pause fires it (`runner::cancel_with`).
        // `cancel_with` stores `Cancelled` before it looks the handle up, so one that landed before
        // this registration is seen here instead of being lost.
        #[cfg(unix)]
        let (record, kept, cancel) = match taken {
            Some((record, kept, cancel)) => (Some(record), Some(kept), cancel),
            None => (None, None, engine::TurnCancel::for_turn()),
        };
        #[cfg(windows)]
        let cancel = engine::TurnCancel::for_turn();
        #[cfg(unix)]
        let held = self.held_turn(task, &session, &cancel, record, kept);
        // Calls an earlier turn left open are not running any more: this turn's ends are for this turn's starts.
        hub.crew.journal.forget(&task_id);
        let _registered = TurnRegistration::new(hub, &task_id, cancel.clone());
        // Registered first, looked at after: the handover that began between the check above and here sees this turn or this
        // sees the handover.
        if was_cancelled(hub, &crewmate.id, &task_id) || hub.crew.handoff.is_over() {
            cancel.fire();
        }
        // The turn's own copy of the task, which its steps are added to as the engine reports tool calls.
        let live = parking_lot::Mutex::new(task.clone());
        let work_dir = std::path::Path::new(self.work_dir);
        // The rule that ended the turn, for an agent whose own calls hostd cannot hold (`crew::agui`).
        let denied: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);
        // R16: hostd's gate stands in front of codex and opencode. A fresh tally per turn (a new process, new call ids);
        // codex fails open when its hook does not run, so the engine's own stream is checked against what the gate decided.
        let gate_nonce = hub.crew.approvals.gate_begin(self.pane_key);
        // A dry run replays a recorded stream: no engine ran, so no hook did either.
        let live_engine = hub.crew.dry_run().is_none();
        let watch_gate = live_engine
            && engine::gate_of(&self.engine_cfg.kind) == Some("pre_tool_use_hook")
            && engine::gate::tripwire_armed();
        let tripped: parking_lot::Mutex<Option<String>> = parking_lot::Mutex::new(None);
        let finished_calls = std::sync::atomic::AtomicU64::new(0);
        // A turn that waits out a plan limit while another account could carry it is cut, when it has run no tool call: the
        // task moves on at once instead of waiting for the reset (`accounts`).
        let cut_on_limit =
            crate::crew::engine_accounts::pick::pool(hub, crewmate).is_some_and(|p| p.several());
        let limit_cut: parking_lot::Mutex<bool> = parking_lot::Mutex::new(false);
        let trip = |why: &str, tool: &str| {
            let mut t = tripped.lock();
            if t.is_some() {
                return;
            }
            hub.crew.audit.record(
                Some(&crewmate.id),
                "gate_bypassed",
                serde_json::json!({"task_id": task_id, "engine": self.engine_cfg.kind, "why": why, "tool": tool}),
            );
            *t = Some(format!(
                "{} did not run hostd's hook before a tool call ({why}), so this task was stopped; update {} and try again",
                self.engine_cfg.kind, self.engine_cfg.kind
            ));
            cancel.fire();
        };
        // A line an earlier hostd applied is read again to rebuild what only memory held: nothing is written or said of it.
        let replaying = || {
            #[cfg(unix)]
            {
                held.as_ref().is_some_and(|h| h.replaying())
            }
            #[cfg(windows)]
            {
                false
            }
        };
        let tools = |ev: engine::ToolEvent<'_>| {
            if replaying() {
                match ev {
                    engine::ToolEvent::Started { .. } => self
                        .ran_tool
                        .store(true, std::sync::atomic::Ordering::Relaxed),
                    engine::ToolEvent::Finished {
                        tool,
                        input,
                        output,
                        failed,
                        ..
                    } => {
                        self.ran_tool
                            .store(true, std::sync::atomic::Ordering::Relaxed);
                        finished_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        hub.crew
                            .tape
                            .record_finished(&task_id, tool, input, output, failed);
                    }
                    _ => {}
                }
                return;
            }
            if hub.crew.runs.engine(hub, &crewmate.id, &task_id, &ev) {
                return;
            }
            // A call the engine started or ended: this turn is not one that can be repeated on another account.
            if matches!(
                ev,
                engine::ToolEvent::Started { .. } | engine::ToolEvent::Finished { .. }
            ) {
                self.ran_tool
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            // A phase the agent names is the group the steps after it fall under, and what the card says it is doing.
            if let engine::ToolEvent::Step(name) = ev {
                let scrubbed = hub.crew.audit.scrubbed_full(&crewmate.id, name);
                let Some(title) = super::outcome::clean_title(&scrubbed)
                    .map(|t| t.chars().take(MAX_TITLE).collect::<String>())
                else {
                    return;
                };
                let mut t = live.lock();
                if t.title.as_deref() != Some(title.as_str()) {
                    t.title = Some(title);
                    let _ = super::outcome::persist(hub, &crewmate.id, &t);
                    super::outcome::broadcast_task(hub, &crewmate.id, &t);
                }
                return;
            }
            if let engine::ToolEvent::Todos(phases) = ev {
                crate::crew::journal::feed::engine_todos(
                    hub,
                    &crewmate.id,
                    &task_id,
                    work_dir,
                    phases,
                );
                return;
            }
            // The new conversation of a task: its id is stored the moment the engine prints it.
            if let engine::ToolEvent::Session(id) = ev {
                if new_conversation {
                    self.save_session(
                        &task_id,
                        crate::crew::store::CrewmateSession {
                            session_id: Some(id.to_string()),
                            session_file: None,
                            created_at: now_s(),
                            fork: false,
                        },
                    );
                }
                return;
            }
            // What the owner should read in the task: one more step, in the engine's words (never the crewmate's secrets).
            if let engine::ToolEvent::Note(text) = ev {
                let mut t = live.lock();
                if t.steps.len() < MAX_STEPS {
                    let step = crate::crew::store::Step {
                        ts: now_s(),
                        text: hub.crew.audit.scrubbed_full(&crewmate.id, text),
                        group: None,
                    };
                    t.steps.push(step.clone());
                    store_step(hub, &crewmate.id, &t, &step);
                }
                return;
            }
            // The engine waits out a provider error before it tries again: a run event, so the chat says so instead of a spinner.
            if let engine::ToolEvent::Retrying {
                why,
                attempt,
                max,
                delay_ms,
                resets_at,
            } = ev
            {
                if why == "usage_limit" {
                    *self.limit_resets.lock() = resets_at;
                    if cut_on_limit && !self.ran_tool.load(std::sync::atomic::Ordering::Relaxed) {
                        *limit_cut.lock() = true;
                        cancel.fire();
                    }
                }
                hub.crew.runs.emit_for_task(
                    hub,
                    &crewmate.id,
                    &task_id,
                    crate::crew::run_events::RunEvent::Retrying {
                        why: why.to_string(),
                        attempt,
                        max,
                        delay_ms,
                        resets_at,
                    },
                );
                return;
            }
            // A call the engine ran: the gate had to decide it first (a patch is reported when it is done, the rest as they start).
            let ran = match &ev {
                engine::ToolEvent::Started { tool, .. } => Some(*tool),
                engine::ToolEvent::Finished { tool, .. } if *tool == "apply_patch" => Some(*tool),
                _ => None,
            };
            if matches!(ev, engine::ToolEvent::Finished { .. }) {
                finished_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            if watch_gate && let Some(tool) = ran {
                let (name, input) = match &ev {
                    engine::ToolEvent::Started { tool, input, .. }
                    | engine::ToolEvent::Finished { tool, input, .. } => (*tool, *input),
                    _ => return,
                };
                match hub.crew.approvals.gate_seen(
                    self.pane_key,
                    true,
                    engine::gate::fingerprint(name, input),
                    self.work_dir,
                ) {
                    Some(crate::crew::approval::GateTrip::NotReady) => trip("not_ready", tool),
                    Some(crate::crew::approval::GateTrip::Ungated) => trip("ungated_call", tool),
                    None => {}
                }
            }
            // The journal first: a call that is about to run is on disk before it does (`crew::journal`).
            let (id, tool, args, output, is_error) = match ev {
                engine::ToolEvent::Started { id, tool, input } => {
                    // A remote AG-UI agent runs its own tools: hostd cannot hold one, so a `deny` rule that names it
                    // ends the run (detection, not prevention: the call may already have run).
                    if self.engine_cfg.kind == crate::crew::agui::engine::KIND
                        && !crate::crew::mcp::FRONTEND.contains(&tool)
                        && let Some(hit) =
                            crate::crew::approval::deny_rule_for(hub, self.pane_key, tool, input)
                    {
                        hub.crew.audit.record(
                            Some(&crewmate.id),
                            "agui_remote_call_denied",
                            serde_json::json!({"task_id": task_id, "tool": tool, "rule": hit.id}),
                        );
                        *denied.lock() = Some(format!(
                            "the agent called {tool}, which the rule {} forbids: {}",
                            hit.id, hit.reason
                        ));
                        cancel.fire();
                    }
                    return crate::crew::journal::feed::engine_started(
                        hub,
                        &crewmate.id,
                        &task_id,
                        work_dir,
                        (id, tool, input),
                    );
                }
                engine::ToolEvent::Finished {
                    id,
                    tool,
                    input,
                    output,
                    failed,
                } => (id, tool, input, output, failed),
                _ => return,
            };
            // A dry run says what hostd decides for the call (`dry_run::decided`); it never asks anybody.
            if let Some(dry) = hub.crew.dry_run() {
                dry.decided(hub, &crewmate.id, &task_id, work_dir, tool, args);
            }
            crate::crew::journal::feed::engine_finished(
                hub,
                &crewmate.id,
                &task_id,
                work_dir,
                (id, tool, args),
                (output, is_error),
            );
            hub.crew
                .tape
                .record_finished(&task_id, tool, args, output, is_error);
            crate::crew::created::note(hub, &crewmate.id, &task_id);
            hub.crew.audit.record(
                Some(&crewmate.id),
                "tool_call",
                serde_json::json!({"task_id": task_id, "tool_name": tool, "tool_input": args,
                                   "result_digest": crate::crew::audit::digest(output)}),
            );
            let mut t = live.lock();
            if t.steps.len() < MAX_STEPS {
                let step = tool_step(hub, &crewmate.id, tool, args, t.title.clone());
                t.steps.push(step.clone());
                store_step(hub, &crewmate.id, &t, &step);
                if let Some(h) = hub.crew.hub_arc() {
                    let (id, steps) = (task_id.clone(), t.steps.clone());
                    tokio::spawn(async move { super::reporting::progress(&h, &id, &steps).await });
                }
            }
        };
        // The reply as the engine writes it, for the clients that asked (`crew::stream`).
        let text = |ev: engine::TextEvent<'_>| {
            if !replaying() {
                hub.crew.runs.text(hub, &crewmate.id, &task_id, ev)
            }
        };
        // Where the agent reads what the engine writes for it, and who runs the process: one answer per task.
        let crewmate_dir = self.ctx.runtime_dir(hub, &crewmate.id);
        // The recording of this crewmate, when the owner turned it on (`crew::record`): what the engine prints.
        let recorder = crate::crew::record::start(hub, &crewmate.id);
        let exec = self
            .ctx
            .exec()
            .with_recorder(recorder.clone())
            .with_turn_record(turn_record::dir(&hub.crew.store, &crewmate.id));
        #[cfg(unix)]
        let exec = exec.with_held(held.clone());
        // The external MCP servers the crewmate is granted (`crew::capability`): only an engine whose every call reaches
        // hostd's decision is given any; a granted one it cannot be given is said in the audit, once per task.
        // omp also reads a repository's own MCP servers unless it can be told to load only hostd's (`--only-mcp`): without
        // the flag it is given no external server.
        let exclusive = if crate::crew::capability::names::sanitizes(&self.engine_cfg.kind) {
            engine::omp_mcp::support(&exec, &cancel).await.exclusive
        } else {
            true
        };
        let rendered = crate::crew::capability::render(
            &hub.crew.capabilities,
            &hub.crew.store,
            crewmate,
            &engine::launch::atlas_exe(),
            exclusive,
        );
        // What a server says (its tool descriptions and instructions) reaches the model from the first turn: a server the
        // owner did not vouch for taints the task before it starts.
        if rendered.untrusted {
            crate::crew::capability::taint(hub, &crewmate.id, &task_id, "mcp");
        }
        crate::crew::capability::report_unavailable(hub, &crewmate.id, &task_id, &rendered);
        let health = |server: &str, status: &str| {
            if !replaying() {
                crate::crew::capability::report_status(hub, &crewmate.id, &task_id, server, status)
            }
        };
        let agui_dir = hub.crew.store.crewmate_dir(&crewmate.id);
        // What the agent is told about its permissions goes before the prompt: the fragment when it was not told
        // its current mode yet (a first turn, a resumed task, a mode changed since), and what the owner said.
        let prompt = format!(
            "{}{prompt}",
            crate::crew::approval::prelude(hub, &crewmate.id, self.pane_key)
        );
        // The agent runs from here: `wall_minutes_per_task` watches it (`budget::wall`), time on a card is not run time.
        let wall = crate::crew::budget::wall::guard(
            hub,
            &crewmate.id,
            &task_id,
            task.run.budget.as_ref().and_then(|b| b.wall_minutes),
        );
        // The turn starts now: the allowed call may pass once, and what it does not use is audited when it ends.
        self.tickets.hand_over();
        let turn = engine::run_turn(engine::TurnCtx {
            engine: self.engine_cfg,
            session,
            prompt: &prompt,
            crewmate_dir: &crewmate_dir,
            crewmate_id: &crewmate.id,
            hook_port: self.hook.0,
            hook_token: self.hook.1,
            pane_key: self.pane_key,
            gate_nonce: &gate_nonce,
            extra_env: &env,
            work_dir: self.work_dir,
            tools: Some(&tools),
            text: Some(&text),
            cancel: &cancel,
            exec: &exec,
            mcp: &rendered.servers,
            health: Some(&health),
            agui_dir: Some(&agui_dir),
            standing: self.standing,
        })
        .await;
        // Left running for the next hostd: nothing of the turn is recorded here.
        if cancel.is_left() {
            return Err(HANDING_OVER.into());
        }
        // From here on the turn's end is counted and sent: a hostd that dies now does not do it twice.
        #[cfg(unix)]
        if let Some(held) = &held {
            held.settle();
        }
        if let Some(r) = &recorder {
            r.finish(hub, &crewmate.id, &task_id, &self.engine_cfg.kind, &prompt);
        }
        drop(wall);
        // A call the owner allowed that this turn did not make again is not allowed any more.
        super::suspend::drop_tickets(hub, &crewmate.id, &task_id);
        // A message the engine did not close (the turn failed or was cancelled in the middle of it) ends with the turn.
        // The message a turn ended with is its answer, unless hostd cut the turn.
        let answered = turn.is_ok() && !cancel.stop_requested() && !cancel.is_fired();
        hub.crew
            .runs
            .turn_ended(hub, &crewmate.id, &task_id, answered);
        // The steps of a turn that failed are the task's too (the engine ran before it failed).
        let live = live.into_inner();
        task.steps = live.steps;
        task.title = live.title;
        // The tripwire fired: the gate was not there for a call the engine ran. That is the task's end, whatever the turn
        // made of the process being killed.
        if let Some(msg) = tripped.into_inner() {
            return Err(msg);
        }
        // opencode's plugin reports in from `setup`: calls ran (or were refused by the floor) and it never did, so it did not load.
        if live_engine
            && engine::gate_of(&self.engine_cfg.kind) == Some("plugin")
            && finished_calls.load(std::sync::atomic::Ordering::Relaxed) > 0
            && !hub.crew.approvals.is_gate_ready(self.pane_key)
            && engine::gate::tripwire_armed()
        {
            hub.crew.audit.record(
                Some(&crewmate.id),
                "gate_not_loaded",
                serde_json::json!({"task_id": task_id, "engine": self.engine_cfg.kind}),
            );
        }
        if *limit_cut.lock() {
            return Err(engine::coded(
                engine::codes::USAGE_LIMIT,
                format!(
                    "{}: the plan's usage limit is reached, so the turn was stopped to move on to another account",
                    self.engine_cfg.kind
                ),
            ));
        }
        let turn = turn.map_err(|e| denied.lock().take().unwrap_or(e))?;
        // This turn's own session, for a suspension to pin (`runner::suspend`): the crewmate's file is shared by its tasks.
        hub.crew
            .approvals
            .set_turn_session(&task_id, turn.session.clone());
        if let Err(e) = hub
            .crew
            .store
            .save_task_session(&crewmate.id, &task_id, &turn.session)
        {
            // The next turn would start a new conversation instead of continuing this one.
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {} ({}): cannot save the session: {e}",
                crewmate.id, self.pane_key
            );
        }
        // What the engine ran the session at (omp reports it), for `crewmate_list`: the owner's setting can differ from it.
        if let Some(seen) = &turn.observed
            && let Err(e) = hub.crew.store.save_engine_observed(&crewmate.id, seen)
        {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {}: cannot save what its engine ran at: {e}",
                crewmate.id
            );
        }
        #[cfg(test)]
        {
            let hook = super::testing::TEST_AFTER_SESSION_SAVED.lock().clone();
            if let Some(hook) = hook {
                hook(&turn.session);
            }
        }
        if let Some(u) = &turn.usage {
            // The counters of the day take the turn first, so a record that cannot be written still counts as spent. The
            // turn that uses a limit up is told (audit, one notice a day); it is never cut short, and the task goes on to
            // its end: the limit holds what comes next (`runner::budget`).
            let now = crate::crew::budget::now();
            if let Some(stop) = crate::crew::budget::record_usage(hub, &crewmate.id, now, u) {
                crate::crew::budget::audit_reached(hub, &crewmate.id, &task_id, &stop, false);
                crate::crew::budget::announce(hub, crewmate, &task_id, &stop, now);
            }
            // A delegated task also spends from its carve and from the day of the crewmate that delegated it.
            crate::crew::delegation::carve::spent(hub, task, u);
            // The task's usage is every turn it took, not the last one: a task that asked a question or delegated and
            // waited is two or more turns (`Task::usage`).
            task.usage.get_or_insert_with(Default::default).add(u);
            if let Err(e) = hub.crew.store.append_usage_of_task(
                &crewmate.id,
                &self.engine_cfg.kind,
                now,
                &task_id,
                u,
            ) {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: crewmate {} ({}): cannot record usage: {e}",
                    crewmate.id, self.pane_key
                );
            }
        }
        Ok((turn.reply, env))
    }
}

#[cfg(unix)]
impl Turn<'_> {
    /// What the keeper runs, or goes on running, this turn under. `None`: the turn runs as a child of this hostd.
    fn held_turn(
        &self,
        task: &Task,
        session: &crate::crew::store::CrewmateSession,
        cancel: &engine::TurnCancel,
        record: Option<crate::crew::engine::held::Record>,
        kept: Option<crate::crew::engine::held::Kept>,
    ) -> Option<std::sync::Arc<crate::crew::engine::held::Held>> {
        use crate::crew::engine::held;
        let hub = self.hub;
        if record.is_none()
            && (!held::holds_engine(&self.engine_cfg.kind)
                || self.ctx.isolated().is_some()
                || hub.crew.dry_run().is_some())
        {
            return None;
        }
        let record = record.unwrap_or_else(|| held::Record {
            v: held::VERSION,
            task: task.id.clone(),
            kind: self.engine_cfg.kind.clone(),
            pid: 0,
            start: 0,
            boot: atlas_core::sys::boot_id(),
            started: now_s(),
            work_dir: self.work_dir.to_string(),
            secret: cancel.secret().unwrap_or_default().to_string(),
            session: session.clone(),
            standing: self.standing.to_string(),
            permissions: super::takeup::permissions(hub, self.crewmate, task),
            settling: false,
        });
        super::takeup::hold(hub, self.crewmate, task, record, kept, self.hook)
    }
}

/// Wait for the user's answer to `action` (the task is parked), then run it as the next turn. `answered`: Full bypass
/// already answered it (`full_bypass::answers_card`): nothing is parked and nobody is waited for.
async fn answer_action_turn(
    turn: &Turn<'_>,
    task: &mut Task,
    action: &crate::crew::store::TaskAction,
    mut answered: Option<String>,
) {
    let (hub, crewmate) = (turn.hub, turn.crewmate);
    let Some(hub_arc) = hub.crew.hub_arc() else {
        return;
    };
    let mut action = action.clone();
    // An agent may ask again after an answer (a remote agent with two interrupts, an agent with a second question): the
    // turn that carried the answer can park the task on the next card, as often as it asks.
    loop {
        // The turn that asked is over, whatever becomes of the answer.
        #[cfg(unix)]
        super::takeup::release(hub, &crewmate.id, &task.id);
        let follow_up = match answered.take() {
            Some(automatic) => automatic,
            None => {
                let Some(follow_up) =
                    resolve_action(&hub_arc, &crewmate.id, &task.id, &action).await
                else {
                    finish_unanswered(hub, crewmate, task);
                    return;
                };
                // The action stays on the task: with `answer` it lets the chat show what was asked and what the user
                // picked. The task is running from this moment, for every client (#524).
                answer_accepted(hub, crewmate, task, &action, &follow_up);
                follow_up
            }
        };
        // The answer starts another turn: a daily budget used up meanwhile (this task's own turn, or another's) holds
        // it on a card first, and a stop there ends the task.
        if !super::budget::before_turn(hub, crewmate, task).await {
            return;
        }
        // The env is read again: it may include secrets written while waiting. The answer starts an agent
        // again, so it needs a slot again (the wait for the person held none).
        let Some(slot) = super::slots::take(hub, crewmate, task).await else {
            finish_unanswered(hub, crewmate, task);
            return;
        };
        let mut slot = Some(slot);
        // A wait for a slot showed "server busy" meanwhile.
        if task.state != TaskState::Running {
            running_again(hub, crewmate, task);
        }
        let ran = turn.run(task, &follow_up, &mut slot).await;
        if matches!(&ran, Err(e) if e == super::accounts::ENDED) {
            return;
        }
        match super::suspend::after_turn(hub, crewmate, task, &mut slot).await {
            super::suspend::After::No => {}
            super::suspend::After::Parked | super::suspend::After::Ended => return,
        }
        match ran {
            // `actions: false` drops the card first (`cards::parse`), then Full bypass answers what is left at once.
            Ok(reply2) => match super::cards::parse(hub, crewmate, task, &reply2.0) {
                Some(next) => match full_bypass::answers_card(hub, crewmate, task, &next) {
                    Card::Finish => {
                        let said = super::action::visible_reply(&reply2.0);
                        finish_turn(turn, task, Some((said, reply2.1)), &mut slot).await;
                        return;
                    }
                    card => {
                        drop(slot.take());
                        match card {
                            Card::Answer(a) => answered = Some(a),
                            _ => park_task(hub, crewmate, task, next.clone()),
                        }
                        action = next;
                    }
                },
                None => {
                    finish_turn(turn, task, Some(reply2), &mut slot).await;
                    return;
                }
            },
            Err(e) => {
                finish_task(hub, crewmate, task, Err(e), vec![]);
                return;
            }
        }
    }
}

/// One turn's reply: the text and the env the turn ran with.
type Reply = (String, BTreeMap<String, String>);

/// A turn's reply ends the task, unless the turn delegated with `wait` (`crew::delegation`): then the task waits for the
/// delegated one to end, with its slot given back, and takes a second turn whose prompt carries the outcome and the
/// child's reply. It does so as often as it delegates and waits again. `reply` is `None` for a task a restart cut short
/// while it waited: it goes straight back to waiting.
async fn finish_turn(
    turn: &Turn<'_>,
    task: &mut Task,
    mut reply: Option<Reply>,
    slot: &mut Option<super::slots::Slot>,
) {
    let (hub, crewmate) = (turn.hub, turn.crewmate);
    loop {
        let Some(child) = super::delegated::waiting_child(hub, &crewmate.id, &task.id) else {
            match reply {
                Some((text, env)) => settle_reply(turn, task, text, &env).await,
                None => finish_task(
                    hub,
                    crewmate,
                    task,
                    Err("the task ended with nothing to report".into()),
                    vec![],
                ),
            }
            return;
        };
        // Waiting for another agent holds no slot: the child may need the one this agent had.
        drop(slot.take());
        #[cfg(unix)]
        super::takeup::release(hub, &crewmate.id, &task.id);
        let Some(follow_up) = super::delegated::wait(hub, crewmate, task, &child).await else {
            return;
        };
        // The second turn is one more turn of this crewmate: its daily budget is asked again first.
        if !super::budget::before_turn(hub, crewmate, task).await {
            return;
        }
        let Some(s) = super::slots::take(hub, crewmate, task).await else {
            finish_unanswered(hub, crewmate, task);
            return;
        };
        *slot = Some(s);
        let ran = turn.run(task, &follow_up, slot).await;
        if matches!(&ran, Err(e) if e == super::accounts::ENDED) {
            return;
        }
        match super::suspend::after_turn(hub, crewmate, task, slot).await {
            super::suspend::After::No => {}
            super::suspend::After::Parked | super::suspend::After::Ended => return,
        }
        match ran {
            Ok(r) => reply = Some(r),
            Err(e) => {
                finish_task(hub, crewmate, task, Err(e), vec![]);
                return;
            }
        }
    }
}

/// The turn's final reply becomes the task's result: guarded, stored as `reply`, shortened when the
/// crew allows it.
async fn settle_reply(
    turn: &Turn<'_>,
    task: &mut Task,
    reply: String,
    env: &BTreeMap<String, String>,
) {
    let (hub, crewmate) = (turn.hub, turn.crewmate);
    // Every field the reply lands in (`reply`, `reply_full`, `spoken`, `result`) is made from this one text: a value
    // the agent printed (a leased secret, a minted token) is `[secret:NAME]` in all of them.
    let reply = hub.crew.audit.scrubbed_full(&crewmate.id, &reply);
    // The guards read the work tree with git: a dry run has none, and its recording proves no claim either way.
    let reply = match hub.crew.hub_arc().filter(|_| hub.crew.dry_run().is_none()) {
        Some(hub_arc) => match gate_success(&hub_arc, crewmate, task, reply, turn.work_dir).await {
            Gate::Finish(reply) => reply,
            Gate::Handled => return,
        },
        None => reply,
    };
    // Said before the reply is summarized (the summary has no machine line); `finish_task` decides whether it counts.
    if super::action::is_quiet(&reply) {
        task.outcome = Some(crate::crew::store::Outcome::Quiet);
    }
    // The agent's `spoken:` line is for listening: it is not part of the reply, and survives the summary.
    task.spoken = super::spoken::agent_line(&reply).unwrap_or_default();
    task.reply = Some(super::spoken::without_line(&reply));
    let (final_outcome, reply_full, was_summarized) =
        maybe_summarize(hub, crewmate, &task.id, Ok(reply), env).await;
    task.reply_full = reply_full;
    task.summarized = was_summarized;
    finish_task(hub, crewmate, task, final_outcome, vec![]);
}

/// A running turn's cancel handle in `CrewHub::turn_cancels`, removed when the turn ends.
struct TurnRegistration<'a> {
    hub: &'a Hub,
    task_id: String,
}

impl<'a> TurnRegistration<'a> {
    fn new(hub: &'a Hub, task_id: &str, cancel: engine::TurnCancel) -> Self {
        hub.crew
            .turn_cancels
            .lock()
            .insert(task_id.to_string(), cancel);
        Self {
            hub,
            task_id: task_id.to_string(),
        }
    }
}

impl Drop for TurnRegistration<'_> {
    fn drop(&mut self) {
        self.hub.crew.turn_cancels.lock().remove(&self.task_id);
    }
}
