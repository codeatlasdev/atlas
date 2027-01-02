//! Channels over the real hostd commands and fake engines that answer each turn with what they were told to.

use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::chat::channel_rig::ChannelRig;

async fn ok(rig: &ChannelRig, cmd: &str, args: Value) -> Value {
    let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
    handle(&rig.hub, cmd).unwrap()
}

/// The channel once `done` accepts it; the mail's own tick is not run in a scratch hub.
async fn until(rig: &ChannelRig, id: &str, done: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..600 {
        crate::mail::run_once(&rig.hub).await;
        let v = ok(rig, "channel_get", json!({"id": id})).await;
        if done(&v) {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!(
        "never: {:#}",
        ok(rig, "channel_get", json!({"id": id})).await
    );
}

fn said(v: &Value) -> Vec<(String, String)> {
    v["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            let text = l["note"]
                .as_str()
                .or(l["text"].as_str())
                .unwrap_or_default();
            (l["who"].as_str().unwrap().into(), text.into())
        })
        .collect()
}

async fn channel(rig: &ChannelRig, agents: &[&str]) -> (String, Vec<String>) {
    let mut items = Vec::new();
    for agent in agents {
        items.push(format!("chat:{}", rig.open(agent).await));
    }
    let v = ok(
        rig,
        "channel_create",
        json!({"project": rig.work(), "name": "Release", "members": items}),
    )
    .await;
    (v["id"].as_str().unwrap().into(), items)
}

fn quiet(v: &Value) -> bool {
    v["waiting"] == 0
}

#[tokio::test(flavor = "multi_thread")]
async fn all_answer_then_only_the_named_one_and_a_restart_loses_nothing() {
    let rig = ChannelRig::new();
    rig.reply("claude", "from claude");
    rig.reply("omp", "from omp");
    let (id, items) = channel(&rig, &["claude", "omp"]).await;
    let v = ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": "who is here?"}),
    )
    .await;
    assert_eq!(
        v["to"].as_array().unwrap().len(),
        2,
        "nobody named, nobody before: all"
    );
    // The same send said twice is said once.
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": "who is here?"}),
    )
    .await;
    let v = until(&rig, &id, quiet).await;
    let mut got = said(&v);
    got.sort();
    let mut want = vec![
        ("person".to_string(), "who is here?".to_string()),
        (items[0].clone(), "from claude".to_string()),
        (items[1].clone(), "from omp".to_string()),
    ];
    want.sort();
    assert_eq!(got, want);

    // A new daemon over the same folder, in the middle of nothing said being lost.
    let omp = v["members"][1]["handle"].as_str().unwrap().to_string();
    let text = format!("@{omp} only you");
    let v = ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m2", "text": text}),
    )
    .await;
    assert_eq!(v["to"], json!([items[1]]));
    // Gone before the message left: the daemon that comes back delivers it.
    let rig = rig.restart();
    let v = until(&rig, &id, quiet).await;
    assert_eq!(v["lines"].as_array().unwrap().len(), 5, "{v:#}");
    assert_eq!(said(&v)[4], (items[1].clone(), "from omp".into()));
    // The next one without a name goes to who was addressed last.
    let v = ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m3", "text": "again"}),
    )
    .await;
    assert_eq!(v["to"], json!([items[1]]));
    until(&rig, &id, quiet).await;
    // Claude, not addressed, was told nothing since; omp was told what claude said, marked as claude's.
    let told = rig.told("omp");
    assert!(
        told.contains("Your person:") && told.contains("> from claude"),
        "{told}"
    );
    assert!(!rig.told("claude").contains("only you"));
}

