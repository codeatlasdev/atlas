//! Which task holds a loopback connection (issue #951).
//!
//! Every task of a crewmate runs as one Linux user with one hook token, so the pane key in a hook request is the
//! caller's own word. The kernel knows better: the spawn helper started each task's agent and labelled it
//! ([`Bound`]); a hook connection is a TCP socket whose client end the kernel knows with the uid and the inode of its
//! owner (asked of `NETLINK_SOCK_DIAG` by the exact 4-tuple, `atlas_core::sock_diag`, so the cost is that socket's and not
//! the table's; `/proc/net/tcp` is read only where the kernel cannot answer); the processes that hold that inode are in `/proc/<pid>/fd`. The task is the one such a process
//! **descends from**: its parent chain leads to the agent the helper started, while that agent is alive.
//!
//! Descent, not session or process group, because the engines do not agree: claude runs its hook commands each in a
//! session of its own, opencode starts its MCP server in one, codex uses process groups and a pty session, and omp
//! hosts MCP servers in a per-user daemon unless told not to (`PI_CONFIG_FILES`, see `engine::omp`). A parent chain
//! survives all of them. What it does not survive is what must not be served: a process whose parent died is adopted
//! by init, so a job a finished task left behind (or one that double-forked out of its tree) is nobody's.
//!
//! The pure parts (the table row, `/proc/<pid>/stat`, the walk up the parent chain, the state file) compile on every
//! Unix and are unit tested with a fake process table; reading `/proc` is Linux.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::protocol::TaskRef;

/// How far up a parent chain the walk goes (a process tree of an agent and its tools is a few levels deep).
const MAX_DEPTH: usize = 64;

/// The agent of one task, as the helper started it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bound {
    /// The pid of the process the helper spawned (the leader of the task's session).
    pub pid: u32,
    /// Its start time (`starttime` of `/proc/<pid>/stat`, clock ticks since boot): with the pid it names one
    /// process for good, so a recycled pid is not the task.
    pub start: u64,
    pub user: String,
    pub task: String,
}

impl Bound {
    pub fn task_ref(&self) -> TaskRef {
        TaskRef {
            user: self.user.clone(),
            task: self.task.clone(),
        }
    }
}

/// The leaders by pid.
pub type Table = HashMap<u32, Bound>;

/// What `/proc/<pid>/stat` says that matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stat {
    pub state: char,
    pub ppid: u32,
    pub start: u64,
}

/// `/proc/<pid>/stat`: `pid (comm) S ppid ... starttime ...`. `comm` may hold spaces and parentheses, so the fields
/// are counted from the last `)`.
pub fn parse_stat(text: &str) -> Option<Stat> {
    let rest = &text[text.rfind(')')? + 1..];
    let mut f = rest.split_whitespace();
    let state = f.next()?.chars().next()?;
    let ppid = f.next()?.parse().ok()?;
    // Fields 3 (state) and 4 (ppid) are taken; starttime is field 22: the 18th after the one that is next.
    let start = f.nth(17)?.parse().ok()?;
    Some(Stat { state, ppid, start })
}

/// The seam to the process table, so the walk is tested without processes.
pub trait Procs {
    fn stat(&self, pid: u32) -> Option<Stat>;
}

/// Whether `b`'s agent is still the process the helper started and has not ended (a zombie has).
pub fn alive(procs: &impl Procs, b: &Bound) -> bool {
    procs
        .stat(b.pid)
        .is_some_and(|s| s.start == b.start && !matches!(s.state, 'Z' | 'X'))
}

/// The live agent `pid` descends from (or is), `None` when its parent chain reaches init without meeting one: a
/// process that was left behind, or that is no task's.
pub fn leader_of<'a>(procs: &impl Procs, table: &'a Table, pid: u32) -> Option<&'a Bound> {
    let mut at = pid;
    // When the process below started: a parent never started after its child, so a pid recycled between reading a
    // `ppid` and reading the parent's `stat` (a process of another tree) ends the walk instead of joining the chain.
    let mut child_start: Option<u64> = None;
    for _ in 0..MAX_DEPTH {
        if let Some(b) = table.get(&at) {
            return (alive(procs, b) && child_start.is_none_or(|c| b.start <= c)).then_some(b);
        }
        let s = procs.stat(at)?;
        if s.ppid <= 1 || child_start.is_some_and(|c| s.start > c) {
            return None;
        }
        child_start = Some(s.start);
        at = s.ppid;
    }
    None
}

/// The most rows of a TCP table one lookup reads. The table is the kernel's for the whole network namespace and any crewmate
/// can `listen` on loopback without limit (the firewall filters packets, not `bind`), so a lookup stops here and is refused
/// rather than read a flood to its end (#951, M1 of the review). A server has some hundreds of rows.
pub const MAX_TABLE_ROWS: usize = 100_000;

/// The owner uid and socket inode of the TCP connection whose client end is `client` and whose server end is
/// `server`, read from `/proc/net/tcp` row by row (the fallback of [`connection_via`], where `sock_diag` is not available): it stops at the match, at [`MAX_TABLE_ROWS`] or at the budget's
/// deadline (an error: the caller refuses the lookup), and holds one row at a time. Only an ESTABLISHED row (`01`) counts:
/// one in SYN_SENT is what a socket bound to an address that is not its own (`IP_FREEBIND`) leaves, and one with inode 0
/// (TIME_WAIT) belongs to nobody.
pub fn socket_of(
    mut table: impl io::BufRead,
    client: SocketAddrV4,
    server: SocketAddrV4,
    budget: Budget,
) -> io::Result<Option<(u32, u64)>> {
    let over = |what: &str| io::Error::other(format!("the lookup went over its budget ({what})"));
    let mut line = String::new();
    let mut rows = 0usize;
    loop {
        line.clear();
        if table.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        rows += 1;
        if rows > budget.max_rows {
            return Err(over("table rows"));
        }
        if rows.is_multiple_of(64) && std::time::Instant::now() > budget.deadline {
            return Err(out_of_time());
        }
        if rows == 1 {
            continue; // the header
        }
        let mut f = line.split_whitespace();
        // sl, local, remote, state, tx:rx, tr:when, retrnsmt, uid, timeout, inode
        let (_, Some(l), Some(r), Some(st)) = (f.next(), f.next(), f.next(), f.next()) else {
            continue;
        };
        if st != "01" || addr_of(l) != Some(client) || addr_of(r) != Some(server) {
            continue;
        }
        let mut f = f.skip(3); // tx:rx, tr:when, retrnsmt
        let uid = f.next().and_then(|u| u.parse().ok());
        let inode = f
            .nth(1)
            .and_then(|i| i.parse::<u64>().ok())
            .filter(|i| *i != 0);
        if let (Some(uid), Some(inode)) = (uid, inode) {
            return Ok(Some((uid, inode)));
        }
    }
}

