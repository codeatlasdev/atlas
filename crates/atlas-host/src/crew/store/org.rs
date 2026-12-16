//! Organization inside a group (#698, R1): teams, a crewmate's team, `reports_to` and charter. The layout and why it is
//! built this way are in `docs/architecture/crew-autonomous-organizations/organization.md`.
//!
//! ```text
//! <crew dir>/groups/<group id>/teams/<team id>.json   a team: id, name, mission?, created_at (+ keys later items add)
//! <crew dir>/crew/<crewmate id>/org.json              {team?, reports_to?, charter?}; absent = none
//! <crew dir>/crew/policy/teams/<team id>.json         a team's policy (`crew::policy`, the same file as the crew's)
//! ```
//!
//! Never a field of `crew.json`, `crewmate.json` or `group.json` (each is rewritten whole by a hostd that does not know
//! the new keys). **Validity is decided on read and nothing cascades**: a `team` counts only while its file exists in
//! the crewmate's *current* group, a `reports_to` only while the manager exists in that group, is not the crewmate and
//! is not on a cycle. Anything else reads as absent and is left in the file, so a move to another group, a deleted
//! manager or a hostd that rolled back leaves every file as it was, and moving back brings the place back. Ids are
//! random and never reused, so nothing can be captured by a stranger in between.
//!
//! The reads R3, R5 and R6 call are [`CrewStore::team_of`], [`CrewStore::team_members`], [`CrewStore::org_of`],
//! [`CrewStore::reports_of`], [`CrewStore::manager_chain`] and [`CrewStore::org_snapshot`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::groups::{CHANGES, GroupError, valid_id};
use super::{CrewStore, FILE, LEGACY_FILE, now_s};
use crate::paths;

/// The folder of a group's teams under `groups/<group id>/`.
const DIR: &str = "teams";
/// A crewmate's file of its place in the organization.
pub(crate) const ORG: &str = "org.json";
/// A team's name: 1 to this many characters once trimmed.
pub const MAX_TEAM_NAME: usize = 40;
/// Teams in one group.
pub const MAX_TEAMS: usize = 20;
/// A mission (a group's, a team's or a charter's), in characters.
pub const MAX_MISSION: usize = 500;
/// Owned path globs in a charter, and the characters of one.
pub const MAX_OWNS: usize = 20;
pub const MAX_OWN: usize = 200;
/// A charter's escalation, in characters.
pub const MAX_ESCALATION: usize = 1000;
/// The longest chain of managers above a crewmate: it bounds every walk up the graph.
pub const MAX_CHAIN: usize = 8;

#[derive(Debug)]
pub enum OrgError {
    /// An argument that cannot be used.
    Invalid {
        field: &'static str,
        reason: String,
    },
    TeamNotFound(String),
    TeamNameTaken(String),
    /// The team still has this many members.
    TeamNotEmpty(usize),
    /// The crewmate is in no group, so there is no team to join.
    NoGroup(String),
    /// `field` (`reports_to`) names `id`, which is not a crewmate of the same group.
    CrossGroup {
        field: &'static str,
        id: String,
    },
    SelfReport,
    /// The new edge would close a cycle; the chain is the manager and the managers above it, ending at the crewmate.
    Cycle(Vec<String>),
    TooDeep,
    NoCrewmate(String),
    Group(GroupError),
    Io(io::Error),
}

impl std::fmt::Display for OrgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { field, reason } => write!(f, "{field}: {reason}"),
            Self::TeamNotFound(id) => write!(f, "team {id} not found"),
            Self::TeamNameTaken(n) => write!(f, "a team named {n} already exists in the group"),
            Self::TeamNotEmpty(n) => write!(f, "the team still has {n} member(s)"),
            Self::NoGroup(id) => write!(f, "crewmate {id} is in no group: a team needs one"),
            Self::CrossGroup { field, id } => {
                write!(f, "{field}: {id} is not a crewmate of this group")
            }
            Self::SelfReport => write!(f, "a crewmate cannot report to itself"),
            Self::Cycle(chain) => write!(f, "that would make a cycle: {}", chain.join(" -> ")),
            Self::TooDeep => write!(f, "a chain of managers is at most {MAX_CHAIN} long"),
            Self::NoCrewmate(id) => write!(f, "crewmate {id} not found"),
            Self::Group(e) => write!(f, "{e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for OrgError {}

impl From<io::Error> for OrgError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<GroupError> for OrgError {
    fn from(e: GroupError) -> Self {
        Self::Group(e)
    }
}

fn invalid(field: &'static str, reason: impl Into<String>) -> OrgError {
    OrgError::Invalid {
        field,
        reason: reason.into(),
    }
}

/// One line of text an owner wrote, trimmed; `None` when nothing is left. `max` characters, no control characters.
fn text(field: &'static str, raw: &str, max: usize) -> Result<Option<String>, OrgError> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.chars().count() > max {
        return Err(invalid(field, format!("must be at most {max} characters")));
    }
    if t.chars().any(|c| c.is_control() && c != '\n') {
        return Err(invalid(field, "must not contain control characters"));
    }
    Ok(Some(t.to_string()))
}

