//! CPU, disk and heavy-job limits of a crewmate (#710, R13): which number applies and where it came from, what is
//! checked before it is stored, what the spawn helper is told, and the two environment variables that bound a heavy-queue
//! job from the agent's side.
//!
//! The numbers live in files that are never `crew.json` or `crewmate.json` (a rolled-back hostd rewrites those and drops
//! the keys it does not know): the crewmate's `limits.json`, its group's file and the server's `resources.json`
//! (`store::limits`). The one that applies is **the crewmate's, else its group's, else the server's**, the order of the
//! memory cap (`memory_cap::own_cap`).
//!
//! Every crewmate keeps the kernel's default CPU weight, so under contention each gets the same share with no setting at
//! all; a cap is the owner's choice. CPU and disk caps are cgroup files, so they exist on a Linux server with isolation and
//! nowhere else (`spawn::limits::Controllers` says which); the heavy-job hold is enforced by `atlas run --heavy` and
//! by hostd (`heavy_guard`) and applies everywhere.

use serde::Serialize;

use super::spawn::limits::{Limits, MIN_CPU_PCT, MIN_IO_BPS};
use super::store::CrewStore;
use super::store::limits::Rates;

/// Minutes a heavy-queue job may hold a slot when no setting says otherwise: three times the longest of 870 runs seen
/// on a developer machine.
pub const DEFAULT_HEAVY_HOLD_MINUTES: u32 = 60;
/// The longest hold a setting may name: a day, like `wall_minutes_per_task`.
pub const MAX_HEAVY_HOLD_MINUTES: u32 = 24 * 60;

/// Which setting a limit came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Crewmate,
    Group,
    Server,
    BuiltIn,
}

/// A value and the setting it came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Sourced<T> {
    pub value: T,
    pub source: Source,
}

/// What applies to one crewmate: `None` is no cap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Effective {
    pub cpu_max_pct: Option<Sourced<u32>>,
    pub io_read_bps_max: Option<Sourced<u64>>,
    pub io_write_bps_max: Option<Sourced<u64>>,
    /// Minutes a heavy-queue job may hold a slot; `0` is no limit (and the setting that said so is kept: the clients
    /// show where it came from).
    pub heavy_hold_minutes: Sourced<u32>,
}

impl Default for Sourced<u32> {
    fn default() -> Self {
        Self {
            value: DEFAULT_HEAVY_HOLD_MINUTES,
            source: Source::BuiltIn,
        }
    }
}

fn pick<T: Copy>(own: Option<T>, group: Option<T>, server: Option<T>) -> Option<Sourced<T>> {
    own.map(|value| Sourced {
        value,
        source: Source::Crewmate,
    })
    .or(group.map(|value| Sourced {
        value,
        source: Source::Group,
    }))
    .or(server.map(|value| Sourced {
        value,
        source: Source::Server,
    }))
}

/// The settings that apply to a crewmate with these three scopes' numbers. The hold is 60 minutes when no scope says
/// anything, and `0` anywhere is "no limit" (the nearest scope that says something wins, even to say that).
pub fn effective(own: Rates, group: Rates, server: Rates) -> Effective {
    let hold = pick(
        own.heavy_hold_minutes,
        group.heavy_hold_minutes,
        server.heavy_hold_minutes,
    )
    .unwrap_or_default();
    Effective {
        cpu_max_pct: pick(own.cpu_max_pct, group.cpu_max_pct, server.cpu_max_pct),
        io_read_bps_max: pick(
            own.io_read_bps_max,
            group.io_read_bps_max,
            server.io_read_bps_max,
        ),
        io_write_bps_max: pick(
            own.io_write_bps_max,
            group.io_write_bps_max,
            server.io_write_bps_max,
        ),
        heavy_hold_minutes: hold,
    }
}

/// [`effective`] for crewmate `id` of `store`.
pub fn effective_of(store: &CrewStore, id: &str) -> Effective {
    let group = store
        .group_of(id)
        .and_then(|g| store.load_group(&g).ok())
        .map(|g| g.rates())
        .unwrap_or_default();
    effective(
        store.crewmate_limits(id).rates(),
        group,
        store.server_resources().rates(),
    )
}

