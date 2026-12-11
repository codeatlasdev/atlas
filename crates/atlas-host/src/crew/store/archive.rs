//! The crew export/import archive (issue #202): one versioned `.tar.gz` of crewmate definitions, memory,
//! task history, automations, usage and `crew.json`, so a crew server's data can be backed up, moved,
//! or kept through an uninstall.
//!
//! Layout (the manifest is always the first entry; there is no other kind of entry):
//!
//! ```text
//! manifest.json                 [`Manifest`]: format version, atlas version, crewmates, groups, created_at
//! crew.json                     crew-wide settings (never `paused`)
//! groups/<id>.json              a crew group's file (format 2, only when the export names groups, #804)
//! groups/<id>/instructions.md  defaults.json   what the group carries for its members (#805)
//! groups/<id>/secrets.json  vault.json  secret-meta.json   only with `secrets: true` (R8, #705: the vault and the meta are format 4)
//! groups/<id>/teams/<team>.json a team of the group (format 3, #698); its policy file is not carried
//! crew/<id>/crewmate.json       definition + automations (a pre-rename `bot.json` is written under this name)
//! crew/<id>/memory.md  tasks.jsonl  usage.jsonl  usage-<date>.jsonl.gz
//! crew/<id>/group.json          the membership, for a member of an exported group
//! crew/<id>/secrets.json  vault.json  secret-meta.json     only with `secrets: true`
//! crew/<id>/defaults.json       the automation authors a member took from its group
//! crew/<id>/org.json            team, reports_to and charter (format 3, #698)
//! ```
//!
//! An archive without groups is format 1 and imports on every atlas that reads the archive at all; one with
//! groups is format 2, one with teams or a crewmate's `org.json` format 3: an older atlas refuses either whole ("update
//! atlas") instead of dropping what it does not know. One that carries a vault or the secrets' meta files
//! (`--with-secrets` on a server that has leased secrets) is format 4: an atlas from before R8 would drop them and
//! import the secrets as if the vault did not exist, so it refuses the archive whole. A format an atlas does not name
//! is refused.
//!
//! Never exported: the `work/` checkout, `session.json` (an agent session id means nothing on another
//! machine), `<trigger>_seen.jsonl` (per-machine GitHub dedupe), agent sign-in files (they live outside
//! the crew dir), and `runs/<task>.jsonl` (the tool-call journal: local evidence of one run; a task that
//! was running at export time would appear as uncertain on the new machine, which is confusing and wrong). Import validates everything (format, ids, entry paths, collisions) before it writes a
//! byte, and never replaces an existing crewmate or the settings of a crew that has some.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::path::Component;

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use super::group_config::{self, GroupDefaults};
use super::groups::{Group, MEMBERSHIP, normalize_projects, valid_id, valid_name};
use super::org::{ORG, OrgFile, Team};
use super::secrets::{ENV_FILE, META_FILE, Meta, VAULT_FILE};
use super::{CrewSettings, CrewStore, Crewmate, TriggerKind, now_s};
use crate::paths;

/// The layout of an archive without groups. Bumped when the layout changes in a way an older import cannot read.
pub const FORMAT_VERSION: u32 = 1;
/// An archive that carries crew groups (`groups/<id>.json`, `crew/<id>/group.json`).
pub const FORMAT_GROUPS: u32 = 2;
/// An archive that carries teams (`groups/<id>/teams/<team>.json`) or a crewmate's `org.json` (#698).
pub const FORMAT_ORG: u32 = 3;
/// An archive that carries `vault.json` or `secret-meta.json` (R8, #705): [`reads`] names the formats this atlas reads
/// one by one, never "up to".
pub const FORMAT_SECRETS: u32 = 4;

/// Whether this atlas reads an archive of `format`.
fn reads(format: u32) -> bool {
    matches!(
        format,
        FORMAT_VERSION | FORMAT_GROUPS | FORMAT_ORG | FORMAT_SECRETS
    )
}

