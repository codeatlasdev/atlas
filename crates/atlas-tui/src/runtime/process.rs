use std::collections::HashMap;
use std::time::Duration;

#[cfg(unix)]
use nix::sys::signal::{self, Signal};
#[cfg(unix)]
use nix::unistd::Pid;

/// The two stops a task tree gets: asked (`SIGTERM`; Ctrl+Break on Windows), then forced
/// (`SIGKILL`; `TerminateProcess`). On Windows a tree that cannot be asked is ended at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Term,
    Kill,
}

/// A service or action command: `script` through the platform shell (`sh -c`, `cmd /d /s /c` on
/// Windows), in a process group of its own (so a stop reaches its whole tree) and without a
/// console window on Windows.
pub fn task_command(script: &str) -> tokio::process::Command {
    let mut cmd = atlas_core::sys::shell_tokio(script);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    atlas_core::sys::own_group_tokio(&mut cmd);
    cmd
}

/// Test-only: a test's POSIX one-liner (`a; b`, `a && b`, `sleep N`, `mkdir -p d`,
/// `echo x >&2`, `$VAR`, `exit N`) in the dialect of the platform shell, so scheduler, action and
/// pre_command tests run real processes on Windows too (`cmd`: `&` sequencing, `ping` as sleep,
/// `%VAR%`, redirections first so echo keeps no trailing space).
#[cfg(test)]
pub(crate) fn test_sh(script: &str) -> String {
    if cfg!(unix) {
        return script.to_string();
    }
    let var = regex::Regex::new(r"\$([A-Za-z_][A-Za-z0-9_]*)").expect("regex");
    let one = |c: &str| -> String {
        let c = c.trim();
        if let Some(n) = c
            .strip_prefix("sleep ")
            .and_then(|n| n.trim().parse::<u64>().ok())
        {
            return format!("ping -n {} 127.0.0.1 >NUL", n + 1);
        }
        if let Some(d) = c.strip_prefix("mkdir -p ") {
            return format!("(if not exist {d} mkdir {d})");
        }
        match c {
            "true" => return "exit 0".into(),
            "false" => return "exit 1".into(),
            _ => {}
        }
        let c = var.replace_all(c, "%$1%").into_owned();
        match c.split_once(" >") {
            Some((cmd, redir)) => format!(">{} {}", redir.trim(), cmd.trim()),
            None => c,
        }
    };
    script
        .split(';')
        .map(|part| part.split("&&").map(one).collect::<Vec<_>>().join("&&"))
        .collect::<Vec<_>>()
        .join("&")
}

/// One process-table row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcEntry {
    pub pid: i32,
    pub ppid: i32,
    pub pgid: i32,
}

/// Snapshot of the whole process table (`ps -ax -o pid=,ppid=,pgid=`).
/// Empty when `ps` is unavailable — callers then fall back to group-only kills.
#[cfg(unix)]
pub fn process_table() -> Vec<ProcEntry> {
    let Ok(out) = std::process::Command::new("ps")
        .args(["-ax", "-o", "pid=,ppid=,pgid="])
        .output()
    else {
        return Vec::new();
    };
    parse_process_table(&String::from_utf8_lossy(&out.stdout))
}

/// Snapshot of the whole process table (Toolhelp). Windows has no process groups: `pgid` is 0,
/// which [`KillTree`] never signals. A recorded parent pid outlives its process and pids are
/// reused, so a row keeps its parent only when both creation times are known and the parent is not
/// younger than the child (see [`link_parents`]).
#[cfg(windows)]
pub fn process_table() -> Vec<ProcEntry> {
    let rows = atlas_core::sys::process_rows();
    let born: HashMap<u32, u64> = rows
        .iter()
        .filter_map(|r| Some((r.pid, atlas_core::sys::start_time_secs(r.pid)?)))
        .collect();
    let pairs: Vec<(u32, u32)> = rows.iter().map(|r| (r.pid, r.ppid)).collect();
    link_parents(&pairs, &|pid| born.get(&pid).copied())
}

