//! The counters of today per crewmate, and the wall time of the tasks that run.
//!
//! A [`DayState`] is rebuilt from the files when a crewmate is first looked at after hostd starts and when its day (or
//! the time zone that cuts it) changes: the tokens and the cost from `usage.jsonl`, the tasks from the task log
//! (`started_at`), the allowances of a raise and the notice from `budget-day.json`. After that every turn adds its
//! usage. Locks are held only around hostd's own short file work, never across an await.

use std::collections::{HashMap, HashSet};

use parking_lot::Mutex;

use super::{Day, Limit, Limits, Raised, Stop};
use crate::crew::store::UsageRecord;
use crate::crew::store::budget_day::DayFile;
use crate::server::Hub;

/// One crewmate's day.
pub(super) struct DayState {
    pub day: Day,
    pub tokens: u64,
    pub usd: f64,
    /// The tasks that started today.
    pub started: HashSet<String>,
    pub file: DayFile,
}

impl DayState {
    fn allowed_tokens(&self, limits: &Limits) -> Option<u64> {
        limits
            .tokens_per_day
            .map(|m| m.saturating_add(self.file.extra.tokens))
    }

    fn allowed_usd(&self, limits: &Limits) -> Option<f64> {
        limits.usd_per_day.map(|m| m + self.file.extra.usd)
    }

    fn allowed_tasks(&self, limits: &Limits) -> Option<u32> {
        limits
            .tasks_per_day
            .map(|m| m.saturating_add(self.file.extra.tasks))
    }

    /// What the day still allows of tokens and cost, with the raises of the day; `None` for a limit that is not set.
    pub(super) fn remaining(&self, limits: &Limits) -> (Option<u64>, Option<f64>) {
        (
            self.allowed_tokens(limits)
                .map(|m| m.saturating_sub(self.tokens)),
            self.allowed_usd(limits).map(|m| (m - self.usd).max(0.0)),
        )
    }

    fn stop(&self, limit: Limit, used: f64, max: f64) -> Stop {
        Stop {
            limit,
            used,
            max,
            day: self.day.key.clone(),
        }
    }

    /// Every daily limit that is used up, in the order tokens, cost, tasks. `task`: a task that already started today
    /// is not one more (a task that resumes).
    fn stops(&self, limits: &Limits, task: Option<&str>) -> Vec<Stop> {
        let mut out = vec![];
        if let Some(max) = self.allowed_tokens(limits)
            && self.tokens >= max
        {
            out.push(self.stop(Limit::TokensPerDay, self.tokens as f64, max as f64));
        }
        if let Some(max) = self.allowed_usd(limits)
            && self.usd >= max
        {
            out.push(self.stop(Limit::UsdPerDay, self.usd, max));
        }
        if let Some(max) = self.allowed_tasks(limits) {
            let started = u32::try_from(self.started.len()).unwrap_or(u32::MAX);
            if started >= max && !task.is_some_and(|t| self.started.contains(t)) {
                out.push(self.stop(Limit::TasksPerDay, f64::from(started), f64::from(max)));
            }
        }
        out
    }

    pub(super) fn first_stop(&self, limits: &Limits, task: Option<&str>) -> Option<Stop> {
        self.stops(limits, task).into_iter().next()
    }

    pub(super) fn all_stops(&self, limits: &Limits) -> Vec<Stop> {
        self.stops(limits, None)
    }

    /// One more allowance for every limit that is used up: the limit allows what is used now plus its own amount, so a
    /// turn that overshot by more than one allowance still leaves room to work. The caller persists it ([`Self::save`]).
    pub(super) fn raise(&mut self, limits: &Limits) -> Vec<Raised> {
        let mut out = vec![];
        for stop in self.stops(limits, None) {
            let (from, to) = match stop.limit {
                Limit::TokensPerDay => {
                    let from = self.allowed_tokens(limits).unwrap_or(0);
                    let to = from
                        .max(self.tokens)
                        .saturating_add(limits.tokens_per_day.unwrap_or(0));
                    self.file.extra.tokens = self.file.extra.tokens.saturating_add(to - from);
                    (from as f64, to as f64)
                }
                Limit::UsdPerDay => {
                    let from = self.allowed_usd(limits).unwrap_or(0.0);
                    let to = from.max(self.usd) + limits.usd_per_day.unwrap_or(0.0);
                    self.file.extra.usd += to - from;
                    (from, to)
                }
                _ => {
                    let from = self.allowed_tasks(limits).unwrap_or(0);
                    let started = u32::try_from(self.started.len()).unwrap_or(u32::MAX);
                    let to = from
                        .max(started)
                        .saturating_add(limits.tasks_per_day.unwrap_or(0));
                    self.file.extra.tasks = self.file.extra.tasks.saturating_add(to - from);
                    (f64::from(from), f64::from(to))
                }
            };
            out.push(Raised {
                limit: stop.limit,
                from,
                to,
            });
        }
        out
    }

