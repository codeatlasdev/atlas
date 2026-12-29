//! The keeper process: one thread that sleeps in `poll`. No async runtime, no JSON, no buffer that grows with what a
//! program prints (it never reads a terminal), and no wakeup while a hostd is connected and nothing happens.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use atlas_core::sys::{SIGKILL, peer_closed, set_cloexec, set_umask, signal_pid, try_wait_pid};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};

use super::{
    ARG, Cursor, Frame, MAX_FRAME, MAX_TERMS, NO_CODE, OK, REFUSED, REVISION, UNKNOWN, lock_file,
    op, socket,
};
use crate::handoff::{recv_with_fds, send_with_fds};

/// The version of the state a keeper hands to the image that replaces it.
const STATE: u16 = 1;
/// Within what hostd waits for an answer.
const SPAWN_DEADLINE: Duration = Duration::from_millis(1500);
/// Connections at once: a waiter per terminal that just ended, plus requests.
const MAX_CONNS: usize = MAX_TERMS + 16;
/// With nothing to keep and nobody connected, the keeper ends after this.
const IDLE_EMPTY: Duration = Duration::from_secs(30);
/// Only exit codes left to report: kept a day.
const IDLE_ENDED: Duration = Duration::from_secs(24 * 3600);
/// A program in pipes (an engine) has no terminal to be found again by: with no hostd for this long, it is ended.
const ORPHANED: Duration = IDLE_ENDED;
/// How often an unwatched keeper looks whether its dir is still there.
const LOOK_EVERY: i32 = 5000;

struct Term {
    id: String,
    pid: u32,
    /// When `pid` started, so that a parked program's reused number is not taken for it.
    start: u64,
    child: bool,
    exited: Option<i32>,
    /// The signal that ended it (0: none, or unknown).
    signal: i32,
    pipes: bool,
    /// The master of a pty alone, or the ends of stdin, stdout and stderr. Never read or written here.
    fds: [Option<OwnedFd>; 3],
}

impl Term {
    fn same_process(&self) -> bool {
        // No start to compare (macOS tells none of a setuid program): a pid that lives is taken for it.
        atlas_core::procs::start_time(self.pid).map_or_else(
            || atlas_core::sys::pid_alive(self.pid),
            |s| s == self.start || self.start == 0,
        )
    }

    fn held(&self) -> bool {
        self.fds.iter().any(Option::is_some)
    }

    /// Which of its descriptors are held, as a reply says it, and them.
    fn ends(&self) -> (u8, Vec<RawFd>) {
        let mask = self
            .fds
            .iter()
            .enumerate()
            .fold(0, |m, (i, f)| m | (u8::from(f.is_some()) << i));
        let fds = self.fds.iter().flatten().map(AsRawFd::as_raw_fd).collect();
        (mask, fds)
    }

    /// The exit code once the program ended ([`NO_CODE`] when the OS never said).
    fn end(&self) -> Option<i32> {
        if self.exited.is_some() || self.child {
            return self.exited;
        }
        (!self.same_process()).then_some(NO_CODE)
    }
}

/// A `spawn` request.
struct Want {
    id: String,
    pipes: bool,
    cols: u16,
    rows: u16,
    umask: u32,
    cwd: OsString,
    argv: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
}

impl Want {
    fn read(p: &mut Cursor<'_>) -> Option<Self> {
        let id = p.id()?.to_string();
        let pipes = p.u8()? != 0;
        let (cols, rows, umask) = (p.u16()?, p.u16()?, p.u32()?);
        let cwd = p.os()?;
        let argv = (0..p.u32()?).map(|_| p.os()).collect::<Option<Vec<_>>>()?;
        let env = (0..p.u32()?)
            .map(|_| p.os().zip(p.os()))
            .collect::<Option<Vec<_>>>()?;
        (!argv.is_empty()).then_some(Self {
            id,
            pipes,
            cols,
            rows,
            umask,
            cwd,
            argv,
            env,
        })
    }

