//! Crew groups (#804) through a real hostd: the commands and their codes, what survives a restart and a
//! rollback, the push, the audit, the phone scopes, and the payloads the desktop and the phone read.

use std::path::Path;
use std::time::Duration;

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon};
use crate::HostClient;
use crate::crew::store::{CrewSettings, CrewStore};
use crate::mobile::{Scope, line_scope, required_scope};
use crate::protocol::HostCmd;

fn code_of(e: &anyhow::Error) -> String {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .map(|c| c.code.to_string())
        .unwrap_or_else(|| format!("not coded: {e:#}"))
}

fn coded(e: &anyhow::Error) -> &Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"))
}

/// Stop `client`'s daemon and wait until its socket is gone, so the next `daemon` binds a new one.
async fn stop(client: HostClient) {
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(Duration::from_millis(600)).await;
}

async fn create(client: &HostClient, name: &str, projects: &[&str]) -> Value {
    client
        .call("group_create", json!({"name": name, "projects": projects}))
        .await
        .unwrap()
}

async fn groups(client: &HostClient) -> Vec<Value> {
    client.call("group_list", json!({})).await.unwrap()["groups"]
        .as_array()
        .unwrap()
        .clone()
}

async fn crewmate(client: &HostClient, id: &str) -> Value {
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

async fn set_group(client: &HostClient, id: &str, group: Option<&str>) -> anyhow::Result<Value> {
    client
        .call("crewmate_set_group", json!({"id": id, "group": group}))
        .await
}

/// The members of each group, by group name, as `group_list` says.
fn members_by_name(groups: &[Value]) -> Vec<(String, Vec<String>)> {
    groups
        .iter()
        .map(|g| {
            let mut m: Vec<String> = g["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            m.sort();
            (g["name"].as_str().unwrap().to_string(), m)
        })
        .collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

// Acceptance (#804): two groups on one server with members assigned; both survive a hostd restart.
#[tokio::test(flavor = "multi_thread")]
async fn two_groups_with_their_members_survive_a_hostd_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (a, b, c) = (
        create_crewmate(&client, "Aria").await,
        create_crewmate(&client, "Bo").await,
        create_crewmate(&client, "Cy").await,
    );
    let alpha = create(&client, "Alpha", &["https://github.com/acme/alpha"]).await;
    let beta = create(&client, "Beta", &[]).await;
    let (alpha_id, beta_id) = (alpha["id"].as_str().unwrap(), beta["id"].as_str().unwrap());
    set_group(&client, &a, Some(alpha_id)).await.unwrap();
    set_group(&client, &b, Some(alpha_id)).await.unwrap();
    set_group(&client, &c, Some(beta_id)).await.unwrap();
    let before = groups(&client).await;
    assert_eq!(
        members_by_name(&before),
        [
            ("Alpha".into(), sorted(vec![a.clone(), b.clone()])),
            ("Beta".into(), vec![c.clone()])
        ]
    );
    assert_eq!(crewmate(&client, &a).await["group"], alpha_id);
    stop(client).await;

    let client = daemon(&dir).await;

    assert_eq!(
        groups(&client).await,
        before,
        "the same groups, members and order"
    );
    assert_eq!(crewmate(&client, &c).await["group"], beta_id);
    assert_eq!(
        groups(&client).await[0]["projects"],
        json!(["https://github.com/acme/alpha"])
    );
    client.call("shutdown", json!({})).await.ok();
}

// Acceptance (#804): a rolled-back hostd leaves the group files and every member intact. A hostd from before
// groups reads and writes `crewmate.json` and `crew.json` with the types this one has and never opens
// `groups/` or `group.json`; this does what it does (an update, a settings change, a delete of a crewmate it
// knows nothing about), then the newer hostd starts again.
#[tokio::test(flavor = "multi_thread")]
async fn a_rolled_back_hostd_leaves_the_group_files_and_every_member_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (a, b, gone) = (
        create_crewmate(&client, "Aria").await,
        create_crewmate(&client, "Bo").await,
        create_crewmate(&client, "Gone").await,
    );
    let alpha = create(&client, "Alpha", &[]).await;
    let alpha_id = alpha["id"].as_str().unwrap().to_string();
    for id in [&a, &b, &gone] {
        set_group(&client, id, Some(&alpha_id)).await.unwrap();
    }
    client
        .call(
            "crew_settings_set",
            json!({"short_replies": true, "max_agents": 3}),
        )
        .await
        .unwrap();
    let files = |dir: &Path| {
        [
            format!("groups/{alpha_id}.json"),
            format!("crew/{a}/group.json"),
            format!("crew/{b}/group.json"),
        ]
        .map(|rel| (rel.clone(), std::fs::read(dir.join(&rel)).unwrap()))
    };
    let before = files(&dir);
    stop(client).await;

    let old = CrewStore::new(&dir);
    for id in [&a, &b] {
        let mut c = old.load_crewmate(id).unwrap();
        c.name = format!("{} (renamed by the older hostd)", c.name);
        old.save_crewmate(&c).unwrap();
    }
    let settings = old.load_crew_settings();
    old.save_crew_settings(&CrewSettings {
        max_agents: 2,
        ..settings
    })
    .unwrap();
    old.delete_crewmate_dir(&gone).unwrap();

    assert_eq!(
        files(&dir),
        before,
        "the group file and the memberships are byte for byte what they were"
    );
    let client = daemon(&dir).await;
    let listed = groups(&client).await;
    assert_eq!(
        members_by_name(&listed),
        [("Alpha".into(), sorted(vec![a.clone(), b.clone()]))],
        "every member that is still there is still in the group; the deleted one left with its directory"
    );
    assert_eq!(crewmate(&client, &a).await["group"], alpha_id.as_str());
    assert!(
        crewmate(&client, &b).await["name"]
            .as_str()
            .unwrap()
            .contains("renamed")
    );
    client.call("shutdown", json!({})).await.ok();
}

// No group file: a server behaves as it does today. No `groups` key anywhere, no `group` on a crewmate.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_no_groups_looks_exactly_as_before() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Aria").await;

    assert!(groups(&client).await.is_empty());
    let listed = crewmate(&client, &id).await;
    assert!(listed.get("group").is_none(), "{listed}");
    assert!(
        !dir.join("groups").exists(),
        "nothing is made until a group is"
    );
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    let mut keys: Vec<_> = list.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    assert_eq!(
        keys,
        ["crewmates", "paused"],
        "the listing has no new top-level key"
    );
    client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_server_says_it_has_groups_in_its_caps() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let info = client.call("info", json!({})).await.unwrap();
    let caps: Vec<&str> = info["caps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        caps.contains(&"crew_groups") && caps.contains(&"crew"),
        "{caps:?}"
    );
    assert_eq!(info["proto"], 2, "additive: PROTO does not move");
    client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn group_commands_refuse_with_codes_a_client_can_tell_apart() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let a = create_crewmate(&client, "Aria").await;
    let alpha = create(&client, "Alpha", &[]).await;
    let alpha_id = alpha["id"].as_str().unwrap().to_string();
    set_group(&client, &a, Some(&alpha_id)).await.unwrap();

    // Delete is refused while the group has members, with how many, and the group and the member stay.
    let e = client
        .call("group_delete", json!({"id": alpha_id}))
        .await
        .unwrap_err();
    let c = coded(&e);
    assert_eq!(c.code, "crew.group.not_empty");
    assert_eq!(json!(c.args), json!({"id": alpha_id, "members": 1}));
    assert_eq!(groups(&client).await.len(), 1);
    assert_eq!(crewmate(&client, &a).await["group"], alpha_id.as_str());

    let e = create_err(&client, json!({"name": "ALPHA"})).await;
    assert_eq!(code_of(&e), "crew.group.name_taken");
    assert_eq!(json!(coded(&e).args), json!({"name": "ALPHA"}));
    let e = client
        .call("group_update", json!({"id": "nope", "name": "x"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "crew.group.not_found");
    assert_eq!(json!(coded(&e).args), json!({"id": "nope"}));
    let e = client
        .call("group_delete", json!({"id": "nope"}))
        .await
        .unwrap_err();
    assert_eq!(code_of(&e), "crew.group.not_found");
    let e = set_group(&client, &a, Some("nope")).await.unwrap_err();
    assert_eq!(code_of(&e), "crew.group.not_found");
    let e = set_group(&client, "ghost", Some(&alpha_id))
        .await
        .unwrap_err();
    assert!(e.to_string().contains("not found"), "{e:#}");
    assert!(!dir.join("crew/ghost").exists());

    for args in [
        json!({"name": ""}),
        json!({"name": "x".repeat(41)}),
        json!({"name": "Ok", "projects": ["http://insecure.example/a/b"]}),
        json!({"name": "Ok", "projects": ["https://github.com"]}),
    ] {
        let e = create_err(&client, args.clone()).await;
        assert_eq!(code_of(&e), "hostd.invalid_argument", "{args}");
    }
    assert_eq!(
        groups(&client).await.len(),
        1,
        "nothing was made by a refused create"
    );

    // A crewmate's own process (`crewmate:<id>`) uses none of the group commands, not even to read.
    let own = HostClient::connect_dir(&dir, &format!("crewmate:{a}"))
        .await
        .unwrap();
    for (cmd, args) in [
        ("group_create", json!({"name": "Mine"})),
        ("group_update", json!({"id": alpha_id, "name": "Mine"})),
        ("group_delete", json!({"id": alpha_id})),
        ("crewmate_set_group", json!({"id": a, "group": null})),
        ("group_list", json!({})),
    ] {
        let e = own.call(cmd, args).await.unwrap_err();
        assert_eq!(code_of(&e), "crew.group.forbidden", "{cmd}");
    }
    assert_eq!(groups(&client).await[0]["name"], "Alpha");
    assert_eq!(crewmate(&client, &a).await["group"], alpha_id.as_str());

    // Out of the group, the group can go.
    set_group(&client, &a, None).await.unwrap();
    assert!(crewmate(&client, &a).await.get("group").is_none());
    client
        .call("group_delete", json!({"id": alpha_id}))
        .await
        .unwrap();
    assert!(groups(&client).await.is_empty());
    client.call("shutdown", json!({})).await.ok();
}

async fn create_err(client: &HostClient, args: Value) -> anyhow::Error {
    client.call("group_create", args).await.unwrap_err()
}

#[tokio::test(flavor = "multi_thread")]
async fn update_renames_and_replaces_repositories_and_the_reply_is_the_group() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let a = create_crewmate(&client, "Aria").await;
    let g = create(&client, "Alpha", &["https://github.com/acme/alpha"]).await;
    let id = g["id"].as_str().unwrap();
    set_group(&client, &a, Some(id)).await.unwrap();

    let renamed = client
        .call("group_update", json!({"id": id, "name": "Gamma"}))
        .await
        .unwrap();
    assert_eq!(renamed["name"], "Gamma");
    assert_eq!(
        renamed["projects"],
        json!(["https://github.com/acme/alpha"]),
        "what is absent stays"
    );
    assert_eq!(renamed["members"], json!([a]));
    let moved = client
        .call(
            "group_update",
            json!({"id": id, "projects": ["https://GitHub.com/acme/beta.git", "https://github.com/acme/gamma/"]}),
        )
        .await
        .unwrap();
    assert_eq!(
        moved["projects"],
        json!([
            "https://github.com/acme/beta",
            "https://github.com/acme/gamma"
        ]),
        "normalized like the public URL"
    );
    assert_eq!(moved["name"], "Gamma");
    client.call("shutdown", json!({})).await.ok();
}

async fn wait_event(
    rx: &mut tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
    ev: &str,
    group: &str,
) -> Value {
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let e = rx.recv().await.unwrap();
            if e["ev"] == ev && (group.is_empty() || e["group_id"] == group) {
                return (*e).clone();
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no {ev} {group} reached the second client"))
}

// Clients learn of every change by push, so a phone sees what the desktop did.
#[tokio::test(flavor = "multi_thread")]
async fn every_group_change_is_pushed_to_every_client() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let a = daemon(&dir).await;
    let b = HostClient::connect_dir(&dir, "second").await.unwrap();
    let mut events = b.events();
    let mate = create_crewmate(&a, "Aria").await;

    let one = create(&a, "One", &[]).await;
    let one = one["id"].as_str().unwrap();
    assert_eq!(
        wait_event(&mut events, "group_changed", one).await,
        json!({"ev": "group_changed", "group_id": one})
    );
    a.call("group_update", json!({"id": one, "name": "Uno"}))
        .await
        .unwrap();
    wait_event(&mut events, "group_changed", one).await;
    let two = create(&a, "Two", &[]).await;
    let two = two["id"].as_str().unwrap();
    wait_event(&mut events, "group_changed", two).await;

    set_group(&a, &mate, Some(one)).await.unwrap();
    // The crewmate's own change comes first, then the group's.
    let updated = wait_event(&mut events, "crewmate_updated", "").await;
    assert_eq!(updated["crewmate_id"], mate.as_str());
    wait_event(&mut events, "group_changed", one).await;
    // A move tells both groups.
    set_group(&a, &mate, Some(two)).await.unwrap();
    wait_event(&mut events, "group_changed", one).await;
    wait_event(&mut events, "group_changed", two).await;
    set_group(&a, &mate, None).await.unwrap();
    wait_event(&mut events, "group_changed", two).await;
    // Deleting a member tells its group, which can then be deleted.
    set_group(&a, &mate, Some(two)).await.unwrap();
    wait_event(&mut events, "group_changed", two).await;
    a.call("crewmate_delete", json!({"id": mate}))
        .await
        .unwrap();
    wait_event(&mut events, "group_changed", two).await;
    a.call("group_delete", json!({"id": two})).await.unwrap();
    wait_event(&mut events, "group_changed", two).await;
    a.call("shutdown", json!({})).await.ok();
}

async fn crew_audit(client: &HostClient, kind: &str) -> Vec<Value> {
    client
        .call("crew_audit", json!({"limit": 500, "kind": kind}))
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

// Every change is audited: the crew-wide log keeps the group's life, the crewmate's own log its moves.
#[tokio::test(flavor = "multi_thread")]
async fn every_group_change_is_audited() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let mate = create_crewmate(&client, "Aria").await;
    let g = create(&client, "Alpha", &["https://github.com/acme/alpha"]).await;
    let id = g["id"].as_str().unwrap();
    client
        .call("group_update", json!({"id": id, "name": "Gamma"}))
        .await
        .unwrap();
    client
        .call("group_update", json!({"id": id, "name": "Gamma"}))
        .await
        .unwrap();
    set_group(&client, &mate, Some(id)).await.unwrap();
    set_group(&client, &mate, Some(id)).await.unwrap();
    set_group(&client, &mate, None).await.unwrap();
    client
        .call("group_delete", json!({"id": id}))
        .await
        .unwrap();

    let created = crew_audit(&client, "group_created").await;
    assert_eq!(created.len(), 1);
    assert_eq!(
        (
            created[0]["id"].as_str(),
            created[0]["name"].as_str(),
            &created[0]["projects"]
        ),
        (
            Some(id),
            Some("Alpha"),
            &json!(["https://github.com/acme/alpha"])
        )
    );
    let updated = crew_audit(&client, "group_updated").await;
    assert_eq!(
        updated.len(),
        1,
        "an update that changes nothing leaves no line: {updated:?}"
    );
    assert_eq!(
        (
            updated[0]["field"].as_str(),
            updated[0]["from"].as_str(),
            updated[0]["to"].as_str()
        ),
        (Some("name"), Some("Alpha"), Some("Gamma"))
    );
    let deleted = crew_audit(&client, "group_deleted").await;
    assert_eq!(
        (deleted.len(), deleted[0]["name"].as_str()),
        (1, Some("Gamma"))
    );

    let own: Vec<Value> = client
        .call(
            "crewmate_audit",
            json!({"id": mate, "kind": "config_changed", "limit": 50}),
        )
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["field"] == "group")
        .cloned()
        .collect();
    assert_eq!(
        own.len(),
        2,
        "into the group and out of it; the repeat is no change: {own:?}"
    );
    let (into, out) = (&own[1], &own[0]); // newest first
    assert_eq!((&into["from"], &into["to"]), (&Value::Null, &json!(id)));
    assert_eq!((&out["from"], &out["to"]), (&json!(id), &Value::Null));
    client.call("shutdown", json!({})).await.ok();
}

