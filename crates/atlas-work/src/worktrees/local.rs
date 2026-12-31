//! hostd's own worktree lifecycle for a checkout on THIS machine (Atlas Mobile, desktop closed):
//! list, create and remove, with the layout, branch naming, `worktree:` hooks and "would this lose work?"
//! rule of the desktop's `worktree_create` / `worktree_auto_remove`, over the same registry file.
//!
//! Every function takes the registry `base` (`~/.atlas`, see `ServeOpts::registry`) so tests run in a
//! sandbox. SSH checkouts are never listed or touched here (the desktop owns those).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use serde_json::{Value, json};

use super::clean;
use super::git::{default_base, git, ref_exists, run, runner};
use super::naming::{free_offset, random_sea_name, repo_folder, room, slug};
use super::registry::{self, Entry};
use atlas_core::progress::Failure;
use atlas_core::worktree_lock::{self, Lock};

/// Longest a phone-triggered `worktree.archive` hook may run.
pub(super) const ARCHIVE_TIMEOUT_MS: u64 = 120_000;

/// `~/.atlas/desktop/settings.json` as the desktop writes it; missing or unreadable = defaults.
pub(super) fn settings(base: &Path) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(base.join("desktop").join("settings.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

pub fn setting(s: &serde_json::Map<String, Value>, key: &str) -> Option<String> {
    s.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|v| !v.is_empty())
}

/// Where new worktrees go (`workspaceDir`, default `~/.atlas/worktrees`).
pub fn workspace_dir(s: &serde_json::Map<String, Value>) -> PathBuf {
    setting(s, "workspaceDir")
        .map(|v| PathBuf::from(atlas_core::util::expand_tilde(&v)))
        .unwrap_or_else(|| atlas_core::paths::atlas_home().join("worktrees"))
}

/// The folder a new worktree of the checkout `root` on this machine goes into: the one rule of hostd (phone) and the
/// desktop (its window and `atlas work new`).
pub fn parent_for(s: &serde_json::Map<String, Value>, root: &Path) -> PathBuf {
    let workspace = workspace_dir(s);
    if setting(s, "nestWorkspaces").as_deref() == Some("false") {
        workspace
    } else {
        repo_folder(&workspace, root)
    }
}

/// Creates `parent` and refuses when its volume has no room for a checkout.
pub fn prepare_parent(parent: &Path) -> Result<(), String> {
    std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let free = atlas_core::sys::disk_space(parent).map(|(free, _)| free);
    room(parent, free)
}

fn load_local(base: &Path) -> Result<Vec<Entry>, String> {
    Ok(registry::load_at(&registry::path_in(base))?
        .into_iter()
        .filter(|e| e.host.is_none())
        .collect())
}

/// The main checkout `id` belongs to (`id` itself for a repo, its parent for a worktree).
fn repo_of(all: &[Entry], id: &str) -> Result<Entry, String> {
    let e = all
        .iter()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("unknown project {id}"))?;
    match &e.parent {
        Some(p) => all
            .iter()
            .find(|x| &x.id == p)
            .cloned()
            .ok_or_else(|| "parent missing".to_string()),
        None => Ok(e.clone()),
    }
}

/// A worktree's directory, by registry id (a repo's own id gives its main checkout). Never a path
/// from the caller: the phone can only name what the registry knows, on this machine.
pub fn dir_of(base: &Path, id: &str) -> Result<PathBuf, String> {
    load_local(base)?
        .into_iter()
        .find(|e| e.id == id)
        .map(|e| PathBuf::from(e.root))
        .ok_or_else(|| format!("unknown worktree {id}"))
}

async fn row(e: &Entry, main: bool) -> Value {
    let dir = Path::new(&e.root);
    let exists = dir.is_dir();
    let (mut branch, mut dirty) = (e.branch.clone(), false);
    if exists {
        if let Ok(b) = git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).await {
            branch = Some(b.trim().to_string()).filter(|b| !b.is_empty());
        }
        dirty = git(dir, &["--no-optional-locks", "status", "--porcelain"])
            .await
            .is_ok_and(|s| !s.trim().is_empty());
    }
    json!({
        "id": e.id,
        "path": e.root,
        "name": dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        "branch": branch,
        "main": main,
        "dirty": dirty,
        "exists": exists,
        "portOffset": e.port_offset,
    })
}

