//! Crew groups (#804): several groups on one crew server, a crewmate in one of them, the rest in the
//! implicit default group. The layout and why it is built this way are in
//! `docs/architecture/crew-autonomous-organizations/crew-groups.md`.
//!
//! ```text
//! <crew dir>/groups/<id>.json      the group file: id, name, projects, created_at (+ keys later items add)
//! <crew dir>/groups/<id>/          what a group owns that is not a few small keys (#805, #685)
//! <crew dir>/crew/<crewmate>/group.json   {"group": "<id>"}; no file = the default group
//! ```
//!
//! Never a field of `crew.json` or `crewmate.json`: a rolled-back hostd rewrites those two and drops what
//! it does not know, and it knows nothing of these files. Membership is on the crewmate's side so a
//! deleted crewmate (its directory goes) cannot leave a group naming it.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    CrewStore, FILE, LEGACY_FILE, ProjectRef, Status, Trigger, TriggerKind, normalize_https_url,
    now_s,
};
use crate::paths;

/// Directory of the group files under the crew dir.
const DIR: &str = "groups";
/// A crewmate's membership file.
pub(crate) const MEMBERSHIP: &str = "group.json";
/// A group's name: 1 to this many characters once trimmed.
pub const MAX_GROUP_NAME: usize = 40;
/// Repositories one group names.
pub const MAX_PROJECTS: usize = 50;

/// One writer at a time for every group and membership change (handlers build their own stores over
/// the same files, like `DELETED`): the name check, the member count of a delete and the write are one
/// step, so two creates never take one name and a delete never races a move into the group.
pub(super) static CHANGES: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// A group file. Keys this version does not know are kept and written back (`extra`), so what #805 to
/// #807 add survives a rewrite by a hostd that reads them as unknown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// Normalized repository URLs ([`normalize_repo_url`]); empty: no bound.
    #[serde(default)]
    pub projects: Vec<String>,
    pub created_at: u64,
    /// Agents of this group at once (#807); absent: the group shares what the server has left with the
    /// default group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_agents: Option<usize>,
    /// Bytes one agent of this group may use (#807); absent: the server's cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_memory_max: Option<u64>,
    /// Percent of one core a crewmate of this group may use (#710); absent: the server's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_cpu_max_pct: Option<u32>,
    /// Bytes per second a crewmate of this group may read and write on the crew's disk (#710).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_io_read_bps_max: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_io_write_bps_max: Option<u64>,
    /// Minutes a heavy-queue job of a member may hold a slot; `0` is no limit (#710).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_heavy_hold_minutes: Option<u32>,
    /// What the group is for, one or two sentences (#698); absent: none. The first piece of an organization's charter,
    /// shown by the clients and in a member's prompt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// A change to the limits of a group (#807). `None` leaves a limit as it is; `Some(None)` takes it off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupLimits {
    pub max_agents: Option<Option<usize>>,
    pub agent_memory_max: Option<Option<u64>>,
    pub agent_cpu_max_pct: Option<Option<u32>>,
    pub agent_io_read_bps_max: Option<Option<u64>>,
    pub agent_io_write_bps_max: Option<Option<u64>>,
    pub agent_heavy_hold_minutes: Option<Option<u32>>,
    /// The mission (#698); `Some(None)` takes it off.
    pub mission: Option<Option<String>>,
}

impl Group {
    /// The CPU, disk and heavy-hold settings of this group.
    pub fn rates(&self) -> super::limits::Rates {
        super::limits::Rates {
            cpu_max_pct: self.agent_cpu_max_pct,
            io_read_bps_max: self.agent_io_read_bps_max,
            io_write_bps_max: self.agent_io_write_bps_max,
            heavy_hold_minutes: self.agent_heavy_hold_minutes,
        }
    }

    /// Whether the repository at `url` (any spelling, [`atlas_core::repo::key`]) is one of this group's projects. A
    /// group with no projects bounds nothing. A URL that names no repository is outside a bounded group.
    pub fn allows(&self, url: &str) -> bool {
        if self.projects.is_empty() {
            return true;
        }
        atlas_core::repo::key(url).is_some_and(|k| self.keys().any(|p| p == k))
    }

