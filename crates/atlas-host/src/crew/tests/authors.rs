//! Who wrote a message and who answered a card (#1316), through a real hostd: a task names its author, the choice a person made
//! names who made it and from where, a question names who answered it, and a server with no member records none of it.

use serde_json::{Value, json};

use super::answers::{Engine, choosing_omp};
use super::fixture::{daemon, hub_of, wait_task_state};
use super::members::{connection_of, member, pair_device, run};
use crate::crew::store::CrewStore;

// Ana writes the task, Vi (on a desktop paired over iroh) picks the option: the task says Ana wrote it and that Vi answered, from
// a desktop; the answer survives the runner writing its own copy of the task; a one-person server records none of it (`members::a_server_with_no_members_is_as_it_was`).
#[tokio::test(flavor = "multi_thread")]
async fn a_task_names_its_author_and_a_choice_names_who_made_it_and_from_where() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = choosing_omp(tmp.path());
    let _engine = Engine::omp(&bin).await;
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto", "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let ana = member(&client, &hub, "Ana", "operator", None, "node-a").await;
    let vi = member(&client, &hub, "Vi", "operator", None, "node-v").await;
    // Vi is on an Atlas Desktop paired over iroh, Ana on a phone.
    let code = hub.mobile.pair_start().unwrap()["code"]
        .as_str()
        .unwrap()
        .to_string();
    hub.mobile
        .pair("node-vd", &code, "Vi's Mac", Some("desktop"))
        .unwrap();
    client
        .call("member_assign", json!({"id": vi, "node_id": "node-vd"}))
        .await
        .unwrap();
    let (ca, cb) = (
        connection_of(&hub, "node-a"),
        connection_of(&hub, "node-vd"),
    );

    let sent = run(
        &hub,
        ca,
        "crewmate_task",
        json!({"id": id, "prompt": "pick", "source": "phone"}),
    )
    .await
    .unwrap();
    assert_eq!(
        sent["task"]["author"],
        json!({"kind": "member", "id": ana, "name": "Ana"}),
        "{sent}"
    );
    let task = sent["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    let waiting = hub.crew.store.task(&id, &task).unwrap();
    assert!(waiting.answer_by.is_none(), "nobody answered yet");

    // Needs you says whose the card is and who asked for the work: Ana made the task, so the card is hers.
    let attention = client.call("crew_attention", json!({})).await.unwrap();
    let entry = &attention["entries"][0];
    assert_eq!(entry["for"], ana.as_str(), "{attention}");
    assert_eq!(entry["asked_by"]["name"], "Ana", "{attention}");
    let mut fixture = attention.clone();
    let text = fixture
        .to_string()
        .replace(&ana, "m-aaaaaaaa")
        .replace(&id, "crewmate-1")
        .replace(&task, "t1");
    fixture = serde_json::from_str(&text).unwrap();
    for e in fixture["entries"].as_array_mut().unwrap() {
        e["since"] = json!(1_772_452_800u64);
        e["age_s"] = json!(60);
    }
    super::contract::check("crew_attention_people.json", &fixture);

    run(
        &hub,
        cb,
        "crewmate_action_answer",
        json!({"id": id, "task": task, "value": "A"}),
    )
    .await
    .unwrap();
    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["author"]["id"], ana, "{done}");
    assert_eq!(done["answer"], "A", "{done}");
    assert_eq!(done["answer_by"]["member"], vi, "{done}");
    assert_eq!(done["answer_by"]["name"], "Vi", "{done}");
    assert_eq!(done["answer_by"]["device"], "desktop", "{done}");
    assert!(done["answer_by"]["at"].as_u64().unwrap() > 0, "{done}");

    // A later copy of the task from the runner, which never knew who answered, takes neither the author nor the answerer back.
    let store = CrewStore::new(&dir);
    let mut stale = store.task(&id, &task).unwrap();
    stale.author = None;
    stale.answer_by = None;
    store.append_task(&id, &stale).unwrap();
    let kept = store.task(&id, &task).unwrap();
    assert_eq!(kept.author.unwrap().id, ana);
    assert_eq!(kept.answer_by.unwrap().member, vi);

    // What the desktop and the phone read: the task as hostd writes it, with the clock and the ids of this run pinned.
    let mut fixture = done.clone();
    pin(
        &mut fixture,
        &[
            (&ana, "m-aaaaaaaa"),
            (&vi, "m-bbbbbbbb"),
            (&id, "crewmate-1"),
            (&task, "t1"),
        ],
    );
    super::contract::check("crewmate_task_authors.json", &fixture);
}

