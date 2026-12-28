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

use std::collections::{HashMap, HashSet};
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
pub const DAEMON_PATH: &str = "/usr/local/bin:/usr/bin:/usr/sbin:/bin:/sbin";
/// The daemon's script: `exec`, so the shell is the daemon; its log is the crewmate's own file (opened by the crewmate, never
/// by root through a path the crewmate controls).
///
/// The store is `~/.docker-data-<start>`, never below `~/.local/share` (#1004): a task's write sandbox grants that directory,
/// and a store a task wrote would be served by a daemon that runs outside every sandbox (a layer with a setuid binary or a
/// planted config). The image store is keyed by the first id of the crewmate's subuid range: a store written under another
/// range (the build that offered containers before this unit used ranges from 600000) is owned by ids the crewmate no longer
/// maps, and the daemon cannot start on it. A fresh store is the answer, and root never deletes inside a tree the crewmate
/// controls to make one.
fn daemon_script(range_start: u32) -> String {
    format!(
        "exec dockerd-rootless.sh --exec-opt native.cgroupdriver=cgroupfs --data-root \"$HOME/.docker-data-{range_start}\" >\"$HOME/dockerd.log\" 2>&1"
    )
}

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
    /// `kernel.yama.ptrace_scope` now; `None` where the kernel has no Yama.
    pub ptrace_scope: fn() -> Option<u32>,
}

impl Seams {
    pub fn production() -> Self {
        Self {
            subids: |user| {
                super::provision::ProvClient::at(super::layout::provision_socket_path())
                    .subids(user)
            },
            group: || super::exec::group_gid(CONTAINERS_GROUP),
            ptrace_scope: || {
                std::fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")
                    .ok()?
                    .trim()
                    .parse()
                    .ok()
            },
        }
    }
}

/// The containers helper: the daemons it started, and the memory side of the spawn helper's server (the leaves of the
/// crewmates in this unit's tree, and the caps hostd writes to them).
pub struct Containers {
    server: Arc<Server>,
    seams: Seams,
    daemons: Mutex<HashMap<String, Child>>,
    /// Crewmates whose daemon outlived a restart of this helper (`KillMode=process`): not our child, but running, so it counts
    /// toward [`MAX_DAEMONS`] and has its leaf in this process's pool (a lowered cap reaches it).
    adopted: Mutex<HashSet<String>>,
}