/// `0100007F:1F5F` of `/proc/net/tcp`: the address as a native-endian word, then the port.
fn addr_of(s: &str) -> Option<SocketAddrV4> {
    let (ip, port) = s.split_once(':')?;
    let ip = u32::from_str_radix(ip, 16).ok()?;
    Some(SocketAddrV4::new(
        Ipv4Addr::from(ip.to_ne_bytes()),
        u16::from_str_radix(port, 16).ok()?,
    ))
}

/// What the helper found out about one connection.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    /// The crewmate's user, when every live task found is of one.
    pub user: Option<String>,
    /// How many processes held the socket.
    pub holders: usize,
    /// The distinct live tasks they descend from.
    pub tasks: Vec<TaskRef>,
    /// How many descriptors were looked at to find the holders (not on the wire: for the tests and the budget).
    pub scanned: usize,
}

/// What one lookup may spend. A task's process can hold as many descriptors as its limit allows and the helper is root:
/// a lookup that runs past either is refused, never finished late (#951, F3 of the review).
#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub deadline: std::time::Instant,
    pub max_fds: usize,
    /// The rows of `/proc/net/tcp` it may read when the kernel cannot answer by the exact 4-tuple ([`MAX_TABLE_ROWS`]).
    pub max_rows: usize,
}

impl Budget {
    /// The helper's: [`LOOKUP_TIME`] from now and [`MAX_FDS_SCANNED`] descriptors.
    pub fn standard() -> Self {
        Self {
            deadline: std::time::Instant::now() + LOOKUP_TIME,
            max_fds: MAX_FDS_SCANNED,
            max_rows: MAX_TABLE_ROWS,
        }
    }
}

/// A lookup that ran past its [`Budget`] deadline. Not a verdict on the call: how long a read of `/proc` takes is the load of
/// the machine (a few milliseconds idle, a few hundred while a build or a test suite runs), so the helper answers it as busy
/// ([`is_out_of_time`]) and hostd asks again. The other budgets (rows, descriptors) are floods and stay errors.
#[derive(Debug)]
struct OutOfTime;

impl std::fmt::Display for OutOfTime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the lookup went over its budget (time)")
    }
}

impl std::error::Error for OutOfTime {}

fn out_of_time() -> io::Error {
    io::Error::other(OutOfTime)
}

/// Whether `e` is a lookup that ran out of time ([`OutOfTime`]).
pub fn is_out_of_time(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<OutOfTime>())
}

/// The time one lookup may take. Normal ones take a few milliseconds (Q58 of the design note asks for 20).
pub const LOOKUP_TIME: std::time::Duration = std::time::Duration::from_millis(250);
/// The descriptors one lookup may read the target of.
pub const MAX_FDS_SCANNED: usize = 65_536;
/// The descriptor limit the helper sets for every process of a crewmate (`exec`), the other half of the same bound.
pub const NOFILE_LIMIT: u64 = 65_536;

/// The tasks that hold the connection, given the processes that hold its socket.
pub fn tasks_of(procs: &impl Procs, table: &Table, holders: &[u32]) -> Found {
    let mut tasks: Vec<TaskRef> = Vec::new();
    for pid in holders {
        if let Some(b) = leader_of(procs, table, *pid) {
            let t = b.task_ref();
            if !tasks.contains(&t) {
                tasks.push(t);
            }
        }
    }
    let user = match tasks.as_slice() {
        [first, rest @ ..] if rest.iter().all(|t| t.user == first.user) => Some(first.user.clone()),
        _ => None,
    };
    Found {
        user,
        holders: holders.len(),
        tasks,
        scanned: 0,
    }
}

/// The state file: the agents the helper started, so a restart of the helper (the agents keep running,
/// `KillMode=process`) does not strand the tasks in flight.
#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    /// The boot these agents were started in: pids and start ticks mean nothing after a reboot, so a file of another boot
    /// is dropped (a recycled pid with the same start tick would otherwise pass for an agent).
    #[serde(default)]
    boot_id: String,
    #[serde(default)]
    sessions: Vec<Bound>,
}

/// `/proc/sys/kernel/random/boot_id` (empty where there is none: the comparison then never fails).
pub fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Read the state file. A missing file is an empty table; one that cannot be read or parsed is ignored and said so in
/// the warning (hostd audits it): a corrupt file must never stop the helper, and the tasks it described are refused
/// (fail closed) until their next turn.
pub fn load(path: &Path) -> (Table, Option<String>) {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return (Table::new(), None),
        Err(e) => {
            return (
                Table::new(),
                Some(format!("ignoring the session file {}: {e}", path.display())),
            );
        }
    };
    match serde_json::from_slice::<File>(&bytes) {
        Ok(f) if f.boot_id != boot_id() => (
            Table::new(),
            Some(format!(
                "ignoring the session file {}: it is from another boot",
                path.display()
            )),
        ),
        Ok(f) => (f.sessions.into_iter().map(|b| (b.pid, b)).collect(), None),
        Err(e) => (
            Table::new(),
            Some(format!("ignoring the session file {}: {e}", path.display())),
        ),
    }
}

/// Write the state file: atomically (a temporary file renamed over it), owner-only.
pub fn save(path: &Path, table: &Table) -> io::Result<()> {
    let mut sessions: Vec<&Bound> = table.values().collect();
    sessions.sort_by_key(|b| b.pid);
    let body =
        serde_json::to_vec(&serde_json::json!({ "boot_id": boot_id(), "sessions": sessions }))
            .map_err(io::Error::other)?;
    atlas_core::fs::write_atomic(path, &body, atlas_core::fs::Mode::Exact(0o600))
}

/// The real process table: `/proc`. Linux only.
pub struct Proc;

#[cfg(target_os = "linux")]
impl Procs for Proc {
    fn stat(&self, pid: u32) -> Option<Stat> {
        parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
    }
}

#[cfg(not(target_os = "linux"))]
impl Procs for Proc {
    fn stat(&self, _pid: u32) -> Option<Stat> {
        None
    }
}

/// The start time of `pid` now (what a [`Bound`] records).
pub fn start_of(pid: u32) -> Option<u64> {
    Proc.stat(pid).map(|s| s.start)
}

