//! Pull requests that are ready (#1236) and watched ones (#1247), through a real hostd and a fake GitHub.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{Value, json};

use super::clean_tree::git;
use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin,
};
use super::github_e2e::{tasks_of, until};
use super::github_fake::{FakeGithub, Write};
use super::members::{code, connection_of, member, run};
use crate::HostClient;
use crate::crew::github::TEST_GITHUB_API;
use crate::crew::store::{CrewStore, Review, Task, TaskState};
use crate::crew::triggers::TEST_GITHUB_POLL;

const URL: &str = "https://github.com/o/r/pull/";

fn pull(n: u64, sha: &str) -> Value {
    json!({"number": n, "title": format!("Change {n}"), "state": "open", "draft": false, "mergeable": true,
           "mergeable_state": "clean", "node_id": format!("PR_{n}"), "author_association": "MEMBER",
           "user": {"login": "nami-bot"}, "head": {"sha": sha, "ref": format!("work-{n}")},
           "base": {"ref": "main", "repo": {"default_branch": "main", "allow_squash_merge": true}}})
}

/// GitHub as an installed app sees pull request `n` at `sha`, its one check `conclusion`.
fn stage(api: &FakeGithub, n: u64, sha: &str, conclusion: &str) {
    let pr = pull(n, sha);
    api.app
        .lock()
        .insert(format!("o/r/pulls/{n}"), Ok(pr.clone()));
    api.stage(&format!("pulls/{n}"), pr);
    api.stage(
        &format!("commits/{sha}/check-runs?per_page=100&page=1"),
        json!({"total_count": 1, "check_runs": [
            {"name": "test", "status": "completed", "conclusion": conclusion, "head_sha": sha}]}),
    );
    api.stage(&format!("commits/{sha}/status"), json!({"total_count": 0}));
    api.stage("rules/branches/main", json!([]));
    api.stage_error(
        "branches/main/protection/required_status_checks",
        "404 Not Found",
    );
}

/// A finished task of `crewmate` whose review names pull request `n`.
fn opened(dir: &std::path::Path, crewmate: &str, n: u64) -> String {
    let store = CrewStore::new(dir);
    let mut t = Task::new("test", "fix it");
    t.state = TaskState::Done;
    t.ts += n;
    t.review = Some(Review {
        pr_url: Some(format!("{URL}{n}")),
        ..Review::default()
    });
    store.append_task(crewmate, &t).unwrap();
    t.id
}

async fn ready(client: &HostClient) -> Vec<Value> {
    client.call("crew_prs_ready", json!({})).await.unwrap()["prs"]
        .as_array()
        .unwrap()
        .clone()
}

async fn press(client: &HostClient, prs: &[(u64, &str)], dry_run: bool) -> Vec<Value> {
    let prs: Vec<Value> = prs
        .iter()
        .map(|(n, head)| json!({"url": format!("{URL}{n}"), "head": head}))
        .collect();
    client
        .call("crew_prs_merge", json!({"prs": prs, "dry_run": dry_run}))
        .await
        .unwrap()["results"]
        .as_array()
        .unwrap()
        .clone()
}

/// The `merge_ready` entry the desktop and the phone read, ids and clocks fixed.
async fn fixture(client: &HostClient, crewmate: &str) {
    let mut list = client.call("crew_attention", json!({})).await.unwrap();
    let mut text = list.to_string().replace(crewmate, "crewmate-1");
    for (i, p) in list["entries"][0]["prs"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        text = text.replace(p["task_id"].as_str().unwrap(), &format!("t{}", i + 1));
    }
    list = serde_json::from_str(&text).unwrap();
    for e in list["entries"].as_array_mut().unwrap() {
        e["since"] = json!(1_772_452_800u64);
        e["age_s"] = json!(60);
    }
    super::contract::check("crew_attention_merge_ready.json", &list);
}

