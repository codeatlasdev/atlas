//! The project registry commands: list, add, remove, pin, identity, relink and discovery.

use atlas_core::sys::CommandExt as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use atlas_tui::status;
use atlas_work::worktrees::naming::free_offset;
use atlas_work::worktrees::tidy;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager as _, State};

use super::discover::{self, Event, Found, ScanOpts};
use super::{notify_changed, root_of, update_entry};
use crate::host::HostHub;
use crate::live::LiveHub;
use crate::registry::{self, Entry};
use crate::worktree::exec_on;

#[derive(Serialize)]
pub struct ProjectView {
    id: String,
    root: String,
    name: String,
    pinned: bool,
    /// Its place in the person's own order; none until they moved a project.
    order: Option<u32>,
    running: bool,
    mode: Option<String>,
    services_total: usize,
    services_healthy: usize,
    error: Option<String>,
    profiles: Vec<String>,
    parent: Option<String>,
    port_offset: u16,
    branch: Option<String>,
    /// `ssh:<alias>` for SSH checkouts.
    host: Option<String>,
    /// User-chosen icon and color (`None` = automatic).
    identity: Option<registry::Identity>,
    /// The checkout is gone from this machine (`None` = present, or a remote project).
    missing: Option<Missing>,
    /// Where the config comes from: the folder's `atlas.yaml`, or what Atlas detected in memory (nothing on disk).
    config_source: ConfigSourceView,
    /// Project or plain folder; a folder gets no services, no `atlas.yaml` prompt and no Changes or PR.
    kind: KindView,
    /// `origin` URL last seen while the project existed (only reported when it is missing).
    last_remote: Option<String>,
    /// The id of the computer the checkout is on; `None` for an SSH host, and until this computer's own is known.
    computer: Option<String>,
    /// The repository's one name (`atlas_core::repo::key`): what says this project and a crewmate's are the same.
    /// `origin`'s, else the first other remote's; none for a folder, an SSH checkout or a repository with no remote.
    key: Option<String>,
    /// The keys of every remote, `key` first: a fork's clone works on its upstream too.
    keys: Vec<String>,
}

/// Why a local project cannot be opened. A folder without `atlas.yaml` is not missing: its stack is detected.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// The folder itself no longer exists (deleted or moved).
    Root,
    /// It cannot be read now (unmounted volume, permissions): nothing says it is gone.
    Unreadable,
}

/// `ProjectView.config_source`: `file` (an `atlas.yaml` is on disk), `detected` (in memory; offer "Save as
/// atlas.yaml") or `none` (a plain folder: there is no config to talk about).
#[derive(Serialize, Debug, PartialEq, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSourceView {
    #[default]
    File,
    Detected,
    None,
}

/// `ProjectView.kind`: a `project` (git checkout, `atlas.yaml`, a recognised manifest, a linked worktree, an SSH
/// checkout, or a folder the user promoted with "Use as project") or a plain `folder` (`~/Downloads`), which opens as an
/// explorer and an editor only.
#[derive(Serialize, Debug, PartialEq, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum KindView {
    #[default]
    Project,
    Folder,
}

/// Plain folder or project, from the entry and the folder's own markers (never an ancestor's: `register` already
/// resolved the root). Remote entries and linked worktrees are projects without looking at a disk.
fn kind_of(e: &Entry) -> KindView {
    if e.is_remote()
        || e.parent.is_some()
        || e.project
        || atlas_core::project_root::is_project_root(Path::new(&e.root))
    {
        KindView::Project
    } else {
        KindView::Folder
    }
}

/// Cheap stat check; never reads the config or touches a remote path.
fn missing_of(e: &Entry) -> Option<Missing> {
    if e.is_remote() {
        return None;
    }
    match tidy::folder(Path::new(&e.root), &[]) {
        tidy::Folder::Present { .. } => None,
        tidy::Folder::Gone => Some(Missing::Root),
        tidy::Folder::Unreadable(_) => Some(Missing::Unreadable),
    }
}

/// The part of a `ProjectView` that comes from reading the checkout (config + live runner).
#[derive(Default)]
struct Detail {
    name: Option<String>,
    error: Option<String>,
    profiles: Vec<String>,
    mode: Option<String>,
    running: bool,
    services_total: usize,
    services_healthy: usize,
    config_source: ConfigSourceView,
    kind: KindView,
}

/// Config of a local checkout: the file's (validation errors reported, not fatal) or, with no `atlas.yaml`, the one
/// Atlas detects in memory.
fn read_config(
    root: &Path,
) -> (
    Option<atlas_config::ProjectConfig>,
    Option<String>,
    ConfigSourceView,
) {
    if root.join("atlas.yaml").is_file() {
        return match atlas_config::load_checked(root) {
            Ok((cfg, errs)) => (
                Some(cfg),
                (!errs.is_empty()).then(|| atlas_config::render_errors(&errs, "atlas.yaml")),
                ConfigSourceView::File,
            ),
            Err(err) => (None, Some(format!("{err:#}")), ConfigSourceView::File),
        };
    }
    match atlas_config::load_or_detect(root) {
        Ok((cfg, _)) => (Some(cfg), None, ConfigSourceView::Detected),
        Err(err) => (None, Some(format!("{err:#}")), ConfigSourceView::Detected),
    }
}

fn read_local(e: &Entry) -> Detail {
    let root = Path::new(&e.root);
    if kind_of(e) == KindView::Folder {
        // A plain folder has no stack: no config is read or detected, and nothing can run.
        return Detail {
            kind: KindView::Folder,
            config_source: ConfigSourceView::None,
            ..Detail::default()
        };
    }
    let (cfg, error, config_source) = read_config(root);
    let name = cfg.as_ref().map(|c| c.name.clone());
    let total = cfg.as_ref().map_or(0, |c| c.services.len());
    let profiles = cfg
        .as_ref()
        .map(|c| c.profiles.keys().cloned().collect())
        .unwrap_or_default();
    let snap = status::live_snapshot(root).ok();
    Detail {
        name,
        error,
        profiles,
        mode: snap.as_ref().map(|s| s.mode.clone()),
        running: snap.is_some(),
        services_total: snap.as_ref().map_or(total, |s| s.services.len()),
        services_healthy: snap.as_ref().map_or(0, |s| {
            s.services.iter().filter(|r| r.state == "running").count()
        }),
        config_source,
        kind: KindView::Project,
    }
}

/// The row of one project that nothing is remembered about.
pub(crate) fn view_of(e: &Entry) -> ProjectView {
    view(e, None)
}

fn view(e: &Entry, known: Option<&registry::Known>) -> ProjectView {
    let root = Path::new(&e.root);
    let missing = missing_of(e);
    // Never read a remote path on this machine (details come via hostd) nor a missing one.
    let d = if e.is_remote() || missing.is_some() {
        Detail::default()
    } else {
        read_local(e)
    };
    // Without a checkout to read, the last known name beats the folder's.
    let known_name = known.filter(|_| missing.is_some()).map(|k| k.name.clone());
    let name = d.name.or(known_name).unwrap_or_else(|| {
        root.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| e.root.clone())
    });
    let keys = if let Some(h) = e.host.as_deref() {
        // Another computer said its own; an SSH host is never asked here.
        h.starts_with(crate::computers::PREFIX)
            .then(|| crate::computers::origin_of(&e.id))
            .flatten()
            .into_iter()
            .collect()
    } else if missing.is_some() {
        known
            .and_then(|k| k.remote.as_deref())
            .and_then(atlas_core::repo::key)
            .into_iter()
            .collect()
    } else {
        atlas_core::repo::keys_of(root)
    };
    ProjectView {
        key: keys.first().cloned(),
        keys,
        id: e.id.clone(),
        root: e.root.clone(),
        name,
        pinned: e.pinned,
        order: e.order,
        running: d.running,
        mode: d.mode,
        services_total: d.services_total,
        services_healthy: d.services_healthy,
        error: d.error,
        profiles: d.profiles,
        parent: e.parent.clone(),
        port_offset: e.port_offset,
        // What is checked out now; the registry's value is only what Atlas last set (none for a main checkout).
        branch: e
            .host
            .is_none()
            .then(|| atlas_host::agents::place::branch(root))
            .flatten()
            .or_else(|| e.branch.clone()),
        computer: match &e.host {
            None => crate::computers::own_id(),
            Some(h) => h.strip_prefix(crate::computers::PREFIX).map(str::to_string),
        },
        host: e.host.clone(),
        identity: e.identity.clone(),
        config_source: d.config_source,
        kind: d.kind,
        last_remote: known
            .filter(|_| missing.is_some())
            .and_then(|k| k.remote.as_deref())
            .and_then(atlas_core::repo::without_credentials),
        missing,
    }
}