impl Effective {
    /// What the spawn helper writes in the crewmate's cgroup.
    pub fn for_helper(&self) -> Limits {
        Limits {
            cpu_max_pct: self.cpu_max_pct.map(|s| s.value),
            io_read_bps_max: self.io_read_bps_max.map(|s| s.value),
            io_write_bps_max: self.io_write_bps_max.map(|s| s.value),
        }
    }
}

/// A CPU cap from the wire: `0` takes it off (the next scope applies), below [`MIN_CPU_PCT`] no agent could start its CLI.
pub fn parse_cpu(field: &str, pct: u32) -> Result<Option<u32>, String> {
    match pct {
        0 => Ok(None),
        p if p < MIN_CPU_PCT => Err(format!(
            "{field} must be at least {MIN_CPU_PCT} (percent of one core), or 0 to take it off"
        )),
        p => Ok(Some(p)),
    }
}

/// A disk cap from the wire, bytes per second: `0` takes it off, below [`MIN_IO_BPS`] `git` could not check anything out.
pub fn parse_io(field: &str, bps: u64) -> Result<Option<u64>, String> {
    match bps {
        0 => Ok(None),
        b if b < MIN_IO_BPS => Err(format!(
            "{field} must be at least 1 MiB per second (1048576), or 0 to take it off"
        )),
        b => Ok(Some(b)),
    }
}

/// A hold from the wire, minutes: `-1` takes the setting off (the next scope applies), `0` is no limit at all, 1 to
/// [`MAX_HEAVY_HOLD_MINUTES`] a limit. The result is what is stored (`None`: no setting here).
pub fn parse_hold(field: &str, minutes: i64) -> Result<Option<u32>, String> {
    match minutes {
        -1 => Ok(None),
        0 => Ok(Some(0)),
        m if (1..=i64::from(MAX_HEAVY_HOLD_MINUTES)).contains(&m) => Ok(Some(m as u32)),
        _ => Err(format!(
            "{field} is 1 to {MAX_HEAVY_HOLD_MINUTES} minutes, 0 for no limit, or -1 to take the setting off"
        )),
    }
}

/// Why a holder is ended: its hold passed, or the task's wall time did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
    Hold,
    Deadline,
}

impl Limit {
    #[cfg(unix)]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Deadline => "deadline",
        }
    }
}

/// The environment variables that bound a heavy-queue job of a crewmate's agent: `ATLAS_HEAVY_DEADLINE` (unix seconds,
/// when the task's wall limit ends) and `ATLAS_HEAVY_MAX_RUN` (seconds a job may hold a slot). None for a limit that is
/// not set; a task with neither gets nothing and its jobs run as a person's do.
pub fn heavy_vars(hold_minutes: Option<u32>, deadline: Option<u64>) -> Vec<(String, String)> {
    let mut v = Vec::new();
    if let Some(d) = deadline {
        v.push((atlas_core::heavy::ENV_DEADLINE.to_string(), d.to_string()));
    }
    if let Some(m) = hold_minutes {
        v.push((
            atlas_core::heavy::ENV_MAX_RUN.to_string(),
            (u64::from(m) * 60).to_string(),
        ));
    }
    v
}

/// The two bounds of a heavy-queue job of `task_id` of crewmate `crewmate_id`, as its agent (or its gate) is about to run:
/// the hold that applies (`None`: no limit) and the end of what `wall_minutes` (the task's own limit, see `budget::wall`)
/// still allows after the runs it already had.
pub(crate) fn heavy_bounds(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    task_id: &str,
    wall_minutes: Option<u32>,
) -> (Option<u32>, Option<u64>) {
    let hold = effective_of(&hub.crew.store, crewmate_id)
        .heavy_hold_minutes
        .value;
    (
        (hold > 0).then_some(hold),
        super::budget::wall::deadline(hub, task_id, wall_minutes),
    )
}

/// [`heavy_vars`] of [`heavy_bounds`]: what goes in the environment of the agent and of the gate.
pub(crate) fn heavy_env(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    task_id: &str,
    wall_minutes: Option<u32>,
) -> Vec<(String, String)> {
    let (hold, deadline) = heavy_bounds(hub, crewmate_id, task_id, wall_minutes);
    heavy_vars(hold, deadline)
}

