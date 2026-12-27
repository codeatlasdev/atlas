//! A crewmate's own dev environment and the review of its task (W4, #695), through a real hostd: the project tools its
//! agent is offered (decided by the repository's profile, run in its own work tree, on ports of its own), the services
//! it started stopping when its task ends however it ends, the gate through the heavy queue, and the `review` a
//! finished task carries. The services themselves run for real in `crates/atlas-cli/tests/hostd/devenv.rs`, which
//! has the real `atlas` binary; here `atlas` is a script that records what hostd asked of it.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin, wait_task_state,
};
use super::guards::{crewmate_on, project, send, task_of};
use crate::HostClient;
use crate::crew::capture::tests::{fake_runner, full_report};
use crate::crew::capture::{self, TEST_RUNNER};
use crate::crew::devenv::{self, TEST_ATLAS};

const HANG: Duration = atlas_core::scaling::HANG;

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
    assert!(out.status.success(), "git {args:?}");
}

/// The shared fixture repository with `profile` as its `.atlas/crew.yaml`, part of the base a task starts from.
fn repo_with_profile(root: &Path, profile: &str) -> PathBuf {
    let proj = project(root);
    std::fs::create_dir_all(proj.join(".atlas")).unwrap();
    std::fs::write(proj.join(".atlas/crew.yaml"), profile).unwrap();
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "profile"]);
    git(&proj, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    proj
}

const ZELVO: &str = "gate: echo the-gate-says-no; exit 3\nservices: [redis, server, web]\n";

/// An `atlas` that records its arguments (one line per call) and runs what follows `--` for `atlas run`, like the
/// real one once it has a slot in the heavy queue.
fn fake_atlas(root: &Path) -> (PathBuf, PathBuf) {
    let log = root.join("atlas-calls.log");
    let script = format!(
        "echo \"$@\" >> '{}'\ncase \"$1\" in\n  run) while [ \"$1\" != \"--\" ]; do shift; done; shift; exec \"$@\" ;;\nesac\nexit 0",
        log.display()
    );
    let bin = fake_agent(root, "atlas", &script);
    TEST_ATLAS.set(Some(bin.to_string_lossy().into_owned()));
    (bin, log)
}

fn calls(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// `POST /crew/<id>/dev`, as the MCP server posts it: the answer hostd gives the agent's call of `tool`.
async fn dev(dir: &Path, id: &str, pane: &str, tool: &str, args: Value) -> Result<Value, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let resp = reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{}/crew/{id}/dev",
            get("ATLAS_HOOK_PORT")
        ))
        .header("X-Atlas-Hook-Token", get("ATLAS_HOOK_TOKEN"))
        .json(&json!({"pane_key": pane, "tool": tool, "args": args}))
        .send()
        .await
        .unwrap();
    let ok = resp.status().is_success();
    let body: Value = serde_json::from_str(&resp.text().await.unwrap()).unwrap();
    if ok {
        Ok(body)
    } else {
        Err(body["error"].as_str().unwrap().to_string())
    }
}

/// The agent's shell step that asks hostd to start `redis` (what its MCP server posts for `atlas_start_service`).
fn start_redis() -> String {
    "CID=$(printf '%s' \"$ATLAS_PANE_KEY\" | cut -d: -f2)\n\
     curl -s -X POST \"http://127.0.0.1:${ATLAS_HOOK_PORT}/crew/$CID/dev\" \
     -H \"X-Atlas-Hook-Token: ${ATLAS_HOOK_TOKEN}\" -H 'Content-Type: application/json' \
     -d \"{\\\"pane_key\\\":\\\"${ATLAS_PANE_KEY}\\\",\\\"tool\\\":\\\"atlas_start_service\\\",\\\"args\\\":{\\\"service\\\":\\\"redis\\\"}}\" >/dev/null"
        .to_string()
}

/// A hostd with a crewmate on `proj` running one task whose agent is `script`; the running task as hostd stores it.
struct Running {
    client: HostClient,
    dir: PathBuf,
    id: String,
    task: String,
    pane: String,
}

async fn running(tmp: &Path, proj: &Path, script: &str) -> Running {
    use_agent_bin(&fake_agent(tmp, "claude", script));
    let dir = tmp.join("hostd");
    let client = daemon(&dir).await;
    let id = crewmate_on(&client, proj).await;
    let task = send(&client, &id, "work").await;
    let t = wait_task_state(&client, &id, &task, "running", HANG).await;
    let pane = t["pane"].as_str().unwrap().to_string();
    Running {
        client,
        dir,
        id,
        task,
        pane,
    }
}

async fn audit(r: &Running, kind: &str) -> Vec<Value> {
    r.client
        .call(
            "crewmate_audit",
            json!({"id": r.id, "kind": kind, "limit": 50}),
        )
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

// ── acceptance: the profile decides what the agent may start ─────────────────────────────────

// ac's profile lists no services: its stack is a person's. The agent's `atlas_start_service` is refused through the
// whole path (the MCP tool, the hook route, hostd's profile) with the reason, and the refusal is audited; the read
// tools of its own work tree still work.
#[tokio::test(flavor = "multi_thread")]
async fn an_ac_like_crewmates_start_service_is_denied_by_its_profile_with_the_reason() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), "gate: bun run check\nservices: []\n");
    let r = running(tmp.path(), &proj, "sleep 600\nexit 0").await;

    let err = crate::crew::mcp::call_for_test(
        &r.dir,
        &r.id,
        &r.pane,
        "atlas_start_service",
        json!({"service": "server"}),
    )
    .await
    .unwrap_err();
    assert!(
        err.contains("lists no services") && err.contains(".atlas/crew.yaml"),
        "the agent is told why: {err}"
    );
    let denied = audit(&r, "devenv_denied").await;
    assert_eq!(denied.len(), 1, "{denied:?}");
    assert_eq!(denied[0]["task_id"], json!(r.task));
    assert_eq!(denied[0]["tool"], "atlas_start_service");
    assert_eq!(denied[0]["reason"], json!(err));

    // Looking is not starting: the status of its own tree answers (nothing runs there).
    let status = crate::crew::mcp::call_for_test(&r.dir, &r.id, &r.pane, "atlas_status", json!({}))
        .await
        .unwrap();
    let text = status["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"running\": false"), "{text}");
    r.client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

