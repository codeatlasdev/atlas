//! Issue #199: what a hostd restart (an upgrade, a reboot, a crash) does to tasks in flight. Every
//! test stops a real daemon and starts another on the same directory; the state the dead daemon left
//! is the last line of each task in `tasks.jsonl`, which `strand` writes exactly as the runner does.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, stop_daemon, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::crew::store::{AskRequest, CrewStore, Task, TaskAction, TaskState};

/// The tasks of `crewmate` as the store has them.
fn stored(dir: &Path, crewmate: &str, task: &str) -> Task {
    CrewStore::new(dir)
        .read_tasks(crewmate, 100)
        .into_iter()
        .find(|t| t.id == task)
        .expect("task in the store")
}

/// Leave `task` on disk as a daemon killed in the middle of it would have: appended in `state`.
fn strand(dir: &Path, crewmate: &str, task: &str, edit: impl FnOnce(&mut Task)) {
    let store = CrewStore::new(dir);
    let mut t = stored(dir, crewmate, task);
    edit(&mut t);
    store.append_task(crewmate, &t).unwrap();
}

async fn send(client: &HostClient, crewmate: &str, prompt: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate, "prompt": prompt, "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

async fn task_json(client: &HostClient, crewmate: &str, task: &str) -> Value {
    let v = client
        .call("crewmate_tasks", json!({"id": crewmate, "limit": 50}))
        .await
        .unwrap();
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task)
        .cloned()
        .unwrap_or(Value::Null)
}

fn running(t: &mut Task) {
    t.state = TaskState::Running;
    t.started_at = Some(1_700_000_000);
    t.pane = Some(format!("crew:x:{}", t.id));
}

// Incident (#199): a deploy of the crew server marked every running task failed with "interrupted by
// daemon restart", losing work the user started. A terminal task must run again, same id, and finish.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_terminal_task_runs_again_after_a_restart() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Phoenix").await;
    let task = send(&client, &id, "ship it").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    strand(&dir, &id, &task, running);

    let quick = fake_agent(tmp.path(), "claude", &Hooks::new().done("shipped").script());
    use_agent_bin(&quick);
    let client = daemon(&dir).await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    assert_eq!(done["result"], "shipped", "{done}");
    assert_eq!(done["restarts"], 1, "one interruption is counted: {done}");
    assert_eq!(
        done["resumed"], true,
        "the task says it was resumed: {done}"
    );
    assert!(
        done["steps"].as_array().is_some_and(|s| s
            .iter()
            .any(|s| s["text"].as_str().is_some_and(|t| t.contains("restarted")))),
        "a step says the server restarted: {done}"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A daemon that stops ends its agents; the runner of each sees its agent die. That is the stop, not the end of the task:
// the task stays `running` as stored for the next daemon to resume. Written `failed: agent exited (code 1)` by the
// dying daemon (as it was whenever the runner looked before the process was gone), the restart found a failed task
// and did not resume it (a flake of `a_task_resumed_after_a_restart_keeps_its_own_tree`, PR #982).
#[tokio::test(flavor = "multi_thread")]
async fn a_task_whose_agent_the_stop_ended_stays_running_for_the_next_daemon() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Steady").await;
    let task = send(&client, &id, "keep going").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    // Past the runner's 250 ms look at its agent, a few times over.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let t = stored(&dir, &id, &task);
    assert_eq!(
        t.state,
        TaskState::Running,
        "the stop ended the task: {t:?}"
    );
    crate::crew::runner::set_test_agent_bin(None);
}

