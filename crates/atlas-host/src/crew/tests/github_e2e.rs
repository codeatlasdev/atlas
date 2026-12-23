//! GitHub in and out, end to end (issue #204): a real hostd polls a fake GitHub, a collaborator's
//! mention starts a task that carries its GitHub origin as structured fields, the crewmate posts a
//! reply comment, edits it with the result and the PR link, and the same comment never starts a
//! second task. A fake agent stands in for the engine; no network.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin};
use super::github_fake::{FakeGithub, Write};
use crate::HostClient;
use crate::crew::github::{PullRequest, REPLY_MARKER, TEST_GITHUB_API};
use crate::crew::triggers::TEST_GITHUB_POLL;

fn mention_event(event_id: &str, comment_id: u64) -> Value {
    json!({"id": event_id, "type": "IssueCommentEvent", "payload": {
        "action": "created",
        "issue": {"number": 7, "title": "Crash on start", "user": {"login": "someone"}},
        "comment": {"id": comment_id, "body": "@nami please fix it", "user": {"login": "dev"}}}})
}

fn seeded() -> Arc<FakeGithub> {
    let f = Arc::new(FakeGithub::new("nami-bot"));
    f.issues.lock().insert(
        7,
        json!({"number": 7, "title": "Crash on start", "body": "null pointer in parse()",
               "author_association": "MEMBER", "user": {"login": "someone"}}),
    );
    f.comments.lock().insert(
        100,
        json!({"id": 100, "body": "@nami please fix it", "author_association": "COLLABORATOR",
               "user": {"login": "dev"}}),
    );
    f
}

/// Add the GitHub automation, the way a user does: a new trigger starts at the head of the feed (what
/// GitHub already lists is history), so the feed the test staged is held back until the baseline
/// is written, then it is "what happened after".
pub(super) async fn watch_repo(
    client: &HostClient,
    dir: &std::path::Path,
    api: &FakeGithub,
    id: &str,
    extra: Value,
) {
    let staged = std::mem::take(&mut *api.events.lock());
    let mut kind =
        json!({"type": "github", "repo": "o/r", "events": ["mention"], "handle": "nami"});
    for (k, v) in extra.as_object().unwrap() {
        kind[k] = v.clone();
    }
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "gh", "kind": kind, "enabled": true, "prompt": "Handle this: {{event}}"}]}),
        )
        .await
        .unwrap();
    let seen = dir.join("crew").join(id).join("gh_seen.jsonl");
    until("the new trigger's baseline", async || {
        seen.exists().then_some(())
    })
    .await;
    *api.events.lock() = staged;
}

pub(super) async fn tasks_of(client: &HostClient, id: &str) -> Vec<Value> {
    client
        .call("crewmate_tasks", json!({"id": id, "limit": 20}))
        .await
        .unwrap()["tasks"]
        .as_array()
        .unwrap()
        .clone()
}

pub(super) async fn until<T>(what: &str, mut f: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mention_starts_a_task_with_its_origin_replies_and_finishes_with_the_pr_link() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = seeded();
    api.prs.lock().insert(
        "fix/crash".into(),
        PullRequest {
            number: 12,
            url: "https://github.com/o/r/pull/12".into(),
        },
    );
    api.events.lock().push(mention_event("ev-1", 100));
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    let agent = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .sleep(1)
            .done("Fixed parse(), PR opened.")
            .script(),
    );
    use_agent_bin(&agent);

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    watch_repo(&client, &dir, &api, &id, json!({})).await;

    let task = until("the mention to become a finished task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["state"] == "done")
    })
    .await;

    // Structured origin on the task, not parsed from the prompt.
    assert_eq!(task["origin"]["repo"], "o/r", "{task}");
    assert_eq!(task["origin"]["number"], 7);
    assert_eq!(task["origin"]["comment_id"], 100);
    assert_eq!(task["origin"]["kind"], "mention");
    assert!(
        task["origin"]["reply_comment_id"].as_u64().is_some(),
        "the comment is remembered: {task}"
    );
    // The prompt carries issue and comment, quoted behind the untrusted wrapper.
    let prompt = task["prompt"].as_str().unwrap();
    for needle in [
        "Crash on start",
        "null pointer in parse()",
        "@nami please fix it",
    ] {
        assert!(prompt.contains(needle), "{needle}: {prompt}");
    }
    assert!(prompt.contains(crate::crew::triggers::UNTRUSTED_PREAMBLE_MARK));
    assert_eq!(
        task["no_auto"], true,
        "a stranger-writable task runs as ask"
    );

    // The reply: created once, edited to the end, the first body says working, the last has the result.
    let w = until("the final edit", async || {
        let w = api.writes();
        w.iter()
            .any(|x| matches!(x, Write::Edit { body, .. } if body.contains("Fixed parse()")))
            .then_some(w)
    })
    .await;
    assert_eq!(
        w.iter()
            .filter(|x| matches!(x, Write::Create { .. }))
            .count(),
        1,
        "{w:?}"
    );
    let Write::Create { number, body } = &w[0] else {
        panic!("{w:?}")
    };
    assert_eq!(*number, 7);
    assert!(body.contains("Working on it") && body.contains(REPLY_MARKER));
    let Write::Edit { comment_id, body } = w.last().unwrap() else {
        panic!("{w:?}")
    };
    assert_eq!(
        Some(*comment_id),
        task["origin"]["reply_comment_id"].as_u64()
    );
    assert!(body.contains("Fixed parse(), PR opened."), "{body}");
    // The PR link needs the branch: the mention carries none, so none is invented.
    assert!(!body.contains("pull/"), "{body}");

    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// A mention starts a task of a crewmate on a project whose `.atlas/crew.yaml` is `profile`; the comment's bodies, in order.
