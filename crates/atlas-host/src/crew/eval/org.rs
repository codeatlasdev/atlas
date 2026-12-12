//! Scenario H, the organization and its departments (R1, #698): what an owner client reads from the wire.
//!
//! The commands are the owner's own (`group_*`, `team_create`, `crewmate_org_set`), called through hostd's handlers on
//! a scratch hub, and what is checked is what `group_list` and `crewmate_list` answer: the replies every client renders.

use serde_json::{Value, json};

use super::{Check, KAI, PAT, World, expect};
use crate::crew::handlers::{crewmates, groups, org};
use crate::protocol::HostCmd;

const OWNER: &str = "owner";

fn host(cmd: &str, args: Value) -> Result<HostCmd, String> {
    serde_json::from_value(json!({"cmd": cmd, "args": args})).map_err(|e| format!("{cmd}: {e}"))
}

fn group_cmd(w: &World, cmd: &str, args: Value) -> Result<Value, String> {
    groups::handle(&w.hub, host(cmd, args)?, OWNER).map_err(String::from)
}

fn org_cmd(w: &World, cmd: &str, args: Value) -> Result<Value, String> {
    org::handle(&w.hub, host(cmd, args)?, OWNER).map_err(String::from)
}

fn id_of(v: &Value) -> Result<String, String> {
    Ok(v["id"]
        .as_str()
        .ok_or_else(|| format!("no id in {v}"))?
        .to_string())
}

/// The group "Payments" with a mission, the team "Reviewers" in it, Pat (the manager) and Kai (a reviewer reporting to
/// Pat, with a charter) in the group and in no team and in the team respectively, and Omar in no group.
/// Returns the world, the group's id and the team's.
fn payments() -> Result<(World, String, String), String> {
    let w = World::new().map_err(|e| e.to_string())?;
    let g = id_of(&group_cmd(&w, "group_create", json!({"name": "Payments"}))?)?;
    group_cmd(
        &w,
        "group_update",
        json!({"id": g, "mission": "Keep money moving"}),
    )?;
    for id in [PAT, KAI] {
        group_cmd(&w, "crewmate_set_group", json!({"id": id, "group": g}))?;
    }
    let team = id_of(&org_cmd(
        &w,
        "team_create",
        json!({"group": g, "name": "Reviewers", "mission": "Nothing merges unreviewed"}),
    )?)?;
    org_cmd(
        &w,
        "crewmate_org_set",
        json!({
            "id": KAI, "team": team, "reports_to": PAT,
            "charter": {"mission": "Review payment changes", "owns": ["services/payments/**"], "escalation": "Ask Pat"},
        }),
    )?;
    Ok((w, g, team))
}

fn listed<'a>(list: &'a Value, key: &str, id: &str) -> Result<&'a Value, String> {
    list[key]
        .as_array()
        .and_then(|a| a.iter().find(|e| e["id"] == id))
        .ok_or_else(|| format!("{id} is not in {key}: {list}"))
}

/// Organization: the group answers with its name, its mission and its members, and each crewmate with where it sits
/// (its team, who it reports to, its charter) and nothing of the kind when it sits nowhere.
pub(super) fn h1() -> Check {
    let (w, g, team) = payments()?;
    let groups = group_cmd(&w, "group_list", json!({}))?;
    let entry = listed(&groups, "groups", &g)?;
    let members: Vec<&str> = entry["members"]
        .as_array()
        .map(|m| m.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    expect(
        entry["name"] == "Payments"
            && entry["mission"] == "Keep money moving"
            && members.len() == 2
            && members.contains(&PAT)
            && members.contains(&KAI),
        || format!("the group reads as {entry}"),
    )?;
    let crew = crewmates::list(&w.hub)?;
    let kai = listed(&crew, "crewmates", KAI)?;
    let place = &kai["org"];
    expect(
        place["team"] == team.as_str()
            && place["reports_to"] == PAT
            && place["charter"]["mission"] == "Review payment changes"
            && place["charter"]["owns"] == json!(["services/payments/**"])
            && place["charter"]["escalation"] == "Ask Pat",
        || format!("Kai sits at {place}"),
    )?;
    // The manager reports to nobody, and a crewmate who was never placed has no `org` at all.
    let pat = listed(&crew, "crewmates", PAT)?;
    expect(pat["org"].is_null(), || {
        format!("Pat has a place: {}", pat["org"])
    })?;
    let omar = listed(&crew, "crewmates", "omp-1")?;
    expect(omar["org"].is_null(), || {
        format!("Omar has a place: {}", omar["org"])
    })
}

/// Departments: the group lists its teams with their mission, their members and a summary of their policy, a team holds
/// only the crewmates that are in its group now, and another group has none of them.
pub(super) fn h2() -> Check {
    let (w, g, team) = payments()?;
    let other = id_of(&group_cmd(&w, "group_create", json!({"name": "Web"}))?)?;
    let groups = group_cmd(&w, "group_list", json!({}))?;
    let teams = listed(&groups, "groups", &g)?["teams"].clone();
    let t = teams
        .as_array()
        .and_then(|a| a.first())
        .ok_or("the group lists no team")?;
    expect(
        teams.as_array().is_some_and(|a| a.len() == 1)
            && t["id"] == team.as_str()
            && t["name"] == "Reviewers"
            && t["mission"] == "Nothing merges unreviewed"
            && t["members"] == json!([KAI])
            && t["policy"] == json!({"rules": 0, "budget": false}),
        || format!("the team reads as {t}"),
    )?;
    expect(
        listed(&groups, "groups", &other)?["teams"]
            .as_array()
            .is_some_and(Vec::is_empty),
        || "another group lists the team".into(),
    )?;
    // Kai leaves the group: it is not a member of a team of a group it is no longer in.
    group_cmd(&w, "crewmate_set_group", json!({"id": KAI, "group": null}))?;
    let after = group_cmd(&w, "group_list", json!({}))?;
    let members = &listed(&after, "groups", &g)?["teams"][0]["members"];
    expect(members == &json!([]), || {
        format!("a crewmate that left the group is still in its team: {members}")
    })
}
