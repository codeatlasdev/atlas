//! The Unix-only half of `sys`: who this process is, signals to a process group, the umask and who is on the other
//! end of a Unix socket. The unix-only crew modules (`atlas-host`'s `crew`) need these; the callers that also build on
//! Windows go through `sys::kill_tree`, which means the same thing there.

use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

pub const SIGKILL: i32 = libc::SIGKILL;
pub const SIGTERM: i32 = libc::SIGTERM;
pub const SIGSTOP: i32 = libc::SIGSTOP;

/// The effective user id (root is 0).
pub fn euid() -> u32 {
    // SAFETY: plain getter, cannot fail.
    unsafe { libc::geteuid() }
}

/// The effective group id.
pub fn egid() -> u32 {
    // SAFETY: plain getter, cannot fail.
    unsafe { libc::getegid() }
}

/// The real user id (differs from [`euid`] only in a set-uid process).
pub fn uid() -> u32 {
    // SAFETY: plain getter, cannot fail.
    unsafe { libc::getuid() }
}

/// How often a group is killed again before it is left alone: one that takes 20 ms to die is not being started.
const MOST_KILLS: usize = 40;

/// Send `sig` to the process group that `leader` leads (`kill(-leader)`): the process and everything it started
/// that did not leave the group. The caller started `leader` with its own group (`process_group(0)` or `setsid`).
/// `leader` 0 and 1 are refused: `kill(-0)` is our own group and `kill(-1)` every process we may signal. So is a
/// number that is not a `pid_t`. Otherwise the OS's answer (`ESRCH` when the group is gone).
///
/// macOS signals the members one by one, so a program being started meanwhile is missed: `SIGKILL` is sent again until
/// nobody is left to take it (Linux holds the group still while it signals it).
pub fn kill_group(leader: u32, sig: i32) -> io::Result<()> {
    if !(2..=i32::MAX as u32).contains(&leader) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{leader} is not a process group leader"),
        ));
    }
    // SAFETY: kill(2) with an exact negative pid has no memory preconditions.
    let send = || unsafe { libc::kill(-(leader as libc::pid_t), sig) } == 0;
    if !send() {
        return Err(io::Error::last_os_error());
    }
    if cfg!(target_os = "macos") && sig == SIGKILL {
        for _ in 0..MOST_KILLS {
            std::thread::sleep(std::time::Duration::from_micros(500));
            if !send() {
                break;
            }
        }
    }
    Ok(())
}

/// End `root` and everything in the group it leads, now. Nothing to report: a group that is already gone is the goal.
pub fn kill_tree(root: u32) {
    let _ = kill_group(root, SIGKILL);
}

/// `recvmsg(2)` for a message that may carry descriptors: on Linux they arrive close-on-exec, so no child forked in between
/// inherits one. macOS has no such flag: the caller sets it on each.
///
/// # Safety
/// `msg` must describe live buffers.
pub unsafe fn recvmsg_cloexec(sock: std::os::fd::RawFd, msg: &mut libc::msghdr) -> isize {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let flags = libc::MSG_CMSG_CLOEXEC;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let flags = 0;
    // SAFETY: the caller's.
    unsafe { libc::recvmsg(sock, msg, flags) }
}

/// Set the file creation mask and return the previous one. Async-signal-safe: usable in a `pre_exec` hook.
pub fn set_umask(mask: u32) -> u32 {
    // SAFETY: umask(2) cannot fail.
    unsafe { libc::umask(mask as libc::mode_t) as u32 }
}

/// The kernel's account of the process on the other end of a connected Unix socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PeerCred {
    pub uid: u32,
    pub gid: u32,
    /// 0 where the OS does not say (macOS's `getpeereid`).
    pub pid: u32,
}

