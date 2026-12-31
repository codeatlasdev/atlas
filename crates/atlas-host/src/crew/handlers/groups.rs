//! Crew groups (#804): `group_list`, `group_create`, `group_update`, `group_delete` and `crewmate_set_group`, and
//! `group_pause` / `group_resume` (#685).
//! The files and the rules are in `store::groups`; this is what a client sees: replies, coded refusals, the
//! audit and the `group_changed` push. Design: `docs/architecture/crew-autonomous-organizations/crew-groups.md`.

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::super::store::Status;
use super::super::store::groups::{Group, GroupError, GroupLimits};
use super::super::{events, runner};
use super::crewmates::crewmate_json;
use super::status::cancel_running;
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;

pub const NOT_FOUND: &str = "crew.group.not_found";
pub const NAME_TAKEN: &str = "crew.group.name_taken";
pub const NOT_EMPTY: &str = "crew.group.not_empty";
pub const FORBIDDEN: &str = "crew.group.forbidden";
pub const SLOTS_OVER_SERVER: &str = "crew.group.slots_over_server";
pub const PROJECT_OUTSIDE: &str = "crew.group.project_outside";

/// A group command from a crewmate's own connection, to read or to change: a crewmate never moves itself or
/// another between groups (a group will carry the rules and secrets its members get).
pub(crate) fn forbidden() -> Coded {
    Coded::new(FORBIDDEN, json!({}), "only the owner can use crew groups")
}

/// `crew.group.project_outside`: `project` (a normalized repository URL) is not one of the projects of the group `g`,
/// which bounds the repositories of its members' checkouts and GitHub automations (#806).
pub(crate) fn project_outside(g: &Group, project: &str) -> Coded {
    outside(&g.id, &g.name, project)
}

pub(crate) fn outside(id: &str, name: &str, project: &str) -> Coded {
    Coded::new(
        PROJECT_OUTSIDE,
        json!({"group": id, "project": project}),
        format!("{project} is not a repository of group {name}; add it to the group first"),
    )
}

pub(crate) fn name_taken(name: &str) -> Coded {
    Coded::new(
        NAME_TAKEN,
        json!({"name": name}),
        format!("a group named {name} already exists"),
    )
}

pub(crate) fn not_found(id: &str) -> Coded {
    Coded::new(
        NOT_FOUND,
        json!({"id": id}),
        format!("group {id} not found"),
    )
}

/// `crew.group.not_empty`: `name` is the group's, for the sentence; `members` is how many it still has.
pub(crate) fn not_empty(id: &str, name: &str, members: usize) -> Coded {
    Coded::new(
        NOT_EMPTY,
        json!({"id": id, "members": members}),
        format!("group {name} still has {members} member(s); move them out first"),
    )
}

/// `crew.group.slots_over_server` (#807): the groups' `max_agents` add up to `sum`, more than the server's `server`.
pub(crate) fn slots_over_server(sum: usize, server: usize) -> Coded {
    Coded::new(
        SLOTS_OVER_SERVER,
        json!({"sum": sum, "server": server}),
        format!("the groups' max_agents add up to {sum}, more than the server's {server}"),
    )
}

pub(crate) fn failure(e: GroupError) -> Failure {
    match e {
        GroupError::Invalid { field, reason } => {
            invalid_argument(field, "invalid", format!("{field}: {reason}")).into()
        }
        GroupError::NameTaken(name) => name_taken(&name).into(),
        GroupError::NotFound(id) => not_found(&id).into(),
        GroupError::SlotsOverServer { sum, server } => slots_over_server(sum, server).into(),
        // `delete` answers this one itself, with the id and the name it knows.
        e @ (GroupError::NotEmpty(_) | GroupError::NoCrewmate(_)) => e.to_string().into(),
        GroupError::Io(e) => format!("groups: {e}").into(),
    }
}

