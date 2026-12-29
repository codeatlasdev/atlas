//! The orderings of a live hostd upgrade (#1124, #1125) that a review found: what the old hostd may still start after it ended
//! its turns, what the successor may start before it has recovered, and what each does with a task whose agent is running. In
//! one process: the handover steps are the ones `upgrade::hand_over` runs (`end_turns`, the successor's hold), driven by hand.

use std::path::Path;
use std::time::Duration;

use serde_json::json;

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, log_live_task,
    use_agent_bin, wait_task_state,
};
use crate::crew::runner::handoff;
use crate::crew::store::TaskState;

fn lines(p: &Path) -> usize {
    std::fs::read_to_string(p).map_or(0, |s| s.lines().count())
}

async fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !ok() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn engine_crewmate(client: &crate::HostClient, name: &str) -> String {
    client
        .call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn send(client: &crate::HostClient, id: &str, prompt: &str) -> String {
    client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": prompt, "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

// Incident (CI run 49153822021, #1202; 1 in 20 on a loaded Linux box): the agent runs from the spawn, and its first hook call
// can be served before the runner registers its session. An `upgrade` that took the sessions in that window handed over none:
// `handed_off: 0`, the pty's master closed with the old hostd and the agent died. The pause holds the runner between the
// spawn and the registration; the snapshot the handover takes must wait for it and so contain the running agent.
#[tokio::test(flavor = "multi_thread")]
async fn a_handover_taken_while_an_agent_is_spawning_still_moves_that_agent() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let started = tmp.path().join("started");
    let script = Hooks::new()
        .shell(&format!("touch {}", started.display()))
        .shell("exec sleep 600")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Spawning").await;
    crate::crew::runner::TEST_PAUSE_BEFORE_REGISTER.set(Some(Duration::from_millis(1500)));
    send(&client, &id, "go").await;
    wait_for("the agent to run", || started.exists()).await;
    assert!(
        hub.sessions.lock().is_empty(),
        "the pause did not hold the registration"
    );

    let to_hand = {
        let hub = hub.clone();
        tokio::spawn(async move { hub.sessions_to_hand().await.unwrap() })
            .await
            .unwrap()
    };
    assert_eq!(to_hand.len(), 1, "the agent that was starting was left out");
    assert!(to_hand[0].exited().is_none());
    crate::crew::runner::TEST_PAUSE_BEFORE_REGISTER.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Finding 1. The turn that ends frees its slot, and a task that waited for one wakes: it must not start a turn on a hostd that
// handed over (the exit would leave it running while the successor resumes the task).
#[tokio::test(flavor = "multi_thread")]
async fn a_task_waiting_for_a_slot_starts_no_turn_once_the_handover_ended_the_running_one() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (counts, ready) = (tmp.path().join("counts"), tmp.path().join("ready"));
    let script = format!(
        "echo x >> {c}\nif [ \"$(wc -l < {c} | tr -d ' ')\" = 1 ]; then touch {r}; exec sleep 600; fi\n\
         printf '{{\"type\":\"result\",\"session_id\":\"s\",\"result\":\"ran\",\"is_error\":false}}\\n'",
        c = counts.display(),
        r = ready.display()
    );
    let bin = fake_agent(tmp.path(), "claude-engine", &script);
    crate::crew::engine::set_test_engine_bin(Some(&bin.to_string_lossy()));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    hub.crew.agent_slots.set_limit(1);
    let (a, b) = (
        engine_crewmate(&client, "A").await,
        engine_crewmate(&client, "B").await,
    );
    send(&client, &a, "first").await;
    wait_for("the first turn", || ready.exists()).await;
    let waiting = send(&client, &b, "second").await;
    wait_for("the second task to wait for a slot", || {
        hub.crew
            .store
            .task(&b, &waiting)
            .is_some_and(|t| t.waiting_for.is_some())
    })
    .await;

    handoff::end_turns(&hub).await;

    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(lines(&counts), 1, "a turn started after the handover");
    assert!(hub.crew.turn_cancels.lock().is_empty());
    let t = hub.crew.store.task(&b, &waiting).unwrap();
    assert_ne!(t.state, TaskState::Running, "{t:?}");
    crate::crew::engine::set_test_engine_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Finding 2. The successor has not recovered yet: nothing may start a worker (it would take the tree of a task whose agent runs),
// a trigger does not fire, and a task that was sent meanwhile runs once, after recovery.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_starts_during_the_hold_and_a_task_sent_meanwhile_runs_once_after_it() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let starts = tmp.path().join("starts");
    let script = Hooks::new()
        .done("ran")
        .script_after(&format!("echo x >> {}", starts.display()));
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Held").await;
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "every-minute", "kind": {"type": "schedule", "cron": "* * * * *"},
                 "enabled": true, "prompt": "scheduled"}]}),
        )
        .await
        .unwrap();

    let (release, held) = tokio::sync::oneshot::channel();
    hub.crew.handoff.hold_recovery(held);
    handoff::recover_when_free(&hub);

    let task = send(&client, &id, "sent during the hold").await;
    let due = crate::crew::now_s() + 7200;
    crate::crew::triggers::tick_schedule(&hub, due);
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(lines(&starts), 0, "an agent started during the hold");
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, TaskState::Queued, "{t:?}");
    assert_eq!(
        hub.crew.store.read_tasks(&id, 50).len(),
        1,
        "a trigger fired during the hold"
    );

    release.send(()).unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "ran", "{done}");
    assert_eq!(lines(&starts), 1, "the task ran more than once");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// A hostd in `dir` with a crewmate whose task `t` is `running` in the store, its agent (`sleep`) alive in its pane with a hook
