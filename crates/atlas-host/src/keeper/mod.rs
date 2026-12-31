//! The keeper: a small process that starts the programs of hostd's terminals and holds one copy of each pty master,
//! so that hostd may crash, be killed or be replaced without ending any of them (#1568). Output never passes through
//! it. It is the programs' parent, so it knows their exit codes, also those of programs that end while hostd is away.
//! A program talks through a pty, or through three pipes (a line protocol: the chat engines, a crew run); the keeper
//! holds a copy of those ends the same way and never reads them.
//! This module is the protocol and hostd's side of it; [`daemon`] is the process.
//!
//! Frames: `u32` length of the rest, `u16` protocol, `u8` operation (a reply: status), payload. A reader ignores
//! payload bytes it does not know and answers an unknown operation with [`UNKNOWN`], so old and new talk.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::handoff::{recv_with_fds, send_with_fds};

mod daemon;
pub use daemon::run_if_asked;
#[cfg(test)]
pub(crate) use daemon::serve_in_thread;

/// The first argument that makes `atlas` the keeper of a hostd dir and nothing else.
pub const ARG: &str = "__keeper";

pub use atlas_core::keeper_wire::PROTO;
/// Bumped when the keeper's own code has a fix worth replacing a running keeper for (`replace`).
pub const REVISION: u16 = 1;
/// The largest frame: an argv and an environment (`ARG_MAX` is 1 MiB on macOS) with room to spare.
pub(crate) const MAX_FRAME: usize = 4 * 1024 * 1024;
pub(crate) const MAX_ID: usize = 64;
/// Terminals one keeper holds (macOS has 511 ptys).
pub(crate) const MAX_TERMS: usize = 1024;
/// An exit code the OS never reported.
pub(crate) const NO_CODE: i32 = i32::MIN;

pub(crate) mod op {
    pub const HELLO: u8 = 1;
    pub const SPAWN: u8 = 2;
    pub const PARK: u8 = 3;
    pub const LIST: u8 = atlas_core::keeper_wire::LIST;
    pub const TAKE: u8 = 5;
    pub const SIGNAL: u8 = 6;
    pub const FORGET: u8 = 7;
    pub const WAIT: u8 = 8;
    pub const WATCH: u8 = 9;
    pub const QUIT: u8 = 10;
    pub const REPLACE: u8 = 11;
    pub const SHUT: u8 = 12;
}
pub(crate) const OK: u8 = 0;
pub(crate) const UNKNOWN: u8 = 1;
pub(crate) const REFUSED: u8 = 2;

/// How long hostd waits for an answer: a sick keeper never blocks the start.
pub const ANSWER: Duration = Duration::from_secs(2);

pub use atlas_core::keeper_wire::{lock_file, pid, socket};

/// A frame being written.
pub(crate) struct Frame(Vec<u8>);

impl Frame {
    pub fn new(code: u8) -> Self {
        let mut v = vec![0; 4];
        v.extend_from_slice(&PROTO.to_le_bytes());
        v.push(code);
        Self(v)
    }
    pub fn u8(mut self, x: u8) -> Self {
        self.0.push(x);
        self
    }
    pub fn u16(mut self, x: u16) -> Self {
        self.0.extend_from_slice(&x.to_le_bytes());
        self
    }
    pub fn u32(mut self, x: u32) -> Self {
        self.0.extend_from_slice(&x.to_le_bytes());
        self
    }
    pub fn i32(self, x: i32) -> Self {
        self.u32(x as u32)
    }
    pub fn bytes(mut self, x: &[u8]) -> Self {
        self = self.u32(x.len() as u32);
        self.0.extend_from_slice(x);
        self
    }
    pub fn str(self, x: impl AsRef<OsStr>) -> Self {
        self.bytes(x.as_ref().as_bytes())
    }
    pub fn done(mut self) -> Vec<u8> {
        let n = (self.0.len() - 4) as u32;
        self.0[..4].copy_from_slice(&n.to_le_bytes());
        self.0
    }
}

/// A payload being read; `None` once it runs out.
pub(crate) struct Cursor<'a>(pub &'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    pub fn i32(&mut self) -> Option<i32> {
        self.u32().map(|x| x as i32)
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    pub fn os(&mut self) -> Option<OsString> {
        self.bytes().map(|b| OsString::from_vec(b.to_vec()))
    }
    pub fn id(&mut self) -> Option<&'a str> {
        let b = self.bytes()?;
        (b.len() <= MAX_ID).then(|| std::str::from_utf8(b).ok())?
    }
}

