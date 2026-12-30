//! `member_list`, `member_add`, `member_set`, `member_remove` and `member_assign` (#1254): the owner's commands on the people of
//! a crew server. The changing ones need `Ability::Members` (the owner), which [`super::authorize`] already decided; the
//! owner is also the only one who can reach them from a phone's own request path (`mobile::required_scope` refuses the
//! changing ones outright).
//!
//! The People screen (#1314) adds what every member may do about themselves: `member_list` (the owner sees everyone's devices,
//! a member the people and only their own devices), `member_leave` and `member_device_revoke` (their own devices only). Those
//! three are decided here, by who the connection's origin is, because the ability table only knows roles.
//!
//! `member_add {projects}` and `member_project_set` make and change the people who are here for some projects only.

use serde_json::{Value, json};

use super::{
    Ability, Member, NOT_FOUND, OWNER, OWNER_FIXED, ProjectRole, Role, abilities_view, roles_view,
};
use crate::crew::actor::Actor;
use crate::crew::now_s;
use crate::crew::store::GithubUser;
use crate::mobile::{ALL_SCOPES, Scope};
use crate::protocol::{Failure, HostCmd, invalid_argument};
use crate::server::Hub;
use atlas_core::progress::Coded;

/// The longest name a member has, in characters.
const MAX_NAME: usize = 64;

pub(crate) fn handle(hub: &Hub, cmd: HostCmd, origin: &str) -> Result<Value, Failure> {
    if !hub.hosts_crew() {
        return Err("this computer is not a crew server (atlas crew install)".into());
    }
    match cmd {
        HostCmd::MemberList {} => Ok(list(hub, origin)),
        HostCmd::MemberLeave {} => leave(hub, origin),
        HostCmd::MemberDeviceRevoke { node_id } => revoke_device(hub, &node_id, origin),
        HostCmd::MemberAdd {
            name,
            role,
            github,
            projects,
        } => add(hub, name, role.as_deref(), github, &projects, origin),
        HostCmd::MemberProjectSet {
            id,
            group,
            role,
            dry_run,
        } => project_set(hub, &id, &group, role.as_deref(), dry_run, origin),
        HostCmd::MemberSet {
            id,
            name,
            role,
            github,
        } => set(hub, &id, name, role.as_deref(), github, origin),
        HostCmd::MemberRemove { id } => remove(hub, &id, origin, false),
        HostCmd::MemberAssign { id, node_id } => assign(hub, &id, &node_id, origin),
        HostCmd::MemberPrefs {} => Ok(prefs(hub, origin)),
        HostCmd::MemberPrefsSet { notify, follows } => prefs_set(hub, origin, notify, follows),
        _ => Err("not a member command".into()),
    }
}

/// `crew.member.not_found`.
pub(crate) fn not_found(id: &str) -> Coded {
    Coded::new(
        NOT_FOUND,
        json!({"id": id}),
        format!("member {id} not found"),
    )
}

/// `crew.member.owner_fixed`: `what` is `role` or `membership`.
pub(crate) fn owner_fixed(what: &str) -> Coded {
    Coded::new(
        OWNER_FIXED,
        json!({"what": what}),
        format!("the owner's {what} cannot be changed: a crew has one owner"),
    )
}

/// A member as a client reads them: the record, when they were last active (the most recent of their devices, revoked ones
/// included) and, when `devices` is true, the devices that are still theirs: `{node_id, name, paired_at, connected, kind?,
/// last_seen?}`. `all` is `Mobile::devices_view`.
fn view_of(hub: &Hub, all: &[Value], m: &Member, devices: bool) -> Value {
    let theirs = |d: &&Value| d["member"].as_str().unwrap_or(OWNER) == m.id;
    let last_active = all
        .iter()
        .filter(theirs)
        .filter_map(|d| d["last_seen"].as_u64())
        .max();
    let mut v = serde_json::to_value(m).unwrap_or(Value::Null);
    if !m.projects.is_empty() {
        v["projects"] = projects_view(hub, &m.projects);
    }
    if devices {
        let live: Vec<Value> = all
            .iter()
            .filter(theirs)
            .filter(|d| d["revoked"] != true)
            .map(|d| {
                let mut o = json!({
                    "node_id": d["node_id"],
                    "name": d["name"],
                    "paired_at": d["paired_at"],
                    "connected": d["connected"],
                });
                for k in ["kind", "last_seen"] {
                    if !d[k].is_null() {
                        o[k] = d[k].clone();
                    }
                }
                o
            })
            .collect();
        v["devices"] = Value::Array(live);
    }
    if let Some(t) = last_active {
        v["last_active"] = json!(t);
    }
    // How a person can be reached: nothing here and the owner reads "has no channel linked" (their cards are still in
    // Needs you).
    v["channels"] = channels(hub, &m.id);
    v
}