/// A file of a crewmate's or a group's directory that holds a credential, or says what one is.
fn is_secret_file(name: &str) -> bool {
    matches!(name, ENV_FILE | VAULT_FILE | META_FILE)
}
/// The first entry of every archive.
pub const MANIFEST: &str = "manifest.json";
const SETTINGS: &str = "crew.json";
const DEFINITION: &str = "crewmate.json";
/// How many fresh ids `plan_ids` draws before giving up (random 128-bit ids never collide in practice).
const FRESH_TRIES: usize = 16;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestCrewmate {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ManifestGroup {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    /// The atlas version that wrote the archive.
    pub atlas_version: String,
    /// Unix seconds.
    pub created_at: u64,
    /// Whether `secrets.json` files and webhook tokens are inside.
    pub secrets: bool,
    pub crewmates: Vec<ManifestCrewmate>,
    /// The crew groups inside (format 2); absent in a format 1 archive.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<ManifestGroup>,
    /// The teams inside (format 3) that had a policy file on the server that exported them. The files do not travel; this
    /// is how an import says which teams arrive without their rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub teams_with_policy: Vec<String>,
}

#[derive(Debug)]
pub enum ImportError {
    /// Not a gzip'd tar, or truncated.
    Unreadable(String),
    /// A tar without `manifest.json` first: not one of ours.
    NoManifest,
    /// A `format` this atlas does not read (see [`reads`]).
    UnsupportedFormat(u32),
    /// An entry or id that could write outside its crewmate's directory, or is not in the layout.
    BadEntry(String),
    /// These ids already exist and `--rename` was not given.
    Collision(Vec<String>),
    /// These groups (by name) already exist on this server, by id or by name, and `--rename` was not given.
    GroupCollision(Vec<String>),
    Io(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(e) => write!(f, "not a crew archive ({e})"),
            Self::NoManifest => write!(f, "not a crew archive (no {MANIFEST} first)"),
            Self::UnsupportedFormat(v) => write!(
                f,
                "archive format {v} is not supported by this atlas (it reads formats {FORMAT_VERSION} to {FORMAT_SECRETS}); update atlas"
            ),
            Self::BadEntry(e) => write!(f, "refused unsafe archive entry: {e}"),
            Self::Collision(ids) => write!(
                f,
                "crewmate id(s) already on this server: {}; pass --rename to import them under new ids",
                ids.join(", ")
            ),
            Self::GroupCollision(names) => write!(
                f,
                "group(s) already on this server: {}; pass --rename to import them under new ids and names",
                names.join(", ")
            ),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<std::io::Error> for ImportError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub old_id: String,
    pub new_id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedGroup {
    pub old_id: String,
    pub new_id: String,
    /// The name it was stored under (`rename` may have changed it).
    pub name: String,
    /// The name it had in the archive.
    pub old_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportedTeam {
    pub old_id: String,
    pub new_id: String,
    pub name: String,
    /// The team had a policy file where it was exported; its members arrive without those rules (the file does not travel).
    pub had_policy: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportReport {
    pub imported: Vec<Imported>,
    pub groups: Vec<ImportedGroup>,
    /// The teams that came with the groups (#698); their policy files do not travel.
    pub teams: Vec<ImportedTeam>,
    /// `crew.json` was restored (the target had none).
    pub settings_restored: bool,
}

/// Whether a file directly inside a crewmate's directory goes into the archive. By file name alone,
/// and an allow-list: anything not named here (the checkout, sessions, sign-in files, a future cache)
/// stays out.
pub fn is_exported(name: &str, with_secrets: bool) -> bool {
    match name {
        DEFINITION
        | super::LEGACY_FILE
        | MEMBERSHIP
        | ORG
        | group_config::DEFAULTS
        | "memory.md"
        | "tasks.jsonl"
        | "usage.jsonl" => true,
        ENV_FILE | VAULT_FILE | META_FILE => with_secrets,
        n => super::usage::is_rotated_name(n),
    }
}

/// Old id → id to store it under. Free ids stay. A taken id is an error, or with `rename` a fresh
/// id from `fresh` that is neither taken nor another incoming id.
pub fn plan_ids(
    incoming: &[String],
    taken: impl Fn(&str) -> bool,
    rename: bool,
    mut fresh: impl FnMut() -> String,
) -> Result<HashMap<String, String>, ImportError> {
    let colliding: Vec<String> = incoming.iter().filter(|i| taken(i)).cloned().collect();
    if !colliding.is_empty() && !rename {
        return Err(ImportError::Collision(colliding));
    }
    let mut used: HashSet<String> = incoming.iter().cloned().collect();
    let mut map: HashMap<String, String> =
        incoming.iter().map(|i| (i.clone(), i.clone())).collect();
    for old in &colliding {
        let new = (0..FRESH_TRIES)
            .map(|_| fresh())
            .find(|n| !taken(n) && !used.contains(n))
            .ok_or_else(|| ImportError::Io("could not draw a free crewmate id".into()))?;
        used.insert(new.clone());
        map.insert(old.clone(), new);
    }
    Ok(map)
}

/// Rewrite a crewmate for its new place: its own id, and every after-crewmate trigger that follows a
/// crewmate whose id changed. `reset_fired`: a copy has not fired anything (`last_fired` cleared).
pub fn remap_crewmate(c: &mut Crewmate, map: &HashMap<String, String>, reset_fired: bool) {
    if let Some(new) = map.get(&c.id) {
        c.id = new.clone();
    }
    for t in &mut c.triggers {
        if let TriggerKind::Crewmate { from_crewmate, .. } = &mut t.kind
            && let Some(new) = map.get(from_crewmate.as_str())
        {
            *from_crewmate = new.clone();
        }
        if reset_fired {
            t.last_fired = None;
        }
    }
}

/// A webhook token is a credential kept in `crewmate.json`: without secrets it is dropped and the
/// automation arrives disabled (an empty token never matches a request).
fn strip_webhook_secrets(c: &mut Crewmate) {
    for t in &mut c.triggers {
        if let TriggerKind::Webhook { token, .. } = &mut t.kind {
            token.clear();
            t.enabled = false;
        }
    }
}

fn append(
    b: &mut tar::Builder<impl Write>,
    path: &str,
    data: &[u8],
    private: bool,
) -> std::io::Result<()> {
    let mut h = tar::Header::new_gnu();
    h.set_size(data.len() as u64);
    h.set_mode(if private { 0o600 } else { 0o644 });
    h.set_mtime(now_s());
    b.append_data(&mut h, path, data)
}

/// Write the archive to `out`: every crewmate and every group when `ids` and `groups` are both empty, else
/// the crewmates of `ids` plus the members of every group in `groups`, with those groups (the group file and
/// each member's membership). Crewmates chosen by `ids` alone travel without a group. An id that does not
/// exist is an error, never a quietly smaller archive.
pub fn export(
    store: &CrewStore,
    ids: &[String],
    groups: &[String],
    with_secrets: bool,
    out: &mut impl Write,
) -> anyhow::Result<Manifest> {
    let mut crewmates = store.list_crewmates();
    crewmates.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    if let Some(missing) = ids.iter().find(|i| !crewmates.iter().any(|c| &c.id == *i)) {
        // i18n-ignore: the answer of `hostd --crew-export` on the crew server (another machine, maybe another language), relayed by `atlas crew export`
        bail!("no crewmate with id {missing} on this server");
    }
    let all_groups = store.list_groups();
    let whole = ids.is_empty() && groups.is_empty();
    let chosen: Vec<Group> = if whole {
        all_groups
    } else {
        let mut chosen = Vec::new();
        for id in groups {
            let Some(g) = all_groups.iter().find(|g| &g.id == id) else {
                // i18n-ignore: the answer of `hostd --crew-export` on the crew server (another machine, maybe another language), relayed by `atlas crew export`
                bail!("no group with id {id} on this server");
            };
            if !chosen.iter().any(|c: &Group| c.id == g.id) {
                chosen.push(g.clone());
            }
        }
        chosen
    };
    let members = store.group_members();
    // The chosen group a crewmate leaves in, if it is in one.
    let group_of = |crewmate: &str| {
        chosen.iter().find(|g| {
            members
                .get(&g.id)
                .is_some_and(|m| m.iter().any(|i| i == crewmate))
        })
    };
    if !whole {
        crewmates.retain(|c| ids.contains(&c.id) || group_of(&c.id).is_some());
    }
    // Teams of the chosen groups, and which crewmates have a place of their own to carry (#698).
    let teams: Vec<(String, Team)> = chosen
        .iter()
        .flat_map(|g| {
            store
                .list_teams(&g.id)
                .into_iter()
                .map(|t| (g.id.clone(), t))
        })
        .collect();
    let has_org = !teams.is_empty()
        || crewmates
            .iter()
            .any(|c| store.crewmate_dir(&c.id).join(ORG).exists());
    // A vault or a meta file in the archive makes it format 4: it is known before the first entry is written.
    let has_vault = with_secrets
        && (chosen
            .iter()
            .any(|g| holds_vault(&store.groups_dir().join(&g.id)))
            || crewmates
                .iter()
                .any(|c| holds_vault(&store.crewmate_dir(&c.id))));
    let manifest = Manifest {
        format: if has_vault {
            FORMAT_SECRETS
        } else if has_org {
            FORMAT_ORG
        } else if chosen.is_empty() {
            FORMAT_VERSION
        } else {
            FORMAT_GROUPS
        },
        atlas_version: env!("CARGO_PKG_VERSION").into(),
        created_at: now_s(),
        secrets: with_secrets,
        crewmates: crewmates
            .iter()
            .map(|c| ManifestCrewmate {
                id: c.id.clone(),
                name: c.name.clone(),
            })
            .collect(),
        groups: chosen
            .iter()
            .map(|g| ManifestGroup {
                id: g.id.clone(),
                name: g.name.clone(),
            })
            .collect(),
        teams_with_policy: teams
            .iter()
            .filter(|(_, t)| store.team_has_policy_file(&t.id))
            .map(|(_, t)| t.id.clone())
            .collect(),
    };
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        out,
        flate2::Compression::default(),
    ));
    append(
        &mut b,
        MANIFEST,
        &serde_json::to_vec_pretty(&manifest)?,
        false,
    )?;
    // `paused` is this server's live kill switch, not a setting to carry to another.
    let settings = CrewSettings {
        paused: false,
        ..store.load_crew_settings()
    };
    append(
        &mut b,
        SETTINGS,
        &serde_json::to_vec_pretty(&settings)?,
        false,
    )?;
    for g in &chosen {
        append(
            &mut b,
            &format!("groups/{}.json", g.id),
            &serde_json::to_vec_pretty(g)?,
            true,
        )?;
    }
    for g in &chosen {
        for file in GROUP_FILES {
            if !group_file_exported(file, with_secrets) {
                continue;
            }
            // tree-access: the crew store's own groups/<id>/ (the id came from `list_groups`)
            match std::fs::read(store.groups_dir().join(&g.id).join(file)) {
                Ok(data) => append(
                    &mut b,
                    &format!("groups/{}/{file}", g.id),
                    &data,
                    is_secret_file(file),
                )?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                // i18n-ignore: context of an error chain (the archive member being read), read in logs
                Err(e) => return Err(e).with_context(|| format!("reading group {}/{file}", g.id)),
            }
        }
    }
    for (group, t) in &teams {
        append(
            &mut b,
            &format!("groups/{group}/teams/{}.json", t.id),
            &serde_json::to_vec_pretty(t)?,
            true,
        )?;
    }
    for mut c in crewmates {
        let id = c.id.clone();
        let dir = store.crewmate_dir(&id);
        if !with_secrets {
            strip_webhook_secrets(&mut c);
        }
        // The definition is re-serialized: a pre-rename `bot.json` leaves in the current shape.
        append(
            &mut b,
            &format!("crew/{id}/{DEFINITION}"),
            &serde_json::to_vec_pretty(&c)?,
            true,
        )?;
        if let Some(g) = group_of(&id) {
            append(
                &mut b,
                &format!("crew/{id}/{MEMBERSHIP}"),
                &serde_json::to_vec_pretty(&serde_json::json!({ "group": g.id }))?,
                true,
            )?;
        }
        let files = [
            "memory.md",
            "tasks.jsonl",
            "usage.jsonl",
            ENV_FILE,
            VAULT_FILE,
            META_FILE,
            ORG,
        ]
        .map(String::from)
        .into_iter()
        .chain(super::usage::rotated_names(&dir));
        for file in files {
            if !is_exported(&file, with_secrets) {
                continue;
            }
            // Memory follows the crewmate: under isolation it is in its own directory.
            let path = if file == "memory.md" {
                store.memory_path(&id)
            } else {
                dir.join(&file)
            };
            let read = if file == "memory.md" && store.isolated(&id).is_some() {
                // The crewmate owns that file's directory entry: not through a link it planted.
                crate::crew::spawn::layout::read_nofollow(&path).map(String::into_bytes)
            } else {
                std::fs::read(path)
            };
            match read {
                Ok(data) => append(
                    &mut b,
                    &format!("crew/{id}/{file}"),
                    &data,
                    is_secret_file(&file),
                )?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                // i18n-ignore: context of an error chain (the archive member being read), read in logs
                Err(e) => return Err(e).with_context(|| format!("reading {id}/{file}")),
            }
        }
    }
    b.into_inner()?.finish()?;
    Ok(manifest)
}

/// The files of a group's own directory that travel (#805).
const GROUP_FILES: &[&str] = &[
    group_config::INSTRUCTIONS,
    group_config::DEFAULTS,
    ENV_FILE,
    VAULT_FILE,
    META_FILE,
];

/// Whether a directory holds a vault or secret-meta file.
fn holds_vault(dir: &std::path::Path) -> bool {
    // tree-access: the crew store's own crew/<id>/ or groups/<id>/ directory (ids from the store's own listings)
    dir.join(VAULT_FILE).is_file() || dir.join(META_FILE).is_file()
}

/// Whether a file of a group's directory goes into the archive: its secrets only with `with_secrets`.
fn group_file_exported(name: &str, with_secrets: bool) -> bool {
    match name {
        ENV_FILE | VAULT_FILE | META_FILE => with_secrets,
        n => GROUP_FILES.contains(&n),
    }
}

/// What an archive holds once read and checked, before anything is written.
struct Parsed {
    manifest: Manifest,
    settings: Option<Vec<u8>>,
    /// `(crewmate id, file name) → bytes`
    files: BTreeMap<(String, String), Vec<u8>>,
    /// `group id → groups/<id>.json`
    groups: BTreeMap<String, Vec<u8>>,
    /// `(group id, file name) → groups/<id>/<file>`
    group_files: BTreeMap<(String, String), Vec<u8>>,
    /// `(group id, team id) → groups/<id>/teams/<team>.json`
    teams: BTreeMap<(String, String), Vec<u8>>,
}

/// An entry path must be `manifest.json`, `crew.json`, `groups/<plain id>.json` or
/// `crew/<plain id>/<allowed file>`: no `..`,
fn classify(path: &str) -> Result<Entry<'_>, ImportError> {
    let bad = || ImportError::BadEntry(path.to_string());
    let p = std::path::Path::new(path);
    if p.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(bad());
    }
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        [MANIFEST] => Ok(Entry::Manifest),
        [SETTINGS] => Ok(Entry::Settings),
        ["crew", id, file] if valid_id(id) && is_exported(file, true) => Ok(Entry::File(id, file)),
        ["groups", id, file] if valid_id(id) && group_file_exported(file, true) => {
            Ok(Entry::GroupFile(id, file))
        }
        ["groups", id, "teams", file] if valid_id(id) => match file.strip_suffix(".json") {
            Some(team) if valid_id(team) => Ok(Entry::Team(id, team)),
            _ => Err(bad()),
        },
        ["groups", file] => match file.strip_suffix(".json") {
            Some(id) if valid_id(id) => Ok(Entry::Group(id)),
            _ => Err(bad()),
        },
        _ => Err(bad()),
    }
}