/// See [`Keeper::watch`].
pub struct Watch(UnixStream);

impl Watch {
    /// Wait up to `tick` for the keeper to end.
    pub fn ended(&mut self, tick: Duration) -> bool {
        if self.0.set_read_timeout(Some(tick)).is_err() {
            return true;
        }
        match self.0.read(&mut [0u8; 1]) {
            Ok(n) => n == 0,
            Err(e) => !matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ),
        }
    }
}

/// What a keeper says of itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hello {
    pub pid: u32,
    pub revision: u16,
    /// Terminals it holds.
    pub held: u32,
    /// The login it started in is over (`atlas_core::sys::login_ended`), and what it would start is in there too.
    /// `false` from a keeper of before 1.5.0-alpha.34, which does not say.
    pub login_ended: bool,
}

/// One terminal the keeper holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub pid: u32,
    /// The keeper started it, so it learns its exit code.
    pub child: bool,
    /// `None` while the program runs.
    pub exited: Option<Option<i32>>,
    /// Its descriptors are still held (they go once a hostd saw the end of the output).
    pub has_fd: bool,
    /// It talks through three pipes, not a pty.
    pub pipes: bool,
}

/// A program to start in a new terminal: everything that decides what the program sees.
pub struct Spawn<'a> {
    pub id: &'a str,
    pub argv: &'a [String],
    pub cwd: &'a str,
    /// The whole environment, nothing added by the keeper.
    pub env: &'a [(OsString, OsString)],
    pub cols: u16,
    pub rows: u16,
    pub umask: u32,
    /// Three pipes instead of a pty; `cols` and `rows` are then unused.
    pub pipes: bool,
}

pub struct Spawned {
    pub pid: u32,
    pub keeper: u32,
    pub io: Stdio,
}

/// hostd's ends of a program's input and output: copies, the keeper keeps its own.
#[derive(Debug)]
pub enum Stdio {
    Pty(OwnedFd),
    Pipes {
        /// `None` once [`Keeper::shut_input`] closed it.
        stdin: Option<OwnedFd>,
        stdout: OwnedFd,
        stderr: OwnedFd,
    },
}

/// Which ends a reply carries: bit 0 to 2 of the mask, in order. A pty is one (the master).
fn stdio(pipes: bool, mask: u8, fds: Vec<OwnedFd>) -> Option<Stdio> {
    let mut fds = fds.into_iter();
    let mut ends = [0, 1, 2].map(|i| (mask & (1 << i) != 0).then(|| fds.next()).flatten());
    Some(if pipes {
        Stdio::Pipes {
            stdin: ends[0].take(),
            stdout: ends[1].take()?,
            stderr: ends[2].take()?,
        }
    } else {
        Stdio::Pty(ends[0].take()?)
    })
}

/// Keepers that just failed to answer: not asked again for [`ANSWER`], so one hung keeper costs one wait, not one
/// per call.
static SICK: std::sync::Mutex<Vec<(PathBuf, Instant)>> = std::sync::Mutex::new(Vec::new());

fn sick(dir: &Path) -> bool {
    let mut list = SICK.lock().unwrap_or_else(|e| e.into_inner());
    list.retain(|(_, at)| at.elapsed() < ANSWER);
    list.iter().any(|(d, _)| d == dir)
}

/// Closes a slow keeper was not told of: `(dir, id, keep_status)`.
static MISSED: std::sync::Mutex<Vec<(PathBuf, String, bool)>> = std::sync::Mutex::new(Vec::new());

/// Fault injection of debug builds, for the tests that need a slow or broken keeper:
/// `ATLAS_TEST_KEEPER_<what>=<n>` or `<n>:<times>`. `None` once used up, and always in a release build.
pub(crate) fn fault(what: &str) -> Option<u64> {
    if !cfg!(debug_assertions) {
        return None;
    }
    static USED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let value = std::env::var(format!("ATLAS_TEST_KEEPER_{what}")).ok()?;
    let (n, times) = match value.split_once(':') {
        Some((n, times)) => (n, times.parse().ok()?),
        None => (value.as_str(), usize::MAX),
    };
    let mut used = USED.lock().unwrap_or_else(|e| e.into_inner());
    if used.iter().filter(|u| *u == what).count() >= times {
        return None;
    }
    if times != usize::MAX {
        used.push(what.to_string());
    }
    n.parse().ok()
}