/// A mission as a group or a team keeps it: trimmed, at most [`MAX_MISSION`] characters; `None` (or blank) takes it off.
pub(crate) fn valid_mission(m: Option<String>) -> Result<Option<String>, GroupError> {
    match m {
        None => Ok(None),
        Some(m) => text("mission", &m, MAX_MISSION).map_err(|e| match e {
            OrgError::Invalid { field, reason } => GroupError::Invalid { field, reason },
            _ => unreachable!("text() only returns Invalid"),
        }),
    }
}

/// A team file. Keys this version does not know are kept and written back (`extra`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Team {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission: Option<String>,
    pub created_at: u64,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// What a crewmate is for, written by the owner. Text hostd renders into the prompt; never a permission.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Charter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission: Option<String>,
    /// Path globs the crewmate owns. Advisory: a routing input for R5, not a rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owns: Vec<String>,
    /// When to stop and ask, and whom.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation: Option<String>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl Charter {
    fn is_empty(&self) -> bool {
        self.mission.is_none()
            && self.owns.is_empty()
            && self.escalation.is_none()
            && self.extra.is_empty()
    }

    /// The charter as stored: text trimmed, lengths checked, an empty charter is none. Keys this version does not know
    /// are dropped: a client or an archive is no way to write what a later version will read as hostd's own.
    fn checked(self) -> Result<Option<Charter>, OrgError> {
        let mission = self
            .mission
            .map(|m| text("charter.mission", &m, MAX_MISSION))
            .transpose()?
            .flatten();
        let escalation = self
            .escalation
            .map(|m| text("charter.escalation", &m, MAX_ESCALATION))
            .transpose()?
            .flatten();
        if self.owns.len() > MAX_OWNS {
            return Err(invalid("charter.owns", format!("at most {MAX_OWNS} paths")));
        }
        let mut owns = vec![];
        for o in &self.owns {
            let o = o.trim();
            if o.is_empty() || o.chars().count() > MAX_OWN || o.chars().any(char::is_control) {
                return Err(invalid(
                    "charter.owns",
                    format!("a path is 1 to {MAX_OWN} characters on one line"),
                ));
            }
            if !owns.iter().any(|x| x == o) {
                owns.push(o.to_string());
            }
        }
        let c = Charter {
            mission,
            owns,
            escalation,
            extra: Default::default(),
        };
        Ok((!c.is_empty()).then_some(c))
    }
}

/// `crew/<id>/org.json` as it is on disk. Unknown keys are kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct OrgFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    team: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reports_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    charter: Option<Charter>,
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}

impl OrgFile {
    fn is_empty(&self) -> bool {
        self.team.is_none()
            && self.reports_to.is_none()
            && self.charter.is_none()
            && self.extra.is_empty()
    }

    /// An `org.json` of an archive, decoded and its charter checked: what is wrong refuses the import.
    pub(crate) fn from_archive(data: &[u8]) -> Result<Self, String> {
        let mut f: OrgFile = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        f.charter = match f.charter.take() {
            Some(c) => c.checked().map_err(|e| e.to_string())?,
            None => None,
        };
        // Keys this version does not know are not carried in (`Charter::checked`).
        f.extra.clear();
        Ok(f)
    }

