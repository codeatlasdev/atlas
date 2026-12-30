//! Machine-wide queue for heavy jobs (builds, test suites, benches): at most N run at once on the
//! whole machine, whichever worktree, agent or user shell started them, in arrival order.
//!
//! Everything lives in one directory (`~/.atlas/heavy`, or on a crew server the sticky directory every user
//! shares, [`Dir::default_dir`]) and nothing in it
//! can go stale:
//!
//! * `slot-<i>.lock`: one per slot; the running job holds an exclusive [`sys::try_lock`] on it, so
//!   the OS frees the slot the moment the holder dies (any way it dies).
//! * `jobs/<id>.json` + `jobs/<id>.lock`: one record per queued or running job. The job holds the
//!   `.lock` for its whole life, so a record whose lock is free belongs to a dead job (no pid
//!   guessing, pids get recycled) and is ignored and swept.
//! * `history.json` (`history-<user>.json` per user in a shared queue): the last run times per label, the ETA source.
//!
//! Fairness is FIFO: only the oldest live queued job (ids are `<queued_at_ms>-<pid>`) may take a free slot, after it
//! passed the gates ([`Gates`]). A job the gates hold stays queued, without a slot, and nobody skips ahead of it.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::sys::{self, PressureLevel};

/// Slot count override (a positive integer).
pub const ENV_SLOTS: &str = "ATLAS_HEAVY_SLOTS";
/// Queue directory override (tests, sandboxes).
pub const ENV_DIR: &str = "ATLAS_HEAVY_DIR";
/// Load gate override: a job starts beside other heavy jobs only while the load ([`gate_load`]) is below this, plus the
/// share of each of them ([`Gates::beside`]). `0` turns the gate off. Default `0.75 * cores`: a machine at its core count is
/// already saturated by something the queue does not run.
pub const ENV_MAXLOAD: &str = "ATLAS_HEAVY_MAXLOAD";
/// Seconds the next job in line waits for the load gate before it runs anyway (default 120: everyone behind it waits
/// too, and a busy CPU only slows it). The memory gate never gives up: a job
/// started while memory is short is what froze a 24 GB laptop (two desktop test suites at 14 GB each).
pub const ENV_LOAD_WAIT: &str = "ATLAS_HEAVY_WAIT";
/// Set in a heavy job's environment: a heavy job started inside one (a script that queues itself, run by a gate that
/// already holds a slot) runs in the parent's slot instead of queueing for a second one, which could deadlock.
pub const ENV_JOB: &str = "ATLAS_HEAVY_JOB";
/// Set in a heavy job's environment: how many workers the job may run (its share of the cores, the number
/// `CARGO_BUILD_JOBS` gets). For tools whose worker count is a flag, such as `bun test --parallel=N`.
pub const ENV_WORKERS: &str = "ATLAS_HEAVY_WORKERS";
/// Memory gate override: a job starts only while at least this percent of memory is free
/// (default 20). `0` turns the gate off. Also `heavy.min_mem_pct` in `~/.atlas/config.json`.
pub const ENV_MINMEM: &str = "ATLAS_HEAVY_MINMEM";
/// Unix seconds after which a job must not run: the end of what the task of a crewmate that started it may still use
/// (crew `wall_minutes_per_task`). hostd sets it for crewmates' agents; a person's own runs have none.
pub const ENV_DEADLINE: &str = "ATLAS_HEAVY_DEADLINE";
/// Seconds one job may hold a slot once it has one (crew `heavy_hold_minutes`). Set by hostd like [`ENV_DEADLINE`].
pub const ENV_MAX_RUN: &str = "ATLAS_HEAVY_MAX_RUN";
/// Exit code of `atlas run --heavy` for a job that was stopped, or never started, because of [`ENV_MAX_RUN`] or
/// [`ENV_DEADLINE`] (`timeout(1)`'s convention). hostd reads it to tell a gate that hit its limit from one that failed.
pub const EXIT_LIMIT: i32 = 124;

/// Default of the load gate, as a fraction of the cores.
pub(crate) const LOAD_PER_CORE: f64 = 0.75;
/// Default of [`ENV_LOAD_WAIT`].
const LOAD_WAIT_S: u64 = 120;
/// Default of the memory gate: percent of memory that must be free.
const DEFAULT_MIN_MEM_PCT: u8 = 20;
/// Memory one default slot is allowed to claim: a cold build of this workspace peaks around it.
const GB_PER_SLOT: u64 = 8;
/// Swap gaining more than this per minute means something is being pushed out of memory now.
const SWAP_GROWTH_PER_MIN: u64 = 256 << 20;
/// Two swap readings closer than this say nothing about a rate; further apart than [`SWAP_SAMPLE_MAX_MS`], neither.
const SWAP_SAMPLE_MIN_MS: u64 = 10_000;
const SWAP_SAMPLE_MAX_MS: u64 = 300_000;
/// How often a held job rewrites the numbers of its hold.
const HOLD_REFRESH_MS: u64 = 5_000;

/// Past runs kept per label for the ETA.
const HISTORY_KEEP: usize = 8;

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Queued,
    Running,
}

/// The small JSON record of one queued or running job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// `<queued_at_ms, zero padded>-<pid>`: sorts in arrival order, unique per process.
    pub id: String,
    pub pid: u32,
    /// The account that runs the job: who holds a slot, in a queue several users share.
    #[serde(default)]
    pub user: String,
    pub label: String,
    /// The command line, for humans.
    pub command: String,
    pub cwd: String,
    /// Project name (the folder the job was started in resolves to), for the status listing.
    pub project: String,
    pub state: State,
    /// Unix milliseconds.
    pub queued_at: u64,
    /// Unix milliseconds, set when the job got its slot.
    pub started_at: Option<u64>,
    /// The slot a running job holds.
    pub slot: Option<usize>,
    /// Bytes its process tree is expected to take at its peak, from its label's past runs.
    #[serde(default)]
    pub peak_bytes: Option<u64>,
    /// Bytes its process tree takes now, sampled while it runs.
    #[serde(default)]
    pub mem_bytes: Option<u64>,
    /// The gate that keeps it, next in line, from starting.
    #[serde(default)]
    pub hold: Option<Hold>,
    /// Unix milliseconds since the gates have been keeping it.
    #[serde(default)]
    pub held_since: Option<u64>,
    /// The process that submitted it, and that process's start time (a pid alone is reused).
    #[serde(default)]
    pub owner_pid: Option<u32>,
    #[serde(default)]
    pub owner_start: Option<u64>,
}

/// Queue state for `atlas machine queue status` and the `atlas_heavy_status` MCP tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub slots: usize,
    /// Running jobs, oldest first.
    pub running: Vec<Entry>,
    /// Waiting jobs in the order they will start.
    pub queued: Vec<Entry>,
    /// The 5-minute load average, `None` where the OS has none.
    pub load: Option<f64>,
    /// Percent of memory free (see [`sys::mem_available_pct`]), `None` when unreadable.
    pub mem_available_pct: Option<u8>,
    #[serde(default)]
    pub pressure: Pressure,
}

/// The memory pressure signals of [`Status`], each `null` where the OS has none or it cannot be read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Pressure {
    pub level: Option<PressureLevel>,
    pub swap_used_bytes: Option<u64>,
    pub swap_growth_bytes_per_min: Option<u64>,
}

/// A job plus the numbers a listing needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(flatten)]
    pub job: Job,
    /// Seconds the job has been running (running) or waiting (queued).
    pub age_s: u64,
    /// Average seconds of this label's recent runs, `None` with no history.
    pub avg_s: Option<u64>,
    /// Seconds until a running job should finish, or until a queued job should start (from the
    /// history of the jobs ahead of it). `None` when history cannot tell.
    pub eta_s: Option<u64>,
    /// Whether the process that submitted the job still runs; `None` when the OS cannot tell.
    #[serde(default)]
    pub owner_alive: Option<bool>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct History {
    /// Label to the peak bytes of its last runs, newest last.
    #[serde(default)]
    peaks: BTreeMap<String, Vec<u64>>,
    /// Label to the seconds of its last runs, newest last.
    runs: BTreeMap<String, Vec<u64>>,
}

/// The last run times of one label (see [`Dir::runs`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LabelRuns {
    pub label: String,
    /// Seconds per run, oldest first (at most `HISTORY_KEEP`).
    pub secs: Vec<u64>,
}

/// A queue directory. Every operation takes this, so tests use a temp dir and never `~/.atlas`.
#[derive(Debug, Clone)]
pub struct Dir {
    root: PathBuf,
}