/// Run blocking disk work (a project's `atlas.yaml`, its status file, `git remote`) on tokio's blocking pool. A sync
/// Tauri command runs on the main thread, which on Linux is the GTK loop that paints the window: the project list was
/// read there on every focus and every project added or relinked (#287).
async fn off_main<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| e.to_string())
}

/// Every entry as the page sees it, reading each present local checkout.
fn view_all(
    entries: &[Entry],
    known: &std::collections::HashMap<String, registry::Known>,
) -> Vec<ProjectView> {
    entries.iter().map(|e| view(e, known.get(&e.id))).collect()
}

#[tauri::command]
pub async fn projects_list(app: AppHandle) -> Result<Vec<ProjectView>, String> {
    off_main(move || {
        let entries = registry::load()?;
        let hub = app.state::<LiveHub>();
        for e in entries
            .iter()
            .filter(|e| !e.is_remote() && missing_of(e).is_none())
        {
            hub.ensure(&app, &e.id, Path::new(&e.root));
        }
        let views = view_all(&entries, &registry::load_known());
        remember(&entries, &views);
        Ok(views)
    })
    .await?
}

/// Update the last-known name/remote of every present local project (best effort).
fn remember(entries: &[Entry], views: &[ProjectView]) {
    let mut known = registry::load_known();
    let before = known.clone();
    for (e, v) in entries.iter().zip(views) {
        if e.is_remote() || v.missing.is_some() || e.parent.is_some() {
            continue;
        }
        known.insert(
            e.id.clone(),
            registry::Known {
                name: v.name.clone(),
                remote: discover::git_remote(Path::new(&e.root)),
            },
        );
    }
    known.retain(|id, _| entries.iter().any(|e| &e.id == id));
    if known != before {
        let _ = registry::save_known(&known);
    }
}

/// Restart a project's subscription so the frontend gets a fresh `snapshot`
/// (after a webview reload, the long-lived task would otherwise only send deltas).
///
/// Off the main thread: the watcher joins its own thread on `watch()` and `unwatch()`.
#[tauri::command]
pub async fn live_resync(app: AppHandle, id: String) -> Result<(), String> {
    off_main(move || {
        let root = root_of(&id)?;
        let hub = app.state::<LiveHub>();
        hub.remove(&id);
        hub.ensure(&app, &id, &root);
        Ok(())
    })
    .await?
}

#[tauri::command]
pub async fn projects_add(app: AppHandle, root: String) -> Result<ProjectView, String> {
    off_main(move || {
        let (entry, fresh) = registry::edit(|entries| register(entries, Path::new(&root)))?;
        if fresh {
            app.state::<LiveHub>()
                .ensure(&app, &entry.id, Path::new(&entry.root));
            notify_changed(&app);
        }
        Ok(view(&entry, None))
    })
    .await?
}

/// Registry edit behind `projects_add`: the project that contains `picked` (`project_root::resolve`: the nearest
/// `atlas.yaml`, else the nearest `.git`/package root, else the folder), added once. No `atlas.yaml` is needed or written.
/// Returns its entry and whether it is new.
fn register(entries: &mut Vec<Entry>, picked: &Path) -> Result<(Entry, bool), String> {
    if !picked.exists() {
        return Err(format!("{} does not exist", picked.display()));
    }
    let root = atlas_core::project_root::resolve(picked);
    let root = atlas_core::paths::canonical(&root).unwrap_or(root);
    let id = registry::id_for(&root);
    if let Some(e) = existing(entries, &id, &root) {
        return Ok((e.clone(), false));
    }
    // A linked worktree is not a second project: it hangs from its repository, which is added with it.
    let parent = match main_checkout(&root) {
        Some(main) => Some(register(entries, &main)?.0.id),
        None => None,
    };
    let port_offset = parent.as_deref().map_or(0, |p| free_offset(entries, p));
    let entry = Entry {
        id,
        root: root.to_string_lossy().into_owned(),
        pinned: false,
        added: atlas_core::time::utc_rfc3339_now(),
        parent,
        port_offset,
        branch: None,
        host: None,
        identity: None,
        project: false,
        order: None,
    };
    entries.push(entry.clone());
    Ok((entry, true))
}

/// The main checkout of the linked worktree at `root`: its `.git` is a file naming `<main>/.git/worktrees/<name>`.
/// `None` for anything else (a submodule's points into `modules`), and when the main checkout is not there.
fn main_checkout(root: &Path) -> Option<std::path::PathBuf> {
    let text = std::fs::read_to_string(root.join(".git")).ok()?;
    let gitdir = root.join(text.strip_prefix("gitdir:")?.trim());
    let trees = gitdir.parent()?;
    let dot_git = trees.parent()?;
    if !trees.ends_with("worktrees") || !dot_git.ends_with(".git") {
        return None;
    }
    let main = atlas_core::paths::canonical(dot_git.parent()?).ok()?;
    main.is_dir().then_some(main)
}

/// What the Add flow learns about a picked folder before touching anything.
#[derive(Serialize, Debug)]
pub struct Probe {
    /// The folder that was picked (canonical).
    picked: String,
    /// The project root (`project_root::resolve`): where `atlas.yaml` is, else the nearest git/package root, else the
    /// picked folder.
    root: String,
    /// An `atlas.yaml` is on disk at `root`; `false` = Atlas detects the stack and offers to save the file.
    has_config: bool,
    /// Project name from the config, else the folder name.
    name: String,
    /// Id of the registered project for this folder, when there is one.
    registered: Option<String>,
}

fn probe(entries: &[Entry], picked: &Path) -> Result<Probe, String> {
    if !picked.is_dir() {
        return Err(format!("{} is not a folder", picked.display()));
    }
    let picked = atlas_core::paths::canonical(picked).unwrap_or_else(|_| picked.to_path_buf());
    let root = atlas_core::project_root::resolve(&picked);
    let root = atlas_core::paths::canonical(&root).unwrap_or(root);
    let found = root.join("atlas.yaml").is_file().then(|| root.clone());
    let name = found
        .as_deref()
        .and_then(|r| atlas_config::load(r).ok())
        .map(|c| c.name)
        .or_else(|| root.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| root.to_string_lossy().into_owned());
    let registered = existing(entries, &registry::id_for(&root), &root).map(|e| e.id.clone());
    Ok(Probe {
        picked: picked.to_string_lossy().into_owned(),
        root: root.to_string_lossy().into_owned(),
        has_config: found.is_some(),
        name,
        registered,
    })
}

/// Look at a folder the user picked or dropped: has it a config, which project root is that, is it registered.
#[tauri::command]
pub fn project_probe(dir: String) -> Result<Probe, String> {
    probe(&registry::load()?, Path::new(&dir))
}

/// What `atlas init` would write in `dir` (nothing is created), for the preview before "Create and add".
#[derive(Serialize, Debug)]
pub struct InitPreview {
    yaml: String,
    /// `language (framework)` or `None` when nothing was recognised.
    detected: Option<String>,
    services: Vec<String>,
}

#[tauri::command]
pub fn project_init_preview(dir: String) -> Result<InitPreview, String> {
    let dir = Path::new(&dir);
    if !dir.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    if dir.join("atlas.yaml").exists() {
        return Err(format!("atlas.yaml already exists in {}", dir.display()));
    }
    let (yaml, d) = atlas_core::domain::project::initial_config(dir);
    Ok(InitPreview {
        yaml,
        detected: (d.language != "unknown").then(|| match &d.framework {
            Some(fw) => format!("{} ({fw})", d.language),
            None => d.language.clone(),
        }),
        services: d.services.into_iter().map(|s| s.name).collect(),
    })
}