/// Projects of a person as a client reads them: `[{group, name, role}]`; `name` is absent for a group that cannot be read.
pub(super) fn projects_view(hub: &Hub, projects: &[ProjectRole]) -> Value {
    projects
        .iter()
        .map(|p| {
            let mut v = json!(p);
            if let Ok(g) = hub.crew.store.load_group(&p.group) {
                v["name"] = json!(g.name);
            }
            v
        })
        .collect()
}

/// How many Telegram chats and push phones tell `id` things.
fn channels(hub: &Hub, id: &str) -> Value {
    let push = hub
        .crew
        .push_tokens
        .lock()
        .iter()
        .filter(|t| crate::crew::routing::person_of_node(hub, &t.node_id) == id)
        .count();
    json!({"telegram": hub.crew.telegram.chats_of(id).len(), "push": push})
}

/// `member_prefs`: what the caller hears and follows.
fn prefs(hub: &Hub, origin: &str) -> Value {
    let id = super::member_of(hub, origin).unwrap_or_else(|| OWNER.to_string());
    let m = hub.crew.members.get(&id).unwrap_or_else(Member::owner);
    json!({
        "member": id,
        "owner": id == OWNER,
        "name": m.name,
        "notify": m.notify,
        "follows": m.follows,
        "channels": channels(hub, &id),
    })
}

/// The most things one person follows.
const MAX_FOLLOWS: usize = 200;

/// `member_prefs_set`: the caller's own `notify` and `follows`.
fn prefs_set(
    hub: &Hub,
    origin: &str,
    notify: Option<Option<Value>>,
    follows: Option<Vec<String>>,
) -> Result<Value, Failure> {
    let id = super::member_of(hub, origin).unwrap_or_else(|| OWNER.to_string());
    if id == OWNER {
        return Err(invalid_argument(
            "notify",
            "owner",
            "the owner's notifications are the server's: change them with crew_policy_set {notify}",
        )
        .into());
    }
    let notify = notify
        .map(|n| {
            n.map(|v| {
                let p: crate::crew::notify::policy::Policy =
                    serde_json::from_value(v).map_err(|e| {
                        Failure::from(invalid_argument("notify", "invalid", e.to_string()))
                    })?;
                p.check_member()
                    .map_err(|e| Failure::from(invalid_argument("notify", "invalid", e)))?;
                Ok::<_, Failure>(p)
            })
            .transpose()
        })
        .transpose()?;
    let follows = follows
        .map(|list| {
            let valid = |f: &String| {
                f.split_once(':').is_some_and(|(kind, rest)| {
                    matches!(kind, "crewmate" | "task")
                        && !rest.is_empty()
                        && rest.len() <= 64
                        && rest
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                })
            };
            if list.len() > MAX_FOLLOWS || !list.iter().all(valid) {
                return Err(Failure::from(invalid_argument(
                    "follows",
                    "invalid",
                    format!("follows is up to {MAX_FOLLOWS} entries of crewmate:<id> or task:<id>"),
                )));
            }
            let mut seen = Vec::<String>::new();
            for f in list {
                if !seen.contains(&f) {
                    seen.push(f);
                }
            }
            Ok(seen)
        })
        .transpose()?;
    let (before, after) = hub.crew.members.change(&id, |m| {
        if let Some(n) = notify {
            m.notify = n;
        }
        if let Some(f) = follows {
            m.follows = f;
        }
        Ok(())
    })?;
    let mut fields = vec![];
    if before.notify != after.notify {
        fields.push("notify");
    }
    if before.follows != after.follows {
        fields.push("follows");
    }
    if !fields.is_empty() {
        audit(
            hub,
            "member_prefs_changed",
            json!({"id": id, "fields": fields}),
            origin,
        );
    }
    Ok(prefs(hub, origin))
}