/// token handed over for it: what a successor has right after the handoff.
async fn handed_over_agent(
    tmp: &Path,
    token: &str,
) -> (
    crate::HostClient,
    std::sync::Arc<crate::server::Hub>,
    String,
    String,
    std::sync::Arc<crate::pty::Session>,
) {
    let dir = tmp.join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Kept").await;
    let task = log_live_task(&dir, &id, "t-kept");
    let pane = crate::crew::pane::key(&id, &task);
    let pty = client
        .call(
            "pty_create",
            json!({"cwd": tmp, "argv": ["sleep", "600"], "scope": {"pane_key": pane}}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    let hub = hub_of(&dir).await;
    let session = hub.sessions.lock().get(&pty).cloned().unwrap();
    let handed = json!([{"crewmate": id, "task": task, "token": token}]);
    hub.crew
        .task_hooks
        .restore(&hub.crew.store, &handed, 1, &[pane].into());
    (client, hub, id, task, session)
}

// Finding 2. A cancel that reaches the successor before its recovery has no runner to find: it is kept and applied after.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_during_the_hold_is_applied_after_recovery_and_ends_the_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, hub, id, task, agent) =
        handed_over_agent(tmp.path(), "handed-token-handed-token").await;
    let (release, held) = tokio::sync::oneshot::channel();
    hub.crew.handoff.hold_recovery(held);
    handoff::recover_when_free(&hub);

    client
        .call("crewmate_cancel", json!({"id": id, "task": task}))
        .await
        .expect("a cancel during the hold is taken, not refused");
    assert!(agent.exited().is_none(), "nothing ran the kill yet");
    // The store has the cancel at once: a successor that dies now does not resume the task.
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, TaskState::Cancelled, "{t:?}");
    release.send(()).unwrap();

    wait_for("the agent to be ended", || agent.exited().is_some()).await;
    wait_for("the task to be cancelled", || {
        hub.crew
            .store
            .task(&id, &task)
            .is_some_and(|t| t.state == TaskState::Cancelled)
    })
    .await;
    client.call("shutdown", json!({})).await.ok();
}

