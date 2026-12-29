//! A headless turn whose engine outlives hostd (#1574): the keeper starts it in pipes and holds them, and what it prints is
//! journaled before it is read for meaning, as in a project chat (`chat::journal`). Beside the turn's process note
//! (`turn_record`), in `crew/<id>/turns/`:
//!
//! * `<task>.held`: what the next hostd needs to take the turn up ([`Record`]).
//! * `<task>.out`: the engine's output exactly as read (a mapped file, [`atlas_core::sys::MappedAppend`]).
//! * `<task>.applied`: how far that output was applied. A line is marked before what it does outside memory, so a replay
//!   repeats nothing.
//!
//! * `<task>.sent`: for an engine that is written to (omp), how many lines of its input are on their way and have gone.
//! * `<task>.gate`: for an engine hostd gates (codex, opencode), what the gate decided (`approval::State::gate_keep`).
//!
//! All of them are hostd's user's alone (0600, no link followed), hold the crewmate's secrets only as `*`, and go with the turn.
//! Anything unsure ends the engine first and leaves the task to what recovery does without this module (`runner::recover`).

use std::io::{self, BufRead, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atlas_core::sys::MappedAppend;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe;

use super::launch::{Cmd, Exec, Output, oom_cap_of, start_dir, wire_req};
use super::{LineSink, TurnCancel, turn_record, turn_timeout};
use crate::crew::spawn::client::Client;
use crate::crew::spawn::protocol::CAP_SESSION_PID;
use crate::crew::store::CrewmateSession;
use crate::keeper::{self, Keeper, Stdio};

/// The format of [`Record`]: one written otherwise is not taken up.
pub(crate) const VERSION: u32 = 1;
/// The names of the crew's programs in the keeper start with this.
pub(crate) const PREFIX: &str = "crew-";
/// What a turn that was left to the next hostd returns: nothing is recorded of it.
pub(crate) const LEFT: &str = "hostd is handing over to a new version";
/// The most of stderr kept to say why an engine failed.
const STDERR_KEEP: usize = 4096;
/// How long the pipes of an engine that ended are still read (a tool it left may hold them).
const PIPES: Duration = Duration::from_secs(2);

/// The engines whose turn the keeper holds. The others run as before: the next hostd ends and resumes them.
pub(crate) fn holds_engine(kind: &str) -> bool {
    matches!(kind, "claude" | "omp" | "codex" | "opencode")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    pub v: u32,
    pub task: String,
    pub kind: String,
    pub pid: u32,
    pub start: u64,
    pub boot: String,
    /// When the turn began (unix seconds): its timeout goes on from there.
    pub started: u64,
    pub work_dir: String,
    /// The turn's own secret (`TurnCancel::for_turn`), which its MCP server already holds.
    pub secret: String,
    pub session: CrewmateSession,
    pub standing: String,
    /// What the turn's gate reports in with (`approval::State::gate_begin`), which its hook already holds.
    #[serde(default)]
    pub gate_nonce: String,
    /// The spawn helper's session, for a crewmate that runs as its own Linux user: the helper is the engine's parent and
    /// the only one that can signal it or say how it ended. The keeper holds a copy of hostd's end of its socket.
    #[serde(default)]
    pub helper: Option<u64>,
    /// What the crewmate could do when the turn began: a difference ends the turn instead of taking it up.
    pub permissions: String,
    /// The turn's usage was counted: a hostd that takes it up again does not count it twice.
    #[serde(default)]
    pub charged: bool,
    /// The task is being ended: what is sent out from here may already be out.
    pub settling: bool,
    /// The reply of a task that was being ended.
    #[serde(default)]
    pub words: Option<String>,
}

pub(crate) fn id(task: &str) -> String {
    format!("{PREFIX}{task}")
}

pub(crate) fn file(turns: &Path, task: &str, what: &str) -> PathBuf {
    turns.join(format!("{task}.{what}"))
}

fn open(path: &Path, fresh: bool) -> io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    atlas_core::sys::no_follow(atlas_core::sys::owner_only(&mut o));
    if fresh {
        // tree-access: hostd's own file in its store
        let _ = std::fs::remove_file(path);
        o.create_new(true);
    }
    o.open(path)
}

fn save(turns: &Path, record: &Record) -> io::Result<()> {
    let bytes = serde_json::to_vec(record)?;
    crate::paths::write_private(&file(turns, &record.task, "held"), &bytes)
}

