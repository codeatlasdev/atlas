//! An omp crewmate gets the atlas MCP server (#687): hostd renders it into the extension package omp is started
//! with, and the fake omp (`fake_omp.mjs`) starts the server from that file as omp does and calls `capture` and
//! `ask_user` through it, over MCP's stdio. The server is the real `crew::mcp::serve`, in a child process of this
//! test binary (`mcp_server_child`), and the calls reach a real hostd.

use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use crate::crew::capture::tests::{fake_runner, full_report};
use crate::crew::capture::{self, TEST_RUNNER};

/// Not a test: the process a test below renders as the atlas MCP server (`engine::launch::TEST_MCP_SERVER`), because
/// the current executable is this test binary and not `atlas`. It serves the crewmate MCP protocol on stdio like
/// `atlas mcp --crewmate <id>`, from the env hostd gives the server; a run of the suite, where hostd gave none,
/// does nothing.
#[tokio::test]
async fn mcp_server_child() {
    let (Ok(id), Ok(_)) = (
        std::env::var("ATLAS_CREWMATE_ID"),
        std::env::var("ATLAS_HOOK_PORT"),
    ) else {
        return;
    };
    crate::crew::mcp::serve(&id).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_omp_crewmate_calls_capture_and_ask_user_through_the_rendered_mcp_config() {
    if Command::new("node").arg("--version").output().is_err() {
        eprintln!("SKIP: node is not installed, the fake omp cannot run");
        return;
    }
    let _capture = capture::TEST_LOCK.lock().await;
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");

    let mjs = tmp.path().join("fake_omp.mjs");
    std::fs::write(&mjs, include_str!("fake_omp.mjs")).unwrap();
    let calls = json!([
        {"toolName": "mcp__atlas_capture",
         "args": {"url": "http://localhost:3000/", "widths": [390], "themes": ["dark"]}},
        {"toolName": "mcp__atlas_ask_user",
         "args": {"question": "Which?", "options": [{"key": "a", "title": "A"}, {"key": "b", "title": "B"}]}},
    ]);
    let omp = fake_agent(
        tmp.path(),
        "omp",
        &format!(
            "FAKE_OMP_CALLS='{}' exec node '{}' \"$@\"",
            calls.to_string().replace('\'', "'\\''"),
            mjs.display()
        ),
    );
    *crate::crew::engine::TEST_ENGINE_PROGRAM.lock() =
        Some(("omp".into(), omp.to_string_lossy().into_owned()));
    *crate::crew::engine::launch::TEST_MCP_SERVER.lock() = Some((
        std::env::current_exe()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        vec![
            "--exact".into(),
            // libtest names tests from the crate root, without the crate's own name.
            format!(
                "{}::mcp_server_child",
                module_path!().split_once("::").unwrap().1
            ),
        ],
    ));
    *TEST_RUNNER.lock() = Some((
        fake_runner(tmp.path(), &full_report(&[])),
        atlas_core::scaling::HANG,
    ));

    let client = daemon(&dir).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Pat", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "look and ask", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();

    // The agent is blocked on `ask_user`: the question is on the task, as for any other engine.
    let start = std::time::Instant::now();
    let ask_id = loop {
        let v = client
            .call("crewmate_tasks", json!({"id": id, "limit": 5}))
            .await
            .unwrap();
        let now = v["tasks"]
            .as_array()
            .and_then(|t| t.iter().find(|t| t["id"] == task))
            .cloned()
            .unwrap_or_default();
        if let Some(a) = now["ask"]["id"].as_str() {
            break a.to_string();
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "never asked: {now}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": ask_id, "key": "b"}),
        )
        .await
        .unwrap();

    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let reply = done["reply"].as_str().unwrap();
    let ran = |tool: &str| {
        reply
            .lines()
            .find_map(|l| l.strip_prefix(&format!("ran: mcp__atlas_{tool}: ")))
            .unwrap_or_else(|| panic!("{tool} did not run: {reply}"))
    };
    let capture: Value = serde_json::from_str(ran("capture")).unwrap();
    assert_eq!(capture["visited"], 2, "{capture}");
    let answer: Value = serde_json::from_str(ran("ask_user")).unwrap();
    assert_eq!(
        answer["answer"], "b",
        "the agent read the owner's answer: {answer}"
    );
    let kept =
        crate::crew::attachments::task_dir(&crate::crew::store::CrewStore::new(&dir), &id, &task);
    assert!(
        kept.join("webkit-390-dark.png").is_file(),
        "the capture was attached to the task"
    );

    *crate::crew::engine::TEST_ENGINE_PROGRAM.lock() = None;
    *crate::crew::engine::launch::TEST_MCP_SERVER.lock() = None;
    *TEST_RUNNER.lock() = None;
    client.call("shutdown", json!({})).await.ok();
}