// A service the profile does not list is refused naming the ones it does; one it lists is granted the task's own
// work tree. Neither stop nor start takes another root: the answer never carries one the agent wrote.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_service_the_profile_lists_is_granted_and_the_root_is_the_tasks_own_tree() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let r = running(tmp.path(), &proj, "sleep 600\nexit 0").await;

    let err = dev(
        &r.dir,
        &r.id,
        &r.pane,
        "atlas_start_service",
        json!({"service": "worker", "dir": "/etc"}),
    )
    .await
    .unwrap_err();
    assert!(
        err.contains("worker is not a service") && err.contains("redis, server, web"),
        "{err}"
    );
    for tool in ["atlas_start_service", "atlas_stop_service"] {
        let ok = dev(
            &r.dir,
            &r.id,
            &r.pane,
            tool,
            json!({"service": "server", "dir": "/etc"}),
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::canonicalize(ok["root"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(&proj).unwrap(),
            "{tool}: the task's own work tree"
        );
    }
    // A tool the agent is not offered is not run, and a task that is not the crewmate's has no environment.
    let up = dev(&r.dir, &r.id, &r.pane, "atlas_up", json!({})).await;
    assert!(
        up.unwrap_err().contains("not a tool"),
        "atlas_up is the owner's"
    );
    let other = dev(
        &r.dir,
        &r.id,
        "crew:nobody:nothing",
        "atlas_status",
        json!({}),
    )
    .await;
    assert!(other.is_err());
    assert_eq!(audit(&r, "devenv_call").await.len(), 2);
    r.client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

// Two tasks of one server never share a port offset, and the offset a task is granted is the one its agent runs with.
#[tokio::test(flavor = "multi_thread")]
async fn every_running_task_has_a_port_offset_of_its_own_in_its_agents_environment() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let out = tmp.path().join("offsets");
    std::fs::create_dir_all(&out).unwrap();
    let agent = format!(
        "echo \"$ATLAS_PORT_OFFSET\" > '{}/'\"${{ATLAS_PANE_KEY##*:}}\"\nsleep 600\nexit 0",
        out.display()
    );
    use_agent_bin(&fake_agent(tmp.path(), "claude", &agent));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let mut seen = vec![];
    for name in ["a", "b"] {
        let id = crewmate_on(&client, &proj).await;
        let task = send(&client, &id, name).await;
        let t = wait_task_state(&client, &id, &task, "running", HANG).await;
        let pane = t["pane"].as_str().unwrap().to_string();
        let granted = dev(
            &dir,
            &id,
            &pane,
            "atlas_start_service",
            json!({"service": "redis"}),
        )
        .await
        .unwrap()["offset"]
            .as_u64()
            .unwrap();
        // The agent wrote its environment's offset as it started.
        let file = out.join(&task);
        let start = std::time::Instant::now();
        let env = loop {
            match std::fs::read_to_string(&file) {
                Ok(t) if !t.trim().is_empty() => break t.trim().parse::<u64>().unwrap(),
                _ => {
                    assert!(start.elapsed() < HANG, "the agent never wrote its offset");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        };
        assert_eq!(
            env, granted,
            "the agent runs with the offset it was granted"
        );
        seen.push(granted);
    }
    assert_eq!(seen[0] % 100, 0);
    assert_ne!(seen[0], seen[1], "two live tasks, two offsets: {seen:?}");
    assert!(seen.iter().all(|n| *n >= 100));
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

// ── acceptance: what a task started stops when the task ends, whatever the end ────────────────

/// Run a task whose agent starts a service and then does `tail`; wait until the task is over; the calls hostd made
/// to `atlas`, and the work tree.
async fn calls_after(tail: &str, cancel: bool) -> (Vec<String>, String) {
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let (_, log) = fake_atlas(tmp.path());
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&start_redis()).shell(tail).script(),
    ));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "work").await;
    let hub = hub_of(&dir).await;
    let audit_calls = || async {
        client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": "devenv_call", "limit": 5}),
            )
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .len()
    };
    if cancel {
        // The agent is asleep inside `tail`: wait until it has asked for the service.
        let start = std::time::Instant::now();
        while audit_calls().await == 0 {
            assert!(start.elapsed() < HANG, "the agent never started a service");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        client
            .call("crewmate_cancel", json!({"id": id, "task": task}))
            .await
            .unwrap();
    }
    // A task is running until its run is over: after its services were stopped and its tree released.
    let start = std::time::Instant::now();
    loop {
        let t = task_of(&client, &id, &task).await;
        if matches!(t["state"].as_str(), Some("done" | "failed" | "cancelled"))
            && hub.crew.runners.running_tasks(&id).is_empty()
        {
            break;
        }
        assert!(start.elapsed() < HANG, "the task never ended: {t}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
    (calls(&log), proj.to_string_lossy().into_owned())
}

/// How many times hostd asked `atlas` to stop the stack of `work`.
fn downs(calls: &[String], work: &str) -> usize {
    calls
        .iter()
        .filter(|c| **c == format!("down --dir {work}"))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_services_stop_when_the_task_is_done() {
    let _bin = lock_agent_bin().await;
    let (calls, work) = calls_after(&Hooks::new().done("Done.").script(), false).await;
    assert_eq!(downs(&calls, &work), 1, "{calls:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_services_stop_when_the_task_fails() {
    let _bin = lock_agent_bin().await;
    let (calls, work) = calls_after("exit 1", false).await;
    assert_eq!(downs(&calls, &work), 1, "{calls:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_services_stop_when_the_task_is_cancelled() {
    let _bin = lock_agent_bin().await;
    let (calls, work) = calls_after("sleep 600", true).await;
    assert_eq!(downs(&calls, &work), 1, "{calls:?}");
}

// A task that never started anything has nothing to stop: hostd does not run `atlas down` for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_started_no_service_stops_nothing() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let (_, log) = fake_atlas(tmp.path());
    let script = Hooks::new().done("Read only.").script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "look").await;
    wait_task_state(&client, &id, &task, "done", HANG).await;
    let hub = hub_of(&tmp.path().join("hostd")).await;
    while !hub.crew.runners.running_tasks(&id).is_empty() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(calls(&log), Vec::<String>::new());
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
}

// A hostd that stopped with a task's services running (the process died before the task ended) leaves a record; the
// next one stops the stack before any task comes back, and removes the record.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_hostd_stops_the_stacks_the_last_one_left() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (_, log) = fake_atlas(tmp.path());
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Left").await;
    let work = tmp.path().join("left-work");
    std::fs::create_dir_all(&work).unwrap();
    let record = dir
        .join("crew")
        .join(&id)
        .join("devenv")
        .join("task-old.json");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(
        &record,
        json!({"crewmate_id": id, "task_id": "task-old", "work": work, "services": ["redis"],
               "gate": null, "offset": 100, "used": true, "gate_run": null})
        .to_string(),
    )
    .unwrap();
    let hub = hub_of(&dir).await;
    assert!(devenv::has_leftovers(&hub));
    devenv::sweep(&hub).await;
    let done = calls(&log);
    assert_eq!(done.len(), 1, "{done:?}");
    assert!(
        done[0].starts_with("down --dir ")
            && done[0].ends_with(&work.to_string_lossy().into_owned()),
        "{done:?}"
    );
    assert!(!record.exists(), "the record is gone with the stack");
    assert!(!devenv::has_leftovers(&hub));
    client.call("shutdown", json!({})).await.ok();
    TEST_ATLAS.set(None);
}

// ── acceptance: a finished task carries its review ────────────────────────────────────────────

/// `volatile` values pinned so the stored fixture is the same on every run.
fn pin(review: &mut Value) {
    review["branch"] = json!("main");
    if review["gate"]["ran_at"].is_u64() {
        review["gate"]["ran_at"] = json!(1700000100);
    }
    // The stored output of the run: hostd's folder of the test's temp dir, and the run's random id.
    if review["gate"]["log"].is_string() {
        review["gate"]["log"] = json!("crew/crewmate-review/gates/g-run.log");
    }
    for c in review["captures"].as_array_mut().into_iter().flatten() {
        c["path"] = json!(format!(
            ".atlas/attachments/task-review-1/{}",
            c["name"].as_str().unwrap()
        ));
    }
}

/// `task` as the serializer writes it with what changes from run to run pinned: what the clients' fixture holds.
fn pinned_task(task: &Value) -> Value {
    let mut task: crate::crew::store::Task = serde_json::from_value(task.clone()).unwrap();
    task.id = "task-review-1".into();
    task.ts = 1700000000;
    task.started_at = Some(1700000005);
    task.finished_at = Some(1700000200);
    task.pane = Some("crew:crewmate-review:task-review-1".into());
    task.steps.clear();
    task.usage = None;
    for a in &mut task.attachments {
        a.path = format!(".atlas/attachments/task-review-1/{}", a.name);
    }
    let mut live = serde_json::to_value(&task).unwrap();
    pin(&mut live["review"]);
    live
}

// The whole review of one task, made by a real run: the agent edits the profile, writes a file, runs the gate through
// hostd, captures, opens a pull request and says it is done. The review names the branch, the pull request the
// command printed, the files and their lines (the one the agent did not add included), the gate's exit code and that
// it went through the heavy queue, the captures, and the change to `.atlas/crew.yaml` (the open item of #686).
#[tokio::test(flavor = "multi_thread")]
async fn a_finished_task_has_a_review_with_the_gate_exit_code_the_pr_url_and_a_changed_profile() {
    let _bin = lock_agent_bin().await;
    let _capture = capture::TEST_LOCK.lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let (_, atlas_log) = fake_atlas(tmp.path());
    *TEST_RUNNER.lock() = Some((fake_runner(tmp.path(), &full_report(&[])), HANG));
    let post = |tool: &str, body: &str| {
        format!(
            "CID=$(printf '%s' \"$ATLAS_PANE_KEY\" | cut -d: -f2)\n\
             curl -s -X POST \"http://127.0.0.1:${{ATLAS_HOOK_PORT}}/crew/$CID/{tool}\" \
             -H \"X-Atlas-Hook-Token: ${{ATLAS_HOOK_TOKEN}}\" -H 'Content-Type: application/json' \
             -d \"{{\\\"pane_key\\\":\\\"${{ATLAS_PANE_KEY}}\\\",{body}}}\" > \"$PWD/../{tool}.json\""
        )
    };
    let edit = "printf 'pub fn a() {}\\n' > src/new.rs\n\
                printf '#[test]\\nfn adds() {\\n    assert_eq!(1 + 1, 2);\\n    assert!(true);\\n    assert!(2 > 1);\\n}\\n' > src/tests.rs\n\
                printf 'gate: true\\nservices: [redis, server, web]\\n' > .atlas/crew.yaml\n";
    let gh = "gh pr create --fill";
    let script = Hooks::new()
        .shell(edit)
        .shell(&post("gate", "\\\"args\\\":{}"))
        .shell(&post(
            "capture",
            "\\\"args\\\":{\\\"url\\\":\\\"http://localhost:3000/\\\",\\\"widths\\\":[390,1440],\\\"themes\\\":[\\\"dark\\\"]}",
        ))
        .post(json!({"event": "pre_tool_use", "tool_name": "Bash", "tool_input": {"command": gh}}))
        .post(json!({"event": "post_tool_use", "tool_name": "Bash", "tool_input": {"command": gh},
                     "tool_response": {"stdout": "https://github.com/codeatlasdev/demo/pull/42\n"}}))
        .done("Opened the pull request.")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "rework the tests").await;
    let done = wait_task_state(&client, &id, &task, "done", HANG).await;

    let review = &done["review"];
    assert!(review.is_object(), "a finished task has a review: {done}");
    // The gate: hostd ran it, through the heavy queue, and its exit code is the one the gate gave.
    assert_eq!(review["gate"]["exit_code"], 3, "{review}");
    assert_eq!(review["gate"]["command"], "echo the-gate-says-no; exit 3");
    assert_eq!(review["gate"]["heavy"], true);
    let heavy = calls(&atlas_log);
    assert!(
        heavy.len() == 1
            && heavy[0].starts_with("run --heavy --label crew ")
            && heavy[0].ends_with("-- sh -c echo the-gate-says-no; exit 3"),
        "the gate went through `atlas run --heavy`: {heavy:?}"
    );
    // The pull request is the URL `gh pr create` printed.
    assert_eq!(
        review["pr_url"],
        "https://github.com/codeatlasdev/demo/pull/42"
    );
    // The files: the tracked one the agent rewrote, the one it made and did not add, and the profile.
    let files: Vec<(&str, u64, u64)> = review["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap(),
                f["additions"].as_u64().unwrap(),
                f["deletions"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        files,
        [
            (".atlas/crew.yaml", 1, 1),
            ("src/new.rs", 1, 0),
            ("src/tests.rs", 1, 0)
        ],
        "most changed first, then by path"
    );
    assert_eq!(
        (
            review["files_total"].as_u64(),
            review["additions"].as_u64(),
            review["deletions"].as_u64()
        ),
        (Some(3), Some(3), Some(1))
    );
    // The change to the profile the task made in its own work (#686): the gate was loosened.
    assert_eq!(
        review["profile"],
        json!({"status": "changed", "fields": ["gate"]})
    );
    // The captures the agent took (the fake runner makes every cell; the task asked for two widths, dark).
    let captures = review["captures"].as_array().unwrap();
    assert_eq!(captures.len(), 2, "{review}");
    assert!(captures.iter().all(|c| c["mime"] == "image/png"));
    assert!(review["branch"].as_str().is_some_and(|b| !b.is_empty()));

    // The task as the serializer writes it, the volatile values pinned, is what the clients' fixture holds.
    let live = pinned_task(&done);
    super::contract::check("crewmate_task_review.json", &live);
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    *TEST_RUNNER.lock() = None;
    TEST_ATLAS.set(None);
}

// A restart loses the command tape, never the journal: with no URL printed that hostd could read, the pull request is
// the open one whose head is the branch, asked of GitHub because the journal says the task ran `gh pr create`.
#[tokio::test(flavor = "multi_thread")]
async fn the_pull_request_is_asked_of_github_when_the_tape_has_no_url() {
    use super::github_fake::FakeGithub;
    use crate::crew::github::{PullRequest, TEST_GITHUB_API};
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    git(
        &proj,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/codeatlasdev/demo.git",
        ],
    );
    let api = std::sync::Arc::new(FakeGithub::new("crew"));
    api.prs.lock().insert(
        "main".into(),
        PullRequest {
            number: 7,
            url: "https://github.com/codeatlasdev/demo/pull/7".into(),
        },
    );
    *TEST_GITHUB_API.lock() = Some(api);
    crate::crew::runner::TEST_GITHUB_LOGGED_IN.set(Some(true));
    let gh = "gh pr create --fill";
    let script = Hooks::new()
        .post(json!({"event": "pre_tool_use", "tool_name": "Bash", "tool_input": {"command": gh}}))
        .post(json!({"event": "post_tool_use", "tool_name": "Bash", "tool_input": {"command": gh}}))
        .done("Opened it.")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "open a pr").await;
    let done = wait_task_state(&client, &id, &task, "done", HANG).await;
    assert_eq!(
        done["review"]["pr_url"], "https://github.com/codeatlasdev/demo/pull/7",
        "{done}"
    );
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    crate::crew::runner::TEST_GITHUB_LOGGED_IN.set(None);
    *TEST_GITHUB_API.lock() = None;
}