/// The rule of every message between agents holds in a channel too.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_asks_first_cannot_wake_one_that_does_not() {
    let rig = ChannelRig::new();
    rig.reply("claude", "@omp do it");
    rig.reply("omp", "done");
    let (id, _) = channel(&rig, &["claude", "omp"]).await;
    let text = "@Claude-Code go";
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": text}),
    )
    .await;
    let v = until(&rig, &id, |v| v["waiting"] == 0).await;
    let last = v["lines"].as_array().unwrap().last().unwrap();
    assert_eq!(
        (&last["note"], &last["why"]),
        (&json!("not_delivered"), &json!("more_power"))
    );
    assert_eq!(rig.told("omp"), "");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_a_restart_cut_is_said_and_the_next_message_goes_on() {
    let rig = ChannelRig::new();
    rig.hang("omp");
    let (id, _) = channel(&rig, &["omp"]).await;
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": "go"}),
    )
    .await;
    until(&rig, &id, |v| v["members"][0]["state"] == "working").await;
    let rig = rig.restart();
    let v = until(&rig, &id, quiet).await;
    assert_eq!(said(&v).last().unwrap().1, "failed", "{v:#}");
    rig.reply("omp", "back");
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m2", "text": "again"}),
    )
    .await;
    let v = until(&rig, &id, |v| quiet(v) && said(v).len() > 3).await;
    assert_eq!(said(&v).last().unwrap().1, "back", "{v:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_that_is_gone_or_stopped_is_said_in_the_thread() {
    let rig = ChannelRig::new();
    rig.reply("claude", "here");
    rig.hang("omp");
    let (id, items) = channel(&rig, &["claude", "omp"]).await;
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": "go"}),
    )
    .await;
    let v = until(&rig, &id, |v| {
        v["members"][1]["state"] == "working" && said(v).iter().any(|(_, t)| t == "here")
    })
    .await;
    assert_eq!(v["waiting"], 1);
    let v = ok(&rig, "channel_stop", json!({"id": id, "member": items[1]})).await;
    assert_eq!(v["waiting"], 0);
    let v = until(&rig, &id, quiet).await;
    assert_eq!(
        said(&v).last().unwrap(),
        &(String::from("atlas"), String::from("stopped"))
    );

    rig.end(&items[0]);
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m2", "text": "@Claude-Code still?"}),
    )
    .await;
    let v = until(&rig, &id, quiet).await;
    assert_eq!(v["members"][0]["state"], "ended");
    assert_eq!(said(&v).last().unwrap().1, "not_delivered", "{v:#}");
}

/// What the agent of the chat `item` does, as itself.
fn as_agent(rig: &ChannelRig, item: &str, cmd: &str, args: Value) -> Result<Value, String> {
    let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
    let agent = crate::mail::Agent {
        key: item.into(),
        pty: None,
    };
    handle_as(&rig.hub, By::Agent(agent), cmd).map_err(String::from)
}

