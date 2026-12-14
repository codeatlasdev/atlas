//! A crewmate's containers go to the containers unit, not the spawn helper (#1003), over a real hostd and a real spawn
//! helper (`spawn::testing`) with a stand-in for the containers helper, which records what hostd asks it: a server without
//! the unit refuses the setting with the reason, a server with it gets `ContainersUp` and `ContainersDown` on its own socket
//! (the real spawn helper refuses both), and the crewmate's caps are written to its leaf there as well.

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::json;

use super::fixture::{daemon_with, hub_of};
use super::isolation::{create, user_of};
use crate::crew::spawn::cgroup::Status;
use crate::crew::spawn::protocol::{Request, Response};
use crate::crew::spawn::testing::rig;
use crate::crew::spawn::wire;

/// A containers helper that answers like the real one and records the requests it got, as `op user` lines.
fn containers_helper(socket: &std::path::Path) -> Arc<Mutex<Vec<String>>> {
    containers_helper_with(socket, false)
}

/// [`containers_helper`] that answers an error to every `ContainersDown` when `down_fails`.
fn containers_helper_with(socket: &std::path::Path, down_fails: bool) -> Arc<Mutex<Vec<String>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || {
                while let Ok(Some(f)) = wire::recv::<Request>(&conn) {
                    let (note, reply) = match f.msg {
                        Request::ContainersUp { user } => (format!("up {user}"), Response::Done),
                        Request::ContainersDown { user } => (
                            format!("down {user}"),
                            if down_fails {
                                Response::Error {
                                    reason: "the daemon would not stop".into(),
                                }
                            } else {
                                Response::Done
                            },
                        ),
                        Request::SetUserMemoryCap { user, bytes, .. } => (
                            format!("cap {user} {}", bytes.unwrap_or(0)),
                            Response::MemoryCap(Status::on(1)),
                        ),
                        Request::SetMemoryCap { .. } => {
                            ("common cap".to_string(), Response::MemoryCap(Status::on(1)))
                        }
                        Request::SetHeavyMemory { .. } | Request::SetUserLimits { .. } => {
                            ("other".to_string(), Response::Done)
                        }
                        other => (format!("{other:?}"), Response::Done),
                    };
                    log.lock().push(note);
                    if wire::send(&conn, &reply, &[]).is_err() {
                        return;
                    }
                }
            });
        }
    });
    seen
}

fn calls(seen: &Mutex<Vec<String>>, prefix: &str) -> Vec<String> {
    seen.lock()
        .iter()
        .filter(|l| l.starts_with(prefix))
        .cloned()
        .collect()
}

// Before: the setting was refused on every server. Now it is refused where there is no containers unit, with the reason and
// the command that adds it, and nothing about the crewmate changes.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_the_containers_unit_refuses_the_setting_and_says_how_to_get_it() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon_with(&tmp.path().join("hostd"), Some(r.setup())).await;
    let id = create(&client, "A").await;
    let e = client
        .call("crewmate_limits_set", json!({"id": id, "containers": true}))
        .await
        .unwrap_err();
    let e = format!("{e:#}");
    assert!(
        e.contains("no containers unit") && e.contains("--containers"),
        "{e}"
    );
    // Off is always allowed.
    client
        .call(
            "crewmate_limits_set",
            json!({"id": id, "containers": false}),
        )
        .await
        .unwrap();
    client.call("shutdown", json!({})).await.ok();
}

