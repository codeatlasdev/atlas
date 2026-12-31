//! The three hook routes behind the MCP tools `delegate`, `task_status` and `my_tasks`
//! (`POST /crew/<id>/delegate|task_status|my_tasks`, `agents::hook_auth::AGENT_ROUTES`). The caller is the crewmate its own
//! token names (`hook_auth::authorize`), and the task is the one its pane key names: a task that crewmate has, running.

use std::sync::Arc;

use serde_json::{Value, json};

use super::request::Request;
use super::{MAX_DEPTH, Refusal, SOURCE, carve, text};
use crate::crew::policy::Effect;
use crate::crew::store::{Crewmate, Run, Task, TaskAction, TaskState, WaitKind, WaitingOn};
use crate::crew::{now_s, pane};
use crate::server::Hub;

/// `my_tasks` takes at most this many.
const MAX_LIST: usize = 100;
const DEFAULT_LIST: usize = 20;
/// How long after a rename the new name is not an address, in seconds.
const NAME_SETTLES: u64 = 24 * 3600;

/// The crewmate that calls and the running task its pane key names.
fn caller(hub: &Hub, crewmate_id: &str, v: &Value, tool: &str) -> Result<(Crewmate, Task), String> {
    let task = v["pane_key"]
        .as_str()
        .and_then(|p| pane::task_id(p, crewmate_id))
        .and_then(|t| hub.crew.store.task(crewmate_id, t))
        .ok_or_else(|| format!("{tool}: only a crewmate's task can call it (no task pane)"))?;
    let crewmate = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map_err(|_| format!("{tool}: crewmate {crewmate_id} not found"))?;
    Ok((crewmate, task))
}

/// `delegate {to, objective, context?, paths?, wait?, budget?}`.
pub(crate) fn delegate(hub: &Arc<Hub>, crewmate_id: &str, v: &Value) -> Result<Value, String> {
    let (from, parent) = caller(hub, crewmate_id, v, "delegate")?;
    if parent.state != TaskState::Running {
        return Err("delegate: only a task that is running can delegate".into());
    }
    let req = Request::parse(&v["args"])?;
    // Inherits the worst of this crewmate's running tasks, whichever one the pane key names (`lineage::standing_of`).
    let parent = super::lineage::standing_of(hub, &from, parent);
    match start(hub, &from, &parent, &req) {
        Ok(reply) => Ok(reply),
        Err(refusal) => {
            refusal.audit(hub, &from.id, &parent.id, &req.to);
            Err(refusal.message())
        }
    }
}

