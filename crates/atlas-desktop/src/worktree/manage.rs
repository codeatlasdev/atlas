//! Managing existing worktrees: remove (with the archive hook), the base-ref list,
//! importing worktrees made outside Atlas, and the cleanup-list stats.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, State};

use super::create::hook_env;
use super::exec::{exec, exec_on, git};
use crate::git_branch::hostd_runner;
use crate::host::{HostFail, HostHub};
use crate::live::LiveHub;
use crate::registry::{self, Entry};
use atlas_core::worktree_lock::Lock;
use atlas_work::worktrees::clean;
use atlas_work::worktrees::naming::free_offset;

#[tauri::command]
pub async fn worktree_remove(
    app: AppHandle,
    hub: State<'_, Arc<HostHub>>,
    live: State<'_, LiveHub>,
    id: String,
    force: bool,
) -> Result<Value, HostFail> {
    let res = remove(hub.inner(), &id, force, false).await?;
    live.remove(&id);
    let _ = app.emit("projects://changed", ());
    Ok(res)
}

/// Auto clean up (#58): remove a worktree only when nothing would be lost, never with `--force`, and keep its
/// branch so the frontend can restore it. With `merged`, Rust asks `gh` itself: the worktree is removed only when
/// its branch's PR is MERGED, and only commits up to that PR's head count as pushed.
/// Returns `{kept: "not_merged"|"dirty"|"secrets"|"unpushed"}` or `{removed: true, branch}`.
#[tauri::command]
pub async fn worktree_auto_remove(
    app: AppHandle,
    hub: State<'_, Arc<HostHub>>,
    live: State<'_, LiveHub>,
    id: String,
    merged: bool,
) -> Result<Value, String> {
    use crate::git_branch::{gh_runner, hostd_runner, keep_reason, merged_head};
    let e = registry::load()?
        .into_iter()
        .find(|e| e.id == id)
        .ok_or("unknown worktree")?;
    let dir = PathBuf::from(&e.root);
    let head = match (merged, &e.branch) {
        (false, _) => None,
        (true, Some(b)) => match merged_head(&gh_runner(hub.inner().clone(), dir.clone()), b).await
        {
            Some(h) => Some(h),
            None => return Ok(json!({"kept": "not_merged"})),
        },
        (true, None) => return Ok(json!({"kept": "not_merged"})),
    };
    let run = hostd_runner(hub.inner().clone(), dir);
    if let Some(held) = held_by_other(&run).await? {
        return Ok(held);
    }
    if let Some(why) = keep_reason(&run, head.as_deref()).await? {
        return Ok(json!({"kept": why}));
    }
    remove(hub.inner(), &id, false, true).await?;
    live.remove(&id);
    let _ = app.emit("projects://changed", ());
    Ok(json!({"removed": true, "branch": e.branch}))
}

/// A cleaner skips what somebody else holds and says who: `{kept: "locked", reason, owner?}`.
async fn held_by_other(run: clean::Run<'_>) -> Result<Option<Value>, String> {
    let Lock::Other(reason) = clean::lock_of(run).await? else {
        return Ok(None);
    };
    let mut kept = json!({"kept": "locked", "reason": reason});
    if let Some(owner) = atlas_core::worktree_lock::owner_of(&reason) {
        kept["owner"] = json!(owner);
    }
    Ok(Some(kept))
}

/// What deleting worktree `id` would destroy, asked before the person confirms: `{kept}` as [`worktree_auto_remove`]
/// answers it (`null` when nothing would be lost).
#[tauri::command]
pub async fn worktree_risk(hub: State<'_, Arc<HostHub>>, id: String) -> Result<Value, String> {
    risk(hub.inner(), &id).await
}

pub(super) async fn risk(hub: &Arc<HostHub>, id: &str) -> Result<Value, String> {
    let e = registry::load()?
        .into_iter()
        .find(|e| e.id == id)
        .ok_or("unknown worktree")?;
    let dir = PathBuf::from(&e.root);
    // A local folder that is gone has nothing left to lose; on a host that does not answer, git below says so.
    if !e.is_remote() && !dir.exists() {
        return Ok(json!({"kept": null}));
    }
    let run = hostd_runner(hub.clone(), dir);
    if let Some(held) = held_by_other(&run).await? {
        return Ok(held);
    }
    Ok(json!({"kept": crate::git_branch::keep_reason(&run, None).await?}))
}