// A person outside the crew reads as "Eduardo (via Koatla)" on every client before #1317 fills it in: the task as hostd's own
// serializer writes it for such an author is the fixture the desktop and the phone draw.
#[test]
fn a_task_by_an_end_user_serializes_with_the_app_it_came_through() {
    use crate::crew::author::{Author, AuthorKind};
    let mut task = crate::crew::store::Task::new("agui", "Line 3 is stopped, what do I do?");
    task.id = "t1".into();
    task.ts = 1_772_452_800;
    task.author = Some(Author {
        kind: AuthorKind::EndUser,
        id: "koatla:u-42".into(),
        name: "Eduardo".into(),
        via: Some("Koatla".into()),
    });
    let v = task.to_client();
    assert_eq!(
        v["author"],
        json!({"kind": "end_user", "id": "koatla:u-42", "name": "Eduardo", "via": "Koatla"})
    );
    let back: crate::crew::store::Task = serde_json::from_value(v.clone()).unwrap();
    assert_eq!(back.author, task.author);
    super::contract::check("crewmate_task_end_user.json", &v);
}

/// `task` as a client fixture: random ids named `(id, placeholder)`, and every time and id of the run fixed.
fn pin(task: &mut Value, ids: &[(&str, &str)]) {
    let mut text = task.to_string();
    for (id, to) in ids {
        text = text.replace(id, to);
    }
    *task = serde_json::from_str(&text).unwrap();
    for k in ["ts", "started_at", "finished_at"] {
        if task.get(k).is_some() {
            task[k] = json!(1_772_452_800u64);
        }
    }
    task["id"] = json!("t1");
    task["answer_by"]["at"] = json!(1_772_452_800u64);
    for k in [
        "steps",
        "run",
        "tz",
        "session",
        "waited_s",
        "waiting_since",
        "summary",
        "usage",
        "title",
        "reply_full",
        "result",
    ] {
        task.as_object_mut().unwrap().remove(k);
    }
}

// Where a person answered from is what their device is: a phone, or an Atlas Desktop paired over iroh; the owner's own computer
// is a desktop.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_says_the_device_it_came_from() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let _ana = member(&client, &hub, "Ana", "operator", None, "node-a").await;
    let code = hub.mobile.pair_start().unwrap()["code"]
        .as_str()
        .unwrap()
        .to_string();
    hub.mobile
        .pair("node-d", &code, "Mac", Some("desktop"))
        .unwrap();
    for (origin, device) in [
        ("phone:node-a", Some("phone")),
        ("phone:node-d", Some("desktop")),
        ("desktop", Some("desktop")),
        ("telegram:7", Some("telegram")),
        ("crewmate:c1", None),
    ] {
        assert_eq!(
            crate::crew::author::device_of(&hub, origin),
            device,
            "{origin}"
        );
    }
    let a = crate::crew::routing::answerer(&hub, "phone:node-a", 5);
    assert_eq!(
        (a.name.as_str(), a.device.as_deref()),
        ("Ana", Some("phone"))
    );
    pair_device(&hub, "node-x", "X");
    let owner = crate::crew::routing::answerer(&hub, "desktop", 5);
    assert_eq!(
        (owner.member.as_str(), owner.device.as_deref()),
        ("owner", Some("desktop"))
    );
}