/// The repo of `project` (a repo or worktree id) and its linked worktrees, main checkout first,
/// git state read live.
pub async fn list(base: &Path, project: &str) -> Result<Value, String> {
    let all = load_local(base)?;
    let repo = repo_of(&all, project)?;
    let mut rows = vec![row(&repo, true).await];
    for e in all
        .iter()
        .filter(|e| e.parent.as_deref() == Some(repo.id.as_str()))
    {
        rows.push(row(e, false).await);
    }
    Ok(json!({"repoId": repo.id, "worktrees": rows}))
}

/// Everything `worktree_create` accepts. Both fields are free text from a phone: `name` is slugged and
/// `base` must name an existing ref, so neither can carry an option or a path.
#[derive(Default)]
pub struct CreateReq {
    pub name: Option<String>,
    pub base: Option<String>,
}

/// `branchPrefix` setting: the git user name (default), a custom slug or none.
pub(super) async fn branch_prefix(
    s: &serde_json::Map<String, Value>,
    repo: &Path,
) -> Option<String> {
    match setting(s, "branchPrefix")
        .as_deref()
        .unwrap_or("git-username")
    {
        "none" => None,
        "custom" => setting(s, "branchPrefixCustom")
            .map(|v| slug(&v))
            .filter(|v| !v.is_empty()),
        _ => git(repo, &["config", "user.name"])
            .await
            .ok()
            .map(|n| slug(n.trim()))
            .filter(|v| !v.is_empty()),
    }
}

/// The `base` ref, validated: a plain ref name that resolves to a commit here.
pub(super) async fn resolve_base(repo: &Path, base: Option<String>) -> Result<String, String> {
    let Some(b) = base.map(|b| b.trim().to_string()).filter(|b| !b.is_empty()) else {
        return Ok(default_base(repo).await);
    };
    if b.starts_with('-') || b.contains(char::is_whitespace) || b.contains("..") {
        return Err(format!("{b:?} is not a branch name"));
    }
    git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{b}^{{commit}}"),
        ],
    )
    .await
    .map_err(|_| format!("unknown base {b}"))?;
    Ok(b)
}

/// `worktree.shared`: a gitignored directory of the main checkout is linked, a file copied; nothing
/// happens when the source is missing or the target exists.
pub(super) fn share(root: &Path, wt: &Path, rel: &str) -> Result<(), String> {
    if rel.contains("..") || Path::new(rel).is_absolute() {
        return Err(format!(
            "worktree.shared: {rel} must be relative to the repo"
        ));
    }
    let (src, dst) = (root.join(rel), wt.join(rel));
    if src.symlink_metadata().is_err() || dst.symlink_metadata().is_ok() {
        return Ok(());
    }
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{rel}: {e}"))?;
    }
    if src.is_dir() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(&src, &dst).map_err(|e| format!("{rel}: {e}"))?;
        #[cfg(windows)]
        std::os::windows::fs::symlink_dir(&src, &dst).map_err(|e| format!("{rel}: {e}"))?;
    } else {
        std::fs::copy(&src, &dst).map_err(|e| format!("{rel}: {e}"))?;
    }
    Ok(())
}

/// The env of `worktree.setup` / `archive`, as the desktop sets it.
pub fn hook_env(root: &Path, wt: &Path, name: &str, offset: u16) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "ATLAS_ROOT_PATH".to_string(),
            root.to_string_lossy().into_owned(),
        ),
        (
            "ATLAS_WORKTREE_PATH".to_string(),
            wt.to_string_lossy().into_owned(),
        ),
        ("ATLAS_WORKSPACE_NAME".to_string(), name.to_string()),
        ("ATLAS_PORT_OFFSET".to_string(), offset.to_string()),
    ])
}