#[tokio::test(flavor = "multi_thread")]
async fn merge_all_merges_what_it_can_and_never_a_moved_head() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 1, "a1", "success");
    stage(&api, 2, "b1", "failure");
    stage(&api, 3, "c1", "success");
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    for n in [1, 2, 3] {
        opened(&dir, &id, n);
    }

    let prs = ready(&client).await;
    assert_eq!(prs.len(), 3, "{prs:?}");
    assert_eq!(prs[0]["ready"], true, "{prs:?}");
    assert_eq!(
        prs[1]["blocker"],
        json!({"code": "checks_failed", "detail": "test"})
    );
    let entry = client.call("crew_attention", json!({})).await.unwrap()["entries"][0].clone();
    assert_eq!(entry["kind"], "merge_ready", "{entry}");
    assert_eq!(entry["ready"], 2, "{entry}");
    fixture(&client, &id).await;

    // The third moved between the list and the press.
    stage(&api, 3, "c2", "success");
    let dry = press(&client, &[(1, "a1")], true).await;
    assert_eq!(dry[0]["outcome"], "would_merge", "{dry:?}");
    assert!(api.app_writes.lock().is_empty());

    let results = press(&client, &[(1, "a1"), (2, "b1"), (3, "c1")], false).await;
    assert_eq!(results[0]["outcome"], "merged", "{results:?}");
    assert_eq!(results[1]["code"], "checks_failed", "{results:?}");
    assert_eq!(results[2]["code"], "moved", "{results:?}");
    let writes = api.app_writes.lock().clone();
    assert_eq!(
        writes,
        vec![(
            "PUT".to_string(),
            "repos/o/r/pulls/1/merge".to_string(),
            json!({"sha": "a1", "merge_method": "squash"})
        )]
    );
    let audit = client
        .call("crewmate_audit", json!({"id": id, "kind": "pr_merged"}))
        .await
        .unwrap();
    let entries = audit["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{audit}");
    assert_eq!(entries[0]["head"], "a1", "{audit}");
    let verify = client.call("crew_audit_verify", json!({})).await.unwrap();
    for log in verify["logs"].as_array().unwrap() {
        assert!(
            ["ok", "empty"].contains(&log["report"]["status"].as_str().unwrap()),
            "{verify}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_no_app_covers_is_listed_and_not_merged() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 1, "a1", "success");
    api.app.lock().clear();
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    opened(&dir, &id, 1);

    let prs = ready(&client).await;
    assert_eq!(prs[0]["can_merge"], false, "{prs:?}");
    let results = press(&client, &[(1, "a1")], false).await;
    assert_eq!(results[0]["code"], "no_app", "{results:?}");
    assert!(api.app_writes.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_presses_merge() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 1, "a1", "success");
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    opened(&dir, &id, 1);
    member(&client, &hub, "Bia", "operator", None, "node-bia").await;
    let args = json!({"prs": [{"url": format!("{URL}1"), "head": "a1"}]});

    let r = run(
        &hub,
        connection_of(&hub, "node-bia"),
        "crew_prs_merge",
        args.clone(),
    )
    .await;
    assert_eq!(code(&r), crate::crew::members::FORBIDDEN, "{r:?}");
    let Err(atlas_core::progress::Failure::Coded(c)) = r else {
        unreachable!()
    };
    assert_eq!(c.args["role"], "operator");

    let conn = hub.fresh_conn_id();
    hub.set_origin(conn, format!("crewmate:{id}"));
    let r = run(&hub, conn, "crew_prs_merge", args).await;
    assert_eq!(code(&r), "crew.approval.forbidden", "{r:?}");
    assert!(api.app_writes.lock().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_watched_pr_gets_one_task_for_its_failed_commit_and_ends_when_closed() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 7, "a1", "failure");
    stage(&api, 8, "z1", "failure");
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("fixed").script(),
    ));

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    let origin = opened(&dir, &id, 7);
    client
        .call(
            "crewmate_pr_watch",
            json!({"crewmate": id, "repo": "o/r", "number": 7, "enabled": true}),
        )
        .await
        .unwrap();

    let task = until("the failed check to start a task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["id"] != origin.as_str())
    })
    .await;
    assert_eq!(task["origin"]["number"], 7, "{task}");
    assert_eq!(task["origin"]["kind"], "ci_failed", "{task}");
    assert_eq!(
        CrewStore::new(&dir)
            .task(&id, &origin)
            .unwrap()
            .subject
            .as_deref(),
        Some("github:o/r#7")
    );
    // Several more polls of the same commit, and nothing of PR 8.
    let asked = api.reads().len();
    until("three more polls", async || {
        (api.reads().len() > asked + 3).then_some(())
    })
    .await;
    assert_eq!(tasks_of(&client, &id).await.len(), 2);

    let mut closed = pull(7, "a1");
    closed["state"] = json!("closed");
    closed["merged"] = json!(true);
    api.stage("pulls/7", closed);
    until("the watch to end", async || {
        let list = client.call("crewmate_list", json!({})).await.unwrap();
        list["crewmates"][0]["triggers"]
            .as_array()
            .is_none_or(Vec::is_empty)
            .then_some(())
    })
    .await;
    // Recorded after the watch is gone from the list.
    let ended = until("the end of the watch in the audit", async || {
        let audit = client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": "pr_watch_ended"}),
            )
            .await
            .unwrap();
        audit["entries"].as_array()?.first().cloned()
    })
    .await;
    assert_eq!(ended["reason"], "merged", "{ended}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_report_and_a_push_ask_github_nothing_and_a_client_reading_the_list_asks_once() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 1, "a1", "success");
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    opened(&dir, &id, 1);
    let rounds = || hub.crew.merge_ready.rounds.load(Ordering::SeqCst);

    client
        .call(
            "crew_value",
            json!({"since": crate::crew::now_s() - 3600, "until": crate::crew::now_s(), "lookup": false}),
        )
        .await
        .unwrap();
    hub.crew.attention.settle(&hub);
    assert_eq!(rounds(), 0);

    client.call("crew_attention", json!({})).await.unwrap();
    client.call("crew_attention", json!({})).await.unwrap();
    assert_eq!(rounds(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_review_comment_wakes_the_watch_of_its_pull_request_only() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    for (n, sha) in [(7, "a1"), (8, "z1")] {
        stage(&api, n, sha, "success");
        api.issues.lock().insert(
            n,
            json!({"number": n, "title": format!("Change {n}"), "author_association": "MEMBER",
                   "user": {"login": "nami-bot"}}),
        );
        api.review_comments.lock().insert(
            n * 100,
            json!({"id": n * 100, "body": "O(n^2) loop", "path": "src/a.rs", "line": 4,
                   "author_association": "MEMBER", "user": {"login": "dev"}}),
        );
    }
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("fixed").script(),
    ));

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    client
        .call(
            "crewmate_pr_watch",
            json!({"crewmate": id, "repo": "o/r", "number": 7, "enabled": true}),
        )
        .await
        .unwrap();
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    let watch = list["crewmates"][0]["triggers"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let seen = dir
        .join("crew")
        .join(&id)
        .join(format!("{watch}_seen.jsonl"));
    until("the watch's baseline", async || seen.exists().then_some(())).await;

    let comment = |n: u64| {
        json!({"id": format!("r{n}"), "type": "PullRequestReviewCommentEvent", "payload": {
            "action": "created",
            "pull_request": {"number": n, "title": format!("Change {n}"), "head": {"ref": format!("work-{n}")}},
            "comment": {"id": n * 100, "user": {"login": "dev"}}}})
    };
    // Newest first, so PR 8's is decided before PR 7's: once 7 has its task, 8 has been looked at.
    *api.events.lock() = vec![comment(7), comment(8)];
    until("the comment to start a task", async || {
        (!tasks_of(&client, &id).await.is_empty()).then_some(())
    })
    .await;
    let tasks = tasks_of(&client, &id).await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0]["origin"]["number"], 7, "{tasks:?}");
    assert_eq!(tasks[0]["origin"]["kind"], "pr_review_comment", "{tasks:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repository_with_a_merge_queue_is_enqueued_at_the_head_shown() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 1, "a1", "success");
    api.stage("rules/branches/main", json!([{"type": "merge_queue"}]));
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    opened(&dir, &id, 1);

    let results = press(&client, &[(1, "a1")], false).await;
    assert_eq!(results[0]["outcome"], "queued", "{results:?}");
    let writes = api.app_writes.lock().clone();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(
        (writes[0].0.as_str(), writes[0].1.as_str()),
        ("POST", "graphql")
    );
    assert!(
        writes[0].2["query"]
            .as_str()
            .unwrap()
            .contains("enqueuePullRequest")
    );
    assert_eq!(
        writes[0].2["variables"],
        json!({"id": "PR_1", "head": "a1"})
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stacked_pull_request_waits_for_its_base_and_is_retargeted_after_it_merges() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 2, "b1", "success");
    let mut stacked = pull(2, "b1");
    stacked["base"]["ref"] = json!("work-1");
    api.app.lock().insert("o/r/pulls/2".into(), Ok(stacked));
    api.stage("rules/branches/work-1", json!([]));
    api.stage_error(
        "branches/work-1/protection/required_status_checks",
        "404 Not Found",
    );
    let under = "pulls?head=o:work-1&state=all&per_page=1";
    api.stage(
        under,
        json!([{"number": 1, "state": "open", "base": {"ref": "main"}}]),
    );
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    opened(&dir, &id, 2);

    let results = press(&client, &[(2, "b1")], false).await;
    assert_eq!(results[0]["code"], "stacked", "{results:?}");
    assert!(api.app_writes.lock().is_empty());

    api.stage(
        under,
        json!([{"number": 1, "state": "closed", "merged_at": "2026-12-01T00:00:00Z", "base": {"ref": "main"}}]),
    );
    let results = press(&client, &[(2, "b1")], false).await;
    assert_eq!(results[0]["code"], "retargeted", "{results:?}");
    assert_eq!(
        api.app_writes.lock().clone(),
        vec![(
            "PATCH".to_string(),
            "repos/o/r/pulls/2".to_string(),
            json!({"base": "main"})
        )]
    );
}

