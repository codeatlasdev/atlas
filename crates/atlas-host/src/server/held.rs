//! hostd and its keeper ([`crate::keeper`]): take back the terminals it holds when hostd starts, and keep the two
//! agreeing afterwards. Whatever the keeper holds that predates this daemon is taken until it is here; whatever this
//! daemon holds and the keeper does not is parked there; a keeper that ends is replaced. Windows has no keeper (see
//! `held_windows.rs`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use super::{Hub, ServeOpts, idle_agent_on_exit};
use crate::keeper::{self, ANSWER, Entry, Keeper};
use crate::pty::Session;

/// How often the two are compared while nothing happens.
const TICK: Duration = Duration::from_secs(3);
/// A keeper that dies over and over is not restarted in a loop.
const AGAIN_AFTER: Duration = Duration::from_secs(30);

/// Start (or find) the keeper of `dir` and ask what it holds, never longer than a few seconds.
async fn start(dir: &Path, program: PathBuf) -> Option<Vec<Entry>> {
    // Read before the first terminal: reading it sets it for a moment.
    crate::pty::umask();
    let d = dir.to_path_buf();
    let held = tokio::task::spawn_blocking(move || {
        keeper::ensure(&d, &program)?;
        Keeper::at(&d).list()
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|r| r);
    if let Err(e) = &held {
        // i18n-ignore: log
        log_line!(
            "atlas hostd: the keeper does not answer ({e}): new terminals start without it until it does"
        );
    }
    held.ok()
}

/// A terminal the keeper holds that this daemon has yet to take back.
fn wanted(e: &Entry) -> bool {
    // Pipes are not terminals: whoever started one takes it back. An id this daemon already had is its own spawn,
    // or one the person closed.
    !e.pipes && (e.exited.is_none() || e.has_fd || !e.child) && !crate::pty::had(&e.id)
}

/// Take what is [`wanted`] into `sessions`, until `until`. Returns how many are still missing.
fn take(
    k: &Keeper,
    held: &[Entry],
    scroll_dir: &Path,
    helper: Option<&crate::crew::spawn::client::Client>,
    sessions: &mut HashMap<String, Arc<Session>>,
    until: Instant,
) -> u32 {
    let mut missing = 0;
    for e in held.iter().filter(|e| !e.pipes) {
        if sessions.contains_key(&e.id) || crate::pty::had(&e.id) {
            continue;
        }
        if Instant::now() >= until {
            missing += u32::from(wanted(e));
            continue;
        }
        match Session::from_keeper(k, e, scroll_dir, helper) {
            Ok(Some(s)) => {
                sessions.insert(e.id.clone(), s);
            }
            Ok(None) => {}
            Err(err) => {
                missing += u32::from(wanted(e));
                // i18n-ignore: log
                log_line!("atlas hostd: could not take terminal {} yet: {err:#}", e.id);
            }
        }
    }
    missing
}

/// Who holds the terminals of this daemon, for `serve_with`.
pub(super) struct Held {
    dir: PathBuf,
    /// The `atlas` that runs as the keeper; `None`: a lab, or a daemon not told of one.
    program: Option<PathBuf>,
    helper: Option<crate::crew::spawn::client::Client>,
    /// What the keeper listed at the start; `None`: it did not answer.
    listed: Option<Vec<Entry>>,
    missing: u32,
}

impl Held {
    /// Start the keeper, take back what it holds into `sessions` and record who owns each terminal.
    pub(super) async fn begin(
        dir: &Path,
        scroll_dir: &Path,
        program: Option<&PathBuf>,
        opts: &ServeOpts,
        sessions: &mut HashMap<String, Arc<Session>>,
    ) -> Self {
        let helper = opts
            .isolation
            .as_ref()
            .map(|i| crate::crew::spawn::client::Client::at(&i.socket));
        let mut held = Self {
            dir: dir.to_path_buf(),
            program: program.cloned(),
            helper,
            listed: None,
            missing: 0,
        };
        let Some(program) = program else {
            return held;
        };
        held.listed = start(dir, program.clone()).await;
        if let Some(list) = &held.listed {
            let k = Keeper::at(dir);
            held.missing = take(
                &k,
                list,
                scroll_dir,
                held.helper.as_ref(),
                sessions,
                Instant::now() + ANSWER,
            );
            // Terminals that came from a predecessor without a keeper (a live upgrade from an older hostd).
            for s in sessions.values() {
                if !list.iter().any(|e| e.id == s.id) {
                    s.park(&k);
                }
            }
        }
        held
    }

    /// Where a chat's engine is started so that it outlives this daemon.
    pub(super) fn chats_in(&self) -> Option<PathBuf> {
        self.program.is_some().then(|| self.dir.clone())
    }

    /// The scrollback `id` may belong to a program that is still to be taken back: it is not shown as ended.
    pub(super) fn may_run(&self, scroll_dir: &Path, id: &str) -> bool {
        match &self.listed {
            Some(list) => list.iter().any(|e| e.id == id && wanted(e)),
            None => {
                self.program.is_some()
                    && keeper::pid(&self.dir).is_some()
                    && !Session::saved_ended(id, scroll_dir)
            }
        }
    }

    /// Keep the two agreeing for as long as the daemon serves.
    pub(super) fn watch(&mut self, hub: &Arc<Hub>) {
        let Some(program) = self.program.clone() else {
            return;
        };
        let mut watcher = Watcher {
            dir: self.dir.clone(),
            program,
            helper: self.helper.clone(),
            hidden: self.listed.is_none() || self.missing > 0,
            started: None,
            replaced: false,
            renewed: false,
            stale: false,
        };
        hub.keeper_missing.store(self.missing, Ordering::Relaxed);
        let weak = Arc::downgrade(hub);
        let rt = tokio::runtime::Handle::current();
        std::thread::Builder::new()
            .name("keeper-watch".into())
            .spawn(move || {
                let _rt = rt.enter();
                watcher.run(&weak);
            })
            .expect("spawn the keeper watch thread");
    }

    /// A daemon that ends on purpose takes its keeper with it (refused while a program still runs). Of a login that is
    /// over nothing stays: the next daemon would find that keeper and start its terminals there.
    pub(super) fn quit(&self, login_ended: bool) {
        if self.program.is_none() {
            return;
        }
        if login_ended {
            keeper::end(&self.dir);
        } else {
            let _ = Keeper::at(&self.dir).quit();
        }
    }
}

struct Watcher {
    dir: PathBuf,
    program: PathBuf,
    helper: Option<crate::crew::spawn::client::Client>,
    /// The keeper did not answer at the start: scrollbacks of ended terminals may still be to restore.
    hidden: bool,
    /// When this daemon last had to start another keeper.
    started: Option<Instant>,
    replaced: bool,
    /// A keeper of another app was exchanged for one this daemon started: another would answer to the same one.
    renewed: bool,
    /// The registry could not be written: it still names the wrong holder.
    stale: bool,
}

impl Watcher {
    fn run(&mut self, hub: &Weak<Hub>) {
        let k = Keeper::at(&self.dir);
        let mut link: Option<keeper::Watch> = None;
        loop {
            // Watched first, so that an end between the comparison and the wait is not missed.
            if link.is_none() {
                link = k.watch().ok();
            }
            {
                let Some(hub) = hub.upgrade() else { return };
                // Not this hostd's business any more: a stopping one asked its keeper to leave.
                if hub.is_closing() {
                    return;
                }
                // It runs and its socket does not answer (the file was removed): with no hostd connected it listens
                // again, so let go of the link.
                if !self.agree(&k, &hub) {
                    link = None;
                    drop(hub);
                    std::thread::sleep(TICK);
                    continue;
                }
            }
            match &mut link {
                Some(w) => {
                    if w.ended(TICK) {
                        link = None;
                    }
                }
                None => std::thread::sleep(TICK),
            }
        }
    }

    /// `false`: the keeper did not answer.
    fn agree(&mut self, k: &Keeper, hub: &Arc<Hub>) -> bool {
        if keeper::pid(&self.dir).is_none() && !self.restart(hub) {
            return true;
        }
        let Ok(held) = k.list() else { return false };
        k.retry_forgets();
        let mut taken = hub.sessions.lock().clone();
        let had = taken.len();
        // One of these closed while the others are taken must not come back.
        let before: HashSet<String> = taken.keys().cloned().collect();
        let missing = take(
            k,
            &held,
            &hub.scroll_dir,
            self.helper.as_ref(),
            &mut taken,
            Instant::now() + ANSWER,
        );
        let mut changed = taken.len() != had;
        for (id, s) in taken {
            if before.contains(&id) || hub.sessions.lock().contains_key(&id) {
                continue;
            }
            idle_agent_on_exit(hub, &s);
            // The crew's recovery ran without it and resumed its task: two agents must not work on one task.
            let crewmate = s
                .meta
                .scope
                .pane_key
                .as_deref()
                .is_some_and(crate::crew::pane::is_crewmate_pane);
            if crewmate {
                tokio::spawn({
                    let s = s.clone();
                    async move { s.kill().await }
                });
            }
            hub.register_session(id.clone(), s);
            crate::close::resume_one(hub, &id);
        }
        if held.is_empty()
            && had > 0
            && let Some(ms) = keeper::fault("PARK_MS")
        {
            std::thread::sleep(Duration::from_millis(ms));
        }
        for s in hub.sessions_snapshot() {
            if s.exited().is_none() && !held.iter().any(|e| e.id == s.id) {
                changed |= s.park(k);
            }
        }
        crate::chat::park(hub, k, &held);
        // Should this keeper die now, what it still holds ended, and its scrollback is to be shown.
        self.hidden |= missing > 0;
        if self.hidden && missing == 0 {
            self.restore_ended(&held, hub);
        }
        hub.keeper_missing.store(missing, Ordering::Relaxed);
        if changed || self.stale {
            self.own(hub);
        }
        if missing == 0 {
            self.renew(k, &held, hub);
        }
        true
    }

    /// The scrollbacks left unshown while the keeper was silent, now that it says which of them still run.
    fn restore_ended(&mut self, held: &[Entry], hub: &Hub) {
        let Ok(dir) = std::fs::read_dir(&hub.scroll_dir) else {
            return;
        };
        for p in dir.flatten().map(|e| e.path()) {
            if p.extension().is_some_and(|x| x == "bin")
                && let Some(id) = p.file_stem().and_then(|s| s.to_str())
                && !held.iter().any(|e| e.id == id)
                && !crate::pty::had(id)
                && let Some(s) = Session::cold(id, &hub.scroll_dir)
            {
                hub.register_session(id.to_string(), s);
            }
        }
        self.hidden = false;
    }

    /// Only once everything it holds is here: a newer program takes an older keeper over, and one left from before
    /// an app update, with nothing left to say, is replaced.
    fn renew(&mut self, k: &Keeper, held: &[Entry], hub: &Hub) {
        if !self.replaced && k.hello().is_ok_and(|h| h.revision < keeper::REVISION) {
            self.replaced = true;
            if let Err(e) = k.replace(&self.program) {
                // i18n-ignore: log
                log_line!("atlas hostd: could not replace the keeper: {e}");
            }
        }
        if self.renewed || keeper::same_identity(&self.dir) {
            return;
        }
        // Not asked to quit under the lock every request takes: it refuses while a program runs.
        let all_said = {
            let sessions = hub.sessions.lock();
            held.iter().all(|e| {
                e.exited.is_some() && !e.has_fd && !e.pipes && sessions.contains_key(&e.id)
            })
        };
        if all_said && k.quit().is_ok() {
            self.renewed = true;
            let _ = keeper::ensure(&self.dir, &self.program);
        }
    }

    fn own(&mut self, hub: &Hub) {
        self.stale = !crate::pty::own_all(&self.dir, &hub.scroll_dir, &hub.sessions_snapshot());
    }

    /// The keeper ended: say so and start another. `false`: none runs.
    fn restart(&mut self, hub: &Hub) -> bool {
        if self.started.is_some_and(|t| t.elapsed() < AGAIN_AFTER) {
            return false;
        }
        // i18n-ignore: log
        log_line!(
            "atlas hostd: the keeper ended: terminals keep running, but a crash of hostd now would end them. Starting another"
        );
        self.started = Some(Instant::now());
        // The new one first: a registry that cannot be written makes the records wait, never the terminals.
        match keeper::ensure(&self.dir, &self.program) {
            Ok(_) => {
                // i18n-ignore: log
                log_line!("atlas hostd: a new keeper holds the terminals");
                true
            }
            Err(e) => {
                // i18n-ignore: log
                log_line!("atlas hostd: could not start a keeper: {e}");
                self.own(hub);
                false
            }
        }
    }
}
