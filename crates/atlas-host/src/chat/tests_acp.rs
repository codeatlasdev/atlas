//! A project chat with an agent that speaks ACP (`testdata/acp-agent.mjs`), the person's own entry in their settings,
//! through the commands a client sends.

use serde_json::{Value, json};

use super::tests::{Rig, notices, of};
use super::*;
use crate::server::Hub;

/// A rig whose person has the scripted agent as `mine`, started with `flags`.
fn rig(flags: &[&str]) -> Rig {
    let rig = Rig::new();
    // The program is found as the person's own agents are.
    *rig.hub.chat.bins.lock() = None;
    let agent = rig.path("acp-agent.mjs");
    std::fs::write(&agent, include_str!("testdata/acp-agent.mjs")).unwrap();
    let mut args = vec![json!(agent), json!(rig.path(""))];
    args.extend(flags.iter().map(|f| json!(f)));
    let settings =
        json!({"acpAgents": [{"id": "mine", "label": "Mine", "command": "node", "args": args}]});
    std::fs::create_dir_all(rig.path("home/.atlas/desktop")).unwrap();
    std::fs::write(
        rig.path("home/.atlas/desktop/settings.json"),
        settings.to_string(),
    )
    .unwrap();
    std::fs::write(rig.path("work/a.txt"), "one\ntwo\n").unwrap();
    std::fs::write(rig.path("secret"), "the secret").unwrap();
    rig
}

fn answers(thread: &[Value]) -> Vec<&str> {
    of(thread, "message")
        .iter()
        .filter_map(|l| l["event"]["text"].as_str())
        .collect()
}

/// The frames the agent got, of `method`.
fn got(rig: &Rig, method: &str) -> Vec<Value> {
    rig.log("acp.log")
        .into_iter()
        .filter(|v| v["method"] == method)
        .collect()
}

/// Send `text` and wait for its turn to end as `phase`.
async fn turn(rig: &Rig, chat: &str, id: &str, text: &str, phase: &str) -> Vec<Value> {
    rig.send(chat, id, text).await;
    rig.settled_turn(chat, id, phase).await
}