/// Whether the crew's numbers count the entry as something that needs the owner.
async fn needs_you_now(client: &HostClient) -> u64 {
    let report = client
        .call(
            "crew_value",
            json!({"since": crate::crew::now_s() - 3600, "until": crate::crew::now_s(), "lookup": false}),
        )
        .await
        .unwrap();
    report["needs_you"]["now"]["count"]
        .as_u64()
        .unwrap_or_else(|| panic!("{report}"))
}

// Blocked ones are not merged yet, so the entry stays and says why; with nothing to press it asks for no attention.
#[tokio::test(flavor = "multi_thread")]
async fn a_repository_with_only_blocked_pull_requests_is_listed_and_asks_for_nothing() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 1, "a1", "success");
    stage(&api, 2, "b1", "success");
    let mut draft = pull(1, "a1");
    draft["draft"] = json!(true);
    let mut conflict = pull(2, "b1");
    conflict["mergeable"] = json!(false);
    conflict["mergeable_state"] = json!("dirty");
    api.app.lock().insert("o/r/pulls/1".into(), Ok(draft));
    api.app.lock().insert("o/r/pulls/2".into(), Ok(conflict));
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    opened(&dir, &id, 1);
    opened(&dir, &id, 2);

    let prs = ready(&client).await;
    assert_eq!(prs[0]["blocker"]["code"], "draft", "{prs:?}");
    assert_eq!(
        prs[1]["blocker"],
        json!({"code": "conflicts", "detail": "main"})
    );
    let list = client.call("crew_attention", json!({})).await.unwrap();
    let entry = &list["entries"][0];
    assert_eq!(entry["kind"], "merge_ready", "{list}");
    assert_eq!(entry["ready"], 0, "{list}");
    assert_eq!(entry["prs"].as_array().map(Vec::len), Some(2), "{list}");
    assert_eq!(needs_you_now(&client).await, 0);
}