// A task that was cancelled still leaves a tree to look at: its review lists what it changed, and says nothing about a
// gate or a pull request it never made. A task with nothing to show has no `review` key at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_task_reviews_what_it_left_and_a_task_with_nothing_has_no_review() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        "printf 'x\\n' > src/half.rs\nexit 1",
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "half").await;
    let start = std::time::Instant::now();
    let failed = loop {
        let t = task_of(&client, &id, &task).await;
        if t["state"] == "failed" {
            break t;
        }
        assert!(start.elapsed() < HANG, "{t}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let review = &failed["review"];
    assert_eq!(review["files"][0]["path"], "src/half.rs", "{failed}");
    // The profile names a gate and the agent never ran it: the review says so, never an absence.
    assert_eq!(
        review["gate"],
        json!({"ran": false, "command": "echo the-gate-says-no; exit 3"}),
        "{review}"
    );
    assert!(review["pr_url"].is_null(), "{review}");
    super::contract::check(
        "crewmate_task_review_gate_not_run.json",
        &pinned_task(&failed),
    );
    client.call("shutdown", json!({})).await.ok();

    // Nothing changed, nothing asked, nothing captured: no review.
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("Nothing to do.").script(),
    ));
    git(&proj, &["clean", "-fdq"]);
    let client = daemon(&tmp.path().join("hostd2")).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "nothing").await;
    let done = wait_task_state(&client, &id, &task, "done", HANG).await;
    assert!(done.get("review").is_none(), "{done}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}

// A repository whose profile has no gate has no gate entry in a review; one whose profile has a gate the agent never
// called shows "not run" on a task that finished normally too (the failed one above is the other end).
#[tokio::test(flavor = "multi_thread")]
async fn the_gate_is_said_not_run_only_when_the_profile_has_one() {
    let _bin = lock_agent_bin().await;
    for (profile, expected) in [
        (
            ZELVO,
            json!({"ran": false, "command": "echo the-gate-says-no; exit 3"}),
        ),
        ("services: [redis]\n", Value::Null),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let proj = repo_with_profile(tmp.path(), profile);
        let script = Hooks::new()
            .shell("printf 'pub fn b() {}\\n' > src/b.rs")
            .done("Added b.")
            .script();
        use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
        let client = daemon(&tmp.path().join("hostd")).await;
        let id = crewmate_on(&client, &proj).await;
        let task = send(&client, &id, "add b").await;
        let done = wait_task_state(&client, &id, &task, "done", HANG).await;
        assert_eq!(done["review"]["files"][0]["path"], "src/b.rs", "{done}");
        assert_eq!(done["review"]["gate"], expected, "{profile}: {done}");
        client.call("shutdown", json!({})).await.ok();
        crate::crew::runner::set_test_agent_bin(None);
    }
}

// ── #992: the gate is hostd's run, not the agent's turn ────────────────────────────────────────

/// The gate's command holds the test's temp directory (the file that lets it end): a fixed one in the fixture.
fn pin_gate_command(mut task: Value) -> Value {
    task["review"]["gate"]["command"] =
        json!("while [ ! -f /tmp/go ]; do sleep 0.1; done; echo the-late-gate-says-no; exit 3");
    task
}

/// The JSON an MCP tool answered (its one text block).
fn tool_json(r: &Value) -> Value {
    serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
}

async fn audit_of(client: &HostClient, id: &str, kind: &str) -> Vec<Value> {
    client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": kind, "limit": 50}),
        )
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

/// The path of the stored output on the task's review.
async fn after_log(client: &HostClient, id: &str, task: &str) -> String {
    stored_task(client, id, task).await["review"]["gate"]["log"]
        .as_str()
        .expect("the review names the stored output")
        .to_string()
}

async fn stored_task(client: &HostClient, id: &str, task: &str) -> Value {
    let v = client
        .call("crewmate_tasks", json!({"id": id, "limit": 20}))
        .await
        .unwrap();
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task)
        .unwrap()
        .clone()
}