/// What a task is allowed, for the agent: `my_limits` and the note in its prompt. Only what is set, so a crewmate with no
/// limit is told nothing. `remaining_s` is the wall time the task still has when it is asked.
pub(crate) fn limits_for_agent(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    task_id: &str,
    wall_minutes: Option<u32>,
) -> serde_json::Value {
    let e = effective_of(&hub.crew.store, crewmate_id);
    let mut v = serde_json::json!({});
    if let Some(m) = wall_minutes {
        v["wall_minutes_per_task"] = m.into();
        if let Some(d) = super::budget::wall::deadline(hub, task_id, wall_minutes) {
            v["remaining_s"] = d.saturating_sub(super::budget::now()).into();
        }
    }
    v["heavy_hold_minutes"] = e.heavy_hold_minutes.value.into();
    if let Some(c) = e.cpu_max_pct {
        v["cpu_max_pct"] = c.value.into();
    }
    if let Some(c) = e.io_read_bps_max {
        v["io_read_bps_max"] = c.value.into();
    }
    if let Some(c) = e.io_write_bps_max {
        v["io_write_bps_max"] = c.value.into();
    }
    v
}

/// `my_limits`: what the caller's task may use (the hook route behind the MCP tool of the same name).
pub(crate) fn my_limits(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    v: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let task = v["pane_key"]
        .as_str()
        .and_then(|p| super::pane::task_id(p, crewmate_id))
        .and_then(|t| hub.crew.store.task(crewmate_id, t))
        .ok_or("my_limits: only a crewmate's task can call it (no task pane)")?;
    let wall = task.run.budget.as_ref().and_then(|b| b.wall_minutes);
    let mut limits = limits_for_agent(hub, crewmate_id, &task.id, wall);
    // The plan the task spends (`crew::plan_usage`), as last read: asking starts no engine.
    if let Ok(c) = hub.crew.store.load_crewmate(crewmate_id)
        && let Some(plan) = crate::crew::plan_usage::of_crewmate(hub, &c)
    {
        limits["plan"] = plan;
    }
    Ok(limits)
}

/// The MCP tool schema of [`my_limits`].
pub(crate) fn tool_schemas() -> Vec<serde_json::Value> {
    vec![serde_json::json!({
        "name": "my_limits",
        "description": "What this task may use: `wall_minutes_per_task` and `remaining_s` (the time left before it is stopped), `heavy_hold_minutes` (0 is no limit: how long one build or test run through `atlas run --heavy` may hold the machine's shared queue before it is stopped) and, when set, `cpu_max_pct` (percent of one core) and `io_read_bps_max` / `io_write_bps_max` (bytes per second). Plan long builds against them: a job that passes its limit is stopped, not paused. `plan`, when the server has read it, is how much of the engine plan's 5-hour and weekly windows is used and when each starts over.",
        "inputSchema": { "type": "object", "properties": {} }
    })]
}

/// A line for the task's prompt when a limit applies to its heavy jobs or its time, so a model plans a build against it.
pub(crate) fn prompt_note(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    task_id: &str,
    wall_minutes: Option<u32>,
) -> String {
    let v = limits_for_agent(hub, crewmate_id, task_id, wall_minutes);
    // The built-in hold is in the docs and behind `my_limits`; the prompt of a crewmate nobody limited stays as it was.
    let hold = if effective_of(&hub.crew.store, crewmate_id)
        .heavy_hold_minutes
        .source
        == Source::BuiltIn
    {
        0
    } else {
        v["heavy_hold_minutes"].as_u64().unwrap_or(0)
    };
    if wall_minutes.is_none() && hold == 0 && v.get("cpu_max_pct").is_none() {
        return String::new();
    }
    let mut parts = Vec::new();
    if let Some(m) = wall_minutes {
        parts.push(format!("this task is stopped after {m} minutes of running"));
    }
    if hold > 0 {
        parts.push(format!(
            "a build or test run through `atlas run --heavy` is stopped after {hold} minutes on the shared queue"
        ));
    }
    if let Some(c) = v["cpu_max_pct"].as_u64() {
        parts.push(format!("your CPU is capped at {c}% of one core"));
    }
    format!(
        "Limits: {}. The `my_limits` tool says how much is left.\n",
        parts.join("; ")
    )
}

