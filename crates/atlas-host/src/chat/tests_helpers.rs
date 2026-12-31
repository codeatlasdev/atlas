//! A chat's helpers: what each engine says of them, and the person's words to one.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::tests::{Rig, events};
use super::tests_faults::{OMP, cut};
use super::*;

/// Two helpers start while the turn waits at its card; then the engine answers each `steer_subagent` as scripted.
fn with_helpers(answers: &[&str]) -> String {
    let helper = |id: &str| {
        format!(
            r#"{{"type":"subagent_lifecycle","payload":{{"id":"{id}","agent":"task","status":"started","parentToolCallId":"toolu_0"}}}}"#
        )
    };
    let (a, b) = (helper("Alpha"), helper("Beta"));
    let mut then = vec![a.as_str(), b.as_str()];
    then.extend_from_slice(answers);
    then.push("!hang");
    cut(OMP, r#""value":"#, &then)
}

const TOOK: [&str; 2] = [
    r#">{"id":"t","type":"steer_subagent"}"#,
    r#"{"id":"t","type":"response","command":"steer_subagent","success":true}"#,
];

fn said_to(thread: &[Value]) -> Vec<(&str, &str)> {
    thread
        .iter()
        .filter_map(|l| {
            Some((
                l["prompt"]["parent"].as_str()?,
                l["prompt"]["text"].as_str()?,
            ))
        })
        .collect()
}

async fn helpers_up(rig: &Rig, script: &str) -> String {
    rig.script("omp", script);
    let chat = rig.open("omp").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    rig.until(&chat, "Beta", |l| l["event"]["id"] == "Beta")
        .await;
    chat
}

fn tell(chat: &str, id: &str, helper: &str, text: &str) -> Value {
    json!({"conversation": chat, "client_id": id, "helper": helper, "text": text})
}

#[tokio::test(flavor = "multi_thread")]
async fn words_to_a_helper_reach_it_alone_once_and_stand_in_the_thread_as_said_to_it() {
    let rig = Rig::new();
    let answers = [TOOK[0], TOOK[1], TOOK[0], TOOK[1]];
    let chat = helpers_up(&rig, &with_helpers(&answers)).await;
    assert_eq!(
        rig.ok("chat_open", json!({"conversation": chat})).await["capabilities"]["helpers"],
        "direct"
    );
    let first = tell(&chat, "t1", "Alpha", "use the old parser");
    assert_eq!(rig.ok("chat_tell", first.clone()).await["state"], "read");
    // The same id again: answered, and not written again.
    assert_eq!(rig.ok("chat_tell", first).await["state"], "read");
    rig.ok("chat_tell", tell(&chat, "t2", "Beta", "stop at the tests"))
        .await;
    let written: Vec<Value> = rig
        .log("in.log")
        .into_iter()
        .filter(|v| v["type"] == "steer_subagent")
        .map(|v| json!([v["subagentId"], v["message"]]))
        .collect();
    assert_eq!(
        written,
        [
            json!(["Alpha", "use the old parser"]),
            json!(["Beta", "stop at the tests"])
        ]
    );
    let thread = rig.thread(&chat).await;
    assert_eq!(
        said_to(&thread),
        [
            ("Alpha", "use the old parser"),
            ("Beta", "stop at the tests")
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_is_over_refuses_with_its_code_and_nothing_is_said() {
    let rig = Rig::new();
    let refuse = [
        TOOK[0],
        r#"{"id":"t","type":"response","command":"steer_subagent","success":false,"error":"Subagent not running"}"#,
    ];
    let chat = helpers_up(&rig, &with_helpers(&refuse)).await;
    // One hostd never heard of is not written; one omp says is over is refused by its answer.
    for (id, helper) in [("t1", "Gamma"), ("t2", "Alpha")] {
        let refused = rig
            .call("chat_tell", tell(&chat, id, helper, "are you there"))
            .await;
        assert!(
            refused
                .as_ref()
                .is_err_and(|e| e.contains("chat.helper_gone")),
            "{helper}: {refused:?}"
        );
    }
    let written = rig.log("in.log");
    assert_eq!(
        written
            .iter()
            .filter(|v| v["type"] == "steer_subagent")
            .count(),
        1
    );
    assert!(said_to(&rig.thread(&chat).await).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_with_no_way_to_its_helpers_says_relay_and_refuses() {
    let rig = Rig::new();
    let chat = rig.open("claude").await;
    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["capabilities"]["helpers"], "relay");
    let refused = rig.call("chat_tell", tell(&chat, "t1", "k", "hi")).await;
    assert!(refused.is_err_and(|e| e.contains("chat.unsupported")));
}

/// Shapes of codex-cli 0.179's `generate-json-schema` (`collabAgentToolCall`, `subAgentActivity`): no codex was run.
#[test]
fn codex_shows_its_helpers_and_keeps_their_work_out_of_the_conversation() {
    let mut d = adapter::of(std::path::Path::new("/nobody"), "codex")
        .unwrap()
        .driver(PathBuf::from("/work"), None);
    let mut out = driver::Outs::new();
    let item = |thread: &str, item: Value| json!({"method": "item/completed", "params": {"threadId": thread, "item": item}});
    for line in [
        item(
            "main",
            json!({"type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent", "status": "completed",
                   "prompt": "Look at the parser.", "senderThreadId": "main", "receiverThreadIds": ["sub1"],
                   "agentsStates": {"sub1": {"status": "running"}}}),
        ),
        item(
            "sub1",
            json!({"type": "agentMessage", "id": "m1", "text": "Reading it."}),
        ),
        json!({"method": "turn/completed", "params": {"threadId": "sub1", "turn": {"status": "completed"}}}),
        item(
            "main",
            json!({"type": "subAgentActivity", "id": "a1", "kind": "completed", "agentThreadId": "sub1",
                   "agentPath": "/root/parser"}),
        ),
    ] {
        d.line(&line, &mut out);
    }
    assert!(
        !out.iter().any(|o| matches!(o, driver::Out::Turn(_))),
        "a helper's turn is not the conversation's"
    );
    let told: Vec<Value> = events(&Vec::from(out))
        .into_iter()
        .map(|e| json!([e["type"], e["id"], e["state"], e["parent"], e["brief"]]))
        .collect();
    assert_eq!(
        told,
        [
            json!(["child", "sub1", "running", null, "Look at the parser."]),
            json!(["message", "m1", null, "sub1", null]),
            json!(["child", "sub1", "done", null, "Look at the parser."]),
        ]
    );
}
