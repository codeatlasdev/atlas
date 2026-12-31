//! The faults of the review of the first cut (amendment 4), each as a person would meet it.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::tests::{APPROVAL, QUESTION, Rig, notices, of};
use super::*;

const OMP: &str = include_str!("testdata/omp-approval.jsonl");

/// `recording` up to the first line that holds `before`, then `then`.
fn cut(recording: &str, before: &str, then: &[&str]) -> String {
    let mut lines: Vec<&str> = recording
        .lines()
        .take_while(|l| !l.contains(before))
        .collect();
    lines.extend_from_slice(then);
    lines.join("\n")
}

async fn refused(rig: &Rig, origin: &str, cmd: &str, args: Value) -> bool {
    let cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
    match handle_coded(&rig.hub, cmd, origin).await {
        Err(f) => format!("{f:?}").contains("chat.forbidden"),
        Ok(_) => false,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_client_reads_and_sends_but_never_answers_trusts_or_widens() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(
        rig.log("env.log")[0],
        json!(chat),
        "the engine knows it is a chat's"
    );
    let c = |extra: Value| {
        let mut v = json!({"conversation": chat});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    };
    for (cmd, args) in [
        (
            "chat_answer",
            c(json!({"ask": ask["id"], "answer": {"allow": true}})),
        ),
        ("chat_trust", json!({"dir": rig.path("work")})),
        ("chat_options", c(json!({"mode": "bypassPermissions"}))),
        ("chat_debug", c(json!({}))),
        ("chat_close", c(json!({"delete": true}))),
        ("chat_release", c(json!({"running": "stop"}))),
    ] {
        assert!(refused(&rig, "agent:p1", cmd, args).await, "{cmd}");
    }
    assert!(!refused(&rig, "agent:p1", "chat_since", c(json!({}))).await);
    assert!(
        !refused(
            &rig,
            "agent:p1",
            "chat_send",
            c(json!({"client_id": "m2", "text": "x"}))
        )
        .await
    );
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    let thread = rig.settled(&chat, "done").await;
    let resolved = thread
        .iter()
        .find(|l| l["event"]["type"] == "approval_resolved")
        .unwrap();
    assert_eq!(resolved["by"], "desktop", "who answered is kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn always_grants_the_rule_on_the_card_for_the_session_and_nothing_else() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(ask["rules"], json!(["Bash(touch made.txt)"]));
    rig.answer(&chat, &ask, json!({"allow": true, "always": true}))
        .await;
    rig.settled(&chat, "done").await;
    let sent = rig.log("in.log");
    let reply = sent
        .iter()
        .find(|v| v["type"] == "control_response")
        .unwrap();
    assert_eq!(
        reply["response"]["response"]["updatedPermissions"],
        json!([{"type": "addRules", "rules": [{"toolName": "Bash", "ruleContent": "touch made.txt"}],
                "behavior": "allow", "destination": "session"}])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_send_while_a_chat_is_closing_starts_no_second_engine() {
    let rig = std::sync::Arc::new(Rig::new());
    rig.script("claude", &cut(APPROVAL, "content_block_start", &["!hang"]));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.until(&chat, "read", |l| l["event"]["params"]["state"] == "read")
        .await;
    let (r, c) = (rig.clone(), chat.clone());
    let closing = tokio::spawn(async move {
        r.ok("chat_close", json!({"conversation": c, "delete": true}))
            .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let send = json!({"conversation": chat, "client_id": "m2", "text": "x"});
    assert!(rig.call("chat_send", send).await.is_err());
    closing.await.unwrap();
    assert_eq!(rig.log("argv.log").len(), 1);
    assert!(
        !rig.hub.dir.join("chat").join(&chat).exists(),
        "deleted stays deleted"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_steer_the_engine_refuses_goes_back_to_the_queue() {
    let rig = Rig::new();
    let refuse = [
        r#">{"id":"s","type":"steer"}"#,
        r#"{"id":"s","type":"response","command":"steer","success":false,"error":"the turn is over"}"#,
    ];
    rig.script("omp", &cut(OMP, r#""value":"#, &refuse));
    let chat = rig.open("omp").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    rig.send(&chat, "m2", "also this").await;
    rig.ok(
        "chat_steer",
        json!({"conversation": chat, "client_id": "m2"}),
    )
    .await;
    // After the refusal it waits again and can be edited; the thread never showed it as part of the turn.
    let edit =
        json!({"conversation": chat, "op": {"do": "edit", "client_id": "m2", "text": "later"}});
    for _ in 0..500 {
        if let Ok(queue) = rig.call("chat_queue", edit.clone()).await {
            assert_eq!(queue["items"][0]["client_id"], "m2");
            let thread = rig.thread(&chat).await;
            assert!(!thread.iter().any(|l| l["prompt"]["steer"] == true));
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "the refused message never came back: {:#?}",
        rig.thread(&chat).await
    );
}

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

#[tokio::test(flavor = "multi_thread")]
async fn a_big_picture_goes_up_in_pieces_and_is_never_base64_in_the_record() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    // Noise does not compress: about 3 MB of PNG, three times the most one request may be.
    let mut noise = vec![0u8; 1000 * 1000 * 3];
    atlas_core::sys::random_bytes(&mut noise).unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_raw(1000, 1000, noise)
        .unwrap()
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let mut put = Value::Null;
    let pieces: Vec<&[u8]> = png.chunks(512 * 1024).collect();
    for (seq, piece) in pieces.iter().enumerate() {
        put = rig
            .ok(
                "chat_picture_put",
                json!({"conversation": chat, "upload": "u1", "seq": seq,
                       "data": STANDARD.encode(piece), "last": seq + 1 == pieces.len()}),
            )
            .await;
    }
    let images = json!([{"mime": "image/png", "hash": put["hash"]}]);
    rig.ok(
        "chat_send",
        json!({"conversation": chat, "client_id": "m1", "text": "see", "images": images}),
    )
    .await;
    rig.ask(&chat).await;
    rig.ok(
        "chat_send",
        json!({"conversation": chat, "client_id": "m2", "text": "again", "images": images}),
    )
    .await;
    let user = rig
        .log("in.log")
        .into_iter()
        .find(|v| v["type"] == "user")
        .unwrap();
    assert_eq!(
        user["message"]["content"][1]["source"]["data"],
        STANDARD.encode(&png)
    );
    for file in ["record.json", "events.jsonl"] {
        let size = std::fs::metadata(rig.hub.dir.join("chat").join(&chat).join(file))
            .unwrap()
            .len();
        assert!(size < 64 * 1024, "{file} is {size} bytes");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_turn_keeps_hostd_from_leaving_as_idle() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    assert_eq!(rig.hub.activity().0, 0);
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(rig.hub.activity().0, 1);
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    rig.settled(&chat, "done").await;
    assert_eq!(rig.hub.activity().0, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_an_engine_that_never_took_the_message_ends_it() {
    let rig = Rig::new();
    rig.script("claude", &cut(APPROVAL, "command_lifecycle", &["!hang"]));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    for _ in 0..500 {
        if !rig.log("in.log").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    rig.ok("chat_stop", json!({"conversation": chat})).await;
    rig.script("claude", QUESTION);
    // Its interrupt is never answered: the process is ended, not waited for.
    rig.settled(&chat, "cancelled").await;
    rig.send(&chat, "m2", "again").await;
    rig.ask_of(&chat, "AskUserQuestion").await;
    assert_eq!(rig.log("argv.log").len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_carried_to_another_engine_survives_a_first_message_it_never_took() {
    let rig = Rig::new();
    rig.script("claude", QUESTION);
    rig.script("omp", "!die");
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "pick a database").await;
    let ask = rig.ask(&chat).await;
    rig.answer(&chat, &ask, json!({"answers": {"Which db?": "SQLite"}}))
        .await;
    rig.settled(&chat, "done").await;
    rig.ok("chat_switch", json!({"conversation": chat, "agent": "omp"}))
        .await;
    rig.send(&chat, "m2", "go on").await;
    rig.settled(&chat, "failed").await;
    rig.script("omp", OMP);
    rig.send(&chat, "m3", "try again").await;
    rig.ask_of(&chat, "bash").await;
    let prompt = rig
        .log("in.log")
        .into_iter()
        .rfind(|v| v["type"] == "prompt")
        .unwrap();
    let text = prompt["message"].as_str().unwrap();
    assert!(text.contains("User: pick a database"), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queue_left_by_a_trip_to_the_terminal_is_paused_not_stuck() {
    let rig = std::sync::Arc::new(Rig::new());
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    rig.send(&chat, "m2", "later").await;
    let (r, c) = (rig.clone(), chat.clone());
    let release = tokio::spawn(async move {
        r.ok(
            "chat_release",
            json!({"conversation": c, "running": "wait"}),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    release.await.unwrap();
    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["queue"]["paused"], true);
}

#[test]
fn chat_commands_that_wait_for_an_engine_get_the_long_deadline() {
    let long = crate::client::deadline_for("upgrade", &Value::Null);
    for cmd in ["chat_release", "chat_models", "chat_switch", "chat_close"] {
        assert_eq!(
            crate::client::deadline_for(cmd, &Value::Null),
            long,
            "{cmd}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_chosen_for_a_per_turn_engine_reaches_its_command() {
    let rig = Rig::new();
    rig.script(
        "opencode",
        include_str!("../crew/engine/testdata/opencode.jsonl"),
    );
    let chat = rig.open("opencode").await;
    rig.ok(
        "chat_options",
        json!({"conversation": chat, "model": "x/y"}),
    )
    .await;
    rig.send(&chat, "m1", "go").await;
    rig.settled(&chat, "done").await;
    assert!(
        rig.log("argv.log")[0]
            .to_string()
            .contains(r#""--model","x/y""#)
    );
}

/// A finished turn of claude, its engine still there.
async fn answered(rig: &Rig) -> String {
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    rig.settled(&chat, "done").await;
    chat
}

/// The pid hostd keeps of a chat's engine.
fn engine_pid(rig: &Rig, chat: &str) -> u32 {
    let kept = std::fs::read_to_string(rig.hub.dir.join("chat").join(chat).join("engine.pid"));
    kept.unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap()
}

async fn gone(pid: u32) -> bool {
    for _ in 0..500 {
        if !atlas_core::sys::pid_alive(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_an_earlier_processs_card_reaches_nothing() {
    let rig = Rig::new();
    rig.script(
        "claude",
        &cut(APPROVAL, r#">{"type":"control_response""#, &["!hang"]),
    );
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let first = rig.ask(&chat).await;
    let nothing = json!({"conversation": chat, "ask": first["id"], "answer": {}});
    let said = rig.call("chat_answer", nothing).await;
    assert!(
        said.is_err_and(|e| e.contains("chat.bad_answer")),
        "an empty answer is not a yes"
    );
    atlas_core::sys::force_kill(engine_pid(&rig, &chat));
    rig.settled(&chat, "failed").await;
    rig.script("claude", APPROVAL);
    rig.send(&chat, "m2", "again").await;
    let is = |l: &Value| l["event"]["type"] == "approval_held" && l["turn"] == "m2";
    let thread = rig.until(&chat, "second card", is).await;
    let second = thread.iter().find(|l| is(l)).unwrap()["ask"].clone();
    assert_ne!(second["id"], first["id"]);
    let late = json!({"conversation": chat, "ask": first["id"], "answer": {"allow": true}});
    assert!(
        rig.call("chat_answer", late)
            .await
            .is_err_and(|e| e.contains("chat.ask_gone"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_connection_is_not_given_the_chats_pushes() {
    let rig = Rig::new();
    rig.hub.set_origin(7, "crewmate:c1".into());
    let caps = vec!["chat_run".to_string()];
    assert_eq!(rig.hub.want(7, &caps)["caps"], json!([]));
    assert_eq!(rig.hub.want(8, &caps)["caps"], json!(["chat_run"]));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_gone_while_a_child_of_it_holds_a_pipe_still_ends_the_turn() {
    let rig = Rig::new();
    rig.script("claude", &cut(APPROVAL, "command_lifecycle", &["!orphan"]));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let thread = rig.settled(&chat, "failed").await;
    // Written to it, never confirmed: nobody knows whether it was taken.
    let states: Vec<&Value> = notices(&thread, "message")
        .iter()
        .map(|n| &n["event"]["params"]["state"])
        .collect();
    assert_eq!(
        states.last().unwrap().as_str(),
        Some("unknown"),
        "{states:?}"
    );
    // What held the pipe ends with the test, not with the suite.
    let held = std::fs::read_to_string(rig.path("work").join("orphan.pid")).unwrap();
    atlas_core::sys::kill_tree(held.parse().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_that_takes_the_session_of_an_idle_chat_refuses_the_next_send() {
    let rig = Rig::new();
    let chat = answered(&rig).await;
    let session = rig.ok("chat_open", json!({"conversation": chat})).await["session_id"].clone();
    let pty = json!({"cmd": "pty_create", "args":
        {"cwd": rig.path("work"), "argv": ["sh", "-c", "sleep 30", "x", session]}});
    let pty = crate::server::handle(
        &rig.hub,
        serde_json::from_value::<crate::protocol::Request>(
            json!({"id": 1, "cmd": "pty_create", "args": pty["args"]}),
        )
        .unwrap()
        .cmd,
        1,
    )
    .await
    .unwrap();
    let send = json!({"conversation": chat, "client_id": "m2", "text": "two writers"});
    let refused = rig.call("chat_send", send).await;
    assert!(refused.is_err_and(|e| e.contains("chat.session_in_terminal")));
    let id = pty["id"].as_str().or(pty["pty"].as_str()).unwrap();
    rig.hub.get(id).unwrap().signal("KILL").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_moved_to_a_terminal_keeps_its_session_id() {
    let rig = Rig::new();
    let chat = rig.open("claude").await;
    let session = rig.ok("chat_open", json!({"conversation": chat})).await["session_id"].clone();
    let left = rig.ok("chat_release", json!({"conversation": chat})).await;
    assert_eq!(left["argv"][1], "--session-id");
    assert_eq!(left["argv"][2], session);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_hostd_ends_what_the_last_one_left_without_being_asked_for_the_chat() {
    let rig = Rig::new();
    rig.script("claude", &cut(APPROVAL, "content_block_start", &["!hang"]));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.until(&chat, "read", |l| l["event"]["params"]["state"] == "read")
        .await;
    let pid = engine_pid(&rig, &chat);
    // The last hostd's memory, gone without ending anything.
    let old = rig.hub.chat.open.lock().remove(&chat).unwrap();
    let held = old.inner.lock().take_engine();
    old.inner.lock().releasing = true;
    sweep(&rig.hub);
    assert!(gone(pid).await);
    drop(held);
    let thread = rig.thread(&chat).await;
    assert_eq!(notices(&thread, "session_restarted").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_upgrade_ends_the_turn_and_the_engine_before_the_successor_reads() {
    let rig = Rig::new();
    rig.script("claude", &cut(APPROVAL, "content_block_start", &["!hang"]));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.until(&chat, "read", |l| l["event"]["params"]["state"] == "read")
        .await;
    let pid = engine_pid(&rig, &chat);
    end_all(&rig.hub).await;
    assert!(gone(pid).await);
    assert!(rig.hub.chat.open.lock().is_empty());
    let record = record::load(&rig.hub.dir, &chat).unwrap();
    assert_eq!(record.running, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_engine_is_ended_and_the_next_message_resumes() {
    let rig = Rig::new();
    *rig.hub.chat.idle.lock() = Some(Duration::from_millis(200));
    let chat = answered(&rig).await;
    let pid = engine_pid_or_none(&rig, &chat);
    if let Some(pid) = pid {
        assert!(gone(pid).await);
    }
    rig.send(&chat, "m2", "more").await;
    for _ in 0..500 {
        if rig.log("argv.log").len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(rig.log("argv.log")[1].to_string().contains("--resume"));
}

async fn starts(rig: &Rig, n: usize) {
    for _ in 0..500 {
        if rig.log("argv.log").len() == n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{n} starts, not {:?}", rig.log("argv.log"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_engine_starts_while_the_person_writes_and_takes_the_message_it_waited_for() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    let draft = |text: &str| json!({"conversation": chat, "text": text});
    rig.ok("chat_draft", draft("")).await;
    assert!(rig.log("argv.log").is_empty(), "nothing is written");
    rig.ok("chat_draft", draft("g")).await;
    starts(&rig, 1).await;
    rig.ok("chat_draft", draft("go")).await;
    let given = rig.log("in.log");
    assert!(given.iter().all(|l| l["type"] != "user"), "{given:?}");
    assert!(rig.thread(&chat).await.is_empty(), "nothing was said yet");
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    assert_eq!(rig.log("argv.log").len(), 1, "one engine for both");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_started_for_words_never_sent_ends_like_an_idle_one() {
    let rig = Rig::new();
    *rig.hub.chat.idle.lock() = Some(Duration::from_millis(300));
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    let draft = json!({"conversation": chat, "text": "g"});
    rig.ok("chat_draft", draft.clone()).await;
    starts(&rig, 1).await;
    let pid = engine_pid_or_none(&rig, &chat).unwrap();
    assert!(gone(pid).await);
    // Written again later: started again.
    rig.ok("chat_draft", draft).await;
    starts(&rig, 2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_dies_at_once_is_not_started_at_every_pause_of_the_writing() {
    let rig = Rig::new();
    rig.script("claude", "!die");
    let chat = rig.open("claude").await;
    for text in ["g", "go", "go o"] {
        rig.ok("chat_draft", json!({"conversation": chat, "text": text}))
            .await;
        starts(&rig, 1).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(rig.log("argv.log").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn writing_in_a_folder_not_trusted_starts_nothing() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let settings = rig.path("work/.claude/settings.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let hook =
        json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": "x"}]}]}});
    std::fs::write(&settings, hook.to_string()).unwrap();
    let chat = rig.open("claude").await;
    rig.ok("chat_draft", json!({"conversation": chat, "text": "g"}))
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rig.log("argv.log").is_empty(), "{:?}", rig.log("argv.log"));
}

fn engine_pid_or_none(rig: &Rig, chat: &str) -> Option<u32> {
    let kept = std::fs::read_to_string(rig.hub.dir.join("chat").join(chat).join("engine.pid"));
    kept.ok()?.split_whitespace().next()?.parse().ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_an_engine_cannot_take_is_refused_not_dropped() {
    let rig = Rig::new();
    let chat = rig.open("opencode").await;
    let send = json!({"conversation": chat, "client_id": "m1", "text": "see",
                      "images": [{"mime": "image/png", "data": "aGk="}]});
    assert!(
        rig.call("chat_send", send)
            .await
            .is_err_and(|e| e.contains("chat.unsupported"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_after_send_now_withdraws_the_message_and_keeps_it_once() {
    let rig = Rig::new();
    // Up to the card; then the steer, the card's answer and the interrupt, and the stopped turn's end.
    let mut lines: Vec<&str> = APPROVAL
        .lines()
        .take_while(|l| !l.starts_with('>') || !l.contains("control_response"))
        .collect();
    lines.extend([
        r#">{"type":"user","uuid":"STEER"}"#,
        r#">{"type":"control_response"}"#,
        r#">{"type":"control_request","request":{"subtype":"interrupt"}}"#,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#,
        "!hang",
    ]);
    rig.script("claude", &lines.join("\n"));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    rig.send(&chat, "m2", "also this").await;
    let c = json!({"conversation": chat});
    rig.ok(
        "chat_steer",
        json!({"conversation": chat, "client_id": "m2"}),
    )
    .await;
    let waiting = rig.thread(&chat).await;
    assert!(
        !waiting.iter().any(|l| l["prompt"]["steer"] == true),
        "not part of the turn before claude takes it"
    );
    // On its way to the turn is not the same as waiting for its end: a client can say which.
    let told = |thread: &[Value]| {
        let queue = |l: &&Value| l["event"]["code"] == "queue";
        thread.iter().rfind(queue).unwrap()["queue"]["steering"].clone()
    };
    assert_eq!(told(&waiting), json!(["m2"]));
    rig.ok("chat_stop", c).await;
    let thread = rig.settled(&chat, "cancelled").await;
    let queue = thread
        .iter()
        .rfind(|l| l["event"]["code"] == "queue")
        .unwrap();
    assert_eq!(queue["queue"]["items"][0]["client_id"], "m2", "{queue}");
    assert_eq!(queue["queue"]["items"].as_array().unwrap().len(), 1);
    assert_eq!(queue["queue"]["paused"], true);
    assert_eq!(told(&thread), json!([]));
    let sent = rig.log("in.log");
    let steer = sent.iter().filter(|v| v["type"] == "user").nth(1).unwrap();
    let of = |subtype: &str| {
        sent.iter()
            .position(|v| v["request"]["subtype"] == subtype)
            .unwrap_or_else(|| panic!("no {subtype} in {sent:#?}"))
    };
    let (cancel, interrupt) = (of("cancel_async_message"), of("interrupt"));
    assert!(cancel < interrupt, "an older claude starts it right after");
    assert_eq!(sent[cancel]["request"]["message_uuid"], steer["uuid"]);
    assert_eq!(sent[interrupt]["request"]["cancel_queued"], true);
    // Nothing that could still hold the message lives on.
    rig.ok(
        "chat_queue",
        json!({"conversation": chat, "op": {"do": "resume"}}),
    )
    .await;
    for _ in 0..500 {
        if rig.log("argv.log").len() == 2 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("resume reused the engine that was stopped with a message of its own");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_to_a_question_is_a_no_and_an_answer_is_kept_with_it() {
    for (answer, decision, behavior) in [
        (json!({"allow": false}), "deny", "deny"),
        (
            json!({"answers": {"Which db?": "SQLite"}}),
            "allow",
            "allow",
        ),
    ] {
        let rig = Rig::new();
        rig.script("claude", QUESTION);
        let chat = rig.open("claude").await;
        rig.send(&chat, "m1", "go").await;
        let ask = rig.ask(&chat).await;
        rig.answer(&chat, &ask, answer.clone()).await;
        let thread = rig.settled(&chat, "done").await;
        let resolved = thread
            .iter()
            .find(|l| l["event"]["type"] == "approval_resolved")
            .unwrap();
        assert_eq!(resolved["event"]["decision"], decision);
        assert_eq!(resolved["answers"], answer["answers"]);
        let sent = rig.log("in.log");
        let reply = sent
            .iter()
            .find(|v| v["type"] == "control_response")
            .unwrap();
        assert_eq!(reply["response"]["response"]["behavior"], behavior);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_background_report_does_not_end_the_persons_turn() {
    let rig = Rig::new();
    let report = r#"{"type":"result","subtype":"success","is_error":false,"result":"task over","origin":{"kind":"task-notification"}}"#;
    let script = cut(APPROVAL, "content_block_start", &[report, "!hang"]);
    rig.script("claude", &script);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.until(&chat, "read", |l| l["event"]["params"]["state"] == "read")
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let thread = rig.thread(&chat).await;
    assert!(
        !thread.iter().any(|l| l["event"]["phase"] == "done"),
        "{thread:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_of_a_dead_hostd_is_closed_and_its_id_is_not_used_again() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    // As a new hostd finds it: the chat read again from disk, the card never answered.
    rig.hub.chat.open.lock().clear();
    let thread = rig.settled(&chat, "failed").await;
    let resolved = thread
        .iter()
        .find(|l| l["event"]["type"] == "approval_resolved")
        .unwrap_or_else(|| panic!("the card still waits: {thread:#?}"));
    assert_eq!(resolved["event"]["req"], ask["id"]);
    rig.send(&chat, "m2", "again").await;
    let is = |l: &Value| l["event"]["type"] == "approval_held" && l["event"]["req"] != ask["id"];
    rig.until(&chat, "a card of its own", is).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_the_engine_no_longer_has_starts_again_with_the_conversation() {
    let rig = Rig::new();
    std::fs::create_dir_all(rig.path("home/.claude/projects")).unwrap();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    rig.settled(&chat, "done").await;
    // A later hostd, and no session file: claude removed it, or never wrote it.
    rig.hub.chat.open.lock().clear();
    rig.send(&chat, "m2", "and now").await;
    rig.until(&chat, "the second turn", |l| {
        l["event"]["code"] == "session_lost"
    })
    .await;
    for _ in 0..500 {
        let sent = rig.log("in.log");
        let users: Vec<&Value> = sent.iter().filter(|v| v["type"] == "user").collect();
        if users.len() == 2 {
            let text = users[1]["message"]["content"][0]["text"].as_str().unwrap();
            assert!(text.contains("go") && text.ends_with("and now"), "{text}");
            let argv = rig.log("argv.log")[1].to_string();
            assert!(
                argv.contains("--session-id") && !argv.contains("--resume"),
                "{argv}"
            );
            let first = rig.log("argv.log")[0].clone();
            let id = |v: &Value| {
                let v = v.as_array().unwrap();
                let at = v.iter().position(|a| a == "--session-id").unwrap();
                v[at + 1].clone()
            };
            assert_ne!(id(&first), id(&rig.log("argv.log")[1]), "a new session");
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the engine never got the second message");
}

#[path = "tests_life.rs"]
mod life;

#[path = "tests_review.rs"]
mod review;

/// A full disk, injected as files that refuse writes (never by filling this computer's): the turn still runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_whose_record_cannot_be_written_still_answers() {
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    let dir = rig.hub.dir.join("chat").join(&chat);
    let mode = |p: &std::path::Path, m: u32| {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    };
    let files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.iter().for_each(|f| mode(f, 0o400));
    mode(&dir, 0o500);
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    let thread = rig.settled(&chat, "done").await;
    mode(&dir, 0o700);
    files.iter().for_each(|f| mode(f, 0o600));
    assert_eq!(of(&thread, "message")[0]["event"]["text"], "done");
}
