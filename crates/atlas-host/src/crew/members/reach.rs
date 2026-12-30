//! What a person who is on the server for some of its projects gets to ([`Member::projects`]): never a word of another one.
//!
//! Three doors, and each is closed for what nobody placed here:
//!
//! - **What they ask** ([`allow`]). [`reach_of`] says what a command is about. A crewmate is looked up in its group on the
//!   server, never taken from the client, and the role is the one the person has in that group. A crewmate or a project that
//!   is not theirs is answered as one that does not exist, so trying ids tells nothing. Everything about the whole server
//!   (settings, limits, the audit, engines, terminals, files, other computers) is refused.
//! - **What a list answers** ([`Sieve`]). A command that reads many things is allowed and its reply is cut to their projects.
//! - **What is pushed** ([`hears`]). An event goes out only when it names a crewmate or a project of theirs.
//!
//! And one that is not theirs but is open to them: **the agent of a crewmate** they give tasks to, or whose tasks they read,
//! says what it knows. So it is told of another crewmate, and works with it, only while everybody who reaches one reaches
//! the other ([`same_people`]), and reads what the whole crew knows only while nobody of some projects reaches it
//! ([`has_guests`]).
//!
//! What this cannot close is the disk: on a server whose crewmates all run as one user, an operator of a project can have its
//! crewmate read the files of the others. The owner is told so when they let one in ([`with_shared_user`]).
//!
//! Nothing here runs for the owner or for the members of the whole server.

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::{Ability, FORBIDDEN, Member, OWNER, ProjectRole, Role, ability_of, meets};
use crate::crew::events::CrewEvent;
use crate::crew::pane;
use crate::mobile::Scope;
use crate::protocol::{Failure, HostCmd};
use crate::server::Hub;

/// What a command is about, for a person of some projects.
enum Reach<'a> {
    /// About the person who asks: their devices, their notices, leaving.
    Own,
    /// About one crewmate, by id.
    Crewmate(&'a str),
    /// About one project, by its group's id.
    Group(&'a str),
    /// Reads many things: allowed, and the reply is cut.
    List(List),
    /// About the whole server: refused.
    Server,
}

/// The replies that are cut, one per command that reads more than one thing.
#[derive(Debug, Clone, Copy)]
enum List {
    Info,
    Crewmates,
    Groups,
    Attention,
    Sync,
    Presence,
    PullRequests,
    Members,
}

/// What `cmd` is about. A list of what is let through, on purpose: a command added to [`HostCmd`] is the whole server's
/// until somebody places it here.
fn reach_of(cmd: &HostCmd) -> Reach<'_> {
    use HostCmd as C;
    match cmd {
        C::MemberPrefs {}
        // What they follow is theirs to write, whatever it names: it is heard of only while it is of their projects
        // (`routing::hearers`), so naming another crewmate is as good as naming none.
        | C::MemberPrefsSet { .. }
        | C::MemberLeave {}
        | C::MemberDeviceRevoke { .. }
        | C::PushRegister { .. }
        | C::PushUnregister { .. }
        | C::PushWants { .. }
        // Leaving whatever chat was open.
        | C::CrewPresenceSet {
            crewmate_id: None, ..
        } => Reach::Own,

        C::CrewmateTasks { id, .. }
        | C::CrewmateAttachment { id, .. }
        | C::CrewmateAttachmentPut { id, .. }
        | C::CrewmateMemory { id, .. }
        | C::CrewmateUsage { id: Some(id), .. }
        | C::CrewmateResources { id }
        | C::CrewRunSince { id, .. }
        | C::CrewTextSince { id, .. }
        | C::CrewPresenceSet {
            crewmate_id: Some(id),
            ..
        }
        | C::CrewmateTask { id, .. }
        | C::CrewmateCancel { id, .. }
        | C::CrewAttentionDismiss { id, .. }
        | C::CrewTaskUnblock { id, .. }
        | C::CrewmateNotifyAgain { id, .. }
        | C::CrewmateTriggerRun { id, .. }
        | C::CrewmateAnswer { id, .. }
        | C::CrewmateActionAnswer { id, .. }
        | C::CrewmateSetApproval { id, .. } => Reach::Crewmate(id),

        // A pane that is no crewmate's is a terminal of the server.
        C::AgentApprove { pane, .. }
        | C::AgentApprovalInput { pane, .. }
        | C::AgentTree { pane, .. }
        | C::AgentHistory { pane, .. } => {
            pane::crewmate_id(pane).map_or(Reach::Server, Reach::Crewmate)
        }

        C::GroupInstructions { id } | C::CrewSend { group: Some(id), .. } => Reach::Group(id),

        C::Info {} => Reach::List(List::Info),
        C::CrewmateList {} => Reach::List(List::Crewmates),
        C::GroupList {} => Reach::List(List::Groups),
        C::CrewAttention {} => Reach::List(List::Attention),
        C::CrewSync { .. } => Reach::List(List::Sync),
        C::CrewPresence {} => Reach::List(List::Presence),
        C::CrewPrsReady {} => Reach::List(List::PullRequests),
        C::MemberList {} => Reach::List(List::Members),

        _ => Reach::Server,
    }
}

