//! Setting up Telegram from a client: `crew_telegram_status` / `_set` / `_link` against a real hostd,
//! and the status payload Atlas Desktop's Telegram settings read.

use serde_json::{Value, json};

use super::attachments::{daemon_with_telegram, fake_telegram, wait_for};
use super::fixture::{create_crewmate, daemon, hub_of};

// Incident: the Telegram bridge worked but nothing could set it up (no client ever called
// `crew_telegram_set`), and the docs described a settings screen that did not exist. The desktop
// screen needs to know whether a token is set without ever reading it back.
#[tokio::test(flavor = "multi_thread")]
async fn telegram_is_set_up_linked_and_cleared_without_the_token_ever_coming_back() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let status = || async {
        client
            .call("crew_telegram_status", json!({}))
            .await
            .unwrap()
    };

    assert_eq!(status().await, json!({"configured": false, "chats": 0}));

    let token = "123456:secret-token";
    client
        .call("crew_telegram_set", json!({"token": token}))
        .await
        .unwrap();
    let configured = status().await;
    assert_eq!(configured, json!({"configured": true, "chats": 0}));
    assert!(!configured.to_string().contains("secret-token"));

    let code = client.call("crew_telegram_link", json!({})).await.unwrap();
    let code = code["code"].as_str().unwrap();
    assert!(
        code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()),
        "{code}"
    );

    // An empty token clears it (the settings' Remove button sends `null`).
    client
        .call("crew_telegram_set", json!({"token": Value::Null}))
        .await
        .unwrap();
    assert_eq!(status().await, json!({"configured": false, "chats": 0}));

    // The payload the desktop parses (`crew/telegram.test.ts`), from this real reply.
    super::contract::check("crew_telegram_status.json", &configured);

    client.call("shutdown", json!({})).await.ok();
}

// Incident (#291): a `telegram.json` that failed to parse loaded as "not configured" and the next
// `crew_telegram_set` overwrote it, dropping the linked chats with it. The bytes are set aside, and the
// status tells the client why Telegram went quiet.
#[tokio::test(flavor = "multi_thread")]
async fn a_corrupt_telegram_config_is_set_aside_and_reported_in_the_status() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(&dir).unwrap();
    let torn = br#"{"token":"123:abc","chats":[42,"#;
    std::fs::write(dir.join("telegram.json"), torn).unwrap();

    let client = daemon(&dir).await;
    let status = client
        .call("crew_telegram_status", json!({}))
        .await
        .unwrap();

    assert_eq!(status["configured"], false, "{status}");
    let aside = status["corrupt_aside"]
        .as_str()
        .unwrap_or_else(|| panic!("the status names the file that was set aside: {status}"));
    assert!(aside.contains("telegram.json.corrupt-"), "{aside}");
    assert_eq!(std::fs::read(aside).unwrap(), torn);
    assert!(
        !dir.join("telegram.json").exists(),
        "nothing left to be overwritten by accident"
    );
    // Setting the token again starts a clean file and leaves the kept one alone.
    client
        .call("crew_telegram_set", json!({"token": "999:new"}))
        .await
        .unwrap();
    assert_eq!(std::fs::read(aside).unwrap(), torn);
    client.call("shutdown", json!({})).await.ok();
}

