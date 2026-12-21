//! Read-only runs (#1243), through a real hostd: a task that only looks. hostd refuses a call whose journal class is
//! `write` or `external` before any mode, rule, grant or person decides, and audits it as `read_only_refused`.
//! Calls cross the real MCP `approve` tool of claude, as in `policy.rs`.

use serde_json::{Value, json};

use super::permissions::{Rig, rig};
use super::policy::{bash, set};
use crate::crew::store::{CrewStore, Task};

/// Store a task of `rig`'s crewmate through its JSON (the stored format), read-only or not.
fn store_task(rig: &Rig, id: &str, read_only: bool) {
    let mut v = serde_json::to_value(Task::new("test", "look")).unwrap();
    v["id"] = json!(id);
    if read_only {
        v["read_only"] = json!(true);
    }
    let task: Task = serde_json::from_value(v).unwrap();
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &task)
        .unwrap();
}

fn message(reply: &Value) -> String {
    reply["message"].as_str().unwrap_or_default().to_string()
}

/// What a read-only task must not do, and the class hostd names for each: `(tool, input, class)`.
fn changes(rig: &Rig) -> Vec<(&'static str, Value, &'static str)> {
    vec![
        ("Bash", bash("git push origin feat/x"), "external"),
        ("Bash", bash("gh pr comment 12 --body hello"), "external"),
        (
            "Bash",
            bash("curl -X POST https://example.com/hook -d x=1"),
            "external",
        ),
        (
            "Edit",
            json!({"file_path": rig.tree("src/a.rs"), "old_string": "a", "new_string": "b"}),
            "write",
        ),
        ("Bash", bash("rm foo.txt"), "write"),
        ("Bash", bash("echo hi > out.txt"), "write"),
    ]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_task_is_refused_every_write_and_external_call_in_every_mode() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t-ro", true);
    for mode in ["bypass", "ask", "edits"] {
        rig.set_mode(mode).await.unwrap();
        for (tool, input, class) in changes(&rig) {
            let reply = rig.decided("t-ro", tool, input.clone()).await;
            assert_eq!(reply["behavior"], "deny", "{mode} {tool} {input}: {reply}");
            let text = message(&reply);
            assert!(
                text.contains(&format!(
                    "this run is read-only: {class} calls are not allowed"
                )),
                "{mode} {tool} {input}: the agent reads what and why: {text}"
            );
        }
    }
    // Full bypass lifts the rails, never this.
    rig.set_mode("full").await.unwrap();
    for (tool, input, _) in changes(&rig) {
        let reply = rig.decided("t-ro", tool, input.clone()).await;
        assert_eq!(reply["behavior"], "deny", "full {tool} {input}: {reply}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_is_audited_with_the_class_and_the_first_words_of_the_call() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t-ro", true);
    rig.decided("t-ro", "Bash", bash("git push origin feat/x"))
        .await;
    rig.decided("t-ro", "Bash", bash("rm foo.txt")).await;
    let refused = rig.audit("read_only_refused").await;
    assert_eq!(refused.len(), 2, "{refused:?}");
    let by_class = |class: &str| {
        refused
            .iter()
            .find(|e| e["class"] == class)
            .unwrap_or_else(|| panic!("no {class} entry in {refused:?}"))
    };
    let external = by_class("external");
    assert_eq!(external["task_id"], "t-ro");
    assert_eq!(external["tool"], "Bash");
    assert_eq!(external["summary"], "git push origin feat/x");
    assert_eq!(by_class("write")["summary"], "rm foo.txt");
    // A refusal is a decision like any other: nobody was asked and nothing waits.
    let decisions = rig.audit("approval_decision").await;
    assert!(
        decisions
            .iter()
            .all(|d| d["decision"] == "deny" && d["rule"] == "read_only"),
        "{decisions:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_task_can_still_look_and_a_task_that_is_not_read_only_is_not_touched() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t-ro", true);
    store_task(&rig, "t-rw", false);
    for (tool, input) in [
        ("Bash", bash("git log --oneline -5")),
        ("Bash", bash("gh pr list --state open")),
        ("Bash", bash("grep -rn TODO src")),
        ("Read", json!({"file_path": rig.tree("src/a.rs")})),
        ("Grep", json!({"pattern": "TODO"})),
        ("Glob", json!({"pattern": "**/*.rs"})),
        ("WebSearch", json!({"query": "rust 1.100"})),
    ] {
        assert_eq!(
            rig.decided("t-ro", tool, input.clone()).await,
            json!({"behavior": "allow"}),
            "{tool} {input}"
        );
    }
    // The same calls of a task that is not read-only run, as they always did.
    for (tool, input, _) in changes(&rig) {
        assert_eq!(
            rig.decided("t-rw", tool, input.clone()).await,
            json!({"behavior": "allow"}),
            "{tool} {input}"
        );
    }
    assert!(rig.audit("read_only_refused").await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn in_ask_mode_a_read_is_not_refused_it_waits_for_a_person_as_it_always_did() {
    let rig = rig("claude", "ask").await;
    store_task(&rig, "t-ro", true);
    let (call, ev) = rig.held("t-ro", "Bash", bash("git log")).await;
    rig.answer(&ev, true, None, None).await;
    assert_eq!(call.await.unwrap()["behavior"], "allow");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_policy_rule_lowers_it() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t-ro", true);
    set(
        &rig,
        "crew",
        None,
        json!([{"id": "let-it-push", "label": "x", "match": {"argv_prefix": ["git", "push"]},
                "effect": "allow", "reason": "x"}]),
    )
    .await
    .unwrap();
    let reply = rig
        .decided("t-ro", "Bash", bash("git push origin feat/x"))
        .await;
    assert_eq!(reply["behavior"], "deny", "{reply}");
    assert!(message(&reply).contains("read-only"), "{reply}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_task_keeps_its_memory_notes_its_question_and_its_own_look_tools() {
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t-ro", true);
    let memory = CrewStore::new(&rig.dir).memory_path(&rig.id);
    for (tool, input) in [
        (
            "Edit",
            json!({"file_path": memory, "old_string": "a", "new_string": "b"}),
        ),
        ("mcp__atlas__ask_user", json!({"question": "which one?"})),
        ("mcp__atlas__my_tasks", json!({})),
        ("mcp__atlas__atlas_status", json!({})),
    ] {
        assert_eq!(
            rig.decided("t-ro", tool, input.clone()).await,
            json!({"behavior": "allow"}),
            "{tool}"
        );
    }
    // What runs a program or changes the project through hostd's own tools is not looking.
    for tool in [
        "mcp__atlas__gate",
        "mcp__atlas__atlas_start_service",
        "mcp__atlas__set_ui",
    ] {
        let reply = rig.decided("t-ro", tool, json!({})).await;
        assert_eq!(reply["behavior"], "deny", "{tool}: {reply}");
    }
    // The look is not the memory note of somebody else's file.
    let elsewhere = rig
        .decided(
            "t-ro",
            "Edit",
            json!({"file_path": rig.tree("notes.md"), "old_string": "a", "new_string": "b"}),
        )
        .await;
    assert_eq!(elsewhere["behavior"], "deny", "{elsewhere}");
}