/// A job's claim on the queue. Dropping it ends the job: the lock files close, the record goes.
#[derive(Debug)]
pub struct Ticket {
    dir: Dir,
    job: Job,
    // Held for the job's life: its release is what makes the record (and the slot) free.
    _life: File,
    slot_lock: Option<File>,
    /// When the record of a held job was last written.
    held_written: u64,
    /// The most its process tree was seen to take.
    observed_peak: Option<u64>,
    /// Test only: end like a killed process (locks close, files stay).
    #[cfg(test)]
    killed: bool,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The `atlas` CLI this machine uses (`$ATLAS_BIN`, `~/.atlas/bin/atlas`, `PATH`, the bundled one).
pub fn atlas_cli() -> Option<String> {
    crate::paths::resolve_atlas_cli(
        std::env::var_os("ATLAS_BIN").as_deref(),
        dirs::home_dir().as_deref(),
        crate::paths::bundled_cli(),
        None,
        std::env::var_os("PATH").as_deref(),
    )
    .map(|p| p.to_string_lossy().into_owned())
}

/// [`atlas_cli`], or a bare `atlas` when none is found, so the shell says "not found" at the point of use
/// rather than the action silently skipping the queue or the cache.
pub fn atlas_cli_word() -> String {
    atlas_cli().unwrap_or_else(|| "atlas".to_string())
}

/// `command` routed through the queue by [`atlas_cli_word`].
pub fn queued(label: &str, command: &str) -> String {
    wrap_command(&atlas_cli_word(), label, command)
}

/// `command` (a shell command line) routed through the queue: `<atlas> run --heavy --label <label>
/// -- <command>`. The command stays ONE argument, which the CLI runs as the shell line it is, so
/// pipes, `&&` and quotes mean what the author wrote. `atlas` is the CLI to call (a path or `atlas`).
pub fn wrap_command(atlas: &str, label: &str, command: &str) -> String {
    format!(
        "{} run --heavy --label {} -- {}",
        sh_quote(atlas),
        sh_quote(label),
        sh_quote(command)
    )
}

/// One shell word: unchanged when plain; `'…'` on Unix and `"…"` for `cmd.exe` otherwise.
pub fn sh_quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        arg.to_string()
    } else if cfg!(windows) {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// Slot count: the env override, else `heavy.slots` in `~/.atlas/config.json`, else
/// `min(cores / 2, total memory in GB / 8)`, at least 1 (see [`slots_from`]).
pub fn slots() -> usize {
    slots_from(
        std::env::var(ENV_SLOTS).ok().as_deref(),
        config_slots(&crate::paths::atlas_home().join("config.json")),
        cores(),
        sys::mem_total_bytes(),
    )
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// [`slots`] with its inputs given (pure, for tests): a positive `env` wins, then `config`, then
/// `min(cores / 2, mem_bytes / 8 GB)` (memory ignored when unknown, 1 GiB of slack for what the
/// firmware hides), never below 1: 12 cores and 24 GB give 3, 16 GB gives 2, 8 GB gives 1. Zero, negative and garbage count as unset.
pub fn slots_from(
    env: Option<&str>,
    config: Option<usize>,
    cores: usize,
    mem_bytes: Option<u64>,
) -> usize {
    env.and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n > 0)
        .or(config.filter(|n| *n > 0))
        .unwrap_or_else(|| {
            let by_cpu = cores / 2;
            // 1 GiB of slack: firmware and the kernel hide some of the memory a "16 GB" machine has.
            let by_mem = mem_bytes.map_or(usize::MAX, |b| {
                ((b + (1 << 30)) / (GB_PER_SLOT << 30)) as usize
            });
            by_cpu.min(by_mem).max(1)
        })
}

/// `heavy.slots` of the user config file, `None` when absent or unreadable.
fn config_slots(path: &Path) -> Option<usize> {
    let v: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    v.get("heavy")?.get("slots")?.as_u64().map(|n| n as usize)
}

/// `heavy.min_mem_pct` of the user config file, `None` when absent or unreadable.
fn config_min_mem(path: &Path) -> Option<u8> {
    let v: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    v.get("heavy")?
        .get("min_mem_pct")?
        .as_u64()
        .map(|n| n.min(100) as u8)
}

/// What [`Ticket::try_start`] found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Start {
    /// The job has its slot and its record says it runs.
    Started,
    /// Every slot is taken, or an older job goes first.
    Queued,
    /// Next in line with a free slot, kept back by a gate.
    Held(Hold),
}

/// What holds a job back before it starts.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "lowercase")]
pub enum Hold {
    /// The load is at or above the threshold.
    Load { load: f64, max: f64 },
    /// Less memory is free than the threshold asks for.
    Memory { free_pct: u8, min_pct: u8 },
    /// The OS says memory is under pressure.
    Pressure { level: PressureLevel },
    /// Swap grows: something is being pushed out of memory right now.
    Swap { per_min_bytes: u64 },
    /// The job's expected peak does not fit beside the running jobs.
    Peak { need_bytes: u64, free_bytes: u64 },
}

/// What the gates read. A signal the OS does not have is `None` and holds nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Readings {
    /// [`gate_load`] of the load averages.
    pub load: Option<f64>,
    pub free_pct: Option<u8>,
    pub level: Option<PressureLevel>,
    /// Bytes of swap gained per minute.
    pub swap_growth: Option<u64>,
    /// The next job's expected peak and what is left for it; `None` where jobs cannot be measured.
    pub room: Option<Room>,
}

/// An expected peak against the memory left for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    pub need_bytes: u64,
    pub free_bytes: u64,
}

/// [`Room`] for a job expected to peak at `need` bytes (`None`: never measured, one slot's memory) beside `running`, on
/// a machine of `total` bytes with `free_pct` percent available. A job that would run alone is never asked for more than
/// half of the machine (a third when never measured): more than it can ever free would keep it waiting for ever.
pub fn room(need: Option<u64>, running: &[Job], total: u64, free_pct: u8) -> Option<Room> {
    let unknown = GB_PER_SLOT << 30;
    let reserved: u64 = running
        .iter()
        .map(|j| {
            let peak = j.peak_bytes.unwrap_or(unknown);
            peak.saturating_sub(j.mem_bytes.unwrap_or(0))
        })
        .sum();
    let need_bytes = match need {
        _ if !running.is_empty() => need.unwrap_or(unknown),
        Some(measured) => measured.min(total / 2),
        None => unknown.min(total / 3),
    };
    Some(Room {
        need_bytes,
        free_bytes: (total.saturating_mul(u64::from(free_pct)) / 100).saturating_sub(reserved),
    })
}

/// The swap figure of one moment, kept in the queue directory so any waiting job can tell whether swap grows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SwapSample {
    pub at_ms: u64,
    pub used_bytes: u64,
    pub per_min_bytes: Option<u64>,
}

/// The sample that follows `prev` when swap holds `used` bytes at `now_ms`.
pub fn swap_sample(prev: Option<SwapSample>, now_ms: u64, used: u64) -> SwapSample {
    let age = prev.map(|p| now_ms.saturating_sub(p.at_ms));
    if let (Some(p), Some(age)) = (prev, age)
        && age < SWAP_SAMPLE_MIN_MS
    {
        return p;
    }
    let per_min_bytes = prev
        .zip(age)
        .filter(|(_, age)| *age <= SWAP_SAMPLE_MAX_MS)
        .map(|(p, age)| used.saturating_sub(p.used_bytes).saturating_mul(60_000) / age);
    SwapSample {
        at_ms: now_ms,
        used_bytes: used,
        per_min_bytes,
    }
}

/// The load and memory gates every job passes before it starts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gates {
    /// Start only while the load is below this; `None`: gate off.
    pub max_load: Option<f64>,
    /// Start only while at least this percent of memory is free; `None`: gate off.
    pub min_mem_pct: Option<u8>,
    /// Seconds to wait for the gates before running anyway.
    pub wait_s: u64,
}

impl Gates {
    /// From the environment, the user config file and this machine's core count.
    pub fn from_env() -> Self {
        Self::from_inputs(
            std::env::var(ENV_MAXLOAD).ok().as_deref(),
            std::env::var(ENV_MINMEM).ok().as_deref(),
            config_min_mem(&crate::paths::atlas_home().join("config.json")),
            std::env::var(ENV_LOAD_WAIT).ok().as_deref(),
            cores(),
        )
    }

    /// [`Gates::from_env`] with its inputs given (pure, for tests). Load: unset means
    /// `0.75 * cores`, a number is taken as is, `0` or garbage turn the gate off. Memory: env, else
    /// `config`, else 20 percent; `0` turns it off, above 100 counts as 100, garbage as unset.
    pub fn from_inputs(
        maxload: Option<&str>,
        minmem: Option<&str>,
        minmem_config: Option<u8>,
        wait: Option<&str>,
        cores: usize,
    ) -> Self {
        let max_load = match maxload {
            None => Some(cores.max(1) as f64 * LOAD_PER_CORE),
            Some(v) => v.trim().parse::<f64>().ok().filter(|m| *m > 0.0),
        };
        let min_mem = minmem
            .and_then(|v| v.trim().parse::<u8>().ok())
            .or(minmem_config)
            .unwrap_or(DEFAULT_MIN_MEM_PCT)
            .min(100);
        Self {
            max_load,
            min_mem_pct: (min_mem > 0).then_some(min_mem),
            wait_s: wait
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(LOAD_WAIT_S),
        }
    }

    /// Whether a job held back by `hold` for `waited_s` seconds stops waiting and runs: only for the load gate, after
    /// `wait_s`. A busy CPU only slows the job; starting it while memory is short swaps the machine to a halt, so the
    /// memory gate waits for as long as it takes (Ctrl-C ends the wait).
    pub fn gives_up(&self, hold: &Hold, waited_s: u64) -> bool {
        matches!(hold, Hold::Load { .. }) && waited_s >= self.wait_s
    }

