//! A crewmate's own container daemon (#969): rootless Docker, started by the helper as the crewmate **inside its network
//! namespace** and its memory leaf, so a container is the crewmate: its published ports are on the crewmate's loopback, its
//! traffic leaves through the crewmate's veth (where the crewmate's chain judges it), its memory counts against the
//! crewmate's cap, and it can reach nothing the crewmate cannot. The `docker` group is never involved: nothing here gives a
//! crewmate the host's Docker.
//!
//! Nothing of the command comes from a request: this module builds it. Measured on the real server (the design note):
//! `--exec-opt native.cgroupdriver=cgroupfs` is needed (a system user has no systemd user slice, and the default
//! `systemd` driver fails with `open /sys/fs/cgroup/user.slice/user-N.slice/cgroup.controllers`), and the runtime must
//! never be started from `ip netns exec` (it remounts `/sys`, after which every container start fails with `invalid file
//! system type on /sys/fs/cgroup`): the child joins the namespace with `setns` and touches no mount.

use std::collections::HashMap;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::exec::{Becoming, identity_for, private_tmp, spawn_becoming};
use super::server::Config;
use super::validate::dir_in;

/// Daemons that run at once on one server: each is about 160 MB (`dockerd`, `containerd`, `rootlesskit`, `slirp4netns`), so a
/// third is refused with the reason instead of taking the server's memory.
pub const MAX_DAEMONS: usize = 2;
/// How long a daemon may take to make its socket (an image store on a slow disk, the first start).
const UP_TIMEOUT: Duration = Duration::from_secs(40);
/// How long a daemon has to end on `SIGTERM` before `SIGKILL`.
const DOWN_TIMEOUT: Duration = Duration::from_secs(10);

/// Where `dockerd-rootless.sh` is looked up, and what its children (`rootlesskit`, `newuidmap`, `iptables`) need.
const DAEMON_PATH: &str = "/usr/local/bin:/usr/bin:/usr/sbin:/bin:/sbin";
/// The daemon's script: `exec`, so the shell is the daemon; its log is the crewmate's own file (opened by the crewmate, never
/// by root through a path the crewmate controls).
const DAEMON_SCRIPT: &str =
    "exec dockerd-rootless.sh --exec-opt native.cgroupdriver=cgroupfs >\"$HOME/dockerd.log\" 2>&1";

/// `<crewmate dir>/run/docker.sock`: where the daemon listens (`XDG_RUNTIME_DIR` is `<crewmate dir>/run`, 0700, the crewmate's).
pub fn socket_in(dir: &str) -> String {
    format!("{dir}/run/docker.sock")
}

