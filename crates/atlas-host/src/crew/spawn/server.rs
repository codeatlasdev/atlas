//! The helper's loop (`atlas crew-spawn`): accept hostd's connections, check who connected, check
//! every request against [`super::validate`], and act. It is the only root process that touches a
//! crewmate; everything it can do is one of the five [`Request`]s.
//!
//! State is the table of sessions it started. A reaper thread collects exits as they happen, so
//! `Wait` can answer after the fact and no child lingers as a zombie. The table is lost when the
//! helper restarts (`KillMode=process` keeps the agents alive): hostd then gets "unknown session"
//! and falls back to watching the pid (see `pty::Isolation`).

use std::collections::HashMap;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::Child;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::cgroup;
use super::exec::{self, ENGINE_DIRS, Ids, Where};
use super::peer::{self, Peer};
use super::peer_task;
use super::protocol::{Request, Response};
use super::validate::{self, CM_ROOT, Refused};
use super::wire;
use super::{git, readfile};

/// How long an exited session stays answerable.
const KEEP_EXITED: Duration = Duration::from_secs(10 * 60);
/// How often the reaper looks at running children.
const REAP_EVERY: Duration = Duration::from_millis(100);

/// What the helper needs to know about its surroundings. Production is [`Config::production`];
/// tests point every directory at a temp dir.
#[derive(Debug, Clone)]
pub struct Config {
    /// Uid of the only user (besides root) that may connect.
    pub crew_uid: u32,
    /// Parent of the crewmates' directories.
    pub cm_root: String,
    /// Where the capture runtime is installed: `node <capture_dir>/runner.mjs` is the one thing besides an engine that
    /// the helper starts as a crewmate (`validate::check_spawn_in`).
    pub capture_dir: String,
    /// The `RUSTUP_HOME` every crewmate process gets: the shared toolchains (`layout::RUSTUP_HOME`).
    pub rustup_home: String,
    /// Directories engines are looked up in, in order.
    pub engines: Vec<String>,
    /// How a user name becomes uid/gid. Production asks the passwd database; tests, where the
    /// `atlas-cm-*` users do not exist, answer with the current user. The only seam: validation,
    /// framing, spawning and signalling are all the real code.
    pub resolve: fn(&str) -> io::Result<Ids>,
    /// How agents are capped: production detects its delegated cgroup at start ([`cgroup::Pool::detect`]);
    /// tests give a pool under a scratch cgroup, or `None`.
    pub memory: Arc<Memory>,
    /// Whether the egress firewall is in place ([`egress_loaded`] in production). A spawn or a git request is refused
    /// while it says no: a crewmate would start with no rules on what it can reach.
    pub egress: fn() -> io::Result<()>,
    /// The network namespace of a crewmate, when the server runs crewmates in namespaces (`netns.json`): a descriptor the
    /// child joins before it changes uid. `Ok(None)` is the host's namespace, the mode of every server before #968; an error
    /// means the crewmate must not start (it would run on the host's loopback).
    pub netns: fn(&str) -> io::Result<Option<std::os::fd::OwnedFd>>,
    /// Where the agents of the tasks are written down (`peer_task::save`), so a restart of the helper keeps
    /// answering for the tasks in flight. `None`: not kept (a test that does not need it).
    pub sessions_file: Option<std::path::PathBuf>,
}

/// The table `atlas-crew-provision.service` loads (`provision::egress_ruleset`), checked with `nft list table`: the
/// firewall is not only a file but a table in the kernel, which a flush of the ruleset (`systemctl restart nftables` on
/// Debian, whose `/etc/nftables.conf` starts with `flush ruleset`) removes until the egress unit loads it again.
pub fn egress_loaded() -> io::Result<()> {
    let nft = ["/usr/sbin", "/sbin", "/usr/bin", "/bin"]
        .iter()
        .map(|d| format!("{d}/nft"))
        .find(|p| std::path::Path::new(p).is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "nft is not installed"))?;
    egress_loaded_via(&nft, std::path::Path::new(super::netns::NET_STATE_FILE))
}

/// [`egress_loaded`] with the `nft` to ask and the namespace state file to read (the provisioning service asks with its own: it
/// has `CAP_NET_ADMIN`, which `nft list` needs even to read, and the containers unit has not).
///
/// One `nft list tables` for both tables: a spawn asks this twice (the helper's own check and the provisioning service's before it
/// hands out a namespace), and a request should cost two `nft` runs, not four. In namespace mode the forward and input chains of the
/// crewmates' veths are a table of their own, and a crewmate must not start without it either.
pub fn egress_loaded_via(nft: &str, net_state: &std::path::Path) -> io::Result<()> {
    let out = std::process::Command::new(nft)
        .args(["list", "tables"])
        .stdin(std::process::Stdio::null())
        .output()?;
    let said = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "the firewall tables cannot be listed ({}), so crewmates are not started: they would reach each other and the \
             server's network",
            said.trim()
        )));
    }
    let tables = String::from_utf8_lossy(&out.stdout);
    let loaded = |name: &str| {
        tables
            .lines()
            .any(|l| l.split_whitespace().eq(["table", "inet", name]))
    };
    if !loaded("atlas_crew") {
        return Err(io::Error::other(
            "the firewall table atlas_crew is not loaded, so crewmates are not started: they would reach each other and the \
             server's network. `systemctl restart atlas-crew-egress` loads it again",
        ));
    }
    if matches!(super::netns::enabled_in(net_state), Ok(true) | Err(_))
        && !loaded(super::netns::NET_TABLE)
    {
        return Err(io::Error::other(format!(
            "the firewall table {} is not loaded, so crewmates are not started: their network is theirs alone and nothing \
             would judge it. `systemctl restart atlas-crew-net` loads it again",
            super::netns::NET_TABLE
        )));
    }
    Ok(())
}

/// The helper's own question to the provisioning service, which holds the namespaces: `None` when the server does not run
/// crewmates in namespaces, so an old provisioning service is never asked (and never refuses) on a server that has not
/// turned the mode on. A state file that cannot be read is an error: it must not mean "the host's loopback".
pub fn production_netns(user: &str) -> io::Result<Option<std::os::fd::OwnedFd>> {
    if !super::netns::enabled_in(std::path::Path::new(super::netns::NET_STATE_FILE))? {
        return Ok(None);
    }
    match super::provision::ProvClient::at(super::layout::provision_socket_path()).netns_fd(user)? {
        Some(fd) => Ok(Some(fd)),
        None => Err(io::Error::other(
            "this server runs crewmates in network namespaces but the provisioning service gave none",
        )),
    }
}

/// Where the memory cap stands.
pub enum Memory {
    /// Capped: leaves live in this pool.
    #[cfg(target_os = "linux")]
    On(Box<cgroup::Pool>),
    /// Not capped, and why (also what hostd reports).
    Off(String),
    /// Test-only seam: no cgroup, but every session that was killed by SIGKILL is reported as an OOM kill
    /// under this cap. A kernel OOM kill cannot be made on a developer's machine; everything on hostd's
    /// side of the verdict (wire, client, runner, task text) stays real, and the kernel half has its own
    /// root test (`cgroup::tests`).
    #[cfg(test)]
    Verdict(u64),
}

impl std::fmt::Debug for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Memory({:?})", self.status())
    }
}

/// The reason of the [`Memory::Off`] the test rigs use: a helper without a cgroup whose tests still confine tasks (they stand for a server
/// with cgroup v2; a test of the fail-closed rule uses another reason).
#[cfg(test)]
pub const TESTS_WITHOUT_CGROUP: &str = "tests run without a cgroup";

impl Memory {
    /// Whether a confined task can be given a cgroup of its own, which `EndTask` needs to end all of it.
    #[cfg(target_os = "linux")]
    pub(super) fn confines(&self) -> bool {
        match self {
            Self::On(_) => true,
            #[cfg(test)]
            Self::Off(why) => why == TESTS_WITHOUT_CGROUP,
            #[cfg(test)]
            Self::Verdict(_) => true,
            #[cfg(not(test))]
            Self::Off(_) => false,
        }
    }

    /// The helper's own cgroup, with the default cap for this machine (`agent_memory_max` unset,
    /// 4 agents until hostd says otherwise). One log line when there is none.
    pub fn detect() -> Self {
        Self::detect_with(false)
    }

    /// [`Memory::detect`] for the containers helper: every crewmate's leaf is delegated to the crewmate ([`cgroup::Pool::delegating`]).
    pub fn detect_delegating() -> Self {
        Self::detect_with(true)
    }

    fn detect_with(delegating: bool) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = delegating;
        #[cfg(target_os = "linux")]
        {
            let total = std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|t| cgroup::mem_total_of(&t))
                .unwrap_or(0);
            let cap = cgroup::compute_cap(None, total, crate::crew::store::DEFAULT_MAX_AGENTS);
            // The disk `io.max` is written for: the one `/var/lib/atlas-cm` is on.
            let disk = super::limits::io_device_for_path(std::path::Path::new(CM_ROOT));
            match cgroup::Pool::detect(cap).map(|p| p.with_io_device(disk)) {
                Ok(p) => Self::On(Box::new(if delegating {
                    p.delegating(exec::lookup)
                } else {
                    p
                })),
                Err(why) => {
                    // i18n-ignore: log
                    eprintln!("atlas crew-spawn: no per-agent memory cap: {why}");
                    Self::Off(why)
                }
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            Self::Off("per-agent memory caps need Linux with cgroup v2".into())
        }
    }

    /// The leaf `user`'s processes join, when there is a cap. Held by the caller until its child has joined.
    #[cfg(target_os = "linux")]
    pub(super) fn leaf(&self, user: &str) -> io::Result<Option<Arc<cgroup::Leaf>>> {
        match self {
            Self::On(pool) => pool.leaf(user).map(Some),
            Self::Off(_) => Ok(None),
            #[cfg(test)]
            Self::Verdict(_) => Ok(None),
        }
    }

    /// The cgroup of a confined task, below the crewmate's leaf ([`cgroup::Pool::task_leaf`]); `None` without a cap.
    #[cfg(target_os = "linux")]
    pub(super) fn task_leaf(
        &self,
        user: &str,
        task: &str,
    ) -> io::Result<Option<Arc<cgroup::Leaf>>> {
        match self {
            Self::On(pool) => pool.task_leaf(user, task).map(Some),
            Self::Off(_) => Ok(None),
            #[cfg(test)]
            Self::Verdict(_) => Ok(None),
        }
    }

    /// End everything in the cgroup of a confined task and remove it ([`cgroup::Pool::end_task`]); nothing without a cap.
    fn end_task_cgroup(&self, user: &str, task: &str, end: std::time::Instant) -> io::Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::On(pool) => pool.end_task(user, task, end),
            #[cfg(not(target_os = "linux"))]
            _ => {
                let _ = (user, task, end);
                Ok(())
            }
            #[cfg(target_os = "linux")]
            _ => Ok(()),
        }
    }

    /// End everything in `user`'s leaf (containers' processes run as subuids of the crewmate, not as its uid).
    pub(super) fn kill_leaf(&self, user: &str) -> io::Result<()> {
        match self {
            #[cfg(target_os = "linux")]
            Self::On(pool) => pool.kill_leaf(user),
            #[cfg(not(target_os = "linux"))]
            _ => {
                let _ = user;
                Ok(())
            }
            #[cfg(target_os = "linux")]
            _ => Ok(()),
        }
    }

    /// The leaf a heavy job of `user` (the gate's `atlas run --heavy`) joins instead of the crewmate's own: below the
    /// crew-wide heavy node, with its budget.
    #[cfg(target_os = "linux")]
    pub(super) fn heavy_leaf(&self, user: &str) -> io::Result<Option<Arc<cgroup::Leaf>>> {
        match self {
            Self::On(pool) => pool.heavy_leaf(user).map(Some),
            Self::Off(_) => Ok(None),
            #[cfg(test)]
            Self::Verdict(_) => Ok(None),
        }
    }

    /// A new budget for the heavy jobs; answers the budget now, or why there is none.
    fn set_heavy(&self, bytes: u64) -> Response {
        match self {
            #[cfg(target_os = "linux")]
            Self::On(pool) => match pool.set_heavy_cap(bytes) {
                Ok(()) => Response::MemoryCap(cgroup::Status::on(pool.heavy_cap())),
                Err(e) => Response::Error {
                    reason: format!("cannot change the heavy memory budget: {e}"),
                },
            },
            Self::Off(_) => {
                let _ = bytes;
                Response::MemoryCap(self.status())
            }
            #[cfg(test)]
            Self::Verdict(_) => Response::MemoryCap(self.status()),
        }
    }

    pub(super) fn status(&self) -> cgroup::Status {
        match self {
            #[cfg(target_os = "linux")]
            Self::On(p) => p.status(),
            Self::Off(why) => cgroup::Status::off(why.clone()),
            #[cfg(test)]
            Self::Verdict(cap) => cgroup::Status::on(*cap),
        }
    }

    /// What CPU and disk limits can be applied here.
    fn controllers(&self) -> super::limits::Controllers {
        match self {
            #[cfg(target_os = "linux")]
            Self::On(p) => p.controllers(),
            Self::Off(why) => super::limits::Controllers::off(why.clone()),
            #[cfg(test)]
            Self::Verdict(_) => super::limits::Controllers::off("a test without a cgroup"),
        }
    }
}

