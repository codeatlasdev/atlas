//! File-change trigger watcher using `notify`.
//!
//! One watcher task runs per enabled `File` trigger. Falls back to 30 s polling
//! if `notify` fails to initialise or the path does not yet exist.
//! A rescan every 2 minutes starts new triggers and stops the watcher of one that was deleted,
//! disabled or edited (the edited one restarts from its new definition).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use notify::{RecursiveMode, Watcher};
use tokio::task::JoinHandle;

// Only the Unix e2e tests use it (`crew/tests/file_watch.rs` is `cfg(unix)`).
#[cfg(all(test, unix))]
pub(crate) use super::file_look::TEST_FILE_REPLAY_CAP;
use super::file_look::{SLACK, changed_since, replay_cap, untouched_since};
use crate::crew::store::TriggerKind;
use crate::server::Hub;

/// Test-only: how often the rescan runs instead of every 2 minutes.
#[cfg(test)]
pub(crate) static TEST_FILE_RESCAN: parking_lot::Mutex<Option<Duration>> =
    parking_lot::Mutex::new(None);

/// Test-only: the debounce window instead of 5 s.
#[cfg(test)]
pub(crate) static TEST_FILE_DEBOUNCE: parking_lot::Mutex<Option<Duration>> =
    parking_lot::Mutex::new(None);

/// Test-only: while set, the notify callback drops every event, as a backend that delivers late (a loaded runner) or
/// not at all (the gap between an aborted watcher and the stream of the next one) does.
#[cfg(test)]
pub(crate) static TEST_FILE_BLIND: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Test-only: while set, the notify callback delivers what a loaded macOS stream delivers for a write it could not
/// report per file: one rescan event (`user dropped`) that names the watched folder, and nothing else (#1052).
#[cfg(test)]
pub(crate) static TEST_FILE_COALESCE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Test-only: per `crewmate:trigger` key, how many notify watchers have started watching (`.0`) and
/// how many are alive now (`.1`). A change made before `.0` reaches a count is not seen by that
/// watcher, so a test awaits the count instead of writing until something fires.
#[cfg(all(test, unix))]
static TEST_WATCHING: parking_lot::Mutex<Option<HashMap<String, (u64, u64)>>> =
    parking_lot::Mutex::new(None);

/// `(started, alive)` of the watchers of `key` (`crewmate:trigger`).
#[cfg(all(test, unix))]
pub(crate) fn test_watching(key: &str) -> (u64, u64) {
    TEST_WATCHING
        .lock()
        .as_ref()
        .and_then(|m| m.get(key).copied())
        .unwrap_or((0, 0))
}

/// Counts a watcher as alive from the moment it watches until its task ends or is aborted.
#[cfg(all(test, unix))]
struct WatchingGuard(String);

#[cfg(all(test, unix))]
impl WatchingGuard {
    fn start(key: String) -> Self {
        let mut map = TEST_WATCHING.lock();
        let e = map
            .get_or_insert_with(HashMap::new)
            .entry(key.clone())
            .or_default();
        e.0 += 1;
        e.1 += 1;
        Self(key)
    }
}

#[cfg(all(test, unix))]
impl Drop for WatchingGuard {
    fn drop(&mut self) {
        if let Some(e) = TEST_WATCHING
            .lock()
            .as_mut()
            .and_then(|m| m.get_mut(&self.0))
        {
            e.1 -= 1;
        }
    }
}

fn rescan_every() -> Duration {
    #[cfg(test)]
    if let Some(d) = *TEST_FILE_RESCAN.lock() {
        return d;
    }
    Duration::from_secs(120)
}

/// The debounce window the product runs.
const DEBOUNCE: Duration = Duration::from_secs(5);

fn debounce() -> Duration {
    #[cfg(test)]
    if let Some(d) = *TEST_FILE_DEBOUNCE.lock() {
        return d;
    }
    DEBOUNCE
}

/// What a running watcher was started from. A trigger whose fingerprint differs from its watcher's
/// (or that is gone, or disabled) has that watcher stopped; a new or changed one is started. The crewmate's own
/// trees are not part of it: the first task creates its work tree, which is no edit of the trigger, and a restart
/// aborts the debounce of a change made just before and misses one made while it restarts. They are read when a
/// change fires (`notify_loop`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fingerprint {
    path: String,
    glob: Option<String>,
    prompt: String,
}

/// The watchers that should run now: every enabled `File` trigger of every crewmate, by
/// `crewmate:trigger` key. A deleted crewmate or trigger is simply absent.
fn desired(crewmates: &[crate::crew::store::Crewmate]) -> HashMap<String, Fingerprint> {
    let mut out = HashMap::new();
    for crewmate in crewmates {
        for trigger in &crewmate.triggers {
            if !trigger.enabled {
                continue;
            }
            if let TriggerKind::File { path, glob } = &trigger.kind {
                out.insert(
                    format!("{}:{}", crewmate.id, trigger.id),
                    Fingerprint {
                        path: path.clone(),
                        glob: glob.clone(),
                        prompt: trigger.prompt.clone(),
                    },
                );
            }
        }
    }
    out
}