enum Entry<'a> {
    Manifest,
    Settings,
    File(&'a str, &'a str),
    Group(&'a str),
    GroupFile(&'a str, &'a str),
    Team(&'a str, &'a str),
}

fn parse(r: impl Read) -> Result<Parsed, ImportError> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(r));
    let unreadable = |e: std::io::Error| ImportError::Unreadable(e.to_string());
    let mut manifest: Option<Manifest> = None;
    let mut settings = None;
    let mut files = BTreeMap::new();
    let mut groups = BTreeMap::new();
    let mut group_files = BTreeMap::new();
    let mut teams = BTreeMap::new();
    for (i, entry) in archive.entries().map_err(unreadable)?.enumerate() {
        let mut entry = entry.map_err(unreadable)?;
        let path = entry
            .path()
            .map_err(unreadable)?
            .to_string_lossy()
            .into_owned();
        if i == 0 && path != MANIFEST {
            return Err(ImportError::NoManifest);
        }
        let kind = classify(&path)?;
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(unreadable)?;
        match kind {
            Entry::Manifest => {
                let m: Manifest = serde_json::from_slice(&data)
                    .map_err(|e| ImportError::Unreadable(format!("manifest: {e}")))?;
                // Checked as soon as it is read: a future format may change what follows.
                if !reads(m.format) {
                    return Err(ImportError::UnsupportedFormat(m.format));
                }
                manifest = Some(m);
            }
            Entry::Settings => settings = Some(data),
            Entry::File(id, file) => {
                files.insert((id.to_string(), file.to_string()), data);
            }
            Entry::Group(id) => {
                groups.insert(id.to_string(), data);
            }
            Entry::GroupFile(id, file) => {
                group_files.insert((id.to_string(), file.to_string()), data);
            }
            Entry::Team(group, team) => {
                teams.insert((group.to_string(), team.to_string()), data);
            }
        }
    }
    let manifest = manifest.ok_or(ImportError::NoManifest)?;
    for c in &manifest.crewmates {
        if !valid_id(&c.id) {
            return Err(ImportError::BadEntry(format!("crewmate id {:?}", c.id)));
        }
    }
    if let Some(((id, _), _)) = files
        .iter()
        .find(|((id, _), _)| !manifest.crewmates.iter().any(|c| &c.id == id))
    {
        return Err(ImportError::BadEntry(format!(
            "crew/{id}/… is not in the manifest"
        )));
    }
    for g in &manifest.groups {
        if !valid_id(&g.id) {
            return Err(ImportError::BadEntry(format!("group id {:?}", g.id)));
        }
    }
    if let Some(id) = groups
        .keys()
        .find(|id| !manifest.groups.iter().any(|g| &g.id == *id))
    {
        return Err(ImportError::BadEntry(format!(
            "groups/{id}.json is not in the manifest"
        )));
    }
    if let Some(((id, _), _)) = group_files
        .iter()
        .find(|((id, _), _)| !manifest.groups.iter().any(|g| &g.id == id))
    {
        return Err(ImportError::BadEntry(format!(
            "groups/{id}/… is not in the manifest"
        )));
    }
    if let Some(((id, _), _)) = teams
        .iter()
        .find(|((id, _), _)| !manifest.groups.iter().any(|g| &g.id == id))
    {
        return Err(ImportError::BadEntry(format!(
            "groups/{id}/teams/… is not in the manifest"
        )));
    }
    if manifest.format < FORMAT_GROUPS
        && (!manifest.groups.is_empty() || !groups.is_empty() || !group_files.is_empty())
    {
        return Err(ImportError::BadEntry(
            "groups in an archive of format 1".into(),
        ));
    }
    if manifest.format < FORMAT_ORG
        && (!teams.is_empty() || files.keys().any(|(_, file)| file == ORG))
    {
        return Err(ImportError::BadEntry(
            "teams or a crewmate's org.json in an archive of format 1 or 2".into(),
        ));
    }
    Ok(Parsed {
        manifest,
        settings,
        files,
        groups,
        group_files,
        teams,
    })
}