/// "Use as project": mark the entry so a plain folder gets the full project UI (detected config, Start, services).
/// A folder with a marker is a project already; the flag does no harm there.
fn promote(entries: &mut [Entry], id: &str) -> Result<(), String> {
    let e = entries
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("unknown project {id}"))?;
    e.project = true;
    Ok(())
}

#[tauri::command]
pub fn project_promote(app: AppHandle, id: String) -> Result<(), String> {
    registry::edit(|entries| promote(entries, &id))?;
    notify_changed(&app);
    Ok(())
}

/// Where opening `path` leads: the project or folder it belongs to, or no project at all (`standalone`).
#[derive(Serialize, Debug, PartialEq)]
pub struct Located {
    /// A file that belongs to no project and to no folder the user added: it opens in the light editor and
    /// registers nothing.
    standalone: bool,
    /// The folder to open (a project or a plain folder); for a standalone file, the folder it sits in.
    root: String,
}

/// Decide how `path` opens (Finder "Open With", `atlas <path>`, a drop). A folder, or a file of a project (git, an
/// `atlas.yaml` or a manifest at or above it), opens its project root as it always did. A loose file opens in the
/// deepest folder the user already added that contains it, else standalone, so a loose `.md` never adds a sidebar
/// entry. Reads the file system and the registry, writes nothing. `resolve` is `project_root::resolve`; the tests
/// pass one that ignores what sits above their temp dir.
fn locate_with(
    entries: &[Entry],
    path: &Path,
    resolve: &dyn Fn(&Path) -> std::path::PathBuf,
) -> Result<Located, String> {
    if !path.exists() {
        return Err(format!("{} does not exist", path.display()));
    }
    let path = atlas_core::paths::canonical(path).unwrap_or_else(|_| path.to_path_buf());
    let located = |standalone, root: &Path| Located {
        standalone,
        root: root.to_string_lossy().into_owned(),
    };
    let root = resolve(&path);
    let root = atlas_core::paths::canonical(&root).unwrap_or(root);
    // A folder, or a file of a project (git, `atlas.yaml`, a manifest at or above it), opens as it always did.
    if path.is_dir() || atlas_core::project_root::is_project_root(&root) {
        return Ok(located(false, &root));
    }
    // A loose file: in the deepest folder the user already added that contains it, else on its own.
    let registered = entries
        .iter()
        .filter(|e| !e.is_remote() && path.starts_with(&e.root))
        .max_by_key(|e| e.root.len());
    Ok(match registered {
        Some(e) => located(false, Path::new(&e.root)),
        None => located(true, &root),
    })
}

#[tauri::command]
pub fn path_locate(path: String) -> Result<Located, String> {
    locate_with(
        &registry::load()?,
        Path::new(&path),
        &atlas_core::project_root::resolve,
    )
}

/// The entry already showing `root`: same id, or (after a relink, which keeps the old id) the
/// same local folder under another id.
fn existing<'a>(entries: &'a [Entry], id: &str, root: &Path) -> Option<&'a Entry> {
    entries
        .iter()
        .find(|e| e.id == id || (!e.is_remote() && Path::new(&e.root) == root))
}

/// Take a project out of Atlas: its running stack is stopped first, then it and its linked worktrees are
/// unregistered. Never touches a file on disk.
#[tauri::command]
pub async fn projects_remove(
    app: AppHandle,
    hub: State<'_, LiveHub>,
    id: String,
) -> Result<(), String> {
    let entries = registry::load()?;
    // The main checkout's worktrees go with it, so stop every stack that is about to lose its row.
    let doomed: Vec<Entry> = entries
        .iter()
        .filter(|e| e.id == id || e.parent.as_deref() == Some(id.as_str()))
        .cloned()
        .collect();
    for e in doomed.iter().filter(|e| !e.is_remote()) {
        if status::live_snapshot(Path::new(&e.root)).is_ok() {
            super::stack_stop(app.clone(), e.id.clone()).await?;
        }
    }
    let gone = registry::edit(|entries| Ok(unregister(entries, &id)))?;
    for g in &gone {
        hub.remove(g);
    }
    notify_changed(&app);
    Ok(())
}

/// Registry edit behind `projects_remove`: `id` and, when it is a main checkout, its linked worktrees (a dangling
/// `parent` would render them as orphans). Returns the ids removed, in registry order.
fn unregister(entries: &mut Vec<Entry>, id: &str) -> Vec<String> {
    let gone: Vec<String> = entries
        .iter()
        .filter(|e| e.id == id || e.parent.as_deref() == Some(id))
        .map(|e| e.id.clone())
        .collect();
    entries.retain(|e| !gone.contains(&e.id));
    gone
}

#[tauri::command]
pub fn projects_pin(app: AppHandle, id: String, pinned: bool) -> Result<(), String> {
    update_entry(&app, &id, |e| {
        e.pinned = pinned;
        Ok(())
    })
}

/// Put the projects in the person's own order: `pinned`, each pinned, then `others`.
#[tauri::command]
pub fn projects_arrange(
    app: AppHandle,
    pinned: Vec<String>,
    others: Vec<String>,
) -> Result<(), String> {
    registry::edit(|entries| {
        registry::arrange(entries, &pinned, &others);
        Ok(())
    })?;
    notify_changed(&app);
    Ok(())
}

/// Set (or, with `None`/an empty identity, clear) the icon and color of a project.
#[tauri::command]
pub fn projects_set_identity(
    app: AppHandle,
    id: String,
    identity: Option<registry::Identity>,
) -> Result<(), String> {
    let identity = identity
        .map(registry::Identity::validated)
        .transpose()?
        .flatten();
    update_entry(&app, &id, |e| {
        e.identity = identity;
        Ok(())
    })
}

/// The running discovery's cancel flag (one scan at a time; a new one cancels the old).
#[derive(Default)]
pub struct Discovery(parking_lot::Mutex<Option<std::sync::Arc<AtomicBool>>>);

impl Discovery {
    /// Cancel the running scan (if any) and hand out the flag for the next one.
    fn begin(&self) -> std::sync::Arc<AtomicBool> {
        let mut slot = self.0.lock();
        if let Some(old) = slot.take() {
            old.store(true, Ordering::Relaxed);
        }
        let flag = std::sync::Arc::new(AtomicBool::new(false));
        *slot = Some(flag.clone());
        flag
    }