// With the unit: the setting is accepted, the daemon is asked for on the containers socket (never the spawn helper's, which
// refuses it), the crewmate's cap is written to its leaf there too, and turning containers off or deleting the crewmate ends it.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_unit_the_daemon_is_asked_for_on_its_own_socket_with_the_crewmates_cap_and_ended_by_off_and_delete()
 {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let setup = r.setup();
    let seen = containers_helper(&setup.containers_socket);
    let client = daemon_with(&hostd, Some(setup)).await;
    let hub = hub_of(&hostd).await;
    let id = create(&client, "A").await;
    let user = user_of(&id);
    client
        .call(
            "crewmate_limits_set",
            json!({"id": id, "containers": true, "memory_max": 2_147_483_648u64}),
        )
        .await
        .unwrap();
    // The cap reached the containers helper for this crewmate, next to the spawn helper's own copy.
    assert!(
        calls(&seen, "cap").contains(&format!("cap {user} 2147483648")),
        "{:?}",
        seen.lock()
    );
    // A task starts: its daemon is asked for there.
    crate::crew::containers::ensure(&hub, &id).await.unwrap();
    assert_eq!(calls(&seen, "up"), [format!("up {user}")]);
    // Off ends it.
    client
        .call(
            "crewmate_limits_set",
            json!({"id": id, "containers": false}),
        )
        .await
        .unwrap();
    assert_eq!(calls(&seen, "down"), [format!("down {user}")]);
    // And so does the crewmate's deletion, which also ends what its leaf holds.
    client
        .call("crewmate_delete", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(calls(&seen, "down").len(), 2, "{:?}", seen.lock());
    client.call("shutdown", json!({})).await.ok();
}

// The daemon is the containers helper's alone: asked for on the spawn helper's socket it is refused with where to go.
#[tokio::test(flavor = "multi_thread")]
async fn the_spawn_helper_never_serves_the_container_requests() {
    let r = rig();
    let e = r
        .client
        .containers_up(&user_of("3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b"))
        .unwrap_err()
        .to_string();
    assert!(e.contains("atlas-crew-containers.service"), "{e}");
    assert!(r.client.containers_down("atlas-cm-3f2a9c1e5b7d").is_err());
}

// F7: a crewmate a build before the unit left with containers on is turned off once, with an audit line, where there is no
// containers unit (its every task would fail), and left alone where the unit is.
#[tokio::test(flavor = "multi_thread")]
async fn containers_left_on_by_an_earlier_build_are_turned_off_once_only_where_there_is_no_unit() {
    for (with_unit, expect_off) in [(false, true), (true, false)] {
        let r = rig();
        let tmp = tempfile::tempdir().unwrap();
        let hostd = tmp.path().join("hostd");
        let setup = r.setup();
        let _seen = with_unit.then(|| containers_helper(&setup.containers_socket));
        let client = daemon_with(&hostd, Some(setup)).await;
        let hub = hub_of(&hostd).await;
        let id = create(&client, "A").await;
        hub.crew
            .store
            .update_crewmate_limits(&id, |l| l.containers = Some(true))
            .unwrap();
        crate::crew::containers::clear_unavailable(&hub.crew.store, &hub.crew.audit);
        crate::crew::containers::clear_unavailable(&hub.crew.store, &hub.crew.audit);
        assert_eq!(
            hub.crew.store.crewmate_limits(&id).containers.is_none(),
            expect_off,
            "unit: {with_unit}"
        );
        let v: serde_json::Value = client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": "containers_disabled"}),
            )
            .await
            .unwrap();
        assert_eq!(
            v["entries"].as_array().unwrap().len(),
            usize::from(expect_off),
            "{v}"
        );
        client.call("shutdown", json!({})).await.ok();
    }
}

// #1004 (review of #1161, finding 2): the crewmate's rootless dockerd runs outside every task's write sandbox, and a task
// reaches it through `run/docker.sock` (Landlock does not mediate `connect`): `docker run -v <work>:/w` writes the clone's
// `.git/config` as the crewmate. So a crewmate whose tasks are sandboxed (`concurrency` above 1) gets no containers: the two
// settings exclude each other, whichever is set second is refused, and a daemon left from before ends instead of serving.
#[tokio::test(flavor = "multi_thread")]
async fn containers_and_several_tasks_at_once_exclude_each_other_and_a_running_daemon_ends() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let setup = r.setup();
    let seen = containers_helper(&setup.containers_socket);
    let client = daemon_with(&hostd, Some(setup)).await;
    let hub = hub_of(&hostd).await;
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
    let user = user_of(&id);

    // Containers on first: several tasks at once is refused, with the reason.
    client
        .call("crewmate_limits_set", json!({"id": id, "containers": true}))
        .await
        .unwrap();
    let e = client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains("containers") && e.contains("sandbox"), "{e}");
    assert_eq!(hub.crew.store.crewmate_limits(&id).concurrency, None);

    // Several tasks first: containers is refused.
    crate::crew::containers::ensure(&hub, &id).await.unwrap();
    assert_eq!(calls(&seen, "up"), [format!("up {user}")]);
    client
        .call(
            "crewmate_limits_set",
            json!({"id": id, "containers": false}),
        )
        .await
        .unwrap();
    client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap();
    let e = client
        .call("crewmate_limits_set", json!({"id": id, "containers": true}))
        .await
        .unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains("containers") && e.contains("sandbox"), "{e}");

    // Both set by hand in limits.json (a server updated from before): no daemon starts, the task is told why, and the daemon
    // of an earlier run ends.
    hub.crew
        .store
        .update_crewmate_limits(&id, |l| l.containers = Some(true))
        .unwrap();
    let before = calls(&seen, "down").len();
    let e = crate::crew::containers::ensure(&hub, &id)
        .await
        .unwrap_err();
    assert!(e.contains("sandbox"), "{e}");
    assert_eq!(
        calls(&seen, "up").len(),
        1,
        "a daemon was started: {:?}",
        seen.lock()
    );
    assert_eq!(calls(&seen, "down").len(), before + 1, "{:?}", seen.lock());
    client.call("shutdown", json!({})).await.ok();
}

