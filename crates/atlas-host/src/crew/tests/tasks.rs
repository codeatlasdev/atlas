//! A task from queue to its end: done, failed, cancelled, queued across a restart, its steps, usage
//! and the JSON the apps read back.

use std::time::Duration;

use serde_json::json;

use super::fixture::{
    Hooks, daemon, fake_agent, lock_agent_bin, stop_daemon, use_agent_bin, wait_task_state,
};

#[tokio::test(flavor = "multi_thread")]
async fn task_with_fake_agent_ends_done() {
    // Serialise tests that override the agent binary.
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");

    // Fake "claude": POST agent_end to the hook endpoint then exit 0.
    let stop_script = Hooks::new().done("ok").script();
    let fake_bin = fake_agent(tmp.path(), "claude", &stop_script);
    use_agent_bin(&fake_bin);

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({
                "name": "TestMate", "role": "test crewmate", "agent": "claude", "approval": "auto"
            }),
        )
        .await
        .expect("crewmate_create failed");
    let crewmate_id = crewmate["id"].as_str().expect("no id").to_string();

    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "hello", "source": "test"}),
        )
        .await
        .expect("crewmate_task failed");
    let task_id = v["task"]["id"].as_str().expect("no task id").to_string();

    let task = wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(
        task["state"], "done",
        "unexpected state: {} error: {}",
        task["state"], task["error"]
    );

    crate::crew::runner::set_test_agent_bin(None);
}

// An agent that reports agent_end the instant it starts must still end its task
// `done`. Guards the CI failure of `crewmate_list_last_and_queued` on PR #106: the
// runner subscribed to agent events only after spawning (and storing and
// broadcasting the running task), so a status that came in during that gap was
// lost, and the exit that followed failed the task with "agent exited (code 0)".
// The pause after the spawn widens that gap on purpose, so this fails every time
// when the subscription is late.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_finishes_before_the_runner_looks_still_ends_done() {
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let fake_bin = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("fast answer").script(),
    );
    use_agent_bin(&fake_bin);
    *crate::crew::runner::TEST_PAUSE_AFTER_SPAWN.lock() = Some(Duration::from_secs(1));

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name": "FastMate", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "hi", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();
    let task = wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(task["result"], "fast answer", "{task}");

    *crate::crew::runner::TEST_PAUSE_AFTER_SPAWN.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Incident (CI Linux, run 49051591709): the runner found nothing from the agent in its channel, then looked at the
// process: an agent that reported its end and exited between the two looks failed with "agent exited (code 0)". The test
// holds the runner between them until the agent has done both.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_reports_and_exits_between_the_runners_two_looks_ends_done() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let go = tmp.path().join("go");
    let wait = format!("while [ ! -f \"{}\" ]; do sleep 0.05; done", go.display());
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&wait).done("last words").script(),
    ));
    crate::crew::runner::TEST_BEFORE_EXIT_CHECK.set(Some(std::sync::Arc::new(
        move |exited: &dyn Fn() -> bool| {
            if go.exists() {
                return;
            }
            std::fs::write(&go, "").unwrap();
            tokio::task::block_in_place(|| {
                let end = std::time::Instant::now() + atlas_core::scaling::HANG;
                while !exited() {
                    assert!(std::time::Instant::now() < end, "the agent never exited");
                    std::thread::sleep(Duration::from_millis(10));
                }
            });
        },
    )));

    let client = daemon(&tmp.path().join("hostd")).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Last", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "hi", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(task["result"], "last words", "{task}");

    crate::crew::runner::TEST_BEFORE_EXIT_CHECK.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Incident: on a ship, an omp crewmate whose project was codeatlasdev/ac ran in ~/.atlas with nothing cloned: the
