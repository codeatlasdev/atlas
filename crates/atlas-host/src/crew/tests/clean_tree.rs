//! Issue #802, PR 1: every task starts from a clean tree at its base. What the last task left (another branch,
//! uncommitted changes, new files) never reaches the next one; it is kept on a `crew/<id>/leftover-<task>` branch and
//! audited. A real hostd, a real git repository served from disk, a fake agent that reports what it found.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{Hooks, daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state};
use super::github_e2e::{tasks_of, until, watch_repo};
use super::github_fake::FakeGithub;
use crate::HostClient;
use crate::crew::github::TEST_GITHUB_API;
use crate::crew::triggers::TEST_GITHUB_POLL;

pub(super) fn git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A remote served from disk: `main` with a tracked `README.md`, and `feat/parser` one commit ahead of it.
pub(super) fn remote(root: &Path) -> String {
    let src = root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    git(&src, &["init", "-q", "-b", "main"]);
    std::fs::write(src.join("README.md"), "base\n").unwrap();
    git(&src, &["add", "README.md"]);
    git(&src, &["commit", "-q", "-m", "one"]);
    git(&src, &["checkout", "-q", "-b", "feat/parser"]);
    std::fs::write(src.join("parser.txt"), "parser\n").unwrap();
    git(&src, &["add", "parser.txt"]);
    git(&src, &["commit", "-q", "-m", "parser"]);
    git(&src, &["checkout", "-q", "main"]);
    format!("file://{}", src.display())
}

async fn project_crewmate(client: &HostClient, url: &str) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Tidy", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    v["id"].as_str().unwrap().to_string()
}