    /// The keys of the group's projects.
    pub fn keys(&self) -> impl Iterator<Item = String> + '_ {
        self.projects
            .iter()
            .filter_map(|p| atlas_core::repo::key(p))
    }

    /// [`Group::allows`] for a GitHub `owner/name`, which is what a GitHub automation and a GitHub event call a
    /// repository.
    pub fn allows_github(&self, repo: &str) -> bool {
        self.allows(&github_repo_url(repo))
    }

    /// The first repository of `project` (a Git checkout; a folder names no URL and is not bounded) or of a GitHub
    /// automation in `triggers` that this group does not allow: what a member of it must not point at.
    pub fn outside(&self, project: Option<&ProjectRef>, triggers: &[Trigger]) -> Option<String> {
        if let Some(ProjectRef::Git { url, .. }) = project
            && !self.allows(url)
        {
            return Some(
                normalize_repo_url(&crate::crew::project::ssh_to_https(url.trim()))
                    .unwrap_or_else(|_| url.clone()),
            );
        }
        triggers.iter().find_map(|t| match &t.kind {
            TriggerKind::Github { repo, .. } if !self.allows_github(repo) => {
                Some(github_repo_url(repo))
            }
            _ => None,
        })
    }
}

/// `https://github.com/<owner>/<name>`: a GitHub `owner/name` as a group's `projects` name it.
pub fn github_repo_url(repo: &str) -> String {
    format!("https://github.com/{}", repo.trim())
}

#[derive(Debug)]
pub enum GroupError {
    /// An argument that cannot be used: `field` is the argument, `reason` says why.
    Invalid {
        field: &'static str,
        reason: String,
    },
    NameTaken(String),
    NotFound(String),
    /// The group still has this many members.
    NotEmpty(usize),
    /// No crewmate with this id on this server.
    NoCrewmate(String),
    /// The groups' `max_agents` add up to `sum`, more than the server's `server` (#807).
    SlotsOverServer {
        sum: usize,
        server: usize,
    },
    Io(io::Error),
}

impl std::fmt::Display for GroupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { field, reason } => write!(f, "{field}: {reason}"),
            Self::NameTaken(n) => write!(f, "a group named {n} already exists"),
            Self::NotFound(id) => write!(f, "group {id} not found"),
            Self::NotEmpty(n) => write!(f, "the group still has {n} member(s)"),
            Self::NoCrewmate(id) => write!(f, "crewmate {id} not found"),
            Self::SlotsOverServer { sum, server } => write!(
                f,
                "the groups' max_agents add up to {sum}, more than the server's {server}"
            ),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for GroupError {}

impl From<io::Error> for GroupError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// An id is one plain path component: a group or crewmate id read from a request, an archive or a file
/// never leaves its directory.
pub(crate) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A repository URL as a group keeps it: what [`normalize_https_url`] makes of any `https` URL (a host, no
/// credentials, query or fragment, no trailing slash, host in lower case) without a trailing `.git`, and
/// with a path (`https://github.com/<owner>/<repo>`, not a bare host). #806 compares a project and an
/// event's repository as strings in this form.
pub fn normalize_repo_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    // The URL parser reads `https:///a/b` as host `a`: a repository URL says its host.
    if raw
        .split_once("://")
        .is_some_and(|(_, rest)| rest.starts_with(['/', '\\']))
    {
        return Err("a repository URL has no host".into());
    }
    let url = normalize_https_url(raw, "a repository URL", "")?;
    let url = url
        .strip_suffix(".git")
        .unwrap_or(&url)
        .trim_end_matches('/')
        .to_string();
    let parsed =
        url::Url::parse(&url).map_err(|e| format!("a repository URL is not a URL: {e}"))?;
    if parsed.path().trim_matches('/').is_empty() {
        return Err("a repository URL names the repository after the host".into());
    }
    Ok(url)
}

/// `projects` as a group keeps them: each normalized, a repeat dropped, order kept.
pub fn normalize_projects(raw: &[String]) -> Result<Vec<String>, String> {
    if raw.len() > MAX_PROJECTS {
        return Err(format!("a group names at most {MAX_PROJECTS} repositories"));
    }
    let mut out: Vec<String> = Vec::with_capacity(raw.len());
    for r in raw {
        let n = normalize_repo_url(r).map_err(|e| format!("{r}: {e}"))?;
        if !out.iter().any(|o| atlas_core::repo::same(o, &n)) {
            out.push(n);
        }
    }
    Ok(out)
}

pub(crate) fn valid_name(name: &str) -> Result<String, GroupError> {
    let name = name.trim();
    let bad = |reason: &str| GroupError::Invalid {
        field: "name",
        reason: reason.into(),
    };
    if name.is_empty() || name.chars().count() > MAX_GROUP_NAME {
        return Err(bad(&format!("must be 1 to {MAX_GROUP_NAME} characters")));
    }
    if name.chars().any(char::is_control) {
        return Err(bad("must not contain control characters"));
    }
    Ok(name.to_string())
}

