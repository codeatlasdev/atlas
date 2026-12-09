//! Which task holds a loopback connection (issue #951).
//!
//! Every task of a crewmate runs as one Linux user with one hook token, so the pane key in a hook request is the
//! caller's own word. The kernel knows better: the spawn helper started each task's agent and labelled it
//! ([`Bound`]); a hook connection is a TCP socket whose client end sits in the kernel's table with the uid and the
//! inode of its owner; the processes that hold that inode are in `/proc/<pid>/fd`. The task is the one such a process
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

/// The owner uid and socket inode of the TCP connection whose client end is `client` and whose server end is
/// `server`, from the text of `/proc/net/tcp`. Only an ESTABLISHED row (`01`) counts: one in SYN_SENT is what a socket
/// bound to an address that is not its own (`IP_FREEBIND`) leaves, and one with inode 0 (TIME_WAIT) belongs to nobody.
pub fn socket_of(table: &str, client: SocketAddrV4, server: SocketAddrV4) -> Option<(u32, u64)> {
    table.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 10 || f[3] != "01" || addr_of(f[1])? != client || addr_of(f[2])? != server {
            return None;
        }
        let inode: u64 = f[9].parse().ok().filter(|i| *i != 0)?;
        Some((f[7].parse().ok()?, inode))
    })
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
}

impl Budget {
    /// The helper's: [`LOOKUP_TIME`] from now and [`MAX_FDS_SCANNED`] descriptors.
    pub fn standard() -> Self {
        Self {
            deadline: std::time::Instant::now() + LOOKUP_TIME,
            max_fds: MAX_FDS_SCANNED,
        }
    }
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
    let Some((row_uid, inode)) = connection_in_any_namespace(&views, peer, local) else {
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

/// The connection's row, read through the network namespace of each pid given (one read per namespace): a crewmate in
/// a namespace of its own (#968) has its sockets there, not in the helper's.
#[cfg(target_os = "linux")]
fn connection_in_any_namespace(
    pids: &[u32],
    peer: SocketAddrV4,
    local: SocketAddrV4,
) -> Option<(u32, u64)> {
    let mut seen = std::collections::HashSet::new();
    for pid in pids {
        let ns = std::fs::read_link(format!("/proc/{pid}/ns/net")).ok();
        if !seen.insert(ns) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/net/tcp")) else {
            continue;
        };
        if let Some(found) = socket_of(&text, peer, local) {
            return Some(found);
        }
    }
    None
}

/// The pids of `uid` that hold socket `inode` open, and how many descriptors were looked at. Another user's `fd`
/// directory is readable by the helper only (`CAP_SYS_PTRACE`), which is why this is not done in hostd. Past the budget
/// (time, or descriptors read) it is an error: the caller refuses the request.
#[cfg(target_os = "linux")]
fn holders_of(uid: u32, inode: u64, budget: Budget) -> io::Result<(Vec<u32>, usize)> {
    use std::os::unix::fs::MetadataExt;
    let over = |what: &str| io::Error::other(format!("the lookup went over its budget ({what})"));
    let want = format!("socket:[{inode}]");
    let (mut out, mut scanned) = (vec![], 0usize);
    for e in std::fs::read_dir("/proc")?.flatten() {
        if std::time::Instant::now() > budget.deadline {
            return Err(over("time"));
        }
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        if e.metadata().map(|m| m.uid()).ok() != Some(uid) {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            scanned += 1;
            if scanned > budget.max_fds {
                return Err(over("descriptors"));
            }
            if scanned % 256 == 0 && std::time::Instant::now() > budget.deadline {
                return Err(over("time"));
            }
            if std::fs::read_link(fd.path()).is_ok_and(|t| t.as_os_str() == want.as_str()) {
                out.push(pid);
                break;
            }
        }
    }
    Ok((out, scanned))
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
        assert_eq!(socket_of(t, sa(0xC350), sa(0x1F5F)), Some((995, 777)));
        // TIME_WAIT: no owner, no socket.
        assert_eq!(socket_of(t, sa(0xC351), sa(0x1F5F)), None);
        // The server's own end is another row, and a port that is not in the table is none.
        assert_eq!(socket_of(t, sa(0x1F5F), sa(0)), None);
        assert_eq!(socket_of(t, sa(1), sa(0x1F5F)), None);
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
            socket_of(&row("01", 995, 7), sa(0xC350), sa(0x1F5F)),
            Some((995, 7))
        );
        for st in ["02", "03", "04", "05", "06", "0A"] {
            assert_eq!(
                socket_of(&row(st, 995, 7), sa(0xC350), sa(0x1F5F)),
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

    // F3, with the real /proc of this process: a flood of descriptors cannot make a lookup cost more than its budget, and
    // costs a crewmate other than the flooder nothing at all.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_flood_of_descriptors_is_refused_and_costs_another_user_nothing() {
        use std::os::fd::AsRawFd;
        let me = atlas_core::sys::euid();
        let (r, _w) = std::io::pipe().unwrap();
        // As many descriptors as the limit allows, up to 20 000: the flooder is this process.
        let mut keep = vec![];
        while keep.len() < 20_000 {
            // SAFETY: duplicating a descriptor we own.
            let fd = unsafe { libc::dup(r.as_raw_fd()) };
            if fd < 0 {
                break;
            }
            keep.push(fd);
        }
        assert!(
            keep.len() > 300,
            "the test needs a few hundred descriptors, got {}",
            keep.len()
        );
        let inode = {
            use std::os::unix::fs::MetadataExt;
            // The inode of the pipe, as `socket:[inode]` would name a socket: nothing matches, so every descriptor is read.
            std::fs::metadata(format!("/proc/self/fd/{}", r.as_raw_fd()))
                .unwrap()
                .ino()
        };
        let budget = |fds| Budget {
            deadline: std::time::Instant::now() + LOOKUP_TIME,
            max_fds: fds,
        };
        // Past the descriptor cap: refused, having read about that many and no more.
        let e = holders_of(me, inode, budget(keep.len() / 2)).unwrap_err();
        assert!(e.to_string().contains("budget"), "{e}");
        // Past the deadline: refused.
        let late = Budget {
            deadline: std::time::Instant::now() - std::time::Duration::from_millis(1),
            max_fds: usize::MAX,
        };
        assert!(holders_of(me, inode, late).is_err());
        // Another user: no process of theirs is looked into, so no descriptor is read and the flood is not felt.
        let t = std::time::Instant::now();
        let (holders, scanned) =
            holders_of(me.wrapping_add(1), inode, budget(MAX_FDS_SCANNED)).unwrap();
        assert_eq!((holders.len(), scanned), (0, 0));
        assert!(t.elapsed() < LOOKUP_TIME, "{:?}", t.elapsed());
        for fd in keep {
            // SAFETY: closing descriptors this test opened.
            unsafe { libc::close(fd) };
        }
    }
}
