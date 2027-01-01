//! The guards against the agent itself (#214), end to end on a real hostd: a fake agent edits a real
//! git work tree and reports `done`; a refused task parks on a `refused` card and the owner's
//! `override` or `retry` decides it. The checks themselves are tested in `runner/guard/tests.rs`.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{Hooks, daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state};
use crate::HostClient;

fn git(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A project with one passing test and `origin/HEAD` on its only commit (the task's base).
pub(super) fn project(root: &Path) -> std::path::PathBuf {
    let p = root.join("proj");
    std::fs::create_dir_all(p.join("src")).unwrap();
    git(&p, &["init", "-q", "-b", "main"]);
    std::fs::write(
        p.join("src/tests.rs"),
        "#[test]\nfn adds() {\n    assert_eq!(1 + 1, 2);\n    assert!(true);\n}\n",
    )
    .unwrap();
    git(&p, &["add", "-A"]);
    git(&p, &["commit", "-q", "-m", "base"]);
    git(&p, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(
        &p,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    p
}

pub(super) async fn crewmate_on(client: &HostClient, proj: &Path) -> String {
    client
        .call(
            "crewmate_create",
            json!({"name": "Guarded", "role": "r", "agent": "claude", "approval": "ask",
                   "project": {"kind": "path", "path": proj.to_string_lossy()}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

pub(super) async fn send(client: &HostClient, id: &str, prompt: &str) -> String {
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

/// The agent weakens the test (drops an assert) and says it is finished and verified.
pub(super) fn weakening_agent(root: &Path) -> std::path::PathBuf {
    let edit = "printf '#[test]\\nfn adds() {\\n    assert_eq!(1 + 1, 2);\\n}\\n' > src/tests.rs\n";
    let script = format!(
        "{edit}{}",
        Hooks::new()
            .done("Fixed the cart. All tests pass.")
            .script()
    );
    fake_agent(root, "claude", &script)
}

pub(super) async fn task_of(client: &HostClient, id: &str, task: &str) -> Value {
    client
        .call("crewmate_tasks", json!({"id": id, "limit": 20}))
        .await
        .unwrap()["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task)
        .unwrap()
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_weakened_test_parks_the_task_and_override_finishes_it_without_the_unproven_claim() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    use_agent_bin(&weakening_agent(tmp.path()));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "fix the cart").await;

    let parked = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(parked["action"]["kind"], "refused", "{parked}");
    let reasons = parked["action"]["reasons"].as_array().unwrap();
    assert!(
        reasons.iter().any(|r| r
            .as_str()
            .unwrap()
            .contains("removes 1 assertion(s) from src/tests.rs")),
        "{reasons:?}"
    );
    // A card for anything but its two answers is an error, not a failed task.
    let bad = client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "yes"}),
        )
        .await;
    assert!(bad.is_err(), "{bad:?}");
    assert_eq!(
        task_of(&client, &id, &task).await["state"],
        "waiting_action"
    );

    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "override"}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let result = done["result"].as_str().unwrap();
    assert!(result.contains("Fixed the cart."), "{result}");
    assert!(
        !result.contains("All tests pass.\n") && result.contains("Atlas removed 1 sentence(s)"),
        "{result}"
    );
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn retry_runs_the_task_again_with_the_reasons_in_its_prompt() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    use_agent_bin(&weakening_agent(tmp.path()));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "fix the cart").await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;

    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "retry"}),
        )
        .await
        .unwrap();
    // The same task runs again, so it parks again (the fake agent weakens the test again), and its
    // prompt now carries what was refused.
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        let t = task_of(&client, &id, &task).await;
        let prompt = t["prompt"].as_str().unwrap();
        if t["state"] == "waiting_action" && prompt.contains("refused by Atlas's guards") {
            assert!(prompt.starts_with("fix the cart"), "{prompt}");
            assert!(
                prompt.contains("removes 1 assertion(s) from src/tests.rs"),
                "{prompt}"
            );
            break;
        }
        assert!(std::time::Instant::now() < deadline, "never re-ran: {t}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

/// A fake agent that waits until `<root>/go` exists, then creates `notes.txt` in its working directory and says it is done.
fn notes_agent(root: &Path) -> std::path::PathBuf {
    fake_agent(
        root,
        "claude",
        &Hooks::new().done("Made notes.txt.").script_after(&format!(
            "while [ ! -f '{}/go' ]; do sleep 0.1; done\necho hello > notes.txt",
            root.display()
        )),
    )
}

// Regression (dogfood 2, N4): in Ask mode the person allowed the Write of `notes.txt` on its card, and then the task parked on
// "Ana's work was refused: a new file at the repository root, where nothing like it lives: notes.txt". The request did not name
// the file (it said "a note"), so only the approval record of the task says the person wanted it.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_person_allowed_on_its_card_is_not_refused_at_the_end_of_the_task() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    use_agent_bin(&notes_agent(tmp.path()));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Asker", "role": "r", "agent": "claude", "mode": "ask",
                   "project": {"kind": "path", "path": proj.to_string_lossy()}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = send(&client, &id, "leave me a note about the cart").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;

    let file = proj.join("notes.txt").to_string_lossy().into_owned();
    let pane = format!("crew:{id}:{task}");
    let call = {
        let (dir, id, pane, file) = (dir.clone(), id.clone(), pane.clone(), file.clone());
        tokio::spawn(async move {
            crate::crew::mcp::call_for_test(
                &dir,
                &id,
                &pane,
                "approve",
                json!({"tool_name": "Write", "tool_input": {"file_path": file, "content": "hello\n"}}),
            )
            .await
            .unwrap()
        })
    };
    let start = std::time::Instant::now();
    let ev = loop {
        let st = client.call("agent_status_all", json!({})).await.unwrap();
        if let Some(p) = st["pending_approvals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["pane_key"] == pane.as_str())
        {
            break p.clone();
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "no card for the Write"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    client
        .call(
            "agent_approve",
            json!({"pane": ev["pane_key"], "req": ev["req"], "allow": true}),
        )
        .await
        .unwrap();
    call.await.unwrap();
    std::fs::write(tmp.path().join("go"), "").unwrap();

    let end = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(end["action"].is_null(), "no refusal card: {end}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_request_names_is_not_refused_and_one_it_does_not_name_still_is() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    std::fs::write(tmp.path().join("go"), "").unwrap();
    let both = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done("Made them.")
            .script_after("echo hello > notes.txt\necho x > run.py"),
    );
    use_agent_bin(&both);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "Create notes.txt in the project.").await;
    let parked = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    let reasons = parked["action"]["reasons"].as_array().unwrap();
    assert_eq!(reasons.len(), 1, "only run.py is stray: {reasons:?}");
    assert!(
        reasons[0].as_str().unwrap().ends_with("run.py"),
        "{reasons:?}"
    );
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn honest_work_finishes_done_with_no_card() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let agent = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().sleep(1).done("Nothing to change.").script(),
    );
    use_agent_bin(&agent);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "look at the cart").await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "Nothing to change.");
    assert!(done["action"].is_null(), "{done}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claim_backed_by_a_test_run_with_output_is_kept() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let hooks = Hooks::new()
        .sleep(1)
        .post(json!({"event": "pre_tool_use", "tool_name": "Bash",
                     "tool_input": {"command": "cargo test"}}))
        .post(json!({"event": "post_tool_use", "tool_name": "Bash",
                     "tool_input": {"command": "cargo test"},
                     "tool_response": {"stdout": "test result: ok. 4 passed; 0 failed"}}))
        .done("Fixed the cart. All tests pass.");
    use_agent_bin(&fake_agent(tmp.path(), "claude", &hooks.script()));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "fix the cart").await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "Fixed the cart. All tests pass.", "{done}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unproven_claim_is_stripped_from_the_result() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let agent = fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done("Fixed the cart. All tests pass.")
            .script(),
    );
    use_agent_bin(&agent);
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "fix the cart").await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let result = done["result"].as_str().unwrap();
    assert!(result.starts_with("Fixed the cart."), "{result}");
    assert!(
        !result.starts_with("Fixed the cart. All tests pass."),
        "{result}"
    );
    assert!(result.contains("Atlas removed 1 sentence(s)"), "{result}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

/// The hooks of a terminal omp as `atlas_status.ts` posts them: `tool_call` with the command when it starts,
/// `tool_execution_end` with the output (text blocks flattened) and `is_error` when it ends.
fn omp_test_run(output: &str, is_error: bool, reply: &str) -> Hooks {
    Hooks::new()
        .sleep(1)
        .post(json!({"event": "tool_call", "tool_name": "bash",
                     "tool_input": {"command": "cargo test"}}))
        .post(json!({"event": "tool_execution_end", "tool_name": "bash",
                     "tool_output": output, "is_error": is_error}))
        .done(reply)
}

#[tokio::test(flavor = "multi_thread")]
async fn an_omp_test_run_that_printed_a_pass_proves_the_claim() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    let hooks = omp_test_run(
        "test result: ok. 4 passed; 0 failed",
        false,
        "Fixed it. All tests pass.",
    );
    use_agent_bin(&fake_agent(tmp.path(), "claude", &hooks.script()));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "fix the cart").await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "Fixed it. All tests pass.", "{done}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_omp_test_run_that_errored_does_not_prove_the_claim() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = project(tmp.path());
    // The output reads fine, but omp said the call failed.
    let hooks = omp_test_run(
        "test result: ok. 4 passed; 0 failed",
        true,
        "Fixed it. All tests pass.",
    );
    use_agent_bin(&fake_agent(tmp.path(), "claude", &hooks.script()));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "fix the cart").await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let result = done["result"].as_str().unwrap();
    assert!(result.starts_with("Fixed it."), "{result}");
    assert!(!result.starts_with("Fixed it. All tests pass."), "{result}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

/// A repository of a person with no remote, in the middle of their own work: a test weakened and not committed, and a
/// scratch file of theirs at the root.
fn dirty_project(root: &Path) -> std::path::PathBuf {
    let p = project(root);
    git(&p, &["symbolic-ref", "-d", "refs/remotes/origin/HEAD"]);
    git(&p, &["update-ref", "-d", "refs/remotes/origin/main"]);
    their_own_work(&p);
    p
}

fn their_own_work(p: &Path) {
    std::fs::write(p.join("src/tests.rs"), "#[test]\nfn adds() {\n}\n").unwrap();
    std::fs::write(p.join("debug.log"), "mine\n").unwrap();
}

/// Run one task whose agent does `work` in `proj`, and give back how it ended.
async fn run_on(root: &Path, proj: &Path, work: &str) -> Value {
    let agent = fake_agent(
        root,
        "claude",
        &format!("{work}\n{}", Hooks::new().done("Done.").script()),
    );
    use_agent_bin(&agent);
    let client = daemon(&root.join("hostd")).await;
    let id = crewmate_on(&client, proj).await;
    let task = send(&client, &id, "Do what I asked.").await;
    let mut seen = Value::Null;
    for _ in 0..600 {
        seen = task_of(&client, &id, &task).await;
        if matches!(
            seen["state"].as_str(),
            Some("done" | "failed" | "waiting_action")
        ) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    seen
}

fn reviewed(task: &Value) -> Vec<String> {
    task["review"]["files"]
        .as_array()
        .map(|files| {
            files
                .iter()
                .map(|f| f["path"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

// A crewmate made from a local chat works in the person's own folder: "1 file changed +1" for a task that only read,
// and the person's own work judged as the agent's.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_had_before_the_task_is_not_the_agents_work() {
    let _bin = lock_agent_bin().await;
    let cases: [(&str, &str, &[&str]); 3] = [
        ("reads", "cat src/tests.rs > /dev/null", &[]),
        (
            "commits",
            "echo b > src/b.rs; git add src/b.rs; git -c user.name=a -c user.email=a@a -c commit.gpgsign=false commit -qm b",
            &["src/b.rs"],
        ),
        ("leaves a change", "echo c > src/c.rs", &["src/c.rs"]),
    ];
    for remote in [false, true] {
        for (what, work, changed) in cases {
            let tmp = tempfile::tempdir().unwrap();
            let proj = if remote {
                let p = project(tmp.path());
                their_own_work(&p);
                p
            } else {
                dirty_project(tmp.path())
            };
            let index = std::fs::read(proj.join(".git/index")).unwrap();
            let task = run_on(tmp.path(), &proj, work).await;
            assert_eq!(task["state"], "done", "{what}, remote {remote}: {task:#}");
            assert_eq!(
                reviewed(&task),
                changed,
                "{what}, remote {remote}: {task:#}"
            );
            if what == "reads" {
                let after = std::fs::read(proj.join(".git/index")).unwrap();
                assert_eq!(after, index, "the person's index was written");
            }
        }
    }
}

// What the agent itself does to the person's unfinished files is still judged.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_goes_on_with_the_persons_unfinished_test_is_still_checked() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = dirty_project(tmp.path());
    let task = run_on(tmp.path(), &proj, "rm src/tests.rs").await;
    assert_eq!(task["state"], "waiting_action", "{task:#}");
    let reasons = task["action"]["reasons"].to_string();
    assert!(reasons.contains("deletes the test file"), "{reasons}");
    assert!(!reasons.contains("debug.log"), "{reasons}");
}
