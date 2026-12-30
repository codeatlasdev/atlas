//! One PTY session: child process, ring buffer, scrollback file, OSC title
//! tracking and the set of attached connections receiving `pty_output`.
//!
//! Output path: reader thread → channel → coalescer task (8 ms / 64 KiB) →
//! [`Session::output`] which appends to the ring + file and broadcasts under one
//! lock, so an attach-with-replay never loses or duplicates bytes.
//!
//! This file owns the [`Session`] state; behaviour is split by concern:
//! - [`spawn`]: starting a child (PTY or pipe) and the login shell lookup
//! - [`stream`]: reader thread + coalescer feeding [`Session::output`]
//! - [`attach`]: ring/file/broadcast and the attach/detach subscriptions
//! - [`lifecycle`]: cold restore, handoff adoption, freeze/thaw
//! - [`control`]: write/resize/signal/kill, scrollback maintenance, inspection
//! - [`master`]: the pty master (spawned or adopted fd)
//! - [`isolation`]: a session whose process runs as a crewmate's own user, driven through the spawn helper
//! - [`title`]: OSC 0/2 window-title parser
//! - [`out`]: a connection's outgoing queue, bounded in bytes (a client that stops reading is dropped, not buffered)

mod attach;
pub(crate) mod back;
mod control;
pub(crate) mod input;
#[cfg(unix)]
mod isolation;
mod lifecycle;
mod master;
mod out;
mod spawn;
mod stop;
mod stream;
mod title;

#[cfg(all(test, unix))]
mod input_tests;
#[cfg(test)]
mod tests;
#[cfg(all(test, unix))]
mod tests_keeper;
#[cfg(all(test, unix))]
mod tests_seen;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

use crate::protocol::Scope;
#[cfg(unix)]
pub use isolation::IsoRef;
#[cfg(unix)]
use isolation::Isolation;
pub(crate) use lifecycle::own_all;
use master::Master;
#[cfg(unix)]
pub(crate) use spawn::umask;

const RING_MAX: usize = 2 * 1024 * 1024;

#[cfg(test)]
pub(crate) use out::with_cap as out_channel_with_cap;
#[cfg(all(test, unix))]
pub(crate) use out::with_cap as out_with_cap;
pub use out::{OUT_CAP, Out, OutRx, Refused, channel as out_channel};
/// Bounded: a raw reader that falls behind blocks the pty reader (backpressure to
/// the program, as in a native terminal) instead of hostd buffering without limit.
pub type RawOut = mpsc::Sender<Vec<u8>>;
pub const RAW_QUEUE: usize = 16;

/// Ids of the sessions that were dropped (tests only): the way a test asks "did the last reference to this terminal go?".
#[cfg(test)]
pub(crate) static RELEASED: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub cwd: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub scope: Scope,
    pub created_at: u64,
    /// `created_at` in milliseconds (0 from a daemon that predates it: `created_at` then says it, to the second).
    #[serde(default)]
    pub created_ms: u64,
}

impl Meta {
    /// When the session started, in milliseconds.
    pub fn started_ms(&self) -> u64 {
        if self.created_ms > 0 {
            self.created_ms
        } else {
            self.created_at * 1000
        }
    }
}

/// `<id>.json`: what a hostd needs to show a terminal it did not start, or to take it back from the keeper.
#[derive(Serialize, Deserialize)]
pub(super) struct Saved {
    #[serde(flatten)]
    pub meta: Meta,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub pid: Option<u32>,
    /// Set for a crewmate's terminal that runs as its own user.
    #[cfg(unix)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iso: Option<IsoRef>,
}

impl Saved {
    /// A terminal whose file is missing or unreadable.
    #[cfg(unix)]
    fn unknown() -> Self {
        Self {
            meta: Meta {
                cwd: String::new(),
                argv: Vec::new(),
                scope: Scope::default(),
                created_at: 0,
                created_ms: 0,
            },
            title: String::new(),
            pid: None,
            iso: None,
        }
    }
}

/// Every session id this daemon ever had: spawned, adopted or restored. The keeper's others predate it.
static HAD: std::sync::LazyLock<Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

fn note(id: &str) {
    HAD.lock().insert(id.to_string());
}

