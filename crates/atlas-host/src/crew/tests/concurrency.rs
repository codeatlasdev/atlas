//! Issue #802, PR 2: a crewmate with `concurrency` above 1 runs that many tasks at once, each in a worktree of its own made
//! from the crewmate's clone at the task's base and removed when the task ends. A real hostd, a real git repository served
//! from disk, fake agents that report what they found.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::clean_tree::{git, remote, shared_clone};
use super::fixture::{Hooks, daemon, fake_agent, use_agent_bin, wait_task_state};
use super::slot_limits::{
    Guard, group, holding_agent, peak_of, running, send, set_servers_agents, task_of, until_live,
};
use crate::HostClient;

async fn project_crewmate(client: &HostClient, url: &str, concurrency: u64) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Many", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    client
        .call(
            "crewmate_limits_set",
            json!({"id": id, "concurrency": concurrency}),
        )
        .await
        .unwrap();
    id
}

fn entries(dir: &Path) -> usize {
    std::fs::read_dir(dir).map_or(0, |d| d.count())
}

// Acceptance: with `concurrency: 2` two tasks of one crewmate run at once, in two worktrees; neither sees the branch or the
// uncommitted changes of the other; each tree is removed with its task and what it left is kept on a leftover branch.
#[tokio::test(flavor = "multi_thread")]
async fn two_tasks_of_one_crewmate_run_at_once_in_separate_trees_and_neither_sees_the_other() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    let log = tmp.path().join("runs");
    // Each task commits in its tree, says it started, waits until the other did too (so both are alive together), then
    // reports what it sees: its branch, its commits and its README.
    let script = format!(
        r#"LOG={log}
mkdir -p "$LOG/started"
id="${{ATLAS_PANE_KEY##*:}}"
pwd > "$LOG/pwd-$id"
git rev-parse --abbrev-ref HEAD > "$LOG/branch-$id"
echo "edit-$id" >> README.md
git -c user.email=t@t -c user.name=t -c commit.gpgsign=false commit -q -am "work-$id"
touch "$LOG/started/$id"
while [ "$(ls "$LOG/started" | wc -l | tr -d ' ')" -lt 2 ]; do sleep 0.05; done
{{ git log --format=%s; echo --; cat README.md; }} > "$LOG/seen-$id"
"#,
        log = log.display()
    );
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script_after(&script),
    ));
    let client = daemon(&dir).await;
    let id = project_crewmate(&client, &url, 2).await;
    let first = send(&client, &id).await;
    let second = send(&client, &id).await;
    for t in [&first, &second] {
        wait_task_state(&client, &id, t, "done", atlas_core::scaling::HANG).await;
    }

    let read =
        |what: &str, t: &str| std::fs::read_to_string(log.join(format!("{what}-{t}"))).unwrap();
    let tasks_dir = dir.join("crew").join(&id).join("tasks");
    for (me, other) in [(&first, &second), (&second, &first)] {
        // (`/private/var` on macOS: only the end of the path is the same)
        assert!(
            read("pwd", me)
                .trim()
                .ends_with(&format!("crew/{id}/tasks/{me}")),
            "each task works in a tree of its own: {}",
            read("pwd", me)
        );
        assert_eq!(
            read("branch", me).trim(),
            format!("atlas/{id}/task-{me}/main"),
            "on its own branch, at its base"
        );
        let seen = read("seen", me);
        assert!(seen.contains(&format!("work-{me}")), "{seen}");
        assert!(
            !seen.contains(&format!("work-{other}")),
            "saw the other task's commit: {seen}"
        );
        assert!(seen.contains(&format!("edit-{me}")), "{seen}");
        assert!(
            !seen.contains(&format!("edit-{other}")),
            "saw the other task's edit: {seen}"
        );
    }

    // Removed with the task, what it left kept (never discarded) and audited.
    let start = std::time::Instant::now();
    while entries(&tasks_dir) > 0 {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the trees were not removed"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The audit line is the last thing the removal does: the branches are settled once it is there.
    let start = std::time::Instant::now();
    loop {
        let audit = client
            .call("crewmate_audit", json!({"id": id}))
            .await
            .unwrap();
        let saved = audit["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "leftover_saved")
            .count();
        if saved == 2 {
            break;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "{saved} leftover_saved: {audit}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let shared = shared_clone(&dir);
    for t in [&first, &second] {
        let leftover = format!("crew/{id}/leftover-{t}");
        assert!(
            git(&shared, &["show", &format!("{leftover}:README.md")])
                .contains(&format!("edit-{t}")),
            "what the task committed is kept on {leftover}"
        );
        assert!(
            git(
                &shared,
                &["branch", "--list", &format!("atlas/{id}/task-{t}/*")]
            )
            .trim()
            .is_empty(),
            "the task's own branch is gone"
        );
    }
    // The crewmate's own tree was never used.
    assert_eq!(
        git(
            &dir.join("crew").join(&id).join("work"),
            &["status", "--porcelain"]
        ),
        ""
    );
    client.call("shutdown", json!({})).await.ok();
}

// Slot accounting: each concurrent task takes a server slot. With the server at 2 agents and `concurrency: 3`, the third
// task waits "server busy" and the crewmate shows its two running tasks.
#[tokio::test(flavor = "multi_thread")]
async fn concurrent_tasks_each_take_a_server_slot_and_the_extra_one_waits() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    use_agent_bin(&holding_agent(tmp.path()));
    let client = daemon(&tmp.path().join("hostd")).await;
    set_servers_agents(&client, 2).await;
    let id = project_crewmate(&client, &url, 3).await;
    let ts: Vec<String> = {
        let mut v = vec![];
        for _ in 0..3 {
            v.push(send(&client, &id).await);
        }
        v
    };
    // The three race for two slots: whichever lost waits for the server, the other two run.
    let start = std::time::Instant::now();
    loop {
        let mut states = vec![];
        for t in &ts {
            states.push(task_of(&client, &id, t).await);
        }
        let held = |t: &Value| t["state"] == "queued" && t["waiting_for"] == "server busy";
        let live = states.iter().filter(|t| t["state"] == "running").count();
        if live == 2 && states.iter().filter(|t| held(t)).count() == 1 {
            break;
        }
        assert!(start.elapsed() < atlas_core::scaling::HANG, "{states:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    let me = list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id.as_str())
        .unwrap();
    assert_eq!(
        me["running_tasks"].as_array().map(Vec::len),
        Some(3),
        "all three were started by the worker, the third waits for its slot: {me}"
    );
    until_live(tmp.path(), &[id.as_str()], 2).await;
    std::fs::write(tmp.path().join("release"), "").unwrap();
    for t in &ts {
        wait_task_state(&client, &id, t, "done", atlas_core::scaling::HANG).await;
    }
    assert_eq!(peak_of(tmp.path(), &[id.as_str()]), 2);
    client.call("shutdown", json!({})).await.ok();
}

// With the crewmate in a group of one agent, the second concurrent task is held by the group: "group busy".
#[tokio::test(flavor = "multi_thread")]
async fn a_concurrent_task_counts_against_its_group_too() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    use_agent_bin(&holding_agent(tmp.path()));
    let client = daemon(&tmp.path().join("hostd")).await;
    set_servers_agents(&client, 4).await;
    let id = project_crewmate(&client, &url, 2).await;
    let g = group(&client, "Solo", &[&id]).await;
    client
        .call("group_update", json!({"id": g, "max_agents": 1}))
        .await
        .unwrap();
    let first = send(&client, &id).await;
    let second = send(&client, &id).await;
    // Both start at once and race for the one slot: whichever lost waits for its group, the other runs.
    let start = std::time::Instant::now();
    loop {
        let (a, b) = (
            task_of(&client, &id, &first).await,
            task_of(&client, &id, &second).await,
        );
        let held = |t: &Value| t["state"] == "queued" && t["waiting_for"] == "group busy";
        if (held(&a) && b["state"] == "running") || (held(&b) && a["state"] == "running") {
            break;
        }
        assert!(start.elapsed() < atlas_core::scaling::HANG, "{a} {b}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    std::fs::write(tmp.path().join("release"), "").unwrap();
    for t in [&first, &second] {
        wait_task_state(&client, &id, t, "done", atlas_core::scaling::HANG).await;
    }
    client.call("shutdown", json!({})).await.ok();
}

// A crewmate with no Git project has no worktree to give each task: the limit is refused, and tasks stay one at a time.
#[tokio::test(flavor = "multi_thread")]
async fn concurrency_needs_a_git_project_and_stays_within_its_bounds() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let plain = super::fixture::create_crewmate(&client, "Plain").await;
    let e = client
        .call(
            "crewmate_limits_set",
            json!({"id": plain, "concurrency": 2}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("Git project"), "{e:#}");
    let url = remote(tmp.path());
    let id = project_crewmate(&client, &url, 2).await;
    let e = client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 9}))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("at most 8"), "{e:#}");
    // 0 takes it off.
    let v: Value = client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 0}))
        .await
        .unwrap();
    assert!(v.get("limits").is_none(), "{v}");
    client.call("shutdown", json!({})).await.ok();
}