    /// Whether this is the first notice of the day; remembers it on disk.
    pub(super) fn claim_notice(&mut self, hub: &Hub, crewmate_id: &str) -> bool {
        if self.file.notified {
            return false;
        }
        self.file.notified = true;
        self.save(hub, crewmate_id);
        true
    }

    pub(super) fn save(&self, hub: &Hub, crewmate_id: &str) {
        if let Err(e) = hub.crew.store.save_budget_day(crewmate_id, &self.file) {
            // i18n-ignore: log
            eprintln!("atlas crew: crewmate {crewmate_id}: cannot record today's budget: {e}");
        }
    }
}

/// The counters of every crewmate that was looked at, and the wall time of the tasks that run.
#[derive(Default)]
pub(crate) struct Ledger {
    days: Mutex<HashMap<String, DayState>>,
    walls: Mutex<HashMap<String, Wall>>,
    /// What each delegated task spent so far, by task id: tokens and US dollars (its carve is checked against it).
    spent: Mutex<HashMap<String, (u64, f64)>>,
}

/// The run time of one task: what its finished runs added up to, and the limit that stopped it.
#[derive(Default)]
struct Wall {
    spent_s: u64,
    stopped: Option<u32>,
}

impl Ledger {
    /// Run `f` on the day of `crewmate_id` at `now`, rebuilding it first if it is not the one held.
    pub(super) fn with<R>(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        limits: &Limits,
        now: u64,
        f: impl FnOnce(&mut DayState) -> R,
    ) -> R {
        let day = Day::of(now, limits.tz.as_deref());
        let mut days = self.days.lock();
        let state = match days.get_mut(crewmate_id) {
            Some(s) if s.day == day => s,
            _ => days
                .entry(crewmate_id.to_string())
                .insert_entry(rebuild(hub, crewmate_id, day))
                .into_mut(),
        };
        f(state)
    }

    /// Run `f` on the day of `crewmate_id` only if it is held already (at `now`'s day): what no limit reads is not
    /// rebuilt from the files for nothing, and is when a limit is set (the first `with`).
    fn with_held<R>(
        &self,
        crewmate_id: &str,
        limits: &Limits,
        now: u64,
        f: impl FnOnce(&mut DayState) -> R,
    ) -> Option<R> {
        let day = Day::of(now, limits.tz.as_deref());
        self.days
            .lock()
            .get_mut(crewmate_id)
            .filter(|s| s.day == day)
            .map(f)
    }

    /// `task` started: it counts once for the day.
    pub(super) fn note_started(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        limits: &Limits,
        now: u64,
        task_id: &str,
    ) {
        let add = |d: &mut DayState| {
            d.started.insert(task_id.to_string());
        };
        if limits.tasks_per_day.is_some() {
            self.with(hub, crewmate_id, limits, now, add);
        } else {
            self.with_held(crewmate_id, limits, now, add);
        }
    }

    /// Add `usage` to the day of `crewmate_id`, and say which limit it used up, if one.
    pub(super) fn record(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        limits: &Limits,
        now: u64,
        usage: &UsageRecord,
    ) -> Option<Stop> {
        let add = |d: &mut DayState| {
            let before = d.first_stop(limits, None).map(|s| s.limit);
            d.tokens = d.tokens.saturating_add(tokens_of(usage));
            d.usd += usage.cost_usd.unwrap_or(0.0);
            d.first_stop(limits, None)
                .filter(|s| Some(s.limit) != before)
        };
        if limits.tokens_per_day.is_some() || limits.usd_per_day.is_some() {
            self.with(hub, crewmate_id, limits, now, add)
        } else {
            self.with_held(crewmate_id, limits, now, add).flatten()
        }
    }

    /// `task` ran for `secs` more seconds.
    pub(super) fn add_wall(&self, task_id: &str, secs: u64) {
        self.walls
            .lock()
            .entry(task_id.to_string())
            .or_default()
            .spent_s += secs;
    }