fn scope_of(cmd: &str, args: Value) -> Result<Scope, &'static str> {
    required_scope(&HostCmd::crew_inner(cmd, &args).unwrap())
}

// Phone scopes: reading groups is `read`, changing them `act`; the push is `read`. Relayed through the Mac
// they need the same.
#[test]
fn group_commands_have_phone_scopes_and_the_push_reaches_a_phone() {
    assert_eq!(scope_of("group_list", json!({})), Ok(Scope::Read));
    for (cmd, args) in [
        ("group_create", json!({"name": "A"})),
        ("group_update", json!({"id": "g", "name": "B"})),
        ("group_delete", json!({"id": "g"})),
        ("group_pause", json!({"id": "g"})),
        ("group_resume", json!({"id": "g"})),
        ("crewmate_set_group", json!({"id": "c", "group": "g"})),
    ] {
        assert_eq!(scope_of(cmd, args.clone()), Ok(Scope::Act), "{cmd}");
        let relayed = HostCmd::crew_inner(
            "crew_call",
            &json!({"server": "s", "cmd": cmd, "args": args}),
        )
        .unwrap();
        assert_eq!(required_scope(&relayed), Ok(Scope::Act), "{cmd} relayed");
    }
    let relayed = HostCmd::crew_inner(
        "crew_call",
        &json!({"server": "s", "cmd": "group_list", "args": {}}),
    )
    .unwrap();
    assert_eq!(required_scope(&relayed), Ok(Scope::Read));
    let ev = crate::crew::events::group_changed("g1");
    assert_eq!(line_scope(&ev), Some(Scope::Read));
    let wrapped = json!({"ev": "crew_event", "server": "s", "event": serde_json::from_str::<Value>(&ev).unwrap()}).to_string();
    assert_eq!(line_scope(&wrapped), Some(Scope::Read));
}

