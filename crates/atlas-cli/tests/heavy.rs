//! `atlas run --heavy` against the real binary: the machine-wide queue lets at most N jobs run, in
//! arrival order, passes exit codes through and frees a slot the instant its holder dies. Each test
//! has its own queue directory (`ATLAS_HEAVY_DIR`), so nothing touches `~/.atlas`.

// The fixtures are `sh` one-liners and signals.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use atlas_core::scaling::HANG;
use serde_json::Value;

mod common;
use common::{libc_kill, wait_for};

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

fn heavy(dir: &Path, slots: usize) -> Command {
    let mut c = Command::new(BIN);
    c.env("ATLAS_LANG", "en");
    c.env("ATLAS_HEAVY_DIR", dir)
        .env("ATLAS_HEAVY_SLOTS", slots.to_string())
        // Off: these tests are about slots, not about how busy (load or memory) the CI machine is;
        // the memory-gate test sets its own `ATLAS_HEAVY_MINMEM` after this.
        .env("ATLAS_HEAVY_MAXLOAD", "0")
        .env("ATLAS_HEAVY_MINMEM", "0")
        .env("HOME", dir.parent().unwrap())
        // The suite itself may run inside a heavy job (`atlas run --heavy -- cargo nextest`): a job this test starts is
        // a fresh one, never the nested case, unless a test says so.
        .env_remove("ATLAS_HEAVY_JOB")
        .stdin(Stdio::null());
    c
}

/// `atlas run --heavy --label <label> -- sh -c <script>`
fn run(dir: &Path, slots: usize, label: &str, script: &str) -> Command {
    let mut c = heavy(dir, slots);
    c.args(["run", "--heavy", "--label", label, "--", "sh", "-c", script]);
    c
}