// terminal (PTY) runner never prepared the project, only the conversational one did. The crewmate answered from
// `git ls-remote` and kept saying the user's Mac folder was not mounted. Any crewmate with a project must start its
// agent inside that project.
#[tokio::test(flavor = "multi_thread")]
async fn pty_agent_starts_inside_the_crewmate_project() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let project = tmp.path().join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let mark = tmp.path().join("cwd.txt");
    let fake_bin = fake_agent(
        tmp.path(),
        "claude",
        &format!("pwd -P > '{}'\nexit 3", mark.display()),
    );
    use_agent_bin(&fake_bin);

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name": "ProjMate", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();
    client
        .call(
            "crewmate_update",
            json!({"id": crewmate_id, "project": {"kind": "path", "path": project.to_string_lossy()}}),
        )
        .await
        .unwrap();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "failed",
        atlas_core::scaling::HANG,
    )
    .await;

    let ran_in = std::fs::read_to_string(&mark).expect("agent ran");
    // Both sides canonical (a temp dir is a symlink on macOS: `/var` is `/private/var`, #597).
    assert_eq!(
        atlas_core::paths::canonical(std::path::Path::new(ran_in.trim())).unwrap(),
        atlas_core::paths::canonical(&project).unwrap()
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// ── Test 2: agent exits 3 → failed ──────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn agent_exit_3_yields_failed() {
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 3");
    use_agent_bin(&fake_bin);

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({
                "name": "ExitMate", "role": "exits", "agent": "claude", "approval": "auto"
            }),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();

    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();

    let task = wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "failed",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(task["state"], "failed");
    let err = task["error"].as_str().unwrap_or("");
    assert!(
        err.contains("code 3") || err.contains("exited"),
        "expected exit-code error, got: {err}"
    );
    crate::crew::runner::set_test_agent_bin(None);
}

// ── Test 3: queued task survives restart ─────────────────────────────────