// Restart: two tasks running side by side when hostd stops come back together, each in the worktree it had (never a
// fresh one: its work in progress is there), and finish; the trees are removed with them.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_resumes_each_task_in_its_own_worktree() {
    use crate::crew::store::{CrewStore, TaskState};
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    let log = tmp.path().join("runs");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "sleep 600\nexit 0"));
    let client = daemon(&dir).await;
    let id = project_crewmate(&client, &url, 2).await;
    let first = send(&client, &id).await;
    let second = send(&client, &id).await;
    running(&client, &id, &first).await;
    running(&client, &id, &second).await;
    let tasks_dir = dir.join("crew").join(&id).join("tasks");
    assert_eq!(entries(&tasks_dir), 2, "one worktree per running task");
    // `running` is the stored state, written before the agent is spawned: shutting down between the two leaves an agent
    // that starts after the daemon killed the ones it knew of, and nothing ends it. Wait for both agents to be alive.
    let stopped = super::fixture::hub_of(&dir).await;
    let start = std::time::Instant::now();
    while stopped
        .sessions
        .lock()
        .values()
        .filter(|s| s.exited().is_none())
        .count()
        < 2
    {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "both agents never started"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    // This daemon was stopped in process, so its tasks end and take their trees along (a killed one never gets to), and
    // that goes on in the background: wait until its runner has nothing running (a task is running until its tree is
    // released). A fixed sleep let the removal still run while the trees were put back and the next daemon resumed in
    // them: the resumed task found its tree half removed (`fatal: not a git repository`) or gone, and ran in the
    // crewmate's own tree instead.
    let start = std::time::Instant::now();
    while !stopped.crew.runners.running_tasks(&id).is_empty() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the stopped daemon's tasks never ended"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(entries(&tasks_dir), 0, "their trees went with them");
    // The state a killed daemon leaves: both last recorded as running, their worktrees still there. Put them back.
    let store = CrewStore::new(&dir);
    for t in [&first, &second] {
        let tree = tasks_dir.join(t);
        if !tree.exists() {
            let work = dir.join("crew").join(&id).join("work");
            git(
                &work,
                &["worktree", "add", "-q", "--detach", &tree.to_string_lossy()],
            );
        }
        let mut task = store
            .read_tasks(&id, 100)
            .into_iter()
            .find(|x| x.id == *t)
            .unwrap();
        task.state = TaskState::Running;
        task.started_at = Some(1_700_000_000);
        task.pane = Some(format!("crew:{id}:{t}"));
        store.append_task(&id, &task).unwrap();
    }
    let script = format!(
        "mkdir -p {log}\npwd > {log}/pwd-${{ATLAS_PANE_KEY##*:}}\n",
        log = log.display()
    );
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("back").script_after(&script),
    ));
    let client = daemon(&dir).await;
    for t in [&first, &second] {
        let done = wait_task_state(&client, &id, t, "done", atlas_core::scaling::HANG).await;
        assert_eq!(done["resumed"], true, "{done}");
        let pwd = std::fs::read_to_string(log.join(format!("pwd-{t}"))).unwrap();
        assert!(
            pwd.trim().ends_with(&format!("crew/{id}/tasks/{t}")),
            "resumed in its own tree: {pwd}"
        );
    }
    let start = std::time::Instant::now();
    while entries(&tasks_dir) > 0 {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the trees were not removed"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    client.call("shutdown", json!({})).await.ok();
}

