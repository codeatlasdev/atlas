//! A task's turn that the keeper holds (`engine::held`): how it starts under it, how a later hostd takes it up, and what
//! reading its output again does.

use std::collections::BTreeMap;

use super::*;
use crate::crew::runner::slots::Slot;

/// What the keeper held of a turn, until the attempt that is it.
#[cfg(unix)]
pub(super) type Taken = (
    crate::crew::engine::held::Record,
    crate::crew::engine::held::Kept,
    engine::TurnCancel,
);

/// A turn an earlier hostd began, whose engine the keeper held: its output so far is read again, and it goes on.
#[cfg(unix)]
pub(in crate::crew::runner) async fn run_taken_up(
    hub: &Hub,
    crewmate: &Crewmate,
    engine_cfg: &EngineConfig,
    mut task: Task,
    taken: crate::crew::runner::takeup::TakenTurn,
) {
    let crate::crew::runner::takeup::TakenTurn {
        record,
        kept,
        cancel,
        slot,
        ..
    } = taken;
    let pane_key = pane::key(&crewmate.id, &task.id);
    let ctx = Ctx::of(hub, &crewmate.id);
    let (hook_port, hook_token) = ctx.hook_endpoint(hub, &crewmate.id, &task.id);
    let tickets = crate::crew::runner::suspend::TicketGuard::new(hub, &crewmate.id, &task.id, None);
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
pub(super) async fn conclude(
    turn: &Turn<'_>,
    mut task: Task,
    ran: Result<(String, BTreeMap<String, String>), String>,
    mut slot: Option<Slot>,
) {
    let (hub, crewmate, work_dir) = (turn.hub, turn.crewmate, turn.work_dir);
    // This hostd handed over: the task is the successor's, and nothing of it is recorded or sent from here.
    if hub.crew.handoff.is_over() {
        return;
    }
    // The task waited for an engine account and ended there (stopped, cancelled): it is recorded, nothing more runs.
    if matches!(&ran, Err(e) if e == crate::crew::runner::accounts::ENDED) {
        drop(slot);
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return;
    }
    // The run ended at a held call that waits for the owner with nothing running: the task is parked on its card.
    match crate::crew::runner::suspend::after_turn(hub, crewmate, &mut task, &mut slot).await {
        crate::crew::runner::suspend::After::No => {}
        crate::crew::runner::suspend::After::Parked => return,
        crate::crew::runner::suspend::After::Ended => {
            triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
            return;
        }
    }
    match ran {
        Ok((reply, env)) => {
            // Check for ATLAS_ACTION in the reply.
            let action = crate::crew::runner::cards::parse(hub, crewmate, &task, &reply);
            match (action, hub.crew.hub_arc()) {
                (Some(action), Some(_)) => {
                    match full_bypass::answers_card(hub, crewmate, &task, &action) {
                        // Full bypass asks nobody and the agent has asked enough: what it said is the result.
                        Card::Finish => {
                            let said = crate::crew::runner::action::visible_reply(&reply);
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
            crate::crew::runner::review::attach(hub, crewmate, &mut task, work_dir).await;
            finish_task(hub, crewmate, &mut task, Err(e), vec![]);
        }
    }
    drop(slot);
    triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
}

impl Turn<'_> {
    /// The next attempt is the engine that already runs.
    pub(super) fn is_taken_up(&self) -> bool {
        #[cfg(unix)]
        {
            self.taken.lock().is_some()
        }
        #[cfg(windows)]
        {
            false
        }
    }

    /// A call an earlier hostd already recorded, read again: only what memory held of it is rebuilt.
    pub(super) fn replayed(
        &self,
        task_id: &str,
        finished_calls: &std::sync::atomic::AtomicU64,
        ev: engine::ToolEvent<'_>,
    ) {
        use std::sync::atomic::Ordering::Relaxed;
        match ev {
            engine::ToolEvent::Started { .. } => self.ran_tool.store(true, Relaxed),
            engine::ToolEvent::Finished {
                tool,
                input,
                output,
                failed,
                ..
            } => {
                self.ran_tool.store(true, Relaxed);
                finished_calls.fetch_add(1, Relaxed);
                self.hub
                    .crew
                    .tape
                    .record_finished(task_id, tool, input, output, failed);
            }
            _ => {}
        }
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
            && (!held::holds_engine(&self.engine_cfg.kind) || hub.crew.dry_run().is_some())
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
            gate_nonce: String::new(),
            helper: None,
            permissions: crate::crew::runner::takeup::permissions(hub, self.crewmate, task),
            charged: false,
            settling: false,
            words: None,
        });
        crate::crew::runner::takeup::hold(hub, self.crewmate, task, record, kept, self.hook)
    }

    /// A held turn's gate is kept with it (`held`): the hostd that takes it up goes on with the same tally.
    pub(super) fn gate_nonce(&self, held: Option<&crate::crew::engine::held::Held>) -> String {
        match held {
            Some(h) => h.gate(&self.hub.crew.approvals, self.pane_key),
            None => self.hub.crew.approvals.gate_begin(self.pane_key),
        }
    }

    /// The turn's cancel handle, and what holds it: those of the turn taken up, or new ones.
    pub(super) fn turn_handles(
        &self,
        task: &Task,
        session: &crate::crew::store::CrewmateSession,
        taken: Option<Taken>,
    ) -> (
        engine::TurnCancel,
        Option<std::sync::Arc<crate::crew::engine::held::Held>>,
    ) {
        let (record, kept, cancel) = match taken {
            Some((record, kept, cancel)) => (Some(record), Some(kept), cancel),
            None => (None, None, engine::TurnCancel::for_turn()),
        };
        let held = self.held_turn(task, session, &cancel, record, kept);
        (cancel, held)
    }
}