impl Rig {
    async fn settled_turn(&self, chat: &str, id: &str, phase: &str) -> Vec<Value> {
        self.until(chat, phase, |l| {
            l["turn"] == id && l["event"]["phase"] == phase
        })
        .await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_first_answer_comes_and_the_abilities_are_the_ones_the_agent_declared() {
    let rig = rig(&[]);
    let opened = rig
        .ok(
            "chat_open",
            json!({"agent": "mine", "cwd": rig.path("work")}),
        )
        .await;
    assert_eq!(opened["capabilities"]["steer"], false);
    let chat = opened["conversation"].as_str().unwrap();
    let thread = turn(&rig, chat, "m1", "hello", "done").await;
    assert_eq!(answers(&thread), ["heard: hello"]);
    assert_eq!(of(&thread, "message")[0]["event"]["last"], true);
    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["options"]["modes"], json!(["ask", "code"]));
    assert_eq!(view["capabilities"]["modes"], true);
    assert_eq!(view["capabilities"]["models"], false, "it offered none");
    assert_eq!(view["capabilities"]["images"], false, "it declared none");

    // A mode it offers is asked for; one it does not offer is refused.
    rig.ok(
        "chat_options",
        json!({"conversation": chat, "mode": "code"}),
    )
    .await;
    let refused = rig
        .call(
            "chat_options",
            json!({"conversation": chat, "mode": "yolo"}),
        )
        .await;
    assert!(refused.unwrap_err().contains("chat.unsupported"));
    turn(&rig, chat, "m2", "again", "done").await;
    let asked = got(&rig, "session/set_mode");
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0]["params"]["modeId"], "code");
    let steer = rig
        .call(
            "chat_steer",
            json!({"conversation": chat, "client_id": "s1", "text": "now"}),
        )
        .await;
    assert!(steer.unwrap_err().contains("chat.unsupported"));
    let listed = rig.ok("chat_models", json!({})).await;
    assert_eq!(listed["engines"]["mine"]["status"], "ok");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_is_a_card_and_only_the_answer_decides() {
    for (allow, after, ok) in [(true, "one\nTWO\n", true), (false, "one\ntwo\n", false)] {
        let rig = rig(&[]);
        let chat = rig.open("mine").await;
        rig.send(&chat, "m1", "edit").await;
        let ask = rig.ask(&chat).await;
        assert_eq!(ask["kind"], "approval");
        assert_eq!(ask["tool"], "edit");
        assert_eq!(ask["input"]["new_string"], "one\nTWO\n");
        assert_eq!(ask["always"], false, "the agent offered no such thing");
        assert!(got(&rig, "fs/write_text_file").is_empty());
        rig.answer(&chat, &ask, json!({"allow": allow})).await;
        let thread = rig.settled(&chat, "done").await;
        assert_eq!(
            std::fs::read_to_string(rig.path("work/a.txt")).unwrap(),
            after
        );
        let ended = of(&thread, "tool_ended");
        assert_eq!(ended[0]["event"]["ok"], ok);
        if ok {
            let file = &ended[0]["event"]["files"][0];
            assert_eq!(
                (&file["path"], &file["added"], &file["removed"]),
                (&json!("a.txt"), &json!(1), &json!(1))
            );
            assert!(
                ended[0]["detail"]["output"]
                    .as_str()
                    .unwrap()
                    .contains("+TWO")
            );
        }
        assert_eq!(
            of(&thread, "plan")[0]["event"]["items"][0]["status"],
            "active"
        );
        assert!(
            thread
                .iter()
                .all(|l| !l.to_string().contains("secret thought"))
        );
        let said = answers(&thread);
        assert_eq!(said.len(), 2);
        assert_eq!(said[0], "I will edit.");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_command_runs_in_a_terminal_of_hostd_and_its_output_is_the_calls() {
    let rig = rig(&[]);
    let chat = rig.open("mine").await;
    let thread = turn(&rig, &chat, "m1", "run", "done").await;
    let ended = of(&thread, "tool_ended");
    assert_eq!(ended[0]["event"]["ok"], true);
    assert_eq!(ended[0]["detail"]["output"], "from the terminal\n");
    assert_eq!(answers(&thread), ["printed from the terminal"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_outside_the_project_is_refused_to_the_agent() {
    let rig = rig(&[]);
    let chat = rig.open("mine").await;
    let thread = turn(&rig, &chat, "m1", "outside", "done").await;
    assert_eq!(answers(&thread), ["refused"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancel_ends_the_turn_and_a_message_sent_during_it_waits_for_the_person() {
    let rig = rig(&[]);
    let chat = rig.open("mine").await;
    rig.send(&chat, "m1", "wait").await;
    rig.until(&chat, "call", |l| l["event"]["type"] == "tool_started")
        .await;
    let queued = rig.send(&chat, "m2", "next").await;
    assert_eq!(queued["queued"], true);
    rig.ok("chat_stop", json!({"conversation": chat})).await;
    let thread = rig.settled(&chat, "cancelled").await;
    assert_eq!(got(&rig, "session/cancel").len(), 1);
    assert_eq!(of(&thread, "tool_ended").len(), 1, "no call is left open");
    assert_eq!(
        got(&rig, "session/prompt").len(),
        1,
        "a stop holds the queue"
    );
    rig.ok(
        "chat_queue",
        json!({"conversation": chat, "op": {"do": "resume"}}),
    )
    .await;
    let thread = rig.settled_turn(&chat, "m2", "done").await;
    assert!(answers(&thread).contains(&"heard: next"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_dies_fails_the_turn_and_the_next_message_loads_the_session_without_doubling_it()
 {
    let rig = rig(&[]);
    let chat = rig.open("mine").await;
    let thread = turn(&rig, &chat, "m1", "die", "failed").await;
    assert_eq!(notices(&thread, "engine_exited").len(), 1);
    let thread = turn(&rig, &chat, "m2", "back", "done").await;
    assert_eq!(got(&rig, "session/load").len(), 1);
    assert_eq!(got(&rig, "session/new").len(), 1);
    assert!(answers(&thread).iter().all(|a| !a.contains("REPLAYED")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_of_hostd_loads_the_session_and_keeps_the_thread() {
    let mut rig = rig(&[]);
    let chat = rig.open("mine").await;
    turn(&rig, &chat, "m1", "hello", "done").await;
    end_all(&rig.hub).await;
    let home = rig.path("home");
    rig.hub = Hub::scratch(&rig.path("hostd")).unwrap();
    *rig.hub.chat.home.lock() = Some(home);
    let thread = turn(&rig, &chat, "m2", "after", "done").await;
    assert_eq!(answers(&thread), ["heard: hello", "heard: after"]);
    assert_eq!(got(&rig, "session/load").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_cannot_load_gets_a_new_session_and_is_told_what_was_said() {
    let rig = rig(&["--no-load"]);
    let chat = rig.open("mine").await;
    turn(&rig, &chat, "m1", "die", "failed").await;
    let thread = turn(&rig, &chat, "m2", "back", "done").await;
    assert_eq!(notices(&thread, "session_lost").len(), 1);
    assert!(got(&rig, "session/load").is_empty());
    let sent = got(&rig, "session/prompt")[1]["params"]["prompt"][0]["text"].to_string();
    assert!(
        sent.contains("User: die") && sent.ends_with("back\""),
        "{sent}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_protocol_and_a_missing_sign_in_are_said_and_nothing_is_sent() {
    for (flag, code, key, value) in [
        ("--v2", "acp_version", "version", "2"),
        ("--signed-out", "sign_in", "methods", "Browser sign-in"),
    ] {
        let rig = rig(&[flag]);
        let chat = rig.open("mine").await;
        let thread = turn(&rig, &chat, "m1", "hello", "failed").await;
        assert_eq!(notices(&thread, code)[0]["event"]["params"][key], value);
        assert!(got(&rig, "session/prompt").is_empty(), "{flag}");
        assert!(
            notices(&thread, "message")
                .iter()
                .any(|n| n["event"]["params"]["state"] == "not_sent")
        );
    }
}
