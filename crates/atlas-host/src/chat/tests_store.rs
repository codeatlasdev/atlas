//! hostd's record of a chat when the disk fails, a session is brought in, a build is older than a record, or an engine
//! hangs.

use super::*;

fn mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

use std::path::Path;

async fn refused_and_nothing_sent(rig: &Rig, chat: &str) {
    let said = rig
        .call(
            "chat_send",
            json!({"conversation": chat, "client_id": "m1", "text": "go"}),
        )
        .await;
    assert!(
        said.as_ref()
            .is_err_and(|e| e.contains("chat.store_failed")),
        "{said:?}"
    );
    assert!(rig.log("argv.log").is_empty(), "no engine was started");
    assert!(rig.log("in.log").is_empty(), "the engine got nothing");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_that_cannot_be_written_sends_nothing_and_the_same_id_goes_once_it_can() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    // A folder where the record goes: it cannot be replaced.
    let record = rig.hub.dir.join("chat").join(&chat).join("record.json");
    let held = std::fs::read(&record).unwrap();
    std::fs::remove_file(&record).unwrap();
    std::fs::create_dir(&record).unwrap();
    refused_and_nothing_sent(&rig, &chat).await;
    std::fs::remove_dir(&record).unwrap();
    std::fs::write(&record, held).unwrap();
    assert_ne!(rig.send(&chat, "m1", "go").await["state"], "not_sent");
    rig.ask(&chat).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_that_cannot_be_written_sends_nothing() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    let events = rig.hub.dir.join("chat").join(&chat).join("events.jsonl");
    std::fs::write(&events, "").unwrap();
    mode(&events, 0o400);
    refused_and_nothing_sent(&rig, &chat).await;
    let record = record::load(&rig.hub.dir, &chat).unwrap();
    assert_eq!((record.running, record.queue.len()), (None, 0));
    assert!(record.ledger.is_empty(), "the id was never taken");
}

fn say(role: &str, text: &str) -> String {
    json!({"type": role, "message": {"role": role, "content": text}}).to_string() + "\n"
}

