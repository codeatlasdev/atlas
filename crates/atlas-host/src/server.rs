//! The daemon: singleton lock, socket, per-connection dispatch.

use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use atlas_core::ipc;
use atlas_core::machine::recorder::Flight;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use notify::{RecursiveMode, Watcher};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc, oneshot};

pub(crate) use crate::lines::{LongLine, read_line};
use crate::lines::{read_request, too_long};
use crate::care::{self, Care, Part};
use crate::paths;
use crate::protocol::{self, Hello, HostCmd, MAX_LINE_BYTES, Request};
use crate::pty::{Out, Session};

/// How often hostd records the descendants of its terminals and checks whether an owner died
/// (one process-table read, a registry read and exact-pid probes); with the 3 s SIGTERM grace an
/// orphan is gone within 10 s. It is also the macOS window: a process that forks and daemonizes
/// between two records escapes (`atlas_core::hygiene`).
const OWNER_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
/// Every Nth check is a full sweep (process table and registered dir caps) even with no orphan
/// root: about once a minute. The first check is full too (a restart after a crash).
const FULL_SWEEP_EVERY: u32 = 30;

/// How long a new connection gets to send its hello. A client sends it at once; a socket that
/// stays silent is closed, so idle connections cannot pile up (#304).
const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// Connections allowed to wait for their hello at once. A newer one closes the oldest waiting, so a
/// real client is always admitted however many idle sockets are open (#304).
const MAX_PENDING_HELLOS: usize = 64;
/// The error a connection gets when it sent no hello in time, and when a newer connection pushed it
/// out of the pending cap. Neither is a token mismatch (`unauthorized`): the daemon is alive.
pub const ERR_HELLO_TIMEOUT: &str = "hello timeout";
pub const ERR_BUSY: &str = "hostd busy";

/// Connections that have not authenticated yet, oldest first.
#[derive(Default)]
struct Pending(Mutex<std::collections::VecDeque<(u64, oneshot::Sender<()>)>>);

impl Pending {
    /// Register connection `id`; the receiver fires when a newer connection pushed it out.
    fn enter(&self, id: u64) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        let mut q = self.0.lock();
        q.push_back((id, tx));
        if q.len() > MAX_PENDING_HELLOS
            && let Some((_, oldest)) = q.pop_front()
        {
            let _ = oldest.send(());
        }
        rx
    }

    fn leave(&self, id: u64) {
        self.0.lock().retain(|(i, _)| *i != id);
    }
}

pub(crate) struct Hub {
    pub(crate) sessions: Mutex<HashMap<String, Arc<Session>>>,
    scroll_dir: PathBuf,
    /// Read by the Unix live upgrade only.
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) dir: PathBuf,
    started: Instant,
    token: String,
    next_conn: AtomicU64,
    pending: Pending,
    hello_timeout: Duration,
    stop: Notify,
    /// Set once the daemon is stopping, under the `sessions` lock that `kill_all` snapshots the sessions with
    /// and [`Hub::register_session`] registers one under: a session registered after that was not killed, so the
    /// registration refuses it (`false`) and its starter ends it.
    closing: AtomicBool,
    /// Held (shared) by whoever spawns an agent across its spawn and `register_session`, so [`Hub::sessions_to_hand`] never
    /// sees the one in between. Never held across an await.
    pub(crate) spawning: parking_lot::RwLock<()>,
    /// Signalled once the successor has taken the ptys: `serve` returns without killing.
    handed_off: Arc<Notify>,
    /// Serializes `upgrade` calls; `true` once a successor has taken over (see `upgrade::run`).
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) upgraded: tokio::sync::Mutex<bool>,
    /// The upgrade clients were told about (`crate::upgrade::announce`).
    pub(crate) upgrading: crate::upgrade::Announced,
    /// The locked pid file; its fd travels to the successor on upgrade. Held for the lock
    /// alone on Windows.
    #[cfg_attr(windows, allow(dead_code))]
    lock: std::fs::File,
    /// Language servers (lazy: nothing runs until a document is opened).
    pub(crate) lsp: atlas_lsp::Manager,
    /// Live connections' outgoing queues: LSP pushes are broadcast to all of them.
    pub(crate) subscribers: Mutex<HashMap<u64, Out>>,
    /// What each connection asked to be pushed besides what every client gets (`push_wants`, #696): the capabilities
    /// it named, by connection id. A connection that never asked is not in it.
    wants: Mutex<HashMap<u64, std::collections::HashSet<&'static str>>>,
    /// The connections that asked for `crew_sync` and were refused a push because their queue was full: each is told
    /// with a `crew_resync` once it has room (#709).
    lost: Mutex<std::collections::HashSet<u64>>,
    /// Who a connection is when it is not the desktop or the CLI: `phone:<node id>` for a paired phone's
    /// session. The crew audit names the answerer of an approval with it (`origin_of`).
    conn_origins: Mutex<HashMap<u64, String>>,
    /// Open LSP documents → the connection that opened them last. A connection that drops
    /// without `lsp_close` has its documents closed, so idle servers can shut down; a document
    /// re-opened by a reconnected client now belongs to the new connection.
    pub(crate) lsp_docs: Mutex<HashMap<String, u64>>,
    /// Coding-agent state per pane (hook-fed); changes are pushed as `agent_status`.
    pub(crate) agents: Arc<crate::agents::AgentHub>,
    /// Atlas Mobile: identity, paired phones, pairing codes (`crate::mobile`).
    pub(crate) mobile: Arc<crate::mobile::Mobile>,
    /// Crewmate runner: manages crewmate definitions, task queues, push/telegram delivery.
    pub(crate) crew: Arc<crate::crew::CrewHub>,
    /// The chats of the project's own agents (`crate::chat`).
    #[allow(
        dead_code,
        reason = "read by the chat commands, which `crate::chat` declares"
    )]
    pub(crate) chat: crate::chat::Chats,
    /// Whether this daemon was started as a crew server (`ATLAS_CREW_HOST=1`).
    pub(crate) crew_host: bool,
    /// `Some` when this is the lab lane's shadow daemon (`atlas hostd --lab`): it mirrors and
    /// forwards to the main hostd instead of owning terminals (`crate::lab`).
    pub(crate) lab: Option<Arc<crate::lab::Lab>>,
    /// The desktop's registry dir (`<registry>/desktop/projects.json`).
    registry: PathBuf,
    /// Crewmate computers relayed to Atlas Mobile.
    pub(crate) crew_relay: Arc<crate::crew::relay::CrewRelay>,
    /// The desktop's control socket: an agent a phone starts opens a tab there when the app is running.
    desktop: atlas_core::desktop_ctl::Endpoint,
    /// `atlas update` driven from a phone (`crate::update`).
    pub(crate) update: crate::update::Update,
    /// What hostd knows about its own health (`crate::care`).
    pub(crate) care: Arc<Care>,
}

impl Hub {
    /// A hub on `dir` that listens on nothing and starts nothing: no socket, no hook server, no ticker, no Telegram, relay
    /// or push, no phone link. The crew dry run's hub (`crew::dry_run`, #708): its runner, gate and approval code are
    /// the real ones, and nothing outside `dir` can be reached through it.
    pub(crate) fn scratch(dir: &Path) -> Result<Arc<Hub>> {
        std::fs::create_dir_all(dir)?;
        let lock = lock_pid(dir)?;
        let scroll_dir = paths::scrollback_dir(dir);
        std::fs::create_dir_all(&scroll_dir)?;
        let (lsp_tx, _lsp_rx) = mpsc::channel(1);
        let hub = Arc::new(Hub {
            sessions: Mutex::new(HashMap::new()),
            scroll_dir,
            dir: dir.to_path_buf(),
            started: Instant::now(),
            token: String::new(),
            next_conn: AtomicU64::new(1),
            pending: Pending::default(),
            hello_timeout: HELLO_TIMEOUT,
            stop: Notify::new(),
            closing: AtomicBool::new(false),
            spawning: parking_lot::RwLock::new(()),
            handed_off: Arc::new(Notify::new()),
            upgraded: tokio::sync::Mutex::new(false),
            upgrading: Default::default(),
            lock,
            lsp: atlas_lsp::Manager::new(dir, atlas_lsp::Config::default(), lsp_tx),
            subscribers: Mutex::new(HashMap::new()),
            wants: Mutex::new(HashMap::new()),
            lost: Mutex::new(Default::default()),
            conn_origins: Mutex::new(HashMap::new()),
            lsp_docs: Mutex::new(HashMap::new()),
            agents: Arc::new(crate::agents::AgentHub::default()),
            mobile: Arc::new(crate::mobile::Mobile::load(dir, false)?.loopback_only(true)),
            crew: crate::crew::CrewHub::new(dir, None, None),
            chat: Default::default(),
            crew_host: true,
            registry: dir.to_path_buf(),
            desktop: Default::default(),
            update: crate::update::Update::new(None),
            crew_relay: Arc::new(crate::crew::relay::CrewRelay::new(dir, dir, None)),
            lab: None,
            care: Default::default(),
        });
        hub.crew.attach(Arc::downgrade(&hub));
        Ok(hub)
    }

    /// Where the desktop's project registry lives (see [`ServeOpts::registry`]).
    pub(crate) fn data_dir(&self) -> &Path {
        &self.registry
    }

    pub(crate) fn get(&self, id: &str) -> Result<Arc<Session>, String> {
        self.sessions
            .lock()
            .get(id)
            .cloned()
            .ok_or_else(|| format!("unknown pty {id}"))
    }

    /// Pending output per live JSON connection plus how many were dropped for not reading, so a
    /// client that stopped reading shows up here before [`crate::pty::OUT_CAP`] cuts it.
    fn queued(&self) -> Value {
        let mut conns: Vec<(u64, usize)> = self
            .subscribers
            .lock()
            .iter()
            .map(|(id, out)| (*id, out.pending()))
            .collect();
        conns.sort_unstable();
        json!({
            "total_bytes": conns.iter().map(|(_, n)| n).sum::<usize>(),
            "cap_bytes": crate::pty::OUT_CAP,
            "dropped": crate::pty::dropped_total(),
            "connections": conns
                .iter()
                .map(|(id, n)| json!({"conn": id, "bytes": n}))
                .collect::<Vec<_>>(),
        })
    }

    fn info(&self) -> Value {
        let all = self.sessions.lock();
        let mut info = json!({
            "version": env!("CARGO_PKG_VERSION"),
            "proto": protocol::PROTO,
            "caps": protocol::caps(self.crew_host),
            "pid": std::process::id(),
            "uptime_s": self.started.elapsed().as_secs(),
            "ptys": all.len(),
            "live_ptys": all.values().filter(|s| s.exited().is_none()).count(),
            // Connected clients (desktop, CLI, phones; a lab's phone link counts on main).
            "clients": self.subscribers.lock().len(),
            // Set on a lab lane daemon: the main hostd dir it follows.
            "lab": self.lab.as_ref().map(|l| l.main_dir().to_string_lossy().into_owned()),
            "hostname": hostname(),
            "queued": self.queued(),
        });
        // The crewmates whose codex is not sealed (`crew::engine::codex_home`); absent when none: `atlas crew status`
        // tells the owner what to run.
        let unsealed = self.crew.unsealed.lock().clone();
        if !unsealed.is_empty() {
            info["engine_unsealed"] = json!(unsealed);
        }
        if self.care.any_off() {
            info["parts_off"] = json!(self.care.report().parts_off);
        }
        if let Some(upgrading) = crate::upgrade::announced(self) {
            info["upgrading"] = upgrading;
        }
        // What the last update check found; absent until one is on record (`atlas_update_check` makes one).
        if let Some(update) = crate::update::cached(&self.registry) {
            info["update"] = update;
        }
        // A crew server also says what its gates may use together (`crew_settings_get.heavy_memory` has the helper's answer).
        if self.crew_host {
            info["crew"] = json!({"heavy_memory": crate::crew::memory_cap::heavy_figures(self)});
        }
        info
    }

    #[cfg(unix)]
    pub(crate) fn lock_fd(&self) -> std::os::fd::RawFd {
        self.lock.as_raw_fd()
    }

    /// (running ptys, connected clients, paired phones) for the idle-exit check. A raw-attach connection
    /// is not a subscriber but implies a running pty, so it is covered by the first number.
    pub(crate) fn activity(&self) -> (usize, usize, usize) {
        let live = self
            .sessions
            .lock()
            .values()
            .filter(|s| s.exited().is_none())
            .count();
        (
            live + self.chat.running(),
            self.subscribers.lock().len(),
            self.mobile.paired_count(),
        )
    }

    /// The sessions a live upgrade moves. A crew agent is a running process from its spawn and registered a moment later:
    /// the spawner holds `spawning` for both, so taking it here waits for the one in flight instead of missing its agent.
    #[cfg(unix)]
    pub(crate) fn sessions_to_hand(&self) -> Vec<Arc<Session>> {
        let _no_spawn_between = self.spawning.write();
        self.sessions_snapshot()
    }

    pub(crate) fn sessions_snapshot(&self) -> Vec<Arc<Session>> {
        self.sessions.lock().values().cloned().collect()
    }

