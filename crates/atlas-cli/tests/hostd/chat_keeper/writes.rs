//! The moment between a write to an engine and its record: what the next hostd makes of a frame nobody knows arrived.

use super::*;

/// In no other frame than the one a test waits for (omp's "negotiate_protocol" holds a "go").
const WORD: &str = "quokka";

/// The two sides of the moment between a write to an engine and its record.
async fn die_at_the_write(e: Engine, when: &str, message: &str) {
    let mut rig = Rig::new();
    let (script, text) = stream(e, 4, &[], &[]);
    rig.script(&script);
    let c = rig.start_dying(&format!("{when}:{WORD}")).await;
    let chat = open(&rig, &c, e).await;
    // hostd dies while it takes the message: the reply may or may not arrive.
    let _ = c
        .call(
            "chat_send",
            json!({"conversation": chat, "client_id": "m1", "text": message}),
        )
        .await;
    wait_for("hostd to die", || {
        atlas_host::client::live_hostd_pid(&rig.hostd()).is_none()
    })
    .await;
    rig.kill();
    let c = rig.start().await;
    if when == "after" {
        let t = done(&c, &chat).await;
        assert_once(&t, &text);
        assert_eq!(rig.prompts(e), 1, "{e:?}: written once, not again");
    } else {
        let what = format!("{e:?}: the turn given up");
        let t = until(&c, &chat, &what, |l| l["event"]["phase"] == "failed").await;
        assert!(
            t.iter().any(|l| l["event"]["params"]["state"] == "unknown"),
            "{e:?}: {t:#?}"
        );
        assert_eq!(
            rig.prompts(e),
            0,
            "{e:?}: nobody knows, so nothing is written"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_written_and_not_recorded_is_not_written_again() {
    // opencode also waits for its input to end, which the hostd that died had not done.
    for e in ALL {
        die_at_the_write(e, "after", WORD).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_nobody_knows_was_written_is_given_back_as_unknown() {
    for e in [Engine::Omp, Engine::Codex, Engine::Claude] {
        die_at_the_write(e, "before", WORD).await;
    }
    // A command codex takes as a request of its own is the person's message all the same.
    die_at_the_write(Engine::Codex, "before", "/review quokka").await;
}

/// The turn codex answers a side question in is no message of the person: it is asked again, and its answer comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_side_question_nobody_knows_was_written_is_asked_again() {
    let mut rig = Rig::new();
    let mut script = Engine::Codex.hello();
    script.truncate(7);
    script.extend(
        [
            r#">{"id":5,"method":"thread/start"}"#,
            r#"{"id":5,"result":{"thread":{"id":"side"}}}"#,
            r#">{"id":7,"method":"turn/start"}"#,
            r#"{"id":7,"result":{"turn":{"id":"turn-s"}}}"#,
            r#"{"method":"item/completed","params":{"threadId":"side","item":{"type":"agentMessage","id":"msg-s","text":"beside"}}}"#,
            r#"{"method":"turn/completed","params":{"threadId":"side","turn":{"id":"turn-s","status":"completed"}}}"#,
        ]
        .map(String::from),
    );
    rig.script(&script.join("\n"));
    let c = rig.start_dying(&format!("before:{WORD}")).await;
    let chat = open(&rig, &c, Engine::Codex).await;
    let asked = json!({"conversation": chat, "id": "s1", "question": WORD});
    let _ = c.call("chat_aside", asked).await;
    wait_for("hostd to die", || {
        atlas_host::client::live_hostd_pid(&rig.hostd()).is_none()
    })
    .await;
    rig.kill();
    let c = rig.start().await;
    let mut asides = Value::Null;
    for _ in 0..400 {
        asides = call(&c, "chat_open", json!({"conversation": chat})).await["asides"].take();
        if asides[0]["state"] == "done" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(asides[0]["answer"], "beside", "{asides:#}");
    assert_eq!(rig.prompts(Engine::Codex), 1);
}