/// The record of the held turn of `task`; `None` when there is none, `Err` when it cannot be trusted.
pub(crate) fn load(turns: &Path, task: &str) -> Option<Result<Record, ()>> {
    let path = file(turns, task, "held");
    // tree-access: hostd's own record; a link is seen as a link and not followed
    let meta = std::fs::symlink_metadata(&path).ok()?;
    let read = meta
        .is_file()
        // tree-access: the same file
        .then(|| std::fs::read(&path).ok())
        .flatten()
        .and_then(|b| serde_json::from_slice::<Record>(&b).ok())
        .filter(|r| r.v == VERSION && r.task == task);
    Some(read.ok_or(()))
}

/// The tasks that have a record of a held turn under `turns`.
pub(crate) fn tasks(turns: &Path) -> Vec<String> {
    // tree-access: hostd's own records in its store
    let Ok(entries) = std::fs::read_dir(turns) else {
        return vec![];
    };
    entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let task = name.to_str()?.strip_suffix(".held")?;
            crate::crew::pane::is_plain_name(task).then(|| task.to_string())
        })
        .collect()
}

/// End the engine the keeper holds as `name`, group and all, and let the keeper forget it.
pub(crate) fn end_kept(keeper: &Keeper, name: &str, pid: Option<u32>) {
    if let Some(pid) = pid.filter(|&p| p > 1) {
        atlas_core::sys::kill_tree(pid);
    }
    let _ = keeper.signal(name, atlas_core::sys::SIGKILL);
    let _ = keeper.forget(name, false);
}

/// The task of a held turn is about to be ended: a hostd that dies from here on does not do it again. `words`: its reply.
pub(crate) fn settle(turns: &Path, task: &str, words: Option<&str>) {
    let Some(Ok(mut record)) = load(turns, task) else {
        return;
    };
    record.settling = true;
    record.words = words.map(str::to_string);
    if let Err(e) = save(turns, &record) {
        // i18n-ignore: log
        eprintln!("atlas crew: cannot note the end of a turn: {e}");
    }
}

/// End what the engine of `task` left running, now that it is gone itself (`turn_record::end_left`).
fn end_left(turns: &Path, task: &str) {
    if let Some(crewmate) = turns
        .parent()
        .and_then(Path::file_name)
        .and_then(|n| n.to_str())
    {
        turn_record::end_left(turns, crewmate, task);
    }
}

/// The crewmate's own user, through the spawn helper.
pub(crate) type Own = (Client, String, Terminals);

/// Whether the crewmate has a live terminal: ending all of its user's processes would end that too.
#[derive(Clone)]
pub(crate) struct Terminals(pub Arc<dyn Fn() -> bool + Send + Sync>);

impl std::fmt::Debug for Terminals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Terminals")
    }
}

/// Whether `pid` is still the process that started at `start` (0: unreadable, any process of that number counts).
fn same_process(pid: u32, start: u64) -> bool {
    if start == 0 {
        return atlas_core::sys::pid_alive(pid);
    }
    atlas_core::procs::start_time(pid) == Some(start)
}

/// End the engine `pid` of `task`. By its session while that is still this process (a helper that restarted numbers its
/// sessions again), else as recovery ends an old turn: the task's cgroup, then every process of the user.
fn end_session(own: &Own, task: &str, session: u64, pid: u32, start: u64) {
    let (helper, user, terminals) = own;
    if helper
        .session_pid(session)
        .is_ok_and(|p| p == pid && p != 0)
    {
        let _ = helper.signal(session, atlas_core::sys::SIGKILL);
    } else if pid != 0 && same_process(pid, start) {
        // A task with no cgroup of its own is left to the reap.
        let _ = helper.end_task(user, task);
        if same_process(pid, start)
            && !(terminals.0)()
            && let Err(e) = helper.reap(user)
        {
            // i18n-ignore: log
            eprintln!("atlas crew: an engine was not ended: {e}");
        }
    }
}