// Incident (CI of #339, 2026-11-14): a resumed task whose agent finished at once ended `failed: agent exited
// (code 0)`. The new daemon resumed it before its hook server had bound and rewritten the endpoint file, so
// the agent posted `done` to the previous daemon's dead port and token. Whatever the hook server's start
// costs, an agent must never be started before the endpoint it reports to is this daemon's.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_task_reports_to_the_new_daemon_even_when_its_hook_server_is_slow_to_start() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Early bird").await;
    let task = send(&client, &id, "quick one").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    strand(&dir, &id, &task, running);

    let quick = fake_agent(tmp.path(), "claude", &Hooks::new().done("on time").script());
    use_agent_bin(&quick);
    *crate::agents::hook_server::TEST_DELAY_START.lock() =
        Some((dir.clone(), Duration::from_secs(1)));
    let client = daemon(&dir).await;
    let ended = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    *crate::agents::hook_server::TEST_DELAY_START.lock() = None;

    assert_eq!(ended["result"], "on time", "{ended}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The interrupted task goes back to the HEAD of its crewmate's queue: the task the user sent after it
// must not overtake it.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_task_runs_before_the_ones_queued_behind_it() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Orderly").await;
    let first = send(&client, &id, "first").await;
    wait_task_state(&client, &id, &first, "running", atlas_core::scaling::HANG).await;
    let second = send(&client, &id, "second").await;
    stop_daemon(client, &dir).await;
    // Stopping killed the agent and the dying worker may already have started `second`: leave the
    // log as a daemon killed mid-`first` would, with `second` still waiting behind it.
    strand(&dir, &id, &second, |t| {
        *t = Task {
            id: t.id.clone(),
            ts: t.ts,
            ..Task::new("test", "second")
        }
    });
    strand(&dir, &id, &first, running);

    let quick = fake_agent(tmp.path(), "claude", &Hooks::new().done("ok").script());
    use_agent_bin(&quick);
    let client = daemon(&dir).await;
    let a = wait_task_state(&client, &id, &first, "done", atlas_core::scaling::HANG).await;
    let b = wait_task_state(&client, &id, &second, "done", atlas_core::scaling::HANG).await;

    assert!(
        a["finished_at"].as_u64() <= b["started_at"].as_u64(),
        "the resumed task finished before the queued one started: {a} / {b}"
    );
    assert_eq!(b["restarts"].as_u64().unwrap_or(0), 0, "{b}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A task that crashes the daemon every time must not loop forever: after two interruptions the third
// restart fails it with a message that says why.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_interrupted_three_times_fails_with_a_clear_error() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Doomed").await;
    let task = send(&client, &id, "crash the box").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    // It was already resumed twice and was running again when the daemon died a third time.
    strand(&dir, &id, &task, |t| {
        running(t);
        t.restarts = 2;
        t.resumed = true;
    });

    let client = daemon(&dir).await;
    let t = task_json(&client, &id, &task).await;

    assert_eq!(t["state"], "failed", "{t}");
    let err = t["error"].as_str().unwrap_or("");
    assert!(
        err.contains("restart") && err.contains('3'),
        "the error names the restarts that interrupted it: {err}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// One interruption below the cap is still resumed (the cap is not off by one).
#[tokio::test(flavor = "multi_thread")]
async fn a_task_interrupted_twice_is_still_resumed() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Stubborn").await;
    let task = send(&client, &id, "again").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    strand(&dir, &id, &task, |t| {
        running(t);
        t.restarts = 1;
        t.resumed = true;
    });

    let quick = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("third time").script(),
    );
    use_agent_bin(&quick);
    let client = daemon(&dir).await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    assert_eq!(done["restarts"], 2, "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A paused crew resumes nothing on its own: the interrupted task is held (queued) until `crew_resume`.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_crew_holds_the_interrupted_task_until_resume() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Held").await;
    let task = send(&client, &id, "hold me").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    client.call("crew_pause", json!({})).await.unwrap();
    stop_daemon(client, &dir).await;
    strand(&dir, &id, &task, running);

    let quick = fake_agent(tmp.path(), "claude", &Hooks::new().done("resumed").script());
    use_agent_bin(&quick);
    let client = daemon(&dir).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let held = task_json(&client, &id, &task).await;
    assert_eq!(held["state"], "queued", "paused: nothing runs: {held}");

    client.call("crew_resume", json!({})).await.unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "resumed", "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// A fake claude engine that records its argv (one line per turn) and replies `reply`.
fn recording_engine(tmp: &Path, reply: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let log = tmp.join("turns.log");
    let script = format!(
        "printf '%s\\n' \"$*\" >> '{log}'\n\
         printf '{{\"type\":\"result\",\"session_id\":\"ses-keep\",\"result\":\"{reply}\",\"is_error\":false}}\\n'\n\
         exit 0",
        log = log.display()
    );
    (fake_agent(tmp, "claude-engine", &script), log)
}

async fn engine_crewmate(client: &HostClient, name: &str) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap();
    v["id"].as_str().unwrap().to_string()
}

// A conversational task resumes the agent's session (the one the next turn would use), with a short
// prompt saying the previous run was interrupted, instead of starting the conversation over.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_conversational_task_resumes_its_session_after_a_restart() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (bin, log) = recording_engine(tmp.path(), "first");
    crate::crew::engine::set_test_engine_bin(Some(&bin.to_string_lossy()));
    let client = daemon(&dir).await;
    let id = engine_crewmate(&client, "Sessioned").await;
    let t1 = send(&client, &id, "turn one").await;
    wait_task_state(&client, &id, &t1, "done", atlas_core::scaling::HANG).await;
    let t2 = send(&client, &id, "turn two").await;
    wait_task_state(&client, &id, &t2, "done", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    // The daemon died while turn two was running (its session was saved by turn one).
    strand(&dir, &id, &t2, |t| {
        running(t);
        t.finished_at = None;
        t.result = None;
        t.reply = None;
    });
    std::fs::remove_file(&log).unwrap();

    let client = daemon(&dir).await;
    let done = wait_task_state(&client, &id, &t2, "done", atlas_core::scaling::HANG).await;

    assert_eq!(done["resumed"], true, "{done}");
    let turns = std::fs::read_to_string(&log).unwrap();
    // The prompt starts with the permissions fragment, which has several lines: the whole log is the one turn.
    let turn = turns.trim_end();
    assert!(!turn.is_empty(), "the engine ran once");
    assert!(
        turn.starts_with("--resume ses-keep "),
        "the stored session id is passed to the engine: {turn}"
    );
    assert!(
        turn.contains("interrupted"),
        "the prompt says the previous run was interrupted: {turn}"
    );
    assert!(
        turn.contains("turn two"),
        "and carries the task so the agent knows what it was doing: {turn}"
    );
    crate::crew::engine::set_test_engine_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

fn input_action() -> TaskAction {
    TaskAction::Input {
        label: "Which branch?".into(),
        reason: "need it".into(),
        placeholder: None,
    }
}

// A task waiting for the user stays waiting (its card is on the task) and the answer still reaches
// it after the restart: a terminal agent runs again with the answer, as it would have without one.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_action_task_can_be_answered_after_a_restart() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Patient").await;
    let task = send(&client, &id, "needs input").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    strand(&dir, &id, &task, |t| {
        running(t);
        t.state = TaskState::WaitingAction;
        t.action = Some(input_action());
        t.result = Some("Which branch should I use?".into());
    });

    let quick = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("used main").script(),
    );
    use_agent_bin(&quick);
    let client = daemon(&dir).await;
    // Still waiting, card intact, and nothing ran on its own.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let waiting = task_json(&client, &id, &task).await;
    assert_eq!(waiting["state"], "waiting_action", "{waiting}");
    assert_eq!(waiting["action"]["kind"], "input", "{waiting}");

    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "main"}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "used main", "{done}");
    assert_eq!(done["answer"], "main", "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The same for a conversational crewmate: the answer becomes the next turn on the stored session.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_action_conversational_task_continues_its_session_when_answered() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (bin, log) = recording_engine(tmp.path(), "first");
    crate::crew::engine::set_test_engine_bin(Some(&bin.to_string_lossy()));
    let client = daemon(&dir).await;
    let id = engine_crewmate(&client, "Chatty").await;
    let t1 = send(&client, &id, "ask me").await;
    wait_task_state(&client, &id, &t1, "done", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    strand(&dir, &id, &t1, |t| {
        running(t);
        t.state = TaskState::WaitingAction;
        t.action = Some(input_action());
        t.finished_at = None;
        t.result = None;
    });
    std::fs::remove_file(&log).unwrap();

    let client = daemon(&dir).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        task_json(&client, &id, &t1).await["state"],
        "waiting_action"
    );
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": t1, "value": "develop"}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&client, &id, &t1, "done", atlas_core::scaling::HANG).await;

    assert_eq!(done["answer"], "develop", "{done}");
    let turns = std::fs::read_to_string(&log).unwrap();
    // The prompt starts with the permissions fragment, which has several lines: the whole log is the one turn.
    let turn = turns.trim_end();
    assert!(!turn.is_empty(), "one turn ran");
    assert!(turn.starts_with("--resume ses-keep "), "{turn}");
    assert!(turn.ends_with("develop"), "the answer is the turn: {turn}");
    crate::crew::engine::set_test_engine_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A pending `ask_user` question belonged to an agent process that is gone: it must not stay open on
// the task for someone to answer into the void. It is closed with a step that says why.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_ask_is_closed_with_a_step_after_a_restart() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let hang = fake_agent(tmp.path(), "claude", "sleep 600\nexit 0");
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Asker").await;
    let task = send(&client, &id, "ask something").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;
    strand(&dir, &id, &task, |t| {
        running(t);
        t.ask = Some(AskRequest {
            id: "ask-1".into(),
            question: "Deploy now?".into(),
            options: vec![],
            allow_text: true,
            answered: None,
            answered_by: None,
            member: None,
        });
    });

    let quick = fake_agent(tmp.path(), "claude", &Hooks::new().done("ok").script());
    use_agent_bin(&quick);
    let client = daemon(&dir).await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    assert!(
        done.get("ask").is_none_or(Value::is_null),
        "the dead agent's question is gone from the task: {done}"
    );
    let steps = done["steps"].to_string();
    assert!(
        steps.contains("question") && steps.contains("restart"),
        "a step explains the question was dropped by the restart: {steps}"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Tasks that were not in flight are left alone: a finished task is not touched by recovery.
#[tokio::test(flavor = "multi_thread")]
async fn finished_tasks_are_not_resumed() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let quick = fake_agent(tmp.path(), "claude", &Hooks::new().done("fine").script());
    use_agent_bin(&quick);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Tidy").await;
    let task = send(&client, &id, "one").await;
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;

    let client = daemon(&dir).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let t = task_json(&client, &id, &task).await;
    assert_eq!(t["state"], "done", "{t}");
    assert!(t.get("resumed").is_none_or(|v| v == false), "{t}");
    assert!(t.get("restarts").is_none_or(|v| v == 0), "{t}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// #1004 (review of #1161, finding 5): a task that a restart interrupted and that had no worktree of its own finishes in the
// crewmate's own tree, which is the clone: the helper's write sandbox cannot confine it (that tree holds `.git/config` and
// the hooks every other task reads). So it never runs beside another task of the crewmate, which would otherwise run what it
// plants: its sibling starts when it has ended.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_task_resumed_in_the_crewmates_own_tree_runs_alone_and_its_sibling_waits() {
    let _bin_lock = lock_agent_bin().await;
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("order");
    // Each task logs when it starts and ends (one line each, in one file), holds for a moment, and reports done.
    let script = format!(
        "CURL=/usr/bin/curl; echo \"start ${{ATLAS_PANE_KEY##*:}}\" >> {log}; /bin/sleep 1; echo \"end ${{ATLAS_PANE_KEY##*:}}\" >> {log}; {done}",
        log = log.display(),
        done = Hooks::new().done("ok").script()
    );
    r.engine("claude", &script);
    let hostd = tmp.path().join("hostd");
    let setup = r.setup();
    let client = super::fixture::daemon_with(&hostd, Some(setup.clone())).await;
    let url = super::clean_tree::remote(tmp.path());
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "A", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap();
    // Both tasks exist and the daemon dies while they run, with no worktree left for either.
    r.engine("claude", "/bin/sleep 600");
    let (a, b) = (
        send(&client, &id, "one").await,
        send(&client, &id, "two").await,
    );
    wait_task_state(&client, &id, &a, "running", atlas_core::scaling::HANG).await;
    wait_task_state(&client, &id, &b, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &hostd).await;
    for t in [&a, &b] {
        strand(&hostd, &id, t, |t| {
            running(t);
            t.restarts = 1;
            t.resumed = true;
        });
    }
    r.engine("claude", &script);
    let client = super::fixture::daemon_with(&hostd, Some(setup)).await;
    let mut finished = vec![];
    for t in [&a, &b] {
        finished.push(wait_task_state(&client, &id, t, "done", atlas_core::scaling::HANG).await);
    }
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 4, "{lines:?}");
    for pair in lines.chunks(2) {
        let (start, end) = (pair[0].strip_prefix("start "), pair[1].strip_prefix("end "));
        assert!(
            start.is_some() && start == end,
            "a task started beside another that was in the crewmate's own tree: {lines:?}"
        );
    }
    client.call("shutdown", json!({})).await.ok();
}

// #1004 (round 3, N4): a process a task leaves behind with `setsid` outlives its session. hostd's git at the end of the task, and the
// removal of its tree, ran while it could still write there. The helper is now asked to end every process of the task first (its
// cgroup), and a task that cannot be ended keeps its tree (and says so in the audit) instead of being cleaned up under a process.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_confined_task_is_ended_before_hostds_git_touches_its_tree_and_one_that_cannot_be_ended_keeps_its_tree()
 {
    let _bin_lock = lock_agent_bin().await;
    for ends in [true, false] {
        let r = crate::crew::spawn::testing::rig();
        let tmp = tempfile::tempdir().unwrap();
        // The task leaves a file, so the end of the task has work to do in its tree.
        r.engine(
            "claude",
            &format!(
                "CURL=/usr/bin/curl; echo left >> README.md; {}",
                Hooks::new().done("ok").script()
            ),
        );
        let hostd = tmp.path().join("hostd");
        let setup = r.setup();
        let client = super::fixture::daemon_with(&hostd, Some(setup.clone())).await;
        let url = super::clean_tree::remote(tmp.path());
        let v = client
            .call(
                "crewmate_create",
                json!({"name": "A", "role": "r", "agent": "claude", "approval": "auto",
                       "project": {"kind": "git", "url": url, "branch": "main"}}),
            )
            .await
            .unwrap();
        let id = v["id"].as_str().unwrap().to_string();
        client
            .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
            .await
            .unwrap();
        let asked = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<(String, bool)>::new()));
        let tasks_dir = setup.of(&id).unwrap().tasks();
        let tasks = tasks_dir.clone();
        let seen = asked.clone();
        crate::crew::runner::tree::set_test_end_task(Some(ends), move |task| {
            // Whether the tree is still there when the helper is asked: it is ended first.
            seen.lock()
                .push((task.to_string(), tasks.join(task).is_dir()));
        });
        let task = send(&client, &id, "one").await;
        wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
        let start = std::time::Instant::now();
        loop {
            let audit = client
                .call("crewmate_audit", json!({"id": id}))
                .await
                .unwrap();
            let kinds: Vec<&str> = audit["entries"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|e| e["kind"].as_str())
                .collect();
            let settled = if ends {
                kinds.contains(&"leftover_saved") && !tasks_dir.join(&task).exists()
            } else {
                kinds.contains(&"task_end_failed")
            };
            if settled {
                break;
            }
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "ends={ends}: {kinds:?}"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(
            *asked.lock(),
            vec![(task.clone(), true)],
            "the helper is asked once, with the tree still there"
        );
        if !ends {
            assert!(
                tasks_dir.join(&task).join("README.md").is_file(),
                "a task that could not be ended lost its tree"
            );
        }
        client.call("shutdown", json!({})).await.ok();
    }
}