fn status(dir: &Path, slots: usize) -> Value {
    let out = heavy(dir, slots)
        .args(["heavy", "status", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn labels(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|j| j["label"].as_str().unwrap().to_string())
        .collect()
}

/// A job that is killed and reaped when the test ends, also by a failed assertion: one a gate holds waits for ever.
struct Kid(Child);

impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl std::ops::Deref for Kid {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Kid {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    log: PathBuf,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("home/heavy");
    std::fs::create_dir_all(&dir).unwrap();
    let log = tmp.path().join("events.log");
    Fixture {
        dir,
        log,
        _tmp: tmp,
    }
}

/// Peak overlap of the `[start, end]` intervals the jobs logged themselves.
fn peak_overlap(log: &Path) -> (usize, usize) {
    let text = std::fs::read_to_string(log).unwrap();
    let mut events: Vec<(u128, i32)> = Vec::new();
    let mut jobs = 0;
    for l in text.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        let t: u128 = f[2].parse().unwrap();
        match f[0] {
            "start" => {
                events.push((t, 1));
                jobs += 1;
            }
            "end" => events.push((t, -1)),
            other => panic!("bad line {other}"),
        }
    }
    // An end sorts before a start at the same instant: touching intervals do not overlap.
    events.sort();
    let (mut cur, mut peak) = (0i32, 0i32);
    for (_, d) in events {
        cur += d;
        peak = peak.max(cur);
    }
    (peak as usize, jobs)
}

fn job_script(log: &Path, id: &str, ms: u32) -> String {
    // `date +%s%N` is not portable (macOS); python3 is a test prerequisite elsewhere in this crate.
    let stamp = "python3 -c 'import time;print(int(time.time()*1000))'";
    // Seconds and milliseconds apart: `sleep 0.{ms}` made 1500 ms a 0.15 s sleep, so the FIFO
    // test's blocker was gone before its waiters queued (CI flake on macOS).
    let (s, m) = (ms / 1000, ms % 1000);
    format!(
        "echo start {id} $({stamp}) >> {log}; sleep {s}.{m:03}; echo end {id} $({stamp}) >> {log}",
        log = log.display()
    )
}

/// Like [`job_script`], but the job holds its slot until the test creates `release`: no timing. It
/// also ends when the test's temp dir is gone: a test that panics before it writes `release` drops the
/// dir, and the job must not loop for ever after it (eight such jobs were left running on 2026-12-18).
fn held_script(log: &Path, id: &str, release: &Path) -> String {
    format!(
        "echo start {id} >> {log}; while [ ! -e {release} ] && [ -d {dir} ]; do sleep 0.05; done; echo end {id} >> {log}",
        log = log.display(),
        release = release.display(),
        dir = release.parent().unwrap().display()
    )
}

// Acceptance of the issue: 5 agents start suites at once, nothing is lost, the load stays under the
// cap (here: never more than 2 jobs running at the same time).
#[test]
fn five_concurrent_jobs_with_two_slots_never_run_more_than_two_and_all_finish() {
    require_python!();
    let f = fixture();
    let kids: Vec<Child> = (0..5)
        .map(|i| {
            run(
                &f.dir,
                2,
                &format!("job{i}"),
                &job_script(&f.log, &format!("j{i}"), 700),
            )
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
        })
        .collect();

    // While they run, the records (not just the jobs' own log) never show more than 2 running.
    let mut max_running = 0;
    let deadline = Instant::now() + HANG;
    let mut kids = kids;
    let mut codes = vec![None; 5];
    while codes.iter().any(Option::is_none) {
        assert!(Instant::now() < deadline, "jobs did not finish: {codes:?}");
        let st = status(&f.dir, 2);
        max_running = max_running.max(st["running"].as_array().unwrap().len());
        for (i, k) in kids.iter_mut().enumerate() {
            if codes[i].is_none() {
                codes[i] = k.try_wait().unwrap().map(|s| s.code());
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        max_running <= 2,
        "records showed {max_running} running with 2 slots"
    );
    assert!(codes.iter().all(|c| *c == Some(Some(0))), "{codes:?}");

    let (peak, jobs) = peak_overlap(&f.log);
    assert_eq!(jobs, 5, "every job ran");
    assert_eq!(
        peak, 2,
        "the jobs' own timestamps: exactly the 2 slots were used, never more"
    );
    let st = status(&f.dir, 2);
    assert!(
        st["running"].as_array().unwrap().is_empty() && st["queued"].as_array().unwrap().is_empty(),
        "nothing is left behind: {st}"
    );
}

#[test]
fn the_exit_code_of_the_command_passes_through_and_its_output_too() {
    let f = fixture();
    let out = run(&f.dir, 1, "x", "echo out; echo err >&2; exit 7")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "out");
    assert!(String::from_utf8_lossy(&out.stderr).contains("err"));
    // A command killed by a signal reports 128 + signal, like a shell does.
    let out = run(&f.dir, 1, "x", "kill -TERM $$").output().unwrap();
    assert_eq!(out.status.code(), Some(128 + 15));
    // A job that cannot start is an error, not a success.
    let out = heavy(&f.dir, 1)
        .args([
            "run",
            "--heavy",
            "--no-nice",
            "--",
            "/definitely/not/a/program",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(127), "sh: command not found");
}

// A heavy job's environment caps build parallelism (slots share the cores) unless the user set it.
#[test]
fn the_job_environment_caps_build_parallelism_unless_the_user_set_it() {
    let f = fixture();
    let cores = std::thread::available_parallelism().unwrap().get();
    let show = "echo cargo=$CARGO_BUILD_JOBS uv=$UV_THREADPOOL_SIZE";
    let out = run(&f.dir, 2, "x", show)
        .env_remove("CARGO_BUILD_JOBS")
        .env_remove("UV_THREADPOOL_SIZE")
        .output()
        .unwrap();
    let n = (cores / 2).max(2);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("cargo={n} uv={n}"),
        "max(2, cores / slots) with 2 slots"
    );
    // The user's own value stays; the one they did not set is still filled in.
    let out = run(&f.dir, 2, "x", show)
        .env("CARGO_BUILD_JOBS", "7")
        .env_remove("UV_THREADPOOL_SIZE")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("cargo=7 uv={n}")
    );
}

// The memory gate: with a threshold no machine meets, the job waits past ATLAS_HEAVY_WAIT and never starts on its own
// (two desktop suites started into a short memory froze a 24 GB laptop); Ctrl-C ends the wait without running it. With
// the gate off it runs at once and says nothing.
#[test]
fn the_memory_gate_never_starts_a_job_while_memory_is_short() {
    let f = fixture();
    let marker = f.dir.parent().unwrap().join("ran");
    let mut held = Kid(run(&f.dir, 1, "x", &format!("touch {}", marker.display()))
        // 101 clamps to 100: "all memory free", which a running machine never has.
        .env("ATLAS_HEAVY_MINMEM", "101")
        .env("ATLAS_HEAVY_WAIT", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap());
    // Past two of the gate's 5 s polls: the old gate ran it on its second look (about 5 s in, the 1 s wait over).
    std::thread::sleep(Duration::from_secs(12));
    assert!(held.try_wait().unwrap().is_none(), "still waiting");
    assert!(!marker.exists(), "never started while memory was short");
    // SAFETY: an exact positive pid of a child we spawned.
    assert_eq!(unsafe { libc_kill(held.id() as i32, 2) }, 0);
    held.wait().unwrap();
    let mut err = String::new();
    std::io::Read::read_to_string(&mut held.stderr.take().unwrap(), &mut err).unwrap();
    assert!(err.contains("of memory free"), "says why it waits: {err}");
    assert!(
        err.contains("never starts while memory is short"),
        "says it has no time limit: {err}"
    );
    assert!(!err.contains("anyway"), "never gives up: {err}");
    assert!(!marker.exists(), "Ctrl-C ended the wait without running it");

    let out = run(&f.dir, 1, "x", "echo ran")
        .env("ATLAS_HEAVY_MINMEM", "0")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ran");
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("memory"),
        "gate off: silent"
    );
}

// Other programs' load is not the queue's to wait out: with nothing of its own running, a job held for it would
// hold the machine's next heavy job back for the whole load wait while no slot does anything.
#[test]
fn a_job_is_not_held_for_load_while_nothing_of_the_queue_runs() {
    let f = fixture();
    let mut job = Kid(run(&f.dir, 1, "alone", "true")
        .env("ATLAS_HEAVY_MAXLOAD", "0.001")
        .env("ATLAS_HEAVY_WAIT", "3600")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap());
    let ran = (0..600).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        job.try_wait().unwrap().is_some()
    });
    assert!(ran, "waited for load the queue did not start");
    assert!(job.wait().unwrap().success());
}

