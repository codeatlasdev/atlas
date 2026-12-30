//! Removal is a move: what git cannot give back goes to `~/.atlas/work/<repo>/removed/<entry>/` by rename before a
//! worktree is removed, with a journal line, for 14 days. `atlas work restore` brings it back.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::git::{git, ref_exists};
use super::ignored::ignored;
use super::local;
use super::naming::slug;
use super::repo::{Ctx, Refusal, Repo, register};

const KEEP_SECS: u64 = 14 * 24 * 60 * 60;

/// One removed worktree.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    /// The repository's `.git`: two repositories may have one folder name.
    pub git_dir: String,
    pub name: String,
    pub branch: Option<String>,
    pub head: String,
    pub path: String,
    pub removed_at: u64,
    /// Moved aside, relative to the worktree.
    pub files: Vec<String>,
    /// Tracked files that were deleted and not committed.
    pub deleted: Vec<String>,
    /// The worktree is gone; `false` while its removal runs, and after one that was killed.
    #[serde(default)]
    pub complete: bool,
}

/// An entry on disk, with its files moved aside.
pub(super) struct Kept {
    dir: PathBuf,
    entry: Entry,
}

impl Kept {
    /// git removed the worktree.
    pub(super) fn commit(mut self) -> Result<(), String> {
        self.entry.complete = true;
        write_entry(&self.dir, &self.entry)
    }