// A gate longer than the tool-call wait (omp backgrounds the call, as on the real server): the `gate` tool answers
// `running` with a run id, the agent ends its turn with no result, and hostd still records the run when it ends:
// the task shows "gate running" in its review, then the result, `gate_status` reports it, and the audit has `gate_run`.
#[tokio::test(flavor = "multi_thread")]
async fn a_gate_that_outlives_the_tool_call_wait_is_recorded_after_the_turn_ends() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let go = tmp.path().join("go");
    let gate = format!(
        "while [ ! -f {} ]; do sleep 0.1; done; echo the-late-gate-says-no; exit 3",
        go.display()
    );
    let proj = repo_with_profile(tmp.path(), &format!("gate: {gate}\nservices: []\n"));
    fake_atlas(tmp.path());
    devenv::gate::TEST_WAIT.set(Some(Duration::from_millis(300)));
    let answer = tmp.path().join("gate-answer.json");
    let ask = format!(
        "CID=$(printf '%s' \"$ATLAS_PANE_KEY\" | cut -d: -f2)\n\
         curl -s -X POST \"http://127.0.0.1:${{ATLAS_HOOK_PORT}}/crew/$CID/gate\" \
         -H \"X-Atlas-Hook-Token: ${{ATLAS_HOOK_TOKEN}}\" -H 'Content-Type: application/json' \
         -d \"{{\\\"pane_key\\\":\\\"${{ATLAS_PANE_KEY}}\\\",\\\"args\\\":{{}}}}\" > '{}'",
        answer.display()
    );
    let script = Hooks::new()
        .shell("printf 'pub fn c() {}\\n' > src/c.rs")
        .shell(&ask)
        .done("The gate is running in the background, I have no result yet.")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = crewmate_on(&client, &proj).await;
    let task = send(&client, &id, "add c and run the gate").await;
    let done = wait_task_state(&client, &id, &task, "done", HANG).await;
    let pane = done["pane"].as_str().unwrap().to_string();

    // What the agent was told: not a result, a run to poll.
    let first: Value = serde_json::from_str(&std::fs::read_to_string(&answer).unwrap()).unwrap();
    assert_eq!(first["state"], "running", "{first}");
    let run_id = first["run_id"].as_str().unwrap().to_string();
    assert!(run_id.starts_with("g-"), "{first}");
    assert!(
        first["next"].as_str().unwrap().contains("gate_status"),
        "the agent is told how to poll: {first}"
    );

    // The turn is over and the task is done, with a review that says the gate runs, and nothing recorded yet.
    assert_eq!(done["review"]["gate"]["running"], true, "{done}");
    assert_eq!(done["review"]["gate"]["command"], json!(gate));
    assert!(done["review"]["gate"]["exit_code"].is_null(), "{done}");
    super::contract::check(
        "crewmate_task_review_gate_running.json",
        &pin_gate_command(pinned_task(&done)),
    );
    assert!(audit_of(&client, &id, "gate_run").await.is_empty());
    let status = |wait: bool| {
        let (dir, id, pane, run_id) = (dir.clone(), id.clone(), pane.clone(), run_id.clone());
        async move {
            tool_json(
                &crate::crew::mcp::call_for_test(
                    &dir,
                    &id,
                    &pane,
                    "gate_status",
                    json!({"run_id": run_id, "wait": wait}),
                )
                .await
                .unwrap(),
            )
        }
    };
    let still = status(false).await;
    assert_eq!(
        (still["state"].as_str(), still["run_id"].as_str()),
        (Some("running"), Some(run_id.as_str()))
    );
    // Waiting holds the call only up to the bound, then says it still runs: the agent is never held past its own limit.
    let t = std::time::Instant::now();
    assert_eq!(status(true).await["state"], "running");
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());

    // The gate ends. `gate_status` says finished, and by then the audit and the review have it.
    std::fs::write(&go, "").unwrap();
    let mut result = status(true).await;
    for _ in 0..100 {
        if result["state"] == "finished" {
            break;
        }
        result = status(true).await;
    }
    assert_eq!(result["state"], "finished", "{result}");
    assert_eq!(result["exit_code"], 3);
    assert_eq!(result["passed"], false);
    assert!(
        result["output"]
            .as_str()
            .unwrap()
            .contains("the-late-gate-says-no")
    );
    // The whole output is in hostd's store, and the audit, the review and what the agent reads name it.
    let log = after_log(&client, &id, &task).await;
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .contains("the-late-gate-says-no"),
        "{log}"
    );
    assert!(
        result["output"]
            .as_str()
            .unwrap()
            .ends_with(&format!("[full output: {log}]")),
        "{result}"
    );
    let recorded = audit_of(&client, &id, "gate_run").await;
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0]["log"], json!(log));
    assert_eq!(recorded[0]["run_id"], json!(run_id));
    assert_eq!(recorded[0]["task_id"], json!(task));
    assert_eq!(recorded[0]["exit_code"], 3);
    let after = stored_task(&client, &id, &task).await;
    let gate_after = &after["review"]["gate"];
    assert_eq!(gate_after["exit_code"], 3, "{after}");
    assert!(gate_after.get("running").is_none(), "{after}");
    assert_eq!(gate_after["heavy"], true);
    super::contract::check(
        "crewmate_task_review_gate_filled.json",
        &pin_gate_command(pinned_task(&after)),
    );
    // Asking again once it ended answers the same result, and with no run_id the task's latest.
    let again = tool_json(
        &crate::crew::mcp::call_for_test(&dir, &id, &pane, "gate_status", json!({}))
            .await
            .unwrap(),
    );
    assert_eq!(
        (again["state"].as_str(), again["run_id"].as_str()),
        (Some("finished"), Some(run_id.as_str()))
    );
    // A run id of nobody's is refused, not made up.
    let err = crate::crew::mcp::call_for_test(
        &dir,
        &id,
        &pane,
        "gate_status",
        json!({"run_id": "g-nope"}),
    )
    .await
    .unwrap_err();
    assert!(err.contains("no gate run g-nope"), "{err}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
    devenv::gate::TEST_WAIT.set(None);
}

