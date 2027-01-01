//! The phone's link over the real gateway (iroh): a phone that may only read hears of every change of a chat it never
//! asked about, finds the same rows after a restart of hostd, and what each costs with many agents.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::tests::{Phone, pair_start};
use crate::chat::tests_one_agent::{APPROVAL, Host};

/// A phone that reads, with the key it dials again with.
async fn reader(h: &Host) -> (Phone, iroh::SecretKey) {
    let key = iroh::SecretKey::generate();
    let info = pair_start(&h.c).await;
    let mut phone = Phone::dial_as(&info, key.clone()).await;
    let r = phone
        .call("pair", json!({"code": info["code"], "name": "iPhone"}))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let node = h.ok("mobile_devices", json!({})).await["devices"][0]["node_id"].clone();
    h.ok(
        "mobile_set_scopes",
        json!({"node_id": node, "scopes": ["read"]}),
    )
    .await;
    listen(&mut phone).await;
    (phone, key)
}

async fn listen(phone: &mut Phone) {
    let r = phone
        .call("push_wants", json!({"caps": ["chat_run"]}))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
}

async fn rows(phone: &mut Phone) -> Vec<Value> {
    let r = phone
        .call("agents_overview", json!({"chats": true}))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    r["data"]["agents"].as_array().unwrap().clone()
}

/// Waits for a push that says `chat` changed and after which its row is as `is` says.
async fn told(phone: &mut Phone, what: &str, chat: &str, is: impl Fn(Option<&Value>) -> bool) {
    let ours = |p: &Value| p["ev"] == "agent_session" && p["conversation"] == chat;
    let deadline = Instant::now() + atlas_core::scaling::HANG;
    let mut told = false;
    while Instant::now() < deadline {
        if !told {
            told = phone.pushes_until(2000, ours).await.iter().any(ours);
            continue;
        }
        // Read again and again once told: a busy chat is read from its record, which knows of no card, and a push
        // that came before a reply was taken with it.
        let all = rows(phone).await;
        if is(all.iter().find(|r| r["conversation"] == chat)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("never told: {what}: {:#?}", rows(phone).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_that_reads_is_told_of_every_change_of_a_chat_and_finds_it_after_a_restart() {
    let mut h = Host::new().await;
    h.script("claude", APPROVAL);
    let (mut phone, key) = reader(&h).await;
    assert_eq!(rows(&mut phone).await, Vec::<Value>::new());

    let chat = h.open("claude").await;
    // Nobody wrote in it yet: told, and still not listed.
    told(&mut phone, "created", &chat, |r| r.is_none()).await;
    h.send(&chat, "m1", "go").await;
    told(&mut phone, "waiting", &chat, |r| {
        r.is_some_and(|r| r["needs"] == "approval")
    })
    .await;
    let card = h.card(&chat).await;
    h.ok(
        "chat_answer",
        json!({"conversation": chat, "ask": card, "answer": {"allow": true}}),
    )
    .await;
    told(&mut phone, "answered and done", &chat, |r| {
        r.is_some_and(|r| r["needs"].is_null() && r["state"] == "idle")
    })
    .await;
    h.ok(
        "chat_profile",
        json!({"conversation": chat, "name": "Marina"}),
    )
    .await;
    told(&mut phone, "renamed", &chat, |r| {
        r.is_some_and(|r| r["name"] == "Marina")
    })
    .await;

    let before = rows(&mut phone).await;
    h.restart().await;
    let info = pair_start(&h.c).await;
    let mut phone = Phone::dial_as(&info, key).await;
    listen(&mut phone).await;
    assert_eq!(rows(&mut phone).await, before);

    h.ok("chat_close", json!({"conversation": chat, "delete": true}))
        .await;
    told(&mut phone, "deleted", &chat, |r| r.is_none()).await;
}

fn said(what: &str, mut took: Vec<Duration>) {
    took.sort();
    println!(
        "MEASURE {what}: n={} p50={:?} worst={:?}",
        took.len(),
        took[took.len() / 2],
        took[took.len() - 1]
    );
}

// `--ignored --nocapture` prints the figures.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn the_cost_of_the_phone_link_with_100_chats_and_20_terminals() {
    let mut h = Host::new().await;
    let mut chats = Vec::new();
    for _ in 0..100 {
        chats.push(h.open("claude").await);
    }
    h.restart().await;
    // Chats that were used, as their records say: no engine of a hundred is started.
    for chat in &chats {
        let file = h.path("hostd/chat").join(chat).join("record.json");
        let mut record: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        record["title"] = json!("a task");
        std::fs::write(&file, record.to_string()).unwrap();
    }
    let mut ptys = Vec::new();
    for i in 0..20 {
        let pane = format!("p{i}");
        let pty = h
            .ok(
                "pty_create",
                json!({"cwd": h.path("work"), "argv": ["sh", "-c", "sleep 300"], "scope": {"pane_key": pane}}),
            )
            .await["pty"]
            .clone();
        ptys.push(pty);
        let dir = h.path("hostd");
        let body = json!({"agent": "claude", "pane_key": pane,
            "payload": {"event": "session_start", "session_id": pane, "cwd": h.path("work")}});
        tokio::task::spawn_blocking(move || super::tests::post_hook(&dir, "/hook/claude", body))
            .await
            .unwrap();
    }
    let (mut phone, key) = reader(&h).await;
    assert_eq!(
        rows(&mut phone).await.len(),
        80,
        "60 chats at most, and 20 terminals"
    );

    let mut overview = Vec::new();
    for _ in 0..50 {
        let at = Instant::now();
        rows(&mut phone).await;
        overview.push(at.elapsed());
    }
    said("overview", overview);
    let mut push = Vec::new();
    for (i, chat) in chats.iter().take(50).enumerate() {
        phone.pushes(20).await;
        let at = Instant::now();
        let (_, got) = tokio::join!(
            h.ok(
                "chat_profile",
                json!({"conversation": chat, "instructions": format!("v{i}")})
            ),
            phone.pushes_until(5000, |p| p["ev"] == "agent_session"
                && p["conversation"] == chat.as_str()),
        );
        assert!(!got.is_empty());
        push.push(at.elapsed());
    }
    said("push delay", push);
    let info = pair_start(&h.c).await;
    let mut again = Vec::new();
    for _ in 0..20 {
        phone.hang_up();
        let at = Instant::now();
        phone = Phone::dial_as(&info, key.clone()).await;
        rows(&mut phone).await;
        again.push(at.elapsed());
    }
    said("reconnect and first overview", again);
    for pty in ptys {
        h.ok("pty_kill", json!({"pty": pty})).await;
    }
}