    fn cancel(&self) {
        if let Some(f) = self.0.lock().take() {
            f.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
pub struct DiscoverArgs {
    /// Extra folders to scan besides the defaults (absolute or `~/…`).
    roots: Vec<String>,
    /// Scan only `roots` instead of adding the defaults.
    only_roots: bool,
    /// Also report git roots without `atlas.yaml` (`Could use Atlas`).
    candidates: bool,
    depth: Option<u32>,
}

#[derive(Serialize)]
pub struct DiscoverDone {
    roots: Vec<String>,
    dirs: u64,
    unreadable: u64,
    elapsed_ms: u64,
    cancelled: bool,
}

fn expand(home: &Path, p: &str) -> std::path::PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None if p == "~" => home.to_path_buf(),
        None => p.into(),
    }
}

/// Scan this machine for atlas projects, streaming `discover://event` as they turn up:
/// `{ t: "found", ...Found }` and `{ t: "progress", dirs, found, elapsed_ms, current }`.
/// Resolves when the scan finished or was cancelled.
#[tauri::command]
pub async fn projects_discover(
    app: AppHandle,
    disc: State<'_, Discovery>,
    args: Option<DiscoverArgs>,
) -> Result<DiscoverDone, String> {
    let args = args.unwrap_or_default();
    let cancel = disc.begin();
    tauri::async_runtime::spawn_blocking(move || {
        let start = std::time::Instant::now();
        let home = dirs::home_dir().ok_or("cannot locate home directory")?;
        let registered: Vec<String> = registry::load()?.into_iter().map(|e| e.root).collect();
        let extra: Vec<_> = args.roots.iter().map(|r| expand(&home, r)).collect();
        let roots = discover::canonical_roots(if args.only_roots {
            extra
        } else {
            let mut r = discover::default_roots(&home, &registered);
            r.extend(extra.into_iter().filter(|p| p.is_dir()));
            r
        });
        let mut emit = |ev: Event| {
            let _ = app.emit("discover://event", ev);
        };

        // Spotlight first: it already knows most projects, so the list fills in at once.
        let mut seen = std::collections::HashSet::new();
        for dir in discover::spotlight(&home, Duration::from_secs(4)) {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let root = roots
                .iter()
                .find(|r| dir.starts_with(r))
                .cloned()
                .unwrap_or_default();
            if seen.insert(dir.clone()) && dir.join("atlas.yaml").is_file() {
                emit(Event::Found(discover::inspect(&dir, &root, false)));
            }
        }
        let opts = ScanOpts {
            roots: roots.clone(),
            max_depth: args.depth.unwrap_or(discover::DEFAULT_DEPTH),
            candidates: args.candidates,
        };
        let stats = discover::scan_skipping(&opts, &cancel, &seen, &mut emit);
        Ok(DiscoverDone {
            roots: roots
                .iter()
                .map(|r| r.to_string_lossy().into_owned())
                .collect(),
            dirs: stats.dirs,
            unreadable: stats.unreadable,
            elapsed_ms: start.elapsed().as_millis() as u64,
            cancelled: cancel.load(Ordering::Relaxed),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn projects_discover_cancel(disc: State<'_, Discovery>) {
    disc.cancel();
}

/// Point a project at a new folder, keeping its id so tabs, layouts and its icon stay attached.
#[tauri::command]
pub async fn projects_relink(
    app: AppHandle,
    id: String,
    root: String,
) -> Result<ProjectView, String> {
    off_main(move || {
        let (new, view_entry) = registry::edit(|entries| {
            let new = relink(entries, &id, Path::new(&root))?;
            let e = entries.iter().find(|e| e.id == id).cloned();
            Ok((new, e))
        })?;
        let hub = app.state::<LiveHub>();
        hub.remove(&id);
        hub.ensure(&app, &id, Path::new(&new));
        notify_changed(&app);
        view_entry
            .map(|e| view(&e, None))
            .ok_or_else(|| format!("unknown project {id}"))
    })
    .await?
}

/// Registry edit behind `projects_relink`; returns the root now stored.
fn relink(entries: &mut [Entry], id: &str, picked: &Path) -> Result<String, String> {
    if !picked.is_dir() {
        return Err(format!("{} is not a folder", picked.display()));
    }
    let root = atlas_core::project_root::resolve(picked);
    let root = atlas_core::paths::canonical(&root).unwrap_or(root);
    let root_s = root.to_string_lossy().into_owned();
    if entries
        .iter()
        .any(|e| e.id != id && !e.is_remote() && e.root == root_s)
    {
        return Err(format!("{root_s} is already another project in Atlas"));
    }
    let e = entries
        .iter_mut()
        .find(|e| e.id == id)
        .ok_or_else(|| format!("unknown project {id}"))?;
    if e.is_remote() {
        return Err(super::REMOTE_UNSUPPORTED.into());
    }
    e.root = root_s.clone();
    Ok(root_s)
}

/// Keep the registry true to git and the disk (`atlas_work::worktrees::tidy`): `apply: false` only reports, `auto`
/// is Atlas on its own (what was undone stays), `projects` also removes gone projects. An SSH repository is asked
/// through hostd; one that does not answer keeps everything.
#[tauri::command]
pub async fn projects_tidy(
    app: AppHandle,
    hub: State<'_, Arc<HostHub>>,
    apply: bool,
    auto: Option<bool>,
    projects: Option<bool>,
) -> Result<tidy::Report, String> {
    let opts = tidy::Options {
        apply,
        auto: auto.unwrap_or(false),
        projects: projects.unwrap_or(false),
        removable: Vec::new(),
    };
    let entries = registry::load()?;
    let (remote, local): (Vec<_>, Vec<_>) = tidy::queries(&entries)
        .into_iter()
        .partition(|q| q.host.is_some());
    let mut lists = off_main(move || tidy::answer_local(local)).await?;
    for q in remote {
        let host = q.host.unwrap_or_default();
        for dir in q.dirs {
            let argv = ["git", "worktree", "list", "--porcelain"];
            if let Ok(out) = exec_on(&hub, &host, Path::new(&dir), &argv, 15_000).await
                && out.code == Some(0)
            {
                lists.insert(q.repo.clone(), out.stdout);
                break;
            }
        }
    }
    let report = off_main(move || tidy::run(&registry::path()?, &lists, &opts)).await??;
    if apply && report.changed() {
        applied(&app, &report.removed);
    }
    Ok(report)
}

/// Take back what [`projects_tidy`] did (`batch`, else the latest run).
#[tauri::command]
pub async fn projects_tidy_undo(
    app: AppHandle,
    batch: Option<u64>,
) -> Result<tidy::Report, String> {
    let report = off_main(move || tidy::undo(&registry::path()?, batch)).await??;
    if report.changed() {
        applied(&app, &report.added);
    }
    Ok(report)
}

fn applied(app: &AppHandle, gone: &[tidy::Item]) {
    let hub = app.state::<LiveHub>();
    for item in gone {
        hub.remove(&item.id);
    }
    notify_changed(app);
}

/// Where a missing project went: looks for an atlas.yaml with the same git remote (or, failing
/// that, the same name) among the default roots and Spotlight. `None` when nothing fits.
#[tauri::command]
pub async fn projects_find_moved(id: String) -> Result<Option<Found>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let home = dirs::home_dir().ok_or("cannot locate home directory")?;
        let entries = registry::load()?;
        let e = entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("unknown project {id}"))?;
        let known = registry::load_known().remove(&id);
        let name = known.as_ref().map_or_else(
            || {
                Path::new(&e.root)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            },
            |k| k.name.clone(),
        );
        let registered: Vec<String> = entries.iter().map(|e| e.root.clone()).collect();
        let opts = ScanOpts {
            roots: discover::default_roots(&home, &registered),
            max_depth: discover::DEFAULT_DEPTH,
            candidates: false,
        };
        let mut all = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for dir in discover::spotlight(&home, Duration::from_secs(4)) {
            if dir.join("atlas.yaml").is_file() && seen.insert(dir.clone()) {
                all.push(discover::inspect(&dir, &dir, false));
            }
        }
        discover::scan_skipping(&opts, &AtomicBool::new(false), &seen, &mut |ev| {
            if let Event::Found(f) = ev {
                all.push(f);
            }
        });
        // Folders other registered projects already use are not "the moved copy".
        all.retain(|f| !registered.contains(&f.path));
        let remote = known.and_then(|k| k.remote);
        Ok(discover::match_moved(&name, remote.as_deref(), &all).cloned())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Create an `atlas.yaml` in `dir` with `atlas init` (stack detection lives in the CLI) and
/// register it. For the "Could use Atlas" results of discovery.
#[tauri::command]
pub async fn project_init(app: AppHandle, dir: String) -> Result<ProjectView, String> {
    let out = tokio::process::Command::new(super::atlas_bin()?)
        .no_window()
        .args(["init", "--dir", &dir])
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .map_err(|e| format!("cannot run atlas: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if err.is_empty() {
            format!("atlas init failed ({})", out.status)
        } else {
            err
        });
    }
    projects_add(app, dir).await
}

/// "Save as atlas.yaml": write exactly the config Atlas detected for a file-less project (what the header chip showed,
/// `initial_config`) and reload it as file-backed. Never overwrites an existing `atlas.yaml`.
#[tauri::command]
pub async fn project_save_config(app: AppHandle, id: String) -> Result<ProjectView, String> {
    off_main(move || {
        let entries = registry::load()?;
        let e = entries
            .iter()
            .find(|e| e.id == id)
            .ok_or_else(|| format!("unknown project {id}"))?;
        if e.is_remote() {
            return Err(super::REMOTE_UNSUPPORTED.into());
        }
        save_detected(Path::new(&e.root))?;
        notify_changed(&app);
        Ok(view(e, None))
    })
    .await?
}

/// Write the detected `atlas.yaml` into `root` unless one is there already. Returns the text written.
fn save_detected(root: &Path) -> Result<String, String> {
    let file = root.join("atlas.yaml");
    if file.exists() {
        return Err(format!("atlas.yaml already exists in {}", root.display()));
    }
    let (yaml, _) = atlas_core::domain::project::initial_config(root);
    registry::write_atomic(&file, &yaml)?;
    Ok(yaml)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn entry(id: &str, root: &Path) -> Entry {
        Entry {
            id: id.into(),
            root: root.to_string_lossy().into_owned(),
            pinned: false,
            added: "now".into(),
            parent: None,
            port_offset: 0,
            branch: None,
            host: None,
            identity: None,
            project: false,
            order: None,
        }
    }

    fn project(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("atlas.yaml"), "name: x\nservices: {}\n").unwrap();
    }

    #[test]
    fn missing_distinguishes_present_gone_folder_gone_config_and_remote() {
        let t = tempfile::tempdir().unwrap();
        project(&t.path().join("ok"));
        std::fs::create_dir_all(t.path().join("noconf")).unwrap();
        assert_eq!(missing_of(&entry("a", &t.path().join("ok"))), None);
        assert_eq!(
            missing_of(&entry("b", &t.path().join("gone"))),
            Some(Missing::Root)
        );
        // A folder without atlas.yaml is present: its stack is detected, it is not "missing".
        assert_eq!(missing_of(&entry("c", &t.path().join("noconf"))), None);
        // A path that only exists on the SSH host is never stat'ed here.
        let mut remote = entry("d", &t.path().join("gone"));
        remote.host = Some("ssh:box".into());
        assert_eq!(missing_of(&remote), None);
    }

    #[test]
    fn a_missing_project_keeps_its_last_known_name_and_remote() {
        let t = tempfile::tempdir().unwrap();
        let e = entry("a", &t.path().join("gone"));
        let known = registry::Known {
            name: "Billing".into(),
            remote: Some("git@h:o/r.git".into()),
        };
        let v = view(&e, Some(&known));
        assert_eq!(v.missing, Some(Missing::Root));
        assert_eq!(v.name, "Billing");
        assert_eq!(v.last_remote.as_deref(), Some("h:o/r.git"));
        // Nothing known: the folder name.
        assert_eq!(view(&e, None).name, "gone");
        // A present project ignores stale knowledge.
        project(&t.path().join("here"));
        let v = view(&entry("b", &t.path().join("here")), Some(&known));
        assert_eq!(v.name, "x");
        assert_eq!(v.last_remote, None);
    }

    #[test]
    fn adding_a_folder_that_a_relinked_project_uses_finds_that_project() {
        let t = tempfile::tempdir().unwrap();
        let moved = t.path().join("moved");
        let mut remote = entry("r", &moved);
        remote.host = Some("ssh:box".into());
        let entries = vec![remote, entry("old-id", &moved)];
        // Same folder, different id: the relinked entry, never a duplicate.
        let hit = existing(&entries, &registry::id_for(&moved), &moved).unwrap();
        assert_eq!(hit.id, "old-id");
        assert!(existing(&entries, "x", &t.path().join("other")).is_none());
    }

    /// #287: `projects_list` read every project's `atlas.yaml`, its status file and its git remote on the main thread (a
    /// sync Tauri command runs there; on Linux that is the GTK loop that paints), on every window focus. A command that
    /// reads project checkouts must be `async` and do the reading through `off_main`.
    #[test]
    fn commands_that_read_project_checkouts_are_async_and_run_off_the_main_thread() {
        let src = include_str!("projects.rs");
        let code = src.split("#[cfg(test)]").next().unwrap();
        let mut bad = Vec::new();
        for chunk in code.split("#[tauri::command]").skip(1) {
            let head = chunk.trim_start();
            let body = chunk.split("\n}\n").next().unwrap_or(chunk);
            // `view(` as a call, not the tail of another name (`ProjectView(`, `list_view(`).
            let calls = |f: &str| {
                body.match_indices(f)
                    .any(|(i, _)| !body[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_'))
            };
            let reads = calls("view_all(") || calls("view(") || calls("remember(");
            if !reads {
                continue;
            }
            let name = head.split('(').next().unwrap_or(head).to_string();
            if !head.starts_with("pub async fn ") || !body.contains("off_main(") {
                bad.push(name);
            }
        }
        assert!(
            bad.is_empty(),
            "commands reading project checkouts on the main thread: {bad:?}"
        );
    }

    /// #287: the blocking pool is not the thread that asked, and it does not hold that thread: a task waiting on the work
    /// keeps running while it sleeps (a stalled main thread is exactly what the page saw on every focus).
    #[test]
    fn off_main_runs_the_work_elsewhere_and_leaves_the_caller_free() {
        tauri::async_runtime::block_on(async {
            let caller = std::thread::current().id();
            let (worker, ticks) = tokio::join!(
                off_main(|| {
                    std::thread::sleep(Duration::from_millis(300));
                    std::thread::current().id()
                }),
                async {
                    let mut n = 0;
                    for _ in 0..10 {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        n += 1;
                    }
                    n
                }
            );
            assert_ne!(worker.unwrap(), caller);
            assert_eq!(ticks, 10);
        });
    }

    /// #287 acceptance: the list is what it was on the 13-repo selection fixture shape (`scripts/selection-bench.ts`): a
    /// project per folder with its services, a folder without `atlas.yaml` detected, a gone one missing with its last
    /// known name.
    #[test]
    fn the_list_of_thirteen_checkouts_reads_each_one_and_keeps_the_order() {
        let t = tempfile::tempdir().unwrap();
        let mut entries = Vec::new();
        for i in 0..13 {
            let d = t.path().join(format!("space-{i:02}"));
            std::fs::create_dir_all(d.join("src")).unwrap();
            std::fs::write(
                d.join("atlas.yaml"),
                format!(
                    "name: space-{i}\nservices:\n  web:\n    command: \"sleep 1\"\n    port: {}\n  api:\n    command: \"sleep 1\"\n    port: {}\n",
                    20000 + i,
                    30000 + i
                ),
            )
            .unwrap();
            entries.push(entry(&format!("p{i}"), &d));
        }
        entries.push(entry("gone", &t.path().join("gone")));
        let mut known = std::collections::HashMap::new();
        known.insert(
            "gone".to_string(),
            registry::Known {
                name: "Billing".into(),
                remote: None,
            },
        );
        let views = view_all(&entries, &known);
        assert_eq!(views.len(), 14);
        for (i, v) in views.iter().take(13).enumerate() {
            assert_eq!(v.id, format!("p{i}"));
            assert_eq!(v.name, format!("space-{i}"));
            assert_eq!(v.services_total, 2);
            assert!(v.missing.is_none() && v.error.is_none());
        }
        assert_eq!(views[13].name, "Billing");
        assert_eq!(views[13].missing, Some(Missing::Root));
    }

    #[test]
    fn a_file_where_the_folder_was_counts_as_missing() {
        let t = tempfile::tempdir().unwrap();
        std::fs::write(t.path().join("f"), "x").unwrap();
        assert_eq!(
            missing_of(&entry("a", &t.path().join("f"))),
            Some(Missing::Root)
        );
    }

    #[test]
    fn relink_keeps_the_id_and_validates_the_target() {
        let t = tempfile::tempdir().unwrap();
        let new = t.path().join("moved");
        project(&new);
        let mut entries = vec![
            entry("keep", &t.path().join("old")),
            entry("other", &t.path().join("o")),
        ];
        let stored = relink(&mut entries, "keep", &new).unwrap();
        assert_eq!(entries[0].id, "keep");
        assert_eq!(entries[0].root, stored);
        // The stored form: canonical, and on Windows with forward slashes and no verbatim prefix.
        assert_eq!(
            Path::new(&stored),
            atlas_core::paths::canonical(&new).unwrap()
        );
        assert_eq!(missing_of(&entries[0]), None);

        // A gone folder is refused, entry untouched; a folder without atlas.yaml is fine (its stack is detected).
        let gone = t.path().join("nope");
        let before = entries[0].root.clone();
        assert!(relink(&mut entries, "keep", &gone).is_err());
        assert_eq!(entries[0].root, before);
        assert!(relink(&mut entries, "nope", &new).is_err());
    }

    #[test]
    fn relink_refuses_a_folder_another_project_already_uses() {
        let t = tempfile::tempdir().unwrap();
        let used = t.path().join("used");
        project(&used);
        let canon = atlas_core::paths::canonical(&used).unwrap();
        let mut entries = vec![entry("a", &t.path().join("old")), entry("b", &canon)];
        let err = relink(&mut entries, "a", &used).unwrap_err();
        assert!(err.contains("already another project"), "{err}");
    }

    #[test]
    fn discovery_cancel_flags_the_previous_scan() {
        let d = Discovery::default();
        let first = d.begin();
        let second = d.begin();
        assert!(first.load(Ordering::Relaxed));
        assert!(!second.load(Ordering::Relaxed));
        d.cancel();
        assert!(second.load(Ordering::Relaxed));
        d.cancel();
    }

    #[test]
    fn tilde_roots_expand_against_home() {
        let home = Path::new("/h");
        assert_eq!(expand(home, "~/code"), Path::new("/h/code"));
        assert_eq!(expand(home, "~"), Path::new("/h"));
        assert_eq!(expand(home, "/abs"), Path::new("/abs"));
    }

    // Incident (#65): adding a folder without atlas.yaml failed with "no atlas.yaml in <dir>" and the UI had no way
    // forward. `probe` is what the Add flow asks first, so it can offer `atlas init` instead of that error.
    #[test]
    fn probe_tells_a_configless_folder_from_a_configured_one_and_a_subfolder_of_one() {
        let t = tempfile::tempdir().unwrap();
        let bare = t.path().join("bare");
        // A repo without atlas.yaml: its `.git` makes it the root, so a package.json in an ancestor of the temp
        // dir (macOS keeps `{}` in /var/folders/<..>/ on some machines) cannot become the project.
        std::fs::create_dir_all(bare.join(".git")).unwrap();
        let p = probe(&[], &bare).unwrap();
        assert!(!p.has_config);
        assert_eq!(p.registered, None);
        assert_eq!(p.name, "bare");

        let proj = t.path().join("proj");
        project(&proj);
        let p = probe(&[], &proj).unwrap();
        assert!(p.has_config);
        assert_eq!(p.name, "x");
        assert_eq!(
            Path::new(&p.root),
            atlas_core::paths::canonical(&proj).unwrap()
        );

        // `find_root` walks up: a subfolder of a configured project would silently add the PARENT, so the probe
        // reports the folder the config really lives in and the UI says so.
        let sub = proj.join("apps/web");
        std::fs::create_dir_all(&sub).unwrap();
        let p = probe(&[], &sub).unwrap();
        assert!(p.has_config);
        assert_eq!(
            Path::new(&p.root),
            atlas_core::paths::canonical(&proj).unwrap()
        );
        assert_eq!(
            Path::new(&p.picked),
            atlas_core::paths::canonical(&sub).unwrap()
        );
    }

    #[test]
    fn probe_reports_the_project_already_registered_for_that_folder() {
        let t = tempfile::tempdir().unwrap();
        let proj = t.path().join("proj");
        project(&proj);
        let canon = atlas_core::paths::canonical(&proj).unwrap();
        let entries = vec![entry("abc", &canon)];
        assert_eq!(
            probe(&entries, &proj).unwrap().registered.as_deref(),
            Some("abc")
        );
    }

    #[test]
    fn probe_refuses_what_is_not_a_folder() {
        let t = tempfile::tempdir().unwrap();
        let file = t.path().join("f");
        std::fs::write(&file, "x").unwrap();
        assert!(probe(&[], &file).is_err());
        assert!(probe(&[], &t.path().join("gone")).is_err());
    }

    #[test]
    fn register_adds_once_and_never_duplicates_a_folder() {
        let t = tempfile::tempdir().unwrap();
        let proj = t.path().join("proj");
        project(&proj);
        let mut entries = Vec::new();
        let (first, fresh) = register(&mut entries, &proj).unwrap();
        assert!(fresh);
        assert_eq!(entries.len(), 1);
        assert_eq!(
            Path::new(&first.root),
            atlas_core::paths::canonical(&proj).unwrap()
        );
        assert_eq!(
            first.id,
            registry::id_for(&atlas_core::paths::canonical(&proj).unwrap())
        );
        let (again, fresh) = register(&mut entries, &proj).unwrap();
        assert!(!fresh);
        assert_eq!(again.id, first.id);
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn register_a_configless_folder_adds_it_without_writing_anything() {
        let t = tempfile::tempdir().unwrap();
        let bare = t.path().join("bare");
        // A repo without atlas.yaml: its `.git` makes it the root, so a package.json in an ancestor of the temp
        // dir (macOS keeps `{}` in /var/folders/<..>/ on some machines) cannot become the project.
        std::fs::create_dir_all(bare.join(".git")).unwrap();
        let mut entries = Vec::new();
        let (e, fresh) = register(&mut entries, &bare).unwrap();
        assert!(fresh);
        assert_eq!(entries.len(), 1);
        assert!(!bare.join("atlas.yaml").exists());
        assert_eq!(view(&e, None).config_source, ConfigSourceView::Detected);
    }

    /// Incident (#1437): adding a linked worktree's folder before its repository was imported made a second project
    /// with the same name as the main one.
    #[test]
    fn adding_a_linked_worktree_registers_it_under_its_repository() {
        let t = tempfile::tempdir().unwrap();
        let main = t.path().join("shop");
        let wt = t.path().join("shop-fix");
        std::fs::create_dir_all(main.join(".git/worktrees/shop-fix")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(
            wt.join(".git"),
            format!(
                "gitdir: {}\n",
                main.join(".git/worktrees/shop-fix").display()
            ),
        )
        .unwrap();
        let mut entries = Vec::new();
        let (e, fresh) = register(&mut entries, &wt).unwrap();
        assert!(fresh);
        assert_eq!(entries.len(), 2);
        let repo = entries.iter().find(|x| x.parent.is_none()).unwrap();
        assert_eq!(
            Path::new(&repo.root),
            atlas_core::paths::canonical(&main).unwrap()
        );
        assert_eq!(e.parent.as_deref(), Some(repo.id.as_str()));
        assert_eq!(e.port_offset, 100);
    }

    // Incident (#65): a main project removed from the app left its linked worktrees registered with a dangling
    // `parent`, rendered as orphans. Unregistering takes them along; files are never touched.
    #[test]
    fn unregister_takes_the_project_and_its_worktrees_and_leaves_files_alone() {
        let t = tempfile::tempdir().unwrap();
        project(&t.path().join("main"));
        project(&t.path().join("wt"));
        project(&t.path().join("other"));
        let mut entries = vec![
            entry("main", &t.path().join("main")),
            entry("wt", &t.path().join("wt")),
            entry("other", &t.path().join("other")),
        ];
        entries[1].parent = Some("main".into());
        let gone = unregister(&mut entries, "main");
        assert_eq!(gone, ["main", "wt"]);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "other");
        for d in ["main", "wt", "other"] {
            assert!(t.path().join(d).join("atlas.yaml").is_file(), "{d} touched");
        }
    }

    #[test]
    fn unregister_of_a_worktree_or_unknown_id_removes_only_that_one() {
        let t = tempfile::tempdir().unwrap();
        let mut entries = vec![
            entry("main", &t.path().join("main")),
            entry("wt", &t.path().join("wt")),
        ];
        entries[1].parent = Some("main".into());
        assert!(unregister(&mut entries, "nope").is_empty());
        assert_eq!(entries.len(), 2);
        assert_eq!(unregister(&mut entries, "wt"), ["wt"]);
        assert_eq!(entries[0].id, "main");
    }

    // Acceptance (zero-config): a folder without atlas.yaml becomes a runnable project with NOTHING written. It registers,
    // its view says `detected` with the services Atlas found, and "Save as atlas.yaml" then writes exactly the detected
    // config, after which the same project loads from the file.
    #[test]
    fn a_configless_folder_registers_detected_and_saving_writes_exactly_what_was_shown() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("shop");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"name":"shop","scripts":{"dev":"vite --port 5173"}}"#,
        )
        .unwrap();
        let mut entries = Vec::new();
        assert!(!probe(&entries, &dir).unwrap().has_config);

        let (entry, fresh) = register(&mut entries, &dir).unwrap();
        assert!(fresh);
        assert!(!dir.join("atlas.yaml").exists(), "adding must not write");
        let v = view(&entry, None);
        assert_eq!(v.config_source, ConfigSourceView::Detected);
        assert_eq!(v.name, "shop");
        assert_eq!(v.error, None);
        assert_eq!(v.missing, None, "no atlas.yaml is not a missing project");
        assert!(v.services_total >= 1, "the vite dev script is a service");
        assert!(probe(&entries, &dir).unwrap().registered.is_some());

        let shown = super::super::config_edit::read_config_text(&dir).unwrap();
        let written = save_detected(&dir).unwrap();
        assert_eq!(
            written, shown,
            "save writes what the chip/Config tab showed"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("atlas.yaml")).unwrap(),
            shown
        );
        let v = view(&entry, None);
        assert_eq!(v.config_source, ConfigSourceView::File);
        assert_eq!(v.error, None, "the generated config must load cleanly");
        assert!(save_detected(&dir).unwrap_err().contains("already exists"));
    }

    // The registry accepts a nested folder of a repo by its root, and a file by its parent project.
    #[test]
    fn register_resolves_a_subfolder_or_file_to_its_project_root() {
        let t = tempfile::tempdir().unwrap();
        let repo = t.path().join("repo");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(repo.join("package.json"), r#"{"name":"r"}"#).unwrap();
        std::fs::write(repo.join("src/a.ts"), "x").unwrap();
        let mut entries = Vec::new();
        let (from_file, _) = register(&mut entries, &repo.join("src/a.ts")).unwrap();
        let (from_dir, fresh) = register(&mut entries, &repo.join("src")).unwrap();
        assert!(!fresh, "same project, never a duplicate");
        assert_eq!(from_file.id, from_dir.id);
        assert_eq!(
            Path::new(&from_file.root),
            atlas_core::paths::canonical(&repo).unwrap()
        );
        assert!(register(&mut entries, &t.path().join("gone")).is_err());
    }

    #[test]
    fn the_init_preview_refuses_an_existing_config_and_a_non_folder() {
        let t = tempfile::tempdir().unwrap();
        project(&t.path().join("p"));
        let p = t.path().join("p").to_string_lossy().into_owned();
        assert!(
            project_init_preview(p)
                .unwrap_err()
                .contains("already exists")
        );
        let f = t.path().join("f");
        std::fs::write(&f, "x").unwrap();
        assert!(project_init_preview(f.to_string_lossy().into_owned()).is_err());
    }

    // Contract (AGENTS.md): `lib/api.ts` reads `config_source` ("file" | "detected") and `missing` ("root" | null) off the
    // REAL serialization of a project view; a folder without atlas.yaml is `detected` and never `missing`.
    #[test]
    fn project_view_serializes_config_source_and_no_config_missing_for_the_frontend() {
        let t = tempfile::tempdir().unwrap();
        let bare = t.path().join("bare");
        // A repo without atlas.yaml: its `.git` makes it the root, so a package.json in an ancestor of the temp
        // dir (macOS keeps `{}` in /var/folders/<..>/ on some machines) cannot become the project.
        std::fs::create_dir_all(bare.join(".git")).unwrap();
        let v = serde_json::to_value(view(&entry("a", &bare), None)).unwrap();
        assert_eq!(v["config_source"], "detected");
        assert_eq!(v["missing"], serde_json::Value::Null);
        project(&t.path().join("p"));
        let v = serde_json::to_value(view(&entry("b", &t.path().join("p")), None)).unwrap();
        assert_eq!(v["config_source"], "file");
        let v = serde_json::to_value(view(&entry("c", &t.path().join("gone")), None)).unwrap();
        assert_eq!(v["missing"], "root");
    }

    // Contract (AGENTS.md): the frontend reads the REAL serialization of what `project_probe` returns.
    // `UPDATE_FIXTURES=1` regenerates `__fixtures__/project-probe.json`.
    #[test]
    fn probe_fixture_is_the_real_serialization() {
        let t = tempfile::tempdir().unwrap();
        let bare = t.path().join("bare");
        // A repo without atlas.yaml: its `.git` makes it the root, so a package.json in an ancestor of the temp
        // dir (macOS keeps `{}` in /var/folders/<..>/ on some machines) cannot become the project.
        std::fs::create_dir_all(bare.join(".git")).unwrap();
        let mut real = serde_json::to_value(probe(&[], &bare).unwrap()).unwrap();
        // The temp path differs per run; the contract is the shape, so it is pinned to a stable value.
        for k in ["root", "picked"] {
            real[k] = "/projects/bare".into();
        }
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__/project-probe.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            let mut buf = Vec::new();
            let mut ser = serde_json::Serializer::with_formatter(
                &mut buf,
                serde_json::ser::PrettyFormatter::with_indent(b"\t"),
            );
            serde::Serialize::serialize(&real, &mut ser).unwrap();
            std::fs::write(&path, String::from_utf8(buf).unwrap() + "\n").unwrap();
        }
        let committed: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it"),
        )
        .unwrap();
        assert_eq!(
            committed, real,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
    }

    /// A temp dir with a canonical path (the one `locate` sees: macOS resolves `/var` to `/private/var`).
    fn canon_tempdir() -> CanonTemp {
        let t = tempfile::tempdir().unwrap();
        let path = atlas_core::paths::canonical(t.path()).unwrap();
        CanonTemp { _t: t, path }
    }

    struct CanonTemp {
        _t: tempfile::TempDir,
        path: std::path::PathBuf,
    }

    impl CanonTemp {
        fn path(&self) -> &Path {
            &self.path
        }
    }

    /// `project_root::resolve` as if nothing existed above `ceiling`: a marker in the test's own folders is found, one
    /// above the temp dir (macOS keeps a `{}` package.json in `/var/folders/<..>/` on some machines) is ignored, so the
    /// tests mean the same on every machine.
    fn resolve_below(ceiling: &Path) -> impl Fn(&Path) -> std::path::PathBuf + '_ {
        move |p| {
            let root = atlas_core::project_root::resolve(p);
            if root.starts_with(ceiling) {
                root
            } else if p.is_file() {
                p.parent().unwrap().to_path_buf()
            } else {
                p.to_path_buf()
            }
        }
    }

    /// A folder of loose files, like `~/Downloads`: no marker in it.
    fn downloads(t: &Path) -> std::path::PathBuf {
        let d = t.join("Downloads");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("report.pdf"), "x").unwrap();
        std::fs::write(d.join("notes.md"), "# notes\n").unwrap();
        d
    }