    fn in_pty(&self) -> Result<(u32, [Option<OwnedFd>; 3]), String> {
        let mut cmd = CommandBuilder::from_argv(self.argv.clone());
        cmd.env_clear();
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        cmd.cwd(&self.cwd);
        cmd.umask(Some(self.umask as _));
        let pair = native_pty_system()
            .openpty(PtySize {
                rows: self.rows.max(1),
                cols: self.cols.max(1),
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
        Ok((pid, [Some(master), None, None]))
    }

    fn in_pipes(&self) -> Result<(u32, [Option<OwnedFd>; 3]), String> {
        // `new_session` detaches it, which would replace a `no_window()`; the keeper is Unix only.
        // ast-grep-ignore: child-without-no-window
        let mut cmd = std::process::Command::new(&self.argv[0]);
        cmd.args(&self.argv[1..])
            .env_clear()
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .current_dir(&self.cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        crate::exec::new_session(&mut cmd);
        // One thread: nobody else sees the mask meanwhile.
        let ours = set_umask(self.umask);
        let child = cmd.spawn();
        set_umask(ours);
        // Dropped without a wait: `reap` collects it.
        let mut child = child.map_err(|e| e.to_string())?;
        Ok((
            child.id(),
            [
                child.stdin.take().map(OwnedFd::from),
                child.stdout.take().map(OwnedFd::from),
                child.stderr.take().map(OwnedFd::from),
            ],
        ))
    }
}

struct Conn {
    s: UnixStream,
    buf: Vec<u8>,
    /// Descriptors that arrived with the request being read.
    fds: Vec<OwnedFd>,
    waiting: Option<String>,
    dead: bool,
}

impl Conn {
    fn reply(&mut self, frame: Frame, fds: &[RawFd]) {
        let frame = frame.done();
        let sent = if fds.is_empty() {
            self.s.write_all(&frame)
        } else {
            send_with_fds(self.s.as_raw_fd(), &frame, fds)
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
            log_line!("atlas keeper: {e}");
            1
        }
    })
}

struct Keeper {
    dir: PathBuf,
    listener: UnixListener,
    /// Held (locked) for the life of the process.
    lock: std::fs::File,
    terms: Vec<Term>,
    conns: Vec<Conn>,
    /// Children no longer held that are still to be reaped.
    leftover: Vec<u32>,
}

fn serve(dir: &Path, resume: Option<String>) -> std::io::Result<()> {
    atlas_core::sys::raise_file_limit();
    let mut k = match resume {
        Some(_) if super::fault("RESUME_FAILS").is_some() => return Ok(()),
        Some(fds) => Keeper::resume(dir, &fds)?,
        None => match Keeper::new(dir)? {
            Some(k) => k,
            // Another keeper serves this dir.
            None => return Ok(()),
        },
    };
    let _ = std::env::set_current_dir("/");
    let child = atlas_core::sys::child_events()?;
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
        let mut ours = std::fs::metadata(socket(&dir)).map(|m| identity(&m))?;
        let mut idle_since: Option<Instant> = None;
        let mut alone_since: Option<Instant> = None;
        let orphaned = super::fault("ORPHAN_SECS").map_or(ORPHANED, Duration::from_secs);
        let (mut fds, mut ready) = (Vec::new(), Vec::new());
        loop {
            fds.clear();
            fds.extend([k.listener.as_raw_fd(), child.as_raw_fd()]);
            fds.extend(k.conns.iter().map(|c| c.s.as_raw_fd()));
            let timeout = if k.conns.is_empty() { LOOK_EVERY } else { -1 };
            if let Err(e) = atlas_core::sys::wait_readable(&fds, timeout, &mut ready) {
                // Out of memory for a moment is no reason to drop every terminal.
                // i18n-ignore: log (hostd.log)
                log_line!("atlas keeper: poll: {e}");
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            if ready[1] {
                let mut buf = [0u8; 64];
                while matches!(child.read(&mut buf), Ok(n) if n > 0) {}
                k.reap();
            }
            for (i, _) in ready.iter().skip(2).enumerate().filter(|(_, r)| **r) {
                k.read(i);
            }
            if ready[0] {
                k.accept();
            }
            k.conns.retain(|c| !c.dead);
            if !k.conns.is_empty() {
                (idle_since, alone_since) = (None, None);
                continue;
            }
            if alone_since.get_or_insert_with(Instant::now).elapsed() >= orphaned {
                k.end_orphans();
            }
            // Nobody connected: end once there is nothing left to keep.
            let live = k.terms.iter().any(|t| t.end().is_none());
            if std::fs::metadata(socket(&k.dir)).map(|m| identity(&m)).ok() != Some(ours) {
                // A dir that is gone ends everything, as it ends hostd. A socket file that is merely gone, with a
                // program running, is made again.
                if !live || !k.dir.is_dir() {
                    return Ok(());
                }
                match k.listen() {
                    Ok(id) => ours = id,
                    // i18n-ignore: log (hostd.log)
                    Err(e) => log_line!("atlas keeper: listen: {e}"),
                }
            }
            let limit = if k.terms.is_empty() {
                IDLE_EMPTY
            } else if !live {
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

fn bind(dir: &Path) -> std::io::Result<UnixListener> {
    let sock = socket(dir);
    let _ = std::fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock)?;
    std::fs::set_permissions(&sock, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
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
        let listener = bind(dir)?;
        Ok(Some(Self {
            dir: dir.to_path_buf(),
            listener,
            lock,
            terms: Vec::new(),
            conns: Vec::new(),
            leftover: Vec::new(),
        }))
    }

    /// A new socket file in place of one that was removed.
    fn listen(&mut self) -> std::io::Result<(u64, u64)> {
        self.listener = bind(&self.dir)?;
        std::fs::metadata(socket(&self.dir)).map(|m| identity(&m))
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
        if c.u16().ok_or_else(bad)? > STATE {
            return Err(bad());
        }
        for _ in 0..c.u32().ok_or_else(bad)? {
            let t = (|| {
                let id = c.id()?.to_string();
                let pid = c.u32()?;
                let start = u64::from(c.u32()?) | u64::from(c.u32()?) << 32;
                let child = c.u8()? != 0;
                let ended = c.u8()? != 0;
                let code = c.i32()?;
                let signal = c.i32()?;
                let pipes = c.u8()? != 0;
                let fds = [c.i32()?, c.i32()?, c.i32()?];
                Some(Term {
                    id,
                    pid,
                    start,
                    child,
                    exited: ended.then_some(code),
                    signal,
                    pipes,
                    // SAFETY: descriptors the previous image left open for this one.
                    fds: fds.map(|fd| (fd >= 0).then(|| unsafe { owned(fd) })),
                })
            })()
            .ok_or_else(bad)?;
            terms.push(t);
        }
        // Absent from the state of an older image.
        let leftover = (0..c.u32().unwrap_or(0)).map_while(|_| c.u32()).collect();
        Ok(Self {
            dir: dir.to_path_buf(),
            listener,
            lock,
            terms,
            conns: Vec::new(),
            leftover,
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
            let mut out = Frame::new(0).u16(STATE).u32(self.terms.len() as u32);
            for t in &self.terms {
                out = out
                    .str(&t.id)
                    .u32(t.pid)
                    .u32(t.start as u32)
                    .u32((t.start >> 32) as u32)
                    .u8(t.child.into())
                    .u8(t.exited.is_some().into())
                    .i32(t.exited.unwrap_or(NO_CODE))
                    .i32(t.signal)
                    .u8(t.pipes.into());
                for fd in &t.fds {
                    out = out.i32(fd.as_ref().map_or(-1, AsRawFd::as_raw_fd));
                }
            }
            // Children no longer held: the next image still has to reap them. An older one ignores what follows
            // the terminals.
            out = out.u32(self.leftover.len() as u32);
            for &pid in &self.leftover {
                out = out.u32(pid);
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
        .chain(self.terms.iter().flat_map(|t| t.ends().1))
        .collect();
        for &fd in &kept {
            set_cloexec(fd, false);
        }
        let fds = format!("{},{},{}", kept[0], kept[1], kept[2]);
        // Replaces this process (`exec`): no child, so no console of its own to hide.
        // ast-grep-ignore: child-without-no-window
        let mut cmd = std::process::Command::new(program);
        cmd.arg(ARG)
            .arg("--dir")
            .arg(&self.dir)
            .arg("--resume")
            .arg(fds);
        let e = cmd.exec();
        // `exec` put SIGPIPE back to its default before it failed: a closed pipe under stderr would end the keeper.
        // SAFETY: ignoring a signal has no preconditions.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
        for &fd in &kept {
            set_cloexec(fd, true);
        }
        e
    }

    fn accept(&mut self) {
        loop {
            let s = match self.listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return,
                Err(_) => {
                    // No descriptor left: wait instead of spinning on the same connection.
                    std::thread::sleep(Duration::from_millis(100));
                    return;
                }
            };
            let same_user =
                atlas_core::sys::peer_cred(&s).is_ok_and(|p| p.uid == atlas_core::sys::euid());
            // Non-blocking, with room for the longest reply: a client that does not read is dropped at once and
            // never holds the others.
            atlas_core::sys::set_send_buffer(s.as_raw_fd(), 256 * 1024);
            if !same_user || self.conns.len() >= MAX_CONNS || s.set_nonblocking(true).is_err() {
                continue;
            }
            self.conns.push(Conn {
                s,
                buf: Vec::new(),
                fds: Vec::new(),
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
                c.fds.extend(fds);
                c.fds.truncate(3);
            }
            _ => {
                c.dead = true;
                return;
            }
        }
        loop {
            let c = &mut self.conns[i];
            if c.dead {
                return;
            }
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

    /// `spawn`: its reply carries the descriptors, and a program that cannot be told of is ended.
    fn start(&mut self, i: usize, p: &mut Cursor<'_>) {
        // A hostd that gave up and closed already would never learn of the program: do not start it.
        if peer_closed(&self.conns[i].s) {
            return;
        }
        let started = self.spawn(p);
        let Some(term) = started.as_ref().ok().and_then(|()| self.terms.last()) else {
            let why = started.err().unwrap_or_default();
            self.conns[i].reply(Frame::new(OK).str(why), &[]);
            return;
        };
        let (mask, fds) = term.ends();
        let pid = term.pid;
        let reply = Frame::new(OK).u32(pid).u32(std::process::id()).u8(mask);
        self.conns[i].reply(reply, &fds);
        // Nobody will ever know of it: hostd starts its own.
        if self.conns[i].dead {
            self.terms.pop();
            signal_pid(pid, SIGKILL);
            self.leftover.push(pid);
        }
    }

    fn park(&mut self, i: usize, p: &mut Cursor<'_>) -> u8 {
        let fds = std::mem::take(&mut self.conns[i].fds);
        let (Some(id), Some(pid), Some(pipes)) = (p.id(), p.u32(), p.u8()) else {
            return REFUSED;
        };
        let pipes = pipes != 0;
        if pid <= 1 || fds.len() != if pipes { 3 } else { 1 } || !self.room() {
            return REFUSED;
        }
        // A terminal it started itself stays its child: the parked copy changes nothing.
        if !self.terms.iter().any(|t| t.id == id && t.pid == pid) {
            // The same id with another program is a spawn hostd gave up on and ran itself: that one goes.
            if let Some(t) = self.terms.iter().find(|t| t.id == id)
                && t.child
                && t.exited.is_none()
            {
                signal_pid(t.pid, SIGKILL);
                self.leftover.push(t.pid);
            }
            self.terms.retain(|t| t.id != id);
            let mut fds = fds.into_iter();
            self.terms.push(Term {
                id: id.to_string(),
                pid,
                start: atlas_core::procs::start_time(pid).unwrap_or(0),
                child: false,
                exited: None,
                signal: 0,
                pipes,
                fds: [fds.next(), fds.next(), fds.next()],
            });
        }
        OK
    }

    /// A child not reaped yet still has its pid; a parked program only if it started when it was parked.
    fn signal(&mut self, id: &str, sig: i32) {
        if let Some(t) = self.term(id)
            && t.exited.is_none()
            && (t.child || t.same_process())
        {
            signal_pid(t.pid, sig);
        }
    }

    fn list(&self) -> Frame {
        let mut f = Frame::new(OK).u32(self.terms.len() as u32);
        for t in &self.terms {
            let end = t.end();
            f = f
                .str(&t.id)
                .u32(t.pid)
                .u8(t.child.into())
                .u8(end.is_some().into())
                .i32(end.unwrap_or(NO_CODE))
                .u8(t.held().into())
                .u8(t.pipes.into());
        }
        f
    }

    fn handle(&mut self, i: usize, code: u8, payload: &[u8]) {
        let mut p = Cursor(payload);
        let mut fds = Vec::new();
        let refused = || Frame::new(REFUSED);
        let done = || Frame::new(OK);
        let reply = match code {
            op::HELLO => Frame::new(OK)
                .u32(std::process::id())
                .u16(super::fault("REVISION").map_or(REVISION, |r| r as u16))
                .u32(self.terms.len() as u32),
            op::SPAWN => return self.start(i, &mut p),
            op::PARK => Frame::new(self.park(i, &mut p)),
            op::LIST => self.list(),
            op::TAKE
                if super::fault("TAKE_MS").is_some_and(|ms| {
                    std::thread::sleep(Duration::from_millis(ms));
                    false
                }) =>
            {
                refused()
            }
            op::TAKE => match p.id().and_then(|id| self.term(id)).filter(|t| t.held()) {
                Some(t) => {
                    let (mask, ends) = t.ends();
                    fds = ends;
                    Frame::new(OK).u8(t.pipes.into()).u8(mask)
                }
                None => refused(),
            },
            op::SHUT => match p.id().and_then(|id| self.term(id)).filter(|t| t.pipes) {
                Some(t) => {
                    t.fds[0] = None;
                    done()
                }
                None => refused(),
            },
            op::SIGNAL => match p.id().zip(p.i32()) {
                Some((id, sig)) if sig > 0 && self.term(id).is_some() => {
                    self.signal(id, sig);
                    done()
                }
                _ => refused(),
            },
            op::FORGET => match p.id().zip(p.u8()) {
                Some((id, keep)) if self.term(id).is_some() => {
                    if keep != 0 {
                        if let Some(t) = self.term(id) {
                            t.fds = [None, None, None];
                        }
                    } else {
                        let unreaped = self.terms.iter().filter(|t| t.id == id);
                        let unreaped = unreaped.filter(|t| t.child && t.exited.is_none());
                        self.leftover.extend(unreaped.map(|t| t.pid));
                        self.terms.retain(|t| t.id != id);
                        self.reap();
                    }
                    done()
                }
                _ => refused(),
            },
            op::WAIT => match p.id().and_then(|id| self.term(id)) {
                Some(t) if t.child => match t.exited {
                    Some(code) => Frame::new(OK).i32(code).i32(t.signal),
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
                    self.conns[i].reply(Frame::new(OK), &[]);
                    self.leave();
                }
            }
            op::REPLACE => match p.os() {
                Some(program) if Path::new(&program).is_file() => {
                    // Answered first: a successful exec closes the connection.
                    self.conns[i].reply(Frame::new(OK), &[]);
                    let e = self.replace(Path::new(&program));
                    // i18n-ignore: log (hostd.log)
                    log_line!("atlas keeper: replace: {e}");
                    return;
                }
                _ => refused(),
            },
            _ => Frame::new(UNKNOWN),
        };
        self.conns[i].reply(reply, &fds);
    }

    fn term(&mut self, id: &str) -> Option<&mut Term> {
        self.terms.iter_mut().find(|t| t.id == id)
    }

    /// End every running program in pipes, with the group it leads, and forget it.
    fn end_orphans(&mut self) {
        let leftover = &mut self.leftover;
        self.terms.retain(|t| {
            let orphan = t.pipes && t.end().is_none();
            if orphan {
                atlas_core::sys::kill_tree(t.pid);
                signal_pid(t.pid, SIGKILL);
                if t.child {
                    leftover.push(t.pid);
                }
            }
            !orphan
        });
    }

    /// A clean end: the lock file says nobody died.
    fn leave(&self) -> ! {
        let _ = std::fs::remove_file(socket(&self.dir));
        let _ = self.lock.set_len(0);
        std::process::exit(0);
    }

    /// Start a program exactly as hostd itself would (a pty: the same `portable_pty` path; pipes: a session of its
    /// own, as a pipe terminal), with the environment, size and umask hostd names. On success it is the last term.
    fn spawn(&mut self, p: &mut Cursor<'_>) -> Result<(), String> {
        let mut want = Want::read(p).ok_or("bad spawn request")?;
        let id = std::mem::take(&mut want.id);
        if !self.room() {
            return Err("too many terminals".into());
        }
        // In a thread of its own: looking up the folder or the program on a dead network mount blocks for ever,
        // and every terminal must not wait with it.
        let pipes = want.pipes;
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        std::thread::Builder::new()
            .name("keeper-spawn".into())
            .spawn(move || {
                if let Some(ms) = super::fault("SPAWN_MS") {
                    std::thread::sleep(Duration::from_millis(ms));
                }
                let started = if want.pipes {
                    want.in_pipes()
                } else {
                    want.in_pty()
                };
                if let Err(std::sync::mpsc::SendError(Ok((pid, _)))) = tx.send(started) {
                    // Too late to be told: hostd started its own.
                    signal_pid(pid, SIGKILL);
                    while try_wait_pid(pid).is_none() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let (pid, fds) = rx
            .recv_timeout(SPAWN_DEADLINE)
            .map_err(|_| "the program did not start in time")??;
        self.terms.push(Term {
            id,
            pid,
            start: atlas_core::procs::start_time(pid).unwrap_or(0),
            child: true,
            exited: None,
            signal: 0,
            pipes,
            fds,
        });
        Ok(())
    }

    /// Collect every child that ended and answer whoever waits for it.
    fn reap(&mut self) {
        self.leftover.retain(|&pid| try_wait_pid(pid).is_none());
        for t in &mut self.terms {
            if !t.child || t.exited.is_some() {
                continue;
            }
            let Some(status) = try_wait_pid(t.pid) else {
                continue;
            };
            // Killed by a signal: a terminal reports code 1, as `portable_pty` does; a program in pipes no code, as
            // the standard library does. The signal goes with it.
            let code = status.unwrap_or(if t.pipes { NO_CODE } else { 1 });
            t.signal = status.err().unwrap_or(0);
            t.exited = Some(code);
            for c in &mut self.conns {
                if c.waiting.as_deref() == Some(&t.id) {
                    c.waiting = None;
                    c.reply(Frame::new(OK).i32(code).i32(t.signal), &[]);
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
                .position(|t| !t.held() && t.end().is_some())
        {
            self.terms.remove(i);
        }
        self.terms.len() < MAX_TERMS
    }
}