/// What a rescan does: the keys whose watcher stops (gone, disabled or changed) and the ones that
/// start (new or changed). A key in both is a restart; one in neither is kept.
fn plan(
    running: &HashMap<String, Fingerprint>,
    desired: &HashMap<String, Fingerprint>,
) -> (Vec<String>, Vec<String>) {
    let stop = running
        .iter()
        .filter(|(k, fp)| desired.get(*k) != Some(*fp))
        .map(|(k, _)| k.clone())
        .collect();
    let start = desired
        .iter()
        .filter(|(k, fp)| running.get(*k) != Some(*fp))
        .map(|(k, _)| k.clone())
        .collect();
    (stop, start)
}

/// A running watcher: what it was started from, its task, and the changes it has seen and not fired yet.
type Running = (Fingerprint, JoinHandle<()>, Arc<Pending>);

/// The changes a watcher has seen and not fired yet (they wait out the debounce here, not in the task), so a restart
/// for a real edit of the trigger hands them to the new watcher instead of losing them with the aborted one. Every
/// change is kept whatever the glob: the new glob may match what the old one did not.
struct Pending {
    events: parking_lot::Mutex<Vec<String>>,
    /// When the trigger began to watch this folder.
    began: SystemTime,
    /// The last moment every change under the path was either delivered or fired: the start of the first watcher,
    /// then each fire. A watcher restarted for an edit looks at what changed since (`replay`): the backend may have
    /// delivered the old watcher's last changes late, and its stream of the next one starts from "now".
    synced: parking_lot::Mutex<SystemTime>,
    /// What fired lately and when: a file's change time can lie within `SLACK` before the sync its own fire made, and
    /// a replay must not fire it a second time.
    fired: parking_lot::Mutex<std::collections::HashMap<String, SystemTime>>,
    /// How long a fire is remembered: a backend's late report of a fired write comes within a few windows.
    remember: Duration,
    /// When the latest change came in: a window does not end while changes are still arriving (a backend reports one
    /// write in two batches a moment apart, and a handed-over change starts a window earlier than its writer expects).
    last: parking_lot::Mutex<Option<std::time::Instant>>,
    /// The backend said it dropped events (a rescan): something under the path changed, and which file is unknown.
    rescan: std::sync::atomic::AtomicBool,
    wake: tokio::sync::Notify,
}

impl Default for Pending {
    fn default() -> Self {
        let began = SystemTime::now();
        Self {
            events: Default::default(),
            began,
            synced: parking_lot::Mutex::new(began),
            fired: Default::default(),
            // The product's window, never `debounce()`: a test's shorter window is a process-wide setting, and a late
            // report of a fired write comes later under load, not sooner because the window is short (#1080).
            remember: (DEBOUNCE * 4).max(SLACK * 4),
            last: Default::default(),
            rescan: Default::default(),
            wake: Default::default(),
        }
    }
}

/// The most changes kept while one debounce window runs; the newest win (the last change that counts fires).
const PENDING_MAX: usize = 4096;

impl Pending {
    fn push(&self, path: String) {
        *self.last.lock() = Some(std::time::Instant::now());
        {
            let mut e = self.events.lock();
            if e.last() != Some(&path) {
                if e.len() >= PENDING_MAX {
                    e.drain(..PENDING_MAX / 2);
                }
                e.push(path);
            }
        }
        self.wake.notify_one();
    }

    /// The changes to fire. A change whose file was fired lately and has not been written since is the backend
    /// reporting that write again, late (macOS reports a write in a second batch, tens to hundreds of milliseconds
    /// after the first, more under load): it is not a new change, so it must not open a second window and a second task.
    fn take(&self) -> Vec<String> {
        let now = SystemTime::now();
        *self.synced.lock() = now;
        let mut taken = std::mem::take(&mut *self.events.lock());
        // macOS tells a new stream of what was written just before it, late: that was there when the trigger began.
        taken.retain(|p| !untouched_since(Path::new(p), self.began - SLACK));
        let mut fired = self.fired.lock();
        fired.retain(|_, at| now.duration_since(*at).is_ok_and(|d| d < self.remember));
        taken.retain(|p| {
            !fired.get(p).is_some_and(|at| {
                // tree-access: a path under the one the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
                std::fs::symlink_metadata(p)
                    .and_then(|m| m.modified())
                    .is_ok_and(|changed| changed <= *at)
            })
        });
        for p in &taken {
            // The backend also reports the folder a change is in, at times a window later: that is the same change.
            if let Some(dir) = Path::new(p).parent() {
                fired.insert(dir.to_string_lossy().into_owned(), now);
            }
            fired.insert(p.clone(), now);
        }
        taken
    }

