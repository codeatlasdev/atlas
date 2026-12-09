//! A task of a headless engine (claude, codex, opencode, omp) leaves the same trace as a terminal one while
//! it works: a step per tool call, streamed as a `crewmate_task` push, and a `tool_call` audit line each
//! (#677). The engines are fake CLIs that replay what the real ones printed (`engine/testdata`, see the note
//! in `engine/tests.rs`), holding back the final reply until the test says so, so what the client saw before
//! the task ended is what streamed.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state,
};
use crate::HostClient;

pub(super) const CLAUDE: &str = include_str!("../engine/testdata/claude.jsonl");
const CODEX: &str = include_str!("../engine/testdata/codex-from-schema.jsonl");
const OPENCODE: &str = include_str!("../engine/testdata/opencode.jsonl");
const OMP: &str = include_str!("../engine/testdata/omp.jsonl");

/// A stream split where the final reply begins: the lines before it are what the engine prints while it
/// works, the rest what it prints when it is done.
fn split(stream: &str, first_final_line: impl Fn(&str, &str) -> bool) -> (String, String) {
    let lines: Vec<&str> = stream.lines().collect();
    let at = (0..lines.len())
        .rev()
        .find(|&i| {
            first_final_line(
                lines[i],
                lines.get(i.wrapping_sub(1)).copied().unwrap_or(""),
            )
        })
        .expect("the split line is in the stream");
    (lines[..at].join("\n") + "\n", lines[at..].join("\n") + "\n")
}

