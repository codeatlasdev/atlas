//! `atlas work land --list`: what waits and why, read from git and GitHub at the moment of asking.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use super::github::Gh;
use super::tree::Repo;
use super::{Step, lock, stop};

#[derive(Debug, Clone, Serialize)]
pub struct Waiting {
    pub branch: String,
    pub pr: Option<u64>,
    /// Commits of the base the branch does not have.
    pub behind: u64,
    /// `conflict`, `dirty`, `draft`, `behind`, `unproven` or `proven`.
    pub why: &'static str,
    pub files: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Queue {
    pub ok: bool,
    pub code: Option<&'static str>,
    pub message: Option<String>,
    pub next: Option<String>,
    /// Who lands now.
    pub holder: Option<String>,
    pub waiting: Vec<Waiting>,
}

/// What is not on the base yet: the branches of live worktrees and of open pull requests.
pub async fn list(cwd: &Path, env: &[(String, String)]) -> Queue {
    match read(cwd, env).await {
        Ok(q) => q,
        Err(s) => Queue {
            code: Some(s.code),
            message: Some(s.message),
            next: s.next,
            ..Queue::default()
        },
    }
}

/// The branches a worktree whose folder is there has checked out.
fn worktree_branches(repo: &Repo) -> Step<BTreeSet<String>> {
    let list = repo
        .git(&["worktree", "list", "--porcelain"])
        .map_err(|e| stop("land.git", e, None))?;
    Ok(list
        .split("\n\n")
        .filter(|block| !block.lines().any(|l| l.starts_with("prunable")))
        .filter_map(|block| {
            block
                .lines()
                .find_map(|l| l.strip_prefix("branch refs/heads/"))
        })
        .map(str::to_string)
        .collect())
}

async fn read(cwd: &Path, env: &[(String, String)]) -> Step<Queue> {
    let repo = Repo::open(cwd, env)?;
    repo.fetch()?;
    let base = repo.default_base()?;
    let base_ref = format!("origin/{base}");
    let config = repo.land_config(&base_ref)?;
    // One question for every branch.
    let prs = Gh::new(&repo).prs()?;
    let open: BTreeMap<&str, _> = prs
        .iter()
        .filter(|p| p.state == "OPEN" && !p.is_cross_repository)
        .map(|p| (p.head_ref_name.as_str(), p))
        .collect();
    let mut branches = worktree_branches(&repo)?;
    branches.extend(open.keys().map(|b| (*b).to_string()));
    branches.remove(&base);
    let tips: Vec<(String, String)> = branches
        .into_iter()
        .filter_map(|b| {
            let tip = repo
                .commit(&format!("refs/heads/{b}"))
                .or_else(|| repo.commit(&format!("refs/remotes/origin/{b}")))?;
            Some((b, tip))
        })
        .filter(|(_, tip)| !repo.is_ancestor(tip, &base_ref))
        .collect();
    let heads: Vec<&str> = tips.iter().map(|(_, t)| t.as_str()).collect();
    let merged: Vec<&str> = prs
        .iter()
        .filter(|p| p.state == "MERGED" && p.base_ref_name == base)
        .map(|p| p.head_ref_oid.as_str())
        .collect();
    let landed = crate::merged::landed(&repo.top, &heads, &merged)
        .await
        .map_err(|e| stop("land.git", e, None))?;
    let mut waiting = Vec::new();
    for (branch, tip) in tips.iter().filter(|(_, tip)| !landed.contains(tip)) {
        let pr = open.get(branch.as_str());
        let behind = repo
            .git(&["rev-list", "--count", &format!("{tip}..{base_ref}")])
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or_default();
        let files = repo.conflicts(&base_ref, tip, &config)?;
        let dirty = repo
            .source(branch)
            .err()
            .is_some_and(|s| s.code == "land.dirty");
        let proven = || {
            repo.git(&["rev-parse", &format!("{tip}^{{tree}}")])
                .is_ok_and(|tree| crate::check::proven(&repo.top, &tree))
        };
        let why = if !files.is_empty() {
            "conflict"
        } else if dirty {
            "dirty"
        } else if pr.is_some_and(|p| p.is_draft) {
            "draft"
        } else if behind > 0 {
            "behind"
        } else if proven() {
            "proven"
        } else {
            "unproven"
        };
        waiting.push(Waiting {
            branch: branch.clone(),
            pr: pr.map(|p| p.number),
            behind,
            why,
            files,
        });
    }
    Ok(Queue {
        ok: true,
        holder: lock::holder(&repo.common_dir),
        waiting,
        ..Queue::default()
    })
}
