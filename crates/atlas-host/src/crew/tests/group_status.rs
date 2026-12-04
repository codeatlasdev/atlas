//! Pausing a group (#685, on top of #804): `group_pause` and `group_resume`. A paused group has the running tasks
//! of its members cancelled (error `paused`) and their queues and automations held, whatever the members' own
//! status is; other groups and the default group keep running. The status is `groups/<id>/status.json` and
//! survives a restart. `CrewHub::may_start` names the group that holds a crewmate.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::crew::hub::Hold;
use crate::server::Hub;
use atlas_core::progress::Coded;

async fn tasks_of(client: &HostClient, id: &str) -> Vec<Value> {
    client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap()["tasks"]
        .as_array()
        .unwrap()
        .clone()
}

async fn task(client: &HostClient, id: &str, prompt: &str) -> String {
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

async fn task_state(client: &HostClient, id: &str, task: &str) -> String {
    tasks_of(client, id)
        .await
        .iter()
        .find(|t| t["id"] == task)
        .unwrap()["state"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn group_named(client: &HostClient, id: &str) -> Value {
    client.call("group_list", json!({})).await.unwrap()["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("group {id} is not listed"))
}

async fn own_status(client: &HostClient, id: &str) -> String {
    client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()["status"]
        .as_str()
        .unwrap()
        .to_string()
}

fn coded(e: &anyhow::Error) -> &Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"))
}

async fn wait_event(
    rx: &mut tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
    ev: &str,
    group: &str,
) -> Value {
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let e = rx.recv().await.unwrap();
            if e["ev"] == ev && (group.is_empty() || e["group_id"] == group) {
                return (*e).clone();
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {ev} {group} reached the second client"))
}

/// How long a start path gets to show it started something it must not.
const QUIET: Duration = Duration::from_millis(800);

/// A hostd with two groups (`alpha`: `a1`, `a2`; `beta`: `b1`), one crewmate in the default group (`d1`) and a
/// fake agent that finishes at once, or hangs while the file `hang` exists.
struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
    dir: std::path::PathBuf,
    client: HostClient,
    hub: Arc<Hub>,
    hang: std::path::PathBuf,
    alpha: String,
    beta: String,
    a1: String,
    a2: String,
    b1: String,
    d1: String,
}

impl Rig {
    async fn new() -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let hang = tmp.path().join("hang");
        let script = format!(
            "if [ -e \"{}\" ]; then sleep 600; exit 0; fi\n{}",
            hang.display(),
            Hooks::new().done("ok").script()
        );
        use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
        let client = daemon(&dir).await;
        let group = async |name: &str| {
            client
                .call("group_create", json!({"name": name}))
                .await
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let (alpha, beta) = (group("Alpha").await, group("Beta").await);
        let crewmate = async |name: &str, group: Option<&str>| {
            let id = create_crewmate(&client, name).await;
            if let Some(g) = group {
                client
                    .call("crewmate_set_group", json!({"id": id, "group": g}))
                    .await
                    .unwrap();
            }
            id
        };
        let a1 = crewmate("A1", Some(&alpha)).await;
        let a2 = crewmate("A2", Some(&alpha)).await;
        let b1 = crewmate("B1", Some(&beta)).await;
        let d1 = crewmate("D1", None).await;
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _tmp: tmp,
            dir,
            client,
            hub,
            hang,
            alpha,
            beta,
            a1,
            a2,
            b1,
            d1,
        }
    }

    async fn pause(&self, group: &str) -> Value {
        self.client
            .call("group_pause", json!({"id": group}))
            .await
            .unwrap()
    }

    async fn resume(&self, group: &str) -> Value {
        self.client
            .call("group_resume", json!({"id": group}))
            .await
            .unwrap()
    }

    async fn wait(&self, id: &str, task: &str, state: &str) -> Value {
        wait_task_state(&self.client, id, task, state, atlas_core::scaling::HANG).await
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::runner::set_test_agent_bin(None);
    }
}

async fn set_routine(client: &HostClient, id: &str) {
    client
        .call(
            "crewmate_routine_set",
            json!({"id": id, "routines": [
                {"id": "r1", "cron": "* * * * *", "prompt": "routine", "enabled": true}]}),
        )
        .await
        .unwrap();
}

// #685 / #801: pausing one group cancels the running task of its members (`paused`), holds their queues and
// automations, and leaves the other group, the default group and their automations running.
#[tokio::test(flavor = "multi_thread")]
async fn pausing_one_group_leaves_the_other_groups_tasks_and_automations_running() {
    let r = Rig::new().await;
    std::fs::write(&r.hang, "").unwrap();
    let running = task(&r.client, &r.a1, "first").await;
    let queued = task(&r.client, &r.a1, "second").await;
    r.wait(&r.a1, &running, "running").await;
    for id in [&r.a2, &r.b1] {
        set_routine(&r.client, id).await;
    }
    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": r.d1, "triggers": [
                {"id": "every", "kind": {"type": "interval", "every_secs": 3600},
                 "enabled": true, "prompt": "every"}]}),
        )
        .await
        .unwrap();

    let reply = r.pause(&r.alpha).await;
    assert_eq!(reply["status"], "paused", "{reply}");
    assert_eq!(reply["id"], r.alpha.as_str());
    let cancelled = r.wait(&r.a1, &running, "cancelled").await;
    assert_eq!(cancelled["error"], "paused", "{cancelled}");
    assert_eq!(group_named(&r.client, &r.alpha).await["status"], "paused");
    assert_eq!(group_named(&r.client, &r.beta).await["status"], "active");
    // The members' own status is untouched: the group is what holds them.
    assert_eq!(own_status(&r.client, &r.a1).await, "active");

    // The other group and the default group run a task to its end, and their automations fire.
    std::fs::remove_file(&r.hang).unwrap();
    for id in [&r.b1, &r.d1] {
        let t = task(&r.client, id, "unaffected").await;
        r.wait(id, &t, "done").await;
    }
    crate::crew::schedule::tick(&r.hub, crate::crew::now_s());
    crate::crew::triggers::tick_schedule(&r.hub, crate::crew::now_s() + 7200);
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    // b1: its task and its routine; d1: its task and its interval trigger.
    while tasks_of(&r.client, &r.b1).await.len() != 2 || tasks_of(&r.client, &r.d1).await.len() != 2
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the automations of the other groups did not fire"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Nothing started for the paused group: the routine of a2 was skipped, a new task queues behind the held one.
    let later = task(&r.client, &r.a1, "third").await;
    tokio::time::sleep(QUIET + Duration::from_secs(1)).await;
    assert!(tasks_of(&r.client, &r.a2).await.is_empty(), "a2 got a task");
    for t in [&queued, &later] {
        assert_eq!(task_state(&r.client, &r.a1, t).await, "queued");
    }

    // Resume releases the queue, in order.
    let reply = r.resume(&r.alpha).await;
    assert_eq!(reply["status"], "active", "{reply}");
    r.wait(&r.a1, &queued, "done").await;
    r.wait(&r.a1, &later, "done").await;
    r.client.call("shutdown", json!({})).await.ok();
}

