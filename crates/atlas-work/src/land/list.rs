//! `atlas land --list`: what waits and why, read from git and GitHub at the moment of asking.

use std::path::Path;

use serde::Serialize;

use super::github::Gh;
use super::tree::Repo;
use super::{Step, lock};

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

/// The branches of the worktrees that are not on the base yet.
pub fn list(cwd: &Path, env: &[(String, String)]) -> Queue {
    match read(cwd, env) {
        Ok(q) => q,
        Err(s) => Queue {
            code: Some(s.code),
            message: Some(s.message),
            next: s.next,
            ..Queue::default()
        },
    }
}

fn read(cwd: &Path, env: &[(String, String)]) -> Step<Queue> {
    let repo = Repo::open(cwd, env)?;
    repo.fetch()?;
    let base = repo.default_base()?;
    let base_ref = format!("origin/{base}");
    let config = repo.land_config(&base_ref)?;
    let branches = repo
        .git(&[
            "for-each-ref",
            "--format=%(refname:short)",
            &format!("--no-merged={base_ref}"),
            "refs/heads",
        ])
        .unwrap_or_default();
    let gh = Gh::new(&repo);
    let mut waiting = Vec::new();
    for branch in branches.lines().filter(|b| *b != base) {
        let pr = gh.pr(branch)?.filter(|p| p.state == "OPEN");
        let tip = format!("refs/heads/{branch}");
        let behind = repo
            .git(&["rev-list", "--count", &format!("{tip}..{base_ref}")])
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or_default();
        let files = repo.conflicts(&base_ref, &tip, &config)?;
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
        } else if pr.as_ref().is_some_and(|p| p.is_draft) {
            "draft"
        } else if behind > 0 {
            "behind"
        } else if proven() {
            "proven"
        } else {
            "unproven"
        };
        waiting.push(Waiting {
            branch: branch.to_string(),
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
