//! `wall_minutes_per_task`: stop a task whose agent has run for its limit.
//!
//! A [`Guard`] lives for as long as one run of the agent does (a turn of an engine, the terminal agent's run). The
//! minutes a task is parked on a card for a person are not run time: the guard adds what its run lasted to the task's
//! total when it ends, and the watcher it starts compares that total plus the run in progress with the limit. At the
//! limit it marks the task (so the ending the kill causes is named, see `runner::outcome::finish_task`), audits
//! `budget_reached {limit: "wall_minutes_per_task"}` and kills the agent's process tree through the runner's own kill
//! path (`runner::kill_running`: the turn's own process group, or the terminal's own session; nothing it did not start).
//!
//! The clock is [`super::now`]; the watcher looks at it every second at most, so a test moves its clock and waits for
//! the kill, and production wakes once a second per task that has a limit.

use std::time::Duration;

use super::now;
use crate::server::Hub;

/// The longest the watcher sleeps between two looks at the clock.
const TICK: Duration = Duration::from_secs(1);

/// The watcher of one run of the agent of a task. Dropping it ends the watcher and adds the run to the task's total.
pub(crate) struct Guard {
    hub: std::sync::Arc<Hub>,
    task_id: String,
    since: u64,
    watcher: Option<tokio::task::JoinHandle<()>>,
}

/// Unix seconds when what the task's limit still allows ends, if its agent ran from now on: the limit minus the runs it
/// already had. `None` without a limit. A heavy-queue job of the agent is stopped by then (`atlas run --heavy`).
pub(crate) fn deadline(hub: &Hub, task_id: &str, minutes: Option<u32>) -> Option<u64> {
    let left = (u64::from(minutes?) * 60).saturating_sub(hub.crew.budget.wall_spent(task_id));
    Some(now() + left)
}

/// Watch the run of `task_id` starting now. `minutes`: the task's limit (`run.budget.wall_minutes`, the stricter of the
/// policy's and a carve's); `None` watches nothing and adds nothing.
pub(crate) fn guard(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    minutes: Option<u32>,
) -> Option<Guard> {
    let minutes = minutes?;
    let hub = hub.crew.hub_arc()?;
    let since = now();
    let (h, crewmate, task) = (hub.clone(), crewmate_id.to_string(), task_id.to_string());
    let watcher = tokio::spawn(async move {
        let limit_s = u64::from(minutes) * 60;
        loop {
            let used = h.crew.budget.wall_spent(&task) + now().saturating_sub(since);
            if used >= limit_s {
                stop(&h, &crewmate, &task, minutes, used);
                return;
            }
            tokio::time::sleep(TICK.min(Duration::from_secs(limit_s - used))).await;
        }
    });
    Some(Guard {
        hub,
        task_id: task_id.to_string(),
        since,
        watcher: Some(watcher),
    })
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(w) = self.watcher.take() {
            w.abort();
        }
        self.hub
            .crew
            .budget
            .add_wall(&self.task_id, now().saturating_sub(self.since));
    }
}

/// The limit is reached: name it, audit it, and end the agent.
fn stop(hub: &Hub, crewmate_id: &str, task_id: &str, minutes: u32, used_s: u64) {
    hub.crew.budget.mark_wall_stop(task_id, minutes);
    hub.crew.audit.record(
        Some(crewmate_id),
        "budget_reached",
        serde_json::json!({
            "task_id": task_id, "limit": super::Limit::WallMinutesPerTask.name(),
            "used": used_s / 60, "max": minutes, "parked": false,
        }),
    );
    crate::crew::runner::kill_running(hub, crewmate_id, task_id);
    // A job of the task that left its session (or never used `atlas run --heavy`) still holds a slot of the machine's queue:
    // it ends with the task's time (`heavy_guard`, #710).
    #[cfg(unix)]
    crate::crew::heavy_guard::end_for_task(hub, crewmate_id);
}

/// Was `task_id` stopped for its limit already (the stop that named it has not been taken yet)?
pub(crate) fn stopped(hub: &Hub, task_id: &str) -> bool {
    hub.crew.budget.wall_stopped(task_id)
}

/// The sentence a task stopped by the wall limit ends with, in the server's language (the stable name is
/// `Task::error_code`).
pub(crate) fn message(hub: &Hub, minutes: u32) -> String {
    atlas_i18n::t_in!(
        hub.crew.telegram.lang(),
        "cmd_hostd_budget_wall_time",
        minutes = minutes
    )
}