/// A fake `kind` CLI: prints the working part, waits for `<dir>/release`, prints the rest.
pub(super) fn engine_bin(dir: &Path, kind: &str, stream: &str) -> PathBuf {
    let (head, tail) = match kind {
        // The reply is the last assistant message: the one after the last tool result.
        "claude" => split(stream, |l, prev| {
            l.contains(r#""type":"assistant""#) && prev.contains("tool_result")
        }),
        "codex" => split(stream, |l, _| l.contains("agent_message")),
        "opencode" => split(stream, |l, _| l.contains(r#""type":"step_start""#)),
        // omp: the last turn is the one where the model speaks, after the tools' turn ended.
        _ => split(stream, |l, _| l.contains(r#""type":"turn_start""#)),
    };
    let (h, t) = (dir.join("head.jsonl"), dir.join("tail.jsonl"));
    std::fs::write(&h, head).unwrap();
    std::fs::write(&t, tail).unwrap();
    let release = dir.join("release");
    let pre = match kind {
        "omp" => "read -r _prompt\n".to_string(),
        "codex" => "while [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && echo 'Files: a.txt, b.rs' > \"$2\"; shift; done\n".to_string(),
        _ => String::new(),
    };
    fake_agent(
        dir,
        kind,
        &format!(
            "{pre}cat \"{h}\"\nwhile [ ! -f \"{r}\" ]; do sleep 0.05; done\ncat \"{t}\"",
            h = h.display(),
            r = release.display(),
            t = t.display(),
        ),
    )
}

pub(super) async fn new_crewmate(client: &HostClient, kind: &str) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": format!("Eng-{kind}"), "role": "r", "agent": kind, "approval": "auto",
                   "engine": {"kind": kind}}),
        )
        .await
        .unwrap();
    v["id"].as_str().unwrap().to_string()
}

async fn audit_tool_calls(client: &HostClient, id: &str) -> Vec<Value> {
    let v = client
        .call(
            "crewmate_audit",
            json!({"id": id, "limit": 500, "kind": "tool_call"}),
        )
        .await
        .unwrap();
    let mut e = v["entries"].as_array().unwrap().clone();
    e.reverse(); // oldest first
    e
}

/// Run one task on a `kind` engine replaying `stream`; check it recorded `steps` (text of each, in order)
/// as it ran, and one audit line per call. Returns the finished task.
async fn engine_task_records_its_tool_calls(kind: &str, stream: &str, steps: &[&str]) -> Value {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let bin = engine_bin(tmp.path(), kind, stream);
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some((kind.into(), bin.to_string_lossy().into_owned())));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = new_crewmate(&client, kind).await;
    let mut events = client.events();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "list the files", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("no task in {v}"))
        .to_string();

    // While the engine still works (its reply is held back) a client is told of every step.
    let mut pushed: Vec<Vec<String>> = vec![];
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let ev = events.recv().await.unwrap();
            // `steps` is absent from a task that has none yet.
            if ev["ev"] == "crewmate_task"
                && ev["task"]["id"] == task_id.as_str()
                && ev["task"]["state"] == "running"
            {
                let texts: Vec<String> = ev["task"]["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| s["text"].as_str().unwrap().to_string())
                    .collect();
                let all = texts.len() == steps.len();
                pushed.push(texts);
                if all {
                    break;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{kind}: not every step was pushed while it ran: {pushed:?}"));
    // One push per step, each one more than the last, in the order the engine made the calls.
    for (i, texts) in pushed.iter().filter(|t| !t.is_empty()).enumerate() {
        assert_eq!(texts, &steps[..=i].to_vec(), "{kind}: push {i}");
    }

    std::fs::write(tmp.path().join("release"), "").unwrap();
    let task = wait_task_state(&client, &id, &task_id, "done", atlas_core::scaling::HANG).await;
    let stored: Vec<&str> = task["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["text"].as_str().unwrap())
        .collect();
    assert_eq!(stored, steps, "{kind}: the stored steps");

    // The audit: `tool_call` per call between `task_started` and `task_finished`, with the full input.
    let calls = audit_tool_calls(&client, &id).await;
    assert_eq!(calls.len(), steps.len(), "{kind}: {calls:#?}");
    for (c, step) in calls.iter().zip(steps) {
        assert_eq!(c["task_id"], task_id.as_str());
        let tool = c["tool_name"].as_str().unwrap();
        assert!(step.starts_with(tool), "{kind}: {step} / {c}");
        assert!(c["tool_input"].is_object(), "{kind}: {c}");
        // What the call printed is in the line as a digest (#683): a SHA-256, never the output itself.
        assert!(
            c["result_digest"].as_str().is_some_and(|d| d.len() == 64),
            "{kind}: {c}"
        );
    }
    let v = client
        .call("crewmate_audit", json!({"id": id, "limit": 500}))
        .await
        .unwrap();
    let kinds: Vec<&str> = v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    let calls_between: Vec<&&str> = kinds
        .iter()
        .skip_while(|k| **k != "task_started")
        .take_while(|k| **k != "task_finished")
        .collect();
    assert_eq!(calls_between.len(), steps.len() + 1, "{kind}: {kinds:?}");

    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
    task
}

// Incident #677: none of these four recorded a step or a `tool_call` while their task ran.
#[tokio::test(flavor = "multi_thread")]
async fn a_claude_task_records_a_step_and_an_audit_line_per_tool_call() {
    let t = engine_task_records_its_tool_calls(
        "claude",
        CLAUDE,
        &["Bash ls missing-dir", "Bash ls -1"],
    )
    .await;
    assert!(t["reply"].as_str().is_some_and(|r| !r.is_empty()), "{t}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_codex_task_records_a_step_and_an_audit_line_per_tool_call() {
    let t = engine_task_records_its_tool_calls(
        "codex",
        CODEX,
        &[
            "Bash ls missing-dir",
            "Bash ls -1",
            "apply_patch /tmp/w/c.txt",
            "mcp__atlas__atlas_status api",
        ],
    )
    .await;
    assert_eq!(t["reply"], "Files: a.txt, b.rs");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opencode_task_records_a_step_and_an_audit_line_per_tool_call() {
    let t = engine_task_records_its_tool_calls(
        "opencode",
        OPENCODE,
        &["shell ls missing-dir", "shell ls -1"],
    )
    .await;
    assert!(
        t["reply"].as_str().is_some_and(|r| r.contains("a.txt")),
        "{t}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_omp_task_records_a_step_and_an_audit_line_per_tool_call() {
    let t = engine_task_records_its_tool_calls("omp", OMP, &["bash ls -1"]).await;
    assert!(t["reply"].as_str().is_some_and(|r| !r.is_empty()), "{t}");
}

// The same call reads the same in a terminal task and in an engine task: one step shape.
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_step_reads_like_the_step_of_a_terminal_agent_for_the_same_call() {
    let engine = engine_task_records_its_tool_calls(
        "claude",
        CLAUDE,
        &["Bash ls missing-dir", "Bash ls -1"],
    )
    .await;

    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let script = Hooks::new()
        .tool(
            "Bash",
            json!({"command": "ls -1", "description": "List files in current directory"}),
        )
        .done("ok")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Terminal").await;
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "p", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap();
    let terminal = wait_task_state(&client, &id, task_id, "done", atlas_core::scaling::HANG).await;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();

    assert_eq!(terminal["steps"][0]["text"], engine["steps"][1]["text"]);
    assert_eq!(
        terminal["steps"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        engine["steps"][1]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>()
    );
}