// The switch off takes the automation away, and the pull request is no longer told to anybody.
#[tokio::test(flavor = "multi_thread")]
async fn turning_the_watch_off_removes_its_automation() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 7, "a1", "success");
    *TEST_GITHUB_API.lock() = Some(api.clone());

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    let set =
        |enabled: bool| json!({"crewmate": id, "repo": "o/r", "number": 7, "enabled": enabled});
    client.call("crewmate_pr_watch", set(true)).await.unwrap();
    let mut list = client.call("crewmate_list", json!({})).await.unwrap();
    let mut trigger = list["crewmates"][0]["triggers"][0].take();
    assert_eq!(trigger["kind"]["pr"], 7, "{trigger}");
    // What the desktop and the phone read to show the switch on (`testdata/crew/`).
    trigger["id"] = json!("watch-1");
    super::contract::check("crew_pr_watch.json", &json!({"triggers": [trigger]}));

    let off = client.call("crewmate_pr_watch", set(false)).await.unwrap();
    assert_eq!(off["watching"], false, "{off}");
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    assert!(
        list["crewmates"][0]["triggers"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{list}"
    );
}

/// A clone of a bare repository that has `main` and the pull request's branch `work-7`.
fn pr_checkout(tmp: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let (bare, work) = (tmp.join("origin.git"), tmp.join("work"));
    git(tmp, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
    git(tmp, &["clone", "-q", "origin.git", "work"]);
    for (key, value) in [
        ("user.email", "nami@example.com"),
        ("user.name", "Nami"),
        ("commit.gpgsign", "false"),
    ] {
        git(&work, &["config", key, value]);
    }
    std::fs::write(work.join("a.rs"), "slow\n").unwrap();
    git(&work, &["add", "a.rs"]);
    git(&work, &["commit", "-qm", "base"]);
    git(&work, &["push", "-q", "origin", "HEAD:main", "HEAD:work-7"]);
    (bare, work)
}

// What the watch's task is told lets an agent do both halves: a clear comment is fixed, pushed to the pull request's
// branch and explained there; an unclear one asks the owner and changes nothing. The agent is a script that only acts on
// the instructions it was given: it pushes only when told the branch, and asks only when told to ask.
#[tokio::test(flavor = "multi_thread")]
async fn a_clear_review_comment_ends_in_a_push_and_a_comment_and_an_unclear_one_asks() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (bare, work) = pr_checkout(tmp.path());
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage(&api, 7, "a1", "success");
    api.issues.lock().insert(
        7,
        json!({"number": 7, "title": "Change 7", "author_association": "MEMBER", "user": {"login": "nami-bot"}}),
    );
    for (cid, body) in [
        (700, "O(n^2) loop, use a set"),
        (701, "Should this be renamed?"),
    ] {
        api.review_comments.lock().insert(
            cid,
            json!({"id": cid, "body": body, "path": "a.rs", "line": 1,
                   "author_association": "MEMBER", "user": {"login": "dev"}}),
        );
    }
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    let ask = Hooks::new()
        .done("Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Rename it?\",\"options\":[\"yes\",\"no\"]}")
        .script();
    let fix = Hooks::new()
        .shell(
            "git fetch -q origin work-7 && git checkout -q work-7 && echo fast > a.rs && \
             git commit -qam 'use a set' && git push -q origin work-7",
        )
        .done("Used a set, so the loop is linear now.")
        .script();
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &format!(
            "case \"$*\" in\n*'Should this be renamed?'*)\ncase \"$*\" in *'ask with ask_user'*) : ;; *) exit 1 ;; esac\n\
             {ask}\n;;\nesac\n\
             case \"$*\" in *'git fetch origin work-7 && git checkout work-7'*) : ;; *) exit 1 ;; esac\n{fix}"
        ),
    ));

    let client = daemon(&dir).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Nami", "role": "r", "agent": "claude", "approval": "auto", "workdir": work}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    client
        .call(
            "crewmate_pr_watch",
            json!({"crewmate": id, "repo": "o/r", "number": 7, "enabled": true}),
        )
        .await
        .unwrap();
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    let watch = list["crewmates"][0]["triggers"][0]["id"].as_str().unwrap();
    let seen = dir
        .join("crew")
        .join(&id)
        .join(format!("{watch}_seen.jsonl"));
    until("the watch's baseline", async || seen.exists().then_some(())).await;
    let comment = |cid: u64| {
        json!({"id": format!("r{cid}"), "type": "PullRequestReviewCommentEvent", "payload": {
            "action": "created",
            "pull_request": {"number": 7, "title": "Change 7", "head": {"ref": "work-7"}},
            "comment": {"id": cid, "user": {"login": "dev"}}}})
    };

    *api.events.lock() = vec![comment(700)];
    until("the clear comment's task to finish", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["state"] == "done")
    })
    .await;
    assert_eq!(
        git(&bare, &["log", "-1", "--format=%s", "work-7"]).trim(),
        "use a set"
    );
    until("the explanation on the pull request", async || {
        api.writes
            .lock()
            .iter()
            .any(|w| {
                matches!(w, Write::Create { number: 7, body } | Write::Edit { body, .. }
                    if body.contains("the loop is linear now"))
            })
            .then_some(())
    })
    .await;

    let pushed = git(&bare, &["rev-parse", "work-7"]);
    *api.events.lock() = vec![comment(701), comment(700)];
    let asked = until("the unclear comment to ask", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["state"] == "waiting_action")
    })
    .await;
    assert_eq!(asked["action"]["question"], "Rename it?", "{asked}");
    assert_eq!(git(&bare, &["rev-parse", "work-7"]), pushed);
}