async fn comment_bodies_for_profile(profile: &str) -> Vec<String> {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let proj = super::guards::project(tmp.path());
    std::fs::create_dir_all(proj.join(".atlas")).unwrap();
    std::fs::write(proj.join(".atlas/crew.yaml"), profile).unwrap();
    let api = seeded();
    api.events.lock().push(mention_event("ev-1", 100));
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    let agent = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().sleep(1).done("Fixed parse().").script(),
    );
    use_agent_bin(&agent);

    let client = daemon(&dir).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Nami", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "path", "path": proj.to_string_lossy()}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    watch_repo(&client, &dir, &api, &id, json!({})).await;
    until("the finished task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["state"] == "done")
    })
    .await;
    let bodies = until("the final edit", async || {
        let bodies: Vec<String> = api
            .writes()
            .into_iter()
            .map(|w| match w {
                Write::Create { body, .. } | Write::Edit { body, .. } => body,
            })
            .collect();
        bodies
            .last()
            .is_some_and(|b| b.contains("Fixed parse()."))
            .then_some(bodies)
    })
    .await;
    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
    bodies
}

// #1324: a project that sets `language: pt-BR` reads Atlas's words in Portuguese, from the first comment to the last; the
// agent's own result stays as it wrote it.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_with_language_pt_br_gets_its_comment_in_portuguese() {
    let bodies = comment_bodies_for_profile("language: pt-BR\n").await;
    let (first, last) = (bodies.first().unwrap(), bodies.last().unwrap());
    assert!(first.contains("Trabalhando nisso."), "{first}");
    assert!(last.contains("Concluído.\n\nFixed parse()."), "{last}");
    for b in &bodies {
        assert!(!b.contains("Working on it") && !b.contains("Done."), "{b}");
    }
}

// A project whose profile says nothing about a language gets the comment it always had.
#[tokio::test(flavor = "multi_thread")]
async fn a_project_without_a_language_gets_its_comment_in_english() {
    let bodies = comment_bodies_for_profile("done: [docs updated]\n").await;
    assert!(bodies.first().unwrap().contains("Working on it."));
    assert!(bodies.last().unwrap().contains("Done.\n\nFixed parse()."));
}

// Incident guarded: GitHub lists an event until it ages out; every poll sees it again.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_comment_never_starts_two_tasks_and_a_strangers_never_starts_one() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = seeded();
    api.comments.lock().insert(
        101,
        json!({"id": 101, "body": "@nami do evil", "author_association": "NONE", "user": {"login": "rando"}}),
    );
    // The same event twice in one feed, then a stranger's.
    api.events.lock().extend([
        mention_event("ev-1", 100),
        mention_event("ev-1", 100),
        mention_event("ev-2", 101),
    ]);
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    let agent = fake_agent(tmp.path(), "claude", &Hooks::new().done("ok").script());
    use_agent_bin(&agent);

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    watch_repo(&client, &dir, &api, &id, json!({})).await;

    until("the one task", async || {
        tasks_of(&client, &id)
            .await
            .iter()
            .any(|t| t["state"] == "done")
            .then_some(())
    })
    .await;
    // Let several more polls see the same events again.
    tokio::time::sleep(Duration::from_millis(800)).await;
    let tasks = tasks_of(&client, &id).await;
    assert_eq!(tasks.len(), 1, "one comment, one task: {tasks:?}");
    assert_eq!(tasks[0]["origin"]["comment_id"], 100);
    assert!(
        api.writes()
            .iter()
            .all(|w| matches!(w, Write::Create { number: 7, .. } | Write::Edit { .. })),
        "{:?}",
        api.writes()
    );
    assert_eq!(
        api.writes()
            .iter()
            .filter(|w| matches!(w, Write::Create { .. }))
            .count(),
        1,
        "the stranger got no reply either"
    );

    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The crew's own reply is a comment on the same issue and carries the handle in its text: it must
// not loop back as a task, with or without the login.
#[tokio::test(flavor = "multi_thread")]
async fn the_reply_the_crew_posted_does_not_trigger_it_again() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = seeded();
    api.events.lock().push(mention_event("ev-1", 100));
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    let agent = fake_agent(tmp.path(), "claude", &Hooks::new().done("ok").script());
    use_agent_bin(&agent);

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    watch_repo(&client, &dir, &api, &id, json!({})).await;
    until("the task", async || {
        tasks_of(&client, &id)
            .await
            .iter()
            .any(|t| t["state"] == "done")
            .then_some(())
    })
    .await;

    // GitHub now lists our own reply (by the marker, under another login) as a new event.
    let own = format!("{REPLY_MARKER}\nDone. @nami fixed it");
    api.comments.lock().insert(
        9001,
        json!({"id": 9001, "body": own, "author_association": "MEMBER", "user": {"login": "someone-else"}}),
    );
    api.events.lock().push(
        json!({"id": "ev-own", "type": "IssueCommentEvent", "payload": {
        "action": "created",
        "issue": {"number": 7, "title": "t", "user": {"login": "someone"}},
        "comment": {"id": 9001, "body": own, "user": {"login": "someone-else"}}}}),
    );
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(tasks_of(&client, &id).await.len(), 1);

    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A review comment names the PR's branch, so when the agent has pushed to it the PR link is found.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_comment_task_finishes_with_the_pr_link_of_its_branch() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    api.issues.lock().insert(
        12,
        json!({"number": 12, "title": "Add parser", "body": "b", "author_association": "MEMBER",
               "user": {"login": "someone"}}),
    );
    api.review_comments.lock().insert(
        200,
        json!({"id": 200, "body": "O(n^2) loop", "path": "src/parse.rs", "line": 42,
               "author_association": "OWNER", "user": {"login": "dev"}}),
    );
    api.prs.lock().insert(
        "feat/parser".into(),
        PullRequest {
            number: 12,
            url: "https://github.com/o/r/pull/12".into(),
        },
    );
    api.events.lock().push(
        json!({"id": "r1", "type": "PullRequestReviewCommentEvent", "payload": {
        "action": "created",
        "pull_request": {"number": 12, "title": "Add parser", "head": {"ref": "feat/parser"}},
        "comment": {"id": 200, "body": "O(n^2) loop", "path": "src/parse.rs", "line": 42,
                    "user": {"login": "dev"}}}}),
    );
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    let agent = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("Made the loop linear.").script(),
    );
    use_agent_bin(&agent);

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["pr_review_comment"]}),
    )
    .await;

    let task = until("the review task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["state"] == "done")
    })
    .await;
    assert_eq!(task["origin"]["kind"], "pr_review_comment");
    assert_eq!(task["origin"]["branch"], "feat/parser");
    assert!(task["prompt"].as_str().unwrap().contains("src/parse.rs"));
    let w = until("the final edit", async || {
        let w = api.writes();
        w.iter()
            .any(|x| matches!(x, Write::Edit { body, .. } if body.contains("pull/12")))
            .then_some(w)
    })
    .await;
    let Write::Edit { body, .. } = w.last().unwrap() else {
        panic!("{w:?}")
    };
    assert!(
        body.contains("Made the loop linear.") && body.contains("https://github.com/o/r/pull/12"),
        "{body}"
    );

    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The agent dies: the comment says so instead of staying on "Working on it" forever.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_task_edits_the_comment_with_the_error() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = seeded();
    api.events.lock().push(mention_event("ev-1", 100));
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    // Exits 3 without ever reporting done.
    let agent = fake_agent(tmp.path(), "claude", "exit 3");
    use_agent_bin(&agent);

    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    watch_repo(&client, &dir, &api, &id, json!({})).await;

    let task = until("the failed task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["state"] == "failed")
    })
    .await;
    let err = task["error"].as_str().unwrap().to_string();
    let w = until("the failure edit", async || {
        let w = api.writes();
        w.iter()
            .any(|x| matches!(x, Write::Edit { body, .. } if body.contains("Failed")))
            .then_some(w)
    })
    .await;
    let Write::Edit { body, .. } = w.last().unwrap() else {
        panic!("{w:?}")
    };
    assert!(
        body.contains(&err),
        "the comment carries the task's error {err:?}: {body}"
    );

    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// ─── ci_passed and pr_synchronize without a GitHub App: the poll (#803) ──────────────────────────────────────────────

