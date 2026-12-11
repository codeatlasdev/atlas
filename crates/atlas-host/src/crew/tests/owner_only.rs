//! A crewmate's own `atlas` (a connection that names itself `crewmate:<id>`, from `ATLAS_CREWMATE_ID`) gets the same
//! refusal from every command that changes what a crewmate may do, not only from `crewmate_set_approval` (#1073):
//! create, a mode / engine / agent / project in update, triggers (and the old routines), secrets. The file of the
//! crewmate is byte for byte what it was; the owner's connection still can; and what a crewmate does to itself
//! (its name, its memory) stays.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::permissions::{Rig, code_of, rig};
use crate::HostClient;

const FORBIDDEN: &str = "crew.approval.forbidden";

async fn own_connection(r: &Rig) -> HostClient {
    // An atlas process inside the crewmate's agent names itself `crewmate:<id>` (HostClient, from its env).
    HostClient::connect_dir(&r.dir, &format!("crewmate:{}", r.id))
        .await
        .unwrap()
}

fn file_of(r: &Rig) -> PathBuf {
    r.dir.join("crew").join(&r.id).join("crewmate.json")
}

fn ids(list: &Value) -> Vec<String> {
    let mut v: Vec<String> = list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_connection_creates_no_crewmate_and_the_owner_does() {
    let r = rig("claude", "ask").await;
    let own = own_connection(&r).await;
    let before = r.client.call("crewmate_list", json!({})).await.unwrap();
    let e = own
        .call(
            "crewmate_create",
            json!({"name": "Spawn", "role": "r", "agent": "claude", "mode": "bypass",
                   "project": {"kind": "path", "path": r.work}}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), FORBIDDEN, "{e:#}");
    let after = r.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(ids(&before), ids(&after), "no crewmate was made");

    let made = r
        .client
        .call(
            "crewmate_create",
            json!({"name": "Owned", "role": "r", "agent": "claude", "mode": "ask"}),
        )
        .await
        .unwrap();
    assert_eq!(made["name"], "Owned");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_connection_changes_none_of_what_widens_its_authority_in_an_update() {
    let r = rig("claude", "ask").await;
    let own = own_connection(&r).await;
    let file = file_of(&r);
    let before = std::fs::read(&file).unwrap();
    for (what, patch) in [
        ("approval", json!({"approval": "bypass"})),
        ("engine", json!({"engine": {"kind": "codex"}})),
        ("agent", json!({"agent": "codex"})),
        (
            "project",
            json!({"project": {"kind": "path", "path": r.work}}),
        ),
    ] {
        let mut args = json!({"id": r.id});
        args.as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        let e = own.call("crewmate_update", args).await.unwrap_err();
        assert_eq!(code_of(&e), FORBIDDEN, "{what}: {e:#}");
        assert_eq!(std::fs::read(&file).unwrap(), before, "{what} changed it");
    }
    assert_eq!(r.listed().await["mode"], "ask");
    assert!(r.audit("approval_mode_changed").await.is_empty());

    // The same fields from the owner.
    let v = r
        .client
        .call("crewmate_update", json!({"id": r.id, "approval": "edits"}))
        .await
        .unwrap();
    assert_eq!(v["mode"], "edits");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_connection_still_edits_what_is_only_its_own_look_and_words() {
    let r = rig("claude", "ask").await;
    let own = own_connection(&r).await;
    let v = own
        .call(
            "crewmate_update",
            json!({"id": r.id, "name": "Pat2", "spoken_replies": true}),
        )
        .await
        .unwrap();
    assert_eq!(v["name"], "Pat2");
    own.call("crewmate_memory_set", json!({"id": r.id, "text": "note"}))
        .await
        .unwrap();
    assert_eq!(r.listed().await["mode"], "ask");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_connection_adds_no_trigger_and_the_owner_does() {
    let r = rig("claude", "ask").await;
    let own = own_connection(&r).await;
    let file = file_of(&r);
    let before = std::fs::read(&file).unwrap();
    let trigger = json!({"id": "t1", "kind": {"type": "schedule", "cron": "* * * * *"},
                         "enabled": true, "prompt": "hello"});
    let e = own
        .call(
            "crewmate_triggers_set",
            json!({"id": r.id, "triggers": [trigger.clone()]}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), FORBIDDEN, "{e:#}");
    // The legacy command adds the same schedule trigger.
    let e = own
        .call(
            "crewmate_routine_set",
            json!({"id": r.id, "routines": [{"id": "r1", "cron": "* * * * *", "prompt": "hello",
                                              "enabled": true, "last_run": null}]}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), FORBIDDEN, "{e:#}");
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert!(r.audit("config_changed").await.is_empty());

    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": r.id, "triggers": [trigger]}),
        )
        .await
        .unwrap();
    assert_ne!(std::fs::read(&file).unwrap(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_connection_sets_no_secret_and_the_owner_does() {
    let r = rig("claude", "ask").await;
    let own = own_connection(&r).await;
    // A secret set without a mode is a lease (R8): the vault holds it; `secrets.json` is only for `env` ones.
    let secrets = r.dir.join("crew").join(&r.id).join("vault.json");
    let e = own
        .call(
            "crewmate_secret_set",
            json!({"id": r.id, "key": "GH_TOKEN", "value": "x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), FORBIDDEN, "{e:#}");
    assert!(!secrets.exists());
    r.client
        .call(
            "crewmate_secret_set",
            json!({"id": r.id, "key": "GH_TOKEN", "value": "x"}),
        )
        .await
        .unwrap();
    assert!(secrets.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn every_owner_only_command_refuses_a_crewmate_with_the_same_code() {
    let r = rig("claude", "ask").await;
    let own = own_connection(&r).await;
    let id = &r.id;
    let settings = r.client.call("crew_settings_get", json!({})).await.unwrap();
    for (cmd, args) in [
        ("crewmate_set_approval", json!({"id": id, "mode": "bypass"})),
        ("crewmate_limits_set", json!({"id": id, "concurrency": 2})),
        ("crew_settings_set", json!({"allow_bypass": true})),
        ("crewmate_pause", json!({"id": id})),
        ("crewmate_budget_raise", json!({"id": id})),
        ("crew_policy_get", json!({})),
    ] {
        let e = own.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&e), FORBIDDEN, "{cmd}: {e:#}");
    }
    assert_eq!(
        r.client.call("crew_settings_get", json!({})).await.unwrap(),
        settings,
        "the crew's settings did not move"
    );
}