    /// Stop serving after `delay` (the upgrade reply needs to flush first); ptys stay alive.
    #[cfg(unix)]
    pub(crate) fn handed_off_later(&self, delay: std::time::Duration) {
        let n = self.handed_off.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            n.notify_one();
        });
    }

    /// Stop every language server (graceful `shutdown`, then group kill). Called before an
    /// `upgrade` exit, which skips destructors; clients re-open their documents.
    pub(crate) async fn stop_lsp(&self) {
        self.lsp.shutdown().await;
    }

    /// A connection id that is on no connection: what an in-process listener (a pty watcher) attaches as.
    pub(crate) fn fresh_conn_id(&self) -> u64 {
        self.next_conn.fetch_add(1, Ordering::Relaxed)
    }

    /// Register a push receiver (mobile sessions); returns its connection id.
    pub(crate) fn add_subscriber(&self, tx: Out) -> u64 {
        let id = self.next_conn.fetch_add(1, Ordering::Relaxed);
        self.subscribers.lock().insert(id, tx);
        id
    }

    pub(crate) fn remove_subscriber(&self, id: u64) {
        self.subscribers.lock().remove(&id);
        self.wants.lock().remove(&id);
        self.lost.lock().remove(&id);
        self.conn_origins.lock().remove(&id);
        self.chat.gone(id);
        crate::crew::presence::gone(self, id);
    }

    /// Connection `id` asks to be pushed `caps` (`push_wants`): the ones this hostd knows are kept, and the reply says
    /// which. Asking again replaces what it asked before.
    pub(crate) fn want(&self, id: u64, caps: &[String]) -> Value {
        let known: Vec<&'static str> = [
            crate::protocol::PUSH_RUN_EVENTS,
            crate::protocol::PUSH_STREAM,
            crate::protocol::PUSH_SYNC,
            crate::protocol::PUSH_CHAT,
        ]
        .into_iter()
        .filter(|k| caps.iter().any(|c| c == k))
        // A crewmate reads nothing of the project's chats.
        .filter(|k| {
            *k != crate::protocol::PUSH_CHAT || !self.origin_of(id).starts_with("crewmate:")
        })
        .collect();
        self.wants
            .lock()
            .insert(id, known.iter().copied().collect());
        json!({ "caps": known })
    }

    /// Name connection `id` (`phone:<node id>`), until it is removed.
    pub(crate) fn set_origin(&self, id: u64, origin: String) {
        self.conn_origins.lock().insert(id, origin);
    }

    /// Who is on connection `id`: what [`set_origin`](Self::set_origin) named, else `desktop` (the desktop
    /// app and the CLI both reach hostd over its socket).
    pub(crate) fn origin_of(&self, id: u64) -> String {
        let named = self.conn_origins.lock().get(&id).cloned();
        match named {
            Some(origin) => origin,
            // The Mac's relay to this crew server (an unnamed connection) says whose command it forwards.
            None => VIA
                .try_with(Clone::clone)
                .unwrap_or_else(|_| "desktop".to_string()),
        }
    }

    /// Push `line` to every connection. One over its byte cap (it stopped reading) misses this
    /// line: a stuck client loses broadcasts instead of hostd queueing them for it, and one that asked for `crew_sync`
    /// is told with a `crew_resync` once it has room (the others re-sync on reconnect). Nothing here blocks, and the
    /// other connections are untouched.
    pub(crate) fn broadcast(&self, line: String) {
        // What the clients that asked for `crew_sync` are pushed instead: the line with the number of its change.
        let numbered = if self.crew_host {
            let keys = crate::crew::sync::keys_of(&line);
            (!keys.is_empty())
                .then(|| crate::crew::sync::with_rev(&line, self.crew.sync.note(keys)))
        } else {
            None
        };
        self.send_all(line, numbered);
    }

    /// `line` to every connection, and `numbered` instead of it to the ones that asked for `crew_sync`.
    fn send_all(&self, line: String, numbered: Option<String>) {
        // What can move the list of what needs a person is looked at again a moment later (`crew::attention`).
        if self.crew_host
            && crate::crew::events::moves_attention(&line)
            && let Some(hub) = self.crew.hub_arc()
        {
            self.crew.attention.poke(hub);
        }
        let wants = self.wants.lock();
        for (id, tx) in self.subscribers.lock().iter() {
            let synced = wants
                .get(id)
                .is_some_and(|w| w.contains(crate::protocol::PUSH_SYNC));
            let one = match (&numbered, synced) {
                (Some(n), true) => n,
                _ => &line,
            };
            self.push_to(*id, tx, one, synced);
        }
    }

    /// Queue `line` on connection `id`. A connection that asked for `crew_sync` and is refused (over its cap) is
    /// remembered; once it has room it is told to read again (`crew_resync`), before anything else it is sent.
    fn push_to(&self, id: u64, tx: &Out, line: &str, synced: bool) {
        if synced && tx.pending() < tx.cap() / 4 && self.lost.lock().remove(&id) {
            let _ = tx.force(crate::crew::events::resync("slow_client", None));
        }
        if tx.send(line.to_string()).is_err() && synced && self.lost.lock().insert(id) {
            self.watch_lost(id);
        }
    }

    /// Tell connection `id` to read again once it has room, even if nothing else is pushed to it (the last push of a run
    /// is the one a stuck client must not stay without): the check runs for a minute, then the connection is left to
    /// its next push or its reconnect.
    fn watch_lost(&self, id: u64) {
        let Some(hub) = self.crew.hub_arc() else {
            return;
        };
        tokio::spawn(async move {
            for _ in 0..60 {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                let tx = hub.subscribers.lock().get(&id).cloned();
                let Some(tx) = tx else { return };
                if tx.pending() < tx.cap() / 4 {
                    if hub.lost.lock().remove(&id) {
                        let _ = tx.force(crate::crew::events::resync("slow_client", None));
                    }
                    return;
                }
            }
        });
    }

    /// [`broadcast`](Self::broadcast) to the connections that asked for `cap` (`push_wants`): a client that did not
    /// is pushed exactly what it always was.
    pub(crate) fn broadcast_cap(&self, cap: &str, line: String) {
        let wants = self.wants.lock();
        for (id, tx) in self.subscribers.lock().iter() {
            if wants.get(id).is_some_and(|w| w.contains(cap)) {
                let _ = tx.send(line.clone());
            }
        }
    }

    /// [`broadcast_cap`](Self::broadcast_cap) for text as it is written: a connection whose queue is over half its cap
    /// misses the chunk (the next one's offset shows the hole), so a slow client never loses a state event to make room
    /// for text.
    pub(crate) fn broadcast_text(&self, cap: &str, line: String) {
        let wants = self.wants.lock();
        for (id, tx) in self.subscribers.lock().iter() {
            if wants.get(id).is_some_and(|w| w.contains(cap)) && tx.pending() < tx.cap() / 2 {
                let _ = tx.send(line.clone());
            }
        }
    }

    /// Tell every client a task of `crewmate_id` changed (`crewmate_task`, carrying the task), and the clients that
    /// asked for run events its phase and its final reply (`crew::run_events`). The one place a task's change is
    /// broadcast, so no change of state is missed by them.
    pub(crate) fn broadcast_task(&self, crewmate_id: &str, task: &crate::crew::Task) {
        use crate::crew::sync::Key;
        // A client that asked for `crew_sync` is pushed the part of the task a notification needs, with its number: the
        // rest is one `crew_sync` away, and sending it whole with every step was most of what a run moved (#709).
        let numbered = self.crew_host.then(|| {
            let rev = self.crew.sync.note([
                Key::Task(crewmate_id.to_string(), task.id.clone()),
                Key::Crewmate(crewmate_id.to_string()),
            ]);
            crate::crew::events::task_slim(crewmate_id, task, rev)
        });
        self.send_all(crate::crew::events::task(crewmate_id, Some(task)), numbered);
        self.crew.runs.observe(self, crewmate_id, task);
    }

    /// Whether the daemon is stopping (`kill_all` has taken the sessions it will kill).
    pub(crate) fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    /// Register a session that was just spawned, unless the daemon is already stopping: then nothing will kill it
    /// and `false` is returned, and the caller ends it. The lock is held for the insert only, never across a spawn.
    pub(crate) fn register_session(&self, id: String, session: Arc<Session>) -> bool {
        let mut sessions = self.sessions.lock();
        if self.is_closing() {
            return false;
        }
        sessions.insert(id, session);
        true
    }

    pub(crate) async fn kill_all(&self) {
        self.lsp.shutdown().await;
        // Their engines are no children of a terminal: nothing else ends them.
        crate::chat::end_all(self).await;
        let mut set = tokio::task::JoinSet::new();
        let all: Vec<_> = {
            let sessions = self.sessions.lock();
            self.closing.store(true, Ordering::SeqCst);
            sessions.values().cloned().collect()
        };
        for s in all {
            set.spawn(async move { s.kill().await });
        }
        set.join_all().await;
    }
}

pub(crate) fn hostname() -> String {
    atlas_core::sys::hostname().unwrap_or_default()
}

/// Hold an exclusive `flock` on the pid file for the daemon's lifetime.
///
/// The lock can outlive its daemon: a process that inherited the fd (before received fds were
/// close-on-exec, every child of a daemon that had taken over) keeps it after the daemon dies.
/// Then no hostd is behind the lock and it is orphaned: rather than refusing forever
/// (1.5.0-alpha.8, "another atlas hostd is running" on every start), we move that pid file aside
/// and lock a fresh one. A held lock is orphaned only when the pid file stably names a process that
/// is no atlas hostd ([`lock_is_orphaned`]); anything unclear counts as a running hostd (#300).
pub(crate) fn lock_pid(dir: &Path) -> Result<std::fs::File> {
    let path = paths::pid(dir);
    if let Some(f) = try_lock(&path)? {
        return write_pid(f);
    }
    if !lock_is_orphaned(dir) {
        return Err(another_running(dir));
    }
    recover_orphaned_lock(dir, &path)
}

/// How long a starting daemon waits for the one it finds ending (it ends its terminals before it frees the socket
/// and the lock: a terminal that ignores `TERM` takes a few seconds).
const PREDECESSOR_WAIT: Duration = Duration::from_secs(15);