/// The `worktree:` block of `root`'s `atlas.yaml` (all empty when absent or invalid, as for the desktop).
pub(super) struct Hooks {
    setup: Option<String>,
    pub(super) archive: Option<String>,
    pub(super) shared: Vec<String>,
    seed: Option<Vec<String>>,
    setup_timeout: u64,
}

pub(super) async fn worktree_config(root: &Path) -> Hooks {
    let r = root.to_path_buf();
    let w = tokio::task::spawn_blocking(move || atlas_config::load(&r))
        .await
        .ok()
        .and_then(Result::ok)
        .and_then(|c| c.worktree);
    match w {
        Some(w) => Hooks {
            setup: w.setup,
            archive: w.archive,
            shared: w.shared,
            seed: w.seed,
            setup_timeout: w.setup_timeout,
        },
        None => Hooks {
            setup: None,
            archive: None,
            shared: Vec::new(),
            seed: None,
            setup_timeout: 600,
        },
    }
}

const FRESH_SECS: u64 = 300;

/// What the CLI says beyond [`CreateReq`]; a phone leaves all of it to the defaults.
#[derive(Default)]
pub struct CreateOpts {
    /// Use exactly this branch (the folder still gets the `-2` suffix when taken).
    pub branch: Option<String>,
    /// Lock reason; `None` = Atlas's own (`owner=app:atlas <name>`).
    pub lock: Option<String>,
    /// Leave `worktree.setup` out.
    pub no_setup: bool,
}

/// Create a worktree of `project` on this machine. The same steps as the desktop's `worktree_create`
/// (fetch, `git worktree add` with the base recorded, `shared` links, copy-on-write `seed`, registry
/// entry with the next free port offset) and then `worktree.setup`, which the desktop runs in a tab: here
/// it runs headless and its outcome is `setup: {ok, code, output}`. A failing setup never undoes the checkout.
pub async fn create(base: &Path, project: &str, req: CreateReq) -> Result<Value, String> {
    create_with(base, project, req, CreateOpts::default()).await
}

pub async fn create_with(
    base: &Path,
    project: &str,
    req: CreateReq,
    opts: CreateOpts,
) -> Result<Value, String> {
    let all = load_local(base)?;
    let repo = repo_of(&all, project)?;
    let root = PathBuf::from(&repo.root);
    let s = settings(base);

    let mut name = slug(req.name.as_deref().unwrap_or_default().trim());
    if name.is_empty() {
        name = random_sea_name();
    }
    let base_ref = resolve_base(&root, req.base).await?;
    let prefix = match opts.branch {
        Some(_) => None,
        None => branch_prefix(&s, &root).await,
    };
    let branch_for = |n: &str| match &prefix {
        Some(p) => format!("{p}/{n}"),
        None => n.to_string(),
    };

    let ws_dir = workspace_dir(&s);
    let parent_dir = parent_for(&s, &root);
    // A taken directory means the same name was used before, so its branch is taken too (git refuses two
    // worktrees on one branch): the suffix goes on both, and the phone's second tap gets a fresh checkout.
    let stem = name;
    let mut name = stem.clone();
    let mut dir = parent_dir.join(&name);
    let mut k = 2;
    while dir.exists() {
        name = format!("{stem}-{k}");
        dir = parent_dir.join(&name);
        k += 1;
    }
    let branch = opts.branch.unwrap_or_else(|| branch_for(&name));
    prepare_parent(&parent_dir)?;
    atlas_core::hygiene::mark_never_index(&parent_dir);
    atlas_core::hygiene::mark_never_index(&ws_dir);
    let dir_s = dir.to_string_lossy().into_owned();

    // The network is most of what creating takes: a base fetched minutes ago is new enough.
    if super::git::fetch_age(&root)
        .await
        .is_none_or(|secs| secs >= FRESH_SECS)
    {
        let _ = git(&root, &["fetch", "origin", "--prune"]).await;
    }
    let remote = format!("origin/{branch}");
    let from = if ref_exists(&root, &format!("refs/heads/{branch}")).await {
        clean::AddFrom::Branch
    } else if ref_exists(&root, &format!("refs/remotes/{remote}")).await {
        clean::AddFrom::Remote(&remote)
    } else {
        clean::AddFrom::Base(&base_ref)
    };
    // Locked at birth: `git worktree remove --force` by anybody else is refused.
    let lock = opts
        .lock
        .unwrap_or_else(|| atlas_core::worktree_lock::reason_for_app(&name));
    clean::add(&runner(root.clone()), &lock, &dir_s, &branch, from).await?;
    let _ = git(
        &dir,
        &[
            "config",
            "--local",
            &format!("branch.{branch}.base"),
            &base_ref,
        ],
    )
    .await;
    if git(&dir, &["config", "--get", "push.autoSetupRemote"])
        .await
        .is_err()
    {
        let _ = git(&dir, &["config", "--local", "push.autoSetupRemote", "true"]).await;
    }

    let done = prepare(base, &repo, &dir, &branch, &name, !opts.no_setup).await?;
    Ok(json!({
        "worktree": {"id": done.entry.id, "path": done.entry.root, "branch": branch, "base": base_ref,
                     "portOffset": done.entry.port_offset, "repoId": repo.id, "name": name},
        "setup": done.setup,
        "seed": done.seed,
    }))
}