/// hostd's side. Every call opens its own connection, so there is no state to share or to lose.
#[derive(Debug, Clone)]
pub struct Keeper {
    dir: PathBuf,
}

fn bad() -> io::Error {
    // i18n-ignore: log
    io::Error::new(io::ErrorKind::InvalidData, "bad reply from the keeper")
}

impl Keeper {
    pub fn at(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    fn connect(&self) -> io::Result<UnixStream> {
        if sick(&self.dir) {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let s = UnixStream::connect(socket(&self.dir))?;
        let peer = atlas_core::sys::peer_cred(&s)?;
        if peer.uid != atlas_core::sys::euid() {
            // i18n-ignore: log
            return Err(io::Error::other(
                "the keeper's socket belongs to another user",
            ));
        }
        s.set_read_timeout(Some(ANSWER))?;
        s.set_write_timeout(Some(ANSWER))?;
        Ok(s)
    }

    /// Send `frame` (and `fd`) on `s` and read the reply: its payload and the descriptor that came with it.
    fn exchange(
        s: &mut UnixStream,
        frame: &[u8],
        fds: &[RawFd],
    ) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
        if fds.is_empty() {
            s.write_all(frame)?;
        } else {
            send_with_fds(s.as_raw_fd(), frame, fds)?;
        }
        let mut reply = Vec::new();
        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            if reply.len() >= 4 {
                let n = u32::from_le_bytes([reply[0], reply[1], reply[2], reply[3]]) as usize;
                if !(3..=MAX_FRAME).contains(&n) {
                    return Err(bad());
                }
                if reply.len() >= n + 4 {
                    break;
                }
            }
            let (n, fds) = recv_with_fds(s.as_raw_fd(), &mut buf)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            reply.extend_from_slice(&buf[..n]);
            got.extend(fds);
        }
        match reply[6] {
            OK => Ok((reply.split_off(7), got)),
            UNKNOWN => Err(io::ErrorKind::Unsupported.into()),
            _ => Err(io::ErrorKind::PermissionDenied.into()),
        }
    }