/// Whether the daemon of `user` is running now.
fn alive(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

/// Start `user`'s daemon if it is not up. Answers when its socket exists, or with why it did not come up.
pub fn up(cfg: &Config, daemons: &Mutex<HashMap<String, Child>>, user: &str) -> io::Result<()> {
    let dir = dir_in(&cfg.cm_root, user)
        .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
    let socket = socket_in(&dir);
    {
        let mut d = daemons.lock();
        if let Some(c) = d.get_mut(user)
            && alive(c)
            && is_socket(&socket)
        {
            return Ok(());
        }
        d.retain(|_, c| alive(c));
        if d.contains_key(user) {
            // Alive but no socket yet: another request is waiting for it; fall through to wait.
        } else if d.len() >= MAX_DAEMONS {
            return Err(io::Error::other(format!(
                "{MAX_DAEMONS} container daemons already run on this server (each takes about 160 MB): \
                 containers are available to this crewmate when one of them is idle and stopped"
            )));
        } else {
            let child = start(cfg, user, &dir)?;
            d.insert(user.to_string(), child);
        }
    }
    let end = Instant::now() + UP_TIMEOUT;
    loop {
        if is_socket(&socket) {
            return Ok(());
        }
        {
            let mut d = daemons.lock();
            let gone = match d.get_mut(user) {
                Some(c) => !alive(c),
                None => true,
            };
            if gone {
                d.remove(user);
                return Err(io::Error::other(
                    "the container daemon ended before it was ready: see dockerd.log in the crewmate's home \
                     (is `docker-ce-rootless-extras` installed and `uidmap` set up? `atlas crew install --containers`)",
                ));
            }
        }
        if Instant::now() >= end {
            down(daemons, user);
            return Err(io::Error::other(format!(
                "the container daemon made no socket in {} s: see dockerd.log in the crewmate's home",
                UP_TIMEOUT.as_secs()
            )));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn start(cfg: &Config, user: &str, dir: &str) -> io::Result<Child> {
    let ids = (cfg.resolve)(user)?;
    // Always in the crewmate's namespace: without it the daemon's published ports would be on the host's loopback and its
    // containers' traffic would not meet the crewmate's chain. A server not in namespace mode has no containers.
    let ns = (cfg.netns)(user)?.ok_or_else(|| {
        io::Error::other(
            "this server does not run crewmates in network namespaces, and containers need one \
             (`atlas crew install` turns it on when the server can)",
        )
    })?;
    // The range its containers map, given now and to this crewmate only.
    super::provision::ProvClient::at(super::layout::provision_socket_path()).subids(user)?;
    #[cfg(target_os = "linux")]
    let leaf = cfg.memory.leaf(user)?;
    #[cfg(target_os = "linux")]
    let procs = leaf.as_ref().map(|l| l.procs_fd());
    #[cfg(not(target_os = "linux"))]
    let procs = None;
    let home = format!("{dir}/home");
    let run = format!("{dir}/run");
    let mut cmd = Command::new("/bin/sh");
    cmd.arg0("sh")
        .args(["-c", DAEMON_SCRIPT])
        .env_clear()
        .env("PATH", DAEMON_PATH)
        .env("HOME", &home)
        .env("USER", user)
        .env("LOGNAME", user)
        .env("XDG_RUNTIME_DIR", &run)
        // The daemon's own network inside the namespace: slirp4netns, with the host's loopback (the crewmate's own
        // namespace here) unreachable from the containers, and ports published by rootlesskit's builtin driver.
        .env("DOCKERD_ROOTLESS_ROOTLESSKIT_NET", "slirp4netns")
        .env("DOCKERD_ROOTLESS_ROOTLESSKIT_PORT_DRIVER", "builtin")
        .env("DOCKERD_ROOTLESS_ROOTLESSKIT_DISABLE_HOST_LOOPBACK", "true")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(tmp) = private_tmp(&home, ids) {
        cmd.env("TMPDIR", tmp);
    }
    spawn_becoming(
        &mut cmd,
        Becoming {
            identity: identity_for(ids)?,
            netns: Some(ns.as_raw_fd()),
            daemon: true,
            leaf: procs,
            tty: false,
            cwd: &home,
            max_file: None,
        },
    )
}

fn is_socket(path: &str) -> bool {
    // `symlink_metadata`: a link the crewmate planted where the socket belongs is not a socket.
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket())
}

/// End `user`'s daemon: `SIGTERM` to its process group (it is its own session), `SIGKILL` after [`DOWN_TIMEOUT`]. Its
/// containers live in its PID namespace and end with it. Nothing to do when there is none.
pub fn down(daemons: &Mutex<HashMap<String, Child>>, user: &str) {
    let Some(mut child) = daemons.lock().remove(user) else {
        return;
    };
    let pgid = child.id() as libc::pid_t;
    // SAFETY: signalling the process group of a child this process started and has not yet waited for, so the pid is its.
    unsafe { libc::kill(-pgid, libc::SIGTERM) };
    let end = Instant::now() + DOWN_TIMEOUT;
    while Instant::now() < end {
        if !alive(&mut child) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // SAFETY: as above.
    unsafe { libc::kill(-pgid, libc::SIGKILL) };
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_socket_is_in_the_crewmates_private_run_directory() {
        assert_eq!(
            socket_in("/var/lib/atlas-cm/3f2a9c1e5b7d"),
            "/var/lib/atlas-cm/3f2a9c1e5b7d/run/docker.sock"
        );
    }

    #[test]
    fn a_link_where_the_socket_belongs_is_not_a_socket() {
        let t = tempfile::tempdir().unwrap();
        let real = t.path().join("real.sock");
        let _l = std::os::unix::net::UnixListener::bind(&real).unwrap();
        assert!(is_socket(real.to_str().unwrap()));
        let link = t.path().join("docker.sock");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(
            !is_socket(link.to_str().unwrap()),
            "a planted link is not the daemon"
        );
        assert!(!is_socket(t.path().join("none").to_str().unwrap()));
    }

    // A server that does not run crewmates in namespaces has no containers, and says why instead of starting a daemon on the
    // host's loopback. (The test config's `netns` answers `None`.)
    #[test]
    fn without_namespaces_there_are_no_containers_and_nothing_is_started() {
        let r = super::super::testing::rig();
        let d = Mutex::new(HashMap::new());
        let e = up(r.server.config(), &d, "atlas-cm-3f2a9c1e5b7d").unwrap_err();
        assert!(e.to_string().contains("network namespaces"), "{e}");
        assert!(d.lock().is_empty());
        // Down for a crewmate with no daemon is a no-op.
        down(&d, "atlas-cm-3f2a9c1e5b7d");
    }

    #[test]
    fn a_user_that_is_not_a_crewmate_is_refused_before_anything_runs() {
        let r = super::super::testing::rig();
        let d = Mutex::new(HashMap::new());
        assert!(up(r.server.config(), &d, "root").is_err());
        assert!(
            super::super::validate::check(
                &super::super::protocol::Request::ContainersUp {
                    user: "root".into()
                },
                10
            )
            .is_err()
        );
    }
}
