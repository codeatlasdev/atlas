//! A channel of two chats of different engines and a crewmate, on a real hostd over its socket, with the fake engines:
//! all answer a message to all, one answers its name, and a restart in between loses nothing.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::fixture::{Hooks, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin};
use crate::HostClient;

/// The chat engines: `<dir>/claude` and `<dir>/omp`, each saying its words every turn.
fn chat_engines(dir: &Path) {
    std::fs::create_dir_all(dir.join("home")).unwrap();
    std::fs::write(
        dir.join("agent.mjs"),
        include_str!("../../chat/testdata/channel-agent.mjs"),
    )
    .unwrap();
    for agent in ["claude", "omp"] {
        std::fs::write(dir.join(format!("{agent}.jsonl")), format!("from {agent}")).unwrap();
        let at = dir.display();
        let run = format!("#!/bin/sh\nexec node {at}/agent.mjs {at}/{agent}.jsonl {at} \"$@\"\n");
        std::fs::write(dir.join(agent), run).unwrap();
        std::fs::set_permissions(dir.join(agent), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

async fn settled(me: &HostClient, id: &str, lines: usize) -> Value {
    let until = Instant::now() + atlas_core::scaling::HANG;
    loop {
        let v = me.call("channel_get", json!({"id": id})).await.unwrap();
        if v["waiting"] == 0 && v["lines"].as_array().unwrap().len() >= lines {
            return v;
        }
        assert!(Instant::now() < until, "never settled: {v:#}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn texts_after(v: &Value, seq: u64) -> Vec<String> {
    let mut out: Vec<String> = v["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["seq"].as_u64().unwrap() > seq)
        .map(|l| {
            l["note"]
                .as_str()
                .or(l["text"].as_str())
                .unwrap()
                .to_string()
        })
        .collect();
    out.sort();
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn two_chats_and_a_crewmate_answer_in_one_channel_across_a_restart() {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    use_agent_bin(&fake_agent(
        tmp.path(),
        "crew-claude",
        &Hooks::new().done("from Rui").script(),
    ));
    chat_engines(tmp.path());
    let client = daemon(&dir).await;
    hub_of(&dir).await.chat.fake(tmp.path().to_path_buf());
    let me = HostClient::connect_dir(&dir, "desktop").await.unwrap();

    let mut members = Vec::new();
    for agent in ["claude", "omp"] {
        let v = me
            .call("chat_open", json!({"agent": agent, "cwd": work}))
            .await
            .unwrap();
        members.push(format!("chat:{}", v["conversation"].as_str().unwrap()));
    }
    let rui = me
        .call(
            "crewmate_create",
            json!({"name": "Rui", "role": "r", "agent": "claude", "approval": "auto",
                "project": {"kind": "path", "path": work}}),
        )
        .await
        .unwrap();
    members.push(format!("crewmate:local/{}", rui["id"].as_str().unwrap()));
    let made = me
        .call(
            "channel_create",
            json!({"project": work, "name": "Release", "members": members}),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap();

    me.call(
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": "status?"}),
    )
    .await
    .unwrap();
    let v = settled(&me, id, 4).await;
    assert_eq!(
        texts_after(&v, 1),
        ["from Rui", "from claude", "from omp"],
        "{v:#}"
    );

    // The daemon goes and comes back over the same folder.
    let _ = client.call("shutdown", json!({})).await;
    drop((client, me));
    let _client = daemon(&dir).await;
    hub_of(&dir).await.chat.fake(tmp.path().to_path_buf());
    let me = HostClient::connect_dir(&dir, "desktop").await.unwrap();
    let again = me.call("channel_get", json!({"id": id})).await.unwrap();
    assert_eq!(again["lines"], v["lines"]);

    let sent = me
        .call(
            "channel_send",
            json!({"id": id, "client_id": "m2", "text": "@Rui you?"}),
        )
        .await
        .unwrap();
    assert_eq!(sent["to"], json!([members[2]]));
    let v = settled(&me, id, 6).await;
    assert_eq!(texts_after(&v, 4), ["@Rui you?", "from Rui"], "{v:#}");
    // Nobody named anybody: nothing else ever comes.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(
        settled(&me, id, 6).await["lines"].as_array().unwrap().len(),
        6
    );

    let overview = me
        .call("agents_overview", json!({"chats": true}))
        .await
        .unwrap();
    assert_eq!(overview["channels"][0]["name"], "Release", "{overview:#}");
    crate::crew::runner::set_test_agent_bin(None);
}
