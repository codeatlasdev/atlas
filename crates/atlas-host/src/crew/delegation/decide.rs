//! The owner's answer to a delegation card (`TaskAction::Delegation`, the default of the delegation policy).
//!
//! The card **is** the child task, stored `waiting_action` and never queued: no runner waits for it, so it survives a
//! restart as it is and an answer never depends on a process that was running. `allow` queues the task (the same task id
//! the delegating agent was given), `deny` ends it `cancelled` with `error_code: crew.delegation.refused` (its outcome for
//! the delegating agent is `refused`). Cancelling the card does the same as `deny`. A delegating parent that waits for it
//! is woken either way.

use serde_json::json;

use crate::crew::store::{Task, TaskAction, TaskState};
use crate::crew::{actor::Actor, events, now_s, runner};
use crate::server::Hub;

/// The answers of the card.
pub(crate) const ALLOW: &str = "allow";
pub(crate) const DENY: &str = "deny";

/// `value` (`allow` or `deny`) is the answer of `origin` (who answers, `Hub::origin_of`) to the card of `task`.
pub(crate) fn answer(
    hub: &Hub,
    crewmate_id: &str,
    task: &Task,
    value: &str,
    origin: &str,
) -> Result<(), String> {
    // A crewmate cannot approve what another (or it itself) asked: the card is the owner's.
    if origin.starts_with("crewmate:") {
        return Err("only the owner can decide a delegation".into());
    }
    if value != ALLOW && value != DENY {
        return Err(format!(
            "this card is answered with \"{ALLOW}\" or \"{DENY}\""
        ));
    }
    let allowed = value == ALLOW;
    let Some((stored, from)) = hub.crew.store.update_task(crewmate_id, &task.id, |t| {
        let Some(TaskAction::Delegation { from_crewmate, .. }) = &t.action else {
            return Err(not_waiting());
        };
        if t.state != TaskState::WaitingAction {
            return Err(not_waiting());
        }
        let from = from_crewmate.clone();
        t.answer = Some(value.to_string());
        if allowed {
            t.state = TaskState::Queued;
        } else {
            end(hub, t, false);
        }
        Ok(from)
    })?
    else {
        return Err(not_waiting());
    };
    hub.crew.audit.record(
        Some(crewmate_id),
        "delegation_decided",
        json!({
            "task_id": stored.id,
            "from_crewmate": from,
            "decision": value,
            "by": origin,
            "actor": Actor::from_origin(origin).to_value(),
        }),
    );
    if allowed {
        // The recipient may have been archived or paused since: the task waits in its queue like any other.
        if let Ok(crewmate) = hub.crew.store.load_crewmate(crewmate_id) {
            runner::enqueue(hub, &hub.crew.store, &crewmate, stored);
        }
        hub.broadcast(events::task(crewmate_id, None));
    } else {
        hub.broadcast(events::task(crewmate_id, Some(&stored)));
        super::route::child_ended(hub, crewmate_id, &stored.id);
    }
    Ok(())
}

/// The card of `task_id` was cancelled (`runner::cancel`): it ends like a deny. `false` when the task is not such a card.
pub(crate) fn cancel_card(hub: &Hub, crewmate_id: &str, task_id: &str) -> bool {
    let ended = hub.crew.store.update_task(crewmate_id, task_id, |t| {
        match (&t.action, t.state) {
            (Some(TaskAction::Delegation { .. }), TaskState::WaitingAction) => {}
            _ => return Err(not_waiting()),
        }
        end(hub, t, true);
        Ok(())
    });
    let Ok(Some((stored, ()))) = ended else {
        return false;
    };
    hub.broadcast(events::task(crewmate_id, Some(&stored)));
    super::route::child_ended(hub, crewmate_id, &stored.id);
    true
}

/// End the card's task: cancelled, and for the recipient's parent `refused` unless the owner cancelled it by hand.
fn end(hub: &Hub, t: &mut Task, cancelled_by_hand: bool) {
    t.state = TaskState::Cancelled;
    t.finished_at = Some(now_s());
    if !cancelled_by_hand {
        t.error = Some(atlas_i18n::t_in!(
            hub.crew.telegram.lang(),
            "cmd_hostd_delegation_refused"
        ));
        t.error_code = Some(super::CODE_REFUSED.to_string());
    }
}

fn not_waiting() -> String {
    "this delegation is not waiting for an answer (it already got one, or it ended)".to_string()
}
