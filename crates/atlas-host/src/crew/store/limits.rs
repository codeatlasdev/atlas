//! What one crewmate may use (#807): `crew/<id>/limits.json`.
//!
//! A file of its own, never a field of `crewmate.json`: a rolled-back hostd rewrites that file and drops
//! the keys it does not know. No file, or a key that is absent, means "inherit": the crewmate's group
//! (`agent_memory_max` of the group file), then the server (`agent_memory_max` of `crew.json`, else the
//! computed default). Keys this version does not know are kept and written back.

use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::CrewStore;
use crate::paths;

const FILE: &str = "limits.json";

/// Most tasks one crewmate may run at once (#802).
pub const MAX_CONCURRENCY: usize = 8;

/// Tasks that may wait in one crewmate's queue unless its limits say otherwise: an automatic start past it is dropped
/// (`triggers::gate`).
pub const DEFAULT_QUEUE_CAP: usize = 20;
/// The most a crewmate can be allowed to queue.
pub const MAX_QUEUE_CAP: usize = 1000;

/// One crewmate's limits.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    /// Bytes the crewmate's agent may use before the kernel kills it alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_max: Option<u64>,
    /// Tasks of this crewmate that run at once, each in a worktree of its own (#802); absent is 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concurrency: Option<usize>,
    /// Tasks that may wait in the queue (not counting the ones running) before an automatic start is dropped; absent
    /// is [`DEFAULT_QUEUE_CAP`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_queued: Option<usize>,
    /// Whether this crewmate has containers (its own rootless Docker, `containers`): off unless the owner turned them on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containers: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl Limits {
    /// How many tasks may wait: the limit, [`DEFAULT_QUEUE_CAP`] without one, within 1 and [`MAX_QUEUE_CAP`].
    pub fn queue_cap(&self) -> usize {
        self.max_queued
            .unwrap_or(DEFAULT_QUEUE_CAP)
            .clamp(1, MAX_QUEUE_CAP)
    }

    /// How many tasks run at once: the limit, 1 without one, never above [`MAX_CONCURRENCY`] (a hand-edited file).
    pub fn tasks_at_once(&self) -> usize {
        self.concurrency.unwrap_or(1).clamp(1, MAX_CONCURRENCY)
    }
}

impl CrewStore {
    /// `<crewmate dir>/limits.json`
    fn limits_path(&self, id: &str) -> PathBuf {
        self.crewmate_dir(id).join(FILE)
    }

    /// The crewmate's limits. No file is no limit of its own. A file that cannot be read is no limit either
    /// (never a reason to stop a crewmate), and is said in the log.
    pub fn crewmate_limits(&self, id: &str) -> Limits {
        match std::fs::read(self.limits_path(id)) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: {} is unreadable ({e}); crewmate {id} has no limits of its own",
                    self.limits_path(id).display()
                );
                Limits::default()
            }),
            Err(_) => Limits::default(),
        }
    }

    /// Change one crewmate's limits: `f` gets what is stored, the result is written (atomically, 0600) and
    /// returned with what it was. A deleted crewmate is an error, never a directory brought back.
    pub fn update_crewmate_limits(
        &self,
        id: &str,
        f: impl FnOnce(&mut Limits),
    ) -> io::Result<(Limits, Limits)> {
        let dir = self.writable_dir(id)?;
        let before = self.crewmate_limits(id);
        let mut after = before.clone();
        f(&mut after);
        let data = serde_json::to_vec_pretty(&after)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&dir.join(FILE), &data)?;
        Ok((before, after))
    }
}
