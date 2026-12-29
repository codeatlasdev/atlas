//! `atlas wt gc`: landed worktrees go through [`done`](super::done); idle ones give back only what their tools rebuild.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Serialize;

use super::done::{self, Proof};
use super::git::git;
use super::journal;
use super::repo::{Ctx, Refusal, Repo, Tree};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Remove,
    Trim,
    Keep,
}

#[derive(Debug, Serialize)]
pub struct Row {
    pub name: String,
    pub path: String,
    pub action: Action,
    /// The code of what keeps it (`done`'s), when something does.
    pub reason: Option<&'static str>,
    /// Physical bytes this frees; blocks shared with a clone are not counted.
    pub bytes: u64,
    /// What `trim` deletes, relative to the worktree.
    pub folders: Vec<String>,
    /// Unix seconds of the last work seen in it.
    pub last_used: Option<u64>,
}

/// Its work is on the base: a merged pull request, or content that is there and a branch that did commit something
/// (a new worktree has its content on the base too).
async fn landed(t: &Tree, proof: Proof) -> bool {
    if proof == Proof::MergedPr {
        return true;
    }
    let Some(branch) = &t.branch else {
        return false;
    };
    let Ok(log) = git(
        &t.path,
        &[
            "reflog",
            "show",
            "--format=%gs",
            &format!("refs/heads/{branch}"),
        ],
    )
    .await
    else {
        return false;
    };
    if !log.lines().any(|l| l.starts_with("commit")) {
        return false;
    }
    let base = super::git::default_base(&t.path).await;
    let Ok(tree) = git(&t.path, &["rev-parse", &format!("{base}^{{tree}}")]).await else {
        return false;
    };
    git(
        &t.path,
        &["merge-tree", "--write-tree", "--no-messages", &base, "HEAD"],
    )
    .await
    .is_ok_and(|m| m.trim() == tree.trim())
}

/// `CACHEDIR.TAG` folders and `node_modules`, none holding a tracked file.
async fn rebuildable(wt: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut todo = vec![wt.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            if !e.file_type().is_ok_and(|t| t.is_dir()) || e.file_name() == ".git" {
                continue;
            }
            let path = e.path();
            if e.file_name() == "node_modules" || path.join("CACHEDIR.TAG").is_file() {
                if let Ok(rel) = path.strip_prefix(wt) {
                    found.push(rel.to_string_lossy().into_owned());
                }
            } else {
                todo.push(path);
            }
        }
    }
    let mut out = Vec::new();
    for rel in found {
        if git(wt, &["ls-files", "--", &rel])
            .await
            .is_ok_and(|s| s.is_empty())
        {
            out.push(rel);
        }
    }
    out.sort();
    out
}

pub async fn gc(ctx: &Ctx, repo: &Repo, apply: bool, idle: Duration) -> Result<Vec<Row>, Refusal> {
    if apply {
        let _ = git(&repo.root, &["fetch", "-q", "--prune", "origin"]).await;
        journal::expire(&ctx.base, &repo.root);
    }
    let mut rows = Vec::new();
    for t in repo.trees.iter().filter(|t| !t.main && t.path.is_dir()) {
        let mut row = Row {
            name: t.name(),
            path: t.path.to_string_lossy().into_owned(),
            action: Action::Keep,
            reason: None,
            bytes: 0,
            folders: Vec::new(),
            last_used: None,
        };
        // A removal that was killed left its files in the journal: they go back before anything is judged.
        if apply && let Err(e) = journal::recover(&ctx.base, &repo.root, &t.path).await {
            row.reason = Some(e.code);
            rows.push(row);
            continue;
        }
        let used = last_used(t).await;
        row.last_used = used.and_then(|at| Some(at.duration_since(UNIX_EPOCH).ok()?.as_secs()));
        let verdict = done::judge(ctx, repo, t).await;
        let remove = match &verdict {
            Ok(v) => landed(t, v.proof).await,
            Err(e) => {
                row.reason = Some(e.code);
                false
            }
        };
        if remove {
            row.action = Action::Remove;
            // What goes to the journal stays on the disk for 14 days.
            let moved = super::ignored::ignored(Some(&repo.root), &t.path)
                .await?
                .keep;
            let kept: u64 = moved.iter().map(|rel| physical(&t.path.join(rel))).sum();
            row.bytes = physical(&t.path).saturating_sub(kept);
            if apply
                && let Ok(v) = verdict
                && let Err(e) = done::remove(ctx, repo, t, v).await
            {
                (row.action, row.reason, row.bytes) = (Action::Keep, Some(e.code), 0);
            }
        } else if !matches!(row.reason, Some("wt.locked" | "wt.process" | "wt.nested"))
            // Unknown is not idle.
            && used.is_some_and(|at| at.elapsed().unwrap_or_default() >= idle)
        {
            // Idle: nobody inside, nobody else's lock and no work for a while.
            row.folders = rebuildable(&t.path).await;
            if !row.folders.is_empty() {
                row.action = Action::Trim;
                for rel in &row.folders {
                    let dir = t.path.join(rel);
                    row.bytes += physical(&dir);
                    if apply && let Err(e) = std::fs::remove_dir_all(&dir) {
                        return Err(format!("{}: {e}", dir.display()).into());
                    }
                }
            }
        }
        rows.push(row);
    }
    // Landed ones go first, then the biggest.
    rows.sort_by_key(|r| (r.action != Action::Remove, std::cmp::Reverse(r.bytes)));
    Ok(rows)
}

/// The newest sign of work: the index, the reflog of HEAD and the changed files.
async fn last_used(t: &Tree) -> Option<SystemTime> {
    let dir = git(&t.path, &["rev-parse", "--absolute-git-dir"])
        .await
        .ok()?;
    let status = [
        "--no-optional-locks",
        "status",
        "--porcelain",
        "-z",
        "--no-renames",
    ];
    let changed = git(&t.path, &status).await.ok()?;
    let git_dir = Path::new(dir.trim());
    [git_dir.join("index"), git_dir.join("logs/HEAD")]
        .into_iter()
        .chain(
            changed
                .split('\0')
                .filter_map(|l| l.get(3..))
                .map(|p| t.path.join(p)),
        )
        .filter_map(|p| std::fs::symlink_metadata(p).ok()?.modified().ok())
        .max()
}

/// The bytes deleting `path` gives back.
fn physical(path: &Path) -> u64 {
    let mut total = 0;
    let mut todo: Vec<PathBuf> = vec![path.to_path_buf()];
    while let Some(p) = todo.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            todo.extend(
                std::fs::read_dir(&p)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| e.path()),
            );
        } else {
            total += file_bytes(&p, &meta);
        }
    }
    total
}

/// A hard link with another name elsewhere frees nothing.
#[cfg(unix)]
fn file_bytes(path: &Path, meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    if meta.nlink() > 1 {
        return 0;
    }
    atlas_core::sys::private_size(path).unwrap_or(meta.blocks() * 512)
}

#[cfg(not(unix))]
fn file_bytes(_: &Path, meta: &std::fs::Metadata) -> u64 {
    meta.len()
}