/// The process table as `(pid, parent pid)` pairs with `born` the creation time of a pid (`None`: unreadable or no
/// such process). A recorded parent pid survives its process and Windows reuses pids within seconds, so a row keeps
/// its parent only when BOTH creation times are known and the parent is no younger than the child: anything else is
/// cut loose (`ppid` 0). A walk down from a pid we hold can then never reach a process that merely recorded that
/// number before it was ours (winlogon, whose own parent is long gone, is one: the CI runner lost its interactive
/// session, #520); one whose creation time cannot be read is never a descendant of anything.
#[cfg(any(windows, test))]
fn link_parents(rows: &[(u32, u32)], born: &dyn Fn(u32) -> Option<u64>) -> Vec<ProcEntry> {
    rows.iter()
        .map(|&(pid, ppid)| {
            let linked = matches!((born(ppid), born(pid)), (Some(p), Some(c)) if p <= c);
            ProcEntry {
                pid: pid as i32,
                ppid: if linked { ppid as i32 } else { 0 },
                pgid: 0,
            }
        })
        .collect()
}

/// `process_table` off the async runtime: `ps` blocks for tens of ms.
pub async fn process_table_async() -> Vec<ProcEntry> {
    tokio::task::spawn_blocking(process_table)
        .await
        .unwrap_or_default()
}

#[cfg_attr(windows, allow(dead_code))]
fn parse_process_table(text: &str) -> Vec<ProcEntry> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace().map(|f| f.parse::<i32>());
            Some(ProcEntry {
                pid: it.next()?.ok()?,
                ppid: it.next()?.ok()?,
                pgid: it.next()?.ok()?,
            })
        })
        .collect()
}

/// Pure: every descendant of `root` in `table` (BFS over ppid), excluding `root`
/// itself. Cycle-safe.
pub fn descendants(root: i32, table: &[ProcEntry]) -> Vec<ProcEntry> {
    let mut children: HashMap<i32, Vec<&ProcEntry>> = HashMap::new();
    for e in table {
        children.entry(e.ppid).or_default().push(e);
    }
    let mut seen = std::collections::HashSet::from([root]);
    let mut queue = std::collections::VecDeque::from([root]);
    let mut out = Vec::new();
    while let Some(p) = queue.pop_front() {
        for e in children.get(&p).into_iter().flatten() {
            if seen.insert(e.pid) {
                out.push(**e);
                queue.push_back(e.pid);
            }
        }
    }
    out
}

/// A whole task tree to kill, snapshotted once while the tree is still connected. A live root
/// (one we spawned this run) brings its process group plus every descendant's pid and pgid; a
/// stale root brings exact pids only.
#[derive(Default, Debug)]
pub struct KillTree {
    pids: Vec<i32>,
    pgids: Vec<i32>,
}

impl KillTree {
    /// Collect the tree under `root` (whose group is `root_pgid`, or `None` for a stale root
    /// from a previous run: then every member is an exact pid and no group is ever signalled).
    /// Never includes pid <= 1, ourselves, our ancestors or our own process group.
    pub fn collect(root: i32, root_pgid: Option<i32>, table: &[ProcEntry]) -> Self {
        let me = std::process::id() as i32;
        Self::collect_as(
            root,
            root_pgid,
            table,
            me,
            atlas_core::sys::parent_pid() as i32,
            own_pgid(),
        )
    }

    /// [`collect`](Self::collect) as process `me` whose OS parent is `parent`, so a test can use a
    /// process table that is entirely made up (the real parent pid once collided with a fake one
    /// on Windows, #208).
    fn collect_as(
        root: i32,
        root_pgid: Option<i32>,
        table: &[ProcEntry],
        me: i32,
        parent: i32,
        my_pgid: i32,
    ) -> Self {
        let protected = protected_pids(table, me, parent, my_pgid);
        let mut tree = KillTree::default();
        if let Some(g) = root_pgid {
            tree.add_pgid(g, &protected);
        }
        tree.add_pid(root, &protected);
        for e in descendants(root, table) {
            // A stale root's descendants are signalled by exact pid only: their group ids are
            // as untrusted as the root's (#303).
            if root_pgid.is_some() {
                tree.add_pgid(e.pgid, &protected);
            }
            tree.add_pid(e.pid, &protected);
        }
        tree
    }

