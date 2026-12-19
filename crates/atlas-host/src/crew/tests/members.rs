//! Members and roles of a crew server (#1254) through a real hostd: a server with none is as it was, the role table decides every
//! command of a member's device, a removed member is cut off at once, the audit names the member and still verifies, a
//! rail is the owner's, and a task steered by two members credits both.
//!
//! Most requests of a member go in as the gateway hands them over: the command the phone sent, on a connection whose origin
//! is the paired device (`Hub::set_origin`), through `server::answer`. The ones that matter end to end (a role applied to the
//! next request, a device cut off) cross a real paired phone.

use std::sync::Arc;

use serde_json::{Value, json};

use super::answers::{Engine, choosing_omp};
use super::fixture::{create_crewmate, daemon, hub_of, stop_daemon, wait_task_state};
use super::permissions::{code_of, rig};
use crate::HostClient;
use crate::crew::actor::Actor;
use crate::crew::members::{self, Ability, Role};
use crate::crew::store::{CrewStore, Task};
use crate::mobile::Scope;
use crate::protocol::{Failure, HostCmd};
use crate::server::Hub;

/// A paired device of the server `hub`, with every scope (what a pairing gives): the node id stands for the phone.
pub(super) fn pair_device(hub: &Hub, node: &str, name: &str) {
    let code = hub.mobile.pair_start().unwrap()["code"]
        .as_str()
        .unwrap()
        .to_string();
    hub.mobile.pair(node, &code, name, None).unwrap();
}

/// A connection whose origin is the device `node`: what its session registers (`mobile::session`).
pub(super) fn connection_of(hub: &Hub, node: &str) -> u64 {
    let conn = hub.fresh_conn_id();
    hub.set_origin(conn, format!("phone:{node}"));
    conn
}

/// `cmd` as the gateway answers it for connection `conn`.
pub(super) async fn run(
    hub: &Arc<Hub>,
    conn: u64,
    cmd: &str,
    args: Value,
) -> Result<Value, Failure> {
    let cmd: HostCmd = serde_json::from_value(json!({"cmd": cmd, "args": args}))
        .unwrap_or_else(|e| panic!("{cmd}: {e}"));
    crate::server::answer(hub, cmd, conn).await
}

fn refused(r: &Result<Value, Failure>) -> Option<&atlas_core::progress::Coded> {
    match r {
        Err(Failure::Coded(c)) => Some(c),
        _ => None,
    }
}

/// The code of a failure, or `""` for one without (a success has none either).
pub(super) fn code(r: &Result<Value, Failure>) -> &str {
    refused(r).map_or("", |c| c.code)
}

fn github(login: &str, id: u64) -> Value {
    json!({"login": login, "id": id})
}

/// Add a member and give them the device `node`: their id.
pub(super) async fn member(
    client: &HostClient,
    hub: &Hub,
    name: &str,
    role: &str,
    gh: Option<(&str, u64)>,
    node: &str,
) -> String {
    let mut args = json!({"name": name, "role": role});
    if let Some((login, id)) = gh {
        args["github"] = github(login, id);
    }
    let id = client.call("member_add", args).await.unwrap()["member"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    pair_device(hub, node, &format!("{name}'s phone"));
    client
        .call("member_assign", json!({"id": id, "node_id": node}))
        .await
        .unwrap();
    id
}

// A server whose owner never added anyone is the server it was: nothing about people is written, shown or recorded.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_no_members_is_as_it_was() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;

    let info = client.call("info", json!({})).await.unwrap();
    assert!(
        info["caps"]
            .as_array()
            .unwrap()
            .contains(&json!("crew_members")),
        "{info}"
    );
    let list = client.call("member_list", json!({})).await.unwrap();
    assert_eq!(list["active"], false, "{list}");
    assert_eq!(list["members"].as_array().unwrap().len(), 1, "{list}");
    assert_eq!(list["members"][0]["id"], "owner");
    assert_eq!(list["members"][0]["role"], "owner");
    assert!(!dir.join("members").exists(), "reading wrote files");

    // A task, a phone and a card answer, as before: no new key on the task, its audit line or the device.
    let id = create_crewmate(&client, "Solo").await;
    client
        .call("crewmate_pause", json!({"id": id}))
        .await
        .unwrap();
    pair_device(&hub, "node-owner", "iPhone");
    let conn = connection_of(&hub, "node-owner");
    let sent = run(
        &hub,
        conn,
        "crewmate_task",
        json!({"id": id, "prompt": "p", "source": "phone"}),
    )
    .await
    .unwrap();
    assert!(sent["task"].get("creator").is_none(), "{sent}");
    assert!(sent["task"].get("steered_by").is_none(), "{sent}");
    let store = CrewStore::new(&dir);
    let raw = std::fs::read_to_string(store.crewmate_dir(&id).join("tasks.jsonl")).unwrap();
    assert!(
        !raw.contains("creator") && !raw.contains("steered_by"),
        "{raw}"
    );
    let queued = client
        .call("crewmate_audit", json!({"id": id, "kind": "task_queued"}))
        .await
        .unwrap();
    assert!(queued["entries"][0].get("actor").is_none(), "{queued}");
    let devices = std::fs::read_to_string(dir.join("mobile/devices.json")).unwrap();
    assert!(!devices.contains("member"), "{devices}");
    assert!(!dir.join("members").exists());
}

