//! Teams and where a crewmate sits (#698): `team_create`, `team_update`, `team_delete`, `crewmate_org_set` and
//! `crewmate_org_allow_delegation`. The files and the rules are in `store::org`; this is what a client sees: replies,
//! coded refusals, the audit and the pushes. Design: `docs/architecture/crew-autonomous-organizations/organization.md`.

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::super::policy::delegation::{Delegation, Pair};
use super::super::policy::{self, Effect, Scope, rule};
use super::super::store::org::{MAX_CHAIN, OrgChange, OrgError, Team};
use super::super::{actor::Actor, events};
use super::crewmates::crewmate_json;
use super::groups::failure as group_failure;
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;

pub const TEAM_NOT_FOUND: &str = "crew.team.not_found";
pub const TEAM_NAME_TAKEN: &str = "crew.team.name_taken";
pub const TEAM_NOT_EMPTY: &str = "crew.team.not_empty";
pub const FORBIDDEN: &str = "crew.org.forbidden";
pub const NO_GROUP: &str = "crew.org.no_group";
pub const CROSS_GROUP: &str = "crew.org.cross_group";
pub const SELF_REPORT: &str = "crew.org.self";
pub const CYCLE: &str = "crew.org.cycle";
pub const TOO_DEEP: &str = "crew.org.too_deep";
pub const POLICY_BOUND: &str = "crew.org.policy_bound";

/// A team or organization command from a crewmate's own connection: where a crewmate sits is the owner's to say, never
/// its own (an agent can rename itself with `set_profile`; it cannot move itself).
pub(crate) fn forbidden() -> Coded {
    Coded::new(
        FORBIDDEN,
        json!({}),
        "only the owner can change teams and where a crewmate sits",
    )
}

/// A phone is asked to unbind a team's rules (move a member out, delete the team): those are the owner's, from the desktop.
pub(crate) fn policy_bound(team: &str) -> Coded {
    Coded::new(
        POLICY_BOUND,
        json!({"team": team}),
        format!("team {team} has policy rules or a budget: change this on the desktop"),
    )
}

/// Whether team `team`'s policy file holds rules or a budget, or cannot be read (what binds its members is not for a phone
/// to unbind).
pub(crate) fn has_policy(hub: &Hub, team: &str) -> bool {
    match hub.crew.policy.load(&Scope::Team(team.to_string())) {
        policy::Loaded::Missing => false,
        policy::Loaded::Ok(f) => !f.rules.is_empty() || f.budget.is_some(),
        policy::Loaded::Unreadable(_) => true,
    }
}

/// A phone leaving a team whose rules bind: refused. `team` is the team the crewmate is in now (a place that cannot be read
/// is read as bound). The desktop, and a phone leaving a team without rules, pass.
pub(crate) fn leave_allowed(hub: &Hub, crewmate: &str, origin: &str) -> Result<(), Failure> {
    if !origin.starts_with("phone:") {
        return Ok(());
    }
    match hub.crew.store.try_team_of(crewmate) {
        Ok(None) => Ok(()),
        Ok(Some(team)) if !has_policy(hub, &team) => Ok(()),
        Ok(Some(team)) => Err(policy_bound(&team).into()),
        Err(_) => Err(policy_bound("").into()),
    }
}

pub(crate) fn team_not_found(id: &str) -> Coded {
    Coded::new(
        TEAM_NOT_FOUND,
        json!({"id": id}),
        format!("team {id} not found"),
    )
}

pub(crate) fn team_name_taken(name: &str) -> Coded {
    Coded::new(
        TEAM_NAME_TAKEN,
        json!({"name": name}),
        format!("a team named {name} already exists in the group"),
    )
}

/// `members` is how many it still has.
pub(crate) fn team_not_empty(id: &str, members: usize) -> Coded {
    Coded::new(
        TEAM_NOT_EMPTY,
        json!({"id": id, "members": members}),
        format!("team {id} still has {members} member(s); move them out first"),
    )
}