// #1004 (round 3, N7): `ensure` returned at once when containers are off, and `stop` ignored what the helper answered. A daemon that
// a failed stop left up, or one hostd forgot across a restart, then served confined tasks (a container is outside every task's
// sandbox). Whenever a crewmate's tasks are sandboxed the daemon is asked to go down, whatever the setting says, and a task does
// not start while the helper says it could not.
#[tokio::test(flavor = "multi_thread")]
async fn a_daemon_is_stopped_before_a_confined_task_whatever_the_setting_and_one_that_will_not_stop_holds_the_task()
 {
    for down_fails in [false, true] {
        let r = rig();
        let tmp = tempfile::tempdir().unwrap();
        let hostd = tmp.path().join("hostd");
        let setup = r.setup();
        let seen = containers_helper_with(&setup.containers_socket, down_fails);
        let client = daemon_with(&hostd, Some(setup)).await;
        let hub = hub_of(&hostd).await;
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
        let user = user_of(&id);
        // Containers are off, and several tasks run at once.
        client
            .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
            .await
            .unwrap();
        assert_ne!(hub.crew.store.crewmate_limits(&id).containers, Some(true));
        let started = crate::crew::containers::ensure(&hub, &id).await;
        assert_eq!(
            calls(&seen, "down"),
            [format!("down {user}")],
            "{:?}",
            seen.lock()
        );
        assert!(calls(&seen, "up").is_empty(), "{:?}", seen.lock());
        if down_fails {
            let e = started.unwrap_err();
            assert!(e.contains("could not be stopped"), "{e}");
        } else {
            started.unwrap();
        }
        // A crewmate whose tasks are not sandboxed is not asked: nothing runs beside another, and there is no daemon to stop.
        client
            .call("crewmate_limits_set", json!({"id": id, "concurrency": 1}))
            .await
            .unwrap();
        crate::crew::containers::ensure(&hub, &id).await.unwrap();
        assert_eq!(calls(&seen, "down").len(), 1, "{:?}", seen.lock());
        client.call("shutdown", json!({})).await.ok();
    }
}

// A server installed without the containers unit has no daemon to stop: the several tasks of a crewmate there start as ever, and no
// request goes to a socket that is not there.
#[tokio::test(flavor = "multi_thread")]
async fn without_the_containers_unit_several_tasks_at_once_start_with_nothing_to_stop() {
    let r = rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let hub = hub_of(&hostd).await;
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
    crate::crew::containers::ensure(&hub, &id).await.unwrap();
    client.call("shutdown", json!({})).await.ok();
}

// #1004 (round 4, M3): a server whose helper cannot confine tasks (no cgroup v2 to end them, no Landlock) does not run several tasks of a
// crewmate at once: the setting is refused with the reason, and a task of a crewmate that has the setting anyway (a hand-edited
// limits.json, a helper that lost the capability) fails with it instead of running beside another, unconfined.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn several_tasks_at_once_are_refused_where_the_helper_cannot_confine_them() {
    let r = crate::crew::spawn::testing::rig_with(crate::crew::spawn::server::Memory::Off(
        "the memory controller is not delegated".into(),
    ));
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let hub = hub_of(&hostd).await;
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
    let e = client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap_err();
    let e = format!("{e:#}");
    assert!(
        e.contains("write sandbox") && e.contains("cgroup v2"),
        "{e}"
    );
    assert_eq!(hub.crew.store.crewmate_limits(&id).concurrency, None);
    // One task at a time is not affected.
    client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 1}))
        .await
        .unwrap();
    // Set by hand: the task fails with the reason.
    hub.crew
        .store
        .update_crewmate_limits(&id, |l| l.concurrency = Some(2))
        .unwrap();
    let t = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = t["task"]["id"].as_str().unwrap().to_string();
    let failed =
        super::fixture::wait_task_state(&client, &id, &task, "failed", atlas_core::scaling::HANG)
            .await;
    assert!(
        failed["error"]
            .as_str()
            .is_some_and(|e| e.contains("write sandbox")),
        "{failed}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// #1004 (round 4, M3, fail closed): a helper that does not answer is one that did not say it confines. The setting is refused, as for a
// helper that answers without `write_sandbox`, instead of being taken as fine and left to the spawn.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn several_tasks_at_once_are_refused_where_the_helper_does_not_answer() {
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let mut setup = r.setup();
    setup.socket = tmp.path().join("no-such-helper.sock");
    let client = daemon_with(&hostd, Some(setup)).await;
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
    let e = client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap_err();
    let e = format!("{e:#}");
    assert!(e.contains("write sandbox"), "{e}");
    client.call("shutdown", json!({})).await.ok();
}
