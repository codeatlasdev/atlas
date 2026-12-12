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
