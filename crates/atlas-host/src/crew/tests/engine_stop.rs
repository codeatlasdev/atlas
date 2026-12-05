//! An engine turn is a process tree the crew must be able to end: `crew_pause` and a per-task cancel
//! stop it (claude, codex, opencode, omp alike), and a turn that hits the task timeout leaves nothing
//! running. Each test runs the real engine module against a fake CLI that starts a `sleep` child and
//! records its pid (incident: #290, pause and the 2 h timeout left the agent running and spending).

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use crate::HostClient;

/// A fake engine CLI: starts `sleep 600` as a child (ten times the ceiling of every wait below, so only a kill ends
/// it), records the child's pid in `pidfile`, and waits
/// for it (so killing only the CLI itself would orphan the `sleep`).
fn hanging_cli(dir: &Path, name: &str, pidfile: &Path) -> std::path::PathBuf {
    fake_agent(
        dir,
        name,
        &format!(
            "sleep 600 &\necho $! > \"{}\"\nwait\nexit 0",
            pidfile.display()
        ),
    )
}

/// The pid the fake CLI recorded, once it has.
async fn recorded_pid(pidfile: &Path) -> u32 {
    let start = Instant::now();
    loop {
        if let Ok(s) = std::fs::read_to_string(pidfile)
            && let Ok(pid) = s.trim().parse::<u32>()
        {
            return pid;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the fake engine never recorded its child's pid"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `pid` is gone: dead, or a zombie nobody reaped (a killed grandchild is reparented to init, which
/// may take a moment to reap it).
fn gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => !atlas_core::sys::pid_alive(pid),
    }
}

async fn wait_gone(pid: u32, within: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < within {
        if gone(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    gone(pid)
}

/// The task stays `cancelled` (with the reason) after the killed turn has unwound: the turn's own
/// "cancelled" error reaches the runner a moment after the cancel was stored, and it used to overwrite
/// it with `failed` (`claude: cancelled`), which CI caught as a race on a loaded runner.
async fn stays_cancelled(client: &HostClient, crewmate: &str, task: &str, reason: Option<&str>) {
    // The runner is idle again (nothing running) once the turn has unwound.
    let start = Instant::now();
    loop {
        let list = client.call("crewmate_list", json!({})).await.unwrap();
        let me = list["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == crewmate)
            .cloned()
            .unwrap();
        if me["state"] == "idle" {
            break;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the crewmate never went idle after the cancel: {me}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let v = client
        .call("crewmate_tasks", json!({"id": crewmate, "limit": 20}))
        .await
        .unwrap();
    let t = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task)
        .cloned()
        .unwrap();
    assert_eq!(t["state"], "cancelled", "{t}");
    match reason {
        Some(r) => assert_eq!(t["error"], r, "{t}"),
        None => assert!(t["error"].is_null(), "a user cancel has no error: {t}"),
    }
}

async fn engine_crewmate(client: &HostClient, kind: &str) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Eng", "role": "r", "agent": kind, "approval": "auto",
                   "engine": {"kind": kind}}),
        )
        .await
        .unwrap();
    v["id"].as_str().unwrap().to_string()
}

async fn send(client: &HostClient, crewmate: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

struct Engine {
    _lock: tokio::sync::MutexGuard<'static, ()>,
}

impl Engine {
    /// Run `kind`'s real module with `bin` as its program.
    async fn use_program(kind: &str, bin: &Path) -> Self {
        let lock = lock_agent_bin().await;
        *crate::crew::engine::TEST_ENGINE_PROGRAM.lock() =
            Some((kind.to_string(), bin.to_string_lossy().into_owned()));
        Self { _lock: lock }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        *crate::crew::engine::TEST_ENGINE_PROGRAM.lock() = None;
        *crate::crew::engine::TEST_TURN_TIMEOUT.lock() = None;
    }
}

async fn pause_stops_the_engine_turn(kind: &str) {
    stop_the_engine_turn(kind, false).await;
}

/// `crewmate_pause` (#685) ends the turn of that crewmate and its child like the crew-wide pause does.
async fn pausing_one_crewmate_stops_the_engine_turn(kind: &str) {
    stop_the_engine_turn(kind, true).await;
}

async fn stop_the_engine_turn(kind: &str, one_crewmate: bool) {
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("child.pid");
    let bin = hanging_cli(tmp.path(), kind, &pidfile);
    let _engine = Engine::use_program(kind, &bin).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = engine_crewmate(&client, kind).await;

    let task = send(&client, &id).await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    let child = recorded_pid(&pidfile).await;
    assert!(!gone(child), "the engine's child should be running");

    if one_crewmate {
        client
            .call("crewmate_pause", json!({"id": id}))
            .await
            .unwrap();
    } else {
        client.call("crew_pause", json!({})).await.unwrap();
    }
    let cancelled =
        wait_task_state(&client, &id, &task, "cancelled", atlas_core::scaling::HANG).await;
    assert_eq!(cancelled["error"], "paused", "{cancelled}");
    stays_cancelled(&client, &id, &task, Some("paused")).await;
    assert!(
        wait_gone(child, atlas_core::scaling::HANG).await,
        "{kind}: pause left the engine's child process {child} running"
    );
    client.call("shutdown", json!({})).await.ok();
}

// #290: `crew_pause` cancelled the task record but only killed a pty session; an engine turn kept
// running (and spending). Every engine's process tree must end within 5 s of the pause.
#[tokio::test(flavor = "multi_thread")]
async fn pause_ends_a_claude_turn_and_its_child() {
    pause_stops_the_engine_turn("claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_ends_a_codex_turn_and_its_child() {
    pause_stops_the_engine_turn("codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_ends_an_opencode_turn_and_its_child() {
    pause_stops_the_engine_turn("opencode").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_ends_an_omp_turn_and_its_child() {
    pause_stops_the_engine_turn("omp").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_one_crewmate_ends_a_claude_turn_and_its_child() {
    pausing_one_crewmate_stops_the_engine_turn("claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_one_crewmate_ends_a_codex_turn_and_its_child() {
    pausing_one_crewmate_stops_the_engine_turn("codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_one_crewmate_ends_an_opencode_turn_and_its_child() {
    pausing_one_crewmate_stops_the_engine_turn("opencode").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pausing_one_crewmate_ends_an_omp_turn_and_its_child() {
    pausing_one_crewmate_stops_the_engine_turn("omp").await;
}

// A per-task cancel (not only the crew-wide pause) ends the turn's tree too.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_one_task_ends_its_engine_turn_and_child() {
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("child.pid");
    let bin = hanging_cli(tmp.path(), "claude", &pidfile);
    let _engine = Engine::use_program("claude", &bin).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = engine_crewmate(&client, "claude").await;

    let task = send(&client, &id).await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    let child = recorded_pid(&pidfile).await;

    let v: Value = client
        .call("crewmate_cancel", json!({"id": id, "task": task}))
        .await
        .unwrap();
    let _ = v;
    wait_task_state(&client, &id, &task, "cancelled", atlas_core::scaling::HANG).await;
    stays_cancelled(&client, &id, &task, None).await;
    assert!(
        wait_gone(child, atlas_core::scaling::HANG).await,
        "cancel left the engine's child process {child} running"
    );
    client.call("shutdown", json!({})).await.ok();
}

// #290: the 2 h `TASK_TIMEOUT` dropped the future without `kill_on_drop`, so the agent kept running.
// A turn that hits a (shortened) timeout fails the task and leaves no child behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_times_out_leaves_no_child_process() {
    for kind in ["claude", "codex", "opencode", "omp"] {
        // The 2 s turn timeout is the knob under test, not a budget for the fake CLI to start in: when a starved
        // machine let it pass before the CLI recorded its child there is nothing to check yet, so run it again.
        let mut ended_with_child = None;
        for _ in 0..10 {
            let tmp = tempfile::tempdir().unwrap();
            let pidfile = tmp.path().join("child.pid");
            let bin = hanging_cli(tmp.path(), kind, &pidfile);
            let _engine = Engine::use_program(kind, &bin).await;
            *crate::crew::engine::TEST_TURN_TIMEOUT.lock() = Some(Duration::from_secs(2));
            let client = daemon(&tmp.path().join("hostd")).await;
            let id = engine_crewmate(&client, kind).await;

            let task = send(&client, &id).await;
            let start = Instant::now();
            loop {
                let v = client
                    .call("crewmate_tasks", json!({"id": id, "limit": 5}))
                    .await
                    .unwrap();
                let t = v["tasks"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|t| t["id"] == task.as_str())
                    .cloned()
                    .unwrap();
                if t["state"] == "failed" {
                    assert!(
                        t["error"].as_str().unwrap().contains("timed out"),
                        "{kind}: {t}"
                    );
                    break;
                }
                assert!(
                    start.elapsed() < atlas_core::scaling::HANG,
                    "{kind}: the task never timed out: {t}"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            ended_with_child = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok());
            client.call("shutdown", json!({})).await.ok();
            if ended_with_child.is_some() {
                break;
            }
        }
        let child =
            ended_with_child.expect("the fake engine never recorded its child before the timeout");
        assert!(
            wait_gone(child, atlas_core::scaling::HANG).await,
            "{kind}: the timeout left the engine's child process {child} running"
        );
    }
}