/// Remove worktree `id`. Atlas's own lock (`owner=app:atlas`) is released for the removal; a worktree locked by anybody
/// else is refused with the coded failure `worktree.locked` (naming the holder and the reason) before its stack stops or
/// its archive hook runs, `force` or not. A worktree made before Atlas locked its trees has no lock: removed as always.
pub(super) async fn remove(
    hub: &Arc<HostHub>,
    id: &str,
    force: bool,
    keep_branch: bool,
) -> Result<Value, HostFail> {
    let entries = registry::load()?;
    let e = entries
        .iter()
        .find(|e| e.id == id)
        .cloned()
        .ok_or("unknown worktree")?;
    let parent = e
        .parent
        .as_ref()
        .ok_or("the main checkout cannot be deleted")?;
    let root = PathBuf::from(
        &entries
            .iter()
            .find(|x| &x.id == parent)
            .ok_or("parent missing")?
            .root,
    );
    let wt = PathBuf::from(&e.root);
    let host = e.host().to_string();
    let wt_s = wt.to_string_lossy().into_owned();
    let exists = hub.exists(&host, &wt_s).await;
    let in_wt = hostd_runner(hub.clone(), wt.clone());
    let in_root = hostd_runner(hub.clone(), root.clone());
    if exists && let Lock::Other(reason) = clean::lock_of(&in_wt).await? {
        return Err(HostFail::Coded(atlas_core::worktree_lock::locked(
            &wt_s, &reason,
        )));
    }
    if e.is_remote() {
        let _ = exec_on(hub, &host, &wt, &["atlas", "down", "--dir", &wt_s], 30_000).await;
    } else {
        let _ = atlas_tui::runner::down(&wt, std::time::Duration::from_secs(10)).await;
    }
    let root_s = root.to_string_lossy().into_owned();
    if let Some(cmd) = hub
        .load_config(&host, &root_s, 0)
        .await
        .ok()
        .and_then(|c| c.worktree)
        .and_then(|w| w.archive)
        && exists
    {
        let name = wt
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let env = hook_env(&root, &wt, &name, e.port_offset);
        let vars = env.as_object().into_iter().flatten();
        let argv: Vec<String> = if cfg!(windows) && host == crate::host::LOCAL {
            // cmd has no `env`: `set "K=V"` before the script (quoted, so `&` in a path is data).
            let sets: String = vars
                .map(|(k, v)| format!("set \"{k}={}\"&& ", v.as_str().unwrap_or_default()))
                .collect();
            super::exec::shell_argv(&host, &format!("{sets}{cmd}"))
        } else {
            let mut argv: Vec<String> = vec!["env".into()];
            for (k, v) in vars {
                argv.push(format!("{k}={}", v.as_str().unwrap_or_default()));
            }
            argv.extend(["sh".into(), "-c".into(), cmd]);
            argv
        };
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let _ = exec(hub, &wt, &refs, 120_000).await;
    }
    if exists {
        clean::remove(&in_wt, &in_root, &wt_s, force)
            .await
            .map_err(|r| match r {
                clean::Refused::Locked(c) => HostFail::Coded(c),
                clean::Refused::Git(e) => HostFail::Text(e),
            })?;
    } else {
        clean::prune_missing(&in_root, &wt_s).await?;
    }
    let mut preserved = None;
    if let Some(b) = e.branch.as_ref().filter(|_| !keep_branch) {
        let flag = if force { "-D" } else { "-d" };
        if git(hub, &root, &["branch", flag, b]).await.is_err() {
            preserved = Some(b.clone());
        }
    }
    registry::edit(|all| {
        all.retain(|x| x.id != e.id);
        Ok(())
    })?;
    Ok(json!({"preserved_branch": preserved}))
}

/// Local and remote branch names (base-ref picker).
#[tauri::command]
pub async fn git_refs(hub: State<'_, Arc<HostHub>>, id: String) -> Result<Vec<String>, String> {
    let root = PathBuf::from(
        &registry::load()?
            .into_iter()
            .find(|e| e.id == id)
            .ok_or("unknown project")?
            .root,
    );
    let out = git(
        &hub,
        &root,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)",
            "refs/heads",
            "refs/remotes",
        ],
    )
    .await?;
    Ok(out
        .lines()
        .filter(|l| !l.ends_with("/HEAD") && *l != "origin")
        .map(str::to_string)
        .collect())
}

/// The linked worktrees of a `git worktree list --porcelain` answer that are checkouts, as `(folder, branch)`. A
/// checkout has `.git` (asked through `exists`); a listed folder that is gone does not. No `atlas.yaml` is asked for.
async fn checkouts<F: Future<Output = bool>>(
    porcelain: &str,
    exists: impl Fn(String) -> F,
) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    // The first block is the main checkout itself.
    for block in porcelain.split("\n\n").skip(1) {
        let mut path = None;
        let mut branch = None;
        for l in block.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                path = Some(p.to_string());
            } else if let Some(b) = l.strip_prefix("branch refs/heads/") {
                branch = Some(b.to_string());
            }
        }
        let Some(path) = path else { continue };
        if exists(format!("{path}/.git")).await {
            found.push((path, branch));
        }
    }
    found
}

