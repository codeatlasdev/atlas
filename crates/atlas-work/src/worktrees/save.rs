//! `atlas work save`: the uncommitted work goes to `backup/<branch>` through a scratch index, so HEAD, the index and the
//! files do not move.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::git::{git, ref_exists, run};
use super::repo::{Refusal, Tree};

/// The tree of a worktree as it is on disk.
pub(super) struct Snapshot {
    pub(super) tree: String,
    /// Secrets git does not have and does not ignore: left out, like the ignored ones.
    pub(super) unsent: Vec<String>,
}

/// Removes the scratch index whatever happens.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

async fn git_with(dir: &Path, index: &Path, args: &[&str]) -> Result<String, String> {
    let env = BTreeMap::from([(
        "GIT_INDEX_FILE".to_string(),
        index.to_string_lossy().into_owned(),
    )]);
    let mut argv = vec!["git"];
    argv.extend(args);
    let o = run(dir, &argv, &env, 300_000).await?;
    if o.code == Some(0) {
        Ok(o.stdout)
    } else {
        Err(format!("git {}: {}", args.join(" "), o.stderr.trim()))
    }
}

pub(super) async fn snapshot(dir: &Path) -> Result<Snapshot, String> {
    let git_dir = PathBuf::from(git(dir, &["rev-parse", "--absolute-git-dir"]).await?.trim());
    let (real, scratch) = (
        git_dir.join("index"),
        Scratch(git_dir.join(format!("atlas-save.index.{}", std::process::id()))),
    );
    let fail = |e: std::io::Error| format!("{}: {e}", scratch.0.display());
    if real.exists() {
        // The copy keeps git's stat cache. It keeps the index's age too, floored to the second: git reads again the
        // files as new as the index, and a copy with a fresh time would make it trust stale stat data.
        std::fs::copy(&real, &scratch.0).map_err(fail)?;
        let written = std::fs::metadata(&real)
            .and_then(|m| m.modified())
            .map_err(fail)?;
        let since = written
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        std::fs::File::options()
            .write(true)
            .open(&scratch.0)
            .and_then(|f| {
                f.set_modified(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(since.as_secs()),
                )
            })
            .map_err(fail)?;
    }
    git_with(dir, &scratch.0, &["add", "-A"]).await?;
    let added = git_with(
        dir,
        &scratch.0,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--diff-filter=A",
            "--no-renames",
            "-z",
            "HEAD",
        ],
    )
    .await?;
    // `add -A` keeps what the real index already had staged: the same rule applies to it.
    let unsent: Vec<String> = added
        .split('\0')
        .filter(|p| super::ignored::is_secret(p))
        .map(str::to_string)
        .collect();
    for path in &unsent {
        git_with(dir, &scratch.0, &["rm", "--cached", "-qf", "--", path]).await?;
    }
    let tree = git_with(dir, &scratch.0, &["write-tree"])
        .await?
        .trim()
        .to_string();
    Ok(Snapshot { tree, unsent })
}

/// The branch a worktree's work is saved under.
pub(super) fn backup_branch(t: &Tree) -> String {
    format!("backup/{}", t.branch.clone().unwrap_or_else(|| t.name()))
}

async fn has_origin(dir: &Path) -> bool {
    git(dir, &["remote", "get-url", "origin"]).await.is_ok()
}

/// The saves of `t` this disk knows of: the remote's and a `--local` one.
pub(super) async fn saved_refs(t: &Tree) -> Vec<String> {
    let branch = backup_branch(t);
    let mut found = Vec::new();
    for name in [
        format!("refs/remotes/origin/{branch}"),
        format!("refs/heads/{branch}"),
    ] {
        if ref_exists(&t.path, &name).await {
            found.push(name);
        }
    }
    found
}

#[derive(Debug, Serialize)]
pub struct Saved {
    pub branch: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub commit: Option<String>,
    pub tree: String,
    /// `None`: the ref is only on this disk.
    pub remote: Option<String>,
    /// Secrets (`.env*`, keys, credentials) git does not have: named, never sent.
    pub not_sent: Vec<String>,
}

pub async fn save(t: &Tree, local: bool, dry_run: bool) -> Result<Saved, Refusal> {
    let dir = t.path.as_path();
    let branch = backup_branch(t);
    let full = format!("refs/heads/{branch}");
    let remote = (!local && has_origin(dir).await).then(|| "origin".to_string());
    let shot = snapshot(dir).await?;
    let mut not_sent = super::ignored::ignored(None, dir).await?.envs;
    not_sent.extend(shot.unsent);
    not_sent.sort();
    not_sent.dedup();
    let mut saved = Saved {
        branch: t.branch.clone().unwrap_or_else(|| t.name()),
        reference: full.clone(),
        commit: None,
        tree: shot.tree.clone(),
        remote: remote.clone(),
        not_sent,
    };
    if dry_run {
        return Ok(saved);
    }
    if remote.is_some() {
        // A save another machine pushed is a parent too; no such branch yet is fine.
        let spec = format!("+{full}:refs/remotes/origin/{branch}");
        // Not the fetch of the base: `wt new` reads how old that one is.
        let _ = git(
            dir,
            &["fetch", "-q", "--no-write-fetch-head", "origin", &spec],
        )
        .await;
    }
    let head = git(dir, &["rev-parse", "HEAD"]).await?.trim().to_string();
    // The one of where this save goes; a local one must never reach the remote as a parent.
    let mine = if remote.is_some() {
        format!("refs/remotes/origin/{branch}")
    } else {
        full.clone()
    };
    let previous = match ref_exists(dir, &mine).await {
        true => Some(git(dir, &["rev-parse", &mine]).await?.trim().to_string()),
        false => None,
    };
    let mut commit = None;
    if let Some(p) = &previous {
        let first = git(
            dir,
            &["rev-parse", &format!("{p}^1"), &format!("{p}^{{tree}}")],
        )
        .await?;
        if first
            .split_whitespace()
            .eq([head.as_str(), shot.tree.as_str()])
        {
            commit = Some(p.clone());
        }
    }
    let commit = match commit {
        Some(c) => c,
        None => {
            // On top of HEAD, with the save before as a second parent: the push is a fast-forward and no save is lost.
            let mut args = vec![
                "commit-tree",
                &shot.tree,
                "-m",
                "atlas work save",
                "-p",
                &head,
            ];
            if let Some(p) = &previous {
                args.extend(["-p", p]);
            }
            git(dir, &args).await?.trim().to_string()
        }
    };
    if remote.is_some() {
        let spec = format!("{commit}:{full}");
        // A backup runs no hook: the repository's gates are for work that lands.
        git(dir, &["push", "-q", "--no-verify", "origin", &spec])
            .await
            .map_err(|e| {
                Refusal::new(
                    "wt.push",
                    e,
                    Some(format!("atlas work save {}", saved.branch)),
                )
            })?;
    } else {
        git(dir, &["update-ref", &full, &commit]).await?;
    }
    saved.commit = Some(commit);
    Ok(saved)
}
