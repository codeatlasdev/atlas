//! The keeper process: one thread that sleeps in `poll`. No async runtime, no JSON, no buffer that grows with what a
//! program prints (it never reads a terminal), and no wakeup while a hostd is connected and nothing happens.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use super::{
    ARG, Cursor, Frame, MAX_FRAME, MAX_TERMS, NO_CODE, OK, REFUSED, REVISION, UNKNOWN, lock_file,
    op, socket,
};
use crate::handoff::{recv_with_fds, send_with_fds};

/// Connections at once: a waiter per terminal that just ended, plus requests.
const MAX_CONNS: usize = MAX_TERMS + 16;
/// With nothing to keep and nobody connected, the keeper ends after this.
const IDLE_EMPTY: Duration = Duration::from_secs(30);
/// Only exit codes left to report: kept a day.
const IDLE_ENDED: Duration = Duration::from_secs(24 * 3600);
/// How often an unwatched keeper looks whether its dir is still there.
const LOOK_EVERY: i32 = 5000;

struct Term {
    id: String,
    pid: u32,
    child: bool,
    exited: Option<i32>,
    master: Option<OwnedFd>,
}

impl Term {
    /// The exit code once the program ended ([`NO_CODE`] when the OS never said).
    fn end(&self) -> Option<i32> {
        if self.exited.is_some() || self.child {
            return self.exited;
        }
        // SAFETY: signal 0 only checks existence.
        let gone = unsafe { libc::kill(self.pid as libc::pid_t, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        gone.then_some(NO_CODE)
    }
}

struct Conn {
    s: UnixStream,
    buf: Vec<u8>,
    /// A descriptor that arrived with the request being read.
    fd: Option<OwnedFd>,
    waiting: Option<String>,
    dead: bool,
}

impl Conn {
    fn reply(&mut self, frame: Frame, fd: Option<RawFd>) {
        let frame = frame.done();
        let sent = match fd {
            Some(fd) => send_with_fds(self.s.as_raw_fd(), &frame, &[fd]),
            None => self.s.write_all(&frame),
        };
        self.dead |= sent.is_err();
    }
}

/// `atlas __keeper --dir <dir>`: `Some(exit code)` when asked, before anything else of `atlas` starts.
pub fn run_if_asked() -> Option<i32> {
    let mut args = std::env::args_os().skip(1);
    if args.next()? != ARG {
        return None;
    }
    let (Some(flag), Some(dir)) = (args.next(), args.next()) else {
        return Some(2);
    };
    if flag != "--dir" {
        return Some(2);
    }
    let resume = match (args.next(), args.next()) {
        (Some(flag), Some(fds)) if flag == "--resume" => fds.into_string().ok(),
        _ => None,
    };
    Some(match serve(Path::new(&dir), resume) {
        Ok(()) => 0,
        Err(e) => {
            // i18n-ignore: log (hostd.log)
            eprintln!("atlas keeper: {e}");
            1
        }
    })
}

static CHILD_PIPE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn on_child(_: libc::c_int) {
    let fd = CHILD_PIPE.load(Ordering::Relaxed);
    // SAFETY: write(2) is async-signal-safe; the fd stays open for the life of the process.
    unsafe {
        libc::write(fd, [1u8].as_ptr().cast(), 1);
    }
}

fn signals() -> std::io::Result<UnixStream> {
    let (read, write) = UnixStream::pair()?;
    read.set_nonblocking(true)?;
    write.set_nonblocking(true)?;
    CHILD_PIPE.store(write.into_raw_fd(), Ordering::Relaxed);
    // SAFETY: a zeroed sigaction with a plain handler; the other signals are only ignored.
    unsafe {
        let mut a: libc::sigaction = std::mem::zeroed();
        a.sa_sigaction = on_child as *const () as usize;
        a.sa_flags = libc::SA_RESTART | libc::SA_NOCLDSTOP;
        if libc::sigaction(libc::SIGCHLD, &a, std::ptr::null_mut()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        for s in [libc::SIGHUP, libc::SIGINT, libc::SIGPIPE] {
            libc::signal(s, libc::SIG_IGN);
        }
    }
    Ok(read)
}

struct Keeper {
    dir: PathBuf,
    listener: UnixListener,
    /// Held (locked) for the life of the process.
    lock: std::fs::File,
    terms: Vec<Term>,
    conns: Vec<Conn>,
}

fn serve(dir: &Path, resume: Option<String>) -> std::io::Result<()> {
    let mut k = match resume {
        Some(fds) => Keeper::resume(dir, &fds)?,
        None => match Keeper::new(dir)? {
            Some(k) => k,
            // Another keeper serves this dir.
            None => return Ok(()),
        },
    };
    let _ = std::env::set_current_dir("/");
    let child = signals()?;
    k.run(child)
}

/// A keeper in a thread of a test: it parks and hands out, and has no child of its own.
#[cfg(test)]
pub(crate) fn serve_in_thread(dir: &Path) {
    let mut k = Keeper::new(dir).unwrap().expect("no other keeper");
    let (child, keep_open) = UnixStream::pair().unwrap();
    child.set_nonblocking(true).unwrap();
    std::thread::spawn(move || {
        let _keep_open = keep_open;
        k.run(child)
    });
}

impl Keeper {
    fn run(&mut self, mut child: UnixStream) -> std::io::Result<()> {
        let dir = self.dir.clone();
        let k = self;
        k.reap();
        let ours = std::fs::metadata(socket(&dir)).map(|m| identity(&m))?;
        let mut idle_since: Option<Instant> = None;
        let mut polled: Vec<libc::pollfd> = Vec::new();
        loop {
            polled.clear();
            let fds = [k.listener.as_raw_fd(), child.as_raw_fd()];
            polled.extend(
                fds.into_iter()
                    .chain(k.conns.iter().map(|c| c.s.as_raw_fd()))
                    .map(|fd| libc::pollfd {
                        fd,
                        events: libc::POLLIN,
                        revents: 0,
                    }),
            );
            let timeout = if k.conns.is_empty() { LOOK_EVERY } else { -1 };
            // SAFETY: `polled` holds `len` valid pollfds.
            let n =
                unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, timeout) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::Interrupted {
                    return Err(e);
                }
                continue;
            }
            if polled[1].revents != 0 {
                let mut buf = [0u8; 64];
                while matches!(child.read(&mut buf), Ok(n) if n > 0) {}
                k.reap();
            }
            for i in 2..polled.len() {
                if polled[i].revents != 0 {
                    k.read(i - 2);
                }
            }
            if polled[0].revents != 0 {
                k.accept();
            }
            k.conns.retain(|c| !c.dead);
            if !k.conns.is_empty() {
                idle_since = None;
                continue;
            }
            // Nobody connected: end once there is nothing left to keep, or nothing can reach us any more.
            if std::fs::metadata(socket(&k.dir)).map(|m| identity(&m)).ok() != Some(ours) {
                return Ok(());
            }
            let limit = if k.terms.is_empty() {
                IDLE_EMPTY
            } else if k.terms.iter().all(|t| t.end().is_some()) {
                IDLE_ENDED
            } else {
                idle_since = None;
                continue;
            };
            if idle_since.get_or_insert_with(Instant::now).elapsed() >= limit {
                k.leave();
            }
        }
    }
}

fn identity(m: &std::fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (m.dev(), m.ino())
}

fn set_cloexec(fd: RawFd, on: bool) {
    // SAFETY: F_SETFD on a descriptor this process owns.
    unsafe { libc::fcntl(fd, libc::F_SETFD, if on { libc::FD_CLOEXEC } else { 0 }) };
}

/// # Safety
/// `fd` is an open descriptor nothing else owns.
unsafe fn owned(fd: RawFd) -> OwnedFd {
    set_cloexec(fd, true);
    // SAFETY: the caller's contract.
    unsafe { OwnedFd::from_raw_fd(fd) }
}

impl Keeper {
    fn new(dir: &Path) -> std::io::Result<Option<Self>> {
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_file(dir))?;
        if !atlas_core::sys::try_lock(&lock)? {
            return Ok(None);
        }
        lock.set_len(0)?;
        (&lock).write_all(std::process::id().to_string().as_bytes())?;
        // The lock is ours, so a socket file here is a dead keeper's.
        let sock = socket(dir);
        let _ = std::fs::remove_file(&sock);
        let listener = UnixListener::bind(&sock)?;
        std::fs::set_permissions(&sock, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        Ok(Some(Self {
            dir: dir.to_path_buf(),
            listener,
            lock,
            terms: Vec::new(),
            conns: Vec::new(),
        }))
    }

