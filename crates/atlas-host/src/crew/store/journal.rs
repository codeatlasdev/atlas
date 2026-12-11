//! The files of the tool-call journal (`crew/<id>/runs/<task>.jsonl`, D2): one append-only file per task, its
//! own file and not a field of `tasks.jsonl`, so an older hostd that compacts the task log never drops it. What the
//! lines mean, and how they are folded, is `crew::journal`; this is only where they live.

use std::io;
use std::path::{Path, PathBuf};

use super::{CrewStore, jsonl};

/// The folder of the journals inside a crewmate's directory.
const DIR: &str = "runs";

/// A journal file stops taking lines that are not external calls once it holds this much (an agent that runs
/// thousands of reads keeps a bounded file; an external call is always recorded, it is what recovery needs).
pub(crate) const SOFT_MAX_BYTES: u64 = 1024 * 1024;

/// One lock for every journal append of the process: the torn-line check and the write are one step.
static APPEND: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// A task id is hostd's own (`paths::new_id`); a pane key is the agent's word, so only a plain name names a file.
fn plain(task_id: &str) -> bool {
    !task_id.is_empty()
        && task_id.len() <= 64
        && task_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

impl CrewStore {
    pub(crate) fn journal_path(&self, crewmate_id: &str, task_id: &str) -> Option<PathBuf> {
        plain(task_id).then(|| {
            self.crewmate_dir(crewmate_id)
                .join(DIR)
                .join(format!("{task_id}.jsonl"))
        })
    }

    /// Append `lines` to the journal of a task. `durable`: flushed to disk before returning (an external call must
    /// survive a power cut). `essential`: written even past [`SOFT_MAX_BYTES`].
    pub(crate) fn append_journal(
        &self,
        crewmate_id: &str,
        task_id: &str,
        lines: &[&str],
        durable: bool,
        essential: bool,
    ) -> io::Result<()> {
        let Some(path) = self.journal_path(crewmate_id, task_id) else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a task id"));
        };
        self.make_runs_dir(crewmate_id, &path)?;
        let _one = APPEND.lock();
        // tree-access: hostd's own store (`crew/<crewmate>/runs/<task>.jsonl`)
        if !essential && std::fs::metadata(&path).is_ok_and(|m| m.len() >= SOFT_MAX_BYTES) {
            return Ok(());
        }
        jsonl::append_lines(&path, lines, durable).map(|_| ())
    }

    /// The lines of a task's journal; none for a task that has none.
    pub(crate) fn read_journal(&self, crewmate_id: &str, task_id: &str) -> Vec<String> {
        self.journal_path(crewmate_id, task_id)
            .map(|p| jsonl::read_lines(&p))
            .unwrap_or_default()
    }
}

/// A task's run events file (`runs/<task>.events.jsonl`, `crew::run_events`) stops taking lines at this size: an agent
/// that runs thousands of calls keeps a bounded file. Events past it are still pushed, never stored; `crew_run_since`
/// says `truncated`.
pub(crate) const RUN_EVENTS_MAX_BYTES: u64 = 512 * 1024;

impl CrewStore {
    /// The file of a task's run events: next to its journal, and a name no journal can have (a task id has no dot).
    fn run_events_path(&self, crewmate_id: &str, task_id: &str) -> Option<PathBuf> {
        plain(task_id).then(|| {
            self.crewmate_dir(crewmate_id)
                .join(DIR)
                .join(format!("{task_id}.events.jsonl"))
        })
    }

    /// `crew/<id>/runs/`, made under the lock a delete holds while it moves the folder: a write for a deleted crewmate is
    /// refused, never a folder of its own made again.
    fn make_runs_dir(&self, crewmate_id: &str, file: &Path) -> io::Result<()> {
        self.with_live_dir(crewmate_id, |_| {
            // tree-access: hostd's own store (`crew/<crewmate>/runs/`), not the crewmate's work tree
            file.parent().map_or(Ok(()), std::fs::create_dir_all)
        })
        .unwrap_or_else(|| {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("crewmate {crewmate_id} was deleted"),
            ))
        })
    }

    /// Append one run event line. `Ok(false)`: the file is full ([`RUN_EVENTS_MAX_BYTES`]), the line was not stored.
    pub(crate) fn append_run_event(
        &self,
        crewmate_id: &str,
        task_id: &str,
        line: &str,
    ) -> io::Result<bool> {
        let Some(path) = self.run_events_path(crewmate_id, task_id) else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a task id"));
        };
        self.make_runs_dir(crewmate_id, &path)?;
        let _one = APPEND.lock();
        // tree-access: hostd's own store (`crew/<crewmate>/runs/<task>.events.jsonl`)
        if std::fs::metadata(&path).is_ok_and(|m| m.len() >= RUN_EVENTS_MAX_BYTES) {
            return Ok(false);
        }
        jsonl::append_line(&path, line, false).map(|_| true)
    }

    /// The stored lines of a task's run events, and whether the file is full.
    pub(crate) fn read_run_events(&self, crewmate_id: &str, task_id: &str) -> (Vec<String>, bool) {
        let Some(path) = self.run_events_path(crewmate_id, task_id) else {
            return (vec![], false);
        };
        let lines = jsonl::read_lines(&path);
        // tree-access: hostd's own store (`crew/<crewmate>/runs/<task>.events.jsonl`)
        let full = std::fs::metadata(&path).is_ok_and(|m| m.len() >= RUN_EVENTS_MAX_BYTES);
        (lines, full)
    }
}