    /// The file for its new place: a team and a manager follow the ids the import gave them (`teams`, `crewmates`: old to
    /// new), and one the archive does not carry is dropped (it would name nothing here). `None` when nothing is left.
    pub(crate) fn remapped(
        mut self,
        teams: &HashMap<String, String>,
        crewmates: &HashMap<String, String>,
    ) -> Option<Self> {
        self.team = self.team.and_then(|t| teams.get(&t).cloned());
        self.reports_to = self.reports_to.and_then(|m| crewmates.get(&m).cloned());
        (!self.is_empty()).then_some(self)
    }

    pub(crate) fn to_bytes(&self) -> serde_json::Result<Vec<u8>> {
        serde_json::to_vec_pretty(self)
    }
}

impl Team {
    /// A team file of an archive, decoded and checked (name and mission by the rules of a new one).
    pub(crate) fn from_archive(data: &[u8]) -> Result<Self, String> {
        let mut t: Team = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        t.name = CrewStore::team_name(&t.name).map_err(|e| e.to_string())?;
        t.mission = match t.mission.take() {
            Some(m) => text("mission", &m, MAX_MISSION).map_err(|e| e.to_string())?,
            None => None,
        };
        // Keys this version does not know are not carried in (`Charter::checked`).
        t.extra.clear();
        Ok(t)
    }
}

impl CrewStore {
    /// Store a team of an imported group under `group`, with the id it was given.
    pub(crate) fn import_team(&self, group: &str, team: &Team) -> Result<(), OrgError> {
        self.save_team(group, team)
    }
}

/// A crewmate's place as clients and prompts read it: the file after validation (module docs).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Org {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub team: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reports_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub charter: Option<Charter>,
}

impl Org {
    pub fn is_empty(&self) -> bool {
        self.team.is_none() && self.reports_to.is_none() && self.charter.is_none()
    }
}

/// A change to a crewmate's place. `None` leaves a key as it is; `Some(None)` takes it off.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OrgChange {
    pub team: Option<Option<String>>,
    pub reports_to: Option<Option<String>>,
    pub charter: Option<Option<Charter>>,
}

/// Every crewmate's place, read in one pass: what the listings, the graph and the prompts use.
#[derive(Debug, Default)]
pub struct OrgSnapshot {
    orgs: BTreeMap<String, Org>,
    /// Group id -> its teams, oldest first.
    teams: BTreeMap<String, Vec<Team>>,
    /// The group each crewmate is in (only those in one that reads).
    groups: BTreeMap<String, String>,
}

impl OrgSnapshot {
    /// The place of `id`; empty for a crewmate that has none.
    pub fn org(&self, id: &str) -> Org {
        self.orgs.get(id).cloned().unwrap_or_default()
    }

    /// `Some` only for a crewmate with something in its place.
    pub fn org_if_any(&self, id: &str) -> Option<&Org> {
        self.orgs.get(id).filter(|o| !o.is_empty())
    }

    pub fn teams_of_group(&self, group: &str) -> &[Team] {
        self.teams.get(group).map_or(&[], Vec::as_slice)
    }

    /// Members of a team, sorted.
    pub fn team_members(&self, team: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .orgs
            .iter()
            .filter(|(_, o)| o.team.as_deref() == Some(team))
            .map(|(id, _)| id.clone())
            .collect();
        v.sort();
        v
    }

    /// Direct reports of `id`, sorted.
    pub fn reports_of(&self, id: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .orgs
            .iter()
            .filter(|(_, o)| o.reports_to.as_deref() == Some(id))
            .map(|(c, _)| c.clone())
            .collect();
        v.sort();
        v
    }

    /// The managers above `id`, nearest first, at most [`MAX_CHAIN`].
    pub fn manager_chain(&self, id: &str) -> Vec<String> {
        let mut chain = vec![];
        let mut at = id;
        while let Some(m) = self.orgs.get(at).and_then(|o| o.reports_to.as_deref()) {
            if chain.len() >= MAX_CHAIN || chain.iter().any(|c| c == m) || m == id {
                break;
            }
            chain.push(m.to_string());
            at = m;
        }
        chain
    }

    /// The group `id` is in, if it is in one that reads.
    pub fn group_of(&self, id: &str) -> Option<&str> {
        self.groups.get(id).map(String::as_str)
    }