    /// The other side of [`Keeper::replace`]: everything it kept open arrives by number.
    fn resume(dir: &Path, fds: &str) -> std::io::Result<Self> {
        let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
        let mut n = fds.split(',').map(|x| x.parse::<RawFd>());
        let mut next = || n.next().and_then(Result::ok).ok_or_else(bad);
        let (state, listener, lock) = (next()?, next()?, next()?);
        // SAFETY: the three descriptors the previous image left open for this one.
        let (mut state, listener, lock) = unsafe {
            (
                std::fs::File::from(owned(state)),
                UnixListener::from(owned(listener)),
                std::fs::File::from(owned(lock)),
            )
        };
        let mut bytes = Vec::new();
        std::io::Seek::rewind(&mut state)?;
        state.read_to_end(&mut bytes)?;
        let mut c = Cursor(&bytes);
        let mut terms = Vec::new();
        for _ in 0..c.u32().ok_or_else(bad)? {
            let t = (|| {
                let id = c.id()?.to_string();
                let pid = c.u32()?;
                let child = c.u8()? != 0;
                let ended = c.u8()? != 0;
                let code = c.i32()?;
                let fd = c.i32()?;
                Some(Term {
                    id,
                    pid,
                    child,
                    exited: ended.then_some(code),
                    // SAFETY: a master the previous image left open.
                    master: (fd >= 0).then(|| unsafe { owned(fd) }),
                })
            })()
            .ok_or_else(bad)?;
            terms.push(t);
        }
        Ok(Self {
            dir: dir.to_path_buf(),
            listener,
            lock,
            terms,
            conns: Vec::new(),
        })
    }