/// Written in the worktree's git dir once every step ran and setup succeeded: a later `wt new` has nothing to redo.
pub(super) const READY: &str = "atlas-ready";

pub(super) struct Prepared {
    pub(super) entry: Entry,
    pub(super) setup: Value,
    pub(super) seed: Option<atlas_core::seed::Report>,
}

/// Everything after `git worktree add`; each step skips what is already there, so it finishes an interrupted run too.
pub(super) async fn prepare(
    base: &Path,
    repo: &Entry,
    dir: &Path,
    branch: &str,
    name: &str,
    setup: bool,
) -> Result<Prepared, String> {
    let root = PathBuf::from(&repo.root);
    let wcfg = worktree_config(&root).await;
    for rel in &wcfg.shared {
        share(&root, dir, rel)?;
    }
    // A project that declares `setup` keeps exactly its own.
    let installs = match wcfg.setup {
        Some(_) => Vec::new(),
        None => super::seeding::installs(&root, dir).await?,
    };
    let installed = super::seeding::brings_modules(&root, wcfg.setup.is_some(), &installs);
    let seed = super::seeding::seed(&root, dir, wcfg.seed.clone(), installed).await?;

    let real = dir.canonicalize().unwrap_or(dir.to_path_buf());
    // Offset and insert under one lock (shared with the desktop): two worktrees created at once used to
    // read the same free offset and start stacks on the same ports.
    let entry = registry::edit_at(&registry::path_in(base), |entries| {
        let id = registry::id_for_host(None, &real);
        // A record of this folder keeps its ports; the branch is what is there now.
        let known = entries.iter().find(|e| e.id == id).map(|e| e.port_offset);
        entries.retain(|e| e.id != id);
        let entry = Entry {
            id,
            root: real.to_string_lossy().into_owned(),
            pinned: false,
            added: atlas_core::time::utc_rfc3339_now(),
            parent: Some(repo.id.clone()),
            port_offset: known.unwrap_or_else(|| free_offset(entries, &repo.id)),
            branch: Some(branch.to_string()),
            host: None,
            identity: None,
            project: false,
            order: None,
        };
        entries.push(entry.clone());
        Ok(entry)
    })?;

    let outcome = match &wcfg.setup {
        Some(cmd) if setup => {
            let argv = atlas_core::sys::shell_argv(cmd);
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let o = run(
                &real,
                &refs,
                &hook_env(&root, &real, name, entry.port_offset),
                wcfg.setup_timeout.saturating_mul(1000),
            )
            .await?;
            let output = format!("{}{}", o.stdout, o.stderr);
            let skip = output.chars().count().saturating_sub(4000);
            json!({"ok": o.code == Some(0), "code": o.code, "output": output.chars().skip(skip).collect::<String>()})
        }
        None if !installs.is_empty() => {
            let timeout = wcfg.setup_timeout.saturating_mul(1000);
            super::seeding::install(&real, installs, timeout).await
        }
        _ => Value::Null,
    };
    if outcome["ok"] != false
        && let Ok(git_dir) = git(&real, &["rev-parse", "--absolute-git-dir"]).await
    {
        let _ = std::fs::write(Path::new(git_dir.trim()).join(READY), "");
    }
    Ok(Prepared {
        entry,
        setup: outcome,
        seed,
    })
}