// The status is a file beside the group (`groups/<id>/status.json`), never a key of the group file, and the paused
// group is still paused after hostd restarts: a queued task stays queued until `group_resume`.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_group_survives_a_restart_of_hostd() {
    let r = Rig::new().await;
    let dir = r.dir.clone();
    r.pause(&r.alpha).await;
    let queued = task(&r.client, &r.a1, "held across the restart").await;

    let status: Value = serde_json::from_slice(
        &std::fs::read(dir.join("groups").join(&r.alpha).join("status.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(status["status"], "paused", "{status}");
    let group: Value = serde_json::from_slice(
        &std::fs::read(dir.join("groups").join(format!("{}.json", r.alpha))).unwrap(),
    )
    .unwrap();
    assert!(group.get("status").is_none(), "{group}");
    assert!(
        !dir.join("groups")
            .join(&r.beta)
            .join("status.json")
            .exists(),
        "an active group has no status file of its own to carry"
    );

    r.client.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let client = daemon(&dir).await;
    assert_eq!(group_named(&client, &r.alpha).await["status"], "paused");
    assert_eq!(group_named(&client, &r.beta).await["status"], "active");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        task_state(&client, &r.a1, &queued).await,
        "queued",
        "recovery started a held queue"
    );
    client
        .call("group_resume", json!({"id": r.alpha}))
        .await
        .unwrap();
    wait_task_state(&client, &r.a1, &queued, "done", atlas_core::scaling::HANG).await;
    client.call("shutdown", json!({})).await.ok();
}

// A status file this hostd cannot read holds the group paused, like a crewmate's, until `group_resume`.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_group_status_holds_the_group_until_it_is_resumed() {
    let r = Rig::new().await;
    let file = r.dir.join("groups").join(&r.alpha).join("status.json");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "{ not json").unwrap();
    assert_eq!(
        r.hub.crew.may_start(&r.a1),
        Err(Hold::Group(r.alpha.clone()))
    );
    assert_eq!(r.hub.crew.may_start(&r.b1), Ok(()));
    r.resume(&r.alpha).await;
    assert_eq!(r.hub.crew.may_start(&r.a1), Ok(()));
    let kept = std::fs::read_dir(file.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .any(|e| e.file_name().to_string_lossy().contains("corrupt"));
    assert!(kept, "the unreadable file is kept aside, not overwritten");
    r.client.call("shutdown", json!({})).await.ok();
}

