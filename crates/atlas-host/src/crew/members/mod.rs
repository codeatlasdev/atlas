//! Members of a crew server (#1254): the people who share one server, each with a role.
//!
//! hostd used to know one person, the owner, on every channel (Desktop and the CLI over the socket, a paired phone, the
//! linked Telegram chat). A **member** is a person other than the owner who reaches the crew through a paired device: the
//! device record names its member (`Device::member`; absent is the owner), the member record holds the person's name, role
//! and linked GitHub identity, and every request from that device is decided by [`authorize`] against the one command table
//! of [`roles`]. A server with no member record behaves exactly as before: nothing here runs for a connection that is not a
//! phone with a member behind it.
//!
//! - **Files.** `<hostd dir>/members/members.json` (0600), never a key of `crew.json` or `devices.json`: a hostd from before
//!   this feature rewrites those files and drops what it does not know, and it never looks here. The device's `member` is
//!   the one new key of `devices.json`; to keep an older hostd (which ignores it) from handing a member the owner's reach,
//!   assigning a device and changing a role set the device's scopes to the role's ceiling ([`Role::ceiling`]).
//! - **Some projects only.** A person can be on the server for some of its projects (its groups), with a role in each
//!   ([`Member::projects`]): they are kept in a file of their own ([`book`]), and [`reach`] decides, per command, per reply
//!   and per push, that nothing of another project gets to them.
//! - **Who did it.** [`Actor::of`](super::actor::Actor::of) names the member in every audit line that names a person.
//!   A task made by a member records its `creator` (set once, kept by the task log) and the people whose words steered it
//!   (`steered_by`): [`credit`] turns those into the `Co-authored-by` trailers of the commits the crewmate makes.
//! - **Refusals** are coded (`crew.member.forbidden`) and name the role, the ability and the role it needs.
//!
//! Design: `docs/architecture/crew-autonomous-organizations/crew-members.md`.

mod book;
mod credit;
mod handlers;
pub(crate) mod invites;
mod reach;
mod roles;

use std::collections::HashSet;
use std::path::Path;

use atlas_core::progress::Coded;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(crate) use credit::{answered, credit, made, note_missing, steer};
pub(crate) use handlers::not_found;
#[cfg(test)]
pub(crate) use handlers::owner_fixed;
pub(crate) use handlers::{handle, project_gone};
pub(crate) use reach::{has_guests, role_on, same_people, whole_server};
pub(crate) use roles::{Ability, Role, abilities_view, ability_of, card_ability, roles_view};

use super::store::GithubUser;
use crate::protocol::{Failure, HostCmd};
use crate::server::Hub;

/// Where the member records live, under the hostd dir.
const DIR: &str = "members";

/// The id of the owner: always there, never stored unless the owner named themselves.
pub const OWNER: &str = "owner";

pub const FORBIDDEN: &str = "crew.member.forbidden";
pub const NOT_FOUND: &str = "crew.member.not_found";
pub const UNKNOWN: &str = "crew.member.unknown";
pub const OWNER_FIXED: &str = "crew.member.owner_fixed";

/// One person on the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    /// `owner`, or `m-` and eight hex digits.
    pub id: String,
    pub name: String,
    pub role: Role,
    /// The GitHub account the member linked: its noreply address is what credits them on a pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<GithubUser>,
    pub created_at: u64,
    /// The id of whoever added them (`owner`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invited_by: Option<String>,
    /// What this person hears and when (#1315): the `notify` section of the crew's policy, read over the server's own for
    /// this member alone (`channels` per category, `quiet_hours`). Absent: the server's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) notify: Option<super::notify::policy::Policy>,
    /// What they follow, besides what they made: `crewmate:<id>` or `task:<id>`. Their channels hear how those tasks end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follows: Vec<String>,
    /// The projects they are on the server for, with their role in each. Empty: the whole server. When it is not, `role` is
    /// the highest of them, and only says what their devices may hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectRole>,
}

/// What a person may do in one project of the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRole {
    /// The group's id.
    pub group: String,
    pub role: Role,
}

impl Member {
    /// The owner when nobody has named them: what `member_list` shows first on every server.
    fn owner() -> Self {
        Self {
            id: OWNER.to_string(),
            name: "Owner".to_string(),
            role: Role::Owner,
            github: None,
            created_at: 0,
            invited_by: None,
            notify: None,
            follows: vec![],
            projects: vec![],
        }
    }

    /// Their role in the project `group`; `None` when it is not one of theirs. For somebody of the whole server it is the
    /// one role they have.
    pub(crate) fn role_in(&self, group: &str) -> Option<Role> {
        if self.projects.is_empty() {
            return Some(self.role);
        }
        let p = self.projects.iter().find(|p| p.group == group)?;
        Some(p.role)
    }
}