#[test]
fn a_job_the_gates_hold_waits_in_the_queue_without_a_slot_and_keeps_its_turn() {
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release-first");
    let ran = f.dir.parent().unwrap().join("behind-ran");
    let spawn = |mut c: Command| {
        Kid(c
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap())
    };
    let mut first = spawn(run(
        &f.dir,
        3,
        "first",
        &held_script(&f.log, "first", &release),
    ));
    wait_for("first to run", HANG, || {
        (labels(&status(&f.dir, 3)["running"]) == ["first"]).then_some(())
    });
    let mut held = run(&f.dir, 3, "held", "true");
    held.env("ATLAS_HEAVY_MINMEM", "101");
    let mut held = spawn(held);
    wait_for("held to join", HANG, || {
        (status(&f.dir, 3).to_string().contains("\"held\"")).then_some(())
    });
    let mut behind = spawn(run(
        &f.dir,
        3,
        "behind",
        &format!("touch {}", ran.display()),
    ));
    wait_for("behind to join", HANG, || {
        (status(&f.dir, 3).to_string().contains("\"behind\"")).then_some(())
    });
    // Longer than any poll: a job that was going to start has started.
    std::thread::sleep(Duration::from_secs(2));
    let v = status(&f.dir, 3);
    assert_eq!(labels(&v["running"]), ["first"], "a held job takes no slot");
    assert_eq!(labels(&v["queued"]), ["held", "behind"]);
    assert!(!ran.exists(), "nobody overtakes the job the gate holds");
    // SAFETY: an exact positive pid of a child we spawned.
    assert_eq!(unsafe { libc_kill(held.id() as i32, 2) }, 0);
    held.wait().unwrap();
    assert!(behind.wait().unwrap().success());
    assert!(
        ran.exists(),
        "the next in line starts once the held one is gone"
    );
    std::fs::write(&release, b"").unwrap();
    assert!(first.wait().unwrap().success());
}

// The peak is the whole tree's: the allocation is in a child of the job's shell.
#[test]
fn the_peak_recorded_for_a_job_includes_its_children() {
    require_python!();
    let f = fixture();
    let out = run(
        &f.dir,
        1,
        "alloc",
        "python3 -c 'import time; x = b\"x\" * (300 << 20); time.sleep(6)'; true",
    )
    .output()
    .unwrap();
    assert!(out.status.success());
    let history: Value =
        serde_json::from_slice(&std::fs::read(f.dir.join("history.json")).unwrap()).unwrap();
    let peak = history["peaks"]["alloc"][0].as_u64();
    assert!(peak >= Some(300 << 20), "{history}");
}

// A job held by memory waits for ever, also after whoever asked for it is gone: the listing must say so.
#[test]
fn a_held_job_says_which_gate_since_when_and_whether_its_submitter_still_runs() {
    let f = fixture();
    let shell = format!("{BIN} run --heavy --label orphan -- true >/dev/null 2>&1 & echo $!");
    let mut c = Command::new("sh");
    c.args(["-c", &shell]);
    for (k, v) in heavy(&f.dir, 1).get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    let out = c.env("ATLAS_HEAVY_MINMEM", "101").output().unwrap();
    let pid: i32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
    struct End(i32);
    impl Drop for End {
        fn drop(&mut self) {
            // SAFETY: the exact positive pid the shell printed for the job it started.
            unsafe { libc_kill(self.0, 9) };
        }
    }
    let _end = End(pid);
    let job = wait_for("the job to be held", HANG, || {
        let job = status(&f.dir, 1)["queued"][0].clone();
        job["hold"].is_object().then_some(job)
    });
    assert_eq!(job["hold"]["reason"], "memory", "{job}");
    assert!(job["hold"]["free_pct"].is_u64(), "{job}");
    assert!(
        job["held_since"].as_u64() >= job["queued_at"].as_u64(),
        "{job}"
    );
    assert_eq!(job["owner_alive"], false, "{job}");
}