use super::github_pr_events::{
    BRANCH, HEAD, NUMBER, REPO as PR_REPO, branch_query, pull, push_event, run, stage_runs,
    stage_world,
};

/// A hostd polling the fake GitHub every 100 ms as it would every 2 minutes, with `api` as GitHub.
async fn polling_hostd(
    tmp: &tempfile::TempDir,
    api: &Arc<FakeGithub>,
) -> (HostClient, std::path::PathBuf, String) {
    let dir = tmp.path().join("hostd");
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    (client, dir, id)
}

fn reset() {
    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
}

fn check_run_reads(api: &FakeGithub) -> usize {
    api.reads()
        .iter()
        .filter(|p| p.contains("/check-runs"))
        .count()
}

async fn seen_of(dir: &std::path::Path, id: &str) -> String {
    std::fs::read_to_string(dir.join("crew").join(id).join("gh_seen.jsonl")).unwrap_or_default()
}

// Acceptance of #803 without an App (the maintainers' poll fallback): the checks of an open PR's head commit are looked
// up on the poll; one `ci_passed` task starts when they have all passed, not before, and never a second for that
// commit, however many polls follow and whatever a re-run adds. A commit already claimed costs no more lookups.
#[tokio::test(flavor = "multi_thread")]
async fn the_poll_starts_one_ci_passed_task_per_head_commit_and_stops_asking_about_it() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_world(
        &api,
        &[
            run("lint", "completed", Some("success")),
            run("test", "completed", Some("success")),
            run("build", "in_progress", None),
        ],
    );
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"repo": PR_REPO, "events": ["ci_passed"], "authors": ["contributor"]}),
    )
    .await;

    // The third check is still running: the poll asks, and nothing starts.
    until("the poll to look at the checks", async || {
        (check_run_reads(&api) >= 2).then_some(())
    })
    .await;
    assert!(tasks_of(&client, &id).await.is_empty());

    stage_runs(
        &api,
        &[
            run("lint", "completed", Some("success")),
            run("test", "completed", Some("success")),
            run("build", "completed", Some("success")),
        ],
    );
    let task = until("the ci_passed task", async || {
        tasks_of(&client, &id).await.first().cloned()
    })
    .await;
    assert_eq!(task["origin"]["kind"], "ci_passed", "{task}");
    assert_eq!(task["origin"]["number"], NUMBER);
    assert_eq!(task["origin"]["branch"], BRANCH);
    assert!(
        task["prompt"]
            .as_str()
            .unwrap()
            .contains(&format!("#{NUMBER}"))
    );
    assert!(
        seen_of(&dir, &id)
            .await
            .contains(&format!("ci_passed:{PR_REPO}:{HEAD}"))
    );

    // A re-run adds a check run on the same commit; the poll keeps coming. No second task, and no more lookups.
    stage_runs(
        &api,
        &[
            run("lint", "completed", Some("success")),
            run("lint", "in_progress", None),
        ],
    );
    let reads = check_run_reads(&api);
    let polls = api
        .reads()
        .iter()
        .filter(|p| *p == super::github_pr_events::OPEN_PRS)
        .count();
    until("more polls", async || {
        (api.reads()
            .iter()
            .filter(|p| *p == super::github_pr_events::OPEN_PRS)
            .count()
            >= polls + 3)
            .then_some(())
    })
    .await;
    assert_eq!(
        check_run_reads(&api),
        reads,
        "a claimed commit was looked up again"
    );
    assert_eq!(tasks_of(&client, &id).await.len(), 1);

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// A trigger enabled while a PR is already green does not answer it (like the feed's old events): the commit is claimed
// at the baseline and nothing starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_commit_already_green_when_the_trigger_is_added_is_history() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_world(&api, &[run("lint", "completed", Some("success"))]);
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"repo": PR_REPO, "events": ["ci_passed"], "authors": ["contributor"]}),
    )
    .await;
    until("the baseline to claim the green commit", async || {
        seen_of(&dir, &id)
            .await
            .contains(&format!("ci_passed:{PR_REPO}:{HEAD}"))
            .then_some(())
    })
    .await;
    let polls = api
        .reads()
        .iter()
        .filter(|p| *p == super::github_pr_events::OPEN_PRS)
        .count();
    until("more polls", async || {
        (api.reads()
            .iter()
            .filter(|p| *p == super::github_pr_events::OPEN_PRS)
            .count()
            >= polls + 3)
            .then_some(())
    })
    .await;
    assert!(tasks_of(&client, &id).await.is_empty());

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance of #803 without an App: a push to a branch with an open PR starts one `pr_synchronize` task, a push to a
// branch with no PR (here also the recorded one to `main`) none. The poll sees pushes in the events feed.
#[tokio::test(flavor = "multi_thread")]
async fn the_poll_starts_one_pr_synchronize_task_for_a_push_to_an_open_pr_and_none_without_one() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    api.stage(&branch_query(BRANCH), json!([pull()]));
    api.stage(&branch_query("docs/crew-agent-platforms-study"), json!([]));
    let mut to_pr = push_event(BRANCH, HEAD, "2026-11-30T13:10:00Z");
    to_pr["id"] = json!("push-to-pr");
    let mut to_branch = push_event(
        "docs/crew-agent-platforms-study",
        "7974ef8b206b0ea7888a803aafd4f1725c7b1c7e",
        "2026-11-30T13:11:00Z",
    );
    to_branch["id"] = json!("push-to-branch");
    api.events.lock().extend([to_branch, to_pr]);
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"repo": PR_REPO, "events": ["pr_synchronize"], "authors": ["contributor"]}),
    )
    .await;

    let task = until("the pr_synchronize task", async || {
        tasks_of(&client, &id).await.first().cloned()
    })
    .await;
    assert_eq!(task["origin"]["kind"], "pr_synchronize", "{task}");
    assert_eq!(task["origin"]["number"], NUMBER);
    assert_eq!(task["origin"]["branch"], BRANCH);
    assert_eq!(
        task["origin"]["requester"]["login"], "mvilacad",
        "who pushed"
    );
    assert_eq!(task["origin"]["base"], "main");
    assert!(task["prompt"].as_str().unwrap().contains(HEAD));
    // Both events were decided and recorded; the push to the branch without a PR made nothing, and the polls that
    // follow list the same events again and make nothing more.
    until("both pushes decided", async || {
        let seen = seen_of(&dir, &id).await;
        (seen.contains("push-to-pr") && seen.contains("push-to-branch")).then_some(())
    })
    .await;
    let polls = api.event_reads.lock().len();
    until("more polls", async || {
        (api.event_reads.lock().len() >= polls + 3).then_some(())
    })
    .await;
    assert_eq!(tasks_of(&client, &id).await.len(), 1);

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// #685: a paused crewmate's GitHub trigger is not even polled: the mention waits in the feed, nothing is marked seen,
// and once the crewmate is resumed the same mention starts its task, once.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_crewmate_is_not_polled_and_gets_the_mention_after_the_resume() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = seeded();
    api.events.lock().push(mention_event("ev-1", 100));
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Nami").await;
    client
        .call("crewmate_pause", json!({"id": id}))
        .await
        .unwrap();
    let staged = std::mem::take(&mut *api.events.lock());
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "gh", "kind": {"type": "github", "repo": "o/r", "events": ["mention"], "handle": "nami"},
                 "enabled": true, "prompt": "Handle this: {{event}}"}]}),
        )
        .await
        .unwrap();
    *api.events.lock() = staged;

    // Many polls go by while the crewmate is paused: nothing starts, and no baseline is taken behind the owner's back.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(tasks_of(&client, &id).await.is_empty());
    assert!(
        !dir.join("crew").join(&id).join("gh_seen.jsonl").exists(),
        "a paused crewmate was polled"
    );

    client
        .call("crewmate_resume", json!({"id": id}))
        .await
        .unwrap();
    // Resumed, the trigger takes its baseline at the head of the feed (history), so a mention that comes now starts.
    until("the baseline", async || {
        dir.join("crew")
            .join(&id)
            .join("gh_seen.jsonl")
            .exists()
            .then_some(())
    })
    .await;
    api.events.lock().push(mention_event("ev-2", 100));
    until("the task after the resume", async || {
        (!tasks_of(&client, &id).await.is_empty()).then_some(())
    })
    .await;
    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance (#806), by poll: two groups on one server with different repositories. Both crewmates watch `o/r` (Nami
// was in a group that named it, then the group's repositories changed to another); the mention of `o/r` starts a task
// for the member of the group that has `o/r` only, and leaves one `trigger_skipped` audit line naming the repository
// for the other. The skipped event is seen: it is not asked again on the next polls.
#[tokio::test(flavor = "multi_thread")]
async fn a_polled_event_of_a_repository_outside_the_group_starts_no_task_and_is_audited_once() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = seeded();
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let client = daemon(&dir).await;
    let group = async |name: &str, projects: Value| -> String {
        client
            .call("group_create", json!({"name": name, "projects": projects}))
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (a, b) = (
        group(
            "Alpha",
            json!(["https://github.com/o/r", "https://github.com/o/other"]),
        )
        .await,
        group("Beta", json!(["https://github.com/o/r"])).await,
    );
    let (nami, zoro) = (
        create_crewmate(&client, "Nami").await,
        create_crewmate(&client, "Zoro").await,
    );
    for (id, g) in [(&nami, &a), (&zoro, &b)] {
        client
            .call("crewmate_set_group", json!({"id": id, "group": g}))
            .await
            .unwrap();
        watch_repo(&client, &dir, &api, id, json!({})).await;
    }
    // Alpha's repositories change to another one: its member still has an automation on `o/r`.
    client
        .call(
            "group_update",
            json!({"id": a, "projects": ["https://github.com/o/other"]}),
        )
        .await
        .unwrap();

    api.events.lock().push(mention_event("ev-1", 100));
    until(
        "the member of the group with o/r to get its task",
        async || (!tasks_of(&client, &zoro).await.is_empty()).then_some(()),
    )
    .await;
    let skipped = until("the skip in the audit", async || {
        let entries = client
            .call("crewmate_audit", json!({"id": nami, "limit": 100}))
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .clone();
        let skipped: Vec<Value> = entries
            .into_iter()
            .filter(|e| e["kind"] == "trigger_skipped")
            .collect();
        (!skipped.is_empty()).then_some(skipped)
    })
    .await;
    // Several polls go by: still one line, still no task for the other group's member.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(tasks_of(&client, &nami).await.is_empty());
    let all = client
        .call("crewmate_audit", json!({"id": nami, "limit": 100}))
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "trigger_skipped")
        .count();
    assert_eq!((skipped.len(), all), (1, 1), "{skipped:?}");
    assert_eq!(skipped[0]["reason"], "repo_outside_group");
    assert_eq!(skipped[0]["repo"], "o/r");
    assert_eq!(skipped[0]["trigger_id"], "gh");
    assert_eq!(skipped[0]["group"], a);
    assert_eq!(tasks_of(&client, &zoro).await.len(), 1);

    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Incident #923 item 9 (#1058): the Manager's tasks opened issues and were then started by their own `issue_opened`
// (193 of 268 turns). A real hostd and a real agent hook stream: Nami's task runs `gh issue create`, which prints the URL
// of the issue it made; the next polls see GitHub list that issue as opened. Nami starts nothing for it and audits why;
// Zoro, who listens for the same event and did not create the issue, starts a task; and an issue a person opened is
// Nami's to triage as ever.
#[tokio::test(flavor = "multi_thread")]
async fn an_issue_a_crewmate_created_does_not_start_it_while_another_crewmate_still_starts() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let api = Arc::new(FakeGithub::new("nami-bot"));
    for (n, who) in [(7, "nami"), (8, "a person")] {
        api.issues.lock().insert(
            n,
            json!({"number": n, "title": format!("Issue by {who}"), "body": "text",
                   "author_association": "MEMBER", "user": {"login": "nami-bot"}}),
        );
    }
    *TEST_GITHUB_API.lock() = Some(api.clone());
    *TEST_GITHUB_POLL.lock() = Some(Duration::from_millis(100));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .sleep(1)
            .post(json!({"event": "tool_call", "tool_name": "bash",
                         "tool_input": {"command": "gh issue create --title 'Issue by nami' --body text"}}))
            .post(json!({"event": "tool_execution_end", "tool_name": "bash",
                         "tool_output": "https://github.com/o/r/issues/7\n", "is_error": false}))
            .done("Opened o/r#7.")
            .script(),
    ));
    let client = daemon(&dir).await;
    let (nami, zoro) = (
        create_crewmate(&client, "Nami").await,
        create_crewmate(&client, "Zoro").await,
    );
    let made = client
        .call(
            "crewmate_task",
            json!({"id": nami, "prompt": "open an issue", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    super::fixture::wait_task_state(&client, &nami, &made, "done", atlas_core::scaling::HANG).await;

    let issue_opened = |n: u64| {
        json!({"id": format!("ev-{n}"), "type": "IssuesEvent", "actor": {"login": "nami-bot", "id": 1},
               "payload": {"action": "opened", "issue": {"number": n}}})
    };
    api.events.lock().extend([issue_opened(7), issue_opened(8)]);
    for id in [&nami, &zoro] {
        watch_repo(
            &client,
            &dir,
            &api,
            id,
            json!({"events": ["issue_opened"], "authors": ["member"]}),
        )
        .await;
    }

    // Zoro: both issues. Nami: only the one she did not make.
    let zoro_tasks = until("Zoro's two tasks", async || {
        let t = tasks_of(&client, &zoro).await;
        (t.len() == 2).then_some(t)
    })
    .await;
    assert!(
        zoro_tasks
            .iter()
            .all(|t| t["origin"]["kind"] == "issue_opened"),
        "{zoro_tasks:?}"
    );
    let nami_event = until("Nami's task for the issue she did not make", async || {
        tasks_of(&client, &nami)
            .await
            .into_iter()
            .find(|t| t["origin"]["kind"] == "issue_opened")
    })
    .await;
    assert_eq!(nami_event["origin"]["number"], 8, "{nami_event}");
    let skipped = until("the audit line", async || {
        let entries = client
            .call("crewmate_audit", json!({"id": nami, "limit": 100}))
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "trigger_skipped")
            .cloned()
            .collect::<Vec<_>>();
        (!entries.is_empty()).then_some(entries)
    })
    .await;
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(skipped[0]["reason"], "own_creation");
    assert_eq!(
        (skipped[0]["repo"].as_str(), skipped[0]["number"].as_u64()),
        (Some("o/r"), Some(7))
    );
    assert_eq!(
        tasks_of(&client, &nami)
            .await
            .iter()
            .filter(|t| t["origin"]["number"] == 7)
            .count(),
        0
    );
    reset();
    client.call("shutdown", json!({})).await.ok();
}

// ─── ci_failed by poll, a private repository's 403, and filters (#1061, #1062) ───────────────────────────────────────

async fn audit_of(client: &HostClient, id: &str, kind: &str) -> Vec<Value> {
    client
        .call("crewmate_audit", json!({"id": id, "limit": 200}))
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == kind)
        .cloned()
        .collect()
}

