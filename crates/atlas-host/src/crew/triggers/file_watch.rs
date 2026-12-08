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
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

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

fn debounce() -> Duration {
    #[cfg(test)]
    if let Some(d) = *TEST_FILE_DEBOUNCE.lock() {
        return d;
    }
    Duration::from_secs(5)
}

/// What a running watcher was started from. A trigger whose fingerprint differs from its watcher's
/// (or that is gone, or disabled) has that watcher stopped; a new or changed one is started.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Fingerprint {
    path: String,
    glob: Option<String>,
    prompt: String,
    own: Vec<PathBuf>,
}

/// The watchers that should run now: every enabled `File` trigger of every crewmate, by
/// `crewmate:trigger` key. A deleted crewmate or trigger is simply absent.
fn desired(
    crewmates: &[crate::crew::store::Crewmate],
    own_trees: impl Fn(&crate::crew::store::Crewmate) -> Vec<PathBuf>,
) -> HashMap<String, Fingerprint> {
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
                        own: own_trees(crewmate),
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

pub(super) async fn run(hub_weak: Weak<Hub>) {
    let mut watchers: HashMap<String, (Fingerprint, JoinHandle<()>)> = HashMap::new();
    // Initial pass, then a rescan every 2 minutes: it picks up triggers added after startup and
    // follows edits, disables and deletes.
    let mut interval = tokio::time::interval(rescan_every());
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let Some(hub) = hub_weak.upgrade() else { break };
        rescan(&hub, &hub_weak, &mut watchers);
    }
    for (_, (_, handle)) in watchers {
        handle.abort();
    }
}

fn rescan(
    hub: &Arc<Hub>,
    hub_weak: &Weak<Hub>,
    watchers: &mut HashMap<String, (Fingerprint, JoinHandle<()>)>,
) {
    let crewmates = hub.crew.store.list_crewmates();
    let want = desired(&crewmates, |c| own_trees(hub, c));
    let running: HashMap<String, Fingerprint> = watchers
        .iter()
        .map(|(k, (fp, _))| (k.clone(), fp.clone()))
        .collect();
    let (stop, start) = plan(&running, &want);
    for key in stop {
        if let Some((_, handle)) = watchers.remove(&key) {
            handle.abort();
        }
    }
    for key in start {
        let fp = want[&key].clone();
        let (crewmate_id, trigger_id) = key.split_once(':').expect("a crewmate:trigger key");
        let filter = Filter::new(fp.glob.as_deref(), &fp.path, fp.own.clone());
        let handle = spawn_watcher(
            hub_weak.clone(),
            crewmate_id.to_string(),
            trigger_id.to_string(),
            fp.path.clone(),
            filter,
        );
        watchers.insert(key, (fp, handle));
    }
}

/// Whether the trigger is, as it is stored now, still an enabled file trigger: a watcher must not fire a trigger
/// that was removed, disabled or changed to another kind since the last rescan.
fn still_watching(hub: &Hub, crewmate_id: &str, trigger_id: &str) -> bool {
    hub.crew.store.load_crewmate(crewmate_id).is_ok_and(|c| {
        c.triggers
            .iter()
            .any(|t| t.id == trigger_id && t.enabled && matches!(t.kind, TriggerKind::File { .. }))
    })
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

    pub(super) fn accepts(&self, changed: &Path) -> bool {
        if self.own.iter().any(|t| changed.starts_with(t)) {
            return false;
        }
        let Some(g) = &self.glob else { return true };
        let below = changed.strip_prefix(&self.root).unwrap_or(changed);
        g.matcher.is_match(below)
            || (g.by_name
                && changed
                    .file_name()
                    .is_some_and(|n| g.matcher.is_match(Path::new(n))))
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

fn spawn_watcher(
    hub_weak: Weak<Hub>,
    crewmate_id: String,
    trigger_id: String,
    path: String,
    filter: Filter,
) -> JoinHandle<()> {
    let watch_path = PathBuf::from(&path);
    let (tx_cb, rx) = mpsc::unbounded_channel::<String>();
    let watcher_result = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res
            && changes(&ev.kind)
        {
            for p in ev.paths {
                let _ = tx_cb.send(p.to_string_lossy().to_string());
            }
        }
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
                #[cfg(all(test, unix))]
                let _watching = WatchingGuard::start(format!("{crewmate_id}:{trigger_id}"));
                notify_loop(hub_weak, crewmate_id, trigger_id, rx, filter).await;
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("triggers/file: notify init failed ({e}), using 30 s poll");
                poll_fallback(hub_weak, crewmate_id, trigger_id, path, filter).await;
            }
        }
    })
}

/// Receive change events, debounce 5 s, then fire.
async fn notify_loop(
    hub_weak: Weak<Hub>,
    crewmate_id: String,
    trigger_id: String,
    mut rx: mpsc::UnboundedReceiver<String>,
    filter: Filter,
) {
    loop {
        // Wait for the first change event that counts.
        let changed = match rx.recv().await {
            Some(p) if filter.accepts(Path::new(&p)) => p,
            Some(_) => continue,
            None => return,
        };
        // Debounce: absorb further events (5 s; test-overridable).
        tokio::time::sleep(debounce()).await;
        let mut last = changed;
        while let Ok(p) = rx.try_recv() {
            if filter.accepts(Path::new(&p)) {
                last = p;
            }
        }
        let Some(hub) = hub_weak.upgrade() else {
            return;
        };
        if !still_watching(&hub, &crewmate_id, &trigger_id) {
            continue;
        }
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
    filter: Filter,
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
            if !filter.accepts(Path::new(&path)) {
                continue;
            }
            if !still_watching(&hub, &crewmate_id, &trigger_id) {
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
        let own = |_: &crate::crew::store::Crewmate| vec![PathBuf::from("/own")];
        let (mut stop, mut start) = plan(&desired(before, own), &desired(after, own));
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
    fn a_changed_path_or_own_tree_restarts_the_watcher() {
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
        let before = desired(&c, |_| vec![PathBuf::from("/own")]);
        let after = desired(&c, |_| vec![PathBuf::from("/own"), PathBuf::from("/other")]);
        assert_eq!(
            plan(&before, &after),
            (vec!["a:f1".to_string()], vec!["a:f1".to_string()])
        );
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