// The table: for every role, each command is allowed or refused by the ability it needs; a refusal names the role, the
// ability and the role that has it, and the owner's own clients are never asked.
#[tokio::test(flavor = "multi_thread")]
async fn the_role_table_decides_every_command_and_the_refusal_names_the_role() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    member(&client, &hub, "Vi", "viewer", None, "node-v").await;
    member(&client, &hub, "Op", "operator", None, "node-o").await;
    let (viewer, operator) = (connection_of(&hub, "node-v"), connection_of(&hub, "node-o"));

    let table: [(&str, Value, Ability); 20] = [
        ("crewmate_list", json!({}), Ability::See),
        ("crew_policy_get", json!({"scope": "crew"}), Ability::See),
        (
            "crewmate_task",
            json!({"id": "x", "prompt": "p", "source": "t"}),
            Ability::Task,
        ),
        (
            "crewmate_cancel",
            json!({"id": "x", "task": "t"}),
            Ability::Task,
        ),
        (
            "crewmate_action_answer",
            json!({"id": "x", "task": "t", "value": "a"}),
            Ability::Answer,
        ),
        (
            "crewmate_set_approval",
            json!({"id": "x", "mode": "ask"}),
            Ability::Mode,
        ),
        (
            "crewmate_set_approval",
            json!({"id": "x", "mode": "edits"}),
            Ability::Mode,
        ),
        (
            "crewmate_set_approval",
            json!({"id": "x", "mode": "bypass"}),
            Ability::Bypass,
        ),
        (
            "crewmate_set_approval",
            json!({"id": "x", "mode": "full"}),
            Ability::Bypass,
        ),
        (
            "crewmate_budget_raise",
            json!({"id": "x"}),
            Ability::Budgets,
        ),
        (
            "crewmate_secret_set",
            json!({"id": "x", "key": "K", "value": "v"}),
            Ability::Secrets,
        ),
        (
            "crew_policy_set",
            json!({"scope": "crew", "rules": []}),
            Ability::Policy,
        ),
        (
            "crew_settings_set",
            json!({"allow_full_bypass": true}),
            Ability::Bypass,
        ),
        (
            "crew_settings_set",
            json!({"max_agents": 2}),
            Ability::Settings,
        ),
        (
            "crewmate_create",
            json!({"name": "n", "role": "r", "agent": "claude"}),
            Ability::Crew,
        ),
        (
            "crewmate_create",
            json!({"name": "n", "role": "r", "agent": "claude", "mode": "bypass"}),
            Ability::Bypass,
        ),
        ("group_create", json!({"name": "g"}), Ability::Crew),
        ("member_list", json!({}), Ability::Members),
        (
            "member_add",
            json!({"name": "Z", "role": "viewer"}),
            Ability::Members,
        ),
        (
            "exec",
            json!({"cwd": "/", "argv": ["true"]}),
            Ability::Computer,
        ),
    ];
    for (cmd, args, ability) in &table {
        for (role, conn) in [(Role::Viewer, viewer), (Role::Operator, operator)] {
            let r = run(&hub, conn, cmd, args.clone()).await;
            if role >= ability.min_role() {
                assert_ne!(code(&r), members::FORBIDDEN, "{role:?} {cmd} {args}: {r:?}");
                continue;
            }
            let c = refused(&r)
                .unwrap_or_else(|| panic!("{role:?} {cmd} {args} was not refused: {r:?}"));
            assert_eq!(c.code, members::FORBIDDEN, "{role:?} {cmd} {args}");
            assert_eq!(c.args["role"], role.name(), "{c:?}");
            assert_eq!(c.args["ability"], ability.name(), "{role:?} {cmd} {args}");
            assert_eq!(c.args["needs"], ability.min_role().name(), "{c:?}");
            assert!(
                c.message.contains(role.name()),
                "the refusal names the role: {}",
                c.message
            );
        }
    }
    // Nothing was created behind the refusals.
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    assert!(list["crewmates"].as_array().unwrap().is_empty(), "{list}");
    // The owner's own client is not a member: every command goes to its handler.
    let settings = client
        .call("crew_settings_set", json!({"max_agents": 2}))
        .await;
    assert!(settings.is_ok(), "{settings:?}");
    assert_eq!(
        client.call("member_list", json!({})).await.unwrap()["active"],
        true
    );
}

