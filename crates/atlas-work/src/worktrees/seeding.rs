//! What makes a new worktree ready: which folders are cloned (and from which checkout `target/` comes), and the
//! install of a project that declares no `setup`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use atlas_core::seed::{self, Report};
use serde_json::{Value, json};

use super::git::{git, run};
use super::repo::Repo;

/// Bun's global store: the entries of `node_modules/.bun` are links into it.
fn linked(dir: &Path) -> bool {
    std::fs::read_dir(dir.join("node_modules/.bun")).is_ok_and(|d| {
        d.flatten()
            .any(|e| e.file_type().is_ok_and(|t| t.is_symlink()))
    })
}

/// A package manager that links from one store per machine installs faster than a clone of `node_modules`.
fn shared_store(root: &Path) -> bool {
    root.join("pnpm-lock.yaml").is_file() || linked(root)
}

/// One frozen install: the folder (`""` is the root) and the manager its lockfile names.
pub(super) struct Install {
    folder: String,
    manager: &'static str,
}

/// Where to install in `wt`: a tracked lockfile of a manager with a shared store, in a folder that has
/// `node_modules` in some other checkout. npm and yarn have no such store here: their `node_modules` is cloned.
pub(super) async fn installs(root: &Path, wt: &Path) -> Result<Vec<Install>, String> {
    let locks = [
        ":(glob)**/bun.lock",
        ":(glob)**/bun.lockb",
        ":(glob)**/pnpm-lock.yaml",
    ];
    let mut args = vec!["ls-files", "-z", "--"];
    args.extend(locks);
    let tracked = git(wt, &args).await?;
    if tracked.is_empty() {
        return Ok(Vec::new());
    }
    let others = others(root, wt).await;
    let mut found: Vec<Install> = Vec::new();
    for lock in tracked.split('\0').filter(|l| !l.is_empty()) {
        let (folder, name) = lock.rsplit_once('/').unwrap_or(("", lock));
        let manager = if name.starts_with("pnpm") {
            "pnpm"
        } else {
            "bun"
        };
        let here = |c: &&PathBuf| c.join(folder).join("node_modules").is_dir();
        let shared =
            manager == "pnpm" || others.iter().any(|c| linked(c) || linked(&c.join(folder)));
        if shared && others.iter().any(|c| here(&c)) && !found.iter().any(|i| i.folder == folder) {
            found.push(Install {
                folder: folder.to_string(),
                manager,
            });
        }
    }
    found.sort_by(|a, b| a.folder.cmp(&b.folder));
    Ok(found)
}

/// Runs them all at once, as `{ok, folders, message}`; a failure leaves the worktree as it is.
pub(super) async fn install(wt: &Path, installs: Vec<Install>, timeout_ms: u64) -> Value {
    let folders: Vec<String> = installs
        .iter()
        .map(|i| if i.folder.is_empty() { "." } else { &i.folder }.to_string())
        .collect();
    let mut running = tokio::task::JoinSet::new();
    for i in installs {
        let dir = wt.join(&i.folder);
        running.spawn(async move {
            let command = format!("{} install --frozen-lockfile", i.manager);
            let argv = [i.manager, "install", "--frozen-lockfile"];
            let why = match run(&dir, &argv, &BTreeMap::new(), timeout_ms).await {
                Ok(o) if o.code == Some(0) => return None,
                Ok(o) => {
                    let output = format!("{}{}", o.stdout, o.stderr);
                    let skip = output.chars().count().saturating_sub(1000);
                    output.chars().skip(skip).collect::<String>()
                }
                // Not on PATH, most of the time.
                Err(e) => e,
            };
            Some(format!(
                "`{command}` failed in {}: {}",
                dir.display(),
                why.trim()
            ))
        });
    }
    let mut failed: Vec<String> = running.join_all().await.into_iter().flatten().collect();
    failed.sort();
    json!({"ok": failed.is_empty(), "folders": folders, "message": failed.join("\n")})
}

/// Every other checkout of the repository, the primary one first (it may have been swept).
async fn others(root: &Path, wt: &Path) -> Vec<PathBuf> {
    let Ok(repo) = Repo::open(root).await else {
        return vec![root.to_path_buf()];
    };
    let wt = atlas_core::paths::canonical(wt).unwrap_or_else(|_| wt.to_path_buf());
    repo.trees
        .into_iter()
        .map(|t| t.path)
        .filter(|p| *p != wt)
        .collect()
}

/// When the debug build in `checkout/target` last changed; `None` when it has none or cargo is writing it.
fn built(checkout: &Path) -> Option<SystemTime> {
    let target = checkout.join("target");
    ["debug", "build/debug"]
        .iter()
        .filter_map(|profile| {
            let profile = target.join(profile);
            let busy = [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"]
                .iter()
                .filter_map(|l| std::fs::File::open(profile.join(l)).ok())
                .any(|f| !atlas_core::sys::try_lock(&f).unwrap_or(false));
            // Units are in `.fingerprint`, or since cargo 1.100 in `build/<package>`.
            let at = [".fingerprint", "build"]
                .iter()
                .filter_map(|d| std::fs::metadata(profile.join(d)).ok()?.modified().ok())
                .max()?;
            (!busy).then_some(at)
        })
        .max()
}

/// The checkout with the most recent finished build: the primary one is often swept.
async fn donor(root: &Path, wt: &Path) -> PathBuf {
    others(root, wt)
        .await
        .into_iter()
        .filter_map(|path| Some((built(&path)?, path)))
        .max()
        .map_or_else(|| root.to_path_buf(), |(_, path)| path)
}

/// `installed`: an install brings the dependencies, so `node_modules` is not cloned.
pub(super) async fn seed(
    root: &Path,
    wt: &Path,
    configured: Option<Vec<String>>,
    installed: bool,
) -> Result<Option<Report>, String> {
    let configured = configured.or_else(|| {
        installed.then(|| {
            let cargo = root.join("Cargo.toml").is_file();
            cargo.then(|| "target".to_string()).into_iter().collect()
        })
    });
    let from = donor(root, wt).await;
    let (root, wt) = (root.to_path_buf(), wt.to_path_buf());
    tokio::task::spawn_blocking(move || {
        let mut plan = seed::plan(&root, &wt, configured.as_deref());
        let target = |rel: &str| rel == "target";
        let wanted = plan.items.iter().any(|i| target(&i.rel))
            || plan.skipped.iter().any(|(rel, _)| target(rel));
        plan.items.retain(|i| !target(&i.rel));
        plan.skipped.retain(|(rel, _)| !target(rel));
        if plan.items.is_empty() && plan.skipped.is_empty() && !wanted {
            return None;
        }
        let mut report = seed::run(&root, &wt, plan);
        if wanted {
            let target = ["target".to_string()];
            let other = seed::run(&from, &wt, seed::plan(&from, &wt, Some(&target)));
            report.seeded.extend(other.seeded);
            report.skipped.extend(other.skipped);
            report.ms += other.ms;
        }
        Some(report)
    })
    .await
    .map_err(|e| e.to_string())
}

/// Whether the root's dependencies come from an install: a declared `setup` over a shared store, or ours.
pub(super) fn brings_modules(root: &Path, declared: bool, installs: &[Install]) -> bool {
    if declared {
        shared_store(root)
    } else {
        installs.iter().any(|i| i.folder.is_empty())
    }
}
