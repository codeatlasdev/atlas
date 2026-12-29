//! The proofs, in the git directory every worktree of the clone shares (`atlas-proofs/`), in the format of
//! `scripts/checks/proof.ts`: `gate-<tree>.json` for a whole run, `<key>.json` for one check.

use std::io;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::git::Repo;

/// A pass older than this is stale whatever the tree says.
pub(super) const TTL: Duration = Duration::from_secs(24 * 3600);

/// The worktree that ran a check, and when.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct By {
    pub by: String,
    pub at: String,
}

impl By {
    pub(super) fn fresh(&self) -> bool {
        self.at.parse::<jiff::Timestamp>().is_ok_and(|at| {
            jiff::Timestamp::now().duration_since(at).as_secs() < TTL.as_secs() as i64
        })
    }
}

#[derive(Serialize)]
struct Entry<'a> {
    by: &'a str,
    at: String,
    id: &'a str,
}

#[derive(Serialize)]
struct Gate<'a> {
    #[serde(flatten)]
    entry: Entry<'a>,
    base: Option<&'a str>,
}

pub(super) struct Proofs {
    dir: PathBuf,
    top: String,
}

impl Proofs {
    pub(super) fn new(repo: &Repo) -> Self {
        Self {
            dir: repo.common_dir.join("atlas-proofs"),
            top: repo.top.to_string_lossy().into_owned(),
        }
    }

    /// The name of a check's proof: the bytes, the base, the command and what runs it.
    pub(super) fn key(tree: &str, base: &str, command: &str, toolchain: &str) -> String {
        Sha256::digest([tree, base, command, toolchain].join("\0"))
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn read(&self, name: &str) -> Option<By> {
        let text = std::fs::read(self.dir.join(format!("{name}.json"))).ok()?;
        serde_json::from_slice::<By>(&text).ok().filter(By::fresh)
    }

    pub(super) fn check(&self, key: &str) -> Option<By> {
        self.read(key)
    }

    /// The whole run of `tree`, however old.
    pub(super) fn gate(&self, tree: &str) -> Option<By> {
        let text = std::fs::read(self.dir.join(format!("gate-{tree}.json"))).ok()?;
        serde_json::from_slice(&text).ok()
    }

    pub(super) fn gate_is_fresh(&self, tree: &str) -> bool {
        self.read(&format!("gate-{tree}")).is_some()
    }

    fn entry<'a>(&'a self, id: &'a str) -> Entry<'a> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        // Milliseconds: what JavaScript's Date reads everywhere.
        let at = UNIX_EPOCH + Duration::from_millis(now.as_millis() as u64);
        Entry {
            by: &self.top,
            at: atlas_core::time::utc_rfc3339(at),
            id,
        }
    }

    /// Written beside then renamed, so a reader never sees half a file.
    fn write(&self, name: &str, value: &impl Serialize) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut bytes = serde_json::to_vec_pretty(value)?;
        bytes.push(b'\n');
        atlas_core::fs::write_atomic(
            &self.dir.join(format!("{name}.json")),
            &bytes,
            atlas_core::fs::Mode::Default,
        )
    }

    pub(super) fn record_check(&self, key: &str, id: &str) {
        self.sweep();
        // A proof that cannot be written costs the next run a repeat, not this one its result.
        let _ = self.write(key, &self.entry(id));
    }

    pub(super) fn remove_check(&self, key: &str) {
        let _ = std::fs::remove_file(self.dir.join(format!("{key}.json")));
    }

    pub(super) fn record_gate(&self, tree: &str, id: &str, base: Option<&str>) -> io::Result<()> {
        self.write(
            &format!("gate-{tree}"),
            &Gate {
                entry: self.entry(id),
                base,
            },
        )
    }

    pub(super) fn remove_gate(&self, tree: &str) {
        self.remove_check(&format!("gate-{tree}"));
    }

    fn sweep(&self) {
        let Ok(files) = std::fs::read_dir(&self.dir) else {
            return;
        };
        for f in files.flatten() {
            let old = f
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > TTL));
            if old {
                // Another run may remove the same one at once.
                let _ = std::fs::remove_file(f.path());
            }
        }
    }
}