fn view(hub: &Hub, m: &Member) -> Value {
    view_of(hub, &hub.mobile.devices_view(), m, true)
}

/// Who is asking: the id of the member behind `origin` (`owner` for everything that is not a member's device).
fn caller(hub: &Hub, origin: &str) -> String {
    Actor::of(hub, origin).id
}

/// `member_list`: `{active, me, members, former, roles, abilities}`; the owner's entry says `named` (they gave a name: otherwise "Owner" is
/// only a placeholder a screen words in its own language). `active` is whether any member is on record; `me` is the id
/// of whoever asked; `roles` and `abilities` are the one table hostd enforces, for whatever words "can" and "cannot".
/// Everyone on the server is listed, with their role and when they were last active; the devices are the owner's to see,
/// and a member sees their own. Somebody with `projects` is here for those only (`role` is then the highest of them).
/// `former` names the people who were removed, so a record that still carries their id can say who it was.
fn list(hub: &Hub, origin: &str) -> Value {
    let me = caller(hub, origin);
    let devices = hub.mobile.devices_view();
    let owner_named = hub.crew.members.owner_named();
    let members: Vec<Value> = hub
        .crew
        .members
        .list()
        .iter()
        .chain(&hub.crew.members.of_projects())
        .map(|m| {
            let mut v = view_of(hub, &devices, m, me == OWNER || m.id == me);
            if m.id == OWNER {
                v["named"] = json!(owner_named);
            }
            v
        })
        .collect();
    json!({
        "active": hub.crew.members.active(),
        "me": me,
        "members": members,
        "former": hub.crew.members.former(),
        "roles": roles_view(),
        "abilities": abilities_view(),
    })
}

pub(super) fn name_of(name: &str) -> Result<String, Failure> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid_argument("name", "empty", "a member needs a name").into());
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(invalid_argument(
            "name",
            "invalid",
            format!("a name is at most {MAX_NAME} characters, on one line"),
        )
        .into());
    }
    Ok(name.to_string())
}

/// A GitHub identity as the noreply address needs it: a login GitHub could have given and its numeric id.
pub(super) fn github_of(g: &GithubUser) -> Result<(), Failure> {
    let login_ok = !g.login.is_empty()
        && g.login.len() <= 39
        && !g.login.starts_with('-')
        && !g.login.ends_with('-')
        && g.login
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !login_ok || g.id == 0 {
        return Err(invalid_argument(
            "github",
            "invalid",
            "a GitHub identity is a login (letters, digits and hyphens) and its numeric id",
        )
        .into());
    }
    Ok(())
}

/// The role a client names for a member: `operator` or `viewer`. The one owner is not made.
pub(super) fn role_of(role: &str) -> Result<Role, Failure> {
    match Role::parse(role) {
        Some(Role::Owner) => Err(invalid_argument(
            "role",
            "invalid",
            "a crew has one owner: choose operator or viewer",
        )
        .into()),
        Some(r) => Ok(r),
        None => Err(invalid_argument(
            "role",
            "invalid",
            format!("unknown role {role}: operator or viewer"),
        )
        .into()),
    }
}