    /// These gates for a job that starts beside `running` others. The load gate only staggers heavy jobs: with none of
    /// them running it is off, since waiting does not take away load the queue did not start. Each running job may use
    /// its share of the cores, load this queue has already accounted for.
    pub fn beside(self, running: usize, slots: usize, cores: usize) -> Self {
        let theirs = (running * share(slots, cores)) as f64;
        Self {
            max_load: self.max_load.filter(|_| running > 0).map(|m| m + theirs),
            ..self
        }
    }

    /// The gate holding a job back now, `None` when it may start. `load` is what [`gate_load`] reads and
    /// `free_pct` the free memory, each `None` when the OS cannot tell (that gate then stays open:
    /// never block on a reading that does not exist). Memory is reported first: it freezes a
    /// machine, a busy CPU only slows it.
    pub fn hold(&self, r: &Readings) -> Option<Hold> {
        let (load, free_pct) = (r.load, r.free_pct);
        if let Some(min_pct) = self.min_mem_pct {
            if let Some(free_pct) = free_pct.filter(|f| *f < min_pct) {
                return Some(Hold::Memory { free_pct, min_pct });
            }
            if let Some(level) = r.level.filter(|l| *l != PressureLevel::Ok) {
                return Some(Hold::Pressure { level });
            }
            if let Some(per_min_bytes) = r.swap_growth.filter(|g| *g > SWAP_GROWTH_PER_MIN) {
                return Some(Hold::Swap { per_min_bytes });
            }
            if let Some(room) = r.room.filter(|room| room.need_bytes > room.free_bytes) {
                return Some(Hold::Peak {
                    need_bytes: room.need_bytes,
                    free_bytes: room.free_bytes,
                });
            }
        }
        if let (Some(max), Some(load)) = (self.max_load, load)
            && load >= max
        {
            return Some(Hold::Load { load, max });
        }
        None
    }

    /// [`Gates::hold`] with the live readings, for `job` starting beside `running`.
    pub fn hold_now(&self, dir: &Dir, job: &Job, running: &[Job], slots: usize) -> Option<Hold> {
        let free_pct = sys::mem_available_pct();
        // Without a reading of what jobs take there is no peak to fit, only a guess.
        let room = sys::mem_footprint(job.pid)
            .zip(sys::mem_total_bytes().zip(free_pct))
            .and_then(|(_, (total, free))| room(job.peak_bytes, running, total, free));
        self.beside(running.len(), slots, cores()).hold(&Readings {
            load: sys::load_avg().map(gate_load),
            free_pct,
            level: sys::mem_level(),
            swap_growth: dir.swap_growth(),
            room,
        })
    }
}

/// The load the gate judges: the 1-minute average, or the 5-minute one while that is lower. A build that ended minutes
/// ago is not a reason to wait, and neither is a spike of a few seconds.
pub fn gate_load((one, five, _): (f64, f64, f64)) -> f64 {
    one.min(five)
}

/// How many workers one of `slots` heavy jobs may run on `cores` cores.
fn share(slots: usize, cores: usize) -> usize {
    (cores / slots.max(1)).max(2)
}

/// Variables that cap how much a heavy job parallelises, so `slots` jobs together stay within the
/// machine: each gets `max(2, cores / slots)` workers. `set` says which the user already set (a
/// value of theirs is never replaced). Cargo (`CARGO_BUILD_JOBS`), the libuv threadpool of
/// node/bun tooling (`UV_THREADPOOL_SIZE`) and [`ENV_WORKERS`] for tools that take the count as a flag
/// (`bun test --parallel=N`), plus [`ENV_JOB`], the marker a nested heavy job reads. Pure, for tests.
pub fn job_env(
    slots: usize,
    cores: usize,
    set: impl Fn(&str) -> bool,
) -> Vec<(&'static str, String)> {
    let n = share(slots, cores).to_string();
    let mut env: Vec<(&'static str, String)> = ["CARGO_BUILD_JOBS", "UV_THREADPOOL_SIZE"]
        .into_iter()
        .filter(|k| !set(k))
        .map(|k| (k, n.clone()))
        .collect();
    env.push((ENV_WORKERS, n));
    env.push((ENV_JOB, "1".to_string()));
    env
}

/// Whether this process runs inside a heavy job ([`ENV_JOB`] is set).
pub fn inside_job() -> bool {
    std::env::var_os(ENV_JOB).is_some_and(|v| !v.is_empty())
}

/// [`job_env`] for this machine and process environment.
pub fn job_env_now(slots: usize) -> Vec<(&'static str, String)> {
    job_env(slots, cores(), |k| {
        std::env::var_os(k).is_some_and(|v| !v.is_empty())
    })
}

/// Parent of every crewmate's directory on a crew server (`atlas crew install`).
pub const CREW_CM_ROOT: &str = "/var/lib/atlas-cm";
/// Overrides [`CREW_CM_ROOT`] (tests).
pub const CREW_CM_ROOT_ENV: &str = "ATLAS_CREW_CM_ROOT";

/// Where a crew server keeps the one queue of the machine: `heavy/` in the crewmates' parent directory, which
/// the provisioning service makes sticky and world-writable. Every isolated crewmate has a `$HOME` of its own,
/// so a queue under it would be one per crewmate and N crewmates would run N builds at once.
pub fn shared_dir() -> PathBuf {
    std::env::var_os(CREW_CM_ROOT_ENV)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from(CREW_CM_ROOT))
        .join("heavy")
}

/// The queue directory: `env_dir` (an absolute `$ATLAS_HEAVY_DIR`), else `shared` when it is a sticky directory
/// (a crew server made it: nobody else can, its parent is root's), else `home`'s own `heavy`.
fn dir_for(env_dir: Option<PathBuf>, shared: &Path, home: &Path) -> PathBuf {
    env_dir
        .filter(|p| p.is_absolute())
        .or_else(|| sys::is_sticky_dir(shared).then(|| shared.to_path_buf()))
        .unwrap_or_else(|| home.join("heavy"))
}