// The gate of a task that is cancelled ends with it (a cancel, a pause and a wall limit all go through `kill_running`):
// no gate keeps a heavy slot for a task nobody wants. The run is recorded as a run that did not finish.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_task_ends_its_gate_run_and_records_it_as_failed() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(
        tmp.path(),
        "gate: while true; do sleep 0.1; done\nservices: []\n",
    );
    fake_atlas(tmp.path());
    let r = running(tmp.path(), &proj, "sleep 600\nexit 0").await;
    let started = tool_json(
        &crate::crew::mcp::call_for_test(&r.dir, &r.id, &r.pane, "gate", json!({"wait": false}))
            .await
            .unwrap(),
    );
    assert_eq!(
        started["state"], "running",
        "wait false answers at once: {started}"
    );
    let run_id = started["run_id"].as_str().unwrap().to_string();
    // A second call while it goes on joins it instead of starting another.
    let joined = tool_json(
        &crate::crew::mcp::call_for_test(&r.dir, &r.id, &r.pane, "gate", json!({"wait": false}))
            .await
            .unwrap(),
    );
    assert_eq!(joined["run_id"], json!(run_id));
    let hub = hub_of(&r.dir).await;
    crate::crew::runner::cancel(&hub, &hub.crew.store, &r.id, &r.task).unwrap();
    let mut result = Value::Null;
    for _ in 0..100 {
        result = tool_json(
            &crate::crew::mcp::call_for_test(
                &r.dir,
                &r.id,
                &r.pane,
                "gate_status",
                json!({"run_id": run_id, "wait": true}),
            )
            .await
            .unwrap(),
        );
        if result["state"] == "finished" {
            break;
        }
    }
    assert_eq!(result["state"], "finished", "{result}");
    assert_eq!(result["passed"], false);
    assert!(
        result["error"].is_string(),
        "a run that did not finish says why: {result}"
    );
    let recorded = audit_of(&r.client, &r.id, "gate_run").await;
    assert_eq!(recorded.len(), 1, "one run, never two: {recorded:?}");
    assert!(recorded[0]["error"].is_string(), "{recorded:?}");
    r.client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
}

