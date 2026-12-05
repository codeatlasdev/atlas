//! What a group owns beyond its file (#805): the instructions every member's prompt starts with, the
//! secrets every member's agent gets, and the defaults a new member starts from.
//!
//! ```text
//! <crew dir>/groups/<id>/instructions.md   prepended to a member's role when a task's prompt is built
//! <crew dir>/groups/<id>/secrets.json      0600, {"NAME": "value"}: never returned in a reply
//! <crew dir>/groups/<id>/defaults.json     {mode?, engine?, authors?}: read by `crewmate_create` naming the group
//! <crew dir>/crew/<crewmate>/defaults.json {authors}: what the member took from its group at creation
//! ```
//!
//! Each is a file of its own with its own writer (rule 3 of the design note): a secret write never races a
//! rename, and the file `group_list` reads never holds a secret. A group delete removes the directory.

use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::groups::{CHANGES, GroupError, valid_id};
use super::{CrewStore, EngineConfig, Mode};
use crate::paths::{self, Loaded};

/// Characters of a group's instructions. Not the role's 2000: the group's text is what the whole crew shares.
pub const MAX_INSTRUCTIONS: usize = 10_000;
/// Secrets one group holds.
pub const MAX_SECRETS: usize = 100;
/// Characters of one secret's name (an environment variable).
pub const MAX_SECRET_NAME: usize = 128;
/// Bytes of one secret's value.
pub const MAX_SECRET_VALUE: usize = 16 * 1024;

pub const INSTRUCTIONS: &str = "instructions.md";
pub const DEFAULTS: &str = "defaults.json";
pub const SECRETS: &str = "secrets.json";

/// What a crewmate created in a group starts from. A key that is absent is "no default": the crew's own
/// rule applies. Applied once, by `crewmate_create`; changing it later changes no existing member.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GroupDefaults {
    /// The permission mode (`ask`, `edits`, `bypass`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<Mode>,
    /// The engine and its model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine: Option<EngineConfig>,
    /// Who may fire a GitHub automation of the member that does not say (`authors` of a `github` trigger).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<String>>,
}

impl GroupDefaults {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

fn invalid(field: &'static str, reason: impl Into<String>) -> GroupError {
    GroupError::Invalid {
        field,
        reason: reason.into(),
    }
}

/// A secret's name is an environment variable name.
pub fn valid_secret_name(name: &str) -> Result<(), GroupError> {
    let mut chars = name.chars();
    let ok = name.len() <= MAX_SECRET_NAME
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ok {
        Ok(())
    } else {
        Err(invalid(
            "key",
            format!(
                "must be 1 to {MAX_SECRET_NAME} letters, digits or underscores, not starting with a digit"
            ),
        ))
    }
}

fn io_invalid(e: impl std::error::Error + Send + Sync + 'static) -> GroupError {
    GroupError::Io(io::Error::new(io::ErrorKind::InvalidData, e))
}

impl CrewStore {
    fn group_file(&self, id: &str, name: &str) -> Result<PathBuf, GroupError> {
        if !valid_id(id) {
            return Err(GroupError::NotFound(id.to_string()));
        }
        Ok(self.groups_dir().join(id).join(name))
    }

    /// Write `data` to a file of the group's directory (created), atomically, 0600.
    fn write_group_file(&self, id: &str, name: &str, data: &[u8]) -> Result<(), GroupError> {
        let path = self.group_file(id, name)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        paths::write_private(&path, data)?;
        Ok(())
    }

    fn remove_group_file(&self, id: &str, name: &str) -> Result<(), GroupError> {
        match std::fs::remove_file(self.group_file(id, name)?) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    // ── instructions ─────────────────────────────────────────────────────────

    /// A group's instructions, `""` when it has none (or the file cannot be read, said in the log).
    pub fn group_instructions(&self, id: &str) -> String {
        let Ok(path) = self.group_file(id, INSTRUCTIONS) else {
            return String::new();
        };
        match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: {} is unreadable ({e})", path.display());
                String::new()
            }
        }
    }

    /// Replace a group's instructions; blank text removes them. Returns the text as it was.
    pub fn set_group_instructions(&self, id: &str, text: &str) -> Result<String, GroupError> {
        if text.chars().count() > MAX_INSTRUCTIONS {
            return Err(invalid(
                "text",
                format!("must be at most {MAX_INSTRUCTIONS} characters"),
            ));
        }
        let _changes = CHANGES.lock();
        self.load_group(id)?;
        let before = self.group_instructions(id);
        if text.trim().is_empty() {
            self.remove_group_file(id, INSTRUCTIONS)?;
        } else {
            self.write_group_file(id, INSTRUCTIONS, text.as_bytes())?;
        }
        Ok(before)
    }

    /// The instructions of the group this crewmate is in, `None` for the default group or a group with none.
    pub fn instructions_of(&self, crewmate_id: &str) -> Option<String> {
        let text = self.group_instructions(&self.membership(crewmate_id)?);
        (!text.trim().is_empty()).then_some(text)
    }

    // ── defaults ─────────────────────────────────────────────────────────────