/// [`lock_pid`] for a daemon that was started on the heels of a stop (`atlas hostd --stop`, `--restart`, a unit's
/// restart, a script): a held lock whose owner is an atlas hostd that no longer answers is a daemon on its way out, so
/// the lock is retried for [`PREDECESSOR_WAIT`] instead of refused. One that answers, and any lock that is not a
/// hostd's, is refused at once as before.
///
/// A refusal is only the word of the moment `lock_pid` looked: the old daemon may have exited since (finding its
/// process takes a `ps`, as long as a loaded machine makes it), and the lock is free now. So an owner that is no
/// hostd any more is looked at once more by `lock_pid` before the refusal stands.
async fn lock_pid_after_predecessor(dir: &Path) -> Result<std::fs::File> {
    let until = tokio::time::Instant::now() + PREDECESSOR_WAIT;
    let mut owner_gone = false;
    loop {
        let refused = match lock_pid(dir) {
            Ok(f) => return Ok(f),
            Err(e) => e,
        };
        if crate::client::live_hostd_pid(dir).is_none() {
            if std::mem::replace(&mut owner_gone, true) {
                return Err(refused);
            }
            continue;
        }
        owner_gone = false;
        let answers = tokio::time::Instant::now() >= until
            || crate::client::HostClient::connect_dir_within(
                dir,
                "start",
                Duration::from_millis(500),
            )
            .await
            .is_ok();
        if answers {
            return Err(refused);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Pid file reads before an unclear state is taken for a live owner, and the wait between them.
const PID_READS: u32 = 5;
const PID_READ_EVERY: Duration = Duration::from_millis(40);

/// The pid file of a held lock names no atlas hostd. The pid lives in the locked file itself
/// ([`write_pid`] truncates it, then writes), so the file is briefly empty or still names the previous
/// owner while a daemon that just took the lock starts up: an empty or unparsable file is never read
/// as "orphaned", and a dead pid must be read twice in a row before it counts. Unclear for
/// [`PID_READS`] reads: the owner is alive.
fn lock_is_orphaned(dir: &Path) -> bool {
    let mut dead = None;
    for read in 0..PID_READS {
        if read > 0 {
            std::thread::sleep(PID_READ_EVERY);
        }
        let pid: Option<u32> = std::fs::read_to_string(paths::pid(dir))
            .ok()
            .and_then(|t| t.trim().parse().ok());
        match pid {
            Some(_) if crate::client::live_hostd_pid(dir).is_some() => return false,
            Some(p) if dead == Some(p) => return true,
            Some(p) => dead = Some(p),
            None => dead = None,
        }
    }
    false
}

/// Unix: the lock fd can be inherited by a process that outlives its daemon, so a held lock with no live
/// hostd is orphaned: move the pid file aside and lock a fresh one.
#[cfg(unix)]
fn recover_orphaned_lock(dir: &Path, path: &Path) -> Result<std::fs::File> {
    // Serialize recoveries: two starters must not both move the file aside and lock a copy each.
    let guard = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("hostd.pid.recover"))?;
    // SAFETY: valid fd owned by `guard`; blocking until the other recovery is done.
    unsafe { libc::flock(guard.as_raw_fd(), libc::LOCK_EX) };
    // Re-check under the guard: an earlier recovery may already hold a fresh pid file.
    if let Some(f) = try_lock(path)? {
        return write_pid(f);
    }
    if !lock_is_orphaned(dir) {
        return Err(another_running(dir));
    }
    std::fs::rename(path, dir.join("hostd.pid.orphaned"))?;
    match try_lock(path)? {
        Some(f) => write_pid(f),
        None => Err(another_running(dir)),
    }
}

/// Windows: a locked file cannot be moved aside, so there is no recovery: a held lock is reported as a running hostd.
#[cfg(windows)]
fn recover_orphaned_lock(dir: &Path, _path: &Path) -> Result<std::fs::File> {
    Err(another_running(dir))
}

fn another_running(dir: &Path) -> anyhow::Error {
    // i18n-ignore: startup refusal of the daemon: it goes to hostd.log (the daemon is detached), which maintainers and bug reports read in English
    anyhow!("another atlas hostd is running ({})", dir.display())
}

/// Open (create) `path` and take a non-blocking exclusive lock (`flock`, `LockFileEx`); `None` when it is held.
fn try_lock(path: &Path) -> Result<Option<std::fs::File>> {
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    Ok(atlas_core::sys::try_lock(&f)?.then_some(f))
}

fn write_pid(f: std::fs::File) -> Result<std::fs::File> {
    use std::io::Write;
    f.set_len(0)?;
    (&f).write_all(std::process::id().to_string().as_bytes())?;
    Ok(f)
}

/// How `serve` starts: fresh, or as the successor of a running daemon.
#[derive(Debug, Clone, Default)]
pub struct ServeOpts {
    /// The old daemon's handoff socket (`atlas hostd --takeover <sock>`).
    pub takeover: Option<PathBuf>,
    /// Atlas Mobile without n0's public relays: direct addresses only (tests, a
    /// phone on the same network). `ATLAS_MOBILE_RELAY=0` for `atlas hostd`.
    pub no_mobile_relay: bool,
    /// Atlas Mobile listens on loopback only, not every interface (tests: a Mac's firewall asks
    /// about each new test binary that listens on the network). `ATLAS_MOBILE_LOOPBACK=1` for `atlas hostd`.
    pub mobile_loopback: bool,
    /// Whether this daemon is a crew server (adds "crew" to caps, gates crewmate commands).
    pub crew_host: bool,
    /// Run as the lab lane's shadow daemon following the main hostd in this directory
    /// (`atlas hostd --lab`, see [`crate::lab`]). `serve_with`'s `dir` is then the lab's own.
    pub lab: Option<PathBuf>,
    /// Where the desktop keeps its project registry (`<registry>/desktop/projects.json`).
    /// `atlas hostd` passes `~/.atlas`, where the desktop writes it whatever `ATLAS_HOSTD_DIR`
    /// says (Atlas Dev runs its daemon in `~/.atlas/dev`). `None`: the lab's main dir, else the
    /// daemon's own (tests).
    pub registry: Option<PathBuf>,
    /// How to reach the crew servers relayed to phones (`crate::crew`); `None`: ssh.
    pub crew_relay: Option<crate::crew::relay::Connector>,
    /// Where crewmates' own Linux users are driven from (`crate::crew::spawn`). `atlas hostd` passes
    /// what the machine has (`Setup::detect`, the helper's socket); `None` runs every crewmate as the
    /// crew user, which is also what tests get unless they run a helper of their own.
    pub isolation: Option<crate::crew::spawn::layout::Setup>,
    /// Why no crewmate may run: isolation is installed on this server but the helper's socket is missing
    /// (`Setup::detect`). Every crew task is refused with this text instead of running as the crew user.
    pub isolation_fault: Option<String>,
    /// Another desktop control socket than `~/.atlas/desktop.sock` (tests); `None`: the user's.
    pub desktop: Option<atlas_core::desktop_ctl::Endpoint>,
    /// Where plain-agent pushes go ([`crate::agents::push`]); `None`: the push relay. Tests capture them.
    pub agent_push: Option<crate::agents::push::Sender>,
    /// The `atlas` that `atlas_update_check` and `atlas_update` run; `None`: this process's own binary
    /// (tests stand a fake in).
    pub atlas_exe: Option<PathBuf>,
    /// The quiet period before an idle daemon exits; `None`: `ATLAS_HOSTD_IDLE_SECS`, else the default.
    pub idle: Option<std::time::Duration>,
    /// The machine recorder's beat and what it reads ([`atlas_core::machine::recorder::Probe`]); tests stand one in.
    pub probe: atlas_core::machine::recorder::Probe,
    /// Time for the idle exit (`atlas_core::clock`); tests drive it by hand. Real by default.
    pub clock: atlas_core::clock::Clock,
    /// How long a connection gets to send its hello; `None`: [`HELLO_TIMEOUT`] (tests shorten it).
    pub hello_timeout: Option<Duration>,
}

/// The registry dir every real daemon uses: the desktop's, `~/.atlas`.
pub fn desktop_registry() -> PathBuf {
    atlas_core::paths::atlas_home()
}

/// Isolation for a daemon that is a crew host: what the machine has (`Setup::detect`, the helper's socket),
/// and the reason crewmates cannot run when isolation is installed but its helper is missing. Nothing for
/// any other daemon. Every real entry point passes both as [`ServeOpts::isolation`] and
/// [`ServeOpts::isolation_fault`]; leaving them at their default silently runs every crewmate as the crew user.
pub fn detect_isolation(
    crew_host: bool,
) -> (Option<crate::crew::spawn::layout::Setup>, Option<String>) {
    use crate::crew::spawn::layout::{Detected, Setup};
    if !crew_host {
        return (None, None);
    }
    match Setup::detect() {
        Detected::Off => (None, None),
        Detected::On(s) => (Some(s), None),
        Detected::Missing(why) => (None, Some(why)),
    }
}

pub async fn serve(dir: &Path) -> Result<()> {
    let crew_host = std::env::var("ATLAS_CREW_HOST").as_deref() == Ok("1");
    let (isolation, isolation_fault) = detect_isolation(crew_host);
    serve_with(
        dir,
        ServeOpts {
            crew_host,
            registry: Some(desktop_registry()),
            isolation,
            isolation_fault,
            ..Default::default()
        },
    )
    .await
}

/// The flight recorder behind `atlas machine incidents` (#1459): only a daemon told where the user's registry is, so
/// tests record nothing. Two daemons of one user take turns through its lock.
fn flight_recorder(opts: &ServeOpts) -> Option<Arc<std::sync::Mutex<Flight>>> {
    let home = opts.registry.as_deref()?;
    let flight = Flight::probing(home, opts.probe.clone());
    Some(Arc::new(std::sync::Mutex::new(flight)))
}

/// One look of the recorder, off the accept loop; a slow look is not doubled up by the next beat.
fn record_beat(flight: Option<Arc<std::sync::Mutex<Flight>>>, hub: Arc<Hub>) {
    let terminals = hub.activity().0 > 0;
    tokio::task::spawn_blocking(move || {
        if let Some(flight) = flight
            && let Ok(mut flight) = flight.try_lock()
        {
            let (event, failed) = flight.beat(terminals);
            if let Some(event) = event {
                hub.broadcast(event.line());
            }
            if let Some(e) = failed {
                // i18n-ignore: log
                eprintln!("atlas hostd: machine recorder: {e}");
            }
        }
    });
}

pub async fn serve_with(dir: &Path, opts: ServeOpts) -> Result<()> {
    // A lab checks everything it depends on before it creates a file: it follows a main hostd
    // that must be there, in a directory that is not its own.
    let lab = match &opts.lab {
        Some(_) if opts.takeover.is_some() => {
            // i18n-ignore: developer tool (`atlas hostd --lab`): English like its flags and its tests
            return Err(anyhow!(
                "a lab hostd owns no terminals: it cannot take over a daemon"
            ));
        }
        Some(main) => Some(crate::lab::connect(main, dir).await?),
        None => None,
    };
    std::fs::create_dir_all(dir)?;
    // Successor: receive the sessions and the pid lock while the old daemon still serves.
    // The lock fd is the old daemon's open file description, so the singleton lock never
    // has a gap. The old daemon stays authoritative until we confirm below.
    #[cfg(unix)]
    let mut takeover = match &opts.takeover {
        Some(sock) => Some(crate::upgrade::receive(sock).await?),
        None => None,
    };
    #[cfg(windows)]
    let mut takeover: Option<crate::upgrade::Takeover> = match &opts.takeover {
        // i18n-ignore: startup refusal of the daemon (Windows has no live takeover), written to hostd.log
        Some(_) => return Err(anyhow!("live takeover is not supported on Windows")),
        None => None,
    };
    let lock = match takeover.as_mut().and_then(|t| t.lock.take()) {
        Some(f) => f,
        None => lock_pid_after_predecessor(dir).await?,
    };
    if takeover.is_some() {
        // Rewrite the pid for `atlas hostd --status` and the desktop (same lock, new owner).
        use std::io::{Seek, Write};
        let mut f = &lock;
        f.set_len(0)?;
        f.rewind()?;
        f.write_all(std::process::id().to_string().as_bytes())?;
    }
    let registry = opts
        .registry
        .clone()
        .or_else(|| opts.lab.clone())
        .unwrap_or_else(|| dir.to_path_buf());
    // Before anything is said: from here on the log has its limit.
    let log_capture = care::log::capture(&paths::log(dir));
    let care = if lab.is_some() {
        Arc::new(Care::default())
    } else {
        begin_care(dir, &registry, takeover.is_some())
    };
    // Only the daemon itself (its output is its log): a test that serves in-process keeps its own panic hook.
    if log_capture.is_some() {
        care::watch_panics(&care);
    }
    let _crashed = Crashed(care.clone());
    // Read the login shell's environment now, off the runtime, while the first client connects: the
    // first terminal or `exec` otherwise pays for the shell's rc files (0.3 s for fish, 6 s+ when
    // one hangs). Later spawns read the cache.
    tokio::task::spawn_blocking(atlas_core::login_env::warm);
    let token = paths::ensure_token(dir)?;
    let sock = paths::socket(dir);
    // Bind beside the live socket and rename over it: the path is never missing, and the
    // old daemon's listener just stops receiving new connections.
    let tmp_sock = dir.join(format!("hostd.sock.{}", std::process::id()));
    #[cfg(unix)]
    let listener = if takeover.is_some() {
        let _ = std::fs::remove_file(&tmp_sock);
        let l = ipc::Listener::bind(&tmp_sock)
            // i18n-ignore: context of an error chain (the socket being bound), read in logs
            .with_context(|| format!("bind {}", tmp_sock.display()))?;
        std::fs::set_permissions(&tmp_sock, std::fs::Permissions::from_mode(0o600))?;
        std::fs::rename(&tmp_sock, &sock)?;
        l
    } else {
        if sock.exists() {
            if ipc::connect(&sock).await.is_ok() {
                // i18n-ignore: startup refusal of the daemon, written to hostd.log
                return Err(anyhow!("socket {} is in use", sock.display()));
            }
            std::fs::remove_file(&sock)?;
        }
        // i18n-ignore: context of an error chain (the socket being bound), read in logs
        let l = ipc::Listener::bind(&sock).with_context(|| format!("bind {}", sock.display()))?;
        std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o600))?;
        l
    };
    // A named pipe (see `atlas_core::ipc`): no file to clean up, and a second bind fails while
    // another daemon serves the path (the pid lock above already rules that out).
    #[cfg(windows)]
    let listener = {
        let _ = &tmp_sock;
        // i18n-ignore: context of an error chain (the socket being bound), read in logs
        ipc::Listener::bind(&sock).with_context(|| format!("bind {}", sock.display()))?
    };

    let scroll_dir = paths::scrollback_dir(dir);
    std::fs::create_dir_all(&scroll_dir)?;
    let mut sessions = HashMap::new();
    #[cfg(windows)]
    let adopted = 0;
    #[cfg(unix)]
    let mut adopted = 0;
    #[cfg(unix)]
    for (st, fd) in takeover
        .as_mut()
        .map(|t| std::mem::take(&mut t.sessions))
        .into_iter()
        .flatten()
    {
        let id = st.id.clone();
        let helper = opts
            .isolation
            .as_ref()
            .map(|i| crate::crew::spawn::client::Client::at(&i.socket));
        match Session::adopt(st, fd, &scroll_dir, helper.as_ref()) {
            Ok(s) => {
                adopted += 1;
                sessions.insert(id, s);
            }
            // i18n-ignore: log
            Err(e) => eprintln!("hostd: could not adopt pty {id}: {e:#}"),
        }
    }
    // The terminals now die with THIS daemon: the registry must say so before the old one exits,
    // or the first sweep would take every adopted terminal for an orphan of the retired owner.
    if lab.is_none() && !sessions.is_empty() {
        let reg = atlas_core::hygiene::Registry::in_existing(&paths::hygiene_base(&scroll_dir));
        let ids: Vec<String> = sessions.keys().cloned().collect();
        let _ = reg.set_owner(&ids, atlas_core::hygiene::Owner::current());
    }
    // A lab owns no terminal, so there is no scrollback of its own to bring back.
    for e in std::fs::read_dir(&scroll_dir)?
        .flatten()
        .filter(|_| lab.is_none())
    {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "bin")
            && let Some(id) = p.file_stem().and_then(|s| s.to_str())
            && !sessions.contains_key(id)
            && let Some(s) = Session::cold(id, &scroll_dir)
        {
            sessions.insert(id.to_string(), s);
        }
    }
    let (lsp_tx, lsp_rx) = mpsc::channel(512);
    let agents = Arc::new(crate::agents::AgentHub::default());
    // Three unclean ends in a minute: terminals first, the rest one at a time.
    let held = care::loop_plan(&care.report());
    for part in held.keys() {
        care.off(*part, "crash_loop", "");
    }
    let mobile = match crate::mobile::Mobile::load(dir, !opts.no_mobile_relay) {
        Ok(m) => m.loopback_only(opts.mobile_loopback),
        Err(e) => {
            care.off(Part::Phone, "failed", &e.to_string());
            crate::mobile::Mobile::off(dir)?
        }
    };
    let mobile = Arc::new(mobile);
    let crew = crate::crew::CrewHub::new(dir, opts.isolation.clone(), opts.isolation_fault.clone());
    mobile.share_audit(crew.audit.clone());
    if opts.crew_host {
        // The audit signing key exists from the start: a read-only command never has to make one.
        let _ = crew.audit.signer();
    }
    let hub = Arc::new(Hub {
        sessions: Mutex::new(sessions),
        scroll_dir,
        dir: dir.to_path_buf(),
        started: Instant::now(),
        token,
        next_conn: AtomicU64::new(1),
        pending: Pending::default(),
        hello_timeout: opts.hello_timeout.unwrap_or(HELLO_TIMEOUT),
        stop: Notify::new(),
        closing: AtomicBool::new(false),
        spawning: parking_lot::RwLock::new(()),
        handed_off: Arc::new(Notify::new()),
        upgraded: tokio::sync::Mutex::new(false),
        upgrading: Default::default(),
        lock,
        lsp: atlas_lsp::Manager::new(dir, atlas_lsp::Config::default(), lsp_tx),
        subscribers: Mutex::new(HashMap::new()),
        wants: Mutex::new(HashMap::new()),
        lost: Mutex::new(Default::default()),
        conn_origins: Mutex::new(HashMap::new()),
        lsp_docs: Mutex::new(HashMap::new()),
        agents,
        mobile,
        crew,
        chat: Default::default(),
        crew_host: opts.crew_host,
        registry: registry.clone(),
        desktop: opts.desktop.clone().unwrap_or_default(),
        update: crate::update::Update::new(opts.atlas_exe.clone()),
        crew_relay: Arc::new(crate::crew::relay::CrewRelay::new(
            &registry,
            dir,
            opts.crew_relay.clone(),
        )),
        lab: lab.as_ref().map(|(l, _)| l.clone()),
        care: care.clone(),
    });
    // A lab is seeded from main before anything can ask it (the phone link below, the socket's accept loop), so its
    // first answer is never an empty list of agents. A failed seed is retried by `follow`, as after any drop.
    let lab_first = match &lab {
        Some((l, first)) => match l.seed_on(&hub, first.clone()).await {
            Ok(s) => Some(s),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("hostd lab: could not seed from main: {e:#}");
                None
            }
        },
        None => None,
    };
    let phone_off = care.is_off(Part::Phone);
    if !phone_off {
        care.start(Part::Phone, || {
            start_part(&hub, Part::Phone);
            Ok(())
        });
    }
    // A chat whose turn or engine the last hostd left behind is settled now, not when someone opens it.
    // A successor settles them once the old hostd has ended its turns (below): until then it writes their records.
    if hub.lab.is_none() && takeover.is_none() && !care.is_off(Part::Chat) {
        care.start(Part::Chat, || {
            start_part(&hub, Part::Chat);
            Ok(())
        });
    }
    // Plain agents push to the phones' tokens (not on a lab: it mirrors the real hostd's agents,
    // which notifies for them). Subscribed here, before any hook can arrive.
    if hub.lab.is_none() {
        let send = opts
            .agent_push
            .clone()
            .unwrap_or_else(|| crate::agents::push::relay_sender(Arc::downgrade(&hub)));
        crate::agents::push::observe(&hub, send);
    }
    {
        let crew = hub.crew.clone();
        hub.agents
            .set_crewmate_pane_can_answer(Box::new(move |_pane| crew.can_answer_crewmate_pane()));
    }
    // Adopted terminals (live handoff) keep idling their agent when they exit.
    for s in hub.sessions_snapshot() {
        idle_agent_on_exit(&hub, &s);
    }
    // Agents travel with the ptys in a live handoff (Unix only, like the handoff).
    #[cfg(unix)]
    if let Some(t) = &takeover {
        hub.agents.restore(&t.agents);
    }
    // The lab never starts the hook server: it would replace the endpoint file the user's agents
    // read (`ATLAS_HOOK_ENDPOINT`) and steal their events from the real hostd.
    if lab.is_none()
        && let Err(e) = crate::agents::hook_server::start(
            dir,
            hub.agents.clone(),
            hub.mobile.clone(),
            Some(Arc::downgrade(&hub)),
            // Crewmates behind their own users reach hostd on one loopback port the firewall names.
            hub.crew.store.isolation().map(|i| i.hook_port),
        )
        .await
    {
        // i18n-ignore: log
        eprintln!("hostd: agent hook server: {e}");
    }
    // The hook tokens of the crew's terminal agents came with their ptys: the successor serves the agents' next calls as before, on
    // the port its hook server is on now. The crew's recovery waits for the old hostd to have ended its headless turns (below).
    #[cfg(unix)]
    let (released_tx, released_rx) = tokio::sync::oneshot::channel();
    #[cfg(windows)]
    let (released_tx, _) = tokio::sync::oneshot::channel();
    #[cfg(unix)]
    if let Some(t) = &takeover {
        let port = *hub.agents.port.lock();
        // The terminals that arrived alive: a token is taken only for the task whose pane is one of them.
        let panes: std::collections::HashSet<String> = hub
            .sessions_snapshot()
            .iter()
            .filter(|s| s.exited().is_none())
            .filter_map(|s| s.meta.scope.pane_key.clone())
            .collect();
        hub.crew
            .task_hooks
            .restore(&hub.crew.store, &t.crew_hooks, port, &panes);
        hub.crew
            .handoff
            .hold_recovery(crate::chat::settle_after(&hub, released_rx));
    }
    // Only now the crew: it starts agents (tasks resumed after a restart, schedules and triggers due at
    // once), and an agent reads the hook endpoint the moment it starts. Before the hook server above had
    // bound and rewritten it, a resumed agent posted its `done` to the previous daemon's dead port and the
    // task ended `failed: agent exited (code 0)`.
    if !care.is_off(Part::Crew) {
        care.start(Part::Crew, || {
            start_part(&hub, Part::Crew);
            Ok(())
        });
    }
    if !held.is_empty() {
        tokio::spawn(turn_back_on(Arc::downgrade(&hub), held));
    }
    if hub.lab.is_none() {
        care::health::watch(dir, &care, health_limits());
        break_for_a_test();
    }
    if let Some((l, _)) = lab {
        tokio::spawn(l.follow(Arc::downgrade(&hub), lab_first));
    }
    {
        let mut rx = hub.agents.subscribe();
        let weak = Arc::downgrade(&hub);
        tokio::spawn(async move {
            use tokio::sync::broadcast::error::RecvError;
            loop {
                let ev = match rx.recv().await {
                    Ok(x) => x,
                    Err(RecvError::Lagged(_)) => continue,
                    Err(RecvError::Closed) => return,
                };
                let Some(hub) = weak.upgrade() else { return };
                let mut ev = ev;
                // A call a person answered says who, so a card that stays on another desktop or phone reads
                // "Answered by Ana · 14:02" (the same record a second tap is refused with, `crew.card.answered`).
                if ev["ev"] == "agent_approval_done"
                    && ev["source"] == "person"
                    && let Some(a) = ev["req"]
                        .as_str()
                        .and_then(|req| crate::crew::routing::approval_answered(&hub, req))
                {
                    ev["answered_by"] = serde_json::to_value(&a).unwrap_or_default();
                }
                hub.broadcast(ev.to_string());
            }
        });
    }
    tokio::spawn(crate::lsp::pump(Arc::downgrade(&hub), lsp_rx));
    // i18n-ignore: log
    eprintln!(
        "atlas hostd {} listening on {} (pid {}{})",
        env!("CARGO_PKG_VERSION"),
        sock.display(),
        std::process::id(),
        if opts.takeover.is_some() {
            format!(", took over {adopted} pty(s)")
        } else if let Some(main) = &opts.lab {
            format!(", LAB following {}", main.display())
        } else {
            String::new()
        }
    );

    if let Some(t) = takeover {
        // Everything is adopted and bound: the old daemon may exit now.
        t.confirm(released_tx)?;
    }
    let mut term = Terminate::new()?;
    let limit = opts.idle.or_else(crate::idle::limit_from_env);
    let tick_every = crate::idle::tick(limit.unwrap_or(crate::idle::IDLE_EXIT));
    // The idle decision runs on the injected clock (tests move it by hand). The first look is at once, then
    // one every `tick_every`; a late look is followed by the next at once, as `tokio::time::interval` did.
    let clock = opts.clock.clone();
    let mut next_look = clock.now();
    let look = clock.sleep_until(next_look);
    tokio::pin!(look);
    let mut idle_since: Option<Instant> = None;
    // Orphans of a daemon that died without closing its terminals, and registered dirs over
    // their caps: found when an owner dies (checked every few seconds), at the first tick (a restart after a
    // crash) and in a full sweep every minute. A lab owns none.
    let reg = atlas_core::hygiene::Registry::in_existing(&paths::hygiene_base(
        &paths::scrollback_dir(dir),
    ));
    let flight = flight_recorder(&opts);
    let mut beat = tokio::time::interval(opts.probe.every);
    let mut sweeper = tokio::time::interval(OWNER_CHECK_EVERY);
    let mut sweeps = 0u32;
    let broken = broken_main();
    tokio::pin!(broken);
    let sweeping = Arc::new(std::sync::atomic::AtomicBool::new(false));

    /// Clears the "a sweep runs" flag however the sweep ends (a panic included).
    struct Sweeping(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Sweeping {
        fn drop(&mut self) {
            self.0.store(false, Ordering::Release);
        }
    }
    loop {
        tokio::select! {
            acc = listener.accept() => {
                if let Ok(stream) = acc {
                    let hub = hub.clone();
                    tokio::spawn(async move { conn(hub, stream).await });
                }
            }
            () = &mut broken => {}
            _ = hub.stop.notified() => break,
            _ = term.recv() => break,
            _ = beat.tick(), if flight.is_some() && hub.lab.is_none() => {
                record_beat(flight.clone(), hub.clone());
            }
            _ = sweeper.tick(), if hub.lab.is_none() => {
                sweeps = sweeps.wrapping_add(1);
                if sweeps % COPY_EVERY == 0 {
                    let (dir, registry) = (dir.to_path_buf(), registry.clone());
                    tokio::task::spawn_blocking(move || care::state::copy_good(&dir, &registry));
                }
                let full = sweeps % FULL_SWEEP_EVERY == 1;
                let reg = reg.clone();
                let busy = sweeping.clone();
                // Detached: a reap waits out its SIGTERM grace and must not stall the accept loop;
                // one at a time, so a slow reap is never doubled up by the next tick.
                tokio::task::spawn_blocking(move || {
                    // Record who runs under each live terminal first: a process seen under its
                    // shell is still known after it daemonizes (the tag is unreadable on macOS).
                    let _ = reg.track();
                    if (!full && !reg.has_orphaned_root()) || busy.swap(true, Ordering::AcqRel) {
                        return;
                    }
                    let _release = Sweeping(busy);
                    let s = atlas_core::hygiene::sweep(&reg, false);
                    if !s.orphans.is_empty() || s.freed.bytes > 0 {
                        // i18n-ignore: log
                        eprintln!(
                            "atlas hostd: hygiene reaped {} orphaned process(es), freed {} bytes",
                            s.orphans.len(),
                            s.freed.bytes
                        );
                    }
                });
            }
            _ = &mut look => {
                let (live, clients, phones) = hub.activity();
                if crate::idle::busy(live, clients, phones) {
                    idle_since = None;
                } else if hub.lab.is_none() {
                    // A lab has no terminal by design, so "idle" is its resting state between
                    // phone sessions: it stops with `--stop`, never on a timer.
                    if let Some(lim) = limit {
                        let now = clock.now();
                        let since = *idle_since.get_or_insert(now);
                        if crate::idle::idle_expired(live, clients, phones, now.saturating_duration_since(since), lim) {
                            // i18n-ignore: log
                            eprintln!("atlas hostd: idle for {}s, no terminals, no clients and no paired phone: exiting", lim.as_secs());
                            break;
                        }
                    }
                }
                if crate::idle::dir_gone(dir) {
                    // i18n-ignore: log
                    eprintln!("atlas hostd: {} is gone: exiting", dir.display());
                    break;
                }
                // Re-armed only after the look is done: a test that waits for the re-arm knows it was handled.
                next_look += tick_every;
                look.set(clock.sleep_until(next_look));
            }
            _ = hub.handed_off.notified() => {
                // The successor owns the ptys now: leave them running. The pid lock and
                // socket path are released by exiting (the successor re-binds them). Exit
                // explicitly: open client connections and blocked reader threads must not
                // keep a retired daemon alive, and nothing here may signal the children.
                drop(listener);
                hub.crew.agui.flush();
                hub.stop_lsp().await;
                // The record is the successor's now.
                if let Some(c) = log_capture {
                    c.finish();
                }
                std::process::exit(0);
            }
        }
    }
    hub.crew.agui.flush();
    hub.kill_all().await;
    if !crate::idle::dir_gone(dir) {
        care.ending(true);
        care::state::copy_good(dir, &registry);
    }
    let _ = ipc::remove_stale(&sock);
    drop(listener);
    // The lock is held through the file: release it before removing the file (Windows refuses to
    // delete an open file).
    let hub = Arc::try_unwrap(hub).ok();
    drop(hub);
    if let Some(c) = log_capture {
        c.finish();
    }
    let _ = std::fs::remove_file(paths::pid(dir));
    Ok(())
}

