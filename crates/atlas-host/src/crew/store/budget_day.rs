//! What a raise and a notice of today's budget leave on disk: `crew/<id>/budget-day.json` (#692).
//!
//! A file of its own, never a field of `crewmate.json`: a rolled-back hostd rewrites that file and drops the keys it
//! does not know. It holds only what the day's counters cannot be rebuilt from (`usage.jsonl` and the task log give
//! the tokens, the cost and the tasks): the allowances the owner added for `day`, whether the owner was told, and what
//! tasks the crewmate delegated spent (they ran, and wrote their usage, as another crewmate).
//! A file of an earlier day is ignored, so a raise ends at the day boundary without anything deleting it.

use std::io;

use serde::{Deserialize, Serialize};

use super::CrewStore;
use crate::paths;

const FILE: &str = "budget-day.json";

/// What was added to today's limits by "raise for today": one more allowance per raise.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Extra {
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub usd: f64,
    #[serde(default)]
    pub tasks: u32,
}

/// What delegated tasks spent from this crewmate's day.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Charged {
    #[serde(default)]
    pub tokens: u64,
    #[serde(default)]
    pub usd: f64,
}

impl Charged {
    fn is_zero(&self) -> bool {
        *self == Charged::default()
    }
}

/// `budget-day.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct DayFile {
    /// The day it is about (`YYYY-MM-DD` on the clock of the crew's budget time zone).
    pub day: String,
    #[serde(default)]
    pub extra: Extra,
    /// The owner was told today that this crewmate reached a limit (one notification per crewmate per day).
    #[serde(default)]
    pub notified: bool,
    /// What the tasks this crewmate delegated spent today, charged to its day (`crew::delegation::carve`): the usage is in
    /// the files of the crewmate that ran them, so this is the one thing a restart cannot rebuild for the delegating one.
    #[serde(default, skip_serializing_if = "Charged::is_zero")]
    pub charged: Charged,
}

impl CrewStore {
    /// The file of `id` if it is about `day`; `None` for no file, a file of another day or one that cannot be read
    /// (the day starts clean, and a limit is never relaxed by a file nobody can read).
    pub(crate) fn budget_day(&self, id: &str, day: &str) -> Option<DayFile> {
        let data = std::fs::read(self.crewmate_dir(id).join(FILE)).ok()?;
        match serde_json::from_slice::<DayFile>(&data) {
            Ok(f) if f.day == day => Some(f),
            Ok(_) => None,
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: {id}/{FILE} is unreadable ({e}); today starts with no raise"
                );
                None
            }
        }
    }

    pub(crate) fn save_budget_day(&self, id: &str, file: &DayFile) -> io::Result<()> {
        let dir = self.writable_dir(id)?;
        let data = serde_json::to_vec_pretty(file).map_err(io::Error::other)?;
        paths::write_private(&dir.join(FILE), &data)
    }
}
