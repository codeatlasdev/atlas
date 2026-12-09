//! Budgets that stop work (#692, W3): what a crewmate may spend, and what happens when it has.
//!
//! The limits are the `budget` section of the crew's policy file and of a crewmate's (`crew::policy`, one `File`, written
//! by `crew_policy_set`):
//!
//! ```json
//! { "version": 1, "rules": [],
//!   "budget": { "tokens_per_day": 2000000, "usd_per_day": 5, "wall_minutes_per_task": 60, "tasks_per_day": 20,
//!               "tz": "America/Sao_Paulo" } }
//! ```
//!
//! * `tokens_per_day`: input and output tokens of the crewmate's turns, as the engine reports them (cache reads and
//!   writes are not counted; codex reports its cached input inside `input_tokens`, so a codex turn counts it).
//! * `usd_per_day`: the cost in US dollars the engine reports for the turns. Only an engine that reports a cost
//!   counts (`reports_usd` in `data/agents.json`: omp, claude and opencode do, codex does not); on any other it never
//!   stops anything, and the clients say so.
//! * `wall_minutes_per_task`: minutes an agent may run for one task. Time parked on a card for a person is not run
//!   time; a task is stopped when the minutes of its runs add up to the limit.
//! * `tasks_per_day`: tasks that may start in a day. A task counts when it starts, once, however many turns it takes.
//! * `tz`: the IANA time zone whose midnight ends a day (crew file only; UTC when left out). A server has no time zone
//!   of its own: like a schedule's `tz` and quiet hours, the day is the zone the owner writes.
//!
//! A field left out is no limit. The crew's file binds every crewmate; a crewmate's own file can only be stricter:
//! **the narrower of the two wins, field by field** (`Limits::tightest`). To let one crewmate spend more than the
//! crew's limit, raise the crew's and tighten the others; "raise for today" (below) is for the day.
//!
//! # Where it is checked
//!
//! * `triggers::gate` before a task is queued: an automatic start of a crewmate that already used up a daily limit is
//!   **skipped**, not parked: nothing is stored or queued (an interval would stack a card a minute), the audit says
//!   `trigger_skipped {reason: "budget", limit, used, max}`, and the owner is told once.
//! * `runner::budget::admit` when a task starts, for every origin, and again before each further turn of a task that
//!   asked its owner something: the task parks on a [`TaskAction::Budget`](crate::crew::store::TaskAction::Budget)
//!   card (`run.waiting_on = {kind: "budget", ref: <limit>}`), the audit says `budget_reached {crewmate_id, task_id,
//!   limit, used, max, day, parked}`, and the crewmate lists as `over_budget`.
//! * After every turn the counters take its usage; the turn that uses a limit up is never cut short (its usage is known
//!   only when it ends), the task goes on to its end, and the limit holds what comes next.
//! * While an agent runs, [`wall`] watches the clock of the task.
//!
//! The owner answers the card `raise` (every limit that is used up gets one more allowance for the rest of the day,
//! audited as `budget_raised` with the actor) or `stop` (the task is cancelled). A raise wakes every task of the
//! crewmate that waits on a budget card, and each checks again; `crewmate_budget_raise` does the same with no card. The
//! owner hears about a crewmate at its limit once per crewmate per day (`notify`, category `budget`).
//!
//! # Terminal agents
//!
//! A crewmate without an engine runs its agent in a terminal and records no usage: `wall_minutes_per_task` and
//! `tasks_per_day` apply to it, `tokens_per_day` and `usd_per_day` never stop it.
//!
//! # State
//!
//! [`Ledger`] keeps the counters of today per crewmate. It is rebuilt from `usage.jsonl` and the task log the first
//! time a crewmate is looked at after hostd starts and when the day changes, and updated after every turn. What the
//! files cannot give back (the allowances of a raise, whether the owner was told) is `crew/<id>/budget-day.json`.
//! Time is an argument of the functions here; production reads [`now`], a test sets [`TEST_CLOCK`] for its own
//! runtime.
//!
//! # Delegation (W2)
//!
//! A delegated task spends from a carve of its parent's budget: the run record's `budget` (`store::run::Budget`) is
//! where the carve is kept, [`wall`] honours a smaller `wall_minutes`, and `crew::delegation::carve` takes the carve
//! (tokens, cost, wall time) off what the parent has left today and checks it before each further turn. What the
//! child spends is charged to the parent's day too ([`charge`]).