    fn add_pid(&mut self, pid: i32, protected: &[i32]) {
        if pid > 1 && !protected.contains(&pid) && !self.pids.contains(&pid) {
            self.pids.push(pid);
        }
    }

    fn add_pgid(&mut self, pgid: i32, protected: &[i32]) {
        if pgid > 1 && !protected.contains(&pgid) && !self.pgids.contains(&pgid) {
            self.pgids.push(pgid);
        }
    }

    pub fn merge(&mut self, other: KillTree) {
        self.pids.extend(other.pids);
        self.pgids.extend(other.pgids);
    }

    pub fn is_empty(&self) -> bool {
        self.pids.is_empty() && self.pgids.is_empty()
    }

    /// The raw `kill(2)` targets in signal order: a group as `-pgid`, then every exact pid.
    /// Only the live path (`collect` with a root group) yields negatives.
    #[cfg(any(unix, test))]
    fn targets(&self) -> Vec<i32> {
        let groups = self.pgids.iter().map(|&g| -g);
        groups.chain(self.pids.iter().copied()).collect()
    }

    #[cfg(unix)]
    pub fn signal(&self, stop: Stop) {
        let sig = match stop {
            Stop::Term => Signal::SIGTERM,
            Stop::Kill => Signal::SIGKILL,
        };
        for t in self.targets() {
            let _ = signal::kill(Pid::from_raw(t), sig);
        }
    }

    /// Windows: ask each root's console group to exit (`pgids` holds the live roots only); forced,
    /// or when none can be asked, end every member (`collect` snapshotted the descendants).
    #[cfg(windows)]
    pub fn signal(&self, stop: Stop) {
        if stop == Stop::Term {
            let mut asked = false;
            for &g in &self.pgids {
                asked |= atlas_core::sys::ask_to_stop(g as u32);
            }
            if asked {
                return;
            }
        }
        for &p in &self.pids {
            atlas_core::sys::force_kill(p as u32);
        }
    }

    /// True while any member pid still exists.
    #[cfg(windows)]
    pub fn alive(&self) -> bool {
        self.pids
            .iter()
            .any(|&p| atlas_core::sys::pid_alive(p as u32))
    }

    /// True while any member pid or group still exists.
    #[cfg(unix)]
    pub fn alive(&self) -> bool {
        self.pgids.iter().any(|&g| group_alive(g))
            || self.pids.iter().any(|&p| {
                !matches!(
                    signal::kill(Pid::from_raw(p), None),
                    Err(nix::errno::Errno::ESRCH)
                )
            })
    }
}

/// Our own process group (0 where there are none, i.e. Windows).
fn own_pgid() -> i32 {
    #[cfg(unix)]
    return nix::unistd::getpgrp().as_raw();
    #[cfg(not(unix))]
    0
}

/// Pids and group ids that must never be signalled: init, ourselves (`me`), our ancestors in
/// `table`, our OS parent (`parent`, protected even when `ps` is unavailable or empty) and our own
/// process group (`my_pgid`).
fn protected_pids(table: &[ProcEntry], me: i32, parent: i32, my_pgid: i32) -> Vec<i32> {
    let parents: HashMap<i32, i32> = table.iter().map(|e| (e.pid, e.ppid)).collect();
    let mut out = vec![1, me];
    let mut p = me;
    while let Some(&pp) = parents.get(&p) {
        if pp <= 1 || out.contains(&pp) {
            break;
        }
        out.push(pp);
        p = pp;
    }
    out.push(parent);
    out.push(my_pgid);
    out
}