    // Issue #499: opening `~/Downloads` showed "Auto-detected" and "Save as atlas.yaml" (a project that "lacks" an
    // atlas.yaml), with Start and services. A folder without a marker is a plain folder: no config is read or
    // detected, nothing to start, and the view says so.
    #[test]
    fn a_plain_folder_is_a_folder_with_no_detected_config() {
        let t = tempfile::tempdir().unwrap();
        let d = downloads(t.path());
        let v = serde_json::to_value(view(&entry("a", &d), None)).unwrap();
        assert_eq!(v["kind"], "folder", "{v}");
        assert_eq!(v["config_source"], "none", "no atlas.yaml prompt: {v}");
        assert_eq!(v["error"], serde_json::Value::Null);
        assert_eq!(v["name"], "Downloads");
        assert_eq!(v["services_total"], 0);
        assert_eq!(v["profiles"], serde_json::json!([]));
        assert!(!d.join("atlas.yaml").exists(), "viewing must not write");
    }

    #[test]
    fn every_kind_of_project_marker_keeps_the_folder_a_project() {
        let t = tempfile::tempdir().unwrap();
        for (name, marker) in [
            ("git", ".git"),
            ("node", "package.json"),
            ("rust", "Cargo.toml"),
            ("go", "go.mod"),
            ("py", "pyproject.toml"),
            ("compose", "compose.yaml"),
        ] {
            let d = t.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            if marker == ".git" {
                std::fs::create_dir_all(d.join(marker)).unwrap();
            } else {
                std::fs::write(d.join(marker), "{}").unwrap();
            }
            let v = serde_json::to_value(view(&entry(name, &d), None)).unwrap();
            assert_eq!(v["kind"], "project", "{marker}: {v}");
        }
        project(&t.path().join("yaml"));
        let v = serde_json::to_value(view(&entry("y", &t.path().join("yaml")), None)).unwrap();
        assert_eq!(
            (v["kind"].clone(), v["config_source"].clone()),
            ("project".into(), "file".into())
        );
    }

