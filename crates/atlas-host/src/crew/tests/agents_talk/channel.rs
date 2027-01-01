//! A crewmate in a channel with a chat of the person's, over the rig of the parent module.

use super::*;

/// A crewmate and a chat of the person's in one channel: each gets the other's words, and a project turned off names the
/// switch.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_and_a_local_chat_exchange_words_in_a_channel() {
    let rig = Rig::new().await;
    let id = rig.rui("shop").await;
    let tmp = rig.tmp.path().to_path_buf();
    let hub = hub_of(&tmp.join("hostd")).await;
    crate::chat::channel_rig::fake_claude(&hub, &tmp, "from the chat");

    let shop = tmp.join("shop");
    let chat = rig
        .me
        .call("chat_open", json!({"agent": "claude", "cwd": shop}))
        .await
        .unwrap();
    let chat = format!("chat:{}", chat["conversation"].as_str().unwrap());
    let made = rig
        .me
        .call(
            "channel_create",
            json!({"project": shop, "name": "c", "members": [format!("crewmate:local/{id}"), chat]}),
        )
        .await
        .unwrap();
    let channel = made["id"].as_str().unwrap().to_string();
    std::fs::write(rig.file("chan"), &channel).unwrap();
    rig.me
        .call(
            "channel_send",
            json!({"id": channel, "client_id": "1", "text": "@Rui ask the chat"}),
        )
        .await
        .unwrap();
    let start = Instant::now();
    let lines = loop {
        let v = rig
            .me
            .call("channel_get", json!({"id": channel}))
            .await
            .unwrap();
        let lines: Vec<(String, String)> = v["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| {
                let text = l["note"].as_str().or(l["text"].as_str()).unwrap();
                (l["who"].as_str().unwrap().into(), text.into())
            })
            .collect();
        if v["waiting"] == 0 && lines.len() >= 4 {
            break lines;
        }
        assert!(start.elapsed() < HANG, "{v:#} {}", rig.read("channel"));
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let mate = format!("crewmate:local/{id}");
    for want in [
        (mate.clone(), "@Claude-Code from the crewmate".to_string()),
        (chat.clone(), "from the chat".to_string()),
        (mate.clone(), "your claude has cart.css open".to_string()),
    ] {
        assert!(lines.contains(&want), "{want:?}: {lines:?}");
    }

    let off = json!({"cwd": shop, "on": false});
    rig.me.call("mail_crew_sees", off).await.unwrap();
    rig.task(&id, "desktop").await;
    let refused = rig.read("channel");
    assert!(refused.contains("atlas agent crew on"), "{refused}");
}