// What the owner types on Telegram is answered in the language of the machine running hostd, `/mode` included
// (the mode names and the not-found line come from the catalog, never from the process language).
#[tokio::test(flavor = "multi_thread")]
async fn mode_replies_on_telegram_speak_the_server_language() {
    use super::attachments::{daemon_with_telegram_speaking, fake_telegram, wait_for};
    let msg = |id: i64, text: &str| json!({"update_id": id, "message": {"message_id": id, "chat": {"id": 42}, "text": text}});
    for (lang, want) in [
        (
            "en",
            [
                "Revisor: Asks before acting",
                "Revisor: Bypass. It applies from the next tool call.",
                "Revisor: Bypass",
                "Crewmate 'Nobody' not found.",
            ],
        ),
        (
            "pt-BR",
            [
                "Revisor: Perguntar",
                "Revisor agora está no modo Bypass. Vale a partir da próxima chamada de ferramenta.",
                "Revisor: Bypass",
                "Crewmate 'Nobody' não encontrado.",
            ],
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let first = daemon(&dir).await;
        first
            .call(
                "crewmate_create",
                json!({"name": "Revisor", "role": "r", "agent": "claude", "mode": "ask", "engine": {"kind": "claude"}}),
            )
            .await
            .unwrap();
        first.call("shutdown", json!({})).await.ok();

        let updates = json!([
            msg(1, "/mode"),
            msg(2, "/mode revisor bypass"),
            msg(3, "/mode"),
            msg(4, "/mode Nobody edits"),
        ]);
        let (base, _paths, sent) = fake_telegram(updates, vec![], 0).await;
        let client = daemon_with_telegram_speaking(&dir, &base, lang).await;
        wait_for("the replies", || (sent.lock().len() >= 4).then_some(())).await;
        assert_eq!(*sent.lock(), want, "{lang}");
        client.call("shutdown", json!({})).await.ok();
    }
}

// Every reply to what the owner sends, from a real hostd, in each language of the catalog: with no crewmate (the
// list, "which crewmate", a name that does not exist) and with one (a prompt over the limit, a photo Telegram
// refuses, a task that is queued). The names, the limit and the task id go in as they are.
#[tokio::test(flavor = "multi_thread")]
async fn replies_to_the_owner_on_telegram_speak_the_server_language() {
    use super::attachments::{daemon_with_telegram_speaking, fake_telegram, wait_for};
    let text = |id: i64, text: &str| json!({"update_id": id, "message": {"message_id": id, "chat": {"id": 42}, "text": text}});
    let photo = |id: i64| {
        json!({"update_id": id, "message": {"message_id": id, "chat": {"id": 42},
        "photo": [{"file_id": "p", "width": 1280, "height": 960, "file_size": 90000}]}})
    };
    for (lang, none, not_found, too_long, no_photo, queued) in [
        (
            "en",
            "No crewmates configured.",
            "Crewmate \"Nobody\" not found.",
            "The prompt is over 20000 characters.",
            "Not queued: the photo could not be fetched (over 5 MiB)",
            ("Eyes has it. Task ", " queued."),
        ),
        (
            "pt-BR",
            "Nenhum crewmate configurado.",
            "Crewmate \"Nobody\" não encontrado.",
            "O prompt tem mais de 20000 caracteres.",
            "Tarefa não enfileirada: não foi possível baixar a foto (over 5 MiB)",
            ("Eyes cuida disso. Tarefa ", " na fila."),
        ),
    ] {
        // No crewmate yet.
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let updates = json!([
            text(1, "/crew"),
            text(2, "hello"),
            photo(3),
            text(4, "/task Nobody hi")
        ]);
        let (base, _paths, sent) = fake_telegram(updates, vec![], 0).await;
        let client = daemon_with_telegram_speaking(&dir, &base, lang).await;
        wait_for("the replies", || (sent.lock().len() >= 4).then_some(())).await;
        assert_eq!(*sent.lock(), [none, none, none, not_found], "{lang}");
        client.call("shutdown", json!({})).await.ok();

        // One crewmate.
        client_with_crewmate(&dir).await;
        let updates = json!([
            text(1, &format!("/task Eyes {}", "x".repeat(20_001))),
            photo(2),
            text(3, "/task Eyes hi")
        ]);
        let (base, _paths, sent) = fake_telegram(updates, vec![], 5 * 1024 * 1024 + 1).await;
        let client = daemon_with_telegram_speaking(&dir, &base, lang).await;
        wait_for("the replies", || (sent.lock().len() >= 3).then_some(())).await;
        let sent = sent.lock().clone();
        assert_eq!(
            (sent[0].as_str(), sent[1].as_str()),
            (too_long, no_photo),
            "{lang}"
        );
        let id = sent[2]
            .strip_prefix(queued.0)
            .and_then(|r| r.strip_suffix(queued.1))
            .unwrap_or_else(|| panic!("{lang}: {:?}", sent[2]));
        assert!(
            !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
            "{id}"
        );
        client.call("shutdown", json!({})).await.ok();
    }
}

/// A crewmate Eyes on `dir`, made by a daemon that is stopped again.
async fn client_with_crewmate(dir: &std::path::Path) {
    let first = daemon(dir).await;
    super::fixture::create_crewmate(&first, "Eyes").await;
    first.call("shutdown", json!({})).await.ok();
}

/// A Bot API whose first `getUpdates` waits for `release` and then hands over one message; records every path and text.
async fn gated_telegram(
    release: std::sync::Arc<tokio::sync::Notify>,
) -> (String, std::sync::Arc<parking_lot::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let api = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", api.local_addr().unwrap());
    let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
    let s = seen.clone();
    let handed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = api.accept().await {
            let (s, handed, release) = (s.clone(), handed.clone(), release.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                s.lock().push(req.clone());
                let result = if req.contains("/getUpdates") {
                    if handed.swap(true, std::sync::atomic::Ordering::SeqCst) {
                        std::future::pending::<()>().await;
                    }
                    release.notified().await;
                    json!([{"update_id": 1, "message": {"message_id": 7, "chat": {"id": 42}, "text": "fix the header"}}])
                } else {
                    json!({})
                };
                let body = json!({"ok": true, "result": result}).to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(format!("{head}{body}").as_bytes()).await;
            });
        }
    });
    (base, seen)
}