/// `atlas run --heavy --detach --json …` submitted by a shell that ends at once, as an agent's tool call does.
fn submit(dir: &Path, extra: &str, script: &str) -> Value {
    let line = format!("{BIN} run --heavy --label detached --detach --json {extra} -- \"$JOB\"");
    let mut c = Command::new("sh");
    c.args(["-c", &line]).env("JOB", script);
    for (k, v) in heavy(dir, 1).get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// `atlas heavy wait <id> --timeout <secs> --json`: its exit code and what it printed.
fn wait_job(dir: &Path, id: &str, secs: u64) -> (Option<i32>, Value) {
    let out = heavy(dir, 1)
        .args([
            "heavy",
            "wait",
            id,
            "--timeout",
            &secs.to_string(),
            "--json",
        ])
        .output()
        .unwrap();
    let v = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code(), v)
}

#[test]
fn a_detached_job_outlives_its_shell_and_waiting_again_follows_the_same_run() {
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release-front");
    let _front = Kid(
        run(&f.dir, 1, "front", &held_script(&f.log, "front", &release))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for("front to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["front"]).then_some(())
    });
    let ran = f.dir.parent().unwrap().join("ran");
    let asked = Instant::now();
    let job = submit(
        &f.dir,
        "",
        &format!("echo once >> {}; echo from-the-job; exit 7", ran.display()),
    );
    assert!(
        asked.elapsed() < Duration::from_secs(1),
        "{:?}",
        asked.elapsed()
    );
    let id = job["id"].as_str().unwrap();
    wait_for("the job to queue", HANG, || {
        (labels(&status(&f.dir, 1)["queued"]) == ["detached"]).then_some(())
    });
    let (code, waiting) = wait_job(&f.dir, id, 1);
    assert_eq!(
        (code, &waiting["state"]),
        (Some(75), &Value::from("queued")),
        "{waiting}"
    );
    assert_eq!(waiting["position"], 1, "{waiting}");
    assert!(waiting.get("eta_s").is_some(), "{waiting}");
    std::fs::write(&release, b"").unwrap();
    for _ in 0..2 {
        let (code, done) = wait_job(&f.dir, id, HANG.as_secs());
        assert_eq!(
            (code, &done["state"]),
            (Some(7), &Value::from("done")),
            "{done}"
        );
        assert_eq!(done["exit_code"], 7, "{done}");
        let log = std::fs::read_to_string(done["log"].as_str().unwrap()).unwrap();
        assert!(log.contains("from-the-job"), "{log}");
    }
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "once\n");
}

// The owner is the session that asked: when it ends nobody will ever read the result.
#[test]
fn a_detached_job_is_cancelled_with_its_owner_whether_it_waits_or_runs() {
    let f = fixture();
    let sleeper = || Kid(Command::new("sleep").arg("3600").spawn().unwrap());
    let marker = f.dir.parent().unwrap().join("child-pid");
    let (running_owner, queued_owner) = (sleeper(), sleeper());
    let running = submit(
        &f.dir,
        &format!("--owner-pid {}", running_owner.id()),
        &format!("sh -c 'echo $$ > {}; sleep 3600'; true", marker.display()),
    );
    let grandchild: i32 = wait_for("the job to run", HANG, || {
        std::fs::read_to_string(&marker).ok()?.trim().parse().ok()
    });
    let ran = f.dir.parent().unwrap().join("ran");
    let queued = submit(
        &f.dir,
        &format!("--owner-pid {}", queued_owner.id()),
        &format!("touch {}", ran.display()),
    );
    drop(queued_owner);
    let (code, v) = wait_job(&f.dir, queued["id"].as_str().unwrap(), HANG.as_secs());
    assert_eq!(
        (code, &v["state"]),
        (Some(130), &Value::from("cancelled")),
        "{v}"
    );
    drop(running_owner);
    let (code, v) = wait_job(&f.dir, running["id"].as_str().unwrap(), HANG.as_secs());
    assert_eq!(
        (code, &v["state"]),
        (Some(130), &Value::from("cancelled")),
        "{v}"
    );
    wait_for("what the job started to end", HANG, || {
        // SAFETY: signal 0 only asks whether the pid the job printed still exists.
        (unsafe { libc_kill(grandchild, 0) } != 0).then_some(())
    });
    assert!(!ran.exists(), "a job cancelled while queued never runs");
}

