//! The containers helper (`atlas crew-spawn --containers`, #1003): the crewmates' own container daemons (#969), rootless
//! Docker started as the crewmate **inside its network namespace** and in its memory leaf, so a container is the crewmate: its
//! published ports are on the crewmate's loopback, its traffic leaves through the crewmate's veth (where the crewmate's chain
//! judges it), its memory counts against the crewmate's cap, and it can reach nothing the crewmate cannot. The `docker` group is
//! never involved: nothing here gives a crewmate the host's Docker.
//!
//! It is a unit of its own, `atlas-crew-containers.service`, and never part of the spawn helper: a rootless daemon needs
//! what the helper's hardening forbids (`RestrictSUIDSGID=` makes the setuid-root `newuidmap` fail, `ProtectKernelTunables=`
//! and `ProtectControlGroups=` break the user namespace's `/proc` and cgroups, and the daemon's tree has no `no_new_privs`),
//! and the helper's hardening is the point of the helper. So this process serves two requests only (`ContainersUp`,
//! `ContainersDown`) plus the limits that put the crewmate's caps on its leaf here too, and the spawn helper refuses both.
//!
//! Nothing of the command comes from a request: this module builds it. Measured on a real server: `--exec-opt
//! native.cgroupdriver=cgroupfs` is needed (a system user has no systemd user slice, and the default `systemd` driver fails
//! with `open /sys/fs/cgroup/user.slice/user-N.slice/cgroup.controllers`), and the runtime must never be started from `ip netns
//! exec` (it remounts `/sys`, after which every container start fails with `invalid file system type on /sys/fs/cgroup`): the
//! child joins the namespace with `setns` and touches no mount.

use std::collections::HashMap;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::exec::{Becoming, identity_for, private_tmp, spawn_becoming};
use super::layout::{CAP_CONTAINERS, CONTAINERS_GROUP};
use super::peer;
use super::protocol::{Request, Response};
use super::server::{Config, Server, kill_uid_range};
use super::validate::{self, dir_in};
use super::wire;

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

/// What the helper does outside itself, so a test runs the real helper without a provisioning service or a `rootlesskit` group.
pub struct Seams {
    /// Give the user its subuid/subgid range (`ProvRequest::Subids`).
    pub subids: fn(&str) -> io::Result<()>,
    /// The gid of the group `rootlesskit` is restricted to.
    pub group: fn() -> io::Result<u32>,
}

impl Seams {
    pub fn production() -> Self {
        Self {
            subids: |user| {
                super::provision::ProvClient::at(super::layout::provision_socket_path())
                    .subids(user)
            },
            group: || super::exec::group_gid(CONTAINERS_GROUP),
        }
    }
}

/// The containers helper: the daemons it started, and the memory side of the spawn helper's server (the leaves of the
/// crewmates in this unit's tree, and the caps hostd writes to them).
pub struct Containers {
    server: Arc<Server>,
    seams: Seams,
    daemons: Mutex<HashMap<String, Child>>,
}

impl Containers {
    pub fn new(cfg: Config, seams: Seams) -> Arc<Self> {
        Arc::new(Self {
            server: Server::new(cfg),
            seams,
            daemons: Mutex::new(HashMap::new()),
        })
    }

    fn cfg(&self) -> &Config {
        self.server.config()
    }

    /// Serve `listener` until it fails: one thread per connection, the crew user (and root) only.
    pub fn serve(self: &Arc<Self>, listener: UnixListener) -> io::Result<()> {
        for conn in listener.incoming() {
            let conn = conn?;
            let me = self.clone();
            std::thread::Builder::new()
                .name("crew-containers-conn".into())
                .spawn(move || {
                    if let Err(e) = me.connection(conn) {
                        // i18n-ignore: log
                        eprintln!("atlas crew-spawn --containers: connection ended: {e}");
                    }
                })?;
        }
        Ok(())
    }