// #1245: a message that reaches a hostd after it handed over is neither answered nor confirmed, so the successor's
// poll gets it. Before, the old one dropped the task, recorded the message as done and confirmed it: lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_telegram_message_during_a_handover_is_left_for_the_successor() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let release = std::sync::Arc::new(tokio::sync::Notify::new());
    let (base, seen) = gated_telegram(release.clone()).await;
    let client = daemon_with_telegram(&dir, &base).await;
    let id = create_crewmate(&client, "Eyes").await;
    wait_for("the long poll", || {
        seen.lock()
            .iter()
            .any(|r| r.contains("/getUpdates"))
            .then_some(())
    })
    .await;
    let hub = hub_of(&dir).await;
    crate::crew::runner::handoff::end_turns(&hub).await;
    release.notify_one();
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let seen = seen.lock().clone();
    assert!(
        !seen.iter().any(|r| r.contains("offset=2")),
        "confirmed: {seen:?}"
    );
    assert!(
        !seen.iter().any(|r| r.contains("/sendMessage")),
        "answered: {seen:?}"
    );
    assert!(
        !dir.join(format!("crew/{id}/receipts.jsonl")).exists(),
        "the successor would take it as done"
    );
    client.call("shutdown", json!({})).await.ok();
}

// #1245: the owner is told once, in one line, that the server is being updated.
#[tokio::test(flavor = "multi_thread")]
async fn an_announced_update_sends_the_owner_one_telegram_line() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (base, _, sent) = fake_telegram(json!([]), Vec::new(), 0).await;
    let client = daemon_with_telegram(&dir, &base).await;
    for _ in 0..2 {
        client.call("upgrade_announce", json!({})).await.unwrap();
    }
    wait_for("the line", || (!sent.lock().is_empty()).then_some(())).await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let sent = sent.lock().clone();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert!(sent[0].starts_with("Updating "), "{sent:?}");
    client.call("shutdown", json!({})).await.ok();
}

/// The task prompts stored for crewmate `id`.
fn prompts(dir: &std::path::Path, id: &str) -> Vec<String> {
    let log =
        std::fs::read_to_string(dir.join(format!("crew/{id}/tasks.jsonl"))).unwrap_or_default();
    let mut tasks = std::collections::BTreeMap::new();
    for t in log
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        if let (Some(id), Some(p)) = (t["id"].as_str(), t["prompt"].as_str()) {
            tasks.insert(id.to_string(), p.to_string());
        }
    }
    let mut all: Vec<String> = tasks.into_values().collect();
    all.sort();
    all
}

fn said(update: i64, text: &str) -> Value {
    json!({"update_id": update, "message": {"message_id": update, "chat": {"id": 42}, "text": text}})
}