    // A linked worktree and an SSH checkout are never read as plain folders: a worktree has a `.git` file, and a
    // remote path cannot be looked at from here.
    #[test]
    fn worktrees_and_remote_checkouts_are_projects_without_looking_at_the_disk() {
        let t = tempfile::tempdir().unwrap();
        let d = downloads(t.path());
        let mut linked = entry("wt", &d);
        linked.parent = Some("main".into());
        assert_eq!(
            serde_json::to_value(view(&linked, None)).unwrap()["kind"],
            "project"
        );
        let mut remote = entry("r", &d);
        remote.host = Some("ssh:box".into());
        assert_eq!(
            serde_json::to_value(view(&remote, None)).unwrap()["kind"],
            "project"
        );
    }

    // "Use as project": the choice is stored on the entry, survives a reload of the registry file, and makes the
    // plain folder a project (detected config, Start, services) from then on. An unknown id is an error.
    #[test]
    fn use_as_project_promotes_a_plain_folder_and_is_stored_in_the_registry_file() {
        let t = tempfile::tempdir().unwrap();
        let d = downloads(t.path());
        let mut entries = vec![entry("a", &d), entry("b", &t.path().join("other"))];
        assert!(promote(&mut entries, "zzz").is_err());
        assert!(!entries[0].project);
        promote(&mut entries, "a").unwrap();
        promote(&mut entries, "a").unwrap();
        assert!(entries[0].project && !entries[1].project);
        let v = serde_json::to_value(view(&entries[0], None)).unwrap();
        assert_eq!(v["kind"], "project");
        assert_eq!(v["config_source"], "detected");
        assert_eq!(v["error"], serde_json::Value::Null);
        let text = serde_json::to_string(&entries).unwrap();
        let back: Vec<Entry> = serde_json::from_str(&text).unwrap();
        assert!(back[0].project && !back[1].project);
        // A project nobody promoted keeps the file shape every older build reads.
        assert!(
            !serde_json::to_string(&entries[1])
                .unwrap()
                .contains(r#""project":"#)
        );
    }

    // Opening a file (Finder, `atlas notes.md`, a drop) must not create a project for a loose document: it opens in the
    // light editor. A file of a project, or of a folder the user already added, keeps opening there.
    #[test]
    fn a_loose_file_opens_standalone_and_a_project_file_opens_its_project() {
        let t = canon_tempdir();
        let d = downloads(t.path());
        let at = resolve_below(t.path());
        let loose = locate_with(&[], &d.join("notes.md"), &at).unwrap();
        assert!(loose.standalone, "{loose:?}");
        assert_eq!(Path::new(&loose.root), d);

        let repo = t.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join("README.md"), "x").unwrap();
        let in_repo = locate_with(&[], &repo.join("README.md"), &at).unwrap();
        assert!(!in_repo.standalone);
        assert_eq!(Path::new(&in_repo.root), repo);

        // A folder is never standalone: it opens as a project or as a folder.
        assert!(!locate_with(&[], &d, &at).unwrap().standalone);
        assert!(locate_with(&[], &t.path().join("gone.md"), &at).is_err());
    }

