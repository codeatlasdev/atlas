//! A cron saved under croner 2 that croner 4 refuses (#540): a server upgraded across that change has
//! automations on disk it never wrote with this parser. They must load, show up as invalid, never fire, leave
//! the others alone, and stay on disk as the user saved them; the `?` spellings croner 2 read as `*` keep
//! running as the schedule they always were. The routines among them are schedule triggers since #690 (migrated
//! when hostd starts): the same crons, the same ids, one list.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin};
use crate::HostClient;
use crate::crew::store::{CrewStore, Routine, Trigger, TriggerKind};

/// A cron croner 2 read as `5` in the minute field; croner 4 refuses the sign.
const PLUS: &str = "+5 * * * *";
/// `?` in the minute field and `?/2` in the hour field: `*` and `*/2` to croner 2, an error to croner 4 as is.
const QUESTION: &str = "? ?/2 * * *";
/// `?` in the minute field, on the first of January only.
const TRIGGER_QUESTION: &str = "? 3 1 1 *";

async fn stop(client: HostClient) {
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(Duration::from_millis(600)).await;
}

fn routine(id: &str, cron: &str) -> Routine {
    Routine {
        id: id.into(),
        cron: cron.into(),
        prompt: format!("run {id}"),
        enabled: true,
        last_run: None,
    }
}

fn trigger(id: &str, cron: &str) -> Trigger {
    Trigger {
        id: id.into(),
        kind: TriggerKind::Schedule { cron: cron.into() },
        enabled: true,
        prompt: format!("run {id}"),
        last_fired: None,
        tz: None,
        next_fire: None,
        gate: Default::default(),
    }
}

async fn crewmate_json(client: &HostClient, id: &str) -> Value {
    let v = client.call("crewmate_list", json!({})).await.unwrap();
    v["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .cloned()
        .expect("the crewmate is listed")
}

fn by_id<'a>(list: &'a Value, id: &str) -> &'a Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .unwrap()
}