/// `SIGTERM` (`atlas hostd --stop`, `retire_unusable`): stop and end the terminals. Windows ends
/// a process without a signal, so only the console's close/shutdown events count there.
#[cfg(unix)]
struct Terminate(tokio::signal::unix::Signal);
#[cfg(unix)]
impl Terminate {
    fn new() -> std::io::Result<Self> {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).map(Self)
    }
    async fn recv(&mut self) -> Option<()> {
        self.0.recv().await
    }
}
#[cfg(windows)]
struct Terminate(tokio::signal::windows::CtrlShutdown);
#[cfg(windows)]
impl Terminate {
    fn new() -> std::io::Result<Self> {
        tokio::signal::windows::ctrl_shutdown().map(Self)
    }
    async fn recv(&mut self) -> Option<()> {
        self.0.recv().await
    }
}

async fn conn(hub: Arc<Hub>, stream: ipc::Stream) {
    let conn_id = hub.next_conn.fetch_add(1, Ordering::Relaxed);
    let (r, w) = ipc::split(stream);
    let mut lines = BufReader::new(r);
    let (tx, rx) = crate::pty::out_channel();
    // Returns the write half so `pty_attach_raw` can take the socket over.
    let writer = tokio::spawn(protocol::write_lines(rx, w));

    let evicted = hub.pending.enter(conn_id);
    let hello = tokio::time::timeout(hub.hello_timeout, async {
        tokio::select! {
            l = read_line(&mut lines, LongLine::Skip) => Ok(l),
            _ = evicted => Err(ERR_BUSY),
        }
    })
    .await
    .unwrap_or(Err(ERR_HELLO_TIMEOUT));
    hub.pending.leave(conn_id);
    // Why a connection is refused is told apart: a client retries after a timeout or "busy" (the
    // daemon is alive and loaded) but must not after "unauthorized" (a token mismatch).
    let mut client_name = String::new();
    let refusal = match hello {
        Ok(Some(l)) => {
            let hello = serde_json::from_str::<Value>(&l)
                .ok()
                .and_then(|v| serde_json::from_value::<Hello>(v.get("hello")?.clone()).ok());
            match hello {
                Some(h) if h.token == hub.token => {
                    client_name = h.client;
                    None
                }
                _ => Some("unauthorized"),
            }
        }
        Ok(None) => Some("unauthorized"),
        Err(why) => Some(why),
    };
    if let Some(why) = refusal {
        let _ = tx.force(json!({"ok": false, "error": why}).to_string());
        drop(tx);
        let _ = writer.await;
        return;
    }
    // An atlas process a crewmate's agent runs names itself `crewmate:<id>` (`HostClient`, from the env hostd
    // gives the agent). It can only lower what the connection may do: `crewmate_set_approval` refuses it.
    if let Some(id) = client_name.strip_prefix("crewmate:") {
        hub.set_origin(conn_id, format!("crewmate:{id}"));
    }
    if client_name.starts_with("agent:") {
        hub.chat.name_agent(conn_id);
    }
    let _ = tx.force(json!({"ok": true, "data": hub.info()}).to_string());
    hub.subscribers.lock().insert(conn_id, tx.clone());
    let mut shutdown = false;

    let mut watchers: HashMap<String, notify::RecommendedWatcher> = HashMap::new();
    // Ids, not sessions: a held `Arc<Session>` kept a closed terminal's ring and buffers until the connection ended,
    // and the desktop's connection lives as long as the app. A session gone from the registry has nothing to detach.
    let mut attached: std::collections::HashSet<String> = Default::default();
    let mut link = crate::lab::Link::default();
    while let Some(line) = read_request(&mut lines).await {
        // A line over the limit is skipped: answered under its id where its head shows one, and said to the client.
        let line = match line {
            Ok(line) => line,
            Err(id) => {
                let msg = format!("request over {MAX_LINE_BYTES} bytes dropped");
                let _ = tx.force(json!({"ev": "error", "message": msg}).to_string());
                if let Some(id) = id {
                    let _ = tx.force(too_long(id));
                }
                continue;
            }
        };
        let req = match Request::from_line(&line) {
            Ok(r) => r,
            Err(e) => {
                let id = serde_json::from_str::<Value>(&line)
                    .ok()
                    .and_then(|v| v.get("id")?.as_u64())
                    .unwrap_or(0);
                let _ = tx.force(protocol::reply(id, Err(format!("bad request: {e}"))));
                continue;
            }
        };
        let id = req.id;
        if hub.care.any_off()
            && let Some(part) = part_of(&line)
            && hub.care.is_off(part)
        {
            let _ = tx.force(protocol::reply_failure(id, Err(part_off(part))));
            continue;
        }
        // The lab lane: forward to main, refuse, or relay a pty attach; `Route::Local` falls
        // through to this daemon's own code. Answered inline, so pty input keeps its order.
        if let Some(lab) = &hub.lab {
            let raw_req: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
            let args = &raw_req["args"];
            let handled = match &req.cmd {
                HostCmd::PtyAttach { .. } => Some(link.attach(lab, args.clone(), tx.clone()).await),
                HostCmd::PtyDetach { .. } => Some(link.detach(args.clone()).await),
                cmd => {
                    let name = raw_req["cmd"].as_str().unwrap_or_default();
                    crate::lab::dispatch(lab, cmd, name, args).await
                }
            };
            if let Some(res) = handled {
                let _ = tx.send(protocol::reply(id, res));
                continue;
            }
        }
        let res = match req.cmd {
            HostCmd::FsWatch { path, id: wid } => watch(&tx, &mut watchers, path, wid),
            HostCmd::FsUnwatch { id: wid } => {
                watchers.remove(&wid);
                Ok(json!({}))
            }
            HostCmd::PtyAttach {
                pty,
                replay,
                output,
            } => hub.get(&pty).map(|s| {
                let info = s.attach(conn_id, tx.clone(), replay, output);
                attached.insert(pty);
                info
            }),
            HostCmd::PtyAttachRaw { pty, replay } => {
                if !attached.is_empty() || !watchers.is_empty() {
                    Err("pty_attach_raw needs a fresh connection".into())
                } else {
                    match hub.get(&pty) {
                        Ok(s) => {
                            // A raw byte stream cannot carry JSON pushes.
                            hub.remove_subscriber(conn_id);
                            return raw(s, conn_id, replay, id, tx, writer, lines).await;
                        }
                        Err(e) => Err(e),
                    }
                }
            }
            HostCmd::Shutdown {} => {
                let _ = tx.force(protocol::reply(id, Ok(json!({}))));
                // The daemon stops only once this connection's writer has flushed the reply (below): woken here,
                // the accept loop could end the process first and the client saw "hostd disconnected".
                shutdown = true;
                break;
            }
            // Input to a pty must reach it in request order: answered inline.
            cmd @ (HostCmd::PtyWrite { .. }
            | HostCmd::PtyResize { .. }
            | HostCmd::PtySignal { .. }) => handle(&hub, cmd, conn_id).await,
            // A hostd that handed over to its successor answers nothing that could write: the client reconnects to the new one.
            cmd if hub.crew.handoff.is_over() && !matches!(cmd, HostCmd::Info {}) => {
                Err("hostd is handing over to a new version: reconnect".into())
            }
            cmd => {
                // Slow commands (exec, kill) must not block this connection's other requests.
                let hub = hub.clone();
                let tx = tx.clone();
                // Only a phone can be named, and only on a connection that names nobody (never a crewmate's).
                let via = req.via.filter(|v| v.starts_with("phone:"));
                tokio::spawn(async move {
                    let (h, out) = (hub.clone(), tx.clone());
                    let work = tokio::spawn(async move {
                        let work = answer_line(&h, cmd, conn_id, id, &out);
                        match via {
                            Some(via) => VIA.scope(via, work).await,
                            None => work.await,
                        }
                    });
                    // A panic in a part's command turns that part off and answers, instead of answering never.
                    if let Err(e) = work.await
                        && e.is_panic()
                    {
                        let why = care::panic_text(&*e.into_panic());
                        let failure = match part_of(&line) {
                            Some(part) => {
                                hub.care.caught(part, &why);
                                part_off(part)
                            }
                            None => why.into(),
                        };
                        let _ = tx.force(protocol::reply_failure(id, Err(failure)));
                    }
                });
                continue;
            }
        };
        let _ = tx.force(protocol::reply(id, res));
    }
    for pty in attached {
        if let Ok(s) = hub.get(&pty) {
            s.detach(conn_id);
        }
    }
    hub.remove_subscriber(conn_id);
    crate::lsp::connection_closed(&hub, conn_id).await;
    drop(tx);
    let _ = writer.await;
    if shutdown {
        hub.stop.notify_one();
    }
}

/// The part of hostd the command on `line` belongs to.
fn part_of(line: &str) -> Option<Part> {
    Part::of_command(serde_json::from_str::<Value>(line).ok()?.get("cmd")?.as_str()?)
}

fn part_off(part: Part) -> protocol::Failure {
    let name = part.name();
    protocol::Failure::Coded(atlas_core::progress::Coded::new(
        protocol::PART_OFF,
        json!({"part": name}),
        // i18n-ignore: protocol message (clients show the code's sentence)
        format!("{name} is off: terminals work. See `atlas hostd --check`"),
    ))
}

/// Read the last run's end, mend damaged files and start this run's record, before anything else reads the folder.
fn begin_care(dir: &Path, registry: &Path, takeover: bool) -> Arc<Care> {
    let damaged = care::state::sweep(dir, registry, care::now_ms());
    let care = Arc::new(Care::open(dir));
    let end = care.begin(takeover, &atlas_core::crash::crash_dir(), || {
        atlas_core::machine::incidents::read().incidents
    });
    care.update(|r| r.damaged = damaged);
    // The app shows it on its card at its next start.
    if let Some(line) = end.and_then(|e| e.incident()) {
        let log = paths::app_log(registry);
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(log) {
            use std::io::Write;
            let _ = writeln!(f, "{} hostd-exited: {line}", care::now_ms() / 1000);
        }
    }
    care
}

/// Marks the record when the daemon leaves by a panic or by an error of its own: every way out on purpose has said
/// so first.
struct Crashed(Arc<Care>);
impl Drop for Crashed {
    fn drop(&mut self) {
        if !self.0.report().run.clean {
            self.0.ending(false);
        }
    }
}

fn start_part(hub: &Arc<Hub>, part: Part) {
    match part {
        Part::Phone => crate::mobile::start(hub),
        Part::Chat => {
            crate::chat::sweep(hub);
        }
        Part::Crew => {
            hub.crew_relay.start(hub);
            hub.crew.start(Arc::downgrade(hub));
        }
        // Lazy: nothing runs until a document is opened.
        Part::LanguageServers => {}
    }
}

/// The time between two parts coming back after a crash loop.
const LOOP_STEP: Duration = Duration::from_secs(30);

/// After a crash loop: one part at a time, each given a while to show it is not the one. The one being turned on is on
/// record, so a hostd that dies now leaves it off at the next start.
async fn turn_back_on(hub: std::sync::Weak<Hub>, plan: std::collections::BTreeMap<Part, bool>) {
    let step = test_millis("ATLAS_HOSTD_LOOP_STEP_MS").unwrap_or(LOOP_STEP);
    for part in Part::ALL.into_iter().filter(|p| plan.get(p) == Some(&true)) {
        tokio::time::sleep(step).await;
        let Some(hub) = hub.upgrade() else { return };
        // A phone whose identity did not load stays off.
        if part == Part::Phone && !hub.mobile.usable() {
            continue;
        }
        hub.care
            .update(|r| r.run.starting = Some(part.name().into()));
        hub.care.start(part, || {
            start_part(&hub, part);
            Ok(())
        });
    }
    tokio::time::sleep(step).await;
    if let Some(hub) = hub.upgrade() {
        hub.care.update(|r| {
            r.run.starting = None;
            r.ends.clear();
        });
    }
}

/// Every this many sweeps (about 5 minutes), the good copies of the state files are refreshed.
const COPY_EVERY: u32 = 150;

/// A duration a test sets through the environment; debug builds only.
fn test_millis(var: &str) -> Option<Duration> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(var).ok()?.parse().ok().map(Duration::from_millis)
}

fn health_limits() -> care::health::Limits {
    let mut limits = care::health::Limits::default();
    if let Some(stall) = test_millis("ATLAS_HOSTD_STALL_MS") {
        limits.stall = stall;
    }
    limits
}

/// Tests (`ATLAS_HOSTD_BREAK=stall`, debug builds): block every worker of the runtime.
fn break_for_a_test() {
    if care::fault().as_deref() == Some("stall") {
        for _ in 0..256 {
            tokio::spawn(async { std::thread::sleep(Duration::from_secs(30)) });
        }
    }
}

/// Tests (`ATLAS_HOSTD_BREAK=main`): the main loop panics a moment after it starts.
async fn broken_main() {
    if care::fault().as_deref() == Some("main") {
        tokio::time::sleep(Duration::from_millis(500)).await;
        panic!("ATLAS_HOSTD_BREAK=main");
    }
    std::future::pending::<()>().await;
}