mod ledger;
pub(crate) mod wall;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::crew::store::Crewmate;
use crate::crew::store::budget_day::Extra;
use crate::server::Hub;
pub(crate) use ledger::Ledger;

/// The answer that gives the limit that stopped a task one more allowance for the rest of the day.
pub(crate) const RAISE: &str = "raise";
/// The answer that ends a task parked on a budget card.
pub(crate) const STOP: &str = "stop";
/// The reason on a budget card: the stable name a client words itself.
pub(crate) const CODE_REACHED: &str = "crew.budget.reached";
/// `Task::error_code` of a task stopped for running past `wall_minutes_per_task`.
pub(crate) const CODE_WALL_TIME: &str = "crew.budget.wall_time";
/// `Task::error_code` of a task the owner stopped on its budget card.
pub(crate) const CODE_STOPPED: &str = "crew.budget.stopped";

/// A limit of the `budget` section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Limit {
    TokensPerDay,
    UsdPerDay,
    WallMinutesPerTask,
    TasksPerDay,
}

impl Limit {
    /// The field name: what a card, the audit and a client call it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Limit::TokensPerDay => "tokens_per_day",
            Limit::UsdPerDay => "usd_per_day",
            Limit::WallMinutesPerTask => "wall_minutes_per_task",
            Limit::TasksPerDay => "tasks_per_day",
        }
    }
}

/// The `budget` section of a policy file. Every field is optional: a field left out is no limit.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Limits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_day: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd_per_day: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_minutes_per_task: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tasks_per_day: Option<u32>,
    /// Crew file only: the IANA zone whose midnight ends a day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
}

// `usd_per_day` is never NaN (`check` refuses it), so equality is total.
impl Eq for Limits {}

/// The longest wall limit a file may set: a day.
const MAX_WALL_MINUTES: u32 = 24 * 60;

impl Limits {
    /// Whether no limit is set (a `tz` alone limits nothing).
    pub(crate) fn is_empty(&self) -> bool {
        self.tokens_per_day.is_none()
            && self.usd_per_day.is_none()
            && self.wall_minutes_per_task.is_none()
            && self.tasks_per_day.is_none()
    }

    /// Check a section before hostd stores it. A limit of 0 would stop every task before it starts: pause the crewmate
    /// instead.
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.tokens_per_day == Some(0) {
            return Err("tokens_per_day is at least 1".into());
        }
        if let Some(usd) = self.usd_per_day
            && !(usd.is_finite() && usd > 0.0)
        {
            return Err("usd_per_day is a number above 0".into());
        }
        if let Some(m) = self.wall_minutes_per_task
            && !(1..=MAX_WALL_MINUTES).contains(&m)
        {
            return Err(format!("wall_minutes_per_task is 1 to {MAX_WALL_MINUTES}"));
        }
        if self.tasks_per_day == Some(0) {
            return Err("tasks_per_day is at least 1".into());
        }
        if let Some(tz) = &self.tz {
            crate::crew::schedule::validate_tz(tz)?;
        }
        Ok(())
    }

    /// The limits that bind a crewmate under the crew's file (`self`) and its own (`own`): the narrower of each field.
    /// The time zone is the crew's.
    pub(crate) fn tightest(&self, own: &Limits) -> Limits {
        fn min<T: PartialOrd + Copy>(a: Option<T>, b: Option<T>) -> Option<T> {
            match (a, b) {
                (Some(a), Some(b)) => Some(if b < a { b } else { a }),
                (a, b) => a.or(b),
            }
        }
        Limits {
            tokens_per_day: min(self.tokens_per_day, own.tokens_per_day),
            usd_per_day: min(self.usd_per_day, own.usd_per_day),
            wall_minutes_per_task: min(self.wall_minutes_per_task, own.wall_minutes_per_task),
            tasks_per_day: min(self.tasks_per_day, own.tasks_per_day),
            tz: self.tz.clone(),
        }
    }
}

/// A day of the budget: its name and the unix seconds it spans, `[start, end)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Day {
    pub key: String,
    pub start: u64,
    pub end: u64,
}