impl Dir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `$ATLAS_HEAVY_DIR`, else the queue of the crew server this machine is ([`shared_dir`]), else
    /// `~/.atlas/heavy`.
    pub fn default_dir() -> Self {
        Self::new(dir_for(
            std::env::var_os(ENV_DIR).map(PathBuf::from),
            &shared_dir(),
            &crate::paths::atlas_home(),
        ))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn jobs(&self) -> PathBuf {
        self.root.join("jobs")
    }

    /// The history file this user writes: `history.json` in a private queue, `history-<user>.json` in a shared one
    /// (a file is only ever written by its owner, so nobody can rewrite what another user recorded).
    fn history_path(&self) -> PathBuf {
        if self.shared() {
            let user: String = sys::current_user()
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            self.root.join(format!("history-{user}.json"))
        } else {
            self.root.join("history.json")
        }
    }

    /// A queue other users write too (a crew server's): the directory has the sticky bit, like `/tmp`.
    /// Its files are then opened up (0644 records, locks and history) so every user can read them and
    /// take the locks, and the sticky bit keeps one user from removing or renaming another's.
    fn shared(&self) -> bool {
        sys::is_sticky_dir(&self.root)
    }

    /// Open the lock file `path`, making it when it is missing. An existing one is opened read-only (all a
    /// lock needs): it may belong to another user.
    fn open_lock(&self, path: &Path) -> io::Result<File> {
        let shared = self.shared();
        let mut tries = 0;
        loop {
            match File::open(path) {
                Ok(f) => return Ok(f),
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                // Made a moment ago by someone whose umask has not yet been overridden (below).
                Err(e) if shared && e.kind() == io::ErrorKind::PermissionDenied && tries < 20 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(e) => return Err(e),
            }
        }
        let mut o = OpenOptions::new();
        o.create(true).read(true).write(true).truncate(false);
        let f = sys::owner_only(&mut o).open(path)?;
        if shared {
            sys::set_file_mode(&f, 0o644)?;
        }
        Ok(f)
    }

    /// Join the queue: write the record (state `queued`) and take the job's life lock. The caller
    /// then loops [`Ticket::try_start`] until it returns [`Start::Started`].
    pub fn enqueue(
        &self,
        label: &str,
        command: &str,
        cwd: &Path,
        project: &str,
    ) -> io::Result<Ticket> {
        let jobs = self.jobs();
        if !jobs.is_dir() {
            fs::create_dir_all(&jobs)?;
            if self.shared() {
                // Every user adds its own records here and none may touch another's.
                sys::set_file_mode(&File::open(&jobs)?, 0o1777)?;
            }
        }
        let (pid, queued_at) = (std::process::id(), now_ms());
        // The pid is unique among live processes; a sequence number keeps ids of one process apart.
        let id = format!("{queued_at:013}-{pid}-{:04}", next_seq());
        let life = self.open_lock(&jobs.join(format!("{id}.lock")))?;
        if !sys::try_lock(&life)? {
            return Err(io::Error::other("job id collision"));
        }
        let job = Job {
            id,
            pid,
            user: sys::current_user(),
            label: label.to_string(),
            command: command.to_string(),
            cwd: cwd.to_string_lossy().into_owned(),
            project: project.to_string(),
            state: State::Queued,
            queued_at,
            started_at: None,
            slot: None,
            peak_bytes: self.expected_peak(label),
            mem_bytes: None,
            hold: None,
            held_since: None,
            owner_pid: Some(sys::parent_pid()),
            owner_start: crate::procs::start_time(sys::parent_pid()),
        };
        let t = Ticket {
            dir: self.clone(),
            job,
            _life: life,
            slot_lock: None,
            held_written: 0,
            observed_peak: None,
            #[cfg(test)]
            killed: false,
        };
        t.write()?;
        Ok(t)
    }

    /// Live jobs, queued and running, with dead jobs' files swept. Oldest id first.
    pub fn jobs_live(&self) -> Vec<Job> {
        let Ok(rd) = fs::read_dir(self.jobs()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let lock = p.with_extension("lock");
            // The life lock is free exactly when the job is dead.
            // Never create it: a job finishing right now removes its files, and a sweep that
            // re-created the lock would leave an orphan file nobody cleans. A missing lock is a
            // dead (or just finished) job.
            // Read-only: a lock made by another user is not ours to write, and `flock` needs no more.
            let dead = match File::open(&lock) {
                Ok(f) => sys::try_lock(&f).unwrap_or(false),
                Err(e) => e.kind() == io::ErrorKind::NotFound,
            };
            if dead {
                let _ = fs::remove_file(&p);
                let _ = fs::remove_file(&lock);
                continue;
            }
            // A record being rewritten is read as it was a moment ago or skipped for this pass.
            if let Some(j) = fs::read(&p)
                .ok()
                .and_then(|b| serde_json::from_slice::<Job>(&b).ok())
            {
                out.push(j);
            }
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    /// The queue as `atlas machine queue status` shows it.
    pub fn status(&self, slots: usize) -> Status {
        let jobs = self.jobs_live();
        let hist = self.history();
        let now = now_ms();
        let avg = |label: &str| hist.runs.get(label).and_then(|r| average(r));
        let secs = |from: u64| now.saturating_sub(from) / 1000;

        let mut running: Vec<Job> = jobs
            .iter()
            .filter(|j| j.state == State::Running)
            .cloned()
            .collect();
        running.sort_by_key(|j| j.started_at.unwrap_or(j.queued_at));
        let queued: Vec<Job> = jobs
            .into_iter()
            .filter(|j| j.state == State::Queued)
            .collect();

        // When each slot frees up: a running job at its start + average (never in the past),
        // unknown when its label has no history. Free slots are free now.
        let mut frees: Vec<Option<u64>> = running
            .iter()
            .map(|j| {
                avg(&j.label).map(|a| {
                    let end = secs(j.started_at.unwrap_or(j.queued_at));
                    a.saturating_sub(end)
                })
            })
            .collect();
        frees.resize(slots.max(running.len()), Some(0));

        let running_e = running
            .iter()
            .zip(frees.iter())
            .map(|(j, f)| Entry {
                age_s: secs(j.started_at.unwrap_or(j.queued_at)),
                avg_s: avg(&j.label),
                eta_s: *f,
                owner_alive: owner_alive(j),
                job: j.clone(),
            })
            .collect();

        let mut queued_e = Vec::new();
        for j in queued {
            // This job takes the soonest-freeing slot; unknown frees sort last and poison the ETA.
            frees.sort_by_key(|f| f.unwrap_or(u64::MAX));
            let start = frees.first().copied().flatten();
            let a = avg(&j.label);
            if let Some(slot) = frees.first_mut() {
                *slot = start.zip(a).map(|(s, a)| s + a);
            }
            queued_e.push(Entry {
                age_s: secs(j.queued_at),
                avg_s: a,
                eta_s: start,
                owner_alive: owner_alive(&j),
                job: j,
            });
        }
        Status {
            slots,
            running: running_e,
            queued: queued_e,
            load: sys::load_avg().map(|l| l.1),
            mem_available_pct: sys::mem_available_pct(),
            pressure: Pressure {
                level: sys::mem_level(),
                swap_used_bytes: sys::swap_used_bytes(),
                swap_growth_bytes_per_min: self
                    .swap_last()
                    .filter(|p| now.saturating_sub(p.at_ms) <= SWAP_SAMPLE_MAX_MS)
                    .and_then(|p| p.per_min_bytes),
            },
        }
    }

    /// The run times of every user of this queue: `history.json` and each `history-<user>.json`, joined.
    fn history(&self) -> History {
        let mut names: Vec<PathBuf> = fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                    n == "history.json" || (n.starts_with("history-") && n.ends_with(".json"))
                })
            })
            .collect();
        names.sort();
        let mut all = History::default();
        for p in names {
            let one = Self::history_in(&p);
            for (label, bytes) in one.peaks {
                let peaks = all.peaks.entry(label).or_default();
                peaks.extend(bytes);
                let excess = peaks.len().saturating_sub(HISTORY_KEEP);
                peaks.drain(..excess);
            }
            for (label, secs) in one.runs {
                let runs = all.runs.entry(label).or_default();
                runs.extend(secs);
                let excess = runs.len().saturating_sub(HISTORY_KEEP);
                runs.drain(..excess);
            }
        }
        all
    }

    fn history_in(path: &Path) -> History {
        fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// The history file as a listing for the Machine view: every label with its last run times in
    /// seconds, oldest first, labels sorted. Empty when there is no history yet.
    pub fn runs(&self) -> Vec<LabelRuns> {
        self.history()
            .runs
            .into_iter()
            .map(|(label, secs)| LabelRuns { label, secs })
            .collect()
    }

    /// Remember that a run of `label` took `bytes` of memory at its peak.
    pub fn record_peak(&self, label: &str, bytes: u64) {
        self.record(|h| h.peaks.entry(label.to_string()).or_default().push(bytes));
    }

    /// Remember that a run of `label` took `secs`.
    pub fn record_run(&self, label: &str, secs: u64) {
        self.record(|h| h.runs.entry(label.to_string()).or_default().push(secs));
    }

    /// Change this user's history file. Racing writers may lose a sample, never corrupt the file (write to a temp
    /// name, then rename).
    fn record(&self, change: impl FnOnce(&mut History)) {
        let path = self.history_path();
        let mut h = Self::history_in(&path);
        change(&mut h);
        for runs in h.runs.values_mut().chain(h.peaks.values_mut()) {
            let excess = runs.len().saturating_sub(HISTORY_KEEP);
            runs.drain(..excess);
        }
        self.write_shared(&path, &h);
    }

    fn write_shared(&self, path: &Path, value: &impl Serialize) {
        if let Ok(b) = serde_json::to_vec(value) {
            let mode = if self.shared() {
                crate::fs::Mode::Exact(0o644)
            } else {
                crate::fs::Mode::Default
            };
            let _ = crate::fs::write_atomic(path, &b, mode);
        }
    }

    /// The peak a job of `label` is expected to reach: the largest of its recent runs.
    fn expected_peak(&self, label: &str) -> Option<u64> {
        self.history().peaks.get(label)?.iter().max().copied()
    }

    /// The last swap reading any job of the queue took.
    fn swap_last(&self) -> Option<SwapSample> {
        serde_json::from_slice(&fs::read(self.root.join("swap.json")).ok()?).ok()
    }

    /// Bytes of swap gained per minute, from a fresh reading against the last one; `None` until there are two.
    fn swap_growth(&self) -> Option<u64> {
        let prev = self.swap_last();
        let next = swap_sample(prev, now_ms(), sys::swap_used_bytes()?);
        if prev != Some(next) {
            self.write_shared(&self.root.join("swap.json"), &next);
        }
        next.per_min_bytes
    }
}

/// Whether the process that submitted `job` still runs. Re-parented to init before it could be read counts as gone.
fn owner_alive(job: &Job) -> Option<bool> {
    let pid = job.owner_pid?;
    if pid <= 1 {
        return Some(false);
    }
    Some(crate::procs::start_time(pid) == Some(job.owner_start?))
}

fn average(runs: &[u64]) -> Option<u64> {
    (!runs.is_empty()).then(|| runs.iter().sum::<u64>() / runs.len() as u64)
}

fn next_seq() -> u32 {
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);
    SEQ.fetch_add(1, Ordering::Relaxed) % 10_000
}

impl Ticket {
    pub fn job(&self) -> &Job {
        &self.job
    }

    /// Who waits for this job, when it is not our parent (`pid`, its start time): a detached job's parent ends at once.
    pub fn owned_by(&mut self, (pid, start): (u32, u64)) -> io::Result<()> {
        (self.job.owner_pid, self.job.owner_start) = (Some(pid), Some(start));
        self.write()
    }

    /// The process that submitted this job ran and is gone. A job submitted under init had none to lose.
    pub fn submitter_gone(&self) -> bool {
        self.job.owner_pid.is_some_and(|pid| pid > 1) && owner_alive(&self.job) == Some(false)
    }

