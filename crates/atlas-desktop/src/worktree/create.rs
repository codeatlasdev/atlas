//! Creating a worktree: settings lookup (workspace dir, branch prefix), the progress
//! reporting `worktree_create` streams to the frontend, and the shared-path linking.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, State};

use super::exec::{default_base, exec, exec_on, git, git_on, ref_exists};
use crate::git_branch::hostd_runner;
use crate::host::HostHub;
use crate::registry::{self, Entry};
use atlas_work::worktrees::naming::{free_offset, random_sea_name, slug};
use atlas_work::worktrees::{clean, local};

fn setting(key: &str) -> Option<String> {
    local::setting(&crate::shell_env::load_settings().extra, key)
}

async fn branch_prefix(hub: &HostHub, repo: &Path) -> Option<String> {
    match setting("branchPrefix").as_deref().unwrap_or("git-username") {
        "none" => None,
        "custom" => setting("branchPrefixCustom")
            .map(|s| slug(&s))
            .filter(|s| !s.is_empty()),
        _ => git(hub, repo, &["config", "user.name"])
            .await
            .ok()
            .map(|n| slug(n.trim()))
            .filter(|s| !s.is_empty()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateArgs {
    pub repo_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default = "yes")]
    pub run_setup: bool,
    /// GitHub PR number: check out its head branch.
    #[serde(default)]
    pub pr: Option<u64>,
}

fn yes() -> bool {
    true
}

#[tauri::command]
pub fn worktree_create(
    app: AppHandle,
    hub: State<'_, Arc<HostHub>>,
    args: CreateArgs,
) -> Result<Value, String> {
    let id = atlas_host::paths::new_id();
    let (app2, hub, cid) = (app.clone(), hub.inner().clone(), id.clone());
    tauri::async_runtime::spawn(async move {
        let progress = |step: &str, message: &str| {
            let _ = app2.emit(
                "worktree://progress",
                json!({"creation_id": cid, "step": step, "message": message}),
            );
        };
        match create(&app2, &hub, args, &progress).await {
            Ok(done) => {
                let mut v = done;
                v["creation_id"] = json!(cid);
                v["step"] = json!("done");
                let _ = app2.emit("worktree://progress", v);
            }
            Err(e) => progress("error", &e),
        }
    });
    Ok(json!({"creation_id": id}))
}

/// Shared by the UI command and the control socket (`worktree_create`).
pub(super) async fn create<R: tauri::Runtime>(
    app: &AppHandle<R>,
    hub: &Arc<HostHub>,
    args: CreateArgs,
    progress: &(dyn Fn(&str, &str) + Send + Sync),
) -> Result<Value, String> {
    let entries = registry::load()?;
    let repo = entries
        .iter()
        .find(|e| e.id == args.repo_id)
        .cloned()
        .ok_or_else(|| format!("unknown project {}", args.repo_id))?;
    let repo = match &repo.parent {
        Some(p) => entries
            .iter()
            .find(|e| &e.id == p)
            .cloned()
            .ok_or("parent missing")?,
        None => repo,
    };
    let root = PathBuf::from(&repo.root);
    let host = repo.host().to_string();
    let mut existing_branch: Option<String> = None;
    let mut name = args.name.trim().to_string();
    if let Some(n) = args.pr {
        let o = exec(
            hub,
            &root,
            &[
                "gh",
                "pr",
                "view",
                &n.to_string(),
                "--json",
                "headRefName,title",
            ],
            30_000,
        )
        .await?;
        if o.code != Some(0) {
            return Err(format!("gh pr view {n}: {}", o.stderr.trim()));
        }
        let v: Value = serde_json::from_str(&o.stdout).map_err(|e| e.to_string())?;
        existing_branch = v["headRefName"].as_str().map(str::to_string);
        if name.is_empty() {
            name = existing_branch.clone().unwrap_or_default();
        }
    }
    let mut s = slug(&name);
    if s.is_empty() {
        s = random_sea_name();
    }
    let branch = match (
        args.branch.filter(|b| !b.trim().is_empty()),
        existing_branch,
    ) {
        (Some(b), _) | (None, Some(b)) => b,
        (None, None) => match branch_prefix(hub, &root).await {
            Some(p) => format!("{p}/{s}"),
            None => s.clone(),
        },
    };
    // An SSH host's folders cannot be asked who they belong to: there the repository's name decides alone.
    let (ws_root, parent_dir) = if repo.is_remote() {
        let ws = PathBuf::from(hub.home(&host).await?).join(".atlas/worktrees");
        let parent = if setting("nestWorkspaces").as_deref() == Some("false") {
            ws.clone()
        } else {
            ws.join(root.file_name().unwrap_or_default())
        };
        (ws, parent)
    } else {
        let settings = crate::shell_env::load_settings().extra;
        (
            local::workspace_dir(&settings),
            local::parent_for(&settings, &root),
        )
    };
    let mut dir = parent_dir.join(&s);
    let mut k = 2;
    while hub.exists(&host, &dir.to_string_lossy()).await {
        dir = parent_dir.join(format!("{s}-{k}"));
        k += 1;
    }
    hub.mkdir(&host, &parent_dir.to_string_lossy()).await?;
    if !repo.is_remote() {
        local::prepare_parent(&parent_dir)?;
        // Every checkout below is rebuilt constantly (`target/`, `node_modules`): keep Spotlight
        // out of the worktree root and of this repo's folder (a freeze indexed several at once).
        atlas_core::hygiene::mark_never_index(&parent_dir);
        atlas_core::hygiene::mark_never_index(&ws_root);
    }
    let dir_s = dir.to_string_lossy().into_owned();

    progress("fetch", "git fetch origin");
    let _ = git(hub, &root, &["fetch", "origin", "--prune"]).await;
    let base = match args.base.filter(|b| !b.trim().is_empty()) {
        Some(b) => b,
        None => default_base(hub, &root).await,
    };

    progress("add", &format!("git worktree add {dir_s}"));
    let remote = format!("origin/{branch}");
    let from = if ref_exists(hub, &root, &format!("refs/heads/{branch}")).await {
        clean::AddFrom::Branch
    } else if ref_exists(hub, &root, &format!("refs/remotes/{remote}")).await {
        clean::AddFrom::Remote(&remote)
    } else {
        clean::AddFrom::Base(&base)
    };
    // Locked at birth by Atlas (`owner=app:atlas`): a `git worktree remove --force` of anybody else is refused.
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    clean::add(
        &hostd_runner(hub.clone(), root.clone()),
        &atlas_core::worktree_lock::reason_for_app(&name),
        &dir_s,
        &branch,
        from,
    )
    .await?;
    let _ = git_on(
        hub,
        &host,
        &dir,
        &["config", "--local", &format!("branch.{branch}.base"), &base],
    )
    .await;
    if git_on(
        hub,
        &host,
        &dir,
        &["config", "--get", "push.autoSetupRemote"],
    )
    .await
    .is_err()
    {
        let _ = git_on(
            hub,
            &host,
            &dir,
            &["config", "--local", "push.autoSetupRemote", "true"],
        )
        .await;
    }

    let cfg = hub.load_config(&host, &repo.root, 0).await.ok();
    let wcfg = cfg
        .as_ref()
        .and_then(|c| c.worktree.clone())
        .unwrap_or_default();
    if !wcfg.shared.is_empty() {
        progress("shared", &wcfg.shared.join(", "));
        for rel in &wcfg.shared {
            share(hub, &host, &root, &dir, rel).await?;
        }
    }

    // Warm the new checkout with the main checkout's heavy dirs (copy-on-write) before `setup`
    // runs, so the install/build only does the difference. Local checkouts only: a clone is a
    // local file-system call, and an SSH host's volume is not ours to probe.
    let seed = if host == crate::host::LOCAL {
        let (r, d, configured) = (root.clone(), dir.clone(), wcfg.seed.clone());
        let report = tauri::async_runtime::spawn_blocking(move || {
            let plan = atlas_core::seed::plan(&r, &d, configured.as_deref());
            if plan.items.is_empty() && plan.skipped.is_empty() {
                return None;
            }
            Some(atlas_core::seed::run(&r, &d, plan))
        })
        .await
        .map_err(|e| e.to_string())?;
        if let Some(rep) = &report {
            let msg = seed_message(rep);
            if !rep.seeded.is_empty() || msg != NOTHING {
                progress("seed", &msg);
            }
        }
        report
    } else {
        None
    };

    let real = exec_on(hub, &host, &dir, &["realpath", &dir_s], 10_000)
        .await
        .ok()
        .filter(|o| o.code == Some(0))
        .map(|o| PathBuf::from(o.stdout.trim()))
        .unwrap_or(dir.clone());
    // Offset and insert under one lock: two worktrees created at once used to read the same free offset and
    // start stacks on the same ports.
    let entry = registry::edit(|entries| {
        let entry = Entry {
            id: registry::id_for_host(repo.host.as_deref(), &real),
            root: real.to_string_lossy().into_owned(),
            pinned: false,
            added: atlas_core::time::utc_rfc3339_now(),
            parent: Some(repo.id.clone()),
            port_offset: free_offset(entries, &repo.id),
            branch: Some(branch.clone()),
            host: repo.host.clone(),
            identity: None,
            project: false,
            order: None,
        };
        entries.retain(|e| e.id != entry.id);
        entries.push(entry.clone());
        Ok(entry)
    })?;
    let offset = entry.port_offset;
    let _ = app.emit("projects://changed", ());

    let setup = match cfg.as_ref().filter(|_| args.run_setup) {
        Some(c) => {
            let store = super::setup_payload::store_vars(&host, c, &root);
            super::setup_payload::build(&host, c, &root, &real, &s, offset, &store)?
        }
        None => None,
    };
    Ok(json!({
        "worktree": {"id": entry.id, "path": entry.root, "branch": branch, "base": base,
                     "portOffset": offset, "repoId": repo.id, "name": s, "linkedPr": args.pr},
        "setup": setup,
        "seed": seed,
    }))
}

/// Windows, local checkout: what the POSIX `share` script does, natively. A directory is linked
/// (a symlink when Developer Mode allows one, else a junction, which needs no rights); a file is
/// copied; nothing happens when the source is missing or the target exists.
#[cfg(windows)]
fn share_local(src: &Path, dst: &Path) -> std::io::Result<()> {
    use atlas_core::sys::CommandExt as _;
    use std::os::windows::process::CommandExt as _;
    if !src.exists() || dst.symlink_metadata().is_ok() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if !src.is_dir() {
        return std::fs::copy(src, dst).map(|_| ());
    }
    if std::os::windows::fs::symlink_dir(src, dst).is_ok() {
        return Ok(());
    }
    let win = |p: &Path| p.to_string_lossy().replace('/', "\\");
    let st = std::process::Command::new("cmd.exe")
        .raw_arg(format!("/d /c mklink /J \"{}\" \"{}\"", win(dst), win(src)))
        .no_window()
        .stdout(std::process::Stdio::null())
        .status()?;
    if st.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("mklink /J failed"))
    }
}

