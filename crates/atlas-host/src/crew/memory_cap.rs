//! hostd's side of the per-agent memory cap (#296): what the cap is (`agent_memory_max`, or computed),
//! telling the spawn helper (which owns the cgroups), and what to report when there is none.
//!
//! The helper applies the cap; hostd only computes it and asks. The cap depends on two settings
//! (`agent_memory_max`, `max_agents`) and the machine, so it is pushed when either setting changes and
//! again before an agent starts: a helper that restarted forgot it and would run on its own default.
//!
//! A crewmate can have a cap of its own (#807): its `memory_max` (`limits.json`), else its group's
//! `agent_memory_max`, else the server's. The helper keeps those per crewmate and names the setting that set
//! the cap when it kills an agent for memory.

use serde_json::{Value, json};

use super::spawn::cgroup::{self, CapSource, Status};
use super::store::{CrewSettings, CrewStore};
use crate::server::Hub;

/// Smallest `agent_memory_max` accepted: below this not even a shell starts under the cap.
pub const MIN_EXPLICIT: u64 = 64 << 20;

/// `Err` for a value no agent could run under; `Ok(None)` for `0` (back to the computed default).
pub fn parse_setting(bytes: u64) -> Result<Option<u64>, String> {
    match bytes {
        0 => Ok(None),
        n if n < MIN_EXPLICIT => Err(format!(
            "agent_memory_max must be at least {} (or 0 for the computed default): an agent cannot run in {}",
            cgroup::human(MIN_EXPLICIT),
            cgroup::human(n)
        )),
        n => Ok(Some(n)),
    }
}

/// `Err` for a heavy budget no gate could run under; `Ok(None)` for `0` (back to the computed default).
pub fn parse_heavy_setting(bytes: u64) -> Result<Option<u64>, String> {
    match bytes {
        0 => Ok(None),
        n if n < MIN_EXPLICIT => Err(format!(
            "heavy_memory_max must be at least {} (or 0 for the computed default): a build cannot run in {}",
            cgroup::human(MIN_EXPLICIT),
            cgroup::human(n)
        )),
        n => Ok(Some(n)),
    }
}

/// The memory every heavy job (the `gate` tool's runs) may use together under `settings` on a machine with `mem_total`
/// bytes: the setting, or what the machine has left after hostd and the agents (`cgroup::compute_heavy_cap`).
pub fn heavy_cap_for(settings: &CrewSettings, mem_total: u64) -> u64 {
    cgroup::compute_heavy_cap(settings.heavy_memory_max, mem_total, settings.max_agents)
}

/// The cap agents get under `settings` on a machine with `mem_total` bytes.
#[cfg(unix)]
pub fn cap_for(settings: &CrewSettings, mem_total: u64) -> u64 {
    cgroup::compute_cap(settings.agent_memory_max, mem_total, settings.max_agents)
}

/// The cap of `crewmate_id` when it is not the server's: its own `memory_max`, else its group's
/// `agent_memory_max`, with the setting it came from. `None` is the server's cap.
pub(crate) fn own_cap(store: &CrewStore, crewmate_id: &str) -> Option<(u64, CapSource)> {
    if let Some(n) = store.crewmate_limits(crewmate_id).memory_max {
        return Some((n, CapSource::Crewmate));
    }
    let group = store.load_group(&store.group_of(crewmate_id)?).ok()?;
    group.agent_memory_max.map(|n| (n, CapSource::Group))
}

/// This machine's memory, in bytes (`/proc/meminfo`); 0 where there is none (the cap is then the floor).
#[cfg(unix)]
pub fn mem_total() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| cgroup::mem_total_of(&t))
        .unwrap_or(0)
}

/// Tell the helper the current cap and return what it reports. Without a helper (no isolation, a Mac,
/// a server installed before the cap) the answer is `available: false` and nothing is asked. Blocking:
/// one unix-socket call, so async callers use [`apply_async`].
pub(crate) fn apply(hub: &Hub) -> Status {
    plan(hub, None).run()
}

