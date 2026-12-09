//! The files of the tool-call journal (`crew/<id>/runs/<task>.jsonl`, D2): one append-only file per task, its
//! own file and not a field of `tasks.jsonl`, so an older hostd that compacts the task log never drops it. What the
//! lines mean, and how they are folded, is `crew::journal`; this is only where they live.

use std::io;
use std::path::PathBuf;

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
        self.writable_dir(crewmate_id)?;
        // tree-access: hostd's own store (`crew/<crewmate>/runs/`), not the crewmate's work tree
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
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
