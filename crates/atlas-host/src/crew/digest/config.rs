//! What the owner configured and what was sent: `<hostd dir>/digests/` (`config.json`, `state.json`, `claims.jsonl`,
//! `history.jsonl`). New files, never fields of `crew.json` or `crewmate.json`: a hostd that predates this never reads
//! the folder and keeps the rest as it was.
//!
//! `config.json` is `{"version": 1, "lookup": true, "digests": [{id, name?, cron, tz?, scope, enabled}]}`. A file that
//! cannot be read or does not check sends nothing and says why (`crew_digest_get` `error`); it never holds anything else.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::scope::Scope;
use crate::crew::schedule;
use crate::crew::store::jsonl;
use crate::paths;

/// The folder under the hostd dir.
pub(crate) const DIR: &str = "digests";
const CONFIG: &str = "config.json";
const STATE: &str = "state.json";
const HISTORY: &str = "history.jsonl";
/// `history.jsonl` is cut back to its newest half past this.
const HISTORY_MAX: u64 = 1024 * 1024;
/// How many digests may be configured.
pub(crate) const MAX_DIGESTS: usize = 8;
/// A digest id: what a claim and a history line are keyed by.
const ID_CHARS: usize = 32;

/// One scheduled digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    pub id: String,
    /// What the digest is called in the message; the id when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Five fields, like every automation (`schedule::validate_cron`).
    pub cron: String,
    /// The IANA zone the cron is read in; UTC when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<String>,
    pub scope: Scope,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// The file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Config {
    pub version: u32,
    /// Ask GitHub what became of the pull requests the tasks opened (the crew's GitHub App token only).
    #[serde(default = "yes")]
    pub lookup: bool,
    #[serde(default)]
    pub digests: Vec<Entry>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: 1,
            lookup: true,
            digests: vec![],
        }
    }
}

impl Config {
    /// Refuse what the ticker would have to guess at.
    pub(crate) fn check(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("version {} is not known (1)", self.version));
        }
        if self.digests.len() > MAX_DIGESTS {
            return Err(format!("at most {MAX_DIGESTS} digests"));
        }
        let mut seen = std::collections::HashSet::new();
        for e in &self.digests {
            let ok_id = !e.id.is_empty()
                && e.id.len() <= ID_CHARS
                && e.id
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
            if !ok_id {
                return Err(format!(
                    "id {:?}: 1 to {ID_CHARS} of a-z, 0-9, - and _",
                    e.id
                ));
            }
            if !seen.insert(&e.id) {
                return Err(format!("id {} is used twice", e.id));
            }
            schedule::validate_cron(&e.cron)?;
            if let Some(tz) = &e.tz {
                schedule::validate_tz(tz)?;
            }
            if let Some(n) = &e.name
                && (n.trim().is_empty()
                    || n.chars().count() > 40
                    || n.chars().any(char::is_control))
            {
                return Err(format!("{}: name is 1 to 40 characters", e.id));
            }
            if let Scope::Group { id } | Scope::Team { id } | Scope::Crewmate { id } = &e.scope
                && !crate::crew::store::groups::valid_id(id)
            {
                return Err(format!("{}: scope id {id:?} is not an id", e.id));
            }
        }
        Ok(())
    }
}

/// The two ways a read of the file ends besides a config.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Read {
    Ok(Config),
    /// No file: nothing is configured.
    Missing,
    /// The file cannot be used; nothing is sent until it is fixed.
    Unusable(String),
}

/// The folder's files.
#[derive(Debug, Clone)]
pub(crate) struct Files {
    dir: PathBuf,
}

impl Files {
    pub(crate) fn at(hostd_dir: &Path) -> Files {
        Files {
            dir: hostd_dir.join(DIR),
        }
    }

    pub(crate) fn claims(&self) -> PathBuf {
        self.dir.join("claims.jsonl")
    }

    pub(crate) fn read(&self) -> Read {
        // tree-access: hostd's own digest folder under the crew store, never a crewmate's tree
        match std::fs::read(self.dir.join(CONFIG)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Read::Missing,
            Err(e) => Read::Unusable(e.to_string()),
            Ok(bytes) => match serde_json::from_slice::<Config>(&bytes) {
                Ok(c) => match c.check() {
                    Ok(()) => Read::Ok(c),
                    Err(e) => Read::Unusable(e),
                },
                Err(e) => Read::Unusable(e.to_string()),
            },
        }
    }

    /// Store `config` (checked by the caller) and start the clock of every enabled digest that has none: a digest begins
    /// at the moment it is enabled, with no back-fill. A digest that is gone loses its clock, so one made again later
    /// begins again.
    pub(crate) fn write(&self, config: &Config, now: u64) -> std::io::Result<()> {
        // tree-access: hostd's own digest folder under the crew store, never a crewmate's tree
        std::fs::create_dir_all(&self.dir)?;
        let mut state = self.state();
        state.retain(|id, _| config.digests.iter().any(|e| &e.id == id));
        for e in config.digests.iter().filter(|e| e.enabled) {
            state.entry(e.id.clone()).or_insert(now);
        }
        self.write_state(&state)?;
        paths::write_private(
            &self.dir.join(CONFIG),
            &serde_json::to_vec_pretty(config).map_err(std::io::Error::other)?,
        )
    }

    /// Each digest's last period end (unix seconds).
    pub(crate) fn state(&self) -> BTreeMap<String, u64> {
        // tree-access: hostd's own digest folder under the crew store, never a crewmate's tree
        std::fs::read(self.dir.join(STATE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub(crate) fn write_state(&self, state: &BTreeMap<String, u64>) -> std::io::Result<()> {
        // tree-access: hostd's own digest folder under the crew store, never a crewmate's tree
        std::fs::create_dir_all(&self.dir)?;
        paths::write_private(
            &self.dir.join(STATE),
            &serde_json::to_vec(state).map_err(std::io::Error::other)?,
        )
    }

    /// Append what was made for the period ending `until`: `{id, until, sent, reason?, report}`. Durable; the file is
    /// cut back to its newest half past 1 MiB (no mark: it is a list of what was sent, not a count).
    pub(crate) fn record(&self, line: &Value) -> std::io::Result<()> {
        // tree-access: hostd's own digest folder under the crew store, never a crewmate's tree
        std::fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(HISTORY);
        let len = jsonl::append_line(&path, &line.to_string(), true)?;
        if len > HISTORY_MAX {
            jsonl::trim_to_tail(&path, HISTORY_MAX, HISTORY_MAX / 2, None)?;
        }
        Ok(())
    }

    /// The newest `limit` entries made before `before` (unix seconds; no bound when `None`), newest first.
    pub(crate) fn history(&self, limit: usize, before: Option<u64>) -> Vec<Value> {
        let mut all: Vec<Value> = jsonl::read_lines(&self.dir.join(HISTORY))
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .filter(|v: &Value| before.is_none_or(|b| v["until"].as_u64().is_some_and(|u| u < b)))
            .collect();
        all.reverse();
        all.truncate(limit);
        all
    }
}