    fn write(&self) -> io::Result<()> {
        let path = self.dir.jobs().join(format!("{}.json", self.job.id));
        crate::fs::write_atomic(
            &path,
            &serde_json::to_vec(&self.job)?,
            // Every user of a shared queue reads the records (`atlas machine queue status`).
            if self.dir.shared() {
                crate::fs::Mode::Exact(0o644)
            } else {
                crate::fs::Mode::Default
            },
        )
    }

    /// One attempt to get a slot. Only the oldest queued job may take one; when a slot is free for it, `hold` is asked
    /// with the number of jobs running whether the gates keep it back, and then it stays queued without the slot.
    pub fn try_start(
        &mut self,
        slots: usize,
        hold: impl FnOnce(&Job, &[Job]) -> Option<Hold>,
    ) -> io::Result<Start> {
        if self.slot_lock.is_some() {
            return Ok(Start::Started);
        }
        let live = self.dir.jobs_live();
        let running: Vec<Job> = live
            .iter()
            .filter(|j| j.state == State::Running)
            .cloned()
            .collect();
        let older = |j: &Job| j.state == State::Queued && j.id < self.job.id;
        if running.len() >= slots || live.iter().any(older) {
            self.released()?;
            return Ok(Start::Queued);
        }
        if let Some(hold) = hold(&self.job, &running) {
            let now = now_ms();
            let changed = self.job.hold.map(|h| std::mem::discriminant(&h))
                != Some(std::mem::discriminant(&hold));
            if changed || now.saturating_sub(self.held_written) >= HOLD_REFRESH_MS {
                self.job.hold = Some(hold);
                self.job.held_since.get_or_insert(now);
                self.held_written = now;
                self.write()?;
            }
            return Ok(Start::Held(hold));
        }
        for i in 0..slots {
            let f = self
                .dir
                .open_lock(&self.dir.root.join(format!("slot-{i}.lock")))?;
            if sys::try_lock(&f)? {
                self.job.state = State::Running;
                self.job.started_at = Some(now_ms());
                self.job.slot = Some(i);
                self.job.hold = None;
                self.job.held_since = None;
                self.slot_lock = Some(f);
                self.write()?;
                return Ok(Start::Started);
            }
        }
        Ok(Start::Queued)
    }

    /// Forget the hold of a job no gate keeps any more.
    fn released(&mut self) -> io::Result<()> {
        if self.job.hold.take().is_some() {
            self.job.held_since = None;
            self.write()?;
        }
        Ok(())
    }

    /// Record what the job's process tree takes now.
    pub fn sample(&mut self, mem_bytes: u64) -> io::Result<()> {
        self.job.mem_bytes = Some(mem_bytes);
        self.observed_peak = self.observed_peak.max(Some(mem_bytes));
        // Keeps the swap reading fresh while anything of the queue runs.
        self.dir.swap_growth();
        self.write()
    }