/// The role `who` has over the crewmate `id`: the one they have in its project. `None` when it is in none of theirs, in no
/// project at all, or when that cannot be read. Somebody of the whole server has their one role over every crewmate.
pub(crate) fn role_on(hub: &Hub, who: &Member, id: &str) -> Option<Role> {
    if who.projects.is_empty() {
        return Some(who.role);
    }
    who.role_in(&hub.crew.store.group_of(id)?)
}

/// Whether the crewmates `a` and `b` are reached by the same people of some projects. Only then may the agent of one be told
/// of the other or hand it work: it would name one to somebody who must not know of it. Always, on a server where everybody
/// sees everything.
pub(crate) fn same_people(hub: &Hub, a: &str, b: &str) -> bool {
    let on = |who: &Member, id| role_on(hub, who, id).is_some();
    let people = hub.crew.members.of_projects();
    a == b || people.iter().all(|m| on(m, a) == on(m, b))
}

/// Whether somebody of some projects reaches `crewmate`: what the whole crew knows is then not its agent's to read.
pub(crate) fn has_guests(hub: &Hub, crewmate: &str) -> bool {
    let people = hub.crew.members.of_projects();
    people.iter().any(|m| role_on(hub, m, crewmate).is_some())
}

/// `reply` with `shared_user: true` when somebody with `projects` could get at the files of the others: they may give tasks,
/// and no crewmate of this server has a Linux user of its own.
pub(super) fn with_shared_user(hub: &Hub, projects: &[ProjectRole], mut reply: Value) -> Value {
    let gives_tasks = projects.iter().any(|p| p.role != Role::Viewer);
    if gives_tasks && hub.crew.store.isolation().is_none() {
        reply["shared_user"] = json!(true);
    }
    reply
}

/// `crew.member.forbidden` for what is about the whole server: no role in a project gives it.
pub(crate) fn whole_server(role: Role, ability: Ability) -> Coded {
    Coded::new(
        FORBIDDEN,
        json!({"role": role.name(), "ability": ability.name(), "needs": Role::Owner.name(), "reach": "projects"}),
        format!(
            "you are on this server for some of its projects, and to {} is about the whole server",
            ability.phrase()
        ),
    )
}

/// Whether `who` may ask `cmd`, and the cut its reply needs.
pub(super) fn allow(hub: &Hub, who: &Member, cmd: &HostCmd) -> Result<Option<Sieve>, Failure> {
    let ability = ability_of(cmd);
    let mut cut = None;
    let role = match reach_of(cmd) {
        Reach::Own => who.role,
        Reach::List(list) => {
            cut = Some(Sieve {
                member: who.id.clone(),
                list,
            });
            who.role
        }
        // The words an id that was never given out gets: this is the one answer for both.
        Reach::Crewmate(id) => {
            role_on(hub, who, id).ok_or_else(|| format!("crewmate {id} not found"))?
        }
        Reach::Group(id) => who
            .role_in(id)
            .ok_or_else(|| Failure::from(crate::crew::handlers::groups::not_found(id)))?,
        Reach::Server => return Err(whole_server(who.role, ability).into()),
    };
    meets(role, ability).map(|()| cut)
}

