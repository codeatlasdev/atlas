//! A live hostd upgrade and a crewmate that is its own Linux user (#1124, #1125), through a real spawn helper (`spawn::testing`,
//! the current user standing in for `atlas-cm-*`): what the old hostd ends and what recovery does with the agent it finds.

use std::time::Duration;

use serde_json::json;

use super::fixture::{daemon_with, hub_of, log_live_task};
use super::isolation::{create, slug_dir};
use crate::crew::spawn::testing::rig;

const PATH: &str = "PATH=/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin:$PATH";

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

// #1125, helper-run. The turn of an isolated crewmate's engine runs as its own user, started by the spawn helper: the old
// hostd's exit would leave it there. Handing over ends its process group through the turn's cancel handle, audits it, and the
// task is not recorded as ended (the successor resumes it).
#[tokio::test(flavor = "multi_thread")]
async fn handing_over_ends_a_helper_run_engine_turn_without_failing_its_task() {
    let _bin = super::fixture::lock_agent_bin().await;
    crate::crew::engine::set_test_engine_bin(None);
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let (ready, pid) = (tmp.path().join("ready"), tmp.path().join("pid"));
    // `exec`: the process the helper started is the one that sleeps.
    r.engine(
        "claude",
        &format!(
            "{PATH}\necho $$ > {}\ntouch {}\nexec sleep 600",
            pid.display(),
            ready.display()
        ),
    );
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Iso", "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for("the turn to run", || ready.exists()).await;
    let pid = std::fs::read_to_string(&pid).unwrap().trim().to_string();
    assert!(super::durable_approvals::alive(&pid));

    let hub = hub_of(&hostd).await;
    // The helper takes a second to deliver the kill: a caller that only asked for it, and went on, is seen.
    r.server.delay_signals(Duration::from_secs(1));
    // The old hostd's end of the handoff with a successor that confirms at once and records when it hears `E` (the turns are
    // ended): the real `hand_over`, which writes it after `end_turns`.
    let (old_side, mut successor) = std::os::unix::net::UnixStream::pair().unwrap();
    {
        use std::io::Write;
        successor.write_all(b"R").unwrap();
    }
    let heard = std::sync::Arc::new(parking_lot::Mutex::new(None));
    let h2 = heard.clone();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut e = [0u8; 1];
        // The bundle is read past by the first byte that is `E`.
        while successor.read(&mut e).is_ok_and(|n| n == 1) {
            if e[0] == b'E' {
                *h2.lock() = Some(std::time::Instant::now());
                return;
            }
        }
    });
    // When the turn's process was first seen gone.
    let gone = std::sync::Arc::new(parking_lot::Mutex::new(None));
    let g2 = gone.clone();
    let watched = pid.clone();
    std::thread::spawn(move || {
        while super::durable_approvals::alive(&watched) {
            std::thread::sleep(Duration::from_millis(2));
        }
        *g2.lock() = Some(std::time::Instant::now());
    });

    crate::upgrade::hand_over(&hub, old_side).await.unwrap();
    wait_for("the successor to hear `E`", || heard.lock().is_some()).await;

    let (gone, heard) = (
        gone.lock().expect("the turn is still alive"),
        heard.lock().unwrap(),
    );
    assert!(
        gone <= heard,
        "the successor was told to go on {:?} before the helper-run turn was gone",
        gone.duration_since(heard)
    );
    let stored = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(
        stored.state,
        crate::crew::store::TaskState::Running,
        "the turn ended by the handover is not the task's end: {stored:?}"
    );
    // Read from the file: this hostd answers no command any more.
    let ended: Vec<serde_json::Value> =
        std::fs::read_to_string(hostd.join("crew").join(&id).join("audit.jsonl"))
            .unwrap()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .filter(|e: &serde_json::Value| e["kind"] == "agent_ended")
            .collect();
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["task_id"], json!(task), "{ended:?}");
    assert_eq!(ended[0]["reason"], "upgrade", "{ended:?}");
    drop(client);
}