pub(crate) fn no_group(id: &str) -> Coded {
    Coded::new(
        NO_GROUP,
        json!({"id": id}),
        format!("crewmate {id} is in no group: create a group to use teams, then move it in"),
    )
}

pub(crate) fn cross_group(field: &str, id: &str) -> Coded {
    Coded::new(
        CROSS_GROUP,
        json!({"field": field, "id": id}),
        format!("{field}: {id} is not a crewmate of this crewmate's group"),
    )
}

pub(crate) fn self_report() -> Coded {
    Coded::new(SELF_REPORT, json!({}), "a crewmate cannot report to itself")
}

pub(crate) fn cycle(chain: &[String]) -> Coded {
    Coded::new(
        CYCLE,
        json!({"chain": chain}),
        format!("that would make a cycle: {}", chain.join(" -> ")),
    )
}

pub(crate) fn too_deep() -> Coded {
    Coded::new(
        TOO_DEEP,
        json!({"max": MAX_CHAIN}),
        format!("a chain of managers is at most {MAX_CHAIN} long"),
    )
}

fn failure(e: OrgError) -> Failure {
    match e {
        OrgError::Invalid { field, reason } => {
            invalid_argument(field, "invalid", format!("{field}: {reason}")).into()
        }
        OrgError::TeamNotFound(id) => team_not_found(&id).into(),
        OrgError::TeamNameTaken(name) => team_name_taken(&name).into(),
        // `team_delete` answers this one itself, with the id it knows.
        e @ OrgError::TeamNotEmpty(_) => e.to_string().into(),
        OrgError::NoGroup(id) => no_group(&id).into(),
        OrgError::CrossGroup { field, id } => cross_group(field, &id).into(),
        OrgError::SelfReport => self_report().into(),
        OrgError::Cycle(chain) => cycle(&chain).into(),
        OrgError::TooDeep => too_deep().into(),
        OrgError::NoCrewmate(id) => format!("crewmate {id} not found").into(),
        OrgError::Group(e) => group_failure(e),
        OrgError::Io(e) => format!("organization: {e}").into(),
    }
}

/// A team as clients read it: the file's keys, its group, its members and a summary of its policy (counts: the rules are
/// `crew_policy_get`'s).
pub(crate) fn team_json(hub: &Hub, group: &str, team: &Team, members: &[String]) -> Value {
    let mut v = serde_json::to_value(team).unwrap_or_default();
    v["group"] = json!(group);
    v["members"] = json!(members);
    v["policy"] = match hub.crew.policy.load(&Scope::Team(team.id.clone())) {
        policy::Loaded::Missing => json!({"rules": 0, "budget": false}),
        policy::Loaded::Ok(f) => json!({"rules": f.rules.len(), "budget": f.budget.is_some()}),
        policy::Loaded::Unreadable(e) => json!({"rules": 0, "budget": false, "error": e}),
    };
    v
}

/// The teams of a group for `group_list`, each with its members.
pub(crate) fn teams_of(hub: &Hub, group: &str) -> Vec<Value> {
    let teams = hub.crew.store.list_teams(group);
    if teams.is_empty() {
        return vec![];
    }
    let snap = hub.crew.store.org_snapshot();
    teams
        .iter()
        .map(|t| team_json(hub, group, t, &snap.team_members(&t.id)))
        .collect()
}

pub(crate) fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.crew_host {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    if origin.starts_with("crewmate:") {
        return Err(forbidden().into());
    }
    match cmd {
        HostCmd::TeamCreate {
            group,
            name,
            mission,
        } => team_create(hub, &group, &name, mission.as_deref(), origin),
        HostCmd::TeamUpdate { id, name, mission } => team_update(
            hub,
            &id,
            name.as_deref(),
            mission.as_ref().map(Option::as_deref),
            origin,
        ),
        HostCmd::TeamDelete { id } => team_delete(hub, &id, origin),
        HostCmd::CrewmateOrgSet {
            id,
            team,
            reports_to,
            charter,
        } => org_set(
            hub,
            &id,
            OrgChange {
                team,
                reports_to,
                charter,
            },
            origin,
        ),
        HostCmd::CrewmateOrgAllowDelegation { id, to } => allow_delegation(hub, &id, &to, origin),
        _ => Err("not an organization command".into()),
    }
}