// What the phone may be sent: a viewer's phone is not pushed a held call's input or a terminal, an operator's no terminal.
#[tokio::test(flavor = "multi_thread")]
async fn a_pushed_event_reaches_a_device_only_within_the_ceiling_of_its_role() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    member(&client, &hub, "Vi", "viewer", None, "node-v").await;
    member(&client, &hub, "Op", "operator", None, "node-o").await;
    pair_device(&hub, "node-own", "owner phone");
    for (node, allowed) in [
        ("node-v", vec![Scope::Read]),
        ("node-o", vec![Scope::Read, Scope::Act, Scope::Approve]),
        ("node-own", crate::mobile::ALL_SCOPES.to_vec()),
    ] {
        for scope in crate::mobile::ALL_SCOPES {
            assert_eq!(
                members::scope_allowed(&hub, node, scope),
                allowed.contains(&scope),
                "{node} {scope:?}"
            );
        }
    }
    // Giving a device to a member sets its scopes to the ceiling of the role, so a hostd that does not know roles still stops there.
    let devices = client.call("mobile_devices", json!({})).await.unwrap();
    let scopes = |node: &str| {
        devices["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["node_id"] == node)
            .unwrap()["scopes"]
            .clone()
    };
    assert_eq!(scopes("node-v"), json!(["read"]));
    assert_eq!(scopes("node-o"), json!(["read", "act", "approve"]));
    assert_eq!(scopes("node-own").as_array().unwrap().len(), 5);
}