#[test]
fn waiting_for_a_job_nobody_submitted_names_the_next_command() {
    let f = fixture();
    let out = heavy(&f.dir, 1)
        .args(["heavy", "wait", "nope", "--timeout", "1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("atlas heavy status"),
        "{out:?}"
    );
}

/// A shell that runs `line` as its foreground job, with the signals a terminal session has.
fn submitter(dir: &Path, line: &str) -> Kid {
    let mut c = Command::new("sh");
    c.args(["-c", line]);
    for (k, v) in heavy(dir, 1).get_envs() {
        match v {
            Some(v) => c.env(k, v),
            None => c.env_remove(k),
        };
    }
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: only async-signal-safe calls between fork and exec. The test runner may ignore these two, and an
    // ignored signal is exactly how `nohup` and a background job say they outlive their shell.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut c, || {
            libc_signal(1, 0);
            libc_signal(2, 0);
            Ok(())
        });
    }
    Kid(c.spawn().unwrap())
}

// A runner that kills its child leaves the child's `atlas run` queued for nobody.
#[test]
fn a_queued_job_leaves_when_the_process_that_submitted_it_is_gone_unless_it_was_set_to_outlive_it()
{
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release-front");
    let _front = Kid(
        run(&f.dir, 1, "front", &held_script(&f.log, "front", &release))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    wait_for("front to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["front"]).then_some(())
    });
    let ran = f.dir.parent().unwrap().join("ran");
    let job = |label: &str| {
        format!(
            "{BIN} run --heavy --label {label} -- 'echo {label} >> {}'",
            ran.display()
        )
    };
    let abandoned = submitter(&f.dir, &format!("{}; true", job("abandoned")));
    let mut nohup = submitter(
        &f.dir,
        &format!("nohup {} >/dev/null 2>&1 & true", job("nohup")),
    );
    let mut background = submitter(&f.dir, &format!("{} & true", job("background")));
    nohup.wait().unwrap();
    background.wait().unwrap();
    wait_for("three to queue", HANG, || {
        (labels(&status(&f.dir, 1)["queued"]).len() == 3).then_some(())
    });
    drop(abandoned);
    wait_for("the abandoned job to leave", HANG, || {
        let queued = labels(&status(&f.dir, 1)["queued"]);
        (!queued.contains(&"abandoned".to_string())).then_some(())
    });
    let mut queued = labels(&status(&f.dir, 1)["queued"]);
    queued.sort();
    assert_eq!(queued, ["background", "nohup"]);
    std::fs::write(&release, b"").unwrap();
    wait_for("both kept jobs to run", HANG, || {
        let text = std::fs::read_to_string(&ran).unwrap_or_default();
        (text.lines().count() == 2).then_some(())
    });
}

#[test]
fn a_job_that_started_runs_to_its_end_whatever_becomes_of_its_submitter() {
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release");
    let done = f.dir.parent().unwrap().join("done");
    let script = format!(
        "while [ ! -e {r} ] && [ -d {d} ]; do sleep 0.05; done; touch {m}",
        r = release.display(),
        d = f.dir.display(),
        m = done.display()
    );
    let shell = submitter(
        &f.dir,
        &format!("{BIN} run --heavy --label started -- '{script}'; true"),
    );
    wait_for("the job to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["started"]).then_some(())
    });
    drop(shell);
    // Longer than a queued job takes to notice.
    std::thread::sleep(Duration::from_secs(2));
    std::fs::write(&release, b"").unwrap();
    wait_for("the job to finish", HANG, || done.exists().then_some(()));
}

// A script that queues itself (the desktop test suite) run by a gate that already holds a slot: the inner
// `atlas run --heavy` runs in the parent's slot. With one slot, queueing again would wait for ever on its own parent.
#[test]
fn a_heavy_job_inside_a_heavy_job_runs_in_its_parent_slot() {
    let f = fixture();
    let inner = format!("{BIN} run --heavy --label inner -- sh -c 'echo inner ran'");
    let outer = run(&f.dir, 1, "outer", &inner)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(outer.wait_with_output());
    });
    let out = finished
        .recv_timeout(HANG)
        .expect("the inner job waited for its own parent's slot")
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "inner ran");
    assert!(out.status.success());
}

// The job is told its worker share (for `bun test --parallel=N`) and that it runs inside a heavy job.
#[test]
fn a_heavy_job_is_told_its_worker_share_and_that_it_is_one() {
    let f = fixture();
    let cores = std::thread::available_parallelism().unwrap().get();
    let out = run(
        &f.dir,
        2,
        "x",
        "echo workers=$ATLAS_HEAVY_WORKERS job=$ATLAS_HEAVY_JOB",
    )
    .env_remove("ATLAS_HEAVY_JOB")
    .output()
    .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("workers={} job=1", (cores / 2).max(2))
    );
}