// Finding 3. The adopted agent is running: with every slot taken it takes one over the limit and its task never shows `queued`
// (its hook calls would be refused), so its `done` is served and the task finishes.
#[tokio::test(flavor = "multi_thread")]
async fn an_adopted_agent_takes_a_slot_over_the_limit_and_its_calls_are_served() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let token = "handed-token-handed-token";
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().sleep(30).done("other").script(),
    ));
    let (client, hub, id, task, agent) = handed_over_agent(tmp.path(), token).await;
    hub.crew.agent_slots.set_limit(1);
    // Another crewmate's agent holds the only slot.
    let other = create_crewmate(&client, "Other").await;
    let busy = send(&client, &other, "busy").await;
    wait_for("the other agent to run", || {
        hub.crew
            .store
            .task(&other, &busy)
            .is_some_and(|t| t.state == TaskState::Running)
    })
    .await;

    crate::crew::runner::recover(&hub);
    tokio::time::sleep(Duration::from_millis(800)).await;
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, TaskState::Running, "{t:?}");
    assert!(agent.exited().is_none());
    let status = super::task_hooks::post_with(
        &tmp.path().join("hostd"),
        token,
        "/hook/claude",
        json!({"pane_key": crate::crew::pane::key(&id, &task),
               "payload": {"event": "agent_end", "will_continue": false, "text": "served"}}),
    )
    .await;
    assert!(status < 300, "its call was refused: {status}");
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "served", "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Finding 5. A token handed over for an agent that is gone is not the resumed run's: that one gets a token of its own, and the old
// one is refused. A token that is not for a running task of a received pane (or is no plain name) is not taken at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_run_never_gets_the_handed_token_back_and_unvouched_tokens_are_not_taken() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("token");
    let script = Hooks::new()
        .shell(&format!(
            "printf %s \"$ATLAS_HOOK_TOKEN\" > {}",
            seen.display()
        ))
        .done("again")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Gone").await;
    let task = log_live_task(&dir, &id, "t-gone");
    let other = log_live_task(&dir, &id, "t-other");
    let old = "handed-token-handed-token";
    let panes: std::collections::HashSet<String> = [crate::crew::pane::key(&id, &task)].into();
    let handed = json!([
        {"crewmate": id, "task": task, "token": old},
        // Its pane did not arrive alive.
        {"crewmate": id, "task": other, "token": "other-token-other-token"},
        // Not a task of the store.
        {"crewmate": id, "task": "nope", "token": "nope-token-nope-token-x"},
        // Not path components.
        {"crewmate": id, "task": "../x", "token": "evil-token-evil-token-x"},
    ]);
    hub.crew
        .task_hooks
        .restore(&hub.crew.store, &handed, 1, &panes);
    assert!(hub.crew.task_hooks.resolve(old).is_some());
    for refused in [
        "other-token-other-token",
        "nope-token-nope-token-x",
        "evil-token-evil-token-x",
    ] {
        assert!(hub.crew.task_hooks.resolve(refused).is_none(), "{refused}");
    }

    // No agent of the task is alive: recovery resumes it.
    crate::crew::runner::recover(&hub);
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let new = std::fs::read_to_string(&seen).unwrap();
    assert!(new.len() >= 16 && new != old, "the resumed run got {new:?}");
    assert!(
        hub.crew.task_hooks.resolve(old).is_none(),
        "the handed token still opens routes"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Finding 6. A successor that rewrote the endpoint files and then failed leaves the old hostd's agents with a dead port: the old
// hostd writes them again when it takes the terminals back.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_handover_puts_the_endpoint_files_back() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Back").await;
    let token = hub.crew.task_hooks.issue(&id, "t1").unwrap();
    let port = *hub.agents.port.lock();
    let global = crate::paths::hook_endpoint(&dir);
    let global_before = std::fs::read_to_string(&global).unwrap();
    // What a successor did before it died: its own port in both.
    crate::crew::task_hooks::write_endpoint(&hub.crew.store, &id, "t1", 1, &token).unwrap();
    std::fs::write(&global, "ATLAS_HOOK_PORT=1\nATLAS_HOOK_TOKEN=successor\n").unwrap();

    // The successor's end of the handoff is closed: nothing confirms.
    let (old_side, successor) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(successor);
    assert!(crate::upgrade::hand_over(&hub, old_side).await.is_err());

    assert_eq!(std::fs::read_to_string(&global).unwrap(), global_before);
    let file = std::fs::read_to_string(crate::crew::task_hooks::endpoint_file(
        &hub.crew.store,
        &id,
        "t1",
    ))
    .unwrap();
    assert!(
        file.contains(&format!("ATLAS_HOOK_PORT={port}\n")) && file.contains(&token),
        "{file}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// Finding 7. The pane's stored status can be the `done` of an earlier run (a card answered, a second agent on the same pane): the
// adopted agent is not taken for finished by it.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_done_does_not_finish_the_adopted_agent() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Stale").await;
    let task = log_live_task(&dir, &id, "t-stale");
    let pane = crate::crew::pane::key(&id, &task);
    let hub = hub_of(&dir).await;
    let token = "handed-token-handed-token";
    // The first run's `done`, posted with the token of that run.
    hub.crew.task_hooks.restore(
        &hub.crew.store,
        &json!([{"crewmate": id, "task": task, "token": token}]),
        1,
        &[pane.clone()].into(),
    );
    let call = |text: &'static str| {
        let (dir, pane) = (dir.clone(), pane.clone());
        async move {
            super::task_hooks::post_with(
                &dir,
                token,
                "/hook/claude",
                json!({"pane_key": pane,
                       "payload": {"event": "agent_end", "will_continue": false, "text": text}}),
            )
            .await
        }
    };
    assert!(call("first run").await < 300);
    // Then the second agent starts, in the seconds after, and the upgrade lands before it says anything.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let pty = client
        .call(
            "pty_create",
            json!({"cwd": tmp.path(), "argv": ["sleep", "600"], "scope": {"pane_key": pane}}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    let session = hub.sessions.lock().get(&pty).cloned().unwrap();

    crate::crew::runner::recover(&hub);
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(session.exited().is_none(), "the old `done` ended the agent");
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, TaskState::Running, "{t:?}");

    assert!(call("second run").await < 300);
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "second run", "{done}");
    client.call("shutdown", json!({})).await.ok();
}