// `may_start` names what holds a crewmate in order: the server, then its group, then itself. A crewmate whose own
// status is active is held by its paused group, and its own resume does not lift it.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_in_a_paused_group_is_held_even_if_it_is_active_and_the_answer_names_the_group()
{
    let r = Rig::new().await;
    let hub = &r.hub;
    assert_eq!(hub.crew.may_start(&r.a1), Ok(()));

    r.pause(&r.alpha).await;
    assert_eq!(own_status(&r.client, &r.a1).await, "active");
    assert_eq!(
        hub.crew.may_start(&r.a1),
        Err(Hold::Group(r.alpha.clone())),
        "held by the group while its own status is active"
    );
    assert_eq!(hub.crew.may_start(&r.a2), Err(Hold::Group(r.alpha.clone())));
    for free in [&r.b1, &r.d1] {
        assert_eq!(hub.crew.may_start(free), Ok(()));
    }

    // The group comes before the crewmate's own status; the server's switch before both.
    r.client
        .call("crewmate_pause", json!({"id": r.a1}))
        .await
        .unwrap();
    assert_eq!(hub.crew.may_start(&r.a1), Err(Hold::Group(r.alpha.clone())));
    r.client.call("crew_pause", json!({})).await.unwrap();
    assert_eq!(hub.crew.may_start(&r.a1), Err(Hold::Server));
    assert_eq!(hub.crew.may_start(&r.b1), Err(Hold::Server));
    r.client.call("crew_resume", json!({})).await.unwrap();

    // Resuming the crewmate does not lift the group's hold, and resuming the group does not lift the crewmate's.
    r.client
        .call("crewmate_resume", json!({"id": r.a1}))
        .await
        .unwrap();
    assert_eq!(hub.crew.may_start(&r.a1), Err(Hold::Group(r.alpha.clone())));
    r.client
        .call("crewmate_pause", json!({"id": r.a2}))
        .await
        .unwrap();
    r.resume(&r.alpha).await;
    assert_eq!(hub.crew.may_start(&r.a1), Ok(()));
    assert_eq!(hub.crew.may_start(&r.a2), Err(Hold::Paused));
    r.client.call("shutdown", json!({})).await.ok();
}