    fn send(&self, frame: &[u8], fds: &[RawFd]) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
        let got = Self::exchange(&mut self.connect()?, frame, fds);
        if let Err(e) = &got
            && matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
            && !sick(&self.dir)
        {
            let mut list = SICK.lock().unwrap_or_else(|e| e.into_inner());
            list.push((self.dir.clone(), Instant::now()));
        }
        got
    }

    fn call(&self, frame: Frame) -> io::Result<(Vec<u8>, Vec<OwnedFd>)> {
        self.send(&frame.done(), &[])
    }

    pub fn hello(&self) -> io::Result<Hello> {
        let (p, _) = self.call(Frame::new(op::HELLO))?;
        let mut c = Cursor(&p);
        (|| {
            Some(Hello {
                pid: c.u32()?,
                revision: c.u16()?,
                held: c.u32()?,
                login_ended: c.u8().is_some_and(|x| x != 0),
            })
        })()
        .ok_or_else(bad)
    }

    /// Start a program; the reply arrives only once the keeper holds its descriptors.
    pub fn spawn(&self, s: &Spawn<'_>) -> io::Result<Spawned> {
        let mut f = Frame::new(op::SPAWN)
            .str(s.id)
            .u8(s.pipes.into())
            .u16(s.cols)
            .u16(s.rows)
            .u32(s.umask)
            .str(s.cwd)
            .u32(s.argv.len() as u32);
        for a in s.argv {
            f = f.str(a);
        }
        f = f.u32(s.env.len() as u32);
        for (k, v) in s.env {
            f = f.str(k).str(v);
        }
        let frame = f.done();
        if frame.len() > MAX_FRAME {
            // i18n-ignore: log
            return Err(io::Error::other(
                "argv and environment too large for the keeper",
            ));
        }
        let (p, fds) = self.send(&frame, &[])?;
        if fds.is_empty() {
            // The program could not be started: the reason is the payload.
            return Err(io::Error::other(
                String::from_utf8_lossy(Cursor(&p).bytes().unwrap_or_default()).into_owned(),
            ));
        }
        let mut c = Cursor(&p);
        (|| {
            let (pid, keeper) = (c.u32()?, c.u32()?);
            let io = stdio(s.pipes, c.u8()?, fds)?;
            Some(Spawned { pid, keeper, io })
        })()
        .ok_or_else(bad)
    }

    /// Hold a program this process (or a predecessor) started itself: the master of its pty, or its stdin, stdout
    /// and stderr. Its exit code stays unknown to the keeper.
    pub fn park(&self, id: &str, pid: u32, fds: &[RawFd]) -> io::Result<()> {
        let frame = Frame::new(op::PARK)
            .str(id)
            .u32(pid)
            .u8((fds.len() == 3).into())
            .done();
        self.send(&frame, fds).map(drop)
    }

    pub fn list(&self) -> io::Result<Vec<Entry>> {
        let (p, _) = self.call(Frame::new(op::LIST))?;
        let mut c = Cursor(&p);
        let n = c.u32().ok_or_else(bad)? as usize;
        let mut out = Vec::with_capacity(n.min(MAX_TERMS));
        for _ in 0..n {
            let e = (|| {
                let id = c.id()?.to_string();
                let pid = c.u32()?;
                let child = c.u8()? != 0;
                let exited = c.u8()? != 0;
                let code = c.i32()?;
                let has_fd = c.u8()? != 0;
                let pipes = c.u8()? != 0;
                Some(Entry {
                    id,
                    pid,
                    child,
                    exited: exited.then_some((code != NO_CODE).then_some(code)),
                    has_fd,
                    pipes,
                })
            })()
            .ok_or_else(bad)?;
            out.push(e);
        }
        Ok(out)
    }

    /// Copies of all the descriptors of `id`. The one caller that reads them must be the only one: two readers
    /// would each get a part of the output.
    pub fn take(&self, id: &str) -> io::Result<Stdio> {
        let (p, fds) = self.call(Frame::new(op::TAKE).str(id))?;
        let mut c = Cursor(&p);
        (|| stdio(c.u8()? != 0, c.u8()?, fds))().ok_or_else(bad)
    }

    /// Drop the keeper's copy of the input of a program in pipes, so that closing one's own is an end of file for
    /// it. `Err` for a pty.
    pub fn shut_input(&self, id: &str) -> io::Result<()> {
        self.call(Frame::new(op::SHUT).str(id)).map(drop)
    }

    /// Signal a program the keeper started (never a recycled pid: it is the parent). `Err` for any other.
    pub fn signal(&self, id: &str, sig: i32) -> io::Result<()> {
        self.call(Frame::new(op::SIGNAL).str(id).i32(sig)).map(drop)
    }

    /// Drop the master of `id`; with `keep_status`, its exit code stays.
    pub fn forget(&self, id: &str, keep_status: bool) -> io::Result<()> {
        let told = self
            .call(Frame::new(op::FORGET).str(id).u8(keep_status.into()))
            .map(drop);
        if told.as_ref().is_err_and(|e| {
            matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
        }) {
            let mut missed = MISSED.lock().unwrap_or_else(|e| e.into_inner());
            missed.push((self.dir.clone(), id.to_string(), keep_status));
        }
        told
    }

    /// [`forget`](Self::forget) again what a slow keeper missed: it holds that terminal until it hears of it.
    pub fn retry_forgets(&self) {
        let mine: Vec<_> = {
            let mut missed = MISSED.lock().unwrap_or_else(|e| e.into_inner());
            missed.extract_if(.., |(d, ..)| *d == self.dir).collect()
        };
        for (_, id, keep_status) in mine {
            let _ = self.forget(&id, keep_status);
        }
    }

    /// Block until the program the keeper started ends; `Err` for any other, or once the keeper is gone.
    pub fn wait(&self, id: &str) -> io::Result<Option<i32>> {
        self.wait_end(id).map(|(code, _)| code)
    }

    /// [`wait`](Self::wait), with the signal that ended the program when one did.
    pub fn wait_end(&self, id: &str) -> io::Result<(Option<i32>, Option<i32>)> {
        let mut s = self.connect()?;
        s.set_read_timeout(None)?;
        let (p, _) = Self::exchange(&mut s, &Frame::new(op::WAIT).str(id).done(), &[])?;
        let mut c = Cursor(&p);
        let code = c.i32().ok_or_else(bad)?;
        let signal = c.i32().filter(|&s| s != 0);
        Ok(((code != NO_CODE).then_some(code), signal))
    }

    /// A connection that ends when the keeper does. While it is open the keeper knows a hostd is there.
    pub fn watch(&self) -> io::Result<Watch> {
        let mut s = self.connect()?;
        s.write_all(&Frame::new(op::WATCH).done())?;
        Ok(Watch(s))
    }

    /// Ask the keeper to end; refused while a program it holds still runs.
    pub fn quit(&self) -> io::Result<()> {
        self.call(Frame::new(op::QUIT)).map(drop)
    }

    /// The keeper replaces itself with `program` (same pid, same children, same terminals).
    pub fn replace(&self, program: &Path) -> io::Result<()> {
        self.call(Frame::new(op::REPLACE).str(program)).map(drop)
    }
}

