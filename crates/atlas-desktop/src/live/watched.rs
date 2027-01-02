//! The folders the live hub watches and the one watcher over them.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use notify::{RecursiveMode, Watcher};
use parking_lot::Mutex;

/// Events handled in one go: what piled up while the last ones were handled, each path once.
const BATCH: usize = 1024;

/// Where `remove` stands between two of its steps, for a test to start an `ensure` right there.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    TaskTaken,
    RootTaken,
}

#[cfg(test)]
type Hook = Box<dyn Fn(Step) + Send + Sync>;

/// Whether one of the watched folders themselves is no longer there: its project is to be listed as missing at once,
/// not at the next focus of the window.
pub(super) fn lost_a_root(paths: &[PathBuf], id_of: &dyn Fn(&Path) -> Option<String>) -> bool {
    paths.iter().any(|p| id_of(p).is_some() && !p.is_dir())
}

/// The watcher and what runs for each project, changed together under one lock.
struct Projects<T> {
    watcher: Option<notify::RecommendedWatcher>,
    running: HashMap<String, T>,
}

/// `watch()` and `unwatch()` wait for the watcher's thread: macOS joins it, Linux and Windows answer from it once it has
/// no event left. So that thread takes no lock and does no work: it queues the paths, and a thread of ours handles them.
/// `projects` is held for the whole of `ensure` and `remove`, so an `ensure` that starts during a `remove` runs after it
/// and its watch is the one left.
pub(super) struct WatchedRoots<T> {
    /// Root → id, for routing file-watch events.
    ids: Arc<Mutex<HashMap<PathBuf, String>>>,
    projects: Mutex<Projects<T>>,
    #[cfg(test)]
    hook: Mutex<Option<Hook>>,
}