// #1124, the other side of its rule. An isolated crewmate's agent reports to the fixed hook port its firewall names, which the
// successor cannot bind while the old hostd holds it, so recovery does not keep it: the agent is ended and the task resumed
// once, as after a restart. (A crewmate that is not its own user keeps its agent: `task_hooks`.)
#[tokio::test(flavor = "multi_thread")]
async fn recovery_ends_the_helper_run_agent_of_an_isolated_crewmate_and_resumes_its_task() {
    let _bin = super::fixture::lock_agent_bin().await;
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    r.engine("claude", &format!("{PATH}\nexec sleep 600"));
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let id = create(&client, "Iso").await;
    let task = log_live_task(&hostd, &id, "t-iso");
    let hub = hub_of(&hostd).await;
    // What a takeover leaves in `hub.sessions`: the agent of the task's pane, started through the helper.
    let ctx = crate::crew::runner::isolation::Ctx::of(&hub, &id);
    let req = crate::protocol::PtyCreate {
        cwd: slug_dir(&r, &id)
            .join("work")
            .to_string_lossy()
            .into_owned(),
        argv: vec!["claude".into()],
        env: Default::default(),
        cols: 80,
        rows: 24,
        scope: crate::protocol::Scope {
            pane_key: Some(crate::crew::pane::key(&id, &task)),
            ..Default::default()
        },
        title: None,
        mode: crate::protocol::Mode::Pty,
    };
    let agent =
        crate::pty::Session::spawn_as(req, &crate::paths::scrollback_dir(&hostd), ctx.as_user())
            .unwrap();
    assert!(hub.register_session(agent.id.clone(), agent.clone()));
    assert!(agent.exited().is_none());

    crate::crew::runner::recover(&hub);

    wait_for("the agent to be ended", || agent.exited().is_some()).await;
    let ended = super::hook_binding::audit(&client, Some(&id), "agent_ended").await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["reason"], "recovered", "{ended:?}");
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!((t.restarts, t.resumed), (1, true), "{t:?}");
    client.call("shutdown", json!({})).await.ok();
}

// #1143. The firewall names one loopback port for hooks. A hostd that finds it taken (the old hostd of a live upgrade holds it
// until it exits) serves on a random one, then moves to the fixed port as soon as it is free: the global endpoint file, the
// isolated crewmates' runtime files (what their agents read for every call) and `info` name it, and a call on it is served.
#[tokio::test(flavor = "multi_thread")]
async fn a_hook_server_that_found_the_fixed_port_taken_moves_there_when_it_is_free() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let want = held.local_addr().unwrap().port();
    let mut setup = r.setup();
    setup.hook_port = want;
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(setup)).await;
    let id = create(&client, "Iso").await;
    let global = hostd.join("desktop/hook-endpoint.env");
    let port_of = |p: &std::path::Path| {
        std::fs::read_to_string(p)
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("ATLAS_HOOK_PORT="))
            .and_then(|v| v.parse::<u16>().ok())
    };
    let random = port_of(&global).unwrap();
    assert_ne!(random, want, "the fixed port was taken");
    // A runtime file an earlier task wrote while hostd was on the random port, with the crewmate's token and its address.
    let runtime = slug_dir(&r, &id).join("crew-runtime/hook-endpoint.env");
    std::fs::write(
        &runtime,
        format!(
            "ATLAS_HOOK_PORT={random}\nATLAS_HOOK_TOKEN=cm-token\nATLAS_HOOK_HOST=198.18.0.1\n"
        ),
    )
    .unwrap();

    drop(held);
    wait_for("hostd to move to the fixed port", || {
        port_of(&global) == Some(want)
    })
    .await;

    let file = std::fs::read_to_string(&runtime).unwrap();
    assert_eq!(
        file,
        format!("ATLAS_HOOK_PORT={want}\nATLAS_HOOK_TOKEN=cm-token\nATLAS_HOOK_HOST=198.18.0.1\n")
    );
    let info = client.call("agent_status_all", json!({})).await.unwrap();
    assert_eq!(info["hook_port"], want);
    let token = std::fs::read_to_string(&global)
        .unwrap()
        .lines()
        .find_map(|l| l.strip_prefix("ATLAS_HOOK_TOKEN=").map(str::to_string))
        .unwrap();
    let code = super::isolation::post(
        &want.to_string(),
        &token,
        "/hook/claude",
        &json!({"pane_key": "p", "payload": {"event": "pre_tool_use"}}),
    )
    .await;
    assert!(
        (200..300).contains(&code),
        "the fixed port is not served: {code}"
    );
    let moved = super::hook_binding::audit(&client, None, "hook_port_moved").await;
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(moved[0]["port"], want, "{moved:?}");
    client.call("shutdown", json!({})).await.ok();
}