impl Config {
    pub fn production(crew_uid: u32) -> Self {
        Self {
            crew_uid,
            cm_root: CM_ROOT.to_string(),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: ENGINE_DIRS.iter().map(|s| s.to_string()).collect(),
            resolve: exec::lookup,
            memory: Arc::new(Memory::detect()),
            egress: egress_loaded,
            netns: production_netns,
            sessions_file: Some(std::path::Path::new(CM_ROOT).join(SESSIONS_FILE)),
        }
    }
}

impl Config {
    /// The containers helper's (`atlas crew-spawn --containers`): its own delegated cgroup tree and no sessions file. It does not
    /// check the firewall tables itself (`nft list` needs `CAP_NET_ADMIN`, which this unit must not have): the namespace it asks the
    /// provisioning service for is handed out only while both tables are loaded (`ProvRequest::NetnsFd`).
    pub fn production_containers(crew_uid: u32) -> Self {
        Self {
            memory: Arc::new(Memory::detect_delegating()),
            egress: || Ok(()),
            sessions_file: None,
            ..Self::production(crew_uid)
        }
    }
}

enum State {
    Running(Child),
    /// `oom` is decided once, when the exit is collected: a later session of the same crewmate
    /// shares the leaf and its counter, and must not be able to turn this one into an OOM kill.
    Exited {
        code: Option<i32>,
        at: Instant,
        oom: Option<cgroup::Oom>,
    },
}

struct Entry {
    pid: u32,
    user: String,
    state: State,
    /// Another session of the same crewmate ran while this one did: the leaf's `oom_kill` counter is one for all of
    /// them, so a kill during the overlap may not have been this session's process.
    shared: bool,
    /// A gate, in a leaf of its own below the heavy node: it never shares a leaf with another session.
    heavy: bool,
    /// The task whose sandbox the session runs in (its working directory is in that task's worktree): what `EndTask` ends.
    task: Option<String>,
    /// What the memory cap needs to tell, at the exit, whether the kernel killed this session.
    #[cfg(target_os = "linux")]
    watch: Option<OomWatch>,
    /// The cap a test's [`Memory::Verdict`] reports for this session if it dies by SIGKILL.
    #[cfg(test)]
    verdict: Option<cgroup::Oom>,
}

/// The leaf a session ran in, with its `oom_kill` count and the cap when it started.
#[cfg(target_os = "linux")]
struct OomWatch {
    leaf: std::sync::Arc<cgroup::Leaf>,
    before: u64,
    cap: u64,
    source: cgroup::CapSource,
}

/// The file of the agents of tasks, in the crewmates' parent directory (a dot name: no crewmate is called that).
pub const SESSIONS_FILE: &str = ".sessions";

/// Test-only: how a lookup goes wrong on purpose.
#[cfg(test)]
#[derive(Clone, Copy)]
pub enum Fault {
    /// Its time budget ended this long ago.
    LateBy(Duration),
    /// It may read no descriptor.
    NoDescriptors,
}

/// How many `PeerTask` lookups the helper runs at once.
const MAX_LOOKUPS: usize = 8;

/// One of at most `max` places, given back on drop.
struct Slot<'a>(&'a AtomicUsize);