impl<T> WatchedRoots<T> {
    /// `on_event` runs on a thread of its own with the changed paths and a lookup of the id watched at a root.
    /// `also` is a folder watched from the start.
    pub(super) fn new(
        also: Option<&Path>,
        mut on_event: impl FnMut(&[PathBuf], &dyn Fn(&Path) -> Option<String>) + Send + 'static,
    ) -> Self {
        let ids = Arc::new(Mutex::new(HashMap::<PathBuf, String>::new()));
        let routed = ids.clone();
        let (changed, changes) = mpsc::channel::<Vec<PathBuf>>();
        // Ends with the watcher, which owns the sender.
        std::thread::spawn(move || {
            while let Ok(first) = changes.recv() {
                let paths: HashSet<PathBuf> = std::iter::once(first)
                    .chain(changes.try_iter().take(BATCH))
                    .flatten()
                    .collect();
                let paths: Vec<PathBuf> = paths.into_iter().collect();
                on_event(&paths, &|root| routed.lock().get(root).cloned());
            }
        });
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            if !matches!(ev.kind, notify::EventKind::Access(_)) {
                let _ = changed.send(ev.paths);
            }
        })
        .ok()
        .map(|mut w| {
            if let Some(dir) = also {
                let _ = w.watch(dir, RecursiveMode::NonRecursive);
            }
            w
        });
        Self {
            ids,
            projects: Mutex::new(Projects {
                watcher,
                running: HashMap::new(),
            }),
            #[cfg(test)]
            hook: Mutex::default(),
        }
    }

    /// Watch `root` for `id` and keep what `start` returns until `remove`; nothing when `id` is already there.
    pub(super) fn ensure(&self, id: &str, root: &Path, start: impl FnOnce() -> T) {
        let mut projects = self.projects.lock();
        if projects.running.contains_key(id) {
            return;
        }
        self.ids.lock().insert(root.to_path_buf(), id.to_string());
        if let Some(w) = projects.watcher.as_mut() {
            let _ = w.watch(root, RecursiveMode::NonRecursive);
            // Only a main checkout has this, and only once it has had a linked worktree.
            let trees = root.join(".git").join("worktrees");
            if trees.is_dir() {
                let _ = w.watch(&trees, RecursiveMode::NonRecursive);
            }
        }
        projects.running.insert(id.to_string(), start());
    }

    /// Stop watching `id`; what its `ensure` started comes back to be stopped.
    pub(super) fn remove(&self, id: &str) -> Option<T> {
        let mut projects = self.projects.lock();
        let task = projects.running.remove(id);
        #[cfg(test)]
        self.step(Step::TaskTaken);
        let root = {
            let mut ids = self.ids.lock();
            let root = ids.iter().find(|(_, v)| *v == id).map(|(k, _)| k.clone());
            root.inspect(|root| {
                ids.remove(root);
            })
        };
        #[cfg(test)]
        self.step(Step::RootTaken);
        if let (Some(root), Some(w)) = (root, projects.watcher.as_mut()) {
            let _ = w.unwatch(&root);
            let _ = w.unwatch(&root.join(".git").join("worktrees"));
        }
        task
    }

    #[cfg(test)]
    fn step(&self, step: Step) {
        if let Some(hook) = self.hook.lock().as_ref() {
            hook(step);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::scaling::HANG;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    /// Two watched folders, one of them (`busy`) written to all the time, over the real watcher of this OS.
    struct Rig {
        _dir: tempfile::TempDir,
        busy: PathBuf,
        other: PathBuf,
        watched: Arc<WatchedRoots<()>>,
        /// Events the callback routed to a watched id.
        routed: Arc<AtomicUsize>,
        stop: Arc<AtomicBool>,
    }

    fn rig() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let root = atlas_core::paths::canonical(dir.path()).unwrap();
        let (busy, other) = (root.join("busy"), root.join("other"));
        std::fs::create_dir_all(&busy).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let routed = Arc::new(AtomicUsize::new(0));
        let seen = routed.clone();
        let watched = Arc::new(WatchedRoots::new(None, move |paths, id_of| {
            // What the hub's callback does besides the lookup: it reads the registry file and emits to the page.
            std::thread::sleep(Duration::from_millis(1));
            for p in paths {
                if p.parent().and_then(id_of).is_some() {
                    seen.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
        watched.ensure("busy", &busy, || ());
        let stop = Arc::new(AtomicBool::new(false));
        let (stopped, file) = (stop.clone(), busy.join("atlas.yaml"));
        std::thread::spawn(move || {
            for n in 0.. {
                if stopped.load(Ordering::SeqCst) || std::fs::write(&file, n.to_string()).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        });
        Rig {
            _dir: dir,
            busy,
            other,
            watched,
            routed,
            stop,
        }
    }

    #[test]
    fn a_project_folder_moved_away_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let home = atlas_core::paths::canonical(dir.path()).unwrap();
        let project = home.join("shop");
        std::fs::create_dir_all(&project).unwrap();
        let (noticed, lost) = mpsc::channel();
        let watched = WatchedRoots::new(None, move |paths, id_of| {
            if lost_a_root(paths, id_of) {
                let _ = noticed.send(());
            }
        });
        watched.ensure("shop", &project, || ());
        // The watcher is up once a change inside is delivered; only then is the move sure to be seen.
        std::thread::sleep(Duration::from_millis(300));
        std::fs::rename(&project, home.join("elsewhere")).unwrap();
        assert!(
            lost.recv_timeout(HANG).is_ok(),
            "the project's folder left and nothing said so"
        );
    }

    /// Returns once the watcher delivers again, so what follows happens with its callback busy.
    fn next_event(routed: &AtomicUsize) {
        let before = routed.load(Ordering::SeqCst);
        while routed.load(Ordering::SeqCst) == before {
            std::thread::sleep(Duration::from_micros(100));
        }
    }

    /// Runs `work` on threads of their own and fails, instead of blocking the suite, when they do not all end.
    fn ends(rig: &Rig, work: Vec<Box<dyn FnOnce() + Send>>) {
        let (done, finished) = mpsc::channel();
        let threads = work.len();
        for w in work {
            let done = done.clone();
            std::thread::spawn(move || {
                w();
                let _ = done.send(());
            });
        }
        for _ in 0..threads {
            assert!(
                finished.recv_timeout(HANG).is_ok(),
                "watching and unwatching projects hung for {HANG:?}: watch() and unwatch() wait for the watcher's \
                 thread, which is busy or waits for a lock ({} changes routed)",
                rig.routed.load(Ordering::SeqCst)
            );
        }
    }

    // The app froze for good twice (`live_resync` on the main thread, `projects_remove` on a worker): a project was
    // removed while the lock the file watcher's callback takes was held, and `unwatch` joined the watcher's thread.
    #[test]
    fn a_project_is_removed_or_reloaded_while_files_change() {
        let r = rig();
        let (hub, routed, busy, other) = (
            r.watched.clone(),
            r.routed.clone(),
            r.busy.clone(),
            r.other.clone(),
        );
        ends(
            &r,
            vec![Box::new(move || {
                for _ in 0..50 {
                    // `projects_remove`
                    hub.ensure("other", &other, || ());
                    next_event(&routed);
                    hub.remove("other");
                    // `live_resync`
                    next_event(&routed);
                    hub.remove("busy");
                    hub.ensure("busy", &busy, || ());
                }
            })],
        );
        r.stop.store(true, Ordering::SeqCst);
    }

    // On Linux and Windows the watcher's thread answers `watch()` and `unwatch()` only between events, so handling them
    // there held a reload up for as long as files changed faster than they were handled (CI, 2026-12-26).
    #[test]
    fn handling_a_change_never_holds_up_adding_or_removing_a_project() {
        let r = rig();
        let (entered, inside) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let watched = Arc::new(WatchedRoots::new(None, move |_, _| {
            let _ = entered.send(());
            let _ = held.recv();
        }));
        watched.ensure("busy", &r.busy, || ());
        inside.recv_timeout(HANG).expect("a first change");
        let (hub, other) = (watched, r.other.clone());
        ends(
            &r,
            vec![Box::new(move || {
                hub.ensure("other", &other, || ());
                hub.remove("other");
                hub.remove("busy");
            })],
        );
        drop(release);
        r.stop.store(true, Ordering::SeqCst);
    }

    /// A reload's `ensure` starts when the `remove` before it stands at `at`: it has to be what is left.
    fn reload_lands_at(at: Step) {
        let r = rig();
        next_event(&r.routed);
        let (hub, busy) = (r.watched.clone(), r.busy.clone());
        let (done, ensured) = mpsc::channel();
        let ensured = Arc::new(Mutex::new(ensured));
        let landed = ensured.clone();
        *r.watched.hook.lock() = Some(Box::new(move |step| {
            if step != at {
                return;
            }
            let (hub, busy, done) = (hub.clone(), busy.clone(), done.clone());
            std::thread::spawn(move || {
                hub.ensure("busy", &busy, || ());
                let _ = done.send(());
            });
            // Long enough for an `ensure` that can get in to finish; one kept out by the lock finishes after `remove`.
            let _ = landed.lock().recv_timeout(Duration::from_secs(2));
        }));
        let hub = r.watched.clone();
        ends(
            &r,
            vec![Box::new(move || {
                hub.remove("busy");
            })],
        );
        // Already taken by the hook when the `ensure` got in; otherwise it ends now that `remove` has.
        let _ = ensured.lock().recv_timeout(Duration::from_secs(2));
        let (before, deadline) = (
            r.routed.load(Ordering::SeqCst),
            std::time::Instant::now() + HANG,
        );
        while r.routed.load(Ordering::SeqCst) == before && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        r.stop.store(true, Ordering::SeqCst);
        assert!(
            r.routed.load(Ordering::SeqCst) > before,
            "an ensure that started while remove stood at {at:?} was undone by it: the project is not watched"
        );
    }

    #[test]
    fn a_reload_starting_once_the_task_is_dropped_stays_watched() {
        reload_lands_at(Step::TaskTaken);
    }

    #[test]
    fn a_reload_starting_once_the_root_is_forgotten_stays_watched() {
        reload_lands_at(Step::RootTaken);
    }
}