// ── the contract: Rust → Desktop and Mobile, from the real output ───────────

fn write_fixture(rel: &str, name: &str, live: &Value) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(rel).join(name);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(live).unwrap() + "\n").unwrap();
    }
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!(
                "{name} missing: run UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::groups"
            )
        }))
        .unwrap();
    assert_eq!(
        &stored, live,
        "{name} changed: rerun with UPDATE_FIXTURES=1"
    );
}

/// The same bytes to both clients.
fn fixture(name: &str, live: &Value) {
    write_fixture("../../apps/desktop/src/__fixtures__", name, live);
    write_fixture("../../apps/mobile/test/fixtures", name, live);
}

#[tokio::test(flavor = "multi_thread")]
async fn group_fixtures_are_real_payloads() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (a, b) = (
        create_crewmate(&client, "Aria").await,
        create_crewmate(&client, "Bo").await,
    );
    let alpha = create(&client, "Alpha", &["https://github.com/acme/alpha"]).await;
    let beta = create(&client, "Beta", &[]).await;
    let alpha_id = alpha["id"].as_str().unwrap().to_string();
    let beta_id = beta["id"].as_str().unwrap().to_string();
    set_group(&client, &a, Some(&alpha_id)).await.unwrap();
    let switched = set_group(&client, &b, Some(&alpha_id)).await.unwrap();
    // What a group carries for its members (#805): the replies both clients read.
    let defaults_set = client
        .call(
            "group_defaults_set",
            json!({"id": alpha_id, "defaults": {
                "mode": "edits", "engine": {"kind": "claude", "model": "opus-9"}, "authors": ["owner"],
            }}),
        )
        .await
        .unwrap();
    client
        .call(
            "group_instructions_set",
            json!({"id": alpha_id, "text": "Reports are in Portuguese."}),
        )
        .await
        .unwrap();
    client
        .call(
            "group_secret_set",
            json!({"id": alpha_id, "key": "GITHUB_TOKEN", "value": "fixture-never-in-a-reply"}),
        )
        .await
        .unwrap();
    let instructions = client
        .call("group_instructions", json!({"id": alpha_id}))
        .await
        .unwrap();
    let secrets = client
        .call("group_secrets", json!({"id": alpha_id}))
        .await
        .unwrap();

    let list = client.call("group_list", json!({})).await.unwrap();
    let in_group = crewmate(&client, &a).await;
    assert_eq!(switched["group"], alpha_id.as_str());
    let outside = {
        let c = create_crewmate(&client, "Cy").await;
        crewmate(&client, &c).await
    };
    let e = client
        .call("group_delete", json!({"id": alpha_id}))
        .await
        .unwrap_err();
    let refusal = {
        let c = coded(&e);
        json!({"code": c.code, "args": c.args, "message": c.message})
    };
    let event: Value =
        serde_json::from_str(&crate::crew::events::group_changed(&alpha_id)).unwrap();
    let paused = client
        .call("group_pause", json!({"id": alpha_id}))
        .await
        .unwrap();
    assert_eq!(paused["status"], "paused", "{paused}");

    // Stable ids and times, in the order the real reply has them (oldest first, then by name).
    let ids = [
        (&alpha_id, "group-fixture-a"),
        (&beta_id, "group-fixture-b"),
        (&a, "crewmate-fixture-a"),
        (&b, "crewmate-fixture-b"),
    ];
    let pin = |v: &Value| {
        let mut text = v.to_string();
        for (real, fake) in ids {
            text = text.replace(real.as_str(), fake);
        }
        let mut v: Value = serde_json::from_str(&text).unwrap();
        fn walk(v: &mut Value) {
            match v {
                Value::Object(m) => {
                    for (k, x) in m.iter_mut() {
                        if k == "created_at" {
                            *x = json!(1_700_000_000);
                        } else {
                            walk(x);
                        }
                    }
                }
                Value::Array(a) => a.iter_mut().for_each(walk),
                _ => {}
            }
        }
        walk(&mut v);
        v
    };
    let mut list = pin(&list);
    for g in list["groups"].as_array_mut().unwrap() {
        g["members"]
            .as_array_mut()
            .unwrap()
            .sort_by_key(|m| m.as_str().unwrap().to_string());
    }
    let mut paused_pinned = pin(&paused);
    paused_pinned["members"]
        .as_array_mut()
        .unwrap()
        .sort_by_key(|m| m.as_str().unwrap().to_string());
    let mut defaults_pinned = pin(&defaults_set);
    defaults_pinned["members"]
        .as_array_mut()
        .unwrap()
        .sort_by_key(|m| m.as_str().unwrap().to_string());
    let strip = |mut c: Value| {
        c["id"] = if c["id"] == a.as_str() {
            json!("crewmate-fixture-a")
        } else {
            json!("crewmate-fixture-c")
        };
        pin(&c)
    };
    fixture(
        "crew_groups.json",
        &json!({
            "group_list": list,
            "crewmate_in_group": strip(in_group),
            "crewmate_in_default_group": strip(outside),
            "set_group": pin(&switched),
            "group_changed_event": pin(&event),
            "refusal_not_empty": pin(&refusal),
            "group_pause": paused_pinned,
            "group_defaults_set": defaults_pinned,
            "group_instructions": pin(&instructions),
            "group_secrets": pin(&secrets),
        }),
    );
    client.call("shutdown", json!({})).await.ok();
}