/// What a new person is here for: `role` on the whole server, or `projects` with a role in each, never both and never
/// neither. The role that comes back with projects is the highest of them.
pub(super) fn reach_given(
    hub: &Hub,
    role: Option<&str>,
    projects: &[ProjectRole],
) -> Result<(Role, Vec<ProjectRole>), Failure> {
    let mut out: Vec<ProjectRole> = vec![];
    match role {
        Some(role) if projects.is_empty() => return Ok((role_of(role)?, out)),
        None if !projects.is_empty() => {}
        _ => {
            return Err(invalid_argument(
                "role",
                "one_of",
                "give a role on the whole server, or projects with a role in each",
            )
            .into());
        }
    }
    for p in projects {
        let role = role_of(p.role.name())?;
        let group = group_id(hub, &p.group)?;
        if out.iter().any(|o| o.group == group) {
            return Err(invalid_argument(
                "projects",
                "twice",
                format!("{} is named twice", p.group),
            )
            .into());
        }
        out.push(ProjectRole { group, role });
    }
    let highest = out.iter().map(|p| p.role).max().unwrap_or(Role::Viewer);
    Ok((highest, out))
}

/// The id of the group `who` says, by its id or its name (no two groups share one), or `crew.group.not_found`.
fn group_id(hub: &Hub, who: &str) -> Result<String, Failure> {
    let store = &hub.crew.store;
    store
        .load_group(who)
        .ok()
        .or_else(|| {
            let mut all = store.list_groups().into_iter();
            all.find(|g| g.name.eq_ignore_ascii_case(who.trim()))
        })
        .map(|g| g.id)
        .ok_or_else(|| crate::crew::handlers::groups::not_found(who).into())
}

fn audit(hub: &Hub, kind: &str, mut fields: Value, origin: &str) {
    fields["actor"] = Actor::of(hub, origin).to_value();
    hub.crew.audit.record(None, kind, fields);
}

fn add(
    hub: &Hub,
    name: String,
    role: Option<&str>,
    github: Option<GithubUser>,
    projects: &[ProjectRole],
    origin: &str,
) -> Result<Value, Failure> {
    let name = name_of(&name)?;
    let (role, projects) = reach_given(hub, role, projects)?;
    if let Some(g) = &github {
        github_of(g)?;
    }
    let invited_by = Actor::of(hub, origin).id;
    let id = format!(
        "m-{}",
        atlas_core::sys::random_hex(4).map_err(|e| e.to_string())?
    );
    let member = Member {
        id,
        name,
        role,
        github,
        created_at: now_s(),
        invited_by: Some(invited_by),
        notify: None,
        follows: vec![],
        projects,
    };
    hub.crew.members.add(member.clone())?;
    let mut fields =
        json!({"id": member.id, "name": member.name, "role": member.role, "github": member.github});
    if !member.projects.is_empty() {
        fields["projects"] = json!(member.projects);
    }
    audit(hub, "member_added", fields, origin);
    let reply = json!({"member": view(hub, &member)});
    Ok(super::reach::with_shared_user(hub, &member.projects, reply))
}

/// The devices of `m` hold what its role may at most, from now on.
fn follow_role(hub: &Hub, m: &Member) -> Result<(), Failure> {
    for d in hub.mobile.devices() {
        if !d.revoked && d.member.as_deref() == Some(m.id.as_str()) {
            hub.mobile
                .assign(&d.node_id, Some(m.id.clone()), m.role.ceiling().to_vec())?;
        }
    }
    Ok(())
}