    /// Add the files under `root` that changed after the last sync (less a little for a file system whose clock runs
    /// behind the wall clock). A file that fired and has not changed since is not here again.
    /// `Some(entries read)` when the look stopped at the cap, so what it did not reach is missing.
    fn replay(&self, root: &Path) -> Option<usize> {
        let since = *self.synced.lock() - SLACK;
        let scan = changed_since(root, since, replay_cap());
        for (changed, p) in scan.found {
            let fired = self.fired.lock().get(&p).is_some_and(|at| changed <= *at);
            if !fired && !self.events.lock().contains(&p) {
                self.push(p);
            }
        }
        scan.truncated
    }

    /// Whether all there is names folders: something in them changed, and which file is not said yet.
    fn only_folders(&self) -> bool {
        // tree-access: a path under the one the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
        self.events.lock().iter().all(|p| Path::new(p).is_dir())
    }

    /// The backend dropped events: a look under the path is due before the window fires.
    fn request_rescan(&self) {
        *self.last.lock() = Some(std::time::Instant::now());
        self.rescan.store(true, std::sync::atomic::Ordering::SeqCst);
        self.wake.notify_one();
    }

    /// Whether a look under the path is due; asking clears it.
    fn take_rescan(&self) -> bool {
        self.rescan.swap(false, std::sync::atomic::Ordering::SeqCst)
    }

    /// How long since the latest change came in.
    fn quiet_for(&self) -> Duration {
        self.last.lock().map_or(Duration::MAX, |t| t.elapsed())
    }

    /// Wait until there is a change, or the backend says it dropped some.
    async fn any(&self) {
        while self.events.lock().is_empty()
            && !self.rescan.load(std::sync::atomic::Ordering::SeqCst)
        {
            self.wake.notified().await;
        }
    }
}

pub(super) async fn run(hub_weak: Weak<Hub>) {
    let mut watchers: HashMap<String, Running> = HashMap::new();
    // Initial pass, then a rescan every 2 minutes: it picks up triggers added after startup and
    // follows edits, disables and deletes.
    let mut interval = tokio::time::interval(rescan_every());
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let Some(hub) = hub_weak.upgrade() else { break };
        rescan(&hub, &hub_weak, &mut watchers);
    }
    for (_, (_, handle, _)) in watchers {
        handle.abort();
    }
}

fn rescan(hub: &Arc<Hub>, hub_weak: &Weak<Hub>, watchers: &mut HashMap<String, Running>) {
    let crewmates = hub.crew.store.list_crewmates();
    let want = desired(&crewmates);
    let running: HashMap<String, Fingerprint> = watchers
        .iter()
        .map(|(k, (fp, _, _))| (k.clone(), fp.clone()))
        .collect();
    let (stop, start) = plan(&running, &want);
    // What a watcher stopped for an edit had seen and not fired: the new one gets it (unless the watched path itself
    // changed, which makes it another folder's changes).
    let mut carried: HashMap<String, Arc<Pending>> = HashMap::new();
    for key in stop {
        if let Some((old, handle, pending)) = watchers.remove(&key) {
            handle.abort();
            if want.get(&key).is_some_and(|w| w.path == old.path) {
                carried.insert(key, pending);
            }
        }
    }
    for key in start {
        let fp = want[&key].clone();
        let (crewmate_id, trigger_id) = key.split_once(':').expect("a crewmate:trigger key");
        // The trees as they are now; `notify_loop` reads them again when a change fires.
        let own = crewmates
            .iter()
            .find(|c| c.id == crewmate_id)
            .map(|c| own_trees(hub, c))
            .unwrap_or_default();
        let filter = Filter::new(fp.glob.as_deref(), &fp.path, own);
        let carried_over = carried.remove(&key);
        let replay = carried_over.is_some();
        let pending = carried_over.unwrap_or_default();
        let handle = spawn_watcher(
            hub_weak.clone(),
            crewmate_id.to_string(),
            trigger_id.to_string(),
            fp.path.clone(),
            filter,
            pending.clone(),
            replay,
        );
        watchers.insert(key, (fp, handle, pending));
    }
}

/// The crewmate as stored now when the trigger is still an enabled file trigger, else `None`: a watcher must not fire a
/// trigger that was removed, disabled or changed to another kind since the last rescan. (The gate reads the prompt.)
fn live(hub: &Hub, crewmate_id: &str, trigger_id: &str) -> Option<crate::crew::store::Crewmate> {
    let crewmate = hub.crew.store.load_crewmate(crewmate_id).ok()?;
    crewmate
        .triggers
        .iter()
        .any(|t| t.id == trigger_id && t.enabled && matches!(t.kind, TriggerKind::File { .. }))
        .then_some(crewmate)
}

/// Which changes under a watched path start a task: the ones that match the trigger's `glob` (against
/// the path below the watched one; a glob without `/` matches the file name at any depth, so `*.md`
/// is every Markdown file), and never one inside the crewmate's own work tree: its own edits would
/// start the task that makes the next edit.
pub(super) struct Filter {
    root: PathBuf,
    glob: Option<Glob>,
    own: Vec<PathBuf>,
}