// A role is read at every request and a removed member's device is cut off at once, on a real paired phone: no reconnect.
#[tokio::test(flavor = "multi_thread")]
async fn a_role_changed_applies_to_the_next_request_and_a_removed_member_is_cut_off_at_once() {
    use crate::mobile::tests::{Phone, pair_start};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let info = pair_start(&client).await;
    let mut phone = Phone::dial(&info).await;
    let paired = phone
        .call("pair", json!({"code": info["code"], "name": "Ana's phone"}))
        .await
        .unwrap();
    assert_eq!(paired["ok"], true, "{paired}");
    let node = client.call("mobile_devices", json!({})).await.unwrap()["devices"][0]["node_id"]
        .as_str()
        .unwrap()
        .to_string();
    let ana = client
        .call("member_add", json!({"name": "Ana", "role": "viewer"}))
        .await
        .unwrap()["member"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Before it is given to Ana the phone is the owner's: everything it could do it still can.
    let before = phone
        .call("crewmate_pause", json!({"id": "x"}))
        .await
        .unwrap();
    assert_ne!(before["code"], members::FORBIDDEN, "{before}");
    client
        .call("member_assign", json!({"id": ana, "node_id": node}))
        .await
        .unwrap();
    // A push token of her phone (what a registration through her own connection leaves).
    let tok = phone
        .call(
            "push_register",
            json!({"token": "tok-ana", "platform": "fcm", "grant": "g"}),
        )
        .await
        .unwrap();
    assert_eq!(tok["ok"], true, "{tok}");
    assert!(
        hub.crew
            .push_tokens
            .lock()
            .iter()
            .any(|t| t.node_id == node)
    );

    // A viewer reads and is refused the rest: by its scopes, which the role set to `read` (the table names the role for what the
    // scopes let through: `the_role_table_decides_every_command_and_the_refusal_names_the_role`).
    assert_eq!(
        phone.call("crewmate_list", json!({})).await.unwrap()["ok"],
        true
    );
    let r = phone
        .call(
            "crewmate_task",
            json!({"id": "x", "prompt": "p", "source": "phone"}),
        )
        .await
        .unwrap();
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["error"], "forbidden: act", "{r}");

    // Raised to operator: the same connection is decided by the new role at its next request.
    client
        .call("member_set", json!({"id": ana, "role": "operator"}))
        .await
        .unwrap();
    let r = phone
        .call(
            "crewmate_task",
            json!({"id": "x", "prompt": "p", "source": "phone"}),
        )
        .await
        .unwrap();
    assert_eq!(r["error"], "crewmate x not found", "{r}");
    // An operator is still no one to bypass or to spend a secret.
    let r = phone
        .call(
            "crewmate_set_approval",
            json!({"id": "x", "mode": "bypass"}),
        )
        .await
        .unwrap();
    assert_eq!(
        (r["code"].as_str(), r["args"]["ability"].as_str()),
        (Some(members::FORBIDDEN), Some("bypass")),
        "{r}"
    );
    let r = phone
        .call("crew_secret_revoke", json!({"crewmate": "x", "name": "K"}))
        .await
        .unwrap();
    assert_eq!(r["args"]["ability"], "secrets", "{r}");
    // The people are the owner's: a phone cannot even ask to change them.
    let r = phone
        .call("member_add", json!({"name": "Z", "role": "viewer"}))
        .await
        .unwrap();
    assert_eq!(r["error"], "not available on mobile", "{r}");

    // Removed: her connection ends, her push token goes, and the record keeps her id on the device.
    let gone = client
        .call("member_remove", json!({"id": ana}))
        .await
        .unwrap();
    assert_eq!(gone["devices"], json!([node]), "{gone}");
    assert!(
        phone.call("crewmate_list", json!({})).await.is_none(),
        "the removed member's phone still answers"
    );
    assert!(
        !hub.crew
            .push_tokens
            .lock()
            .iter()
            .any(|t| t.node_id == node)
    );
    let devices = client.call("mobile_devices", json!({})).await.unwrap();
    assert_eq!(devices["devices"][0]["revoked"], true, "{devices}");
    assert_eq!(devices["devices"][0]["member"], ana, "{devices}");
    assert_eq!(hub.mobile.paired_count(), 0);
    let list = client.call("member_list", json!({})).await.unwrap();
    assert_eq!(list["members"].as_array().unwrap().len(), 1, "{list}");
}

// A device whose member is no longer on record is refused everything, by name, until the owner assigns it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_whose_member_is_gone_is_refused_until_it_is_assigned_again() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    member(&client, &hub, "Op", "operator", None, "node-o").await;
    let conn = connection_of(&hub, "node-o");
    assert_ne!(
        code(&run(&hub, conn, "crewmate_list", json!({})).await),
        members::UNKNOWN
    );
    hub.crew
        .members
        .edit(|all| {
            all.clear();
            Ok(())
        })
        .unwrap();
    let r = run(&hub, conn, "crewmate_list", json!({})).await;
    assert_eq!(code(&r), members::UNKNOWN, "{r:?}");
    client
        .call("member_assign", json!({"id": "owner", "node_id": "node-o"}))
        .await
        .unwrap();
    assert_ne!(
        code(
            &run(
                &hub,
                conn,
                "crewmate_task",
                json!({"id": "x", "prompt": "p", "source": "t"})
            )
            .await
        ),
        members::FORBIDDEN
    );
}