/// Keep only the agents that are still the process the helper started.
pub fn prune(table: &mut Table) {
    table.retain(|_, b| alive(&Proc, b));
}

/// Which tasks of crewmate `user` (uid `uid`) hold the connection `peer` made to `local`, from the kernel's tables. Only
/// that crewmate's agents' network views are read, and only a row of that uid counts, so what another crewmate does (a flood
/// of descriptors, a half-open row with an address that is not its own) never changes this crewmate's answer.
#[cfg(target_os = "linux")]
pub fn lookup(
    table: &Table,
    user: &str,
    uid: u32,
    peer: SocketAddrV4,
    local: SocketAddrV4,
    budget: Budget,
) -> io::Result<Found> {
    let mine: Table = table
        .values()
        .filter(|b| b.user == user && alive(&Proc, b))
        .map(|b| (b.pid, b.clone()))
        .collect();
    // The network view of each live agent of the crewmate, then the helper's own: the connection of a leftover whose task
    // has ended (no live agent is left to read it through) is in the helper's, unless the crewmate has a namespace of its
    // own, where it is not found and so refused all the same.
    let views: Vec<u32> = mine.keys().copied().chain([std::process::id()]).collect();
    let Some((row_uid, inode)) = connection_in_any_namespace(&views, peer, local, budget)? else {
        return Ok(Found::default());
    };
    if row_uid != uid {
        return Ok(Found::default());
    }
    let (holders, scanned) = holders_of(uid, inode, budget)?;
    let mut found = tasks_of(&Proc, &mine, &holders);
    found.scanned = scanned;
    Ok(found)
}

#[cfg(not(target_os = "linux"))]
pub fn lookup(
    _table: &Table,
    _user: &str,
    _uid: u32,
    _peer: SocketAddrV4,
    _local: SocketAddrV4,
    _budget: Budget,
) -> io::Result<Found> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "reading the sockets of another user needs /proc (Linux)",
    ))
}

/// The connection's owner and socket, looked up in the network namespace of each pid given (one lookup per namespace): a
/// crewmate in a namespace of its own (#968) has its sockets there, not in the helper's.
#[cfg(target_os = "linux")]
fn connection_in_any_namespace(
    pids: &[u32],
    peer: SocketAddrV4,
    local: SocketAddrV4,
    budget: Budget,
) -> io::Result<Option<(u32, u64)>> {
    connection_via(pids, peer, local, budget, &exact_in_namespace)
}

/// What asks the kernel for one connection by its exact 4-tuple in the network namespace of `pid` (`own`: the helper's own,
/// where no `setns` is needed). The cost is the one socket's, whatever the namespace holds (#1043).
#[cfg(target_os = "linux")]
type Exact<'a> =
    &'a dyn Fn(u32, bool, SocketAddrV4, SocketAddrV4, Budget) -> io::Result<Option<(u32, u64)>>;

