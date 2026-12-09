//! A held tool call that ends the run and lets the engine session continue after the answer (#712, R15).
//!
//! The live wait of `approval::decide` lasts `approvals.suspend_after_s` (120 s by default; none when nobody can answer
//! now). After that the call is **suspended**: [`begin`] answers the engine's hook with a deny that stops the turn (claude's
//! `interrupt`, omp's abort), parks the prompt in `approvals::State`, and the turn ends. The runner then calls
//! [`after_turn`]: the task is stored `waiting_action` with a [`TaskAction::Approval`] card (the call, what held it, the engine
//! session pin, the expiry), the agent slot goes back, and a [`watch`] task (a future, not a process) waits for the answer.
//!
//! Nothing runs while it waits, and the crewmate's other tasks run (each in a work tree of its own; a crewmate that has only
//! one tree, no Git project, holds its queue, [`hold_queue`]). The answer, or the policy changing under the call, settles it:
//! the card gets its `decision`, the task goes back to the **head** of its crewmate's queue, and the next turn is
//! [`resume_from_card`]: the engine's own `--resume` on the pinned session, a prompt that says what the owner decided, and for
//! an allow a one-shot ticket (`approval::Ticket`) so exactly that call, held by the same rule, passes `decide` again.
//!
//! The call is decided again when the owner answers: a `deny` rule wins over a day-old allow, a call another rule holds now
//! asks again. An unanswered call ends the task `failed` with `crew.approval.expired` after `approvals.expires_hours`.
//! A restart loses nothing: the card is the record, [`reopen_all`] announces the prompts again with the same request ids.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::outcome::{audit_task, broadcast_task, finish_task, persist};
use crate::agents::{Answer, ApproveScope, Prompt};
use crate::crew::actor::Actor;
use crate::crew::approval::{self, Auto, Reply, Ticket};
use crate::crew::approval_records::{self, EventFields, Held};
use crate::crew::engine;
use crate::crew::policy::Effect;
use crate::crew::run_events::RunEvent;
use crate::crew::store::{
    ApprovalDecision, Crewmate, CrewmateSession, ProjectRef, SessionPin, Task, TaskAction,
    TaskState, WaitingOn,
};
use crate::crew::{events, now_s, pane};
use crate::server::Hub;

/// The most a held call's input may weigh to be stored in the card: a larger call keeps the live wait.
const MAX_INPUT: usize = 256 * 1024;
/// How long the engine has to end the turn itself before hostd kills it.
const GRACE: Duration = Duration::from_secs(10);

/// What the engine reads as the reason of the deny that ends its run.
pub(crate) const PAUSED_MESSAGE: &str = "Suspended: this call is held for the owner and your run is ending. Stop now; do not retry it or work around it. You will be told what the owner decided when the task continues.";

/// `Task::error_code` of a task whose held call nobody answered in time.
pub(crate) const CODE_EXPIRED: &str = "crew.approval.expired";
/// The stable name of a card of a suspended call.
pub(crate) const CODE_SUSPENDED: &str = "crew.approval.suspended";
/// `Task::error_code` of a task whose engine session could not be found again.
pub(crate) const CODE_NO_SESSION: &str = "crew.approval.session_gone";

/// A held call, as `decide` has it when the live wait ends.
pub(crate) struct Call {
    pub crewmate_id: String,
    pub task_id: String,
    pub payload: Value,
    pub req: String,
    pub action_hash: String,
    pub rail: Option<String>,
    /// The rule that held it as the event carries it (`{id, label, reason, scope}`).
    pub rule: Option<Value>,
    pub rule_id: Option<String>,
    pub created_at: u64,
    pub expires_at: u64,
    /// Nobody could answer when it was held.
    pub nobody: bool,
}

/// A call that ended its turn, waiting in `approvals::State` for the runner to park the task.
pub(crate) struct Suspension {
    call: Call,
    prompt: Prompt,
}

