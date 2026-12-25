//! The folders the live hub watches and the one watcher over them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use notify::{RecursiveMode, Watcher};
use parking_lot::Mutex;

/// Lock order, kept here: `watcher`, then `ids`. On macOS `watch()` and `unwatch()` stop and join the watcher's
/// thread, and that thread's callback takes `ids`: so `ids` is never held across them, and the callback holds no
/// lock while `on_event` runs.
pub(super) struct WatchedRoots {
    /// Root → id, for routing file-watch events.
    ids: Arc<Mutex<HashMap<PathBuf, String>>>,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

impl WatchedRoots {
    /// `on_event` runs on the watcher's thread with the changed paths and a lookup of the id watched at a root.
    /// `also` is a folder watched from the start.
    pub(super) fn new(
        also: Option<&Path>,
        mut on_event: impl FnMut(&[PathBuf], &dyn Fn(&Path) -> Option<String>) + Send + 'static,
    ) -> Self {
        let ids = Arc::new(Mutex::new(HashMap::<PathBuf, String>::new()));
        let routed = ids.clone();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(ev) = res else { return };
            if matches!(ev.kind, notify::EventKind::Access(_)) {
                return;
            }
            on_event(&ev.paths, &|root| routed.lock().get(root).cloned());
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
            watcher: Mutex::new(watcher),
        }
    }

    pub(super) fn add(&self, id: &str, root: &Path) {
        let mut watcher = self.watcher.lock();
        self.ids.lock().insert(root.to_path_buf(), id.to_string());
        if let Some(w) = watcher.as_mut() {
            let _ = w.watch(root, RecursiveMode::NonRecursive);
            // Only a main checkout has this, and only once it has had a linked worktree.
            let trees = root.join(".git").join("worktrees");
            if trees.is_dir() {
                let _ = w.watch(&trees, RecursiveMode::NonRecursive);
            }
        }
    }

    pub(super) fn remove(&self, id: &str) {
        let mut watcher = self.watcher.lock();
        let root = {
            let mut ids = self.ids.lock();
            let root = ids.iter().find(|(_, v)| *v == id).map(|(k, _)| k.clone());
            root.inspect(|root| {
                ids.remove(root);
            })
        };
        if let (Some(root), Some(w)) = (root, watcher.as_mut()) {
            let _ = w.unwatch(&root);
            let _ = w.unwatch(&root.join(".git").join("worktrees"));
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
        watched: Arc<WatchedRoots>,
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
        watched.add("busy", &busy);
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
                "watching and unwatching projects hung for {HANG:?}: a lock the watcher's callback takes is held \
                 across watch() or unwatch(), which join its thread ({} events routed)",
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
                    hub.add("other", &other);
                    next_event(&routed);
                    hub.remove("other");
                    // `live_resync`
                    next_event(&routed);
                    hub.remove("busy");
                    hub.add("busy", &busy);
                }
            })],
        );
        r.stop.store(true, Ordering::SeqCst);
    }

    // A reload that starts while the same project's unwatch is still running: the new watch has to be the one left.
    #[test]
    fn a_project_added_while_it_is_being_removed_stays_watched() {
        let r = rig();
        let reload = |hub: Arc<WatchedRoots>, busy: PathBuf| {
            Box::new(move || {
                for _ in 0..25 {
                    hub.remove("busy");
                    hub.add("busy", &busy);
                }
            }) as Box<dyn FnOnce() + Send>
        };
        ends(
            &r,
            vec![
                reload(r.watched.clone(), r.busy.clone()),
                reload(r.watched.clone(), r.busy.clone()),
            ],
        );
        let routed = r.routed.clone();
        ends(&r, vec![Box::new(move || next_event(&routed))]);
        r.stop.store(true, Ordering::SeqCst);
    }
}