async fn more_polls(api: &FakeGithub, n: usize) {
    let count = || {
        api.reads()
            .iter()
            .filter(|p| *p == super::github_pr_events::OPEN_PRS)
            .count()
    };
    let before = count();
    until("more polls", async || (count() >= before + n).then_some(())).await;
}

// Acceptance of #1062: without a GitHub App, a failed check run on an open PR's head starts one `ci_failed` task, and
// never a second for that commit however many polls follow. A commit that had failed before the automation was added is
// history. The audit says once what the poll covers.
#[tokio::test(flavor = "multi_thread")]
async fn the_poll_starts_one_ci_failed_task_per_head_commit() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_world(
        &api,
        &[
            run("lint", "completed", Some("success")),
            run("test", "in_progress", None),
        ],
    );
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"repo": PR_REPO, "events": ["ci_failed"], "authors": ["contributor"]}),
    )
    .await;
    until("the poll to look at the checks", async || {
        (check_run_reads(&api) >= 2).then_some(())
    })
    .await;
    assert!(tasks_of(&client, &id).await.is_empty());

    stage_runs(
        &api,
        &[
            run("lint", "completed", Some("success")),
            run("test", "completed", Some("failure")),
        ],
    );
    let task = until("the ci_failed task", async || {
        tasks_of(&client, &id).await.first().cloned()
    })
    .await;
    assert_eq!(task["origin"]["kind"], "ci_failed", "{task}");
    assert_eq!(task["origin"]["number"], NUMBER);
    assert_eq!(task["origin"]["branch"], BRANCH);
    assert!(task["prompt"].as_str().unwrap().contains("\"test\" failed"));
    assert!(
        seen_of(&dir, &id)
            .await
            .contains(&format!("ci_failed:{PR_REPO}:{HEAD}"))
    );

    // The failure stays on the commit and the polls keep coming: still one task, and no more lookups of that commit.
    let reads = check_run_reads(&api);
    more_polls(&api, 3).await;
    assert_eq!(check_run_reads(&api), reads);
    assert_eq!(tasks_of(&client, &id).await.len(), 1);
    // What the poll covers is said once in the audit, however many polls ran.
    let notices = audit_of(&client, &id, "trigger_notice").await;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["code"], "poll_ci_open_prs_only");
    assert_eq!(notices[0]["trigger_id"], "gh");

    reset();
    client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_that_had_already_failed_when_the_trigger_is_added_is_history() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_world(&api, &[run("lint", "completed", Some("failure"))]);
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"repo": PR_REPO, "events": ["ci_failed"], "authors": ["contributor"]}),
    )
    .await;
    until("the baseline to claim the failed commit", async || {
        seen_of(&dir, &id)
            .await
            .contains(&format!("ci_failed:{PR_REPO}:{HEAD}"))
            .then_some(())
    })
    .await;
    more_polls(&api, 3).await;
    assert!(tasks_of(&client, &id).await.is_empty());

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// #923 item 3: on a private repository without a paid plan the rules read answers 403 for every PR on every poll, and
// `ci_passed` never fired. It fires now, and the audit says once that the rules could not be read.
#[tokio::test(flavor = "multi_thread")]
async fn ci_passed_fires_on_a_repository_whose_branch_rules_answer_403_and_the_audit_says_so_once()
{
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_world(&api, &[run("lint", "in_progress", None)]);
    api.stage_error(
        "rules/branches/main",
        "gh api: gh: Upgrade to GitHub Pro or make this repository public to enable this feature. (HTTP 403)",
    );
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"repo": PR_REPO, "events": ["ci_passed"], "authors": ["contributor"]}),
    )
    .await;
    until("the poll to look at the checks", async || {
        (check_run_reads(&api) >= 2).then_some(())
    })
    .await;
    stage_runs(&api, &[run("lint", "completed", Some("success"))]);
    let task = until("the ci_passed task", async || {
        tasks_of(&client, &id).await.first().cloned()
    })
    .await;
    assert_eq!(task["origin"]["kind"], "ci_passed", "{task}");
    more_polls(&api, 3).await;
    assert_eq!(tasks_of(&client, &id).await.len(), 1);
    let codes: Vec<String> = audit_of(&client, &id, "trigger_notice")
        .await
        .iter()
        .map(|n| n["code"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        codes.iter().filter(|c| *c == "rules_unreadable").count(),
        1,
        "{codes:?}"
    );
    let n = audit_of(&client, &id, "trigger_notice")
        .await
        .into_iter()
        .find(|n| n["code"] == "rules_unreadable")
        .unwrap();
    assert_eq!(
        (n["repo"].as_str(), n["base"].as_str()),
        (Some(PR_REPO), Some("main"))
    );

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance of #1061 on the fake GitHub: of two pull requests opened, the one without the label starts no task (and is
// seen: it is not asked again), the one with it starts one.
#[tokio::test(flavor = "multi_thread")]
async fn a_label_filter_starts_a_task_for_the_labeled_pr_only() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    let opened = |n: u64, head: &str| {
        json!({"id": format!("ev-{n}"), "type": "PullRequestEvent", "payload": {"action": "opened",
            "pull_request": {"number": n, "head": {"ref": head, "repo": {"id": 1}},
                             "base": {"ref": "main", "repo": {"id": 1}}}}})
    };
    for (n, labels) in [(31, json!([])), (32, json!([{"name": "area: crew"}]))] {
        api.issues.lock().insert(
            n,
            json!({"number": n, "title": format!("PR {n}"), "author_association": "MEMBER",
                   "labels": labels}),
        );
    }
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["pr_opened"], "filters": [
            {"field": "labels", "op": "any_of", "value": ["area: crew"]},
            {"field": "head_branch", "op": "starts_with", "value": "fix/"}]}),
    )
    .await;
    api.events
        .lock()
        .extend([opened(32, "fix/b"), opened(31, "fix/a")]);
    until("the labeled PR's task", async || {
        (!tasks_of(&client, &id).await.is_empty()).then_some(())
    })
    .await;
    more_polls_of_events(&api, 3).await;
    let tasks = tasks_of(&client, &id).await;
    assert_eq!(tasks.len(), 1, "{tasks:?}");
    assert_eq!(tasks[0]["origin"]["number"], 32);

    // The branch prefix refuses the same labeled PR on another branch.
    api.issues.lock().insert(
        33,
        json!({"number": 33, "title": "PR 33", "author_association": "MEMBER",
               "labels": [{"name": "area: crew"}]}),
    );
    api.events.lock().insert(0, opened(33, "feat/c"));
    more_polls_of_events(&api, 3).await;
    assert_eq!(tasks_of(&client, &id).await.len(), 1);

    reset();
    client.call("shutdown", json!({})).await.ok();
}