#[test]
fn a_killed_holder_frees_its_slot_at_once_and_leaves_no_stale_record() {
    let f = fixture();
    // The orphan is the killed job's child and outlives the test's patience by far: a slot that stayed held
    // while it lived (its fd inherited by the command) would never go to the waiter. The wait for the waiter is
    // the real event (it ran and exited), bounded only by the hang ceiling. The pid in the sleep is a marker
    // that is ours alone, for the cleanup.
    let orphan = format!("sleep 3600.{}", std::process::id());
    let mut holder = run(&f.dir, 1, "holder", &orphan)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("holder to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["holder"]).then_some(())
    });
    let waiter = run(&f.dir, 1, "waiter", "echo got-it")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("waiter to queue", HANG, || {
        (labels(&status(&f.dir, 1)["queued"]) == ["waiter"]).then_some(())
    });
    // SIGKILL: no cleanup code runs in the holder. Only the OS can free its slot.
    // SAFETY: an exact positive pid of a child we spawned.
    assert_eq!(unsafe { libc_kill(holder.id() as i32, 9) }, 0);
    holder.wait().unwrap();
    let (done, finished) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(waiter.wait_with_output());
    });
    let out = finished.recv_timeout(HANG);
    // The orphaned `sleep` is the killed job's child, not ours to wait for.
    let _ = Command::new("pkill").args(["-f", &orphan]).status();
    let out = out
        .expect("the waiter never took the slot of the killed holder")
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "got-it");
    let st = status(&f.dir, 1);
    assert!(
        st["running"].as_array().unwrap().is_empty(),
        "no stale holder record: {st}"
    );
}

#[test]
fn waiters_start_in_the_order_they_arrived() {
    require_python!();
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release-blocker");
    let blocker = run(
        &f.dir,
        1,
        "blocker",
        &held_script(&f.log, "blocker", &release),
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    wait_for("blocker to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["blocker"]).then_some(())
    });
    let mut kids = vec![blocker];
    for (n, id) in ["a", "b", "c"].iter().enumerate() {
        kids.push(
            run(&f.dir, 1, id, &job_script(&f.log, id, 100))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        // Each is visibly queued before the next arrives: arrival order is then unambiguous.
        wait_for("waiter to queue", HANG, || {
            (labels(&status(&f.dir, 1)["queued"]).len() == n + 1).then_some(())
        });
    }
    assert_eq!(labels(&status(&f.dir, 1)["queued"]), ["a", "b", "c"]);
    std::fs::write(&release, b"").unwrap();
    for mut k in kids {
        assert!(k.wait().unwrap().success());
    }
    let order: Vec<String> = std::fs::read_to_string(&f.log)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with("start"))
        .map(|l| l.split_whitespace().nth(1).unwrap().to_string())
        .collect();
    assert_eq!(order, ["blocker", "a", "b", "c"]);
}

