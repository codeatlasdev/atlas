//! hostd and its keeper ([`crate::keeper`]): take back the terminals it holds when hostd starts, give it the ones it
//! does not hold yet, and put a new one in its place when it ends. Windows has no keeper (see `held_windows.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use super::{Hub, ServeOpts, idle_agent_on_exit};
use crate::keeper::{self, ANSWER, Entry, Keeper};
use crate::pty::Session;

/// The keeper as hostd found it when it started.
pub(super) struct Start {
    dir: PathBuf,
    program: PathBuf,
    /// `None`: it did not answer within [`ANSWER`].
    held: Option<Vec<Entry>>,
}

/// Start (or find) the keeper of `dir` and ask what it holds, never longer than a few seconds.
pub(super) async fn start(dir: &Path, program: PathBuf) -> Start {
    // Read before the first terminal: reading it sets it for a moment.
    crate::pty::umask();
    let d = dir.to_path_buf();
    let p = program.clone();
    let held = tokio::task::spawn_blocking(move || {
        let hello = keeper::ensure(&d, &p)?;
        let k = Keeper::at(&d);
        if hello.revision < keeper::REVISION {
            // A newer keeper takes over in place, its terminals and their exit codes with it.
            k.replace(&p)?;
            keeper::ensure(&d, &p)?;
        }
        let held = k.list()?;
        // Left from before an app update and holding nothing that runs: a new one answers to this app.
        if !keeper::same_identity(&d) && k.quit().is_ok() {
            keeper::ensure(&d, &p)?;
            return k.list();
        }
        Ok(held)
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|r| r);
    if let Err(e) = &held {
        // i18n-ignore: log
        eprintln!(
            "atlas hostd: the keeper does not answer ({e}): new terminals start without it until it does"
        );
    }
    Start {
        dir: dir.to_path_buf(),
        program,
        held: held.ok(),
    }
}

/// Add every terminal of the keeper that `sessions` lacks, until `until`; the rest is left for later.
pub(super) fn take_all(
    k: &Keeper,
    held: &[Entry],
    scroll_dir: &Path,
    helper: Option<&crate::crew::spawn::client::Client>,
    sessions: &mut HashMap<String, Arc<Session>>,
    until: Instant,
) -> bool {
    for e in held {
        // A program in pipes is not a terminal: whoever started it takes it back.
        if e.pipes || sessions.contains_key(&e.id) {
            continue;
        }
        if Instant::now() >= until {
            return false;
        }
        match Session::from_keeper(k, e, scroll_dir, helper) {
            Ok(Some(s)) => {
                sessions.insert(e.id.clone(), s);
            }
            Ok(None) => {}
            // i18n-ignore: log
            Err(err) => eprintln!("atlas hostd: could not take terminal {}: {err:#}", e.id),
        }
    }
    true
}

impl Start {
    /// Take the terminals back and say who owns each live one: the keeper for those it holds (they outlive this
    /// daemon), this daemon for the rest, after giving the keeper a copy of their masters.
    pub(super) fn adopt(
        &self,
        scroll_dir: &Path,
        helper: Option<&crate::crew::spawn::client::Client>,
        sessions: &mut HashMap<String, Arc<Session>>,
    ) {
        let Some(held) = &self.held else { return };
        let k = Keeper::at(&self.dir);
        take_all(
            &k,
            held,
            scroll_dir,
            helper,
            sessions,
            Instant::now() + ANSWER,
        );
        // Terminals that came from a predecessor without a keeper (a live upgrade from an older hostd).
        for s in sessions.values() {
            if !held.iter().any(|e| e.id == s.id) {
                s.park(&k);
            }
        }
    }

    /// Whether a terminal that was not adopted may still be running in a keeper that is slow to answer.
    pub(super) fn may_hold(&self) -> bool {
        self.held.is_none() && keeper::pid(&self.dir).is_some()
    }

    /// Keep watching: adopt what a slow keeper holds once it answers, and replace one that ends.
    pub(super) fn watch(self, hub: &Arc<Hub>, helper: Option<crate::crew::spawn::client::Client>) {
        let weak = Arc::downgrade(hub);
        let rt = tokio::runtime::Handle::current();
        std::thread::Builder::new()
            .name("keeper-watch".into())
            .spawn(move || {
                let _rt = rt.enter();
                watch(&self, &weak, helper.as_ref());
            })
            .expect("spawn the keeper watch thread");
    }
}

/// Every live terminal is owned by the keeper when it holds it, else by this daemon.
pub(super) fn own(dir: &Path, hub: &Hub) {
    let sessions = hub.sessions_snapshot();
    crate::pty::own_all(dir, &hub.scroll_dir, &sessions);
}

/// Wait out a keeper that does not answer, then take what it holds. Its terminals that were restored as
/// scrollback only are replaced by the live ones.
fn late(start: &Start, hub: &Weak<Hub>, helper: Option<&crate::crew::spawn::client::Client>) {
    let k = Keeper::at(&start.dir);
    let held = loop {
        if hub.strong_count() == 0 {
            return;
        }
        match k.list() {
            Ok(held) => break held,
            Err(_) if keeper::pid(&start.dir).is_none() => return,
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    };
    let Some(hub) = hub.upgrade() else { return };
    let mut taken = HashMap::new();
    {
        let sessions = hub.sessions.lock();
        for (id, s) in sessions.iter() {
            // Live ones stay; a cold one (no pid) gives way to the keeper's.
            if s.pid.is_some() {
                taken.insert(id.clone(), s.clone());
            }
        }
    }
    let had: Vec<String> = taken.keys().cloned().collect();
    take_all(
        &k,
        &held,
        &hub.scroll_dir,
        helper,
        &mut taken,
        Instant::now() + Duration::from_secs(60),
    );
    for (id, s) in taken {
        if had.contains(&id) {
            continue;
        }
        // The crew's recovery ran without it and resumed its task: two agents must not work on one task.
        let crewmate = s
            .meta
            .scope
            .pane_key
            .as_deref()
            .is_some_and(crate::crew::pane::is_crewmate_pane);
        idle_agent_on_exit(&hub, &s);
        if crewmate {
            tokio::spawn({
                let s = s.clone();
                async move { s.kill().await }
            });
        }
        hub.register_session(id, s);
    }
    // What started without it meanwhile.
    for s in hub.sessions_snapshot() {
        if !held.iter().any(|e| e.id == s.id) {
            s.park(&k);
        }
    }
    own(&start.dir, &hub);
}

fn watch(start: &Start, hub: &Weak<Hub>, helper: Option<&crate::crew::spawn::client::Client>) {
    if start.held.is_none() {
        late(start, hub, helper);
    }
    let k = Keeper::at(&start.dir);
    let mut replaced: Option<Instant> = None;
    while hub.strong_count() > 0 {
        let pid = k.hello().ok().map(|h| h.pid);
        if let Ok(wait) = k.watch() {
            wait();
            // It replaced itself in place (same pid): connect again.
            if pid.is_some() && k.hello().ok().map(|h| h.pid) == pid {
                continue;
            }
        }
        // Alive but not answering: it still holds what it held.
        if keeper::pid(&start.dir).is_some() {
            std::thread::sleep(Duration::from_secs(2));
            continue;
        }
        // Not this hostd's end: a daemon that is stopping asked its keeper to leave.
        if hub.upgrade().is_none_or(|h| h.is_closing()) {
            return;
        }
        // i18n-ignore: log
        eprintln!(
            "atlas hostd: the keeper ended: terminals keep running, but a crash of hostd now would end them. Starting another"
        );
        if let Some(hub) = hub.upgrade() {
            own(&start.dir, &hub);
        }
        // A keeper that dies over and over is not restarted in a loop.
        if replaced.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            std::thread::sleep(Duration::from_secs(30));
        }
        replaced = Some(Instant::now());
        match keeper::ensure(&start.dir, &start.program) {
            Ok(_) => {
                let Some(hub) = hub.upgrade() else { return };
                for s in hub.sessions_snapshot() {
                    s.park(&k);
                }
                own(&start.dir, &hub);
                // i18n-ignore: log
                eprintln!("atlas hostd: a new keeper holds the terminals");
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas hostd: could not start a keeper: {e}");
                std::thread::sleep(Duration::from_secs(30));
            }
        }
    }
}

/// Who holds the terminals of this daemon, for `serve_with`.
pub(super) struct Held {
    dir: PathBuf,
    start: Option<Start>,
    helper: Option<crate::crew::spawn::client::Client>,
    /// A keeper is used: a lab and a daemon not told of one have none.
    keeps: bool,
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
        let start = match program {
            Some(p) => Some(start(dir, p.clone()).await),
            None => None,
        };
        if let Some(s) = &start {
            s.adopt(scroll_dir, helper.as_ref(), sessions);
        }
        Self {
            dir: dir.to_path_buf(),
            keeps: start.is_some(),
            start,
            helper,
        }
    }

    /// Where a chat's engine is started so that it outlives this daemon.
    pub(super) fn chats_in(&self) -> Option<PathBuf> {
        self.keeps.then(|| self.dir.clone())
    }

    /// The scrollback `id` may belong to a program a silent keeper still runs: it is not shown as ended.
    pub(super) fn may_run(&self, scroll_dir: &Path, id: &str) -> bool {
        self.start.as_ref().is_some_and(Start::may_hold) && Session::saved_runs(id, scroll_dir)
    }

    pub(super) fn watch(&mut self, hub: &Arc<Hub>) {
        if let Some(s) = self.start.take() {
            s.watch(hub, self.helper.clone());
        }
    }

    /// Before a sweep: the keeper died and its watcher has not said so yet, so its terminals are this daemon's.
    pub(super) fn before_sweep(&self, hub: &Hub) {
        if self.keeps && keeper::died(&self.dir) {
            own(&self.dir, hub);
        }
    }

    /// A daemon that ends on purpose takes its keeper with it (refused while a program still runs).
    pub(super) fn quit(&self) {
        if self.keeps {
            let _ = Keeper::at(&self.dir).quit();
        }
    }
}