pub(crate) fn had(id: &str) -> bool {
    HAD.lock().contains(id)
}

#[cfg(unix)]
fn saved(dir: &Path, id: &str) -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(meta_path(dir, id)).ok()?).ok()
}

fn save(dir: &Path, id: &str, what: &Saved) {
    let _ = atlas_core::fs::write_atomic(
        &meta_path(dir, id),
        &serde_json::to_vec(what).unwrap_or_default(),
        atlas_core::fs::Mode::Default,
    );
}

struct Io {
    /// `None` in pipe mode (no terminal to resize).
    master: Option<Master>,
    /// `None` once the thread of `input` has it.
    writer: Option<input::Writer>,
}

struct Buf {
    ring: VecDeque<u8>,
    /// The last bytes of `ring` that no view was given. A view answers what a program asks of its terminal (its colors,
    /// where the cursor is): what was shown was answered, and a view that attaches later must not type it again.
    unseen: usize,
    attachers: HashMap<u64, Out>,
    /// Attached without output: title/exit events only.
    listeners: HashMap<u64, Out>,
    /// `pty_attach_raw` connections: raw output chunks.
    raw: HashMap<u64, RawOut>,
    file: Option<std::fs::File>,
    file_len: u64,
    /// `Some` while the scrollback file is being rewritten off the lock: the output that arrived
    /// since the snapshot, appended to the new file when the rewrite lands.
    trim: Option<Vec<u8>>,
    /// Bumped by `clear`, so a rewrite that started before it does not bring the old output back.
    epoch: u64,
    /// The session's files were removed (`remove_files`): nothing may write them again.
    gone: bool,
}

impl Buf {
    fn new(ring: VecDeque<u8>, file: Option<std::fs::File>, file_len: u64) -> Self {
        Self {
            ring,
            unseen: 0,
            attachers: HashMap::new(),
            listeners: HashMap::new(),
            raw: HashMap::new(),
            file,
            file_len,
            trim: None,
            epoch: 0,
            gone: false,
        }
    }

    /// The ring as one contiguous buffer.
    fn ring_bytes(&self) -> Vec<u8> {
        let (a, c) = self.ring.as_slices();
        [a, c].concat()
    }

    /// Title/exit: every attached connection.
    fn notify(&mut self, pty: &str, line: &str) {
        Self::broadcast(pty, &mut self.attachers, line);
        Self::broadcast(pty, &mut self.listeners, line);
    }

    /// `pty_exit`: delivered past the cap (one short line per connection, once per session),
    /// so a client that was behind still learns the program ended.
    fn notify_force(&mut self, line: &str) {
        for out in self.attachers.values().chain(self.listeners.values()) {
            let _ = out.force(line.to_string());
        }
    }

    /// Feed `line` to every connection; one over its byte cap (a client that does not
    /// read) is dropped with a `pty_dropped` notice, the others are untouched. Never blocks.
    fn broadcast(pty: &str, conns: &mut HashMap<u64, Out>, line: &str) {
        conns.retain(|_, out| match out.send(line.to_string()) {
            Ok(()) => true,
            Err(Refused::Closed) => false,
            Err(Refused::Full) => {
                let _ = out.force(dropped_line(pty));
                false
            }
        });
    }
}

pub struct Session {
    pub id: String,
    pub meta: Meta,
    pub pid: Option<u32>,
    /// When `pid` started: a signal goes only to the process that started then. 0: none is sent.
    #[cfg(unix)]
    born: std::sync::atomic::AtomicU64,
    title: Mutex<String>,
    /// `None` while alive; `Some(code)` once exited (`Some(None)` = unknown/cold).
    exited: Mutex<Option<Option<i32>>>,
    /// Set before hostd ends the program itself, and who ended it once it has (`close`).
    closing: std::sync::atomic::AtomicBool,
    host_going: std::sync::atomic::AtomicBool,
    ended: Mutex<Option<crate::close::Ended>>,
    size: Mutex<(u16, u16)>,
    io: Mutex<Option<Io>>,
    /// What was typed and the program has not been handed yet.
    input: Arc<input::Input>,
    buf: Mutex<Buf>,
    dir: PathBuf,
    /// What brings this terminal back after a reboot (`back`), and whether something happened since the last look.
    track: Mutex<back::Track>,
    dirty: std::sync::atomic::AtomicU8,
    /// A person typed into the line and has not sent it: nothing is typed over it (`crate::mail`).
    draft: std::sync::atomic::AtomicBool,
    /// Set by `freeze`: the reader thread stops after its current read and the
    /// coalescer flushes and signals `frozen` instead of finishing the session.
    stop: Arc<stop::Stop>,
    frozen: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    /// Set when the process runs as a crewmate's own user: it is reached through the spawn helper.
    #[cfg(unix)]
    iso: Option<Isolation>,
}

