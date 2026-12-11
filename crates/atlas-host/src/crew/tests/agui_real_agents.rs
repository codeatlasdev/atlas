//! A real LangGraph agent (served by the real `ag-ui-langgraph`) and a real Mastra agent (served by the real
//! `@ag-ui/mastra`) as crewmates (R9, #706): each interrupts, the interrupt parks a card, the answer is the next run's
//! `resume` and the run finishes. Neither needs a key: LangGraph's graph is one node that interrupts, Mastra's model is a
//! mock whose tool call needs approval. The LangGraph adapter built the way its default is (`legacy`) reports the
//! interrupt as a CUSTOM event and a plain finish: the task must fail by name, not end `done`.
//!
//! Ignored by default: they need Python with `scripts/agui/agents/requirements.txt` (`ATLAS_AGUI_PYTHON`, default
//! `python3`) and `bun install` in `scripts/agui/agents/mastra`. The `AG-UI agents` workflow runs them on a schedule
//! and when what they exercise changes; a developer runs them with `cargo test -p atlas-host --lib agui_real -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde_json::{Value, json};

use super::fixture::{daemon, wait_task_state};
use crate::HostClient;

fn agents_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/agui/agents")
}

/// A child that is killed when it goes out of scope.
struct Agent(tokio::process::Child, u16);

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.start_kill();
    }
}

async fn free_port() -> u16 {
    tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

async fn spawn(mut cmd: tokio::process::Command, port: u16) -> Agent {
    let child = cmd
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .expect("the agent starts");
    for _ in 0..300 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            return Agent(child, port);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the agent never listened on {port}");
}

async fn langgraph(legacy: bool) -> Agent {
    let port = free_port().await;
    let py = std::env::var("ATLAS_AGUI_PYTHON").unwrap_or_else(|_| "python3".into());
    let mut c = tokio::process::Command::new(py);
    c.arg(agents_dir().join("langgraph_agent.py"))
        .arg(port.to_string());
    if legacy {
        c.arg("legacy");
    }
    spawn(c, port).await
}

async fn mastra() -> Agent {
    let port = free_port().await;
    let dir = agents_dir().join("mastra");
    assert!(
        dir.join("node_modules").exists(),
        "run `bun install` in {}",
        dir.display()
    );
    let mut c = tokio::process::Command::new("bun");
    c.arg("agent.ts").arg(port.to_string()).current_dir(dir);
    spawn(c, port).await
}

async fn crewmate(client: &HostClient, port: u16) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Real", "role": "r", "agent": "claude", "approval": "auto", "engine": {"kind": "agui"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    client
        .call(
            "crew_agui_engine_set",
            json!({"id": id, "url": format!("http://127.0.0.1:{port}/agent")}),
        )
        .await
        .unwrap();
    id
}

async fn task(client: &HostClient, id: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "record invoice 42", "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

async fn parks_and_finishes(agent: &Agent, answer: &str, reply_has: &str, question_has: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, agent.1).await;
    let t = task(&client, &id).await;
    let parked = wait_task_state(
        &client,
        &id,
        &t,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(parked["action"]["kind"], "choose", "{parked}");
    let q = parked["action"]["question"].as_str().unwrap();
    assert!(q.contains(question_has), "{q}");
    assert!(
        parked["action"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == answer),
        "{parked}"
    );
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": t, "value": answer}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&client, &id, &t, "done", atlas_core::scaling::HANG).await;
    assert!(
        done["reply"].as_str().unwrap().contains(reply_has),
        "{done}"
    );
    let e: Value = client
        .call("crew_agui_engine_get", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(e["status"]["ok"], true, "{e}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Python with scripts/agui/agents/requirements.txt: the AG-UI agents workflow runs it"]
async fn agui_real_langgraph_interrupt_parks_a_card_and_the_answer_resumes_it() {
    let agent = langgraph(false).await;
    parks_and_finishes(&agent, "Pix", "Sent as Pix.", "Which format?").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Python with scripts/agui/agents/requirements.txt: the AG-UI agents workflow runs it"]
async fn agui_real_langgraph_legacy_interrupt_fails_by_name_and_is_never_done() {
    let agent = langgraph(true).await;
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate(&client, agent.1).await;
    let t = task(&client, &id).await;
    let v = loop {
        let v = client
            .call("crewmate_tasks", json!({"id": id, "limit": 5}))
            .await
            .unwrap();
        let task = v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == t)
            .cloned()
            .unwrap();
        if matches!(task["state"].as_str(), Some("failed" | "done")) {
            break task;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    };
    assert_eq!(v["state"], "failed", "{v}");
    let err = v["error"].as_str().unwrap();
    assert!(
        err.contains("agui.legacy_interrupt") && err.contains("emit_interrupt_outcome=True"),
        "{err}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs `bun install` in scripts/agui/agents/mastra: the AG-UI agents workflow runs it"]
async fn agui_real_mastra_tool_approval_parks_a_card_and_the_answer_resumes_it() {
    let agent = mastra().await;
    // Mastra's approval is an `{approved}` object: the card is Approve or Reject, the payload `{approved: true}`.
    parks_and_finishes(
        &agent,
        "Approve",
        "Recorded the invoice.",
        "mastra:tool_approval",
    )
    .await;
}