/// Someone who was a member and is not any more: what a record of theirs (a task, a card answer, an audit line) still
/// names them by. The audit keeps ids, never names, so the name has to outlive the member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Former {
    pub id: String,
    pub name: String,
    pub role: Role,
    /// Unix seconds.
    pub removed_at: u64,
}

/// The member records of one server, held in memory (this process is their only writer) and kept on disk.
pub(crate) struct Members {
    books: Mutex<book::Books>,
    /// `(task, member)` pairs whose missing GitHub link the audit already said (`note_missing`).
    reported: Mutex<HashSet<(String, String)>>,
    /// The invites that make members without the owner at a computer (#1313).
    pub(crate) invites: invites::Invites,
}

impl Members {
    pub(crate) fn new(hostd_dir: &Path) -> Self {
        Self {
            books: Mutex::new(book::Books::read(hostd_dir)),
            reported: Mutex::new(HashSet::new()),
            invites: invites::Invites::new(hostd_dir),
        }
    }

    /// Whether any member is on record: until then the server is the owner's alone and nothing about people is recorded.
    pub(crate) fn active(&self) -> bool {
        let b = self.books.lock();
        !b.whole.members.is_empty() || !b.projects.members.is_empty()
    }

    /// Whether the owner has a record: they have named themselves (or linked GitHub). Until then "Owner" is not a name.
    pub(crate) fn owner_named(&self) -> bool {
        self.books.lock().find(OWNER).is_some()
    }

    /// Member `id`: `owner` is always there.
    pub(crate) fn get(&self, id: &str) -> Option<Member> {
        let found = self.books.lock().find(id).cloned();
        found.or_else(|| (id == OWNER).then(Member::owner))
    }

    /// The role of `id`, `None` for an id that is not (any more) a member.
    pub(crate) fn role_of(&self, id: &str) -> Option<Role> {
        self.get(id).map(|m| m.role)
    }

    /// The members of the whole server, the owner first: whoever is told of everything. The people of some projects are
    /// [`of_projects`](Self::of_projects).
    pub(crate) fn list(&self) -> Vec<Member> {
        let mut all = self.books.lock().whole.members.clone();
        match all.iter().position(|m| m.id == OWNER) {
            Some(i) => all.swap(0, i),
            None => all.insert(0, Member::owner()),
        }
        all
    }

    /// The people who are on the server for some of its projects only.
    pub(crate) fn of_projects(&self) -> Vec<Member> {
        self.books.lock().projects.members.clone()
    }

    /// People who were members and were removed, oldest first.
    pub(crate) fn former(&self) -> Vec<Former> {
        let b = self.books.lock();
        let mut all = b.whole.former.clone();
        all.extend_from_slice(&b.projects.former);
        all.sort_by_key(|f| f.removed_at);
        all
    }

    /// Put `m` on record.
    pub(crate) fn add(&self, m: Member) -> Result<(), Failure> {
        self.books.lock().add(m)
    }

    /// Change the record of `id` with `f` and keep it on disk, or change nothing: `(before, after)`. One writer at a time,
    /// and the copy in memory moves only once the file holds the change.
    pub(crate) fn change(
        &self,
        id: &str,
        f: impl FnOnce(&mut Member) -> Result<(), Failure>,
    ) -> Result<(Member, Member), Failure> {
        self.books.lock().change(id, f)
    }

    /// Take member `id` off the records and keep who they were (`Former`).
    pub(crate) fn remove(&self, id: &str, at: u64) -> Result<Member, Failure> {
        self.books.lock().remove(id, Some(at))
    }

    /// Take back an [`add`](Self::add) whose person never got in.
    pub(crate) fn undo_add(&self, id: &str) -> Result<Member, Failure> {
        self.books.lock().remove(id, None)
    }
}

/// Who is behind a connection's `origin` (`Hub::origin_of`).
pub(crate) enum Standing {
    /// The owner: Desktop, the CLI, the linked Telegram chat, a phone with no member behind it. Every refusal that
    /// existed before members applies to them as it did.
    Owner,
    Member {
        role: Role,
    },
    /// Somebody who is here for some projects only: what they may do is decided by [`reach`].
    Projects(Box<Member>),
    /// A device whose member is no longer on record: refused everything until the owner assigns it again.
    Unknown(String),
}

/// The standing of `origin`: only a paired device can be a member, so everything else is the owner without a lookup.
pub(crate) fn standing(hub: &Hub, origin: &str) -> Standing {
    let Some(id) = member_of(hub, origin) else {
        return Standing::Owner;
    };
    match hub.crew.members.get(&id) {
        Some(m) if !m.projects.is_empty() => Standing::Projects(Box::new(m)),
        Some(m) if m.role == Role::Owner && id == OWNER => Standing::Owner,
        Some(m) => Standing::Member { role: m.role },
        None => Standing::Unknown(id),
    }
}

