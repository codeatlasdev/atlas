//! `atlas work adopt`: every worktree made elsewhere moves into the home with `git worktree move`, lock and reason
//! included. One with a process inside or somebody else's lock stays and says why.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use super::done::{processes_inside, working_dirs};
use super::git::{git, run};
use super::local;
use super::naming::slug;
use super::registry;
use super::repo::{Ctx, Refusal, Repo, Tree};

#[derive(Debug, Serialize)]
pub struct Adopted {
    pub path: String,
    pub to: String,
    pub branch: Option<String>,
    pub moved: bool,
    /// Why it stays.
    pub reasons: Vec<String>,
}

/// A transcript written this recently may belong to a session between two writes.
const QUIET: Duration = Duration::from_secs(60 * 60);

/// `dead` only with proof: a transcript of the session is on this machine, quiet for an hour, and no process holds it
/// open or names it.
async fn session_dead(home: &Path, id: &str) -> bool {
    if id.len() != 36 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return false;
    }
    let argv = ["lsof", "-w", "-n", "-P", "-F", "n"];
    let Ok(open) = run(home, &argv, &Default::default(), 30_000).await else {
        return false;
    };
    if open.stdout.is_empty() || open.stdout.contains(id) {
        return false;
    }
    let claude = std::fs::read_dir(home.join(".claude/sessions"));
    for file in claude.into_iter().flatten().flatten() {
        let v: serde_json::Value = std::fs::read_to_string(file.path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if v["sessionId"] == id
            && v["pid"]
                .as_u64()
                .is_some_and(|p| atlas_core::sys::pid_alive(p as u32))
        {
            return false;
        }
    }
    let mut seen = false;
    let mut todo: Vec<PathBuf> = [".omp/agent/sessions", ".claude/projects", ".codex/sessions"]
        .map(|d| home.join(d))
        .to_vec();
    while let Some(dir) = todo.pop() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(e.path());
            } else if name.ends_with(&format!("{id}.jsonl")) {
                let quiet = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|m| m.elapsed().ok())
                    .is_some_and(|a| a > QUIET);
                if !quiet {
                    return false;
                }
                seen = true;
            }
        }
    }
    seen
}

#[cfg(unix)]
fn volume(path: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    path.ancestors()
        .find_map(|p| std::fs::metadata(p).ok())
        .map(|m| m.dev())
}

#[cfg(not(unix))]
fn volume(_: &Path) -> Option<u64> {
    None
}

/// Who holds `t` where it is: a process inside, somebody's lock.
async fn held(ctx: &Ctx, user_home: &Path, t: &Tree, dead_sessions: bool) -> Vec<String> {
    let mut reasons = Vec::new();
    match processes_inside(&t.path, &working_dirs()) {
        Err(e) => reasons.push(format!("cannot tell whether a process is inside: {e}")),
        Ok(p) if !p.is_empty() => reasons.push(format!("{} process(es) inside it", p.len())),
        Ok(_) => {}
    }
    if let Some(lock) = &t.lock
        && !ctx.caller.may_unlock(lock)
    {
        match lock
            .strip_prefix("owner=session:")
            .and_then(|r| r.split(' ').next())
        {
            Some(id) if session_dead(user_home, id).await => {
                if !dead_sessions {
                    reasons.push(format!(
                        "locked \"{lock}\": that session is not running; --dead-sessions moves it"
                    ));
                }
            }
            _ => reasons.push(format!("locked \"{lock}\": only its owner unlocks it")),
        }
    }
    reasons
}

pub async fn adopt(
    ctx: &Ctx,
    repo: &Repo,
    dry_run: bool,
    dead_sessions: bool,
) -> Result<(PathBuf, Vec<Adopted>), Refusal> {
    let settings = local::settings(&ctx.base);
    let home = local::parent_for(&settings, &repo.root);
    let real_home = atlas_core::paths::canonical(&home).unwrap_or_else(|_| home.clone());
    let user_home = ctx.base.parent().unwrap_or(&ctx.base).to_path_buf();
    let prefix = format!(
        "{}-wt-",
        repo.root.file_name().unwrap_or_default().to_string_lossy()
    );
    let mut outside: Vec<_> = repo
        .trees
        .iter()
        .filter(|t| !t.main && t.path.is_dir() && !t.path.starts_with(&real_home))
        .collect();
    // Deepest first: a worktree inside another one leaves before its host is looked at.
    outside.sort_by_key(|t| std::cmp::Reverse(t.path.as_os_str().len()));
    let mut left: Vec<&Path> = repo.trees.iter().map(|t| t.path.as_path()).collect();
    let mut chosen: Vec<PathBuf> = Vec::new();
    let mut out = Vec::new();
    for t in outside {
        let own = t.name();
        let stem = slug(own.strip_prefix(&prefix).unwrap_or(&own));
        let mut to = home.join(&stem);
        let mut k = 2;
        while to.exists() || chosen.contains(&to) {
            to = home.join(format!("{stem}-{k}"));
            k += 1;
        }
        chosen.push(to.clone());
        let mut reasons = held(ctx, &user_home, t, dead_sessions).await;
        if left.iter().any(|p| *p != t.path && p.starts_with(&t.path)) {
            reasons.push("another worktree is inside it".into());
        }
        if volume(&t.path) != volume(&home) {
            reasons.push(format!(
                "on another volume than {}: git cannot move it there",
                home.display()
            ));
        }
        let mut moved = false;
        if reasons.is_empty() {
            left.retain(|p| *p != t.path);
            if !dry_run {
                std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
                atlas_core::hygiene::mark_never_index(&home);
                let (from, dest) = (
                    t.path.to_string_lossy().into_owned(),
                    to.to_string_lossy().into_owned(),
                );
                let mut args = vec!["worktree", "move"];
                // Twice forced is how git moves a locked worktree; the lock and its reason stay with it.
                if t.lock.is_some() {
                    args.extend(["-f", "-f"]);
                }
                args.extend([from.as_str(), dest.as_str()]);
                match git(&repo.root, &args).await {
                    Ok(_) => {
                        moved = true;
                        let want = atlas_core::worktree_lock::norm(&from);
                        registry::edit_at(&registry::path_in(&ctx.base), |all| {
                            for e in all.iter_mut().filter(|e| {
                                e.host.is_none() && atlas_core::worktree_lock::norm(&e.root) == want
                            }) {
                                e.root = atlas_core::worktree_lock::norm(&dest);
                            }
                            Ok(())
                        })?;
                    }
                    Err(e) => {
                        left.push(&t.path);
                        reasons.push(e);
                    }
                }
            }
        }
        out.push(Adopted {
            path: t.path.to_string_lossy().into_owned(),
            to: to.to_string_lossy().into_owned(),
            branch: t.branch.clone(),
            moved,
            reasons,
        });
    }
    Ok((home, out))
}