async fn more_polls_of_events(api: &FakeGithub, n: usize) {
    let before = api.reads_of("o/r");
    until("more polls", async || {
        (api.reads_of("o/r") >= before + n).then_some(())
    })
    .await;
}

// #1322 by poll, through a real hostd: a mention starts the crewmate's task on issue 7; the reporter's reply there, with no
// mention, starts a second one (origin `issue_comment`, the reply's id); a comment on issue 9, where the crewmate has no
// task, starts none; and the same reply seen by later polls does not start a third.
#[tokio::test(flavor = "multi_thread")]
async fn the_poll_starts_a_task_for_a_reply_on_an_issue_it_worked_on_and_none_for_another() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = seeded();
    api.issues.lock().insert(
        9,
        json!({"number": 9, "title": "Other", "body": "unrelated", "author_association": "MEMBER",
               "user": {"login": "someone"}}),
    );
    for (id, body) in [(101, "Still happens on the second label."), (102, "Me too")] {
        api.comments.lock().insert(
            id,
            json!({"id": id, "body": body, "author_association": "COLLABORATOR", "user": {"login": "reporter"}}),
        );
    }
    api.events.lock().push(mention_event("ev-1", 100));
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["mention", "issue_comment"]}),
    )
    .await;
    until("the mention's task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["origin"]["comment_id"] == 100)
    })
    .await;

    let reply = |event: &str, issue: u64, comment: u64, body: &str| {
        json!({"id": event, "type": "IssueCommentEvent", "actor": {"login": "reporter", "id": 5002},
               "payload": {"action": "created",
                   "issue": {"number": issue, "title": "t", "user": {"login": "someone"}},
                   "comment": {"id": comment, "body": body, "user": {"login": "reporter"}}}})
    };
    api.events.lock().insert(0, reply("ev-2", 9, 102, "Me too"));
    api.events.lock().insert(
        0,
        reply("ev-3", 7, 101, "Still happens on the second label."),
    );
    let task = until("the reply's task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["origin"]["comment_id"] == 101)
    })
    .await;
    assert_eq!(task["origin"]["kind"], "issue_comment", "{task}");
    assert_eq!(task["origin"]["number"], 7);
    assert_eq!(task["origin"]["requester"]["login"], "reporter");
    assert!(
        task["prompt"]
            .as_str()
            .unwrap()
            .contains("Still happens on the second label."),
        "{task}"
    );

    more_polls_of_events(&api, 3).await;
    let tasks = tasks_of(&client, &id).await;
    assert_eq!(tasks.len(), 2, "the mention's and the reply's: {tasks:?}");
    assert!(
        tasks.iter().all(|t| t["origin"]["comment_id"] != 102),
        "issue 9 has no task of this crewmate"
    );

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// ─── workflow_run and deployment_status by poll (#1326) ──────────────────────────────────────────────────────────────

