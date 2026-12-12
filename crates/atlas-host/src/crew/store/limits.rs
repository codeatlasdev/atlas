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
const RESOURCES_FILE: &str = "resources.json";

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
    /// Percent of one core the crewmate's agents may use together (100 is one core), a hard cap (#710); absent: the
    /// group's, then the server's, else none (fair weights only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_max_pct: Option<u32>,
    /// Bytes per second the crewmate may read and write on the crew's disk (#710).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io_read_bps_max: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io_write_bps_max: Option<u64>,
    /// Minutes one of its heavy-queue jobs may hold a slot; `0` is no limit, absent inherits (#710).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heavy_hold_minutes: Option<u32>,
    /// Whether this crewmate has containers (its own rootless Docker, `containers`): off unless the owner turned them on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containers: Option<bool>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

/// The CPU, disk and heavy-hold settings of one scope (a crewmate's `limits.json`, a group file, the server's
/// `resources.json`): the same four numbers under different key names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rates {
    pub cpu_max_pct: Option<u32>,
    pub io_read_bps_max: Option<u64>,
    pub io_write_bps_max: Option<u64>,
    pub heavy_hold_minutes: Option<u32>,
}

/// The server's settings of the same four numbers: `<crew dir>/resources.json`, a file of its own (never a field of
/// `crew.json`, which a rolled-back hostd rewrites). Keys this version does not know are kept.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerResources {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_cpu_max_pct: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_io_read_bps_max: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_io_write_bps_max: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_heavy_hold_minutes: Option<u32>,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}

impl ServerResources {
    pub fn rates(&self) -> Rates {
        Rates {
            cpu_max_pct: self.agent_cpu_max_pct,
            io_read_bps_max: self.agent_io_read_bps_max,
            io_write_bps_max: self.agent_io_write_bps_max,
            heavy_hold_minutes: self.agent_heavy_hold_minutes,
        }
    }
}

impl Limits {
    /// The CPU, disk and heavy-hold settings this crewmate has of its own.
    pub fn rates(&self) -> Rates {
        Rates {
            cpu_max_pct: self.cpu_max_pct,
            io_read_bps_max: self.io_read_bps_max,
            io_write_bps_max: self.io_write_bps_max,
            heavy_hold_minutes: self.heavy_hold_minutes,
        }
    }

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

impl CrewStore {
    /// `<crew dir>/resources.json`
    fn resources_path(&self) -> PathBuf {
        self.base.join(RESOURCES_FILE)
    }

    /// The server's CPU, disk and heavy-hold defaults. No file, or one that cannot be read, is no default (said in the
    /// log): a limit is a cap on use, never a reason to stop a crew.
    pub fn server_resources(&self) -> ServerResources {
        match std::fs::read(self.resources_path()) {
            Ok(data) => serde_json::from_slice(&data).unwrap_or_else(|e| {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: {} is unreadable ({e}); the server has no CPU or disk defaults",
                    self.resources_path().display()
                );
                ServerResources::default()
            }),
            Err(_) => ServerResources::default(),
        }
    }

    /// Change the server's defaults: `f` gets what is stored, the result is written (atomically, 0600) and returned
    /// with what it was.
    pub fn update_server_resources(
        &self,
        f: impl FnOnce(&mut ServerResources),
    ) -> io::Result<(ServerResources, ServerResources)> {
        let before = self.server_resources();
        let mut after = before.clone();
        f(&mut after);
        let data = serde_json::to_vec_pretty(&after)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        paths::write_private(&self.resources_path(), &data)?;
        Ok((before, after))
    }
}