    /// Edges of the validated graph, `(crewmate, manager)`.
    pub fn edges(&self) -> impl Iterator<Item = (&str, &str)> {
        self.orgs
            .iter()
            .filter_map(|(c, o)| Some((c.as_str(), o.reports_to.as_deref()?)))
    }

    /// The height of the subtree under `id`, in edges (0 for a crewmate nobody reports to).
    fn height(&self, id: &str) -> usize {
        let mut depth = 0;
        let mut level = vec![id.to_string()];
        let mut seen: HashSet<String> = level.iter().cloned().collect();
        loop {
            let next: Vec<String> = level
                .iter()
                .flat_map(|m| self.reports_of(m))
                .filter(|c| seen.insert(c.clone()))
                .collect();
            if next.is_empty() {
                return depth;
            }
            depth += 1;
            level = next;
        }
    }
}

impl CrewStore {
    /// `<crew dir>/groups/<group id>/teams/`
    fn teams_dir(&self, group: &str) -> PathBuf {
        self.groups_dir().join(group).join(DIR)
    }

    fn team_path(&self, group: &str, team: &str) -> Option<PathBuf> {
        (valid_id(group) && valid_id(team))
            .then(|| self.teams_dir(group).join(format!("{team}.json")))
    }

    /// `<crew dir>/crew/<crewmate id>/org.json`
    fn org_path(&self, crewmate: &str) -> PathBuf {
        self.crewmate_dir(crewmate).join(ORG)
    }

    /// Whether a crewmate with a definition is on this server (readable or not).
    fn crewmate_exists(&self, id: &str) -> bool {
        valid_id(id) && {
            let dir = self.crewmate_dir(id);
            dir.join(FILE).exists() || dir.join(LEGACY_FILE).exists()
        }
    }

    // ── teams ────────────────────────────────────────────────────────────────