/// `member_project_set`: `id` gets `role` in the project `group`, or with no role is taken out of it. Taking the last one
/// away removes the person. Only for somebody who is here for some projects: a member of the whole server is not narrowed
/// by a command that reads as giving them something.
fn project_set(
    hub: &Hub,
    id: &str,
    group: &str,
    role: Option<&str>,
    dry_run: bool,
    origin: &str,
) -> Result<Value, Failure> {
    let role = role.map(role_of).transpose()?;
    let who = hub.crew.members.get(id).ok_or_else(|| not_found(id))?;
    // By its id or its name; one that is gone is still taken away by the id on record.
    let group = &group_id(hub, group).or_else(|e| match role {
        None => Ok(group.to_string()),
        Some(_) => Err(e),
    })?;
    if who.projects.is_empty() {
        return Err(invalid_argument(
            "id",
            "whole_server",
            format!(
                "{} sees the whole server: to give them one project only, remove them and invite them to it",
                who.name
            ),
        )
        .into());
    }
    let had = who.role_in(group);
    if role.is_none() && had.is_none() {
        return Err(crate::crew::handlers::groups::not_found(group).into());
    }
    let last = role.is_none() && who.projects.len() == 1;
    let given: Vec<ProjectRole> = role
        .map(|role| ProjectRole {
            group: group.clone(),
            role,
        })
        .into_iter()
        .collect();
    if dry_run {
        let reply = json!({"dry_run": true, "member": view(hub, &who), "group": group,
                           "from": had, "to": role, "removes_member": last});
        return Ok(super::reach::with_shared_user(hub, &given, reply));
    }
    if last {
        let mut gone = remove(hub, id, origin, false)?;
        gone["removes_member"] = json!(true);
        return Ok(gone);
    }
    let (before, after) = hub.crew.members.change(id, |m| {
        m.projects.retain(|p| p.group != *group);
        m.projects.extend(given.iter().cloned());
        if m.projects.is_empty() {
            return Err("their last project was taken away meanwhile: try again".into());
        }
        Ok(())
    })?;
    if had != role {
        follow_role(hub, &after)?;
        audit(
            hub,
            "member_changed",
            json!({"id": id, "fields": ["projects"],
                   "from": {"projects": before.projects}, "to": {"projects": after.projects}}),
            origin,
        );
        reread(hub, id);
        crate::crew::routing::audience_changed(hub);
    }
    let reply = json!({"member": view(hub, &after)});
    Ok(super::reach::with_shared_user(hub, &given, reply))
}

/// What the clients of `id` hold may be of a project that is not theirs any more, or miss one that is now: their
/// connections are closed, and coming back they read everything again (no older cursor of `crew_sync` is good).
fn reread(hub: &Hub, id: &str) {
    hub.crew.sync.forget();
    for d in hub.mobile.devices() {
        if d.member.as_deref() == Some(id) {
            hub.mobile.redial(&d.node_id);
        }
    }
}

/// The project `group` was deleted: nobody is in it any more, and who was here for it alone is off the server.
pub(crate) fn project_gone(hub: &Hub, group: &str, origin: &str) {
    for m in hub.crew.members.of_projects() {
        if m.role_in(group).is_some()
            && let Err(e) = project_set(hub, &m.id, group, None, false, origin)
        {
            // Not a hole: a group that is gone gives no role over anything.
            // i18n-ignore: log
            eprintln!(
                "atlas crew: {} is still on record for a deleted project: {}",
                m.id,
                String::from(e)
            );
        }
    }
}

fn set(
    hub: &Hub,
    id: &str,
    name: Option<String>,
    role: Option<&str>,
    github: Option<Option<GithubUser>>,
    origin: &str,
) -> Result<Value, Failure> {
    let name = name.as_deref().map(name_of).transpose()?;
    let role = role.map(role_of).transpose()?;
    if let Some(Some(g)) = &github {
        github_of(g)?;
    }
    if id == OWNER && role.is_some() {
        return Err(owner_fixed("role").into());
    }
    let (before, after) = hub.crew.members.change(id, |m| {
        if role.is_some() && !m.projects.is_empty() {
            return Err(invalid_argument(
                "role",
                "per_project",
                format!(
                    "{} has a role in each project: change it with member_project_set",
                    m.name
                ),
            )
            .into());
        }
        if let Some(n) = name {
            m.name = n;
        }
        if let Some(r) = role {
            m.role = r;
        }
        if let Some(g) = github {
            m.github = g;
        }
        Ok(())
    })?;
    let mut fields = vec![];
    if before.name != after.name {
        fields.push("name");
    }
    if before.role != after.role {
        fields.push("role");
        // A role is what a device may reach: its scopes follow it at once (an older hostd, which does not know roles, then
        // still stops at them), and the next request of the device is decided by the new role.
        follow_role(hub, &after)?;
    }
    if before.github != after.github {
        fields.push("github");
    }
    if !fields.is_empty() {
        audit(
            hub,
            "member_changed",
            json!({"id": id, "fields": fields,
                   "from": {"name": before.name, "role": before.role, "github": before.github},
                   "to": {"name": after.name, "role": after.role, "github": after.github}}),
            origin,
        );
    }
    Ok(json!({"member": view(hub, &after)}))
}