/// `(id, cron)` of every trigger, as the store has them; the routines are among them once hostd has started.
fn stored_crons(dir: &Path, id: &str) -> Vec<(String, String)> {
    let c = CrewStore::new(dir).load_crewmate(id).unwrap();
    assert!(
        c.routines.is_empty(),
        "routines are migrated: {:?}",
        c.routines
    );
    c.triggers
        .iter()
        .map(|t| match &t.kind {
            TriggerKind::Schedule { cron } => (t.id.clone(), cron.clone()),
            _ => unreachable!(),
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn automations_an_older_parser_accepted_load_list_and_run_without_hurting_the_others() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));

    // A crewmate as the previous build left it: good, `?`, and refused crons, as routines and as triggers.
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "OldCrons").await;
    stop(client).await;
    let store = CrewStore::new(&dir);
    let mut crewmate = store.load_crewmate(&id).unwrap();
    crewmate.routines = vec![
        routine("r-ok", "0 * * * *"),
        routine("r-question", QUESTION),
        routine("r-plus", PLUS),
    ];
    crewmate.triggers = vec![
        trigger("t-ok", "0 9 * * *"),
        trigger("t-question", TRIGGER_QUESTION),
        trigger("t-plus", PLUS),
    ];
    // Not due at start: the routines' `last_run` is what the test waits for, and a trigger firing in the same
    // tick would race the scheduler's saves of it.
    for t in &mut crewmate.triggers {
        t.last_fired = Some(crate::crew::now_s());
    }
    store.save_crewmate(&crewmate).unwrap();
    // What is on disk before hostd starts: the triggers, then the routines it will move among them.
    let before: Vec<(String, String)> = crewmate
        .triggers
        .iter()
        .map(|t| match &t.kind {
            TriggerKind::Schedule { cron } => (t.id.clone(), cron.clone()),
            _ => unreachable!(),
        })
        .chain(
            crewmate
                .routines
                .iter()
                .map(|r| (r.id.clone(), r.cron.clone())),
        )
        .collect();

    // hostd starts, migrates the routines, lists all six, and marks only the refused ones, with the parser's words.
    let client = daemon(&dir).await;
    assert_eq!(stored_crons(&dir, &id), before, "migrated as saved");
    assert_eq!(
        before.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(),
        [
            "t-ok",
            "t-question",
            "t-plus",
            "r-ok",
            "r-question",
            "r-plus"
        ],
        "the routines follow the triggers, in their order"
    );
    let c = crewmate_json(&client, &id).await;
    assert_eq!(c["routines"], json!([]), "nothing is left to list");
    assert_eq!(c["triggers"].as_array().unwrap().len(), 6);
    for (ok, question, plus) in [
        ("t-ok", "t-question", "t-plus"),
        ("r-ok", "r-question", "r-plus"),
    ] {
        let list = &c["triggers"];
        assert!(by_id(list, ok).get("invalid").is_none());
        assert!(by_id(list, question).get("invalid").is_none(), "{question}");
        let why = by_id(list, plus)["invalid"].as_str().expect(plus);
        assert!(why.starts_with("invalid cron '+5 * * * *': "), "{why}");
        assert!(by_id(list, plus)["next_fire"].is_null());
        for t in [ok, question] {
            assert!(by_id(list, t)["next_fire"].is_u64(), "{t} has a next fire");
        }
    }

    // The reply is the fixture of the phone's parser (`apps/mobile/test/crewmate_list_invalid_cron_test.dart`).
    // Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host automations_an_older_parser_accepted
    let mut fix = c.clone();
    fix["id"] = json!("crewmate-oldcrons");
    // The routines that fired at start queued tasks and the fake agent is running one: not part of the contract.
    let fields = fix.as_object_mut().unwrap();
    fields.remove("last");
    fields.remove("running_task");
    fix["state"] = json!("idle");
    fix["queued"] = json!(0);
    for t in fix["triggers"].as_array_mut().unwrap() {
        t.as_object_mut().unwrap().remove("last_fired");
        if t["next_fire"].is_u64() {
            t["next_fire"] = json!(1_700_100_000u64);
        }
    }
    let fixture = json!({ "crewmates": [fix], "paused": false });
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/mobile/test/fixtures/crewmate_list_invalid_cron.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&fixture).unwrap() + "\n",
        )
        .unwrap();
    }
    let stored: Value = serde_json::from_str(&std::fs::read_to_string(&path).expect(
        "fixture missing: UPDATE_FIXTURES=1 cargo test -p atlas-host automations_an_older_parser_accepted",
    ))
    .unwrap();
    assert_eq!(
        stored, fixture,
        "the fixture of apps/mobile is stale: regenerate it"
    );

    // The scheduler ran at start: the parsable routines, never run, fired (`last_fired` set), the refused one never
    // does. The triggers were saved as just run, so they are not due.
    let mut fired = Vec::new();
    for _ in 0..600 {
        fired = CrewStore::new(&dir).load_crewmate(&id).unwrap().triggers;
        if fired
            .iter()
            .filter(|t| t.id.starts_with("r-") && t.last_fired.is_some())
            .count()
            >= 2
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let ran = |name: &str| {
        fired
            .iter()
            .find(|t| t.id == name)
            .unwrap()
            .last_fired
            .is_some()
    };
    assert!(
        ran("r-ok") && ran("r-question"),
        "the others run: {fired:?}"
    );
    assert!(!ran("r-plus"), "a refused cron never fires");

    // Editing the others goes through with the refused ones echoed back unchanged; changing a refused one is
    // validated like any new cron, and fixing it works.
    let routines = |plus: &str, ok_enabled: bool| {
        json!([
            {"id": "r-ok", "cron": "0 * * * *", "prompt": "run r-ok", "enabled": ok_enabled},
            {"id": "r-question", "cron": QUESTION, "prompt": "run r-question", "enabled": true},
            {"id": "r-plus", "cron": plus, "prompt": "run r-plus", "enabled": true},
        ])
    };
    // The whole list: `crewmate_triggers_set` replaces it, and the routines are in it.
    let triggers = |plus: &str, ok_enabled: bool| {
        json!([
            {"id": "t-ok", "kind": {"type": "schedule", "cron": "0 9 * * *"}, "enabled": ok_enabled, "prompt": "run t-ok"},
            {"id": "t-question", "kind": {"type": "schedule", "cron": TRIGGER_QUESTION}, "enabled": true, "prompt": "run t-question"},
            {"id": "t-plus", "kind": {"type": "schedule", "cron": plus}, "enabled": true, "prompt": "run t-plus"},
            {"id": "r-ok", "kind": {"type": "schedule", "cron": "0 * * * *"}, "enabled": ok_enabled, "prompt": "run r-ok"},
            {"id": "r-question", "kind": {"type": "schedule", "cron": QUESTION}, "enabled": true, "prompt": "run r-question"},
            {"id": "r-plus", "kind": {"type": "schedule", "cron": plus}, "enabled": true, "prompt": "run r-plus"},
        ])
    };
    client
        .call(
            "crewmate_routine_set",
            json!({"id": id, "routines": routines(PLUS, false)}),
        )
        .await
        .expect("a refused routine does not block editing the others");
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": triggers(PLUS, false)}),
        )
        .await
        .expect("a refused trigger does not block editing the others");
    assert_eq!(stored_crons(&dir, &id), before, "every cron stays as saved");

    let e = client
        .call(
            "crewmate_routine_set",
            json!({"id": id, "routines": routines("+6 * * * *", true)}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("invalid cron '+6 * * * *'"), "{e}");
    let e = client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": triggers("+6 * * * *", true)}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("invalid cron '+6 * * * *'"), "{e}");
    assert_eq!(
        stored_crons(&dir, &id),
        before,
        "a refused edit changes nothing"
    );

    client
        .call(
            "crewmate_routine_set",
            json!({"id": id, "routines": routines("5 * * * *", true)}),
        )
        .await
        .unwrap();
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": triggers("5 * * * *", true)}),
        )
        .await
        .unwrap();
    let c = crewmate_json(&client, &id).await;
    for fixed in ["r-plus", "t-plus"] {
        assert!(by_id(&c["triggers"], fixed).get("invalid").is_none());
        assert!(by_id(&c["triggers"], fixed)["next_fire"].is_u64());
    }
    client.call("shutdown", json!({})).await.ok();
}