fn watch(
    tx: &Out,
    watchers: &mut HashMap<String, notify::RecommendedWatcher>,
    path: String,
    wid: String,
) -> Result<Value, String> {
    let (etx, mut erx) = mpsc::unbounded_channel::<(String, String)>();
    let mut w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            use notify::EventKind::*;
            let kind = match ev.kind {
                Create(_) => "create",
                Remove(_) => "remove",
                Modify(_) => "modify",
                _ => return,
            };
            for p in ev.paths {
                // Forward slashes on Windows too: clients match these against their own roots.
                let p = atlas_core::paths::normalize(&p);
                let _ = etx.send((p.to_string_lossy().into_owned(), kind.into()));
            }
        }
    })
    .map_err(|e| e.to_string())?;
    w.watch(Path::new(&path), RecursiveMode::NonRecursive)
        .map_err(|e| e.to_string())?;
    let out = tx.clone();
    let id = wid.clone();
    tokio::spawn(async move {
        while let Some(first) = erx.recv().await {
            let mut batch = vec![first];
            tokio::time::sleep(crate::fs::WATCH_DEBOUNCE).await;
            while let Ok(e) = erx.try_recv() {
                batch.push(e);
            }
            let mut by_kind: HashMap<String, Vec<String>> = HashMap::new();
            for (p, k) in batch {
                let v = by_kind.entry(k).or_default();
                if !v.contains(&p) {
                    v.push(p);
                }
            }
            for (kind, paths) in by_kind {
                let line = json!({"ev": "fs_event", "id": id, "paths": paths, "kind": kind});
                if out.send(line.to_string()).is_err() {
                    return;
                }
            }
        }
    });
    watchers.insert(wid, w);
    Ok(json!({}))
}

/// When the program in an agent's pane exits, the agent goes idle: hostd sees the exit
/// itself, so this holds with the app closed (phones would otherwise show a dead agent
/// as working). Listens like a client that wants no output; a program that already ended
/// is announced to the listener at once (`Session::attach`), so it goes idle too.
fn idle_agent_on_exit(hub: &Hub, s: &Arc<Session>) {
    let Some(pane) = s.meta.scope.pane_key.clone() else {
        return;
    };
    let (tx, mut rx) = crate::pty::out_channel();
    s.attach(
        hub.next_conn.fetch_add(1, Ordering::Relaxed),
        tx,
        false,
        false,
    );
    let agents = hub.agents.clone();
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if line.contains(r#""ev":"pty_exit""#) {
                agents.idle(&pane);
                break;
            }
        }
    });
}

/// Any agent started in a terminal of a pane reports to the hook server (the omp extension and
/// `atlas hook` need both); a launcher's own values win. Shared by `PtyCreate` and the crewmate runner.
pub(crate) fn hook_env(hub: &Hub, req: &mut crate::protocol::PtyCreate) {
    if let Some(pane) = req.scope.pane_key.clone() {
        let endpoint = paths::hook_endpoint(&hub.dir)
            .to_string_lossy()
            .into_owned();
        req.env.entry("ATLAS_PANE_KEY".into()).or_insert(pane);
        req.env
            .entry("ATLAS_HOOK_ENDPOINT".into())
            .or_insert(endpoint);
    }
}

tokio::task_local! {
    /// The phone a command is forwarded for (`Request::via`), for the length of that command.
    static VIA: String;
}

/// [`answer`] and queue its reply line on `tx`. The whole input of a held call (`agent_approval_input`) is serialized straight into
/// its line, from the shared handle, with no copy of the value; the line is queued only if it fits under the connection's byte
/// cap, else the read is refused (the client reads again when it reads), never forced into the memory of a client that stopped
/// reading.
pub(crate) async fn answer_line(hub: &Arc<Hub>, cmd: HostCmd, conn_id: u64, id: u64, tx: &Out) {
    use crate::protocol::Failure;
    if matches!(
        cmd,
        HostCmd::AgentTree { .. } | HostCmd::AgentHistory { .. } | HostCmd::AgentsOverview { .. }
    ) {
        let reply = match crate::crew::members::authorize(hub, conn_id, &cmd) {
            Ok(()) => crate::agents::serve::answer(hub, cmd, conn_id, || tx.is_closed()).await,
            Err(f) => Err(f),
        };
        let _ = tx.force(protocol::reply_failure(id, reply));
        return;
    }
    let HostCmd::AgentApprovalInput { pane, req } = &cmd else {
        let _ = tx.force(protocol::reply_failure(id, answer(hub, cmd, conn_id).await));
        return;
    };
    // The input of a call is read to answer it: what answering needs (`crew::members`).
    if let Err(f) = crate::crew::members::authorize(hub, conn_id, &cmd) {
        let _ = tx.force(protocol::reply_failure(id, Err(f)));
        return;
    }
    // Whoever may not answer a call may not read what it is for either (a crewmate's own process, above all).
    let input = crate::crew::approval::owner_only(&hub.origin_of(conn_id), "read a call's input")
        .map_err(Failure::from)
        .and_then(|()| hub.agents.approval_input(pane, req).map_err(Failure::from));
    let input = match input {
        Ok(input) => input,
        Err(f) => {
            let _ = tx.force(protocol::reply_failure(id, Err(f)));
            return;
        }
    };
    #[derive(serde::Serialize)]
    struct Data<'a> {
        tool_input: &'a Value,
    }
    #[derive(serde::Serialize)]
    struct Line<'a> {
        id: u64,
        ok: bool,
        data: Data<'a>,
    }
    let line = serde_json::to_string(&Line {
        id,
        ok: true,
        data: Data { tool_input: &input },
    });
    let refused = match line {
        Ok(line) => tx.send_within(line).err() == Some(crate::pty::Refused::Full),
        Err(_) => true,
    };
    if refused {
        let _ = tx.force(protocol::reply(
            id,
            Err("this connection has too much waiting to be sent: read again".into()),
        ));
    }
}