// Moving a crewmate into a paused group holds it at once; moving it out lets its queue run. Deleting a group needs it
// empty, and the pause goes with the group.
#[tokio::test(flavor = "multi_thread")]
async fn moving_a_crewmate_into_or_out_of_a_paused_group_and_deleting_it_behave() {
    let r = Rig::new().await;
    r.pause(&r.alpha).await;

    // Out: the default group does not hold it, its queue runs.
    let queued = task(&r.client, &r.a1, "waits in a paused group").await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(task_state(&r.client, &r.a1, &queued).await, "queued");
    r.client
        .call("crewmate_set_group", json!({"id": r.a1, "group": null}))
        .await
        .unwrap();
    r.wait(&r.a1, &queued, "done").await;
    assert_eq!(r.hub.crew.may_start(&r.a1), Ok(()));

    // In: a crewmate that runs a task is cancelled (`paused`) when it moves into the paused group.
    std::fs::write(&r.hang, "").unwrap();
    let running = task(&r.client, &r.d1, "running").await;
    r.wait(&r.d1, &running, "running").await;
    r.client
        .call("crewmate_set_group", json!({"id": r.d1, "group": r.alpha}))
        .await
        .unwrap();
    let cancelled = r.wait(&r.d1, &running, "cancelled").await;
    assert_eq!(cancelled["error"], "paused", "{cancelled}");
    assert_eq!(
        r.hub.crew.may_start(&r.d1),
        Err(Hold::Group(r.alpha.clone()))
    );
    std::fs::remove_file(&r.hang).unwrap();

    // Delete: refused while it has members; once empty it goes with its pause.
    let e = r
        .client
        .call("group_delete", json!({"id": r.alpha}))
        .await
        .unwrap_err();
    assert_eq!(coded(&e).code, "crew.group.not_empty");
    for id in [&r.d1, &r.a2] {
        r.client
            .call("crewmate_set_group", json!({"id": id, "group": null}))
            .await
            .unwrap();
    }
    r.client
        .call("group_delete", json!({"id": r.alpha}))
        .await
        .unwrap();
    assert!(!r.dir.join("groups").join(&r.alpha).exists());
    assert_eq!(r.hub.crew.may_start(&r.d1), Ok(()));
    r.client.call("shutdown", json!({})).await.ok();
}

// Pausing twice or resuming an active group changes and audits nothing more; an unknown group is coded.
#[tokio::test(flavor = "multi_thread")]
async fn group_pause_and_resume_are_idempotent_audited_and_pushed() {
    let r = Rig::new().await;
    let second = HostClient::connect_dir(&r.dir, "second").await.unwrap();
    let mut events = second.events();
    r.resume(&r.alpha).await;
    r.pause(&r.alpha).await;
    r.pause(&r.alpha).await;
    r.resume(&r.alpha).await;
    r.resume(&r.alpha).await;

    let kinds = async |kind: &str| -> Vec<Value> {
        r.client
            .call("crew_audit", json!({"limit": 500, "kind": kind}))
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .clone()
    };
    let paused = kinds("group_paused").await;
    assert_eq!(paused.len(), 1, "{paused:?}");
    assert_eq!(paused[0]["id"], r.alpha.as_str());
    assert_eq!(paused[0]["name"], "Alpha");
    assert!(paused[0]["device"].is_string(), "{:?}", paused[0]);
    assert_eq!(kinds("group_resumed").await.len(), 1);

    // The change reaches every client: the group, and each member whose list entry changed state.
    for _ in 0..2 {
        wait_event(&mut events, "group_changed", &r.alpha).await;
    }
    wait_event(&mut events, "crewmate_updated", "").await;

    let e = r
        .client
        .call("group_pause", json!({"id": "nope"}))
        .await
        .unwrap_err();
    assert_eq!(coded(&e).code, "crew.group.not_found");
    let e = r
        .client
        .call("group_resume", json!({"id": "nope"}))
        .await
        .unwrap_err();
    assert_eq!(coded(&e).code, "crew.group.not_found");
    r.client.call("shutdown", json!({})).await.ok();
}