struct Glob {
    matcher: globset::GlobMatcher,
    by_name: bool,
}

impl Filter {
    /// A `glob` that does not parse matches nothing: a typo must not turn into "fire on everything".
    pub(super) fn new(glob: Option<&str>, root: &str, own: Vec<PathBuf>) -> Self {
        let glob = glob.filter(|g| !g.is_empty()).map(|g| {
            let matcher = globset::GlobBuilder::new(g)
                .literal_separator(true)
                .build()
                // i18n-ignore: log
                .inspect_err(|e| eprintln!("triggers/file: glob {g:?} is not valid ({e})"))
                .ok();
            (g, matcher)
        });
        Self {
            root: PathBuf::from(root),
            glob: glob.map(|(g, m)| Glob {
                // No match is possible for an invalid glob: the empty set.
                matcher: m.map(|m| m.compile_matcher()).unwrap_or_else(never),
                by_name: !g.contains('/'),
            }),
            own,
        }
    }

    /// The folders a change in which never fires, as they are now.
    pub(super) fn set_own(&mut self, own: Vec<PathBuf>) {
        self.own = own;
    }

    /// The last of `changes` that counts, against the trees as set now. A change of the watched folder itself counts
    /// only when nothing more specific does: a batch of `[only.txt, watched]` is the change of `only.txt` (#1052).
    pub(super) fn last_that_counts(&self, changes: &[String]) -> Option<String> {
        let mut counting = changes.iter().rev().filter(|p| self.accepts(Path::new(p)));
        let last = counting.next()?;
        if Path::new(last) != self.root {
            return Some(last.clone());
        }
        Some(
            counting
                .find(|p| Path::new(p) != self.root)
                .unwrap_or(last)
                .clone(),
        )
    }

    /// Whether `changed` matches the trigger's glob; the trees are for [`Self::accepts`].
    fn matches_glob(&self, changed: &Path) -> bool {
        let Some(g) = &self.glob else { return true };
        let below = changed.strip_prefix(&self.root).unwrap_or(changed);
        g.matcher.is_match(below)
            || (g.by_name
                && changed
                    .file_name()
                    .is_some_and(|n| g.matcher.is_match(Path::new(n))))
    }

    pub(super) fn accepts(&self, changed: &Path) -> bool {
        !self.own.iter().any(|t| changed.starts_with(t)) && self.matches_glob(changed)
    }
}

/// A matcher that matches no path.
fn never() -> globset::GlobMatcher {
    // A path never contains a NUL, so this literal matches nothing.
    globset::Glob::new("\0")
        .expect("a literal pattern")
        .compile_matcher()
}

/// The folders the crewmate's agent writes in: its `work/` (a Git project's worktree) and the
/// directory it runs in, resolved the way the runner does it.
fn own_trees(hub: &Hub, crewmate: &crate::crew::store::Crewmate) -> Vec<PathBuf> {
    // A crewmate that runs as its own Linux user works in its own folder, not in the crew home.
    let iso = hub.crew.store.isolated(&crewmate.id);
    let mut trees = vec![crate::crew::project::task_tree(
        &hub.crew.dir,
        &crewmate.id,
        None,
        iso.as_ref(),
    )];
    if let Ok(dir) =
        crate::crew::project::current_work_dir(&hub.crew.dir, crewmate, None, iso.as_ref())
    {
        trees.push(dir);
    }
    trees
}

/// Whether an event is a change of the tree. A read is not: on Linux, `notify` reports the watched
/// folder being opened and closed, which a watcher's own start (it walks the folder to watch its
/// subfolders) causes, so a restart of the watcher (an edit, or the work tree the first task creates)
/// would start a task naming the folder itself, one second after the file's task (#859).
fn changes(kind: &notify::EventKind) -> bool {
    !matches!(kind, notify::EventKind::Access(_))
}

/// What the backend delivers goes into `pending`. A rescan event (the backend dropped events, which a loaded macOS
/// stream does, #1052) names the watched folder but says nothing of what changed in it: it is no change of the folder,
/// it makes the window look under the folder for what changed (`Pending::replay`).
fn deliver(pending: &Pending, res: notify::Result<notify::Event>) {
    let Ok(ev) = res else { return };
    if ev.need_rescan() {
        pending.request_rescan();
    } else if changes(&ev.kind) {
        for p in ev.paths {
            pending.push(p.to_string_lossy().to_string());
        }
    }
}