    /// End the job after a run of `secs` seconds that was worth remembering (`Some`) or not.
    pub fn finish(self, ran_secs: Option<u64>) {
        if let Some(bytes) = self.observed_peak {
            self.dir.record_peak(&self.job.label, bytes);
        }
        if let Some(s) = ran_secs {
            self.dir.record_run(&self.job.label, s);
        }
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        #[cfg(test)]
        if self.killed {
            return;
        }
        let j = self.dir.jobs();
        let _ = fs::remove_file(j.join(format!("{}.json", self.job.id)));
        let _ = fs::remove_file(j.join(format!("{}.lock", self.job.id)));
        // The slot lock and the life lock close with the struct.
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(load: Option<f64>, free_pct: Option<u8>) -> Readings {
        Readings {
            load,
            free_pct,
            ..Readings::default()
        }
    }

    fn dir() -> (tempfile::TempDir, Dir) {
        let t = tempfile::tempdir().unwrap();
        let d = Dir::new(t.path().join("heavy"));
        (t, d)
    }

    fn job(d: &Dir, label: &str) -> Ticket {
        d.enqueue(label, "cmd", Path::new("/tmp"), "proj").unwrap()
    }

    const GIB: u64 = 1 << 30;

    #[test]
    fn slots_precedence_env_then_config_then_the_machine_never_zero() {
        let big = Some(64 * GIB);
        assert_eq!(
            slots_from(Some("3"), Some(5), 8, big),
            3,
            "env beats config"
        );
        assert_eq!(
            slots_from(None, Some(5), 8, big),
            5,
            "config beats the machine"
        );
        assert_eq!(slots_from(None, None, 8, big), 4, "half the cores");
        assert_eq!(
            slots_from(None, None, 1, big),
            1,
            "one core still gets a slot"
        );
        assert_eq!(slots_from(None, None, 0, big), 1);
        for bad in ["0", "-2", "x", ""] {
            assert_eq!(
                slots_from(Some(bad), None, 8, big),
                4,
                "{bad:?} counts as unset"
            );
        }
        assert_eq!(slots_from(Some("2"), Some(0), 8, big), 2);
        assert_eq!(
            slots_from(None, Some(0), 8, big),
            4,
            "a zero config is unset"
        );
        // An explicit choice is the user's: memory does not cap it.
        assert_eq!(slots_from(Some("6"), None, 12, Some(8 * GIB)), 6);
        assert_eq!(slots_from(None, Some(6), 12, Some(8 * GIB)), 6);
    }

    #[test]
    fn default_slots_follow_the_memory_too_one_per_8_gb() {
        // The machine that froze: 12 cores, 24 GB.
        assert_eq!(slots_from(None, None, 12, Some(24 * GIB)), 3);
        assert_eq!(slots_from(None, None, 12, Some(16 * GIB)), 2);
        assert_eq!(slots_from(None, None, 12, Some(8 * GIB)), 1);
        assert_eq!(
            slots_from(None, None, 12, Some(4 * GIB)),
            1,
            "never below one"
        );
        assert_eq!(
            slots_from(None, None, 12, Some(128 * GIB)),
            6,
            "the cores cap it then"
        );
        assert_eq!(
            slots_from(None, None, 4, Some(64 * GIB)),
            2,
            "few cores cap it"
        );
        assert_eq!(
            slots_from(None, None, 12, None),
            6,
            "unknown memory is ignored"
        );
        // Firmware hides some memory: a "16 GB" Linux box reports ~15.6 GiB and still gets 2.
        assert_eq!(slots_from(None, None, 12, Some(15 * GIB + GIB / 2)), 2);
        assert_eq!(slots_from(None, None, 12, Some(23 * GIB + GIB / 2)), 3);
        // 7 GiB is not an 8 GB machine's worth of anything more.
        assert_eq!(slots_from(None, None, 12, Some(7 * GIB)), 1);
    }

    #[test]
    fn the_load_gate_defaults_to_three_quarters_of_the_cores() {
        let g = |v: Option<&str>, c| Gates::from_inputs(v, None, None, None, c).max_load;
        assert_eq!(g(None, 12), Some(9.0));
        assert_eq!(g(None, 8), Some(6.0));
        assert_eq!(g(None, 1), Some(0.75));
        assert_eq!(g(None, 0), Some(0.75), "no cores reported counts as one");
        assert_eq!(
            g(Some("5.5"), 12),
            Some(5.5),
            "an explicit number is taken as is"
        );
        assert_eq!(g(Some(" 3 "), 12), Some(3.0));
        assert_eq!(g(Some("0"), 12), None, "0 turns it off");
        assert_eq!(g(Some("off"), 12), None, "garbage turns it off");
        assert_eq!(g(Some("-1"), 12), None);
    }

    #[test]
    fn the_memory_gate_defaults_to_20_percent_and_takes_env_then_config() {
        let m = |env: Option<&str>, cfg: Option<u8>| {
            Gates::from_inputs(None, env, cfg, None, 8).min_mem_pct
        };
        assert_eq!(m(None, None), Some(20));
        assert_eq!(m(Some("35"), None), Some(35));
        assert_eq!(m(None, Some(30)), Some(30), "config beats the default");
        assert_eq!(m(Some("35"), Some(30)), Some(35), "env beats config");
        assert_eq!(
            m(Some("0"), Some(30)),
            None,
            "0 turns it off even over a config"
        );
        assert_eq!(m(None, Some(0)), None);
        assert_eq!(m(Some("250"), None), Some(100), "above 100 counts as 100");
        assert_eq!(m(Some("x"), Some(30)), Some(30), "garbage is unset");
        assert_eq!(m(Some("-5"), None), Some(20), "garbage is unset");
        assert_eq!(m(None, Some(200)), Some(100));
    }

    #[test]
    fn the_wait_is_2_minutes_unless_set() {
        let w = |v: Option<&str>| Gates::from_inputs(None, None, None, v, 8).wait_s;
        assert_eq!(
            (w(None), w(Some("30")), w(Some("0")), w(Some("x"))),
            (120, 30, 0, 120)
        );
    }

    #[test]
    fn a_job_is_held_by_memory_pressure_or_load_and_only_by_readings_that_exist() {
        let g = Gates::from_inputs(None, None, None, None, 12); // load < 9.0, memory >= 20%
        assert_eq!(g.hold(&at(Some(2.0), Some(60))), None, "all clear");
        assert_eq!(
            g.hold(&at(Some(8.99), Some(20))),
            None,
            "both exactly inside"
        );
        assert_eq!(
            g.hold(&at(Some(2.0), Some(19))),
            Some(Hold::Memory {
                free_pct: 19,
                min_pct: 20
            }),
            "the freeze: memory low, CPU idle"
        );
        assert_eq!(
            g.hold(&at(Some(9.0), Some(60))),
            Some(Hold::Load {
                load: 9.0,
                max: 9.0
            }),
            "load at the threshold holds"
        );
        assert_eq!(
            g.hold(&at(Some(20.0), Some(5))),
            Some(Hold::Memory {
                free_pct: 5,
                min_pct: 20
            }),
            "memory is reported before load"
        );
        // No reading, no gate: Windows has no load average, an odd kernel may hide memory.
        assert_eq!(g.hold(&at(None, Some(60))), None);
        assert_eq!(g.hold(&at(Some(2.0), None)), None);
        assert_eq!(g.hold(&at(None, None)), None);
        // Gates that are off never hold.
        let off = Gates::from_inputs(Some("0"), Some("0"), None, None, 12);
        assert_eq!(off.hold(&at(Some(100.0), Some(0))), None);
        let mem_off = Gates::from_inputs(None, Some("0"), None, None, 12);
        assert_eq!(mem_off.hold(&at(Some(2.0), Some(0))), None);
        assert!(matches!(
            mem_off.hold(&at(Some(50.0), Some(0))),
            Some(Hold::Load { .. })
        ));
    }

    #[test]
    fn a_job_gets_a_share_of_the_cores_for_its_builds_unless_the_user_set_it() {
        let none = |_: &str| false;
        let env = |s, c| job_env(s, c, none);
        // The share each of the three caps gets (the marker is always "1").
        let v = |s, c| {
            env(s, c)
                .into_iter()
                .filter(|(k, _)| *k != ENV_JOB)
                .map(|(_, v)| v)
                .collect::<Vec<_>>()
        };
        // 12 cores / 3 slots = 4 workers each.
        assert_eq!(
            env(3, 12),
            [
                ("CARGO_BUILD_JOBS", "4".to_string()),
                ("UV_THREADPOOL_SIZE", "4".to_string()),
                (ENV_WORKERS, "4".to_string()),
                (ENV_JOB, "1".to_string()),
            ]
        );
        assert_eq!(
            v(1, 12),
            ["12", "12", "12"],
            "a lone job may use everything"
        );
        assert_eq!(v(6, 12), ["2", "2", "2"]);
        assert_eq!(v(12, 12), ["2", "2", "2"], "never below 2");
        assert_eq!(v(2, 2), ["2", "2", "2"]);
        assert_eq!(v(0, 8), ["8", "8", "8"], "zero slots counts as one");
        assert_eq!(v(5, 12), ["2", "2", "2"], "integer division, floor of 2");
        // What the user set stays theirs; the rest is still filled in, and a nested job always finds the marker.
        let only_cargo = job_env(3, 12, |k| k == "CARGO_BUILD_JOBS");
        assert_eq!(
            only_cargo,
            [
                ("UV_THREADPOOL_SIZE", "4".to_string()),
                (ENV_WORKERS, "4".to_string()),
                (ENV_JOB, "1".to_string()),
            ]
        );
        assert_eq!(
            job_env(3, 12, |_| true),
            [(ENV_WORKERS, "4".to_string()), (ENV_JOB, "1".to_string())]
        );
    }

    // On 2026-12-23 three slot holders sat idle (1-minute load 7.8, 5-minute 14.3) and every job lost its full wait.
    #[test]
    fn a_job_is_held_for_load_only_beside_heavy_jobs_and_beyond_what_they_explain() {
        let gates = Gates::from_inputs(None, None, None, None, 12); // load < 9.0
        let free = Some(60);
        let held = |running, load| {
            let g = gates.beside(running, 3, 12);
            g.hold(&Readings {
                load: Some(gate_load(load)),
                free_pct: free,
                ..Readings::default()
            })
            .is_some()
        };
        assert!(!held(1, (12.8, 20.0, 24.9)), "the build before it is over");
        assert!(!held(1, (30.0, 8.0, 4.0)), "a spike of seconds");
        // Two jobs of 4 workers each beside it: their load is not a reason to leave the third slot idle.
        assert!(!held(2, (12.0, 13.0, 13.0)));
        assert!(!held(0, (90.0, 90.0, 90.0)), "with nothing of ours running");
        assert!(held(2, (30.0, 28.0, 20.0)), "more than the queue explains");
        let off = Gates::from_inputs(Some("0"), None, None, None, 12);
        assert_eq!(off.beside(2, 3, 12).max_load, None, "off stays off");
        assert_eq!(gates.beside(2, 3, 12).min_mem_pct, gates.min_mem_pct);
    }

    // Two jobs of the queue arriving together on a machine something else keeps busy: the first runs, the second is
    // staggered behind it by the load gate, without a slot, and starts once the first is done.
    #[test]
    fn two_heavy_jobs_on_a_loaded_machine_start_one_after_the_other() {
        let (_t, d) = dir();
        let gates = Gates::from_inputs(None, None, None, None, 12);
        let hold = |_: &Job, running: &[Job]| {
            gates.beside(running.len(), 2, 12).hold(&Readings {
                load: Some(40.0),
                free_pct: Some(60),
                ..Readings::default()
            })
        };
        let (mut first, mut second) = (job(&d, "first"), job(&d, "second"));
        assert_eq!(second.try_start(2, hold).unwrap(), Start::Queued);
        assert_eq!(first.try_start(2, hold).unwrap(), Start::Started);
        assert_eq!(
            second.try_start(2, hold).unwrap(),
            Start::Held(Hold::Load {
                load: 40.0,
                max: 15.0
            })
        );
        first.finish(None);
        assert_eq!(second.try_start(2, hold).unwrap(), Start::Started);
    }

    // Two desktop suites at 14 GB each froze a 24 GB laptop: a job held for memory must never start on its own,
    // however long it waits; a busy CPU only slows a job, so the load gate still gives up after its wait.
    #[test]
    fn only_the_load_gate_gives_up_waiting() {
        let gates = Gates::from_inputs(None, None, None, Some("600"), 12);
        let memory = Hold::Memory {
            free_pct: 5,
            min_pct: 20,
        };
        let load = Hold::Load {
            load: 30.0,
            max: 9.0,
        };
        assert!(!gates.gives_up(&memory, 0));
        assert!(!gates.gives_up(&memory, 600));
        assert!(!gates.gives_up(&memory, 86_400), "memory waits for ever");
        assert!(!gates.gives_up(&load, 599));
        assert!(gates.gives_up(&load, 600));
    }

    #[cfg(unix)]
    #[test]
    fn a_wrapped_command_stays_one_shell_word_whatever_it_contains() {
        // The wrapper is run by `sh -c`; the argument the CLI receives must be the original line.
        for cmd in ["bun run check", "a && b | c", "echo 'it'\"s\" $HOME", "x;y"] {
            let line = wrap_command("/bin/echo", "my label", cmd);
            let out = std::process::Command::new("sh")
                .arg("-c")
                .arg(&line)
                .output()
                .unwrap();
            let got = String::from_utf8(out.stdout).unwrap();
            assert_eq!(
                got.trim_end(),
                format!("run --heavy --label my label -- {cmd}"),
                "{line}"
            );
        }
    }

    #[test]
    fn config_file_slots_are_read_from_heavy_slots() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("config.json");
        assert_eq!(config_slots(&p), None);
        fs::write(&p, r#"{"heavy":{"slots":3},"other":1}"#).unwrap();
        assert_eq!(config_slots(&p), Some(3));
        fs::write(&p, "not json").unwrap();
        assert_eq!(config_slots(&p), None);
    }

    #[test]
    fn at_most_n_jobs_run_and_the_rest_wait_in_arrival_order() {
        let (_t, d) = dir();
        let mut jobs: Vec<Ticket> = (0..5).map(|i| job(&d, &format!("j{i}"))).collect();
        let started: Vec<bool> = jobs
            .iter_mut()
            .map(|j| j.try_start(2, |_, _| None).unwrap() == Start::Started)
            .collect();
        assert_eq!(
            started,
            [true, true, false, false, false],
            "first two, in order"
        );
        let st = d.status(2);
        assert_eq!((st.running.len(), st.queued.len()), (2, 3));
        assert_eq!(
            st.queued
                .iter()
                .map(|e| e.job.label.as_str())
                .collect::<Vec<_>>(),
            ["j2", "j3", "j4"]
        );
        // A finishing job frees exactly one place, and it goes to the OLDEST waiter even when a
        // younger one asks first.
        let first = jobs.remove(0);
        first.finish(None);
        assert!(
            jobs[3].try_start(2, |_, _| None).unwrap() == Start::Queued,
            "j4 must not overtake j2 and j3"
        );
        assert!(
            jobs[2].try_start(2, |_, _| None).unwrap() == Start::Queued,
            "j3 must not overtake j2"
        );
        assert!(
            jobs[1].try_start(2, |_, _| None).unwrap() == Start::Started,
            "j2 is next"
        );
        assert!(
            jobs[2].try_start(2, |_, _| None).unwrap() == Start::Queued,
            "no slot left for j3"
        );
    }

    #[test]
    fn a_dead_holder_frees_its_slot_at_once_with_no_stale_state() {
        // The holder is simulated by dropping its process-wide handles without running `Drop`'s
        // cleanup: the files stay behind exactly as after a SIGKILL, only the locks are released.
        let (_t, d) = dir();
        let mut a = job(&d, "a");
        assert!(a.try_start(1, |_, _| None).unwrap() == Start::Started);
        let mut b = job(&d, "b");
        assert!(
            b.try_start(1, |_, _| None).unwrap() == Start::Queued,
            "the only slot is taken"
        );
        let dead = a.job.clone();
        a.killed = true;
        drop(a);
        assert!(
            d.jobs().join(format!("{}.json", dead.id)).exists(),
            "record left behind"
        );
        assert!(
            b.try_start(1, |_, _| None).unwrap() == Start::Started,
            "b gets the slot immediately"
        );
        let live = d.jobs_live();
        assert_eq!(live.len(), 1, "the dead record was swept: {live:?}");
        assert_eq!(live[0].label, "b");
        assert!(!d.jobs().join(format!("{}.json", dead.id)).exists());
    }

    #[test]
    fn a_dead_queued_job_does_not_block_the_jobs_behind_it() {
        let (_t, d) = dir();
        let mut front = job(&d, "front");
        let mut behind = job(&d, "behind");
        assert!(front.try_start(1, |_, _| None).unwrap() == Start::Started);
        // `queued_dead` is older than `behind` and never starts: it dies waiting.
        let queued_dead = job(&d, "queued-dead");
        let id = queued_dead.job.id.clone();
        let mut queued_dead = queued_dead;
        queued_dead.killed = true;
        drop(queued_dead);
        front.finish(None);
        assert!(
            behind.try_start(1, |_, _| None).unwrap() == Start::Started,
            "{id} is dead and must not hold the line"
        );
    }

    // A job ends by removing its record and then its lock; a status call in between must not
    // bring the lock file back (it would stay forever, one orphan per racing status call).
    #[test]
    fn sweeping_a_record_without_a_lock_leaves_no_lock_file_behind() {
        let (_t, d) = dir();
        let t = job(&d, "a");
        let (json, lock) = (
            d.jobs().join(format!("{}.json", t.job.id)),
            d.jobs().join(format!("{}.lock", t.job.id)),
        );
        // The lock file vanished while the record is still there (a finishing job, half way).
        fs::remove_file(&lock).unwrap();
        assert!(
            d.jobs_live().is_empty(),
            "a record without a lock is a dead job"
        );
        assert!(!json.exists(), "its record is swept");
        assert!(
            !lock.exists(),
            "and the lock file is not re-created by the sweep"
        );
    }

    #[test]
    fn dropping_a_ticket_removes_its_record_and_frees_the_slot() {
        let (_t, d) = dir();
        let mut a = job(&d, "a");
        assert!(a.try_start(1, |_, _| None).unwrap() == Start::Started);
        assert_eq!(d.jobs_live().len(), 1);
        drop(a);
        assert!(d.jobs_live().is_empty());
        let mut b = job(&d, "b");
        assert!(b.try_start(1, |_, _| None).unwrap() == Start::Started);
    }

    #[test]
    fn records_carry_what_status_needs_and_serialize_with_the_keys_the_tools_read() {
        let (_t, d) = dir();
        let mut a = d
            .enqueue("gate", "bun run check", Path::new("/work/x"), "atlas")
            .unwrap();
        let mut b = job(&d, "other");
        assert!(a.try_start(1, |_, _| None).unwrap() == Start::Started);
        assert!(b.try_start(1, |_, _| None).unwrap() == Start::Queued);
        let v = serde_json::to_value(d.status(1)).unwrap();
        let r = &v["running"][0];
        assert_eq!(r["label"], "gate");
        assert_eq!(r["state"], "running");
        assert_eq!(r["cwd"], "/work/x");
        assert_eq!(r["project"], "atlas");
        assert_eq!(r["command"], "bun run check");
        assert_eq!(r["pid"], std::process::id());
        assert!(r["queued_at"].as_u64().unwrap() <= r["started_at"].as_u64().unwrap());
        assert_eq!(r["slot"], 0);
        assert_eq!(v["queued"][0]["state"], "queued");
        assert!(v["queued"][0]["started_at"].is_null());
        assert_eq!(v["slots"], 1);
    }

    #[test]
    fn eta_comes_from_the_rolling_average_of_the_label_and_chains_through_the_queue() {
        let (_t, d) = dir();
        fs::create_dir_all(d.root()).unwrap();
        for s in [100, 200, 300] {
            d.record_run("gate", s);
        }
        // The ETA counts down from the job's start in whole seconds, so it is 200 minus the seconds that passed
        // between the start and the status read. Those are measured, not assumed: a loaded CI runner (Windows) took
        // 3 s between the two calls, and a fixed "198..=200" read that as a wrong ETA.
        let t0 = std::time::Instant::now();
        let mut a = job(&d, "gate");
        assert!(a.try_start(1, |_, _| None).unwrap() == Start::Started);
        let _b = job(&d, "gate");
        let _c = job(&d, "gate");
        let _unknown = job(&d, "never-seen");
        let st = d.status(1);
        let lo = 200u64.saturating_sub(t0.elapsed().as_secs() + 1);
        assert_eq!(st.running[0].avg_s, Some(200));
        let eta = st.running[0].eta_s.unwrap();
        assert!(
            (lo..=200).contains(&eta),
            "running job ends ~200 s after its start: {eta} (at least {lo})"
        );
        let q: Vec<_> = st.queued.iter().map(|e| e.eta_s).collect();
        assert!(
            (lo..=200).contains(&q[0].unwrap()),
            "first waiter starts when the holder ends: {q:?} (at least {lo})"
        );
        assert!(
            (lo + 200..=400).contains(&q[1].unwrap()),
            "second waits for the first as well: {q:?}"
        );
        assert_eq!(
            q[2],
            Some(q[1].unwrap() + 200),
            "third waits for the second"
        );
        // Nothing is known about the unseen label: its own average is None, and it adds nothing.
        assert_eq!(st.queued[2].avg_s, None);
    }

    #[test]
    fn history_keeps_only_the_last_runs_per_label() {
        let (_t, d) = dir();
        fs::create_dir_all(d.root()).unwrap();
        for s in 1..=20 {
            d.record_run("a", s);
        }
        d.record_run("b", 5);
        let h = d.history();
        assert_eq!(
            h.runs["a"],
            (13..=20).collect::<Vec<u64>>(),
            "rolling window of {HISTORY_KEEP}"
        );
        assert_eq!(h.runs["b"], [5]);
        assert_eq!(average(&h.runs["a"]), Some(16));
        assert_eq!(average(&[]), None);
    }

    #[cfg(unix)]
    fn sticky_dir(t: &tempfile::TempDir, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = t.path().join(name);
        fs::create_dir_all(&p).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o1777)).unwrap();
        p
    }

    // #970: each isolated crewmate has its own $HOME, so a queue under it is one queue per crewmate.
    #[test]
    #[cfg(unix)]
    fn the_queue_is_the_shared_one_of_a_crew_server_whatever_the_home_unless_the_env_says_otherwise()
     {
        let t = tempfile::tempdir().unwrap();
        let shared = sticky_dir(&t, "cm/heavy");
        let (home_a, home_b) = (t.path().join("a/.atlas"), t.path().join("b/.atlas"));
        assert_eq!(dir_for(None, &shared, &home_a), shared);
        assert_eq!(dir_for(None, &shared, &home_b), shared);
        let own = t.path().join("own");
        assert_eq!(dir_for(Some(own.clone()), &shared, &home_a), own);
        // A relative override is ignored, as before.
        assert_eq!(dir_for(Some("rel".into()), &shared, &home_a), shared);
        // No crew install (or a directory anybody could have made, with no sticky bit): the home's own.
        let plain = t.path().join("plain");
        fs::create_dir_all(&plain).unwrap();
        assert_eq!(dir_for(None, &plain, &home_a), home_a.join("heavy"));
        assert_eq!(
            dir_for(None, &t.path().join("missing"), &home_b),
            home_b.join("heavy")
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_shared_queue_opens_its_files_to_every_user_and_a_private_one_does_not() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        let t = tempfile::tempdir().unwrap();
        let d = Dir::new(sticky_dir(&t, "shared"));
        let mut a = job(&d, "a");
        assert!(a.try_start(1, |_, _| None).unwrap() == Start::Started);
        a.finish(Some(3));
        let mut b = job(&d, "b");
        assert!(b.try_start(1, |_, _| None).unwrap() == Start::Started);
        assert_eq!(
            mode(&d.jobs()),
            0o1777,
            "a user may add to it, none may remove another's"
        );
        assert_eq!(mode(&d.root().join("slot-0.lock")), 0o644);
        assert_eq!(mode(&d.jobs().join(format!("{}.json", b.job().id))), 0o644);
        assert_eq!(mode(&d.jobs().join(format!("{}.lock", b.job().id))), 0o644);
        assert_eq!(mode(&d.history_path()), 0o644);

        // Not shared: what it always was, for its owner alone.
        let (_t2, p) = dir();
        let mut c = job(&p, "c");
        assert!(c.try_start(1, |_, _| None).unwrap() == Start::Started);
        assert_eq!(mode(&p.root().join("slot-0.lock")), 0o600);
        assert_eq!(mode(&p.jobs().join(format!("{}.lock", c.job().id))), 0o600);
    }

    // Another user's history is read for the ETAs and never written: each user records into its own file.
    #[test]
    #[cfg(unix)]
    fn a_shared_queue_keeps_one_history_file_per_user_and_reads_them_all() {
        let t = tempfile::tempdir().unwrap();
        let d = Dir::new(sticky_dir(&t, "shared"));
        let theirs = d.root().join("history-someone-else.json");
        fs::write(&theirs, br#"{"runs":{"gate":[100,200]}}"#).unwrap();
        d.record_run("gate", 300);
        assert_eq!(
            fs::read_to_string(&theirs).unwrap(),
            r#"{"runs":{"gate":[100,200]}}"#,
            "the other user's file is untouched"
        );
        assert!(
            d.history_path()
                .ends_with(format!("history-{}.json", sys::current_user()))
        );
        let runs = d.runs();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].secs.len(), 3, "both users' samples count: {runs:?}");
        assert_eq!(average(&runs[0].secs), Some(200));
    }

    #[test]
    fn a_job_records_the_account_that_runs_it() {
        let (_t, d) = dir();
        let j = job(&d, "x");
        assert!(!j.job().user.is_empty());
        assert_eq!(d.status(1).queued[0].job.user, j.job().user);
        // A record from before this field existed still reads.
        let old: Job = serde_json::from_str(
            r#"{"id":"1","pid":1,"label":"l","command":"c","cwd":"/","project":"p","state":"queued","queued_at":1,"started_at":null,"slot":null}"#,
        )
        .unwrap();
        assert_eq!(old.user, "");
    }

    #[test]
    #[cfg(unix)]
    fn one_slot_is_one_slot_for_callers_that_find_a_shared_queue_from_different_homes() {
        let t = tempfile::tempdir().unwrap();
        let shared = sticky_dir(&t, "cm/heavy");
        let (a, b) = (
            Dir::new(dir_for(None, &shared, &t.path().join("a/.atlas"))),
            Dir::new(dir_for(None, &shared, &t.path().join("b/.atlas"))),
        );
        let mut first = job(&a, "first");
        assert!(first.try_start(1, |_, _| None).unwrap() == Start::Started);
        let mut second = job(&b, "second");
        assert!(
            second.try_start(1, |_, _| None).unwrap() == Start::Queued,
            "the other crewmate waits"
        );
        assert_eq!(b.status(1).running.len(), 1);
        drop(first);
        assert!(second.try_start(1, |_, _| None).unwrap() == Start::Started);
    }

    #[test]
    fn a_free_directory_with_nothing_in_it_is_an_empty_status() {
        let (_t, d) = dir();
        let st = d.status(3);
        assert_eq!((st.slots, st.running.len(), st.queued.len()), (3, 0, 0));
    }

    // Machine view (#129): the history file as a per-label listing, oldest run first, labels sorted.
    #[test]
    fn runs_lists_every_label_with_its_durations_oldest_first() {
        let (_t, d) = dir();
        assert!(d.runs().is_empty(), "no history file is an empty listing");
        fs::create_dir_all(d.root()).unwrap();
        d.record_run("gate", 240);
        d.record_run("bench", 30);
        d.record_run("gate", 300);
        assert_eq!(
            d.runs(),
            vec![
                LabelRuns {
                    label: "bench".into(),
                    secs: vec![30]
                },
                LabelRuns {
                    label: "gate".into(),
                    secs: vec![240, 300]
                },
            ]
        );
    }

    const GB: u64 = 1 << 30;

    // 2026-12-23: 41 to 50% "available" with swap climbing from 3 to 6.4 GB, and the 20% gate open the whole time.
    #[test]
    fn a_job_is_held_while_swap_grows_and_not_for_swap_that_stays() {
        let gates = Gates::from_inputs(None, None, None, None, 12);
        let at = |used, growth_from: u64| {
            let before = swap_sample(None, 0, growth_from);
            let now = swap_sample(Some(before), 60_000, used);
            gates.hold(&Readings {
                free_pct: Some(45),
                swap_growth: now.per_min_bytes,
                ..Readings::default()
            })
        };
        assert_eq!(
            at(5 * GB, 3 * GB),
            Some(Hold::Swap {
                per_min_bytes: 2 * GB
            })
        );
        assert_eq!(at(5 * GB, 5 * GB), None, "old swap holds nobody");
        assert_eq!(at(3 * GB, 5 * GB), None, "swap draining");
    }

    #[test]
    fn two_readings_close_together_do_not_replace_the_growth_already_measured() {
        let first = swap_sample(None, 0, GB);
        assert_eq!(first.per_min_bytes, None, "one reading says nothing");
        let second = swap_sample(Some(first), 60_000, 2 * GB);
        assert_eq!(second.per_min_bytes, Some(GB));
        assert_eq!(swap_sample(Some(second), 61_000, 2 * GB), second);
        let stale = swap_sample(Some(second), 60_000 + 3_600_000, 8 * GB);
        assert_eq!(
            stale.per_min_bytes, None,
            "an hour-old reading says nothing"
        );
    }

    #[test]
    fn a_job_is_held_while_the_os_reports_pressure_and_an_unreadable_signal_holds_nothing() {
        let gates = Gates::from_inputs(None, None, None, None, 12);
        let at = |level| {
            gates.hold(&Readings {
                free_pct: Some(45),
                level,
                ..Readings::default()
            })
        };
        assert_eq!(
            at(Some(PressureLevel::Warn)),
            Some(Hold::Pressure {
                level: PressureLevel::Warn
            })
        );
        assert!(at(Some(PressureLevel::Critical)).is_some());
        assert_eq!(at(Some(PressureLevel::Ok)), None);
        assert_eq!(at(None), None);
        let off = Gates::from_inputs(None, Some("0"), None, None, 12);
        assert_eq!(
            off.hold(&Readings {
                level: Some(PressureLevel::Critical),
                swap_growth: Some(GB),
                ..Readings::default()
            }),
            None,
            "the memory gate off is all of it off"
        );
    }

    // 2026-12-20: three rustc held 14.1 GB of a 24 GB machine; the queue counted slots, not what a job takes.
    #[test]
    fn a_job_whose_known_peak_does_not_fit_waits_and_starts_when_the_running_one_ends() {
        let (_t, d) = dir();
        d.record_peak("big", 10 * GB);
        d.record_peak("small", 2 * GB);
        let gates = Gates::from_inputs(None, None, None, None, 12);
        let hold = |job: &Job, running: &[Job]| {
            gates.hold(&Readings {
                free_pct: Some(50),
                room: room(job.peak_bytes, running, 24 * GB, 50),
                ..Readings::default()
            })
        };
        let mut first = job(&d, "big");
        assert_eq!(first.try_start(3, hold).unwrap(), Start::Started);
        first.sample(3 * GB).unwrap();
        // 12 GB available, 7 of them still the first job's to take: 5 left for a job of 10.
        let mut second = job(&d, "big");
        let held = Start::Held(Hold::Peak {
            need_bytes: 10 * GB,
            free_bytes: 5 * GB,
        });
        assert_eq!(second.try_start(3, hold).unwrap(), held);
        let v = serde_json::to_value(d.status(3)).unwrap();
        assert_eq!(v["queued"][0]["hold"]["reason"], "peak");
        assert_eq!(v["queued"][0]["hold"]["free_bytes"], 5 * GB);
        first.finish(None);
        assert_eq!(second.try_start(3, hold).unwrap(), Start::Started);
    }

    // 2026-12-25: agents' own bun and browser processes, outside the queue, took the Mac's memory. A job that starts
    // alone must still fit in what is left.
    #[test]
    fn a_job_that_would_run_alone_waits_until_its_peak_fits_in_what_is_available() {
        let (_t, d) = dir();
        d.record_peak("big", 10 * GB);
        d.record_peak("huge", 20 * GB);
        let gates = Gates::from_inputs(None, None, None, None, 12);
        let held = |label: &str, total: u64, free_pct: u8| {
            let j = job(&d, label);
            let hold = gates.hold(&Readings {
                free_pct: Some(free_pct),
                room: room(j.job().peak_bytes, &[], total, free_pct),
                ..Readings::default()
            });
            matches!(hold, Some(Hold::Peak { .. }))
        };
        assert!(held("big", 24 * GB, 30), "10 GB do not fit in 7.2");
        assert!(!held("big", 24 * GB, 50));
        // Never more than half the machine alone, or a job bigger than it ever frees would wait for ever.
        assert!(!held("huge", 24 * GB, 55));
        assert!(held("huge", 24 * GB, 45));
        // No history: one slot's memory, a third of a small machine at most.
        assert!(held("new", 24 * GB, 30));
        assert!(!held("new", 24 * GB, 40));
        assert!(!held("new", 8 * GB, 40));
        assert_eq!(job(&d, "new").job().peak_bytes, None, "not measured yet");
    }
}