// #835: a task branch that cannot be deleted when its worktree is released (here a stale `.lock` of the ref, which makes git
// refuse) is no reason to fail the end of the task, and it is no longer silent: the audit says which branch and why.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_branch_that_cannot_be_deleted_is_audited_and_the_release_still_succeeds() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    // The agent leaves a stale lock of its own branch in the clone, then commits something (so a leftover is kept too).
    let script = r#"lock="$(git rev-parse --path-format=absolute --git-common-dir)/refs/heads/$(git rev-parse --abbrev-ref HEAD).lock"
touch "$lock"
echo edit >> README.md
"#;
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script_after(script),
    ));
    let client = daemon(&dir).await;
    let id = project_crewmate(&client, &url, 2).await;
    let task = send(&client, &id).await;
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    let start = std::time::Instant::now();
    let (failed, leftover_branch) = loop {
        let audit = client
            .call("crewmate_audit", json!({"id": id}))
            .await
            .unwrap();
        let entries = audit["entries"].as_array().unwrap().clone();
        if let Some(e) = entries
            .iter()
            .find(|e| e["kind"] == "task_branch_delete_failed")
        {
            // leftover_saved is written BEFORE task_branch_delete_failed in release():
            // seeing the delete failure means the leftover must already be there.
            let saved: Vec<&Value> = entries
                .iter()
                .filter(|e| e["kind"] == "leftover_saved")
                .collect();
            assert_eq!(saved.len(), 1, "what the task left is still kept: {audit}");
            let leftover = saved[0]["branch"].as_str().unwrap().to_string();

            // audit is newest-first; leftover_saved is written first (older seq), so it has a higher
            // index; task_branch_delete_failed is written second (newer seq), so it has a lower index.
            let saved_idx = entries
                .iter()
                .position(|e| e["kind"] == "leftover_saved")
                .unwrap();
            let failed_idx = entries
                .iter()
                .position(|e| e["kind"] == "task_branch_delete_failed")
                .unwrap();
            assert!(
                failed_idx < saved_idx,
                "task_branch_delete_failed (idx {failed_idx}) must be newer (lower index) than leftover_saved (idx {saved_idx}) in newest-first audit"
            );
            break (e.clone(), leftover);
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "no task_branch_delete_failed: {audit}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(failed["task_id"], task.as_str());
    let expected_branch = format!("atlas/{id}/task-{task}/main");
    assert_eq!(failed["branch"], expected_branch.as_str());
    assert!(
        failed["error"].as_str().is_some_and(|e| e.contains("lock")),
        "{failed}"
    );
    assert_eq!(
        entries(&dir.join("crew").join(&id).join("tasks")),
        0,
        "the worktree is gone"
    );

    // The leftover branch holds the agent's edit and is in the shared clone.
    let shared = shared_clone(&dir);
    let branches = git(
        &shared,
        &[
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads/crew/",
        ],
    );
    assert!(
        branches.lines().any(|b| b == leftover_branch),
        "leftover branch {leftover_branch} not in clone: {branches}"
    );
    assert!(
        git(&shared, &["show", &format!("{leftover_branch}:README.md")]).contains("edit"),
        "agent's edit is on the leftover branch"
    );

    // The refused task branch is still there (the lock was the reason).
    let still_there = git(&shared, &["branch", "--list", &expected_branch]);
    assert!(
        !still_there.trim().is_empty(),
        "refused branch should still exist: {still_there}"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Until the daemons have a unit of their own (#1003) the owner cannot turn containers on (a setting nothing could honour
// would only make every task of the crewmate fail), and turning them off still works.
#[tokio::test(flavor = "multi_thread")]
async fn turning_containers_on_is_refused_with_the_reason_and_off_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = super::fixture::create_crewmate(&client, "C").await;
    let e = client
        .call(
            "crewmate_limits_set",
            serde_json::json!({"id": id, "containers": true}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("issues/1003"), "{e:#}");
    client
        .call(
            "crewmate_limits_set",
            serde_json::json!({"id": id, "containers": false}),
        )
        .await
        .unwrap();
    client.call("shutdown", serde_json::json!({})).await.ok();
}

// A crewmate that the build offering containers left with them on has them turned off when hostd loads it (nothing could start
// its daemon, so each of its tasks would fail), with one audit line, and not again.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_left_with_containers_on_has_them_turned_off_once_and_audited() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Legacy").await;
    let hub = super::fixture::hub_of(&dir).await;
    hub.crew
        .store
        .update_crewmate_limits(&id, |l| l.containers = Some(true))
        .unwrap();
    crate::crew::containers::clear_unavailable(&hub.crew.store, &hub.crew.audit);
    assert_eq!(hub.crew.store.crewmate_limits(&id).containers, None);
    crate::crew::containers::clear_unavailable(&hub.crew.store, &hub.crew.audit);
    let v: serde_json::Value = client
        .call(
            "crewmate_audit",
            serde_json::json!({"id": id, "kind": "containers_disabled"}),
        )
        .await
        .unwrap();
    let entries = v["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{v}");
    assert!(
        entries[0]["reason"]
            .as_str()
            .is_some_and(|r| r.contains("issues/1003"))
            || entries[0].to_string().contains("issues/1003"),
        "{v}"
    );
    client.call("shutdown", serde_json::json!({})).await.ok();
}