fn spawn_watcher(
    hub_weak: Weak<Hub>,
    crewmate_id: String,
    trigger_id: String,
    path: String,
    filter: Filter,
    pending: Arc<Pending>,
    replay: bool,
) -> JoinHandle<()> {
    let watch_path = PathBuf::from(&path);
    let seen = pending.clone();
    #[cfg(test)]
    let coalesced_root = watch_path.clone();
    let watcher_result = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        #[cfg(test)]
        if TEST_FILE_BLIND.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        #[cfg(test)]
        let res = if TEST_FILE_COALESCE.load(std::sync::atomic::Ordering::SeqCst) {
            Ok(notify::Event::new(notify::EventKind::Other)
                .set_flag(notify::event::Flag::Rescan)
                .add_path(coalesced_root.clone()))
        } else {
            res
        };
        deliver(&seen, res);
    });

    tokio::spawn(async move {
        match watcher_result {
            Ok(mut watcher) => {
                if watcher
                    .watch(&watch_path, RecursiveMode::Recursive)
                    .is_err()
                {
                    // Path not accessible yet — use poll fallback.
                    poll_fallback(hub_weak, crewmate_id, trigger_id, path, filter).await;
                    return;
                }
                // Keep watcher alive for the duration of the task.
                let _watcher = watcher;
                // A restart for an edit: what changed since the old watcher was last caught up may have been
                // delivered late to it, or in the gap before this stream started, and would be lost.
                if replay {
                    replay_under(&hub_weak, &crewmate_id, &trigger_id, &pending, &watch_path).await;
                }
                #[cfg(all(test, unix))]
                let _watching = WatchingGuard::start(format!("{crewmate_id}:{trigger_id}"));
                notify_loop(
                    hub_weak,
                    crewmate_id,
                    trigger_id,
                    pending,
                    filter,
                    watch_path,
                )
                .await;
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("triggers/file: notify init failed ({e}), using 30 s poll");
                poll_fallback(hub_weak, crewmate_id, trigger_id, path, filter).await;
            }
        }
    })
}

/// Look under `root` for what changed since the last sync and add it to `pending`. A look that stopped at its cap
/// missed what lies beyond it: the owner is told, once.
async fn replay_under(
    hub_weak: &Weak<Hub>,
    crewmate_id: &str,
    trigger_id: &str,
    pending: &Arc<Pending>,
    root: &Path,
) {
    let (seen, dir) = (pending.clone(), root.to_path_buf());
    let cut = tokio::task::spawn_blocking(move || seen.replay(&dir))
        .await
        .ok()
        .flatten();
    if let (Some(scanned), Some(hub)) = (cut, hub_weak.upgrade()) {
        hub.crew.audit.record(
            Some(crewmate_id),
            "file_watch_replay_truncated",
            serde_json::json!({"trigger_id": trigger_id, "path": root, "scanned": scanned}),
        );
    }
}

/// Wait for changes, debounce 5 s, then fire. The changes wait in `pending` (shared with a restarted watcher), judged
/// only when they fire: by the glob the trigger has then, against the crewmate's own trees as they are then (the first
/// task creates its work tree after the watcher started).
async fn notify_loop(
    hub_weak: Weak<Hub>,
    crewmate_id: String,
    trigger_id: String,
    pending: Arc<Pending>,
    mut filter: Filter,
    root: PathBuf,
) {
    loop {
        pending.any().await;
        // Debounce: absorb further events (5 s; test-overridable).
        let window = debounce();
        tokio::time::sleep(window).await;
        // Not while changes are still arriving: wait until a whole window passes without one, at most one more window
        // (a backend reports one write in batches up to ~100 ms apart, and a window may start long before the write).
        let end = std::time::Instant::now() + window;
        while pending.quiet_for() < window && std::time::Instant::now() < end {
            tokio::time::sleep(window / 8).await;
        }
        // The backend dropped events during the window, or named a folder only: which files changed is read from it.
        if pending.take_rescan() || pending.only_folders() {
            replay_under(&hub_weak, &crewmate_id, &trigger_id, &pending, &root).await;
        }
        let seen = pending.take();
        let Some(hub) = hub_weak.upgrade() else {
            return;
        };
        let Some(crewmate) = live(&hub, &crewmate_id, &trigger_id) else {
            continue;
        };
        filter.set_own(own_trees(&hub, &crewmate));
        let Some(last) = filter.last_that_counts(&seen) else {
            continue;
        };
        super::gate::gate(
            &hub,
            &crewmate_id,
            &trigger_id,
            crate::crew::now_s(),
            super::gate::Event::own(super::gate::Kind::File, &last),
        );
    }
}