/// A group as clients read it: the group file's keys (what later items add to the file show up here without a
/// change), `members`, the ids of its crewmates, and `status` (`active` or `paused`, `groups/<id>/status.json`).
pub(crate) fn group_json(hub: &Hub, g: &Group, members: &[String]) -> Value {
    let mut v = serde_json::to_value(g).unwrap_or_default();
    v["members"] = json!(members);
    v["project_keys"] = json!(g.keys().collect::<Vec<_>>());
    v["status"] = json!(hub.crew.store.group_status(&g.id).as_str());
    // What the group carries for its members (#805): the defaults. The instructions are `group_instructions`; a
    // secret is never here, its names are `group_secrets`.
    v["defaults"] = serde_json::to_value(hub.crew.store.group_defaults(&g.id)).unwrap_or_default();
    // Its teams (#698), each with its members; empty for a group that has none.
    v["teams"] = json!(super::org::teams_of(hub, &g.id));
    v
}

pub(crate) fn members_of(hub: &Hub, id: &str) -> Vec<String> {
    hub.crew
        .store
        .group_members()
        .remove(id)
        .unwrap_or_default()
}

/// The group commands. `origin` is who is on the connection (`Hub::origin_of`).
pub(crate) fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    if origin.starts_with("crewmate:") {
        return Err(forbidden().into());
    }
    match cmd {
        HostCmd::GroupList {} => Ok(list(hub)),
        HostCmd::GroupCreate { name, projects } => create(hub, &name, &projects),
        HostCmd::GroupUpdate {
            id,
            name,
            projects,
            max_agents,
            agent_memory_max,
            agent_cpu_max_pct,
            agent_io_read_bps_max,
            agent_io_write_bps_max,
            agent_heavy_hold_minutes,
            mission,
        } => update(
            hub,
            &id,
            name.as_deref(),
            projects.as_deref(),
            LimitsIn {
                max_agents,
                agent_memory_max,
                rates: super::resources::RatesIn {
                    cpu_max_pct: agent_cpu_max_pct,
                    io_read_bps_max: agent_io_read_bps_max,
                    io_write_bps_max: agent_io_write_bps_max,
                    heavy_hold_minutes: agent_heavy_hold_minutes,
                },
                mission,
            },
        ),
        HostCmd::GroupDelete { id } => delete(hub, &id, origin),
        HostCmd::GroupPause { id } => change_status(hub, &id, Status::Paused, origin),
        HostCmd::GroupResume { id } => change_status(hub, &id, Status::Active, origin),
        HostCmd::CrewmateSetGroup { id, group } => set_group(hub, &id, group.as_deref(), origin),
        cmd @ (HostCmd::GroupInstructions { .. }
        | HostCmd::GroupInstructionsSet { .. }
        | HostCmd::GroupSecrets { .. }
        | HostCmd::GroupSecretSet { .. }
        | HostCmd::GroupSecretDelete { .. }
        | HostCmd::GroupDefaultsSet { .. }) => super::group_config::handle(hub, cmd),
        _ => Err("not a group command".into()),
    }
}

/// `GroupList`
fn list(hub: &Hub) -> Value {
    let members = hub.crew.store.group_members();
    let groups: Vec<Value> = hub
        .crew
        .store
        .list_groups()
        .iter()
        .map(|g| group_json(hub, g, members.get(&g.id).map_or(&[][..], Vec::as_slice)))
        .collect();
    json!({ "groups": groups })
}

/// `GroupCreate`
fn create(hub: &Hub, name: &str, projects: &[String]) -> Result<Value, Failure> {
    let g = hub
        .crew
        .store
        .create_group(name, projects)
        .map_err(failure)?;
    hub.crew.audit.record(
        None,
        "group_created",
        json!({"id": g.id, "name": g.name, "projects": g.projects}),
    );
    hub.broadcast(events::group_changed(&g.id));
    Ok(group_json(hub, &g, &[]))
}

/// What `GroupUpdate` changes beside the name and the projects, as the wire says it.
struct LimitsIn {
    max_agents: Option<usize>,
    agent_memory_max: Option<u64>,
    rates: super::resources::RatesIn,
    mission: Option<String>,
}

