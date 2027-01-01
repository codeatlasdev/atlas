//! Words for a helper across a hostd that dies: written once, then told or said to be unknown, never lost or twice.

use super::*;

const WORD: &str = "quokka";

/// hostd dies `when` it writes the words to omp; `answers`: what omp then says of them.
async fn die_at_the_tell(when: &str, answers: &[&str]) -> (Rig, HostClient, String) {
    let mut rig = Rig::new();
    let mut script = Engine::Omp.hello();
    script.push(r#"{"type":"subagent_lifecycle","payload":{"id":"Alpha","agent":"task","status":"started","parentToolCallId":"toolu_0"}}"#.into());
    script.extend(answers.iter().map(|l| l.to_string()));
    script.push("!hang".into());
    rig.script(&script.join("\n"));
    let c = rig.start_dying(&format!("{when}:{WORD}")).await;
    let chat = open(&rig, &c, Engine::Omp).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "the helper", |l| l["event"]["id"] == "Alpha").await;
    let _ = c.call("chat_tell", words(&chat)).await;
    wait_for("hostd to die", || {
        atlas_host::client::live_hostd_pid(&rig.hostd()).is_none()
    })
    .await;
    rig.kill();
    let c = rig.start().await;
    (rig, c, chat)
}

fn words(chat: &str) -> Value {
    json!({"conversation": chat, "client_id": "t1", "helper": "Alpha", "text": WORD})
}

fn written(rig: &Rig) -> usize {
    let tells = rig.frames();
    tells
        .iter()
        .filter(|v| v["type"] == "steer_subagent")
        .count()
}

fn said_to_alpha(t: &[Value]) -> usize {
    t.iter()
        .filter(|l| l["prompt"]["parent"] == "Alpha")
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn words_written_to_a_helper_before_hostd_dies_are_told_once() {
    let answers = [
        r#">{"id":"t","type":"steer_subagent"}"#,
        "!wait answer",
        r#"{"id":"t","type":"response","command":"steer_subagent","success":true}"#,
    ];
    let (rig, c, chat) = die_at_the_tell("after", &answers).await;
    rig.open_gate("answer");
    let t = until(&c, &chat, "the words", |l| l["prompt"]["parent"] == "Alpha").await;
    assert_eq!(said_to_alpha(&t), 1, "{t:#?}");
    // omp holds them; only the helper's own events say its model got them.
    let again = call(&c, "chat_tell", words(&chat)).await;
    assert_eq!(
        (again["state"].as_str(), again["held"].as_bool()),
        (Some("accepted"), Some(true)),
        "{again}"
    );
    assert_eq!(written(&rig), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn words_nobody_knows_reached_a_helper_are_unknown_and_not_written_again() {
    let (rig, c, chat) = die_at_the_tell("before", &[]).await;
    let t = until(&c, &chat, "unknown", |l| {
        l["event"]["params"]["id"] == "t1" && l["event"]["params"]["state"] == "unknown"
    })
    .await;
    assert_eq!(said_to_alpha(&t), 0, "{t:#?}");
    assert_eq!(
        call(&c, "chat_tell", words(&chat)).await["state"],
        "unknown"
    );
    assert_eq!(written(&rig), 0);
}