    /// The seconds `task`'s finished runs lasted.
    pub(super) fn wall_spent(&self, task_id: &str) -> u64 {
        self.walls.lock().get(task_id).map_or(0, |w| w.spent_s)
    }

    /// `task` was stopped for running `minutes`: the task's ending names it ([`Ledger::take_wall_stop`]).
    pub(super) fn mark_wall_stop(&self, task_id: &str, minutes: u32) {
        self.walls
            .lock()
            .entry(task_id.to_string())
            .or_default()
            .stopped = Some(minutes);
    }

    /// `task` was stopped for its wall-time limit and nobody took the name yet.
    pub(super) fn wall_stopped(&self, task_id: &str) -> bool {
        self.walls
            .lock()
            .get(task_id)
            .is_some_and(|w| w.stopped.is_some())
    }

    /// The limit that stopped `task`, once: the task is over, nothing of it is kept.
    pub(crate) fn take_wall_stop(&self, task_id: &str) -> Option<u32> {
        self.walls.lock().remove(task_id).and_then(|w| w.stopped)
    }

    /// `usage` was spent by a task this crewmate delegated: it is charged to this crewmate's day as well as the day of
    /// the crewmate that ran it, and kept in `budget-day.json` (it is in no usage file of this crewmate's). The first limit
    /// it uses up, if one.
    pub(super) fn charge(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        limits: &Limits,
        now: u64,
        usage: &UsageRecord,
    ) -> Option<Stop> {
        // Held or rebuilt either way: the charge must survive a restart even when no limit reads it today.
        self.with(hub, crewmate_id, limits, now, |d| {
            let before = d.first_stop(limits, None).map(|s| s.limit);
            let (tokens, usd) = (tokens_of(usage), usage.cost_usd.unwrap_or(0.0));
            d.tokens = d.tokens.saturating_add(tokens);
            d.usd += usd;
            d.file.charged.tokens = d.file.charged.tokens.saturating_add(tokens);
            d.file.charged.usd += usd;
            d.save(hub, crewmate_id);
            d.first_stop(limits, None)
                .filter(|s| Some(s.limit) != before)
        })
    }

    /// `task` (a delegated one) spent `tokens` and `usd` more.
    pub(super) fn add_spent(&self, task_id: &str, tokens: u64, usd: f64) {
        let mut spent = self.spent.lock();
        let s = spent.entry(task_id.to_string()).or_default();
        s.0 = s.0.saturating_add(tokens);
        s.1 += usd;
    }

    /// What `task` spent so far, in tokens and US dollars (kept while it lives: nothing of it is kept after).
    pub(super) fn task_spent(&self, task_id: &str) -> (u64, f64) {
        self.spent.lock().get(task_id).copied().unwrap_or_default()
    }

    /// `task` is over.
    pub(crate) fn forget_spent(&self, task_id: &str) {
        self.spent.lock().remove(task_id);
    }
}

/// The tokens one turn counts: what the engine reports as input and as output.
pub(super) fn tokens_of(u: &UsageRecord) -> u64 {
    u.input_tokens
        .unwrap_or(0)
        .saturating_add(u.output_tokens.unwrap_or(0))
}

/// The counters of `day` from the files.
fn rebuild(hub: &Hub, crewmate_id: &str, day: Day) -> DayState {
    let store = &hub.crew.store;
    let (mut tokens, mut usd) = (0u64, 0.0f64);
    for rec in store.read_usage(Some(crewmate_id), day.start) {
        if rec["ts"].as_u64().is_some_and(|ts| ts < day.end) {
            tokens = tokens
                .saturating_add(rec["input_tokens"].as_u64().unwrap_or(0))
                .saturating_add(rec["output_tokens"].as_u64().unwrap_or(0));
            usd += rec["cost_usd"].as_f64().unwrap_or(0.0);
        }
    }
    let started = store
        .read_tasks(crewmate_id, usize::MAX)
        .into_iter()
        .filter(|t| {
            t.started_at
                .is_some_and(|s| (day.start..day.end).contains(&s))
        })
        .map(|t| t.id)
        .collect();
    let file = store
        .budget_day(crewmate_id, &day.key)
        .unwrap_or_else(|| DayFile {
            day: day.key.clone(),
            ..Default::default()
        });
    // What its delegated tasks spent is on this day too (their usage is in their own crewmate's files).
    DayState {
        day,
        tokens: tokens.saturating_add(file.charged.tokens),
        usd: usd + file.charged.usd,
        started,
        file,
    }
}