// #710: a gate is a heavy job of its task, bounded like the agent's own. hostd hands it the hold and the end of the task's
// time in the environment `atlas run --heavy` reads; when the guard ends its holder (the second layer, which does not
// depend on the process), the run is recorded as stopped at that limit: in the review the task carries and in the audit,
// not as a bare exit code.
#[tokio::test(flavor = "multi_thread")]
async fn a_gate_stopped_at_its_hold_is_recorded_as_stopped_by_that_limit() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let release = tmp.path().join("release");
    let proj = repo_with_profile(
        tmp.path(),
        &format!(
            "gate: while [ ! -f {} ]; do sleep 0.1; done; exit 143\nservices: []\n",
            release.display()
        ),
    );
    // `atlas run --heavy` as the queue's job: it logs the bounds it was given, then runs the gate.
    let log = tmp.path().join("bounds.log");
    let script = format!(
        "echo \"max_run=$ATLAS_HEAVY_MAX_RUN\" >> '{}'\ncase \"$1\" in\n  run) while [ \"$1\" != \"--\" ]; do shift; done; shift; exec \"$@\" ;;\nesac\nexit 0",
        log.display()
    );
    TEST_ATLAS.set(Some(
        fake_agent(tmp.path(), "atlas", &script)
            .to_string_lossy()
            .into_owned(),
    ));
    let r = running(tmp.path(), &proj, "sleep 600\nexit 0").await;
    let started = tool_json(
        &crate::crew::mcp::call_for_test(&r.dir, &r.id, &r.pane, "gate", json!({"wait": false}))
            .await
            .unwrap(),
    );
    let run_id = started["run_id"].as_str().unwrap().to_string();
    // The default hold (60 minutes) is in the job's environment, as it is in the agent's.
    for _ in 0..100 {
        if std::fs::read_to_string(&log).is_ok_and(|t| t.contains("max_run=3600")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .contains("max_run=3600"),
        "the gate's job got no hold: {:?}",
        std::fs::read_to_string(&log)
    );
    // The guard ends the holder of this run's job, found by its label, then the process ends.
    let hub = hub_of(&r.dir).await;
    let name = hub.crew.store.load_crewmate(&r.id).unwrap().name;
    let label = format!("crew {name} {}", r.task);
    assert_eq!(
        hub.crew
            .gates
            .note_stopped(&r.id, Some(&label), crate::crew::resources::Limit::Hold)
            .as_deref(),
        Some(r.task.as_str())
    );
    std::fs::write(&release, "").unwrap();
    let mut result = Value::Null;
    for _ in 0..100 {
        result = tool_json(
            &crate::crew::mcp::call_for_test(
                &r.dir,
                &r.id,
                &r.pane,
                "gate_status",
                json!({"run_id": run_id, "wait": true}),
            )
            .await
            .unwrap(),
        );
        if result["state"] == "finished" {
            break;
        }
    }
    assert_eq!(result["state"], "finished", "{result}");
    assert_eq!(result["passed"], false);
    assert_eq!(result["exit_code"], 143);
    let said = result["error"].as_str().unwrap_or_default();
    assert!(
        said.contains("the gate was stopped") && said.contains("60 minutes (heavy_hold_minutes)"),
        "{result}"
    );
    let recorded = audit_of(&r.client, &r.id, "gate_run").await;
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!(recorded[0]["error"], result["error"], "{recorded:?}");
    r.client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
}

// A hostd that stopped while a gate ran forgot the run: the review it left must not say "running" for ever. The next hostd
// makes it a failed run that says why.
#[tokio::test(flavor = "multi_thread")]
async fn a_review_left_running_by_a_hostd_that_stopped_is_failed_at_the_next_start() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Gate").await;
    let hub = hub_of(&dir).await;
    let mut t = crate::crew::store::Task::new("test", "work");
    t.id = "task-stale".into();
    t.state = crate::crew::store::TaskState::Done;
    t.review = Some(crate::crew::store::review::Review {
        gate: Some(crate::crew::store::review::ReviewGate::running(
            "bun run check".into(),
            5,
        )),
        ..Default::default()
    });
    hub.crew.store.append_task(&id, &t).unwrap();
    devenv::gate::recover(&hub);
    let gate = hub
        .crew
        .store
        .task(&id, "task-stale")
        .unwrap()
        .review
        .unwrap()
        .gate
        .unwrap();
    assert!(!gate.running && !gate.passed(), "{gate:?}");
    assert_eq!(
        gate.error.as_deref(),
        Some("hostd restarted before the gate ended")
    );
    assert_eq!(gate.command, "bun run check");
    client.call("shutdown", json!({})).await.ok();
}

