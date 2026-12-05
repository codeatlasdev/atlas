//! A group's repositories (#806) through a real hostd: what a member may point at (`crewmate_update`,
//! `crewmate_set_group`, `crewmate_triggers_set`) is refused outside them with the coded
//! `crew.group.project_outside`; a group with no projects bounds nothing. What a GitHub event does outside the group is in
//! `github_e2e` (the poll) and `github_webhook` (the delivery).

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, lock_agent_bin};
use crate::HostClient;
use crate::crew::project::TEST_GIT_PROGRAM;

const ALPHA: &str = "https://github.com/acme/alpha";
const BETA: &str = "https://github.com/acme/beta";

fn coded(e: &anyhow::Error) -> &Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"))
}

async fn group(client: &HostClient, name: &str, projects: &[&str]) -> String {
    client
        .call("group_create", json!({"name": name, "projects": projects}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn member(client: &HostClient, name: &str, group: &str) -> String {
    let id = create_crewmate(client, name).await;
    client
        .call("crewmate_set_group", json!({"id": id, "group": group}))
        .await
        .unwrap();
    id
}

fn github_trigger(repo: &str) -> Value {
    json!({"id": "gh", "enabled": true, "prompt": "p",
           "kind": {"type": "github", "repo": repo, "events": ["mention"]}})
}

async fn project_of(client: &HostClient, id: &str) -> Value {
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()["project"]
        .clone()
}

// Acceptance (#806): `crewmate_update` that points a member at a repository outside its group is refused with the
// coded error, and nothing of the update is kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_member_cannot_be_updated_to_a_project_outside_its_group() {
    // The real git is replaced by one that fails at once: an allowed project starts a background checkout.
    let _bin = lock_agent_bin().await;
    *TEST_GIT_PROGRAM.lock() = Some("false".into());
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Alpha", &[ALPHA]).await;
    let id = member(&client, "Aria", &g).await;

    let e = client
        .call(
            "crewmate_update",
            json!({"id": id, "name": "Renamed", "project": {"kind": "git", "url": format!("{BETA}.git")}}),
        )
        .await
        .unwrap_err();
    let c = coded(&e);
    assert_eq!(c.code, "crew.group.project_outside");
    assert_eq!(
        Value::Object(c.args.clone()),
        json!({"group": g, "project": BETA})
    );
    assert_eq!(project_of(&client, &id).await, Value::Null);
    let list = client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(
        list["crewmates"][0]["name"], "Aria",
        "a refused update keeps nothing"
    );

    // The group's own repository, in the forms a user pastes (ssh, `.git`, other case), is accepted.
    for url in [
        "git@github.com:acme/alpha.git",
        "https://github.com/Acme/Alpha",
    ] {
        client
            .call(
                "crewmate_update",
                json!({"id": id, "project": {"kind": "git", "url": url}}),
            )
            .await
            .unwrap_or_else(|e| panic!("{url}: {e:#}"));
    }
    // An update that leaves the project alone is never refused for it.
    client
        .call("crewmate_update", json!({"id": id, "role": "new role"}))
        .await
        .unwrap();
    *TEST_GIT_PROGRAM.lock() = None;
    client.call("shutdown", json!({})).await.ok();
}

// A group with no projects, and the default group, keep today's behaviour.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_without_projects_and_the_default_group_bound_nothing() {
    let _bin = lock_agent_bin().await;
    *TEST_GIT_PROGRAM.lock() = Some("false".into());
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let open = group(&client, "Open", &[]).await;
    let in_open = member(&client, "Aria", &open).await;
    let in_default = create_crewmate(&client, "Bo").await;
    for id in [&in_open, &in_default] {
        client
            .call(
                "crewmate_update",
                json!({"id": id, "project": {"kind": "git", "url": BETA}}),
            )
            .await
            .unwrap();
        client
            .call(
                "crewmate_triggers_set",
                json!({"id": id, "triggers": [github_trigger("any/where")]}),
            )
            .await
            .unwrap();
    }
    *TEST_GIT_PROGRAM.lock() = None;
    client.call("shutdown", json!({})).await.ok();
}

// A GitHub automation's `repo` must be one of the group's projects; an automation that is kept as it is stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_github_automation_must_name_a_repository_of_the_group() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Alpha", &[ALPHA]).await;
    let id = member(&client, "Aria", &g).await;

    let e = client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [github_trigger("acme/beta")]}),
        )
        .await
        .unwrap_err();
    let c = coded(&e);
    assert_eq!(c.code, "crew.group.project_outside");
    assert_eq!(
        Value::Object(c.args.clone()),
        json!({"group": g, "project": BETA})
    );

    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [github_trigger("acme/alpha")]}),
        )
        .await
        .unwrap();
    // Other kinds of automation are not bounded by repositories.
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [github_trigger("acme/alpha"),
                {"id": "tick", "enabled": true, "prompt": "p", "kind": {"type": "interval", "every_secs": 3600}}]}),
        )
        .await
        .unwrap();
    client.call("shutdown", json!({})).await.ok();
}

// Moving a crewmate into a group is how a member gets its bound: a crewmate whose checkout or automation is outside
// the group's repositories is refused, so a move is no way around the bound, and it stays where it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_with_a_repository_outside_cannot_join_the_group() {
    let _bin = lock_agent_bin().await;
    *TEST_GIT_PROGRAM.lock() = Some("false".into());
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Alpha", &[ALPHA]).await;
    let with_project = create_crewmate(&client, "Aria").await;
    client
        .call(
            "crewmate_update",
            json!({"id": with_project, "project": {"kind": "git", "url": BETA}}),
        )
        .await
        .unwrap();
    let with_trigger = create_crewmate(&client, "Bo").await;
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": with_trigger, "triggers": [github_trigger("acme/beta")]}),
        )
        .await
        .unwrap();

    for id in [&with_project, &with_trigger] {
        let e = client
            .call("crewmate_set_group", json!({"id": id, "group": g}))
            .await
            .unwrap_err();
        let c = coded(&e);
        assert_eq!(c.code, "crew.group.project_outside");
        assert_eq!(
            Value::Object(c.args.clone()),
            json!({"group": g, "project": BETA})
        );
    }
    let groups = client.call("group_list", json!({})).await.unwrap();
    assert_eq!(groups["groups"][0]["members"], json!([]));
    // Out of the group's reach again, it joins.
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": with_trigger, "triggers": []}),
        )
        .await
        .unwrap();
    client
        .call(
            "crewmate_set_group",
            json!({"id": with_trigger, "group": g}),
        )
        .await
        .unwrap();
    *TEST_GIT_PROGRAM.lock() = None;
    client.call("shutdown", json!({})).await.ok();
}

// A group of another host never matches a GitHub automation.
#[tokio::test(flavor = "multi_thread")]
async fn a_group_of_another_host_allows_no_github_automation() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = group(&client, "Gitlab", &["https://gitlab.com/acme/alpha"]).await;
    let id = member(&client, "Aria", &g).await;
    let e = client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [github_trigger("acme/alpha")]}),
        )
        .await
        .unwrap_err();
    assert_eq!(coded(&e).code, "crew.group.project_outside");
    client.call("shutdown", json!({})).await.ok();
}
