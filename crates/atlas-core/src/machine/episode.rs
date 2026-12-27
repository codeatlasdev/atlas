//! A stretch of memory pressure worth telling a person about, once when it starts and once when it is over (#1463).
//! [`Episode`] decides from samples of the pressure level; [`Current`] is what other processes read while one is on.

use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::why::Group;
use crate::fs::{Mode, write_atomic};
use crate::sys::PressureLevel;

/// `warn` for this long starts an episode (`critical` starts one at once).
pub const START_MS: u64 = 60_000;
/// `ok` for this long ends it.
pub const END_MS: u64 = 2 * 60_000;
/// Samples further apart than this say nothing about the time between them (the computer slept).
const GAP_MS: u64 = 90_000;
/// A [`Current`] not rewritten for this long belongs to a daemon that is gone.
const STALE_MS: u64 = 3 * 60_000;
const FILE: &str = "episode.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Started,
    Over,
}

#[derive(Debug, Default)]
pub struct Episode {
    on: bool,
    last: u64,
    /// Since when every sample was pressed (off) or calm (on).
    since: Option<u64>,
}

impl Episode {
    /// One already under way, as a restarted daemon finds it: no second start.
    pub fn resumed() -> Self {
        Self {
            on: true,
            ..Self::default()
        }
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// One sample of the level at `at` (Unix milliseconds). A level the OS will not say counts for neither side.
    pub fn observe(&mut self, at: u64, level: Option<PressureLevel>) -> Option<Change> {
        if at.saturating_sub(self.last) > GAP_MS {
            self.since = None;
        }
        self.last = at;
        let toward_change = match level {
            Some(PressureLevel::Ok) => self.on,
            Some(PressureLevel::Warn | PressureLevel::Critical) => !self.on,
            None => false,
        };
        if !toward_change {
            self.since = None;
            return None;
        }
        let since = *self.since.get_or_insert(at);
        let needed = match level {
            _ if self.on => END_MS,
            Some(PressureLevel::Critical) => 0,
            _ => START_MS,
        };
        if at.saturating_sub(since) < needed {
            return None;
        }
        self.since = None;
        self.on = !self.on;
        Some(if self.on {
            Change::Started
        } else {
            Change::Over
        })
    }
}

/// Who held the most memory when an episode started: the first group of `atlas machine why`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cause {
    pub name: String,
    pub project: Option<String>,
    /// `null`: nothing Atlas recorded (outside Atlas, or Atlas itself).
    pub session: Option<String>,
    /// Bytes.
    pub mem: u64,
}

impl Cause {
    pub fn of(groups: &[Group]) -> Option<Self> {
        groups.first().map(|g| Self {
            name: g.name.clone(),
            project: g.project.clone(),
            session: g.session.clone(),
            mem: g.mem,
        })
    }
}

/// What `atlas hostd` tells its clients (`{"ev": "machine_pressure", "state": …}`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Event {
    Started { cause: Option<Cause> },
    Over,
}

impl Event {
    pub fn line(&self) -> String {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        v["ev"] = "machine_pressure".into();
        v.to_string()
    }
}

/// The episode that is on, kept beside the recorder's files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Current {
    /// Unix milliseconds.
    pub since: u64,
    /// When the daemon last saw it on.
    pub beat: u64,
    pub cause: Option<Cause>,
}

impl Current {
    /// The episode on at `now`, from the recorder's folder `dir`.
    pub fn read(dir: &Path, now: u64) -> Option<Self> {
        let current: Self = serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()?;
        (now.saturating_sub(current.beat) <= STALE_MS).then_some(current)
    }

    pub fn write(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)?;
        write_atomic(&dir.join(FILE), &serde_json::to_vec(self)?, Mode::OwnerOnly)
    }

    pub fn clear(dir: &Path) -> io::Result<()> {
        match std::fs::remove_file(dir.join(FILE)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "episode_tests.rs"]
mod tests;
