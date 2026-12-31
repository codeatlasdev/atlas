//! What the disk says under a path a file trigger watches: what changed there since a moment, and whether a file was
//! touched after it.

use std::path::Path;
use std::time::{Duration, SystemTime};

/// Test-only: the most entries a replay reads instead of [`REPLAY_MAX_ENTRIES`].
#[cfg(test)]
pub(crate) static TEST_FILE_REPLAY_CAP: parking_lot::Mutex<Option<usize>> =
    parking_lot::Mutex::new(None);

/// How far a file's change time may lag the clock `Pending::synced` reads.
pub(super) const SLACK: Duration = Duration::from_millis(50);

/// Whether the file is there and nothing happened to it after `at`: not written, moved, renamed or given other rights
/// (its change time, which nobody can set). Windows has no such time: there the backend's word is enough.
pub(super) fn untouched_since(file: &Path, at: SystemTime) -> bool {
    #[cfg(unix)]
    {
        // tree-access: a path under the one the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
        use std::os::unix::fs::MetadataExt as _;
        std::fs::symlink_metadata(file).is_ok_and(|m| {
            let changed = Duration::new(m.ctime().max(0) as u64, m.ctime_nsec().max(0) as u32);
            SystemTime::UNIX_EPOCH + changed < at
        })
    }
    #[cfg(not(unix))]
    {
        let _ = (file, at);
        false
    }
}

/// The most entries one look under a path reads: a huge tree is not walked for a replay.
const REPLAY_MAX_ENTRIES: usize = 20_000;

pub(super) fn replay_cap() -> usize {
    #[cfg(test)]
    if let Some(cap) = *TEST_FILE_REPLAY_CAP.lock() {
        return cap;
    }
    REPLAY_MAX_ENTRIES
}

/// What a look under a path found.
pub(super) struct Scan {
    /// The files whose change time is after the start, oldest first.
    pub found: Vec<(SystemTime, String)>,
    /// `Some(entries read)` when the look stopped at the cap.
    pub truncated: Option<usize>,
}

/// The files under `root` (links are not followed) whose change time is after `since`, reading at most `cap` entries.
pub(super) fn changed_since(root: &Path, since: SystemTime, cap: usize) -> Scan {
    let mut found: Vec<(SystemTime, String)> = vec![];
    let mut dirs = vec![root.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = dirs.pop() {
        // tree-access: a path the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in rd.flatten() {
            seen += 1;
            if seen > cap {
                found.sort();
                return Scan {
                    found,
                    truncated: Some(cap),
                };
            }
            // tree-access: a path the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            // tree-access: a path the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
            let (is_dir, is_file) = (meta.is_dir(), meta.is_file());
            if is_dir {
                dirs.push(entry.path());
            } else if is_file
                && let Ok(m) = meta.modified()
                && m > since
            {
                found.push((m, entry.path().to_string_lossy().to_string()));
            }
        }
    }
    found.sort();
    Scan {
        found,
        truncated: None,
    }
}