    fn connection(&self, conn: UnixStream) -> io::Result<()> {
        let who = atlas_core::sys::peer_cred(&conn)?;
        if !peer::allowed(who, self.cfg().crew_uid) {
            // Not even an error reply: a stranger gets a closed socket.
            return Ok(());
        }
        while let Some(frame) = wire::recv::<Request>(&conn)? {
            let resp = self.handle(who, frame.len, frame.msg);
            wire::send(&conn, &resp, &[])?;
        }
        Ok(())
    }

    /// One request. Only the ones below are served here; anything else is the spawn helper's and is refused by name.
    pub fn handle(&self, who: peer::Peer, len: usize, req: Request) -> Response {
        if let Err(r) = validate::check_in(&self.cfg().cm_root, &self.cfg().capture_dir, &req, len)
        {
            return Response::Error {
                reason: r.to_string(),
            };
        }
        match req {
            Request::ContainersUp { user } => match self.up(&user) {
                Ok(()) => Response::Done,
                Err(e) => Response::Error {
                    reason: format!("containers: {e}"),
                },
            },
            Request::ContainersDown { user } => match self.down(&user) {
                Ok(()) => Response::Done,
                Err(e) => Response::Error {
                    reason: format!("containers: {e}"),
                },
            },
            // The caps hostd writes to the spawn helper's leaves, written here too: the daemon tree of a crewmate counts against
            // the same limits.
            Request::SetMemoryCap { .. }
            | Request::SetUserMemoryCap { .. }
            | Request::SetUserLimits { .. }
            | Request::Controllers
            | Request::MemoryCap
            | Request::LeafStats { .. } => self.server.handle(who, len, req).0,
            Request::Version => Response::Version {
                version: env!("CARGO_PKG_VERSION").to_string(),
                caps: vec![CAP_CONTAINERS.to_string()],
                warnings: vec![],
            },
            other => Response::Error {
                reason: format!(
                    "the containers helper serves container daemons only, not {}",
                    op_name(&other)
                ),
            },
        }
    }