// Finding 8. Once the successor confirmed, the old hostd writes nothing the runner decides and answers no command that could.
#[tokio::test(flavor = "multi_thread")]
async fn a_hostd_that_handed_over_writes_nothing_and_refuses_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Old").await;

    handoff::end_turns(&hub).await;

    let mut t = crate::crew::store::Task::new("test", "late");
    t.state = TaskState::Running;
    hub.crew.store.append_task(&id, &t).unwrap();
    assert!(
        hub.crew.store.task(&id, &t.id).is_none(),
        "a write reached the store after the handover"
    );
    let err = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "x", "source": "test"}),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("handing over"), "{err}");
    assert!(client.call("info", json!({})).await.is_ok());
    client.call("shutdown", json!({})).await.ok();
}

// A cancel of a task the store holds as queued reaches the successor before its recovery too: taken, not refused, and recovery then
// leaves the task alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_of_a_queued_task_during_the_hold_is_taken() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Q").await;
    let task = super::fixture::log_task(&dir, &id, "t-queued");
    let (release, held) = tokio::sync::oneshot::channel();
    hub.crew.handoff.hold_recovery(held);
    handoff::recover_when_free(&hub);

    client
        .call("crewmate_cancel", json!({"id": id, "task": task}))
        .await
        .expect("a cancel of a queued task during the hold is taken");
    release.send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, TaskState::Cancelled, "{t:?}");
    assert_eq!(hub.crew.runners.queue_len(&id), 0);
    client.call("shutdown", json!({})).await.ok();
}