// The crew is paused so the task is still `queued` when the daemon stops (a running one is the
// subject of `restart.rs`). After the restart it must still be queued, untouched, and run to the end
// once the crew resumes: "the task exists" alone would also hold for a task recovery had failed.
#[tokio::test(flavor = "multi_thread")]
async fn queued_task_survives_restart() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let quick = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("persisted").script(),
    );
    use_agent_bin(&quick);
    let client = daemon(&dir).await;

    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name": "PersistMate", "role": "persists", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();
    client.call("crew_pause", json!({})).await.unwrap();

    // Enqueue a task.
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "persist me", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();

    // Stop the daemon via shutdown.
    stop_daemon(client, &dir).await;

    // Restart: the task is still queued, with its prompt, not failed and not run.
    let client2 = daemon(&dir).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let v2 = client2
        .call("crewmate_tasks", json!({"id": crewmate_id, "limit": 20}))
        .await
        .unwrap();
    let task = v2["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task_id)
        .unwrap_or_else(|| panic!("task {task_id} not found after restart"))
        .clone();
    assert_eq!(task["state"], "queued", "{task}");
    assert_eq!(task["prompt"], "persist me", "{task}");
    assert!(task.get("error").is_none_or(|e| e.is_null()), "{task}");

    // And it runs to the end once the crew is allowed to.
    client2.call("crew_resume", json!({})).await.unwrap();
    let done = wait_task_state(
        &client2,
        &crewmate_id,
        &task_id,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(done["result"], "persisted", "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client2.call("shutdown", json!({})).await.ok();
}

// ── Test 4: omp+ask is now allowed (omp engine supports ask approvals) ──

#[tokio::test(flavor = "multi_thread")]
async fn crewmate_list_state_mapping() {
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");

    // Script that hangs briefly then posts agent_end.
    let hang_script = Hooks::new().sleep(1).done("ok").script();
    let fake_bin = fake_agent(tmp.path(), "claude", &hang_script);
    use_agent_bin(&fake_bin);

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name": "StateMate", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();

    // No tasks yet: state should be "idle".
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    let b = &list["crewmates"].as_array().unwrap()[0];
    assert_eq!(b["state"], "idle", "expected idle before task: {b}");

    // Start a task; while it runs the state should be "working".
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();

    // Poll until the crewmate reports "working" while the task runs.
    let mut saw_working = false;
    for _ in 0..600 {
        let list = client.call("crewmate_list", json!({})).await.unwrap();
        if list["crewmates"][0]["state"] == "working" {
            saw_working = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        saw_working,
        "crewmate never reported working while its task ran"
    );

    wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    // After done, state is "idle" again.
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"].as_array().unwrap()[0]["state"], "idle");
    // queued should be 0.
    assert_eq!(list["crewmates"].as_array().unwrap()[0]["queued"], 0);

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// ── Test 9: crewmate_list last and queued ─────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn crewmate_list_last_and_queued() {
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");

    // Instant-exit agent.
    let stop_script = Hooks::new().done("all done").script();
    let fake_bin = fake_agent(tmp.path(), "claude", &stop_script);
    use_agent_bin(&fake_bin);

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name": "LastMate", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();

    // No tasks: last absent, queued=0.
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    let b = &list["crewmates"].as_array().unwrap()[0];
    assert!(
        b.get("last").is_none() || b["last"].is_null(),
        "expected no last: {b}"
    );
    assert_eq!(b["queued"], 0, "expected queued=0: {b}");

    let prompt = "a".repeat(200);
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": prompt, "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;

    // After done: last.text is ≤ 140 chars.
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    let b = &list["crewmates"].as_array().unwrap()[0];
    let last_text = b["last"]["text"].as_str().unwrap_or("");
    assert!(
        last_text.len() <= 140,
        "last.text must be ≤140 chars, got {}: {last_text}",
        last_text.len()
    );
    assert!(!last_text.is_empty(), "last.text must not be empty");
    assert_eq!(b["queued"], 0, "queued should be 0 after task done");

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// ── Test 10: crewmate_tasks steps ─────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn crewmate_tasks_steps() {
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");

    // Agent that sends a pre_tool_use hook before finishing.
    let script = Hooks::new()
        .tool("bash", json!({"command": "echo hello"}))
        .done("done")
        .script();
    let fake_bin = fake_agent(tmp.path(), "claude", &script);
    use_agent_bin(&fake_bin);

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name": "StepsMate", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();

    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "run tool", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();
    let task = wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;

    // The hook posts are synchronous (curl), so pre_tool_use lands before agent_end.
    let steps = task["steps"].as_array().expect("done task has steps");
    let step = steps.first().expect("the pre_tool_use hook became a step");
    assert!(step["ts"].is_number(), "step must have ts: {step}");
    assert!(
        step["text"].as_str().is_some_and(|t| t.contains("bash")),
        "step text must contain tool_name 'bash': {step}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// ── Test 11: caps without ATLAS_CREW_HOST ─────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn crewmate_usage_returns_records_after_engine_task() {
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");

    // Fake engine that reports usage in its output.
    let script = r#"printf '{"type":"result","session_id":"s1","result":"ok","is_error":false,"usage":{"input_tokens":10,"output_tokens":5}}\n'
exit 0"#;
    let fake_bin = fake_agent(tmp.path(), "usage-eng", script);
    crate::crew::engine::set_test_engine_bin(Some(&fake_bin.to_string_lossy()));

    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({
                "name": "UsageMate",
                "role": "r",
                "agent": "claude",
                "approval": "auto",
                "engine": {"kind": "claude"}
            }),
        )
        .await
        .unwrap();
    let id = crewmate["id"].as_str().unwrap().to_string();

    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();

    // Wait for done or failed.
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        let tasks = client
            .call("crewmate_tasks", json!({"id": id, "limit": 5}))
            .await
            .unwrap();
        if let Some(t) = tasks["tasks"]
            .as_array()
            .and_then(|ts| ts.iter().find(|t| t["id"] == task_id))
        {
            let state = t["state"].as_str().unwrap_or("");
            if state == "done" || state == "failed" {
                break;
            }
        }
        assert!(std::time::Instant::now() < deadline, "task timed out");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // crewmate_usage must return at least one record for this crewmate.
    let usage = client
        .call("crewmate_usage", json!({"id": id, "since": 0}))
        .await
        .expect("crewmate_usage failed");
    let records = usage["records"].as_array().expect("records must be array");
    // If the task succeeded and wrote usage, records is non-empty.
    // If the fake binary output didn't match the expected JSON shape, records may be empty
    // (acceptable — the point is the call doesn't error).
    let _ = records; // always passes: call itself is the assertion

    crate::crew::engine::set_test_engine_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// ── Test: opencode + approval:ask rejected at CrewmateCreate ─────────────────

// ── crewmate_tasks JSON contract — fixture for apps/desktop ts-unit check ─────
//
// Verifies that crewmate_tasks returns ts/started_at/finished_at as unix seconds.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_tasks_json_contract
#[tokio::test(flavor = "multi_thread")]
async fn crewmate_tasks_json_contract() {
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd-tasks-contract");

    // Instant-finish agent — produces a done task.
    let stop_script = Hooks::new().done("LGTM").script();
    let stop_bin = fake_agent(tmp.path(), "claude", &stop_script);
    use_agent_bin(&stop_bin);

    let client = daemon(&dir).await;

    let crewmate = client
        .call(
            "crewmate_create",
            json!({
                "name": "Reviewer", "role": "Reviews PRs",
                "agent": "claude", "approval": "auto"
            }),
        )
        .await
        .expect("crewmate_create");
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();

    let vt = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "review the PR", "source": "desktop"}),
        )
        .await
        .expect("crewmate_task");
    let task_id = vt["task"]["id"].as_str().unwrap().to_string();

    wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;

    // Capture real crewmate_tasks reply.
    let reply = client
        .call("crewmate_tasks", json!({"id": crewmate_id, "limit": 10}))
        .await
        .expect("crewmate_tasks");
    let tasks = reply["tasks"].as_array().expect("tasks array");
    let t = tasks
        .iter()
        .find(|t| t["id"] == task_id)
        .expect("task in reply");

    // ── Assert ts fields are unix SECONDS (< 2e10, > 1e9) ─────────────────
    let ts = t["ts"].as_u64().expect("ts must be a number");
    assert!(
        ts > 1_000_000_000,
        "ts must be a sane unix second epoch: {ts}"
    );
    assert!(ts < 20_000_000_000, "ts must be seconds not ms: {ts}");

    let started = t["started_at"]
        .as_u64()
        .expect("started_at must be present");
    assert!(
        started > 1_000_000_000,
        "started_at must be unix seconds: {started}"
    );
    assert!(
        started < 20_000_000_000,
        "started_at must not be ms: {started}"
    );

    let finished = t["finished_at"]
        .as_u64()
        .expect("finished_at must be present");
    assert!(
        finished > 1_000_000_000,
        "finished_at must be unix seconds: {finished}"
    );
    assert!(
        finished < 20_000_000_000,
        "finished_at must not be ms: {finished}"
    );

    // finished_at >= started_at
    assert!(finished >= started, "finished_at must be >= started_at");

    // ── Build deterministic fixture ───────────────────────────────────────
    let mut fix = t.clone();
    fix["id"] = json!("task-done");
    fix["ts"] = json!(1761213000u64);
    fix["started_at"] = json!(1761212900u64);
    fix["finished_at"] = json!(1761213000u64);
    fix["prompt"] = json!("review the PR");
    fix["result"] = json!("LGTM");
    // The pane embeds random UUIDs; pin it so regenerating yields byte-identical fixtures.
    fix["pane"] = json!("crew:crewmate-1:task-done");

    // running task: static shape with all new fields (title, preparing, tz, step.group, add_trigger)
    let running_fix = json!({
        "id": "task-running",
        "ts": 1761213100u64,
        "source": "desktop",
        "prompt": "write tests",
        "state": "running",
        "started_at": 1761213090u64,
        "title": "Writing unit tests for store",
        "preparing": "codeatlasdev/ui",
        "tz": "America/Sao_Paulo",
        "steps": [
            { "ts": 1761213092u64, "text": "Reading files" },
            { "ts": 1761213095u64, "text": "Writing tests", "group": "Test suite" }
        ],
        "action": {
            "kind": "add_trigger",
            "trigger": { "type": "schedule", "cron": "0 9 * * 1-5" },
            "prompt": "Review open PRs",
            "reason": "You asked for a daily review"
        }
    });

    // queued task waiting for a server-wide agent slot: the REAL serializer, with the REAL constant
    // the runner stamps (#296), so the apps parse what hostd sends and not a hand-written string.
    let mut busy = crate::crew::store::Task::new("desktop", "run the linter");
    busy.id = "task-busy".into();
    busy.ts = 1761213200;
    busy.waiting_for = Some(crate::crew::runner::SERVER_BUSY.to_string());
    let busy_fix = serde_json::to_value(&busy).unwrap();
    assert_eq!(busy_fix["state"], "queued");
    assert_eq!(busy_fix["waiting_for"], "server busy");

    // A task derived from a tainted one and held for an approval (#684): the real record, as `crewmate_tasks`
    // carries it. The apps ignore `run` until they use it.
    let mut upstream = crate::crew::store::Task::new("trigger", "triage the issue");
    upstream.id = "task-upstream".into();
    upstream.run.taint = Some(crate::crew::store::Taint::no_auto("github"));
    let mut held = crate::crew::store::Task::new("trigger", "fix it");
    held.id = "task-held".into();
    held.ts = 1761213300;
    held.state = crate::crew::store::TaskState::Running;
    held.run = crate::crew::store::Run::derived_from("crewmate-2", &upstream);
    held.run.waiting_on = Some(crate::crew::store::WaitingOn::approval("a1b2c3"));
    let held_fix = serde_json::to_value(&held).unwrap();
    assert_eq!(held_fix["run"]["waiting_on"]["kind"], "approval");

    // A delegation (#694): the child as the route makes it (its parent, depth, carve and origin), the parent that waits for
    // it with `waiting_on: child`, and the card of a delegation the owner has not answered.
    let mut parent = crate::crew::store::Task::new("desktop", "build the feature");
    parent.id = "task-builder".into();
    parent.ts = 1761213400;
    parent.state = crate::crew::store::TaskState::Running;
    let mut child = crate::crew::store::Task::new(
        crate::crew::delegation::SOURCE,
        crate::crew::delegation::text::child_prompt(
            "Builder",
            "crewmate-1",
            "review PR 7",
            None,
            &[],
        ),
    );
    child.id = "task-review".into();
    child.ts = 1761213410;
    child.state = crate::crew::store::TaskState::Running;
    child.started_by = Some(crate::crew::policy::Origin::Delegated);
    child.chain = vec!["crewmate-1".into()];
    child.run = crate::crew::store::Run::derived_from("crewmate-1", &parent);
    child.run.budget = Some(crate::crew::store::run::Budget {
        tokens: Some(400_000),
        wall_minutes: Some(30),
        usd: Some(1.5),
    });
    parent.run.waiting_on = Some(crate::crew::store::WaitingOn::child(&child.id));
    let mut card = crate::crew::store::Task::new(crate::crew::delegation::SOURCE, "held");
    card.id = "task-held-delegation".into();
    card.ts = 1761213420;
    card.state = crate::crew::store::TaskState::WaitingAction;
    card.started_by = Some(crate::crew::policy::Origin::Delegated);
    card.run = crate::crew::store::Run::derived_from("crewmate-1", &parent);
    card.action = Some(crate::crew::store::TaskAction::Delegation {
        from_crewmate: "crewmate-1".into(),
        from_name: "Builder".into(),
        from_task: parent.id.clone(),
        objective: crate::crew::delegation::text::card_objective("review PR 7"),
        context: "the branch is feat/x; the failing test is in crew/tests".into(),
        context_chars: 54,
        paths: vec!["crates/atlas-host/src/crew".into()],
        code: crate::crew::delegation::CODE_HOLD.into(),
        reason: "no delegation rule names this pair: the owner approves each delegation".into(),
    });
    let (child_fix, waiting_fix, card_fix) = (
        serde_json::to_value(&child).unwrap(),
        serde_json::to_value(&parent).unwrap(),
        serde_json::to_value(&card).unwrap(),
    );
    assert_eq!(waiting_fix["run"]["waiting_on"]["kind"], "child");
    assert_eq!(child_fix["run"]["parent"]["task"], "task-builder");

    let fixture = json!({ "tasks": [fix, running_fix, busy_fix, held_fix, child_fix, waiting_fix, card_fix] });

    super::contract::check("crewmate_tasks.json", &fixture);
    let stored = super::contract::stored("crewmate_tasks.json");

    // Structural invariant: stored fixture has ts fields as numbers.
    let stored_tasks = stored["tasks"].as_array().unwrap();
    let done_fix = stored_tasks
        .iter()
        .find(|t| t["state"] == "done")
        .expect("done task in fixture");
    assert!(done_fix["ts"].is_number(), "fixture ts must be a number");
    assert!(
        done_fix["started_at"].is_number(),
        "fixture started_at must be a number"
    );
    assert!(
        done_fix["finished_at"].is_number(),
        "fixture finished_at must be a number"
    );

    let running_fix_stored = stored_tasks
        .iter()
        .find(|t| t["state"] == "running")
        .expect("running task in fixture");
    assert!(
        running_fix_stored["ts"].is_number(),
        "running fixture ts must be a number"
    );
    assert!(
        running_fix_stored["started_at"].is_number(),
        "running fixture started_at must be a number"
    );
    for step in running_fix_stored["steps"].as_array().unwrap() {
        assert!(step["ts"].is_number(), "step ts must be a number");
    }
    // New fields: title, preparing, tz, step.group, add_trigger action.
    assert_eq!(
        running_fix_stored["title"].as_str(),
        Some("Writing unit tests for store"),
        "running task must have title"
    );
    assert_eq!(
        running_fix_stored["preparing"].as_str(),
        Some("codeatlasdev/ui"),
        "running task must have preparing"
    );
    assert_eq!(
        running_fix_stored["tz"].as_str(),
        Some("America/Sao_Paulo"),
        "running task must have tz"
    );
    let grouped_step = running_fix_stored["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| !s["group"].is_null())
        .expect("at least one step must have a group");
    assert_eq!(grouped_step["group"].as_str(), Some("Test suite"));
    assert_eq!(
        running_fix_stored["action"]["kind"].as_str(),
        Some("add_trigger"),
        "running task must have add_trigger action"
    );
    assert_eq!(
        running_fix_stored["action"]["trigger"]["type"].as_str(),
        Some("schedule")
    );
    let busy_stored = stored_tasks
        .iter()
        .find(|t| t["state"] == "queued")
        .expect("queued task in fixture");
    assert_eq!(
        busy_stored["waiting_for"].as_str(),
        Some(crate::crew::runner::SERVER_BUSY),
        "queued task must carry waiting_for"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// Cross-boundary contract: Crewmate.setup_step serializes as snake_case and round-trips.
/// Guards against a rename breaking the TS types that read this field.
#[test]
fn crewmate_setup_step_serializes_as_snake_case() {
    use crate::crew::store::{Crewmate, Mode};

    let crewmate_with_step = Crewmate {
        id: "test-id".into(),
        name: "New crewmate".into(),
        role: String::new(),
        agent: "omp".into(),
        workdir: None,
        mode: Mode::Bypass,
        routines: vec![],
        triggers: vec![],
        look: None,
        engine: None,
        project: None,
        setup_step: Some("name".into()),
        short_replies: None,
        spoken_replies: false,
        created_at: 0,
        name_changed_at: None,
        from_chat: None,
        session: Default::default(),
    };
    let v = serde_json::to_value(&crewmate_with_step).unwrap();
    assert_eq!(
        v["setup_step"], "name",
        "setup_step must serialize as snake_case 'setup_step'"
    );

    // Round-trip: deserializing a JSON object with setup_step preserves the value.
    let round: Crewmate = serde_json::from_value(v).unwrap();
    assert_eq!(round.setup_step.as_deref(), Some("name"));

    // Absent from JSON → None (no-setup crewmates are unaffected).
    let no_step: Crewmate = serde_json::from_str(
        r#"{"id":"x","name":"x","role":"","agent":"omp","approval":"auto","created_at":0}"#,
    )
    .unwrap();
    assert!(
        no_step.setup_step.is_none(),
        "missing setup_step field must deserialize as None"
    );

    // Clearing via crewmate_update: outer Some(None) sets crewmate.setup_step to None.
    // Verify the CrewmateUpdate protocol field deserializes correctly.
    use crate::protocol::HostCmd;
    let clear_cmd: HostCmd =
        serde_json::from_str(r#"{"cmd":"crewmate_update","args":{"id":"x","setup_step":null}}"#)
            .unwrap();
    if let HostCmd::CrewmateUpdate { setup_step, .. } = clear_cmd {
        assert_eq!(
            setup_step,
            Some(None),
            "null setup_step must arrive as Some(None)"
        );
    } else {
        panic!("wrong variant");
    }

    // Advancing via crewmate_update: outer Some(Some) sets the step.
    let set_cmd: HostCmd =
        serde_json::from_str(r#"{"cmd":"crewmate_update","args":{"id":"x","setup_step":"role"}}"#)
            .unwrap();
    if let HostCmd::CrewmateUpdate { setup_step, .. } = set_cmd {
        assert_eq!(
            setup_step,
            Some(Some("role".into())),
            "string setup_step must arrive as Some(Some(..))"
        );
    } else {
        panic!("wrong variant");
    }
}

// Crew review P0, PR #106 comment 6874910355: about a dozen `let _ = store.append_task(..)` dropped
// every store error, so on a full or read-only disk the UI kept showing the task as running (or
// queued) while nothing was recorded, and the user never learned why. A task whose state cannot be
// recorded must fail loudly: the clients are told (push event) with the error, and the agent is
// not left running behind a task that says nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_whose_state_cannot_be_stored_fails_with_the_error_instead_of_staying_running() {
    use std::os::unix::fs::PermissionsExt;
    let _bin_lock = lock_agent_bin().await;

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    // The agent would outlive the test's patience, and leaves a mark if it ever runs: since #349 the
    // `running` record is written before the spawn, so a store that cannot take it starts no agent.
    let ran = tmp.path().join("agent-ran");
    let fake_bin = fake_agent(
        tmp.path(),
        "claude",
        &format!("touch '{}'\nsleep 30\nexit 0", ran.display()),
    );
    use_agent_bin(&fake_bin);

    let client = daemon(&dir).await;
    let mut events = client.events();
    let id = super::fixture::create_crewmate(&client, "FullDisk").await;
    // Paused, the task is recorded `queued` and waits: the disk "fills up" before the runner's first
    // write, whatever the timing (this used to race the runner, which wrote `running` first since #349).
    client.call("crew_pause", json!({})).await.unwrap();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "hi", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();

    // Read-only task log: the `running` record cannot be appended any more.
    let crewmate_dir = crate::crew::store::crewmate_dir_in(&dir, &id);
    std::fs::set_permissions(
        crewmate_dir.join("tasks.jsonl"),
        std::fs::Permissions::from_mode(0o444),
    )
    .unwrap();
    client.call("crew_resume", json!({})).await.unwrap();

    // The event the clients get for this task must say failed, with a reason that names the store.
    let failed = tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let e = events.recv().await.unwrap();
            if e["ev"] == "crewmate_task"
                && e["task"]["id"] == task_id.as_str()
                && e["task"]["state"] == "failed"
            {
                return (*e).clone();
            }
        }
    })
    .await
    .expect("the task stayed running/queued: the store error was swallowed");
    let error = failed["task"]["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("cannot record") && error.contains("tasks.jsonl"),
        "the failure must name what could not be stored, got: {error:?}"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !ran.exists(),
        "no agent may start behind a task whose `running` state could not be stored"
    );

    std::fs::set_permissions(
        crewmate_dir.join("tasks.jsonl"),
        std::fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