/// The recipient `to` names for the crewmate `from`: a crewmate id, else the one crewmate of that name (case does not
/// matter). One that somebody who reaches `from` must not know of, or the other way round, is no crewmate at all
/// (`members::same_people`): the handed work and its answer carry both names.
fn recipient(hub: &Hub, from: &str, to: &str) -> Result<Crewmate, Refusal> {
    let mut all = hub.crew.store.list_crewmates();
    all.retain(|c| crate::crew::members::same_people(hub, from, &c.id));
    if let Some(c) = all.iter().find(|c| c.id == to) {
        return Ok(c.clone());
    }
    let named: Vec<&Crewmate> = all
        .iter()
        .filter(|c| c.name.trim().eq_ignore_ascii_case(to.trim()))
        .collect();
    match named.as_slice() {
        // An agent can rename itself (`set_profile`) to a name another crewmate had: a name that has just changed is not
        // an address. The tool's answer carries the id to use.
        [one]
            if one
                .name_changed_at
                .is_some_and(|t| now_s().saturating_sub(t) < NAME_SETTLES) =>
        {
            Err(Refusal::Recipient(format!(
                "delegate: the crewmate named {to:?} changed its name in the last day, so the name is not a safe address: address it by its id ({})",
                one.id
            )))
        }
        [one] => Ok((*one).clone()),
        [] => Err(Refusal::Recipient(format!(
            "delegate: no crewmate of this crew is named or has the id {to:?}. The crew: {}",
            all.iter()
                .map(|c| format!("{} ({})", text::clean_name(&c.name), c.id))
                .collect::<Vec<_>>()
                .join(", ")
        ))),
        many => Err(Refusal::Recipient(format!(
            "delegate: {} crewmates are named {to:?}; use the id of one of them: {}",
            many.len(),
            many.iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

fn start(hub: &Arc<Hub>, from: &Crewmate, parent: &Task, req: &Request) -> Result<Value, Refusal> {
    // One call of this delegator at a time, from the first check to the last write: the cap, the one wait per turn and the
    // carve are read from what the other calls made.
    let _turn = hub.crew.delegation_book.turn(&from.id);
    let store = &hub.crew.store;
    let to = recipient(hub, &from.id, &req.to)?;

    // A crewmate already in the chain that led here, or the delegating one itself, cannot receive the work: A to B to A
    // stops at the second A.
    let mut chain = parent.chain.clone();
    chain.push(from.id.clone());
    if chain.contains(&to.id) {
        return Err(Refusal::Cycle { chain });
    }
    if parent.run.depth + 1 > MAX_DEPTH {
        return Err(Refusal::Depth {
            depth: parent.run.depth,
        });
    }

    // What the sender wrote goes to another agent without the sender's secrets in it.
    let scrub = |s: &str| hub.crew.audit.scrubbed_full(&from.id, s);
    let objective = scrub(&req.objective);
    let context = req.context.as_deref().map(scrub);
    let paths: Vec<String> = req.paths.iter().map(|p| scrub(p)).collect();
    let prompt = text::child_prompt(&from.name, &from.id, &objective, context.as_deref(), &paths);

    // The same work asked again by the same task (a turn resumed after a crash between the child's record and the wait):
    // the child that exists, not a second one.
    let existing = super::children_of(hub, &from.id)
        .into_iter()
        .find(|(owner, t)| {
            *owner == to.id
                && t.prompt == prompt
                && t.run.parent.as_ref().is_some_and(|p| p.task == parent.id)
        });
    if let Some((_, child)) = existing {
        return repeat(hub, from, parent, &to, &child, req.wait);
    }

    if req.wait {
        if from.engine.is_none() {
            return Err(Refusal::NoEngine);
        }
        // The stored record: the route that recorded the earlier wait wrote it there, not on this copy.
        if let Some(WaitingOn {
            kind: WaitKind::Child,
            reference,
        }) = store
            .task(&from.id, &parent.id)
            .and_then(|t| t.run.waiting_on)
        {
            return Err(Refusal::AlreadyWaiting { child: reference });
        }
    }

    // What will bind the child: what bound its ancestors, as of now (kept with the task, `lineage::snapshot`).
    let inherited = super::lineage::snapshot(hub, from, parent);

    // Who may delegate to whom: the owner's, default hold. A policy file that cannot be read holds it.
    let policy = hub.crew.policy.delegation();
    let mut decision = match &policy {
        Ok(p) => p.decide(&from.id, &to.id),
        Err(e) => crate::crew::policy::delegation::held(&format!(
            "the crew's policy file cannot be read ({e}): the owner approves each delegation until it is repaired"
        )),
    };
    if decision.effect == Effect::Deny {
        return Err(Refusal::Policy {
            rule: decision.rule,
            reason: decision.reason,
        });
    }
    // An engine that cannot ask runs unattended: hostd cannot hold its calls, so the lineage's mode and rules cannot be
    // applied to it. Only the owner can say that is fine.
    if !super::lineage::binds(hub, &to, &inherited) {
        let why = format!(
            "{} cannot ask for approval, so the permission mode and the policy rules of the crewmate that delegated this ({}) cannot bind it: it runs unattended.",
            crate::crew::runner::unattended::engine_of(&to),
            text::clean_name(&from.name)
        );
        match decision.effect {
            Effect::Allow => {
                decision.effect = Effect::Hold;
                decision.reason = format!("{why} Allow runs it anyway.");
            }
            _ => decision.reason = format!("{} {why}", decision.reason),
        }
    }

    // A delegating task in Bypass never waits for a person: a delegation the policy holds is queued.
    if decision.effect == Effect::Hold && crate::crew::bypass::is_on(hub, from, parent) {
        crate::crew::bypass::audit(
            hub,
            &from.id,
            &parent.id,
            "delegation",
            json!({"to_crewmate": to.id, "rule": decision.rule}),
        );
        decision.effect = Effect::Allow;
    }

    let now = now_s();
    let max = policy
        .as_ref()
        .map_or(crate::crew::policy::delegation::DEFAULT_MAX_PER_HOUR, |p| {
            p.per_hour()
        });
    let hour_ago = now.saturating_sub(3600);
    let made = super::children_of(hub, &from.id)
        .iter()
        .filter(|(_, t)| t.ts >= hour_ago)
        .count();
    if made >= max as usize {
        return Err(Refusal::Rate { max });
    }

    let carve = carve::of(hub, from, parent, &req.budget)?;

    let held = decision.effect == Effect::Hold;
    let mut child = Task::new(SOURCE, prompt);
    child.ts = now;
    child.tz = parent.tz.clone();
    child.started_by = Some(crate::crew::policy::Origin::Delegated);
    // Read-only travels down: the child of a read-only task cannot do what its parent may not, and a parent may ask for it.
    child.read_only = parent.read_only || req.read_only;
    let child_read_only = child.read_only;
    // Taint travels with the work: what a stranger's text started stays under the rail that holds every call for a
    // person, however many agents it passes through.
    let tainted = parent.taint().is_some();
    child.no_auto = tainted;
    child.run = Run {
        budget: carve.clone(),
        inherited: Some(inherited),
        ..Run::derived_from(&from.id, parent)
    };
    child.chain = chain;
    if held {
        child.state = TaskState::WaitingAction;
        child.action = Some(TaskAction::Delegation {
            from_crewmate: from.id.clone(),
            from_name: from.name.clone(),
            from_task: parent.id.clone(),
            objective: text::card_objective(&objective),
            context: context
                .as_deref()
                .map(text::card_context)
                .unwrap_or_default(),
            context_chars: context
                .as_deref()
                .map_or(0, |c| u32::try_from(c.chars().count()).unwrap_or(u32::MAX)),
            paths: paths.iter().map(|p| text::card_line(p)).collect(),
            code: super::CODE_HOLD.to_string(),
            reason: decision.reason.clone(),
        });
    }
    let depth = child.run.depth;
    let child_id = child.id.clone();

    let made = child.clone();
    crate::crew::triggers::gate::gate_delegation(hub, &to.id, now, child)?;
    crate::crew::run_events::delegated(hub, &to.id, &made);
    hub.crew
        .delegation_book
        .add(store, &from.id, &to.id, &child_id);

    if req.wait {
        record_wait(hub, from, parent, &child_id);
    }
    hub.crew.audit.record(
        Some(&from.id),
        "delegation",
        json!({
            "task_id": child_id, "from_task": parent.id, "to_crewmate": to.id, "depth": depth,
            "wait": req.wait, "held": held, "rule": decision.rule, "tainted": tainted,
            "read_only": child_read_only,
            "budget": carve,
        }),
    );
    Ok(json!({
        "task": child_id,
        "to": {"id": to.id, "name": text::clean_name(&to.name)},
        "state": if held { "held" } else { "queued" },
        "held": held,
        "depth": depth,
        "wait": req.wait,
        "budget": carve,
        "next": next_step(req.wait, held, &to.name, &child_id),
    }))
}

/// The delegating task waits for `child_id`: recorded where the runner reads it when the turn ends; a restart keeps it
/// (`runner::recover`).
fn record_wait(hub: &Hub, from: &Crewmate, parent: &Task, child_id: &str) {
    let marked = hub.crew.store.update_task(&from.id, &parent.id, |t| {
        t.run.waiting_on = Some(WaitingOn::child(child_id));
        Ok(())
    });
    match marked {
        Ok(Some((t, ()))) => hub.broadcast(crate::crew::events::task(&from.id, Some(&t))),
        _ => {
            // The delegating task is gone (cancelled and cleaned up): there is nobody to wait.
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {} task {}: cannot record the wait for {child_id}",
                from.id, parent.id
            );
        }
    }
}

/// The answer to a delegation this task already made: the same child, and its wait recorded if `wait` was asked and the
/// earlier call did not get to it.
fn repeat(
    hub: &Hub,
    from: &Crewmate,
    parent: &Task,
    to: &Crewmate,
    child: &Task,
    wait: bool,
) -> Result<Value, Refusal> {
    if wait {
        if from.engine.is_none() {
            return Err(Refusal::NoEngine);
        }
        match hub
            .crew
            .store
            .task(&from.id, &parent.id)
            .and_then(|t| t.run.waiting_on)
        {
            Some(WaitingOn {
                kind: WaitKind::Child,
                reference,
            }) if reference != child.id => {
                return Err(Refusal::AlreadyWaiting { child: reference });
            }
            Some(_) => {}
            None => record_wait(hub, from, parent, &child.id),
        }
    }
    let held = matches!(child.action, Some(TaskAction::Delegation { .. }))
        && child.state == TaskState::WaitingAction;
    Ok(json!({
        "task": child.id,
        "to": {"id": to.id, "name": text::clean_name(&to.name)},
        "state": if held { "held" } else { state_name(child.state) },
        "held": held,
        "depth": child.run.depth,
        "wait": wait,
        "budget": child.run.budget,
        "duplicate": true,
        "next": next_step(wait, held, &to.name, &child.id),
    }))
}

fn state_name(state: TaskState) -> &'static str {
    match state {
        TaskState::Queued => "queued",
        TaskState::Running => "running",
        TaskState::WaitingAction => "waiting_action",
        TaskState::Done => "done",
        TaskState::Failed => "failed",
        TaskState::Cancelled => "cancelled",
    }
}

/// What the agent is told to do next.
fn next_step(wait: bool, held: bool, to: &str, task: &str) -> String {
    let name = text::clean_name(to);
    let hold = if held {
        format!(" {name}'s owner has to approve it first: nothing runs until then.")
    } else {
        String::new()
    };
    if wait {
        format!(
            "Delegated to {name} as task {task}.{hold} End your turn now (a short note is enough): you are resumed with its outcome and its reply when it ends. Do not wait for it inside this turn."
        )
    } else {
        format!(
            "Delegated to {name} as task {task}.{hold} Carry on; read what became of it with task_status {{task: \"{task}\"}} or my_tasks."
        )
    }
}

/// `task_status {task}`: a task this crewmate started (one of its delegations) or one of its own.
pub(crate) fn task_status(hub: &Arc<Hub>, crewmate_id: &str, v: &Value) -> Result<Value, String> {
    // Any task of the crewmate may ask: the status of what it delegated does not depend on which of its tasks delegated.
    let (_, reader) = caller(hub, crewmate_id, v, "task_status")?;
    let id = v["args"]["task"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or("task_status: task is the id of a task")?
        .trim();
    // Never another crewmate's task that this one did not start: the same answer as for a task nobody has.
    let (owner, task) = super::find_task(hub, id)
        .filter(|(owner, t)| {
            owner == crewmate_id
                || (t.source == SOURCE
                    && t.run
                        .parent
                        .as_ref()
                        .is_some_and(|p| p.crewmate == crewmate_id))
        })
        .ok_or_else(|| {
            format!("task_status: no task {id} of yours, and none that you delegated")
        })?;
    let own = owner == crewmate_id;
    let mut out = summary(hub, &owner, &task);
    if super::outcome_of(&task).is_some() {
        let said = text::reply_of(&task, &|s| hub.crew.audit.scrubbed_full(&owner, s));
        if !own && !said.trim().is_empty() {
            // Another crewmate's words: if they came from a stranger, so does what this task does next.
            super::taint_reader(hub, crewmate_id, &reader.id, &task);
        }
        if !said.trim().is_empty() {
            // Another crewmate's words are data to this one; its own are its own.
            out["reply"] = json!(if own {
                said
            } else {
                crate::crew::triggers::untrusted_event(
                    &format!(
                        "the reply of the crewmate {}",
                        text::clean_name(&crewmate_name(hub, &owner))
                    ),
                    &said,
                )
            });
        }
    }
    Ok(out)
}

/// `my_tasks {limit?}`: what this crewmate delegated, newest first.
pub(crate) fn my_tasks(hub: &Arc<Hub>, crewmate_id: &str, v: &Value) -> Result<Value, String> {
    let _ = caller(hub, crewmate_id, v, "my_tasks")?;
    let limit = match &v["args"]["limit"] {
        Value::Null => DEFAULT_LIST,
        n => n
            .as_u64()
            .filter(|n| *n >= 1)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("my_tasks: limit is a whole number of at least 1")?
            .min(MAX_LIST),
    };
    let tasks: Vec<Value> = super::children_of(hub, crewmate_id)
        .into_iter()
        .take(limit)
        .map(|(owner, t)| summary(hub, &owner, &t))
        .collect();
    Ok(json!({ "tasks": tasks }))
}

fn crewmate_name(hub: &Hub, id: &str) -> String {
    hub.crew
        .store
        .load_crewmate(id)
        .map_or_else(|_| id.to_string(), |c| c.name)
}

/// What a caller is told of a task, without its words: state, who, how deep, how it ended.
fn summary(hub: &Hub, owner: &str, t: &Task) -> Value {
    json!({
        "task": t.id,
        "crewmate": {"id": owner, "name": text::clean_name(&crewmate_name(hub, owner))},
        "state": t.state,
        // `held`: the owner has to approve it first.
        "held": matches!(t.action, Some(TaskAction::Delegation { .. })) && t.state == TaskState::WaitingAction,
        "outcome": super::outcome_of(t),
        "depth": t.run.depth,
        "waiting_on": t.run.waiting_on,
        "queued_at": t.ts,
        "started_at": t.started_at,
        "finished_at": t.finished_at,
    })
}

/// The task `task_id` of `crewmate_id` ended (a delegated one, or any): a parent that waits for it takes its next turn.
pub(crate) fn child_ended(hub: &Hub, crewmate_id: &str, task_id: &str) {
    let Some(t) = hub.crew.store.task(crewmate_id, task_id) else {
        return;
    };
    if t.source != SOURCE {
        return;
    }
    crate::crew::run_events::delegated(hub, crewmate_id, &t);
    if let Some(p) = &t.run.parent {
        hub.crew.delegations.wake(&p.task);
    }
}