/// Read the peer credentials of a connected Unix socket (`SO_PEERCRED` on Linux, `getpeereid` elsewhere).
#[cfg(target_os = "linux")]
pub fn peer_cred(sock: &UnixStream) -> io::Result<PeerCred> {
    let mut c = libc::ucred {
        pid: 0,
        uid: 0,
        gid: 0,
    };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `c` and `len` are live and sized for SO_PEERCRED's `ucred`.
    let rc = unsafe {
        libc::getsockopt(
            sock.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut c as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(PeerCred {
        uid: c.uid,
        gid: c.gid,
        pid: c.pid as u32,
    })
}

/// Read the peer credentials of a connected Unix socket (`getpeereid`; macOS has no peer pid here).
#[cfg(not(target_os = "linux"))]
pub fn peer_cred(sock: &UnixStream) -> io::Result<PeerCred> {
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: both out-pointers are live.
    if unsafe { libc::getpeereid(sock.as_raw_fd(), &mut uid, &mut gid) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(PeerCred { uid, gid, pid: 0 })
}

/// Signals a process that holds terminals sends and names (hostd's keeper).
pub use libc::SIGHUP;

/// Send `sig` to the process `pid` (never a group).
pub fn signal_pid(pid: u32, sig: i32) -> bool {
    // SAFETY: plain kill(2) on a positive pid.
    pid > 1 && unsafe { libc::kill(pid as libc::pid_t, sig) } == 0
}

/// Set or clear close-on-exec on a descriptor this process owns.
pub fn set_cloexec(fd: std::os::fd::RawFd, on: bool) {
    // SAFETY: F_SETFD only changes a flag of the descriptor.
    unsafe { libc::fcntl(fd, libc::F_SETFD, if on { libc::FD_CLOEXEC } else { 0 }) };
}

/// How the child `pid` ended: its exit code, or the signal that ended it. `None` while it runs or when it is not a
/// child of this process.
pub fn try_wait_pid(pid: u32) -> Option<Result<i32, i32>> {
    let mut status = 0;
    // SAFETY: waitpid on one child, with a valid status pointer.
    let got = unsafe { libc::waitpid(pid as libc::pid_t, &mut status, libc::WNOHANG) };
    (got == pid as libc::pid_t).then(|| {
        if libc::WIFEXITED(status) {
            Ok(libc::WEXITSTATUS(status))
        } else {
            Err(libc::WTERMSIG(status))
        }
    })
}

/// Sleep until one of `fds` can be read (or its peer closed), or for `timeout_ms` (-1: no limit); `ready[i]` says
/// which. An interrupted wait reports nothing ready.
pub fn wait_readable(
    fds: &[std::os::fd::RawFd],
    timeout_ms: i32,
    ready: &mut Vec<bool>,
) -> io::Result<()> {
    let mut polled: Vec<libc::pollfd> = fds
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    // SAFETY: `polled` holds `len` valid pollfds.
    let n = unsafe {
        libc::poll(
            polled.as_mut_ptr(),
            polled.len() as libc::nfds_t,
            timeout_ms,
        )
    };
    ready.clear();
    if n < 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
    ready.extend(polled.iter().map(|p| n > 0 && p.revents != 0));
    Ok(())
}

/// Sleep until `fd` takes more, or `wake` can be read: `[writable, woken]`. A broken or hung-up `fd` counts as
/// writable: the write says what is wrong.
pub fn wait_to_write(fd: std::os::fd::RawFd, wake: std::os::fd::RawFd) -> io::Result<[bool; 2]> {
    let mut polled = [(fd, libc::POLLOUT), (wake, libc::POLLIN)].map(|(fd, events)| libc::pollfd {
        fd,
        events,
        revents: 0,
    });
    // SAFETY: two valid pollfds.
    let n = unsafe { libc::poll(polled.as_mut_ptr(), 2, -1) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(polled.map(|p| p.revents != 0))
}

/// One `write` that does not wait, `WouldBlock` when nothing goes. `O_NONBLOCK` is taken back after it: the flag is
/// of the open file, which a pty master shares with its reader, the keeper and whichever hostd takes it over.
pub fn write_nowait(fd: std::os::fd::RawFd, bytes: &[u8]) -> io::Result<usize> {
    // SAFETY: fcntl on a descriptor number; a bad one is an error.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: as above.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `bytes` is valid for its length.
    let n = unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) };
    let wrote = usize::try_from(n).map_err(|_| io::Error::last_os_error());
    // SAFETY: as above.
    unsafe { libc::fcntl(fd, libc::F_SETFL, flags) };
    wrote
}

/// Room for `bytes` that the peer of this socket has not read yet.
pub fn set_send_buffer(fd: std::os::fd::RawFd, bytes: i32) {
    // SAFETY: an int option with its own size.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_SNDBUF,
            (&raw const bytes).cast(),
            std::mem::size_of::<i32>() as libc::socklen_t,
        );
    }
}

