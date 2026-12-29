//! What git and the OS say of each worktree.

use std::path::Path;
use std::sync::Mutex;

use atlas_core::{paths, procs, worktree_lock};
use serde::{Deserialize, Serialize};

use super::overlap::{self, Changes};
use super::run::Git;
use super::{Base, OnBase, Unreadable, cache};

pub(super) struct Listed {
    pub path: String,
    pub head: String,
    pub branch: Option<String>,
    pub lock: Option<String>,
    pub main: bool,
}

/// Every worktree whose directory exists, the primary first.
pub(super) async fn list(git: &Git, cwd: &Path) -> Result<Vec<Listed>, Unreadable> {
    let out = git
        .ok(cwd, &["worktree", "list", "--porcelain"])
        .await
        .map_err(Unreadable)?;
    Ok(out
        .split("\n\n")
        .enumerate()
        .filter_map(|(i, block)| {
            let field = |name: &str| {
                block
                    .lines()
                    .find_map(|l| l.strip_prefix(name)?.strip_prefix(' '))
            };
            let path = field("worktree")?;
            let real = paths::canonical(Path::new(path)).ok()?;
            if block.lines().any(|l| l == "bare") {
                return None;
            }
            Some(Listed {
                lock: worktree_lock::reason_in(block, path),
                path: real.to_string_lossy().into_owned(),
                head: field("HEAD").unwrap_or_default().to_string(),
                branch: field("branch")
                    .map(|b| b.strip_prefix("refs/heads/").unwrap_or(b).to_string()),
                main: i == 0,
            })
        })
        .collect())
}

/// The worktree `cwd` is in: the deepest, since worktrees may sit inside the primary checkout.
pub(super) fn containing(trees: &[Listed], cwd: &Path) -> Option<usize> {
    let cwd = paths::canonical(cwd).ok()?;
    (0..trees.len())
        .filter(|&i| cwd.starts_with(&trees[i].path))
        .max_by_key(|&i| trees[i].path.len())
}

/// `origin/HEAD`, else the usual names.
pub(super) async fn base_of(git: &Git, cwd: &Path) -> Option<Base> {
    let head = git
        .ok(
            cwd,
            &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
        )
        .await
        .ok();
    let names = head.as_deref().map(str::trim).into_iter().chain([
        "origin/main",
        "origin/master",
        "main",
        "master",
    ]);
    for name in names {
        let commit = format!("{name}^{{commit}}");
        if let Ok(sha) = git.ok(cwd, &["rev-parse", "--verify", "-q", &commit]).await {
            return Some(Base {
                name: name.to_string(),
                sha: sha.trim().to_string(),
            });
        }
    }
    None
}

/// What git says of a commit against the base.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct AgainstBase {
    pub ahead: usize,
    pub behind: Option<usize>,
    pub conflicts: Option<Vec<String>>,
    pub on_base: Option<OnBase>,
}

pub(super) async fn against_base(
    git: &Git,
    repo: &Path,
    base: &Base,
    base_tree: &str,
    head: &str,
    cache: &Mutex<cache::Kept<AgainstBase>>,
) -> Result<AgainstBase, String> {
    if let Some(known) = cache.lock().ok().and_then(|mut c| c.get(&base.sha, head)) {
        return Ok(known);
    }
    let range = format!("{}...{head}", base.sha);
    let counts = git
        .ok(repo, &["rev-list", "--left-right", "--count", &range])
        .await?;
    let mut counts = counts.split_whitespace().map(|n| n.parse::<usize>().ok());
    let (Some(Some(behind)), Some(Some(ahead))) = (counts.next(), counts.next()) else {
        return Err("git rev-list: no counts".into());
    };
    let (conflicts, on_base) = if ahead == 0 {
        (Vec::new(), OnBase::New)
    } else {
        let (tree, files) = git.conflicts(repo, &base.sha, head).await?;
        let on = if files.is_empty() && tree == base_tree {
            OnBase::Yes
        } else {
            OnBase::No
        };
        (files, on)
    };
    let answer = AgainstBase {
        ahead,
        behind: Some(behind),
        conflicts: Some(conflicts),
        on_base: Some(on_base),
    };
    if let Ok(mut c) = cache.lock() {
        c.add(&base.sha, head, answer.clone());
    }
    Ok(answer)
}

pub(super) struct Read {
    pub dirty: Option<usize>,
    pub unpushed: Option<usize>,
    pub base: AgainstBase,
    pub changes: Changes,
    pub errors: Vec<String>,
}

pub(super) async fn read_tree(
    git: &Git,
    t: &Listed,
    base: Option<&Base>,
    base_tree: &str,
    cache: &Mutex<cache::Kept<AgainstBase>>,
) -> Read {
    let dir = Path::new(&t.path);
    let mut errors = Vec::new();
    let (status, against) = tokio::join!(overlap::uncommitted(git, dir), async {
        match base {
            Some(b) => against_base(git, dir, b, base_tree, &t.head, cache).await,
            None => Ok(AgainstBase::default()),
        }
    });
    let against = against.unwrap_or_else(|e| {
        errors.push(e);
        AgainstBase::default()
    });
    let mut changes = Changes::default();
    let dirty = match status {
        Ok(files) => {
            let n = files.len();
            changes.uncommitted = files;
            Some(n)
        }
        Err(e) => {
            errors.push(e);
            None
        }
    };
    // Every commit of a head with none of its own is on the base, and the base is on the remote.
    let on_remote_base = against.ahead == 0 && base.is_some_and(|b| b.name.starts_with("origin/"));
    let unpushed = if on_remote_base {
        Some(0)
    } else {
        git.ok(dir, &["rev-list", "--count", &t.head, "--not", "--remotes"])
            .await
            .map_err(|e| errors.push(e))
            .ok()
            .and_then(|n| n.trim().parse().ok())
    };
    if let (Some(b), Some(OnBase::No)) = (base, &against.on_base) {
        match overlap::committed(git, dir, &b.sha, &t.head).await {
            Ok(files) => changes.committed = files,
            Err(e) => errors.push(e),
        }
    }
    Read {
        dirty,
        unpushed,
        base: against,
        changes,
        errors,
    }
}

/// Processes working inside each of `paths`; `None` where this OS lists none.
pub(super) fn processes(paths: &[&str]) -> Option<Vec<usize>> {
    let table = procs::table();
    if table.is_empty() {
        return None;
    }
    let me = std::process::id();
    let mut counts = vec![0; paths.len()];
    for p in table.iter().filter(|p| p.pid != me) {
        let Some(cwd) = procs::cwd(p.pid) else {
            continue;
        };
        // The deepest worktree that holds it: worktrees may sit inside the primary checkout.
        let inside = (0..paths.len())
            .filter(|&i| cwd.starts_with(paths[i]))
            .max_by_key(|&i| paths[i].len());
        if let Some(i) = inside {
            counts[i] += 1;
        }
    }
    Some(counts)
}
