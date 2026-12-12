//! Agent slots and memory caps per group and per crewmate (#807) through a real hostd: a group's share of the
//! slots (`group busy`), the coded refusal of limits the server cannot honour, the caps a crewmate, its group and
//! the server set and the OOM message that names the one that applied, and what the files do on restart and on a
//! rollback.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, daemon_with, fake_agent, lock_agent_bin, stop_daemon,
    use_agent_bin, wait_task_state,
};
use crate::HostClient;
use crate::crew::spawn::testing::{Rig, rig_with};
use crate::crew::store::{CrewSettings, CrewStore};

const GIB: u64 = 1 << 30;

/// Holds the agent-binary lock of one test and clears the override when it ends.
pub(super) struct Guard {
    _lock: tokio::sync::MutexGuard<'static, ()>,
}

impl Guard {
    pub(super) async fn new() -> Self {
        Self {
            _lock: lock_agent_bin().await,
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        crate::crew::runner::set_test_agent_bin(None);
        crate::crew::engine::set_test_engine_bin(None);
    }
}

fn code_of(e: &anyhow::Error) -> Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"))
        .clone()
}

/// An agent that holds until `<dir>/release` exists and, as it starts, writes the panes that are alive to
/// `<dir>/seen` (one line per start): the test reads what ran at once from it, not from a poll that can miss. Once its
/// line is written it marks `<dir>/started/<pane>`, what `until_live` waits for.
pub(super) fn holding_agent(dir: &Path) -> PathBuf {
    let live = dir.join("live");
    let started = dir.join("started");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::create_dir_all(&started).unwrap();
    fake_agent(
        dir,
        "claude",
        &Hooks::new().done("ok").script_after(&format!(
            "touch \"{live}/$ATLAS_PANE_KEY\"\necho \"$(ls \"{live}\" | tr '\\n' ' ')\" >> \"{seen}\"\n\
             touch \"{started}/$ATLAS_PANE_KEY\"\n\
             while [ ! -e \"{release}\" ]; do sleep 0.05; done\nrm -f \"{live}/$ATLAS_PANE_KEY\"",
            live = live.display(),
            started = started.display(),
            seen = dir.join("seen").display(),
            release = dir.join("release").display(),
        )),
    )
}

/// The most agents of `members` that were alive at the same time, from `seen`.
pub(super) fn peak_of(dir: &Path, members: &[&str]) -> usize {
    std::fs::read_to_string(dir.join("seen"))
        .unwrap_or_default()
        .lines()
        .map(|l| {
            l.split_whitespace()
                .filter(|pane| {
                    members
                        .iter()
                        .any(|m| pane.starts_with(&format!("crew:{m}:")))
                })
                .count()
        })
        .max()
        .unwrap_or(0)
}

