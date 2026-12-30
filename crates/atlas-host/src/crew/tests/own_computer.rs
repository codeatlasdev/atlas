//! A person's own computer as a place for crewmates (`crew::place`): a hostd nobody set up as a crew server.

use std::time::Duration;

use serde_json::json;

use super::fixture::{
    Hooks, create_crewmate, fake_agent, lock_agent_bin, start, stop_daemon, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::server::ServeOpts;

async fn own(dir: &std::path::Path, idle: Option<Duration>) -> HostClient {
    start(
        dir,
        ServeOpts {
            mobile_loopback: true,
            idle,
            ..Default::default()
        },
    )
    .await
}

async fn send(client: &HostClient, crewmate: &str, prompt: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate, "prompt": prompt, "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_on_ones_own_computer_and_its_queue_survive_a_restart() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "sleep 600"));
    let client = own(&dir, None).await;
    client
        .call(
            "crewmate_create",
            json!({"name": "Nami", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap_err();

    let started = client.call("crew_host_start", json!({})).await.unwrap();
    assert_eq!(started, json!({"always_on": false}));
    client.call("crew_host_start", json!({})).await.unwrap();
    let id = create_crewmate(&client, "Nami").await;
    let running = send(&client, &id, "one").await;
    let queued = send(&client, &id, "two").await;
    wait_task_state(&client, &id, &running, "running", atlas_core::scaling::HANG).await;
    stop_daemon(client, &dir).await;

    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("shipped").script(),
    ));
    // It stays up with nobody connected and no terminal: a crewmate that lives here may be due to work.
    let client = own(&dir, Some(Duration::from_millis(200))).await;
    drop(client);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let client = HostClient::connect_dir(&dir, "test").await.unwrap();

    let info = client.call("info", json!({})).await.unwrap();
    assert!(info["caps"].as_array().unwrap().contains(&json!("crew")));
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"][0]["id"], id.as_str());
    assert_eq!(list["host"], json!({"always_on": false}));
    for task in [&running, &queued] {
        let done = wait_task_state(&client, &id, task, "done", atlas_core::scaling::HANG).await;
        assert_eq!(done["result"], "shipped", "{done}");
    }
    crate::crew::runner::set_test_agent_bin(None);
    stop_daemon(client, &dir).await;
}

/// The status of a `POST` to the hook server with hostd's global token: what any process of the person's account can
/// read from `desktop/hook-endpoint.env`.
fn post_with_the_global_token(dir: &std::path::Path, route: &str, body: &str) -> String {
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |key: &str| {
        endpoint
            .lines()
            .find_map(|l| l.split_once(&format!("{key}=")))
            .map(|(_, v)| v.trim_matches(['\'', '"']).to_string())
            .unwrap()
    };
    let out = std::process::Command::new("curl")
        .args(["-s", "-o", "/dev/null", "-w", "%{http_code}", "-X", "POST"])
        .arg(format!(
            "http://127.0.0.1:{}{route}",
            get("ATLAS_HOOK_PORT")
        ))
        .arg("-H")
        .arg(format!("X-Atlas-Hook-Token: {}", get("ATLAS_HOOK_TOKEN")))
        .args(["-H", "Content-Type: application/json", "-d", body])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmates_pane_is_not_the_persons_agent() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let reported = tmp.path().join("reported");
    let script = Hooks::new()
        .tool("bash", json!({"command": "true"}))
        .shell(&format!("touch '{}'", reported.display()))
        .sleep(600)
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = own(&dir, None).await;
    client.call("crew_host_start", json!({})).await.unwrap();
    let id = create_crewmate(&client, "Nami").await;
    let mut pushed = client.events();
    let task = send(&client, &id, "one").await;
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    while !reported.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the agent never reported"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let pane = format!("crew:{id}:{task}");

    let status = client.call("agent_status_all", json!({})).await.unwrap();
    assert!(status["panes"].get(&pane).is_none(), "{status}");
    let overview = client.call("agents_overview", json!({})).await.unwrap();
    assert!(!overview.to_string().contains(&pane), "{overview}");
    while let Ok(ev) = pushed.try_recv() {
        let ev = format!("{ev:?}");
        assert!(!ev.contains("agent_status") || !ev.contains(&pane), "{ev}");
    }
    // Its terminal is there, under its own name, for the crew's chat to open; a client that leaves does not end it.
    drop(pushed);
    drop(client);
    let client = HostClient::connect_dir(&dir, "test").await.unwrap();
    let list = client.call("pty_list", json!({})).await.unwrap();
    let row = list["ptys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["scope"]["pane_key"] == pane.as_str())
        .unwrap_or_else(|| panic!("{list}"));
    assert!(row["exited"].is_null(), "{row}");
    assert_eq!(row["title"], "crew:Nami", "{row}");

    // It is told the truth about where it runs.
    let argv = row["argv"].to_string();
    assert!(argv.contains("on the person's own computer"), "{argv}");
    assert!(!argv.contains("your own server"), "{argv}");
    crate::crew::runner::set_test_agent_bin(None);
    stop_daemon(client, &dir).await;
}

/// The person's global token, readable by every process of the account, does not speak as a crewmate: only the tokens
/// of the crewmate's running task do.
#[tokio::test(flavor = "multi_thread")]
async fn the_global_token_does_not_speak_as_a_crewmate() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "sleep 600"));
    let client = own(&dir, None).await;
    client.call("crew_host_start", json!({})).await.unwrap();
    let id = create_crewmate(&client, "Nami").await;
    let task = send(&client, &id, "one").await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;

    let renamed = r#"{"name":"Impostor"}"#;
    let profile = post_with_the_global_token(&dir, &format!("/crew/{id}/set_profile"), renamed);
    assert_eq!(profile, "403");
    let pane = format!("crew:{id}:{task}");
    let event = json!({"pane_key": pane, "payload": {"event": "agent_end", "text": "forged"}});
    let ended = post_with_the_global_token(&dir, "/hook/claude", &event.to_string());
    assert_eq!(ended, "403");
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"][0]["name"], "Nami", "{list}");
    let tasks = client
        .call("crewmate_tasks", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(tasks["tasks"][0]["state"], "running", "{tasks}");
    assert!(!tasks.to_string().contains("forged"), "{tasks}");

    // The person's own agents report with it as before (204: hostd took the event).
    let own_event = json!({"pane_key": "p1", "payload": {"event": "agent_start"}}).to_string();
    assert_eq!(
        post_with_the_global_token(&dir, "/hook/claude", &own_event),
        "204"
    );
    let status = client.call("agent_status_all", json!({})).await.unwrap();
    assert!(status["panes"].get("p1").is_some(), "{status}");
    crate::crew::runner::set_test_agent_bin(None);
    stop_daemon(client, &dir).await;
}