/// May a held call of `pane`'s task end the run? Only a headless engine that resumes its sessions (`suspend` in
/// `data/agents.json`), asked through its own hook, with a call small enough to keep whole.
pub(crate) fn can_suspend(hub: &Hub, agent: &str, pane: &str, payload: &Value) -> bool {
    let Some(c) = pane::crewmate_id(pane).and_then(|id| hub.crew.store.load_crewmate(id).ok())
    else {
        return false;
    };
    let Some(e) = &c.engine else {
        return false;
    };
    e.kind == agent
        && engine::suspends(&e.kind)
        && payload["tool_input"].to_string().len() <= MAX_INPUT
        && approval::task_of(hub, pane).is_some()
}

/// The live wait of `call` is over and its run ends: remember it for the runner, tell the engine to stop. The reply is what
/// the hook answers.
pub(crate) fn begin(hub: &Arc<Hub>, call: Call, prompt: Prompt) -> Reply {
    let tool = call.payload["tool_name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let (crewmate_id, task_id, req) = (
        call.crewmate_id.clone(),
        call.task_id.clone(),
        call.req.clone(),
    );
    let engine_kind = hub
        .crew
        .store
        .load_crewmate(&crewmate_id)
        .ok()
        .and_then(|c| c.engine.map(|e| e.kind))
        .unwrap_or_default();
    let after_ms = now_s().saturating_sub(call.created_at) * 1000;
    let why = if call.nobody {
        "nobody_can_answer"
    } else {
        "timeout_live"
    };
    let rule = call.rule_id.clone();
    let hash = call.action_hash.clone();
    let (created_at, expires_at) = (call.created_at, call.expires_at);
    let record = |kind: &str, f: Value| hub.crew.audit.record(Some(&crewmate_id), kind, f);
    let h = Held {
        id: &req,
        task: &task_id,
        tool: &tool,
        action_hash: &hash,
        rule: rule.as_deref(),
        created_at,
        expires_at,
        reasked_of: None,
    };
    if let Err(second) = hub
        .crew
        .approvals
        .try_suspend(&task_id, Suspension { call, prompt })
    {
        // Another call of this turn suspended it first: this one is made again after the resume.
        hub.agents.forget(&req);
        approval_records::expired(&hub.crew.store, &crewmate_id, &h, "superseded");
        drop(second);
        return Reply::suspended(PAUSED_MESSAGE.to_string());
    }
    approval_records::suspended(&hub.crew.store, &crewmate_id, &h, &engine_kind);
    record(
        "approval_suspended",
        json!({"task_id": task_id, "req": req, "tool": tool, "action_hash": hash, "rule": rule,
               "engine": engine_kind, "after_ms": after_ms, "why": why}),
    );
    hub.agents.mark_suspended(&req);
    // The engine ends the turn itself (claude on `interrupt`, omp on the abort the turn sends when asked); the kill is
    // for one that does not.
    let cancel = hub.crew.turn_cancels.lock().get(&task_id).cloned();
    if let Some(cancel) = cancel {
        cancel.stop();
        tokio::spawn(async move {
            tokio::time::sleep(GRACE).await;
            cancel.fire();
        });
    }
    Reply::suspended(PAUSED_MESSAGE.to_string())
}

/// What the end of a turn was.
pub(super) enum After {
    /// An ordinary end: the caller goes on.
    No,
    /// The task is parked on its card; nothing more runs for it now (and it did not finish).
    Parked,
    /// The run ended at a held call that could not be suspended: the task failed.
    Ended,
}

