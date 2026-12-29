//! The git the check needs: the change since a base, and the tree of the work tree as it is now.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use atlas_core::sys::CommandExt;

pub(crate) fn run(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<String, String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args).no_window();
    // Inside a git hook these point at the hook's repository and index.
    for k in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        c.env_remove(k);
    }
    if let Some(index) = index {
        c.env("GIT_INDEX_FILE", index);
    }
    let out = c.output().map_err(|e| format!("cannot run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

pub(super) fn merge_base(root: &Path, base: Option<&str>) -> Result<String, String> {
    atlas_core::affected::merge_base(base, &|args| run(root, args, None))
}

/// The files changed since `base`: those inside `root` (relative to it), and the first one of the repository outside it.
/// The proof is of the whole tree, so a change the project's globs cannot name must not be left out.
pub(super) fn changed(root: &Path, base: &str) -> Result<(Vec<String>, Option<String>), String> {
    let line = |args: &[&str]| run(root, args, None).map(|s| s.trim_end().to_string());
    let top = PathBuf::from(line(&["rev-parse", "--show-toplevel"])?);
    let prefix = line(&["rev-parse", "--show-prefix"])?;
    let all =
        atlas_core::affected::changed_files_with(&top, Some(base), &|args| run(&top, args, None))?;
    let mut inside = Vec::with_capacity(all.len());
    let mut outside = None;
    for f in all {
        match f.strip_prefix(&prefix) {
            Some(rest) => inside.push(rest.to_string()),
            None => outside = outside.or(Some(f)),
        }
    }
    Ok((inside, outside))
}

/// The directories of one worktree.
pub(super) struct Repo {
    pub top: PathBuf,
    /// This worktree's own git directory (logs, the scratch index).
    pub git_dir: PathBuf,
    /// Shared by every worktree of the clone (the proofs).
    pub common_dir: PathBuf,
}

impl Repo {
    pub(super) fn open(root: &Path) -> Result<Self, String> {
        let dir = |flag: &str| {
            run(root, &["rev-parse", flag], None).map(|s| {
                // Relative to `root` when git says so.
                root.join(s.trim_end())
            })
        };
        Ok(Self {
            top: dir("--show-toplevel")?,
            git_dir: dir("--git-dir")?,
            common_dir: dir("--git-common-dir")?,
        })
    }

    /// The tree of the work tree as it is now (staged, unstaged and untracked, not ignored), built in a scratch index
    /// so the real one is not touched. `None` when git cannot say (a conflict, an unreadable file).
    pub(super) fn tree(&self) -> Option<String> {
        static SEQ: AtomicU32 = AtomicU32::new(0);
        let index = self.git_dir.join(format!(
            "atlas-checks.index.{}.{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let tree = self.tree_in(&index);
        let _ = std::fs::remove_file(&index);
        tree
    }

    fn tree_in(&self, index: &Path) -> Option<String> {
        let real = self.git_dir.join("index");
        if real.exists() {
            // The copy keeps git's stat cache, so only changed files are hashed. It also has to keep its age, in
            // whole seconds: git reads again the files as new as the index, whose times cannot tell an edit, and a
            // fresh copy would make an edit of the same size in that second look unchanged.
            std::fs::copy(&real, index).ok()?;
            let age = std::fs::metadata(&real)
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_secs();
            std::fs::File::options()
                .write(true)
                .open(index)
                .ok()?
                .set_modified(UNIX_EPOCH + Duration::from_secs(age))
                .ok()?;
        }
        run(&self.top, &["add", "-A"], Some(index)).ok()?;
        run(&self.top, &["write-tree"], Some(index))
            .ok()
            .map(|s| s.trim().to_string())
    }
}
