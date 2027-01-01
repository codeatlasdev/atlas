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

#[tokio::test(flavor = "multi_thread")]
async fn agents_that_name_each_other_stop_at_the_limit_and_the_thread_says_so() {
    let rig = ChannelRig::new();
    // Each answer names both: the author is never woken by its own words.
    rig.reply("claude", "@Claude-Code @Claude-Code-2 your turn");
    let (id, items) = channel(&rig, &["claude", "claude"]).await;
    let v = ok(&rig, "channel_get", json!({"id": id})).await;
    assert_eq!(v["members"][1]["handle"], "Claude-Code-2");
    let text = "@Claude-Code start";
    ok(
        &rig,
        "channel_send",
        json!({"id": id, "client_id": "m1", "text": text}),
    )
    .await;
    let v = until(&rig, &id, |v| {
        v["waiting"] == 0 && said(v).iter().any(|(_, t)| t == "wake_limit")
    })
    .await;
    let answers = said(&v)
        .iter()
        .filter(|(who, _)| items.contains(who))
        .count();
    // The one the person addressed, then one per wake.
    assert_eq!(answers, 1 + usize::from(WAKES_MAX), "{v:#}");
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