/// The member behind a connection's `origin`: the owner of a paired device, or of a linked Telegram chat, is `None`.
pub(crate) fn member_of(hub: &Hub, origin: &str) -> Option<String> {
    if let Some(node) = origin.strip_prefix("phone:") {
        return hub.mobile.member_of(node);
    }
    origin
        .strip_prefix("telegram:")
        .and_then(|chat| chat.parse::<i64>().ok())
        .and_then(|chat| hub.crew.telegram.member_of(chat))
}

/// `crew.member.forbidden`: `role` may not `ability`, which needs `needs`.
pub(crate) fn forbidden(role: Role, ability: Ability) -> Coded {
    let needs = ability.min_role();
    let phrase = ability.phrase();
    let message = if needs == Role::Owner {
        format!(
            "only the owner can {phrase}: your role on this crew is {}",
            role.name()
        )
    } else {
        format!(
            "to {phrase} you need the {} role: yours on this crew is {}",
            needs.name(),
            role.name()
        )
    };
    Coded::new(
        FORBIDDEN,
        json!({"role": role.name(), "ability": ability.name(), "needs": needs.name()}),
        message,
    )
}

/// `crew.member.unknown`: the device belongs to a member this crew no longer has.
pub(crate) fn unknown(id: &str) -> Coded {
    Coded::new(
        UNKNOWN,
        json!({"member": id}),
        "this device belongs to a member this crew no longer has: the owner has to assign it again",
    )
}

/// `role` is enough for `ability`, or the refusal.
fn meets(role: Role, ability: Ability) -> Result<(), Failure> {
    if role >= ability.min_role() {
        return Ok(());
    }
    Err(forbidden(role, ability).into())
}

/// Whether the member behind `origin` may use `ability`: `Ok` for the owner (nothing changes for them). The one check a
/// channel that is not a paired phone (a member's Telegram chat) makes for what it asks.
///
/// It names no project, so for a person of some projects it is only ever a second question, after [`authorize`] placed the
/// request in one of theirs; a chat has no first one, and is refused.
pub(crate) fn check_origin(hub: &Hub, origin: &str, ability: Ability) -> Result<(), Failure> {
    check(standing(hub, origin), origin, ability)
}

fn check(who: Standing, origin: &str, ability: Ability) -> Result<(), Failure> {
    match who {
        Standing::Owner => Ok(()),
        Standing::Member { role } => meets(role, ability),
        Standing::Projects(m) if origin.starts_with("phone:") => meets(m.role, ability),
        Standing::Projects(m) => Err(whole_server(m.role, ability).into()),
        Standing::Unknown(id) => Err(unknown(&id).into()),
    }
}

/// The one gate every request passes on a crew server: the ability `cmd` needs, against the role of the connection's
/// member. Called before anything runs, per request, so a role lowered or a member removed applies to the next request.
///
/// With the yes comes the cut the reply of a list needs, for somebody who is here for some projects only.
pub(crate) fn authorize(
    hub: &Hub,
    conn_id: u64,
    cmd: &HostCmd,
) -> Result<Option<reach::Sieve>, Failure> {
    if !hub.hosts_crew() {
        return Ok(None);
    }
    // The origin is looked up only for a connection that can be a member's (a paired phone).
    let origin = hub.origin_of(conn_id);
    if !origin.starts_with("phone:") {
        return Ok(None);
    }
    match standing(hub, &origin) {
        Standing::Projects(who) => reach::allow(hub, &who, cmd),
        who => check(who, &origin, ability_of(cmd)).map(|()| None),
    }
}

/// What answering the card of a task needs on top of `answer` (`card_ability`): a secret, a budget, a guard's override.
pub(crate) fn check_card(
    hub: &Hub,
    origin: &str,
    action: Option<&super::store::TaskAction>,
    value: &str,
) -> Result<(), Failure> {
    check_origin(hub, origin, card_ability(action, value))
}

/// An Allow of the held call `req` by a member: what a rail holds is the owner's to allow. A Deny is always an operator's.
pub(crate) fn check_approve(
    hub: &Hub,
    origin: &str,
    req: &str,
    allow: bool,
) -> Result<(), Failure> {
    if !allow || hub.agents.rail_of(req).is_none() {
        return Ok(());
    }
    check_origin(hub, origin, Ability::Rails)
}

/// Whether the push `line`, which needs `scope`, may reach the device `node`: the ceiling of its member's role and, for a
/// person of some projects, that it is about one of theirs.
pub(crate) fn push_allowed(hub: &Hub, node: &str, scope: crate::mobile::Scope, line: &str) -> bool {
    let Some(id) = hub.mobile.member_of(node) else {
        return true;
    };
    match hub.crew.members.get(&id) {
        Some(m) if m.projects.is_empty() => m.role.ceiling().contains(&scope),
        Some(m) => reach::hears(hub, &m, scope, line),
        None => false,
    }
}