/// Cut one device off at once: its connection is closed, its push token dropped, the Mac's relay told. Takes effect even when
/// saving fails (the error comes back).
fn cut_off(hub: &Hub, node_id: &str) -> Result<(), String> {
    hub.crew.revoke_device_tokens(node_id);
    hub.crew_relay.forget_phone(node_id);
    hub.mobile.revoke(node_id)
}

/// `member_remove` (the owner removes `id`) and `member_leave` (`left`: `id` is the caller).
fn remove(hub: &Hub, id: &str, origin: &str, left: bool) -> Result<Value, Failure> {
    if id == OWNER {
        return Err(owner_fixed("membership").into());
    }
    let gone = hub.crew.members.remove(id, now_s())?;
    // Their devices stop at once: the next request of a revoked device ends its connection, and the open ones are closed
    // now. The records keep naming the member, so what they did stays attributed in the audit.
    let mut nodes = vec![];
    let mut saved = Ok(());
    for d in hub.mobile.devices() {
        if !d.revoked && d.member.as_deref() == Some(id) {
            if let Err(e) = cut_off(hub, &d.node_id) {
                saved = Err(e);
            }
            nodes.push(d.node_id);
        }
    }
    let mut fields = json!({"id": gone.id, "name": gone.name, "role": gone.role, "devices": nodes});
    if left {
        fields["left"] = json!(true);
    }
    audit(hub, "member_removed", fields, origin);
    // Their chats are unlinked, and what waited for them goes on to the next person.
    crate::crew::routing::member_removed(hub, &gone.id);
    saved?;
    Ok(json!({"removed": gone.id, "devices": nodes}))
}

/// `member_leave`: a member takes themselves off the server, devices and all. The owner has no one to hand the server to, so
/// they cannot (`crew.member.owner_fixed`).
fn leave(hub: &Hub, origin: &str) -> Result<Value, Failure> {
    remove(hub, &caller(hub, origin), origin, true)
}

/// `member_device_revoke`: the owner takes any device back, a member only their own. Revoking only ever narrows, so a viewer may.
fn revoke_device(hub: &Hub, node_id: &str, origin: &str) -> Result<Value, Failure> {
    let device = hub
        .mobile
        .device(node_id)
        .ok_or_else(|| Failure::from(format!("unknown device {node_id}")))?;
    let me = caller(hub, origin);
    if me != OWNER && device.member.as_deref() != Some(me.as_str()) {
        let role = hub.crew.members.role_of(&me).unwrap_or(Role::Viewer);
        return Err(super::forbidden(role, Ability::Members).into());
    }
    let owner_of = device.member.clone().unwrap_or_else(|| OWNER.to_string());
    let saved = cut_off(hub, node_id);
    audit(
        hub,
        "device_revoked",
        json!({"node_id": node_id, "device": device.name, "member": owner_of}),
        origin,
    );
    saved?;
    Ok(json!({"revoked": node_id}))
}

fn assign(hub: &Hub, id: &str, node_id: &str, origin: &str) -> Result<Value, Failure> {
    let member = hub.crew.members.get(id).ok_or_else(|| not_found(id))?;
    let device = hub
        .mobile
        .device(node_id)
        .ok_or_else(|| Failure::from(format!("unknown device {node_id}")))?;
    let scopes: Vec<Scope> = if id == OWNER {
        ALL_SCOPES.to_vec()
    } else {
        member.role.ceiling().to_vec()
    };
    let to = (id != OWNER).then(|| id.to_string());
    hub.mobile.assign(node_id, to, scopes)?;
    audit(
        hub,
        "member_assigned",
        json!({"id": id, "node_id": node_id, "device": device.name, "from": device.member.as_deref().unwrap_or(OWNER)}),
        origin,
    );
    Ok(json!({"member": view(hub, &member)}))
}