const RUNS: &str = "actions/runs?status=completed&per_page=30";
const DEPLOYMENTS: &str = "deployments?per_page=10";
const DEPLOYED_SHA: &str = "9a1b2c3d4e5f60718293a4b5c6d7e8f901234567";

/// A completed run as `GET actions/runs` lists it (GitHub's shape, trimmed to what the decision reads).
fn listed_run(id: u64, file: &str, branch: &str, conclusion: &str) -> Value {
    json!({"id": id, "name": file.trim_end_matches(".yml"), "path": format!(".github/workflows/{file}"),
           "head_branch": branch, "head_sha": DEPLOYED_SHA, "status": "completed", "conclusion": conclusion,
           "run_attempt": 1, "html_url": format!("https://github.com/o/r/actions/runs/{id}"),
           "head_repository": {"full_name": "o/r"}})
}

fn stage_pr_of_the_commit(api: &FakeGithub) {
    api.stage(
        &format!("commits/{DEPLOYED_SHA}/pulls"),
        json!([{"number": 42, "title": "Fix the label overlap", "body": "Two columns overlap.",
                "author_association": "MEMBER", "user": {"login": "dev"}}]),
    );
}

const RUNS_READ: &str = "baseline:runs";
const DEPLOYMENTS_READ: &str = "baseline:deployments";

