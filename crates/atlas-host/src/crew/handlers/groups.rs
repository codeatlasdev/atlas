//! Crew groups (#804): `group_list`, `group_create`, `group_update`, `group_delete` and `crewmate_set_group`.
//! The files and the rules are in `store::groups`; this is what a client sees: replies, coded refusals, the
//! audit and the `group_changed` push. Design: `docs/architecture/crew-autonomous-organizations/crew-groups.md`.

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::super::events;
use super::super::store::groups::{Group, GroupError};
use super::crewmates::crewmate_json;
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;

pub const NOT_FOUND: &str = "crew.group.not_found";
pub const NAME_TAKEN: &str = "crew.group.name_taken";
pub const NOT_EMPTY: &str = "crew.group.not_empty";
pub const FORBIDDEN: &str = "crew.group.forbidden";

/// A group change from a crewmate's own connection: a crewmate never moves itself or another between groups
/// (a group will carry the rules and secrets its members get).
pub(crate) fn forbidden() -> Coded {
    Coded::new(
        FORBIDDEN,
        json!({}),
        "only the owner can change crew groups",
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

fn failure(e: GroupError) -> Failure {
    match e {
        GroupError::Invalid { field, reason } => {
            invalid_argument(field, "invalid", format!("{field}: {reason}")).into()
        }
        GroupError::NameTaken(name) => name_taken(&name).into(),
        GroupError::NotFound(id) => not_found(&id).into(),
        // `delete` answers this one itself, with the id and the name it knows.
        e @ (GroupError::NotEmpty(_) | GroupError::NoCrewmate(_)) => e.to_string().into(),
        GroupError::Io(e) => format!("groups: {e}").into(),
    }
}

/// A group as clients read it: the group file's keys (what later items add to the file show up here without a
/// change) and `members`, the ids of its crewmates.
fn group_json(g: &Group, members: &[String]) -> Value {
    let mut v = serde_json::to_value(g).unwrap_or_default();
    v["members"] = json!(members);
    v
}

fn members_of(hub: &Hub, id: &str) -> Vec<String> {
    hub.crew
        .store
        .group_members()
        .remove(id)
        .unwrap_or_default()
}

/// The group commands. `origin` is who is on the connection (`Hub::origin_of`).
pub(crate) fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.crew_host {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    if origin.starts_with("crewmate:") {
        return Err(forbidden().into());
    }
    match cmd {
        HostCmd::GroupList {} => Ok(list(hub)),
        HostCmd::GroupCreate { name, projects } => create(hub, &name, &projects),
        HostCmd::GroupUpdate { id, name, projects } => {
            update(hub, &id, name.as_deref(), projects.as_deref())
        }
        HostCmd::GroupDelete { id } => delete(hub, &id),
        HostCmd::CrewmateSetGroup { id, group } => set_group(hub, &id, group.as_deref()),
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
        .map(|g| group_json(g, members.get(&g.id).map_or(&[][..], Vec::as_slice)))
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
    Ok(group_json(&g, &[]))
}

/// `GroupUpdate`
fn update(
    hub: &Hub,
    id: &str,
    name: Option<&str>,
    projects: Option<&[String]>,
) -> Result<Value, Failure> {
    let before = hub.crew.store.load_group(id).map_err(failure)?;
    let g = hub
        .crew
        .store
        .update_group(id, name, projects)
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
    hub.broadcast(events::group_changed(&g.id));
    Ok(group_json(&g, &members_of(hub, &g.id)))
}

/// `GroupDelete`: refused while the group has members (`crew.group.not_empty`).
fn delete(hub: &Hub, id: &str) -> Result<Value, Failure> {
    let g = hub.crew.store.load_group(id).map_err(failure)?;
    hub.crew.store.delete_group(id).map_err(|e| match e {
        GroupError::NotEmpty(members) => not_empty(id, &g.name, members).into(),
        e => failure(e),
    })?;
    hub.crew
        .audit
        .record(None, "group_deleted", json!({"id": g.id, "name": g.name}));
    hub.broadcast(events::group_changed(&g.id));
    Ok(json!({}))
}

/// `CrewmateSetGroup`: `group` of `None` is the default group.
fn set_group(hub: &Hub, id: &str, group: Option<&str>) -> Result<Value, Failure> {
    let store = &hub.crew.store;
    let before = store.group_of(id);
    store.assign_group(id, group).map_err(failure)?;
    let crewmate = store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let after = store.group_of(id);
    if before != after {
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