    /// `exec` the newer program in place: the pid and the children stay, so exit codes are still known.
    fn replace(&mut self, program: &Path) -> std::io::Error {
        let state = (|| -> std::io::Result<std::fs::File> {
            let path = self.dir.join("keeper.state");
            let mut f = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(&path)?;
            std::fs::remove_file(&path)?;
            let mut out = Frame::new(0).u32(self.terms.len() as u32);
            for t in &self.terms {
                out = out
                    .str(&t.id)
                    .u32(t.pid)
                    .u8(t.child.into())
                    .u8(t.exited.is_some().into())
                    .i32(t.exited.unwrap_or(NO_CODE))
                    .i32(t.master.as_ref().map_or(-1, AsRawFd::as_raw_fd));
            }
            // Past the frame header: `resume` reads the payload alone.
            f.write_all(&out.done()[7..])?;
            Ok(f)
        })();
        let state = match state {
            Ok(f) => f,
            Err(e) => return e,
        };
        let kept: Vec<RawFd> = [
            state.as_raw_fd(),
            self.listener.as_raw_fd(),
            self.lock.as_raw_fd(),
        ]
        .into_iter()
        .chain(
            self.terms
                .iter()
                .filter_map(|t| t.master.as_ref().map(AsRawFd::as_raw_fd)),
        )
        .collect();
        for &fd in &kept {
            set_cloexec(fd, false);
        }
        let fds = format!("{},{},{}", kept[0], kept[1], kept[2]);
        let mut cmd = std::process::Command::new(program);
        cmd.arg(ARG)
            .arg("--dir")
            .arg(&self.dir)
            .arg("--resume")
            .arg(fds);
        let e = cmd.exec();
        for &fd in &kept {
            set_cloexec(fd, true);
        }
        e
    }

    fn accept(&mut self) {
        while let Ok((s, _)) = self.listener.accept() {
            let same_user =
                atlas_core::sys::peer_cred(&s).is_ok_and(|p| p.uid == atlas_core::sys::euid());
            if !same_user
                || self.conns.len() >= MAX_CONNS
                || s.set_nonblocking(false).is_err()
                || s.set_write_timeout(Some(super::ANSWER)).is_err()
            {
                continue;
            }
            self.conns.push(Conn {
                s,
                buf: Vec::new(),
                fd: None,
                waiting: None,
                dead: false,
            });
        }
    }

    /// Read what a readable connection holds and answer every whole request in it. A request cut in half waits in
    /// the connection's buffer: one slow client never holds the others.
    fn read(&mut self, i: usize) {
        let mut chunk = [0u8; 16 * 1024];
        let c = &mut self.conns[i];
        match recv_with_fds(c.s.as_raw_fd(), &mut chunk) {
            Ok((n, fds)) if n > 0 => {
                c.buf.extend_from_slice(&chunk[..n]);
                c.fd = fds.into_iter().next().or(c.fd.take());
            }
            _ => {
                c.dead = true;
                return;
            }
        }
        loop {
            let c = &mut self.conns[i];
            let Some(head) = c.buf.first_chunk::<4>() else {
                return;
            };
            let n = u32::from_le_bytes(*head) as usize;
            if !(3..=MAX_FRAME).contains(&n) {
                c.dead = true;
                return;
            }
            if c.buf.len() < n + 4 {
                return;
            }
            let mut frame: Vec<u8> = c.buf.drain(..n + 4).collect();
            if c.buf.is_empty() {
                c.buf = Vec::new();
            }
            let payload = frame.split_off(7);
            self.handle(i, frame[6], &payload);
        }
    }