// A crewmate paused while recovery is held back: its agent is not kept (it would run with no worker, nobody to end it, until the
// crewmate is resumed). Recovery ends it and the task waits, as after a restart.
#[tokio::test(flavor = "multi_thread")]
async fn pausing_a_crewmate_during_the_hold_leaves_its_adopted_agent_ended_after_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, hub, id, task, agent) =
        handed_over_agent(tmp.path(), "handed-token-handed-token").await;
    let (release, held) = tokio::sync::oneshot::channel();
    hub.crew.handoff.hold_recovery(held);
    handoff::recover_when_free(&hub);

    client
        .call("crewmate_pause", json!({"id": id}))
        .await
        .expect("a pause during the hold is taken");
    release.send(()).unwrap();

    wait_for("the agent to be ended", || agent.exited().is_some()).await;
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, TaskState::Queued, "waits for the resume: {t:?}");
    assert!(
        hub.crew
            .task_hooks
            .resolve("handed-token-handed-token")
            .is_none()
    );
    client.call("shutdown", json!({})).await.ok();
}

// A task the old hostd finished after it sent its token: recovery does not adopt it, and the token is not left valid.
#[tokio::test(flavor = "multi_thread")]
async fn a_handed_token_of_a_task_that_ended_meanwhile_is_revoked_by_recovery() {
    let tmp = tempfile::tempdir().unwrap();
    let token = "handed-token-handed-token";
    let (client, hub, id, task, agent) = handed_over_agent(tmp.path(), token).await;
    let mut t = hub.crew.store.task(&id, &task).unwrap();
    t.state = TaskState::Done;
    hub.crew.store.append_task(&id, &t).unwrap();
    assert!(hub.crew.task_hooks.resolve(token).is_some());

    crate::crew::runner::recover(&hub);

    assert!(hub.crew.task_hooks.resolve(token).is_none());
    assert!(
        !crate::crew::task_hooks::endpoint_file(&hub.crew.store, &id, &task).exists(),
        "its endpoint file stays"
    );
    agent.kill().await;
    client.call("shutdown", json!({})).await.ok();
}

// The old hostd finishes a task `Ok` after the successor took over (its summary or gate was still running): nothing is recorded or
// announced, so the successor's resumed run is the only completion.
#[tokio::test(flavor = "multi_thread")]
async fn a_completion_after_the_handover_records_and_announces_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Late").await;
    let crewmate = hub.crew.store.load_crewmate(&id).unwrap();
    let mut task = crate::crew::store::Task::new("test", "go");
    task.state = TaskState::Running;
    hub.crew.store.append_task(&id, &task).unwrap();

    handoff::end_turns(&hub).await;
    crate::crew::runner::finish_task_for_test(
        &hub,
        &crewmate,
        &mut task,
        Ok("late".into()),
        vec![],
    );

    let audit = std::fs::read_to_string(hostd_audit(&dir, &id)).unwrap_or_default();
    assert!(
        !audit.contains("task_finished"),
        "the old hostd announced the end of the task: {audit}"
    );
    assert_ne!(task.state, TaskState::Done, "{task:?}");
    assert!(task.finished_at.is_none(), "{task:?}");
    let stored = hub.crew.store.task(&id, &task.id).unwrap();
    assert_eq!(stored.state, TaskState::Running, "{stored:?}");
}

fn hostd_audit(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join("crew").join(id).join("audit.jsonl")
}

// The environment an adopted agent was started with names the old hostd. What reads it instead of the endpoint file (the GitHub App
// git helper, the crew MCP server) follows the file, which the successor rewrote.
#[tokio::test(flavor = "multi_thread")]
async fn an_adopted_agents_git_helper_follows_the_endpoint_file_to_the_successor() {
    let tmp = tempfile::tempdir().unwrap();
    let token = "handed-token-handed-token";
    let (client, hub, id, task, agent) = handed_over_agent(tmp.path(), token).await;
    let pane = crate::crew::pane::key(&id, &task);
    // The successor's port.
    hub.crew.task_hooks.restore(
        &hub.crew.store,
        &json!([{"crewmate": id, "task": task, "token": token}]),
        4242,
        &[pane.clone()].into(),
    );
    let file = crate::crew::task_hooks::endpoint_file(&hub.crew.store, &id, &task);
    let env = |k: &str| match k {
        "ATLAS_HOOK_ENDPOINT" => Some(file.to_string_lossy().into_owned()),
        "ATLAS_HOOK_PORT" => Some("1".into()),
        "ATLAS_HOOK_TOKEN" => Some("old-token-old-token-old".into()),
        "ATLAS_PANE_KEY" => Some(pane.clone()),
        _ => None,
    };
    let e = crate::crew::github::app::helper::Endpoint::from_env(env).unwrap();
    assert_eq!((e.port, e.token.as_str()), (4242, token));
    agent.kill().await;
    client.call("shutdown", json!({})).await.ok();
}