fn team_create(
    hub: &Hub,
    group: &str,
    name: &str,
    mission: Option<&str>,
    origin: &str,
) -> Result<Value, Failure> {
    let team = hub
        .crew
        .store
        .create_team(group, name, mission)
        .map_err(failure)?;
    hub.crew.audit.record(
        None,
        "team_created",
        json!({"id": team.id, "group": group, "name": team.name, "mission": team.mission, "by": origin, "actor": Actor::from_origin(origin).to_value()}),
    );
    hub.broadcast(events::group_changed(group));
    Ok(team_json(hub, group, &team, &[]))
}

fn team_update(
    hub: &Hub,
    id: &str,
    name: Option<&str>,
    mission: Option<Option<&str>>,
    origin: &str,
) -> Result<Value, Failure> {
    let (group, before, team) = hub
        .crew
        .store
        .update_team(id, name, mission)
        .map_err(failure)?;
    for (field, from, to) in [
        ("name", json!(before.name), json!(team.name)),
        ("mission", json!(before.mission), json!(team.mission)),
    ] {
        if from != to {
            hub.crew.audit.record(
                None,
                "team_updated",
                json!({"id": id, "group": group, "field": field, "from": from, "to": to, "by": origin, "actor": Actor::from_origin(origin).to_value()}),
            );
        }
    }
    hub.broadcast(events::group_changed(&group));
    let members = hub.crew.store.team_members(id);
    Ok(team_json(hub, &group, &team, &members))
}

/// A team that has no members goes. Its policy file stays on disk: team ids are never reused, so what is left binds nobody,
/// and the owner's rules are not lost with a click (a phone may not delete a team that has them: `crew.org.policy_bound`).
fn team_delete(hub: &Hub, id: &str, origin: &str) -> Result<Value, Failure> {
    if origin.starts_with("phone:") && has_policy(hub, id) {
        return Err(policy_bound(id).into());
    }
    let (group, team) = hub.crew.store.delete_team(id).map_err(|e| match e {
        OrgError::TeamNotEmpty(members) => team_not_empty(id, members).into(),
        e => failure(e),
    })?;
    hub.crew.audit.record(
        None,
        "team_deleted",
        json!({"id": team.id, "group": group, "name": team.name, "by": origin, "actor": Actor::from_origin(origin).to_value()}),
    );
    // Its organization memory goes with it: no member is left to read it, and ids are never reused.
    hub.crew
        .knowledge
        .drop_scope(&crate::crew::knowledge::scope::Scope::Team(team.id.clone()));
    hub.broadcast(events::group_changed(&group));
    Ok(json!({}))
}

fn org_set(hub: &Hub, id: &str, change: OrgChange, origin: &str) -> Result<Value, Failure> {
    // A phone may put a crewmate in a team (more rules bind it), not take it out of one whose rules bind.
    if let Some(to) = &change.team
        && hub.crew.store.try_team_of(id).as_ref() != Ok(to)
    {
        leave_allowed(hub, id, origin)?;
    }
    let (before, after) = hub.crew.store.set_org(id, change).map_err(failure)?;
    if before != after {
        hub.crew.audit.record(
            Some(id),
            "config_changed",
            json!({"field": "org", "from": before, "to": after, "by": origin, "actor": Actor::from_origin(origin).to_value()}),
        );
        hub.broadcast(events::crewmate_updated(id));
        // Members of a team, and the graph, are read with the group.
        if let Some(group) = hub.crew.store.group_of(id) {
            hub.broadcast(events::group_changed(&group));
        }
    }
    let crewmate = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    Ok(crewmate_json(hub, crewmate))
}