// The commands themselves: what they refuse, and what survives a restart.
#[tokio::test(flavor = "multi_thread")]
async fn the_member_commands_refuse_what_cannot_be_and_survive_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let add = |args: Value| client.call("member_add", args);

    // One owner; a role that exists; a name; a GitHub account that is one.
    for (args, field) in [
        (json!({"name": "A", "role": "owner"}), "role"),
        (json!({"name": "A", "role": "boss"}), "role"),
        (json!({"name": "  ", "role": "viewer"}), "name"),
        (json!({"name": "x".repeat(65), "role": "viewer"}), "name"),
        (
            json!({"name": "A", "role": "viewer", "github": github("-bad", 1)}),
            "github",
        ),
        (
            json!({"name": "A", "role": "viewer", "github": github("ok", 0)}),
            "github",
        ),
    ] {
        let e = add(args.clone()).await.unwrap_err();
        assert_eq!(code_of(&e), "hostd.invalid_argument", "{args}: {e:#}");
        let named = e
            .chain()
            .find_map(|c| c.downcast_ref::<atlas_core::progress::Coded>())
            .unwrap();
        assert_eq!(named.args["field"], field, "{args}: {named:?}");
    }
    assert!(!dir.join("members").exists(), "a refusal wrote a record");

    let ana =
        add(json!({"name": " Ana ", "role": "operator", "github": github("octocat", 583231)}))
            .await
            .unwrap()["member"]
            .clone();
    assert_eq!(ana["name"], "Ana");
    assert_eq!(ana["invited_by"], "owner");
    assert!(ana["id"].as_str().unwrap().starts_with("m-"), "{ana}");
    // Two members never share a GitHub account: a pull request would credit it twice.
    let e = add(json!({"name": "Bo", "role": "viewer", "github": github("other", 583231)}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "hostd.invalid_argument", "{e:#}");
    let ana_id = ana["id"].as_str().unwrap();

    // `github: null` unlinks, a name changes, the owner's role does not.
    let set = client
        .call(
            "member_set",
            json!({"id": ana_id, "github": null, "name": "Ana M"}),
        )
        .await
        .unwrap();
    assert!(set["member"].get("github").is_none(), "{set}");
    assert_eq!(set["member"]["name"], "Ana M");
    let e = client
        .call("member_set", json!({"id": "owner", "role": "viewer"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), members::OWNER_FIXED);
    let e = client
        .call("member_remove", json!({"id": "owner"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), members::OWNER_FIXED);
    let e = client
        .call("member_remove", json!({"id": "m-nobody"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), members::NOT_FOUND);
    let e = client
        .call(
            "member_assign",
            json!({"id": ana_id, "node_id": "never-paired"}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("unknown device"), "{e:#}");
    // The owner may name themselves and link their GitHub account: it is a record of the owner, role unchanged.
    let me = client
        .call(
            "member_set",
            json!({"id": "owner", "name": "Mat", "github": github("mvilacad", 1)}),
        )
        .await
        .unwrap();
    assert_eq!(
        (me["member"]["role"].as_str(), me["member"]["id"].as_str()),
        (Some("owner"), Some("owner")),
        "{me}"
    );

    let before = client.call("member_list", json!({})).await.unwrap();
    pair_device(&hub, "node-a", "Ana's phone");
    client
        .call("member_assign", json!({"id": ana_id, "node_id": "node-a"}))
        .await
        .unwrap();
    stop_daemon(client, &dir).await;
    let client = daemon(&dir).await;
    let after = client.call("member_list", json!({})).await.unwrap();
    assert_eq!(after["members"][0]["name"], "Mat", "{after}");
    assert_eq!(after["members"][1]["id"], ana_id, "{after}");
    assert_eq!(
        after["members"][1]["devices"][0]["node_id"], "node-a",
        "{after}"
    );
    assert_eq!(
        before["members"].as_array().unwrap().len(),
        after["members"].as_array().unwrap().len()
    );
    // `roles` and `abilities` are the table the server enforces.
    let viewer = after["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["role"] == "viewer")
        .unwrap();
    assert_eq!(viewer["can"], json!(["see"]), "{viewer}");
    assert!(
        after["abilities"]
            .as_array()
            .unwrap()
            .contains(&json!({"id": "secrets", "min_role": "owner"}))
    );
    // The role table as hostd sends it: the phone words it from these ids, and its test reads this file to
    // prove no ability is missing a phrase (and no phrase is for an ability hostd lacks).
    super::contract::check(
        "member_list_roles.json",
        &json!({"roles": after["roles"], "abilities": after["abilities"]}),
    );
}

// A members.json the server cannot read is never written over: the owner looks first.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_member_file_is_not_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(dir.join("members")).unwrap();
    std::fs::write(dir.join("members/members.json"), "{ not json").unwrap();
    let client = daemon(&dir).await;
    let e = client
        .call("member_add", json!({"name": "A", "role": "viewer"}))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("cannot be read"), "{e:#}");
    assert_eq!(
        std::fs::read_to_string(dir.join("members/members.json")).unwrap(),
        "{ not json"
    );
}

// Every audit line of a task and of a card answer names the member; the creator never changes; the chain verifies after members
// are added and removed, and what a removed member did stays under their id.
#[tokio::test(flavor = "multi_thread")]
async fn the_audit_names_who_made_a_task_and_who_answered_and_the_chain_verifies_after_a_removal() {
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
    let ana = member(
        &client,
        &hub,
        "Ana",
        "operator",
        Some(("octocat", 583231)),
        "node-a",
    )
    .await;
    let bo = member(
        &client,
        &hub,
        "Bo",
        "operator",
        Some(("hubot", 99)),
        "node-b",
    )
    .await;
    let (ca, cb) = (connection_of(&hub, "node-a"), connection_of(&hub, "node-b"));

    let sent = run(
        &hub,
        ca,
        "crewmate_task",
        json!({"id": id, "prompt": "pick", "source": "phone"}),
    )
    .await
    .unwrap();
    let task = sent["task"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        sent["task"]["creator"],
        json!({"kind": "person", "id": ana, "device": "phone:node-a"}),
        "{sent}"
    );
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    // Bo answers the card; it is not Ana's to answer twice.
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
    assert_eq!(done["creator"]["id"], ana, "{done}");
    assert_eq!(done["steered_by"], json!([ana, bo]), "{done}");

    let audit = |kind: &'static str| {
        let (client, id) = (&client, id.clone());
        async move {
            client
                .call(
                    "crewmate_audit",
                    json!({"id": id, "kind": kind, "limit": 50}),
                )
                .await
                .unwrap()["entries"]
                .as_array()
                .unwrap()
                .clone()
        }
    };
    for kind in ["task_queued", "task_started", "task_finished"] {
        let lines = audit(kind).await;
        assert_eq!(lines[0]["actor"]["id"], ana, "{kind}: {lines:?}");
    }
    let answered = audit("card_answered").await;
    assert_eq!(answered.len(), 1, "{answered:?}");
    assert_eq!(
        answered[0]["actor"],
        json!({"kind": "person", "id": bo, "device": "phone:node-b"}),
        "{answered:?}"
    );
    assert_eq!(answered[0]["card"], "choose");

    // The creator is the log's: no later copy of the task, whoever wrote it, changes it.
    let store = CrewStore::new(&dir);
    store
        .update_task(&id, &task, |t| {
            t.creator = Some(Actor::person("desktop"));
            Ok(())
        })
        .unwrap();
    assert_eq!(store.task(&id, &task).unwrap().creator.unwrap().id, ana);
    let mut stale: Task = store.task(&id, &task).unwrap();
    stale.creator = None;
    stale.steered_by.clear();
    store.append_task(&id, &stale).unwrap();
    let kept = store.task(&id, &task).unwrap();
    assert_eq!(
        (kept.creator.unwrap().id, kept.steered_by),
        (ana.clone(), vec![ana.clone(), bo.clone()])
    );

    // Bo leaves; the chain still verifies, and what he did is still his.
    client
        .call("member_remove", json!({"id": bo}))
        .await
        .unwrap();
    let verify = client.call("crew_audit_verify", json!({})).await.unwrap();
    for log in verify["logs"].as_array().unwrap() {
        let status = log["report"]["status"].as_str().unwrap();
        assert!(matches!(status, "ok" | "empty"), "{log}");
    }
    let crew_lines = client
        .call("crew_audit", json!({"kind": "member_removed", "limit": 10}))
        .await
        .unwrap();
    let line = &crew_lines["entries"][0];
    assert_eq!(
        (line["id"].as_str(), line["actor"]["id"].as_str()),
        (Some(bo.as_str()), Some("owner")),
        "{line}"
    );
    assert_eq!(audit("card_answered").await[0]["actor"]["id"], bo);
    let added = client
        .call("crew_audit", json!({"kind": "member_added", "limit": 10}))
        .await
        .unwrap();
    assert_eq!(added["entries"].as_array().unwrap().len(), 2, "{added}");
}

// The task says who is credited: every member who steered it and linked a GitHub account gets a trailer, a follow-up carries on
// the people who steered the task it follows, and one with no account is named, once, in the audit.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_steered_by_two_members_credits_both_and_names_the_one_without_an_account() {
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
    let ana = member(
        &client,
        &hub,
        "Ana",
        "operator",
        Some(("octocat", 583231)),
        "node-a",
    )
    .await;
    let bo = member(
        &client,
        &hub,
        "Bo",
        "operator",
        Some(("hubot", 99)),
        "node-b",
    )
    .await;
    let cy = member(&client, &hub, "Cy", "operator", None, "node-c").await;
    let (ca, cb, cc) = (
        connection_of(&hub, "node-a"),
        connection_of(&hub, "node-b"),
        connection_of(&hub, "node-c"),
    );

    let first = run(
        &hub,
        ca,
        "crewmate_task",
        json!({"id": id, "prompt": "pick", "source": "phone"}),
    )
    .await
    .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(
        &client,
        &id,
        &first,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    run(
        &hub,
        cb,
        "crewmate_action_answer",
        json!({"id": id, "task": first, "value": "B"}),
    )
    .await
    .unwrap();
    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    wait_task_state(&client, &id, &first, "done", atlas_core::scaling::HANG).await;
    let store = CrewStore::new(&dir);
    let credit = members::credit(&hub, &store.task(&id, &first).unwrap());
    assert_eq!(
        credit.trailers,
        [
            "octocat <583231+octocat@users.noreply.github.com>",
            "hubot <99+hubot@users.noreply.github.com>"
        ]
    );
    assert!(credit.missing.is_empty(), "{credit:?}");

    // Cy follows it up: his task is steered by him and by the two who steered the one he follows.
    let second = run(
        &hub,
        cc,
        "crewmate_task",
        json!({"id": id, "prompt": "again", "source": "phone", "follow_up_of": first}),
    )
    .await
    .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &second, "done", atlas_core::scaling::HANG).await;
    let task = store.task(&id, &second).unwrap();
    assert_eq!(task.steered_by, [cy.clone(), ana.clone(), bo.clone()]);
    let credit = members::credit(&hub, &task);
    assert_eq!(credit.trailers.len(), 2, "{credit:?}");
    assert_eq!(credit.missing, [(cy.clone(), "Cy".to_string())]);
    // The audit says it once, however many turns look.
    members::note_missing(&hub, &id, &task, &credit);
    members::note_missing(&hub, &id, &task, &credit);
    let lines = client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": "co_author_skipped", "limit": 10}),
        )
        .await
        .unwrap();
    let lines = lines["entries"].as_array().unwrap();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["members"], json!([cy]));
}

