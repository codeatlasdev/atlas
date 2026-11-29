//! Setting up Telegram from a client: `crew_telegram_status` / `_set` / `_link` against a real hostd,
//! and the status payload Atlas Desktop's Telegram settings read.

use serde_json::{Value, json};

use super::fixture::daemon;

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
    let fixture_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/src/__fixtures__/crew_telegram_status.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(
            &fixture_path,
            serde_json::to_string_pretty(&configured).unwrap() + "\n",
        )
        .unwrap();
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&fixture_path).expect(
        "fixture missing — run: UPDATE_FIXTURES=1 cargo test -p atlas-host telegram_is_set_up_linked",
    ))
    .unwrap();
    assert_eq!(
        stored, configured,
        "crew_telegram_status.json changed: rerun with UPDATE_FIXTURES=1"
    );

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
                "Revisor: Ask",
                "Revisor is now in Bypass mode. It applies from the next tool call.",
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
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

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
    for (lang, none, which, which_photo, not_found, too_long, no_photo, queued) in [
        (
            "en",
            "No crewmates configured.",
            "Which crewmate? Use /task <name> <text>",
            "Which crewmate? Send the photo with the caption /task <name> <text>",
            "Crewmate \"Nobody\" not found.",
            "The prompt is over 20000 characters.",
            "Not queued: the photo could not be fetched (over 5 MiB)",
            ("Task ", " queued."),
        ),
        (
            "pt-BR",
            "Nenhum crewmate configurado.",
            "Qual crewmate? Use /task <nome> <texto>",
            "Qual crewmate? Envie a foto com a legenda /task <nome> <texto>",
            "Crewmate \"Nobody\" não encontrado.",
            "O prompt tem mais de 20000 caracteres.",
            "Tarefa não enfileirada: não foi possível baixar a foto (over 5 MiB)",
            ("Tarefa ", " na fila."),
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
        assert_eq!(
            *sent.lock(),
            [none, which, which_photo, not_found],
            "{lang}"
        );
        client.call("shutdown", json!({})).await.ok();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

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
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
}