/// Wait until the trigger's first read of a source has claimed what existed (its baseline marker, written with the claims).
async fn baselined(dir: &std::path::Path, id: &str, marker: &str) {
    until(marker, async || {
        seen_of(dir, id).await.contains(marker).then_some(())
    })
    .await;
}

async fn polls_of(api: &FakeGithub, path: &str) -> usize {
    api.reads().iter().filter(|p| *p == path).count()
}

async fn more_polls_of(api: &FakeGithub, path: &str, n: usize) {
    let start = polls_of(api, path).await;
    until("more polls", async || {
        (polls_of(api, path).await >= start + n).then_some(())
    })
    .await;
}

// Acceptance of #1326, by poll: a completed `deploy.yml` run on `main` with conclusion `success` starts one task, once per
// run id however many polls follow, and a deploy that had finished before the trigger was added is history. The runs of
// another workflow, another branch or another conclusion start nothing.
#[tokio::test(flavor = "multi_thread")]
async fn the_poll_starts_one_task_per_successful_deploy_run_on_main_once_per_run_id() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_pr_of_the_commit(&api);
    // A deploy that finished before the automation existed.
    api.stage(
        RUNS,
        json!({"workflow_runs": [listed_run(100, "deploy.yml", "main", "success")]}),
    );
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["workflow_run"], "filters": [
            {"field": "workflow", "op": "is_one_of", "value": ["deploy.yml"]},
            {"field": "head_branch", "op": "is_one_of", "value": ["main"]}]}),
    )
    .await;
    baselined(&dir, &id, RUNS_READ).await;
    assert!(
        seen_of(&dir, &id).await.contains("workflow_run:o/r:100"),
        "the old deploy is claimed as history"
    );

    // Newest first, as GitHub lists them.
    api.stage(
        RUNS,
        json!({"workflow_runs": [
            listed_run(104, "deploy.yml", "main", "success"),
            listed_run(103, "deploy.yml", "feat/labels", "success"),
            listed_run(102, "ci.yml", "main", "success"),
            listed_run(101, "deploy.yml", "main", "failure"),
            listed_run(100, "deploy.yml", "main", "success")]}),
    );
    let task = until("the deploy's task", async || {
        tasks_of(&client, &id).await.first().cloned()
    })
    .await;
    assert_eq!(task["origin"]["kind"], "workflow_run", "{task}");
    assert_eq!(task["no_auto"], true, "text from GitHub runs as ask");
    let prompt = task["prompt"].as_str().unwrap();
    for part in [
        "run 104",
        "conclusion success",
        DEPLOYED_SHA,
        "#42",
        "Fix the label overlap",
    ] {
        assert!(prompt.contains(part), "{part:?} is not in {prompt}");
    }

    more_polls_of(&api, RUNS, 3).await;
    assert_eq!(
        tasks_of(&client, &id).await.len(),
        1,
        "run 100 is history, 101 failed, 102 is CI, 103 is another branch, and 104 was told once"
    );
    assert!(seen_of(&dir, &id).await.contains("workflow_run:o/r:104"));

    // The same run succeeding again on a re-run (attempt 2) is the same run id: still one. A new run id is a new task.
    let mut again = listed_run(104, "deploy.yml", "main", "success");
    again["run_attempt"] = json!(2);
    api.stage(
        RUNS,
        json!({"workflow_runs": [listed_run(105, "deploy.yml", "main", "success"), again]}),
    );
    until("the next deploy's task", async || {
        (tasks_of(&client, &id).await.len() == 2).then_some(())
    })
    .await;
    more_polls_of(&api, RUNS, 3).await;
    let tasks = tasks_of(&client, &id).await;
    assert_eq!(tasks.len(), 2, "{tasks:?}");
    assert!(
        tasks
            .iter()
            .any(|t| t["prompt"].as_str().unwrap().contains("run 105"))
    );

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// The same by poll for a deployment: its newest status decides, once per deployment and state; one that was already
// successful when the trigger was added is history, and a deployment still running starts nothing until it succeeds.
#[tokio::test(flavor = "multi_thread")]
async fn the_poll_starts_one_task_when_a_deployment_succeeds_and_none_for_one_still_running() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_pr_of_the_commit(&api);
    let deployment = |id: u64, environment: &str| json!({"id": id, "sha": DEPLOYED_SHA, "ref": "main", "environment": environment, "task": "deploy"});
    let status = |state: &str, environment: &str| json!([{"id": 1, "state": state, "environment": environment, "description": "Deployed"}]);
    api.stage(DEPLOYMENTS, json!([deployment(400, "production")]));
    api.stage(
        "deployments/400/statuses?per_page=1",
        status("success", "production"),
    );
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["deployment_status"], "filters": [
            {"field": "environment", "op": "is_one_of", "value": ["production"]}]}),
    )
    .await;
    baselined(&dir, &id, DEPLOYMENTS_READ).await;

    // 401 is running; 402 went to staging (not asked for).
    api.stage(
        DEPLOYMENTS,
        json!([
            deployment(402, "staging"),
            deployment(401, "production"),
            deployment(400, "production")
        ]),
    );
    api.stage(
        "deployments/402/statuses?per_page=1",
        status("success", "staging"),
    );
    api.stage(
        "deployments/401/statuses?per_page=1",
        status("in_progress", "production"),
    );
    more_polls_of(&api, DEPLOYMENTS, 3).await;
    assert!(
        tasks_of(&client, &id).await.is_empty(),
        "running, staging and history start nothing"
    );

    api.stage(
        "deployments/401/statuses?per_page=1",
        status("success", "production"),
    );
    let task = until("the deployment's task", async || {
        tasks_of(&client, &id).await.first().cloned()
    })
    .await;
    assert_eq!(task["origin"]["kind"], "deployment_status", "{task}");
    let prompt = task["prompt"].as_str().unwrap();
    for part in [
        "Deployment 401",
        "production",
        "is success",
        DEPLOYED_SHA,
        "#42",
    ] {
        assert!(prompt.contains(part), "{part:?} is not in {prompt}");
    }
    more_polls_of(&api, DEPLOYMENTS, 3).await;
    assert_eq!(tasks_of(&client, &id).await.len(), 1, "told once");
    assert!(
        seen_of(&dir, &id)
            .await
            .contains("deployment_status:o/r:401:success")
    );

    reset();
    client.call("shutdown", json!({})).await.ok();
}