    fn handle(&mut self, i: usize, code: u8, payload: &[u8]) {
        let mut p = Cursor(payload);
        let refused = || (Frame::new(REFUSED), None);
        let done = || (Frame::new(OK), None);
        let (reply, fd) = match code {
            op::HELLO => (
                Frame::new(OK)
                    .u32(std::process::id())
                    .u16(REVISION)
                    .u32(self.terms.len() as u32),
                None,
            ),
            op::SPAWN => {
                // A hostd that gave up and closed already would never learn of the program: do not start it.
                if gone(&self.conns[i].s) {
                    return;
                }
                match self.spawn(&mut p) {
                    Ok((pid, fd)) => {
                        let reply = Frame::new(OK).u32(pid).u32(std::process::id());
                        self.conns[i].reply(reply, Some(fd));
                        if self.conns[i].dead {
                            // SAFETY: our own child, not reaped yet.
                            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
                        }
                        return;
                    }
                    Err(why) => (Frame::new(OK).str(why), None),
                }
            }
            op::PARK => {
                let fd = self.conns[i].fd.take();
                match (p.id(), p.u32(), fd) {
                    (Some(id), Some(pid), Some(fd)) if pid > 1 && self.room() => {
                        // A terminal it started itself stays its child: the parked copy changes nothing.
                        if !self.terms.iter().any(|t| t.id == id && t.pid == pid) {
                            self.terms.retain(|t| t.id != id);
                            self.terms.push(Term {
                                id: id.to_string(),
                                pid,
                                child: false,
                                exited: None,
                                master: Some(fd),
                            });
                        }
                        done()
                    }
                    _ => refused(),
                }
            }
            op::LIST => {
                let mut f = Frame::new(OK).u32(self.terms.len() as u32);
                for t in &self.terms {
                    let end = t.end();
                    f = f
                        .str(&t.id)
                        .u32(t.pid)
                        .u8(t.child.into())
                        .u8(end.is_some().into())
                        .i32(end.unwrap_or(NO_CODE))
                        .u8(t.master.is_some().into());
                }
                (f, None)
            }
            op::TAKE => match p.id().and_then(|id| self.term(id)?.master.as_ref()) {
                Some(fd) => (Frame::new(OK), Some(fd.as_raw_fd())),
                None => refused(),
            },
            op::SIGNAL => {
                let target = p.id().zip(p.i32());
                match target.and_then(|(id, sig)| Some((self.term(id)?, sig))) {
                    Some((t, sig)) if t.child && sig > 0 => {
                        // Not reaped yet, so the pid is still this program's.
                        // SAFETY: plain kill(2) on a positive pid.
                        if t.exited.is_none() {
                            unsafe { libc::kill(t.pid as libc::pid_t, sig) };
                        }
                        done()
                    }
                    _ => refused(),
                }
            }
            op::FORGET => match p.id().zip(p.u8()) {
                Some((id, keep)) if self.term(id).is_some() => {
                    if keep != 0 {
                        if let Some(t) = self.term(id) {
                            t.master = None;
                        }
                    } else {
                        self.terms.retain(|t| t.id != id);
                    }
                    done()
                }
                _ => refused(),
            },
            op::WAIT => match p.id().and_then(|id| self.term(id)) {
                Some(t) if t.child => match t.exited {
                    Some(code) => (Frame::new(OK).i32(code), None),
                    None => {
                        let id = t.id.clone();
                        self.conns[i].waiting = Some(id);
                        return;
                    }
                },
                _ => refused(),
            },
            op::WATCH => return,
            op::QUIT => {
                if self.terms.iter().any(|t| t.end().is_none()) {
                    refused()
                } else {
                    self.conns[i].reply(Frame::new(OK), None);
                    self.leave();
                }
            }
            op::REPLACE => match p.os() {
                Some(program) if Path::new(&program).is_file() => {
                    // Answered first: a successful exec closes the connection.
                    self.conns[i].reply(Frame::new(OK), None);
                    let e = self.replace(Path::new(&program));
                    // i18n-ignore: log (hostd.log)
                    eprintln!("atlas keeper: replace: {e}");
                    return;
                }
                _ => refused(),
            },
            _ => (Frame::new(UNKNOWN), None),
        };
        self.conns[i].reply(reply, fd);
    }

