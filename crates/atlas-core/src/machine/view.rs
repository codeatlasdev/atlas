//! The Machine view (#129): why the machine is slow and what each agent runs, in one report. [`aggregate`] is pure
//! (every input is a parameter), so the tests pin each rule without a process table or a queue directory.

use serde::Serialize;

use super::Load;
use crate::heavy::{self, Gates, LabelRuns, Status};
use crate::taskcache;

/// Services listed (the heaviest first): the view is a "who is eating the machine" list, not an
/// inventory.
pub const TOP_SERVICES: usize = 8;
/// Projects listed in the cache section (the ones that saved the most time).
pub const TOP_CACHE_PROJECTS: usize = 5;
/// Days "recently" covers in the cache section.
const CACHE_RECENT_DAYS: u64 = 7;

/// The heavy gates' thresholds, so the gauges can draw the line a job waits at.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct GateView {
    /// A job starts only while the 5-minute load is below this; `null`: gate off.
    pub max_load: Option<f64>,
    /// A job starts only while at least this percent of memory is free; `null`: gate off.
    pub min_mem_pct: Option<u8>,
    /// What holds a job back right now (`load` | `memory`), `null` when the gates are open.
    pub holding: Option<&'static str>,
}

/// One service of one project, with what the runner says about its memory (#131).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServiceUse {
    /// The registry entry: two folders may share a name, never an id.
    pub project_id: String,
    pub project: String,
    pub name: String,
    pub state: String,
    /// Bytes of the process tree, `null` while it is not running.
    pub memory_rss: Option<u64>,
    /// `rising` | `flat` | `falling`, `null` until the runner has enough samples.
    pub memory_trend: Option<String>,
    pub memory_trend_mb_min: Option<f64>,
    /// `ok` | `warn` | `over` against the service's `memory_warn` / `max_memory`.
    pub budget_state: String,
    pub memory_leak: Option<String>,
    /// Percent of one core (can exceed 100).
    pub cpu: Option<u64>,
}

/// A terminal's process tree (a shell, an agent, whatever runs in a pane).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TermUse {
    pub pty: String,
    pub pid: u32,
    pub cwd: String,
    /// The program line (`omp --auto-approve`), the title when the terminal has no argv.
    pub command: String,
    pub created_at: u64,
    /// Bytes of the tree, `null` when the process could not be sampled.
    pub mem: Option<u64>,
    /// Percent of one core (can exceed 100).
    pub cpu: Option<f64>,
}

/// One heavy label's run history.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunHistory {
    pub label: String,
    /// Seconds per run, oldest first.
    pub secs: Vec<u64>,
    pub avg_s: u64,
    pub last_s: u64,
    pub max_s: u64,
}

/// One project's share of the task cache.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CacheProject {
    pub name: String,
    pub hits: u64,
    pub misses: u64,
    pub saved_ms: u64,
    /// Whole percent of runs served from the cache, `null` before the first run.
    pub hit_rate: Option<u8>,
}

/// The task cache (`atlas_core::taskcache`): what `atlas cache status` prints.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CacheView {
    pub entries: usize,
    /// Bytes on disk.
    pub bytes: u64,
    /// The cap (`cache.max_bytes`) the store is trimmed to.
    pub max_bytes: u64,
    pub hits: u64,
    pub misses: u64,
    /// Whole percent of runs served from the cache, `null` before the first run.
    pub hit_rate: Option<u8>,
    /// Milliseconds hits did not have to run, since the cache was created (or cleared).
    pub saved_ms: u64,
    /// The same over the last [`CACHE_RECENT_DAYS`] days.
    pub saved_7d_ms: u64,
    /// The projects that saved the most time first, at most [`TOP_CACHE_PROJECTS`].
    pub projects: Vec<CacheProject>,
}

/// Everything the Machine view shows; one poll, one payload.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    /// Unix milliseconds the report was taken.
    pub at: u64,
    pub cores: usize,
    /// `null` where the OS has no load average (Windows).
    pub load: Option<Load>,
    /// Percent of memory free, `null` when unreadable.
    pub mem_available_pct: Option<u8>,
    /// Installed memory in bytes, `null` when unreadable.
    pub mem_total_bytes: Option<u64>,
    pub gates: GateView,
    pub heavy: Status,
    pub history: Vec<RunHistory>,
    /// Heaviest first, at most [`TOP_SERVICES`].
    pub services: Vec<ServiceUse>,
    /// Heaviest first.
    pub terminals: Vec<TermUse>,
    pub cache: CacheView,
}