// #1143. A port that stays taken is said, not hidden: after the bounded wait the audit names it and hostd stays on its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_fixed_port_that_stays_taken_is_audited_and_hostd_keeps_its_own() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let want = held.local_addr().unwrap().port();
    let mut setup = r.setup();
    setup.hook_port = want;
    let hostd = tmp.path().join("hostd");
    crate::agents::hook_server::TEST_REBIND_FOR
        .lock()
        .replace((hostd.clone(), Duration::from_millis(300)));
    let client = daemon_with(&hostd, Some(setup)).await;
    let mut taken = vec![];
    for _ in 0..200 {
        taken = super::hook_binding::audit(&client, None, "hook_port_unavailable").await;
        if !taken.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(taken.len(), 1, "{taken:?}");
    assert_eq!(taken[0]["port"], want, "{taken:?}");
    let info = client.call("agent_status_all", json!({})).await.unwrap();
    assert_ne!(info["hook_port"], want, "{info}");
    assert!(info["hook_port"].as_u64().unwrap() > 0);
    drop(held);
    client.call("shutdown", json!({})).await.ok();
}

// #1172. A turn future dropped while its spawn is still waiting at the helper (the task aborted) is unregistered from
// `turn_cancels`, so `end_turns` saw nothing to wait for and the old hostd could exit, while the helper went on to start the
// engine and nobody held its session: it ran on as the crewmate's user, spending. The spawn counts until its job returns, and
// the session the job got is ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_aborted_while_its_spawn_waits_at_the_helper_is_ended_before_the_handover_goes_on() {
    use crate::crew::engine::launch::{self, Cmd, Exec};
    let _bin = super::fixture::lock_agent_bin().await;
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let pid = tmp.path().join("pid");
    // `exec`: the process the helper started is the one that sleeps.
    r.engine(
        "claude",
        &format!("{PATH}\necho $$ > {}\nexec sleep 600", pid.display()),
    );
    let hostd = tmp.path().join("hostd");
    let _client = daemon_with(&hostd, Some(r.setup())).await;
    let hub = hub_of(&hostd).await;
    r.server.delay_spawns(Duration::from_millis(1500));
    // The kill takes a moment too, so the engine gets to write its pid before it: what is seen is that it was ended, not missed.
    r.server.delay_signals(Duration::from_millis(1000));

    let exec = Exec::isolated(r.client.clone(), crate::crew::spawn::testing::USER.into());
    let cmd = Cmd::new("claude", &r.work().to_string_lossy());
    let turn = tokio::spawn(async move {
        let cancel = crate::crew::engine::TurnCancel::new();
        launch::output(&exec, cmd, &cancel, "claude").await
    });
    // The request is at the helper, which holds it back.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!pid.exists(), "the helper started the engine early");
    turn.abort();
    let _ = turn.await;

    crate::crew::runner::handoff::end_turns(&hub).await;

    let started = std::fs::read_to_string(&pid)
        .expect("end_turns returned while a spawn was still waiting at the helper");
    assert!(
        !super::durable_approvals::alive(started.trim()),
        "the engine of the aborted turn is still running"
    );
}