async fn send(client: &HostClient, crewmate: &str, prompt: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate, "prompt": prompt, "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

/// The shared clone hostd made for the crewmate's project.
pub(super) fn shared_clone(hostd: &Path) -> PathBuf {
    std::fs::read_dir(hostd.join("projects"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

/// What the fake agent found when it started, one file per run (`run-0`, `run-1`, ...): the branch, then
/// `git status --porcelain`, then the files of the tree.
const LOOK: &str = r#"
mkdir -p "$LOG"
n=$(ls "$LOG" | wc -l | tr -d " ")
{ git rev-parse --abbrev-ref HEAD; echo "--status"; git status --porcelain; echo "--files"; ls; } > "$LOG/tmp-$n"
mv "$LOG/tmp-$n" "$LOG/run-$n"
"#;

/// The first run leaves the tree the way a careless task does: another branch, a tracked file edited, a new file.
const MESS: &str = r#"
if [ "$n" = 0 ]; then
  git checkout -q -b stray
  echo wip >> README.md
  echo x > NOTES.md
fi
"#;

fn run_log(log: &Path, n: usize) -> String {
    std::fs::read_to_string(log.join(format!("run-{n}"))).unwrap_or_default()
}

// Incident (#802): a task left its branch and changes in the crewmate's one tree, and the next task started on
// whatever the last one left. The next task starts on its base with a clean tree; what was left is on a leftover
// branch (committed, so nothing is lost) and the audit says where.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_task_starts_clean_on_its_base_and_the_leftovers_are_kept_on_a_branch() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    let log = tmp.path().join("runs");
    let agent = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done("ok")
            .script_after(&format!("LOG={}\n{LOOK}{MESS}", log.display())),
    );
    use_agent_bin(&agent);
    let client = daemon(&dir).await;
    let id = project_crewmate(&client, &url).await;

    let first = send(&client, &id, "make a mess").await;
    wait_task_state(&client, &id, &first, "done", atlas_core::scaling::HANG).await;
    let second = send(&client, &id, "work").await;
    wait_task_state(&client, &id, &second, "done", atlas_core::scaling::HANG).await;

    let seen = run_log(&log, 1);
    assert!(
        seen.starts_with(&format!("atlas/{id}/main\n--status\n--files\n")),
        "the second task did not start on a clean base: {seen}"
    );
    assert!(
        !seen.contains("NOTES.md"),
        "the stray file is still there: {seen}"
    );
    let shared = shared_clone(&dir);
    let leftover = format!("crew/{id}/leftover-{first}");
    assert_eq!(
        git(&shared, &["show", &format!("{leftover}:NOTES.md")]),
        "x\n"
    );
    assert!(
        git(&shared, &["show", &format!("{leftover}:README.md")]).contains("wip"),
        "the edit of a tracked file is on the leftover branch"
    );
    let audit = client
        .call("crewmate_audit", json!({"id": id}))
        .await
        .unwrap();
    let saved: Vec<&Value> = audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "leftover_saved")
        .collect();
    assert_eq!(saved.len(), 1, "{audit}");
    assert_eq!(saved[0]["branch"], leftover.as_str());
    assert_eq!(saved[0]["task_id"], second.as_str());
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A tree that is clean and on its base has nothing to keep: no branch, no audit line, and the task still starts on
// the newest commit of its base (what `pull --ff-only` did).
#[tokio::test(flavor = "multi_thread")]
async fn a_clean_tree_leaves_no_branch_and_follows_the_base() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    let log = tmp.path().join("runs");
    let agent = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done("ok")
            .script_after(&format!("LOG={}\n{LOOK}", log.display())),
    );
    use_agent_bin(&agent);
    let client = daemon(&dir).await;
    let id = project_crewmate(&client, &url).await;

    let first = send(&client, &id, "one").await;
    wait_task_state(&client, &id, &first, "done", atlas_core::scaling::HANG).await;
    let src = tmp.path().join("src");
    std::fs::write(src.join("later.txt"), "later\n").unwrap();
    git(&src, &["add", "later.txt"]);
    git(&src, &["commit", "-q", "-m", "later"]);
    let second = send(&client, &id, "two").await;
    wait_task_state(&client, &id, &second, "done", atlas_core::scaling::HANG).await;

    let seen = run_log(&log, 1);
    assert!(
        seen.starts_with(&format!("atlas/{id}/main\n--status\n--files\n"))
            && seen.contains("later.txt"),
        "{seen}"
    );
    let shared = shared_clone(&dir);
    assert_eq!(
        git(&shared, &["branch", "--list", "crew/*"]).trim(),
        "",
        "a clean tree must not leave a branch"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A task a restart interrupted runs again with the same id: it continues its own work, so its tree is not reset
// (the leftovers of a task are only taken from the task that ran before it).
#[tokio::test(flavor = "multi_thread")]
async fn a_task_resumed_after_a_restart_keeps_its_own_tree() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    let log = tmp.path().join("runs");
    let hang = fake_agent(
        tmp.path(),
        "claude",
        &format!("LOG={}\n{LOOK}{MESS}\nsleep 600\nexit 0", log.display()),
    );
    use_agent_bin(&hang);
    let client = daemon(&dir).await;
    let id = project_crewmate(&client, &url).await;
    let task = send(&client, &id, "make a mess").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    // The agent has written its mess once it has logged: wait for the files it makes after logging.
    let work = dir.join("crew").join(&id).join("work");
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    while !work.join("NOTES.md").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the agent never made its mess"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let store = crate::crew::store::CrewStore::new(&dir);
    let mut t = store
        .read_tasks(&id, 10)
        .into_iter()
        .find(|t| t.id == task)
        .unwrap();
    t.state = crate::crew::store::TaskState::Running;
    store.append_task(&id, &t).unwrap();

    let again = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done("resumed")
            .script_after(&format!("LOG={}\n{LOOK}", log.display())),
    );
    use_agent_bin(&again);
    let client = daemon(&dir).await;
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    let seen = run_log(&log, 1);
    assert!(
        seen.starts_with("stray\n") && seen.contains("NOTES.md"),
        "a resumed task lost its own work: {seen}"
    );
    let shared = shared_clone(&dir);
    assert_eq!(
        git(&shared, &["branch", "--list", "crew/*"]).trim(),
        "",
        "a resumed task's work is not a leftover"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A review comment or a failed check is worked on the PR's own branch: the task starts on it, not on the project's
// branch, and the next ordinary task is back on the project's branch.
#[tokio::test(flavor = "multi_thread")]
async fn a_pr_branch_task_starts_on_the_pr_branch_and_the_next_one_back_on_main() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    let log = tmp.path().join("runs");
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
        &Hooks::new()
            .done("ok")
            .script_after(&format!("LOG={}\n{LOOK}", log.display())),
    );
    use_agent_bin(&agent);
    let client = daemon(&dir).await;
    let id = project_crewmate(&client, &url).await;
    watch_repo(
        &client,
        &dir,
        &api,
        &id,
        json!({"events": ["pr_review_comment"]}),
    )
    .await;
    until("the review task", async || {
        tasks_of(&client, &id)
            .await
            .into_iter()
            .find(|t| t["state"] == "done")
    })
    .await;

    let seen = run_log(&log, 0);
    assert!(
        seen.starts_with(&format!("atlas/{id}/feat/parser\n--status\n--files\n"))
            && seen.contains("parser.txt"),
        "the review task did not start on the PR's branch: {seen}"
    );
    let next = send(&client, &id, "ordinary").await;
    wait_task_state(&client, &id, &next, "done", atlas_core::scaling::HANG).await;
    let seen = run_log(&log, 1);
    assert!(
        seen.starts_with(&format!("atlas/{id}/main\n--status\n--files\n"))
            && !seen.contains("parser.txt"),
        "the next task did not go back to the project's branch: {seen}"
    );
    assert_eq!(
        git(&shared_clone(&dir), &["branch", "--list", "crew/*"]).trim(),
        ""
    );
    *TEST_GITHUB_API.lock() = None;
    *TEST_GITHUB_POLL.lock() = None;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// Every kind about a pull request's own work starts on the PR's branch (#803's `ci_passed`, `pr_synchronize` and
// `pr_opened` included); the others, and a branch name that is not a plain ref, start on the project's.
#[test]
fn the_kinds_about_a_pull_requests_work_start_on_its_branch() {
    use crate::crew::store::{GithubOrigin, GithubOriginKind as K};
    use crate::crew::triggers::github_events::pr_branch;
    let o = |kind, branch: &str| GithubOrigin {
        repo: "o/r".into(),
        kind,
        number: Some(5),
        comment_id: None,
        branch: Some(branch.into()),
        base: None,
        reply_comment_id: None,
        requester: None,
    };
    for kind in [
        K::CiFailed,
        K::CiPassed,
        K::PrReviewComment,
        K::PrOpened,
        K::PrSynchronize,
    ] {
        assert_eq!(
            pr_branch(&o(kind, "feat/parser")),
            Some("feat/parser"),
            "{kind:?}"
        );
        assert_eq!(pr_branch(&o(kind, "-x; rm")), None, "{kind:?}");
    }
    for kind in [
        K::Mention,
        K::IssueAssigned,
        K::IssueOpened,
        K::PrReviewRequested,
    ] {
        assert_eq!(pr_branch(&o(kind, "feat/parser")), None, "{kind:?}");
    }
}