/// What the report is built from.
pub struct Inputs {
    pub at: u64,
    pub cores: usize,
    pub load: Option<(f64, f64, f64)>,
    pub mem_available_pct: Option<u8>,
    pub mem_total_bytes: Option<u64>,
    pub gates: Gates,
    pub heavy: Status,
    pub runs: Vec<LabelRuns>,
    /// The services that run, of every project with a live runner.
    pub services: Vec<ServiceUse>,
    pub terminals: Vec<TermUse>,
    pub cache: taskcache::Status,
}

pub fn aggregate(i: Inputs) -> Report {
    // As the next job to get a slot meets them: beside the ones that run now.
    let beside = i.heavy.running.len().min(i.heavy.slots.saturating_sub(1));
    let gates = i.gates.beside(beside, i.heavy.slots, i.cores);
    let holding = gates
        .hold(&heavy::Readings {
            load: i.load.map(heavy::gate_load),
            free_pct: i.mem_available_pct,
            level: i.heavy.pressure.level,
            swap_growth: i.heavy.pressure.swap_growth_bytes_per_min,
            room: None,
        })
        .map(|h| match h {
            heavy::Hold::Load { .. } => "load",
            _ => "memory",
        });
    let mut services = i.services;
    // Heaviest first; a tie keeps the project/service order the runner reported (stable sort).
    services.sort_by_key(|s| std::cmp::Reverse(s.memory_rss));
    services.truncate(TOP_SERVICES);

    let mut terminals = i.terminals;
    terminals.sort_by_key(|t| std::cmp::Reverse(t.mem));

    Report {
        at: i.at,
        cores: i.cores,
        load: i
            .load
            .map(|(one, five, fifteen)| Load { one, five, fifteen }),
        mem_available_pct: i.mem_available_pct,
        mem_total_bytes: i.mem_total_bytes,
        gates: GateView {
            max_load: gates.max_load,
            min_mem_pct: gates.min_mem_pct,
            holding,
        },
        heavy: i.heavy,
        history: i.runs.into_iter().filter_map(run_history).collect(),
        services,
        terminals,
        cache: cache_view(&i.cache, i.at),
    }
}

/// Whole percent of `hits` over `hits + misses`, `None` when there was no run.
fn rate(hits: u64, misses: u64) -> Option<u8> {
    let n = hits + misses;
    (n > 0).then(|| ((hits * 100 + n / 2) / n) as u8)
}

/// The cache as the drawer shows it; `now` (Unix ms) decides what "the last 7 days" is.
pub fn cache_view(st: &taskcache::Status, now: u64) -> CacheView {
    let t = &st.stats.total;
    let mut projects: Vec<CacheProject> = st
        .stats
        .projects
        .iter()
        .map(|(name, p)| CacheProject {
            name: name.clone(),
            hits: p.hits,
            misses: p.misses,
            saved_ms: p.saved_ms,
            hit_rate: rate(p.hits, p.misses),
        })
        .collect();
    // Most time saved first; a tie keeps the (alphabetical) order of the map.
    projects.sort_by_key(|p| std::cmp::Reverse(p.saved_ms));
    projects.truncate(TOP_CACHE_PROJECTS);
    CacheView {
        entries: st.entries,
        bytes: st.bytes,
        max_bytes: st.max_bytes,
        hits: t.hits,
        misses: t.misses,
        hit_rate: rate(t.hits, t.misses),
        saved_ms: t.saved_ms,
        saved_7d_ms: st.stats.saved_since(now, CACHE_RECENT_DAYS),
        projects,
    }
}

fn run_history(r: LabelRuns) -> Option<RunHistory> {
    let last_s = *r.secs.last()?;
    Some(RunHistory {
        avg_s: r.secs.iter().sum::<u64>() / r.secs.len() as u64,
        max_s: r.secs.iter().copied().max().unwrap_or(last_s),
        last_s,
        label: r.label,
        secs: r.secs,
    })
}