/// Only the manifest, to show what an archive holds before importing it.
pub fn read_manifest(r: impl Read) -> Result<Manifest, ImportError> {
    parse(r).map(|p| p.manifest)
}

/// Import into `store`. Every check runs before the first write, so a refused archive leaves the
/// store as it was. Crewmates whose id is taken are refused, or with `rename` stored under new ids
/// (chain triggers follow). Returns what went where.
pub fn import(store: &CrewStore, r: impl Read, rename: bool) -> Result<ImportReport, ImportError> {
    let parsed = parse(r)?;
    let incoming: Vec<String> = parsed
        .manifest
        .crewmates
        .iter()
        .map(|c| c.id.clone())
        .collect();
    let map = plan_ids(
        &incoming,
        |id| store.crewmate_dir(id).exists(),
        rename,
        paths::new_id,
    )?;
    // Decode every definition now: a corrupt one must refuse the whole import, not half of it.
    let mut definitions = Vec::new();
    for m in &parsed.manifest.crewmates {
        let data = parsed
            .files
            .get(&(m.id.clone(), DEFINITION.to_string()))
            .ok_or_else(|| {
                ImportError::BadEntry(format!("crew/{}/{DEFINITION} is missing", m.id))
            })?;
        let mut c: Crewmate = serde_json::from_slice(data)
            .map_err(|e| ImportError::Unreadable(format!("{}: {e}", m.id)))?;
        if c.id != m.id {
            return Err(ImportError::BadEntry(format!(
                "crew/{}/{DEFINITION} says id {}",
                m.id, c.id
            )));
        }
        remap_crewmate(&mut c, &map, true);
        definitions.push((m.id.clone(), c));
    }
    let planned = plan_groups(store, &parsed, rename)?;
    let group_map: HashMap<String, String> = planned
        .iter()
        .map(|(old, g)| (old.clone(), g.id.clone()))
        .collect();
    // A member's group, decoded now like the definitions: a corrupt membership refuses the whole import.
    let mut memberships: HashMap<String, String> = HashMap::new();
    for m in &parsed.manifest.crewmates {
        if let Some(data) = parsed.files.get(&(m.id.clone(), MEMBERSHIP.to_string())) {
            #[derive(Deserialize)]
            struct Membership {
                group: String,
            }
            let ms: Membership = serde_json::from_slice(data)
                .map_err(|e| ImportError::Unreadable(format!("crew/{}/{MEMBERSHIP}: {e}", m.id)))?;
            // A group the archive does not carry is the default group.
            if let Some(new) = group_map.get(&ms.group) {
                memberships.insert(m.id.clone(), new.clone());
            }
        }
    }
    // The teams of the groups (#698), under new ids with `rename`; a team's name is unique in its group.
    let mut planned_teams: Vec<(String, String, Team)> = Vec::new();
    let mut team_map: HashMap<String, String> = HashMap::new();
    for ((old_group, old_team), data) in &parsed.teams {
        let Some(group) = group_map.get(old_group) else {
            continue;
        };
        let bad = |e: String| {
            ImportError::Unreadable(format!("groups/{old_group}/teams/{old_team}.json: {e}"))
        };
        let mut t = Team::from_archive(data).map_err(bad)?;
        if t.id != *old_team {
            return Err(ImportError::BadEntry(format!(
                "groups/{old_group}/teams/{old_team}.json says id {}",
                t.id
            )));
        }
        let new = if rename {
            paths::new_id()
        } else {
            old_team.clone()
        };
        if store.find_team(&new).is_some() {
            return Err(ImportError::BadEntry(format!(
                "team {new} is already on this server"
            )));
        }
        let same_group = |g: &(String, String, Team)| g.1 == *group;
        if planned_teams
            .iter()
            .any(|p| same_group(p) && p.2.name.to_lowercase() == t.name.to_lowercase())
            || planned_teams.iter().filter(|p| same_group(p)).count() >= super::org::MAX_TEAMS
        {
            return Err(ImportError::BadEntry(format!(
                "groups/{old_group}/teams/: two teams with one name, or more than {}",
                super::org::MAX_TEAMS
            )));
        }
        team_map.insert(old_team.clone(), new.clone());
        t.id = new;
        planned_teams.push((old_team.clone(), group.clone(), t));
    }
    // Each member's place (#698), decoded now and pointed at the new ids; a team or a manager the archive does not carry
    // is dropped.
    let mut orgs: HashMap<String, OrgFile> = HashMap::new();
    for m in &parsed.manifest.crewmates {
        if let Some(data) = parsed.files.get(&(m.id.clone(), ORG.to_string())) {
            let f = OrgFile::from_archive(data)
                .map_err(|e| ImportError::Unreadable(format!("crew/{}/{ORG}: {e}", m.id)))?;
            if let Some(f) = f.remapped(&team_map, &map) {
                orgs.insert(m.id.clone(), f);
            }
        }
    }
    // The files of each group, decoded now like the definitions: a corrupt one refuses the whole import.
    for ((id, file), data) in &parsed.group_files {
        let bad = |e: String| ImportError::Unreadable(format!("groups/{id}/{file}: {e}"));
        match file.as_str() {
            group_config::INSTRUCTIONS => {
                let text = std::str::from_utf8(data).map_err(|e| bad(e.to_string()))?;
                if text.chars().count() > group_config::MAX_INSTRUCTIONS {
                    return Err(bad("too long".into()));
                }
            }
            group_config::DEFAULTS => {
                serde_json::from_slice::<GroupDefaults>(data).map_err(|e| bad(e.to_string()))?;
            }
            META_FILE => {
                serde_json::from_slice::<BTreeMap<String, Meta>>(data)
                    .map_err(|e| bad(e.to_string()))?;
            }
            _ => {
                serde_json::from_slice::<BTreeMap<String, String>>(data)
                    .map_err(|e| bad(e.to_string()))?;
            }
        }
    }
    let settings: Option<CrewSettings> = parsed
        .settings
        .as_deref()
        .map(serde_json::from_slice)
        .transpose()
        .map_err(|e| ImportError::Unreadable(format!("crew.json: {e}")))?;

    for (old, g) in &planned {
        store
            .save_group(g)
            .map_err(|e| ImportError::Io(e.to_string()))?;
        let own = parsed
            .group_files
            .range((old.clone(), String::new())..)
            .take_while(|((id, _), _)| id == old);
        for ((_, file), data) in own {
            // tree-access: the crew store's own groups/<new id>/, a file name `classify` let in
            let dir = store.groups_dir().join(&g.id);
            std::fs::create_dir_all(&dir)?;
            paths::write_private(&dir.join(file), data)?;
        }
    }
    for (_, group, team) in &planned_teams {
        store
            .import_team(group, team)
            .map_err(|e| ImportError::Io(e.to_string()))?;
    }
    let mut imported = Vec::new();
    for (old_id, mut c) in definitions {
        let new_id = c.id.clone();
        // Routines are schedule triggers since #690; an archive from a server before that still carries them.
        crate::crew::triggers::absorb_routines(&mut c);
        store.save_crewmate(&c)?;
        let dir = store.crewmate_dir(&new_id);
        // Every file the archive holds for it: `classify` let in only allowed names (rotated usage included).
        let own = parsed
            .files
            .range((old_id.clone(), String::new())..)
            .take_while(|((id, _), _)| *id == old_id);
        for ((_, file), data) in own {
            if file != DEFINITION && file != super::LEGACY_FILE && file != MEMBERSHIP && file != ORG
            {
                paths::write_private(&dir.join(file), data)?;
            }
        }
        if let Some(org) = orgs.get(&old_id) {
            paths::write_private(
                &dir.join(ORG),
                &org.to_bytes().map_err(|e| ImportError::Io(e.to_string()))?,
            )?;
        }
        if let Some(group) = memberships.get(&old_id) {
            store
                .assign_group(&new_id, Some(group))
                .map_err(|e| ImportError::Io(e.to_string()))?;
        }
        imported.push(Imported {
            old_id,
            new_id,
            name: c.name,
        });
    }
    // A running crew keeps its own settings (and its kill switch): an archive only fills in an empty one.
    let settings_restored = match settings {
        Some(s) if !store.crew_settings_path().exists() => {
            store.save_crew_settings(&CrewSettings { paused: false, ..s })?;
            true
        }
        _ => false,
    };
    Ok(ImportReport {
        teams: planned_teams
            .into_iter()
            .map(|(old_id, _, t)| ImportedTeam {
                had_policy: parsed.manifest.teams_with_policy.contains(&old_id),
                old_id,
                new_id: t.id,
                name: t.name,
            })
            .collect(),
        imported,
        groups: planned
            .into_iter()
            .map(|(old_id, g)| ImportedGroup {
                old_name: parsed
                    .manifest
                    .groups
                    .iter()
                    .find(|m| m.id == old_id)
                    .map_or_else(|| g.name.clone(), |m| m.name.clone()),
                old_id,
                new_id: g.id,
                name: g.name,
            })
            .collect(),
        settings_restored,
    })
}