#[test]
fn ctrl_c_while_queued_leaves_the_queue_and_never_runs_the_command() {
    let f = fixture();
    let release = f.dir.parent().unwrap().join("release-holder");
    let mut holder = run(
        &f.dir,
        1,
        "holder",
        &held_script(&f.log, "holder", &release),
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()
    .unwrap();
    wait_for("holder to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["holder"]).then_some(())
    });
    let marker = f.dir.parent().unwrap().join("ran");
    let mut waiter = run(&f.dir, 1, "waiter", &format!("touch {}", marker.display()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("waiter to queue", HANG, || {
        (labels(&status(&f.dir, 1)["queued"]) == ["waiter"]).then_some(())
    });
    // SAFETY: an exact positive pid of a child we spawned.
    assert_eq!(unsafe { libc_kill(waiter.id() as i32, 2) }, 0);
    assert_eq!(waiter.wait().unwrap().code(), Some(130));
    assert!(status(&f.dir, 1)["queued"].as_array().unwrap().is_empty());
    std::fs::write(&release, b"").unwrap();
    holder.wait().unwrap();
    assert!(!marker.exists(), "an interrupted job must not run");
}

#[test]
fn sigterm_to_a_running_job_reaches_its_command_and_frees_the_slot() {
    let f = fixture();
    let marker = f.dir.parent().unwrap().join("got-term");
    let script = format!(
        "trap 'touch {}; exit 5' TERM; echo ready; while :; do sleep 0.1; done",
        marker.display()
    );
    let mut job = run(&f.dir, 1, "t", &script)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("job to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["t"]).then_some(())
    });
    // The trap is installed before `ready` is printed: wait for that line, not a fixed sleep
    // (CI: a loaded runner had not reached the trap in 500 ms, so TERM killed the shell, 143).
    let mut out = std::io::BufReader::new(job.stdout.take().unwrap());
    let mut line = String::new();
    std::io::BufRead::read_line(&mut out, &mut line).unwrap();
    assert_eq!(line.trim(), "ready");
    // SAFETY: an exact positive pid of a child we spawned.
    assert_eq!(unsafe { libc_kill(job.id() as i32, 15) }, 0);
    // The runner passes the signal on and returns the command's own exit code.
    assert_eq!(job.wait().unwrap().code(), Some(5));
    assert!(marker.exists(), "the command saw the TERM");
    assert!(status(&f.dir, 1)["running"].as_array().unwrap().is_empty());
}

#[test]
fn status_names_who_holds_the_slot_and_ranks_the_eta_from_history() {
    let f = fixture();
    // Two finished runs teach the label's average.
    for _ in 0..2 {
        assert!(
            run(&f.dir, 1, "suite", "sleep 1")
                .status()
                .unwrap()
                .success()
        );
    }
    // A failing run must not teach it (a crash after 0 s would drag the average down).
    assert_eq!(
        run(&f.dir, 1, "suite", "exit 1").status().unwrap().code(),
        Some(1)
    );
    let release = f.dir.parent().unwrap().join("release-suite");
    let mut holder = run(&f.dir, 1, "suite", &held_script(&f.log, "suite", &release))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("holder to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["suite"]).then_some(())
    });
    let mut waiter = run(&f.dir, 1, "suite", "true")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("waiter to queue", HANG, || {
        (!status(&f.dir, 1)["queued"].as_array().unwrap().is_empty()).then_some(())
    });
    let st = status(&f.dir, 1);
    let r = &st["running"][0];
    assert_eq!(r["pid"].as_u64().unwrap(), holder.id() as u64);
    assert_eq!(r["state"], "running");
    assert!(r["cwd"].as_str().unwrap().len() > 1 && r["project"].is_string());
    assert!(r["started_at"].as_u64().unwrap() > 0);
    // A finished run teaches its whole seconds, so a loaded runner can stretch a `sleep 1` run to 2 s or more:
    // only the floor is certain. The failing run above would have pulled the average under it.
    let avg = r["avg_s"].as_u64().unwrap();
    assert!(avg >= 1, "average of the two 1 s runs only: {avg}");
    assert!(st["queued"][0]["eta_s"].as_u64().is_some(), "{st}");

    let text = String::from_utf8(
        heavy(&f.dir, 1)
            .args(["heavy", "status"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert!(text.contains("1 of 1 slot busy, 1 waiting"), "{text}");
    assert!(text.contains(&format!("pid {}", holder.id())), "{text}");
    std::fs::write(&release, b"").unwrap();
    holder.wait().unwrap();
    waiter.wait().unwrap();
}

#[test]
fn slots_come_from_the_env_then_the_config_file_then_half_the_cores() {
    let f = fixture();
    let status_slots = |env: Option<&str>| -> u64 {
        let mut c = Command::new(BIN);
        c.env("ATLAS_LANG", "en");
        c.env("ATLAS_HEAVY_DIR", &f.dir)
            .env("HOME", f.dir.parent().unwrap())
            .env_remove("ATLAS_HEAVY_SLOTS")
            .args(["heavy", "status", "--json"]);
        if let Some(e) = env {
            c.env("ATLAS_HEAVY_SLOTS", e);
        }
        serde_json::from_slice::<Value>(&c.output().unwrap().stdout).unwrap()["slots"]
            .as_u64()
            .unwrap()
    };
    let cores = std::thread::available_parallelism().unwrap().get() as u64;
    // The memory term (one slot per 8 GB) depends on the host and is unit-tested with injected
    // inputs; here only what holds on every machine.
    let default = status_slots(None);
    assert!(
        (1..=(cores / 2).max(1)).contains(&default),
        "default {default} for {cores} cores"
    );
    std::fs::create_dir_all(f.dir.parent().unwrap().join(".atlas")).unwrap();
    std::fs::write(
        f.dir.parent().unwrap().join(".atlas/config.json"),
        r#"{"heavy":{"slots":3}}"#,
    )
    .unwrap();
    assert_eq!(status_slots(None), 3, "~/.atlas/config.json");
    assert_eq!(status_slots(Some("5")), 5, "the environment wins");
    assert_eq!(status_slots(Some("0")), 3, "an invalid value is ignored");
}

// A crew server's agent starts a job with the end of its task and a hold in its environment (#710): the runner stops the job
// when the earlier passes (exit 124, the sentence), the slot goes to the next waiter, and a job whose task is already over
// never starts. A person's own run has neither variable and is never limited.
#[test]
fn a_job_with_a_hold_is_stopped_when_it_passes_and_the_slot_frees_for_the_next() {
    let f = fixture();
    let marker = f._tmp.path().join("second-ran");
    let started = std::time::Instant::now();
    let held = run(&f.dir, 1, "holder", "sleep 30")
        .env(atlas_core::heavy::ENV_MAX_RUN, "1")
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Queued behind it: it starts as soon as the first one is stopped.
    wait_for("the holder to run", HANG, || {
        (labels(&status(&f.dir, 1)["running"]) == ["holder"]).then_some(())
    });
    let second = run(&f.dir, 1, "next", &format!("touch {}", marker.display()))
        .output()
        .unwrap();
    let first = held.wait_with_output().unwrap();
    assert_eq!(first.status.code(), Some(124), "{first:?}");
    assert!(
        String::from_utf8_lossy(&first.stderr).contains("holder held a slot"),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "the job was not stopped at its hold"
    );
    assert!(second.status.success(), "{second:?}");
    assert!(marker.exists(), "the slot did not go to the next job");
}

#[test]
fn a_job_whose_task_is_already_over_never_starts() {
    let f = fixture();
    let marker = f._tmp.path().join("ran");
    let out = run(&f.dir, 1, "late", &format!("touch {}", marker.display()))
        .env(atlas_core::heavy::ENV_DEADLINE, "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(124), "{out:?}");
    assert!(!marker.exists(), "a job past its deadline ran");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("did not start"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_job_ends_at_its_deadline_when_that_comes_before_its_hold() {
    let f = fixture();
    let soon = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 2;
    let started = std::time::Instant::now();
    let out = run(&f.dir, 1, "task-bound", "sleep 30")
        .env(atlas_core::heavy::ENV_DEADLINE, soon.to_string())
        .env(atlas_core::heavy::ENV_MAX_RUN, "3600")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(124), "{out:?}");
    assert!(started.elapsed() < Duration::from_secs(20));
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("time of the task"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_run_with_neither_variable_is_never_limited() {
    let f = fixture();
    let out = run(&f.dir, 1, "person", "sleep 2; exit 7")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7), "{out:?}");
}

// A crew server (#970): every crewmate has its own HOME, so the queue cannot live under it. The one
// the server installs (`<cm root>/heavy`, a sticky world-writable directory) is what every caller finds
// without being told, whichever HOME it has.
fn crew_heavy(cm_root: &Path, home: &Path, slots: usize) -> Command {
    let mut c = Command::new(BIN);
    c.env("ATLAS_LANG", "en")
        .env("ATLAS_CREW_CM_ROOT", cm_root)
        .env_remove("ATLAS_HEAVY_DIR")
        .env("ATLAS_HEAVY_SLOTS", slots.to_string())
        .env("ATLAS_HEAVY_MAXLOAD", "0")
        .env("ATLAS_HEAVY_MINMEM", "0")
        .env("HOME", home)
        // Like `heavy()`: the suite may run inside a heavy job (the gate runs `atlas run --heavy -- bun run
        // check`), and a nested job runs at once without taking a slot, so the holder would never be listed.
        .env_remove("ATLAS_HEAVY_JOB")
        .stdin(Stdio::null());
    c
}

fn crew_status(cm_root: &Path, home: &Path) -> Value {
    let out = crew_heavy(cm_root, home, 1)
        .args(["heavy", "status", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn crewmates_with_different_homes_share_one_queue_on_a_crew_server() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let cm = tmp.path().join("cm");
    let shared = cm.join("heavy");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o1777)).unwrap();
    let homes: Vec<PathBuf> = ["a", "b"]
        .iter()
        .map(|n| {
            let h = tmp.path().join(format!("home-{n}"));
            std::fs::create_dir_all(&h).unwrap();
            h
        })
        .collect();
    let (log, release) = (tmp.path().join("events.log"), tmp.path().join("release"));

    let mut holder = crew_heavy(&cm, &homes[0], 1)
        .args(["run", "--heavy", "--label", "holder", "--", "sh", "-c"])
        .arg(held_script(&log, "holder", &release))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // The second crewmate, with a HOME of its own, sees the first one's job.
    wait_for("holder to run, seen from the other home", HANG, || {
        (labels(&crew_status(&cm, &homes[1])["running"]) == ["holder"]).then_some(())
    });
    // And its own job waits for the only slot instead of running beside it.
    let marker = tmp.path().join("ran");
    let mut waiter = crew_heavy(&cm, &homes[1], 1)
        .args(["run", "--heavy", "--label", "waiter", "--", "touch"])
        .arg(&marker)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("waiter to queue", HANG, || {
        (labels(&crew_status(&cm, &homes[0])["queued"]) == ["waiter"]).then_some(())
    });
    assert!(!marker.exists(), "the second crewmate ran beside the first");
    for h in &homes {
        assert!(
            !h.join(".atlas/heavy").exists(),
            "nothing was queued under a crewmate's own home"
        );
    }
    std::fs::write(&release, b"").unwrap();
    assert!(holder.wait().unwrap().success());
    assert!(waiter.wait().unwrap().success());
    assert!(marker.exists());
}

unsafe extern "C" {
    #[link_name = "signal"]
    fn libc_signal(sig: i32, handler: usize) -> usize;
}