// #1004 (round 3, N4): the crewmate's own tree is not confined, so a process its task leaves running (a `setsid` loop) could write in the
// trees of the confined tasks that come after it. Before the first confined task starts, the crewmate's processes are ended. A
// crewmate that only ever runs one task at a time (every task in its own tree) is not touched.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn the_crewmates_processes_are_ended_before_the_first_confined_task_that_follows_an_unconfined_one()
 {
    let _bin_lock = lock_agent_bin().await;
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let setup = r.setup();
    let client = super::fixture::daemon_with(&hostd, Some(setup.clone())).await;
    let url = super::clean_tree::remote(tmp.path());
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "A", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap();
    // Where a confined task may write: the crewmate's own state in its home (the rig's directory is under /tmp, which the helper
    // does not grant).
    let log = setup.of(&id).unwrap().home().join(".atlas/ports/order");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    let script = format!(
        "CURL=/usr/bin/curl; echo \"start ${{ATLAS_PANE_KEY##*:}}\" >> {log}; /bin/sleep 1; echo \"end ${{ATLAS_PANE_KEY##*:}}\" >> {log}; {done}",
        log = log.display(),
        done = Hooks::new().done("ok").script()
    );
    // The first task was started in the crewmate's own tree and is resumed there after a restart; the second is a fresh one.
    r.engine("claude", "/bin/sleep 600");
    let a = send(&client, &id, "one").await;
    wait_task_state(&client, &id, &a, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &hostd).await;
    strand(&hostd, &id, &a, |t| {
        running(t);
        t.restarts = 1;
        t.resumed = true;
    });
    r.engine("claude", &script);
    let reaped = log.clone();
    crate::crew::knowledge::taint::set_test_reap_during(move || {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&reaped)
            .unwrap();
        writeln!(f, "reap").unwrap();
    });
    let client = super::fixture::daemon_with(&hostd, Some(setup)).await;
    let b = send(&client, &id, "two").await;
    let mut finished = vec![];
    for t in [&a, &b] {
        finished.push(wait_task_state(&client, &id, t, "done", atlas_core::scaling::HANG).await);
    }
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let kinds: Vec<&str> = lines.iter().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(
        kinds,
        ["start", "end", "reap", "start", "end"],
        "the unconfined task ends, the crewmate's processes are ended, then the confined task starts: {lines:?} {finished:?}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// #1004 (round 3, N6): whether a task works in the crewmate's own tree (unconfined, alone) or in a worktree of its own (confined) is
// decided where the worker takes it from the queue. The owner lowering `concurrency` from 2 to 1 between that and the checkout
// made the tree be decided again with the new value: the second task then ran in the crewmate's own tree beside the first,
// unconfined, with a task running that could be planted in.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn lowering_concurrency_while_a_task_starts_does_not_move_it_to_the_crewmates_own_tree() {
    let _bin_lock = lock_agent_bin().await;
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let setup = r.setup();
    let client = super::fixture::daemon_with(&hostd, Some(setup.clone())).await;
    let url = super::clean_tree::remote(tmp.path());
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "A", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap();
    // Each task says where it works (a place a confined task may write) and stays a while, so the two overlap.
    let log = setup.of(&id).unwrap().home().join(".atlas/ports/where");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    r.engine(
        "claude",
        &format!(
            "CURL=/usr/bin/curl; echo \"${{ATLAS_PANE_KEY##*:}} $(pwd)\" >> {log}; /bin/sleep 3; {done}",
            log = log.display(),
            done = Hooks::new().done("ok").script()
        ),
    );
    // The owner lowers the limit as the second task is taken from the queue (after the decision, before its tree is made).
    let (dir, crewmate) = (hostd.clone(), id.clone());
    let popped = std::sync::atomic::AtomicUsize::new(0);
    crate::crew::runner::set_test_popped(move |_task| {
        if popped.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            CrewStore::new(&dir)
                .update_crewmate_limits(&crewmate, |l| l.concurrency = Some(1))
                .unwrap();
        }
    });
    let a = send(&client, &id, "one").await;
    wait_task_state(&client, &id, &a, "running", atlas_core::scaling::HANG).await;
    let b = send(&client, &id, "two").await;
    for t in [&a, &b] {
        wait_task_state(&client, &id, t, "done", atlas_core::scaling::HANG).await;
    }
    let lines: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    for t in [&a, &b] {
        let line = lines
            .iter()
            .find(|l| l.starts_with(&format!("{t} ")))
            .unwrap();
        assert!(
            line.ends_with(&format!("/tasks/{t}")),
            "task {t} did not work in a worktree of its own: {line}"
        );
    }
    client.call("shutdown", json!({})).await.ok();
}

// A restart is `shutdown` and the next daemon at once: the old one is still ending (its socket goes, then its pid
// file, and only then is its lock free), and a daemon started in that window finds "another hostd is running", ends,
// and leaves nobody to connect to. Eight restarts in a row, none with a pause for the old daemon to finish.
#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_started_right_after_a_shutdown_comes_up() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let mut client = daemon(&dir).await;
    for _ in 0..8 {
        client.call("shutdown", json!({})).await.ok();
        client = daemon(&dir).await;
        assert!(client.call("info", json!({})).await.is_ok());
    }
    client.call("shutdown", json!({})).await.ok();
}