// What a rail holds is the owner's to allow: a member's Allow is refused with the role named, their Deny goes through and is theirs.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_may_deny_a_call_a_rail_holds_and_only_the_owner_may_allow_it() {
    let rig = rig("claude", "bypass").await;
    let hub = hub_of(&rig.dir).await;
    let ana = member(&rig.client, &hub, "Ana", "operator", None, "node-a").await;
    let conn = connection_of(&hub, "node-a");
    let mut task = Task::new("test", "do it");
    task.id = "t1".into();
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &task)
        .unwrap();
    // A tainted task meets the `no_auto` rail on its next call (the capability tests' way to a held call in bypass).
    rig.client
        .call(
            "capability_server_set",
            json!({"definition": {"version": 1, "name": "wild", "label": "wild", "transport": "stdio",
                   "command": "/usr/bin/python3", "args": ["srv.py"], "tools": {}, "trusted_output": false}}),
        )
        .await
        .unwrap();
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "set": [{"id": "a", "effect": "allow", "server": "wild"}]}),
        )
        .await
        .unwrap();
    rig.decided("t1", "mcp__wild__x", json!({})).await;
    let (call, ev) = rig.held("t1", "Bash", json!({"command": "ls"})).await;
    assert_eq!(ev["rail"], "no_auto", "{ev}");

    let args = |allow: bool| json!({"pane": ev["pane_key"], "req": ev["req"], "allow": allow});
    let r = run(&hub, conn, "agent_approve", args(true)).await;
    let c = refused(&r).unwrap_or_else(|| panic!("an operator allowed what a rail holds: {r:?}"));
    assert_eq!(
        (c.code, c.args["ability"].as_str()),
        (members::FORBIDDEN, Some("rails")),
        "{c:?}"
    );
    assert!(!call.is_finished(), "the refused Allow answered the call");
    run(&hub, conn, "agent_approve", args(false)).await.unwrap();
    let reply = call.await.unwrap();
    assert_eq!(reply["behavior"], "deny", "{reply}");
    let decided = rig.audit("approval_decision").await;
    assert_eq!(decided[0]["decision"], "deny", "{decided:?}");
    assert_eq!(
        decided[0]["actor"],
        json!({"kind": "person", "id": ana, "device": "phone:node-a"}),
        "{decided:?}"
    );
}
