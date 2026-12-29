//! Pictures on their way in, a message's words around a crash, and the end of hostd.

use super::*;

const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn half(part: usize) -> String {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    let bytes = engine.decode(PNG).unwrap();
    let (a, b) = bytes.split_at(bytes.len() / 2);
    engine.encode([a, b][part])
}

async fn put(rig: &Rig, chat: &str, seq: u32, data: String, last: bool) -> Result<Value, String> {
    rig.call(
        "chat_picture_put",
        json!({"conversation": chat, "upload": "u1", "seq": seq, "data": data, "last": last}),
    )
    .await
}

fn record_text(rig: &Rig, chat: &str) -> String {
    std::fs::read_to_string(rig.hub.dir.join("chat").join(chat).join("record.json")).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_piece_said_twice_is_taken_once_and_one_out_of_order_is_refused() {
    let rig = Rig::new();
    let chat = rig.open("claude").await;
    put(&rig, &chat, 0, half(0), false).await.unwrap();
    let again = put(&rig, &chat, 0, half(0), false).await.unwrap();
    let skipped = put(&rig, &chat, 2, half(1), true).await;
    assert!(
        skipped
            .as_ref()
            .is_err_and(|e| e.contains("chat.bad_upload")),
        "{skipped:?}"
    );
    let kept = put(&rig, &chat, 1, half(1), true).await.unwrap();
    use base64::Engine as _;
    let size = base64::engine::general_purpose::STANDARD
        .decode(PNG)
        .unwrap()
        .len();
    assert_eq!(again["bytes"], size / 2, "taken twice");
    assert_eq!(kept["bytes"], size);
    assert_eq!(kept["state"], "ready");
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_nobody_finishes_do_not_pile_up() {
    let rig = Rig::new();
    let chat = rig.open("claude").await;
    for n in 0..20 {
        let args =
            json!({"conversation": chat, "upload": format!("u{n}"), "seq": 0, "data": half(0)});
        rig.ok("chat_picture_put", args).await;
    }
    let dir = rig.hub.dir.join("chat").join(&chat);
    let parts = || {
        std::fs::read_dir(&dir)
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with("upload-")
            })
            .count()
    };
    assert!(parts() <= 8, "{} left", parts());
    // A hostd that starts finds none it can finish.
    rig.hub.chat.open.lock().clear();
    sweep(&rig.hub);
    assert_eq!(parts(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_draft_keeps_its_picture_by_hash_and_a_picture_that_is_not_there_is_refused() {
    let rig = Rig::new();
    let chat = rig.open("claude").await;
    let images = json!([{"mime": "image/png", "data": PNG}]);
    rig.ok(
        "chat_draft",
        json!({"conversation": chat, "text": "d", "images": images}),
    )
    .await;
    assert!(
        !record_text(&rig, &chat).contains(PNG),
        "base64 in record.json"
    );
    let gone = json!([{"mime": "image/png", "hash": "0".repeat(64)}]);
    let said = rig
        .call(
            "chat_send",
            json!({"conversation": chat, "client_id": "m1", "text": "see", "images": gone}),
        )
        .await;
    assert!(
        said.as_ref()
            .is_err_and(|e| e.contains("chat.picture_gone")),
        "{said:?}"
    );
    // The draft's words started the engine; the refused message never reaches it.
    super::starts(&rig, 1).await;
    let given = rig.log("in.log");
    assert!(given.iter().all(|l| l["type"] != "user"), "{given:?}");
    assert!(rig.thread(&chat).await.is_empty(), "no turn began");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_right_after_a_turn_starts_keeps_the_words() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "the only copy of this").await;
    rig.ask(&chat).await;
    // The crash: the record says the turn runs, its line never reached the disk.
    rig.hub.chat.open.lock().clear();
    let events = rig.hub.dir.join("chat").join(&chat).join("events.jsonl");
    std::fs::remove_file(events).unwrap();
    let thread = rig.thread(&chat).await;
    assert!(
        thread
            .iter()
            .any(|l| l["prompt"]["text"] == "the only copy of this"),
        "{thread:#?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queue_change_or_draft_that_cannot_be_saved_says_so_and_changes_nothing() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    rig.send(&chat, "m2", "later").await;
    let record = rig.hub.dir.join("chat").join(&chat).join("record.json");
    std::fs::remove_file(&record).unwrap();
    std::fs::create_dir(&record).unwrap();
    for (cmd, args) in [
        (
            "chat_queue",
            json!({"conversation": chat, "op": {"do": "remove", "client_id": "m2"}}),
        ),
        ("chat_draft", json!({"conversation": chat, "text": "typed"})),
    ] {
        let said = rig.call(cmd, args).await;
        assert!(
            said.as_ref()
                .is_err_and(|e| e.contains("chat.store_failed")),
            "{cmd}: {said:?}"
        );
    }
    let view = rig
        .ok("chat_open", json!({"conversation": chat, "peek": true}))
        .await;
    assert_eq!(view["queue"]["items"][0]["client_id"], "m2");
    assert!(view["draft"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_read_again_numbers_anew() {
    let rig = Rig::new();
    let chat = answered(&rig).await;
    let before = rig.ok("chat_since", json!({"conversation": chat})).await;
    rig.hub.chat.open.lock().clear();
    let after = rig.ok("chat_since", json!({"conversation": chat})).await;
    // Lines a power cut took would else be numbered again under the numbers a client has seen.
    assert_ne!(after["gen"], before["gen"]);
}

async fn hanging(rig: &Rig) -> (String, u32) {
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.until(&chat, "read", |l| l["event"]["params"]["state"] == "read")
        .await;
    let pid = engine_pid(rig, &chat);
    (chat, pid)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_upgrade_leaves_the_turns_running() {
    let rig = Rig::new();
    rig.script("claude", &cut(APPROVAL, "content_block_start", &["!hang"]));
    let (chat, pid) = hanging(&rig).await;
    let (ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(theirs);
    assert!(crate::upgrade::hand_over(&rig.hub, ours).await.is_err());
    assert!(
        atlas_core::sys::pid_alive(pid),
        "the engine was ended for nothing"
    );
    let view = rig
        .ok("chat_open", json!({"conversation": chat, "peek": true}))
        .await;
    assert_eq!(view["running"], true);
    rig.ok("chat_stop", json!({"conversation": chat})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hand_over_ends_every_engine_at_once_and_takes_no_more_commands() {
    let rig = Rig::new();
    rig.script("claude", &cut(APPROVAL, "content_block_start", &["!hang"]));
    let mut engines = Vec::new();
    for _ in 0..5 {
        engines.push(hanging(&rig).await);
    }
    let started = std::time::Instant::now();
    end_all(&rig.hub).await;
    let took = started.elapsed();
    // i18n-ignore: a measurement printed by a test
    eprintln!("5 hung engines ended in {took:?}");
    assert!(took < Duration::from_secs(8), "one by one: {took:?}");
    for (chat, pid) in &engines {
        assert!(gone(*pid).await);
        let said = rig
            .call(
                "chat_send",
                json!({"conversation": chat, "client_id": "m2", "text": "now"}),
            )
            .await;
        assert!(
            said.as_ref().is_err_and(|e| e.contains("chat.upgrading")),
            "{said:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_hostd_ends_the_chat_engines() {
    let rig = Rig::new();
    rig.script("claude", &cut(APPROVAL, "content_block_start", &["!hang"]));
    let (chat, pid) = hanging(&rig).await;
    rig.hub.kill_all().await;
    assert!(gone(pid).await, "the engine works on with no hostd");
    let record = record::load(&rig.hub.dir, &chat).unwrap();
    assert_eq!(record.running, None);
}