impl Day {
    /// The day of `ts` on the clock of `tz` (an IANA name; UTC when absent or unknown: hostd validates it on write, a
    /// file edited by hand must not stop the crew). A day of a zone with a clock change is 23 or 25 hours long.
    pub(crate) fn of(ts: u64, tz: Option<&str>) -> Day {
        use jiff::tz::TimeZone;
        let zone = tz.and_then(atlas_core::time::zone).unwrap_or(TimeZone::UTC);
        let at = jiff::Timestamp::from_second(i64::try_from(ts).unwrap_or(0))
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        let date = at.to_zoned_datetime(zone.clone()).date();
        let edge = |d: jiff::civil::Date| {
            d.to_zoned_datetime(zone.clone())
                .ok()
                .and_then(|z| u64::try_from(z.timestamp().as_second()).ok())
        };
        // A date no calendar holds the next day of (year 9999) or a zone that skips midnight keeps the clock running:
        // a day of 24 hours from `ts` is better than none.
        let start = edge(date).unwrap_or(ts - ts % 86_400);
        let end = date
            .tomorrow()
            .ok()
            .and_then(edge)
            .filter(|e| *e > start)
            .unwrap_or(start + 86_400);
        Day {
            key: format!(
                "{:04}-{:02}-{:02}",
                date.year(),
                date.month().unsigned_abs(),
                date.day().unsigned_abs()
            ),
            start,
            end,
        }
    }
}

/// A daily limit that is used up.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Stop {
    pub limit: Limit,
    /// In the limit's unit: tokens, US dollars, tasks.
    pub used: f64,
    /// What the limit allows today, with the raises of the day.
    pub max: f64,
    pub day: String,
}

impl Stop {
    /// The card a task parks on, and what a client words from.
    pub(crate) fn card(&self) -> crate::crew::store::TaskAction {
        crate::crew::store::TaskAction::Budget {
            limit: self.limit.name().to_string(),
            used: self.used,
            max: self.max,
            day: self.day.clone(),
            code: CODE_REACHED.to_string(),
            reason: self.reason(),
        }
    }

    /// The English sentence for logs, Telegram's fallback and clients that do not know the card.
    pub(crate) fn reason(&self) -> String {
        let what = match self.limit {
            Limit::TokensPerDay => format!("{} of {} tokens", self.used, self.max),
            Limit::UsdPerDay => format!("${:.2} of ${:.2}", self.used, self.max),
            _ => format!("{} of {} tasks", self.used, self.max),
        };
        format!(
            "the daily budget ({}) is used up: {what} on {}. Raise it for today to go on, or stop the task.",
            self.limit.name(),
            self.day
        )
    }
}

/// The clock of the runtime that set it, for tests: unix seconds.
#[cfg(test)]
pub(crate) static TEST_CLOCK: crate::crew::test_scope::PerRuntime<
    std::sync::Arc<std::sync::atomic::AtomicU64>,
> = crate::crew::test_scope::PerRuntime::new();

/// Unix seconds now: the real clock, or the test's own.
pub(crate) fn now() -> u64 {
    #[cfg(test)]
    if let Some(c) = TEST_CLOCK.get() {
        return c.load(std::sync::atomic::Ordering::SeqCst);
    }
    crate::crew::now_s()
}

/// What is used and what is allowed today, for `crewmate_list` and the tests.
pub(crate) struct Status {
    pub day: Day,
    pub limits: Limits,
    pub tokens: u64,
    pub usd: f64,
    pub tasks: u32,
    pub extra: Extra,
    /// Every daily limit that is used up.
    pub over: Vec<Stop>,
}

/// The limits that bind `crewmate_id` (the crew's file and its own, the narrower of each).
pub(crate) fn limits(hub: &Hub, crewmate_id: &str) -> Limits {
    hub.crew.policy.budget(crewmate_id)
}

/// Whether the engine of `crewmate` reports the cost of its turns in US dollars (`reports_usd`): a terminal agent never
/// does, it records no usage.
pub(crate) fn reports_usd(crewmate: &Crewmate) -> bool {
    crewmate
        .engine
        .as_ref()
        .and_then(|e| atlas_core::agents::get(&e.kind))
        .is_some_and(|a| a.reports_usd)
}

