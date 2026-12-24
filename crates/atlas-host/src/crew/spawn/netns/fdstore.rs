// ---- file descriptors that outlive the service ------------------------------------------------
//! systemd's file descriptor store: the provisioning service hands it one descriptor of each crewmate's namespace
//! (`FDSTORE=1`), and gets them back on its next start (a restart, an upgrade, a rollback) as extra `LISTEN_FDS`. A
//! namespace nobody holds is gone, with its veth; a crewmate whose agent is still running would lose its network.

use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixDatagram;

/// The prefix of the name each stored descriptor is given.
pub const NAME_PREFIX: &str = "netns-";

/// Hand `fd` to systemd under `name`. Needs `NOTIFY_SOCKET` (set when the unit has a file descriptor store).
pub fn store(name: &str, fd: RawFd) -> io::Result<()> {
    let path = std::env::var("NOTIFY_SOCKET").map_err(|_| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "not started by systemd with a file descriptor store",
        )
    })?;
    if !path.starts_with('/') {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "an abstract NOTIFY_SOCKET",
        ));
    }
    let sock = UnixDatagram::unbound()?;
    sock.connect(&path)?;
    let msg = format!("FDSTORE=1\nFDNAME={name}\n");
    crate::handoff::send_with_fds(sock.as_raw_fd(), msg.as_bytes(), &[fd])
}

/// Ask systemd to forget `name` (the crewmate is gone). Best effort: a store that keeps a stale descriptor only keeps an
/// empty namespace alive until the service stops.
pub fn remove(name: &str) {
    if let Ok(path) = std::env::var("NOTIFY_SOCKET")
        && path.starts_with('/')
        && let Ok(sock) = UnixDatagram::unbound()
        && sock.connect(&path).is_ok()
    {
        let _ = sock.send(format!("FDSTOREREMOVE=1\nFDNAME={name}\n").as_bytes());
    }
}

/// The stored descriptors this process was started with: `(name, fd)`, close-on-exec. Names that are not ours are left
/// alone (the listening socket is the first, fd 3).
pub fn recovered() -> Vec<(String, OwnedFd)> {
    let (Some(pid), Some(n), Some(names)) = (
        std::env::var("LISTEN_PID")
            .ok()
            .and_then(|v| v.parse::<u32>().ok()),
        std::env::var("LISTEN_FDS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok()),
        std::env::var("LISTEN_FDNAMES").ok(),
    ) else {
        return vec![];
    };
    if pid != std::process::id() {
        return vec![];
    }
    let mut out = vec![];
    for (i, name) in names.split(':').enumerate().take(n) {
        if !name.starts_with(NAME_PREFIX) {
            continue;
        }
        let fd = 3 + i as RawFd;
        // SAFETY: systemd handed these descriptors to this process (LISTEN_PID matched) and nothing else owns them.
        let owned = unsafe { OwnedFd::from_raw_fd(fd) };
        // SAFETY: plain fcntl on a descriptor we own: nothing a crewmate starts may inherit a namespace handle.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        out.push((name.to_string(), owned));
    }
    out
}