/// What `user`'s leaf has used right now: `None` for a crewmate that does not run in a cgroup (not isolated, no helper, an
/// older helper) or when the helper does not answer. One socket call, off the async runtime.
pub(crate) async fn snapshot(
    hub: &crate::server::Hub,
    crewmate_id: &str,
) -> Option<super::spawn::limits::LeafStats> {
    #[cfg(unix)]
    {
        let setup = hub.crew.store.isolation().cloned()?;
        let user = hub.crew.store.isolated(crewmate_id)?.user;
        tokio::task::spawn_blocking(move || {
            super::spawn::client::Client::at(&setup.socket)
                .leaf_stats(&user)
                .ok()
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(not(unix))]
    {
        let _ = (hub, crewmate_id);
        None
    }
}

/// What a task used between two readings of its crewmate's cgroup, as `task_resources` of the audit says it. `shared`:
/// another task of the crewmate ran at the same time, so the counters are the crewmate's, not this task's alone.
pub fn task_usage(
    task_id: &str,
    wall_s: u64,
    before: &super::spawn::limits::LeafStats,
    after: &super::spawn::limits::LeafStats,
    shared: bool,
) -> serde_json::Value {
    let sum = |s: &super::spawn::limits::LeafStats, w: bool| -> u64 {
        s.io.iter()
            .map(|d| if w { d.wbytes } else { d.rbytes })
            .sum()
    };
    serde_json::json!({
        "task_id": task_id,
        "wall_s": wall_s,
        "cpu_s": after.cpu_usage_us.saturating_sub(before.cpu_usage_us) as f64 / 1e6,
        "cpu_throttled_s": after.cpu_throttled_us.saturating_sub(before.cpu_throttled_us) as f64 / 1e6,
        "memory_peak": after.memory_peak,
        "io_read": sum(after, false).saturating_sub(sum(before, false)),
        "io_write": sum(after, true).saturating_sub(sum(before, true)),
        "shared": shared,
    })
}

/// A task ended: write `task_resources` in its crewmate's audit when there are counters to compare.
pub(crate) async fn task_ended(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    task_id: &str,
    before: Option<super::spawn::limits::LeafStats>,
    began: std::time::Instant,
    shared: bool,
) {
    let Some(before) = before else {
        return;
    };
    let Some(after) = snapshot(hub, crewmate_id).await else {
        return;
    };
    hub.crew.audit.record(
        Some(crewmate_id),
        "task_resources",
        task_usage(task_id, began.elapsed().as_secs(), &before, &after, shared),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::spawn::limits::{IoStat, LeafStats};

    #[test]
    fn a_tasks_usage_is_the_difference_of_two_readings_and_says_when_it_is_shared() {
        let before = LeafStats {
            cpu_usage_us: 1_000_000,
            cpu_throttled_us: 500_000,
            io: vec![IoStat {
                dev: "8:0".into(),
                rbytes: 100,
                wbytes: 1000,
            }],
            ..LeafStats::default()
        };
        let after = LeafStats {
            cpu_usage_us: 4_500_000,
            cpu_throttled_us: 2_000_000,
            memory_peak: 123,
            io: vec![IoStat {
                dev: "8:0".into(),
                rbytes: 400,
                wbytes: 5000,
            }],
            ..LeafStats::default()
        };
        let v = task_usage("t1", 90, &before, &after, true);
        assert_eq!(v["cpu_s"], 3.5);
        assert_eq!(v["cpu_throttled_s"], 1.5);
        assert_eq!(
            (v["io_read"].as_u64(), v["io_write"].as_u64()),
            (Some(300), Some(4000))
        );
        assert_eq!(
            (v["wall_s"].as_u64(), v["memory_peak"].as_u64()),
            (Some(90), Some(123))
        );
        assert_eq!(v["shared"], true);
        // A helper that restarted resets nothing in the kernel, but a counter that went down never goes negative.
        let v = task_usage("t1", 1, &after, &before, false);
        assert_eq!(v["cpu_s"], 0.0);
        assert_eq!(v["io_read"], 0);
    }

    fn rates(cpu: Option<u32>, hold: Option<u32>) -> Rates {
        Rates {
            cpu_max_pct: cpu,
            heavy_hold_minutes: hold,
            ..Rates::default()
        }
    }

    fn at(e: Option<Sourced<u32>>) -> Option<(u32, Source)> {
        e.map(|s| (s.value, s.source))
    }

    #[test]
    fn the_crewmates_setting_beats_its_groups_beats_the_servers() {
        let e = effective(
            rates(Some(200), None),
            rates(Some(400), None),
            rates(Some(800), None),
        );
        assert_eq!(at(e.cpu_max_pct), Some((200, Source::Crewmate)));
        let e = effective(
            rates(None, None),
            rates(Some(400), None),
            rates(Some(800), None),
        );
        assert_eq!(at(e.cpu_max_pct), Some((400, Source::Group)));
        let e = effective(rates(None, None), rates(None, None), rates(Some(800), None));
        assert_eq!(at(e.cpu_max_pct), Some((800, Source::Server)));
        // Nothing anywhere is no cap (fair weights only), never a default number.
        let none = Rates::default();
        assert_eq!(effective(none, none, none).cpu_max_pct, None);
    }

    #[test]
    fn the_hold_is_sixty_minutes_unless_a_scope_says_otherwise_and_zero_is_no_limit() {
        let none = Rates::default();
        let h = |e: Effective| (e.heavy_hold_minutes.value, e.heavy_hold_minutes.source);
        assert_eq!(h(effective(none, none, none)), (60, Source::BuiltIn));
        // A server default of 30 applies to everyone below it.
        assert_eq!(
            h(effective(none, none, rates(None, Some(30)))),
            (30, Source::Server)
        );
        // A crewmate that says 0 has no limit, even when its group and the server say 45: the nearest scope that says
        // something wins, and "no limit" is something.
        assert_eq!(
            h(effective(
                rates(None, Some(0)),
                rates(None, Some(45)),
                rates(None, Some(45))
            )),
            (0, Source::Crewmate)
        );
        // ...and the group's 0 does the same for its members that say nothing.
        assert_eq!(
            h(effective(none, rates(None, Some(0)), none)),
            (0, Source::Group)
        );
    }

    #[test]
    fn what_the_wire_may_say_is_what_an_agent_can_run_under() {
        assert_eq!(parse_cpu("cpu_max_pct", 0), Ok(None));
        assert_eq!(parse_cpu("cpu_max_pct", 10), Ok(Some(10)));
        assert!(
            parse_cpu("cpu_max_pct", 9)
                .unwrap_err()
                .contains("at least 10")
        );
        assert_eq!(parse_io("io_read_bps_max", 0), Ok(None));
        assert_eq!(parse_io("io_read_bps_max", 1 << 20), Ok(Some(1 << 20)));
        assert!(
            parse_io("io_read_bps_max", (1 << 20) - 1)
                .unwrap_err()
                .contains("1 MiB")
        );
        assert_eq!(parse_hold("h", -1), Ok(None));
        assert_eq!(parse_hold("h", 0), Ok(Some(0)));
        assert_eq!(parse_hold("h", 1440), Ok(Some(1440)));
        assert!(parse_hold("h", 1441).is_err());
        assert!(parse_hold("h", -2).is_err());
    }

    #[test]
    fn the_helper_is_told_only_the_caps_that_are_set() {
        let e = Effective {
            cpu_max_pct: Some(Sourced {
                value: 150,
                source: Source::Group,
            }),
            io_write_bps_max: Some(Sourced {
                value: 8 << 20,
                source: Source::Server,
            }),
            ..Effective::default()
        };
        assert_eq!(
            e.for_helper(),
            Limits {
                cpu_max_pct: Some(150),
                io_read_bps_max: None,
                io_write_bps_max: Some(8 << 20)
            }
        );
    }

    #[test]
    fn a_job_of_a_crewmate_gets_the_tasks_deadline_and_its_hold_in_seconds() {
        let v = heavy_vars(Some(45), Some(1_700_000_000));
        assert_eq!(
            v,
            vec![
                ("ATLAS_HEAVY_DEADLINE".to_string(), "1700000000".to_string()),
                ("ATLAS_HEAVY_MAX_RUN".to_string(), "2700".to_string()),
            ]
        );
        // A task with no wall limit and a crewmate with no hold: its jobs run as a person's do.
        assert!(heavy_vars(None, None).is_empty());
        assert_eq!(heavy_vars(None, Some(5)).len(), 1);
    }
}