/// The first daily limit of `crewmate_id` that is used up at `now`. `task`: the task that wants to start, which is not
/// counted again if it already started today (a resumed one).
pub(crate) fn exhausted(
    hub: &Hub,
    crewmate_id: &str,
    now: u64,
    task: Option<&str>,
) -> Option<Stop> {
    let limits = limits(hub, crewmate_id);
    if limits.tokens_per_day.is_none()
        && limits.usd_per_day.is_none()
        && limits.tasks_per_day.is_none()
    {
        return None;
    }
    hub.crew.budget.with(hub, crewmate_id, &limits, now, |d| {
        d.first_stop(&limits, task)
    })
}

/// A task of `crewmate_id` starts: it counts once for the day.
pub(crate) fn note_started(hub: &Hub, crewmate_id: &str, task_id: &str, now: u64) {
    let limits = limits(hub, crewmate_id);
    hub.crew
        .budget
        .note_started(hub, crewmate_id, &limits, now, task_id);
}

/// A turn of `crewmate_id` used `usage`. The first limit it uses up, if it used one up.
pub(crate) fn record_usage(
    hub: &Hub,
    crewmate_id: &str,
    now: u64,
    usage: &crate::crew::store::UsageRecord,
) -> Option<Stop> {
    let limits = limits(hub, crewmate_id);
    hub.crew
        .budget
        .record(hub, crewmate_id, &limits, now, usage)
}

/// A task `crewmate_id` delegated spent `usage` (`crew::delegation::carve`): charged to this crewmate's day, whatever
/// crewmate ran it. The first limit it uses up, if it used one up.
pub(crate) fn charge(
    hub: &Hub,
    crewmate_id: &str,
    now: u64,
    usage: &crate::crew::store::UsageRecord,
) -> Option<Stop> {
    let limits = limits(hub, crewmate_id);
    hub.crew
        .budget
        .charge(hub, crewmate_id, &limits, now, usage)
}

/// What today still allows `crewmate_id` of tokens and cost (with the raises of the day): `None` for a limit that is
/// not set. What it already handed to tasks it delegated is for [`crate::crew::delegation::carve`] to take off.
pub(crate) fn remaining(hub: &Hub, crewmate_id: &str, now: u64) -> (Option<u64>, Option<f64>) {
    let limits = limits(hub, crewmate_id);
    if limits.tokens_per_day.is_none() && limits.usd_per_day.is_none() {
        return (None, None);
    }
    hub.crew
        .budget
        .with(hub, crewmate_id, &limits, now, |d| d.remaining(&limits))
}

/// A delegated `task` spent `usage` (tokens and cost, as the engine reports them): its carve is checked against it.
pub(crate) fn note_spent(hub: &Hub, task_id: &str, usage: &crate::crew::store::UsageRecord) {
    hub.crew.budget.add_spent(
        task_id,
        ledger::tokens_of(usage),
        usage.cost_usd.unwrap_or(0.0),
    );
}

/// What a delegated `task` spent so far: tokens and US dollars.
pub(crate) fn task_spent(hub: &Hub, task_id: &str) -> (u64, f64) {
    hub.crew.budget.task_spent(task_id)
}

/// What a raise gave: the limit and what it allowed before and after, in its unit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Raised {
    pub limit: Limit,
    pub from: f64,
    pub to: f64,
}

/// "Raise for today": every daily limit of `crewmate_id` that is used up at `now` allows one more allowance until the
/// day ends. Audited as `budget_raised {limits: [{limit, from, to}], day, by, actor}`. Empty when nothing is used up.
/// Every task of the crewmate parked on a budget card is woken to check again.
pub(crate) fn raise(
    hub: &Hub,
    crewmate_id: &str,
    now: u64,
    actor: &crate::crew::actor::Actor,
    by: &str,
) -> Vec<Raised> {
    let limits = limits(hub, crewmate_id);
    let (day, raised) = hub.crew.budget.with(hub, crewmate_id, &limits, now, |d| {
        let raised = d.raise(&limits);
        if !raised.is_empty() {
            d.save(hub, crewmate_id);
        }
        (d.day.key.clone(), raised)
    });
    if raised.is_empty() {
        // Nothing is used up (the limit was raised in the policy meanwhile): the parked tasks check again all the same.
        wake_parked(hub, crewmate_id);
        return raised;
    }
    hub.crew.audit.record(
        Some(crewmate_id),
        "budget_raised",
        json!({
            "day": day,
            "limits": raised.iter().map(|r| json!({"limit": r.limit.name(), "from": r.from, "to": r.to})).collect::<Vec<_>>(),
            "by": by,
            "actor": actor.to_value(),
        }),
    );
    hub.broadcast(crate::crew::events::crewmate_updated(crewmate_id));
    wake_parked(hub, crewmate_id);
    raised
}