/// [`apply`] off the async runtime. With `only`, just that crewmate's own cap is pushed next to the common
/// one (the agent about to start); without it, every crewmate's (a setting changed).
pub(crate) async fn apply_async(hub: &Hub, only: Option<&str>) -> Status {
    // The files are read here, the socket calls happen off the runtime.
    let plan = plan(hub, only);
    tokio::task::spawn_blocking(move || plan.run())
        .await
        .unwrap_or_else(|e| Status::off(format!("memory cap check failed: {e}")))
}

/// One crewmate's user, its own cap (with the setting it came from), how many tasks it runs at once and its CPU and
/// disk caps (#710).
type UserCap = (
    String,
    Option<(u64, CapSource)>,
    usize,
    super::spawn::limits::Limits,
);

/// What to tell the helper: the common cap and each crewmate's own (`None`: back to the common one, so removing
/// a limit takes effect on a leaf that already exists).
struct Plan {
    setup: Option<super::spawn::layout::Setup>,
    settings: CrewSettings,
    users: Vec<UserCap>,
}

fn plan(hub: &Hub, only: Option<&str>) -> Plan {
    let store = &hub.crew.store;
    let ids: Vec<String> = match only {
        Some(id) => vec![id.to_string()],
        None => store
            .list_crewmate_dirs()
            .iter()
            .filter_map(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect(),
    };
    let setup = store.isolation().cloned();
    let users = setup
        .iter()
        .flat_map(|s| ids.iter().filter_map(|id| s.of(id).map(|i| (i.user, id))))
        .map(|(user, id)| {
            (
                user,
                own_cap(store, id),
                crate::crew::runner::tasks_at_once_of(store, id),
                super::resources::effective_of(store, id).for_helper(),
            )
        })
        .collect();
    Plan {
        setup,
        settings: store.load_crew_settings(),
        users,
    }
}

impl Plan {
    fn run(self) -> Status {
        #[cfg(unix)]
        {
            let Some(setup) = &self.setup else {
                return Status::off(
                    "crewmates do not run as their own users here (no spawn helper)",
                );
            };
            let client = super::spawn::client::Client::at(&setup.socket);
            let heavy = heavy_cap_for(&self.settings, mem_total());
            // An older helper has no heavy node: a gate then runs in the crewmate's own leaf, as it always did.
            let _ = client.set_heavy_memory(heavy);
            let status = match client.set_memory_cap(cap_for(&self.settings, mem_total())) {
                Ok(s) => s,
                // An older helper answers an error for a request it does not know.
                Err(e) => {
                    return Status::off(format!("the spawn helper did not accept the cap: {e}"));
                }
            };
            let server_cap = cap_for(&self.settings, mem_total());
            // The containers helper (#1003) has a cgroup tree of its own, with a leaf per crewmate for its daemon: the same
            // caps are written there, so what the daemon and its containers use counts against the crewmate's limit too.
            // Only a server installed with `--containers` has it.
            let containers = super::spawn::layout::active_at(&setup.containers_socket)
                .then(|| super::spawn::client::Client::at(&setup.containers_socket));
            if let Some(c) = &containers {
                let _ = c.set_memory_cap(server_cap);
            }
            for (user, own, at_once, rates) in &self.users {
                let cap = leaf_cap(*own, server_cap, *at_once);
                for helper in std::iter::once(&client).chain(containers.as_ref()) {
                    // An older helper does not know this request: the common cap stays, as it always was.
                    let _ = helper.set_user_memory_cap(
                        user,
                        cap.map(|o| o.0),
                        cap.map_or(CapSource::Server, |o| o.1),
                    );
                    // The CPU and disk caps (#710): an older helper does not know them either, and a leaf is never
                    // refused its agent for them; `crew_resources_get` reports what could not be applied.
                    let _ = helper.set_user_limits(user, *rates);
                }
            }
            status
        }
        #[cfg(not(unix))]
        {
            let Self {
                setup,
                settings,
                users,
            } = self;
            let _ = (setup, settings, users);
            Status::off("per-agent memory caps need Linux")
        }
    }
}

/// The cap of a crewmate's leaf: its own (or its group's) cap, else the server's, times the tasks it runs at once, since the
/// leaf holds all their agents and each keeps the cap it would have alone (#802). `None` is the common cap, as before.
#[cfg(unix)]
fn leaf_cap(
    own: Option<(u64, CapSource)>,
    server_cap: u64,
    tasks_at_once: usize,
) -> Option<(u64, CapSource)> {
    if tasks_at_once <= 1 {
        return own;
    }
    let (base, source) = own.unwrap_or((server_cap, CapSource::Server));
    Some((base.saturating_mul(tasks_at_once as u64), source))
}

/// What the caps of the agents that can run at once add up to: for each pool (a limited group's, or the shared
/// rest) the `limit` largest caps among its members, then the `server_max` largest of those. `entries` is
/// `(pool, pool limit, cap)`, one per crewmate (one per task slot once a crewmate runs several).
fn caps_sum(entries: &[(String, usize, u64)], server_max: usize) -> u64 {
    let mut pools: std::collections::BTreeMap<&str, (usize, Vec<u64>)> = Default::default();
    for (pool, limit, cap) in entries {
        pools.entry(pool).or_insert((*limit, vec![])).1.push(*cap);
    }
    let mut counted: Vec<u64> = pools
        .into_values()
        .flat_map(|(limit, mut caps)| {
            caps.sort_unstable_by(|a, b| b.cmp(a));
            caps.truncate(limit);
            caps
        })
        .collect();
    counted.sort_unstable_by(|a, b| b.cmp(a));
    counted.truncate(server_max);
    counted.iter().sum()
}

/// The `memory_budget` object of `crew_settings_get` (#807): the sum of the caps of the crewmates that can run
/// at once, next to this machine's memory (`null` where hostd cannot read it), and whether the sum is over it.
/// Nothing is enforced by it: the caps are per agent; this says what they promise together.
pub(crate) fn budget(hub: &Hub) -> Value {
    let store = &hub.crew.store;
    let settings = store.load_crew_settings();
    #[cfg(unix)]
    let total = mem_total();
    #[cfg(not(unix))]
    let total = 0;
    let server_cap = cgroup::compute_cap(settings.agent_memory_max, total, settings.max_agents);
    let sum_limited = store.group_slot_sum(None);
    let rest = settings.max_agents.saturating_sub(sum_limited);
    let entries: Vec<(String, usize, u64)> = store
        .list_crewmates()
        .iter()
        .filter(|c| store.crewmate_status(&c.id) != super::store::Status::Archived)
        .map(|c| {
            let limited = store
                .group_of(&c.id)
                .and_then(|g| store.load_group(&g).ok())
                .and_then(|g| g.max_agents.map(|n| (g.id, n)));
            let (pool, limit) = limited.unwrap_or_else(|| (String::new(), rest));
            let cap = own_cap(store, &c.id).map_or(server_cap, |o| o.0);
            (
                pool,
                limit,
                cap,
                super::runner::tasks_at_once_of(store, &c.id),
            )
        })
        .flat_map(|(pool, limit, cap, at_once)| std::iter::repeat_n((pool, limit, cap), at_once))
        .collect();
    let sum = caps_sum(&entries, settings.max_agents);
    json!({
        "caps_sum": sum,
        "mem_total": (total > 0).then_some(total),
        "over": total > 0 && sum > total,
    })
}

/// The `memory_cap` object of `crew_settings_get`.
pub(crate) fn report(hub: &Hub) -> Value {
    json!(apply(hub))
}

/// The `heavy_memory` object of `crew_settings_get` and of `hostd`'s info: the memory budget of the gate's runs, in bytes,
/// the setting it came from, and whether the spawn helper applies it (`applied`; else `reason` says why there is no
/// separate budget and a gate shares its crewmate's cap). The machine's memory is there to read the budget against.
pub(crate) fn heavy_report(hub: &Hub) -> Value {
    let mut report = heavy_figures(hub);
    #[cfg(unix)]
    let status = match hub.crew.store.isolation() {
        None => Status::off("crewmates do not run as their own users here (no spawn helper)"),
        Some(setup) => match super::spawn::client::Client::at(&setup.socket)
            .set_heavy_memory(report["bytes"].as_u64().unwrap_or_default())
        {
            Ok(s) => s,
            Err(e) => Status::off(format!(
                "the spawn helper did not accept the heavy budget: {e}; run atlas crew install again"
            )),
        },
    };
    #[cfg(not(unix))]
    let status = Status::off("heavy budgets need Linux");
    report["applied"] = json!(status.available);
    report["reason"] = json!(status.reason);
    report
}

/// The budget of the gate's runs and where it comes from, without asking the helper: `{bytes, source, mem_total}`
/// (`atlas hostd --status`, which `atlas crew status --json` carries, reports it).
pub(crate) fn heavy_figures(hub: &Hub) -> Value {
    let settings = hub.crew.store.load_crew_settings();
    #[cfg(unix)]
    let total = mem_total();
    #[cfg(not(unix))]
    let total = 0;
    json!({
        "bytes": heavy_cap_for(&settings, total),
        "source": if settings.heavy_memory_max.is_some() { "setting" } else { "computed" },
        "mem_total": (total > 0).then_some(total),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn the_setting_takes_zero_as_the_default_and_refuses_what_cannot_run() {
        assert_eq!(parse_setting(0), Ok(None));
        assert_eq!(parse_setting(2 * GIB), Ok(Some(2 * GIB)));
        assert_eq!(parse_setting(MIN_EXPLICIT), Ok(Some(MIN_EXPLICIT)));
        let e = parse_setting(MIN_EXPLICIT - 1).unwrap_err();
        assert!(e.contains("at least 64 MiB"), "{e}");
    }

    #[test]
    fn the_caps_that_can_run_at_once_are_the_largest_of_each_pool_up_to_its_limit() {
        let e = |pool: &str, limit, gib| (pool.to_string(), limit, gib * GIB);
        // A group of 2 agents with three members counts its two largest; the rest (limit 1) its largest.
        let entries = [
            e("g", 2, 8),
            e("g", 2, 4),
            e("g", 2, 1),
            e("", 1, 6),
            e("", 1, 2),
        ];
        assert_eq!(caps_sum(&entries, 3), (8 + 4 + 6) * GIB);
        // The server's limit is the last word, whatever the pools say.
        assert_eq!(caps_sum(&entries, 2), (8 + 6) * GIB);
        // A pool with no slot left counts nothing; nobody counts nothing.
        assert_eq!(caps_sum(&[e("", 0, 5)], 4), 0);
        assert_eq!(caps_sum(&[], 4), 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_leaf_holds_the_cap_of_each_task_it_runs_at_once() {
        let own = Some((2 * GIB, CapSource::Crewmate));
        // One task: nothing changes, the common cap or the crewmate's own.
        assert_eq!(leaf_cap(None, 3 * GIB, 1), None);
        assert_eq!(leaf_cap(own, 3 * GIB, 1), own);
        // Several: each keeps the cap it would have alone, named after the setting that set it.
        assert_eq!(
            leaf_cap(own, 3 * GIB, 3),
            Some((6 * GIB, CapSource::Crewmate))
        );
        assert_eq!(
            leaf_cap(None, 3 * GIB, 2),
            Some((6 * GIB, CapSource::Server))
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_cap_follows_both_settings() {
        let mut s = CrewSettings {
            max_agents: 4,
            ..CrewSettings::default()
        };
        assert_eq!(cap_for(&s, 16 * GIB), 3 * GIB);
        // More agents share the same memory: each gets less.
        s.max_agents = 8;
        assert_eq!(cap_for(&s, 16 * GIB), (3 * GIB) / 2);
        // An explicit cap beats the computation.
        s.agent_memory_max = Some(5 * GIB);
        assert_eq!(cap_for(&s, 16 * GIB), 5 * GIB);
    }

    #[test]
    fn the_setting_round_trips_and_an_old_crew_json_reads_as_unset() {
        let s = CrewSettings {
            agent_memory_max: Some(3 * GIB),
            ..CrewSettings::default()
        };
        let back: CrewSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.agent_memory_max, Some(3 * GIB));
        // crew.json written before the setting existed.
        let old: CrewSettings =
            serde_json::from_str(r#"{"short_replies":true,"paused":false,"max_agents":4}"#)
                .unwrap();
        assert_eq!(old.agent_memory_max, None);
        // Unset is not written at all, so an older hostd reading the file is not confused.
        let json = serde_json::to_value(CrewSettings::default()).unwrap();
        assert!(json.get("agent_memory_max").is_none(), "{json}");
    }
}
