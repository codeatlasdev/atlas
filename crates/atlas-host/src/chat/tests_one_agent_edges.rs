//! The refusals and the limits of one agent on every surface, and what an older phone keeps seeing.

use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::tests_one_agent::{Host, answers, answers_each, hangs, phone_code, phone_ok};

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

/// A terminal of pane `pane` with an agent of the person's in it, as its hook says.
async fn agent_pane(h: &Host, pane: &str) -> Value {
    let pty = h
        .ok(
            "pty_create",
            json!({"cwd": h.path("work"), "argv": ["sh", "-c", "sleep 60"], "scope": {"pane_key": pane}}),
        )
        .await["pty"]
        .clone();
    let dir = h.path("hostd");
    let body = json!({"agent": "claude", "pane_key": pane,
        "payload": {"event": "session_start", "session_id": pane, "cwd": h.path("work")}});
    tokio::task::spawn_blocking(move || {
        crate::mobile::tests::post_hook(&dir, "/hook/claude", body)
    })
    .await
    .unwrap();
    for _ in 0..200 {
        if h.overview().await.iter().any(|r| r["pane"] == pane) {
            return pty;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no agent in {pane}");
}

fn piece(pane: &str, upload: &str, seq: u32, last: bool, body: &str, name: &str) -> Value {
    json!({"pane": pane, "upload": upload, "seq": seq, "last": last, "name": name,
        "data": STANDARD.encode(body)})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_sent_to_a_terminal_agent_stays_in_its_folder_until_the_terminal_goes() {
    let h = Host::new().await;
    let info = h.ok("info", json!({})).await;
    assert!(
        info["caps"]
            .as_array()
            .unwrap()
            .contains(&json!("pane_files")),
        "{info}"
    );
    let pty = agent_pane(&h, "p-file").await;
    let mut phone = h.phone(&["read", "act"]).await;
    let first = piece("p-file", "u1", 0, false, "one ", "../../../x/notes.txt");
    phone_ok(&mut phone, "pane_file_put", first.clone()).await;
    // A piece said again is taken once.
    let again = piece("p-file", "u1", 0, false, "one ", "notes.txt");
    phone_ok(&mut phone, "pane_file_put", again).await;
    let v = phone_ok(
        &mut phone,
        "pane_file_put",
        piece("p-file", "u1", 1, true, "two", "../../../x/notes.txt"),
    )
    .await;
    let path = PathBuf::from(v["path"].as_str().unwrap());
    let folder = h.path("hostd").canonicalize().unwrap();
    assert!(
        path.canonicalize().unwrap().starts_with(&folder),
        "{path:?}"
    );
    assert_eq!(path.file_name().unwrap(), "notes.txt");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one two");
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);

    let late = piece("p-file", "u2", 3, false, "x", "a");
    assert_eq!(
        phone_code(&mut phone, "pane_file_put", late).await,
        "chat.bad_upload"
    );
    let half = "x".repeat(600 * 1024);
    for seq in 0..86 {
        let r = phone
            .call(
                "pane_file_put",
                piece("p-file", "big", seq, false, &half, "big"),
            )
            .await
            .unwrap();
        if r["ok"] == false {
            assert_eq!(r["code"], "chat.bad_upload", "{r}");
            assert!(seq >= 85, "refused under 50 MiB, at piece {seq}: {r}");
        }
    }

    h.ok("pty_kill", json!({"pty": pty})).await;
    assert!(!path.exists(), "the file outlived the terminal's record");
    let gone = piece("p-file", "u3", 0, true, "x", "a");
    assert_eq!(
        phone_code(&mut phone, "pane_file_put", gone).await,
        "pane.ended"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_goes_to_no_crewmate_no_shell_and_from_no_member() {
    let h = Host::new().await;
    let mine = agent_pane(&h, "p-mine").await;
    let crew = h
        .ok(
            "pty_create",
            json!({"cwd": h.path("work"), "argv": ["sh", "-c", "sleep 60"], "scope": {"pane_key": "crew:c1:t1"}}),
        )
        .await["pty"]
        .clone();
    let shell = h
        .ok(
            "pty_create",
            json!({"cwd": h.path("work"), "argv": ["sh", "-c", "sleep 60"], "scope": {"pane_key": "p-shell"}}),
        )
        .await["pty"]
        .clone();
    let mut phone = h.phone(&["read", "act"]).await;
    let to = |pane: &str| piece(pane, "u1", 0, true, "x", "a");
    assert_eq!(
        phone_code(&mut phone, "pane_file_put", to("crew:c1:t1")).await,
        "pane.crewmate"
    );
    assert_eq!(
        phone_code(&mut phone, "pane_file_put", to("p-shell")).await,
        "pane.ended"
    );
    let mut viewer = h.phone(&["read"]).await;
    assert_eq!(
        phone_code(&mut viewer, "pane_file_put", to("p-mine")).await,
        "device.forbidden"
    );
    let member = h
        .ok("member_add", json!({"name": "Bia", "role": "operator"}))
        .await["member"]["id"]
        .clone();
    let devices = h.ok("mobile_devices", json!({})).await;
    let node = devices["devices"][0]["node_id"].clone();
    h.ok("member_assign", json!({"id": member, "node_id": node}))
        .await;
    let r = phone.call("pane_file_put", to("p-mine")).await.unwrap();
    assert_eq!(r["ok"], false, "{r}");
    for pty in [crew, shell, mine] {
        h.ok("pty_kill", json!({"pty": pty})).await;
    }
}

/// "Finished" was read before "it waits for you": what one agent writes arrives in the order it was written.
#[tokio::test(flavor = "multi_thread")]
async fn messages_that_wait_together_arrive_in_the_order_they_were_written() {
    let h = Host::new().await;
    h.script("claude", &answers_each(6));
    let to = h.open("claude").await;
    let hub = crate::crew::tests::fixture::hub_of(&h.path("hostd")).await;
    for n in 0..6 {
        let from = ("chat:other".to_string(), "other".to_string());
        let (id, text) = (format!("m{n}"), format!("step {n}"));
        crate::mail::report(&hub, from, &format!("chat:{to}"), &id, &text).unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let mut said = Vec::new();
    for _ in 0..600 {
        said = h
            .thread(&to)
            .await
            .iter()
            .filter_map(|l| {
                l["prompt"]["text"]
                    .as_str()?
                    .split("step ")
                    .nth(1)?
                    .get(..1)
            })
            .map(String::from)
            .collect();
        if said.len() == 6 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(said, ["0", "1", "2", "3", "4", "5"]);
}