impl<'a> Slot<'a> {
    fn take(n: &'a AtomicUsize, max: usize) -> Option<Self> {
        if n.fetch_add(1, Ordering::AcqRel) < max {
            Some(Self(n))
        } else {
            n.fetch_sub(1, Ordering::AcqRel);
            None
        }
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The cgroups of the gates a confined task ran, by (crewmate user, task): `EndTask` kills them with the task's own.
#[cfg(target_os = "linux")]
type HeavyLeaves = HashMap<(String, String), Vec<Arc<cgroup::Leaf>>>;

/// The helper: configuration plus the sessions it started.
pub struct Server {
    /// `PeerTask` lookups running now.
    lookups: AtomicUsize,
    cfg: Config,
    /// The agents of the tasks that are running ([`peer_task`]), by pid.
    bound: Mutex<peer_task::Table>,
    /// What hostd should audit about how this helper started (a state file it could not read).
    warnings: Vec<String>,
    /// The cap of a crewmate's own (`SetUserMemoryCap`), by user, with the setting it came from.
    user_caps: Mutex<HashMap<String, (u64, cgroup::CapSource)>>,
    sessions: Mutex<HashMap<u64, Entry>>,
    /// The cgroups of the gates a confined task ran, by `(user, task)`: a gate runs in a leaf below the heavy node, not in the task's, and
    /// a process it left with `setsid` outlives the session. Kept (so the leaf is not removed under it) until `EndTask` kills them and
    /// waits until they are empty (#1004, round 4 M2).
    #[cfg(target_os = "linux")]
    task_heavy: Mutex<HeavyLeaves>,
    next: AtomicU64,
    /// Test-only: how long (ms) the helper takes before it delivers a signal, so a test can tell a caller that waits for the
    /// process to be gone from one that only asked for it.
    #[cfg(test)]
    signal_delay_ms: AtomicU64,
    /// Test-only: the next lookups that go wrong on purpose (see [`Fault`]), and how many are left.
    #[cfg(test)]
    fault: Mutex<(usize, Fault)>,
    #[cfg(test)]
    end_task_delay_ms: AtomicU64,
    /// Test-only: how long (ms) the helper takes before it starts a spawn, so a test can hold a spawn at the helper.
    #[cfg(test)]
    spawn_delay_ms: AtomicU64,
}

/// What `Request::Version` lists: the hook binding, and the write sandbox where the kernel has the Landlock it needs **and** the
/// helper can give each confined task a cgroup of its own (cgroup v2, [`Memory::confines`]): without that `EndTask` could not end a
/// task's processes, and a confined task is never started half confined (#1004, round 4 M3).
fn capabilities(memory: &Memory) -> Vec<String> {
    #[cfg(target_os = "linux")]
    {
        use super::protocol::{CAP_NO_CGROUP, CAP_NO_LANDLOCK, CAP_PEER_TASK, CAP_WRITE_SANDBOX};
        let mut caps = vec![CAP_PEER_TASK.to_string()];
        let landlock = super::sandbox::abi().is_some();
        if landlock && memory.confines() {
            caps.push(CAP_WRITE_SANDBOX.to_string());
        }
        // What keeps the sandbox off, for `atlas crew status` to name.
        if !landlock {
            caps.push(CAP_NO_LANDLOCK.to_string());
        }
        if !memory.confines() {
            caps.push(CAP_NO_CGROUP.to_string());
        }
        caps
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = memory;
        vec![]
    }
}

impl Server {
    pub fn new(cfg: Config) -> Arc<Self> {
        let (mut bound, warning) = cfg
            .sessions_file
            .as_deref()
            .map_or((peer_task::Table::new(), None), peer_task::load);
        peer_task::prune(&mut bound);
        Arc::new(Self {
            lookups: AtomicUsize::new(0),
            cfg,
            bound: Mutex::new(bound),
            warnings: warning.into_iter().collect(),
            user_caps: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            #[cfg(target_os = "linux")]
            task_heavy: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            #[cfg(test)]
            signal_delay_ms: AtomicU64::new(0),
            #[cfg(test)]
            fault: Mutex::new((0, Fault::LateBy(Duration::ZERO))),
            #[cfg(test)]
            end_task_delay_ms: AtomicU64::new(0),
            #[cfg(test)]
            spawn_delay_ms: AtomicU64::new(0),
        })
    }

    /// Test-only: from now on a signal is delivered `delay` after it was asked for.
    #[cfg(test)]
    pub fn delay_signals(&self, delay: Duration) {
        self.signal_delay_ms
            .store(delay.as_millis() as u64, Ordering::SeqCst);
    }

    /// Test-only: the next `n` lookups go wrong as `fault` says.
    #[cfg(test)]
    pub fn fault_lookups(&self, n: usize, fault: Fault) {
        *self.fault.lock() = (n, fault);
    }

    /// Test-only: from now on an `EndTask` takes `delay` more before it starts to end the task.
    #[cfg(test)]
    pub fn delay_end_task(&self, delay: Duration) {
        self.end_task_delay_ms
            .store(delay.as_millis() as u64, Ordering::SeqCst);
    }

    /// Test-only: from now on a spawn starts its process `delay` after it was asked for.
    #[cfg(test)]
    pub fn delay_spawns(&self, delay: Duration) {
        self.spawn_delay_ms
            .store(delay.as_millis() as u64, Ordering::SeqCst);
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// Serve `listener` until it fails. One thread per connection (hostd opens a handful), one
    /// reaper for all of them.
    pub fn serve(self: &Arc<Self>, listener: UnixListener) -> io::Result<()> {
        let me = self.clone();
        std::thread::Builder::new()
            .name("crew-spawn-reaper".into())
            .spawn(move || me.reap_loop())?;
        for conn in listener.incoming() {
            let conn = conn?;
            let me = self.clone();
            std::thread::Builder::new()
                .name("crew-spawn-conn".into())
                .spawn(move || {
                    if let Err(e) = me.connection(conn) {
                        // i18n-ignore: log
                        eprintln!("atlas crew-spawn: connection ended: {e}");
                    }
                })?;
        }
        Ok(())
    }

    fn reap_loop(&self) {
        loop {
            std::thread::sleep(REAP_EVERY);
            self.reap_once(Instant::now());
        }
    }

    /// Collect the exit of every finished child and forget sessions that have been over for
    /// [`KEEP_EXITED`].
    fn reap_once(&self, now: Instant) {
        let mut s = self.sessions.lock();
        for e in s.values_mut() {
            e.collect(now);
        }
        s.retain(|_, e| match &e.state {
            State::Exited { at, .. } => now.duration_since(*at) < KEEP_EXITED,
            State::Running(_) => true,
        });
        drop(s);
        // The agents that ended are no task's any more.
        let mut bound = self.bound.lock();
        let before = bound.len();
        peer_task::prune(&mut bound);
        if bound.len() != before {
            self.save_bound(&bound);
        }
    }

    fn connection(&self, conn: UnixStream) -> io::Result<()> {
        let who = atlas_core::sys::peer_cred(&conn)?;
        if !peer::allowed(who, self.cfg.crew_uid) {
            // Not even an error reply: a stranger gets a closed socket.
            return Ok(());
        }
        // The fd handed over with the last reply. It stays open here until the peer's next request or
        // hang-up: on macOS the received end reads EOF (and loses what the child printed) if this last
        // descriptor closes before the peer's recvmsg. hostd's client reads the reply and then drops its
        // connection, so that is the moment it has its own copy.
        let mut in_flight = None;
        loop {
            let Some(frame) = wire::recv::<Request>(&conn)? else {
                return Ok(());
            };
            drop(in_flight.take());
            let (resp, fd) = self.handle(who, frame.len, frame.msg);
            let fds: Vec<_> = fd.iter().map(|f| f.as_raw_fd()).collect();
            if let Err(e) = wire::send(&conn, &resp, &fds) {
                // A spawn whose answer nobody received (the client gave up waiting, or died): it never learns the session,
                // so this is the only one that can end the process.
                if let Response::Spawned { session, .. } = resp {
                    let _ = self.signal(session, atlas_core::sys::SIGKILL);
                }
                return Err(e);
            }
            in_flight = fd;
        }
    }

    /// One request. A spawn's reply carries the fd to hand over.
    pub fn handle(
        &self,
        _who: Peer,
        len: usize,
        req: Request,
    ) -> (Response, Option<std::os::fd::OwnedFd>) {
        if let Err(r) = validate::check_in(&self.cfg.cm_root, &self.cfg.capture_dir, &req, len) {
            return (err(r), None);
        }
        // What a crewmate runs (an agent, or the hooks of its git) starts only with its egress rules loaded.
        if matches!(req, Request::Spawn(_) | Request::Git(_))
            && let Err(e) = (self.cfg.egress)()
        {
            return (
                Response::Error {
                    reason: e.to_string(),
                },
                None,
            );
        }
        match req {
            Request::Spawn(s) => match self.spawn(&s) {
                Ok((resp, fd)) => (resp, Some(fd)),
                Err(e) => (
                    Response::Error {
                        reason: e.to_string(),
                    },
                    None,
                ),
            },
            Request::SetUserLimits { user, limits } => (self.set_user_limits(&user, limits), None),
            Request::Controllers => (Response::Controllers(self.cfg.memory.controllers()), None),
            Request::LeafStats { user } => (self.leaf_stats(&user), None),
            Request::EndHeavy { user, pid, slot } => {
                (super::heavy::end(&self.cfg, &user, pid, slot), None)
            }
            Request::Signal { session, sig } => (self.signal(session, sig), None),
            Request::Wait { session } => (self.wait(session), None),
            Request::Cwd { session } => (self.cwd(session), None),
            Request::Reap { user } => (self.reap_user(&user), None),
            Request::EndTask { user, task } => (self.end_task(&user, &task), None),
            Request::SetMemoryCap { bytes } => (self.set_memory_cap(bytes), None),
            Request::SetUserMemoryCap {
                user,
                bytes,
                source,
            } => (self.set_user_memory_cap(&user, bytes, source), None),
            Request::MemoryCap => (Response::MemoryCap(self.cfg.memory.status()), None),
            Request::SetHeavyMemory { bytes } => (self.cfg.memory.set_heavy(bytes), None),
            Request::Git(g) => git::run(&self.cfg, &g),
            // The container daemons run in a unit of their own (`containers`, #1003): this helper keeps every protection it has,
            // so it never builds a daemon, whatever the owner's setting or an old state file says.
            Request::ContainersUp { .. } | Request::ContainersDown { .. } => (
                Response::Error {
                    reason: super::layout::NOT_IN_THIS_HELPER.to_string(),
                },
                None,
            ),
            Request::ReadFile(r) => readfile::run(&self.cfg, &r),
            Request::Version => (
                Response::Version {
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    caps: capabilities(&self.cfg.memory),
                    warnings: self.warnings.clone(),
                },
                None,
            ),
            Request::PeerTask { user, peer, local } => (self.peer_task(&user, peer, local), None),
        }
    }

    fn spawn(&self, s: &super::protocol::SpawnReq) -> io::Result<(Response, std::os::fd::OwnedFd)> {
        #[cfg(test)]
        {
            let ms = self.spawn_delay_ms.load(Ordering::SeqCst);
            if ms > 0 {
                std::thread::sleep(Duration::from_millis(ms));
            }
        }
        let ids = (self.cfg.resolve)(&s.user)?;
        let dir = validate::dir_in(&self.cfg.cm_root, &s.user)
            .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e))?;
        // A confined task needs the cgroup `EndTask` ends: a helper without one confines nothing (it does not advertise the sandbox).
        #[cfg(target_os = "linux")]
        if super::sandbox::abi().is_some()
            && validate::task_of_cwd(&dir, &s.cwd).is_some()
            && !self.cfg.memory.confines()
        {
            return Err(io::Error::other(
                "a task with a worktree of its own cannot be confined here: the helper has no cgroup v2 to give it a cgroup of its own",
            ));
        }
        // A task with a worktree of its own writes only what the sandbox names (#1004). A kernel with Landlock that cannot
        // build the ruleset refuses the spawn: a task is never started half confined.
        #[cfg(target_os = "linux")]
        let account = validate::claude_account(&dir, &s.env);
        #[cfg(target_os = "linux")]
        let sandbox = super::sandbox::prepare(&self.cfg.cm_root, &dir, &s.cwd, ids, account)?;
        #[cfg(target_os = "linux")]
        let confined_task = sandbox
            .as_ref()
            .and_then(|_| validate::task_of_cwd(&dir, &s.cwd))
            .map(str::to_string);
        // Its engines' homes hold the crewmate's sign-in as a copy (a spawn, not a git call: only an engine reads them).
        #[cfg(target_os = "linux")]
        if sandbox.is_some()
            && let Some(task) = validate::task_of_cwd(&dir, &s.cwd)
            && let Err(e) = super::sandbox::seed_engine_homes(&dir, task, ids, account)
        {
            // i18n-ignore: log
            eprintln!("atlas crew-spawn: write sandbox: the task's engine homes: {e}");
        }
        // Held until the child has joined it.
        let ns = (self.cfg.netns)(&s.user)?;
        let ns_fd = ns.as_ref().map(std::os::fd::AsRawFd::as_raw_fd);
        let engines: Vec<&str> = self.cfg.engines.iter().map(String::as_str).collect();
        let w = Where {
            engines: &engines,
            cm_root: &self.cfg.cm_root,
            capture: &self.cfg.capture_dir,
            rustup_home: &self.cfg.rustup_home,
        };
        // The crewmate's own cap (its limit, or its group's), when hostd gave it one.
        #[cfg(any(target_os = "linux", test))]
        let own = self.user_caps.lock().get(&s.user).copied();
        // A gate (`atlas run --heavy`, the only heavy job of a crewmate) runs in the crew-wide heavy node, outside the
        // crewmate's agent leaf: a cargo workspace's clippy has a budget of its own and an OOM there is the gate's, not
        // the agent's. Egress and uid are unchanged (the child still becomes the crewmate); without a heavy leaf it
        // degrades to the crewmate's own.
        let heavy = validate::is_gate_run(&s.argv);
        #[cfg(target_os = "linux")]
        let (leaf, heavy) = match heavy.then(|| self.cfg.memory.heavy_leaf(&s.user)) {
            Some(Ok(leaf)) => (leaf, true),
            failed => {
                if let Some(Err(e)) = failed {
                    // i18n-ignore: log
                    eprintln!(
                        "atlas crew-spawn: no heavy cgroup for a gate ({e}); it runs in the crewmate's own leaf"
                    );
                }
                // A confined task has a cgroup of its own below the crewmate's leaf, so `EndTask` ends all of it (#1004, N4).
                (
                    match &confined_task {
                        Some(task) => self.cfg.memory.task_leaf(&s.user, task)?,
                        None => self.cfg.memory.leaf(&s.user)?,
                    },
                    false,
                )
            }
        };
        #[cfg(target_os = "linux")]
        let (started, watch) = {
            // Counted before the child exists: a kill that happened during an earlier session of the
            // same crewmate is not this one's.
            let watch = leaf.as_ref().map(|l| OomWatch {
                leaf: l.clone(),
                before: l.oom_kills(),
                cap: match &*self.cfg.memory {
                    Memory::On(p) if heavy => p.heavy_cap(),
                    Memory::On(p) => p.cap_of(&s.user),
                    _ => 0,
                },
                source: if heavy {
                    cgroup::CapSource::Heavy
                } else {
                    own.map_or(cgroup::CapSource::Server, |o| o.1)
                },
            });
            let started = exec::spawn_confined(
                &w,
                s,
                ids,
                &format!("{dir}/home"),
                leaf.as_ref().map(|l| l.procs_fd()),
                ns_fd,
                sandbox.as_ref(),
            )?;
            (started, watch)
        };
        #[cfg(not(target_os = "linux"))]
        let started = exec::spawn_in(&w, s, ids, &format!("{dir}/home"))?;
        #[cfg(not(target_os = "linux"))]
        let _ = ns_fd;
        let pid = started.child.id();
        #[cfg(target_os = "linux")]
        if heavy && let (Some(task), Some(l)) = (&confined_task, &leaf) {
            self.task_heavy
                .lock()
                .entry((s.user.clone(), task.clone()))
                .or_default()
                .push(l.clone());
        }
        self.bind_task(pid, s);
        let session = self.next.fetch_add(1, Ordering::Relaxed);
        let mut sessions = self.sessions.lock();
        // Sessions of this crewmate that run now share its leaf (and so its `oom_kill` counter) with the new one. A gate is
        // in a leaf of its own (below the heavy node), so it shares nothing with the agent's sessions, nor they with it.
        let mut shared = false;
        for e in sessions.values_mut() {
            if !heavy && !e.heavy && e.user == s.user && matches!(e.state, State::Running(_)) {
                e.shared = true;
                shared = true;
            }
        }
        sessions.insert(
            session,
            Entry {
                pid,
                user: s.user.clone(),
                state: State::Running(started.child),
                shared,
                heavy,
                #[cfg(target_os = "linux")]
                task: confined_task,
                #[cfg(not(target_os = "linux"))]
                task: None,
                #[cfg(target_os = "linux")]
                watch,
                #[cfg(test)]
                verdict: match &*self.cfg.memory {
                    Memory::Verdict(c) if heavy => Some(cgroup::Oom {
                        cap: *c,
                        source: cgroup::CapSource::Heavy,
                        shared: false,
                    }),
                    Memory::Verdict(c) => Some(cgroup::Oom {
                        cap: own.map_or(*c, |o| o.0),
                        source: own.map_or(cgroup::CapSource::Server, |o| o.1),
                        shared: false,
                    }),
                    _ => None,
                },
            },
        );
        drop(sessions);
        Ok((Response::Spawned { session, pid }, started.fd))
    }

    /// Write down the agent of a task (#951), with the start time that tells it from a process that takes its pid.
    /// A spawn with no task, or one whose start cannot be read, is simply not a task's: its hook calls are refused.
    fn bind_task(&self, pid: u32, s: &super::protocol::SpawnReq) {
        let (Some(task), Some(start)) = (&s.task, peer_task::start_of(pid)) else {
            return;
        };
        let mut bound = self.bound.lock();
        bound.insert(
            pid,
            peer_task::Bound {
                pid,
                start,
                user: s.user.clone(),
                task: task.clone(),
            },
        );
        peer_task::prune(&mut bound);
        self.save_bound(&bound);
    }

    fn save_bound(&self, bound: &peer_task::Table) {
        if let Some(path) = &self.cfg.sessions_file
            && let Err(e) = peer_task::save(path, bound)
        {
            // i18n-ignore: log
            eprintln!("atlas crew-spawn: cannot write {}: {e}", path.display());
        }
    }

    /// `PeerTask`: the live tasks that hold the loopback connection (#951).
    fn peer_task(
        &self,
        user: &str,
        peer: std::net::SocketAddr,
        local: std::net::SocketAddr,
    ) -> Response {
        let (std::net::SocketAddr::V4(peer), std::net::SocketAddr::V4(local)) = (peer, local)
        else {
            return err(Refused::BadPeer);
        };
        let ids = match (self.cfg.resolve)(user) {
            Ok(i) => i,
            Err(e) => {
                return Response::Error {
                    reason: e.to_string(),
                };
            }
        };
        // At most `MAX_LOOKUPS` at once, whoever asks: a lookup reads `/proc` as root, and what is over the cap is refused
        // (hostd answers 403) rather than queued behind a flood.
        let Some(_slot) = Slot::take(&self.lookups, MAX_LOOKUPS) else {
            return Response::Busy;
        };
        // A copy: the lookup reads `/proc` for a while, and a spawn must not wait for it.
        let table = self.bound.lock().clone();
        #[allow(unused_mut)]
        let mut budget = peer_task::Budget::standard();
        #[cfg(test)]
        {
            let mut fault = self.fault.lock();
            if fault.0 > 0 {
                fault.0 -= 1;
                match fault.1 {
                    Fault::LateBy(late) => budget.deadline = Instant::now() - late,
                    Fault::NoDescriptors => budget.max_fds = 0,
                }
            }
        }
        match peer_task::lookup(&table, user, ids.uid, peer, local, budget) {
            Ok(f) => Response::PeerTask {
                user: f.user,
                holders: f.holders,
                tasks: f.tasks,
            },
            // Out of time by a little is the machine's load, not a flood: the caller asks again (hostd, for a short while)
            // rather than refuse the hook call of a task that did nothing wrong. Far past the budget (the deadline is only
            // looked at between reads, but a flood is not "a little") stays an error, as the counts do.
            Err(e)
                if peer_task::is_out_of_time(&e)
                    && Instant::now().saturating_duration_since(budget.deadline)
                        < peer_task::LOOKUP_TIME =>
            {
                Response::Slow
            }
            Err(e) => Response::Error {
                reason: e.to_string(),
            },
        }
    }

    fn signal(&self, session: u64, sig: i32) -> Response {
        #[cfg(test)]
        {
            let ms = self.signal_delay_ms.load(Ordering::SeqCst);
            if ms > 0 {
                std::thread::sleep(Duration::from_millis(ms));
            }
        }
        let mut s = self.sessions.lock();
        let Some(e) = s.get_mut(&session) else {
            return unknown(session);
        };
        // Reap first: signalling the pid of a child that already exited and was collected could hit
        // whoever got that pid next.
        e.collect(Instant::now());
        match &e.state {
            State::Exited { .. } => Response::Done,
            State::Running(_) => {
                // The child called `setsid` before exec, so its pid is its process group id: `-pid` is its
                // whole tree (what an engine started), like `TurnProc` for the crew user. Not `Reap`: that
                // ends every process of the crewmate, including its other sessions.
                // A child we own and have not reaped.
                match atlas_core::sys::kill_group(e.pid, sig) {
                    Ok(()) => Response::Done,
                    Err(e) => Response::Error {
                        reason: e.to_string(),
                    },
                }
            }
        }
    }

    fn wait(&self, session: u64) -> Response {
        self.reap_once(Instant::now());
        match self.sessions.lock().get(&session) {
            None => unknown(session),
            Some(Entry {
                state: State::Running(_),
                ..
            }) => Response::Exit {
                exited: false,
                code: None,
                oom_cap: None,
                oom_source: None,
                oom_shared: false,
            },
            Some(Entry {
                state: State::Exited { code, oom, .. },
                ..
            }) => Response::Exit {
                exited: true,
                code: *code,
                oom_cap: oom.map(|o| o.cap),
                oom_source: oom.map(|o| o.source),
                oom_shared: oom.is_some_and(|o| o.shared),
            },
        }
    }

    /// A new cap for every agent: the leaves that exist are rewritten, new ones start with it.
    fn set_memory_cap(&self, bytes: u64) -> Response {
        match &*self.cfg.memory {
            #[cfg(target_os = "linux")]
            Memory::On(pool) => match pool.set_cap(bytes) {
                Ok(()) => Response::MemoryCap(pool.status()),
                Err(e) => Response::Error {
                    reason: format!("cannot change memory.max: {e}"),
                },
            },
            Memory::Off(_) => {
                let _ = bytes;
                Response::MemoryCap(self.cfg.memory.status())
            }
            #[cfg(test)]
            Memory::Verdict(_) => Response::MemoryCap(self.cfg.memory.status()),
        }
    }

    /// A cap of its own for one crewmate's leaf (`None`: the common one again); new sessions of that crewmate
    /// start under it and an OOM kill of one of them names `source`.
    fn set_user_memory_cap(
        &self,
        user: &str,
        bytes: Option<u64>,
        source: cgroup::CapSource,
    ) -> Response {
        #[cfg(target_os = "linux")]
        if let Memory::On(pool) = &*self.cfg.memory
            && let Err(e) = pool.set_user_cap(user, bytes)
        {
            return Response::Error {
                reason: format!("cannot change memory.max: {e}"),
            };
        }
        let mut caps = self.user_caps.lock();
        match bytes {
            Some(b) => caps.insert(user.to_string(), (b, source)),
            None => caps.remove(user),
        };
        Response::MemoryCap(self.cfg.memory.status())
    }

    /// CPU and disk caps for one crewmate's leaf (#710); answers what can be applied on this machine.
    fn set_user_limits(&self, user: &str, limits: super::limits::Limits) -> Response {
        #[cfg(target_os = "linux")]
        if let Memory::On(pool) = &*self.cfg.memory
            && let Err(e) = pool.set_user_limits(user, limits)
        {
            return Response::Error {
                reason: format!("cannot change cpu.max or io.max: {e}"),
            };
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (user, limits);
        Response::Controllers(self.cfg.memory.controllers())
    }

    /// What a crewmate's leaf has used.
    fn leaf_stats(&self, user: &str) -> Response {
        #[cfg(target_os = "linux")]
        if let Memory::On(pool) = &*self.cfg.memory {
            return match pool.leaf(user) {
                Ok(leaf) => Response::LeafStats(leaf.stats()),
                Err(e) => Response::Error {
                    reason: e.to_string(),
                },
            };
        }
        #[cfg(not(target_os = "linux"))]
        let _ = user;
        Response::Error {
            reason: "agents do not run in cgroups here".into(),
        }
    }

    fn cwd(&self, session: u64) -> Response {
        let pid = match self.sessions.lock().get(&session) {
            Some(e) => e.pid,
            None => return unknown(session),
        };
        match proc_cwd(pid) {
            Ok(path) => Response::Cwd { path },
            Err(e) => Response::Error {
                reason: e.to_string(),
            },
        }
    }

    /// Test: `leaf` is a gate of `task`, as a confined task's gate is when it is spawned.
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn remember_gate(&self, user: &str, task: &str, leaf: Arc<cgroup::Leaf>) {
        self.task_heavy
            .lock()
            .entry((user.to_string(), task.to_string()))
            .or_default()
            .push(leaf);
    }

    /// `EndTask`: every process of one confined task, and the gates it ran, are gone when this answers.
    fn end_task(&self, user: &str, task: &str) -> Response {
        // One deadline for all of it (the gates' leaves and the task's), under what hostd waits for the answer.
        let end = std::time::Instant::now() + super::cgroup::END_TASK_BUDGET;
        #[cfg(test)]
        {
            let ms = self.end_task_delay_ms.load(Ordering::SeqCst);
            if ms > 0 {
                std::thread::sleep(Duration::from_millis(ms));
            }
        }
        let ids = match (self.cfg.resolve)(user) {
            Ok(i) => i,
            Err(e) => {
                return Response::Error {
                    reason: e.to_string(),
                };
            }
        };
        if ids.uid == 0 {
            return Response::Error {
                reason: "refusing to end a task of uid 0".into(),
            };
        }
        // The sessions of the task (its agent's turns, its gates): a gate is in a cgroup of its own below the heavy node, which
        // the task's does not hold, and with no cgroups at all only the process group can be reached.
        for e in self.sessions.lock().values() {
            if e.user != user
                || e.task.as_deref() != Some(task)
                || !matches!(e.state, State::Running(_))
            {
                continue;
            }
            atlas_core::sys::kill_tree(e.pid);
        }
        // The gates the task ran: every process of their cgroups, and none left before this answers.
        #[cfg(target_os = "linux")]
        {
            let key = (user.to_string(), task.to_string());
            // Taken out of the table only once every one is empty: a retry after a failure finds the leaves again.
            let leaves = self.task_heavy.lock().get(&key).cloned();
            if let Some(leaves) = leaves {
                for l in &leaves {
                    if let Err(e) = l.kill(end).and_then(|()| l.wait_empty(end)) {
                        return Response::Error {
                            reason: format!("ending the task's gates: {e}"),
                        };
                    }
                }
                self.task_heavy.lock().remove(&key);
            }
        }
        match self.cfg.memory.end_task_cgroup(user, task, end) {
            Ok(()) => Response::Done,
            Err(e) => Response::Error {
                reason: format!("ending the task's cgroup: {e}"),
            },
        }
    }

    fn reap_user(&self, user: &str) -> Response {
        let ids = match (self.cfg.resolve)(user) {
            Ok(i) => i,
            Err(e) => {
                return Response::Error {
                    reason: e.to_string(),
                };
            }
        };
        if ids.uid == 0 {
            return Response::Error {
                reason: "refusing to reap uid 0".into(),
            };
        }
        // The leaf first: a container's processes are the crewmate's subuids, which `kill_uid` does not see.
        if let Err(e) = self.cfg.memory.kill_leaf(user) {
            return Response::Error {
                reason: format!("ending the crewmate's cgroup: {e}"),
            };
        }
        // Whatever the leaf held or did not (no memory cap, no leaf): the ids of its subuid range.
        if let Some((start, count)) =
            super::netns::NetState::load(std::path::Path::new(super::netns::NET_STATE_FILE))
                .ok()
                .and_then(|n| n.subids_of(user))
            && let Err(e) = kill_uid_range(start, count)
        {
            return Response::Error {
                reason: format!("ending the crewmate's subuid range: {e}"),
            };
        }
        match kill_uid(ids.uid) {
            // What was ours is now dead; the reaper collects the exits.
            Ok(_) => {
                let mut bound = self.bound.lock();
                bound.retain(|_, b| b.user != user);
                self.save_bound(&bound);
                Response::Done
            }
            Err(e) => Response::Error {
                reason: e.to_string(),
            },
        }
    }
}

impl Entry {
    /// If the child has exited, record how, and whether the kernel killed it for memory (the `oom_kill`
    /// count of its leaf grew since it started; a crewmate runs one session at a time, so the leaf's
    /// count is this session's).
    fn collect(&mut self, now: Instant) {
        if let State::Running(child) = &mut self.state
            && let Ok(Some(st)) = child.try_wait()
        {
            let code = exit_code(st);
            #[cfg(test)]
            let fake = self.verdict.filter(|_| code == Some(137));
            #[cfg(not(test))]
            let fake = None;
            let oom = fake
                .map(|o| cgroup::Oom {
                    shared: self.shared,
                    ..o
                })
                .or_else(|| self.oom(code));
            // The verdict is made: the leaf is not needed any more (a heavy job's is removed with it).
            #[cfg(target_os = "linux")]
            {
                self.watch = None;
            }
            self.state = State::Exited { code, at: now, oom };
        }
    }

    /// `code` is how this session ended: with another session in the leaf the kill is this one's only when the kernel's
    /// group kill ended it too (SIGKILL, or no code); one that exited by itself was not a victim, whatever a sibling did.
    fn oom(&self, code: Option<i32>) -> Option<cgroup::Oom> {
        #[cfg(target_os = "linux")]
        {
            let w = self.watch.as_ref()?;
            if self.shared && !matches!(code, Some(137) | None) {
                return None;
            }
            (w.leaf.oom_kills() > w.before).then_some(cgroup::Oom {
                cap: w.cap,
                source: w.source,
                shared: self.shared,
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = code;
            None
        }
    }
}

fn err(r: Refused) -> Response {
    Response::Error {
        reason: r.to_string(),
    }
}

fn unknown(session: u64) -> Response {
    Response::Error {
        reason: format!("unknown session {session}"),
    }
}

/// `Some(code)`; a signal death is `128 + signal`, like a shell reports it.
fn exit_code(st: std::process::ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    st.code().or_else(|| st.signal().map(|s| 128 + s))
}

/// Working directory of `pid` as the kernel reports it.
fn proc_cwd(pid: u32) -> io::Result<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/cwd")).map(|p| p.to_string_lossy().into_owned())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "reading another process's directory needs /proc (Linux)",
        ))
    }
}