/// Everything that differs between a fresh, a cold and an adopted session.
struct Init {
    id: String,
    meta: Meta,
    pid: Option<u32>,
    title: String,
    exited: Option<Option<i32>>,
    size: (u16, u16),
    io: Option<Io>,
    buf: Buf,
    #[cfg(unix)]
    iso: Option<Isolation>,
}

impl Session {
    fn new(init: Init, dir: &Path) -> Arc<Self> {
        let init_id = init.id.clone();
        note(&init.id);
        let input = Arc::new(input::Input::new(dir, &init.id));
        Arc::new(Self {
            id: init.id,
            meta: init.meta,
            pid: init.pid,
            #[cfg(unix)]
            born: init
                .pid
                .and_then(atlas_core::procs::start_time)
                .unwrap_or(0)
                .into(),
            title: Mutex::new(init.title),
            exited: Mutex::new(init.exited),
            closing: Default::default(),
            host_going: Default::default(),
            ended: Default::default(),
            size: Mutex::new(init.size),
            io: Mutex::new(init.io),
            input,
            buf: Mutex::new(init.buf),
            dir: dir.to_path_buf(),
            track: Mutex::new(back::Track::read(dir, &init_id)),
            dirty: Default::default(),
            draft: Default::default(),
            stop: Arc::default(),
            frozen: Mutex::new(None),
            #[cfg(unix)]
            iso: init.iso,
        })
    }

    pub fn exited(&self) -> Option<Option<i32>> {
        *self.exited.lock()
    }

    /// The end that follows is one that was asked for.
    pub(crate) fn closing(&self) {
        self.closing
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// The end that follows is this terminal host going away.
    pub(crate) fn host_going(&self) {
        self.host_going
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Who ended it. A session nobody here saw end was left by a hostd or a computer that went away.
    pub(crate) fn ended(&self) -> crate::close::Ended {
        self.ended
            .lock()
            .clone()
            .unwrap_or(crate::close::Ended::HostGone)
    }

    /// The memory cap this session's agent was killed under by the kernel, when it was (#296): only
    /// an agent running as its crewmate's user under the spawn helper has one. Blocking (one socket call).
    pub fn oom(&self) -> Option<crate::crew::spawn::cgroup::Oom> {
        #[cfg(unix)]
        {
            self.iso.as_ref()?.oom()
        }
        #[cfg(not(unix))]
        {
            None
        }
    }
}

#[cfg(test)]
impl Drop for Session {
    fn drop(&mut self) {
        RELEASED.lock().insert(self.id.clone());
    }
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Connections dropped for not reading fast enough since this daemon started (shown by `info`).
static DROPPED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn dropped_total() -> u64 {
    DROPPED.load(std::sync::atomic::Ordering::Relaxed)
}

/// What a client that fell behind is told, in place of the output it will not get: it
/// reattaches with `replay: true` (the ring holds the last 2 MiB) and carries on.
fn dropped_line(pty: &str) -> String {
    DROPPED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    serde_json::json!({"ev": "pty_dropped", "pty": pty, "reason": "slow_client"}).to_string()
}

fn bin_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.bin"))
}
fn meta_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}
/// Windows: the batch file a shell-form terminal runs (see `spawn`).
fn batch_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.cmd"))
}

fn open_append(p: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
        .ok()
}

/// Last `RING_MAX` bytes of scrollback as a ring, plus the file's full length.
fn ring_tail(data: &[u8]) -> (VecDeque<u8>, u64) {
    let start = data.len().saturating_sub(RING_MAX);
    (data[start..].iter().copied().collect(), data.len() as u64)
}