/// The `budget` of a policy file changed (`crewmate`: the crewmate's own file; `None`: the crew's): clients read the
/// crewmates it binds again, and the tasks parked on a budget card check the new limits.
pub(crate) fn policy_changed(hub: &Hub, crewmate: Option<&str>) {
    let ids: Vec<String> = match crewmate {
        Some(id) => vec![id.to_string()],
        None => hub
            .crew
            .store
            .list_crewmates()
            .into_iter()
            .map(|c| c.id)
            .collect(),
    };
    for id in ids {
        hub.broadcast(crate::crew::events::crewmate_updated(&id));
        wake_parked(hub, &id);
    }
}

/// Wake every task of `crewmate_id` that waits on a budget card: it checks the counters again.
fn wake_parked(hub: &Hub, crewmate_id: &str) {
    use crate::crew::store::{TaskAction, TaskState};
    for t in hub.crew.store.read_tasks(crewmate_id, usize::MAX) {
        if t.state == TaskState::WaitingAction
            && matches!(t.action, Some(TaskAction::Budget { .. }))
        {
            hub.crew.answer_action(&t.id, RAISE.to_string());
        }
    }
}

/// Tell the owner that `crewmate` is at `stop`, once per crewmate per day. `task_id` is `""` for a start that was
/// skipped. Clients are told to read the crewmate again either way: it lists as over budget now.
pub(crate) fn announce(hub: &Hub, crewmate: &Crewmate, task_id: &str, stop: &Stop, now: u64) {
    let limits = limits(hub, &crewmate.id);
    let first = hub.crew.budget.with(hub, &crewmate.id, &limits, now, |d| {
        d.claim_notice(hub, &crewmate.id)
    });
    hub.broadcast(crate::crew::events::crewmate_updated(&crewmate.id));
    if first {
        crate::crew::notify::notify(
            hub,
            crate::crew::notify::Report::budget(&crewmate.id, &crewmate.name, task_id, stop),
        );
    }
}

/// `budget_reached`: a limit stopped work of `crewmate_id`. `parked`: a task was parked on its card (else the turn
/// that used the limit up ended and the task went on).
pub(crate) fn audit_reached(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    stop: &Stop,
    parked: bool,
) {
    hub.crew.audit.record(
        Some(crewmate_id),
        "budget_reached",
        json!({
            "task_id": task_id, "limit": stop.limit.name(), "used": stop.used, "max": stop.max,
            "day": stop.day, "parked": parked,
        }),
    );
}

/// What `crewmate_list` says of the budget of `crewmate`: `None` for one with no limit. `over_budget` is the
/// crewmate's state for the clients that show a badge.
pub(crate) fn list_value(hub: &Hub, crewmate: &Crewmate, now: u64) -> Option<Value> {
    let st = status(hub, &crewmate.id, now)?;
    let mut v = json!({
        "day": st.day.key,
        "limits": st.limits,
        "used": {"tokens": st.tokens, "usd": st.usd, "tasks": st.tasks},
        "raised": {"tokens": st.extra.tokens, "usd": st.extra.usd, "tasks": st.extra.tasks},
        "over": st.over.iter().map(|s| s.limit.name()).collect::<Vec<_>>(),
        // Whether `usd_per_day` can stop this crewmate at all: its engine has to report a cost.
        "usd_reported": reports_usd(crewmate),
    });
    // `tz` belongs to the crew's file, not to a limit of the crewmate.
    v["limits"]["tz"] = json!(st.limits.tz);
    Some(v)
}

/// The counters of `crewmate_id` today, `None` for a crewmate that no file limits.
pub(crate) fn status(hub: &Hub, crewmate_id: &str, now: u64) -> Option<Status> {
    let limits = limits(hub, crewmate_id);
    if limits.is_empty() {
        return None;
    }
    Some(
        hub.crew
            .budget
            .with(hub, crewmate_id, &limits, now, |d| Status {
                day: d.day.clone(),
                limits: limits.clone(),
                tokens: d.tokens,
                usd: d.usd,
                tasks: u32::try_from(d.started.len()).unwrap_or(u32::MAX),
                extra: d.file.extra.clone(),
                over: d.all_stops(&limits),
            }),
    )
}