/// Every pid whose real uid is `uid`, from `/proc`. Exact pids only: a recycled pid between the scan
/// and the kill is the same tiny window any `kill(pid)` has, and nothing is addressed by group.
#[cfg(target_os = "linux")]
pub fn pids_of_uid(uid: u32) -> io::Result<Vec<u32>> {
    pids_where(|u| u == uid)
}

/// Every pid whose real uid `wanted` says yes to.
#[cfg(target_os = "linux")]
pub fn pids_where(wanted: impl Fn(u32) -> bool) -> io::Result<Vec<u32>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/proc")? {
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let Ok(status) = std::fs::read_to_string(format!("/proc/{pid}/status")) else {
            continue;
        };
        if status_uid(&status).is_some_and(&wanted) {
            out.push(pid);
        }
    }
    Ok(out)
}

/// Real uid from the text of `/proc/<pid>/status` (`Uid:\treal\teffective\tsaved\tfs`).
pub fn status_uid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|v| v.parse().ok())
}

#[cfg(not(target_os = "linux"))]
pub fn pids_where(_wanted: impl Fn(u32) -> bool) -> io::Result<Vec<u32>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "scanning processes by user needs /proc (Linux)",
    ))
}

#[cfg(not(target_os = "linux"))]
pub fn pids_of_uid(_uid: u32) -> io::Result<Vec<u32>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "scanning processes by user needs /proc (Linux)",
    ))
}

/// What NSS says about a uid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Account {
    /// An account of this name.
    Named(String),
    /// The lookup worked and there is none.
    Nobody,
    /// The lookup failed (a directory service that does not answer, a failing module): nothing is known.
    Unknown,
}

/// Run `lookup` (`getpwuid_r` shaped: it fills the buffer, returns the errno and whether it found an entry) with a buffer that
/// doubles on `ERANGE` (a large directory account does not fit 4 KiB), up to 1 MiB. Only a success that found nobody, or
/// `ENOENT`-like answers, mean "nobody"; every other error is [`Account::Unknown`].
fn lookup_account(mut lookup: impl FnMut(&mut Vec<u8>) -> (i32, Option<String>)) -> Account {
    let mut buf = vec![0u8; 4096];
    loop {
        let (rc, found) = lookup(&mut buf);
        match (rc, found) {
            (0, Some(name)) => return Account::Named(name),
            (0, None) => return Account::Nobody,
            (libc::ENOENT | libc::ESRCH | libc::EBADF | libc::EPERM, _) => return Account::Nobody,
            (libc::ERANGE, _) if buf.len() < (1 << 20) => buf = vec![0u8; buf.len() * 2],
            _ => return Account::Unknown,
        }
    }
}

/// `getpwuid_r` for this uid: the passwd file and whatever NSS adds (SSSD, LDAP).
pub fn account_of(uid: u32) -> Account {
    lookup_account(|buf| {
        // SAFETY: zeroed passwd is a valid out-parameter for getpwuid_r.
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: all pointers are live for the call; the buffer length is passed.
        let rc =
            unsafe { libc::getpwuid_r(uid, &mut pw, buf.as_mut_ptr().cast(), buf.len(), &mut out) };
        let name = (rc == 0 && !out.is_null()).then(|| {
            // SAFETY: pw_name points into `buf`, NUL terminated, alive here.
            unsafe { std::ffi::CStr::from_ptr(pw.pw_name) }
                .to_string_lossy()
                .into_owned()
        });
        (rc, name)
    })
}

/// Whether a process of `uid` may be ended as part of a crewmate's subuid range: only when the id is nobody's, or a crewmate's.
/// An id that belongs to a real account, and an id whose lookup failed, is never killed: a range that overlaps a person's uid
/// must never take that person's processes.
fn range_kill_allowed(uid: u32, account: impl Fn(u32) -> Account) -> bool {
    match account(uid) {
        Account::Nobody => true,
        Account::Named(n) => validate::slug_of(&n).is_ok(),
        Account::Unknown => false,
    }
}

/// SIGKILL every process whose uid is in `start..start + count`: the ids a crewmate's containers run as (its subuid range),
/// which a kill by the crewmate's own uid does not reach. Never a range that holds uid 0 or the caller's own user, and never a
/// process of an id that resolves to an account that is not a crewmate's.
pub fn kill_uid_range(start: u32, count: u32) -> io::Result<usize> {
    let end = start.saturating_add(count);
    if start == 0 || (start..end).contains(&atlas_core::sys::euid()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to kill a range that holds uid 0 or the caller's own user",
        ));
    }
    let me = std::process::id();
    let mut n = 0;
    for pid in pids_where(|u| (start..end).contains(&u) && range_kill_allowed(u, account_of))? {
        if pid != me && pid != 0 && pid <= i32::MAX as u32 && atlas_core::sys::force_kill(pid) {
            n += 1;
        }
    }
    Ok(n)
}

/// SIGKILL every process of `uid`; returns how many were signalled. Never uid 0, never the caller's own
/// user (a crewmate is never the helper's user; killing it would take down everything that user runs,
/// which on a CI runner is the runner itself), never our own pid.
pub fn kill_uid(uid: u32) -> io::Result<usize> {
    if uid == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to kill uid 0",
        ));
    }
    if uid == atlas_core::sys::euid() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to kill every process of the caller's own user",
        ));
    }
    let me = std::process::id();
    let mut n = 0;
    for pid in pids_of_uid(uid)? {
        if pid == me || pid == 0 || pid > i32::MAX as u32 {
            continue;
        }
        if atlas_core::sys::force_kill(pid) {
            n += 1;
        }
    }
    Ok(n)
}

