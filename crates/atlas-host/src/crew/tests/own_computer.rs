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