/// Ends the `atlas dev` of a worktree.
pub type Stop<'a> = &'a (dyn Fn(PathBuf) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync);

/// Remove worktree `id` only when nothing would be lost: the desktop's auto clean-up rule
/// ([`clean::keep_reason`]: dirty, secrets, unpushed), never `--force`, branch kept so it can be
/// restored. Answers `{kept: reason}` or `{removed: true, branch}`; a phone cannot force.
///
/// Atlas's own lock (`owner=app:atlas`) is released for the removal; a worktree locked by anyone else (an agent
/// session, a person) is refused with the coded failure `worktree.locked`, before its archive hook or stack are
/// touched. A worktree made before Atlas locked its trees has no lock and is removed as always.
///
/// `stop` ends the `atlas dev` of the worktree, which this crate does not know how to do.
pub async fn remove(base: &Path, id: &str, stop: Stop<'_>) -> Result<Value, Failure> {
    let all = load_local(base)?;
    let e = all
        .iter()
        .find(|e| e.id == id)
        .cloned()
        .ok_or("unknown worktree")?;
    let parent = e
        .parent
        .clone()
        .ok_or("the main checkout cannot be deleted")?;
    let root = PathBuf::from(
        &all.iter()
            .find(|x| x.id == parent)
            .ok_or("parent missing")?
            .root,
    );
    let wt = PathBuf::from(&e.root);
    let wt_s = wt.to_string_lossy().into_owned();
    let (in_wt, in_root) = (runner(wt.clone()), runner(root.clone()));
    if wt.is_dir() {
        if let Lock::Other(reason) = clean::lock_of(&in_wt).await? {
            return Err(Failure::Coded(worktree_lock::locked(&wt_s, &reason)));
        }
        if let Some(why) = clean::keep_reason(&in_wt, None).await? {
            return Ok(json!({"kept": why}));
        }
        // This worktree's stack stops first, as the desktop does, so nothing keeps its files open.
        stop(wt.clone()).await;
        if let Some(cmd) = worktree_config(&root).await.archive {
            let name = wt
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let argv = atlas_core::sys::shell_argv(&cmd);
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            let _ = run(
                &wt,
                &refs,
                &hook_env(&root, &wt, &name, e.port_offset),
                ARCHIVE_TIMEOUT_MS,
            )
            .await;
        }
        // `git worktree remove` deletes ignored files silently; what no command makes again is moved aside first.
        let kept = super::journal::keep_ignored(base, &root, &wt).await?;
        let removed = clean::remove(&in_wt, &in_root, &wt_s, false).await;
        if let Err(r) = removed {
            if let Some(kept) = kept {
                kept.undo();
            }
            return Err(match r {
                clean::Refused::Locked(c) => Failure::Coded(c),
                clean::Refused::Git(e) => Failure::Text(e),
            });
        }
        if let Some(kept) = kept {
            kept.commit()?;
        }
    } else {
        clean::prune_missing(&in_root, &wt_s).await?;
    }
    registry::edit_at(&registry::path_in(base), |all| {
        all.retain(|x| x.id != e.id);
        Ok(())
    })?;
    Ok(json!({"removed": true, "branch": e.branch}))
}

#[cfg(all(test, unix))]
mod tests;
