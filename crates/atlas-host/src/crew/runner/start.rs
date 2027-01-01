//! What a task's work is measured against. A crewmate made from a chat works in a person's own folder, often in the
//! middle of their work and with no remote, so hostd keeps the commit and the tree of the folder as the task found it:
//! what was there before is not the agent's. Writing that tree touches neither the index, the worktree nor a ref.

use std::path::PathBuf;

use super::guard::{Tree, git, upstream_base};
use crate::crew::store::{Crewmate, Task, WorkStart};
use crate::server::Hub;

/// The well-known hash of git's empty tree.
pub(super) const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The two ends of a task's work.
pub(super) struct Span {
    /// The tree (or commit) the diff starts at.
    pub from: String,
    /// The tree it ends at; `None`: the work tree itself, and the files it does not track are new ones.
    pub to: Option<String>,
    /// The commit its commit messages come after; `None`: every commit there is.
    pub log_from: Option<String>,
}

impl Span {
    /// The trailing arguments of a `git diff`.
    pub(super) fn ends(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.from.as_str()).chain(self.to.as_deref())
    }
}

/// An index of hostd's own, gone when dropped.
struct Index(PathBuf);

impl Drop for Index {
    fn drop(&mut self) {
        // tree-access: hostd's own scratch index, not in the crewmate's tree
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Index {
    fn new() -> Result<Self, String> {
        let name = atlas_core::sys::random_hex(8).map_err(|e| e.to_string())?;
        Ok(Self(
            std::env::temp_dir().join(format!("atlas-index-{name}")),
        ))
    }

    async fn run(&self, t: Tree<'_>, args: &[&str]) -> Result<String, String> {
        let out = t.git.run_with_index(t.dir, &self.0, args).await?;
        if !out.status.success() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!("git {}: {}", args[0], why.trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// The tree of every file of the folder that git does not ignore, as it stands.
async fn snapshot(t: Tree<'_>) -> Result<String, String> {
    let index = Index::new()?;
    // From the person's index, whose record of each file's time saves reading them all again.
    let theirs = git(t, &["rev-parse", "--git-path", "index"]).await?;
    let theirs = t.dir.join(theirs.trim());
    // tree-access: git's own index, read only; this runs only where hostd runs git itself (`run_with_index`)
    if theirs.exists() {
        // tree-access: as above
        std::fs::copy(&theirs, &index.0).map_err(|e| format!("git index: {e}"))?;
    }
    index.run(t, &["add", "-A"]).await?;
    Ok(index.run(t, &["write-tree"]).await?.trim().to_string())
}

/// The folder as a task finds it. `None`: not a git work tree, or one hostd cannot write a tree of (an isolated
/// crewmate's own checkout, where nobody else works).
async fn take(t: Tree<'_>) -> Option<WorkStart> {
    let head = git(t, &["rev-parse", "--verify", "-q", "HEAD"])
        .await
        .ok()
        .map(|h| h.trim().to_string());
    let tree = snapshot(t).await.ok()?;
    Some(WorkStart { head, tree })
}

/// Keep the folder as this run finds it, once: a task resumed or run again is still measured from its first start.
pub(super) async fn record(hub: &Hub, crewmate: &Crewmate, task: &mut Task, work_dir: &str) {
    // `resumed` is also how the run of an agent a live upgrade handed over is prepared: its work is under way.
    let first_run = task.work_start.is_none()
        && task.started_at.is_none()
        && task.restarts == 0
        && !task.resumed;
    if hub.crew.dry_run().is_some() || !first_run {
        return;
    }
    let dir = std::path::Path::new(work_dir);
    let git = hub.crew.store.git_in(dir);
    task.work_start = take(Tree { dir, git: &git }).await;
    if let Err(why) = super::outcome::persist(hub, &crewmate.id, task) {
        // i18n-ignore: log
        eprintln!("atlas crew: task {}: its start is not kept: {why}", task.id);
    }
}

/// `base` with what the person had not committed at the start put on it.
async fn with_theirs(t: Tree<'_>, base: &str, start: &WorkStart) -> Result<String, String> {
    let head = start.head.as_deref().unwrap_or(EMPTY_TREE);
    let theirs = git(
        t,
        &["diff-tree", "-r", "-z", "--no-renames", head, &start.tree],
    )
    .await?;
    let index = Index::new()?;
    index.run(t, &["read-tree", base]).await?;
    let mut fields = theirs.split('\0');
    // `:<old mode> <new mode> <old id> <new id> <status>` then the path.
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        let mut meta = meta.split(' ').skip(1);
        let (Some(mode), Some(id)) = (meta.next(), meta.nth(1)) else {
            return Err("git diff-tree: a line with no file".into());
        };
        if mode == "000000" {
            index
                .run(t, &["update-index", "--force-remove", "--", path])
                .await?;
        } else {
            let entry = format!("{mode},{id},{path}");
            index
                .run(t, &["update-index", "--add", "--cacheinfo", &entry])
                .await?;
        }
    }
    Ok(index.run(t, &["write-tree"]).await?.trim().to_string())
}

/// What the task that found `start` is measured by. A start that cannot be read is an error, never a wider pass.
pub(super) async fn span(t: Tree<'_>, start: Option<&WorkStart>) -> Result<Span, String> {
    let upstream = upstream_base(t).await;
    let Some(start) = start.filter(|s| !s.tree.is_empty()) else {
        let from = upstream.unwrap_or_else(|| EMPTY_TREE.into());
        return Ok(Span {
            log_from: Some(from.clone()).filter(|f| f != EMPTY_TREE),
            from,
            to: None,
        });
    };
    let to = Some(snapshot(t).await?);
    Ok(match upstream {
        Some(base) => Span {
            from: with_theirs(t, &base, start).await?,
            to,
            log_from: Some(base),
        },
        None => Span {
            from: start.tree.clone(),
            to,
            log_from: start.head.clone(),
        },
    })
}

/// The files of `tree`.
pub(super) async fn files_of(t: Tree<'_>, tree: &str) -> Result<Vec<String>, String> {
    let out = git(t, &["ls-tree", "-r", "-z", "--name-only", tree]).await?;
    Ok(out
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect())
}
