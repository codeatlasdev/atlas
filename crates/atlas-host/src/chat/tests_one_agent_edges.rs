//! The refusals and the limits of one agent on every surface, and what an older phone keeps seeing.

use std::time::Duration;

use serde_json::{Value, json};

use super::tests_one_agent::{Host, answers, hangs, phone_code, phone_ok};

// A member of a crew server is not the owner: none of the owner's chats, whatever their role and scopes.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_of_a_crew_server_reaches_no_chat_of_the_owner() {
    let h = Host::new().await;
    let chat = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    h.done(&chat).await;
    let mut phone = h.phone(&["read", "act", "approve"]).await;
    let seen = phone_ok(&mut phone, "agents_overview", json!({"chats": true})).await;
    assert_eq!(seen["agents"].as_array().unwrap().len(), 1, "{seen}");

    let member = h
        .ok("member_add", json!({"name": "Bia", "role": "operator"}))
        .await["member"]["id"]
        .clone();
    let devices = h.ok("mobile_devices", json!({})).await;
    let node = devices["devices"][0]["node_id"].clone();
    h.ok("member_assign", json!({"id": member, "node_id": node}))
        .await;
    for (cmd, args) in [
        ("chat_list", json!({})),
        ("chat_since", json!({"conversation": chat})),
        (
            "chat_send",
            json!({"conversation": chat, "client_id": "p", "text": "hi"}),
        ),
    ] {
        let r = phone.call(cmd, args).await.unwrap();
        assert_eq!(r["ok"], false, "{cmd}: {r}");
        assert_eq!(r["code"], "chat.forbidden", "{cmd}: {r}");
        assert_eq!(r["data"], Value::Null, "{cmd}: {r}");
    }
    let seen = phone_ok(&mut phone, "agents_overview", json!({"chats": true})).await;
    assert_eq!(seen["agents"], json!([]), "{seen}");
}

#[tokio::test(flavor = "multi_thread")]
async fn where_crew_is_off_a_chat_becomes_no_crewmate() {
    let h = Host::computer().await;
    let chat = h.open("claude").await;
    let args = json!({"conversation": chat, "name": "Nami"});
    let mut phone = h.phone(&["read", "act"]).await;
    assert_eq!(
        phone_code(&mut phone, "chat_to_crewmate", args).await,
        "chat.crew_off"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_ninth_helper_is_refused_by_its_code() {
    let h = Host::new().await;
    h.script("claude", &hangs());
    let root = h.open("claude").await;
    for i in 0..8 {
        h.delegate(&root, "claude", &format!("w{i}")).await;
    }
    let args = json!({"conversation": root, "agent": "claude", "task": "go", "client_id": "w8"});
    let refused = h.c.call("chat_delegate", args).await.unwrap_err();
    let coded = refused
        .downcast_ref::<atlas_core::progress::Coded>()
        .unwrap_or_else(|| panic!("{refused}"));
    assert_eq!(coded.code, "chat.helper_limit");
    assert_eq!(coded.args["what"], "live");
}

/// A turn that stops at a provider's limit, which resets in an hour.
fn limited() -> String {
    let all = answers();
    let head: Vec<&str> = all.lines().take(7).collect();
    let retry = json!({"type": "system", "subtype": "api_retry", "attempt": 1, "max_retries": 10,
        "retry_delay_ms": 3_600_000, "error_status": 429, "error": "rate_limit"});
    format!("{}\n{retry}\n!hang", head.join("\n"))
}

// T3's open bug: a helper at its limit stays "starting" for days and nobody is told.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_at_a_provider_limit_is_waiting_and_its_parent_is_told_once() {
    let h = Host::new().await;
    let parent = h.open("claude").await;
    h.script("claude", &limited());
    let child = h.delegate(&parent, "claude", "d1").await["conversation"]
        .as_str()
        .unwrap()
        .to_string();
    // Only the helper is limited.
    tokio::time::sleep(Duration::from_millis(300)).await;
    h.script("claude", &answers());
    let waiting = h.helper_until(&parent, "waiting").await;
    assert_eq!(waiting["event"]["result"], "rate_limit", "{waiting}");
    let reports = h.reports(&parent).await;
    assert_eq!(reports.len(), 1, "{child}: {reports:#?}");
    assert!(reports[0].contains("rate_limit"), "{}", reports[0]);
}

// An older phone's overview is what it was, with chats on the host that it does not know of.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_phone_gets_the_same_rows_when_chats_exist() {
    let h = Host::new().await;
    let pty = h
        .ok(
            "pty_create",
            json!({"cwd": h.path("work"), "argv": ["sh", "-c", "sleep 60"], "scope": {"pane_key": "p-old"}}),
        )
        .await["pty"]
        .clone();
    let dir = h.path("hostd");
    let body = json!({"agent": "claude", "pane_key": "p-old",
        "payload": {"event": "session_start", "session_id": "s-old", "cwd": h.path("work")}});
    tokio::task::spawn_blocking(move || {
        crate::mobile::tests::post_hook(&dir, "/hook/claude", body)
    })
    .await
    .unwrap();
    let mut phone = h.phone(&["read"]).await;
    let mut before = Value::Null;
    for _ in 0..200 {
        before = phone_ok(&mut phone, "agents_overview", json!({})).await;
        if !before["agents"].as_array().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(before["agents"][0]["pane"], "p-old", "{before}");
    let chat = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    h.done(&chat).await;
    let new = phone_ok(&mut phone, "agents_overview", json!({"chats": true})).await;
    assert_eq!(new["agents"].as_array().unwrap().len(), 2, "{new}");
    let after = phone_ok(&mut phone, "agents_overview", json!({})).await;
    assert_eq!(after.to_string(), before.to_string());
    h.ok("pty_kill", json!({"pty": pty})).await;
}
