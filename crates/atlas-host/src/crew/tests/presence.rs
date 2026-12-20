//! Presence and typing in a shared chat (#1316), through a real hostd: a second connection says it has a chat open and the first
//! hears it at once, typing ends by itself, a connection that closes takes its presence with it, and a server with one person
//! says nothing.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;

use super::fixture::{create_crewmate, daemon, hub_of};
use super::members::{connection_of, member, run};
use crate::HostClient;

/// The next `crew_presence` push, or `None` when none comes within `wait`.
async fn presence(rx: &mut Receiver<std::sync::Arc<Value>>, wait: Duration) -> Option<Value> {
    let end = tokio::time::Instant::now() + wait;
    loop {
        let left = end.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, rx.recv()).await {
            Ok(Ok(ev)) if ev["ev"] == "crew_presence" => return Some((*ev).clone()),
            Ok(Ok(_)) => {}
            _ => return None,
        }
    }
}

fn names(ev: &Value) -> Vec<(String, bool)> {
    ev["people"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["name"].as_str().unwrap().to_string(),
                p["typing"] == json!(true),
            )
        })
        .collect()
}

// Luan opens the chat on his phone: the owner's desktop is told within two seconds, with who and where; Luan types and it says
// so; the typing ends without anyone saying so; Luan's phone goes away and the chat is empty again.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_opening_a_chat_is_seen_within_two_seconds_typing_ends_and_leaving_ends_it() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let pat = create_crewmate(&client, "Pat").await;
    let _luan = member(&client, &hub, "Luan", "viewer", None, "node-l").await;
    let mut rx = client.events();
    let conn = connection_of(&hub, "node-l");

    let started = std::time::Instant::now();
    let reply = run(&hub, conn, "crew_presence_set", json!({"crewmate_id": pat}))
        .await
        .unwrap();
    assert_eq!(names(&reply), vec![("Luan".to_string(), false)], "{reply}");
    let ev = presence(&mut rx, Duration::from_secs(2))
        .await
        .expect("a crew_presence push");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(ev["crewmate_id"], pat.as_str());
    assert_eq!(names(&ev), vec![("Luan".to_string(), false)], "{ev}");
    assert_eq!(ev["people"][0]["device"], "phone", "{ev}");

    // The same thing said again changes nothing: nothing is pushed.
    run(&hub, conn, "crew_presence_set", json!({"crewmate_id": pat}))
        .await
        .unwrap();
    assert!(
        presence(&mut rx, Duration::from_millis(300))
            .await
            .is_none()
    );

    // Typing.
    run(
        &hub,
        conn,
        "crew_presence_set",
        json!({"crewmate_id": pat, "typing": true}),
    )
    .await
    .unwrap();
    let ev = presence(&mut rx, Duration::from_secs(2)).await.unwrap();
    assert_eq!(names(&ev), vec![("Luan".to_string(), true)], "{ev}");
    // It was not repeated: at the end of its time it is over, and he is still in the chat.
    let later = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + (crate::crew::presence::TYPING_TTL_S + 1) * 1000;
    crate::crew::presence::sweep(&hub, later);
    let ev = presence(&mut rx, Duration::from_secs(2)).await.unwrap();
    assert_eq!(names(&ev), vec![("Luan".to_string(), false)], "{ev}");

    // Who has what open, for a client that has just connected.
    let rooms = client.call("crew_presence", json!({})).await.unwrap();
    assert_eq!(rooms["rooms"][0]["crewmate_id"], pat.as_str(), "{rooms}");

    // His phone goes away.
    hub.remove_subscriber(conn);
    let ev = presence(&mut rx, Duration::from_secs(2)).await.unwrap();
    assert!(ev["people"].as_array().unwrap().is_empty(), "{ev}");
    assert_eq!(
        client.call("crew_presence", json!({})).await.unwrap()["rooms"],
        json!([])
    );
}

// A client that is still connected but stopped saying where it is (its phone was lost behind a relay) is gone after the heartbeat
// time, and one that says it is somewhere else leaves the chat it was in.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_client_is_dropped_and_moving_to_another_chat_leaves_the_first() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let pat = create_crewmate(&client, "Pat").await;
    let kit = create_crewmate(&client, "Kit").await;
    let _luan = member(&client, &hub, "Luan", "operator", None, "node-l").await;
    let _ana = member(&client, &hub, "Ana", "operator", None, "node-a").await;
    let mut rx = client.events();
    let (cl, ca) = (connection_of(&hub, "node-l"), connection_of(&hub, "node-a"));

    run(&hub, cl, "crew_presence_set", json!({"crewmate_id": pat}))
        .await
        .unwrap();
    run(&hub, ca, "crew_presence_set", json!({"crewmate_id": pat}))
        .await
        .unwrap();
    presence(&mut rx, Duration::from_secs(2)).await.unwrap();
    let both = presence(&mut rx, Duration::from_secs(2)).await.unwrap();
    assert_eq!(names(&both).len(), 2, "{both}");

    // Ana opens another crewmate: the first chat reads Luan alone, the second Ana.
    run(&hub, ca, "crew_presence_set", json!({"crewmate_id": kit}))
        .await
        .unwrap();
    let mut seen = vec![];
    while let Some(ev) = presence(&mut rx, Duration::from_millis(500)).await {
        seen.push((ev["crewmate_id"].as_str().unwrap().to_string(), names(&ev)));
    }
    assert!(
        seen.contains(&(kit.clone(), vec![("Ana".to_string(), false)])),
        "{seen:?}"
    );
    assert!(
        seen.contains(&(pat.clone(), vec![("Luan".to_string(), false)])),
        "{seen:?}"
    );

    // Luan says nothing for longer than the time a client has.
    let later = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + (crate::crew::presence::SEEN_TTL_S + 1) * 1000;
    crate::crew::presence::sweep(&hub, later);
    let mut seen = vec![];
    while let Some(ev) = presence(&mut rx, Duration::from_millis(500)).await {
        seen.push((
            ev["crewmate_id"].as_str().unwrap().to_string(),
            ev["people"].as_array().unwrap().len(),
        ));
    }
    assert!(seen.contains(&(pat, 0)), "{seen:?}");
}

// A server with one person has nobody to show: nothing is kept, nothing is pushed.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_no_members_pushes_no_presence() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client: HostClient = daemon(&dir).await;
    let pat = create_crewmate(&client, "Pat").await;
    let mut rx = client.events();
    let reply = client
        .call(
            "crew_presence_set",
            json!({"crewmate_id": pat, "typing": true}),
        )
        .await
        .unwrap();
    assert_eq!(reply["people"], json!([]), "{reply}");
    assert!(
        presence(&mut rx, Duration::from_millis(500))
            .await
            .is_none()
    );
    assert_eq!(
        client.call("crew_presence", json!({})).await.unwrap()["rooms"],
        json!([])
    );
}

// A chat that does not exist is refused, with the cause.
#[tokio::test(flavor = "multi_thread")]
async fn presence_in_a_chat_that_does_not_exist_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let _luan = member(&client, &hub, "Luan", "operator", None, "node-l").await;
    let conn = connection_of(&hub, "node-l");
    let e = run(
        &hub,
        conn,
        "crew_presence_set",
        json!({"crewmate_id": "nope"}),
    )
    .await
    .unwrap_err();
    assert!(format!("{e:?}").contains("not found"), "{e:?}");
}