// A headless turn's hook endpoint is its own environment, never a file: hostd may have inherited an `ATLAS_HOOK_ENDPOINT` (started
// from a terminal of Atlas Desktop) or the owner may have set one for the agent, and what reads the file before the environment (the
// crew MCP server, the git helper) would then use the global token and not the task's.
#[tokio::test(flavor = "multi_thread")]
async fn an_endpoint_file_named_in_the_environment_never_reaches_a_headless_turn() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("seen");
    let script = format!(
        "printf '%s|%s' \"$ATLAS_HOOK_ENDPOINT\" \"$ATLAS_HOOK_TOKEN\" > {}\n\
         printf '{{\"type\":\"result\",\"session_id\":\"s\",\"result\":\"ok\",\"is_error\":false}}\\n'",
        seen.display()
    );
    let bin = fake_agent(tmp.path(), "claude-engine", &script);
    crate::crew::engine::set_test_engine_bin(Some(&bin.to_string_lossy()));
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(dir.join("agent-env")).unwrap();
    std::fs::write(
        dir.join("agent-env/claude.env"),
        "ATLAS_HOOK_ENDPOINT=/somewhere/the/global/endpoint.env\n",
    )
    .unwrap();
    let client = daemon(&dir).await;
    let id = engine_crewmate(&client, "Env").await;
    let task = send(&client, &id, "go").await;
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    let seen = std::fs::read_to_string(&seen).unwrap();
    let (endpoint, token) = seen.split_once('|').unwrap();
    assert_eq!(endpoint, "", "the turn got an endpoint file: {seen}");
    assert!(token.len() >= 16, "{seen}");
    let global = std::fs::read_to_string(crate::paths::hook_endpoint(&dir)).unwrap();
    assert!(
        !global.contains(token),
        "the turn carries hostd's global token"
    );
    crate::crew::engine::set_test_engine_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A cancel lands between recovery's read of a running task and its write of the interruption (a successor serves clients while it
// holds recovery back): the task stays cancelled, and is not resumed.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_between_recoverys_read_and_its_write_is_not_resumed() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let starts = tmp.path().join("starts");
    let script = Hooks::new()
        .done("resumed")
        .script_after(&format!("echo x >> {}", starts.display()));
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Race").await;
    let task = log_live_task(&dir, &id, "t-race");
    // The cancel, as `cancel_with` records it, lands when recovery has read the task and not written it yet.
    let (d, c, t) = (dir.clone(), id.clone(), task.clone());
    *crate::crew::runner::TEST_BEFORE_INTERRUPT.lock() = Some(std::sync::Arc::new(move || {
        let store = crate::crew::store::CrewStore::new(&d);
        let mut cancelled = store.task(&c, &t).unwrap();
        cancelled.state = TaskState::Cancelled;
        store.append_task(&c, &cancelled).unwrap();
    }));

    crate::crew::runner::recover(&hub);
    *crate::crew::runner::TEST_BEFORE_INTERRUPT.lock() = None;

    tokio::time::sleep(Duration::from_millis(800)).await;
    let stored = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(stored.state, TaskState::Cancelled, "{stored:?}");
    assert_eq!(lines(&starts), 0, "the cancelled task was resumed");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The end of the hold lands while a cancel is being kept for it: the kill is applied exactly once, not lost between the two.