/// The turn of `task` ended. When it ended at a held call (`decide` stopped it), park the task. `slot` goes back.
pub(super) fn after_turn(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    slot: &mut Option<super::slots::Slot>,
) -> After {
    let Some(s) = hub.crew.approvals.take_suspension(&task.id) else {
        return After::No;
    };
    drop(slot.take());
    let Suspension { call, prompt } = s;
    let tool = call.payload["tool_name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let kind = crewmate
        .engine
        .as_ref()
        .map(|e| e.kind.clone())
        .unwrap_or_default();
    let session = hub.crew.store.load_session(&crewmate.id);
    let pin = SessionPin {
        engine: kind,
        id: session.session_id.clone(),
        file: session.session_file.clone(),
    };
    if pin.id.is_none() && pin.file.is_none() {
        // The engine's session is unknown: nothing to continue. The call is denied and the task ends by name.
        hub.agents.forget(&call.req);
        approval_records::expired(
            &hub.crew.store,
            &crewmate.id,
            &Held {
                id: &call.req,
                task: &task.id,
                tool: &tool,
                action_hash: &call.action_hash,
                rule: call.rule_id.as_deref(),
                created_at: call.created_at,
                expires_at: call.expires_at,
                reasked_of: None,
            },
            "no_session",
        );
        task.action = None;
        task.error_code = Some(CODE_NO_SESSION.to_string());
        finish_task(
            hub,
            crewmate,
            task,
            Err(atlas_i18n::t_in!(
                hub.crew.telegram.lang(),
                "cmd_hostd_approval_session_gone"
            )),
            vec![],
        );
        return After::Ended;
    }
    // The task owns that session now: the next task of this crewmate starts its own instead of continuing a half-done one.
    let _ = hub
        .crew
        .store
        .save_session(&crewmate.id, &CrewmateSession::default());
    let holds_queue = !matches!(crewmate.project, Some(ProjectRef::Git { .. }));
    let action = TaskAction::Approval {
        req: call.req.clone(),
        tool: tool.clone(),
        tool_input: call.payload["tool_input"].clone(),
        action_hash: call.action_hash.clone(),
        rail: call.rail.clone(),
        rule: call.rule.clone(),
        created_at: call.created_at,
        suspended_at: now_s(),
        expires_at: call.expires_at,
        session: pin,
        holds_queue,
        decision: None,
        code: CODE_SUSPENDED.to_string(),
        reason: "A tool call waits for the owner's answer and nothing runs meanwhile; the task continues when it is answered."
            .to_string(),
    };
    let wait = WaitingOn::approval(&call.req);
    task.state = TaskState::WaitingAction;
    task.action = Some(action.clone());
    task.waiting_for = None;
    task.run.waiting_on = Some(wait.clone());
    // The state, the card and what it waits on are one write, so no client sees a parked task that waits on nothing (the
    // runner's own copy of the task does not carry `waiting_on`: the hook route wrote it).
    let stored = hub.crew.store.update_task(&crewmate.id, &task.id, |t| {
        t.state = TaskState::WaitingAction;
        t.action = Some(action.clone());
        t.waiting_for = None;
        t.run.waiting_on = Some(wait);
        Ok(())
    });
    match stored {
        Ok(Some((t, ()))) => hub.broadcast_task(&crewmate.id, &t),
        _ => {
            let _ = persist(hub, &crewmate.id, task);
            broadcast_task(hub, &crewmate.id, task);
        }
    }
    if holds_queue {
        super::hold_queue(hub, &crewmate.id, &task.id);
    }
    // Nobody saw the live prompt: tell the owner through the one notification path.
    if call.nobody {
        crate::crew::notify::notify(
            hub,
            crate::crew::notify::Report::parked(&crewmate.id, &crewmate.name, task, &action),
        );
    }
    match hub.crew.hub_arc() {
        Some(h) => spawn_watch(h, crewmate.id.clone(), task.id.clone(), prompt),
        None => hub.agents.forget(&call.req),
    }
    After::Parked
}

fn spawn_watch(hub: Arc<Hub>, crewmate_id: String, task_id: String, prompt: Prompt) {
    tokio::spawn(async move { watch(hub, crewmate_id, task_id, prompt).await });
}

/// The card of a task that waits suspended, as the store has it.
fn card_of(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<(Task, TaskAction)> {
    let t = hub.crew.store.task(crewmate_id, task_id)?;
    match (&t.state, &t.action) {
        (TaskState::WaitingAction, Some(a @ TaskAction::Approval { decision: None, .. })) => {
            let a = a.clone();
            Some((t, a))
        }
        _ => None,
    }
}

/// Wait for the answer of a suspended call, for its expiry and for the policy changing under it. A future, not a process.
async fn watch(hub: Arc<Hub>, crewmate_id: String, task_id: String, mut prompt: Prompt) {
    let mut changes = hub.crew.approvals.subscribe();
    // The rule that decided the call by itself when the policy changed under it.
    let mut woken: Option<crate::crew::policy::Hit> = None;
    loop {
        let Some((task, TaskAction::Approval { expires_at, .. })) =
            card_of(&hub, &crewmate_id, &task_id)
        else {
            // Cancelled or ended meanwhile: nothing waits.
            hub.agents.forget(&prompt.req);
            return;
        };
        let left = expires_at.saturating_sub(hub.crew.approvals.now());
        if left == 0 {
            expire(&hub, &crewmate_id, &task, &prompt);
            return;
        }
        tokio::select! {
            a = prompt.answer() => match a {
                Some(a) => match answered(&hub, &crewmate_id, task, &prompt, a, woken.take()) {
                    Next::Done => return,
                    Next::Asked(p) => prompt = p,
                },
                // Taken away: the task was cancelled.
                None => return,
            },
            () = tokio::time::sleep(Duration::from_secs(left)) => {}
            changed = changes.changed() => {
                if changed.is_err() {
                    return;
                }
                let device = changes.borrow_and_update().device.clone();
                woken = reclassify(&hub, &crewmate_id, &task, &prompt.req, device);
            }
        }
    }
}

fn payload_of(tool: &str, input: &Value) -> Value {
    json!({"tool_name": tool, "tool_input": input})
}

/// The mode, the crew's settings, the policy or a grant moved: the call may run, or end, now. The rule that decided, if one.
fn reclassify(
    hub: &Hub,
    crewmate_id: &str,
    task: &Task,
    req: &str,
    device: String,
) -> Option<crate::crew::policy::Hit> {
    let Some(TaskAction::Approval {
        tool, tool_input, ..
    }) = &task.action
    else {
        return None;
    };
    let pane = pane::key(crewmate_id, &task.id);
    let payload = payload_of(tool, tool_input);
    let (allow, source, hit) = match approval::classify_pane(hub, &pane, &payload) {
        Auto::Allow(source) => (true, source, None),
        Auto::Rule(hit) if hit.effect == Effect::Allow => (true, "policy", Some(hit)),
        Auto::Rule(hit) if hit.effect == Effect::Deny => (false, "policy", Some(hit)),
        _ => return None,
    };
    hub.agents.resolve(
        req,
        Answer {
            allow,
            by: device,
            scope: ApproveScope::Once,
            comment: None,
            source,
            voice: None,
            hash_bound: false,
        },
    );
    hit
}

enum Next {
    Done,
    /// The call is held by something else now: it asks again, on this prompt.
    Asked(Prompt),
}

/// The audit line every ending of a suspended call leaves (`approval_decision`).
fn audit_decision(
    hub: &Hub,
    crewmate_id: &str,
    task: &Task,
    card: &Card,
    d: &ApprovalDecision,
    hash_bound: Option<bool>,
) {
    let mut f = serde_json::Map::new();
    f.insert("req".into(), json!(card.req));
    f.insert("task_id".into(), json!(task.id));
    f.insert("tool".into(), json!(card.tool));
    f.insert("tool_input".into(), card.input.clone());
    f.insert(
        "decision".into(),
        json!(if d.allow { "allow" } else { "deny" }),
    );
    f.insert("source".into(), json!(d.source));
    f.insert(
        "actor".into(),
        Actor::of_decision(&d.source, Some(&d.by), d.rule.as_deref()).to_value(),
    );
    if !d.by.is_empty() {
        f.insert("device".into(), json!(d.by));
    }
    f.insert(
        "wait_ms".into(),
        json!(d.at.saturating_sub(card.created_at) * 1000),
    );
    f.insert("suspended".into(), json!(true));
    if let Some(r) = &card.rail {
        f.insert("rail".into(), json!(r));
    }
    if let Some(r) = &d.rule {
        f.insert("rule".into(), json!(r));
    }
    if let Some(c) = &d.comment {
        f.insert("comment".into(), json!(c));
    }
    if let Some(b) = hash_bound {
        f.insert("hash_bound".into(), json!(b));
    }
    hub.crew
        .audit
        .record(Some(crewmate_id), "approval_decision", Value::Object(f));
}

/// The fields of a [`TaskAction::Approval`] a settle needs, copied out.
struct Card {
    req: String,
    tool: String,
    input: Value,
    hash: String,
    rail: Option<String>,
    rule: Option<Value>,
    created_at: u64,
    expires_at: u64,
}

impl Card {
    fn of(a: &TaskAction) -> Option<Self> {
        let TaskAction::Approval {
            req,
            tool,
            tool_input,
            action_hash,
            rail,
            rule,
            created_at,
            expires_at,
            ..
        } = a
        else {
            return None;
        };
        Some(Self {
            req: req.clone(),
            tool: tool.clone(),
            input: tool_input.clone(),
            hash: action_hash.clone(),
            rail: rail.clone(),
            rule: rule.clone(),
            created_at: *created_at,
            expires_at: *expires_at,
        })
    }

    fn rule_id(&self) -> Option<&str> {
        self.rule.as_ref().and_then(|r| r["id"].as_str())
    }

    fn held<'a>(&'a self, task_id: &'a str) -> Held<'a> {
        Held {
            id: &self.req,
            task: task_id,
            tool: &self.tool,
            action_hash: &self.hash,
            rule: self.rule_id(),
            created_at: self.created_at,
            expires_at: self.expires_at,
            reasked_of: None,
        }
    }
}

/// An answer reached the suspended call: decide it again as of now, settle it, queue the task.
fn answered(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task: Task,
    prompt: &Prompt,
    a: Answer,
    woken: Option<crate::crew::policy::Hit>,
) -> Next {
    let Some(card) = task.action.as_ref().and_then(Card::of) else {
        return Next::Done;
    };
    let pane = pane::key(crewmate_id, &task.id);
    let payload = payload_of(&card.tool, &card.input);
    let mut allow = a.allow;
    let mut source = a.source.to_string();
    let mut rule = woken
        .as_ref()
        .map(|h| h.id.clone())
        .or_else(|| card.rule_id().map(str::to_string));
    // A person who allows a call a day later is allowing it under today's rules.
    if a.allow && a.source == "person" {
        let now = approval::classify_pane(hub, &pane, &payload);
        let asks_again = match &now {
            Auto::Rule(hit) if hit.effect == Effect::Deny => {
                allow = false;
                source = "policy".into();
                rule = Some(hit.id.clone());
                false
            }
            Auto::Rule(hit) if hit.effect == Effect::Hold => {
                card.rule_id() != Some(hit.id.as_str())
            }
            Auto::Hold(rail) => card.rail.as_deref() != *rail || card.rule_id().is_some(),
            _ => false,
        };
        if asks_again {
            return ask_again(hub, crewmate_id, &task, prompt, &card, &now, &payload);
        }
    }
    let comment = a
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(|c| c.chars().take(approval::MAX_COMMENT).collect::<String>());
    if allow && a.scope == ApproveScope::Task && card.rail.is_none() && card.rule.is_none() {
        approval::install_grant(hub, &pane, crewmate_id, &card.tool, &card.input, &a.by);
    }
    let decision = ApprovalDecision {
        allow,
        source: source.clone(),
        by: a.by.clone(),
        comment,
        rule: rule.clone(),
        at: hub.crew.approvals.now(),
    };
    audit_decision(
        hub,
        crewmate_id,
        &task,
        &card,
        &decision,
        (a.source == "person").then_some(a.hash_bound),
    );
    approval_records::decided(
        &hub.crew.store,
        crewmate_id,
        &card.held(&task.id),
        if allow { "allow" } else { "deny" },
        &Actor::of_decision(&source, Some(&a.by), rule.as_deref()),
        (a.source == "person").then_some(a.hash_bound),
    );
    hub.agents.finish(prompt, &Some(a));
    hub.crew.runs.emit_for_task(
        hub,
        crewmate_id,
        &task.id,
        RunEvent::ApprovalResolved {
            req: card.req.clone(),
            decision: if allow { "allow" } else { "deny" }.to_string(),
            source,
        },
    );
    // Decided: the task waits in its crewmate's queue, at the head, to continue (`resume_from_card`).
    let stored = hub.crew.store.update_task(crewmate_id, &task.id, |t| {
        if let Some(TaskAction::Approval { decision: d, .. }) = &mut t.action {
            *d = Some(decision.clone());
        }
        t.state = TaskState::Queued;
        t.run.waiting_on = None;
        Ok(())
    });
    super::release_queue(hub, crewmate_id, &task.id);
    if let Ok(Some((t, ()))) = stored {
        hub.broadcast_task(crewmate_id, &t);
        if let Ok(c) = hub.crew.store.load_crewmate(crewmate_id) {
            super::enqueue_front(hub, &c, t);
        }
    }
    Next::Done
}

/// The call the owner allowed is held by something else now: it is asked again, with the same expiry rule.
fn ask_again(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task: &Task,
    prompt: &Prompt,
    card: &Card,
    now: &Auto,
    payload: &Value,
) -> Next {
    let (rail, rule) = match now {
        Auto::Hold(r) => (r.map(str::to_string), None),
        Auto::Rule(h) => (None, Some(h.event())),
        Auto::Allow(_) => (None, None),
    };
    let pane = pane::key(crewmate_id, &task.id);
    let engine_kind = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .ok()
        .and_then(|c| c.engine.map(|e| e.kind))
        .unwrap_or_default();
    let created_at = now_s();
    let expires_at = created_at + hub.crew.policy.approvals().expires.as_secs();
    let hash = card.hash.clone();
    let opened = hub.agents.open_as(
        None,
        &pane,
        &engine_kind,
        payload,
        true,
        rail.as_deref(),
        rule.clone(),
        Some(approval_records::event_fields(&EventFields {
            action_hash: &hash,
            expires_at,
            created_at,
            reasked_of: Some(&card.req),
            suspendable: true,
            suspended: true,
        })),
    );
    let Some(new) = opened else {
        return Next::Done;
    };
    hub.agents.finish(prompt, &None);
    approval_records::expired(
        &hub.crew.store,
        crewmate_id,
        &card.held(&task.id),
        "reclassified",
    );
    let rule_id = rule
        .as_ref()
        .and_then(|r| r["id"].as_str())
        .map(str::to_string);
    let line = Held {
        id: &new.req,
        task: &task.id,
        tool: &card.tool,
        action_hash: &hash,
        rule: rule_id.as_deref(),
        created_at,
        expires_at,
        reasked_of: Some(&card.req),
    };
    approval_records::asked(&hub.crew.store, crewmate_id, &line);
    approval_records::suspended(&hub.crew.store, crewmate_id, &line, &engine_kind);
    hub.crew.audit.record(
        Some(crewmate_id),
        "approval_reasked",
        json!({"task_id": task.id, "req": card.req, "new_req": new.req, "tool": card.tool,
               "why": "held_by_another_rule", "rule": rule_id, "rail": rail}),
    );
    let new_req = new.req.clone();
    let stored = hub.crew.store.update_task(crewmate_id, &task.id, |t| {
        if let Some(TaskAction::Approval {
            req,
            rail: r,
            rule: ru,
            created_at: c,
            expires_at: e,
            ..
        }) = &mut t.action
        {
            *req = new_req.clone();
            *r = rail.clone();
            *ru = rule.clone();
            *c = created_at;
            *e = expires_at;
        }
        t.run.waiting_on = Some(WaitingOn::approval(&new_req));
        Ok(())
    });
    if let Ok(Some((t, ()))) = stored {
        hub.broadcast_task(crewmate_id, &t);
    }
    Next::Asked(new)
}

/// Nobody answered in time: the call is denied and the task ends, as every unanswered card does.
fn expire(hub: &Arc<Hub>, crewmate_id: &str, task: &Task, prompt: &Prompt) {
    let Some(card) = task.action.as_ref().and_then(Card::of) else {
        return;
    };
    let pane = pane::key(crewmate_id, &task.id);
    approval_records::expired(
        &hub.crew.store,
        crewmate_id,
        &card.held(&task.id),
        "timeout",
    );
    let d = ApprovalDecision {
        allow: false,
        source: "timeout".into(),
        by: String::new(),
        comment: None,
        rule: card.rule_id().map(str::to_string),
        at: hub.crew.approvals.now(),
    };
    audit_decision(hub, crewmate_id, task, &card, &d, None);
    hub.agents.finish(prompt, &None);
    hub.crew.runs.emit_for_task(
        hub,
        crewmate_id,
        &task.id,
        RunEvent::ApprovalResolved {
            req: card.req.clone(),
            decision: "timeout".into(),
            source: "none".into(),
        },
    );
    hub.broadcast(events::approval_unanswered(
        crewmate_id,
        &task.id,
        &card.tool,
    ));
    super::release_queue(hub, crewmate_id, &task.id);
    let Ok(crewmate) = hub.crew.store.load_crewmate(crewmate_id) else {
        return;
    };
    let mut t = task.clone();
    t.action = None;
    t.run.waiting_on = None;
    t.error_code = Some(CODE_EXPIRED.to_string());
    finish_task(
        hub,
        &crewmate,
        &mut t,
        Err(atlas_i18n::t_in!(
            hub.crew.telegram.lang(),
            "cmd_hostd_approval_expired"
        )),
        vec![],
    );
    hub.crew.approvals.forget(&pane);
    crate::crew::triggers::on_task_finished(hub, crewmate_id, &t.id, t.state);
}

/// The suspended task of `crewmate_id` that `task_id` names was cancelled: it ends like any cancelled task. `false`: it is
/// no such task.
pub(crate) fn cancel_card(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    let Some((task, action)) = card_of(hub, crewmate_id, task_id) else {
        return false;
    };
    let Some(card) = Card::of(&action) else {
        return false;
    };
    hub.agents.forget(&card.req);
    approval_records::expired(
        &hub.crew.store,
        crewmate_id,
        &card.held(task_id),
        "cancelled",
    );
    super::release_queue(hub, crewmate_id, task_id);
    let ended = hub.crew.store.update_task(crewmate_id, task_id, |t| {
        t.state = TaskState::Cancelled;
        t.finished_at = Some(now_s());
        t.run.waiting_on = None;
        Ok(())
    });
    hub.crew.approvals.forget(&pane::key(crewmate_id, &task.id));
    if let Ok(Some((t, ()))) = ended {
        audit_task(hub, crewmate_id, "task_finished", &t);
        hub.broadcast_task(crewmate_id, &t);
        crate::crew::delegation::child_ended(hub, crewmate_id, task_id);
        hub.crew.delegations.wake(task_id);
    }
    true
}

/// At start: every task parked on a suspended call asks again on the prompt it had, with the same request id and the same
/// expiry, and its watcher starts again. A call whose time ran out while hostd was down ends now.
pub(crate) fn reopen_all(hub: &Arc<Hub>) {
    for c in hub.crew.store.list_crewmates() {
        let Some(kind) = c.engine.as_ref().map(|e| e.kind.clone()) else {
            continue;
        };
        for t in hub
            .crew
            .store
            .read_tasks(&c.id, crate::crew::store::default_task_limit())
        {
            let Some((task, action)) = card_of(hub, &c.id, &t.id) else {
                continue;
            };
            let Some(card) = Card::of(&action) else {
                continue;
            };
            let TaskAction::Approval { holds_queue, .. } = &action else {
                continue;
            };
            let pane = pane::key(&c.id, &task.id);
            let payload = payload_of(&card.tool, &card.input);
            let opened = hub.agents.open_as(
                Some(&card.req),
                &pane,
                &kind,
                &payload,
                true,
                card.rail.as_deref(),
                card.rule.clone(),
                Some(approval_records::event_fields(&EventFields {
                    action_hash: &card.hash,
                    expires_at: card.expires_at,
                    created_at: card.created_at,
                    reasked_of: None,
                    suspendable: true,
                    suspended: true,
                })),
            );
            let Some(prompt) = opened else {
                continue;
            };
            if *holds_queue {
                super::hold_queue(hub, &c.id, &task.id);
            }
            spawn_watch(hub.clone(), c.id.clone(), task.id.clone(), prompt);
        }
    }
}

/// Whether `task` waits in the queue with the owner's decision on a suspended call: its next run continues the session.
pub(super) fn is_resume(task: &Task) -> bool {
    matches!(
        &task.action,
        Some(TaskAction::Approval {
            decision: Some(_),
            ..
        })
    )
}

/// Another task of `crewmate_id` waits suspended in the crewmate's own work tree, which a task starting now must not take.
pub(super) fn tree_taken(hub: &Hub, crewmate_id: &str, except: &str) -> bool {
    let iso = hub.crew.store.isolated(crewmate_id);
    let main = crate::crew::project::task_tree(&hub.crew.dir, crewmate_id, None, iso.as_ref());
    hub.crew
        .store
        .read_tasks(crewmate_id, crate::crew::store::default_task_limit())
        .iter()
        .filter(|t| t.id != except)
        .filter(|t| matches!(&t.action, Some(TaskAction::Approval { .. })))
        .filter(|t| matches!(t.state, TaskState::WaitingAction | TaskState::Queued))
        .any(|t| {
            crate::crew::project::task_tree(&hub.crew.dir, crewmate_id, Some(&t.id), iso.as_ref())
                == main
        })
}

/// What the continued run needs.
pub(super) struct Resume {
    pub prompt: String,
    pub session: CrewmateSession,
}

/// The queued task carries the owner's decision on its suspended call: the prompt that tells the agent, the pinned session,
/// and for an allow the ticket that lets exactly that call through. The card is spent.
pub(super) fn resume_from_card(hub: &Hub, crewmate: &Crewmate, task: &mut Task) -> Option<Resume> {
    let Some(TaskAction::Approval {
        req,
        tool,
        tool_input,
        action_hash,
        rail,
        rule,
        session,
        created_at,
        decision: Some(d),
        ..
    }) = task.action.take()
    else {
        return None;
    };
    let pane = pane::key(&crewmate.id, &task.id);
    let summary = summary_of(&tool, &tool_input);
    let mut prompt;
    if d.allow {
        hub.crew.approvals.give_ticket(
            &pane,
            Ticket {
                req: req.clone(),
                tool: tool.clone(),
                action_hash,
                rail,
                rule: rule
                    .as_ref()
                    .and_then(|r| r["id"].as_str())
                    .map(str::to_string),
                by: d.by.clone(),
            },
        );
        prompt = format!(
            "The server paused your run while this call waited for the owner, and the owner allowed it:\n  {summary}\nCheck the work tree first: it may have changed meanwhile. Then run exactly that call and continue the task."
        );
    } else {
        prompt = format!(
            "The server paused your run while this call waited, and it was denied:\n  {summary}\n{}Do not run it. Find a safer path, or ask the user, and continue the task.",
            match &d.rule {
                Some(r) if d.source == "policy" => format!("A policy rule ({r}) forbids it.\n"),
                _ => String::new(),
            }
        );
    }
    if let Some(c) = &d.comment {
        prompt.push_str(&format!("\nThe owner said: {c:?}"));
    }
    hub.crew.audit.record(
        Some(&crewmate.id),
        "approval_resumed",
        json!({"task_id": task.id, "req": req, "tool": tool, "decision": if d.allow {"allow"} else {"deny"},
               "source": d.source, "waited_ms": d.at.saturating_sub(created_at) * 1000,
               "engine": session.engine}),
    );
    let at = hub.crew.store.load_session(&crewmate.id).created_at;
    Some(Resume {
        prompt,
        session: session.as_session(if at == 0 { now_s() } else { at }),
    })
}

/// The call on one line for the agent: its tool and the strings of its input, cut.
fn summary_of(tool: &str, input: &Value) -> String {
    let text = input["command"]
        .as_str()
        .or_else(|| input["file_path"].as_str())
        .or_else(|| input["path"].as_str())
        .map(str::to_string)
        .unwrap_or_else(|| input.to_string());
    let one: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(300)
        .collect();
    format!("{tool}: {one}")
}

/// The turn ended: tickets it did not use are void, and audited.
pub(super) fn drop_tickets(hub: &Hub, crewmate_id: &str, task_id: &str) {
    for t in hub
        .crew
        .approvals
        .drop_tickets(&pane::key(crewmate_id, task_id))
    {
        hub.crew.audit.record(
            Some(crewmate_id),
            "approval_ticket_unused",
            json!({"task_id": task_id, "req": t.req, "tool": t.tool, "action_hash": t.action_hash}),
        );
    }
}