/// Name of the group with this gid (`getgrgid_r`).
pub fn group_name(gid: u32) -> io::Result<String> {
    let mut buf = vec![0u8; 4096];
    // SAFETY: zeroed group is a valid out-parameter for getgrgid_r.
    let mut gr: libc::group = unsafe { std::mem::zeroed() };
    let mut out: *mut libc::group = std::ptr::null_mut();
    // SAFETY: all pointers are live for the call; the buffer length is passed.
    let rc =
        unsafe { libc::getgrgid_r(gid, &mut gr, buf.as_mut_ptr().cast(), buf.len(), &mut out) };
    if rc != 0 {
        return Err(io::Error::from_raw_os_error(rc));
    }
    if out.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no group with gid {gid}"),
        ));
    }
    // SAFETY: gr_name points into `buf`, NUL terminated, alive here.
    Ok(unsafe { std::ffi::CStr::from_ptr(gr.gr_name) }
        .to_string_lossy()
        .into_owned())
}

/// The crew user the helper serves, from the group of the socket it was given: the socket unit sets
/// `SocketGroup=<crew user>` (the group of `atlas-crew`, or of a migrated `atlas-bot`), so the group's
/// name is the user's. Returns `(user, uid)`.
///
/// The group is the one of the socket's FILE, found by the path it is bound to: systemd chowns that file, while
/// `fstat` on the descriptor it hands over is the kernel's own socket inode, owned by root.
pub fn crew_user_of_socket(l: &UnixListener) -> io::Result<(String, u32)> {
    use std::os::unix::fs::MetadataExt;
    let addr = l.local_addr()?;
    let path = addr.as_pathname().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "the helper's socket has no path in the file system",
        )
    })?;
    let gid = std::fs::metadata(path)?.gid();
    let name = group_name(gid)?;
    let ids = exec::lookup(&name)?;
    if ids.uid == 0 {
        // A socket group of root would serve root only; the helper refuses to start rather than
        // run with "the crew user" being nobody in particular.
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("the socket's group {name} is not a crew user"),
        ));
    }
    Ok((name, ids.uid))
}

/// Bind the helper's socket at `path` (mode 0660, replacing a stale file), for running a helper by
/// hand and for tests. Under systemd the socket comes in as fd 3 instead ([`listener_from_systemd`]).
pub fn bind(path: &std::path::Path) -> io::Result<UnixListener> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    Ok(l)
}

/// The socket systemd passed (`LISTEN_FDS=1`, fd 3, for this pid), if any.
pub fn listener_from_systemd() -> Option<UnixListener> {
    use std::os::fd::FromRawFd;
    let pid: u32 = std::env::var("LISTEN_PID").ok()?.parse().ok()?;
    let fds: i32 = std::env::var("LISTEN_FDS").ok()?.parse().ok()?;
    if pid != std::process::id() || fds < 1 {
        return None;
    }
    // SAFETY: systemd hands over fd 3 for this process (LISTEN_PID matched); nothing else owns it.
    Some(listener_from_fd(unsafe {
        std::os::fd::OwnedFd::from_raw_fd(3)
    }))
}

/// `fd` as the helper's listener, close-on-exec. systemd hands the socket over without it, and a descriptor the
/// helper holds is one every process it starts holds too: an agent, or a hook of a crewmate's repo, that kept
/// the listening socket could `accept()` hostd's requests (other crewmates' secrets, the GitHub token) or answer
/// them itself. Security review of the crew isolation, N1.
pub fn listener_from_fd(fd: std::os::fd::OwnedFd) -> UnixListener {
    // SAFETY: plain fcntl on an fd we own.
    unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    UnixListener::from(fd)
}

#[cfg(test)]
mod tests {
    // #1003: the spawn helper never builds a container daemon, whatever the owner's setting or an old state file says: both
    // container requests are answered with where they are served.
    #[test]
    fn the_spawn_helper_answers_the_container_requests_with_the_unit_that_serves_them() {
        let r = super::super::testing::rig();
        let who = atlas_core::sys::PeerCred {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        for req in [
            Request::ContainersUp {
                user: "atlas-cm-3f2a9c1e5b7d".into(),
            },
            Request::ContainersDown {
                user: "atlas-cm-3f2a9c1e5b7d".into(),
            },
        ] {
            let (resp, fd) = r.server.handle(who, 0, req);
            assert!(fd.is_none());
            let Response::Error { reason } = resp else {
                panic!("{resp:?}")
            };
            assert!(reason.contains("atlas-crew-containers"), "{reason}");
        }
    }

    use super::*;

    #[test]
    fn status_uid_reads_the_real_uid_not_the_effective_one() {
        let st = "Name:\tsleep\nUmask:\t0022\nUid:\t1001\t0\t0\t0\nGid:\t1001\t1001\t1001\t1001\n";
        assert_eq!(status_uid(st), Some(1001));
        assert_eq!(status_uid("Name:\tx\n"), None);
        assert_eq!(status_uid("Uid:\tnope\n"), None);
    }

    #[test]
    fn exit_code_maps_a_signal_death_like_a_shell() {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            exit_code(std::process::ExitStatus::from_raw(3 << 8)),
            Some(3)
        );
        assert_eq!(exit_code(std::process::ExitStatus::from_raw(9)), Some(137));
    }