/// [`connection_in_any_namespace`] with the exact lookup as a parameter. It is tried first, in every namespace; the kernel's
/// table of `/proc/net/tcp` is read (row cap and deadline apply) only where the kernel cannot answer it (`Unsupported`: no
/// `tcp_diag`, no netlink, a namespace this process may not join). Over its budget is an error, never a reason to read the table.
#[cfg(target_os = "linux")]
fn connection_via(
    pids: &[u32],
    peer: SocketAddrV4,
    local: SocketAddrV4,
    budget: Budget,
    exact: Exact<'_>,
) -> io::Result<Option<(u32, u64)>> {
    let mut seen = std::collections::HashSet::new();
    let own = std::fs::read_link("/proc/thread-self/ns/net").ok();
    for pid in pids {
        let ns = std::fs::read_link(format!("/proc/{pid}/ns/net")).ok();
        if !seen.insert(ns.clone()) {
            continue;
        }
        let in_own = ns.is_some() && ns == own;
        match exact(*pid, in_own, peer, local, budget) {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => continue,
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {}
            Err(e) => return Err(e),
        }
        let Ok(file) = std::fs::File::open(format!("/proc/{pid}/net/tcp")) else {
            continue;
        };
        if let Some(found) = socket_of(io::BufReader::new(file), peer, local, budget)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

#[cfg(target_os = "linux")]
fn exact_in_namespace(
    pid: u32,
    in_own: bool,
    peer: SocketAddrV4,
    local: SocketAddrV4,
    budget: Budget,
) -> io::Result<Option<(u32, u64)>> {
    let left = budget
        .deadline
        .saturating_duration_since(std::time::Instant::now());
    if left.is_zero() {
        return Err(out_of_time());
    }
    // The kernel's wait was bounded by what the budget had left: when it ran out and the deadline is indeed past, the lookup
    // is out of time (load, [`is_out_of_time`]), not a failure of the kernel's answer; a timeout before the deadline is not.
    let out_of_time_if_late = move |e: io::Error| {
        if e.kind() == io::ErrorKind::TimedOut && std::time::Instant::now() >= budget.deadline {
            out_of_time()
        } else {
            e
        }
    };
    let ask = move || {
        atlas_core::sock_diag::established_tcp4(peer, local, left)
            .map(|o| o.map(|o| (o.uid, o.inode)))
            .map_err(out_of_time_if_late)
    };
    if in_own {
        return ask();
    }
    // `setns` of another namespace needs `CAP_SYS_ADMIN` (the helper is root); without it the table is read instead.
    let ns = std::fs::File::open(format!("/proc/{pid}/ns/net"))
        .map_err(|e| io::Error::new(io::ErrorKind::Unsupported, e))?;
    super::netns::sys::in_namespace(&ns, ask).map_err(|e| {
        if e.raw_os_error() == Some(libc::EPERM) {
            io::Error::new(io::ErrorKind::Unsupported, e)
        } else {
            e
        }
    })
}

/// The pids of `uid` that hold socket `inode` open, and how many descriptors were looked at. Another user's `fd`
/// directory is readable by the helper only (`CAP_SYS_PTRACE`), which is why this is not done in hostd. Past the budget
/// (time, or descriptors read) it is an error: the caller refuses the request.
///
/// What a lookup costs is the work per process of the machine, so each process is let go as early as it can be: the owner
/// of `/proc/<pid>` comes from the directory entry (one `fstatat`, no file read), and `status` is read only where it can
/// change the answer. That owner is the process's effective uid (the directory is world-readable, so the dumpable flag, which
/// makes the files inside it root's, does not touch it: a process that cleared the flag is still its user's here). So:
/// - owned by the crewmate: its descriptors are read first, and its `Uid:` is confirmed only if it holds the socket (a read of
///   `status` per process was the larger half of the cost);
/// - owned by root: it may be a crewmate's process whose effective uid is root (real uid the crewmate's), so its `Uid:` is read
///   before its descriptors (I1 of the review: the owner is not the real uid);
/// - owned by anyone else: skipped. This is sound only for processes with euid == ruid, which `spawn_becoming` ensures by
///   setting `no_new_privs`: a crewmate process started without it (a setuid helper of a container daemon, say) that execs a
///   setuid binary owned by another non-root user would be missed here. Reviewed (#1116) as fail-closed: `status_uid` reads
///   the real uid, the only processes of a crewmate's daemon tree with euid != ruid are the setuid `newuidmap`/`newgidmap`
///   (which still show the crewmate's real uid), a container's sockets have a subuid owner and are refused, and a socket
///   `slirp4netns` holds descends from the containers helper, not from a bound agent, so it maps to no task. A holder
///   missed here becomes a refusal, never a wrong attribution.
#[cfg(target_os = "linux")]
fn holders_of(uid: u32, inode: u64, budget: Budget) -> io::Result<(Vec<u32>, usize)> {
    holders_with(uid, inode, budget, &real_uid)
}

#[cfg(target_os = "linux")]
fn real_uid(pid: u32) -> Option<u32> {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| super::server::status_uid(&s))
}

/// [`holders_of`] with the read of a process's real uid as a parameter.
#[cfg(target_os = "linux")]
fn holders_with(
    uid: u32,
    inode: u64,
    budget: Budget,
    real_uid: &dyn Fn(u32) -> Option<u32>,
) -> io::Result<(Vec<u32>, usize)> {
    use std::os::unix::fs::MetadataExt;
    let want = format!("socket:[{inode}]");
    let (mut out, mut scanned) = (vec![], 0usize);
    for e in std::fs::read_dir("/proc")?.flatten() {
        if std::time::Instant::now() > budget.deadline {
            return Err(out_of_time());
        }
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let Ok(owner) = e.metadata().map(|m| m.uid()) else {
            continue;
        };
        if owner != uid && owner != 0 {
            continue;
        }
        // Shown as root's: its `Uid:` tells whose it is, before its descriptors are read (most are the system's).
        if owner != uid && real_uid(pid) != Some(uid) {
            continue;
        }
        if !holds_socket(pid, want.as_bytes(), &mut scanned, budget)? {
            continue;
        }
        // Shown as the crewmate's: confirmed now, only for the few that hold the socket.
        if owner == uid && real_uid(pid) != Some(uid) {
            continue;
        }
        out.push(pid);
    }
    Ok((out, scanned))
}

/// Whether `pid` has a descriptor whose target is `want` (`socket:[inode]`); `scanned` counts the descriptors looked at.
/// A process that is gone or whose `fd` cannot be read holds nothing. The targets are read with `readlinkat` on the open
/// directory, which does not walk `/proc/<pid>/fd/<n>` again for each one.
#[cfg(target_os = "linux")]
fn holds_socket(pid: u32, want: &[u8], scanned: &mut usize, budget: Budget) -> io::Result<bool> {
    let over = |what: &str| io::Error::other(format!("the lookup went over its budget ({what})"));
    let Ok(path) = std::ffi::CString::new(format!("/proc/{pid}/fd")) else {
        return Ok(false);
    };
    // SAFETY: a NUL-terminated path; a descriptor that `fdopendir` takes is the stream's from then on, and is closed by
    // `closedir` below; one it refuses is closed here.
    let dir = unsafe {
        let fd = libc::open(
            path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        );
        if fd < 0 {
            return Ok(false);
        }
        let dir = libc::fdopendir(fd);
        if dir.is_null() {
            libc::close(fd);
            return Ok(false);
        }
        dir
    };
    let held = (|| {
        let mut buf = [0u8; 64];
        loop {
            // SAFETY: `dir` is open until `closedir`; the entry is read before the next call.
            let ent = unsafe { libc::readdir(dir) };
            if ent.is_null() {
                return Ok(false);
            }
            // SAFETY: `d_name` of a returned entry is NUL-terminated.
            let name = unsafe { std::ffi::CStr::from_ptr((*ent).d_name.as_ptr()) };
            if name.to_bytes().first() == Some(&b'.') {
                continue; // `.` and `..` (a descriptor's name is its number)
            }
            *scanned += 1;
            if *scanned > budget.max_fds {
                return Err(over("descriptors"));
            }
            if scanned.is_multiple_of(256) && std::time::Instant::now() > budget.deadline {
                return Err(out_of_time());
            }
            // SAFETY: `dir` is open, `name` is NUL-terminated and `buf` has the room it is told.
            let n = unsafe {
                libc::readlinkat(
                    libc::dirfd(dir),
                    name.as_ptr(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                )
            };
            if usize::try_from(n).is_ok_and(|n| &buf[..n] == want) {
                return Ok(true);
            }
        }
    })();
    // SAFETY: `dir` is open and not used again.
    unsafe { libc::closedir(dir) };
    held
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A process table of `(pid, ppid, state, start)`.
    struct Fake(Vec<(u32, u32, char, u64)>);

    impl Procs for Fake {
        fn stat(&self, pid: u32) -> Option<Stat> {
            self.0
                .iter()
                .find(|p| p.0 == pid)
                .map(|&(_, ppid, state, start)| Stat { state, ppid, start })
        }
    }

    fn bound(pid: u32, start: u64, task: &str) -> Bound {
        Bound {
            pid,
            start,
            user: "atlas-cm-3f2a9c1e5b7d".into(),
            task: task.into(),
        }
    }

    fn table(bs: &[Bound]) -> Table {
        bs.iter().map(|b| (b.pid, b.clone())).collect()
    }

    // A real line of `/proc/<pid>/stat` (comm with spaces and a closing parenthesis in it).
    #[test]
    fn a_stat_line_is_read_from_the_last_parenthesis() {
        let line = "4242 (my (odd) cmd) S 1337 4242 4242 0 -1 4194560 1 0 0 0 0 0 0 0 20 0 1 0 98765 1000 100 18446744073709551615 0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0";
        assert_eq!(
            parse_stat(line),
            Some(Stat {
                state: 'S',
                ppid: 1337,
                start: 98765
            })
        );
        for bad in ["", "1 (x", "1 (x) S", "1 (x) S 2 3 4"] {
            assert_eq!(parse_stat(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_connection_row_gives_its_owner_and_socket() {
        let t = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   \
                 0: 0100007F:1F5F 00000000:0000 0A 00000000:00000000 00:00000000 00000000   991        0 20844 1 0\n   \
                 1: 0100007F:C350 0100007F:1F5F 01 00000000:00000000 00:00000000 00000000   995        0 777 1 0\n   \
                 2: 0100007F:C351 0100007F:1F5F 06 00000000:00000000 03:00000000 00000000     0        0 0 3 0\n";
        let sa = |p| SocketAddrV4::new(Ipv4Addr::LOCALHOST, p);
        let find = |c, s| socket_of(t.as_bytes(), c, s, Budget::standard()).unwrap();
        assert_eq!(find(sa(0xC350), sa(0x1F5F)), Some((995, 777)));
        // TIME_WAIT: no owner, no socket.
        assert_eq!(find(sa(0xC351), sa(0x1F5F)), None);
        // The server's own end is another row, and a port that is not in the table is none.
        assert_eq!(find(sa(0x1F5F), sa(0)), None);
        assert_eq!(find(sa(1), sa(0x1F5F)), None);
    }

    // The task is the live agent a process descends from, however deep, and wherever its own session is.
    #[test]
    fn a_descendant_is_its_agents_task_at_any_depth() {
        let p = Fake(vec![
            (100, 1, 'S', 10),   // the agent of t1, spawned by the helper
            (200, 100, 'S', 20), // its MCP server
            (300, 200, 'S', 30), // a tool of that
            (400, 1, 'S', 40),   // the agent of t2
        ]);
        let t = table(&[bound(100, 10, "t1"), bound(400, 40, "t2")]);
        for pid in [100, 200, 300] {
            assert_eq!(leader_of(&p, &t, pid).map(|b| b.task.as_str()), Some("t1"));
        }
        assert_eq!(leader_of(&p, &t, 400).unwrap().task, "t2");
    }

    // Sibling impersonation and leftovers: no live agent above the process, no task.
    #[test]
    fn a_process_that_left_its_agents_tree_or_whose_agent_ended_is_nobodys() {
        let p = Fake(vec![
            (100, 1, 'S', 10),
            (200, 1, 'S', 20), // a job t1 left running: its parent died, init adopted it
            (500, 100, 'S', 50),
            (600, 700, 'S', 60), // parent chain broken by a process that is gone
            (900, 800, 'Z', 90), // the agent of an ended task, not yet collected
            (950, 900, 'S', 95),
        ]);
        let t = table(&[bound(100, 10, "t1"), bound(900, 90, "t3")]);
        assert_eq!(leader_of(&p, &t, 200), None, "adopted by init");
        assert_eq!(leader_of(&p, &t, 600), None, "chain broken");
        assert_eq!(leader_of(&p, &t, 4242), None, "no such process");
        assert_eq!(leader_of(&p, &t, 900), None, "its agent has ended (zombie)");
        assert_eq!(
            leader_of(&p, &t, 950),
            None,
            "below an agent that has ended"
        );
        assert!(leader_of(&p, &t, 500).is_some());
    }

    // A recycled pid is not the task, and neither is an agent that is gone.
    #[test]
    fn a_pid_that_now_belongs_to_another_process_is_not_the_agent() {
        let p = Fake(vec![(100, 1, 'S', 11), (200, 100, 'S', 20)]);
        let t = table(&[bound(100, 10, "t1"), bound(555, 5, "gone")]);
        assert_eq!(leader_of(&p, &t, 200), None, "pid 100 started later");
        assert_eq!(leader_of(&p, &t, 555), None, "no such process");
    }

    #[test]
    fn a_parent_loop_ends_the_walk() {
        let p = Fake(vec![(10, 20, 'S', 1), (20, 10, 'S', 2)]);
        assert_eq!(leader_of(&p, &Table::new(), 10), None);
    }

    #[test]
    fn the_holders_of_a_socket_name_their_distinct_live_tasks() {
        let p = Fake(vec![
            (100, 1, 'S', 10),
            (200, 100, 'S', 20),
            (300, 100, 'S', 30),
            (400, 1, 'S', 40),
            (450, 400, 'S', 45),
            (600, 1, 'S', 60), // a leftover that also holds it
        ]);
        let t = table(&[bound(100, 10, "t1"), bound(400, 40, "t2")]);
        let one = tasks_of(&p, &t, &[200, 300]);
        assert_eq!(one.holders, 2);
        assert_eq!(one.tasks, [bound(100, 10, "t1").task_ref()]);
        assert_eq!(one.user.as_deref(), Some("atlas-cm-3f2a9c1e5b7d"));
        // A socket passed between tasks is shared: two tasks, so the caller refuses it.
        assert_eq!(tasks_of(&p, &t, &[200, 450]).tasks.len(), 2);
        // Held only by a leftover: held, but by no task.
        let left = tasks_of(&p, &t, &[600]);
        assert_eq!((left.holders, left.tasks.len(), left.user), (1, 0, None));
        assert_eq!(tasks_of(&p, &t, &[]), Found::default());
    }

    #[test]
    fn the_state_file_round_trips_is_private_and_a_corrupt_one_is_ignored_with_a_warning() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(".sessions");
        let t = table(&[bound(100, 10, "t1"), bound(400, 40, "t2")]);
        save(&path, &t).unwrap();
        assert_eq!(load(&path), (t.clone(), None));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // Rewritten in place, never half a file: no temporary file is left.
        save(&path, &table(&[bound(100, 10, "t1")])).unwrap();
        assert_eq!(load(&path).0.len(), 1);
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
        for junk in ["", "{", "[1,2]", "{\"sessions\": 7}", "\u{0}\u{1}"] {
            std::fs::write(&path, junk).unwrap();
            let (t, warn) = load(&path);
            assert!(t.is_empty(), "{junk:?}");
            assert!(warn.is_some_and(|w| w.contains("ignoring")), "{junk:?}");
        }
        // Missing: an empty table and nothing to say.
        assert_eq!(
            load(&d.path().join("nope")),
            (Table::new(), None),
            "a first start has no file"
        );
    }

    // F5: a parent never started after its child. A pid recycled between reading a `ppid` and the parent's `stat` is a
    // process of another tree that started later: the walk ends there instead of joining the agent's chain.
    #[test]
    fn a_parent_that_started_after_its_child_ends_the_walk() {
        let p = Fake(vec![
            (100, 1, 'S', 10),   // the agent
            (200, 100, 'S', 20), // its child
            (300, 200, 'S', 30), // a grandchild whose `ppid` now names a recycled 200 that started at 99
            (210, 100, 'S', 99), // (the recycled 200, as a separate entry for the fake)
        ]);
        let t = table(&[bound(100, 10, "t1")]);
        assert!(leader_of(&p, &t, 300).is_some(), "control: the real chain");
        // The grandchild started at 30; its "parent" started at 99, later: not a parent.
        let p = Fake(vec![
            (100, 1, 'S', 10),
            (300, 200, 'S', 30),
            (200, 100, 'S', 99),
        ]);
        assert_eq!(leader_of(&p, &t, 300), None);
        // An agent that started after the process below it is no ancestor either.
        let p = Fake(vec![(100, 1, 'S', 50), (300, 100, 'S', 30)]);
        let t = table(&[bound(100, 50, "t1")]);
        assert_eq!(leader_of(&p, &t, 300), None);
    }

    // F4: only an ESTABLISHED row is the connection: a SYN_SENT row (`IP_FREEBIND` with an address that is not the
    // socket's own) and a TIME_WAIT one are not.
    #[test]
    fn only_an_established_row_is_the_connection() {
        let row = |st: &str, uid: u32, inode: u64| {
            format!(
                "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:C350 0100007F:1F5F {st} 00000000:00000000 00:00000000 00000000   {uid}        0 {inode} 1 0\n"
            )
        };
        let sa = |p| SocketAddrV4::new(Ipv4Addr::LOCALHOST, p);
        assert_eq!(
            socket_of(
                row("01", 995, 7).as_bytes(),
                sa(0xC350),
                sa(0x1F5F),
                Budget::standard()
            )
            .unwrap(),
            Some((995, 7))
        );
        for st in ["02", "03", "04", "05", "06", "0A"] {
            assert_eq!(
                socket_of(
                    row(st, 995, 7).as_bytes(),
                    sa(0xC350),
                    sa(0x1F5F),
                    Budget::standard()
                )
                .unwrap(),
                None,
                "{st}"
            );
        }
    }

    // F5: a file of another boot describes processes that are gone: dropped, and said.
    #[test]
    fn a_state_file_of_another_boot_is_dropped_with_a_warning() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join(".sessions");
        let t = table(&[bound(100, 10, "t1")]);
        save(&path, &t).unwrap();
        assert_eq!(load(&path).0.len(), 1, "same boot");
        let mut v: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        v["boot_id"] = "another-boot".into();
        std::fs::write(&path, v.to_string()).unwrap();
        let (table, warn) = load(&path);
        assert!(table.is_empty());
        assert!(warn.is_some_and(|w| w.contains("another boot")));
    }

    // The budget of one lookup on a busy hook path (Q58 of the design note): what it costs is the work per process of the
    // machine, so a process of the crewmate that does not hold the socket costs a look at its descriptors and no read of its
    // `status` (that read was the larger half of the cost). Counted, not timed: how long it takes is the machine's load.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_lookup_reads_the_status_of_no_idle_process_of_the_user() {
        use std::os::fd::AsRawFd;
        struct Sleepers(Vec<std::process::Child>);
        impl Drop for Sleepers {
            fn drop(&mut self) {
                for c in &mut self.0 {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
        }
        let Some(sleep) = super::super::testing::tool("sleep") else {
            return;
        };
        let mut idle = Sleepers(vec![]);
        for _ in 0..200 {
            idle.0.push(
                std::process::Command::new(&sleep)
                    .arg("120")
                    .spawn()
                    .unwrap(),
            );
        }
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let held = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let link = std::fs::read_link(format!("/proc/self/fd/{}", held.as_raw_fd())).unwrap();
        let inode = link
            .to_str()
            .and_then(|t| t.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok())
            .unwrap();
        let read = std::cell::RefCell::new(std::collections::HashSet::new());
        let budget = Budget {
            deadline: std::time::Instant::now() + atlas_core::scaling::HANG,
            max_fds: usize::MAX,
            max_rows: MAX_TABLE_ROWS,
        };
        let (holders, scanned) = holders_with(atlas_core::sys::euid(), inode, budget, &|pid| {
            read.borrow_mut().insert(pid);
            real_uid(pid)
        })
        .unwrap();
        assert!(holders.contains(&std::process::id()), "{holders:?}");
        assert!(scanned >= idle.0.len(), "they were looked at: {scanned}");
        let read = read.borrow();
        let paid: Vec<u32> = idle
            .0
            .iter()
            .map(|c| c.id())
            .filter(|p| read.contains(p))
            .collect();
        assert!(paid.is_empty(), "status read for idle processes: {paid:?}");
    }

    // F3, with the real /proc: a flood of descriptors cannot make a lookup cost more than its budget, and costs a user other
    // than the flooder nothing. The flooder is a child process (not this test process: its descriptors are shared with
    // every test running beside it).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_flood_of_descriptors_is_refused_and_costs_another_user_nothing() {
        use std::io::Read;
        let me = atlas_core::sys::euid();
        let Some(py) = super::super::testing::tool("python3") else {
            return;
        };
        let mut flooder = std::process::Command::new(py)
            .args([
                "-c",
                "import os,time\nfor _ in range(500): os.dup(0)\nprint('ready', flush=True)\ntime.sleep(60)",
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = flooder.stdout.take().unwrap();
        let mut buf = [0u8; 6];
        out.read_exact(&mut buf).unwrap();
        let held = std::fs::read_dir(format!("/proc/{}/fd", flooder.id()))
            .unwrap()
            .count();
        assert!(held > 400, "the flooder holds {held}");
        // An inode no descriptor names, so every descriptor of the user is read until the budget says stop.
        let nobody = u64::MAX;
        let budget = |fds| Budget {
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(30),
            max_fds: fds,
            max_rows: MAX_TABLE_ROWS,
        };
        let e = holders_of(me, nobody, budget(held / 2)).unwrap_err();
        assert!(e.to_string().contains("budget"), "{e}");
        assert!(
            !is_out_of_time(&e),
            "a flood of descriptors is no load: {e}"
        );
        let late = Budget {
            deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
            max_fds: usize::MAX,
            max_rows: MAX_TABLE_ROWS,
        };
        assert!(is_out_of_time(&holders_of(me, nobody, late).unwrap_err()));
        // Another user: none of the flooder's descriptors are read, so the flood is not felt.
        let (holders, scanned) =
            holders_of(me.wrapping_add(1), nobody, budget(MAX_FDS_SCANNED)).unwrap();
        assert_eq!((holders.len(), scanned), (0, 0));
        let _ = flooder.kill();
        let _ = flooder.wait();
    }

    // I1, with the real /proc: the owner of `/proc/<pid>` is the effective uid, not the real one the crewmate is known by. A
    // holder that cleared its dumpable flag (still its user's there), and one whose effective uid is root and real uid the
    // crewmate's (shown as root's), are both found. Needs root (the holders run as another uid): the root tests job.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root on Linux: runs processes as another uid (see docs/contributing.md)"]
    fn a_holder_is_found_by_its_real_uid_whatever_its_effective_uid_or_dumpable_flag() {
        use std::io::BufRead;
        use std::os::unix::fs::MetadataExt;
        use std::os::unix::process::CommandExt;
        if atlas_core::sys::euid() != 0 {
            crate::crew::spawn::testing::skipped(format_args!("needs root"));
            return;
        }
        let Some(py) = super::super::testing::tool("python3") else {
            return;
        };
        const CREWMATE: u32 = 65_433;
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // (the effective uid it runs with, whether it clears the dumpable flag)
        for (euid, clears_dumpable) in [(CREWMATE, true), (0, false)] {
            let flag = if clears_dumpable {
                "ctypes.CDLL(None).prctl(4,0,0,0,0)"
            } else {
                "0"
            };
            let mut c = std::process::Command::new(&py);
            c.args([
                "-c",
                &format!(
                    "import ctypes,os,socket,time\n{flag}\ns=socket.create_connection(('127.0.0.1',{port}))\nprint(os.fstat(s.fileno()).st_ino,flush=True)\ntime.sleep(60)"
                ),
            ])
            .stdout(std::process::Stdio::piped());
            // SAFETY: only async-signal-safe calls between fork and exec (setresgid, setresuid).
            unsafe {
                c.pre_exec(move || {
                    if libc::setresgid(CREWMATE, CREWMATE, CREWMATE) != 0
                        || libc::setresuid(CREWMATE, euid, euid) != 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let mut holder = c.spawn().unwrap();
            let mut line = String::new();
            io::BufReader::new(holder.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            let inode: u64 = line.trim().parse().unwrap_or_else(|_| panic!("{line:?}"));
            let shown = std::fs::metadata(format!("/proc/{}", holder.id()))
                .unwrap()
                .uid();
            let found = holders_of(CREWMATE, inode, Budget::standard());
            let _ = holder.kill();
            let _ = holder.wait();
            assert_eq!(shown, euid, "/proc/<pid> is owned by the effective uid");
            assert_eq!(found.unwrap().0, vec![holder.id()], "euid {euid}");
        }
    }

    /// A `/proc/net/tcp` of `n` listening loopback sockets (what a crewmate that `listen`s without limit leaves), then the
    /// connection looked for, as a reader that makes its rows as they are read (a table that size is not built in memory).
    struct Flood {
        left: usize,
        buf: std::collections::VecDeque<u8>,
        header: bool,
        tail: Option<String>,
    }

    impl Flood {
        fn new(n: usize, tail: Option<String>) -> Self {
            Self {
                left: n,
                buf: Default::default(),
                header: true,
                tail,
            }
        }
    }

    impl io::Read for Flood {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            if self.buf.is_empty() {
                if std::mem::take(&mut self.header) {
                    self.buf.extend(b"  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n");
                } else if self.left > 0 {
                    self.left -= 1;
                    let row = format!(
                        "{:4}: 0100007F:{:04X} 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1001        0 {} 1 0\n",
                        self.left,
                        self.left % 65536,
                        1000 + self.left
                    );
                    self.buf.extend(row.as_bytes());
                } else if let Some(t) = self.tail.take() {
                    self.buf.extend(t.as_bytes());
                }
            }
            let n = out.len().min(self.buf.len());
            for b in out.iter_mut().take(n) {
                *b = self.buf.pop_front().unwrap();
            }
            Ok(n)
        }
    }

    // M1: the table is shared by every crewmate and one can fill it. A lookup reads it row by row and stops at the row cap or
    // the deadline, refused (an error), instead of reading to the end: another crewmate's lookup is refused after the deadline
    // at the latest and never waits for the flood. (The rows are made as they are read: a million of them are not in memory.)
    #[test]
    fn a_flood_of_listening_sockets_is_read_only_up_to_the_row_cap_and_the_deadline() {
        let sa = |p| SocketAddrV4::new(Ipv4Addr::LOCALHOST, p);
        let wanted = "   9: 0100007F:C350 0100007F:1F5F 01 00000000:00000000 00:00000000 00000000   995        0 777 1 0\n".to_string();
        // Cap: a table over MAX_TABLE_ROWS is refused whatever the deadline.
        let r = std::io::BufReader::new(Flood::new(MAX_TABLE_ROWS * 4, Some(wanted.clone())));
        let far = Budget {
            deadline: std::time::Instant::now() + std::time::Duration::from_secs(60),
            max_fds: usize::MAX,
            max_rows: MAX_TABLE_ROWS,
        };
        let t = std::time::Instant::now();
        let e = socket_of(r, sa(0xC350), sa(0x1F5F), far).unwrap_err();
        assert!(e.to_string().contains("table rows"), "{e}");
        assert!(!is_out_of_time(&e), "a flood of rows is no load: {e}");
        assert!(
            t.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            t.elapsed()
        );
        // Deadline: a table under the cap, a deadline that has passed, refused at the next check of the clock.
        let r = std::io::BufReader::new(Flood::new(MAX_TABLE_ROWS / 2, Some(wanted.clone())));
        let late = Budget {
            deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
            max_fds: usize::MAX,
            max_rows: MAX_TABLE_ROWS,
        };
        let e = socket_of(r, sa(0xC350), sa(0x1F5F), late).unwrap_err();
        assert!(e.to_string().contains("time"), "{e}");
        assert!(is_out_of_time(&e), "{e}");
        // The common case ends early: a match before the flood is found without reading it (the flood after it is never made).
        let early = format!("  sl\n{wanted}");
        let t = std::time::Instant::now();
        let mut chained = io::BufReader::new(io::Read::chain(
            early.as_bytes(),
            Flood::new(usize::MAX / 2, None),
        ));
        let found = socket_of(&mut chained, sa(0xC350), sa(0x1F5F), Budget::standard()).unwrap();
        assert_eq!(found, Some((995, 777)));
        assert!(
            t.elapsed() < std::time::Duration::from_millis(100),
            "{:?}",
            t.elapsed()
        );
        // And a table of ordinary size, with the connection last, is read whole.
        let r = std::io::BufReader::new(Flood::new(2_000, Some(wanted)));
        assert_eq!(
            socket_of(r, sa(0xC350), sa(0x1F5F), Budget::standard()).unwrap(),
            Some((995, 777))
        );
    }

    /// A connected loopback pair held open: the client's end (what hook calls name as the peer) and the server's end.
    #[cfg(target_os = "linux")]
    fn loopback_pair() -> (
        std::net::TcpStream,
        std::net::TcpStream,
        SocketAddrV4,
        SocketAddrV4,
    ) {
        let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let c = std::net::TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        let v4 = |a: std::net::SocketAddr| match a {
            std::net::SocketAddr::V4(a) => a,
            std::net::SocketAddr::V6(_) => unreachable!(),
        };
        let (peer, local) = (v4(c.local_addr().unwrap()), v4(c.peer_addr().unwrap()));
        (c, s, peer, local)
    }

    // A lookup whose own deadline has passed is out of time on the exact path too (load, asked again by hostd), whether it is
    // found out before the kernel is asked or by the kernel's own wait running out; any other failure of the kernel is not.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_exact_lookup_out_of_its_time_is_out_of_time_and_nothing_else_is() {
        let (_c, _s, peer, local) = loopback_pair();
        let late = Budget {
            deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
            max_fds: usize::MAX,
            max_rows: usize::MAX,
        };
        let e = exact_in_namespace(std::process::id(), true, peer, local, late).unwrap_err();
        assert!(is_out_of_time(&e), "{e}");
        let ok = exact_in_namespace(std::process::id(), true, peer, local, Budget::standard());
        assert!(!ok.as_ref().is_err_and(is_out_of_time), "{ok:?}");
    }

    // #1043: the kernel answers for the one connection; the table is not read for it, and a definite "none" is final.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_exact_lookup_decides_and_the_table_is_read_only_where_it_is_unsupported() {
        let (_c, _s, peer, local) = loopback_pair();
        let me = std::process::id();
        let uid = std::fs::metadata("/proc/self")
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
            .unwrap();
        let from_table =
            connection_via(&[me], peer, local, Budget::standard(), &|_, _, _, _, _| {
                Err(io::Error::new(io::ErrorKind::Unsupported, "no sock_diag"))
            })
            .unwrap();
        let (row_uid, inode) = from_table.expect("the fallback reads /proc/net/tcp");
        assert_eq!(row_uid, uid);
        // The real exact lookup says the same as the table did.
        let exact = connection_in_any_namespace(&[me], peer, local, Budget::standard()).unwrap();
        assert_eq!(exact, Some((uid, inode)));
        // A definite none is not a reason to read the table, where the connection is.
        let none = connection_via(&[me], peer, local, Budget::standard(), &|_, _, _, _, _| {
            Ok(None)
        })
        .unwrap();
        assert_eq!(none, None);
        // Any other failure is the lookup's, not a reason to read the table either.
        let e = connection_via(&[me], peer, local, Budget::standard(), &|_, _, _, _, _| {
            Err(io::Error::other("boom"))
        })
        .unwrap_err();
        assert_eq!(e.to_string(), "boom");
        // A budget that is spent is refused before the kernel is asked.
        let late = Budget {
            deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
            max_fds: usize::MAX,
            max_rows: MAX_TABLE_ROWS,
        };
        let e = connection_in_any_namespace(&[me], peer, local, late).unwrap_err();
        assert!(e.to_string().contains("budget"), "{e}");
    }

    /// Raise the descriptor limit as far as it goes: a test that holds thousands of sockets.
    #[cfg(target_os = "linux")]
    fn raise_nofile() {
        // SAFETY: `getrlimit`/`setrlimit` on a local struct.
        unsafe {
            let mut l = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            if libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) == 0 {
                l.rlim_cur = l.rlim_max;
                libc::setrlimit(libc::RLIMIT_NOFILE, &l);
            }
        }
    }

    // #1043: a crewmate that fills the namespace with listening loopback sockets (the firewall filters packets, not `bind`)
    // used to make every lookup of the others read that table to its cap and be refused. The kernel answers for the one
    // connection, so the table's size is nothing to it: here the table is many times over the rows a lookup may read.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_flood_of_listening_sockets_neither_slows_nor_refuses_the_exact_lookup() {
        raise_nofile();
        let flood: Vec<_> = (0..3_000)
            .map_while(|_| std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok())
            .collect();
        assert!(flood.len() >= 2_000, "only {} listeners", flood.len());
        let (_c, _s, peer, local) = loopback_pair();
        let rows = std::fs::read_to_string("/proc/net/tcp")
            .unwrap()
            .lines()
            .count();
        let budget = Budget {
            max_rows: 1_000,
            ..Budget::standard()
        };
        assert!(
            rows > budget.max_rows * 2,
            "{rows} rows: the flood is not in the table"
        );
        // What it was: the table is refused for its size, before the end of it.
        let table = std::fs::File::open("/proc/net/tcp").unwrap();
        let e = socket_of(
            io::BufReader::new(table),
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, 1),
            local,
            budget,
        )
        .unwrap_err();
        assert!(e.to_string().contains("table rows"), "{e}");
        // What it is: the answer for that one connection, with the owner and inode of its socket.
        let uid = std::fs::metadata("/proc/self")
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
            .unwrap();
        let found =
            connection_in_any_namespace(&[std::process::id()], peer, local, budget).unwrap();
        assert_eq!(found.map(|f| f.0), Some(uid));
        drop(flood);
    }

    // A thread the OS refuses (a crewmate's leaves have their pids capped) is an error that refuses the lookup: it never
    // panics, and the error is not "unsupported", so the table is not read instead.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_namespace_thread_the_os_refuses_is_an_error_that_refuses_the_lookup() {
        let (_c, _s, peer, local) = loopback_pair();
        let ns = std::fs::File::open("/proc/self/ns/net").unwrap();
        // A stack no machine can map: the thread cannot be created.
        let huge = Some(isize::MAX as usize);
        let e = super::super::netns::sys::in_namespace_with(&ns, huge, || Ok(())).unwrap_err();
        // The OS's refusal to create it (EAGAIN or ENOMEM), not a `setns` that failed on a thread that did start.
        assert!(
            matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory
            ),
            "{e}"
        );
        let e = connection_via(
            &[std::process::id()],
            peer,
            local,
            Budget::standard(),
            &|_, _, _, _, _| super::super::netns::sys::in_namespace_with(&ns, huge, || Ok(None)),
        )
        .unwrap_err();
        assert!(
            matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::OutOfMemory
            ),
            "{e}"
        );
    }
}