pub(super) fn hook_env(root: &Path, wt: &Path, name: &str, offset: u16) -> Value {
    json!(atlas_work::worktrees::local::hook_env(
        root, wt, name, offset
    ))
}

const NOTHING: &str = "nothing to seed";

/// One line for the progress step: what was cloned and how long it took, and what was left out.
fn seed_message(rep: &atlas_core::seed::Report) -> String {
    use atlas_core::seed::Skip;
    let mut parts = Vec::new();
    if !rep.seeded.is_empty() {
        parts.push(format!("cloned {} in {} ms", rep.seeded.join(", "), rep.ms));
    }
    let unsupported: Vec<&str> = rep
        .skipped
        .iter()
        .filter(|(_, s)| *s == Skip::Unsupported)
        .map(|(r, _)| r.as_str())
        .collect();
    if !unsupported.is_empty() {
        parts.push(format!(
            "skipped {} (this file system cannot clone)",
            unsupported.join(", ")
        ));
    }
    for (rel, s) in &rep.skipped {
        match s {
            Skip::Failed(e) => parts.push(format!("{rel}: {e}")),
            Skip::NotRelocatable => parts.push(format!(
                "{rel} not seeded (a Python virtualenv is not relocatable: recreate it)"
            )),
            Skip::UnknownLayout => parts.push(format!(
                "{rel} not seeded (Atlas does not recognise this Cargo build layout)"
            )),
            _ => {}
        }
    }
    if parts.is_empty() {
        NOTHING.into()
    } else {
        parts.join("; ")
    }
}