/// A session of claude with `turns` turns, as a terminal left it.
fn terminal_session(rig: &Rig, session: &str, turns: usize) {
    let file = rig
        .path("home/.claude/projects/-work")
        .join(format!("{session}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let text: String = (0..turns)
        .map(|n| say("user", &format!("ask {n}")) + &say("assistant", &format!("answer {n}")))
        .collect();
    std::fs::write(file, text).unwrap();
}

async fn bring_in(rig: &Rig, session: &str) -> String {
    let v = rig
        .ok(
            "chat_open",
            json!({"agent": "claude", "cwd": rig.path("work"), "session_id": session}),
        )
        .await;
    v["conversation"].as_str().unwrap().to_string()
}

fn prompts(thread: &[Value]) -> usize {
    thread.iter().filter(|l| l["prompt"].is_object()).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_session_is_brought_in_with_one_write_and_only_once_after_a_crash_halfway() {
    let rig = Rig::new();
    terminal_session(&rig, "long-one", 500);
    let chat = bring_in(&rig, "long-one").await;
    let writes = rig.hub.chat.open.lock()[&chat].inner.lock().feed.writes();
    assert_eq!(writes, 1, "a flush for each turn takes seconds");
    assert_eq!(prompts(&rig.thread(&chat).await), 500);

    // A crash after the thread was written and before the record said so.
    let path = rig.hub.dir.join("chat").join(&chat).join("record.json");
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    record["imported"] = 0.into();
    record["released"] = true.into();
    std::fs::write(&path, record.to_string()).unwrap();
    rig.hub.chat.open.lock().clear();
    rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(prompts(&rig.thread(&chat).await), 500, "brought in twice");
}

#[tokio::test(flavor = "multi_thread")]
async fn turns_of_a_second_session_are_not_merged_with_the_first_ones() {
    let rig = Rig::new();
    terminal_session(&rig, "first-one", 1);
    let first = bring_in(&rig, "first-one").await;
    terminal_session(&rig, "second-one", 1);
    let second = bring_in(&rig, "second-one").await;
    let turn = |t: Vec<Value>| t[0]["turn"].as_str().unwrap().to_string();
    assert_ne!(
        turn(rig.thread(&first).await),
        turn(rig.thread(&second).await),
        "after a switch both are one thread"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_turn_starts_a_new_numbering() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    let before = rig.ok("chat_since", json!({"conversation": chat})).await;
    rig.hub.chat.open.lock().clear();
    let after = rig
        .ok(
            "chat_since",
            json!({"conversation": chat, "gen": before["gen"], "seq": before["seq"]}),
        )
        .await;
    assert_ne!(after["gen"], before["gen"]);
    // All of it again: a client whose numbers ran ahead of a flushed record misses nothing.
    assert!(prompts(after["events"].as_array().unwrap()) == 1, "{after}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_this_build_cannot_read_is_said_to_be_there_and_is_left_as_it_is() {
    let rig = Rig::new();
    let chat = rig.open("claude").await;
    let other = rig.open("claude").await;
    let path = rig.hub.dir.join("chat").join(&chat).join("record.json");
    let mut record: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(record["version"], 1);

    // A field a later build of the same version added is kept through a save.
    record["pinned"] = true.into();
    std::fs::write(&path, record.to_string()).unwrap();
    rig.hub.chat.open.lock().clear();
    rig.ok("chat_draft", json!({"conversation": chat, "text": "half"}))
        .await;
    let saved: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        (saved["pinned"].as_bool(), saved["draft"]["text"].as_str()),
        (Some(true), Some("half"))
    );

    // Closed, not only forgotten: the draft warmed an engine, and a chat left running would save over what follows.
    rig.ok("chat_close", json!({"conversation": chat})).await;
    let newer = r#"{"version":2,"queue":"another shape"}"#;
    std::fs::write(&path, newer).unwrap();
    let said = rig.call("chat_open", json!({"conversation": chat})).await;
    assert!(
        said.as_ref()
            .is_err_and(|e| e.contains("chat.record_newer")),
        "{said:?}"
    );
    let listed = rig.ok("chat_list", json!({})).await;
    let listed = listed["chats"].as_array().unwrap();
    assert_eq!(listed.len(), 2);
    let entry = listed
        .iter()
        .find(|c| c["conversation"] == chat.as_str())
        .unwrap();
    assert_eq!(entry["unreadable"], "chat.record_newer");
    assert!(listed.iter().any(|c| c["conversation"] == other.as_str()));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);

    std::fs::write(&path, "{ half").unwrap();
    let said = rig.call("chat_open", json!({"conversation": chat})).await;
    assert!(said.is_err_and(|e| e.contains("chat.record_unreadable")));
    rig.ok("chat_close", json!({"conversation": chat, "delete": true}))
        .await;
    assert!(!path.exists(), "the person can still delete it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_full_of_chats_refuses_the_next_and_keeps_them_all() {
    let rig = Rig::new();
    let chat = rig.open("claude").await;
    let record = rig.hub.dir.join("chat").join(&chat).join("record.json");
    for n in 0..999u32 {
        let dir = rig.hub.dir.join("chat").join(format!("{n:032x}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&record, dir.join("record.json")).unwrap();
    }
    let said = rig
        .call(
            "chat_open",
            json!({"agent": "claude", "cwd": rig.path("work")}),
        )
        .await;
    assert!(said.is_err_and(|e| e.contains("chat.too_many")));
    rig.ok("chat_open", json!({"conversation": chat})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_event_carries_of_a_calls_input_is_bounded() {
    let rig = Rig::new();
    let big = "x".repeat(300_000);
    let recording = APPROVAL.replace("touch made.txt", &big);
    assert!(recording.contains(&big));
    rig.script("claude", &recording);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    for line in rig.thread(&chat).await {
        let size = line.to_string().len();
        assert!(size < 90_000, "{size} bytes: {}", line["event"]["type"]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_debug_view_hides_a_secret_the_agent_read_from_a_file() {
    let rig = Rig::new();
    let recording = APPROVAL.replace("touch made.txt", "export DB_PASSWORD=hunter2hunter2");
    rig.script("claude", &recording);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    let debug = rig.ok("chat_debug", json!({"conversation": chat})).await;
    let frames = debug["frames"].as_str().unwrap();
    assert!(frames.contains("DB_PASSWORD=[redacted]"), "{frames}");
    assert!(!frames.contains("hunter2"));
}

#[tokio::test(flavor = "multi_thread")]
async fn one_hung_engine_does_not_hold_back_the_others_models() {
    let rig = Rig::new();
    // Only the greeting and its answer: a probe says nothing else.
    let greeting: Vec<&str> = APPROVAL
        .lines()
        .filter(|l| l.contains(r#""subtype":"initialize""#) || l.contains("control_response"))
        .take(2)
        .collect();
    rig.script("claude", &greeting.join("\n"));
    let root = rig.dir.path().to_path_buf();
    let at = root.display();
    // omp never answers, codex and opencode are not there to start; claude notes the folder it was asked in.
    std::fs::write(root.join("omp"), "#!/bin/sh\nexec sleep 60\n").unwrap();
    let claude = std::fs::read_to_string(root.join("claude")).unwrap();
    let claude = claude.replace("exec node", &format!("pwd >> {at}/cwd.log\nexec node"));
    std::fs::write(root.join("claude"), claude).unwrap();
    let (tx, mut pushed) = crate::pty::out_with_cap(1 << 20);
    let conn = rig.hub.add_subscriber(tx);
    rig.hub
        .want(conn, &[crate::protocol::PUSH_CHAT.to_string()]);

    let started = std::time::Instant::now();
    let first = rig.ok("chat_models", json!({})).await;
    assert!(started.elapsed() < Duration::from_secs(5), "it waited");
    for agent in ["claude", "omp", "codex", "opencode"] {
        assert_eq!(first["engines"][agent]["status"], "loading", "{agent}");
        assert_eq!(first["engines"][agent]["refreshing"], true, "{agent}");
    }
    // Each engine ends its wait, in its own time.
    let mut results = std::collections::BTreeMap::new();
    let mut order = Vec::new();
    tokio::time::timeout(Duration::from_secs(40), async {
        while results.len() < 4 {
            let line: Value = serde_json::from_str(&pushed.recv().await.unwrap()).unwrap();
            if line["ev"] == "chat_models" {
                let agent = line["agent"].as_str().unwrap().to_string();
                order.push(agent.clone());
                results.insert(agent, line["engine"].clone());
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("a list never ended: {results:?}"));
    assert_eq!(results["claude"]["status"], "ok", "{results:?}");
    assert_eq!(
        order.last().unwrap(),
        "omp",
        "the hung one held others back"
    );
    for agent in ["omp", "codex", "opencode"] {
        assert_eq!(results[agent]["status"], "failed", "{agent}");
        assert_eq!(results[agent]["code"], "chat.models_failed", "{agent}");
    }
    let cached = rig.ok("chat_models", json!({})).await;
    assert_eq!(cached["engines"]["claude"]["status"], "ok");
    assert_eq!(cached["engines"]["omp"]["code"], "chat.models_failed");
    assert!(cached["engines"]["omp"].get("refreshing").is_none());
    let asked_in = std::fs::read_to_string(root.join("cwd.log")).unwrap();
    assert!(asked_in.trim().ends_with("chat/probe/claude"), "{asked_in}");
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_answers_while_a_forty_megapixel_picture_is_decoded() {
    use base64::Engine as _;
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    let mut big = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8000, 5000)
        .write_to(&mut big, image::ImageFormat::Png)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(big.into_inner());
    let started = std::time::Instant::now();
    rig.ok(
        "chat_send",
        json!({"conversation": chat, "client_id": "m1", "text": "look",
               "images": [{"mime": "image/png", "data": data}]}),
    )
    .await;
    rig.ok("chat_stop", json!({"conversation": chat})).await;
    let stopped = started.elapsed();
    let pictures = rig.hub.dir.join("chat").join(&chat).join("pictures");
    let thumbs = std::fs::read_dir(&pictures)
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "thumb")
        })
        .count();
    // i18n-ignore: a measurement printed by a test
    eprintln!("sent a 40 MP picture and stopped in {stopped:?}");
    assert_eq!(thumbs, 0, "stop waited for the decode ({stopped:?})");
}

// ⌘K finds a chat with no tab by what it was about.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_listed_under_the_first_line_of_its_first_message() {
    let rig = Rig::new();
    rig.script("claude", super::tests::APPROVAL);
    let chat = rig.open("claude").await;
    let first = "\n  Migrate the invoices table\nand keep the old one";
    rig.send(&chat, "m1", first).await;
    rig.send(&chat, "m2", "then this").await;
    let listed = rig.ok("chat_list", json!({})).await;
    assert_eq!(listed["chats"][0]["title"], "Migrate the invoices table");
}