/// True while any process remains in the process group `pgid`.
#[cfg(unix)]
fn group_alive(pgid: i32) -> bool {
    // EPERM still means the group exists; only ESRCH means it is gone.
    !matches!(
        signal::kill(Pid::from_raw(-pgid), None),
        Err(nix::errno::Errno::ESRCH)
    )
}

/// SIGTERM `tree`, poll every 50ms until it is gone or `grace` expires, then
/// SIGKILL the survivors. `reap` runs on every poll (reaping zombie leaders).
pub async fn kill_tree_gracefully(tree: &KillTree, grace: Duration, mut reap: impl FnMut()) {
    tree.signal(Stop::Term);
    if grace.is_zero() {
        return;
    }
    let deadline = tokio::time::Instant::now() + grace;
    loop {
        reap();
        if !tree.alive() {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            tree.signal(Stop::Kill);
            reap();
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// SIGTERM the whole task tree of a child WE spawned this run (`pgid` == child
/// pid via `process_group(0)`): its process group plus every descendant, which
/// tools like turbo move into new groups. Polls every 50ms until all are gone or
/// `grace` expires, then SIGKILLs survivors. The leader is reaped on each poll,
/// since an unreaped zombie leader would keep the group visible.
/// Never use for stale pids — see `kill_stale_tree`.
pub async fn kill_gracefully(child: &mut tokio::process::Child, grace: Duration) {
    let Some(pid) = child.id() else { return };
    let tree = KillTree::collect(pid as i32, Some(pid as i32), &process_table_async().await);
    kill_tree_gracefully(&tree, grace, || {
        let _ = child.try_wait();
    })
    .await;
}

/// Kill a verified stale root (from a previous run's `.pids`) and all its
/// descendants. No process group is trusted (a recycled pgid can be ours), so only exact
/// positive pids are signalled.
pub async fn kill_stale_tree(roots: &[i32], grace: Duration) {
    let table = process_table_async().await;
    let mut tree = KillTree::default();
    for &r in roots {
        tree.merge(KillTree::collect(r, None, &table));
    }
    if !tree.is_empty() {
        kill_tree_gracefully(&tree, grace, || {}).await;
    }
}

/// Kill a single exact PID (not the group) gracefully: SIGTERM, poll up to
/// `grace` for it to exit, SIGKILL if it is still alive.
/// Used for orphan cleanup where we don't trust the process group.
pub async fn kill_exact_gracefully(pid: i32, grace: Duration) {
    if pid <= 0 {
        return;
    }
    atlas_core::sys::terminate(pid as u32);
    if grace.is_zero() {
        return;
    }
    let deadline = tokio::time::Instant::now() + grace;
    while tokio::time::Instant::now() < deadline {
        if !crate::runtime::health::check_process_alive(pid as u32).await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100).min(grace)).await;
    }
    if crate::runtime::health::check_process_alive(pid as u32).await {
        atlas_core::sys::force_kill(pid as u32);
    }
}

/// Process names that must never be killed on the strength of a stale pid
/// (recycled into a shell, container runtime, init, the desktop shell, or atlas itself).
/// `cmd.exe` is not here: on Windows it is the root of every service (`cmd /c`).
const PID_BLOCKLIST: [&str; 15] = [
    "fish",
    "zsh",
    "dash",
    "orb",
    "docker",
    // Docker Desktop's port forwarder.
    "vpnkit",
    "containerd",
    "launchd",
    "systemd",
    "atlas",
    "pwsh",
    "powershell",
    "explorer.exe",
    "svchost",
    "windowsterminal",
];

/// Pure: is a process with this (lowercase) name or executable path safe to kill
/// as a leftover service? Only the file name is judged, never the folders it
/// lives in. Anything not blocklisted qualifies, since atlas.yaml commands are
/// arbitrary (bun, node, air, go, cargo, uvicorn, custom binaries …). An empty
/// name means dead/unreadable — skip.
pub fn name_is_killable(name: &str) -> bool {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    !file.is_empty() && !PID_BLOCKLIST.iter().any(|&s| file.contains(s))
}

/// Lowercase executable path/name of `pid`, or empty string.
pub fn proc_name(pid: i32) -> String {
    #[cfg(windows)]
    {
        atlas_core::sys::exe_path(pid as u32)
            .map(|p| p.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    }
    #[cfg(target_os = "macos")]
    {
        let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: buf is valid for buf.len() bytes.
        let ret = unsafe {
            libc::proc_pidpath(pid, buf.as_mut_ptr() as *mut libc::c_void, buf.len() as u32)
        };
        if ret > 0 {
            return std::ffi::CStr::from_bytes_until_nul(&buf)
                .map(|c| c.to_string_lossy().to_lowercase())
                .unwrap_or_default();
        }
        String::new()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .map(|s| s.trim().to_lowercase())
            .unwrap_or_default()
    }
}

/// True when `pid`'s name passes the blocklist.
pub fn pid_is_service_runtime(pid: i32) -> bool {
    name_is_killable(&proc_name(pid))
}

/// Process start time as Unix seconds, or None if unreadable.
pub fn proc_start_secs(pid: i32) -> Option<u64> {
    #[cfg(windows)]
    {
        atlas_core::sys::start_time_secs(pid as u32)
    }
    #[cfg(target_os = "macos")]
    {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: info is a valid, correctly sized proc_bsdinfo out-buffer.
        let ret = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                &mut info as *mut _ as *mut libc::c_void,
                size,
            )
        };
        (ret == size).then_some(info.pbi_start_tvsec)
    }
    #[cfg(target_os = "linux")]
    {
        // /proc/<pid> creation time is not the process start; use stat field 22
        // (clock ticks since boot) + btime from /proc/stat.
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // comm may contain spaces/parens: fields resume after the last ')'.
        let rest = stat.rsplit_once(')')?.1;
        let ticks: u64 = rest.split_whitespace().nth(19)?.parse().ok()?;
        let btime: u64 = std::fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix("btime ")?.trim().parse().ok())?;
        // SAFETY: sysconf has no preconditions.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
        Some(btime + ticks / hz)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = pid;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // #1575: the blocklist matched the whole path, so a leftover under `C:\dev\atlas\bin` was never ended.
    #[test]
    fn a_blocked_word_in_a_folder_name_does_not_protect_a_leftover() {
        for path in [
            r"c:\dev\atlas\bin\node.exe",
            "/home/x/orbit/docker-demo/node_modules/.bin/vite",
            "/users/x/systemd-notes/server",
        ] {
            assert!(name_is_killable(path), "{path}");
        }
        for path in [
            r"c:\program files\docker\docker\resources\com.docker.backend.exe",
            r"c:\program files\docker\docker\resources\vpnkit.exe",
            "/applications/docker.app/contents/macos/vpnkit",
            "/applications/orbstack.app/contents/macos/orbstack helper",
            r"c:\users\x\.atlas\bin\atlas.exe",
        ] {
            assert!(!name_is_killable(path), "{path}");
        }
    }

    #[test]
    fn blocklist_rejects_shells_and_empty() {
        assert!(!name_is_killable(""));
        assert!(!name_is_killable("/opt/homebrew/bin/fish"));
        assert!(!name_is_killable("/bin/zsh"));
        assert!(!name_is_killable("/Applications/OrbStack.app/orbstack"));
        assert!(name_is_killable("/Users/x/.bun/bin/bun"));
        assert!(name_is_killable("node"));
    }

    fn e(pid: i32, ppid: i32, pgid: i32) -> ProcEntry {
        ProcEntry { pid, ppid, pgid }
    }

    #[test]
    fn descendants_walks_ppid_tree_across_groups() {
        // 100 (root) -> 101 -> 102(new pgid) -> 103(new pgid); 200 unrelated.
        let table = [
            e(100, 1, 100),
            e(101, 100, 100),
            e(102, 101, 102),
            e(103, 102, 103),
            e(200, 1, 200),
            e(201, 200, 200),
        ];
        let mut got: Vec<i32> = descendants(100, &table).iter().map(|d| d.pid).collect();
        got.sort();
        assert_eq!(got, vec![101, 102, 103]);
        assert!(descendants(300, &table).is_empty());
        // Cycle-safe.
        let cyc = [e(10, 11, 10), e(11, 10, 11)];
        assert_eq!(descendants(10, &cyc).len(), 1);
    }

    // Incident (#520, Windows CI runner lost its interactive session mid-test): the snapshot's parent pid survives its
    // process and Windows reuses numbers. Here 4928 is a stale parent number of winlogon (6920) that a test's service
    // got afterwards; with winlogon's creation time unreadable the old code kept the link, so stopping the service
    // walked down into winlogon and ended it.
    #[test]
    fn a_row_with_a_recycled_or_unreadable_parent_is_cut_loose_and_never_a_descendant() {
        let rows = [
            (4928, 4),
            (6920, 4928),
            (6921, 6920),
            (7000, 4928),
            (7001, 7000),
        ];
        let ent = |born: &[(u32, u64)]| {
            let b: std::collections::HashMap<u32, u64> = born.iter().copied().collect();
            link_parents(&rows, &|p| b.get(&p).copied())
        };
        let kids = |t: &[ProcEntry]| -> Vec<i32> {
            let mut v: Vec<i32> = descendants(4928, t).iter().map(|d| d.pid).collect();
            v.sort();
            v
        };
        // 4928 is the service's pid (born 900); 7000 is really its child (born 910, 7001 under it);
        // winlogon 6920 (born 100) is older than its recorded parent, and 6921 follows winlogon.
        let known = [
            (4, 1),
            (4928, 900),
            (6920, 100),
            (6921, 100),
            (7000, 910),
            (7001, 911),
        ];
        assert_eq!(kids(&ent(&known)), vec![7000, 7001]);
        // winlogon's creation time unreadable (a user without rights to open it): still not 4928's child.
        let unreadable = [(4, 1), (4928, 900), (6921, 100), (7000, 910), (7001, 911)];
        assert_eq!(kids(&ent(&unreadable)), vec![7000, 7001]);
        // a child whose own creation time is unreadable is not followed either.
        let child_blind = [(4, 1), (4928, 900), (6920, 100), (7001, 911)];
        assert_eq!(kids(&ent(&child_blind)), Vec::<i32>::new());
    }

    #[test]
    fn parse_ps_output() {
        let t = parse_process_table("  1     0     1\n 42    1   42\nbad line\n");
        assert_eq!(t, vec![e(1, 0, 1), e(42, 1, 42)]);
    }

    // The table is entirely made up, including who "we" are and our OS parent: with the real pid
    // and parent the Windows runner's real parent once equalled a fake pid here, and the code
    // rightly protected it (#208).
    #[test]
    fn kill_tree_collects_descendant_groups_but_never_protected() {
        let (me, parent) = (7000, 500);
        // me's parent 500 (a shell); root 100 has a grandchild 8000.
        let table = [
            e(500, 1, 500),
            e(me, 500, 500),
            e(100, 1, 100),
            e(101, 100, 101),
            e(8000, 101, 8000),
            e(102, 100, 500), // child sharing our ancestor's group
        ];
        let tree = KillTree::collect_as(100, Some(100), &table, me, parent, 500);
        assert!(tree.pgids.contains(&100) && tree.pgids.contains(&101));
        assert!(tree.pids.contains(&101) && tree.pids.contains(&8000));
        assert!(!tree.pgids.contains(&500), "never our ancestor's group");
        assert!(!tree.pids.contains(&1) && !tree.pgids.contains(&1));
        let init_child = KillTree::collect_as(1, None, &table, me, parent, 500);
        assert!(!init_child.pids.contains(&1));
    }

    // Our OS parent is protected even when the process table does not show it (no `ps`, or the
    // parent is not in the snapshot): it must never be killed as part of a tree.
    #[test]
    fn the_os_parent_is_protected_even_when_the_table_omits_it() {
        let table = [e(100, 1, 100), e(101, 100, 101), e(4242, 101, 4242)];
        let tree = KillTree::collect_as(100, Some(100), &table, 7000, 4242, 500);
        assert!(tree.pids.contains(&101));
        assert!(
            !tree.pids.contains(&4242),
            "our parent, though under the root here"
        );
        assert!(!tree.pgids.contains(&4242));
    }

    // #303: a descendant that shares our own process group (and whose group id is not any
    // ancestor's pid in the table) must not put that group in the tree: `kill(-pgid)` would take
    // atlas down with it.
    #[test]
    fn a_descendant_in_our_process_group_never_enters_the_tree() {
        let (me, parent, my_pgid) = (7000, 500, 6000);
        let table = [
            e(500, 1, 500),
            e(me, 500, my_pgid),
            e(100, 1, 100),
            e(101, 100, my_pgid), // shares our group
            e(102, 101, 102),
        ];
        let live = KillTree::collect_as(100, Some(100), &table, me, parent, my_pgid);
        assert!(!live.pgids.contains(&my_pgid), "live tree: {live:?}");
        assert!(
            live.pgids.contains(&102),
            "other groups are still signalled"
        );
        assert!(!live.targets().contains(&-my_pgid));
        let stale = KillTree::collect_as(100, None, &table, me, parent, my_pgid);
        assert!(
            !stale.targets().contains(&-my_pgid),
            "stale tree: {stale:?}"
        );
    }

    // #303: a verified root from a previous run's `.pids` is killed by exact pids only: the
    // signal list holds no negative number, so no process group is ever addressed (a recycled
    // group id can be ours; AGENTS.md "Orphan kill uses only the .pids file and exact PIDs").
    #[test]
    fn the_orphan_sweep_signals_exact_pids_only() {
        let table = [
            e(500, 1, 500),
            e(7000, 500, 500),
            e(100, 1, 100),
            e(101, 100, 100),
            e(102, 101, 102), // turbo-style task in a new group
            e(103, 102, 103),
            e(200, 1, 200), // another root
            e(201, 200, 201),
        ];
        let mut tree = KillTree::default();
        for root in [100, 200] {
            tree.merge(KillTree::collect_as(root, None, &table, 7000, 500, 500));
        }
        let mut got = tree.targets();
        assert!(got.iter().all(|&t| t > 1), "signals: {got:?}");
        got.sort();
        assert_eq!(got, vec![100, 101, 102, 103, 200, 201]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kill_gracefully_reaches_setsid_grandchildren() {
        let pidfile = std::env::temp_dir().join(format!("atlas-tree-{}", std::process::id()));
        // The grandchild leaves the child's session/process group (like a turbo
        // task); perl's POSIX::setsid keeps this portable (no `setsid` on macOS).
        let script = format!(
            "perl -e 'use POSIX; POSIX::setsid(); open(F, \">{p}\"); print F $$; close F; \
             exec \"sleep\", \"300\"' & wait",
            p = pidfile.display()
        );
        let mut child = tokio::process::Command::new("sh")
            .args(["-c", &script])
            .process_group(0)
            .spawn()
            .unwrap();
        let mut gc = 0i32;
        let end = std::time::Instant::now() + atlas_core::scaling::HANG;
        while gc == 0 && std::time::Instant::now() < end {
            if let Ok(s) = std::fs::read_to_string(&pidfile)
                && let Ok(p) = s.trim().parse()
            {
                gc = p;
            } else {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        assert!(gc > 1, "grandchild started");
        // SAFETY: getpgid has no preconditions.
        let gc_pgid = unsafe { libc::getpgid(gc) };
        assert_eq!(gc_pgid, gc, "grandchild is in its own new group");
        assert_ne!(gc_pgid, child.id().unwrap() as i32);
        kill_gracefully(&mut child, Duration::from_secs(2)).await;
        // Gone = reaped by init, which takes as long as the machine is busy: wait for that event (a
        // killed process stays visible to `kill(pid, 0)` as a zombie until then).
        let is_alive = || {
            !matches!(
                signal::kill(Pid::from_raw(gc), None),
                Err(nix::errno::Errno::ESRCH)
            )
        };
        let end = std::time::Instant::now() + atlas_core::scaling::HANG;
        while is_alive() && std::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let alive = is_alive();
        let _ = std::fs::remove_file(&pidfile);
        if alive {
            let _ = signal::kill(Pid::from_raw(gc), Signal::SIGKILL);
        }
        assert!(!alive, "setsid grandchild must die with its task tree");
    }

    /// Windows has no process groups: a service's tree is its descendants, and stopping the
    /// `cmd /c` root alone would leave the real program (node, bun…) running.
    #[cfg(windows)]
    #[tokio::test]
    async fn kill_gracefully_ends_the_program_under_the_shell() {
        let mut child = atlas_core::sys::shell_tokio("ping -n 60 127.0.0.1 >NUL")
            .spawn()
            .unwrap();
        let root = child.id().unwrap() as i32;
        let mut kids = Vec::new();
        let end = std::time::Instant::now() + atlas_core::scaling::HANG;
        while kids.is_empty() && std::time::Instant::now() < end {
            kids = descendants(root, &process_table());
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!kids.is_empty(), "ping never showed up under cmd");
        kill_gracefully(&mut child, Duration::from_secs(2)).await;
        // Wait for the OS to report the exit, not for a fixed 100 ms.
        for k in kids {
            let end = std::time::Instant::now() + atlas_core::scaling::HANG;
            while atlas_core::sys::pid_alive(k.pid as u32) && std::time::Instant::now() < end {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert!(
                !atlas_core::sys::pid_alive(k.pid as u32),
                "{} survived",
                k.pid
            );
        }
    }

    /// A `node` service that runs `on_break` on Ctrl+Break, once it listens; stopped with `grace`.
    #[cfg(windows)]
    async fn stop_a_node_service(on_break: &str, grace: Duration) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("s.js"),
            format!(
                "const fs = require('fs');\n\
                 process.on('SIGBREAK', () => {{ {on_break} }});\n\
                 setInterval(() => {{}}, 1000);\n\
                 fs.writeFileSync('ready', String(process.pid));\n"
            ),
        )
        .unwrap();
        let mut cmd = task_command("node s.js");
        let mut child = cmd.current_dir(dir.path()).spawn().unwrap();
        atlas_core::sys::adopt_task(&dir.path().to_string_lossy(), child.id().unwrap());
        let ready = dir.path().join("ready");
        let node: u32 = tokio::time::timeout(atlas_core::scaling::HANG, async {
            loop {
                if let Some(pid) = std::fs::read_to_string(&ready)
                    .ok()
                    .and_then(|s| s.parse().ok())
                {
                    break pid;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("node started");
        kill_gracefully(&mut child, grace).await;
        tokio::time::timeout(atlas_core::scaling::HANG, async {
            while atlas_core::sys::pid_alive(node) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("node is gone");
        dir
    }

    // #1575: Stop was `TerminateProcess`, so a service never got to clean up.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_stopped_service_runs_its_exit_handler() {
        let dir = stop_a_node_service(
            "fs.writeFileSync('bye', ''); process.exit(0);",
            atlas_core::scaling::HANG,
        )
        .await;
        assert!(dir.path().join("bye").exists(), "the handler never ran");
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_service_that_ignores_the_request_is_ended_after_the_grace() {
        let grace = Duration::from_millis(600);
        let t = std::time::Instant::now();
        let dir = stop_a_node_service("fs.writeFileSync('asked', '');", grace).await;
        // A lower bound only: a loaded machine cannot make it shorter.
        assert!(t.elapsed() >= grace, "not waited out");
        assert!(dir.path().join("asked").exists(), "never asked");
    }

    #[test]
    fn own_process_has_name_and_start_time() {
        let me = std::process::id() as i32;
        assert!(!proc_name(me).is_empty());
        let start = proc_start_secs(me).expect("start time of self");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!(start <= now && now - start < 24 * 3600);
    }
}