/// Link a gitignored dir (symlink) or copy a file from the main checkout, on its host.
async fn share(hub: &HostHub, host: &str, root: &Path, wt: &Path, rel: &str) -> Result<(), String> {
    if rel.contains("..") || Path::new(rel).is_absolute() {
        return Err(format!(
            "worktree.shared: {rel} must be relative to the repo"
        ));
    }
    let (src, dst) = (root.join(rel), wt.join(rel));
    #[cfg(windows)]
    if host == crate::host::LOCAL {
        return share_local(&src, &dst).map_err(|e| format!("{rel}: {e}"));
    }
    // Positional args keep paths out of the shell string.
    let script = r#"[ -e "$1" ] || exit 0; [ -e "$2" ] && exit 0; mkdir -p "$(dirname "$2")"; if [ -d "$1" ]; then ln -s "$1" "$2"; else cp "$1" "$2"; fi"#;
    let (s, d) = (src.to_string_lossy(), dst.to_string_lossy());
    let o = exec_on(
        hub,
        host,
        wt,
        &["sh", "-c", script, "share", &s, &d],
        60_000,
    )
    .await?;
    if o.code == Some(0) {
        Ok(())
    } else {
        Err(format!("{rel}: {}", o.stderr.trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::seed::{Report, Skip};

    #[test]
    fn the_seed_message_names_clones_timing_unsupported_dirs_and_failures() {
        let rep = Report {
            seeded: vec!["node_modules".into()],
            skipped: vec![
                ("target".into(), Skip::Unsupported),
                (".venv".into(), Skip::Failed("denied".into())),
                ("venv".into(), Skip::NotRelocatable),
                ("dist".into(), Skip::Missing),
            ],
            ms: 42,
        };
        assert_eq!(
            seed_message(&rep),
            "cloned node_modules in 42 ms; skipped target (this file system cannot clone); .venv: denied; venv not seeded (a Python virtualenv is not relocatable: recreate it)"
        );
        // Missing or existing dirs are normal, not news.
        let quiet = Report {
            skipped: vec![("target".into(), Skip::Missing), ("x".into(), Skip::Exists)],
            ..Report::default()
        };
        assert_eq!(seed_message(&quiet), NOTHING);
    }
}