/// Register worktrees of `repo_id` created outside Atlas (`git worktree add`).
#[tauri::command]
pub async fn worktrees_import(
    app: AppHandle,
    hub: State<'_, Arc<HostHub>>,
    repo_id: String,
) -> Result<u32, String> {
    let repo = registry::load()?
        .into_iter()
        .find(|e| e.id == repo_id && e.parent.is_none())
        .ok_or("unknown project")?;
    let out = git(
        &hub,
        Path::new(&repo.root),
        &["worktree", "list", "--porcelain"],
    )
    .await?;
    // git lists the whole repository from any folder of it: the worktrees belong to the main checkout's project,
    // never to a subfolder of it that happens to be a project too (#1437).
    let main = out.lines().find_map(|l| l.strip_prefix("worktree "));
    if main.is_some_and(|m| {
        atlas_core::worktree_lock::norm(m) != atlas_core::worktree_lock::norm(&repo.root)
    }) && repo.host.is_none()
    {
        return Ok(0);
    }
    // Probe the disk (async) first; the registry is touched once, under its lock, so offsets and dedup see the
    // entries other commands added meanwhile.
    let host = repo.host().to_string();
    let found: Vec<_> = checkouts(&out, |dot_git| {
        let (hub, host) = (hub.inner().clone(), host.clone());
        async move { hub.exists(&host, &dot_git).await }
    })
    .await
    .into_iter()
    .map(|(root, branch)| {
        let id = registry::id_for_host(repo.host.as_deref(), Path::new(&root));
        (id, root, branch)
    })
    .collect();
    let added = registry::edit(|entries| {
        let mut added = 0;
        for (id, root, branch) in found {
            if entries.iter().any(|e| e.id == id) {
                continue;
            }
            let offset = free_offset(entries, &repo.id);
            entries.push(Entry {
                id,
                root,
                pinned: false,
                added: atlas_core::time::utc_rfc3339_now(),
                parent: Some(repo.id.clone()),
                port_offset: offset,
                branch,
                host: repo.host.clone(),
                identity: None,
                project: false,
                order: None,
            });
            added += 1;
        }
        Ok(added)
    })?;
    if added > 0 {
        let _ = app.emit("projects://changed", ());
    }
    Ok(added)
}

/// Size, last commit and git state for the cleanup list.
#[tauri::command]
pub async fn worktree_stats(hub: State<'_, Arc<HostHub>>, id: String) -> Result<Value, String> {
    let e = registry::load()?
        .into_iter()
        .find(|e| e.id == id)
        .ok_or("unknown worktree")?;
    let dir = PathBuf::from(&e.root);
    let du = exec(&hub, &dir, &["du", "-sk", "."], 60_000).await.ok();
    let kb = du.and_then(|o| {
        o.stdout
            .split_whitespace()
            .next()
            .and_then(|n| n.parse::<u64>().ok())
    });
    let dirty = git(
        &hub,
        &dir,
        &["--no-optional-locks", "status", "--porcelain"],
    )
    .await
    .map(|s| !s.trim().is_empty())
    .ok();
    let base = match &e.branch {
        Some(b) => git(&hub, &dir, &["config", &format!("branch.{b}.base")])
            .await
            .ok()
            .map(|s| s.trim().to_string()),
        None => None,
    };
    let (ahead, behind) = match &base {
        Some(b) => git(
            &hub,
            &dir,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("HEAD...{b}"),
            ],
        )
        .await
        .ok()
        .and_then(|s| {
            let mut it = s.split_whitespace().filter_map(|n| n.parse::<u64>().ok());
            Some((it.next()?, it.next()?))
        })
        .map_or((None, None), |(a, b)| (Some(a), Some(b))),
        None => (None, None),
    };
    let last = git(&hub, &dir, &["log", "-1", "--format=%ct"])
        .await
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok());
    Ok(
        json!({"kb": kb, "dirty": dirty, "ahead": ahead, "behind": behind, "base": base, "last_commit": last}),
    )
}

#[cfg(test)]
mod tests {
    use super::checkouts;

    /// An agent's `git worktree add` in a repository with no `atlas.yaml` shows up all the same.
    #[tokio::test]
    async fn an_imported_worktree_needs_no_atlas_yaml() {
        let t = tempfile::tempdir().unwrap();
        let main = t.path().join("repo");
        let wt = t.path().join("wt");
        std::fs::create_dir_all(&main).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&main)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8(out.stdout).unwrap()
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-qm", "one", "--allow-empty"]);
        git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "agent",
            &wt.to_string_lossy(),
        ]);
        let found = checkouts(&git(&["worktree", "list", "--porcelain"]), |p| async move {
            std::path::Path::new(&p).exists()
        })
        .await;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.as_deref(), Some("agent"));
    }
}
