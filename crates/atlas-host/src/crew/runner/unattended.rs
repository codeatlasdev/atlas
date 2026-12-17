//! Tasks that are not the owner's, on an engine that cannot ask (#687, A3).
//!
//! The policy (`crew::policy`) and the permission mode bind only calls that reach hostd. An engine whose `can_ask` is
//! false (`data/agents.json`: codex, opencode) never shows its tool calls to hostd, so nothing the owner wrote can stop
//! one. A task the owner started by hand is theirs to risk; a schedule, a delegation or a stranger's text is not. Such
//! a task does not start on that engine until the crew's policy file says `allow_unattended_engines: true`:
//!
//! * without it the task parks on a `TaskAction::UnattendedEngine` card (the engine, the origin, a stable `code`) and
//!   the owner answers `retry` once they opted in (or cancels it); the audit records `unattended_engine_refused`;
//! * with it the task runs and the audit records `unattended_engine {task_id, engine, origin}` for each start, and the
//!   crewmate is listed with `unattended_engine: true` (`handlers::crewmates`) for clients to warn.
//!
//! [`admit`] is the whole check, asked once per start by `run_one`, for both runners.

use super::action::{AnswerResult, finish_unanswered, park_task, wait_for_action_answer};
use super::enqueue_front;
use super::guard::RETRY;
use super::outcome::{broadcast_task, persist};
use crate::crew::policy::Origin;
use crate::crew::store::{Crewmate, Task, TaskAction, TaskState};
use crate::crew::{approval, triggers};
use crate::server::Hub;

/// The machine reason on the card (`reason_code` for clients: they word it in their own language).
pub(crate) const CODE: &str = "crew.unattended_engine.refused";

/// The engine a crewmate runs: its engine kind, else its terminal agent (as `policy::Who::engine`).
pub(crate) fn engine_of(c: &Crewmate) -> &str {
    c.engine
        .as_ref()
        .map_or(c.agent.as_str(), |e| e.kind.as_str())
}

/// Whether `crewmate` runs unattended work the crew allowed: an engine that cannot ask, with the opt-in on. What
/// clients show as a warning.
pub(crate) fn warns(hub: &Hub, crewmate: &Crewmate) -> bool {
    !approval::unattended_ok_unrendered(hub, crewmate) && hub.crew.policy.allow_unattended_engines()
}

/// May `task` start on `crewmate`? `true`: yes. `false`: it was parked and the owner's answer or a cancel ended the
/// wait, and the task is over here (queued again after a `retry`, else finished); the runner starts nothing.
pub(super) async fn admit(hub: &Hub, crewmate: &Crewmate, task: &mut Task) -> bool {
    let origin = task.origin();
    // A stranger's text from a trigger without `allow_auto` (`no_auto`) never runs unattended, opt-in or not: the
    // conversational runner refuses it by name ("set allow_auto on the trigger"), as it always did.
    if origin == Origin::Owner || approval::unattended_ok(hub, crewmate) || task.untrusted() {
        return true;
    }
    let engine = engine_of(crewmate).to_string();
    // Full bypass holds nothing, so there is nothing the missing approval channel could not hold: the task starts.
    if crate::crew::full_bypass::overrides(
        hub,
        crewmate,
        task,
        "unattended_engine",
        &[format!("{engine} cannot ask for approval")],
    ) {
        if matches!(task.action, Some(TaskAction::UnattendedEngine { .. })) {
            task.action = None;
            task.state = TaskState::Queued;
        }
        return true;
    }
    let details = serde_json::json!({"task_id": task.id, "engine": engine, "origin": origin});
    if hub.crew.policy.allow_unattended_engines() {
        // A card parked before the owner opted in is answered by the opt-in itself.
        if matches!(task.action, Some(TaskAction::UnattendedEngine { .. })) {
            task.action = None;
            task.state = TaskState::Queued;
        }
        hub.crew
            .audit
            .record(Some(&crewmate.id), "unattended_engine", details);
        return true;
    }
    hub.crew.audit.record(
        Some(&crewmate.id),
        "unattended_engine_refused",
        serde_json::json!({
            "task_id": task.id, "engine": engine, "origin": origin, "code": CODE,
        }),
    );
    let reason = format!(
        "{engine} cannot ask for approval, so nothing in the crew's policy can hold what this {} task does on it. \
         To allow it, set allow_unattended_engines to true in the crew policy (crew_policy_set, scope crew), then answer retry.",
        origin.name()
    );
    park_task(
        hub,
        crewmate,
        task,
        TaskAction::UnattendedEngine {
            engine: engine.clone(),
            origin,
            code: CODE.into(),
            reason,
        },
    );
    // Parking tells the owner (`notify`): an owner who lives in Telegram would otherwise never learn why the scheduled
    // task stopped.
    if let Some(hub_arc) = hub.crew.hub_arc() {
        match wait_for_action_answer(&hub_arc, &crewmate.id, &task.id).await {
            AnswerResult::Answer(a) if a == RETRY => {
                task.state = TaskState::Queued;
                task.action = None;
                let _ = persist(hub, &crewmate.id, task);
                broadcast_task(hub, &crewmate.id, task);
                enqueue_front(hub, crewmate, task.clone());
            }
            _ => finish_unanswered(hub, crewmate, task),
        }
    }
    triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
    false
}
