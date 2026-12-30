//! The first mate (#1259) through a real hostd and a fake Telegram Bot API at its HTTP boundary (the one of `channels`): what
//! names no crewmate goes to the first mate of the server (a message from a chat), or of the group a client names
//! (`crew_send {group}`); with several crewmates and none marked the bot asks with a button per crewmate and queues nothing;
//! archiving, deleting or moving the first mate takes the mark off; only an owner client sets it.

use serde_json::{Value, json};

use super::attachments::wait_for;
use super::channels::{OWNER_CHAT, Rig};
use super::fixture::Hooks;
use super::members::{code, connection_of, member, run};

/// A crewmate called `name` in the work folder of the rig.
async fn mate(r: &Rig, name: &str) -> String {
    r.client
        .call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "claude", "approval": "ask",
                   "workdir": r._tmp.path().join("work")}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn group(r: &Rig, name: &str) -> String {
    r.client
        .call("group_create", json!({"name": name}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn put_in(r: &Rig, crewmate: &str, group: &str) {
    r.client
        .call(
            "crewmate_set_group",
            json!({"id": crewmate, "group": group}),
        )
        .await
        .unwrap();
}

async fn first_mate(r: &Rig, id: Option<&str>) {
    r.client
        .call("crewmate_set_first_mate", json!({"id": id}))
        .await
        .unwrap();
}

async fn tasks_of(r: &Rig, id: &str) -> Vec<Value> {
    r.client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap()["tasks"]
        .as_array()
        .unwrap()
        .clone()
}

/// The ids that `crewmate_list` marks as first mate.
async fn marked(r: &Rig) -> Vec<String> {
    r.client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["first_mate"] == true)
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect()
}

/// The buttons of a message the bot sent: `(label, callback data)`.
fn buttons(call: &super::channels::Call) -> Vec<(String, String)> {
    call.body["reply_markup"]["inline_keyboard"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .flat_map(|r| r.as_array().unwrap().iter())
                .map(|b| {
                    (
                        b["text"].as_str().unwrap().to_string(),
                        b["callback_data"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

fn getfiles(r: &Rig) -> usize {
    r.calls
        .lock()
        .iter()
        .filter(|c| c.method == "getFile")
        .count()
}

// Plain text with no `/task <name>` is a task of the first mate and the reply names it; `/task <name>` still goes to the one
// it names.
#[tokio::test(flavor = "multi_thread")]
async fn a_plain_message_is_a_task_of_the_first_mate_and_the_reply_names_it() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let bruno = mate(&r, "Bruno").await;
    first_mate(&r, Some(&ana)).await;

    r.say_as(OWNER_CHAT, 10, "please look at the build").await;
    let said = r.told(OWNER_CHAT, "Ana has it.").await;
    assert!(
        said.body["text"].as_str().unwrap().contains("queued"),
        "{said:?}"
    );
    let got = tasks_of(&r, &ana).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["prompt"], "please look at the build");
    assert!(tasks_of(&r, &bruno).await.is_empty());
    assert!(tasks_of(&r, &r.id).await.is_empty());

    r.say_as(OWNER_CHAT, 11, "/task Bruno and this one").await;
    r.told(OWNER_CHAT, "Bruno has it.").await;
    assert_eq!(tasks_of(&r, &bruno).await.len(), 1);
    assert_eq!(
        tasks_of(&r, &ana).await.len(),
        1,
        "the first mate took what was named for Bruno"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A photo with no `/task <name>` goes to the first mate too: its caption is the prompt, and without one the usual words.
#[tokio::test(flavor = "multi_thread")]
async fn a_photo_goes_to_the_first_mate() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let _bruno = mate(&r, "Bruno").await;
    first_mate(&r, Some(&ana)).await;

    r.photo(OWNER_CHAT, 20, Some("the header is cut off")).await;
    r.told(OWNER_CHAT, "Ana has it.").await;
    let got = tasks_of(&r, &ana).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["prompt"], "the header is cut off");
    assert_eq!(
        got[0]["attachments"].as_array().unwrap().len(),
        1,
        "{got:?}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// With no first mate and three crewmates the bot asks with a button for each and queues nothing; a tap sends the message to that
// crewmate (the reply names it), the bot offers to make it the first mate, and after that a plain message needs no question.
#[tokio::test(flavor = "multi_thread")]
async fn with_no_first_mate_the_bot_asks_queues_nothing_and_offers_to_make_one() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let bruno = mate(&r, "Bruno").await;

    r.say_as(OWNER_CHAT, 30, "check the flaky test").await;
    let ask = r.told(OWNER_CHAT, "Which crewmate").await;
    let labels: Vec<String> = buttons(&ask).into_iter().map(|b| b.0).collect();
    assert_eq!(
        labels,
        ["Send to Ana", "Send to Bruno", "Send to Pat"],
        "{ask:?}"
    );
    for id in [&ana, &bruno, &r.id] {
        assert!(tasks_of(&r, id).await.is_empty(), "queued before a choice");
    }
    assert!(
        !ask.body["text"].as_str().unwrap().contains("in a group"),
        "the plain question talked of groups: {ask:?}"
    );

    let pick = buttons(&ask).remove(1).1;
    r.tap(OWNER_CHAT, ask.message_id, &pick).await;
    r.edited(OWNER_CHAT, ask.message_id, "Sent to Bruno.").await;
    r.told(OWNER_CHAT, "Bruno has it.").await;
    let got = tasks_of(&r, &bruno).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["prompt"], "check the flaky test");
    assert!(tasks_of(&r, &ana).await.is_empty());

    let offer = r.told(OWNER_CHAT, "Make Bruno the first mate?").await;
    let make = buttons(&offer);
    assert_eq!(make.len(), 1, "{offer:?}");
    assert_eq!(make[0].0, "Make Bruno the first mate");
    assert!(marked(&r).await.is_empty(), "the offer made nobody");
    r.tap(OWNER_CHAT, offer.message_id, &make[0].1).await;
    r.edited(OWNER_CHAT, offer.message_id, "Bruno is the first mate now")
        .await;
    assert_eq!(marked(&r).await, std::slice::from_ref(&bruno));

    r.say_as(OWNER_CHAT, 31, "and the next one").await;
    // The first reply also said "Bruno has it.": the second task is what proves nobody was asked.
    for _ in 0..200 {
        if tasks_of(&r, &bruno).await.len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let both = tasks_of(&r, &bruno).await;
    assert_eq!(both.len(), 2, "{both:?}");
    assert!(
        both.iter().any(|t| t["prompt"] == "and the next one"),
        "{both:?}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A photo waits the same way, and is not fetched until a crewmate is chosen.
#[tokio::test(flavor = "multi_thread")]
async fn a_photo_with_no_first_mate_waits_unfetched_for_a_choice() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let _bruno = mate(&r, "Bruno").await;

    r.photo(OWNER_CHAT, 40, None).await;
    let ask = r.told(OWNER_CHAT, "Which crewmate").await;
    assert_eq!(
        getfiles(&r),
        0,
        "the photo was fetched before anyone had it"
    );
    assert!(tasks_of(&r, &ana).await.is_empty());

    r.tap(OWNER_CHAT, ask.message_id, &buttons(&ask)[0].1).await;
    r.told(OWNER_CHAT, "Ana has it.").await;
    let got = tasks_of(&r, &ana).await;
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0]["prompt"], "Look at the attached image.");
    assert_eq!(got[0]["attachments"].as_array().unwrap().len(), 1);
    assert_eq!(getfiles(&r), 1);
    r.client.call("shutdown", json!({})).await.ok();
}

// A question is answered once: a second tap on it, or a tap after it expired, queues nothing and says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_pick_is_taken_once() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let _bruno = mate(&r, "Bruno").await;
    r.say_as(OWNER_CHAT, 50, "one thing").await;
    let ask = r.told(OWNER_CHAT, "Which crewmate").await;
    let pick = buttons(&ask)[0].1.clone();
    r.tap(OWNER_CHAT, ask.message_id, &pick).await;
    r.told(OWNER_CHAT, "Ana has it.").await;
    r.tap(OWNER_CHAT, ask.message_id, &pick).await;
    r.edited(OWNER_CHAT, ask.message_id, "not waiting any more")
        .await;
    assert_eq!(tasks_of(&r, &ana).await.len(), 1);
    r.client.call("shutdown", json!({})).await.ok();
}

// Choosing a first mate is seen by every client without a restart: the list names it, and `crewmate_updated` goes out for the
// crewmate that lost the mark and the one that got it.
#[tokio::test(flavor = "multi_thread")]
async fn choosing_a_first_mate_is_pushed_and_listed_for_the_phone_too() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = mate(&r, "Ana").await;
    let bruno = mate(&r, "Bruno").await;
    let _vic = member(&r.client, &r.hub, "Vic", "viewer", None, "node-v").await;
    let phone = connection_of(&r.hub, "node-v");
    first_mate(&r, Some(&ana)).await;

    let mut events = r.client.events();
    first_mate(&r, Some(&bruno)).await;
    let mut told = std::collections::BTreeSet::new();
    while told.len() < 2 {
        let ev = tokio::time::timeout(std::time::Duration::from_secs(10), events.recv())
            .await
            .expect("crewmate_updated for both")
            .unwrap();
        if ev["ev"] == "crewmate_updated" {
            told.insert(ev["crewmate_id"].as_str().unwrap().to_string());
        }
    }
    assert_eq!(told, [ana.clone(), bruno.clone()].into());

    let list = run(&r.hub, phone, "crewmate_list", json!({}))
        .await
        .unwrap();
    let firsts: Vec<&Value> = list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["first_mate"] == true)
        .collect();
    assert_eq!(firsts.len(), 1, "{list}");
    assert_eq!(firsts[0]["id"], bruno.as_str());
    r.client.call("shutdown", json!({})).await.ok();
}

// A chat belongs to no group, so when every crewmate is in one no mark can stop the question: the question says so and says what
// stops it (a first mate for the crewmates in no group, or /task <name>); with one crewmate in no group it stays the plain one.
#[tokio::test(flavor = "multi_thread")]
async fn when_every_crewmate_is_in_a_group_the_question_says_how_to_stop_being_asked() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let g = group(&r, "Alpha").await;
    put_in(&r, &ana, &g).await;
    put_in(&r, &r.id, &g).await;

    r.say_as(OWNER_CHAT, 80, "who takes this").await;
    let ask = r.told(OWNER_CHAT, "Which crewmate").await;
    let text = ask.body["text"].as_str().unwrap();
    assert!(
        text.contains("Every crewmate is in a group")
            && text.contains("first mate of the crewmates in no group")
            && text.contains("/task <name>"),
        "{text}"
    );
    assert_eq!(buttons(&ask).len(), 2, "{ask:?}");
    for id in [&ana, &r.id] {
        assert!(tasks_of(&r, id).await.is_empty(), "queued before a choice");
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// One first mate per group and one for the crewmates in no group: a message sent for a group reaches that group's first mate, or
// is asked among that group's crewmates; another group's crewmates are never reached implicitly, and a chat (no group) reaches
// the one of the crewmates in no group.
#[tokio::test(flavor = "multi_thread")]
async fn each_group_has_its_own_first_mate_or_asks() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let (ana, bruno, dan) = (
        mate(&r, "Ana").await,
        mate(&r, "Bruno").await,
        mate(&r, "Dan").await,
    );
    let (g, h) = (group(&r, "Alpha").await, group(&r, "Beta").await);
    put_in(&r, &ana, &g).await;
    put_in(&r, &bruno, &h).await;
    put_in(&r, &dan, &h).await;
    first_mate(&r, Some(&ana)).await;
    // Pat is in no group.
    first_mate(&r, Some(&r.id.clone())).await;
    assert_eq!(
        {
            let mut m = marked(&r).await;
            m.sort();
            m
        },
        {
            let mut m = vec![ana.clone(), r.id.clone()];
            m.sort();
            m
        },
        "a mark per scope, none replaced another"
    );

    let send = |group: Option<&str>| {
        let mut args = json!({"prompt": "look", "source": "desktop"});
        if let Some(g) = group {
            args["group"] = json!(g);
        }
        r.client.call("crew_send", args)
    };
    let to_alpha = send(Some(&g)).await.unwrap();
    assert_eq!(to_alpha["crewmate"]["id"], ana.as_str(), "{to_alpha}");
    assert_eq!(to_alpha["first_mate"], true);

    // Beta has two crewmates and no first mate: it asks, naming Beta's own, never Alpha's.
    let conn = connection_of(&r.hub, "node-any");
    let refused = run(
        &r.hub,
        conn,
        "crew_send",
        json!({"prompt": "look", "source": "mobile", "group": h}),
    )
    .await;
    assert_eq!(code(&refused), "crew.first_mate.ask", "{refused:?}");
    let args = match refused.unwrap_err() {
        atlas_core::progress::Failure::Coded(c) => c.args,
        other => panic!("{other:?}"),
    };
    let names: Vec<&str> = args["choices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Bruno", "Dan"], "{args:?}");
    assert!(tasks_of(&r, &bruno).await.is_empty() && tasks_of(&r, &dan).await.is_empty());

    // Without a group it is the server: the first mate of the crewmates in no group.
    let to_server = send(None).await.unwrap();
    assert_eq!(to_server["crewmate"]["id"], r.id.as_str(), "{to_server}");
    r.say_as(OWNER_CHAT, 60, "from the chat").await;
    r.told(OWNER_CHAT, "Pat has it.").await;
    assert_eq!(
        tasks_of(&r, &ana).await.len(),
        1,
        "the chat reached a group's first mate"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// With one crewmate there is nobody to choose between: it takes the message without being marked, and says so.
#[tokio::test(flavor = "multi_thread")]
async fn the_only_crewmate_takes_what_names_nobody() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    r.say_as(OWNER_CHAT, 70, "hello").await;
    r.told(OWNER_CHAT, "Pat has it.").await;
    assert!(marked(&r).await.is_empty());
    let sent = r
        .client
        .call("crew_send", json!({"prompt": "again", "source": "mobile"}))
        .await
        .unwrap();
    assert_eq!(sent["crewmate"]["name"], "Pat");
    assert_eq!(sent["first_mate"], false, "nobody was marked");
    r.client.call("shutdown", json!({})).await.ok();
}

// A crewmate's own process (`atlas` inside its agent) can neither set nor unset the mark, nor send as the first mate's inbox.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmates_own_process_cannot_set_or_unset_it() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = mate(&r, "Ana").await;
    let bruno = mate(&r, "Bruno").await;
    first_mate(&r, Some(&ana)).await;
    let conn = r.hub.fresh_conn_id();
    r.hub.set_origin(conn, format!("crewmate:{bruno}"));
    for args in [json!({"id": bruno}), json!({"id": null}), json!({})] {
        let refused = run(&r.hub, conn, "crewmate_set_first_mate", args.clone()).await;
        assert_eq!(
            code(&refused),
            "crew.approval.forbidden",
            "{args}: {refused:?}"
        );
    }
    let sent = run(
        &r.hub,
        conn,
        "crew_send",
        json!({"prompt": "x", "source": "desktop"}),
    )
    .await;
    assert!(sent.is_err(), "{sent:?}");
    assert_eq!(marked(&r).await, std::slice::from_ref(&ana));
    assert!(tasks_of(&r, &ana).await.is_empty());
    r.client.call("shutdown", json!({})).await.ok();
}

// Archiving the first mate takes the mark off for good (restoring it does not bring it back), and the bot says so once: in the
// next message that names nobody.
#[tokio::test(flavor = "multi_thread")]
async fn archiving_the_first_mate_clears_the_mark_and_the_bot_says_so_once() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let _bruno = mate(&r, "Bruno").await;
    first_mate(&r, Some(&ana)).await;
    r.client
        .call("crewmate_archive", json!({"id": ana}))
        .await
        .unwrap();
    assert!(marked(&r).await.is_empty());

    r.say_as(OWNER_CHAT, 80, "who has this").await;
    let ask = r.told(OWNER_CHAT, "Ana, the first mate, is archived").await;
    let labels: Vec<String> = buttons(&ask).into_iter().map(|b| b.0).collect();
    assert_eq!(
        labels,
        ["Send to Bruno", "Send to Pat"],
        "an archived crewmate takes no task: {ask:?}"
    );
    r.say_as(OWNER_CHAT, 81, "and this").await;
    let second = wait_for("the second question", || {
        let calls = r.calls.lock();
        let asks: Vec<_> = calls
            .iter()
            .filter(|c| {
                c.method == "sendMessage"
                    && c.body["chat_id"] == OWNER_CHAT
                    && c.body["text"]
                        .as_str()
                        .is_some_and(|t| t.contains("Which crewmate"))
            })
            .cloned()
            .collect();
        (asks.len() == 2).then(|| asks[1].clone())
    })
    .await;
    assert!(
        !second.body["text"].as_str().unwrap().contains("archived"),
        "said twice: {second:?}"
    );

    r.client
        .call("crewmate_resume", json!({"id": ana}))
        .await
        .unwrap();
    assert!(
        marked(&r).await.is_empty(),
        "a restored crewmate is not the first mate again"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// Deleting the first mate, or moving it out of its group, takes the mark off: the next message asks.
#[tokio::test(flavor = "multi_thread")]
async fn deleting_or_moving_the_first_mate_takes_the_mark_off() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let bruno = mate(&r, "Bruno").await;
    first_mate(&r, Some(&ana)).await;
    let g = group(&r, "Alpha").await;
    put_in(&r, &ana, &g).await;
    assert!(
        marked(&r).await.is_empty(),
        "the mark was of the crewmates in no group"
    );

    first_mate(&r, Some(&ana)).await;
    assert_eq!(
        marked(&r).await,
        std::slice::from_ref(&ana),
        "in a group it is the group's first mate"
    );
    r.client
        .call("crewmate_set_group", json!({"id": ana, "group": null}))
        .await
        .unwrap();
    assert!(
        marked(&r).await.is_empty(),
        "moved out of the group that marked it"
    );

    first_mate(&r, Some(&bruno)).await;
    r.client
        .call("crewmate_delete", json!({"id": bruno}))
        .await
        .unwrap();
    assert!(marked(&r).await.is_empty());
    r.say_as(OWNER_CHAT, 90, "hello?").await;
    r.told(OWNER_CHAT, "Which crewmate").await;
    r.client.call("shutdown", json!({})).await.ok();
}

// Roles: an operator may send work (a plain message from their chat is theirs) but not choose the first mate, and the offer to
// make one is not made to them; a viewer's chat is refused with the role named and is not asked anything.
#[tokio::test(flavor = "multi_thread")]
async fn roles_decide_who_sends_and_who_chooses() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let _bruno = mate(&r, "Bruno").await;
    let op = r.person("Olga", "operator", "node-o", 11).await;
    let _vic = r.person("Vic", "viewer", "node-v", 13).await;
    let phone = connection_of(&r.hub, "node-o");
    let refused = run(&r.hub, phone, "crewmate_set_first_mate", json!({"id": ana})).await;
    assert_eq!(code(&refused), "crew.member.forbidden", "{refused:?}");
    assert!(marked(&r).await.is_empty());

    // The viewer is told their role and nothing is asked or queued.
    r.say_as(13, 100, "do it").await;
    r.told(13, "viewer").await;
    assert!(
        r.sent_to(13)
            .iter()
            .all(|c| c.body["reply_markup"].is_null()),
        "a viewer was asked to choose"
    );
    assert!(tasks_of(&r, &ana).await.is_empty());

    // The operator is asked, picks, and is not offered to choose the first mate.
    r.say_as(11, 101, "from olga").await;
    let ask = r.told(11, "Which crewmate").await;
    r.tap(11, ask.message_id, &buttons(&ask)[0].1).await;
    r.told(11, "Ana has it.").await;
    let got = tasks_of(&r, &ana).await;
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["creator"]["id"], op.as_str(), "{got:?}");
    assert!(
        r.sent_to(11)
            .iter()
            .all(|c| !c.body["text"].as_str().unwrap_or("").contains("first mate")),
        "an operator was offered the owner's choice"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

/// What the apps read of a `crewmate_list` entry, as the server wrote it: `first_mate` is there for the first mate and absent
/// for the others.
fn entry_of(c: &Value) -> Value {
    let mut e = json!({"name": c["name"], "id": c["id"]});
    if let Some(f) = c.get("first_mate") {
        e["first_mate"] = f.clone();
    }
    e
}

// The shapes the apps read, from the real hostd: the list names the first mate and a send that must ask says who it can
// ask (`testdata/crew/first_mate.json`, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::first_mate`).
#[tokio::test(flavor = "multi_thread")]
async fn the_replies_the_apps_read_for_the_first_mate() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let ana = mate(&r, "Ana").await;
    let bruno = mate(&r, "Bruno").await;
    let conn = connection_of(&r.hub, "node-fx");
    let ask = run(
        &r.hub,
        conn,
        "crew_send",
        json!({"prompt": "look", "source": "mobile"}),
    )
    .await
    .unwrap_err();
    let ask = match ask {
        atlas_core::progress::Failure::Coded(c) => json!({"code": c.code, "args": c.args}),
        other => panic!("{other:?}"),
    };
    let set = r
        .client
        .call("crewmate_set_first_mate", json!({"id": ana}))
        .await
        .unwrap();
    let sent = run(
        &r.hub,
        conn,
        "crew_send",
        json!({"prompt": "look", "source": "mobile"}),
    )
    .await
    .unwrap();
    let list = run(&r.hub, conn, "crewmate_list", json!({})).await.unwrap();
    let mut names: Vec<(String, Value)> = list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap().to_string(), c.clone()))
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    // Ids and clocks are random: the file keeps the keys the apps read, with the crewmates named by their names.
    let strip = |v: &Value, ids: &[(&str, &str)]| -> Value {
        let mut s = v.to_string();
        for (id, name) in ids {
            s = s.replace(id, name);
        }
        serde_json::from_str(&s).unwrap()
    };
    let ids = [
        (ana.as_str(), "<ana>"),
        (bruno.as_str(), "<bruno>"),
        (r.id.as_str(), "<pat>"),
    ];
    let value = json!({
        "crewmate_list": names.iter().map(|(_, c)| strip(&entry_of(c), &ids)).collect::<Vec<_>>(),
        "crewmate_set_first_mate": strip(&set, &ids),
        "crew_send_asks": strip(&json!({"code": ask["code"], "args": ask["args"]}), &ids),
        "crew_send": strip(&json!({
            "crewmate": sent["crewmate"], "first_mate": sent["first_mate"],
            "task": {"state": sent["task"]["state"], "prompt": sent["task"]["prompt"]},
        }), &ids),
    });
    super::contract::check("first_mate.json", &value);
    r.client.call("shutdown", json!({})).await.ok();
}
