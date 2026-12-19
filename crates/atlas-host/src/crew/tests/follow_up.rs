//! "Follow up" on a finished task (dogfood 2, N3), through a real hostd, a real git remote and a fake agent that reports what it
//! found: the new task starts from what the earlier one left in its work tree and is told the earlier request and reply, whole.
//! Before, it started clean at its base (the earlier edits sat on a leftover branch) and its prompt held the earlier task as a
//! title cut at 60 characters, so the agent answered that the earlier line "isn't in README.md or in git history".

use std::path::Path;

use serde_json::{Value, json};

use super::clean_tree::{git, remote, shared_clone};
use super::fixture::{Hooks, daemon, fake_agent, use_agent_bin, wait_task_state};
use super::slot_limits::Guard;
use crate::HostClient;

const HANG: std::time::Duration = atlas_core::scaling::HANG;

const REQUEST: &str =
    "Edit README.md: append a second line saying \"Run the tests with bun test before you push\"";

async fn crewmate(client: &HostClient, url: &str, concurrency: u64) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Ana", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    if concurrency > 1 {
        client
            .call(
                "crewmate_limits_set",
                json!({"id": id, "concurrency": concurrency}),
            )
            .await
            .unwrap();
    }
    id
}

async fn send(
    client: &HostClient,
    id: &str,
    prompt: &str,
    follow_up_of: Option<&str>,
) -> anyhow::Result<String> {
    let mut args = json!({"id": id, "prompt": prompt, "source": "test"});
    if let Some(of) = follow_up_of {
        args["follow_up_of"] = json!(of);
    }
    let v = client.call("crewmate_task", args).await?;
    Ok(v["task"]["id"].as_str().unwrap().to_string())
}

/// A fake agent: the first task it serves appends a line to README.md and says so; every task writes down what it found
/// (`seen-<task>`: its branch, its status, README.md) and the prompt it was given (`args-<task>`).
fn agent(root: &Path, log: &Path) -> std::path::PathBuf {
    let script = format!(
        r#"LOG={log}
mkdir -p "$LOG"
id="${{ATLAS_PANE_KEY##*:}}"
printf '%s\n' "$@" > "$LOG/args-$id"
n=$(ls "$LOG" | grep -c '^seen-' || true)
{{ git rev-parse --abbrev-ref HEAD; echo --status; git status --porcelain; echo --readme; cat README.md; }} > "$LOG/tmp-$id"
mv "$LOG/tmp-$id" "$LOG/seen-$id"
if [ "$n" = 0 ]; then echo "Run the tests with bun test before you push" >> README.md; fi
"#,
        log = log.display()
    );
    fake_agent(
        root,
        "claude",
        &Hooks::new()
            .done("Appended the line to README.md.")
            .script_after(&script),
    )
}

fn seen(log: &Path, task: &str) -> String {
    std::fs::read_to_string(log.join(format!("seen-{task}"))).unwrap()
}

fn prompt_of(log: &Path, task: &str) -> String {
    std::fs::read_to_string(log.join(format!("args-{task}"))).unwrap()
}

async fn finished_first(client: &HostClient, id: &str) -> String {
    let first = send(client, id, REQUEST, None).await.unwrap();
    wait_task_state(client, id, &first, "done", HANG).await;
    first
}

// The incident: Ana appended a line (task 1, done), the person pressed Follow up and asked for another, and the new task could not
// find the line.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_continues_the_earlier_tasks_work_and_is_told_its_whole_request_and_reply() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let log = tmp.path().join("runs");
    use_agent_bin(&agent(tmp.path(), &log));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, &url, 1).await;

    let first = finished_first(&client, &id).await;
    let second = send(&client, &id, "Now add a third line", Some(&first))
        .await
        .unwrap();
    wait_task_state(&client, &id, &second, "done", HANG).await;

    let found = seen(&log, &second);
    assert!(
        found.contains("Run the tests with bun test before you push"),
        "the follow-up did not find the earlier line: {found}"
    );
    let prompt = prompt_of(&log, &second);
    assert!(
        prompt.contains(REQUEST),
        "the earlier request, whole: {prompt}"
    );
    assert!(
        prompt.contains("Appended the line to README.md."),
        "{prompt}"
    );
    assert!(prompt.contains("continue from it"), "{prompt}");
    assert!(
        prompt.trim_end().ends_with("Now add a third line"),
        "{prompt}"
    );

    // The task itself keeps only the person's words, and says what it follows.
    let tasks = client
        .call("crewmate_tasks", json!({"id": id, "limit": 5}))
        .await
        .unwrap();
    let t = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == second.as_str())
        .unwrap();
    assert_eq!(t["prompt"], "Now add a third line");
    assert_eq!(t["follow_up_of"], first.as_str());
    client.call("shutdown", json!({})).await.ok();
}