/// Whether the push `line`, which needs `scope`, is for `who`: it names a crewmate or a project of theirs, and their role
/// there reaches that far. Exhaustive over [`CrewEvent`], so a new event is placed here before it compiles.
pub(super) fn hears(hub: &Hub, who: &Member, scope: Scope, line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    let reaches = |role: Option<Role>| role.is_some_and(|r| r.ceiling().contains(&scope));
    let crewmate = |id: Option<&str>| reaches(id.and_then(|id| role_on(hub, who, id)));
    let of_pane = |key: &str| crewmate(v[key].as_str().and_then(pane::crewmate_id));
    let name = v["ev"].as_str().unwrap_or_default();
    match CrewEvent::from_name(name) {
        Some(
            CrewEvent::CrewmateTask
            | CrewEvent::CrewmateUpdated
            | CrewEvent::CrewmateApprovalUnanswered
            | CrewEvent::CrewRun
            | CrewEvent::CrewText
            | CrewEvent::CrewPresence,
        ) => crewmate(v["crewmate_id"].as_str()),
        Some(CrewEvent::GroupChanged) => {
            reaches(v["group_id"].as_str().and_then(|g| who.role_in(g)))
        }
        // The server itself: paused, restarting, or it lost count of what it told this client. No project is in them.
        Some(CrewEvent::CrewPaused | CrewEvent::HostdUpgrading | CrewEvent::CrewResync) => true,
        // Of the whole server, or a count over all of it.
        Some(
            CrewEvent::CrewEngineAuth
            | CrewEvent::CrewPlanUsage
            | CrewEvent::CrewAttention
            | CrewEvent::CapabilityChanged
            | CrewEvent::KnowledgeChanged
            | CrewEvent::MemberJoined,
        ) => false,
        None => match name {
            "agent_approval" | "agent_approval_done" | "agent_status" => of_pane("pane_key"),
            "agent_session" => of_pane("pane"),
            "hostd_health" => true,
            _ => false,
        },
    }
}

/// The cut of one reply: made with the yes to the command ([`allow`]), so there is no yes without it, and applied to what
/// it answered.
pub(crate) struct Sieve {
    member: String,
    list: List,
}

/// Keep of the array `v[key]` what `keep` says.
fn retain(v: &mut Value, key: &str, keep: impl Fn(&Value) -> bool) {
    if let Some(all) = v[key].as_array_mut() {
        all.retain(|x| keep(x));
    }
}

/// Keep of the object `v` only `keys`.
fn only(v: &mut Value, keys: &[&str]) {
    if let Some(o) = v.as_object_mut() {
        o.retain(|k, _| keys.contains(&k.as_str()));
    }
}