async fn chats(rig: &ChannelRig, agents: &[&str]) -> Vec<String> {
    let mut items = Vec::new();
    for agent in agents {
        items.push(format!("chat:{}", rig.open(agent).await));
    }
    items
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_makes_a_channel_and_the_members_talk_alone() {
    let rig = ChannelRig::new();
    rig.reply("claude", "done");
    rig.reply("omp", "@Claude-Code-2 your turn");
    let items = chats(&rig, &["claude", "claude", "omp"]).await;
    items.iter().for_each(|i| rig.bypass(i));
    let made = as_agent(
        &rig,
        &items[0],
        "channel_create",
        json!({"project": rig.work(), "name": "Settle", "members": [items[1], items[2]]}),
    )
    .unwrap();
    assert_eq!(made["by"], items[0].as_str(), "{made}");
    assert_eq!(made["members"][0]["item"], items[0].as_str(), "{made}");
    let id = made["id"].as_str().unwrap().to_string();
    // Naming nobody only posts.
    let sent = as_agent(
        &rig,
        &items[0],
        "channel_send",
        json!({"id": id, "client_id": "1", "text": "hello"}),
    )
    .unwrap();
    assert_eq!(sent["woke"], json!([]), "{sent}");
    assert!(
        sent["next"].as_str().unwrap().contains("Nobody was woken"),
        "{sent}"
    );
    let sent = as_agent(
        &rig,
        &items[0],
        "channel_send",
        json!({"id": id, "client_id": "2", "text": "@omp start"}),
    )
    .unwrap();
    assert_eq!(sent["woke"], json!(["omp"]), "{sent}");
    let v = until(&rig, &id, |v| {
        quiet(v) && said(v).iter().any(|(w, _)| w == &items[1])
    })
    .await;
    assert!(said(&v).iter().any(|(w, _)| w == &items[2]), "{v:#}");
    assert!(rig.told("omp").contains("cannot approve or allow anything"));
    // An agent's own channel, and nobody else's, is what it may change.
    let err = as_agent(&rig, &items[1], "channel_delete", json!({"id": id})).unwrap_err();
    assert!(err.contains("only your person"), "{err}");
    let left = as_agent(&rig, &items[1], "channel_leave", json!({"id": id})).unwrap();
    assert_eq!(left["left"], true);
    let v = ok(&rig, "channel_get", json!({"id": id})).await;
    assert_eq!(v["members"].as_array().unwrap().len(), 2, "{v:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_that_is_no_member_is_told_of_no_channel() {
    let rig = ChannelRig::new();
    let (id, _) = channel(&rig, &["claude"]).await;
    let other = chats(&rig, &["omp"]).await.remove(0);
    let listed = as_agent(&rig, &other, "channel_list", json!({})).unwrap();
    assert_eq!(listed["channels"], json!([]), "{listed}");
    let unknown = as_agent(&rig, &other, "channel_get", json!({"id": "ffffffffffff"})).unwrap_err();
    for (cmd, args) in [
        ("channel_get", json!({"id": id})),
        (
            "channel_send",
            json!({"id": id, "client_id": "1", "text": "hi"}),
        ),
        ("channel_leave", json!({"id": id})),
        ("channel_delete", json!({"id": id})),
    ] {
        let err = as_agent(&rig, &other, cmd, args).unwrap_err();
        assert_eq!(err.replace(&id, "ffffffffffff"), unknown, "{cmd}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_puts_in_a_channel_only_those_it_may_write_to() {
    let rig = ChannelRig::new();
    let items = chats(&rig, &["claude", "claude", "omp"]).await;
    rig.bypass(&items[2]);
    let create = |members: Value| {
        as_agent(
            &rig,
            &items[0],
            "channel_create",
            json!({"project": rig.work(), "name": "c", "members": members}),
        )
    };
    let err = create(json!([items[2]])).unwrap_err();
    assert!(err.contains("may do more"), "{err}");
    let id = create(json!([items[1]])).unwrap()["id"].clone();
    let add =
        |by: &str, who: &str| as_agent(&rig, by, "channel_update", json!({"id": id, "add": [who]}));
    let err = add(&items[0], &items[2]).unwrap_err();
    assert!(err.contains("may do more"), "{err}");
    // Only the one that made it adds.
    let err = add(&items[1], &items[0]).unwrap_err();
    assert!(err.contains("a channel it made"), "{err}");
    for _ in 1..5 {
        create(json!([items[1]])).unwrap();
    }
    let err = create(json!([items[1]])).unwrap_err();
    assert!(err.contains("at most"), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_stops_agents_talking_stops_the_channel_too() {
    let rig = ChannelRig::new();
    let (id, items) = channel(&rig, &["claude", "omp"]).await;
    crate::mail::handle(
        &rig.hub,
        serde_json::from_value(json!({"cmd": "mail_quiet", "args": {"on": true}})).unwrap(),
        0,
    )
    .await
    .unwrap();
    let err = as_agent(
        &rig,
        &items[0],
        "channel_send",
        json!({"id": id, "client_id": "1", "text": "@omp hi"}),
    )
    .unwrap_err();
    assert!(err.contains("turned it off"), "{err}");
}

// A member that posts with the command and then ends its turn with the same words says them once.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_chat_posted_in_its_turn_is_not_posted_again_as_its_answer() {
    let rig = ChannelRig::new();
    rig.reply("claude", "all  done");
    let (id, items) = channel(&rig, &["claude"]).await;
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": "go"}),
    )
    .await;
    as_agent(
        &rig,
        &items[0],
        "channel_send",
        json!({"id": id, "client_id": "1", "text": "all done"}),
    )
    .unwrap();
    let v = until(&rig, &id, quiet).await;
    assert_eq!(
        said(&v),
        [
            ("person".to_string(), "go".to_string()),
            (items[0].clone(), "all done".to_string()),
        ],
        "{v:#}"
    );
}
