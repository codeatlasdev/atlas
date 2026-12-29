//! "Run now" (`crewmate_trigger_run`): the owner starts one automation by hand, to see what it does without waiting for
//! its schedule. It is not a second start path: the task is made by [`gate::gate`] like a tick's, so the automation's
//! cooldown, hourly cap, queue limits, the crewmate's daily budget and the holds all apply, and a refusal says which
//! (a code a client writes its own sentence from) instead of starting nothing in silence.

use atlas_core::progress::Coded;
use serde_json::json;

use super::gate::{self, Verdict};
use crate::crew::now_s;
use crate::server::Hub;
use atlas_core::progress::Failure;

pub const NOT_FOUND: &str = "crew.trigger.not_found";
pub const DISABLED: &str = "crew.trigger.disabled";
pub const HELD: &str = "crew.trigger.held";
pub const SKIPPED: &str = "crew.trigger.skipped";

/// `crew.trigger.not_found`: the crewmate has no automation with this id.
pub(crate) fn not_found(id: &str, trigger: &str) -> Coded {
    Coded::new(
        NOT_FOUND,
        json!({"id": id, "trigger": trigger}),
        format!("crewmate {id} has no automation {trigger}"),
    )
}

/// `crew.trigger.disabled`: an automation that is off starts nothing, by hand either.
pub(crate) fn disabled(id: &str, trigger: &str) -> Coded {
    Coded::new(
        DISABLED,
        json!({"id": id, "trigger": trigger}),
        format!("automation {trigger} of crewmate {id} is off: turn it on first"),
    )
}

/// `crew.trigger.held`: the server, the crewmate's group or the crewmate is paused (or archived).
pub(crate) fn held() -> Coded {
    Coded::new(
        HELD,
        json!({}),
        "the crew server, the group or the crewmate is paused: nothing starts until it is resumed",
    )
}

/// `crew.trigger.skipped`: the gate refused this start; `reason` is the one `trigger_skipped` audits (`cooldown`, `rate`,
/// `already_queued`, `budget`, `cap`, ...).
pub(crate) fn skipped(reason: gate::Reason) -> Coded {
    let reason = reason.name();
    Coded::new(
        SKIPPED,
        json!({"reason": reason}),
        format!("the automation did not start: {reason}"),
    )
}

/// Start `trigger_id` of `crewmate_id` now through the gate. The id of the task it started.
pub(crate) fn run_now(hub: &Hub, crewmate_id: &str, trigger_id: &str) -> Result<String, Failure> {
    let crewmate = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map_err(|_| Failure::from(format!("crewmate {crewmate_id} not found")))?;
    let trigger = crewmate
        .triggers
        .iter()
        .find(|t| t.id == trigger_id)
        .ok_or_else(|| not_found(crewmate_id, trigger_id))?;
    if !trigger.enabled {
        return Err(disabled(crewmate_id, trigger_id).into());
    }
    let hub = hub
        .crew
        .hub_arc()
        .ok_or_else(|| Failure::from("the crew server is shutting down"))?;
    match gate::gate(
        &hub,
        crewmate_id,
        trigger_id,
        now_s(),
        gate::Event::own(gate::Kind::Manual, "the owner chose Run now"),
    ) {
        Verdict::Fired(task) => Ok(task),
        Verdict::Skipped(reason) => Err(skipped(reason).into()),
        Verdict::Held => Err(held().into()),
        Verdict::Gone => Err(not_found(crewmate_id, trigger_id).into()),
        Verdict::Failed(e) => Err(format!("the task cannot be stored: {e}").into()),
    }
}