/// The groups of an archive as they will be stored: `(old id, group)`. Ids and names are checked here,
/// before the first write. A group whose id is taken, or whose name another group has (compared without
/// case), is refused, or with `rename` gets a fresh id and a free name (`<name> (2)`).
fn plan_groups(
    store: &CrewStore,
    parsed: &Parsed,
    rename: bool,
) -> Result<Vec<(String, Group)>, ImportError> {
    let incoming: Vec<String> = parsed
        .manifest
        .groups
        .iter()
        .map(|g| g.id.clone())
        .collect();
    let ids = plan_ids(
        &incoming,
        |id| store.group_exists(id),
        rename,
        paths::new_id,
    )
    .map_err(|e| match e {
        ImportError::Collision(taken) => ImportError::GroupCollision(
            parsed
                .manifest
                .groups
                .iter()
                .filter(|g| taken.contains(&g.id))
                .map(|g| g.name.clone())
                .collect(),
        ),
        e => e,
    })?;
    let mut taken: HashSet<String> = store
        .list_groups()
        .iter()
        .map(|g| g.name.to_lowercase())
        .collect();
    let (mut planned, mut clashes) = (Vec::new(), Vec::new());
    for m in &parsed.manifest.groups {
        let data = parsed
            .groups
            .get(&m.id)
            .ok_or_else(|| ImportError::BadEntry(format!("groups/{}.json is missing", m.id)))?;
        let mut g: Group = serde_json::from_slice(data)
            .map_err(|e| ImportError::Unreadable(format!("groups/{}.json: {e}", m.id)))?;
        if g.id != m.id {
            return Err(ImportError::BadEntry(format!(
                "groups/{}.json says id {}",
                m.id, g.id
            )));
        }
        let bad = |e: String| ImportError::BadEntry(format!("groups/{}.json: {e}", m.id));
        g.name = valid_name(&g.name).map_err(|e| bad(e.to_string()))?;
        g.projects = normalize_projects(&g.projects).map_err(bad)?;
        // What a group may use is sized to the server it runs on (#807): the archive's numbers are not this
        // server's, and the groups' `max_agents` must never add up to more than it has.
        g.max_agents = None;
        g.agent_memory_max = None;
        g.agent_cpu_max_pct = None;
        g.agent_io_read_bps_max = None;
        g.agent_io_write_bps_max = None;
        g.agent_heavy_hold_minutes = None;
        if taken.contains(&g.name.to_lowercase()) {
            if !rename {
                clashes.push(g.name.clone());
                continue;
            }
            g.name = free_group_name(&g.name, &taken);
        }
        taken.insert(g.name.to_lowercase());
        g.id = ids[&m.id].clone();
        planned.push((m.id.clone(), g));
    }
    if !clashes.is_empty() {
        return Err(ImportError::GroupCollision(clashes));
    }
    Ok(planned)
}

/// `<name> (2)`, `<name> (3)`, ... the first that is not in `taken` (lower case), cut to fit the name limit.
fn free_group_name(name: &str, taken: &HashSet<String>) -> String {
    (2..)
        .map(|n| {
            let suffix = format!(" ({n})");
            let keep = super::groups::MAX_GROUP_NAME - suffix.chars().count();
            name.chars().take(keep).collect::<String>() + &suffix
        })
        .find(|c| !taken.contains(&c.to_lowercase()))
        .expect("an unbounded range has a free name")
}
