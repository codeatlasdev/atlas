//! Condition b of a held turn (#1574): whatever the crewmate may no longer do ends the old engine before anything else,
//! and it is never taken up. The engine here is a real program the keeper holds.

use std::path::Path;

use serde_json::json;

use super::fixture::{daemon, hub_of, stop_daemon};
use crate::crew::members::Role;
use crate::crew::store::{Status, TaskAccount};
use crate::server::Hub;

#[derive(Clone, Copy, Debug)]
enum Change {
    Nothing,
    Archived,
    OverBudget,
    Mode,
    ApprovalRevoked,
    MemberRemoved,
    AccountGone,
}

/// A keeper holding `sleep` as the engine of a running task, the record a turn leaves, `change`, then recovery.
/// `true`: the turn was taken up.
async fn taken_up(change: Change) -> bool {
    let tmp = tempfile::Builder::new()
        .prefix("held")
        .tempdir_in("/tmp")
        .unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let keeper = tmp.path().join("k");
    std::fs::create_dir_all(&keeper).unwrap();
    crate::keeper::serve_in_thread(&keeper);
    hub.chat.keep_in(Some(keeper.clone()));
    let made = client
        .call(
            "crewmate_create",
            json!({"name": "Held", "role": "r", "agent": "claude", "approval": "auto", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let pid = start(&hub, &keeper, &id, change);
    let taken = crate::crew::runner::take_up_for_test(&hub);
    let kept = taken.contains("t1");
    if !kept {
        // A killed one is a zombie until the keeper thread reaps it: it works nowhere any more.
        let running = || atlas_core::procs::cwd(pid).is_some();
        for _ in 0..200 {
            if !running() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!running(), "{change:?}: the engine was left running");
    }
    // Not `keeper::end`: this keeper is a thread of the test, and asking it to quit would end the test process.
    let k = crate::keeper::Keeper::at(&keeper);
    let _ = k.signal("crew-t1", atlas_core::sys::SIGKILL);
    let _ = k.forget("crew-t1", false);
    stop_daemon(client, &dir).await;
    kept
}

/// The turn of task `t1` as hostd leaves it mid way, then `change`.
fn start(hub: &Hub, keeper: &Path, id: &str, change: Change) -> u32 {
    let store = &hub.crew.store;
    let mut crewmate = store.load_crewmate(id).unwrap();
    let mut task: crate::crew::store::Task = serde_json::from_value(
        json!({"id": "t1", "ts": 1, "source": "test", "prompt": "go", "state": "running"}),
    )
    .unwrap();
    let limits = hub
        .dir
        .join("crew/policy/crewmates")
        .join(format!("{id}.json"));
    let grants = hub
        .dir
        .join("capabilities/crewmates")
        .join(format!("{id}.json"));
    let write = |path: &Path, body: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    };
    match change {
        Change::OverBudget => write(&limits, r#"{"budget":{"tokens_per_day":10}}"#),
        Change::ApprovalRevoked => write(&grants, r#"{"servers":{"s":{}}}"#),
        Change::MemberRemoved => {
            hub.crew
                .members
                .edit(|m| {
                    m.push(serde_json::from_value(json!({"id": "m-0a0a0a0a", "name": "Bo", "role": Role::Operator, "created_at": 1})).unwrap());
                    Ok(())
                })
                .unwrap();
            task.steered_by = vec!["m-0a0a0a0a".into()];
        }
        Change::AccountGone => {
            task.run.account = Some(TaskAccount {
                id: "gone".into(),
                label: String::new(),
            });
        }
        Change::Nothing | Change::Archived | Change::Mode => {}
    }
    store.append_task(id, &task).unwrap();

    let k = crate::keeper::Keeper::at(keeper);
    let argv = ["/bin/sleep".to_string(), "600".to_string()];
    let spawned = k
        .spawn(&crate::keeper::Spawn {
            id: "crew-t1",
            argv: &argv,
            cwd: "/tmp",
            env: &[],
            cols: 0,
            rows: 0,
            umask: 0o077,
            pipes: true,
        })
        .unwrap();
    let turns = store.crewmate_dir(id).join("turns");
    std::fs::create_dir_all(&turns).unwrap();
    let record = json!({
        "v": crate::crew::engine::held::VERSION, "task": "t1", "kind": "claude", "pid": spawned.pid,
        "start": atlas_core::procs::start_time(spawned.pid).unwrap(), "boot": atlas_core::sys::boot_id(),
        "started": crate::crew::now_s(), "work_dir": "/tmp", "secret": "s", "session": crate::crew::store::CrewmateSession::default(), "standing": "",
        "permissions": crate::crew::runner::permissions_for_test(hub, &crewmate, &task),
        "settling": false,
    });
    std::fs::write(turns.join("t1.held"), record.to_string()).unwrap();
    std::fs::write(turns.join("t1.out"), "").unwrap();
    std::fs::write(turns.join("t1.applied"), "").unwrap();
    crate::crew::task_hooks::write_endpoint(store, id, "t1", 1, "a-token-of-sixteen-bytes")
        .unwrap();

    match change {
        Change::Archived => store.set_crewmate_status(id, Status::Archived).unwrap(),
        Change::OverBudget => {
            let used = serde_json::from_value(json!({"input_tokens": 100})).unwrap();
            crate::crew::budget::record_usage(hub, id, crate::crew::budget::now(), &used);
        }
        Change::Mode => {
            crewmate.mode = crate::crew::store::Mode::Ask;
            store.save_crewmate(&crewmate).unwrap();
        }
        Change::ApprovalRevoked => write(&grants, r#"{"servers":{}}"#),
        Change::MemberRemoved => {
            hub.crew.members.remove("m-0a0a0a0a", 2).unwrap();
        }
        Change::Nothing | Change::AccountGone => {}
    }
    spawned.pid
}

#[tokio::test(flavor = "multi_thread")]
async fn what_the_crewmate_may_no_longer_do_ends_its_old_turn() {
    assert!(
        taken_up(Change::Nothing).await,
        "the control was not taken up"
    );
    let mut wrongly = vec![];
    for change in [
        Change::Archived,
        Change::OverBudget,
        Change::Mode,
        Change::ApprovalRevoked,
        Change::MemberRemoved,
        Change::AccountGone,
    ] {
        if taken_up(change).await {
            wrongly.push(change);
        }
    }
    assert!(wrongly.is_empty(), "taken up: {wrongly:?}");
}