/// The keeper of `dir`, started with `program` when none answers. `Err`: none within [`ANSWER`].
pub fn ensure(dir: &Path, program: &Path) -> io::Result<Hello> {
    let k = Keeper::at(dir);
    if let Ok(h) = k.hello() {
        return Ok(h);
    }
    let mut cmd = std::process::Command::new(program);
    cmd.arg(ARG)
        .arg("--dir")
        .arg(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        // macOS's allocator keeps what a spawn freed as dirty pages of the keeper's: asked to be frugal, 50 terminals
        // cost 0.5 MB instead of 1. Programs get the environment hostd names, not this one.
        .env("MallocSpaceEfficient", "1")
        .stderr(crate::paths::open_log(dir)?);
    // A session of its own: nothing that ends hostd or its job's process group ends it.
    let mut child = atlas_core::sys::spawn_detached(&mut cmd)?;
    // Reaped when it ends (at once, when another keeper holds the lock).
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    let until = Instant::now() + ANSWER;
    loop {
        match k.hello() {
            Ok(h) => return Ok(h),
            Err(e) if Instant::now() >= until => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// Whether the keeper of `dir` answers to the same app as this process, its hostd. macOS gives what the person allowed
/// Atlas to the processes its app is responsible for, and a keeper kept across an app update answers to a process that
/// is gone: what it would start would lose those permissions.
pub fn same_identity(dir: &Path) -> bool {
    same_identity_as(std::process::id(), dir)
}

/// [`same_identity`] for the hostd `hostd`, asked from any process.
pub fn same_identity_as(hostd: u32, dir: &Path) -> bool {
    if fault("STALE").is_some() {
        return false;
    }
    if !atlas_core::sys::login_ended() && Keeper::at(dir).hello().is_ok_and(|k| k.login_ended) {
        return false;
    }
    let responsible = atlas_core::sys::responsible_pid;
    pid(dir).is_none_or(|k| {
        let (ours, its) = (responsible(hostd), responsible(k));
        // Somebody always answers for hostd (the app, the service's process, the terminal it was typed in). When it
        // answers for itself that one is gone, and so does all it starts: a keeper in the same case allows no less.
        ours == its || (ours == Some(hostd) && its == Some(k))
    })
}

/// End every program the keeper of `dir` holds, and the keeper (an uninstall after a hostd that crashed, a login that
/// is over).
pub fn end(dir: &Path) {
    let k = Keeper::at(dir);
    let Ok(held) = k.list() else {
        // It hangs: ending it closes every master it holds. A free lock is no keeper, and the pid in the file may be
        // anybody's by now.
        let locked = std::fs::File::open(lock_file(dir))
            .is_ok_and(|f| matches!(atlas_core::sys::try_lock(&f), Ok(false)));
        if locked && let Some(pid) = pid(dir) {
            atlas_core::sys::force_kill(pid);
        }
        return;
    };
    for e in held {
        // A parked one is not its child: closing the master hangs it up. A program in pipes has nothing that
        // hangs it up, so it is killed.
        let sig = if e.pipes {
            atlas_core::sys::SIGKILL
        } else {
            atlas_core::sys::SIGHUP
        };
        let _ = k.signal(&e.id, sig);
        let _ = k.forget(&e.id, false);
    }
    let _ = k.quit();
}

/// A keeper ran for `dir` and ended without saying so (a clean end empties its lock file).
pub fn died(dir: &Path) -> bool {
    std::fs::read_to_string(lock_file(dir)).is_ok_and(|t| !t.trim().is_empty())
        && pid(dir).is_none()
}