    /// Start `user`'s daemon if it is not up. Answers when its socket exists, or with why it did not come up.
    fn up(&self, user: &str) -> io::Result<()> {
        let dir = dir_in(&self.cfg().cm_root, user)
            .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
        let socket = socket_in(&dir);
        #[cfg(target_os = "linux")]
        if matches!(&*self.cfg().memory, super::server::Memory::Off(_)) {
            return Err(io::Error::other(format!(
                "this unit has no cgroup tree of its own ({}): a daemon would run with no memory cap",
                self.cfg().memory.status().reason.unwrap_or_default()
            )));
        }
        {
            let mut d = self.daemons.lock();
            if let Some(c) = d.get_mut(user)
                && alive(c)
                && answers(&socket)
            {
                return Ok(());
            }
            d.retain(|_, c| alive(c));
            if d.contains_key(user) {
                // Alive but no socket yet: another request is waiting for it; fall through to wait.
            } else if answers(&socket) {
                // A daemon of this crewmate that outlived a restart of this helper (`KillMode=process`): it is the daemon.
                return Ok(());
            } else if d.len() >= MAX_DAEMONS {
                return Err(io::Error::other(format!(
                    "{MAX_DAEMONS} container daemons already run on this server (each takes about 160 MB): \
                     containers are available to this crewmate when one of them is idle and stopped"
                )));
            } else {
                (self.seams.subids)(user)?;
                let child = self.start(user, &dir)?;
                d.insert(user.to_string(), child);
            }
        }
        let end = Instant::now() + UP_TIMEOUT;
        loop {
            // Not the file alone: a daemon the kernel ended (a memory cap's group kill) leaves its socket behind.
            if answers(&socket) {
                return Ok(());
            }
            {
                let mut d = self.daemons.lock();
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
                let _ = self.down(user);
                return Err(io::Error::other(format!(
                    "the container daemon made no socket in {} s: see dockerd.log in the crewmate's home",
                    UP_TIMEOUT.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn start(&self, user: &str, dir: &str) -> io::Result<Child> {
        let cfg = self.cfg();
        let ids = (cfg.resolve)(user)?;
        // Always in the crewmate's namespace: without it the daemon's published ports would be on the host's loopback and its
        // containers' traffic would not meet the crewmate's chain. A server not in namespace mode has no containers.
        let ns = (cfg.netns)(user)?.ok_or_else(|| {
            io::Error::other(
                "this server does not run crewmates in network namespaces, and containers need one \
                 (`atlas crew install` turns it on when the server can)",
            )
        })?;
        let group = (self.seams.group)()?;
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
                daemon: Some(group),
                leaf: procs,
                tty: false,
                cwd: &home,
                max_file: None,
            },
        )
    }

    /// End `user`'s daemon: `SIGTERM` to its process group (it is its own session), `SIGKILL` after [`DOWN_TIMEOUT`], then
    /// everything left in the crewmate's leaf here and every process of its subuid range (a container's processes run as ids of
    /// the range, not as the crewmate, and may have left the leaf). Nothing to do for a crewmate with none.
    fn down(&self, user: &str) -> io::Result<()> {
        if let Some(mut child) = self.daemons.lock().remove(user) {
            let pgid = child.id() as libc::pid_t;
            // SAFETY: signalling the process group of a child this process started and has not yet waited for, so the pid is its.
            unsafe { libc::kill(-pgid, libc::SIGTERM) };
            let end = Instant::now() + DOWN_TIMEOUT;
            while Instant::now() < end && alive(&mut child) {
                std::thread::sleep(Duration::from_millis(100));
            }
            // SAFETY: as above.
            unsafe { libc::kill(-pgid, libc::SIGKILL) };
            let _ = child.wait();
        }
        self.cfg().memory.kill_leaf(user)?;
        if let Some((start, count)) =
            super::netns::NetState::load(std::path::Path::new(super::netns::NET_STATE_FILE))
                .ok()
                .and_then(|n| n.subids_of(user))
        {
            kill_uid_range(start, count)?;
        }
        Ok(())
    }
}

/// The request's name, for the refusal.
fn op_name(r: &Request) -> &'static str {
    match r {
        Request::Spawn(_) => "spawn",
        Request::Git(_) => "git",
        Request::ReadFile(_) => "read_file",
        Request::Reap { .. } => "reap",
        _ => "that request",
    }
}

/// Whether the daemon of this process is running now.
fn alive(child: &mut Child) -> bool {
    matches!(child.try_wait(), Ok(None))
}

fn is_socket(path: &str) -> bool {
    // `symlink_metadata`: a link the crewmate planted where the socket belongs is not a socket.
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_socket())
}

/// A daemon listens on `path` now: the socket file of one that was killed is still there, and nobody answers on it.
fn answers(path: &str) -> bool {
    is_socket(path) && UnixStream::connect(path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::super::protocol::Request;
    use super::super::server::Memory;
    use super::*;

    fn rig(memory: Memory) -> Arc<Containers> {
        rig_with(memory, |_| {
            panic!("no range must be asked for before the refusal")
        })
    }

    fn rig_with(memory: Memory, subids: fn(&str) -> io::Result<()>) -> Arc<Containers> {
        let dir = tempfile::tempdir().unwrap().keep();
        Containers::new(
            Config {
                crew_uid: atlas_core::sys::euid(),
                cm_root: dir.to_string_lossy().into(),
                capture_dir: "/nonexistent/capture".into(),
                rustup_home: "/nonexistent/rustup".into(),
                engines: vec![],
                resolve: |_| {
                    Ok(super::super::exec::Ids {
                        uid: atlas_core::sys::euid(),
                        gid: atlas_core::sys::egid(),
                    })
                },
                memory: Arc::new(memory),
                egress: || Ok(()),
                netns: |_| Ok(None),
                sessions_file: None,
            },
            Seams {
                subids,
                group: || Ok(0),
            },
        )
    }

    const USER: &str = "atlas-cm-3f2a9c1e5b7d";

    fn who() -> peer::Peer {
        atlas_core::sys::PeerCred {
            uid: atlas_core::sys::euid(),
            gid: 0,
            pid: 1,
        }
    }

    fn error_of(r: Response) -> String {
        match r {
            Response::Error { reason } => reason,
            other => panic!("{other:?}"),
        }
    }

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
        let _l = UnixListener::bind(&real).unwrap();
        assert!(is_socket(real.to_str().unwrap()));
        let link = t.path().join("docker.sock");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(
            !is_socket(link.to_str().unwrap()),
            "a planted link is not the daemon"
        );
        assert!(!is_socket(t.path().join("none").to_str().unwrap()));
    }

    // A daemon that was killed (the kernel's group kill at the memory cap) leaves its socket file behind: that is no daemon, and
    // the next start waits for one that answers, not for the file.
    #[test]
    fn a_socket_nobody_listens_on_is_not_a_daemon() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("docker.sock");
        let l = UnixListener::bind(&path).unwrap();
        assert!(answers(path.to_str().unwrap()));
        drop(l);
        assert!(is_socket(path.to_str().unwrap()), "the file stays");
        assert!(!answers(path.to_str().unwrap()), "and nobody answers");
    }

    // The containers helper is not a second spawn helper: it runs nobody's agent, git or file read, whoever asks.
    #[test]
    fn this_unit_serves_container_daemons_and_refuses_what_only_the_spawn_helper_does() {
        let c = rig(Memory::Off("test".into()));
        for req in [
            Request::Reap { user: USER.into() },
            Request::Git(super::super::protocol::GitReq {
                user: USER.into(),
                cwd: format!("{}/3f2a9c1e5b7d/work", c.cfg().cm_root),
                args: vec!["status".into()],
                token: None,
                timeout_secs: 5,
            }),
            Request::PeerTask {
                user: USER.into(),
                peer: "127.0.0.1:1".parse().unwrap(),
                local: "127.0.0.1:2".parse().unwrap(),
            },
        ] {
            let e = error_of(c.handle(who(), 10, req));
            assert!(e.contains("serves container daemons only"), "{e}");
        }
    }

    // And the other way round: the spawn helper never builds a daemon (its hardening is the reason this unit exists).
    #[test]
    fn the_version_names_the_containers_capability() {
        let c = rig(Memory::Off("test".into()));
        match c.handle(who(), 10, Request::Version) {
            Response::Version { caps, .. } => assert_eq!(caps, [CAP_CONTAINERS]),
            other => panic!("{other:?}"),
        }
    }

    // A tree with no cgroup of its own would start a daemon that no memory cap covers: refused with the reason, nothing started.
    #[cfg(target_os = "linux")]
    #[test]
    fn without_its_own_cgroup_tree_no_daemon_starts() {
        let c = rig(Memory::Off("the memory controller is not delegated".into()));
        let e = error_of(c.handle(who(), 10, Request::ContainersUp { user: USER.into() }));
        assert!(
            e.contains("no cgroup tree of its own") && e.contains("not delegated"),
            "{e}"
        );
        assert!(c.daemons.lock().is_empty());
    }

    // A server that does not run crewmates in namespaces has no containers, and says why instead of starting a daemon on the
    // host's loopback.
    #[test]
    fn without_namespaces_there_are_no_containers_and_nothing_is_started() {
        let c = rig_with(Memory::Verdict(1 << 30), |_| Ok(()));
        let e = error_of(c.handle(who(), 10, Request::ContainersUp { user: USER.into() }));
        assert!(e.contains("network namespaces"), "{e}");
        assert!(c.daemons.lock().is_empty());
        // Down for a crewmate with no daemon is a no-op.
        assert!(matches!(
            c.handle(who(), 10, Request::ContainersDown { user: USER.into() }),
            Response::Done
        ));
    }

    #[test]
    fn a_user_that_is_not_a_crewmate_is_refused_before_anything_runs() {
        let c = rig(Memory::Off("test".into()));
        for req in [
            Request::ContainersUp {
                user: "root".into(),
            },
            Request::ContainersDown {
                user: "root".into(),
            },
        ] {
            assert!(
                matches!(c.handle(who(), 10, req), Response::Error { .. }),
                "root is no crewmate"
            );
        }
    }
}