/// Fall back to polling the path's mtime every 30 s.
async fn poll_fallback(
    hub_weak: Weak<Hub>,
    crewmate_id: String,
    trigger_id: String,
    path: String,
    mut filter: Filter,
) {
    // tree-access: a path the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
    let mut last_mtime: Option<SystemTime> = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok());
    let mut interval = tokio::time::interval(Duration::from_secs(30));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let Some(hub) = hub_weak.upgrade() else {
            return;
        };
        // tree-access: a path the owner confirmed in the trigger card (L3 in docs/crew.md, not covered)
        let mtime = std::fs::metadata(&path)
            .ok()
            .and_then(|m| m.modified().ok());
        if mtime.is_some() && mtime != last_mtime {
            last_mtime = mtime;
            // The poll only sees the watched path itself, so it is the path the filter judges.
            let Some(crewmate) = live(&hub, &crewmate_id, &trigger_id) else {
                continue;
            };
            filter.set_own(own_trees(&hub, &crewmate));
            if !filter.accepts(Path::new(&path)) {
                continue;
            }
            super::gate::gate(
                &hub,
                &crewmate_id,
                &trigger_id,
                crate::crew::now_s(),
                super::gate::Event::own(super::gate::Kind::File, &path),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // #859: the backend reports one write twice, the second time after the window fired; that is no new change. A
    // write after the fire is one.
    #[test]
    fn a_write_the_backend_reports_again_after_it_fired_is_not_a_new_change() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "one").unwrap();
        let p = file.display().to_string();
        let pending = Pending::default();
        pending.push(p.clone());
        assert_eq!(pending.take(), vec![p.clone()]);
        pending.push(p.clone());
        assert!(pending.take().is_empty(), "the same write, reported late");
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&file, "two").unwrap();
        pending.push(p.clone());
        assert_eq!(pending.take(), vec![p], "a write after the fire fires");
    }

    // The gate of 2026-12-30: a trigger created a moment after its folder's files were written fired for one of them. macOS
    // tells a new stream of writes from just before it. A file moved in afterwards keeps its old times and is a change.
    #[cfg(unix)]
    #[test]
    fn what_was_there_before_the_trigger_is_no_change_and_what_is_moved_in_is() {
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for d in [&dir, &outside] {
            std::fs::write(d.path().join("old.md"), "x").unwrap();
        }
        std::thread::sleep(SLACK * 2);
        let pending = Pending::default();
        let path = |name: &str| dir.path().join(name).display().to_string();
        pending.push(path("old.md"));
        assert!(pending.take().is_empty(), "written before the trigger");
        std::fs::rename(outside.path().join("old.md"), dir.path().join("moved.md")).unwrap();
        std::fs::write(dir.path().join("old.md"), "y").unwrap();
        for name in ["moved.md", "old.md", "deleted.md"] {
            pending.push(path(name));
        }
        assert_eq!(
            pending.take(),
            ["moved.md", "old.md", "deleted.md"].map(path)
        );
    }

    // One write is one task, however the backend tells it: the file and then, a window later, the folder it is in; or the
    // folder first. A folder that changed again since is a change.
    #[test]
    fn a_folder_reported_apart_from_its_file_is_the_same_change() {
        let dir = tempfile::tempdir().unwrap();
        let (root, file) = (dir.path(), dir.path().join("a.txt"));
        let name = |p: &Path| p.display().to_string();
        let pending = Pending::default();
        std::fs::write(&file, "x").unwrap();
        pending.push(name(&file));
        assert_eq!(pending.take(), [name(&file)]);
        pending.push(name(root));
        assert!(pending.take().is_empty(), "the folder of what fired");

        std::thread::sleep(Duration::from_millis(20));
        let next = root.join("b.txt");
        std::fs::write(&next, "y").unwrap();
        pending.push(name(root));
        assert!(pending.only_folders());
        pending.replay(root);
        assert!(pending.take().contains(&name(&next)), "the file it means");
        pending.push(name(&next));
        assert!(pending.take().is_empty(), "the file, reported last");
    }

    // #859: a restart's replay fires a file from its change time, and the backend then reports that same write as a
    // live event well after the 200 ms the fire was remembered for (a loaded machine: 0.3 s and more). One write, one task.
    #[test]
    fn a_replayed_write_the_backend_reports_late_is_not_fired_twice() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("race.txt");
        let pending = Pending::default();
        std::fs::write(&file, "x").unwrap();
        let p = file.display().to_string();
        pending.replay(dir.path());
        assert_eq!(
            pending.take(),
            vec![p.clone()],
            "the replay finds the write"
        );
        std::thread::sleep(Duration::from_millis(300));
        pending.push(p);
        assert!(
            pending.take().is_empty(),
            "the live report of the same write"
        );
    }

    // #1080: the integration tests run a 200 ms window, process-wide, and a loaded machine reports a write late by a
    // second and more (measured: a write fired twice, 1 s apart). The memory of a fire is the product's whatever window
    // a test runs, so that report is still the same write.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_late_report_is_remembered_whatever_window_a_test_runs() {
        // Every test that sets the window holds this lock for its whole run.
        let _lock = crate::crew::runner::TEST_BIN_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let before = TEST_FILE_DEBOUNCE
            .lock()
            .replace(Duration::from_millis(200));
        let pending = Pending::default();
        *TEST_FILE_DEBOUNCE.lock() = before;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("late.txt");
        std::fs::write(&file, "x").unwrap();
        let p = file.display().to_string();
        pending.push(p.clone());
        assert_eq!(pending.take(), vec![p.clone()]);
        // Past 4 windows of 200 ms.
        tokio::time::sleep(Duration::from_millis(900)).await;
        pending.push(p);
        assert!(
            pending.take().is_empty(),
            "the same write, reported a second late"
        );
    }

    // A look that reaches its cap says how far it got, and keeps what it found until then.
    #[test]
    fn a_look_stops_at_its_cap_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..5 {
            std::fs::write(dir.path().join(format!("f{i}")), "x").unwrap();
        }
        let all = changed_since(dir.path(), SystemTime::UNIX_EPOCH, 100);
        assert_eq!((all.found.len(), all.truncated), (5, None));
        let part = changed_since(dir.path(), SystemTime::UNIX_EPOCH, 3);
        assert_eq!((part.found.len(), part.truncated), (3, Some(3)));
        let exact = changed_since(dir.path(), SystemTime::UNIX_EPOCH, 5);
        assert_eq!(
            (exact.found.len(), exact.truncated),
            (5, None),
            "a folder of exactly the cap is complete"
        );
    }

    fn crewmate(id: &str, triggers: serde_json::Value) -> crate::crew::store::Crewmate {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": "n", "role": "", "agent": "claude", "approval": "ask",
            "created_at": 0, "triggers": triggers,
        }))
        .unwrap()
    }

    fn file_trigger(glob: &str, prompt: &str, enabled: bool) -> serde_json::Value {
        serde_json::json!({
            "id": "f1", "enabled": enabled, "prompt": prompt,
            "kind": {"type": "file", "path": "/watched", "glob": glob},
        })
    }

    /// The rescan of `crewmates` against the watchers that run `before`: (stopped, started), sorted.
    fn rescan_of(
        before: &[crate::crew::store::Crewmate],
        after: &[crate::crew::store::Crewmate],
    ) -> (Vec<String>, Vec<String>) {
        let (mut stop, mut start) = plan(&desired(before), &desired(after));
        stop.sort();
        start.sort();
        (stop, start)
    }

    #[test]
    fn an_unchanged_trigger_keeps_its_watcher() {
        let c = [crewmate(
            "a",
            serde_json::json!([file_trigger("*.md", "p", true)]),
        )];
        assert_eq!(rescan_of(&c, &c), (vec![], vec![]));
    }

    #[test]
    fn a_new_trigger_starts_and_a_non_file_one_never_does() {
        let none = [crewmate("a", serde_json::json!([]))];
        let with = [crewmate(
            "a",
            serde_json::json!([
                file_trigger("*.md", "p", true),
                {"id": "i", "enabled": true, "prompt": "x", "kind": {"type": "interval", "every_secs": 60}},
            ]),
        )];
        assert_eq!(rescan_of(&none, &with), (vec![], vec!["a:f1".to_string()]));
    }

    #[test]
    fn an_edited_glob_or_prompt_restarts_the_watcher() {
        let old = [crewmate(
            "a",
            serde_json::json!([file_trigger("*.md", "p", true)]),
        )];
        for edited in [
            file_trigger("*.txt", "p", true),
            file_trigger("*.md", "q", true),
        ] {
            let new = [crewmate("a", serde_json::json!([edited]))];
            assert_eq!(
                rescan_of(&old, &new),
                (vec!["a:f1".to_string()], vec!["a:f1".to_string()])
            );
        }
    }

    #[test]
    fn a_changed_path_restarts_the_watcher() {
        let c = [crewmate(
            "a",
            serde_json::json!([file_trigger("*.md", "p", true)]),
        )];
        let mut moved = c.clone();
        moved[0].triggers[0].kind = TriggerKind::File {
            path: "/elsewhere".into(),
            glob: Some("*.md".into()),
        };
        assert_eq!(
            rescan_of(&c, &moved),
            (vec!["a:f1".to_string()], vec!["a:f1".to_string()])
        );
    }

    // What a fire acts on: the last change that counts, judged against the trees as they are when it fires (the first
    // task of a crewmate creates its work tree after its watcher started, and it must never fire the trigger).
    #[test]
    fn the_last_change_that_counts_is_judged_by_the_trees_at_fire_time() {
        let seen = ["/watched/a.md", "/own/work/x.md", "/watched/b.txt"].map(String::from);
        let mut f = Filter::new(Some("*.md"), "/watched", vec![]);
        // The work tree is not one of the trees the watcher started with: its change is the last that counts.
        assert_eq!(
            f.last_that_counts(&seen[..2]),
            Some("/own/work/x.md".to_string())
        );
        f.set_own(vec![PathBuf::from("/own/work")]);
        assert_eq!(
            f.last_that_counts(&seen[..2]),
            Some("/watched/a.md".to_string())
        );
        assert_eq!(f.last_that_counts(&seen[1..2]), None);
    }

    // #1052: one batch held the file and the watched folder (`[only.txt, watched]`); the trigger named the folder.
    #[test]
    fn a_change_of_the_watched_folder_counts_only_when_nothing_more_specific_changed() {
        let f = Filter::new(None, "/watched", vec![]);
        let seen = ["/watched/only.txt", "/watched"].map(String::from);
        assert_eq!(
            f.last_that_counts(&seen),
            Some("/watched/only.txt".to_string())
        );
        assert_eq!(
            f.last_that_counts(&seen[1..]),
            Some("/watched".to_string()),
            "alone, the folder is the change"
        );
        // A more specific change the glob refuses does not hide the folder's own.
        let md = Filter::new(Some("*.md"), "/watched", vec![]);
        assert_eq!(md.last_that_counts(&seen), None);
    }

    // #1052: a rescan event (the backend dropped events) names the watched folder but is no change of the folder.
    #[test]
    fn a_rescan_event_is_not_a_change_of_the_folder_it_names() {
        let pending = Pending::default();
        let ev = notify::Event::new(notify::EventKind::Other)
            .set_flag(notify::event::Flag::Rescan)
            .add_path(PathBuf::from("/watched"));
        deliver(&pending, Ok(ev));
        assert!(pending.take().is_empty());
        assert!(pending.take_rescan(), "but a look under the folder is due");
        assert!(!pending.take_rescan(), "once");
    }

    #[test]
    fn a_disabled_removed_or_deleted_trigger_stops_without_restarting() {
        let on = [crewmate(
            "a",
            serde_json::json!([file_trigger("*.md", "p", true)]),
        )];
        let stopped = (vec!["a:f1".to_string()], vec![]);
        let off = [crewmate(
            "a",
            serde_json::json!([file_trigger("*.md", "p", false)]),
        )];
        assert_eq!(rescan_of(&on, &off), stopped);
        let removed = [crewmate("a", serde_json::json!([]))];
        assert_eq!(rescan_of(&on, &removed), stopped);
        // The crewmate itself is deleted: it is no longer listed at all.
        assert_eq!(rescan_of(&on, &[]), stopped);
    }

    // Regression (#859): a Linux watcher saw the open and close of its own watched folder (caused by
    // its own start) and started a task naming the folder, a second task for one change.
    #[test]
    fn a_read_of_the_watched_folder_is_not_a_change() {
        use notify::EventKind::{Access, Create, Modify, Remove};
        use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};
        for read in [
            Access(AccessKind::Open(AccessMode::Any)),
            Access(AccessKind::Close(AccessMode::Read)),
            Access(AccessKind::Any),
        ] {
            assert!(!changes(&read), "{read:?}");
        }
        for change in [
            Create(CreateKind::File),
            Modify(ModifyKind::Any),
            Remove(RemoveKind::File),
            // A write closed for writing is also reported as a modification by the same backends.
            notify::EventKind::Any,
        ] {
            assert!(changes(&change), "{change:?}");
        }
    }

    fn filter(glob: Option<&str>, own: &[&str]) -> Filter {
        Filter::new(glob, "/watched", own.iter().map(PathBuf::from).collect())
    }

    // Regression (#294): the `glob` field of a file trigger was never read, so `*.md` fired on a `.rs` change.
    #[test]
    fn a_glob_without_a_slash_matches_the_file_name_at_any_depth() {
        let f = filter(Some("*.md"), &[]);
        assert!(f.accepts(Path::new("/watched/README.md")));
        assert!(f.accepts(Path::new("/watched/docs/deep/guide.md")));
        assert!(!f.accepts(Path::new("/watched/src/main.rs")));
        assert!(!f.accepts(Path::new("/watched/README.md.bak")));
    }

    #[test]
    fn a_glob_with_a_slash_is_relative_to_the_watched_path() {
        let f = filter(Some("docs/*.md"), &[]);
        assert!(f.accepts(Path::new("/watched/docs/a.md")));
        assert!(
            !f.accepts(Path::new("/watched/docs/deep/a.md")),
            "* stops at /"
        );
        assert!(!f.accepts(Path::new("/watched/a.md")));
    }

    #[test]
    fn no_glob_or_an_empty_one_accepts_everything_and_a_broken_one_nothing() {
        for g in [None, Some("")] {
            assert!(filter(g, &[]).accepts(Path::new("/watched/anything.rs")));
        }
        let broken = filter(Some("[unclosed"), &[]);
        assert!(!broken.accepts(Path::new("/watched/anything.rs")));
        assert!(!broken.accepts(Path::new("/watched/[unclosed")));
    }

    // Regression (#294): a trigger on the crewmate's own work tree fired on the edits its own task made.
    #[test]
    fn a_change_inside_the_crewmates_own_work_tree_never_fires() {
        let f = filter(None, &["/watched/crew/me/work"]);
        assert!(!f.accepts(Path::new("/watched/crew/me/work/src/lib.rs")));
        assert!(f.accepts(Path::new("/watched/crew/other/work/src/lib.rs")));
        assert!(
            f.accepts(Path::new("/watched/crew/me/work-notes.md")),
            "a sibling name is not inside it"
        );
        // Also with a glob that would otherwise match.
        let f = filter(Some("*.rs"), &["/watched/crew/me/work"]);
        assert!(!f.accepts(Path::new("/watched/crew/me/work/src/lib.rs")));
    }
}