    /// Puts every file back, after a removal git refused.
    pub(super) fn undo(self) {
        let wt = PathBuf::from(&self.entry.path);
        if move_all(&self.dir.join("files"), &wt, &self.entry.files).is_ok() {
            for gone in &self.entry.deleted {
                let _ = std::fs::remove_file(wt.join(gone));
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn move_all(from: &Path, to: &Path, rels: &[String]) -> Result<(), String> {
    for rel in rels {
        let (src, dst) = (from.join(rel), to.join(rel));
        if src.symlink_metadata().is_err() {
            continue;
        }
        let fail = |e: std::io::Error| format!("{}: {e}", src.display());
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(fail)?;
        }
        if dst.is_dir() && !dst.is_symlink() {
            std::fs::remove_dir_all(&dst).map_err(fail)?;
        }
        std::fs::rename(&src, &dst).map_err(fail)?;
    }
    Ok(())
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn folder(base: &Path, root: &Path) -> PathBuf {
    let repo = root.file_name().unwrap_or_default();
    base.join("work").join(repo).join("removed")
}

fn write_entry(dir: &Path, entry: &Entry) -> Result<(), String> {
    let text = serde_json::to_string_pretty(entry).map_err(|e| e.to_string())?;
    super::registry::write_atomic(&dir.join("entry.json"), &text)
}

/// Writes the journal line, then moves `files` aside. The line comes first: a run killed midway loses nothing.
pub(super) async fn stash(
    base: &Path,
    root: &Path,
    wt: &Path,
    files: Vec<String>,
    deleted: Vec<String>,
) -> Result<Kept, String> {
    let name = wt
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let git_dir = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let entry = Entry {
        git_dir: git_dir.trim().to_string(),
        name: name.clone(),
        branch: git(wt, &["symbolic-ref", "--short", "-q", "HEAD"])
            .await
            .ok()
            .map(|b| b.trim().to_string()),
        head: git(wt, &["rev-parse", "HEAD"]).await?.trim().to_string(),
        path: wt.to_string_lossy().into_owned(),
        removed_at: now(),
        files,
        deleted,
        complete: false,
    };
    let all = folder(base, root);
    let mut dir = all.join(format!("{}-{name}", entry.removed_at));
    let mut k = 2;
    while dir.exists() {
        dir = all.join(format!("{}-{name}-{k}", entry.removed_at));
        k += 1;
    }
    std::fs::create_dir_all(dir.join("files")).map_err(|e| format!("{}: {e}", dir.display()))?;
    write_entry(&dir, &entry)?;
    let kept = Kept { dir, entry };
    if let Err(e) = move_all(wt, &kept.dir.join("files"), &kept.entry.files) {
        kept.undo();
        return Err(format!(
            "cannot keep the ignored files, nothing removed: {e}"
        ));
    }
    Ok(kept)
}

/// [`stash`] of the ignored files only, for a clean worktree; `None` when it has none.
pub(super) async fn keep_ignored(
    base: &Path,
    root: &Path,
    wt: &Path,
) -> Result<Option<Kept>, String> {
    let found = ignored(Some(root), wt).await?;
    if found.keep.is_empty() {
        return Ok(None);
    }
    Ok(Some(stash(base, root, wt, found.keep, Vec::new()).await?))
}

fn entries(base: &Path, root: &Path) -> Vec<(PathBuf, Entry)> {
    let Ok(dir) = std::fs::read_dir(folder(base, root)) else {
        return Vec::new();
    };
    dir.flatten()
        .filter_map(|d| {
            let text = std::fs::read_to_string(d.path().join("entry.json")).ok()?;
            Some((d.path(), serde_json::from_str(&text).ok()?))
        })
        .collect()
}

/// Drops the entries older than 14 days.
pub(super) fn expire(base: &Path, root: &Path) {
    for (dir, e) in entries(base, root) {
        // One of a killed removal holds files of a worktree that is still there.
        let pending = !e.complete && Path::new(&e.path).is_dir();
        if !pending && now().saturating_sub(e.removed_at) > KEEP_SECS {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// Puts back what a removal that was killed had moved out of `wt`, which is still there at the same commit.
/// What changed there since is left as it is, and stays in the journal. `false`: there was nothing to put back.
pub(super) async fn recover(base: &Path, root: &Path, wt: &Path) -> Result<bool, Refusal> {
    let mut found = entries(base, root);
    found.retain(|(_, e)| !e.complete && Path::new(&e.path) == wt);
    if found.is_empty() {
        return Ok(false);
    }
    let head = git(wt, &["rev-parse", "HEAD"]).await?;
    found.retain(|(_, e)| e.head == head.trim());
    found.sort_by_key(|(_, e)| std::cmp::Reverse(e.removed_at));
    let mut left = Vec::new();
    for (dir, e) in &found {
        let before = left.len();
        for rel in &e.files {
            let (kept, there) = (dir.join("files").join(rel), wt.join(rel));
            if kept.symlink_metadata().is_err() {
                continue;
            }
            if there.symlink_metadata().is_ok() && !unchanged(wt, rel).await {
                left.push(kept.display().to_string());
                continue;
            }
            move_all(&dir.join("files"), wt, std::slice::from_ref(rel))?;
        }
        for rel in &e.deleted {
            if wt.join(rel).symlink_metadata().is_ok() && unchanged(wt, rel).await {
                std::fs::remove_file(wt.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
            }
        }
        if left.len() == before {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
    if !left.is_empty() {
        return Err(Refusal::new(
            "wt.half_removed",
            format!(
                "a removal of {} was interrupted and these changed there since; the kept copies are: {}",
                wt.display(),
                left.join(", ")
            ),
            None,
        ));
    }
    Ok(!found.is_empty())
}

/// Tracked and as committed: nothing of anybody's is in it.
async fn unchanged(wt: &Path, rel: &str) -> bool {
    git(wt, &["ls-files", "--error-unmatch", "--", rel])
        .await
        .is_ok()
        && git(
            wt,
            &["--no-optional-locks", "status", "--porcelain", "--", rel],
        )
        .await
        .is_ok_and(|s| s.is_empty())
}

#[derive(Debug, Serialize)]
pub struct Restored {
    pub name: String,
    pub path: String,
    pub branch: String,
    pub head: String,
    /// `journal`: a removed worktree of this machine; `backup`: a `wt save`; `interrupted`: a removal that was
    /// killed, put back in place.
    pub from: &'static str,
}

/// The save of `name`: the branch it is under and the commit.
async fn find_backup(ctx: &Ctx, repo: &Repo, name: &str) -> Option<(String, String)> {
    let _ = git(&repo.root, &["fetch", "-q", "origin"]).await;
    let mut names = vec![name.to_string()];
    if let Some(p) = local::branch_prefix(&local::settings(&ctx.base), &repo.root).await {
        names.push(format!("{p}/{}", slug(name)));
    }
    for branch in names {
        // The newest one: a `save --local` may be ahead of the remote's.
        let mut newest = None;
        for full in [
            format!("refs/remotes/origin/backup/{branch}"),
            format!("refs/heads/backup/{branch}"),
        ] {
            let show = ["log", "-1", "--format=%ct %H", &full];
            if ref_exists(&repo.root, &full).await
                && let Ok(line) = git(&repo.root, &show).await
                && let Some((at, sha)) = line.trim().split_once(' ')
            {
                newest = newest.max(Some((
                    at.parse::<u64>().unwrap_or_default(),
                    sha.to_string(),
                )));
            }
        }
        if let Some((_, sha)) = newest {
            return Some((branch, sha));
        }
    }
    None
}

/// What `restore` brings back: a removed worktree of the journal, else a save.
struct Source {
    branch: String,
    head: String,
    backup: Option<String>,
    journal: Option<(PathBuf, Entry)>,
}

async fn source(ctx: &Ctx, repo: &Repo, name: &str) -> Result<Source, Refusal> {
    let git_dir = git(
        &repo.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await?;
    let journal = entries(&ctx.base, &repo.root)
        .into_iter()
        .filter(|(_, e)| {
            e.git_dir == git_dir.trim() && (e.name == name || e.branch.as_deref() == Some(name))
        })
        .max_by_key(|(dir, e)| (e.removed_at, dir.clone()));
    let (branch, head, backup) = match &journal {
        Some((_, e)) => (
            e.branch.clone().unwrap_or_else(|| e.name.clone()),
            e.head.clone(),
            None,
        ),
        None => {
            let (branch, sha) = find_backup(ctx, repo, name).await.ok_or_else(|| {
                Refusal::new(
                    "wt.nothing_to_restore",
                    format!("no removed worktree and no save named {name}"),
                    Some("atlas work ls".into()),
                )
            })?;
            let head = git(&repo.root, &["rev-parse", &format!("{sha}^1")]).await?;
            (branch, head.trim().to_string(), Some(sha))
        }
    };
    Ok(Source {
        branch,
        head,
        backup,
        journal,
    })
}

/// `git worktree add` locked for the caller, on `branch` (a new one at `at`), and the steps of a new worktree but setup.
async fn add(
    ctx: &Ctx,
    repo: &Repo,
    dir: &Path,
    branch: &str,
    at: Option<&str>,
    folder: &str,
) -> Result<(), Refusal> {
    let lock = ctx.caller.lock_reason(folder)?;
    let entry = register(&ctx.base, &repo.root)?;
    local::prepare_parent(dir.parent().unwrap_or(&repo.root))?;
    // git still records a folder that was deleted by hand, and refuses its branch.
    for gone in repo
        .trees
        .iter()
        .filter(|t| !t.path.is_dir() && t.branch.as_deref() == Some(branch))
    {
        if gone
            .lock
            .as_deref()
            .is_some_and(|l| ctx.caller.may_unlock(l))
        {
            let path = gone.path.to_string_lossy();
            let _ = git(&repo.root, &["worktree", "unlock", &path]).await;
        }
    }
    let _ = git(&repo.root, &["worktree", "prune"]).await;
    let dir_s = dir.to_string_lossy().into_owned();
    let mut add = vec!["worktree", "add", "-q", "--lock", "--reason", &lock];
    match at {
        Some(head) => add.extend(["--no-track", "-b", branch, &dir_s, head]),
        None => add.extend([dir_s.as_str(), branch]),
    }
    git(&repo.root, &add).await?;
    local::prepare(&ctx.base, &entry, dir, branch, folder, false).await?;
    Ok(())
}

/// The worktree `name` that is still there with files a killed removal moved out, once they are back.
async fn interrupted(ctx: &Ctx, repo: &Repo, name: &str) -> Result<Option<Restored>, Refusal> {
    let Some(t) = repo.find(name).filter(|t| !t.main && t.path.is_dir()) else {
        return Ok(None);
    };
    if !recover(&ctx.base, &repo.root, &t.path).await? {
        return Ok(None);
    }
    Ok(Some(Restored {
        name: t.name(),
        path: t.path.to_string_lossy().into_owned(),
        branch: t.branch.clone().unwrap_or_else(|| t.name()),
        head: t.head.clone(),
        from: "interrupted",
    }))
}

pub async fn restore(
    ctx: &Ctx,
    repo: &Repo,
    name: &str,
    dry_run: bool,
) -> Result<Restored, Refusal> {
    if !dry_run && let Some(back) = interrupted(ctx, repo, name).await? {
        return Ok(back);
    }
    let Source {
        branch,
        head,
        backup,
        journal,
    } = source(ctx, repo, name).await?;
    if let Some(t) = repo
        .trees
        .iter()
        .find(|t| t.branch.as_deref() == Some(branch.as_str()) && t.path.is_dir())
    {
        return Err(Refusal::new(
            "wt.exists",
            format!("{branch} is already in {}", t.path.display()),
            None,
        ));
    }
    let settings = local::settings(&ctx.base);
    let parent = local::parent_for(&settings, &repo.root);
    let folder = journal
        .as_ref()
        .map_or_else(|| slug(&branch), |(_, e)| e.name.clone());
    let mut dir = journal
        .as_ref()
        .map_or_else(|| parent.join(&folder), |(_, e)| PathBuf::from(&e.path));
    let mut k = 2;
    while dir.exists() {
        dir = parent.join(format!("{folder}-{k}"));
        k += 1;
    }
    // The branch stays when a worktree goes; one that moved since is not moved back, the old commit gets a new name.
    let at = git(
        &repo.root,
        &[
            "rev-parse",
            "-q",
            "--verify",
            &format!("refs/heads/{branch}"),
        ],
    )
    .await
    .ok()
    .map(|s| s.trim().to_string());
    let (branch, new_branch) = match at {
        Some(sha) if sha == head => (branch, false),
        Some(_) => (format!("{branch}-restored"), true),
        None => (branch, true),
    };
    let restored = Restored {
        name: folder.clone(),
        path: dir.to_string_lossy().into_owned(),
        branch: branch.clone(),
        head: head.clone(),
        from: if backup.is_some() {
            "backup"
        } else {
            "journal"
        },
    };
    if dry_run {
        return Ok(restored);
    }
    add(
        ctx,
        repo,
        &dir,
        &branch,
        new_branch.then_some(head.as_str()),
        &folder,
    )
    .await?;
    if let Some(sha) = &backup {
        git(
            &dir,
            &["read-tree", "-u", "--reset", &format!("{sha}^{{tree}}")],
        )
        .await?;
        git(&dir, &["reset", "-q"]).await?;
    }
    if let Some((from, e)) = journal {
        move_all(&from.join("files"), &dir, &e.files)?;
        for gone in &e.deleted {
            let _ = std::fs::remove_file(dir.join(gone));
        }
        let _ = std::fs::remove_dir_all(from);
    }
    Ok(restored)
}