/// Waits until `n` agents of `members` have started and written their `seen` line; none leaves before the release, so
/// they are alive at once. A task is `running` a moment before its agent starts (#887), and an agent is in `live/` a
/// moment before its line is written: released at either point, `peak_of` reads less than ran.
pub(super) async fn until_live(dir: &Path, members: &[&str], n: usize) {
    let start = Instant::now();
    loop {
        let live = std::fs::read_dir(dir.join("started")).map_or(0, |d| {
            d.filter_map(Result::ok)
                .filter(|e| {
                    let pane = e.file_name();
                    let pane = pane.to_string_lossy();
                    members
                        .iter()
                        .any(|m| pane.starts_with(&format!("crew:{m}:")))
                })
                .count()
        });
        if live >= n {
            return;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "{n} agents never ran at once ({live} alive)"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub(super) async fn send(client: &HostClient, crewmate: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

/// A task for each of `crewmates`, in that order, the first `holding` of them waited for until their agent runs: the
/// tasks are picked up by separate workers, so without it the one that finds the slots taken is not always the last.
async fn send_in_order(client: &HostClient, crewmates: &[String], holding: usize) -> Vec<String> {
    let mut tasks = vec![];
    for (i, id) in crewmates.iter().enumerate() {
        let t = send(client, id).await;
        if i < holding {
            running(client, id, &t).await;
        }
        tasks.push(t);
    }
    tasks
}

pub(super) async fn task_of(client: &HostClient, crewmate: &str, task: &str) -> Value {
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

/// Wait until the task is `queued` with `waiting_for` = `word`.
pub(super) async fn waits_for(client: &HostClient, crewmate: &str, task: &str, word: &str) {
    let start = Instant::now();
    loop {
        let t = task_of(client, crewmate, task).await;
        if t["state"] == "queued" && t["waiting_for"] == word {
            return;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the task never showed waiting_for {word:?}: {t}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub(super) async fn running(client: &HostClient, crewmate: &str, task: &str) {
    let start = Instant::now();
    loop {
        let t = task_of(client, crewmate, task).await;
        if t["state"] == "running" {
            return;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the task never ran: {t}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub(super) async fn group(client: &HostClient, name: &str, members: &[&str]) -> String {
    let g = client
        .call("group_create", json!({"name": name}))
        .await
        .unwrap();
    let id = g["id"].as_str().unwrap().to_string();
    for m in members {
        client
            .call("crewmate_set_group", json!({"id": m, "group": id}))
            .await
            .unwrap();
    }
    id
}

pub(super) async fn set_servers_agents(client: &HostClient, n: usize) {
    client
        .call("crew_settings_set", json!({"max_agents": n}))
        .await
        .unwrap();
}

// Acceptance: a group limited to 2 agents never runs a third while the other group still gets its slots, and
// the task its group holds back says "group busy" even though the server has room.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_limited_to_two_agents_never_runs_a_third_while_the_others_keep_their_slots() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&holding_agent(tmp.path()));
    let client = daemon(&tmp.path().join("hostd")).await;
    set_servers_agents(&client, 6).await;
    let mut a = vec![];
    for i in 0..3 {
        a.push(create_crewmate(&client, &format!("A{i}")).await);
    }
    let d = create_crewmate(&client, "Default").await;
    let alpha = group(&client, "Alpha", &[&a[0], &a[1], &a[2]]).await;
    client
        .call("group_update", json!({"id": alpha, "max_agents": 2}))
        .await
        .unwrap();

    let ta = send_in_order(&client, &a, 2).await;
    // The third is held by its group, not by the server: 2 of 6 agents run.
    waits_for(&client, &a[2], &ta[2], "group busy").await;
    // The other group (here the default one, which shares what Alpha leaves) runs at once.
    let td = send(&client, &d).await;
    running(&client, &d, &td).await;
    assert_eq!(
        task_of(&client, &a[2], &ta[2]).await["waiting_for"],
        "group busy"
    );

    // Raising the group's limit starts the waiting task without anyone finishing.
    client
        .call("group_update", json!({"id": alpha, "max_agents": 3}))
        .await
        .unwrap();
    running(&client, &a[2], &ta[2]).await;
    let members: Vec<&str> = a.iter().map(String::as_str).collect();
    until_live(tmp.path(), &members, 3).await;

    std::fs::write(tmp.path().join("release"), "").unwrap();
    for (id, t) in a.iter().zip(&ta) {
        wait_task_state(&client, id, t, "done", atlas_core::scaling::HANG).await;
    }
    wait_task_state(&client, &d, &td, "done", atlas_core::scaling::HANG).await;
    assert_eq!(
        peak_of(tmp.path(), &members),
        3,
        "after the raise all three ran"
    );
    client.call("shutdown", json!({})).await.ok();
}

// The limit holds while it is 2: with the third queued behind it, the peak of the group never passes 2, and a
// finished task gives its group slot to the waiting one.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_slot_freed_by_a_finished_task_goes_to_the_waiting_one_and_the_peak_stays_at_the_limit()
 {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&holding_agent(tmp.path()));
    let client = daemon(&tmp.path().join("hostd")).await;
    set_servers_agents(&client, 6).await;
    let mut a = vec![];
    for i in 0..3 {
        a.push(create_crewmate(&client, &format!("A{i}")).await);
    }
    let alpha = group(&client, "Alpha", &[&a[0], &a[1], &a[2]]).await;
    client
        .call("group_update", json!({"id": alpha, "max_agents": 2}))
        .await
        .unwrap();
    let ts = send_in_order(&client, &a, 2).await;
    waits_for(&client, &a[2], &ts[2], "group busy").await;
    let members: Vec<&str> = a.iter().map(String::as_str).collect();
    until_live(tmp.path(), &members, 2).await;
    std::fs::write(tmp.path().join("release"), "").unwrap();
    for (id, t) in a.iter().zip(&ts) {
        wait_task_state(&client, id, t, "done", atlas_core::scaling::HANG).await;
    }
    assert_eq!(peak_of(tmp.path(), &members), 2, "never a third at once");
    client.call("shutdown", json!({})).await.ok();
}

// The word follows who holds the task back: a group as large as the server's whole limit is the server's.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_the_server_holds_back_still_says_server_busy() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&holding_agent(tmp.path()));
    let client = daemon(&tmp.path().join("hostd")).await;
    set_servers_agents(&client, 2).await;
    let mut a = vec![];
    for i in 0..3 {
        a.push(create_crewmate(&client, &format!("A{i}")).await);
    }
    let alpha = group(&client, "Alpha", &[&a[0], &a[1], &a[2]]).await;
    client
        .call("group_update", json!({"id": alpha, "max_agents": 2}))
        .await
        .unwrap();
    let ts = send_in_order(&client, &a, 2).await;
    waits_for(&client, &a[2], &ts[2], "server busy").await;
    std::fs::write(tmp.path().join("release"), "").unwrap();
    for (id, t) in a.iter().zip(&ts) {
        wait_task_state(&client, id, t, "done", atlas_core::scaling::HANG).await;
    }
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance: groups whose `max_agents` add up to more than the server's are refused with a coded error, from
// either side (the group's limit going up, the server's going down), and nothing is stored.
#[tokio::test(flavor = "multi_thread")]
async fn limits_that_add_up_to_more_than_the_server_has_are_refused_with_a_code() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    set_servers_agents(&client, 4).await;
    let alpha = group(&client, "Alpha", &[]).await;
    let beta = group(&client, "Beta", &[]).await;
    client
        .call("group_update", json!({"id": alpha, "max_agents": 2}))
        .await
        .unwrap();

    // 2 + 3 > 4.
    let e = client
        .call("group_update", json!({"id": beta, "max_agents": 3}))
        .await
        .unwrap_err();
    let c = code_of(&e);
    assert_eq!(c.code, "crew.group.slots_over_server");
    assert_eq!(json!(c.args), json!({"sum": 5, "server": 4}));
    let groups = client.call("group_list", json!({})).await.unwrap();
    let beta_now = groups["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["id"] == beta.as_str())
        .unwrap();
    assert!(beta_now.get("max_agents").is_none(), "{beta_now}");
    // All or nothing: a rename that came with the refused limit is not applied either.
    let e = client
        .call(
            "group_update",
            json!({"id": beta, "name": "Renamed", "max_agents": 9}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e).code, "crew.group.slots_over_server");
    let groups = client.call("group_list", json!({})).await.unwrap();
    assert!(
        groups["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["name"] == "Beta"),
        "{groups}"
    );

    // 2 + 2 = 4 fits exactly.
    client
        .call("group_update", json!({"id": beta, "max_agents": 2}))
        .await
        .unwrap();
    // The server's limit may not go under what the groups hold.
    let e = client
        .call("crew_settings_set", json!({"max_agents": 3}))
        .await
        .unwrap_err();
    let c = code_of(&e);
    assert_eq!(c.code, "crew.group.slots_over_server");
    assert_eq!(json!(c.args), json!({"sum": 4, "server": 3}));
    let settings = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(settings["max_agents"], 4, "{settings}");
    assert_eq!(settings["group_slots"], 4, "{settings}");
    // A group that may run nothing is a pause, not a limit; `0` takes the limit off.
    let e = client
        .call("group_update", json!({"id": alpha, "max_agents": 0}))
        .await;
    assert!(e.is_ok(), "0 clears the limit: {e:?}");
    let settings = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(settings["group_slots"], 2, "{settings}");
    client
        .call("crew_settings_set", json!({"max_agents": 2}))
        .await
        .unwrap();
    client.call("shutdown", json!({})).await.ok();
}

// A cap too small to run an agent is refused for a group and a crewmate like for the server.
#[tokio::test(flavor = "multi_thread")]
async fn a_cap_no_agent_could_run_under_is_refused_for_a_group_and_a_crewmate() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Ana").await;
    let g = group(&client, "Alpha", &[]).await;
    let e = client
        .call("group_update", json!({"id": g, "agent_memory_max": 1024}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e).code, "hostd.invalid_argument");
    let e = client
        .call("crewmate_limits_set", json!({"id": id, "memory_max": 1024}))
        .await
        .unwrap_err();
    let c = code_of(&e);
    assert_eq!(c.code, "hostd.invalid_argument");
    assert_eq!(c.args["field"], "memory_max");
    let e = client
        .call(
            "crewmate_limits_set",
            json!({"id": "nobody", "memory_max": GIB}),
        )
        .await;
    assert!(e.is_err());
    client.call("shutdown", json!({})).await.ok();
}

/// The task of a crewmate (engine `claude` through the helper) whose agent is killed with SIGKILL, as the
/// kernel's OOM killer does; the error it ends with.
async fn dies(client: &HostClient, id: &str) -> String {
    let t = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "hi", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = t["task"]["id"].as_str().unwrap().to_string();
    let task = wait_task_state(client, id, &task_id, "failed", atlas_core::scaling::HANG).await;
    task["error"].as_str().unwrap_or("").to_string()
}

/// [`dies`] and the error says `want`.
async fn dies_with(client: &HostClient, id: &str, want: &str) {
    let error = dies(client, id).await;
    assert!(error.contains(want), "wanted {want:?} in {error:?}");
}

async fn engine_crewmate(client: &HostClient, name: &str) -> String {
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

// Acceptance: a crewmate whose limit says 1.5 GiB is killed at 1.5 GiB with the existing message, while another
// crewmate on the same server is killed at the server's cap (the rig's verdict, 3 GiB); a group's cap applies to
// its members, the crewmate's own beats the group's, and each message names the setting that set the cap. The
// helper is the real one over the test rig, which reports the kernel's verdict under the cap hostd sent it; the
// kernel half (memory.max of each leaf, the common cap changing without touching a leaf's own) is the root test
// in `spawn::cgroup`.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmates_own_cap_beats_its_groups_and_the_servers_and_the_message_names_which() {
    let _g = Guard::new().await;
    crate::crew::engine::set_test_engine_bin(None);
    let r: Rig = rig_with(crate::crew::spawn::server::Memory::Verdict(3 * GIB));
    r.engine("claude", "echo partial; kill -9 $$");
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon_with(&tmp.path().join("hostd"), Some(r.setup())).await;
    let (small, plain, member, member_own) = (
        engine_crewmate(&client, "Small").await,
        engine_crewmate(&client, "Plain").await,
        engine_crewmate(&client, "Member").await,
        engine_crewmate(&client, "MemberOwn").await,
    );
    client
        .call(
            "crewmate_limits_set",
            json!({"id": small, "memory_max": 3 * GIB / 2}),
        )
        .await
        .unwrap();
    let g = group(&client, "Alpha", &[&member, &member_own]).await;
    client
        .call(
            "group_update",
            json!({"id": g, "agent_memory_max": 2 * GIB}),
        )
        .await
        .unwrap();
    client
        .call(
            "crewmate_limits_set",
            json!({"id": member_own, "memory_max": 512 << 20}),
        )
        .await
        .unwrap();

    dies_with(
        &client,
        &small,
        "ran out of memory (cap 1.5 GiB); raise the crewmate's memory_max",
    )
    .await;
    dies_with(
        &client,
        &plain,
        "ran out of memory (cap 3 GiB); raise agent_memory_max",
    )
    .await;
    dies_with(
        &client,
        &member,
        "ran out of memory (cap 2 GiB); raise the group's agent_memory_max",
    )
    .await;
    dies_with(
        &client,
        &member_own,
        "ran out of memory (cap 512 MiB); raise the crewmate's memory_max",
    )
    .await;

    // Taking the crewmate's own limit off falls back to its group's; the group's, to the server's.
    client
        .call(
            "crewmate_limits_set",
            json!({"id": member_own, "memory_max": 0}),
        )
        .await
        .unwrap();
    dies_with(&client, &member_own, "(cap 2 GiB); raise the group's").await;
    client
        .call("group_update", json!({"id": g, "agent_memory_max": 0}))
        .await
        .unwrap();
    dies_with(&client, &member_own, "(cap 3 GiB); raise agent_memory_max").await;
    client.call("shutdown", json!({})).await.ok();
}

// What the owner reads: the crewmate lists its limit, the group lists its limits, the settings tell the sum of
// the caps that can run at once next to the machine's memory and whether it is over.
#[tokio::test(flavor = "multi_thread")]
async fn the_settings_sum_the_caps_that_can_run_at_once_and_warn_when_they_pass_the_machine() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    set_servers_agents(&client, 2).await;
    let (a, b, c) = (
        create_crewmate(&client, "A").await,
        create_crewmate(&client, "B").await,
        create_crewmate(&client, "C").await,
    );
    // Caps far past any machine, so the warning is the same everywhere there is a memory to compare with.
    let tib = 1u64 << 40;
    client
        .call("crew_settings_set", json!({"agent_memory_max": tib}))
        .await
        .unwrap();
    client
        .call(
            "crewmate_limits_set",
            json!({"id": a, "memory_max": 2 * tib}),
        )
        .await
        .unwrap();
    let listed = client.call("crewmate_list", json!({})).await.unwrap();
    let a_json = listed["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == a.as_str())
        .unwrap()
        .clone();
    assert_eq!(a_json["limits"], json!({"memory_max": 2 * tib}));
    let b_json = listed["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == b.as_str())
        .unwrap();
    assert!(
        b_json.get("limits").is_none(),
        "no limit of its own: {b_json}"
    );

    // Two agents at once: the two largest caps of A (2 TiB), B and C (1 TiB each) are A's and one other.
    let s = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(s["memory_budget"]["caps_sum"], 3 * tib, "{s}");
    let total = s["memory_budget"]["mem_total"].as_u64();
    assert_eq!(
        s["memory_budget"]["over"],
        total.is_some_and(|t| 3 * tib > t),
        "{s}"
    );
    // An archived crewmate takes no task: it is not in the sum.
    client
        .call("crewmate_archive", json!({"id": a}))
        .await
        .unwrap();
    let s = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(s["memory_budget"]["caps_sum"], 2 * tib, "{s}");
    let _ = c;
    client.call("shutdown", json!({})).await.ok();
}

// The limits are files of their own: a crewmate's `limits.json`, the group's keys in its file. A hostd from before
// this change rewrites `crewmate.json` and `crew.json` without them and leaves both alone, and the limits are
// still there when this one starts again; unknown keys of `limits.json` survive a change.
#[tokio::test(flavor = "multi_thread")]
async fn limits_are_files_of_their_own_that_a_rolled_back_hostd_and_a_restart_leave_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    set_servers_agents(&client, 4).await;
    let id = create_crewmate(&client, "Ana").await;
    let g = group(&client, "Alpha", &[&id]).await;
    client
        .call(
            "group_update",
            json!({"id": g, "max_agents": 2, "agent_memory_max": 2 * GIB}),
        )
        .await
        .unwrap();
    client
        .call("crewmate_limits_set", json!({"id": id, "memory_max": GIB}))
        .await
        .unwrap();
    let definition = std::fs::read(dir.join(format!("crew/{id}/crewmate.json"))).unwrap();
    let limits_file = dir.join(format!("crew/{id}/limits.json"));
    assert!(
        !String::from_utf8_lossy(&definition).contains("memory_max"),
        "a limit is never a field of crewmate.json"
    );
    let crew_json = std::fs::read_to_string(dir.join("crew.json")).unwrap();
    assert!(!crew_json.contains("memory_max"), "{crew_json}");
    // A key a later version adds to the file survives this version's write.
    let mut v: Value = serde_json::from_slice(&std::fs::read(&limits_file).unwrap()).unwrap();
    v["from_the_future"] = json!({"x": 1});
    std::fs::write(&limits_file, serde_json::to_vec(&v).unwrap()).unwrap();
    client
        .call(
            "crewmate_limits_set",
            json!({"id": id, "memory_max": 2 * GIB}),
        )
        .await
        .unwrap();
    let v: Value = serde_json::from_slice(&std::fs::read(&limits_file).unwrap()).unwrap();
    assert_eq!(v["memory_max"], 2 * GIB);
    assert_eq!(v["from_the_future"], json!({"x": 1}));
    stop_daemon(client, &dir).await;

    // The older hostd: it knows crewmate.json and crew.json, and nothing of the rest.
    let old = CrewStore::new(&dir);
    let mut c = old.load_crewmate(&id).unwrap();
    c.name = "Renamed by the older hostd".into();
    old.save_crewmate(&c).unwrap();
    let settings = old.load_crew_settings();
    old.save_crew_settings(&CrewSettings {
        short_replies: false,
        ..settings
    })
    .unwrap();

    let client = daemon(&dir).await;
    let listed = client.call("crewmate_list", json!({})).await.unwrap();
    let ana = &listed["crewmates"].as_array().unwrap()[0];
    assert_eq!(ana["limits"], json!({"memory_max": 2 * GIB}), "{ana}");
    let groups = client.call("group_list", json!({})).await.unwrap();
    assert_eq!(groups["groups"][0]["max_agents"], 2, "{groups}");
    assert_eq!(groups["groups"][0]["agent_memory_max"], 2 * GIB, "{groups}");
    client.call("shutdown", json!({})).await.ok();
}