/// `GroupUpdate`
fn update(
    hub: &Hub,
    id: &str,
    name: Option<&str>,
    projects: Option<&[String]>,
    change: LimitsIn,
) -> Result<Value, Failure> {
    let LimitsIn {
        max_agents,
        agent_memory_max,
        rates,
        mission,
    } = change;
    let rates = rates.check("agent_")?;
    // `0` takes a limit off, like `agent_memory_max` of the crew settings.
    let limits = GroupLimits {
        agent_cpu_max_pct: rates.cpu_max_pct,
        agent_io_read_bps_max: rates.io_read_bps_max,
        agent_io_write_bps_max: rates.io_write_bps_max,
        agent_heavy_hold_minutes: rates.heavy_hold_minutes,
        max_agents: max_agents.map(|n| (n > 0).then_some(n)),
        agent_memory_max: agent_memory_max
            .map(super::super::memory_cap::parse_setting)
            .transpose()
            .map_err(|e| invalid_argument("agent_memory_max", "invalid", e))?,
        // `""` takes it off (blank is none).
        mission: mission.map(Some),
    };
    let (before, g) = hub
        .crew
        .store
        .update_group_with(id, name, projects, limits)
        .map_err(failure)?;
    let changed = |field: &str, from: Value, to: Value| {
        if from != to {
            hub.crew.audit.record(
                None,
                "group_updated",
                json!({"id": g.id, "field": field, "from": from, "to": to}),
            );
        }
    };
    changed("name", json!(before.name), json!(g.name));
    changed("projects", json!(before.projects), json!(g.projects));
    changed("max_agents", json!(before.max_agents), json!(g.max_agents));
    changed("mission", json!(before.mission), json!(g.mission));
    changed(
        "agent_memory_max",
        json!(before.agent_memory_max),
        json!(g.agent_memory_max),
    );
    for (field, from, to) in [
        (
            "agent_cpu_max_pct",
            json!(before.agent_cpu_max_pct),
            json!(g.agent_cpu_max_pct),
        ),
        (
            "agent_io_read_bps_max",
            json!(before.agent_io_read_bps_max),
            json!(g.agent_io_read_bps_max),
        ),
        (
            "agent_io_write_bps_max",
            json!(before.agent_io_write_bps_max),
            json!(g.agent_io_write_bps_max),
        ),
        (
            "agent_heavy_hold_minutes",
            json!(before.agent_heavy_hold_minutes),
            json!(g.agent_heavy_hold_minutes),
        ),
    ] {
        changed(field, from, to);
    }
    // The group's share of the slots, and of the memory, CPU and disk its agents may use, change for the tasks that
    // wait and for the agents that run.
    hub.crew.agent_slots.wake();
    if before.agent_memory_max != g.agent_memory_max || before.rates() != g.rates() {
        super::super::memory_cap::apply(hub);
    }
    hub.broadcast(events::group_changed(&g.id));
    Ok(group_json(hub, &g, &members_of(hub, &g.id)))
}

/// `GroupDelete`: refused while the group has members (`crew.group.not_empty`).
fn delete(hub: &Hub, id: &str, origin: &str) -> Result<Value, Failure> {
    let g = hub.crew.store.load_group(id).map_err(failure)?;
    // The group's directory, and the teams in it, go with it; a team's policy file is elsewhere and stays (team ids are
    // never reused: what is left binds nobody).
    let teams = hub.crew.store.list_teams(id);
    hub.crew.store.delete_group(id).map_err(|e| match e {
        GroupError::NotEmpty(members) => not_empty(id, &g.name, members).into(),
        e => failure(e),
    })?;
    // The scope of each of its teams goes with them (nobody is left to read it), and so does a record that was stored
    // under the group's own id when `team` meant the group (#1086): no team is called by it any more.
    for key in teams.iter().map(|t| &t.id).chain([&g.id]) {
        hub.crew
            .knowledge
            .drop_scope(&crate::crew::knowledge::scope::Scope::Team(key.clone()));
    }
    for t in &teams {
        hub.crew.audit.record(
            None,
            "team_deleted",
            json!({"id": t.id, "group": g.id, "name": t.name, "with_group": true}),
        );
    }
    hub.crew
        .audit
        .record(None, "group_deleted", json!({"id": g.id, "name": g.name}));
    hub.broadcast(events::group_changed(&g.id));
    crate::crew::members::project_gone(hub, &g.id, origin);
    Ok(json!({}))
}