    // Incident class: kill_uid runs as root. uid 0 and our own pid are never killed, whatever the
    // caller computed.
    // A container's processes run as ids of the crewmate's subuid range, not as the crewmate: `kill_uid_range` ends those, and
    // a process of a uid outside the range lives. Real uids, so this needs root: the processes switch uid after the fork.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root on Linux: runs processes as other uids (see docs/contributing.md)"]
    fn a_process_in_the_subuid_range_is_killed_and_one_outside_it_survives() {
        use std::os::unix::process::CommandExt;
        if atlas_core::sys::euid() != 0 {
            crate::crew::spawn::testing::skipped(format_args!("needs root"));
            return;
        }
        let as_uid = |uid: u32| {
            let mut c = std::process::Command::new("sleep");
            c.arg("60");
            // SAFETY: only async-signal-safe calls between fork and exec (setgid, setuid).
            unsafe {
                c.pre_exec(move || {
                    if libc::setgid(uid) != 0 || libc::setuid(uid) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            c.spawn().unwrap()
        };
        let base = super::super::netns::SUBID_BASE;
        let (mut inside_a, mut inside_b) = (as_uid(base + 69), as_uid(base + 65_535));
        let (mut below, mut above) = (as_uid(base - 1), as_uid(base + 65_536));
        let n = kill_uid_range(base, 65_536).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let ended = |c: &mut std::process::Child| {
            while std::time::Instant::now() < end {
                if c.try_wait().unwrap().is_some() {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            false
        };
        let (a, b) = (ended(&mut inside_a), ended(&mut inside_b));
        let survivors = (
            below.try_wait().unwrap().is_none(),
            above.try_wait().unwrap().is_none(),
        );
        for c in [&mut inside_a, &mut inside_b, &mut below, &mut above] {
            let _ = c.kill();
            let _ = c.wait();
        }
        assert!(n >= 2, "signalled {n}");
        assert!(a && b, "a process inside the range survived");
        assert_eq!(
            survivors,
            (true, true),
            "a process outside the range was killed"
        );
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn kill_uid_range_ends_what_runs_in_the_range_and_refuses_root_and_the_callers_own_user() {
        assert!(kill_uid_range(0, 10).is_err());
        let me = atlas_core::sys::euid();
        assert!(kill_uid_range(me.saturating_sub(5).max(1), 10).is_err());
        // A range above every user of this machine holds nothing: nothing of ours is signalled.
        let mut sibling = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        assert_eq!(kill_uid_range(0x7fff_0000, 65_536).unwrap(), 0);
        let alive = sibling.try_wait().unwrap().is_none();
        let _ = sibling.kill();
        let _ = sibling.wait();
        assert!(alive);
    }

    // F3: a range that overlaps a real account's uid must never take that account's processes; ids that resolve to nobody, and
    // to a crewmate, may be ended; an id whose lookup failed is not known to be free.
    #[test]
    fn a_range_kill_spares_the_ids_that_belong_to_real_accounts_or_cannot_be_looked_up() {
        let names = |u: u32| match u {
            1000 => Account::Named("alice".to_string()),
            1001 => Account::Named("atlas-cm-3f2a9c1e5b7d".to_string()),
            1003 => Account::Unknown,
            _ => Account::Nobody,
        };
        assert!(!range_kill_allowed(1000, names), "a person");
        assert!(range_kill_allowed(1001, names), "a crewmate");
        assert!(range_kill_allowed(1002, names), "nobody");
        assert!(
            !range_kill_allowed(1003, names),
            "the directory did not answer"
        );
    }

    // F3: a lookup that does not fit its buffer is retried bigger, and only a clean "no such entry" is nobody.
    #[test]
    fn an_nss_lookup_retries_a_small_buffer_and_treats_only_a_clean_miss_as_nobody() {
        let mut sizes = vec![];
        let got = lookup_account(|buf| {
            sizes.push(buf.len());
            if buf.len() < 16384 {
                (libc::ERANGE, None)
            } else {
                (0, Some("alice".into()))
            }
        });
        assert_eq!(got, Account::Named("alice".into()));
        assert_eq!(sizes, [4096, 8192, 16384]);
        assert_eq!(lookup_account(|_| (0, None)), Account::Nobody);
        assert_eq!(lookup_account(|_| (libc::ENOENT, None)), Account::Nobody);
        for errno in [libc::EIO, libc::EAGAIN, libc::ECONNREFUSED, libc::EINTR] {
            assert_eq!(
                lookup_account(|_| (errno, None)),
                Account::Unknown,
                "{errno}"
            );
        }
        // A buffer that never fits is given up on, not retried forever.
        assert_eq!(lookup_account(|_| (libc::ERANGE, None)), Account::Unknown);
    }

    #[test]
    fn kill_uid_never_touches_root_or_the_caller() {
        assert_eq!(kill_uid(0).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }

    // Incident (#223 CI, every plain Linux run): the test rig resolves a crewmate to the test's own uid,
    // so ending an isolated terminal (`Reap`) ran `kill_uid(runner)` and SIGKILLed every process of the
    // CI user: the Actions agent, cargo, nextest ("the hosted runner lost communication"). The caller's
    // own user is never a crewmate (the helper is root), so it is refused like uid 0, and nothing of
    // ours is signalled.
    #[test]
    fn kill_uid_refuses_the_callers_own_user_and_leaves_its_processes_alone() {
        let mut sibling = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let me = atlas_core::sys::euid();
        let r = kill_uid(me);
        let alive = sibling.try_wait().unwrap().is_none();
        let _ = sibling.kill();
        let _ = sibling.wait();
        assert_eq!(
            r.map_err(|e| e.kind()),
            Err(io::ErrorKind::InvalidInput),
            "kill_uid of our own user must be refused"
        );
        assert!(
            alive,
            "kill_uid of our own user killed one of our processes"
        );
    }

    // ---- the whole path: a real server on a socket, a real client, real fds and processes ----

    use super::super::client::is_unknown_session;
    #[cfg(target_os = "linux")]
    use super::super::protocol::GitReq;
    use super::super::protocol::{Mode, SpawnReq};
    use super::super::testing::{Rig, USER, rig as new_rig};
    use std::io::{Read, Write};

    /// The shared rig with one engine, `claude`: it reports on itself and then runs `$FAKE` (a shell
    /// snippet from the request's env) so each test chooses how the child behaves.
    fn rig() -> Rig {
        let r = new_rig();
        r.engine("claude", "echo started pid=$$\neval \"$FAKE\"");
        r
    }

    fn req(r: &Rig, mode: Mode, fake: &str) -> SpawnReq {
        SpawnReq {
            user: USER.into(),
            argv: vec!["claude".into()],
            env: [("FAKE".to_string(), fake.to_string())].into(),
            cwd: r.work().to_string_lossy().into_owned(),
            mode,
            cols: 80,
            rows: 24,
            task: None,
        }
    }

    // A client that is gone when the helper answers a spawn (its reply timeout passed, or it died) never learns the session:
    // the helper itself ends the process it started for it, or nothing would.
    #[test]
    fn a_spawn_whose_answer_cannot_be_delivered_ends_the_process_it_started() {
        let r = rig();
        // Prints nothing: the shared fake's banner would kill it with SIGPIPE on the closed socket, fix or not.
        r.engine("claude", "/bin/sleep 600");
        let (server_end, client_end) = std::os::unix::net::UnixStream::pair().unwrap();
        super::wire::send(&client_end, &Request::Spawn(req(&r, Mode::Pipe, "")), &[]).unwrap();
        drop(client_end);
        assert!(r.server.connection(server_end).is_err());
        let session = *r.server.sessions.lock().keys().next().expect("a session");
        let start = Instant::now();
        while !matches!(r.server.wait(session), Response::Exit { exited: true, .. }) {
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the process outlived the spawn whose answer nobody received"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn read_until(f: &mut std::fs::File, needle: &str) -> String {
        let mut out = String::new();
        let mut buf = [0u8; 4096];
        while !out.contains(needle) {
            match f.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => out.push_str(&String::from_utf8_lossy(&buf[..n])),
            }
        }
        out
    }

    // The contract hostd relies on: the master it gets back is the child's terminal, the pid it is
    // told is the child's, and the exit is reported with the code.
    #[test]
    fn a_pty_spawn_over_the_socket_returns_a_live_master_the_pid_and_the_exit_code() {
        let r = rig();
        let (sp, fd) = r
            .client
            .spawn(&req(&r, Mode::Pty, "read l; echo got=$l; exit 7"))
            .unwrap();
        let mut io = std::fs::File::from(fd);
        let out = read_until(&mut io, &format!("started pid={}", sp.pid));
        assert!(out.contains(&format!("started pid={}", sp.pid)), "{out}");
        io.write_all(b"hi\n").unwrap();
        let out = read_until(&mut io, "got=hi");
        assert!(out.contains("got=hi"), "{out}");
        assert_eq!(r.client.wait_exit(sp.session), Some(7));
        // An exit stays answerable.
        assert_eq!(r.client.wait(sp.session).unwrap(), (true, Some(7)));
    }

    #[test]
    fn a_running_session_reports_not_exited_until_it_ends() {
        let r = rig();
        let (sp, _fd) = r
            .client
            .spawn(&req(&r, Mode::Pipe, "/bin/sleep 30"))
            .unwrap();
        assert_eq!(r.client.wait(sp.session).unwrap(), (false, None));
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
        // 137 = 128 + SIGKILL: the same code a shell shows for a killed child.
        assert_eq!(r.client.wait_exit(sp.session), Some(137));
    }

    #[test]
    fn signals_reach_the_child_and_a_signal_to_an_ended_session_is_not_an_error() {
        let r = rig();
        let (sp, _fd) = r
            .client
            .spawn(&req(
                &r,
                Mode::Pipe,
                "trap 'exit 42' TERM; while :; do /bin/sleep 0.05; done",
            ))
            .unwrap();
        // The trap is installed once the script printed its banner; give the shell a moment.
        std::thread::sleep(Duration::from_millis(300));
        r.client
            .signal(sp.session, atlas_core::sys::SIGTERM)
            .unwrap();
        assert_eq!(r.client.wait_exit(sp.session), Some(42));
        // Signalling what already ended must not hit a recycled pid, and must not fail.
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
    }

    // Merging #200 with the engine launcher of #359: a cancelled turn must end what the engine started
    // (a tool, a dev server), as `TurnProc` does for the crew user with `kill(-pgid)`. Every spawn is
    // its own session (`setsid`), so the group is the tree; signalling one pid left the grandchild
    // running, and `Reap` is no substitute: it ends every process of the user, a concurrent terminal
    // agent of the same crewmate included.
    #[test]
    fn a_signal_reaches_the_whole_process_group_of_the_session_not_only_its_leader() {
        let r = rig();
        let pidfile = r.cm.join("tool.pid");
        let (sp, _fd) = r
            .client
            .spawn(&req(
                &r,
                Mode::Pipe,
                &format!(
                    "(/bin/sleep 600 & echo $! > {}; wait) &\nwait",
                    pidfile.display()
                ),
            ))
            .unwrap();
        let tool = loop {
            if let Ok(t) = std::fs::read_to_string(&pidfile)
                && let Ok(pid) = t.trim().parse::<i32>()
            {
                break pid;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(
            atlas_core::sys::pid_alive(tool as u32),
            "the tool is running"
        );
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
        r.client.wait_exit(sp.session);
        let start = Instant::now();
        // A killed process whose parent is gone is reaped by init at once; a zombie only waits for that.
        while start.elapsed() < atlas_core::scaling::HANG {
            let dead = std::fs::read_to_string(format!("/proc/{tool}/stat"))
                .map(|s| {
                    s.rsplit(')')
                        .next()
                        .is_some_and(|r| r.trim_start().starts_with('Z'))
                })
                // No /proc (macOS): kill(pid, 0) says whether the pid is still there.
                .unwrap_or_else(|_| !atlas_core::sys::pid_alive(tool as u32));
            if dead {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the tool process {tool} outlived the session's SIGKILL");
    }

    // #296 "degrade, never break": a helper with no cgroup to cap in (a Mac, no delegation, cgroup v1) still
    // spawns, says there is no cap and why, and an exit carries no OOM verdict.
    #[test]
    fn without_a_cgroup_the_helper_spawns_uncapped_and_says_why() {
        let r = rig();
        let st = r.client.memory_cap().unwrap();
        assert!(!st.available, "{st:?}");
        assert_eq!(st.reason.as_deref(), Some("tests run without a cgroup"));
        // Setting a cap changes nothing and answers the same, not an error.
        assert_eq!(r.client.set_memory_cap(1 << 30).unwrap(), st);
        let (sp, _fd) = r.client.spawn(&req(&r, Mode::Pipe, "exit 3")).unwrap();
        assert_eq!(r.client.wait_exit(sp.session), Some(3));
        assert_eq!(
            r.client.wait_oom(sp.session).unwrap(),
            (true, Some(3), None)
        );
    }

    #[test]
    fn a_signal_outside_the_list_is_refused_by_the_helper() {
        let r = rig();
        let (sp, _fd) = r
            .client
            .spawn(&req(&r, Mode::Pipe, "/bin/sleep 30"))
            .unwrap();
        let e = r
            .client
            .signal(sp.session, atlas_core::sys::SIGSTOP)
            .unwrap_err();
        assert!(e.to_string().contains("signal not allowed"), "{e}");
        assert_eq!(r.client.wait(sp.session).unwrap(), (false, None));
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
    }

    #[test]
    fn an_unknown_session_is_reported_as_such_for_every_session_request() {
        let r = rig();
        for e in [
            r.client.signal(999, atlas_core::sys::SIGTERM).unwrap_err(),
            r.client.wait(999).unwrap_err(),
            r.client.cwd(999).unwrap_err(),
        ] {
            assert!(is_unknown_session(&e), "{e}");
        }
        // wait_exit turns it into "stop waiting" (the caller watches the pid instead).
        assert_eq!(r.client.wait_exit(999), None);
    }

    #[test]
    fn a_pipe_spawn_is_a_socketpair_for_a_line_protocol() {
        let r = rig();
        let (sp, fd) = r
            .client
            .spawn(&req(&r, Mode::Pipe, "read l; echo echo=$l"))
            .unwrap();
        let mut io = std::fs::File::from(fd);
        io.write_all(b"ping\n").unwrap();
        let out = read_until(&mut io, "echo=ping");
        assert!(out.contains("echo=ping"), "{out}");
        assert_eq!(r.client.wait_exit(sp.session), Some(0));
    }

    // On macOS a socket whose last descriptor is the one in flight in an SCM_RIGHTS message loses its
    // data when the sender closes its copy before the receiver's recvmsg, and the peer (the child) is
    // already gone: the receiver reads EOF, whatever the child printed (a fast `claude` fake in CI
    // gave "no result JSON in output:" with exit 0). The helper must keep its end until hostd has it.
    #[test]
    fn what_a_fast_child_printed_survives_a_reply_that_is_read_late() {
        let r = rig();
        let conn = UnixStream::connect(r.client.path()).unwrap();
        let spawn = super::super::protocol::Request::Spawn(req(&r, Mode::Pipe, "echo printed"));
        wire::send(&conn, &spawn, &[]).unwrap();
        // The child is done (and its end closed) long before hostd reads the reply.
        std::thread::sleep(std::time::Duration::from_millis(700));
        let mut f = wire::recv::<super::super::protocol::Response>(&conn)
            .unwrap()
            .unwrap();
        let mut io = std::fs::File::from(f.fds.remove(0));
        let out = read_until(&mut io, "printed");
        assert!(
            out.contains("printed"),
            "the child's output was lost: {out:?}"
        );
    }

    // Security review 4, S-C: the egress rules were replayed at boot only, and `systemctl restart nftables` (Debian's
    // /etc/nftables.conf starts with `flush ruleset`) removed the table, so crewmates ran with no firewall until the next
    // boot. A spawn and a git request (a hook is crewmate code too) are refused while the table is missing.
    #[test]
    fn nothing_is_started_for_a_crewmate_while_the_firewall_table_is_missing() {
        let r = super::super::testing::rig_with_egress(|| {
            Err(io::Error::other(
                "the firewall table atlas_crew is not loaded",
            ))
        });
        r.engine("claude", "echo started");
        let e = r.client.spawn(&req(&r, Mode::Pipe, "true")).unwrap_err();
        assert!(e.to_string().contains("firewall table atlas_crew"), "{e}");
        assert!(r.server.sessions.lock().is_empty());
        #[cfg(target_os = "linux")]
        {
            let git = GitReq {
                user: USER.into(),
                args: vec!["status".into()],
                cwd: r.work().to_string_lossy().into_owned(),
                token: None,
                timeout_secs: 5,
            };
            let e = r.client.git(&git).unwrap_err();
            assert!(e.to_string().contains("firewall table atlas_crew"), "{e}");
        }
        // And with the table there, the same request runs (the rig's default).
        let ok = rig();
        ok.client.spawn(&req(&ok, Mode::Pipe, "true")).unwrap();
    }

    // N3 (and the old S-C): the check asks `nft` once and refuses on whichever table is missing, in namespace mode and out of it,
    // and says which one.
    #[test]
    fn the_firewall_check_is_one_nft_run_and_names_the_missing_table_in_both_modes() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("log");
        let tables = d.path().join("tables");
        let nft = d.path().join("nft");
        std::fs::write(
            &nft,
            format!(
                "#!/bin/sh\necho \"$*\" >> {}\n[ \"$1 $2\" = 'list tables' ] || exit 9\ncat {}\n",
                log.display(),
                tables.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&nft, std::fs::Permissions::from_mode(0o755)).unwrap();
        let state = |on: bool| {
            let p = d.path().join(format!("netns-{on}.json"));
            let s = super::super::netns::NetState {
                enabled: on,
                ..Default::default()
            };
            s.save(&p).unwrap();
            p
        };
        let (off, on) = (state(false), state(true));
        let check = |p: &std::path::Path| egress_loaded_via(nft.to_str().unwrap(), p);
        let calls = || {
            std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .count()
        };

        std::fs::write(&tables, "table inet atlas_crew\ntable ip atlas_crew_nat\n").unwrap();
        // Out of namespace mode the egress table is all there is to ask for.
        check(&off).unwrap();
        assert_eq!(calls(), 1, "one nft run per check");
        // In namespace mode the table of the veths is asked for too, in the same run.
        let e = check(&on).unwrap_err().to_string();
        assert!(e.contains("atlas_crew_net is not loaded"), "{e}");
        assert_eq!(calls(), 2);
        std::fs::write(
            &tables,
            "table inet atlas_crew\ntable inet atlas_crew_net\n",
        )
        .unwrap();
        check(&on).unwrap();
        assert_eq!(calls(), 3);
        // The egress table missing is refused in both modes.
        std::fs::write(&tables, "table inet atlas_crew_net\ntable inet other\n").unwrap();
        for p in [&off, &on] {
            let e = check(p).unwrap_err().to_string();
            assert!(
                e.contains("atlas_crew is not loaded") && e.contains("atlas-crew-egress"),
                "{e}"
            );
        }
        // A name that only starts like ours is not ours.
        std::fs::write(&tables, "table inet atlas_crew_x\n").unwrap();
        assert!(check(&off).is_err());
        // `nft` failing is a refusal too, never "loaded".
        let e = egress_loaded_via("/usr/bin/false", &off)
            .unwrap_err()
            .to_string();
        assert!(e.contains("cannot be listed"), "{e}");
    }

    // The real check: `nft list table inet atlas_crew` says no on a machine where nothing loaded it (a developer's, a CI
    // runner) and the refusal says what to do.
    #[test]
    fn the_real_check_names_the_unit_that_loads_the_table() {
        if let Err(e) = egress_loaded() {
            let t = e.to_string();
            assert!(
                t.contains("nft is not installed")
                    || t.contains("atlas-crew-egress")
                    || t.contains("Operation not permitted")
                    || t.contains("Permission denied"),
                "{t}"
            );
        }
    }

    // Refusals come back as errors and nothing is started: the validators run in the helper, not
    // only in the client.
    #[test]
    fn a_refused_spawn_is_an_error_reply_and_starts_nothing() {
        let r = rig();
        for tweak in [
            (|q: &mut SpawnReq| q.argv[0] = "sh".into()) as fn(&mut SpawnReq),
            |q| q.cwd = "/tmp".into(),
            |q| q.user = "root".into(),
            |q| {
                q.env.insert("LD_PRELOAD".into(), "/x.so".into());
            },
        ] {
            let mut q = req(&r, Mode::Pipe, "true");
            tweak(&mut q);
            let e = r.client.spawn(&q).unwrap_err();
            assert!(!e.to_string().is_empty());
        }
        assert!(r.server.sessions.lock().is_empty());
    }

    #[test]
    fn a_missing_engine_is_an_error_not_a_hang() {
        let r = rig();
        let mut q = req(&r, Mode::Pipe, "true");
        q.argv = vec!["codex".into()]; // the rig installs only `claude`
        let e = r.client.spawn(&q).unwrap_err();
        assert!(e.to_string().contains("codex is not installed"), "{e}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cwd_is_the_directory_the_child_is_in_now() {
        let r = rig();
        let (sp, mut_fd) = r
            .client
            .spawn(&req(&r, Mode::Pipe, "cd /tmp; echo cd; /bin/sleep 30"))
            .unwrap();
        let mut io = std::fs::File::from(mut_fd);
        read_until(&mut io, "cd\n");
        let now = r.client.cwd(sp.session).unwrap();
        assert_eq!(
            std::fs::canonicalize(now).unwrap(),
            std::fs::canonicalize("/tmp").unwrap()
        );
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
    }

    // The second lock: a peer that is not the crew user (or root) is dropped without a reply.
    #[test]
    fn a_user_that_is_not_the_crew_user_gets_nothing() {
        let r = rig();
        let me_uid = atlas_core::sys::euid();
        let s = Server::new(Config {
            crew_uid: me_uid.wrapping_add(1).max(1),
            ..r.server.config().clone()
        });
        // Root (uid 0) is always allowed, so this proves the refusal only when not running as root.
        if me_uid == 0 {
            return;
        }
        let (a, b) = UnixStream::pair().unwrap();
        let t = std::thread::spawn(move || s.connection(b));
        // The server may already have closed (it checks who we are before reading), so the send
        // can fail with EPIPE; what must never happen is a reply.
        let _ = wire::send(&a, &Request::Wait { session: 1 }, &[]);
        assert!(
            !matches!(wire::recv::<Response>(&a), Ok(Some(_))),
            "a stranger got a reply"
        );
        t.join().unwrap().unwrap();
    }

    #[test]
    fn exited_sessions_are_forgotten_after_a_while_and_running_ones_never() {
        let r = rig();
        let (done, _f1) = r.client.spawn(&req(&r, Mode::Pipe, "exit 0")).unwrap();
        let (live, _f2) = r
            .client
            .spawn(&req(&r, Mode::Pipe, "/bin/sleep 30"))
            .unwrap();
        assert_eq!(r.client.wait_exit(done.session), Some(0));
        r.server
            .reap_once(Instant::now() + KEEP_EXITED + Duration::from_secs(1));
        assert!(is_unknown_session(
            &r.client.wait(done.session).unwrap_err()
        ));
        assert_eq!(r.client.wait(live.session).unwrap(), (false, None));
        r.client
            .signal(live.session, atlas_core::sys::SIGKILL)
            .unwrap();
    }

    #[test]
    fn group_names_are_looked_up_and_an_unknown_gid_is_not_found() {
        assert!(!group_name(0).unwrap().is_empty());
        // Some gid with no group: macOS maps (gid_t)-2 to `nobody`, so look for one that is free.
        let free = (60_000u32..70_000)
            .find(|g| matches!(group_name(*g), Err(e) if e.kind() == io::ErrorKind::NotFound))
            .expect("no free gid in 60000..70000");
        assert_eq!(
            group_name(free).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    // The helper serves "the user named like the socket's group". A socket in root's group has no
    // crew user, and the helper must refuse to start instead of serving nobody in particular.
    #[test]
    fn a_socket_in_a_group_with_no_crew_user_is_refused() {
        let t = tempfile::tempdir().unwrap();
        let l = bind(&t.path().join("s.sock")).unwrap();
        // The socket belongs to our primary group, whose name is not a user of this machine (or is
        // a real user: either way the answer is a clean Ok or an error, never a panic or uid 0).
        match crew_user_of_socket(&l) {
            Ok((name, uid)) => assert!(uid != 0 && !name.is_empty()),
            Err(e) => assert!(
                matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ),
                "{e}"
            ),
        }
    }

    // Incident (found by the real-systemd end-to-end test): systemd chowns the socket's FILE to
    // `SocketGroup=`, but `fstat` on the fd it hands over is the kernel's own socket inode, owned by whoever
    // created it (root). The helper read root there and refused to start ("the socket's group root is not a
    // crew user"), so no crewmate user was ever created on a real server. The group is the file's.
    #[test]
    fn the_crew_user_is_read_from_the_socket_file_not_from_the_descriptor() {
        use std::os::unix::fs::MetadataExt;
        // A group of ours that is not our primary one: the file can be given to it without privileges.
        let primary = atlas_core::sys::egid();
        let mut groups = [0 as libc::gid_t; 64];
        let n = unsafe { libc::getgroups(groups.len() as i32, groups.as_mut_ptr()) };
        let Some(other) = groups[..n.max(0) as usize]
            .iter()
            .copied()
            .find(|g| *g != primary)
        else {
            eprintln!("skipped: this account has no group besides its primary one");
            return;
        };
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("s.sock");
        let l = bind(&path).unwrap();
        std::os::unix::fs::chown(&path, None, Some(other)).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().gid(), other);
        let want = group_name(other).unwrap();
        let primary_name = group_name(primary).unwrap();
        assert_ne!(
            want, primary_name,
            "the test needs two differently named groups"
        );
        // Whatever the answer for these groups (no user of that name here, usually), it must be about the
        // file's group.
        let said = match crew_user_of_socket(&l) {
            Ok((name, _)) => name,
            Err(e) => e.to_string(),
        };
        assert!(
            said.contains(&want) && !said.contains(&primary_name),
            "the group read is not the socket file's ({want}): {said}"
        );
    }

    // Security review of the crew isolation, S2: the helper's `PrivateTmp=` is one `/tmp` for every crewmate. Each
    // gets a `TMPDIR` of its own, `<crewmate dir>/tmp`, `0700`, made by the helper.
    #[cfg(target_os = "linux")]
    #[test]
    fn every_agent_gets_a_tmpdir_of_its_own_that_only_it_can_use() {
        let r = rig();
        let (_, fd) = r
            .client
            .spawn(&req(
                &r,
                Mode::Pipe,
                "echo tmp=$TMPDIR; PATH=/usr/bin:/bin; stat -c mode=%a $TMPDIR",
            ))
            .unwrap();
        let mut out = String::new();
        std::fs::File::from(fd).read_to_string(&mut out).ok();
        assert!(
            out.contains(&format!("tmp={}/tmp", r.cm.display())),
            "{out}"
        );
        assert!(out.contains("mode=700"), "{out}");
    }

    // Incident (security review of the crew isolation, N1): systemd hands over the listening socket as fd 3
    // without close-on-exec, and nothing set it, so every agent and every git hook of every crewmate held the
    // helper's `spawn.sock`: a hook that detaches keeps calling `accept()` and gets a share of hostd's requests
    // (other crewmates' spawns with their secrets, git requests with the GitHub token), or answers them itself.
    // The socket is made here the way systemd leaves it (close-on-exec cleared), adopted through the code the
    // helper runs at start, and what a spawned agent and a git hook see of their own descriptors is read from
    // `/proc` by the process itself (the real helper loop, real children).
    #[cfg(target_os = "linux")]
    #[test]
    fn the_listening_socket_systemd_hands_over_reaches_no_agent_and_no_git_hook() {
        use super::super::testing::{PROBE, systemd_listener};
        let r = rig();
        let t = tempfile::tempdir().unwrap();
        let (_listener, socket) = systemd_listener(t.path());

        let (_, fd) = r
            .client
            .spawn(&req(
                &r,
                Mode::Pipe,
                &format!("PATH=/usr/bin:/bin; exec bash -c '{PROBE}'"),
            ))
            .unwrap();
        let mut agent = String::new();
        std::fs::File::from(fd).read_to_string(&mut agent).ok();
        assert!(
            agent.contains("NoNewPrivs:\t1"),
            "the probe did not run in the agent: {agent}"
        );
        assert!(
            !agent.contains(&socket),
            "the agent holds the helper's listening socket:\n{agent}"
        );

        let probe = r.probe_repo();
        let out = r
            .client
            .git(&GitReq {
                user: USER.into(),
                args: vec!["status".into()],
                cwd: r.work().to_string_lossy().into_owned(),
                token: None,
                timeout_secs: 30,
            })
            .unwrap();
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        let hook = std::fs::read_to_string(probe).unwrap();
        assert!(
            hook.contains("NoNewPrivs:"),
            "the probe did not run in the hook: {hook}"
        );
        assert!(
            !hook.contains(&socket),
            "a git hook holds the helper's listening socket:\n{hook}"
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pids_of_uid_finds_our_own_process_and_not_a_uid_nobody_has() {
        let me = atlas_core::sys::uid();
        assert!(pids_of_uid(me).unwrap().contains(&std::process::id()));
        // 4294967294 is `(uid_t)-2`: never a real account.
        assert!(pids_of_uid(4_294_967_294).unwrap().is_empty());
    }

    // Shipped bug (#710): the leaf's `oom_kill` counter is one for every session of a crewmate, so with several tasks at
    // once a kill was reported as "ran out of memory" for each of them. Alone a session's kill stays exact; sessions that
    // ran at the same time say that the kill is the crewmate's.
    #[test]
    fn a_kill_is_exact_for_a_lone_session_and_shared_for_sessions_that_ran_together() {
        use super::super::testing::rig_with;
        let cap = 64u64 << 20;
        let r = rig_with(Memory::Verdict(cap));
        r.engine("claude", "echo started pid=$$\neval \"$FAKE\"");
        let kill = |r: &Rig, session: u64| {
            r.client.signal(session, atlas_core::sys::SIGKILL).unwrap();
            r.client.wait_exit(session);
            // The reaper collects the exit within 100 ms; `wait_oom` answers `exited` once it has.
            for _ in 0..50 {
                if let Ok((true, _, oom)) = r.client.wait_oom(session) {
                    return oom;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            panic!("the exit was never collected");
        };
        let sleeper = |r: &Rig| {
            r.client
                .spawn(&req(r, Mode::Pipe, "/bin/sleep 30"))
                .unwrap()
        };
        // Alone: exact.
        let (alone, _fd) = sleeper(&r);
        let oom = kill(&r, alone.session).expect("a SIGKILL under a verdict is an OOM kill");
        assert_eq!((oom.cap, oom.shared), (cap, false));
        // Two sessions of the same crewmate at once: both say shared, whichever started first.
        let (first, _f1) = sleeper(&r);
        let (second, _f2) = sleeper(&r);
        let a = kill(&r, first.session).unwrap();
        let b = kill(&r, second.session).unwrap();
        assert!(a.shared && b.shared, "{a:?} {b:?}");
        // A third, started after the others ended: alone again.
        let (later, _f3) = sleeper(&r);
        assert!(!kill(&r, later.session).unwrap().shared);
    }

    #[test]
    fn the_helper_says_what_it_can_apply_and_takes_limits_only_for_a_crewmate() {
        let r = rig();
        let c = r.client.controllers().unwrap();
        assert!(!c.cpu.available && !c.io.available, "{c:?}");
        assert!(c.cpu.reason.is_some());
        let limits = super::super::limits::Limits {
            cpu_max_pct: Some(200),
            ..Default::default()
        };
        // Without a cgroup nothing is written, and the answer says why.
        assert_eq!(r.client.set_user_limits(USER, limits).unwrap(), c);
        // Never a path: only a crewmate's user.
        let e = r.client.set_user_limits("root", limits).unwrap_err();
        assert!(
            e.to_string().contains("not a provisioned crewmate user"),
            "{e}"
        );
        let e = r.client.leaf_stats(USER).unwrap_err();
        assert!(e.to_string().contains("cgroups"), "{e}");
    }

    // The helper ends a heavy-queue holder only on proof. Here nothing can be proved (no queue, the test's own user is
    // never a crewmate), and the process that was named is left running.
    #[test]
    fn end_heavy_signals_nothing_it_cannot_prove() {
        let r = rig();
        let (sp, _fd) = r
            .client
            .spawn(&req(&r, Mode::Pipe, "/bin/sleep 30"))
            .unwrap();
        let e = r.client.end_heavy(USER, sp.pid, 0).unwrap_err();
        assert!(e.to_string().contains("refusing"), "{e}");
        assert_eq!(r.client.wait(sp.session).unwrap(), (false, None));
        for bad_user in ["root", "atlas-cm-../etc"] {
            assert!(r.client.end_heavy(bad_user, sp.pid, 0).is_err());
        }
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
    }

    // ---- #951: which task holds a loopback connection ----

    /// The task `t` of the rig's crewmate.
    #[cfg(target_os = "linux")]
    fn task_ref(t: &str) -> super::super::protocol::TaskRef {
        super::super::protocol::TaskRef {
            user: USER.into(),
            task: t.into(),
        }
    }

    /// A session of task `task` whose agent (a shell) starts a process that connects to `port` and holds the connection.
    /// `launch` is put in front of that process (`setsid`: it leaves the agent's process group, as a detached job does).
    #[cfg(target_os = "linux")]
    fn connecting(
        r: &Rig,
        task: &str,
        py: &str,
        port: u16,
        launch: &str,
    ) -> (super::super::client::Spawned, std::os::fd::OwnedFd) {
        let py_bin = py;
        let py = format!(
            "import socket,time; s=socket.create_connection(('127.0.0.1',{port})); time.sleep(120)"
        );
        let mut q = req(
            r,
            Mode::Pipe,
            &format!("{launch} {py_bin} -c \"{py}\" & wait"),
        );
        q.task = Some(task.into());
        r.client.spawn(&q).unwrap()
    }

    /// The client end of the connection that arrived at `listener`, with the local end.
    #[cfg(target_os = "linux")]
    fn accepted(
        l: &std::net::TcpListener,
    ) -> (
        std::net::TcpStream,
        std::net::SocketAddr,
        std::net::SocketAddr,
    ) {
        l.set_nonblocking(true).unwrap();
        let start = Instant::now();
        loop {
            match l.accept() {
                Ok((c, peer)) => {
                    c.set_nonblocking(false).unwrap();
                    let local = c.local_addr().unwrap();
                    return (c, peer, local);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    assert!(
                        start.elapsed() < atlas_core::scaling::HANG,
                        "nobody connected"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) => panic!("{e}"),
            }
        }
    }

    // The sibling case, with real processes: two tasks of one crewmate (one user), each with a connection to the same
    // listener. The kernel's table, then the parent chain, says which task each connection is.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_connection_is_the_task_whose_agent_its_process_descends_from() {
        let Some(py) = super::super::testing::tool("python3") else {
            return;
        };
        let r = rig();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (_t1, _f1) = connecting(&r, "t1", &py, port, "");
        let (_c1, peer1, local) = accepted(&l);
        let (_t2, _f2) = connecting(&r, "t2", &py, port, "");
        let (_c2, peer2, _) = accepted(&l);
        let found = |peer| r.client.peer_task(USER, peer, local).unwrap();
        // `peer` is the client end: the address hostd's `accept` reports as the peer of its end.
        let (a, b) = (found(peer1), found(peer2));
        assert_eq!((a.tasks, a.holders), (vec![task_ref("t1")], 1));
        assert_eq!((b.tasks, b.holders), (vec![task_ref("t2")], 1));
        assert_eq!(a.user.as_deref(), Some(USER));
        // Nothing connected from this port: no connection, nobody holds it.
        let nobody = r
            .client
            .peer_task(USER, "127.0.0.1:9".parse().unwrap(), local)
            .unwrap();
        assert_eq!(
            (nobody.holders, nobody.tasks.len(), nobody.user),
            (0, 0, None)
        );
    }

    // What the helper says when a lookup goes wrong (`Fault`), over the real protocol: out of time by a little is `Slow` (hostd asks
    // again), far past the budget and a flood of descriptors are errors (hostd refuses at once), and neither is `Busy`.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_lookup_out_of_time_by_a_little_says_slow_and_the_flood_budgets_say_error() {
        let Some(py) = super::super::testing::tool("python3") else {
            return;
        };
        let r = rig();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (_t1, _f1) = connecting(&r, "t1", &py, port, "");
        let (_c1, peer, local) = accepted(&l);
        let ask = |fault| {
            r.server.fault_lookups(1, fault);
            r.client.peer_task(USER, peer, local).unwrap_err()
        };
        let slow = ask(Fault::LateBy(Duration::from_millis(1)));
        assert!(super::super::client::is_slow(&slow), "{slow}");
        assert!(!super::super::client::is_busy(&slow));
        let far = ask(Fault::LateBy(peer_task::LOOKUP_TIME * 4));
        assert!(!super::super::client::is_slow(&far), "{far}");
        assert!(!super::super::client::is_busy(&far));
        assert!(far.to_string().contains("(time)"), "{far}");
        let fds = ask(Fault::NoDescriptors);
        assert!(!super::super::client::is_slow(&fds), "{fds}");
        assert!(!super::super::client::is_busy(&fds));
        assert!(fds.to_string().contains("descriptors"), "{fds}");
        // And with no fault the same lookup answers.
        let f = r.client.peer_task(USER, peer, local).unwrap();
        assert_eq!(f.tasks, vec![task_ref("t1")]);
    }

    // The leftover case: a job the task started in a session of its own survives the end of the task and keeps its
    // connection. Its parent died with the task, init adopted it: it descends from no live agent.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_an_ended_task_left_behind_is_held_by_no_task() {
        let (Some(py), Some(setsid)) = (
            super::super::testing::tool("python3"),
            super::super::testing::tool("setsid"),
        ) else {
            return;
        };
        let r = rig();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // `setsid ... &` leaves the agent's process group, as a detached background job does.
        let (sp, _fd) = connecting(&r, "t1", &py, port, &setsid);
        let (_c, peer, local) = accepted(&l);
        let live = r.client.peer_task(USER, peer, local).unwrap();
        assert_eq!(
            live.tasks,
            vec![task_ref("t1")],
            "while the task runs it is the task's"
        );
        // The task ends: its group is killed (what `launch::Session` does); the detached job is not in it.
        r.client
            .signal(sp.session, atlas_core::sys::SIGKILL)
            .unwrap();
        r.client.wait_exit(sp.session);
        let start = Instant::now();
        let gone = loop {
            let f = r.client.peer_task(USER, peer, local).unwrap();
            if f.tasks.is_empty() || start.elapsed() > atlas_core::scaling::HANG {
                break f;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(gone.tasks, vec![], "an ended task's leftover is no task's");
        assert_eq!(gone.holders, 1, "the leftover still holds the connection");
    }

    /// Kills a session's whole group when it goes out of scope, so a test that panics leaves nothing running.
    #[cfg(target_os = "linux")]
    struct EndsSession(super::super::client::Client, u64);

    #[cfg(target_os = "linux")]
    impl Drop for EndsSession {
        fn drop(&mut self) {
            let _ = self.0.signal(self.1, atlas_core::sys::SIGKILL);
            self.0.wait_exit(self.1);
        }
    }

    // The budget of one lookup on a busy hook path (Q58 of the design note): 20 ms with 200 processes of the
    // crewmate's user. The best of a few tries, so a loaded machine's one slow read is not the answer.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_lookup_with_two_hundred_processes_of_the_user_takes_under_twenty_milliseconds() {
        let (Some(py), Some(sleep)) = (
            super::super::testing::tool("python3"),
            super::super::testing::tool("sleep"),
        ) else {
            return;
        };
        let r = rig();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // 200 children of the agent that only exist, and the one that holds the connection.
        let mut q = req(
            &r,
            Mode::Pipe,
            &format!(
                "i=0; while [ $i -lt 200 ]; do {sleep} 120 & i=$((i+1)); done; {py} -c \"import socket,time; s=socket.create_connection(('127.0.0.1',{port})); time.sleep(120)\" & wait"
            ),
        );
        q.task = Some("t1".into());
        let (sp, _fd) = r.client.spawn(&q).unwrap();
        // The 200 sleepers must not outlive the test, a panic included: they would stay in `/proc` for two minutes, for the
        // lookup of every test that runs after this one (what a lookup costs is the processes of the whole machine).
        let _ends = EndsSession(r.client.clone(), sp.session);
        let (_c, peer, local) = accepted(&l);
        let best = (0..5)
            .map(|_| {
                let t = Instant::now();
                let f = r.client.peer_task(USER, peer, local).unwrap();
                assert_eq!(f.tasks, vec![task_ref("t1")]);
                t.elapsed()
            })
            .min()
            .unwrap();
        assert!(best < Duration::from_millis(20), "{best:?}");
    }

    // F3: at most `MAX_LOOKUPS` at once, whoever asks; one over is refused, and a place comes back when a lookup ends.
    #[test]
    fn the_helper_runs_a_bounded_number_of_lookups_at_once() {
        let n = AtomicUsize::new(0);
        let held: Vec<_> = (0..MAX_LOOKUPS)
            .map(|_| Slot::take(&n, MAX_LOOKUPS).unwrap())
            .collect();
        assert!(Slot::take(&n, MAX_LOOKUPS).is_none(), "one over the cap");
        assert_eq!(
            n.load(Ordering::SeqCst),
            MAX_LOOKUPS,
            "a refused one is not counted"
        );
        drop(held);
        assert_eq!(n.load(Ordering::SeqCst), 0);
        assert!(Slot::take(&n, MAX_LOOKUPS).is_some());
    }

    // F3: every process a crewmate runs has at most `NOFILE_LIMIT` open files, whatever the helper itself was started with.
    #[test]
    fn a_crewmates_processes_have_a_bounded_descriptor_limit() {
        let r = rig();
        let (_sp, fd) = r
            .client
            .spawn(&req(
                &r,
                Mode::Pipe,
                "echo soft=$(ulimit -Sn) hard=$(ulimit -Hn)",
            ))
            .unwrap();
        let mut out = String::new();
        std::fs::File::from(fd).read_to_string(&mut out).ok();
        let num = |k: &str| -> u64 {
            out.split_whitespace()
                .find_map(|w| w.strip_prefix(k))
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| panic!("{k} not in {out:?}"))
        };
        let (soft, hard) = (num("soft="), num("hard="));
        assert!(hard <= peer_task::NOFILE_LIMIT && soft <= hard, "{out}");
    }

    // A restart of the helper keeps answering for the tasks in flight (the agents keep running, `KillMode=process`),
    // and the file it keeps is written with no half file and no other readers.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_restarted_helper_still_knows_the_tasks_in_flight() {
        let Some(py) = super::super::testing::tool("python3") else {
            return;
        };
        let r = rig();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (_t, _f) = connecting(&r, "t1", &py, l.local_addr().unwrap().port(), "");
        let (_c, peer, local) = accepted(&l);
        let file = r.server.config().sessions_file.clone().unwrap();
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(&file).unwrap().permissions(),
        );
        assert_eq!(mode & 0o777, 0o600);
        // A new server on the same state file, as after a restart.
        let again = Server::new(r.server.config().clone());
        let (resp, _) = again.handle(
            Peer {
                uid: 0,
                gid: 0,
                pid: 1,
            },
            0,
            Request::PeerTask {
                user: USER.into(),
                peer,
                local,
            },
        );
        match resp {
            Response::PeerTask { tasks, .. } => assert_eq!(tasks, vec![task_ref("t1")]),
            other => panic!("{other:?}"),
        }
    }

    // A state file that cannot be read is ignored: the helper starts, and says so for hostd's audit.
    #[test]
    fn a_corrupt_state_file_is_ignored_and_reported_never_a_crash() {
        let r = rig();
        let bad = r
            .server
            .config()
            .sessions_file
            .clone()
            .unwrap()
            .with_extension("bad");
        std::fs::write(&bad, "{not json").unwrap();
        let s = Server::new(Config {
            sessions_file: Some(bad),
            ..r.server.config().clone()
        });
        let (resp, _) = s.handle(
            Peer {
                uid: 0,
                gid: 0,
                pid: 1,
            },
            0,
            Request::Version,
        );
        match resp {
            Response::Version { warnings, .. } => {
                assert!(
                    warnings.iter().any(|w| w.contains("ignoring")),
                    "{warnings:?}"
                );
            }
            other => panic!("{other:?}"),
        }
        // And a helper with a good file has nothing to say.
        let (resp, _) = r.server.handle(
            Peer {
                uid: 0,
                gid: 0,
                pid: 1,
            },
            0,
            Request::Version,
        );
        assert!(matches!(resp, Response::Version { warnings, .. } if warnings.is_empty()));
    }

    // #1004 (round 4, M3): the write sandbox is advertised, and a confined task spawned, only where the helper can give each task a cgroup
    // (`EndTask` ends all of it). Without cgroup v2 the helper does not say `write_sandbox` and refuses to start a task that has a
    // worktree of its own, instead of confining it and silently losing the end-of-task kill.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_helper_without_cgroups_does_not_advertise_the_sandbox_and_starts_no_confined_task() {
        if super::super::sandbox::abi().is_none() {
            crate::crew::spawn::testing::skipped(format_args!("no Landlock on this kernel"));
            return;
        }
        let with = rig();
        assert!(
            with.client
                .about()
                .unwrap()
                .caps
                .iter()
                .any(|c| c == super::super::protocol::CAP_WRITE_SANDBOX)
        );
        let without = super::super::testing::rig_with(Memory::Off(
            "the memory controller is not delegated".into(),
        ));
        let about = without.client.about().unwrap();
        assert!(
            !about
                .caps
                .iter()
                .any(|c| c == super::super::protocol::CAP_WRITE_SANDBOX),
            "{about:?}"
        );
        // The status names what is missing: here the cgroup (Landlock is there, the test returned above otherwise).
        assert!(
            about
                .caps
                .iter()
                .any(|c| c == super::super::protocol::CAP_NO_CGROUP)
                && !about
                    .caps
                    .iter()
                    .any(|c| c == super::super::protocol::CAP_NO_LANDLOCK),
            "{about:?}"
        );
        // The same request of a task in its own worktree is refused; the crewmate's own tree still starts.
        let tree = without.cm.join("tasks/t1");
        std::fs::create_dir_all(&tree).unwrap();
        let mut req = req(&without, Mode::Pipe, "true");
        req.cwd = tree.to_string_lossy().into_owned();
        let e = without.client.spawn(&req).expect_err("refused");
        assert!(e.to_string().contains("cgroup"), "{e}");
    }

    // #1004 (review of the EndTask fix, Low): the helper may spend longer than the 10 s every other reply is given on ending a task (the
    // gates' leaves and the task's cgroup each wait for their processes), and hostd gave up on it then: a slow end that succeeded left the
    // tree of a task whose processes were gone. hostd's call to `EndTask` waits for what the helper's one deadline allows.
    #[test]
    fn hostd_waits_for_a_slow_end_of_a_task_longer_than_an_ordinary_reply() {
        let r = rig();
        r.server.delay_end_task(Duration::from_secs(11));
        let started = std::time::Instant::now();
        r.client
            .end_task(USER, "t1")
            .expect("a slow end of a task is waited for");
        assert!(started.elapsed() >= Duration::from_secs(11));
    }

    // The capability hostd asks for before it sends `PeerTask`: advertised where the lookup can run.
    #[test]
    fn the_helper_advertises_peer_task_only_where_it_can_answer_it() {
        let r = rig();
        let about = r.client.about().unwrap();
        assert_eq!(
            about
                .caps
                .iter()
                .any(|c| c == super::super::protocol::CAP_PEER_TASK),
            cfg!(target_os = "linux"),
            "{about:?}"
        );
    }

    // A connection that is not between two IPv4 loopback addresses is refused before it is looked up.
    #[test]
    fn a_hook_connection_must_be_between_loopback_or_crewmate_network_addresses() {
        let r = rig();
        for (peer, local) in [
            ("10.0.0.1:5000", "127.0.0.1:47631"),
            ("127.0.0.1:5000", "192.168.1.2:47631"),
            ("[::1]:5000", "127.0.0.1:47631"),
            ("198.20.0.2:5000", "198.18.0.1:47631"),
            ("198.18.0.2:5000", "8.8.8.8:47631"),
        ] {
            let e = r
                .client
                .peer_task(USER, peer.parse().unwrap(), local.parse().unwrap())
                .unwrap_err();
            assert!(
                e.to_string().contains("198.18.0.0/15"),
                "{peer} {local}: {e}"
            );
        }
    }
}