// ── what the next message says while a task that ended is being cleaned up (#1543) ────────────

/// An `atlas` whose `down` is `down`, a shell body: the services of a task that is over take that long to stop.
fn atlas_that_stops(root: &Path, down: &str) {
    let script = format!(
        "case \"$1\" in\n  down) {down} ;;\n  run) while [ \"$1\" != \"--\" ]; do shift; done; shift; exec \"$@\" ;;\nesac\nexit 0"
    );
    let bin = fake_agent(root, "atlas", &script);
    TEST_ATLAS.set(Some(bin.to_string_lossy().into_owned()));
}

/// The task once it says `code` in `stage`.
async fn at_stage(client: &HostClient, id: &str, task: &str, code: &str) -> Value {
    let start = std::time::Instant::now();
    loop {
        let t = task_of(client, id, task).await;
        if t["stage"]["code"] == code {
            return t;
        }
        assert!(start.elapsed() < HANG, "never said {code}: {t}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn crewmate_state_of(client: &HostClient, id: &str) -> Value {
    client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()["state"]
        .clone()
}

// The owner sent "oi" and the thread showed only "x Edit" under it, the header said Working: the task before it had
// ended and hostd was still stopping what it started.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_message_says_the_previous_task_is_being_cleaned_up_and_nobody_reads_working() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let go = tmp.path().join("go");
    atlas_that_stops(
        tmp.path(),
        &format!("while [ ! -f {} ]; do sleep 0.05; done", go.display()),
    );
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&start_redis()).done("Done.").script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let first = send(&client, &id, "work").await;
    wait_task_state(&client, &id, &first, "done", HANG).await;

    let next = send(&client, &id, "oi").await;
    let waiting = at_stage(&client, &id, &next, "cleaning_previous").await;
    assert_eq!(waiting["state"], "queued");
    assert_eq!(waiting["stage"]["after"], json!(first));
    assert!(waiting["stage"]["since"].as_u64().unwrap() > 0, "{waiting}");
    assert_eq!(crewmate_state_of(&client, &id).await, "idle");

    std::fs::write(&go, "").unwrap();
    let done = wait_task_state(&client, &id, &next, "done", HANG).await;
    assert!(done.get("stage").is_none(), "{done}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
}

// One tree for the crewmate: services that will not stop hold the next task out of it, and both tasks say so. A time
// limit alone would start it beside them.
#[tokio::test(flavor = "multi_thread")]
async fn services_that_will_not_stop_hold_the_next_task_out_of_the_tree_and_say_so() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let go = tmp.path().join("go");
    atlas_that_stops(tmp.path(), &format!("[ -f {} ] || sleep 600", go.display()));
    devenv::TEST_DOWN_LIMIT.set(Some(Duration::from_millis(300)));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&start_redis()).done("Done.").script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let first = send(&client, &id, "work").await;
    wait_task_state(&client, &id, &first, "done", HANG).await;
    let next = send(&client, &id, "oi").await;

    let held = at_stage(&client, &id, &next, "cleanup_stuck").await;
    assert_eq!(held["state"], "queued");
    assert_eq!(held["stage"]["after"], json!(first));
    let ended = task_of(&client, &id, &first).await;
    assert_eq!(
        ended["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| { s["text"].as_str().unwrap().contains("did not stop") })
            .count(),
        1,
        "the first task says it once: {ended}"
    );
    assert!(
        !audit_of(&client, &id, "devenv_stop_failed")
            .await
            .is_empty()
    );
    // A late cancel of the ended task does not rewrite how it ended.
    client
        .call("crewmate_cancel", json!({"id": id, "task": first}))
        .await
        .unwrap();
    assert_eq!(task_of(&client, &id, &first).await["state"], "done");
    // Past several limits it is still out of the tree.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let still = task_of(&client, &id, &next).await;
    assert_eq!(still["state"], "queued", "{still}");
    assert!(still.get("started_at").is_none(), "{still}");

    // They stop: the next try of hostd's lets it in.
    std::fs::write(&go, "").unwrap();
    wait_task_state(&client, &id, &next, "done", HANG).await;
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
    devenv::TEST_DOWN_LIMIT.set(None);
}

// hostd restarted while the services of an ended task would not stop: the new one holds the tree from its first moment,
// not only once a stop of its own has failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_during_a_stop_that_fails_still_holds_the_next_task_out_of_the_tree() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let go = tmp.path().join("go");
    atlas_that_stops(tmp.path(), &format!("[ -f {} ] || sleep 600", go.display()));
    devenv::TEST_DOWN_LIMIT.set(Some(Duration::from_millis(300)));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&start_redis()).done("Done.").script(),
    ));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = crewmate_on(&client, &proj).await;
    let first = send(&client, &id, "work").await;
    wait_task_state(&client, &id, &first, "done", HANG).await;
    super::fixture::stop_daemon(client, &dir).await;

    let client = daemon(&dir).await;
    // Sent before the new hostd's first stop can have failed.
    let next = send(&client, &id, "oi").await;
    let held = at_stage(&client, &id, &next, "cleanup_stuck").await;
    assert_eq!(held["stage"]["after"], json!(first));
    assert!(held.get("started_at").is_none(), "{held}");
    assert_eq!(crewmate_state_of(&client, &id).await, "idle");

    std::fs::write(&go, "").unwrap();
    wait_task_state(&client, &id, &next, "done", HANG).await;
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
    devenv::TEST_DOWN_LIMIT.set(None);
}

/// A first task done whose services will not stop (until `go` exists), and a second one held behind it.
struct Held {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    tmp: tempfile::TempDir,
    client: HostClient,
    id: String,
    first: String,
    next: String,
}

