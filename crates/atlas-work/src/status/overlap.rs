//! Who else changes the same files.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use super::cache::Kept;
use super::run::Git;

/// What one worktree changes: since the merge base with the base branch, and not yet committed.
#[derive(Debug, Default)]
pub(super) struct Changes {
    pub committed: Vec<String>,
    pub uncommitted: Vec<String>,
}

impl Changes {
    pub fn all(&self) -> impl Iterator<Item = &str> {
        self.committed
            .iter()
            .chain(&self.uncommitted)
            .map(String::as_str)
    }
}

/// `git status` paths: committed changes are read apart, so a rename is its two names. A new folder is one entry,
/// ending in `/`, until [`expand`] names its files.
pub(super) async fn uncommitted(git: &Git, dir: &Path) -> Result<Vec<String>, String> {
    let out = git
        .ok(
            dir,
            &[
                "status",
                "--porcelain",
                "-z",
                "--no-renames",
                "--untracked-files=normal",
            ],
        )
        .await?;
    Ok(out
        .split('\0')
        .filter_map(|e| e.get(3..))
        .map(str::to_string)
        .collect())
}

/// Replaces each new folder of `files` by the files in it.
pub(super) async fn expand(git: &Git, dir: &Path, files: &mut Vec<String>) {
    if !files.iter().any(|f| f.ends_with('/')) {
        return;
    }
    let mut args = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
    args.extend(
        files
            .iter()
            .filter(|f| f.ends_with('/'))
            .map(String::as_str),
    );
    // Unlisted, the folder stays as its own name.
    let Ok(out) = git.ok(dir, &args).await else {
        return;
    };
    files.retain(|f| !f.ends_with('/'));
    files.extend(
        out.split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_string),
    );
}

pub(super) async fn committed(
    git: &Git,
    dir: &Path,
    base: &str,
    head: &str,
) -> Result<Vec<String>, String> {
    let range = format!("{base}...{head}");
    let out = git
        .ok(dir, &["diff", "--name-only", "--no-renames", "-z", &range])
        .await?;
    Ok(out
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect())
}

#[derive(Debug, Clone, Serialize)]
pub struct Overlap {
    pub branch: Option<String>,
    pub path: String,
    pub files: Vec<String>,
    /// Of `files`, those where either side's change is not committed: `git merge-tree` cannot see them.
    pub uncommitted: Vec<String>,
    /// Files that conflict between the two heads; `None` when git could not say.
    pub conflicts: Option<Vec<String>>,
}

pub(super) struct Side<'a> {
    pub branch: Option<&'a str>,
    pub path: &'a str,
    pub head: &'a str,
    pub changes: &'a Changes,
}

/// The overlaps of each side, in the order of `sides`.
pub(super) async fn overlaps(
    git: &Git,
    repo: &Path,
    sides: &[Side<'_>],
    cache: &mut Kept<Vec<String>>,
) -> Vec<Vec<Overlap>> {
    let mut by_file: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (i, s) in sides.iter().enumerate() {
        for f in s.changes.all() {
            by_file.entry(f).or_default().insert(i);
        }
    }
    let mut pairs: BTreeMap<(usize, usize), Vec<&str>> = BTreeMap::new();
    for (file, who) in &by_file {
        for &a in who {
            for &b in who.range(a + 1..) {
                pairs.entry((a, b)).or_default().push(file);
            }
        }
    }
    // Only commits can be merged: a pair whose shared files are not committed on both sides has nothing to test.
    let committed: Vec<BTreeSet<&str>> = sides
        .iter()
        .map(|s| s.changes.committed.iter().map(String::as_str).collect())
        .collect();
    let testable = |a: usize, b: usize, files: &[&str]| {
        sides[a].head != sides[b].head
            && files
                .iter()
                .any(|f| committed[a].contains(f) && committed[b].contains(f))
    };
    let heads = |a: usize, b: usize| {
        let (x, y) = (sides[a].head, sides[b].head);
        if x < y { (x, y) } else { (y, x) }
    };
    let new: Vec<(&str, &str)> = pairs
        .iter()
        .filter(|((a, b), files)| testable(*a, *b, files))
        .map(|((a, b), _)| heads(*a, *b))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|(x, y)| cache.get(x, y).is_none())
        .collect();
    for ((x, y), files) in new.iter().zip(git.conflicts_of(repo, &new).await) {
        if let Some(files) = files {
            cache.add(x, y, files);
        }
    }
    let judged: Vec<_> = pairs
        .into_iter()
        .map(|((a, b), files)| {
            let conflicts = if testable(a, b, &files) {
                let (x, y) = heads(a, b);
                cache.get(x, y)
            } else {
                Some(Vec::new())
            };
            let loose: BTreeSet<&str> = sides[a]
                .changes
                .uncommitted
                .iter()
                .chain(&sides[b].changes.uncommitted)
                .map(String::as_str)
                .collect();
            (a, b, files, loose, conflicts)
        })
        .collect();
    let mut out: Vec<Vec<Overlap>> = sides.iter().map(|_| Vec::new()).collect();
    for (a, b, files, loose, conflicts) in judged {
        for (me, other) in [(a, b), (b, a)] {
            let o = &sides[other];
            out[me].push(Overlap {
                branch: o.branch.map(str::to_string),
                path: o.path.to_string(),
                files: files.iter().map(|f| (*f).to_string()).collect(),
                uncommitted: files
                    .iter()
                    .filter(|f| loose.contains(*f))
                    .map(|f| (*f).to_string())
                    .collect(),
                conflicts: conflicts.clone(),
            });
        }
    }
    out
}