    fn term(&mut self, id: &str) -> Option<&mut Term> {
        self.terms.iter_mut().find(|t| t.id == id)
    }

    /// A clean end: the lock file says nobody died.
    fn leave(&self) -> ! {
        let _ = std::fs::remove_file(socket(&self.dir));
        let _ = self.lock.set_len(0);
        std::process::exit(0);
    }

    /// Start a program exactly as hostd itself would (the same `portable_pty` path), with the environment, size
    /// and umask hostd names.
    fn spawn(&mut self, p: &mut Cursor<'_>) -> Result<(u32, RawFd), String> {
        let bad = || String::from("bad spawn request");
        let id = p.id().ok_or_else(bad)?.to_string();
        let (cols, rows, umask) = (
            p.u16().ok_or_else(bad)?,
            p.u16().ok_or_else(bad)?,
            p.u32().ok_or_else(bad)?,
        );
        let cwd = p.os().ok_or_else(bad)?;
        let mut argv: Vec<OsString> = Vec::new();
        for _ in 0..p.u32().ok_or_else(bad)? {
            argv.push(p.os().ok_or_else(bad)?);
        }
        if argv.is_empty() {
            return Err(bad());
        }
        let mut cmd = CommandBuilder::from_argv(argv);
        cmd.env_clear();
        for _ in 0..p.u32().ok_or_else(bad)? {
            cmd.env(p.os().ok_or_else(bad)?, p.os().ok_or_else(bad)?);
        }
        if !self.room() {
            return Err("too many terminals".into());
        }
        cmd.cwd(cwd);
        cmd.umask(Some(umask as libc::mode_t));
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty: {e:#}"))?;
        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("{e:#}"))?;
        drop(pair.slave);
        let pid = child.process_id().ok_or("no pid")?;
        let fd = pair.master.as_raw_fd().ok_or("no pty master")?;
        // Our own copy: dropping `portable_pty`'s master closes only its descriptor (no writer was taken, so nothing
        // is typed into the terminal).
        // SAFETY: `fd` is open for as long as `pair.master` lives.
        let master = unsafe { std::os::fd::BorrowedFd::borrow_raw(fd) }
            .try_clone_to_owned()
            .map_err(|e| e.to_string())?;
        let raw = master.as_raw_fd();
        self.terms.push(Term {
            id,
            pid,
            child: true,
            exited: None,
            master: Some(master),
        });
        Ok((pid, raw))
    }

    /// Collect every child that ended and answer whoever waits for it.
    fn reap(&mut self) {
        for t in &mut self.terms {
            if !t.child || t.exited.is_some() {
                continue;
            }
            let mut status = 0;
            // SAFETY: waitpid on one child of ours, with a valid status pointer.
            let pid = unsafe { libc::waitpid(t.pid as libc::pid_t, &mut status, libc::WNOHANG) };
            if pid != t.pid as libc::pid_t {
                continue;
            }
            // What `portable_pty` reports for a child of hostd's own: a signal is code 1.
            let code = if libc::WIFEXITED(status) {
                libc::WEXITSTATUS(status)
            } else {
                1
            };
            t.exited = Some(code);
            for c in &mut self.conns {
                if c.waiting.as_deref() == Some(&t.id) {
                    c.waiting = None;
                    c.reply(Frame::new(OK).i32(code), None);
                }
            }
        }
    }

    /// Room for one more terminal: the oldest ended one whose output was read goes first.
    fn room(&mut self) -> bool {
        if self.terms.len() >= MAX_TERMS
            && let Some(i) = self
                .terms
                .iter()
                .position(|t| t.master.is_none() && t.end().is_some())
        {
            self.terms.remove(i);
        }
        self.terms.len() < MAX_TERMS
    }
}

/// The peer closed its side and nothing is left to read after this request.
fn gone(s: &UnixStream) -> bool {
    let mut b = 0u8;
    // SAFETY: a one-byte peek into a live buffer.
    let n = unsafe {
        libc::recv(
            s.as_raw_fd(),
            (&raw mut b).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    n == 0
}