impl Held {
    async fn new() -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let proj = repo_with_profile(tmp.path(), ZELVO);
        let go = tmp.path().join("go");
        atlas_that_stops(tmp.path(), &format!("[ -f {} ] || sleep 600", go.display()));
        devenv::TEST_DOWN_LIMIT.set(Some(Duration::from_millis(300)));
        devenv::TEST_HYGIENE.set(Some(tmp.path().join("registry")));
        use_agent_bin(&fake_agent(
            tmp.path(),
            "claude",
            &Hooks::new()
                .shell(&start_redis())
                .shell(&format!(
                    "echo \"$ATLAS_PORT_OFFSET\" >> '{}'",
                    tmp.path().join("ports").display()
                ))
                .done("Done.")
                .script(),
        ));
        let client = daemon(&tmp.path().join("hostd")).await;
        let id = crewmate_on(&client, &proj).await;
        let first = send(&client, &id, "work").await;
        wait_task_state(&client, &id, &first, "done", HANG).await;
        let next = send(&client, &id, "oi").await;
        Self {
            _bin: bin,
            tmp,
            client,
            id,
            first,
            next,
        }
    }

    /// The work folder of the first task, as its record names it.
    async fn work(&self) -> PathBuf {
        let hub = hub_of(&self.tmp.path().join("hostd")).await;
        let record = hub
            .crew
            .store
            .crewmate_dir(&self.id)
            .join("devenv")
            .join(format!("{}.json", self.first));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(record).unwrap()).unwrap();
        PathBuf::from(v["work"].as_str().unwrap())
    }

    async fn end(self) {
        std::fs::write(self.tmp.path().join("go"), "").unwrap();
        self.client.call("shutdown", json!({})).await.ok();
        crate::crew::runner::set_test_agent_bin(None);
        TEST_ATLAS.set(None);
        devenv::TEST_DOWN_LIMIT.set(None);
        devenv::TEST_GIVE_UP.set(None);
        devenv::TEST_HYGIENE.set(None);
    }
}

// The task deleted its own folder: `atlas down` cannot even start there, and the queue was stuck behind it for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_work_folder_that_is_gone_with_nothing_of_it_alive_counts_as_stopped() {
    let r = Held::new().await;
    at_stage(&r.client, &r.id, &r.next, "cleanup_stuck").await;
    std::fs::remove_dir_all(r.work().await).unwrap();
    // The folder was the project itself: the next task leaves the queue and says the project is gone.
    let next = wait_task_state(&r.client, &r.id, &r.next, "failed", HANG).await;
    assert!(
        next["error"].as_str().unwrap().contains("project"),
        "{next}"
    );
    r.end().await;
}

// Gone folder, but the machine's process registry still knows a live service of it: it is not said to have stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_work_folder_that_is_gone_with_a_service_still_alive_does_not_count_as_stopped() {
    use atlas_core::hygiene::{Kind, Owner, Registry, Root};
    let r = Held::new().await;
    at_stage(&r.client, &r.id, &r.next, "cleanup_stuck").await;
    let work = r.work().await;
    let me = Owner::current();
    Registry::at(&r.tmp.path().join("registry"))
        .add_root(Root {
            session: "s".into(),
            owner: me,
            pid: me.pid,
            start: me.start,
            kind: Kind::Service,
            label: "redis".into(),
            project: Some(work.to_string_lossy().into_owned()),
            started_at: 0,
        })
        .unwrap();
    std::fs::remove_dir_all(&work).unwrap();
    // Several stop attempts later it is still held.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let t = task_of(&r.client, &r.id, &r.next).await;
    assert_eq!(t["state"], "queued", "{t}");
    r.end().await;
}

// Services that never stop do not hold the person's queue for ever: after the bound the next task runs on other ports.
#[tokio::test(flavor = "multi_thread")]
async fn services_that_never_stop_stop_holding_the_next_task_after_a_while() {
    devenv::TEST_GIVE_UP.set(Some(Duration::from_secs(1)));
    let r = Held::new().await;
    wait_task_state(&r.client, &r.id, &r.next, "done", HANG).await;
    let ended = task_of(&r.client, &r.id, &r.first).await;
    assert!(
        ended["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["text"].as_str().unwrap().contains("on other ports")),
        "{ended}"
    );
    assert!(
        !audit_of(&r.client, &r.id, "devenv_stop_gave_up")
            .await
            .is_empty()
    );
    let ports = std::fs::read_to_string(r.tmp.path().join("ports")).unwrap();
    let ports: Vec<&str> = ports.lines().collect();
    assert_eq!(ports.len(), 2, "{ports:?}");
    assert_ne!(ports[0], ports[1], "the ended task keeps its ports");
    // The retries go on, and end once the services stop.
    std::fs::write(r.tmp.path().join("go"), "").unwrap();
    let hub = hub_of(&r.tmp.path().join("hostd")).await;
    let record = hub
        .crew
        .store
        .crewmate_dir(&r.id)
        .join("devenv")
        .join(format!("{}.json", r.first));
    let start = std::time::Instant::now();
    while record.exists() {
        assert!(start.elapsed() < HANG, "the retries stopped");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    r.end().await;
}

// A tree of its own for each task (`concurrency`): the next one has nothing to wait for, and takes other ports while
// the first one's services are still stopping.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_with_a_tree_per_task_starts_the_next_one_during_cleanup_on_other_ports() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = super::clean_tree::remote(tmp.path());
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join(".atlas")).unwrap();
    std::fs::write(src.join(".atlas/crew.yaml"), ZELVO).unwrap();
    git(&src, &["add", "-A"]);
    git(&src, &["commit", "-q", "-m", "profile"]);
    let go = tmp.path().join("go");
    atlas_that_stops(
        tmp.path(),
        &format!("while [ ! -f {} ]; do sleep 0.05; done", go.display()),
    );
    let ports = tmp.path().join("ports");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .shell(&start_redis())
            .shell(&format!(
                "echo \"$ATLAS_PORT_OFFSET\" >> '{}'",
                ports.display()
            ))
            .done("Done.")
            .script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Many", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap();
    for prompt in ["one", "two", "three"] {
        let task = send(&client, &id, prompt).await;
        // Each ends while every earlier one still stops its services.
        wait_task_state(&client, &id, &task, "done", HANG).await;
    }
    let seen: Vec<String> = std::fs::read_to_string(&ports)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let distinct: std::collections::BTreeSet<_> = seen.iter().collect();
    assert_eq!(distinct.len(), 3, "{seen:?}");
    std::fs::write(&go, "").unwrap();
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
}