// What existed before is history however long GitHub takes to show it: a first read that fails (a 502, a status that does
// not come) records nothing, and the read that works claims the old deploy instead of telling it as news. An event added to
// an automation later has its own first read.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_read_that_fails_leaves_the_old_deploys_history() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    stage_pr_of_the_commit(&api);
    api.stage(
        RUNS,
        json!({"workflow_runs": [listed_run(100, "deploy.yml", "main", "success")]}),
    );
    api.stage(
        DEPLOYMENTS,
        json!([{"id": 400, "sha": DEPLOYED_SHA, "ref": "main", "environment": "production", "task": "deploy"}]),
    );
    const STATUSES: &str = "deployments/400/statuses?per_page=1";
    api.stage(
        STATUSES,
        json!([{"id": 1, "state": "success", "environment": "production"}]),
    );
    let fail = |path: &str| {
        api.rest_errors
            .lock()
            .insert(path.into(), "GitHub answered 502".into());
    };
    let heal = |path: &str| {
        api.rest_errors.lock().remove(path);
    };
    fail(RUNS);
    fail(STATUSES);
    let (client, dir, id) = polling_hostd(&tmp, &api).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["workflow_run"]}),
    )
    .await;
    more_polls_of(&api, RUNS, 2).await;
    assert!(
        !seen_of(&dir, &id).await.contains(RUNS_READ),
        "nothing was read yet"
    );
    heal(RUNS);
    baselined(&dir, &id, RUNS_READ).await;
    assert!(seen_of(&dir, &id).await.contains("workflow_run:o/r:100"));

    // The automation now wants deployments too: the one that already succeeded is history to it as well.
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["workflow_run", "deployment_status"]}),
    )
    .await;
    more_polls_of(&api, STATUSES, 2).await;
    assert!(!seen_of(&dir, &id).await.contains(DEPLOYMENTS_READ));
    heal(STATUSES);
    baselined(&dir, &id, DEPLOYMENTS_READ).await;
    assert!(
        seen_of(&dir, &id)
            .await
            .contains("deployment_status:o/r:400:success")
    );
    more_polls_of(&api, RUNS, 3).await;
    let tasks = tasks_of(&client, &id).await;
    assert!(tasks.is_empty(), "both deploys are history: {tasks:?}");

    // What happens from here on is news.
    api.stage(
        RUNS,
        json!({"workflow_runs": [listed_run(101, "deploy.yml", "main", "success"),
                                 listed_run(100, "deploy.yml", "main", "success")]}),
    );
    until("the new deploy's task", async || {
        (tasks_of(&client, &id).await.len() == 1).then_some(())
    })
    .await;

    reset();
    client.call("shutdown", json!({})).await.ok();
}