    /// A group's defaults; none when the file is missing or cannot be read (said in the log).
    pub fn group_defaults(&self, id: &str) -> GroupDefaults {
        let Ok(path) = self.group_file(id, DEFAULTS) else {
            return GroupDefaults::default();
        };
        match std::fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                // i18n-ignore: log
                eprintln!("atlas crew: {} is unreadable ({e})", path.display());
                GroupDefaults::default()
            }),
            Err(_) => GroupDefaults::default(),
        }
    }

    /// Replace a group's defaults (what is `None` is no default). Returns the defaults as they were.
    pub fn set_group_defaults(
        &self,
        id: &str,
        defaults: &GroupDefaults,
    ) -> Result<GroupDefaults, GroupError> {
        let _changes = CHANGES.lock();
        self.load_group(id)?;
        let before = self.group_defaults(id);
        if defaults.is_empty() {
            self.remove_group_file(id, DEFAULTS)?;
        } else {
            let data = serde_json::to_vec_pretty(defaults).map_err(io_invalid)?;
            self.write_group_file(id, DEFAULTS, &data)?;
        }
        Ok(before)
    }

    /// The automation authors a crewmate took from its group when it was created: the `authors` a `github`
    /// automation of it gets when the proposal does not name any. `None`: use the built-in default.
    pub fn crewmate_authors(&self, crewmate_id: &str) -> Option<Vec<String>> {
        #[derive(Deserialize)]
        struct File {
            authors: Vec<String>,
        }
        if !valid_id(crewmate_id) {
            return None;
        }
        let data = std::fs::read(self.crewmate_dir(crewmate_id).join(DEFAULTS)).ok()?;
        serde_json::from_slice::<File>(&data)
            .ok()
            .map(|f| f.authors)
            .filter(|a| !a.is_empty())
    }

    pub fn set_crewmate_authors(&self, crewmate_id: &str, authors: &[String]) -> io::Result<()> {
        let dir = self.writable_dir(crewmate_id)?;
        let data = serde_json::to_vec_pretty(&serde_json::json!({ "authors": authors }))
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&dir.join(DEFAULTS), &data)
    }

    // ── secrets ──────────────────────────────────────────────────────────────

    fn read_group_secrets(
        &self,
        id: &str,
    ) -> io::Result<Result<BTreeMap<String, String>, PathBuf>> {
        let path = self
            .group_file(id, SECRETS)
            .map_err(|e| io::Error::new(io::ErrorKind::NotFound, e.to_string()))?;
        Ok(match paths::read_json_or_aside(&path)? {
            Loaded::Missing => Ok(Default::default()),
            Loaded::Ok(m) => Ok(m),
            Loaded::Corrupt(aside) => Err(aside),
        })
    }

    /// A group's secrets as environment variables, for the agent of a member (never expose to callers). A
    /// corrupt file is set aside and logged, and the run goes on without them.
    pub fn group_secret_env(&self, id: &str) -> BTreeMap<String, String> {
        match self.read_group_secrets(id) {
            Ok(Ok(m)) => m,
            Ok(Err(_)) => Default::default(),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: cannot read the secrets of group {id}: {e}");
                Default::default()
            }
        }
    }

    /// The names of a group's secrets, sorted. Never a value.
    pub fn group_secret_names(&self, id: &str) -> Vec<String> {
        self.group_secret_env(id).into_keys().collect()
    }

    /// Add or replace one secret of the group. A `secrets.json` that cannot be parsed is an error (and was set
    /// aside by the read): it holds every other secret of the group and is never rewritten from `{}`.
    pub fn set_group_secret(&self, id: &str, key: &str, value: &str) -> Result<(), GroupError> {
        valid_secret_name(key)?;
        if value.is_empty() || value.len() > MAX_SECRET_VALUE {
            return Err(invalid(
                "value",
                format!("must be 1 to {MAX_SECRET_VALUE} bytes"),
            ));
        }
        let _changes = CHANGES.lock();
        self.load_group(id)?;
        let mut secrets = self.editable_secrets(id)?;
        if !secrets.contains_key(key) && secrets.len() >= MAX_SECRETS {
            return Err(invalid(
                "key",
                format!("a group holds at most {MAX_SECRETS} secrets"),
            ));
        }
        secrets.insert(key.to_string(), value.to_string());
        let data = serde_json::to_vec(&secrets).map_err(io_invalid)?;
        self.write_group_file(id, SECRETS, &data)
    }

    /// Remove one secret of the group; `false` when it had none of that name.
    pub fn delete_group_secret(&self, id: &str, key: &str) -> Result<bool, GroupError> {
        let _changes = CHANGES.lock();
        self.load_group(id)?;
        let mut secrets = self.editable_secrets(id)?;
        if secrets.remove(key).is_none() {
            return Ok(false);
        }
        if secrets.is_empty() {
            self.remove_group_file(id, SECRETS)?;
        } else {
            let data = serde_json::to_vec(&secrets).map_err(io_invalid)?;
            self.write_group_file(id, SECRETS, &data)?;
        }
        Ok(true)
    }

    fn editable_secrets(&self, id: &str) -> Result<BTreeMap<String, String>, GroupError> {
        match self.read_group_secrets(id)? {
            Ok(m) => Ok(m),
            Err(aside) => Err(GroupError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "secrets.json is unreadable and was kept as {}; set the secrets again",
                    aside.display()
                ),
            ))),
        }
    }
}
