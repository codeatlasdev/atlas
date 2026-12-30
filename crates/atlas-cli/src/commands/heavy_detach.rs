//! Submit and wait as two calls (#1460): `atlas work run --heavy --detach` starts the queued job in a process of its own
//! and returns its id at once; `atlas machine queue wait <id>` reads what became of it, so a tool deadline never ends the wait
//! of a job, and asking again never starts it twice. The job ends with its owner: the session that submitted it.

use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use atlas_core::heavy::{self, Dir, State};
use atlas_i18n::t;
use serde::{Deserialize, Serialize};

use super::heavy::{RunArgs, label_of};

/// Set in the detached process: the id of the record it writes its result to.
pub(super) const ENV_DETACHED: &str = "ATLAS_HEAVY_DETACHED";
/// Exit code of `atlas machine queue wait` when the time is up and the job still waits or runs (`EX_TEMPFAIL`).
const EXIT_WAITING: i32 = 75;
/// Records and logs older than this are removed at the next submit.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Programs that only pass a command along: the owner of a job is the first ancestor that is none of them.
const PASS_THROUGH: [&str; 12] = [
    "sh",
    "bash",
    "zsh",
    "fish",
    "dash",
    "env",
    "nice",
    "timeout",
    "atlas",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
];

#[derive(Debug, Serialize, Deserialize)]
struct Record {
    id: String,
    label: String,
    owner_pid: Option<u32>,
    owner_start: Option<u64>,
    exit_code: Option<i32>,
    #[serde(default)]
    cancelled: bool,
}

/// What `atlas machine queue wait` answers.
#[derive(Debug, Serialize)]
struct Answer<'a> {
    id: &'a str,
    label: &'a str,
    /// `queued`, `running`, `done`, `cancelled`, or `lost` (it ended without a result).
    state: &'static str,
    exit_code: Option<i32>,
    /// 1 is next.
    position: Option<usize>,
    eta_s: Option<u64>,
    log: String,
}

/// The results are one user's own (a job's output may hold what others must not read), also where the queue is shared.
fn dir() -> PathBuf {
    atlas_core::paths::atlas_home().join("heavy-results")
}

/// The detached process and its start time, to find it in the queue and to tell when it is gone. A file of its own:
/// only the submitting process writes it, so it never overwrites a result the job wrote meanwhile.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Process {
    pid: u32,
    start: Option<u64>,
}

fn process(id: &str) -> Option<Process> {
    serde_json::from_slice(&fs::read(dir().join(format!("{id}.pid"))).ok()?).ok()
}

fn record_path(id: &str) -> PathBuf {
    dir().join(format!("{id}.json"))
}

fn log_path(id: &str) -> PathBuf {
    dir().join(format!("{id}.log"))
}

fn read(id: &str) -> Option<Record> {
    // An id is a file name of ours, never a path.
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    serde_json::from_slice(&fs::read(record_path(id)).ok()?).ok()
}

fn write(r: &Record) -> Result<()> {
    atlas_core::fs::write_atomic(
        &record_path(&r.id),
        &serde_json::to_vec(r)?,
        atlas_core::fs::Mode::Exact(0o600),
    )?;
    Ok(())
}

fn alive(pid: u32, start: Option<u64>) -> bool {
    start.is_some() && atlas_core::procs::start_time(pid) == start
}

/// The first ancestor that is not just passing the command along (the agent, or the terminal a person works in), with
/// its start time. `None` under init: then nothing cancels the job.
fn session_owner() -> Option<(u32, u64)> {
    let table = atlas_core::procs::table();
    let mut pid = atlas_core::sys::parent_pid();
    while pid > 1 {
        let p = table.iter().find(|p| p.pid == pid)?;
        if !PASS_THROUGH.contains(&p.name.trim_start_matches('-')) {
            return Some((pid, atlas_core::procs::start_time(pid)?));
        }
        pid = p.ppid;
    }
    None
}