/// The id of the pair a crewmate's edge writes: readable in the audit, within the policy file's 64 characters, and never
/// one that another rule already has.
fn pair_id(taken: &[Pair], from: &str, to: &str) -> String {
    let short = |s: &str| s.chars().take(12).collect::<String>();
    let base = format!("org.{}.{}", short(from), short(to));
    let mut id = base.clone();
    let mut n = 2;
    while taken.iter().any(|p| p.id == id) {
        id = format!("{base}.{n}");
        n += 1;
    }
    id
}

/// `CrewmateOrgAllowDelegation`: the owner's explicit step from an edge to a delegation rule (Q26: `reports_to` implies
/// none). Pairs are `allow` rules in the crew's `delegation` section; a pair that already has a rule of its own is left
/// as the owner wrote it (and named in `kept`).
fn allow_delegation(hub: &Hub, id: &str, to: &str, origin: &str) -> Result<Value, Failure> {
    let bad = |text: String| Failure::from(invalid_argument("to", "invalid", text));
    let store = &hub.crew.store;
    if store.load_crewmate(id).is_err() {
        return Err(format!("crewmate {id} not found").into());
    }
    let snap = store.org_snapshot();
    let pairs: Vec<(String, String)> = match to {
        "reports" => snap
            .reports_of(id)
            .into_iter()
            .map(|r| (id.to_string(), r))
            .collect(),
        "manager" => snap
            .org(id)
            .reports_to
            .into_iter()
            .map(|m| (id.to_string(), m))
            .collect(),
        other => {
            return Err(bad(format!("to is reports or manager, not {other:?}")));
        }
    };
    // Read, edited and written back under one hold (`PolicyStore::write_lock`).
    let _write = hub.crew.policy.write_lock();
    let mut file = match hub.crew.policy.load(&Scope::Crew) {
        policy::Loaded::Ok(f) => f,
        // tree-access: builds the in-memory policy file value; nothing is opened here (the store writes it)
        policy::Loaded::Missing => rule::File::new(vec![]),
        policy::Loaded::Unreadable(e) => {
            return Err(invalid_argument(
                "rules",
                "unreadable",
                format!("the crew's policy file cannot be read ({e}): repair it with crew_policy_set first"),
            )
            .into());
        }
    };
    let was = file.delegation.clone();
    let mut section: Delegation = was.clone().unwrap_or_default();
    let (mut written, mut kept) = (vec![], vec![]);
    for (from, target) in pairs {
        if let Some(own) = section
            .rules
            .iter()
            .find(|p| p.from == from && p.to == target)
        {
            kept.push(own.id.clone());
            continue;
        }
        let rule_id = pair_id(&section.rules, &from, &target);
        section.rules.push(Pair {
            id: rule_id.clone(),
            from,
            to: target,
            effect: Effect::Allow,
            reason: String::new(),
        });
        written.push(rule_id);
    }
    if written.is_empty() {
        return Ok(json!({"rules": written, "kept": kept}));
    }
    section.check().map_err(|e| {
        Failure::from(invalid_argument(
            "delegation",
            "invalid",
            format!("delegation: {e}"),
        ))
    })?;
    file.delegation = Some(section);
    file.check(false)
        .map_err(|e| Failure::from(invalid_argument("delegation", "invalid", e)))?;
    hub.crew
        .policy
        .save(&Scope::Crew, &file)
        .map_err(|e| format!("policy: {e}"))?;
    hub.crew.audit.record(
        None,
        "config_changed",
        json!({
            "field": "policy",
            "scope": "crew",
            "section": "delegation",
            "source": "org",
            "crewmate": id,
            "direction": to,
            "rule_ids": written,
            "delegation_changed": true,
            "delegation": file.delegation,
            "was_delegation": was,
            "by": origin,
            "actor": Actor::from_origin(origin).to_value(),
        }),
    );
    Ok(json!({"rules": written, "kept": kept}))
}