/// `GroupPause` / `GroupResume`: store the status first (a worker that pops between this and the cancel sees the
/// hold), then end the running task of every member (`cancelled`, error `paused`) or start the queues again.
/// Idempotent (a phone button can be tapped twice): the second one changes and audits nothing.
fn change_status(hub: &Hub, id: &str, to: Status, origin: &str) -> Result<Value, Failure> {
    let store = &hub.crew.store;
    let g = store.load_group(id).map_err(failure)?;
    let before = store.group_status(id);
    store.set_group_status(id, to).map_err(failure)?;
    let members = members_of(hub, id);
    if to != Status::Active {
        for m in &members {
            cancel_running(hub, m);
        }
    } else if before != Status::Active {
        runner::resume_all(hub);
    }
    if (to == Status::Active) != (before == Status::Active) {
        let kind = if to == Status::Active {
            "group_resumed"
        } else {
            "group_paused"
        };
        hub.crew.audit.record(
            None,
            kind,
            json!({"id": g.id, "name": g.name, "from": before.as_str(), "device": origin}),
        );
        hub.broadcast(events::group_changed(id));
        for m in &members {
            hub.broadcast(events::crewmate_updated(m));
        }
    }
    Ok(group_json(hub, &g, &members))
}

/// `CrewmateSetGroup`: `group` of `None` is the default group. Moving a crewmate into a paused group holds it at
/// once (its running task is cancelled, error `paused`); moving it out of one lets its queue run, if its own
/// status allows.
fn set_group(hub: &Hub, id: &str, group: Option<&str>, origin: &str) -> Result<Value, Failure> {
    let store = &hub.crew.store;
    // A team is of one group: leaving the group leaves the team, and its rules stop binding. From a phone that is refused
    // when the team has rules (`crew.org.policy_bound`).
    if store.group_of(id).as_deref() != group {
        super::org::leave_allowed(hub, id, origin)?;
    }
    // A member's checkout and automations are inside its group's repositories: a move is no way around that.
    if let Some(g) = group {
        let g = store.load_group(g).map_err(failure)?;
        let crewmate = store
            .load_crewmate(id)
            .map_err(|_| failure(GroupError::NoCrewmate(id.to_string())))?;
        if let Some(outside) = g.outside(crewmate.project.as_ref(), &crewmate.triggers) {
            return Err(project_outside(&g, &outside).into());
        }
    }
    // Its secrets, as its readers scrub with them, are about to change: what it wrote to shared scopes goes back to the owner.
    if store.group_of(id).as_deref() != group {
        super::super::knowledge::writer_removed(hub, id, super::super::knowledge::WRITER_MOVED);
    }
    let before = store.assign_group(id, group).map_err(failure)?;
    // The mark is of the group it was made in: moving out of it takes the mark off.
    if before.as_deref() != group {
        store.clear_first_mate_of(id, None);
    }
    let crewmate = store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let after = group.map(str::to_string);
    if before != after {
        let paused = |g: &Option<String>| {
            g.as_deref()
                .is_some_and(|g| store.group_status(g) != Status::Active)
        };
        if paused(&after) && !paused(&before) {
            cancel_running(hub, id);
        } else if paused(&before) && !paused(&after) {
            runner::resume_all(hub);
        }
        hub.crew.audit.record(
            Some(id),
            "config_changed",
            json!({"field": "group", "from": before, "to": after}),
        );
        hub.broadcast(events::crewmate_updated(id));
        for g in [&before, &after].into_iter().flatten() {
            hub.broadcast(events::group_changed(g));
        }
    }
    Ok(crewmate_json(hub, crewmate))
}