fn projects_of(raw: &[String]) -> Result<Vec<String>, GroupError> {
    normalize_projects(raw).map_err(|reason| GroupError::Invalid {
        field: "projects",
        reason,
    })
}

impl CrewStore {
    /// `<crew dir>/groups/`
    pub fn groups_dir(&self) -> PathBuf {
        self.base.join(DIR)
    }

    fn group_path(&self, id: &str) -> Result<PathBuf, GroupError> {
        if !valid_id(id) {
            return Err(GroupError::NotFound(id.to_string()));
        }
        Ok(self.groups_dir().join(format!("{id}.json")))
    }

    /// `<crew dir>/crew/<id>/group.json`
    fn membership_path(&self, crewmate_id: &str) -> PathBuf {
        self.crewmate_dir(crewmate_id).join(MEMBERSHIP)
    }

    /// Whether a group file with this id is on disk (readable or not).
    pub fn group_exists(&self, id: &str) -> bool {
        self.group_path(id).is_ok_and(|p| p.exists())
    }

    /// One group. A file whose `id` is not its name is not this group (a copy would shadow another).
    pub fn load_group(&self, id: &str) -> Result<Group, GroupError> {
        let path = self.group_path(id)?;
        let data = match std::fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(GroupError::NotFound(id.to_string()));
            }
            other => other?,
        };
        let group: Group = serde_json::from_slice(&data)
            .map_err(|e| GroupError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
        if group.id != id {
            return Err(GroupError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} says id {}", path.display(), group.id),
            )));
        }
        Ok(group)
    }

    /// Write a group file atomically, 0600.
    pub fn save_group(&self, group: &Group) -> Result<(), GroupError> {
        let path = self.group_path(&group.id)?;
        let data = serde_json::to_vec_pretty(group)
            .map_err(|e| GroupError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
        paths::write_private(&path, &data)?;
        Ok(())
    }

    /// Every readable group, oldest first (by the second it was made, then by name, so the order is the same
    /// on every call). One that cannot be read is skipped and named in hostd's log:
    /// its members read as the default group until it is fixed (their membership files are left alone).
    pub fn list_groups(&self) -> Vec<Group> {
        let Ok(rd) = std::fs::read_dir(self.groups_dir()) else {
            return vec![];
        };
        let mut groups: Vec<Group> = rd
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let id = name.strip_suffix(".json")?.to_string();
                self.load_group(&id)
                    .inspect_err(|err| {
                        // i18n-ignore: log
                        eprintln!("atlas crew: group {id} skipped, unreadable: {err}")
                    })
                    .ok()
            })
            .collect();
        groups.sort_by_cached_key(|g| (g.created_at, g.name.to_lowercase(), g.id.clone()));
        groups
    }

    /// Create a group named `name` for `projects` (normalized here). The name is unique on the server,
    /// compared without regard to case.
    pub fn create_group(&self, name: &str, projects: &[String]) -> Result<Group, GroupError> {
        let name = valid_name(name)?;
        let projects = projects_of(projects)?;
        let _changes = CHANGES.lock();
        self.name_free(&name, None)?;
        let group = Group {
            id: paths::new_id(),
            name,
            projects,
            created_at: now_s(),
            max_agents: None,
            agent_memory_max: None,
            agent_cpu_max_pct: None,
            agent_io_read_bps_max: None,
            agent_io_write_bps_max: None,
            agent_heavy_hold_minutes: None,
            mission: None,
            extra: Default::default(),
        };
        self.save_group(&group)?;
        Ok(group)
    }

    /// Change the name and/or the projects of a group; what is `None` stays. Keys the file holds that this
    /// version does not know are written back as they were. Returns the group as it was and as it is now
    /// (the "as it was" is read under the lock, for the audit).
    pub fn update_group(
        &self,
        id: &str,
        name: Option<&str>,
        projects: Option<&[String]>,
    ) -> Result<(Group, Group), GroupError> {
        self.update_group_with(id, name, projects, GroupLimits::default())
    }

    /// [`CrewStore::update_group`] that also changes the group's limits (#807), all or nothing. `max_agents` is
    /// at least 1 (a group that may run nothing is a paused group) and, with the other groups', at most the
    /// server's (`GroupError::SlotsOverServer`); `agent_memory_max` is checked by the caller.
    pub fn update_group_with(
        &self,
        id: &str,
        name: Option<&str>,
        projects: Option<&[String]>,
        limits: GroupLimits,
    ) -> Result<(Group, Group), GroupError> {
        let name = name.map(valid_name).transpose()?;
        let projects = projects.map(projects_of).transpose()?;
        let mission = limits
            .mission
            .clone()
            .map(super::org::valid_mission)
            .transpose()?;
        if limits.max_agents == Some(Some(0)) {
            return Err(GroupError::Invalid {
                field: "max_agents",
                reason: "at least 1: a group that may run nothing is a paused group".into(),
            });
        }
        let _changes = CHANGES.lock();
        let before = self.load_group(id)?;
        let mut group = before.clone();
        if let Some(name) = name {
            self.name_free(&name, Some(id))?;
            group.name = name;
        }
        if let Some(projects) = projects {
            group.projects = projects;
        }
        if let Some(n) = limits.max_agents {
            group.max_agents = n;
            let server = self.load_crew_settings().max_agents;
            let sum = self.group_slot_sum(Some(id)) + n.unwrap_or(0);
            if sum > server {
                return Err(GroupError::SlotsOverServer { sum, server });
            }
        }
        if let Some(m) = limits.agent_memory_max {
            group.agent_memory_max = m;
        }
        if let Some(v) = limits.agent_cpu_max_pct {
            group.agent_cpu_max_pct = v;
        }
        if let Some(v) = limits.agent_io_read_bps_max {
            group.agent_io_read_bps_max = v;
        }
        if let Some(v) = limits.agent_io_write_bps_max {
            group.agent_io_write_bps_max = v;
        }
        if let Some(v) = limits.agent_heavy_hold_minutes {
            group.agent_heavy_hold_minutes = v;
        }
        if let Some(m) = mission {
            group.mission = m;
        }
        self.save_group(&group)?;
        Ok((before, group))
    }

    /// What the groups' `max_agents` add up to, `except` one group (the one being changed).
    pub fn group_slot_sum(&self, except: Option<&str>) -> usize {
        self.list_groups()
            .iter()
            .filter(|g| Some(g.id.as_str()) != except)
            .filter_map(|g| g.max_agents)
            .sum()
    }

    /// `Err` when the groups' `max_agents` add up to more than `max_agents`, the server's (#807).
    pub fn check_group_slots(&self, max_agents: usize) -> Result<(), GroupError> {
        let sum = self.group_slot_sum(None);
        if sum > max_agents {
            return Err(GroupError::SlotsOverServer {
                sum,
                server: max_agents,
            });
        }
        Ok(())
    }

    /// Delete a group that has no members, with the directory it owns (`groups/<id>/`).
    pub fn delete_group(&self, id: &str) -> Result<(), GroupError> {
        let path = self.group_path(id)?;
        let _changes = CHANGES.lock();
        self.load_group(id)?;
        let members = self.group_members().remove(id).map_or(0, |m| m.len());
        if members > 0 {
            return Err(GroupError::NotEmpty(members));
        }
        std::fs::remove_file(&path)?;
        match std::fs::remove_dir_all(self.groups_dir().join(id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// The group a crewmate is in: `None` for the default group (no membership file, or one that names a
    /// group that cannot be read).
    pub fn group_of(&self, crewmate_id: &str) -> Option<String> {
        let id = self.membership(crewmate_id)?;
        self.load_group(&id).is_ok().then_some(id)
    }

    /// The group a crewmate is in, `None` for the default group.
    pub fn group_of_crewmate(&self, crewmate_id: &str) -> Option<Group> {
        self.load_group(&self.group_of(crewmate_id)?).ok()
    }

    /// The group id a crewmate's membership file names, whether or not that group still reads.
    pub(super) fn membership(&self, crewmate_id: &str) -> Option<String> {
        self.membership_checked(crewmate_id).ok().flatten()
    }

    /// [`CrewStore::membership`] that tells a file that is not there (`Ok(None)`) from one that cannot be used (`Err`):
    /// what a rule is bound by must not read "in no group" because of a torn file.
    pub(super) fn membership_checked(&self, crewmate_id: &str) -> io::Result<Option<String>> {
        if !valid_id(crewmate_id) {
            return Ok(None);
        }
        #[derive(Deserialize)]
        struct Membership {
            group: String,
        }
        let path = self.membership_path(crewmate_id);
        let data = match std::fs::read(&path) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let bad = |why: String| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {why}", path.display()),
            )
        };
        let m: Membership = serde_json::from_slice(&data).map_err(|e| bad(e.to_string()))?;
        if !valid_id(&m.group) {
            return Err(bad("not a group id".into()));
        }
        Ok(Some(m.group))
    }

    /// Group id → the ids of its members, sorted. A group with no member has no entry.
    pub fn group_members(&self) -> BTreeMap<String, Vec<String>> {
        let live: std::collections::HashSet<String> =
            self.list_groups().into_iter().map(|g| g.id).collect();
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for dir in self.list_crewmate_dirs() {
            // A folder with neither definition is not a crewmate (a leftover `group.json`).
            if !(dir.join(FILE).exists() || dir.join(LEGACY_FILE).exists()) {
                continue;
            }
            let Some(id) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if let Some(group) = self.membership(&id).filter(|g| live.contains(g)) {
                out.entry(group).or_default().push(id);
            }
        }
        for members in out.values_mut() {
            members.sort();
        }
        out
    }

    /// Put a crewmate in `group`, or with `None` back in the default group. The crewmate and the group
    /// must exist; a deleted crewmate is never brought back as a directory. Returns the group it was in
    /// (read under the lock, for the audit).
    pub fn assign_group(
        &self,
        crewmate_id: &str,
        group: Option<&str>,
    ) -> Result<Option<String>, GroupError> {
        let _changes = CHANGES.lock();
        let before = self.group_of(crewmate_id);
        let gone = || GroupError::NoCrewmate(crewmate_id.to_string());
        if !valid_id(crewmate_id) {
            return Err(gone());
        }
        match group {
            Some(group) => {
                self.load_group(group)?;
                let data = serde_json::to_vec_pretty(&serde_json::json!({ "group": group }))
                    .map_err(|e| GroupError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
                // Checked and written under the lock a delete takes: it is before the delete (and
                // removed with the directory) or after it (and refused), never in between.
                self.with_live_dir(crewmate_id, |dir| {
                    if !(dir.join(FILE).exists() || dir.join(LEGACY_FILE).exists()) {
                        return Err(gone());
                    }
                    paths::write_private(&dir.join(MEMBERSHIP), &data)?;
                    Ok(())
                })
                .ok_or_else(gone)??;
            }
            None => {
                self.with_live_dir(crewmate_id, |dir| {
                    if !(dir.join(FILE).exists() || dir.join(LEGACY_FILE).exists()) {
                        return Err(gone());
                    }
                    match std::fs::remove_file(dir.join(MEMBERSHIP)) {
                        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
                        _ => Ok(()),
                    }
                })
                .ok_or_else(gone)??;
            }
        }
        Ok(before)
    }

    /// `<crew dir>/groups/<id>/status.json`: a group's own status, a file of its own like a crewmate's.
    fn group_status_path(&self, id: &str) -> PathBuf {
        self.groups_dir().join(id).join(super::status::FILE)
    }

    /// A group's status, `active` or `paused` (#685). No file is `active`. A file that cannot be read, or that
    /// holds a status this hostd does not know, holds the group paused (and is said in the log), like a
    /// crewmate's own: the owner's `group_resume` is the way out. Any status but `active` holds.
    pub(crate) fn group_status(&self, id: &str) -> Status {
        if !valid_id(id) {
            return Status::Active;
        }
        let path = self.group_status_path(id);
        super::status::read_at(&path).unwrap_or_else(|e| {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: {} is unreadable ({e}); group {id} stays paused until it is resumed",
                path.display()
            );
            Status::Paused
        })
    }

    /// Store a group's status. The group must exist; one writer at a time with the group changes, so a
    /// delete never leaves `groups/<id>/status.json` behind a group that is gone.
    pub(crate) fn set_group_status(&self, id: &str, status: Status) -> Result<(), GroupError> {
        let _changes = CHANGES.lock();
        self.load_group(id)?;
        Ok(super::status::write_at(
            &self.group_status_path(id),
            status,
        )?)
    }

    /// The group that holds this crewmate paused, if any: the group its membership file names, when that
    /// group's status is not `active`. Asked of the membership file, not of a group that reads: a group file
    /// that cannot be read must not let its members run while the group is paused (its status file is next to
    /// it). A group that was deleted has no status file (the delete removes its directory) and holds nobody.
    pub(crate) fn group_holding(&self, crewmate_id: &str) -> Option<String> {
        let id = self.membership(crewmate_id)?;
        (self.group_status(&id) != Status::Active).then_some(id)
    }

    /// `name` is not another group's name (case-insensitive); `own` is the id being renamed.
    fn name_free(&self, name: &str, own: Option<&str>) -> Result<(), GroupError> {
        let lower = name.to_lowercase();
        if self
            .list_groups()
            .iter()
            .any(|g| Some(g.id.as_str()) != own && g.name.to_lowercase() == lower)
        {
            return Err(GroupError::NameTaken(name.to_string()));
        }
        Ok(())
    }
}