impl Sieve {
    /// `v` with nothing of a project that is not theirs. Who they are is read again: a project taken away while the command
    /// ran is not in the reply.
    pub(crate) fn cut(&self, hub: &Hub, mut v: Value) -> Result<Value, Failure> {
        let who = hub
            .crew
            .members
            .get(&self.member)
            .ok_or_else(|| super::unknown(&self.member))?;
        let mate = |id: &Value| {
            id.as_str()
                .is_some_and(|id| role_on(hub, &who, id).is_some())
        };
        let group = |id: &Value| id.as_str().is_some_and(|id| who.role_in(id).is_some());
        match self.list {
            // What a client needs to talk to this server; how busy it is, and with what, is not theirs.
            List::Info => {
                only(
                    &mut v,
                    &[
                        "version",
                        "proto",
                        "caps",
                        "hostname",
                        "computer",
                        "upgrading",
                    ],
                );
                only(&mut v["computer"], &["id", "name", "os"]);
            }
            List::Crewmates => retain(&mut v, "crewmates", |c| mate(&c["id"])),
            List::Groups => retain(&mut v, "groups", |g| group(&g["id"])),
            List::Presence => retain(&mut v, "rooms", |r| mate(&r["crewmate_id"])),
            List::PullRequests => retain(&mut v, "prs", |p| mate(&p["crewmate_id"])),
            List::Attention => {
                for e in v["entries"].as_array_mut().into_iter().flatten() {
                    own_pull_requests(e, mate);
                }
                retain(&mut v, "entries", |e| mate(&e["crewmate_id"]));
            }
            List::Sync => {
                retain(&mut v, "groups", group);
                // A project of theirs got or lost a crewmate, or is gone: what they hold may name one that left. Told to
                // read everything again, they learn nothing of where it went.
                if v["groups"].as_array().is_some_and(|g| !g.is_empty()) {
                    return Ok(
                        json!({"state": "snapshot", "reason": "projects", "cursor": v["cursor"]}),
                    );
                }
                retain(&mut v, "crewmates", |c| mate(&c["id"]));
                retain(&mut v, "tasks", |t| mate(&t["crewmate_id"]));
                retain(&mut v, "tasks_changed", mate);
                // A crewmate that is gone is in no project any more: its project's change, above, is what they hear.
                retain(&mut v, "removed", |_| false);
                // Something changed, and none of it is theirs: it is no news. (The numbers of a cursor and of a push still
                // grow with everything the server does; they say how much, never what.)
                let empty = |k: &str| v[k].as_array().is_none_or(Vec::is_empty);
                if v["state"] == "delta"
                    && v["crew"].is_null()
                    && v["more"] != true
                    && empty("crewmates")
                    && empty("tasks")
                    && empty("tasks_changed")
                {
                    return Ok(json!({"state": "unchanged", "cursor": v["cursor"]}));
                }
            }
            // Who they are and whose server it is.
            List::Members => {
                retain(&mut v, "members", |m| {
                    m["id"] == who.id.as_str() || m["id"] == OWNER
                });
                for m in v["members"].as_array_mut().into_iter().flatten() {
                    if m["id"] == OWNER {
                        only(m, &["id", "name", "role", "named"]);
                    }
                }
                retain(&mut v, "former", |_| false);
            }
        }
        Ok(v)
    }
}

/// The open pull requests of a repository are one entry, whoever's work they are: what is left of it when only the
/// crewmates `mate` says are kept, in the name of the first of them.
fn own_pull_requests(entry: &mut Value, mate: impl Fn(&Value) -> bool) {
    if !entry["prs"].is_array() {
        return;
    }
    retain(entry, "prs", |p| mate(&p["crewmate_id"]));
    let left = entry["prs"].as_array().cloned().unwrap_or_default();
    entry["ready"] = json!(left.iter().filter(|p| p["ready"] == true).count());
    let first = left.iter().find(|p| p["ready"] == true).or(left.first());
    for k in ["crewmate_id", "crewmate_name", "task_id"] {
        entry[k] = first.map_or(Value::Null, |p| p[k].clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Two projects can work on one repository: its open pull requests are one entry, in the name of whoever's is first.
    #[test]
    fn an_entry_of_pull_requests_is_left_with_theirs_and_in_their_name() {
        let pr = |mate: &str, ready: bool| json!({"crewmate_id": mate, "crewmate_name": mate, "task_id": format!("t-{mate}"), "ready": ready});
        let mut e = json!({"kind": "merge_ready", "crewmate_id": "b", "crewmate_name": "b", "task_id": "t-b", "ready": 2,
                           "prs": [pr("b", true), pr("a", false), pr("a2", true), pr("b", true)]});
        own_pull_requests(&mut e, |id| id.as_str().is_some_and(|i| i.starts_with('a')));
        assert_eq!(e["prs"], json!([pr("a", false), pr("a2", true)]));
        assert_eq!((&e["ready"], &e["crewmate_id"]), (&json!(1), &json!("a2")));
        own_pull_requests(&mut e, |_| false);
        assert_eq!(e["crewmate_id"], Value::Null, "nobody's: the entry goes");
    }
}