fn prune() {
    let Ok(entries) = fs::read_dir(dir()) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > KEEP));
        if old {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Start `args` in a detached `atlas work run --heavy` and print its id.
pub(super) fn submit(args: &RunArgs) -> Result<i32> {
    let owner = match args.owner_pid {
        Some(pid) => Some((
            pid,
            atlas_core::procs::start_time(pid)
                .with_context(|| t!("cmd_misc_heavy_owner_gone", pid = pid))?,
        )),
        None => session_owner(),
    };
    fs::create_dir_all(dir())?;
    prune();
    let label = label_of(args);
    let millis = heavy::now_ms();
    let id = format!("{millis:013}-{}", std::process::id());
    let log = log_path(&id);
    let mut open = fs::OpenOptions::new();
    open.create(true).append(true);
    let out = atlas_core::sys::owner_only(&mut open).open(&log)?;
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(["work", "run", "--heavy", "--label", &label]);
    if args.no_nice {
        cmd.arg("--no-nice");
    }
    cmd.arg("--")
        .args(&args.command)
        .env(ENV_DETACHED, &id)
        .stdin(Stdio::null())
        .stdout(out.try_clone()?)
        .stderr(out);
    let record = Record {
        id: id.clone(),
        label: label.clone(),
        owner_pid: owner.map(|o| o.0),
        owner_start: owner.map(|o| o.1),
        exit_code: None,
        cancelled: false,
    };
    // Before the process exists: it reads its owner from here.
    write(&record)?;
    let pid = atlas_core::sys::spawn_detached(&mut cmd)?.id();
    let start = atlas_core::procs::start_time(pid);
    atlas_core::fs::write_atomic(
        &dir().join(format!("{id}.pid")),
        &serde_json::to_vec(&Process { pid, start })?,
        atlas_core::fs::Mode::Exact(0o600),
    )?;
    if args.json {
        let wait = format!("atlas machine queue wait {id} --timeout 300 --json");
        println!(
            "{}",
            serde_json::json!({"id": id, "label": label, "log": log, "wait": wait})
        );
    } else {
        let out = atlas_look::Out::stdout();
        let said = t!("cmd_misc_heavy_detached", label = &label, id = &id);
        println!("{}", out.said(atlas_look::Mark::Live, &said));
        let wait = format!("atlas machine queue wait {id} --timeout 300");
        println!("{}", out.next(&wait, ""));
    }
    Ok(0)
}

/// The owner of the detached job this process is, `None` when it is not one.
pub(super) fn owner_of_this_job() -> Option<(u32, u64)> {
    let r = read(&std::env::var(ENV_DETACHED).ok()?)?;
    r.owner_pid.zip(r.owner_start)
}

/// Keep how this detached job ended. Does nothing in a job that is not detached.
pub(super) fn finish(code: i32, cancelled: bool) {
    let Ok(id) = std::env::var(ENV_DETACHED) else {
        return;
    };
    if let Some(mut r) = read(&id) {
        r.exit_code = Some(code);
        r.cancelled = cancelled;
        let _ = write(&r);
    }
}

fn answer(r: &Record) -> Option<Answer<'_>> {
    let base = |state, exit_code, position, eta_s| Answer {
        id: &r.id,
        label: &r.label,
        state,
        exit_code,
        position,
        eta_s,
        log: log_path(&r.id).to_string_lossy().into_owned(),
    };
    if let Some(code) = r.exit_code {
        let state = if r.cancelled { "cancelled" } else { "done" };
        return Some(base(state, Some(code), None, None));
    }
    let pid = process(&r.id)?.pid;
    let st = Dir::default_dir().status(heavy::slots());
    if let Some(e) = st.running.iter().find(|e| e.job.pid == pid) {
        return Some(base("running", None, None, e.eta_s));
    }
    if let Some((i, e)) = st
        .queued
        .iter()
        .enumerate()
        .find(|(_, e)| e.job.pid == pid && e.job.state == State::Queued)
    {
        return Some(base("queued", None, Some(i + 1), e.eta_s));
    }
    // Between its start and its place in the queue, or between its end and its result.
    None
}

/// `atlas machine queue wait <id>`: the result, or after `timeout` seconds where the job stands.
pub(super) async fn wait(id: &str, timeout: u64, json: bool) -> Result<i32> {
    if read(id).is_none() {
        eprintln!("{}", t!("cmd_misc_heavy_wait_unknown", id = id));
        return Ok(2);
    }
    let until = Instant::now() + Duration::from_secs(timeout);
    loop {
        let Some(r) = read(id) else {
            bail!(t!("cmd_misc_heavy_wait_unknown", id = id));
        };
        let over = Instant::now() >= until;
        if r.exit_code.is_some()
            && let Some(a) = answer(&r)
        {
            return print(&a, json);
        }
        let gone = process(id).is_some_and(|p| !alive(p.pid, p.start));
        if gone {
            // It may have written its result just before it ended.
            if read(id).is_some_and(|r| r.exit_code.is_some()) {
                continue;
            }
        }
        let without = |state| Answer {
            id: &r.id,
            label: &r.label,
            state,
            exit_code: None,
            position: None,
            eta_s: None,
            log: log_path(&r.id).to_string_lossy().into_owned(),
        };
        if gone {
            return print(&without("lost"), json);
        }
        if over {
            // Not in the queue yet counts as queued, with no position to give.
            return print(&answer(&r).unwrap_or_else(|| without("queued")), json);
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn print(a: &Answer<'_>, json: bool) -> Result<i32> {
    if json {
        println!("{}", serde_json::to_string(a)?);
    } else {
        let (id, log) = (a.id, &a.log);
        println!(
            "{}",
            match a.state {
                "queued" => t!(
                    "cmd_misc_heavy_wait_queued",
                    id = id,
                    position = a
                        .position
                        .map_or_else(|| "?".to_string(), |p| p.to_string())
                ),
                "running" => t!("cmd_misc_heavy_wait_running", id = id),
                "cancelled" => t!("cmd_misc_heavy_wait_cancelled", id = id),
                "lost" => t!("cmd_misc_heavy_wait_lost", id = id, log = log),
                _ => t!(
                    "cmd_misc_heavy_wait_done",
                    id = id,
                    code = a.exit_code.unwrap_or(1),
                    log = log
                ),
            }
        );
    }
    Ok(match a.state {
        "queued" | "running" => EXIT_WAITING,
        "lost" => 1,
        _ => a.exit_code.unwrap_or(1),
    })
}