// #1245: a handover between saving a message's task and recording the message as done: the successor reads the message
// again and finds the task, not a second one.
#[tokio::test(flavor = "multi_thread")]
async fn a_handover_between_the_task_and_its_receipt_makes_one_task() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (base, _, _) = fake_telegram(json!([]), Vec::new(), 0).await;
    let old = daemon_with_telegram(&dir, &base).await;
    let id = create_crewmate(&old, "Eyes").await;
    let hub = hub_of(&dir).await;
    let store_hub = std::sync::Arc::downgrade(&hub);
    crate::crew::store::receipts::TEST_BEFORE_RECEIPT
        .lock()
        .push((
            dir.clone(),
            std::sync::Arc::new(move || {
                if let Some(hub) = store_hub.upgrade() {
                    hub.crew.store.freeze();
                }
            }),
        ));
    hub.crew
        .telegram
        .handle_update(&said(1, "fix the header"))
        .await;
    assert!(!dir.join(format!("crew/{id}/receipts.jsonl")).exists());
    crate::crew::store::receipts::TEST_BEFORE_RECEIPT
        .lock()
        .retain(|(d, _)| *d != dir);
    old.call("shutdown", json!({})).await.ok();
    drop(hub);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let new = daemon_with_telegram(&dir, &base).await;
    let hub = hub_of(&dir).await;
    hub.crew
        .telegram
        .handle_update(&said(1, "fix the header"))
        .await;
    assert_eq!(prompts(&dir, &id), ["fix the header"]);
    new.call("shutdown", json!({})).await.ok();
}

/// A Bot API that keeps every update until a `getUpdates` offset confirms it, and serves only `serving`'s token (a
/// stopped hostd's poll gets nothing and confirms nothing).
#[derive(Default)]
struct Queue {
    serving: String,
    updates: Vec<Value>,
    confirmed: i64,
}

async fn queue_telegram() -> (String, std::sync::Arc<parking_lot::Mutex<Queue>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let api = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", api.local_addr().unwrap());
    let queue = std::sync::Arc::new(parking_lot::Mutex::new(Queue::default()));
    let q = queue.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = api.accept().await {
            let q = q.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split(' ').nth(1).unwrap_or("").to_string();
                let result = if path.contains("/getUpdates") {
                    let offset: i64 = path
                        .split("offset=")
                        .nth(1)
                        .and_then(|s| s.split('&').next())
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                    let pending = {
                        let mut q = q.lock();
                        if path.starts_with(&format!("/bot{}/", q.serving)) {
                            q.confirmed = q.confirmed.max(offset);
                            let from = q.confirmed;
                            q.updates
                                .iter()
                                .filter(|u| u["update_id"].as_i64() >= Some(from))
                                .cloned()
                                .collect::<Vec<_>>()
                        } else {
                            Vec::new()
                        }
                    };
                    if pending.is_empty() {
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                    json!(pending)
                } else {
                    json!({})
                };
                let body = json!({"ok": true, "result": result}).to_string();
                let head = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(format!("{head}{body}").as_bytes()).await;
            });
        }
    });
    (base, queue)
}

/// A hostd in `dir` whose bot token is `token`, the one the fake now serves.
async fn polling(
    dir: &std::path::Path,
    base: &str,
    queue: &parking_lot::Mutex<Queue>,
    token: &str,
) -> crate::HostClient {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("telegram.json"),
        json!({"token": token, "chats": [42]}).to_string(),
    )
    .unwrap();
    queue.lock().serving = token.to_string();
    crate::crew::telegram::speak_in(dir, "en");
    crate::crew::telegram::talk_to(dir, base);
    daemon(dir).await
}

// #1245: `atlas crew update` restarts the service. A message sent while no hostd runs is read once by the new one, and
// one the old hostd handled but never confirmed does not run twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_the_server_restarts_is_read_once_by_the_new_hostd() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (base, queue) = queue_telegram().await;
    let old = polling(&dir, &base, &queue, "1:old").await;
    let id = create_crewmate(&old, "Eyes").await;
    queue.lock().updates.push(said(1, "before"));
    wait_for("the first task", || {
        (prompts(&dir, &id).len() == 1).then_some(())
    })
    .await;
    queue.lock().serving.clear();
    old.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    {
        let mut q = queue.lock();
        q.updates.push(said(2, "during"));
        // The confirmation of the first one never arrived.
        q.confirmed = 0;
    }

    let new = polling(&dir, &base, &queue, "1:new").await;
    wait_for("both confirmed", || {
        (queue.lock().confirmed == 3).then_some(())
    })
    .await;
    assert_eq!(prompts(&dir, &id), ["before", "during"]);
    new.call("shutdown", json!({})).await.ok();
}