/// The held turn of `task` is over, or must be: its engine is ended if it still runs and its files go. `own`: the
/// crewmate runs as its own user.
pub(crate) fn clear(keeper: Option<&Path>, own: Option<&Own>, turns: &Path, task: &str) {
    let record = load(turns, task);
    if let (Some(own), Some(Ok(r))) = (own, &record)
        && let Some(session) = r.helper
    {
        end_session(own, task, session, r.pid, r.start);
    }
    if let Some(dir) = keeper {
        let k = Keeper::at(dir);
        let pid = k
            .list()
            .ok()
            .and_then(|l| l.into_iter().find(|e| e.id == id(task)))
            // One the helper started is not hostd's to signal by number: it may have been reaped and reused.
            .filter(|e| e.child && e.exited.is_none())
            .map(|e| e.pid);
        end_kept(&k, &id(task), pid);
    }
    end_left(turns, task);
    if record.is_some() {
        for what in ["held", "out", "applied", "sent", "gate"] {
            // tree-access: hostd's own file in its store
            let _ = std::fs::remove_file(file(turns, task, what));
        }
    }
}

/// How far the output of `task` was applied, and what of it is on record. `Err`: the two do not fit (torn).
pub(crate) fn journaled(turns: &Path, task: &str) -> io::Result<(Vec<u8>, u64)> {
    let mut bytes = Vec::new();
    io::BufReader::new(open(&file(turns, task, "out"), false)?).read_until(0, &mut bytes)?;
    if bytes.last() == Some(&0) {
        bytes.pop();
    }
    let mut mark = [0u8; 8];
    let applied = match open(&file(turns, task, "applied"), false)?.read(&mut mark)? {
        0 => 0,
        8 => u64::from_le_bytes(mark),
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let at = applied as usize;
    if at > bytes.len() || (at > 0 && bytes[at - 1] != b'\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // A line that was on its way when hostd died: nobody knows whether the engine has it.
    rpc::sent(turns, task)?;
    Ok((bytes, applied))
}

/// hostd's ends of an engine an earlier hostd started, taken from the keeper before any worker runs.
#[derive(Debug)]
pub(crate) struct Kept {
    /// `None` once closed: the engine is one that is sent nothing.
    pub stdin: Option<OwnedFd>,
    pub stdout: OwnedFd,
    pub stderr: OwnedFd,
    pub exited: Option<Option<i32>>,
}

impl Kept {
    /// The engine `pid` of `task`, as the keeper holds it. `own`: the helper's child, which the keeper only keeps the
    /// socket of.
    pub(crate) fn take(keeper: &Keeper, task: &str, pid: u32, own: bool) -> Option<Self> {
        let name = id(task);
        let entry = keeper
            .list()
            .ok()?
            .into_iter()
            .find(|e| e.id == name && e.pid == pid && e.child != own && e.pipes && e.has_fd)?;
        let Stdio::Pipes {
            stdin,
            stdout,
            stderr,
        } = keeper.take(&name).ok()?
        else {
            return None;
        };
        Some(Self {
            stdin,
            stdout,
            stderr,
            // Only the helper knows how its child ended.
            exited: entry.exited.filter(|_| !own),
        })
    }
}

mod rpc;

/// One turn to run under the keeper, or to take up from it.
#[derive(Debug)]
pub(crate) struct Held {
    own: Option<Own>,
    keeper: PathBuf,
    turns: PathBuf,
    record: Mutex<Record>,
    kept: Mutex<Option<Kept>>,
    secrets: Secrets,
    /// The file its MCP server reads hostd's address from.
    pub endpoint: String,
    /// The line being read was applied by an earlier hostd: only memory is rebuilt from it.
    replaying: AtomicBool,
    /// The keeper has the RPC engine of this turn.
    holding: AtomicBool,
    /// Lines of the engine's input this turn has written or passed over, and how many an earlier hostd had written.
    written: AtomicU64,
    recorded: AtomicU64,
}

impl Exec {
    /// This executor, with the engine's process held by the keeper.
    pub(crate) fn with_held(mut self, held: Option<Arc<Held>>) -> Self {
        self.held = held;
        self
    }

    /// Run `cmd` under the keeper when it is the engine's own process, the one whose lines are read as they come (not a
    /// probe of the same turn). `None`: the caller runs it.
    pub(super) async fn run_held(
        &self,
        cmd: &Cmd,
        cancel: &TurnCancel,
        label: &str,
        on_line: &mut Option<&mut LineSink<'_>>,
    ) -> Option<Result<Output, String>> {
        let held = self.held.as_ref()?;
        let lines = on_line.as_mut().map(|f| &mut **f as &mut LineSink<'_>)?;
        held.run(cmd, cancel, label, Some(lines)).await
    }
}

struct Journal {
    out: MappedAppend,
    rewrite: std::fs::File,
    mark: std::fs::File,
    /// Read and not yet a whole line, and the byte it starts at.
    pending: Vec<u8>,
    done: u64,
    applied: u64,
    kept: String,
    held: Arc<Held>,
}

/// What a turn must never leave on disk.
#[derive(Debug)]
pub(crate) struct Secrets {
    pub hide: Vec<String>,
    /// Those of `hide` the audit does not know (`Audit::secret_pairs`): nothing after the journal would take them out.
    pub unnamed: Vec<String>,
}

impl Secrets {
    /// The bytes for the disk when `line` holds a secret. `line` keeps the ones the audit knows: what is made of it is
    /// scrubbed by name (`[secret:NAME]`), and the gate compares its calls, as in a turn that is not held.
    fn split(&self, line: &mut [u8]) -> Option<Vec<u8>> {
        let holds = |s: &String| s.len() >= 4 && line.windows(s.len()).any(|w| w == s.as_bytes());
        if !self.hide.iter().any(holds) {
            return None;
        }
        let mut disk = line.to_vec();
        redact(&mut disk, &self.hide);
        redact(line, &self.unnamed);
        Some(disk)
    }
}

/// Write `*` over every secret of `line`. `true` when there was one.
pub(crate) fn redact(line: &mut [u8], secrets: &[String]) -> bool {
    let mut found = false;
    for secret in secrets {
        let s = secret.as_bytes();
        let mut from = 0;
        while s.len() >= 4
            && let Some(i) = line[from..].windows(s.len()).position(|w| w == s)
        {
            line[from + i..from + i + s.len()].fill(b'*');
            from += i + s.len();
            found = true;
        }
    }
    found
}

impl Journal {
    /// The next whole line on record, without its newline (`last`: also one the engine never ended), and whether it had
    /// one. It is marked applied, and `replaying` says whether an earlier hostd had applied it.
    fn next_line(&mut self, last: bool) -> Option<(Vec<u8>, bool)> {
        let (len, newline) = match self.pending.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None if last && !self.pending.is_empty() => (self.pending.len(), false),
            None => return None,
        };
        let mut line: Vec<u8> = self.pending.drain(..len).collect();
        let end = self.done + len as u64;
        if let Some(disk) = self.held.secrets.split(&mut line)
            && let Err(e) = self.rewrite.write_all_at(&disk, self.done)
        {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot redact a turn's journal: {e}");
        }
        self.done = end;
        let replay = end <= self.applied;
        // Before what the line does: a hostd killed in between does not do it twice.
        if !replay && let Err(e) = self.mark.write_all_at(&end.to_le_bytes(), 0) {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot mark a turn's journal: {e}");
        }
        self.held.replaying.store(replay, Ordering::SeqCst);
        line.truncate(len - usize::from(newline));
        Some((line, newline))
    }

    fn lines(&mut self, on_line: &mut Option<&mut LineSink<'_>>, last: bool) {
        while let Some((line, newline)) = self.next_line(last) {
            let text = String::from_utf8_lossy(&line);
            if on_line.as_deref_mut().is_none_or(|f| f(&text)) {
                self.kept.push_str(&text);
                if newline {
                    self.kept.push('\n');
                }
            }
            self.held.replaying.store(false, Ordering::SeqCst);
        }
    }

    /// One read of the engine's output, on record as it is taken from the pipe.
    fn read(&mut self, pipe: &pipe::Receiver) -> io::Result<usize> {
        let spare = self.out.spare(64 * 1024)?;
        let n = pipe.try_read(spare)?;
        self.pending.extend_from_slice(&spare[..n]);
        self.out.advance(n);
        Ok(n)
    }
}

impl Held {
    /// A turn about to start. `record.pid` is unknown yet.
    pub(crate) fn new(
        keeper: PathBuf,
        turns: PathBuf,
        record: Record,
        kept: Option<Kept>,
        secrets: Secrets,
        endpoint: String,
        own: Option<Own>,
    ) -> Arc<Self> {
        Arc::new(Self {
            own,
            keeper,
            turns,
            record: Mutex::new(record),
            kept: Mutex::new(kept),
            secrets,
            endpoint,
            replaying: AtomicBool::new(false),
            holding: AtomicBool::new(false),
            written: AtomicU64::new(0),
            recorded: AtomicU64::new(0),
        })
    }

    /// The gate of this turn: a new one, kept beside the turn for the hostd after this one, or the one an earlier hostd
    /// began (`approval::State::gate_restore` has it already). Returns its nonce.
    pub(crate) fn gate(&self, approvals: &crate::crew::approval::State, pane: &str) -> String {
        let mut record = self.record.lock();
        if record.gate_nonce.is_empty() {
            record.gate_nonce = approvals.gate_begin(pane);
            let log = file(&self.turns, &record.task, "gate");
            approvals.gate_keep(pane, log, self.secrets.hide.clone());
        }
        record.gate_nonce.clone()
    }

    pub(crate) fn replaying(&self) -> bool {
        self.replaying.load(Ordering::SeqCst)
    }

    /// Note that the turn's usage is about to be counted. `false`: an earlier hostd did.
    pub(crate) fn charge(&self) -> bool {
        let mut record = self.record.lock();
        if record.charged {
            return false;
        }
        if record.pid != 0 {
            record.charged = true;
            if let Err(e) = save(&self.turns, &record) {
                // i18n-ignore: log
                eprintln!("atlas crew: cannot note a turn's usage: {e}");
            }
        }
        true
    }

    /// Start `cmd` in the keeper. `None`: it could not be held, and the caller starts it as before.
    fn start(&self, cmd: &Cmd) -> Option<(u32, Kept)> {
        if !keeper::same_identity(&self.keeper) {
            return None;
        }
        let mut record = self.record.lock();
        let name = id(&record.task);
        let k = Keeper::at(&self.keeper);
        clear(
            Some(&self.keeper),
            self.own.as_ref(),
            &self.turns,
            &record.task,
        );
        let argv: Vec<String> = std::iter::once(cmd.program.clone())
            .chain(cmd.args.iter().cloned())
            .collect();
        let mut env: std::collections::BTreeMap<_, _> = std::env::vars_os().collect();
        env.extend(cmd.env.iter().map(|(k, v)| (k.into(), v.into())));
        let env: Vec<_> = env.into_iter().collect();
        let cwd = start_dir(&cmd.env, &cmd.cwd);
        let tree = Path::new(cwd);
        // tree-access: hostd's own store
        std::fs::create_dir_all(&self.turns).ok()?;
        for what in ["out", "applied", "sent", "gate"] {
            open(&file(&self.turns, &record.task, what), true).ok()?;
        }
        if let Some((helper, user, _)) = &self.own {
            return self.start_own(&k, helper, user, cmd, &mut record);
        }
        let intent = turn_record::intent(&self.turns, &record.task, tree);
        let spawned = k.spawn(&keeper::Spawn {
            id: &name,
            argv: &argv,
            cwd,
            env: &env,
            cols: 0,
            rows: 0,
            umask: crate::pty::umask(),
            pipes: true,
        });
        let started = match spawned {
            Ok(s) => {
                let note = turn_record::write(&self.turns, &record.task, s.pid, tree);
                // Nothing is sent to it: the engine reads the end of its input at once.
                if record.kind != "omp" {
                    let _ = k.shut_input(&name);
                }
                record.pid = s.pid;
                record.start = atlas_core::procs::start_time(s.pid).unwrap_or(0);
                match (s.io, note.is_some() && save(&self.turns, &record).is_ok()) {
                    (
                        Stdio::Pipes {
                            stdin,
                            stdout,
                            stderr,
                        },
                        true,
                    ) => Some((
                        s.pid,
                        Kept {
                            stdin,
                            stdout,
                            stderr,
                            exited: None,
                        },
                    )),
                    _ => {
                        end_kept(&k, &name, Some(s.pid));
                        record.pid = 0;
                        None
                    }
                }
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: the keeper did not start an engine: {e}");
                // A reply that was lost leaves a program nobody reads.
                end_kept(&k, &name, None);
                None
            }
        };
        if let Some(intent) = intent {
            // tree-access: hostd's own record in its store
            let _ = std::fs::remove_file(intent);
        }
        started
    }

    /// [`start`](Self::start) as the crewmate's own user: the helper starts the engine and the keeper keeps a copy of
    /// hostd's end of its socket, which gives it nothing hostd does not have. `None`: the caller starts it as before.
    fn start_own(
        &self,
        k: &Keeper,
        helper: &Client,
        user: &str,
        cmd: &Cmd,
        record: &mut Record,
    ) -> Option<(u32, Kept)> {
        // A helper that cannot say whose a session is: no later hostd could trust the number.
        if !helper
            .about()
            .is_ok_and(|a| a.caps.iter().any(|c| c == CAP_SESSION_PID))
        {
            return None;
        }
        let (spawned, fd) = helper.spawn(&wire_req(user, cmd)).ok()?;
        let name = id(&record.task);
        let kept = (|| {
            let socket = UnixStream::from(fd);
            if record.kind != "omp" {
                // Nothing is sent to it: the engine reads the end of its input at once.
                socket.shutdown(std::net::Shutdown::Write)?;
            }
            let fd = socket.as_raw_fd();
            k.park(&name, spawned.pid, &[fd, fd, fd])?;
            record.pid = spawned.pid;
            record.start = atlas_core::procs::start_time(spawned.pid).unwrap_or(0);
            record.helper = Some(spawned.session);
            save(&self.turns, record)?;
            Ok::<_, io::Error>(Kept {
                stdin: Some(socket.try_clone()?.into()),
                stdout: socket.try_clone()?.into(),
                stderr: socket.into(),
                exited: None,
            })
        })();
        match kept {
            Ok(kept) => Some((spawned.pid, kept)),
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: the keeper cannot hold an engine: {e}");
                let _ = helper.signal(spawned.session, atlas_core::sys::SIGKILL);
                let _ = k.forget(&name, false);
                (record.pid, record.helper) = (0, None);
                None
            }
        }
    }

    /// hostd's end of an engine's output: a pipe, or the helper's socket, which is read the same way.
    fn receiver(&self, fd: OwnedFd) -> io::Result<pipe::Receiver> {
        if self.own.is_none() {
            return pipe::Receiver::from_owned_fd(fd);
        }
        let socket = UnixStream::from(fd);
        socket.set_nonblocking(true)?;
        pipe::Receiver::from_owned_fd_unchecked(socket.into())
    }

    /// As [`receiver`](Self::receiver), for an engine's input.
    fn sender(&self, fd: OwnedFd) -> io::Result<pipe::Sender> {
        if self.own.is_none() {
            return pipe::Sender::from_owned_fd(fd);
        }
        let socket = UnixStream::from(fd);
        socket.set_nonblocking(true)?;
        pipe::Sender::from_owned_fd_unchecked(socket.into())
    }

    /// Run the turn, or take it up, to its end. `None`: the keeper could not start it.
    pub(super) async fn run(
        self: &Arc<Self>,
        cmd: &Cmd,
        cancel: &TurnCancel,
        label: &str,
        mut on_line: Option<&mut LineSink<'_>>,
    ) -> Option<Result<Output, String>> {
        let adopted = self.kept.lock().take();
        let (pid, kept, on_record) = match adopted {
            Some(kept) => {
                let (pid, task) = {
                    let r = self.record.lock();
                    (r.pid, r.task.clone())
                };
                match journaled(&self.turns, &task) {
                    Ok(on_record) => (pid, kept, Some(on_record)),
                    Err(e) => {
                        self.end(pid).await;
                        return Some(Err(format!("{label}: the turn's journal: {e}")));
                    }
                }
            }
            // The keeper answers a spawn only once the program runs: a dead network mount would hold a worker thread.
            None => {
                let (me, cmd) = (self.clone(), cmd.clone());
                let (pid, kept) = tokio::task::spawn_blocking(move || me.start(&cmd))
                    .await
                    .ok()
                    .flatten()?;
                (pid, kept, None)
            }
        };
        cancel.set_held();
        Some(
            self.follow(pid, kept, on_record, cancel, label, &mut on_line)
                .await,
        )
    }

    /// End the engine, off the runtime's threads.
    async fn end(&self, pid: u32) {
        let (keeper, own) = (self.keeper.clone(), self.own.clone());
        let (task, session, start) = {
            let r = self.record.lock();
            (r.task.clone(), r.helper, r.start)
        };
        let _ = tokio::task::spawn_blocking(move || {
            if let (Some(own), Some(session)) = (&own, session) {
                end_session(own, &task, session, pid, start);
            }
            end_kept(
                &Keeper::at(&keeper),
                &id(&task),
                own.is_none().then_some(pid),
            );
        })
        .await;
    }

    /// Ask for the engine's end without waiting for the keeper.
    fn kill(&self, pid: u32, name: &str) {
        if self.own.is_none() {
            atlas_core::sys::kill_tree(pid);
        }
        let (keeper, name) = (self.keeper.clone(), name.to_string());
        let own = self.own.clone();
        let (task, session, start) = {
            let r = self.record.lock();
            (r.task.clone(), r.helper, r.start)
        };
        tokio::task::spawn_blocking(move || {
            if let (Some(own), Some(session)) = (&own, session) {
                end_session(own, &task, session, pid, start);
            }
            let _ = Keeper::at(&keeper).signal(&name, atlas_core::sys::SIGKILL);
        });
    }

    /// The engine is gone: a tool it left behind must not outlive the turn.
    async fn end_left(&self) {
        let (turns, task) = (self.turns.clone(), self.record.lock().task.clone());
        let _ = tokio::task::spawn_blocking(move || end_left(&turns, &task)).await;
    }

    /// The exit code of the engine, asked of whoever is its parent: the helper, else the keeper.
    fn exit_of(
        &self,
        name: &str,
        pid: u32,
        exited: Option<Option<i32>>,
    ) -> tokio::sync::oneshot::Receiver<Option<i32>> {
        let (session, start) = {
            let r = self.record.lock();
            (r.helper, r.start)
        };
        match (&self.own, session) {
            (Some((helper, ..)), Some(session)) => {
                wait_session(helper.clone(), session, pid, start)
            }
            _ => wait(self.keeper.clone(), name.to_string(), pid, exited),
        }
    }

    /// The end of an own-user turn's session: why the kernel killed it, if it did, and a tool it left behind goes.
    async fn end_session_of(&self, pid: u32, label: &str) -> Result<(), String> {
        let session = self.record.lock().helper;
        let (Some((helper, ..)), Some(session)) = (&self.own, session) else {
            return Ok(());
        };
        let helper = helper.clone();
        let oom = tokio::task::spawn_blocking(move || oom_cap_of(&helper, session))
            .await
            .ok()
            .flatten();
        self.end(pid).await;
        match oom {
            Some(oom) => Err(format!(
                "{label}: {}",
                crate::crew::spawn::cgroup::oom_reason(oom)
            )),
            None => Ok(()),
        }
    }

    /// The journal of this turn, to go on from what is on record.
    fn journal(self: &Arc<Self>, on_record: Option<(Vec<u8>, u64)>) -> io::Result<Journal> {
        let task = self.record.lock().task.clone();
        let (pending, applied) = on_record.unwrap_or_default();
        let at = |what| open(&file(&self.turns, &task, what), false);
        Ok(Journal {
            out: MappedAppend::new(at("out")?, pending.len())?,
            rewrite: at("out")?,
            mark: at("applied")?,
            pending,
            done: 0,
            applied,
            kept: String::new(),
            held: self.clone(),
        })
    }

    async fn follow(
        self: &Arc<Self>,
        pid: u32,
        kept: Kept,
        on_record: Option<(Vec<u8>, u64)>,
        cancel: &TurnCancel,
        label: &str,
        on_line: &mut Option<&mut LineSink<'_>>,
    ) -> Result<Output, String> {
        let (task, started) = {
            let r = self.record.lock();
            (r.task.clone(), r.started)
        };
        let name = id(&task);
        let failed = |e: io::Error| format!("{label}: {e}");
        let mut journal = self.journal(on_record).map_err(failed)?;
        journal.lines(on_line, false);
        let stdout = self.receiver(kept.stdout).map_err(failed)?;
        let mut stderr = self.receiver(kept.stderr).map_err(failed)?;
        // The helper merges stderr into the one socket: it is not read twice.
        let (mut out_open, mut err_open) = (true, self.own.is_none());
        let mut errors = Vec::new();
        let mut chunk = [0u8; 1024];
        let mut code = kept.exited;
        let mut exit = self.exit_of(&name, pid, code);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(started, |d| d.as_secs());
        let left = turn_timeout().saturating_sub(Duration::from_secs(now.saturating_sub(started)));
        let deadline = tokio::time::Instant::now() + left;
        let mut quiet = code.map(|_| tokio::time::Instant::now() + PIPES);
        let mut ended: Option<String> = None;
        // It ended while no hostd was there.
        if code.is_some() {
            self.end_left().await;
        }
        while code.is_none() || out_open || err_open {
            tokio::select! {
                ready = stdout.readable(), if out_open => match ready.and_then(|()| journal.read(&stdout)) {
                    Ok(0) => out_open = false,
                    Ok(_) => journal.lines(on_line, false),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                    // A socket not closed first: the normal end of one whose child died.
                    Err(e) if e.kind() == io::ErrorKind::ConnectionReset => out_open = false,
                    Err(e) => {
                        self.end(pid).await;
                        return Err(failed(e));
                    }
                },
                read = stderr.read(&mut chunk), if err_open => match read {
                    Ok(n @ 1..) => {
                        errors.extend_from_slice(&chunk[..n]);
                        let over = errors.len().saturating_sub(STDERR_KEEP);
                        errors.drain(..over);
                    }
                    _ => err_open = false,
                },
                c = &mut exit, if code.is_none() => {
                    code = Some(c.unwrap_or(None));
                    quiet = Some(tokio::time::Instant::now() + PIPES);
                    // Watched: the whole group goes, its number not given out while it has members. An own-user
                    // turn's is the helper's to end (`end_session_of`).
                    if self.own.is_none() {
                        atlas_core::sys::kill_tree(pid);
                    }
                }
                () = cancel.left() => return Err(LEFT.into()),
                () = cancel.fired(), if ended.is_none() => {
                    ended = Some(format!("{label}: cancelled"));
                    if code.is_none() {
                        self.kill(pid, &name);
                    }
                }
                // The timeout is of the engine: one that ended is only read.
                () = tokio::time::sleep_until(deadline), if ended.is_none() && code.is_none() => {
                    ended = Some(format!("{label}: timed out after 2 h"));
                    self.kill(pid, &name);
                }
                () = tokio::time::sleep_until(quiet.unwrap_or(deadline)), if quiet.is_some() => break,
            }
        }
        journal.lines(on_line, true);
        if let Some(why) = ended {
            return Err(why);
        }
        redact(&mut errors, &self.secrets.hide);
        self.end_session_of(pid, label).await?;
        Ok(Output {
            code: code.flatten(),
            stdout: journal.kept,
            stderr: String::from_utf8_lossy(&errors).into_owned(),
            oom: None,
        })
    }
}

/// The exit code of the helper's `session`, from a thread of its own: it blocks until the process `pid` is gone. A helper
/// that restarted or does not answer says nothing about that, and no code of it is taken for an exit.
fn wait_session(
    helper: Client,
    session: u64,
    pid: u32,
    start: u64,
) -> tokio::sync::oneshot::Receiver<Option<i32>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("crew-wait".into())
        .spawn(move || {
            let ours = helper.session_pid(session).is_ok_and(|p| p == pid);
            let code = ours.then(|| helper.wait_exit(session)).flatten();
            while same_process(pid, start) {
                std::thread::sleep(Duration::from_millis(200));
            }
            let _ = tx.send(code);
        });
    if let Err(e) = spawned {
        // i18n-ignore: log
        eprintln!("atlas crew: cannot wait for an engine: {e}");
    }
    rx
}

/// The exit code of the engine the keeper holds as `name`, from a thread of its own: it blocks until then.
fn wait(
    keeper: PathBuf,
    name: String,
    pid: u32,
    exited: Option<Option<i32>>,
) -> tokio::sync::oneshot::Receiver<Option<i32>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    if exited.is_some() {
        return rx;
    }
    let spawned = std::thread::Builder::new()
        .name("crew-wait".into())
        .spawn(move || {
            // A keeper that replaces itself is asked again. One that died leaves nobody to say the code.
            let code = loop {
                match Keeper::at(&keeper).wait(&name) {
                    Ok(code) => break code,
                    Err(_) if atlas_core::sys::pid_alive(pid) => {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    Err(_) => break Keeper::at(&keeper).wait(&name).unwrap_or(None),
                }
            };
            let _ = tx.send(code);
        });
    if let Err(e) = spawned {
        // i18n-ignore: log
        eprintln!("atlas crew: cannot wait for an engine: {e}");
    }
    rx
}

#[cfg(test)]
mod tests;
