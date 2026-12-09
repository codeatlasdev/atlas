//! The budget of a delegated task: a carve of what its parent has left (W3's `run.budget`, enforced with W3's checks).
//!
//! **The carve.** When a task delegates, the child's tokens and cost are what the delegating crewmate has left of today
//! (its `tokens_per_day` and `usd_per_day`, with the raises of the day, `crew::budget`) minus what the children it already
//! has running were given and have not spent, capped by the optional `budget` argument; the child's wall time is the
//! `wall_minutes` argument, capped by the parent's own limit for the task. A limit the parent does not have and the
//! agent did not ask for is no limit. Nothing left to carve (a daily limit used up) refuses the delegation
//! (`delegation_refused {reason: "budget"}`). The carve is the child's `run.budget`.
//!
//! **What enforces it.**
//! * the wall time: `budget::wall`, which already honours `run.budget.wall_minutes` and the recipient's own
//!   `wall_minutes_per_task` (the stricter of the two);
//! * the day of the **delegating** crewmate: what the child spends is charged to it as the child spends it ([`spent`]), so
//!   its own limits stop its next turn and its next delegation, however many children it has;
//! * the child's own day: its usage is recorded as any turn's, so its crewmate's limits stop it too (the stricter of
//!   both days);
//! * the carve itself: checked before each further turn of the child ([`exhausted`]), where a task that asked its owner
//!   something takes its next turn. A turn is never cut short (its usage is known only when it ends), so a child that
//!   spends its carve in one turn ends at that turn's end.

use super::request::Cap;
use super::{Refusal, SOURCE, children_of};
use crate::crew::budget;
use crate::crew::store::run::Budget;
use crate::crew::store::{Crewmate, Task, TaskState, UsageRecord};
use crate::server::Hub;

/// The carve of the child `parent` (a task of `from`) is about to make: `None` when nothing is limited.
pub(super) fn of(
    hub: &Hub,
    from: &Crewmate,
    parent: &Task,
    cap: &Cap,
) -> Result<Option<Budget>, Refusal> {
    let now = budget::now();
    let (tokens_left, usd_left) = budget::remaining(hub, &from.id, now);
    // What the children it has running were given and have not spent yet: not available twice.
    let (mut reserved_tokens, mut reserved_usd) = (0u64, 0.0f64);
    for (_, child) in children_of(hub, &from.id) {
        if matches!(
            child.state,
            TaskState::Done | TaskState::Failed | TaskState::Cancelled
        ) {
            continue;
        }
        let Some(b) = &child.run.budget else { continue };
        let (spent_tokens, spent_usd) = budget::task_spent(hub, &child.id);
        reserved_tokens =
            reserved_tokens.saturating_add(b.tokens.unwrap_or(0).saturating_sub(spent_tokens));
        reserved_usd += (b.usd.unwrap_or(0.0) - spent_usd).max(0.0);
    }
    let tokens_left = tokens_left.map(|n| n.saturating_sub(reserved_tokens));
    let usd_left = usd_left.map(|n| (n - reserved_usd).max(0.0));
    if tokens_left == Some(0) {
        return Err(parent_out(budget::Limit::TokensPerDay));
    }
    if usd_left.is_some_and(|n| n <= 0.0) {
        return Err(parent_out(budget::Limit::UsdPerDay));
    }
    let tokens = min_opt(cap.tokens, tokens_left);
    let usd = min_opt_f(cap.usd, usd_left);
    let wall_minutes = min_opt(
        cap.wall_minutes,
        parent.run.budget.as_ref().and_then(|b| b.wall_minutes),
    );
    let carve = Budget {
        tokens,
        usd,
        wall_minutes,
    };
    Ok((carve != Budget::default()).then_some(carve))
}

fn parent_out(limit: budget::Limit) -> Refusal {
    Refusal::Budget {
        who: "parent",
        limit: limit.name().to_string(),
    }
}

fn min_opt<T: PartialOrd + Copy>(a: Option<T>, b: Option<T>) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(if b < a { b } else { a }),
        (a, b) => a.or(b),
    }
}

fn min_opt_f(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// A turn of `task` (of `crewmate`) used `usage`. For a delegated task: counted against its carve and charged to the day
/// of the crewmate that delegated it. A task that is not one does nothing here.
pub(crate) fn spent(hub: &Hub, task: &Task, usage: &UsageRecord) {
    if task.source != SOURCE {
        return;
    }
    budget::note_spent(hub, &task.id, usage);
    let Some(parent) = &task.run.parent else {
        return;
    };
    let now = budget::now();
    if let Some(stop) = budget::charge(hub, &parent.crewmate, now, usage) {
        budget::audit_reached(hub, &parent.crewmate, &task.id, &stop, false);
        if let Ok(c) = hub.crew.store.load_crewmate(&parent.crewmate) {
            budget::announce(hub, &c, &task.id, &stop, now);
        }
    }
}

/// The sentence a delegated `task` ends with when it has spent its carve, `None` while it has not (or has none).
pub(crate) fn exhausted(hub: &Hub, task: &Task) -> Option<String> {
    let carve = task.run.budget.as_ref().filter(|_| task.source == SOURCE)?;
    let (tokens, usd) = budget::task_spent(hub, &task.id);
    let hit = match (carve.tokens, carve.usd) {
        (Some(t), _) if tokens >= t => format!("{tokens} of {t} tokens"),
        (_, Some(u)) if usd >= u => format!("${usd:.2} of ${u:.2}"),
        _ => return None,
    };
    Some(format!(
        "the budget this task was delegated with is used up ({hit}); the crewmate that delegated it gave it no more"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_smaller_of_what_was_asked_and_what_is_left_wins_and_unset_is_no_limit() {
        assert_eq!(min_opt(Some(5u64), Some(3)), Some(3));
        assert_eq!(min_opt(Some(5u64), Some(9)), Some(5));
        assert_eq!(min_opt(None, Some(9u64)), Some(9));
        assert_eq!(min_opt(Some(5u64), None), Some(5));
        assert_eq!(min_opt::<u64>(None, None), None);
        assert_eq!(min_opt_f(Some(0.5), Some(0.25)), Some(0.25));
        assert_eq!(min_opt_f(None, None), None);
    }
}