#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_kept_while_the_hold_ends_is_applied_exactly_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (client, hub, id, task, agent) =
        handed_over_agent(tmp.path(), "handed-token-handed-token").await;
    let (_release, held) = tokio::sync::oneshot::channel();
    hub.crew.handoff.hold_recovery(held);
    // The hold ends, on a thread of its own, while the cancel has seen the hold and not kept its kill yet; the cancel goes on
    // after a moment.
    let (h, rt) = (hub.clone(), tokio::runtime::Handle::current());
    *handoff::TEST_IN_DEFER.lock() = Some(std::sync::Arc::new(move || {
        let (h, rt) = (h.clone(), rt.clone());
        std::thread::spawn(move || {
            let _entered = rt.enter();
            handoff::end_hold(&h);
        });
        std::thread::sleep(Duration::from_millis(300));
    }));

    client
        .call("crewmate_cancel", json!({"id": id, "task": task}))
        .await
        .unwrap();
    *handoff::TEST_IN_DEFER.lock() = None;

    wait_for("the kept kill to be applied", || agent.exited().is_some()).await;
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, TaskState::Cancelled, "{t:?}");
    client.call("shutdown", json!({})).await.ok();
}

// A turn whose cancel fired before it started (a handover ended the turns while it was preparing) starts no process: the command is
// one that cannot start, so a spawn that was tried says so ("spawn failed") where a turn refused first says "cancelled".
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_cancelled_before_it_starts_runs_no_process() {
    let tmp = tempfile::tempdir().unwrap();
    let cmd =
        crate::crew::engine::launch::Cmd::new("/no/such/engine", &tmp.path().to_string_lossy());
    let cancel = crate::crew::engine::TurnCancel::new();
    cancel.fire();

    let out = crate::crew::engine::launch::output_lines(
        &crate::crew::engine::launch::Exec::local(),
        cmd,
        &cancel,
        "fake",
        None,
    )
    .await;

    assert_eq!(out.err().as_deref(), Some("fake: cancelled"));
}

// Recovery reads a new task in the store before the one that made it has queued it, and both queue it: it runs once.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_queued_by_recovery_and_by_its_maker_runs_once() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let starts = tmp.path().join("starts");
    let script = Hooks::new()
        .done("ok")
        .script_after(&format!("echo x >> {}", starts.display()));
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Twice").await;
    let crewmate = hub.crew.store.load_crewmate(&id).unwrap();
    let task = crate::crew::store::Task::new("test", "do it");
    hub.crew.handoff.begin_hold();
    hub.crew.store.append_task(&id, &task).unwrap();

    crate::crew::runner::recover(&hub);
    crate::crew::runner::enqueue(&hub, &hub.crew.store, &crewmate, task.clone());
    handoff::end_hold(&hub);

    wait_task_state(&client, &id, &task.id, "done", atlas_core::scaling::HANG).await;
    while !hub.crew.runners.running_tasks(&id).is_empty() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(lines(&starts), 1, "the task ran more than once");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The same, and the maker comes only after the task ran: Telegram stores the task, waits for its "queued" reply to be sent
// and queues it then (1 in 12 under load, seen on a gate run). It ran twice, the second time on the first's conversation.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_recovery_ran_before_its_maker_queued_it_runs_once() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let starts = tmp.path().join("starts");
    let script = Hooks::new()
        .done("ok")
        .script_after(&format!("echo $ATLAS_PANE_KEY >> {}", starts.display()));
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Late").await;
    let crewmate = hub.crew.store.load_crewmate(&id).unwrap();
    let task = crate::crew::store::Task::new("test", "do it");
    hub.crew.handoff.begin_hold();
    hub.crew.store.append_task(&id, &task).unwrap();
    crate::crew::runner::recover(&hub);
    handoff::end_hold(&hub);
    wait_task_state(&client, &id, &task.id, "done", atlas_core::scaling::HANG).await;

    crate::crew::runner::enqueue(&hub, &hub.crew.store, &crewmate, task.clone());
    // Behind it in the queue: when this one is done, the first has had its turn.
    let next = send(&client, &id, "and this").await;
    wait_task_state(&client, &id, &next, "done", atlas_core::scaling::HANG).await;

    let ran = std::fs::read_to_string(&starts).unwrap();
    assert_eq!(ran.matches(&task.id).count(), 1, "{ran}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