// Several tasks at once: each works in a worktree of its own, taken from the base, and the earlier one's tree is gone: its work
// is on a leftover branch, which is where the follow-up starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_in_a_worktree_of_its_own_starts_from_the_leftover_branch() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let log = tmp.path().join("runs");
    use_agent_bin(&agent(tmp.path(), &log));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, &url, 2).await;

    let first = finished_first(&client, &id).await;
    let leftover = format!("crew/{id}/leftover-{first}");
    let clone = shared_clone(&tmp.path().join("hostd"));
    let deadline = std::time::Instant::now() + HANG;
    while git(&clone, &["branch", "--list", &leftover])
        .trim()
        .is_empty()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the first task left no branch"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let second = send(&client, &id, "Now add a third line", Some(&first))
        .await
        .unwrap();
    wait_task_state(&client, &id, &second, "done", HANG).await;

    let found = seen(&log, &second);
    assert!(
        found.starts_with(&format!("atlas/{id}/task-{second}/main\n")),
        "its own worktree: {found}"
    );
    assert!(
        found.contains("Run the tests with bun test before you push"),
        "{found}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// What a person did with the earlier work between the two: it was merged (even squashed), or the branch is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_of_work_that_was_merged_starts_on_the_base_and_is_told_so() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let log = tmp.path().join("runs");
    use_agent_bin(&agent(tmp.path(), &log));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, &url, 1).await;

    let first = finished_first(&client, &id).await;
    // Someone merged the same change into the project's branch (a squash: no commit of the task is in it) and more after it.
    let src = tmp.path().join("src");
    std::fs::write(
        src.join("README.md"),
        "base\nRun the tests with bun test before you push\n",
    )
    .unwrap();
    git(&src, &["commit", "-q", "-am", "squash of the task"]);
    std::fs::write(src.join("CHANGES.md"), "later\n").unwrap();
    git(&src, &["add", "CHANGES.md"]);
    git(&src, &["commit", "-q", "-m", "later work"]);
    let second = send(&client, &id, "Now add a third line", Some(&first))
        .await
        .unwrap();
    wait_task_state(&client, &id, &second, "done", HANG).await;

    let found = seen(&log, &second);
    assert!(
        found.starts_with(&format!("atlas/{id}/main\n--status\n--readme\n"))
            && found.matches("Run the tests with bun test").count() == 1,
        "on the base, which already has the line once: {found}"
    );
    let prompt = prompt_of(&log, &second);
    assert!(
        prompt.contains("already in the project's branch"),
        "{prompt}"
    );
    client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_of_work_whose_branch_was_removed_says_it_is_gone_and_starts_clean() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let log = tmp.path().join("runs");
    use_agent_bin(&agent(tmp.path(), &log));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, &url, 1).await;

    let first = finished_first(&client, &id).await;
    // The next task of the crewmate saves the first one's edits on the leftover branch; a person (or the 30-day prune) removes it.
    let other = send(&client, &id, "Look around", None).await.unwrap();
    wait_task_state(&client, &id, &other, "done", HANG).await;
    let clone = shared_clone(&tmp.path().join("hostd"));
    git(
        &clone,
        &["branch", "-D", &format!("crew/{id}/leftover-{first}")],
    );
    let second = send(&client, &id, "Now add a third line", Some(&first))
        .await
        .unwrap();
    wait_task_state(&client, &id, &second, "done", HANG).await;

    let found = seen(&log, &second);
    assert!(
        !found.contains("Run the tests with bun test"),
        "nothing to continue from: {found}"
    );
    let prompt = prompt_of(&log, &second);
    assert!(prompt.contains("no longer available"), "{prompt}");
    assert!(
        prompt.contains(REQUEST),
        "the request is still quoted: {prompt}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// The earlier task pushed its branch (a pull request): nothing is left unpushed in the tree, so there is no leftover branch, and the
// follow-up starts from the remote branch the task's review names.
#[tokio::test(flavor = "multi_thread")]
async fn a_follow_up_of_pushed_work_continues_on_the_branch_the_task_pushed() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let log = tmp.path().join("runs");
    let script = format!(
        r#"LOG={log}
mkdir -p "$LOG"
id="${{ATLAS_PANE_KEY##*:}}"
n=$(ls "$LOG" | grep -c '^seen-' || true)
{{ git rev-parse --abbrev-ref HEAD; echo --readme; cat README.md; }} > "$LOG/tmp-$id"
mv "$LOG/tmp-$id" "$LOG/seen-$id"
if [ "$n" = 0 ]; then
  git checkout -q -b feat/line
  echo "Run the tests with bun test before you push" >> README.md
  git -c user.email=t@t -c user.name=t -c commit.gpgsign=false commit -q -am "line"
  git push -q origin HEAD:feat/line
fi
"#,
        log = log.display()
    );
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("Pushed feat/line.").script_after(&script),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, &url, 1).await;

    let first = finished_first(&client, &id).await;
    let second = send(&client, &id, "Now add a third line", Some(&first))
        .await
        .unwrap();
    wait_task_state(&client, &id, &second, "done", HANG).await;

    let found = seen(&log, &second);
    assert!(
        found.contains("Run the tests with bun test before you push"),
        "the follow-up did not find the pushed line: {found}"
    );
    client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_is_not_finished_or_not_this_crewmates_cannot_be_followed_up() {
    let _g = Guard::new().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = remote(tmp.path());
    let log = tmp.path().join("runs");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &format!(
            "mkdir -p {0}\nwhile [ ! -f {0}/go ]; do sleep 0.1; done\nexit 0",
            log.display()
        ),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, &url, 1).await;
    let other = crewmate(&client, &url, 1).await;

    let running = send(&client, &id, "work", None).await.unwrap();
    wait_task_state(&client, &id, &running, "running", HANG).await;
    let e = send(&client, &id, "more", Some(&running))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("has not finished"), "{e:#}");
    let e = send(&client, &other, "more", Some(&running))
        .await
        .unwrap_err();
    assert!(
        format!("{e:#}").contains("not a task of this crewmate"),
        "{e:#}"
    );
    let tasks: Value = client
        .call("crewmate_tasks", json!({"id": other, "limit": 5}))
        .await
        .unwrap();
    assert_eq!(
        tasks["tasks"].as_array().unwrap().len(),
        0,
        "a refused follow-up makes no task"
    );
    // The task is `running` as soon as its process starts, which can be before the fake agent's own
    // `mkdir` has run: make the folder here, so the release never races the agent.
    std::fs::create_dir_all(&log).unwrap();
    std::fs::write(log.join("go"), "").unwrap();
    client.call("shutdown", json!({})).await.ok();
}