    #[test]
    fn a_file_inside_a_folder_the_user_added_opens_in_that_folder_even_when_nested() {
        let t = canon_tempdir();
        let d = downloads(t.path());
        let at = resolve_below(t.path());
        std::fs::create_dir_all(d.join("sub/deeper")).unwrap();
        std::fs::write(d.join("sub/deeper/a.md"), "x").unwrap();
        let registered = entry("dl", &d);
        let file = d.join("sub/deeper/a.md");
        let got = locate_with(std::slice::from_ref(&registered), &file, &at).unwrap();
        assert!(!got.standalone, "{got:?}");
        assert_eq!(Path::new(&got.root), d);
        // The deepest registered folder wins, and a sibling folder with the same name prefix is not an ancestor.
        let sub = entry("sub", &d.join("sub"));
        let got = locate_with(&[registered.clone(), sub], &file, &at).unwrap();
        assert_eq!(Path::new(&got.root), d.join("sub"));
        std::fs::create_dir_all(t.path().join("Downloads2")).unwrap();
        std::fs::write(t.path().join("Downloads2/b.md"), "x").unwrap();
        let beside = t.path().join("Downloads2/b.md");
        assert!(locate_with(&[registered], &beside, &at).unwrap().standalone);
    }

    // A file of a project the registry does not hold, under a registered ANCESTOR folder: the project wins (a monorepo
    // package keeps opening as its own project, as before).
    #[test]
    fn a_project_file_under_an_added_folder_still_opens_its_own_project() {
        let t = canon_tempdir();
        let d = downloads(t.path());
        let at = resolve_below(t.path());
        let pkg = d.join("pkg");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("package.json"), "{}").unwrap();
        std::fs::write(pkg.join("a.md"), "x").unwrap();
        let got = locate_with(&[entry("dl", &d)], &pkg.join("a.md"), &at).unwrap();
        assert!(!got.standalone);
        assert_eq!(Path::new(&got.root), pkg);
    }

    /// Compare `real` with the committed `apps/desktop/src/lib/__fixtures__/<name>` (the page's tests read the same
    /// file); `UPDATE_FIXTURES=1` rewrites it.
    pub(crate) fn check_fixture(name: &str, real: &serde_json::Value) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__")
            .join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            let mut buf = Vec::new();
            let mut ser = serde_json::Serializer::with_formatter(
                &mut buf,
                serde_json::ser::PrettyFormatter::with_indent(b"\t"),
            );
            serde::Serialize::serialize(real, &mut ser).unwrap();
            std::fs::write(&path, String::from_utf8(buf).unwrap() + "\n").unwrap();
        }
        let committed: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it"),
        )
        .unwrap();
        assert_eq!(
            &committed, real,
            "stale fixture {name}: re-run with UPDATE_FIXTURES=1"
        );
    }

    // Contract (AGENTS.md): the header test in `apps/desktop` reads the REAL serialization of a plain folder's and of a
    // detected project's view, so a renamed field or value cannot hide behind a hand-written mock.
    #[test]
    fn project_views_fixture_is_the_real_serialization() {
        let t = tempfile::tempdir().unwrap();
        let d = downloads(t.path());
        let shop = t.path().join("shop");
        std::fs::create_dir_all(&shop).unwrap();
        std::fs::write(shop.join("package.json"), r#"{"name":"shop"}"#).unwrap();
        let mut real = serde_json::json!({
            "folder": view(&entry("dl", &d), None),
            "detected": view(&entry("shop", &shop), None),
        });
        // Temp paths differ per run; the contract is the shape.
        real["folder"]["root"] = "/projects/Downloads".into();
        real["detected"]["root"] = "/projects/shop".into();
        check_fixture("project-views.json", &real);
    }

    // #1439: a main checkout had no branch anywhere in the app, and a `git switch` in a terminal never showed.
    #[test]
    fn project_views_report_the_checked_out_branch() {
        let t = tempfile::tempdir().unwrap();
        let shop = t.path().join("shop");
        std::fs::create_dir_all(shop.join(".git")).unwrap();
        std::fs::write(shop.join(".git/HEAD"), "ref: refs/heads/fix/login\n").unwrap();
        let shown = serde_json::to_value(view(&entry("shop", &shop), None)).unwrap();
        assert_eq!(shown["branch"], "fix/login");
    }

    // Contract: `ctl.test.ts` routes opens by the shape of the REAL `path_locate` reply. The values are fixed here, not
    // computed by `locate` (whose answer depends on what sits above the temp dir; the tests above pin that).
    #[test]
    fn open_plans_fixture_is_the_real_serialization() {
        let real = serde_json::json!({
            "loose": Located { standalone: true, root: "/Users/m/Downloads".into() },
            "project": Located { standalone: false, root: "/Users/m/repo".into() },
        });
        check_fixture("open-plans.json", &real);
    }
}