/// [`handle`] for every command, with the code of a failure that has one: the filesystem and `exec` (see
/// `protocol::REPLY_CODES`). Every other failure is the text it always was.
pub(crate) async fn answer(
    hub: &Arc<Hub>,
    cmd: HostCmd,
    conn_id: u64,
) -> Result<Value, crate::protocol::Failure> {
    use crate::protocol::Failure;
    // What the member behind a paired device may do, before anything runs (nothing for the owner's own clients).
    crate::crew::members::authorize(hub, conn_id, &cmd)?;
    match cmd {
        HostCmd::Exec {
            cwd,
            argv,
            env,
            stdin,
            timeout_ms,
        } => crate::exec::run(&cwd, &argv, &env, stdin.as_deref(), timeout_ms).await,
        HostCmd::WorktreeRemove { id } => {
            crate::worktrees::local::remove(hub.data_dir(), &id).await
        }
        HostCmd::FsList { path } => crate::fs::list(&path).map_err(Failure::from),
        HostCmd::FsRead { path, max, offset } => {
            crate::fs::read(&path, max, offset).map_err(Failure::from)
        }
        HostCmd::FsWrite { path, data, mode } => {
            crate::fs::write(&path, &data, mode).map_err(Failure::from)
        }
        HostCmd::FsStat { path } => crate::fs::stat(&path).map_err(Failure::from),
        HostCmd::FsMkdir { path } => crate::fs::mkdir(&path).map_err(Failure::from),
        HostCmd::FsRename { from, to } => crate::fs::rename(&from, &to).map_err(Failure::from),
        HostCmd::FsRemove { path, recursive } => {
            crate::fs::remove(&path, recursive).map_err(Failure::from)
        }
        // The GitHub App's commands fail with codes a client writes its own sentence from (`crew.github_app.*`).
        cmd @ (HostCmd::CrewGithubAppManifest { .. }
        | HostCmd::CrewGithubAppConvert { .. }
        | HostCmd::CrewGithubAppStatus {}
        | HostCmd::CrewGithubAppRemove {}) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::github::app::handle(hub, cmd, &origin).await
        }
        HostCmd::AgentApprove {
            pane,
            req,
            allow,
            scope,
            comment,
            command_id,
            action_hash,
            input_sha256,
        } => {
            // A crewmate's own process never answers a call: with its other tasks running while one is suspended, a command of
            // one task could otherwise answer the card of another (the owner's clients are not `crewmate:` connections).
            let origin = hub.origin_of(conn_id);
            crate::crew::approval::owner_only(&origin, "answer a call").map_err(Failure::from)?;
            // What a rail holds is the owner's to allow, not a member's.
            crate::crew::members::check_approve(hub, &origin, &req, allow)?;
            // An answer for a call that is not the one waiting is refused; the call keeps waiting.
            hub.agents
                .check_action_hash(&req, action_hash.as_deref())
                .map_err(Failure::from)?;
            // An allow of a call whose input the event left out is for a client that showed it: it names the digest it read.
            hub.agents
                .check_input_proof(&req, allow, input_sha256.as_deref())
                .map_err(Failure::from)?;
            let answer = || {
                hub.agents
                    .answer(
                        &pane,
                        &req,
                        crate::agents::Answer {
                            scope,
                            comment,
                            hash_bound: action_hash.is_some(),
                            ..crate::agents::Answer::person(allow, &hub.origin_of(conn_id))
                        },
                    )
                    .map(|()| (json!({}), req.clone()))
                    // Somebody was first: say who, so the client shows "Answered by Luan" instead of a missing request.
                    .map_err(
                        |e| match crate::crew::routing::approval_answered(hub, &req) {
                            Some(a) => Failure::from(a.coded()),
                            None => Failure::from(e),
                        },
                    )
            };
            // The receipts are a crewmate's: a terminal's prompt has no log to keep one in.
            match crate::crew::pane::crewmate_id(&pane).filter(|_| command_id.is_some()) {
                Some(crewmate) => hub
                    .crew
                    .store
                    .once(crewmate, command_id.as_deref(), "agent_approve", answer)
                    .map(|done| match done {
                        crate::crew::store::receipts::Done::Acted(v) => v,
                        crate::crew::store::receipts::Done::Repeat(_) => json!({}),
                    }),
                None => answer().map(|(v, _)| v),
            }
        }
        // Answered by [`answer_line`], which writes the input straight into the reply.
        HostCmd::AgentApprovalInput { .. } => {
            Err("agent_approval_input is answered line by line".into())
        }
        HostCmd::CrewmateSetApproval { id, mode } => {
            crate::crew::approval::set_approval(hub, &id, &mode, &hub.origin_of(conn_id))
        }
        // Dictation fails with codes a client writes its own sentence from (`crew.voice.*`).
        cmd @ (HostCmd::CrewVoiceStatus {}
        | HostCmd::CrewVoiceSet { .. }
        | HostCmd::CrewmateVoicePut { .. }
        | HostCmd::CrewmateTranscribe { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::voice::handle(hub, cmd, &origin).await
        }
        // The crewmate being recruited speaks through the server's engine; its failures are coded (`crew.recruit.*`).
        cmd @ HostCmd::CrewRecruitTurn { .. } => {
            let origin = hub.origin_of(conn_id);
            crate::crew::recruit::handle(hub, cmd, &origin).await
        }
        cmd @ (HostCmd::CrewToolchainStatus {} | HostCmd::CrewToolchainRecord { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::toolchain_command(hub, cmd, &origin)
        }
        // One crewmate's status, and the task an archived crewmate refuses with `crew.crewmate.archived`.
        cmd @ (HostCmd::CrewmatePause { .. }
        | HostCmd::CrewmateSetFirstMate { .. }
        | HostCmd::CrewSend { .. }
        | HostCmd::CrewmateResume { .. }
        | HostCmd::CrewmateArchive { .. }
        | HostCmd::CrewmateTask { .. }
        | HostCmd::CrewmateActionAnswer { .. }
        | HostCmd::CrewmateAnswer { .. }
        | HostCmd::CrewTaskUnblock { .. }
        | HostCmd::CrewmateNotifyAgain { .. }
        | HostCmd::CrewmateBudgetRaise { .. }
        | HostCmd::CrewmateCreate { .. }
        | HostCmd::CrewmateUpdate { .. }
        | HostCmd::CrewAguiEngineSet { .. }
        | HostCmd::CrewAguiSet { .. }
        | HostCmd::CrewAguiTokenCreate { .. }
        | HostCmd::CrewAguiTokenRevoke { .. }
        | HostCmd::CrewmateMemorySet { .. }
        | HostCmd::CrewmateMemoryArchive { .. }
        | HostCmd::CrewmateTriggersSet { .. }
        | HostCmd::CrewmateTriggerRun { .. }
        | HostCmd::CrewPrsReady {}
        | HostCmd::CrewPrsMerge { .. }
        | HostCmd::CrewmatePrWatch { .. }
        | HostCmd::CrewTelegramLink { .. }
        | HostCmd::CrewmateRoutineSet { .. }) => {
            crate::crew::handle_coded(hub, cmd, &hub.origin_of(conn_id)).await
        }
        // Settings and limits that can be over what the server has (`crew.group.slots_over_server`).
        cmd @ (HostCmd::CrewSettingsSet { .. }
        | HostCmd::CrewmateLimitsSet { .. }
        | HostCmd::CrewResourcesSet { .. }
        | HostCmd::CrewValue { .. }
        | HostCmd::CrewDigestGet {}
        | HostCmd::CrewDigestSet { .. }
        | HostCmd::CrewDigestList { .. }
        | HostCmd::CrewPolicyGet { .. }
        | HostCmd::CrewPolicySet { .. }
        | HostCmd::CapabilityList { .. }
        | HostCmd::CapabilitySet { .. }
        | HostCmd::CrewmateCapabilitySet { .. }
        | HostCmd::CapabilityServerSet { .. }
        | HostCmd::CapabilityServerDelete { .. }
        | HostCmd::CrewDryRun { .. }
        | HostCmd::CrewReplays { .. }
        | HostCmd::CrewEngineAccountAdd { .. }
        | HostCmd::CrewEngineAccountRemove { .. }
        | HostCmd::CrewmateRecordingSet { .. }) => {
            crate::crew::handle_coded(hub, cmd, &hub.origin_of(conn_id)).await
        }
        // A crewmate's secrets and what the owner does with them: coded (`crew.secret.*`), owner only.
        cmd @ (HostCmd::CrewmateSecretSet { .. }
        | HostCmd::CrewmateSecrets { .. }
        | HostCmd::CrewSecretRevoke { .. }
        | HostCmd::CrewSecretRestore { .. }
        | HostCmd::CrewSecretModeSet { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::handlers::secrets::handle(hub, cmd, &origin)
        }
        // A project chat's failures carry a code and the next step (`chat.*`).
        HostCmd::Chat(cmd) => {
            let origin = hub.chat.origin(conn_id, hub.origin_of(conn_id));
            crate::chat::handle_coded(hub, cmd, &origin).await
        }
        // The people of the server and their roles (`crew.member.*`), owner only.
        cmd @ (HostCmd::MemberList {}
        | HostCmd::MemberPrefs {}
        | HostCmd::MemberPrefsSet { .. }
        | HostCmd::MemberAdd { .. }
        | HostCmd::MemberSet { .. }
        | HostCmd::MemberRemove { .. }
        | HostCmd::MemberAssign { .. }
        | HostCmd::MemberLeave {}
        | HostCmd::MemberDeviceRevoke { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::members::handle(hub, cmd, &origin)
        }
        // Who has a chat open and who is typing (#1316): hostd keeps it per connection and pushes the changes.
        HostCmd::CrewPresenceSet {
            crewmate_id,
            typing,
        } => {
            if !hub.crew_host {
                return Err("this computer is not a crew server (atlas crew install)".into());
            }
            let origin = hub.origin_of(conn_id);
            crate::crew::presence::set(hub, conn_id, &origin, crewmate_id, typing)
                .map_err(Failure::from)
        }
        HostCmd::CrewPresence {} => {
            if !hub.crew_host {
                return Err("this computer is not a crew server (atlas crew install)".into());
            }
            Ok(crate::crew::presence::read(hub))
        }
        // Invites: the owner makes, lists, renews and revokes them (`crew.invite.*`).
        cmd @ (HostCmd::InviteCreate { .. }
        | HostCmd::InviteList {}
        | HostCmd::InviteRenew { .. }
        | HostCmd::InviteRevoke { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::members::invites::handle(hub, cmd, &origin).await
        }
        // Organization memory fails with codes a client writes its own sentence from (`crew.knowledge.*`).
        cmd @ (HostCmd::KnowledgeList { .. }
        | HostCmd::KnowledgeAdd { .. }
        | HostCmd::KnowledgeUpdate { .. }
        | HostCmd::KnowledgeDecide { .. }
        | HostCmd::KnowledgePolicySet { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::knowledge::handle(hub, cmd, &origin)
        }
        // Crew groups fail with codes a client writes its own sentence from (`crew.group.*`).
        cmd @ (HostCmd::GroupList {}
        | HostCmd::GroupCreate { .. }
        | HostCmd::GroupUpdate { .. }
        | HostCmd::GroupDelete { .. }
        | HostCmd::GroupPause { .. }
        | HostCmd::GroupResume { .. }
        | HostCmd::GroupInstructions { .. }
        | HostCmd::GroupInstructionsSet { .. }
        | HostCmd::GroupSecrets { .. }
        | HostCmd::GroupSecretSet { .. }
        | HostCmd::GroupSecretDelete { .. }
        | HostCmd::GroupDefaultsSet { .. }
        | HostCmd::CrewmateSetGroup { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::groups::handle(hub, cmd, &origin)
        }
        // Teams, a crewmate's place and the delegation pairs of an edge (`crew.team.*`, `crew.org.*`).
        cmd @ (HostCmd::TeamCreate { .. }
        | HostCmd::TeamUpdate { .. }
        | HostCmd::TeamDelete { .. }
        | HostCmd::CrewmateOrgSet { .. }
        | HostCmd::CrewmateOrgAllowDelegation { .. }) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::org::handle(hub, cmd, &origin)
        }
        cmd @ (HostCmd::CrewAuditVerify { .. }
        | HostCmd::CrewAuditHead { .. }
        | HostCmd::CrewAuditAccept { .. }
        | HostCmd::CrewAuditKey {}) => {
            let origin = hub.origin_of(conn_id);
            crate::crew::audit_chain::handle(hub, cmd, &origin).await
        }
        cmd => handle(hub, cmd, conn_id).await.map_err(Failure::Text),
    }
}

pub(crate) async fn handle(hub: &Arc<Hub>, cmd: HostCmd, conn_id: u64) -> Result<Value, String> {
    let e = |e: anyhow::Error| format!("{e:#}");
    match cmd {
        HostCmd::PtyCreate(mut req) => {
            // Any agent started in a terminal of a pane reports to the hook server (the omp
            // extension and `atlas hook` need both); a launcher's own values win.
            if let Some(pane) = req.scope.pane_key.clone() {
                let endpoint = paths::hook_endpoint(&hub.dir)
                    .to_string_lossy()
                    .into_owned();
                req.env.entry("ATLAS_PANE_KEY".into()).or_insert(pane);
                req.env
                    .entry("ATLAS_HOOK_ENDPOINT".into())
                    .or_insert(endpoint);
            }
            // Off the runtime: the first spawn of a daemon whose probe has not finished waits for the
            // login shell's rc files, and forking a pty blocks too; neither may stall other requests.
            let scroll = hub.scroll_dir.clone();
            let s = tokio::task::spawn_blocking(move || Session::spawn(req, &scroll))
                .await
                .map_err(|e| e.to_string())?
                .map_err(e)?;
            let id = s.id.clone();
            idle_agent_on_exit(hub, &s);
            hub.sessions.lock().insert(id.clone(), s);
            Ok(json!({"pty": id}))
        }
        HostCmd::PtyDetach { pty } => {
            hub.get(&pty)?.detach(conn_id);
            Ok(json!({}))
        }
        HostCmd::PtyWrite { pty, data } => {
            let bytes = B64.decode(data).map_err(|x| x.to_string())?;
            hub.get(&pty)?.write(&bytes).map_err(e)?;
            Ok(json!({}))
        }
        HostCmd::PtyResize { pty, cols, rows } => {
            hub.get(&pty)?.resize(cols, rows).map_err(e)?;
            Ok(json!({}))
        }
        HostCmd::PtySignal { pty, signal } => {
            hub.get(&pty)?.signal(&signal).map_err(e)?;
            Ok(json!({}))
        }
        HostCmd::PtyKill { pty } => {
            let s = hub.get(&pty)?;
            s.kill().await;
            hub.sessions.lock().remove(&pty);
            s.remove_files();
            Ok(json!({}))
        }
        HostCmd::PtyList {} => {
            let mut all: Vec<_> = hub.sessions.lock().values().cloned().collect();
            all.sort_by_key(|s| s.meta.created_at);
            Ok(json!({"ptys": all.iter().map(|s| s.summary()).collect::<Vec<_>>()}))
        }
        HostCmd::PtyInfo { pty } => {
            let s = hub.get(&pty)?;
            // `ps` is a blocking fork: not on a runtime worker.
            let sc = s.clone();
            let mut v = tokio::task::spawn_blocking(move || sc.info_summary())
                .await
                .map_err(|e| e.to_string())?;
            v["cwd_now"] = json!(s.cwd_now().await);
            Ok(v)
        }
        HostCmd::PtyRead { pty, lines } => Ok(json!({"text": hub.get(&pty)?.read_text(lines)})),
        HostCmd::PtyClear { pty } => {
            hub.get(&pty)?.clear();
            Ok(json!({}))
        }
        // Answered by `answer`, which keeps the code of their failures.
        HostCmd::Exec { .. }
        | HostCmd::FsList { .. }
        | HostCmd::FsRead { .. }
        | HostCmd::FsWrite { .. }
        | HostCmd::FsStat { .. }
        | HostCmd::FsMkdir { .. }
        | HostCmd::FsRename { .. }
        | HostCmd::FsRemove { .. }
        | HostCmd::WorktreeRemove { .. } => Err("handled by answer".into()),
        HostCmd::Info {} => Ok(hub.info()),
        HostCmd::AtlasUpdateCheck {} => crate::update::check(hub).await,
        HostCmd::AtlasUpdate {} => crate::update::start(hub, &hub.origin_of(conn_id)).await,
        HostCmd::AgentBind { pane, agent, cwd } => {
            hub.agents.bind(&pane, &agent, &cwd);
            Ok(json!({}))
        }
        HostCmd::AgentPaneExited { pane } => {
            hub.agents.idle(&pane);
            Ok(json!({}))
        }
        HostCmd::AgentSend { pane, text, steer } => agent_send(hub, &pane, &text, steer).await,
        cmd @ (HostCmd::AgentTree { .. }
        | HostCmd::AgentHistory { .. }
        | HostCmd::AgentsOverview { .. }) => {
            crate::agents::serve::answer(hub, cmd, conn_id, || false)
                .await
                .map_err(String::from)
        }
        HostCmd::AgentInterrupt { pane } => agent_interrupt(hub, &pane),
        HostCmd::AgentLaunch {
            project,
            agent,
            prompt,
            worktree,
        } => agent_launch(hub, &project, &agent, prompt, worktree).await,
        HostCmd::PtyOpen {
            project,
            worktree,
            crewmate,
        } => crate::mobile::shell::open(hub, conn_id, project, worktree, crewmate).await,
        HostCmd::WorktreeList { project } => {
            crate::worktrees::local::list(hub.data_dir(), &project).await
        }
        HostCmd::WorktreeCreate {
            project,
            name,
            base,
        } => {
            crate::worktrees::local::create(
                hub.data_dir(),
                &project,
                crate::worktrees::local::CreateReq { name, base },
            )
            .await
        }
        HostCmd::ProjectList {} => {
            let (panes, status) = agent_panes(hub).await;
            crate::projects::list(hub.data_dir(), &panes, &status).await
        }
        HostCmd::ProjectDetail { id } => {
            let (panes, status) = agent_panes(hub).await;
            crate::projects::detail(hub.data_dir(), &id, &panes, &status).await
        }
        HostCmd::ProjectLogs {
            id,
            service,
            lines,
            query,
        } => crate::projects::logs(hub.data_dir(), &id, service, lines, query).await,
        HostCmd::ProjectService { id, service, op } => {
            crate::projects::service(hub.data_dir(), &id, service, &op).await
        }
        HostCmd::ProjectAction { id, key, confirmed } => {
            crate::projects::action(hub.data_dir(), &id, &key, confirmed).await
        }
        HostCmd::GitStatus { root } => crate::git::status(hub.data_dir(), &root).await,
        HostCmd::GitDiff { root, path, staged } => {
            crate::git::diff(hub.data_dir(), &root, path, staged).await
        }
        HostCmd::GitStage { root, paths } => crate::git::stage(hub.data_dir(), &root, &paths).await,
        HostCmd::GitUnstage { root, paths } => {
            crate::git::unstage(hub.data_dir(), &root, &paths).await
        }
        HostCmd::GitCommit { root, message } => {
            crate::git::commit(hub.data_dir(), &root, &message).await
        }
        HostCmd::GitCommitMessage { root } => {
            crate::git::commit_message(hub.data_dir(), &root).await
        }
        HostCmd::GitPush { root } => crate::git::push(hub.data_dir(), &root).await,
        HostCmd::GitPrCreate {
            root,
            title,
            body,
            base,
        } => crate::git::pr_create(hub.data_dir(), &root, &title, &body, base.as_deref()).await,
        HostCmd::MobilePairStart {} => {
            hub.mobile.ensure_endpoint().await?;
            hub.mobile.pair_start()
        }
        HostCmd::MobileDevices {} => Ok(json!({"devices": hub.mobile.devices_view()})),
        HostCmd::MobileRename { node_id, name } => {
            hub.mobile.rename(&node_id, &name).map(|()| json!({}))
        }
        HostCmd::MobileActivity { node_id, limit } => Ok(json!({
            "activity": hub.mobile.activity(&node_id, limit.unwrap_or(50)),
        })),
        HostCmd::MobileRevoke { node_id } => {
            hub.crew.revoke_device_tokens(&node_id);
            // The crew servers behind this Mac hold the phone's tokens too (it registered through
            // `crew_call`): taking trust away must reach them, not only this Mac's own store.
            hub.crew_relay.forget_phone(&node_id);
            hub.mobile.revoke(&node_id).map(|()| json!({}))
        }
        HostCmd::MobileSetScopes { node_id, scopes } => {
            hub.mobile.set_scopes(&node_id, scopes).map(|()| json!({}))
        }
        // Any hostd takes a phone's push registration, not only a crew server: a phone paired to a
        // Mac alone hears about its agents. The phone's node id comes from its connection.
        HostCmd::PushRegister {
            token,
            platform,
            grant,
            node,
        } => {
            let origin = hub.origin_of(conn_id);
            // A phone's own connection names it. Otherwise the registration came through the Mac's relay,
            // which names the phone it relayed for; a client that names none stays a token with no phone.
            let node = origin.strip_prefix("phone:").unwrap_or(&node);
            hub.crew.register_token(node, &token, &platform, grant);
            Ok(json!({}))
        }
        HostCmd::PushForget { node } => {
            hub.crew.revoke_device_tokens(&node);
            Ok(json!({}))
        }
        HostCmd::PushUnregister { token } => {
            hub.crew.unregister_token(&token);
            Ok(json!({}))
        }
        HostCmd::AgentApproveVoice {
            pane,
            req,
            transcript,
            lang,
        } => crate::crew::voice_card::approve(
            hub,
            &pane,
            &req,
            &transcript,
            lang.as_deref(),
            &hub.origin_of(conn_id),
        )
        .map_err(String::from),
        HostCmd::CrewmateActionAnswerVoice {
            id,
            task,
            transcript,
            lang: _,
        } => {
            if !hub.crew_host {
                return Err("this computer is not a crew server (atlas crew install)".into());
            }
            crate::crew::voice_card::answer_action(
                hub,
                &id,
                &task,
                &transcript,
                &hub.origin_of(conn_id),
            )
            .map_err(String::from)
        }
        HostCmd::AgentStatusAll {} => Ok(json!({
            "panes": hub.agents.all(),
            "hook_port": *hub.agents.port.lock(),
            "pending_approvals": hub.agents.pending_approvals(),
        })),
        HostCmd::AgentIntegrations {} => Ok(crate::agents::integrations::all().await),
        HostCmd::Upgrade { exe } => crate::upgrade::run(hub, &exe).await,
        HostCmd::UpgradeAnnounce { to, by } => {
            crate::upgrade::announce(hub, to.as_deref(), by.as_deref());
            Ok(json!({}))
        }
        HostCmd::PushWants { caps } => Ok(hub.want(conn_id, &caps)),
        HostCmd::Chat(cmd) => {
            let origin = hub.chat.origin(conn_id, hub.origin_of(conn_id));
            crate::chat::handle(hub, cmd, &origin).await
        }
        HostCmd::CrewmateSetApproval { id, mode } => {
            crate::crew::approval::set_approval(hub, &id, &mode, &hub.origin_of(conn_id))
                .map_err(String::from)
        }
        crewmate @ (HostCmd::CrewmateList {}
        | HostCmd::CrewmateDelete { .. }
        | HostCmd::CrewmateAttachmentPut { .. }
        | HostCmd::CrewmateAttachment { .. }
        | HostCmd::CrewmateTasks { .. }
        | HostCmd::CrewAttention {}
        | HostCmd::CrewRunSince { .. }
        | HostCmd::CrewTextSince { .. }
        | HostCmd::CrewSync { .. }
        | HostCmd::CrewAguiEngineGet { .. }
        | HostCmd::CrewAguiGet {}
        | HostCmd::CrewmateCancel { .. }
        | HostCmd::CrewAttentionDismiss { .. }
        | HostCmd::CrewmateMemory { .. }
        | HostCmd::CrewmateAnswer { .. }
        | HostCmd::CrewmateUsage { .. }
        | HostCmd::CrewmateAudit { .. }
        | HostCmd::CrewAudit { .. }
        | HostCmd::EngineLimits {}
        | HostCmd::CrewTelegramSet { .. }
        | HostCmd::CrewTelegramStatus {}
        | HostCmd::CrewGithubStatus {}
        | HostCmd::CrewGithubLoginStart {}
        | HostCmd::CrewGithubLoginPoll {}
        | HostCmd::CrewGithubLoginCancel {}
        | HostCmd::CrewGithubLogout {}
        | HostCmd::CrewGithubConnectResume {}
        | HostCmd::CrewPause {}
        | HostCmd::CrewResume {}
        | HostCmd::CrewSettingsGet {}
        | HostCmd::CrewResourcesGet {}
        | HostCmd::CrewmateResources { .. }
        | HostCmd::CrewEngineStatus { .. }
        | HostCmd::CrewPlanUsage { .. }) => crate::crew::handle(hub, crewmate).await,
        HostCmd::CrewEngineLogin {
            engine,
            crewmate,
            account,
        } => {
            if !hub.crew_host {
                return Err("this computer is not a crew server (atlas crew install)".into());
            }
            crate::crew::engine_login::login(
                hub,
                conn_id,
                &engine,
                crewmate.as_deref(),
                account.as_deref(),
            )
            .await
        }
        HostCmd::CrewServers {} => Ok(hub.crew_relay.servers()),
        HostCmd::CrewCall { server, cmd, args } => {
            let origin = hub.origin_of(conn_id);
            let args = stamp_phone(&origin, &cmd, args);
            // The crew server's own audit says who did it: the phone, not this Mac's relay.
            let via = origin.starts_with("phone:").then_some(origin.as_str());
            hub.crew_relay.call(&server, &cmd, args, via).await
        }
        HostCmd::MobileInvite { url, name } => {
            hub.mobile.mobile_invite(url, name, hub);
            Ok(json!({}))
        }
        HostCmd::MobileInvites {} => {
            let invites = hub.mobile.mobile_invites();
            Ok(json!({ "invites": invites }))
        }
        HostCmd::MobileInviteDismiss { url } => {
            hub.mobile.mobile_invite_dismiss(&url);
            Ok(json!({}))
        }
        lsp @ (HostCmd::LspOpen { .. }
        | HostCmd::LspChange { .. }
        | HostCmd::LspClose { .. }
        | HostCmd::LspSave { .. }
        | HostCmd::LspRequest { .. }
        | HostCmd::LspCancel { .. }
        | HostCmd::LspStatus {}
        | HostCmd::LspCatalog {}
        | HostCmd::LspInstall { .. }
        | HostCmd::LspUninstall { .. }
        | HostCmd::LspRestart { .. }
        | HostCmd::LspLog { .. }
        | HostCmd::LspApplyEditResult { .. }) => crate::lsp::handle(hub, lsp, conn_id)
            .await
            .unwrap_or_else(|| Err("not an lsp command".into())),
        HostCmd::PtyAttach { .. }
        | HostCmd::PtyAttachRaw { .. }
        | HostCmd::FsWatch { .. }
        | HostCmd::FsUnwatch { .. }
        | HostCmd::Shutdown {}
        | HostCmd::CrewGithubAppManifest { .. }
        | HostCmd::CrewGithubAppConvert { .. }
        | HostCmd::CrewGithubAppStatus {}
        | HostCmd::CrewGithubAppRemove {}
        | HostCmd::CrewVoiceStatus {}
        | HostCmd::CrewVoiceSet { .. }
        | HostCmd::CrewToolchainStatus {}
        | HostCmd::CrewToolchainRecord { .. }
        | HostCmd::CrewmateVoicePut { .. }
        | HostCmd::CrewmateTranscribe { .. }
        | HostCmd::CrewmatePause { .. }
        | HostCmd::CrewmateSetFirstMate { .. }
        | HostCmd::CrewSend { .. }
        | HostCmd::CrewmateResume { .. }
        | HostCmd::CrewmateArchive { .. }
        | HostCmd::CrewmateTask { .. }
        | HostCmd::CrewSettingsSet { .. }
        | HostCmd::CrewValue { .. }
        | HostCmd::CrewDigestGet {}
        | HostCmd::CrewDigestSet { .. }
        | HostCmd::CrewDigestList { .. }
        | HostCmd::CrewPolicyGet { .. }
        | HostCmd::CrewPolicySet { .. }
        | HostCmd::CapabilityList { .. }
        | HostCmd::CapabilitySet { .. }
        | HostCmd::CrewmateCapabilitySet { .. }
        | HostCmd::CapabilityServerSet { .. }
        | HostCmd::CapabilityServerDelete { .. }
        | HostCmd::CrewDryRun { .. }
        | HostCmd::CrewReplays { .. }
        | HostCmd::CrewEngineAccountAdd { .. }
        | HostCmd::CrewEngineAccountRemove { .. }
        | HostCmd::CrewmateRecordingSet { .. }
        | HostCmd::CrewmateLimitsSet { .. }
        | HostCmd::CrewResourcesSet { .. }
        | HostCmd::CrewmateCreate { .. }
        | HostCmd::CrewmateUpdate { .. }
        | HostCmd::CrewAguiEngineSet { .. }
        | HostCmd::CrewAguiSet { .. }
        | HostCmd::CrewAguiTokenCreate { .. }
        | HostCmd::CrewAguiTokenRevoke { .. }
        | HostCmd::CrewmateTriggersSet { .. }
        | HostCmd::CrewmateTriggerRun { .. }
        | HostCmd::CrewPrsReady {}
        | HostCmd::CrewPrsMerge { .. }
        | HostCmd::CrewmatePrWatch { .. }
        | HostCmd::CrewmateRoutineSet { .. }
        | HostCmd::CrewmateMemorySet { .. }
        | HostCmd::CrewmateMemoryArchive { .. }
        | HostCmd::CrewmateActionAnswer { .. }
        | HostCmd::CrewmateBudgetRaise { .. }
        | HostCmd::CrewTaskUnblock { .. }
        | HostCmd::CrewmateNotifyAgain { .. }
        | HostCmd::AgentApprove { .. }
        | HostCmd::AgentApprovalInput { .. }
        | HostCmd::GroupList {}
        | HostCmd::GroupCreate { .. }
        | HostCmd::GroupUpdate { .. }
        | HostCmd::GroupDelete { .. }
        | HostCmd::GroupPause { .. }
        | HostCmd::GroupResume { .. }
        | HostCmd::GroupInstructions { .. }
        | HostCmd::GroupInstructionsSet { .. }
        | HostCmd::GroupSecrets { .. }
        | HostCmd::GroupSecretSet { .. }
        | HostCmd::GroupSecretDelete { .. }
        | HostCmd::CrewAuditVerify { .. }
        | HostCmd::CrewAuditHead { .. }
        | HostCmd::CrewAuditAccept { .. }
        | HostCmd::CrewAuditKey {}
        | HostCmd::CrewRecruitTurn { .. }
        | HostCmd::GroupDefaultsSet { .. }
        | HostCmd::CrewmateSecretSet { .. }
        | HostCmd::CrewmateSecrets { .. }
        | HostCmd::CrewSecretRevoke { .. }
        | HostCmd::CrewSecretRestore { .. }
        | HostCmd::CrewSecretModeSet { .. }
        | HostCmd::KnowledgeList { .. }
        | HostCmd::KnowledgeAdd { .. }
        | HostCmd::KnowledgeUpdate { .. }
        | HostCmd::KnowledgeDecide { .. }
        | HostCmd::KnowledgePolicySet { .. }
        | HostCmd::TeamCreate { .. }
        | HostCmd::TeamUpdate { .. }
        | HostCmd::TeamDelete { .. }
        | HostCmd::CrewmateOrgSet { .. }
        | HostCmd::CrewmateOrgAllowDelegation { .. }
        | HostCmd::MemberList {}
        | HostCmd::MemberPrefs {}
        | HostCmd::MemberPrefsSet { .. }
        | HostCmd::MemberAdd { .. }
        | HostCmd::MemberSet { .. }
        | HostCmd::MemberRemove { .. }
        | HostCmd::MemberAssign { .. }
        | HostCmd::CrewTelegramLink { .. }
        | HostCmd::MemberLeave {}
        | HostCmd::MemberDeviceRevoke { .. }
        | HostCmd::CrewPresenceSet { .. }
        | HostCmd::CrewPresence {}
        | HostCmd::InviteCreate { .. }
        | HostCmd::InviteList {}
        | HostCmd::InviteRenew { .. }
        | HostCmd::InviteRevoke { .. }
        | HostCmd::CrewmateSetGroup { .. } => Err("handled by connection".into()),
    }
}

/// What a phone's `crew_call` carries to the crew server: its own node id on a `push_register`, so the crew
/// server files the token under that phone (the relay's connection is no phone, and the token used to land
/// with no owner that revoking could find). Whatever the phone put in `node` is overwritten, never trusted.
fn stamp_phone(origin: &str, cmd: &str, mut args: Value) -> Value {
    if cmd == "push_register"
        && let (Some(node), Some(o)) = (origin.strip_prefix("phone:"), args.as_object_mut())
    {
        o.insert("node".into(), json!(node));
    }
    args
}

/// Serve a `pty_attach_raw` connection: reply line, then raw bytes until the pty
/// exits or the client hangs up.
#[allow(clippy::too_many_arguments)]
async fn raw(
    s: Arc<Session>,
    conn_id: u64,
    replay: bool,
    id: u64,
    tx: Out,
    writer: tokio::task::JoinHandle<ipc::WriteHalf>,
    mut lines: BufReader<ipc::ReadHalf>,
) {
    let (rtx, mut rrx) = mpsc::channel::<Vec<u8>>(crate::pty::RAW_QUEUE);
    // Subscribe before replying: output produced meanwhile queues in `rrx`.
    let info = s.attach_raw(conn_id, rtx, replay);
    let _ = tx.force(protocol::reply(id, Ok(info)));
    drop(tx);
    // In-flight slow commands hold `tx` clones; the writer ends after their replies.
    let Ok(mut w) = writer.await else {
        s.detach(conn_id);
        return;
    };
    loop {
        tokio::select! {
            chunk = rrx.recv() => match chunk {
                Some(c) => if w.write_all(&c).await.is_err() { break },
                None => break,
            },
            // The client sends nothing on a raw connection: any line or EOF ends it.
            _ = read_line(&mut lines, LongLine::Skip) => break,
        }
    }
    s.detach(conn_id);
    let _ = w.shutdown().await;
}

/// `(pane_key, cwd)` of every live terminal that belongs to a pane, and the agent status
/// of all panes: what [`crate::projects`] needs to attach agents to projects. A lab owns no
/// terminal, so it asks the main hostd for its terminals.
async fn agent_panes(hub: &Hub) -> (Vec<(String, String)>, Value) {
    let panes = match &hub.lab {
        Some(lab) => lab.panes().await,
        None => hub
            .sessions_snapshot()
            .into_iter()
            .filter(|s| s.exited().is_none())
            .filter_map(|s| Some((s.meta.scope.pane_key.clone()?, s.meta.cwd.clone())))
            .collect(),
    };
    (
        panes,
        serde_json::to_value(hub.agents.all()).unwrap_or_default(),
    )
}

/// Type a prompt into an agent's terminal: text, then Enter as a separate write (TUI
/// agents such as omp treat a pasted `\r` inside the text as part of it). Refused while
/// the agent works, so a phone never interleaves keystrokes with a running turn, except as
/// `steer` to omp, which queues it for the turn ([`crate::agents::send_allowed`]).
async fn agent_send(hub: &Hub, pane: &str, text: &str, steer: bool) -> Result<Value, String> {
    let st = hub.agents.status_of(pane).ok_or("unknown agent pane")?;
    crate::agents::send_allowed(st.state, &st.agent, steer).map_err(str::to_string)?;
    let s = agent_pty(hub, pane)?;
    s.write(text.as_bytes()).map_err(|e| format!("{e:#}"))?;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    s.write(b"\r").map_err(|e| format!("{e:#}"))?;
    Ok(json!({}))
}

/// The live terminal of an agent pane.
fn agent_pty(hub: &Hub, pane: &str) -> Result<Arc<Session>, String> {
    hub.sessions_snapshot()
        .into_iter()
        .find(|s| s.meta.scope.pane_key.as_deref() == Some(pane) && s.exited().is_none())
        .ok_or_else(|| "no terminal for pane".to_string())
}

/// Escape stops a running turn in omp, Claude Code and Codex alike. Refused unless the agent
/// works, so a stale tap never clears a prompt the user is typing on the desktop.
fn agent_interrupt(hub: &Hub, pane: &str) -> Result<Value, String> {
    use crate::agents::State;
    match hub.agents.state_of(pane) {
        Some(State::Working | State::Blocked | State::Waiting) => {}
        None => return Err("unknown agent pane".into()),
        Some(_) => return Err("agent is not working".into()),
    }
    agent_pty(hub, pane)?
        .write(b"\x1b")
        .map_err(|e| format!("{e:#}"))?;
    Ok(json!({}))
}

/// A new agent terminal in a project, or in one of its worktrees. With Atlas Desktop running it opens a real
/// tab there (`terminal_create` on its control socket: the app owns tabs, so the user sees it); with the app
/// closed hostd starts the terminal itself (see [`crate::agents::launch_plan`]) and the agent's hooks report
/// under its pane. A desktop that answers with an error is not "closed": the error is returned, never retried here.
async fn agent_launch(
    hub: &Hub,
    project: &str,
    agent: &str,
    prompt: Option<String>,
    worktree: Option<String>,
) -> Result<Value, String> {
    let dir = hub.data_dir();
    let (worktree_id, cwd) = match worktree.filter(|w| !w.is_empty()) {
        Some(w) => {
            // A worktree of THIS project's repo, by id: another repo's, or a path, is refused.
            let listed = crate::worktrees::local::list(dir, project).await?;
            let ok = listed["worktrees"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["id"] == w.as_str()));
            if !ok {
                return Err(format!("unknown worktree {w} in this project"));
            }
            let cwd = crate::worktrees::local::dir_of(dir, &w)?;
            (w, cwd)
        }
        None => (project.to_string(), crate::projects::root_of(dir, project)?),
    };
    if !cwd.is_dir() {
        return Err(format!("{} no longer exists", cwd.display()));
    }
    let prompt = prompt.filter(|p| !p.trim().is_empty());

    // The desktop first. Same budget as the CLI's `atlas term new`: the agent binary may take a while to start.
    let ctl = hub.desktop.clone();
    let args = json!({
        "worktree": cwd.to_string_lossy(),
        "agent": agent,
        "prompt": prompt,
    });
    let asked = tokio::task::spawn_blocking(move || {
        ctl.call_checked("terminal_create", &args, std::time::Duration::from_secs(60))
    })
    .await
    .map_err(|e| e.to_string())?;
    match asked {
        Ok(tab) => return Ok(json!({"pane": tab["tab"], "pty": tab["pty"]})),
        Err(atlas_core::desktop_ctl::CallError::Failed(e)) => return Err(format!("{e:#}")),
        Err(atlas_core::desktop_ctl::CallError::NotRunning) => {}
    }

    let bin = crate::agents::launch::resolve_bin(agent)?;
    let pane = paths::new_id();
    let mut req = crate::agents::launch_plan(
        dir,
        agent,
        &bin,
        &cwd,
        &worktree_id,
        &pane,
        prompt.as_deref(),
    )?;
    hook_env(hub, &mut req);
    let scroll = hub.scroll_dir.clone();
    let session = tokio::task::spawn_blocking(move || Session::spawn(req, &scroll))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))?;
    let pty = session.id.clone();
    idle_agent_on_exit(hub, &session);
    hub.sessions.lock().insert(pty.clone(), session);
    Ok(json!({"pane": pane, "pty": pty}))
}

/// The singleton lock on every OS (#300): `atlas_core::sys::try_lock` is `flock` on Unix and
/// `LockFileEx` on Windows, so a held lock is simulated the same way everywhere.
#[cfg(test)]
mod lock_tests {
    use super::*;

    /// A daemon that holds the pid lock, with `pid_text` in the pid file: what a starter sees while
    /// the owner is between `set_len(0)` and writing its pid (`""`), or has left garbage.
    fn owner(dir: &Path, pid_text: &str) -> std::fs::File {
        let f = try_lock(&paths::pid(dir)).unwrap().expect("free lock");
        f.set_len(0).unwrap();
        std::io::Write::write_all(&mut &f, pid_text.as_bytes()).unwrap();
        f
    }

    /// Regression #300: `write_pid` truncates before it writes, and a starter that read the empty
    /// file took the live lock for orphaned: it moved `hostd.pid` aside and rebound `hostd.sock`
    /// under the running daemon. A held lock with an empty or unparsable pid file is alive.
    #[tokio::test]
    async fn a_held_lock_with_an_empty_or_garbled_pid_file_is_refused_and_nothing_is_touched() {
        for text in ["", "   \n", "not a pid"] {
            let tmp = tempfile::tempdir().unwrap();
            let dir = tmp.path();
            let _owner = owner(dir, text);
            let sock = paths::socket(dir);
            let live = ipc::Listener::bind(&sock).unwrap();

            let err = serve_with(dir, ServeOpts::default())
                .await
                .expect_err("a second hostd must not start");
            assert!(
                err.to_string().contains("another atlas hostd is running"),
                "{text:?}: {err:#}"
            );
            assert!(paths::pid(dir).exists(), "{text:?}: pid file moved aside");
            assert!(!dir.join("hostd.pid.orphaned").exists(), "{text:?}");
            assert_eq!(std::fs::read_to_string(paths::pid(dir)).unwrap(), text);
            // The socket is still the first daemon's: a connection reaches ITS listener.
            let _c = ipc::connect(&sock).await.expect("socket rebound");
            tokio::time::timeout(atlas_core::scaling::HANG, live.accept())
                .await
                .unwrap_or_else(|_| panic!("{text:?}: the first daemon's socket was replaced"))
                .unwrap();
        }
    }

    /// Windows has no recovery, Unix only recovers a lock whose pid file names no hostd: a held lock
    /// is refused either way. #300 asks for this on every OS.
    #[test]
    fn a_held_lock_refuses_a_second_starter() {
        let tmp = tempfile::tempdir().unwrap();
        let _owner = owner(tmp.path(), "");
        assert!(lock_pid(tmp.path()).is_err());
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::io::AsyncBufReadExt;

    /// Another open file description holding the `flock`, like a process that inherited the
    /// lock fd from a daemon that is gone.
    fn hold(path: &Path) -> std::fs::File {
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .unwrap();
        // SAFETY: valid fd owned by `f`.
        assert_eq!(
            unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
        f
    }

    fn dead_pid() -> u32 {
        let mut c = std::process::Command::new("true").spawn().unwrap();
        let pid = c.id();
        c.wait().unwrap();
        pid
    }

    /// Regression (1.5.0-alpha.8): a dead hostd's lock still held by a process that inherited
    /// the fd (a language server started after a takeover) made every start fail with "another
    /// atlas hostd is running", forever, and Restart went through the same path. With no live
    /// hostd behind it, the lock is orphaned: the new daemon takes a fresh pid file.
    #[test]
    fn a_lock_held_without_a_live_hostd_is_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let _orphan = hold(&paths::pid(dir.path()));
        std::fs::write(paths::pid(dir.path()), dead_pid().to_string()).unwrap();
        let _lock = lock_pid(dir.path()).expect("orphaned lock is recovered");
        let written = std::fs::read_to_string(paths::pid(dir.path())).unwrap();
        assert_eq!(written, std::process::id().to_string());
    }

    /// The pid file can name a recycled pid that now belongs to an unrelated live process.
    #[test]
    fn a_lock_whose_pid_is_not_a_hostd_is_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let _orphan = hold(&paths::pid(dir.path()));
        std::fs::write(paths::pid(dir.path()), std::process::id().to_string()).unwrap();
        assert!(lock_pid(dir.path()).is_ok());
    }

    /// Recovery never yields two holders: the first recovery's lock stays exclusive.
    #[test]
    fn a_second_start_after_a_recovery_is_refused_while_the_first_holds() {
        let dir = tempfile::tempdir().unwrap();
        let _orphan = hold(&paths::pid(dir.path()));
        std::fs::write(paths::pid(dir.path()), dead_pid().to_string()).unwrap();
        let _first = lock_pid(dir.path()).unwrap();
        // What a second daemon's own flock would do on the pid file now in place.
        let second = hold_attempt(dir.path());
        assert!(second.is_err(), "the recovered lock must stay exclusive");
    }

    /// A plain flock attempt on the current pid file, as a second daemon's would start.
    fn hold_attempt(dir: &Path) -> Result<std::fs::File> {
        let f = std::fs::File::open(paths::pid(dir))?;
        // SAFETY: valid fd owned by `f`.
        if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(anyhow!("held"));
        }
        Ok(f)
    }

    /// A hostd on a temp dir and a hand-driven connection to it (requests are written in
    /// one go, without waiting for replies, the way a fast typist or a paste arrives). Its registry is
    /// the temp dir too (never the user's `~/.atlas`), holding one update check, so `info` is the same
    /// on every machine.
    async fn wire() -> (tempfile::TempDir, crate::client::HostClient, ipc::Stream) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let registry = tmp.path().join("registry");
        std::fs::create_dir_all(&registry).unwrap();
        let followed = atlas_core::channel::effective(
            std::env::var(atlas_core::channel::ENV).ok().as_deref(),
            atlas_core::channel::Channel::default(),
        );
        std::fs::write(
            registry.join(atlas_core::update_cache::FILE),
            json!({"last_checked": 1_700_000_000u64, "available_version": null, "channel": followed})
                .to_string(),
        )
        .unwrap();
        let d2 = dir.clone();
        let opts = ServeOpts {
            registry: Some(registry),
            ..Default::default()
        };
        tokio::spawn(async move { serve_with(&d2, opts).await });
        let client = loop {
            if let Ok(c) = crate::client::HostClient::connect_dir(&dir, "test").await {
                break c;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        let mut s = ipc::connect(&paths::socket(&dir)).await.unwrap();
        let token = paths::read_token(&dir).unwrap();
        let hello = protocol::hello_line(&token, "raw");
        s.write_all(format!("{hello}\n").as_bytes()).await.unwrap();
        (tmp, client, s)
    }

    /// The keys of `info`, from a real hostd, pinned next to the commands (#302): a phone or desktop
    /// reads them to decide what this daemon can do. Values vary per run (pid, uptime, hostname); the
    /// golden keeps the key set and the type of each.
    #[tokio::test]
    async fn info_keys_are_pinned_to_proto() {
        let (_tmp, client, _s) = wire().await;
        let info = client.call("info", json!({})).await.unwrap();
        let keys: serde_json::Map<String, Value> = info
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                let t = match v {
                    Value::Null => "null",
                    Value::Bool(_) => "bool",
                    Value::Number(_) => "number",
                    Value::String(_) => "string",
                    Value::Array(_) => "array",
                    Value::Object(_) => "object",
                };
                (k.clone(), json!(t))
            })
            .collect();
        assert_eq!(info["proto"], json!(protocol::PROTO), "info reports PROTO");
        crate::protocol_golden::check_golden(
            "info.json",
            &json!({"proto": protocol::PROTO, "keys": keys}),
        );
    }

    /// The `Coded` a failed call carries (its code, args and English text), through a real hostd and a real client.
    async fn coded_failure(
        client: &crate::client::HostClient,
        cmd: &str,
        args: Value,
    ) -> (String, Value, String) {
        let e = client.call(cmd, args).await.unwrap_err();
        let c = e
            .downcast_ref::<atlas_core::progress::Coded>()
            .unwrap_or_else(|| panic!("{cmd}: no code on {e:#}"));
        (c.code.into(), Value::Object(c.args.clone()), e.to_string())
    }

    /// Incident: `fs_remove` of a file that was already gone toasted the literal `not_found`, and a folder the user
    /// may not write to toasted the OS's English. The reply carries the code and the arguments the app writes its own
    /// sentence from; the text stays what it always was, for the CLI and for a desktop without the codes.
    #[tokio::test]
    async fn a_failed_fs_or_exec_request_comes_back_coded_with_the_old_text() {
        let (tmp, client, _s) = wire().await;
        let gone = tmp.path().join("gone.txt");
        let gone = gone.to_str().unwrap();

        for cmd in ["fs_remove", "fs_stat", "fs_list", "fs_read"] {
            let (code, args, text) = coded_failure(&client, cmd, json!({"path": gone})).await;
            assert_eq!(
                (code.as_str(), &args["path"], text.as_str()),
                ("fs.not_found", &json!(gone), "not_found"),
                "{cmd}"
            );
        }
        let (code, args, text) = coded_failure(
            &client,
            "fs_rename",
            json!({"from": gone, "to": format!("{gone}2")}),
        )
        .await;
        assert_eq!(
            (code.as_str(), &args["path"], text.as_str()),
            ("fs.not_found", &json!(gone), "not_found")
        );

        // A path through a file: the OS says "Not a directory" (os error 20).
        let file = tmp.path().join("file.txt");
        std::fs::write(&file, "x").unwrap();
        let inside = file.join("child.txt");
        let inside = inside.to_str().unwrap();
        #[cfg(unix)]
        {
            let (code, args, text) =
                coded_failure(&client, "fs_write", json!({"path": inside, "data": ""})).await;
            assert_eq!(code, "fs.io");
            assert_eq!(args["kind"], "not_a_directory");
            assert_eq!(
                args["path"],
                file.to_str().unwrap(),
                "the folder that is no folder"
            );
            assert!(text.contains("Not a directory"), "{text}");
            let (code, args, _) = coded_failure(&client, "fs_mkdir", json!({"path": inside})).await;
            assert_eq!(
                (code.as_str(), &args["kind"]),
                ("fs.io", &json!("not_a_directory"))
            );
        }
        // A file where a folder is wanted.
        let (code, args, _) =
            coded_failure(&client, "fs_mkdir", json!({"path": file.to_str().unwrap()})).await;
        assert_eq!(
            (code.as_str(), &args["kind"]),
            ("fs.io", &json!("already_exists"))
        );

        let (code, args, text) = coded_failure(
            &client,
            "exec",
            json!({"cwd": tmp.path(), "argv": ["atlas-no-such-program-xyz", "--version"], "env": {}, "timeout_ms": 5000}),
        )
        .await;
        assert_eq!(code, "exec.spawn_failed");
        assert_eq!(
            args,
            json!({"program": "atlas-no-such-program-xyz", "reason": "not_found"})
        );
        assert!(text.starts_with("atlas-no-such-program-xyz: "), "{text}");

        // The same OS error for a missing working folder: the advice is not "install it".
        let (code, args, _) = coded_failure(
            &client,
            "exec",
            json!({"cwd": gone, "argv": ["git", "status"], "env": {}, "timeout_ms": 5000}),
        )
        .await;
        assert_eq!(
            (code.as_str(), &args["path"]),
            ("fs.not_found", &json!(gone))
        );

        let (code, args, text) = coded_failure(
            &client,
            "exec",
            json!({"cwd": tmp.path(), "argv": [], "env": {}, "timeout_ms": 5000}),
        )
        .await;
        assert_eq!(
            (code.as_str(), text.as_str()),
            ("hostd.invalid_argument", "empty argv")
        );
        assert_eq!(args, json!({"field": "argv", "reason": "empty"}));
        let (code, args, _) =
            coded_failure(&client, "fs_write", json!({"path": gone, "data": "***"})).await;
        assert_eq!(code, "hostd.invalid_argument");
        assert_eq!(args, json!({"field": "data", "reason": "bad_base64"}));

        // A failure with no code is still the text it always was.
        let e = client
            .call("pty_info", json!({"pty": "nope"}))
            .await
            .unwrap_err();
        assert!(
            e.downcast_ref::<atlas_core::progress::Coded>().is_none(),
            "{e:#}"
        );
    }

    /// Incident: every request was handled on its own task, so two writes of one connection
    /// (paste then ⏎, two keys) could reach the pty swapped.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn writes_from_one_connection_reach_the_program_in_order() {
        let (_tmp, client, mut s) = wire().await;
        let pty = client
            .call(
                "pty_create",
                json!({"cwd": "/", "argv": ["/bin/sh", "-c", "stty -echo; cat"], "rows": 300}),
            )
            .await
            .unwrap()["pty"]
            .as_str()
            .unwrap()
            .to_string();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let mut out = String::new();
        for i in 0..200 {
            let data = B64.encode(format!("{i}\n"));
            out += &json!({"id": i + 1, "cmd": "pty_write", "args": {"pty": pty, "data": data}})
                .to_string();
            out.push('\n');
        }
        s.write_all(out.as_bytes()).await.unwrap();
        let want: Vec<String> = (0..200).map(|i| i.to_string()).collect();
        let mut got = Vec::new();
        for _ in 0..1200 {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            let r = client
                .call("pty_read", json!({"pty": pty, "lines": 1000}))
                .await
                .unwrap();
            got = r["text"]
                .as_str()
                .unwrap()
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if got.len() >= 200 {
                break;
            }
        }
        assert_eq!(got, want);
    }

    /// RAM incident (#289, docs/perf/linux-webkit-round2.md): the desktop keeps ONE connection for its whole run and
    /// attaches every terminal it opens to it. The connection kept an `Arc<Session>` per attach until it closed, so a
    /// terminal that printed and was closed kept its 2 MiB ring and buffers: hostd grew ~0.2 MB per terminal, 20 -> 69
    /// MB in a 40-minute session (120 open/print/close cycles: +28 MB with a view attached, +5 MB without one).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_closed_terminal_is_freed_while_the_connection_that_attached_it_stays_open() {
        let (_tmp, client, s) = wire().await;
        let (r, mut w) = ipc::split(s);
        let mut lines = BufReader::new(r).lines();
        let pty = client
            .call(
                "pty_create",
                json!({"cwd": "/", "argv": ["/bin/sh", "-c", "head -c 300000 /dev/zero | tr '\\0' x; sleep 30"]}),
            )
            .await
            .unwrap()["pty"]
            .as_str()
            .unwrap()
            .to_string();
        let attach = json!({"id": 1, "cmd": "pty_attach", "args": {"pty": pty, "replay": false, "output": false}});
        w.write_all(format!("{attach}\n").as_bytes()).await.unwrap();
        loop {
            let l = tokio::time::timeout(atlas_core::scaling::HANG, lines.next_line())
                .await
                .expect("hostd went quiet")
                .unwrap()
                .expect("connection closed");
            if serde_json::from_str::<Value>(&l).unwrap()["id"] == 1 {
                break;
            }
        }
        client.call("pty_kill", json!({"pty": pty})).await.unwrap();
        let t0 = std::time::Instant::now();
        while !crate::pty::RELEASED.lock().contains(&pty) {
            assert!(
                t0.elapsed() < std::time::Duration::from_secs(10),
                "the connection still holds the killed terminal"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    /// Incident: a request over the line limit was dropped without a word (a big paste
    /// vanished). The client now gets an error event, and the connection keeps serving.
    #[tokio::test]
    async fn an_oversize_request_is_reported_and_the_connection_survives() {
        let (_tmp, _client, s) = wire().await;
        let (r, mut w) = ipc::split(s);
        let mut lines = BufReader::new(r).lines();
        let big = format!(
            "{{\"id\":7,\"cmd\":\"pty_write\",\"args\":{{\"pty\":\"x\",\"data\":\"{}\"}}}}\n",
            "A".repeat(2 * MAX_LINE_BYTES)
        );
        w.write_all(big.as_bytes()).await.unwrap();
        w.write_all(b"{\"id\":8,\"cmd\":\"pty_list\",\"args\":{}}\n")
            .await
            .unwrap();
        let mut seen_error = false;
        let mut answered = false;
        loop {
            let l = tokio::time::timeout(atlas_core::scaling::HANG, lines.next_line())
                .await
                .expect("hostd went quiet")
                .unwrap()
                .expect("connection closed");
            let v: Value = serde_json::from_str(&l).unwrap();
            if v["ev"] == "error" {
                seen_error = true;
            }
            // Answered under its own id, with a code: the caller does not time out.
            if v["id"] == 7 {
                assert_eq!(v["code"], "hostd.request_too_large", "{v}");
                answered = true;
            }
            if v["id"] == 8 {
                assert_eq!(v["ok"], true);
                break;
            }
        }
        assert!(seen_error, "no error event for the dropped request");
        assert!(answered, "the request itself was never answered");
    }

    /// A hostd on a temp dir with a short hello deadline and nothing else running.
    async fn hostd_with_hello_timeout(
        hello_timeout: Duration,
    ) -> (tempfile::TempDir, std::path::PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let d2 = dir.clone();
        tokio::spawn(async move {
            let opts = ServeOpts {
                hello_timeout: Some(hello_timeout),
                ..Default::default()
            };
            serve_with(&d2, opts).await
        });
        for _ in 0..3000 {
            if paths::socket(&dir).exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        (tmp, dir)
    }

    /// What the peer sent before it closed `s`, or `None` when it stayed open past `within`.
    async fn lines_until_closed(s: ipc::Stream, within: Duration) -> Option<Vec<String>> {
        let mut lines = BufReader::new(s).lines();
        tokio::time::timeout(within, async {
            let mut got = Vec::new();
            while let Ok(Some(l)) = lines.next_line().await {
                got.push(l);
            }
            got
        })
        .await
        .ok()
    }

    fn error_of(lines: &[String]) -> String {
        let v: Value = serde_json::from_str(lines.first().expect("no reply")).unwrap();
        assert_eq!(v["ok"], false, "{v}");
        v["error"].as_str().unwrap().to_string()
    }

    /// Regression #304: a socket that never sent its hello was served forever. It is closed once the
    /// hello deadline passes (5 s in production, shortened here).
    #[tokio::test]
    async fn an_idle_unauthenticated_connection_is_closed_after_the_hello_deadline() {
        let (_tmp, dir) = hostd_with_hello_timeout(Duration::from_millis(300)).await;
        let idle = ipc::connect(&paths::socket(&dir)).await.unwrap();
        let got = lines_until_closed(idle, atlas_core::scaling::HANG)
            .await
            .expect("an idle socket stayed open past the hello deadline");
        // Not "unauthorized": a client must tell a slow handshake from a wrong token.
        assert_eq!(error_of(&got), "hello timeout");
    }

    /// Regression #304: idle sockets must not starve a real client. 65 silent connections exceed the
    /// cap: the oldest is closed at once (well before its deadline), and a real client still gets in.
    #[tokio::test]
    async fn sixty_five_idle_sockets_do_not_block_a_real_client() {
        // The hello deadline (ten times the ceiling) cannot close anything here: only the cap does.
        let (_tmp, dir) = hostd_with_hello_timeout(Duration::from_secs(600)).await;
        let mut idle = Vec::new();
        for _ in 0..=MAX_PENDING_HELLOS {
            idle.push(ipc::connect(&paths::socket(&dir)).await.unwrap());
            // Accepted in order, so the first is the one that gets pushed out.
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let client = tokio::time::timeout(
            atlas_core::scaling::HANG,
            crate::client::HostClient::connect_dir(&dir, "real"),
        )
        .await
        .expect("a real client was starved by idle sockets")
        .unwrap();
        client.call("info", json!({})).await.unwrap();
        let oldest = idle.remove(0);
        let got = lines_until_closed(oldest, atlas_core::scaling::HANG)
            .await
            .expect("the oldest idle socket was not closed to make room");
        assert_eq!(error_of(&got), "hostd busy");
    }

    /// A wrong token is still "unauthorized", told apart from a timeout or "busy" (#304).
    #[tokio::test]
    async fn a_wrong_token_is_unauthorized_not_a_timeout() {
        let (_tmp, dir) = hostd_with_hello_timeout(Duration::from_secs(600)).await;
        let mut s = ipc::connect(&paths::socket(&dir)).await.unwrap();
        let hello = protocol::hello_line("wrong-token", "raw");
        s.write_all(format!("{hello}\n").as_bytes()).await.unwrap();
        let got = lines_until_closed(s, atlas_core::scaling::HANG)
            .await
            .expect("a wrong token was not refused");
        assert_eq!(error_of(&got), "unauthorized");
    }
}