impl Containers {
    pub fn new(cfg: Config, seams: Seams) -> Arc<Self> {
        Arc::new(Self {
            server: Server::new(cfg),
            seams,
            daemons: Mutex::new(HashMap::new()),
            adopted: Mutex::new(HashSet::new()),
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
            // The firewall tables are checked where `nft list` can run, in the provisioning service that hands out the crewmate's
            // namespace (`ProvRequest::NetnsFd`): this unit has no `CAP_NET_ADMIN` and must not.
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
        // Yama is checked at install, and the daemon's tree has no `no_new_privs`: an admin who sets it to 0 later would let any
        // agent of the crewmate attach to its rootlesskit.
        match (self.seams.ptrace_scope)() {
            Some(n) if n >= 1 => {}
            now => {
                return Err(io::Error::other(format!(
                    "kernel.yama.ptrace_scope is {}: a daemon's tree has no no_new_privs, so containers need 1 or more \
                     (sysctl -w kernel.yama.ptrace_scope=1)",
                    now.map_or_else(|| "not available".to_string(), |n| n.to_string())
                )));
            }
        }
        // No I/O on a path the crewmate controls while the table is locked: the lock is every crewmate's.
        let tracked = {
            let mut d = self.daemons.lock();
            d.retain(|_, c| alive(c));
            d.contains_key(user)
        };
        if answers(&socket) {
            if !tracked {
                self.adopt(user)?;
            }
            return Ok(());
        }
        self.adopted.lock().remove(user);
        if !tracked {
            let mut d = self.daemons.lock();
            // Alive but no socket yet (another request started it): nothing to start, wait for it below.
            if !d.contains_key(user) {
                if d.len() + self.adopted.lock().len() >= MAX_DAEMONS {
                    return Err(io::Error::other(format!(
                        "{MAX_DAEMONS} container daemons already run on this server (each takes about 160 MB): \
                         containers are available to this crewmate when one of them is idle and stopped"
                    )));
                }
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

    /// A daemon of `user` that this process did not start (it outlived a restart): its leaf is made in this pool again, which
    /// writes the current limits to it (the cap the owner has now, not the one the daemon started under), and it is counted.
    fn adopt(&self, user: &str) -> io::Result<()> {
        {
            let d = self.daemons.lock();
            let mut adopted = self.adopted.lock();
            if !adopted.contains(user) && d.len() + adopted.len() >= MAX_DAEMONS {
                return Err(io::Error::other(format!(
                    "{MAX_DAEMONS} container daemons already run on this server (each takes about 160 MB): \
                     containers are available to this crewmate when one of them is idle and stopped"
                )));
            }
            adopted.insert(user.to_string());
        }
        #[cfg(target_os = "linux")]
        self.cfg().memory.leaf(user)?;
        Ok(())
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
        let range =
            super::netns::NetState::load(std::path::Path::new(super::netns::NET_STATE_FILE))
                .ok()
                .and_then(|n| n.subids_of(user))
                .ok_or_else(|| io::Error::other("the crewmate has no subuid range"))?;
        let mut cmd = Command::new("/bin/sh");
        cmd.arg0("sh")
            .args(["-c", &daemon_script(range.0)])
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
                then: None,
                max_file: None,
                #[cfg(target_os = "linux")]
                sandbox: None,
            },
        )
    }

    /// End `user`'s daemon: `SIGTERM` to its process group (it is its own session), `SIGKILL` after [`DOWN_TIMEOUT`], then
    /// everything left in the crewmate's leaf here and every process of its subuid range (a container's processes run as ids of
    /// the range, not as the crewmate, and may have left the leaf). Nothing to do for a crewmate with none.
    fn down(&self, user: &str) -> io::Result<()> {
        self.adopted.lock().remove(user);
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
///
/// The connect never blocks: the socket is a path of the crewmate's, which may name a listener that never accepts, and a
/// blocking `connect` on a full backlog would hold this thread (and a lock of every crewmate's) forever. A non-blocking one
/// answers `EAGAIN` at once, and a listener that is full is not answering.
fn answers(path: &str) -> bool {
    is_socket(path) && connect_now(path)
}

fn connect_now(path: &str) -> bool {
    connect_fd(path).is_some_and(|fd| {
        // SAFETY: the descriptor `connect_fd` made, closed once.
        unsafe { libc::close(fd) };
        true
    })
}

/// The connected descriptor, or `None`; the caller closes it.
fn connect_fd(path: &str) -> Option<libc::c_int> {
    // SAFETY: socket(2) and fcntl(2) on a descriptor made here and closed below; the address is a zeroed `sockaddr_un` that
    // holds a NUL-terminated copy of `path` (refused when it does not fit).
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return None;
        }
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK);
        let mut addr: libc::sockaddr_un = std::mem::zeroed();
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        let bytes = path.as_bytes();
        if bytes.len() >= addr.sun_path.len() || bytes.contains(&0) {
            libc::close(fd);
            return None;
        }
        for (i, b) in bytes.iter().enumerate() {
            addr.sun_path[i] = *b as libc::c_char;
        }
        let rc = libc::connect(
            fd,
            (&raw const addr).cast(),
            std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        );
        if rc == 0 {
            Some(fd)
        } else {
            libc::close(fd);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::protocol::Request;
    use super::super::server::Memory;
    use super::*;

    // #1004: the daemon runs outside every task's write sandbox, so what it serves must not be somewhere a task may write.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_daemons_store_is_not_in_a_directory_a_tasks_sandbox_grants() {
        let script = daemon_script(100000);
        let root = script
            .split("--data-root \"$HOME/")
            .nth(1)
            .and_then(|r| r.split('"').next())
            .unwrap();
        for granted in super::super::sandbox::HOME_DIRS {
            assert!(
                !std::path::Path::new(root).starts_with(granted),
                "the data root {root} is below {granted}, which a task may write"
            );
        }
    }

    fn rig(memory: Memory) -> Arc<Containers> {
        rig_with(memory, |_| {
            panic!("no range must be asked for before the refusal")
        })
    }

    fn rig_with(memory: Memory, subids: fn(&str) -> io::Result<()>) -> Arc<Containers> {
        let dir = tempfile::tempdir().unwrap().keep();
        rig_in(dir, memory, subids, |_| Ok(None), || Some(1))
    }

    fn rig_in(
        dir: std::path::PathBuf,
        memory: Memory,
        subids: fn(&str) -> io::Result<()>,
        netns: fn(&str) -> io::Result<Option<std::os::fd::OwnedFd>>,
        ptrace_scope: fn() -> Option<u32>,
    ) -> Arc<Containers> {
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
                netns,
                sessions_file: None,
            },
            Seams {
                subids,
                group: || Ok(0),
                ptrace_scope,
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
        // A listener closed here is dead only if no child holds it: a sibling test that forks (a `pre_exec` spawn) in the
        // instant the listener is open keeps it alive until its exec, and `answers` is then true (#1183). In a process of
        // its own nothing else forks.
        if atlas_core::own_process::in_own_process() {
            return;
        }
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

    // F1: the namespace comes from the provisioning service, which refuses it while the firewall tables are missing; the
    // refusal reaches the owner as it is and no daemon is left behind.
    #[test]
    fn no_daemon_starts_when_the_namespace_is_refused_for_a_missing_firewall() {
        let dir = tempfile::tempdir().unwrap().keep();
        let c = rig_in(
            dir,
            Memory::Verdict(1 << 30),
            |_| Ok(()),
            |_| {
                Err(io::Error::other(
                    "the firewall table atlas_crew_net is not loaded",
                ))
            },
            || Some(1),
        );
        let e = error_of(c.handle(who(), 10, Request::ContainersUp { user: USER.into() }));
        assert!(e.contains("atlas_crew_net is not loaded"), "{e}");
        assert!(c.daemons.lock().is_empty());
    }

    // F4: the daemon's tree has no no_new_privs, so Yama is what stops one agent attaching to another's process; checked at
    // every start, not once at install.
    #[test]
    fn a_daemon_does_not_start_when_yama_is_off() {
        for (scope, said) in [(Some(0), "ptrace_scope is 0"), (None, "not available")] {
            let dir = tempfile::tempdir().unwrap().keep();
            let c = rig_in(
                dir,
                Memory::Verdict(1 << 30),
                |_| panic!("no range may be asked for with Yama off"),
                |_| Ok(None),
                if scope.is_some() { || Some(0) } else { || None },
            );
            let e = error_of(c.handle(who(), 10, Request::ContainersUp { user: USER.into() }));
            assert!(e.contains(said) && e.contains("no_new_privs"), "{e}");
        }
    }

    // F2: the socket is the crewmate's path. A listener that never accepts (backlog full) must not hold a thread, nor the lock
    // that every crewmate's request takes.
    #[test]
    fn a_socket_that_never_accepts_does_not_block_anybody() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("docker.sock");
        // Backlog of one, filled by a client that is never accepted: the next connect has nowhere to go.
        let l = {
            use std::os::fd::FromRawFd;
            // SAFETY: a socket made here, handed to `UnixListener`, which owns it.
            unsafe {
                let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
                let mut a: libc::sockaddr_un = std::mem::zeroed();
                a.sun_family = libc::AF_UNIX as libc::sa_family_t;
                for (i, b) in path.to_str().unwrap().bytes().enumerate() {
                    a.sun_path[i] = b as libc::c_char;
                }
                assert_eq!(
                    libc::bind(
                        fd,
                        (&raw const a).cast(),
                        std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t
                    ),
                    0
                );
                assert_eq!(libc::listen(fd, 0), 0);
                UnixListener::from_raw_fd(fd)
            }
        };
        // Fill it: the probes that get in are never accepted.
        let mut held = vec![];
        while held.len() < 4096 {
            match connect_fd(path.to_str().unwrap()) {
                Some(fd) => held.push(fd),
                None => break,
            }
        }
        assert!(held.len() < 4096, "the backlog never filled");
        let start = Instant::now();
        // Whatever the backlog did, the probe returns promptly and says "not a daemon" once it is full.
        let full = !answers(path.to_str().unwrap());
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "the probe blocked"
        );
        assert!(full, "a listener nobody accepts from is not answering");
        drop(l);
        for fd in held {
            // SAFETY: descriptors `connect_fd` made, closed once.
            unsafe { libc::close(fd) };
        }
    }

    // F5 (Linux: a pool): a daemon that outlived a restart of this helper has its leaf made in this process's pool, so a cap
    // the owner lowers afterwards reaches it, and it counts toward the most daemons at once.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_surviving_daemon_gets_the_cap_the_owner_sets_later_and_counts_as_running() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("tree");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("cgroup.controllers"), "memory pids").unwrap();
        // The files a leaf of a real cgroup has and a plain directory does not.
        let node = |slug: &str| {
            let d = root.join(format!("cm-{slug}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("cgroup.procs"), "").unwrap();
            d
        };
        let dir = t.path().join("cm");
        let pool = crate::crew::spawn::cgroup::Pool::over(root.clone(), 1 << 30).unwrap();
        let c = rig_in(
            dir.clone(),
            Memory::On(Box::new(pool)),
            |_| panic!("a daemon that is running needs no range"),
            |_| Ok(None),
            || Some(1),
        );
        let mut listeners = vec![];
        for slug in ["3f2a9c1e5b7d", "aaaaaaaaaaaa", "bbbbbbbbbbbb"] {
            let run = dir.join(slug).join("run");
            std::fs::create_dir_all(&run).unwrap();
            listeners.push(UnixListener::bind(run.join("docker.sock")).unwrap());
            node(slug);
        }
        let up = |slug: &str| {
            c.handle(
                who(),
                10,
                Request::ContainersUp {
                    user: format!("atlas-cm-{slug}"),
                },
            )
        };
        assert!(matches!(up("3f2a9c1e5b7d"), Response::Done));
        let max = |slug: &str| {
            std::fs::read_to_string(root.join(format!("cm-{slug}/memory.max")))
                .unwrap()
                .trim()
                .to_string()
        };
        assert_eq!(max("3f2a9c1e5b7d"), (1u64 << 30).to_string());
        // The owner lowers the crewmate's cap: the daemon that survived gets it.
        let r = c.handle(
            who(),
            10,
            Request::SetUserMemoryCap {
                user: USER.into(),
                bytes: Some(700 << 20),
                source: crate::crew::spawn::cgroup::CapSource::Crewmate,
            },
        );
        assert!(matches!(r, Response::MemoryCap(_)), "{r:?}");
        assert_eq!(max("3f2a9c1e5b7d"), (700u64 << 20).to_string());
        // Two survivors fill the table: a third is refused (its own, not started here).
        assert!(matches!(up("aaaaaaaaaaaa"), Response::Done));
        let e = error_of(up("bbbbbbbbbbbb"));
        assert!(e.contains("already run on this server"), "{e}");
    }
}