/// The soft limit of open files up to 10240 (what hostd's service sets), within the hard one. A process started
/// outside a service gets 256 on macOS, too few for some forty terminals.
pub fn raise_file_limit() {
    const WANT: libc::rlim_t = 10240;
    let mut l = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit and setrlimit on a live struct.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 && l.rlim_cur < WANT {
            l.rlim_cur = WANT.min(l.rlim_max);
            libc::setrlimit(libc::RLIMIT_NOFILE, &l);
        }
    }
}

/// [`wait_readable`] for two descriptors, without allocating: a terminal reader calls it before every read.
pub fn wait_either(
    a: std::os::fd::RawFd,
    b: std::os::fd::RawFd,
    timeout_ms: i32,
) -> io::Result<[bool; 2]> {
    let mut polled = [a, b].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // SAFETY: two valid pollfds.
    let n = unsafe { libc::poll(polled.as_mut_ptr(), 2, timeout_ms) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(polled.map(|p| p.revents != 0))
}

/// A socket that gets a byte whenever a child of this process ends. `SIGHUP`, `SIGINT` and `SIGPIPE` do nothing
/// from here on (a handler, not ignored, so that programs started later get their default back): for a process that must outlive its terminal and its clients. Once per process.
pub fn child_events() -> io::Result<UnixStream> {
    use std::os::fd::IntoRawFd;
    use std::sync::atomic::{AtomicI32, Ordering};
    static PIPE: AtomicI32 = AtomicI32::new(-1);
    extern "C" fn on_child(_: libc::c_int) {
        // SAFETY: write(2) is async-signal-safe; the fd stays open for the life of the process.
        unsafe {
            libc::write(PIPE.load(Ordering::Relaxed), [1u8].as_ptr().cast(), 1);
        }
    }
    let (read, write) = UnixStream::pair()?;
    read.set_nonblocking(true)?;
    write.set_nonblocking(true)?;
    PIPE.store(write.into_raw_fd(), Ordering::Relaxed);
    extern "C" fn nothing(_: libc::c_int) {}
    // SAFETY: zeroed sigactions with plain handlers.
    unsafe {
        let mut a: libc::sigaction = std::mem::zeroed();
        a.sa_sigaction = on_child as *const () as usize;
        a.sa_flags = libc::SA_RESTART | libc::SA_NOCLDSTOP;
        if libc::sigaction(libc::SIGCHLD, &a, std::ptr::null_mut()) != 0 {
            return Err(io::Error::last_os_error());
        }
        a.sa_sigaction = nothing as *const () as usize;
        for s in [libc::SIGHUP, libc::SIGINT, libc::SIGPIPE] {
            libc::sigaction(s, &a, std::ptr::null_mut());
        }
    }
    Ok(read)
}

/// A write to a closed pipe or socket is an error from here on, never the end of the process.
pub fn ignore_sigpipe() {
    // SAFETY: ignoring a signal has no preconditions.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
}

/// The peer closed its side and nothing is left to read.
pub fn peer_closed(sock: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut b = 0u8;
    // SAFETY: a one-byte peek into a live buffer.
    let n = unsafe {
        libc::recv(
            sock.as_raw_fd(),
            (&raw mut b).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        )
    };
    n == 0
}

/// The columns and rows of the terminal behind `fd`; `None` when it has none.
pub fn pty_size(fd: std::os::fd::RawFd) -> Option<(u16, u16)> {
    let mut ws = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: TIOCGWINSZ writes into a live winsize.
    let ok = unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, &mut ws) } == 0;
    (ok && ws.ws_col > 0).then_some((ws.ws_col, ws.ws_row))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixStream;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    fn id(flag: &str) -> u32 {
        let out = Command::new("id").arg(flag).output().unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    // Contract the crew helper relies on to decide "am I root" and "who am I": the numbers are the kernel's, the
    // same ones `id` reports for a child of ours.
    #[test]
    fn the_ids_are_the_ones_id_reports_for_this_user() {
        assert_eq!(euid(), id("-u"));
        assert_eq!(egid(), id("-g"));
        assert_eq!(uid(), id("-ru"));
    }

    #[test]
    fn a_group_signal_reaches_what_the_leader_started() {
        // `sleep` holds the stdout pipe; when the group is killed every holder is gone and the read ends.
        let mut leader = Command::new("sh")
            .args(["-c", "sleep 300 & wait"])
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = leader.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = tx.send(out.read_to_string(&mut s).is_ok());
        });
        // Give the shell time to start `sleep`: the group exists from the spawn, so this only orders the story.
        std::thread::sleep(std::time::Duration::from_millis(100));
        kill_group(leader.id(), SIGKILL).unwrap();
        leader.wait().unwrap();
        assert_eq!(
            rx.recv_timeout(crate::scaling::HANG),
            Ok(true),
            "the grandchild outlived its group"
        );
    }

    // `kill(-0)` is our own group and `kill(-1)` is every process we may signal: a pid that reaches either is a
    // bug in the caller that must never become a mass kill.
    #[test]
    fn a_group_signal_never_addresses_our_own_group_or_every_process() {
        for pid in [0, 1, u32::MAX, i32::MAX as u32 + 1] {
            let e = kill_group(pid, SIGKILL).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{pid}");
        }
    }

    #[test]
    fn a_group_that_is_gone_reports_the_os_error() {
        let mut gone = Command::new("true").process_group(0).spawn().unwrap();
        let pid = gone.id();
        gone.wait().unwrap();
        let e = kill_group(pid, SIGKILL).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ESRCH));
    }

    #[test]
    fn kill_tree_ends_the_whole_group_and_says_nothing_about_a_group_that_is_gone() {
        let mut leader = Command::new("sleep")
            .arg("300")
            .process_group(0)
            .spawn()
            .unwrap();
        kill_tree(leader.id());
        let st = leader.wait().unwrap();
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&st),
            Some(SIGKILL)
        );
        // Already reaped: nothing to do, nothing to panic about.
        kill_tree(leader.id());
    }

    // CI run 52456461176 (macOS): the `sleep` an engine was starting when its group was killed went on running.
    #[test]
    fn a_program_started_while_its_group_is_killed_does_not_get_away() {
        let mut left = 0;
        for round in 0..40 {
            let mut leader = Command::new("sh")
                .args(["-c", "while :; do sleep 30 & done"])
                .process_group(0)
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap();
            let pid = leader.id();
            std::thread::sleep(std::time::Duration::from_millis(5 + round % 7));
            kill_tree(pid);
            leader.wait().unwrap();
            // The dead ones count as members until their new parent has collected them; one that got away sleeps for 30 s.
            let gone = (0..200).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(10));
                kill_group(pid, 0).is_err()
            });
            if !gone {
                left += 1;
                for _ in 0..50 {
                    let _ = kill_group(pid, SIGKILL);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
        assert_eq!(left, 0, "rounds of 40 with a survivor");
    }

    #[test]
    fn the_umask_applies_in_the_child_and_the_call_returns_the_previous_mask() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "umask"]);
        // SAFETY: only `umask(2)`, which is async-signal-safe, runs between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                set_umask(0o077);
                if set_umask(0o027) != 0o077 {
                    return Err(io::Error::other(
                        "set_umask did not return the previous mask",
                    ));
                }
                Ok(())
            });
        }
        let out = cmd.output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0027");
    }

    #[test]
    fn the_kernel_names_our_own_ids_for_the_other_end_of_a_socketpair() {
        let (a, _b) = UnixStream::pair().unwrap();
        let p = peer_cred(&a).unwrap();
        assert_eq!((p.uid, p.gid), (euid(), egid()));
        // Linux reports the peer's pid; macOS's `getpeereid` has none.
        #[cfg(target_os = "linux")]
        assert_eq!(p.pid, std::process::id());
        #[cfg(not(target_os = "linux"))]
        assert_eq!(p.pid, 0);
    }
}