    /// One team of `group`. A file whose `id` is not its name is not that team.
    pub fn load_team_in(&self, group: &str, id: &str) -> Result<Team, OrgError> {
        let not_found = || OrgError::TeamNotFound(id.to_string());
        let path = self.team_path(group, id).ok_or_else(not_found)?;
        let data = match std::fs::read(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(not_found()),
            other => other?,
        };
        let team: Team = serde_json::from_slice(&data)
            .map_err(|e| OrgError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
        if team.id != id {
            return Err(OrgError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} says id {}", path.display(), team.id),
            )));
        }
        Ok(team)
    }

    /// The team `id` and the group it is in. At most one stat per group.
    pub fn find_team(&self, id: &str) -> Option<(String, Team)> {
        if !valid_id(id) {
            return None;
        }
        self.list_groups().into_iter().find_map(|g| {
            let team = self.load_team_in(&g.id, id).ok()?;
            Some((g.id, team))
        })
    }

    /// A group's teams, oldest first. A file that cannot be read is skipped and named in hostd's log.
    pub fn list_teams(&self, group: &str) -> Vec<Team> {
        if !valid_id(group) {
            return vec![];
        }
        let Ok(rd) = std::fs::read_dir(self.teams_dir(group)) else {
            return vec![];
        };
        let mut teams: Vec<Team> = rd
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let id = name.strip_suffix(".json")?.to_string();
                self.load_team_in(group, &id)
                    .inspect_err(|err| {
                        // i18n-ignore: log
                        eprintln!("atlas crew: team {id} skipped, unreadable: {err}")
                    })
                    .ok()
            })
            .collect();
        teams.sort_by_cached_key(|t| (t.created_at, t.name.to_lowercase(), t.id.clone()));
        teams
    }

    fn save_team(&self, group: &str, team: &Team) -> Result<(), OrgError> {
        let path = self
            .team_path(group, &team.id)
            .ok_or_else(|| OrgError::TeamNotFound(team.id.clone()))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let data = serde_json::to_vec_pretty(team)
            .map_err(|e| OrgError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
        paths::write_private(&path, &data)?;
        Ok(())
    }

    fn team_name_free(&self, group: &str, name: &str, own: Option<&str>) -> Result<(), OrgError> {
        let lower = name.to_lowercase();
        if self
            .list_teams(group)
            .iter()
            .any(|t| Some(t.id.as_str()) != own && t.name.to_lowercase() == lower)
        {
            return Err(OrgError::TeamNameTaken(name.to_string()));
        }
        Ok(())
    }

    fn team_name(raw: &str) -> Result<String, OrgError> {
        let name = raw.trim();
        if name.is_empty() || name.chars().count() > MAX_TEAM_NAME {
            return Err(invalid(
                "name",
                format!("must be 1 to {MAX_TEAM_NAME} characters"),
            ));
        }
        if name.chars().any(char::is_control) {
            return Err(invalid("name", "must not contain control characters"));
        }
        Ok(name.to_string())
    }

    /// A team of `group` named `name` (unique in the group without regard to case), at most [`MAX_TEAMS`] per group.
    pub fn create_team(
        &self,
        group: &str,
        name: &str,
        mission: Option<&str>,
    ) -> Result<Team, OrgError> {
        let name = Self::team_name(name)?;
        let mission = mission
            .map(|m| text("mission", m, MAX_MISSION))
            .transpose()?
            .flatten();
        let _changes = CHANGES.lock();
        self.load_group(group)?;
        self.team_name_free(group, &name, None)?;
        if self.list_teams(group).len() >= MAX_TEAMS {
            return Err(invalid(
                "name",
                format!("a group has at most {MAX_TEAMS} teams"),
            ));
        }
        let team = Team {
            id: paths::new_id(),
            name,
            mission,
            created_at: now_s(),
            extra: Default::default(),
        };
        self.save_team(group, &team)?;
        Ok(team)
    }

    /// Rename a team and/or change its mission (`Some(None)` takes it off). Returns the group, the team as it was and as
    /// it is.
    pub fn update_team(
        &self,
        id: &str,
        name: Option<&str>,
        mission: Option<Option<&str>>,
    ) -> Result<(String, Team, Team), OrgError> {
        let name = name.map(Self::team_name).transpose()?;
        let mission = mission
            .map(|m| {
                m.map(|m| text("mission", m, MAX_MISSION))
                    .transpose()
                    .map(Option::flatten)
            })
            .transpose()?;
        let _changes = CHANGES.lock();
        let (group, before) = self
            .find_team(id)
            .ok_or_else(|| OrgError::TeamNotFound(id.to_string()))?;
        let mut team = before.clone();
        if let Some(name) = name {
            self.team_name_free(&group, &name, Some(id))?;
            team.name = name;
        }
        if let Some(m) = mission {
            team.mission = m;
        }
        self.save_team(&group, &team)?;
        Ok((group, before, team))
    }

    /// Delete a team that has no members. Returns the group it was in.
    pub fn delete_team(&self, id: &str) -> Result<(String, Team), OrgError> {
        let _changes = CHANGES.lock();
        let (group, team) = self
            .find_team(id)
            .ok_or_else(|| OrgError::TeamNotFound(id.to_string()))?;
        let members = self.team_members(id).len();
        if members > 0 {
            return Err(OrgError::TeamNotEmpty(members));
        }
        let path = self
            .team_path(&group, id)
            .ok_or_else(|| OrgError::TeamNotFound(id.to_string()))?;
        std::fs::remove_file(path)?;
        Ok((group, team))
    }

    // ── a crewmate's place ───────────────────────────────────────────────────

    /// The file as it is: `Ok(None)` when there is none, an error when it exists and cannot be read.
    fn read_org_file(&self, crewmate: &str) -> io::Result<Option<OrgFile>> {
        if !valid_id(crewmate) {
            return Ok(None);
        }
        let path = self.org_path(crewmate);
        match std::fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).map(Some).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: {e}", path.display()),
                )
            }),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// [`CrewStore::read_org_file`] for a read that has no place to put an error: said in the log, read as none.
    fn org_file_or_none(&self, crewmate: &str) -> Option<OrgFile> {
        self.read_org_file(crewmate)
            .inspect_err(|e| {
                // i18n-ignore: log
                eprintln!("atlas crew: org.json of {crewmate} is unreadable ({e})")
            })
            .ok()
            .flatten()
    }

    /// The team a crewmate is in: the id its `org.json` names, if that team's file is in the crewmate's current group.
    /// This is the one authorization question R3's team-scoped records ask: a file that cannot be read says no team
    /// (the closed side for an access check). What a team's rules bind uses [`CrewStore::try_team_of`].
    pub fn team_of(&self, crewmate: &str) -> Option<String> {
        self.try_team_of(crewmate).ok().flatten()
    }

    /// [`CrewStore::team_of`] for what must not read "no team" when a file is torn: `Ok(None)` is no `org.json`, no team
    /// in it, no group, or a team that is not in the group; `Err` is a file that exists and cannot be used (`org.json`,
    /// the membership or the team's file), and the policy holds the member's calls for it. One small read when the
    /// crewmate has no team: what the policy asks for every call.
    pub fn try_team_of(&self, crewmate: &str) -> Result<Option<String>, String> {
        let Some(team) = self
            .read_org_file(crewmate)
            .map_err(|e| e.to_string())?
            .and_then(|f| f.team)
        else {
            return Ok(None);
        };
        let Some(group) = self
            .membership_checked(crewmate)
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        match self.load_group(&group) {
            Ok(_) => {}
            Err(GroupError::NotFound(_)) => return Ok(None),
            Err(e) => return Err(e.to_string()),
        }
        match self.load_team_in(&group, &team) {
            Ok(_) => Ok(Some(team)),
            Err(OrgError::TeamNotFound(_)) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Whether team `id` has a policy file on this server (`crew/policy/teams/<id>.json`): what an export records, so
    /// an import can say which teams had rules (the files do not travel).
    pub(crate) fn team_has_policy_file(&self, id: &str) -> bool {
        // tree-access: hostd's own policy folder under the hostd dir
        valid_id(id)
            && self
                .base
                .join(super::DIR)
                .join(crate::crew::policy::DIR)
                .join("teams")
                .join(format!("{id}.json"))
                .is_file()
    }

    /// Members of `team`, sorted. Empty for a team that does not exist.
    pub fn team_members(&self, team: &str) -> Vec<String> {
        self.org_snapshot().team_members(team)
    }

    /// Every crewmate's place, validated (module docs), read in one pass.
    pub fn org_snapshot(&self) -> OrgSnapshot {
        let live: HashSet<String> = self.list_groups().into_iter().map(|g| g.id).collect();
        let mut snap = OrgSnapshot::default();
        let mut raw: BTreeMap<String, OrgFile> = BTreeMap::new();
        let mut present: HashSet<String> = HashSet::new();
        for dir in self.list_crewmate_dirs() {
            if !(dir.join(FILE).exists() || dir.join(LEGACY_FILE).exists()) {
                continue;
            }
            let Some(id) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if let Some(g) = self.membership(&id).filter(|g| live.contains(g)) {
                snap.groups.insert(id.clone(), g);
            }
            if let Some(f) = self.org_file_or_none(&id) {
                raw.insert(id.clone(), f);
            }
            present.insert(id);
        }
        for g in live {
            // A group's teams are read only when somebody names one.
            if raw
                .iter()
                .any(|(c, f)| f.team.is_some() && snap.groups.get(c).is_some_and(|cg| *cg == g))
            {
                snap.teams.insert(g.clone(), self.list_teams(&g));
            }
        }
        // The edges a file names that are valid so far (same group, the manager is here, not itself).
        let candidate: HashMap<&str, &str> = raw
            .iter()
            .filter_map(|(c, f)| {
                let m = f.reports_to.as_deref()?;
                (m != c && present.contains(m) && snap.groups.get(c) == snap.groups.get(m))
                    .then_some((c.as_str(), m))
            })
            .collect();
        // A crewmate on a cycle is a root, and so is every other one on it.
        let on_cycle: HashSet<&str> = candidate
            .keys()
            .copied()
            .filter(|start| {
                let mut at = *start;
                for _ in 0..=candidate.len() {
                    match candidate.get(at) {
                        Some(next) if next == start => return true,
                        Some(next) => at = next,
                        None => return false,
                    }
                }
                false
            })
            .collect();
        for (id, f) in &raw {
            let team = f.team.clone().filter(|t| {
                snap.groups.get(id).is_some_and(|g| {
                    snap.teams
                        .get(g)
                        .is_some_and(|ts| ts.iter().any(|x| &x.id == t))
                })
            });
            let reports_to = candidate
                .get(id.as_str())
                .filter(|_| !on_cycle.contains(id.as_str()))
                .map(|m| (*m).to_string());
            let org = Org {
                team,
                reports_to,
                charter: f.charter.clone(),
            };
            if !org.is_empty() {
                snap.orgs.insert(id.clone(), org);
            }
        }
        snap
    }

    /// The place of one crewmate, validated.
    pub fn org_of(&self, crewmate: &str) -> Org {
        // Most crewmates have no file: nothing else is read for them.
        if self.org_file_or_none(crewmate).is_none() {
            return Org::default();
        }
        self.org_snapshot().org(crewmate)
    }

    /// Direct reports of a crewmate, sorted.
    pub fn reports_of(&self, crewmate: &str) -> Vec<String> {
        self.org_snapshot().reports_of(crewmate)
    }

    /// The managers above a crewmate, nearest first, at most [`MAX_CHAIN`].
    pub fn manager_chain(&self, crewmate: &str) -> Vec<String> {
        self.org_snapshot().manager_chain(crewmate)
    }

    /// Change a crewmate's place. What would not read back is refused (module docs): a team of another group, a manager
    /// of another group, a cycle, a chain longer than [`MAX_CHAIN`]. Returns the place as it was and as it is.
    pub fn set_org(&self, crewmate: &str, change: OrgChange) -> Result<(Org, Org), OrgError> {
        let charter = match change.charter.clone() {
            Some(Some(c)) => Some(c.checked()?),
            Some(None) => Some(None),
            None => None,
        };
        let gone = || OrgError::NoCrewmate(crewmate.to_string());
        if !valid_id(crewmate) {
            return Err(gone());
        }
        let _changes = CHANGES.lock();
        if !self.crewmate_exists(crewmate) {
            return Err(gone());
        }
        let snap = self.org_snapshot();
        let before = snap.org(crewmate);
        let group = self.group_of(crewmate);
        let mut file = self.read_org_file(crewmate)?.unwrap_or_default();

        if let Some(team) = &change.team {
            file.team = match team {
                None => None,
                Some(t) => {
                    let group = group
                        .as_deref()
                        .ok_or_else(|| OrgError::NoGroup(crewmate.to_string()))?;
                    self.load_team_in(group, t)?;
                    Some(t.clone())
                }
            };
        }
        if let Some(manager) = &change.reports_to {
            file.reports_to = match manager {
                None => None,
                Some(m) => {
                    if m == crewmate {
                        return Err(OrgError::SelfReport);
                    }
                    let cross = || OrgError::CrossGroup {
                        field: "reports_to",
                        id: m.clone(),
                    };
                    if !self.crewmate_exists(m) || self.group_of(m) != group {
                        return Err(cross());
                    }
                    let up = snap.manager_chain(m);
                    if up.iter().any(|c| c == crewmate) {
                        // The chain a client shows: the crewmate, then who it would report through, back to itself.
                        let mut chain = vec![m.clone()];
                        chain.extend(up.into_iter().take_while(|c| c != crewmate));
                        chain.push(crewmate.to_string());
                        return Err(OrgError::Cycle(chain));
                    }
                    if snap.height(crewmate) + 1 + up.len() > MAX_CHAIN {
                        return Err(OrgError::TooDeep);
                    }
                    Some(m.clone())
                }
            };
        }
        if let Some(c) = charter {
            // What a newer hostd wrote beside the keys we know stays; the keys a client sent that we do not know never
            // arrive (`Charter::checked`).
            let kept = file.charter.take().map(|o| o.extra).unwrap_or_default();
            file.charter = c.map(|c| Charter { extra: kept, ..c });
        }

        // Checked and written under the lock a delete takes: before the delete (and removed with the directory) or
        // after it (and refused), never in between.
        self.with_live_dir(crewmate, |dir| {
            if !(dir.join(FILE).exists() || dir.join(LEGACY_FILE).exists()) {
                return Err(gone());
            }
            if file.is_empty() {
                match std::fs::remove_file(dir.join(ORG)) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                    _ => return Ok(()),
                }
            }
            let data = serde_json::to_vec_pretty(&file)
                .map_err(|e| OrgError::Io(io::Error::new(io::ErrorKind::InvalidData, e)))?;
            paths::write_private(&dir.join(ORG), &data)?;
            Ok(())
        })
        .ok_or_else(gone)??;
        let after = self.org_snapshot().org(crewmate);
        Ok((before, after))
    }
}
