//! A memory cap per crewmate (issue #296): one runaway agent is killed by the kernel alone, instead of
//! pushing the whole crew service (hostd and every other crewmate) into the unit's `MemoryMax=80%`.
//!
//! The helper's unit delegates its cgroup (`Delegate=memory pids`, `DelegateSubgroup=helper`), so the
//! helper owns the subtree below its own cgroup. Every crewmate gets one **leaf** there,
//! `cm-<slug>/`, with `memory.max` = the cap, `memory.oom.group=1` (the kernel kills the whole group,
//! never one process of an agent's tree) and `pids.max`. The child joins its leaf in `pre_exec`,
//! before `setuid`, so there is no window in which an agent runs uncapped.
//!
//! Degrade, never break: without cgroup v2, without a delegated cgroup, off Linux or as a non-root
//! helper there is no cap, [`Pool::detect`] says why once, and spawning is untouched.
//!
//! The pure parts (cap arithmetic, leaf names, file parsing) compile everywhere and are unit tested;
//! the cgroup file work is `#[cfg(target_os = "linux")]`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::validate::slug_of;

/// Prefix of a crewmate's leaf cgroup (`cm-<12 hex>`).
const LEAF_PREFIX: &str = "cm-";
/// Name of the helper's own subgroup (`DelegateSubgroup=helper`): the helper process lives there so
/// the delegated cgroup itself is an inner node that may have children.
pub const HELPER_SUBGROUP: &str = "helper";
/// The smallest cap ever computed: below this an agent (a full CLI plus the tools it runs) cannot work.
pub const MIN_CAP: u64 = 1 << 30;
/// Processes one crewmate may have: far above any real agent, far below a fork bomb.
pub const PIDS_MAX: u32 = 4096;
/// The node under the helper's cgroup that holds the gates' own leaves (`heavy/`): a crew-wide memory budget for the heavy
/// jobs (the `gate` tool's `atlas run --heavy`), outside every crewmate's agent leaf, so a cargo workspace's clippy cannot
/// fit-or-kill an agent. One ephemeral leaf per job below it, named after the crewmate's slug.
pub const HEAVY_NODE: &str = "heavy";
/// What the default heavy budget leaves the rest of the server: hostd, the helper, the page cache and the system.
pub const HEAVY_RESERVE_BASE: u64 = 1 << 30;
/// What the default heavy budget leaves each agent that can run at once, beyond what it uses at rest (a CLI and its tools).
pub const HEAVY_RESERVE_PER_AGENT: u64 = 512 << 20;

/// What the crew reports about the cap (`crew_settings_get.memory_cap`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub available: bool,
    /// Why there is no cap, when `available` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The cap in bytes agents run under now, when `available`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

impl Status {
    pub fn off(reason: impl Into<String>) -> Self {
        Self {
            available: false,
            reason: Some(reason.into()),
            bytes: None,
        }
    }

    pub fn on(bytes: u64) -> Self {
        Self {
            available: true,
            reason: None,
            bytes: Some(bytes),
        }
    }
}

/// The cap one agent gets, in bytes: `explicit` (the `agent_memory_max` setting) when set, otherwise
/// 75 % of the machine's memory shared by `max_agents` agents, never below [`MIN_CAP`]. The 25 % left
/// is for hostd, the other services and the page cache.
pub fn compute_cap(explicit: Option<u64>, mem_total: u64, max_agents: usize) -> u64 {
    if let Some(n) = explicit {
        return n;
    }
    let agents = max_agents.max(1) as u64;
    (mem_total / 4 * 3 / agents).max(MIN_CAP)
}

/// The memory budget of the heavy jobs, in bytes: `explicit` (the `heavy_memory_max` setting) when set, otherwise what is
/// left of the machine's memory after [`HEAVY_RESERVE_BASE`] and [`HEAVY_RESERVE_PER_AGENT`] for each of `max_agents`
/// agents, never below [`MIN_CAP`]. The agents' own caps are not subtracted: they promise more than agents use at rest
/// (the caps of a default server add up to 75 % of its memory), and a gate has to fit a workspace's clippy on a small server.
pub fn compute_heavy_cap(explicit: Option<u64>, mem_total: u64, max_agents: usize) -> u64 {
    if let Some(n) = explicit {
        return n;
    }
    let reserve = HEAVY_RESERVE_BASE + HEAVY_RESERVE_PER_AGENT * max_agents.max(1) as u64;
    mem_total.saturating_sub(reserve).max(MIN_CAP)
}

/// `MemTotal` of `/proc/meminfo` text, in bytes (`MemTotal:  16384000 kB`).
pub fn mem_total_of(meminfo: &str) -> Option<u64> {
    let kb: u64 = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    kb.checked_mul(1024)
}

/// The leaf cgroup directory name of `user` (`atlas-cm-<slug>` becomes `cm-<slug>`). A name that is
/// not a crewmate's user is refused: it becomes a path component under a root helper.
pub fn leaf_name(user: &str) -> Option<String> {
    slug_of(user).ok().map(|s| format!("{LEAF_PREFIX}{s}"))
}

/// The value of `key` in a flat-keyed cgroup file (`memory.events`: `oom_kill 2`).
pub fn counter(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .find(|(k, _)| *k == key)
        .and_then(|(_, v)| v.trim().parse().ok())
}

/// A byte count the way people read it: `1.5 GiB`, `512 MiB`.
pub fn human(bytes: u64) -> String {
    const GIB: f64 = (1u64 << 30) as f64;
    const MIB: f64 = (1u64 << 20) as f64;
    let b = bytes as f64;
    if b >= GIB {
        let g = b / GIB;
        if (g - g.round()).abs() < 0.05 {
            format!("{} GiB", g.round() as u64)
        } else {
            format!("{g:.1} GiB")
        }
    } else {
        format!("{} MiB", (b / MIB).round() as u64)
    }
}

/// Which setting set the cap an agent runs under (#807): the crewmate's own `memory_max` (`limits.json`), its
/// group's `agent_memory_max`, or the server's (`agent_memory_max`, or the computed default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapSource {
    #[default]
    Server,
    Group,
    Crewmate,
    /// The heavy budget (`heavy_memory_max`): the gate's own cgroup, not an agent's.
    Heavy,
}

/// A memory kill: the cap the agent ran under and the setting that set it. `shared`: another session of the same
/// crewmate ran at the same time, so the kill (the leaf's `oom_kill` counter is one for every session in it) may not
/// have been a process of this session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Oom {
    pub cap: u64,
    pub source: CapSource,
    pub shared: bool,
}

/// How a task's error begins when the kernel killed a process of its crewmate while other tasks of that crewmate ran:
/// what is known (a process of the leaf died of memory during this run), never that it was this task's.
pub const SHARED_OOM: &str = "a process of this crewmate was killed for memory during this run";

/// What a task says when the kernel killed its agent for memory: the cap and the setting to raise. With another session
/// in the leaf it says only what the kernel counted ([`SHARED_OOM`]); alone it is exact.
pub fn oom_reason(oom: Oom) -> String {
    if oom.source == CapSource::Heavy {
        return format!(
            "the gate ran out of memory (cap {}); raise heavy_memory_max",
            human(oom.cap)
        );
    }
    let raise = match oom.source {
        CapSource::Server => "agent_memory_max",
        CapSource::Group => "the group's agent_memory_max",
        CapSource::Crewmate | CapSource::Heavy => "the crewmate's memory_max",
    };
    if oom.shared {
        return format!(
            "{SHARED_OOM} (cap {} for all its tasks together); raise {raise}",
            human(oom.cap)
        );
    }
    format!("ran out of memory (cap {}); raise {raise}", human(oom.cap))
}

/// Whether `message` is one of [`oom_reason`]'s: the kernel killed for memory.
pub fn is_oom(message: &str) -> bool {
    message.contains(SHARED_OOM)
        || message.starts_with("ran out of memory (cap ")
        || message.starts_with("the gate ran out of memory (cap ")
}

/// `message` (an error a task ends with) with the tasks that ran at the same time named, when it is a [`SHARED_OOM`]
/// report: the reader then knows which siblings to look at. Anything else is returned as it is.
pub fn with_concurrent_tasks(message: String, others: &[String]) -> String {
    if others.is_empty() || !message.contains(SHARED_OOM) {
        return message;
    }
    format!(
        "{message}; tasks running at the same time: {}",
        others.join(", ")
    )
}

/// The cgroup the helper's `/proc/self/cgroup` says it is in (cgroup v2: one line, `0::/path`).
pub fn own_cgroup_of(proc_self_cgroup: &str) -> Option<&str> {
    proc_self_cgroup
        .lines()
        .find_map(|l| l.strip_prefix("0::"))
        .map(str::trim)
        .filter(|p| p.starts_with('/'))
}

/// `/a/b/helper` becomes `/a/b` when the last component is [`HELPER_SUBGROUP`]: the delegated
/// cgroup, from the one the helper process sits in (`DelegateSubgroup=helper`).
pub fn delegated_root_of(own: &str) -> &str {
    own.strip_suffix(&format!("/{HELPER_SUBGROUP}"))
        .unwrap_or(own)
}

/// The child of a delegated leaf (`Pool::delegating`) the crewmate's daemon joins.
pub const DAEMON_SUBGROUP: &str = "daemon";

/// How long the helper spends on one `EndTask` in all: the kill and the wait of each gate leaf and of the task's cgroup share this one
/// deadline, so the answer (done or an error) comes before hostd's limit on the reply (`client::END_TASK_REPLY`, longer than this).
pub const END_TASK_BUDGET: std::time::Duration = std::time::Duration::from_secs(40);

/// Where the cgroup file system is mounted.
pub const CGROUP_MOUNT: &str = "/sys/fs/cgroup";

#[cfg(target_os = "linux")]
pub use linux::{Leaf, Pool};

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::fs::{File, OpenOptions};
    use std::io;
    use std::os::fd::{AsRawFd, RawFd};
    use std::path::{Path, PathBuf};

    use parking_lot::Mutex;

    use super::super::limits::{Control, Controllers, LeafStats, Limits, not_delegated};
    use super::{
        CGROUP_MOUNT, DAEMON_SUBGROUP, HELPER_SUBGROUP, PIDS_MAX, Status, counter,
        delegated_root_of, leaf_name, own_cgroup_of,
    };

    /// One leaf: its node (where the limits are written and the counters read) and the directory a session joins
    /// through the open `cgroup.procs`. A crewmate's own lasts as long as the pool; a heavy job's (`Pool::heavy_leaf`) is
    /// removed when the last holder lets go of it. The node and the join directory are two names so that giving each task its
    /// own cgroup below the crewmate's node later (docs/architecture/crew-autonomous-organizations/resource-limits.md,
    /// "A leaf per task") changes only which directory a session joins, never where a limit lives.
    pub struct Leaf {
        node: PathBuf,
        join_dir: PathBuf,
        procs: File,
        ephemeral: bool,
    }

    impl Leaf {
        /// The crewmate's cgroup: `memory.max`, `cpu.max`, `io.max`, `pids.max` and the counters are here.
        pub fn node(&self) -> &Path {
            &self.node
        }

        /// The cgroup a session joins.
        pub fn join_dir(&self) -> &Path {
            &self.join_dir
        }

        /// The fd a child writes `0` to (its own pid) to join the leaf. Prepared before `fork`.
        pub fn procs_fd(&self) -> RawFd {
            self.procs.as_raw_fd()
        }

        /// Wait until the cgroup a session joined holds no process (after [`Leaf::kill`]); an error when some is left at `end`.
        pub fn wait_empty(&self, end: std::time::Instant) -> io::Result<()> {
            loop {
                let left = std::fs::read_to_string(self.join_dir.join("cgroup.procs"))
                    .map(|t| !t.trim().is_empty())
                    .unwrap_or(false);
                if !left {
                    // Out of `cgroup.procs` is not gone (see [`wait_gone`]).
                    let mut parts = self.join_dir.components().rev();
                    let (leaf, parent) = (parts.next(), parts.next());
                    return match (parent, leaf) {
                        (Some(p), Some(l)) => wait_gone(
                            &format!(
                                "/{}/{}",
                                p.as_os_str().to_string_lossy(),
                                l.as_os_str().to_string_lossy()
                            ),
                            false,
                            end,
                        ),
                        _ => Ok(()),
                    };
                }
                if std::time::Instant::now() >= end {
                    return Err(io::Error::other("processes are left after the kill"));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }

        /// End every process of the cgroup a session joins (`cgroup.kill`: what left its process group with `setsid` too), and
        /// of the cgroups below it. A kernel before 5.14 has no such file: the processes are signalled one by one until none is left.
        pub fn kill(&self, end: std::time::Instant) -> io::Result<()> {
            kill_cgroup(&self.join_dir, end)
        }

        fn read(&self, file: &str) -> String {
            std::fs::read_to_string(self.node.join(file)).unwrap_or_default()
        }

        /// How many processes the kernel killed in this leaf for memory, ever.
        pub fn oom_kills(&self) -> u64 {
            counter(&self.read("memory.events"), "oom_kill").unwrap_or(0)
        }

        /// What the leaf has used since it was made.
        pub fn stats(&self) -> LeafStats {
            LeafStats::parse(
                &self.read("cpu.stat"),
                &self.read("memory.current"),
                &self.read("memory.peak"),
                &self.read("memory.events"),
                &self.read("io.stat"),
            )
        }
    }

    impl Drop for Leaf {
        fn drop(&mut self) {
            if !self.ephemeral {
                return;
            }
            // A killed job's processes leave the cgroup a moment after the kill (a group OOM kill of a build takes seconds
            // under load, found on VM 110), and a cgroup with processes cannot be removed: retry off this thread, for the
            // time a kill can take. What is still there after that is removed by the next start of the pool
            // (`Pool::ensure_heavy`).
            let dir = self.join_dir.clone();
            let _ = std::thread::Builder::new()
                .name("crew-spawn-leaf".into())
                .spawn(move || {
                    for _ in 0..200 {
                        match std::fs::remove_dir(&dir) {
                            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                                std::thread::sleep(std::time::Duration::from_millis(100));
                            }
                            _ => return,
                        }
                    }
                });
        }
    }

    /// The helper's cgroup subtree: where leaves are made and which cap they get.
    pub struct Pool {
        root: PathBuf,
        cap: Mutex<u64>,
        /// A leaf with a cap of its own (a crewmate's or its group's limit, #807), by leaf name.
        overrides: Mutex<HashMap<String, u64>>,
        /// A leaf with CPU or disk caps (#710), by leaf name.
        rates: Mutex<HashMap<String, Limits>>,
        leaves: Mutex<HashMap<String, std::sync::Arc<Leaf>>>,
        cpu: Control,
        io: Control,
        /// The `io` controller is enabled below the root; the disk it applies to is [`Pool::with_io_device`]'s.
        io_enabled: bool,
        /// The containers helper's tree (#1003): each crewmate's leaf is handed to this owner so its daemon manages the cgroups
        /// of its containers below it ([`Pool::delegating`]).
        delegate: Option<fn(&str) -> io::Result<super::super::exec::Ids>>,
        /// The heavy node's memory budget ([`super::HEAVY_NODE`]) and whether the node exists yet.
        heavy: Mutex<(u64, bool)>,
        next_job: std::sync::atomic::AtomicU64,
    }

    impl Pool {
        /// Find the helper's delegated cgroup and make it usable, or say why there is none. Never
        /// panics and never assumes: each step that can be missing is checked.
        pub fn detect(cap: u64) -> Result<Self, String> {
            Self::detect_at(Path::new(CGROUP_MOUNT), Path::new("/proc/self/cgroup"), cap)
        }

        /// [`Pool::detect`] with the mount and the cgroup file given (tests).
        pub fn detect_at(mount: &Path, proc_cgroup: &Path, cap: u64) -> Result<Self, String> {
            if atlas_core::sys::euid() != 0 {
                return Err("the spawn helper is not root".into());
            }
            if !mount.join("cgroup.controllers").is_file() {
                return Err("cgroup v2 is not mounted (no unified hierarchy)".into());
            }
            let text = std::fs::read_to_string(proc_cgroup)
                .map_err(|e| format!("cannot read {}: {e}", proc_cgroup.display()))?;
            let own = own_cgroup_of(&text).ok_or("this process is not in a cgroup v2 path")?;
            let own_dir = mount.join(own.trim_start_matches('/'));
            // systemd 254+ with `DelegateSubgroup=helper` starts the helper in `<unit>/helper`; older
            // systemd leaves it in the unit's cgroup, where it must move itself down before the unit's
            // cgroup can have children.
            let root = if own.ends_with(&format!("/{HELPER_SUBGROUP}")) {
                mount.join(delegated_root_of(own).trim_start_matches('/'))
            } else {
                let sub = own_dir.join(HELPER_SUBGROUP);
                std::fs::create_dir_all(&sub)
                    .map_err(|e| format!("cannot create {}: {e}", sub.display()))?;
                std::fs::write(sub.join("cgroup.procs"), "0")
                    .map_err(|e| format!("cannot move into {}: {e}", sub.display()))?;
                own_dir
            };
            let controllers = std::fs::read_to_string(root.join("cgroup.controllers"))
                .map_err(|e| format!("cannot read {}: {e}", root.display()))?;
            let offered = |c: &str| controllers.split_whitespace().any(|x| x == c);
            if !offered("memory") {
                return Err(format!(
                    "the memory controller is not delegated to {} (Delegate=memory pids)",
                    root.display()
                ));
            }
            // Delegation only makes controllers available; the leaves need them enabled.
            let sub = root.join("cgroup.subtree_control");
            let have = std::fs::read_to_string(&sub).unwrap_or_default();
            let has = |c: &str| have.split_whitespace().any(|x| x == c);
            let want: Vec<&str> = ["memory", "pids"]
                .into_iter()
                .filter(|c| offered(c))
                .filter(|c| !has(c))
                .collect();
            if !want.is_empty() {
                let line = want
                    .iter()
                    .map(|c| format!("+{c}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                std::fs::write(&sub, line)
                    .map_err(|e| format!("cannot enable controllers in {}: {e}", root.display()))?;
            }
            // CPU and disk limits are an extra: one that cannot be enabled is reported by `controllers()` and the
            // memory cap keeps working (a unit installed before #710 delegates `memory pids` only).
            for c in ["cpu", "io"] {
                if offered(c) && !has(c) {
                    let _ = std::fs::write(&sub, format!("+{c}"));
                }
            }
            Self::over(root, cap).map_err(|e| e.to_string())
        }

        /// A pool over a cgroup that is already delegated and has the controllers enabled (the scratch
        /// cgroup of a test).
        pub fn over(root: PathBuf, cap: u64) -> io::Result<Self> {
            if !root.join("cgroup.controllers").is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{} is not a cgroup", root.display()),
                ));
            }
            let enabled =
                std::fs::read_to_string(root.join("cgroup.subtree_control")).unwrap_or_default();
            let has = |c: &str| enabled.split_whitespace().any(|x| x == c);
            let cpu = if has("cpu") {
                Control::on(None)
            } else {
                Control::off(not_delegated("cpu"))
            };
            let io_enabled = has("io");
            let io = if io_enabled {
                Control::off("the disk of the crew's files is not known")
            } else {
                Control::off(not_delegated("io"))
            };
            Ok(Self {
                root,
                cap: Mutex::new(cap),
                overrides: Mutex::new(HashMap::new()),
                rates: Mutex::new(HashMap::new()),
                leaves: Mutex::new(HashMap::new()),
                cpu,
                io,
                io_enabled,
                delegate: None,
                heavy: Mutex::new((
                    super::compute_heavy_cap(
                        None,
                        std::fs::read_to_string("/proc/meminfo")
                            .ok()
                            .and_then(|t| super::mem_total_of(&t))
                            .unwrap_or(0),
                        crate::crew::store::DEFAULT_MAX_AGENTS,
                    ),
                    false,
                )),
                next_job: std::sync::atomic::AtomicU64::new(1),
            })
        }

        /// Hand every crewmate's leaf to the crewmate (`owner` says who that is), as cgroup v2 delegation wants it: the leaf's
        /// node holds no process and has the controllers enabled for its children, the crewmate owns it and the one child
        /// (`daemon`) its processes join. The crewmate's own memory cap stays on the node, root-owned, and covers everything
        /// below it: the daemon, the cgroups it makes for its containers, and the containers.
        pub fn delegating(
            mut self,
            owner: fn(&str) -> io::Result<super::super::exec::Ids>,
        ) -> Self {
            self.delegate = Some(owner);
            self
        }

        /// Say which disk `io.max` is written for (see [`super::super::limits::io_device_of`]), or why there is none. Only
        /// matters when the `io` controller is enabled.
        pub fn with_io_device(mut self, device: Result<String, String>) -> Self {
            if self.io_enabled {
                self.io = match device {
                    Ok(d) => Control::on(Some(d)),
                    Err(why) => Control::off(why),
                };
            }
            self
        }

        /// What CPU and disk limits can be applied here.
        pub fn controllers(&self) -> Controllers {
            Controllers {
                cpu: self.cpu.clone(),
                io: self.io.clone(),
            }
        }

        /// End every process in `user`'s leaf at once (`cgroup.kill`): what a container's processes run as (a subuid, not the
        /// crewmate's uid) is in the leaf the daemon joined, so a kill by uid alone leaves them. A user with no leaf, or a
        /// kernel before 5.14 (no `cgroup.kill`), is nothing to do.
        pub fn kill_leaf(&self, user: &str) -> io::Result<()> {
            let Some(name) = leaf_name(user) else {
                return Ok(());
            };
            match std::fs::write(self.root.join(name).join("cgroup.kill"), "1") {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        }

        /// The cgroup of one task of `user` that the write sandbox confines (#1004): `t-<task>` below the crewmate's own leaf,
        /// which stays the node of every limit and counter (the child has no controller of its own, so what runs in it is charged
        /// to the leaf: one cap for the crewmate, one OOM counter). What the task starts joins it, and [`Pool::end_task`] ends all
        /// of it, whatever left its process group, before hostd's git touches the task's tree. `task` is one plain path component.
        pub fn task_leaf(&self, user: &str, task: &str) -> io::Result<std::sync::Arc<Leaf>> {
            let parent = self.leaf(user)?;
            let dir = parent.node().join(task_cgroup(task)?);
            match std::fs::create_dir(&dir) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
            let procs = OpenOptions::new()
                .write(true)
                .open(dir.join("cgroup.procs"))?;
            Ok(std::sync::Arc::new(Leaf {
                node: parent.node().to_path_buf(),
                join_dir: dir,
                procs,
                ephemeral: false,
            }))
        }

        /// End every process of `user`'s task `task` and remove its cgroup, once none is left: when this returns the task has no
        /// process anywhere, so nothing of it can race what hostd does to its tree next. A task with no cgroup is nothing to do.
        pub fn end_task(&self, user: &str, task: &str, end: std::time::Instant) -> io::Result<()> {
            let Some(name) = leaf_name(user) else {
                return Ok(());
            };
            let dir = self.root.join(&name).join(task_cgroup(task)?);
            if !dir.is_dir() {
                return Ok(());
            }
            kill_cgroup(&dir, end)?;
            loop {
                match std::fs::remove_dir(&dir) {
                    // The kernel lets a cgroup go as soon as its processes have left it for good, which a killed process does a
                    // moment before it is gone: it may still be finishing the system call it was in. Wait for those too.
                    Ok(()) => {
                        return wait_gone(&format!("/{name}/{}", task_cgroup(task)?), true, end);
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                    Err(e) if std::time::Instant::now() >= end => {
                        return Err(io::Error::new(
                            e.kind(),
                            format!("the task's cgroup still has processes: {e}"),
                        ));
                    }
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(10)),
                }
            }
        }

        /// The cap new and existing leaves run under.
        pub fn cap(&self) -> u64 {
            *self.cap.lock()
        }

        /// Make `bytes` the cap of every leaf, existing ones included (the setting changed), except
        /// those with a cap of their own ([`Pool::set_user_cap`]).
        pub fn set_cap(&self, bytes: u64) -> io::Result<()> {
            *self.cap.lock() = bytes;
            let overrides = self.overrides.lock();
            for (name, leaf) in self.leaves.lock().iter() {
                write_limits(leaf.node(), overrides.get(name).copied().unwrap_or(bytes))?;
            }
            Ok(())
        }

        /// Give `user`'s leaf a cap of its own (`Some`), or take it back to the pool's (`None`); a leaf
        /// that exists is rewritten at once. A name that is not a crewmate's user is refused.
        pub fn set_user_cap(&self, user: &str, bytes: Option<u64>) -> io::Result<()> {
            let name = leaf_name(user).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "not a crewmate user")
            })?;
            let cap = {
                let mut overrides = self.overrides.lock();
                match bytes {
                    Some(b) => overrides.insert(name.clone(), b),
                    None => overrides.remove(&name),
                };
                bytes.unwrap_or_else(|| self.cap())
            };
            if let Some(leaf) = self.leaves.lock().get(&name) {
                write_limits(leaf.node(), cap)?;
            }
            Ok(())
        }

        /// Give `user`'s leaf its CPU and disk caps (`Limits::default()` takes them all off); a leaf that exists is
        /// rewritten at once, one made later starts with them. A name that is not a crewmate's user is refused. A
        /// controller that is not available here writes nothing (see [`Pool::controllers`]).
        pub fn set_user_limits(&self, user: &str, limits: Limits) -> io::Result<()> {
            let name = leaf_name(user).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "not a crewmate user")
            })?;
            self.rates.lock().insert(name.clone(), limits);
            if let Some(leaf) = self.leaves.lock().get(&name) {
                self.write_rates(leaf.node(), &limits)?;
            }
            Ok(())
        }

        /// The cap `user`'s leaf runs under now: its own, else the pool's.
        pub fn cap_of(&self, user: &str) -> u64 {
            leaf_name(user)
                .and_then(|n| self.overrides.lock().get(&n).copied())
                .unwrap_or_else(|| self.cap())
        }

        pub fn status(&self) -> Status {
            Status::on(self.cap())
        }

        /// `cpu.max` and `io.max` of one leaf, for the controllers that are available.
        fn write_rates(&self, dir: &Path, limits: &Limits) -> io::Result<()> {
            if self.cpu.available {
                std::fs::write(dir.join("cpu.max"), limits.cpu_max_line())?;
            }
            if self.io.available
                && let Some(dev) = &self.io.device
            {
                std::fs::write(dir.join("io.max"), limits.io_max_line(dev))?;
            }
            Ok(())
        }

        /// The leaf of `user`, created on first use (idempotent); `None` for a name that is not a
        /// crewmate's user.
        pub fn leaf(&self, user: &str) -> io::Result<std::sync::Arc<Leaf>> {
            let name = leaf_name(user).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "not a crewmate user")
            })?;
            let mut leaves = self.leaves.lock();
            if let Some(l) = leaves.get(&name) {
                return Ok(l.clone());
            }
            let dir = self.root.join(&name);
            std::fs::create_dir_all(&dir)?;
            write_limits(
                &dir,
                self.overrides
                    .lock()
                    .get(&name)
                    .copied()
                    .unwrap_or_else(|| self.cap()),
            )?;
            // The memory cap is what keeps one agent from the others; CPU and disk are extras that never keep an
            // agent from starting.
            let rates = self.rates.lock().get(&name).copied().unwrap_or_default();
            if let Err(e) = self.write_rates(&dir, &rates) {
                // i18n-ignore: log
                eprintln!("atlas crew-spawn: cannot set the CPU or disk limit of {name}: {e}");
            }
            let (join_dir, procs) = match self.delegate {
                Some(owner) => self.delegate_leaf(&dir, owner(user)?)?,
                None => {
                    let procs = OpenOptions::new()
                        .write(true)
                        .open(dir.join("cgroup.procs"))?;
                    (dir.clone(), procs)
                }
            };
            let leaf = std::sync::Arc::new(Leaf {
                join_dir,
                node: dir,
                procs,
                ephemeral: false,
            });
            leaves.insert(name, leaf.clone());
            Ok(leaf)
        }

        /// Delegate the leaf `dir` to `ids` ([`Pool::delegating`]): its controllers are enabled for children (the kernel allows
        /// that only while the node holds no process), the node and the child `daemon` are chowned together with the three
        /// files a delegatee writes, and the child is where the processes go; returns it with its open `cgroup.procs`.
        ///
        /// This does not rely on `CAP_DAC_OVERRIDE` (the containers unit has it in its bounding set, but root's way into a file
        /// that belongs to the crewmate should not depend on it): everything is taken back first (a helper that restarted finds
        /// the leaf already handed over), done, and handed over again, with the file the processes join opened in between and
        /// kept open (an open descriptor stays good after the chown).
        fn delegate_leaf(
            &self,
            dir: &Path,
            ids: super::super::exec::Ids,
        ) -> io::Result<(PathBuf, File)> {
            let child = dir.join(DAEMON_SUBGROUP);
            let owned = [dir, child.as_path()];
            let files = [
                "",
                "cgroup.procs",
                "cgroup.subtree_control",
                "cgroup.threads",
            ];
            let give = |uid: u32, gid: u32, missing_ok: bool| -> io::Result<()> {
                for d in owned {
                    for f in files {
                        match std::os::unix::fs::chown(d.join(f), Some(uid), Some(gid)) {
                            Err(e) if missing_ok && e.kind() == io::ErrorKind::NotFound => {}
                            r => r?,
                        }
                    }
                }
                Ok(())
            };
            give(0, 0, true)?;
            let enabled = std::fs::read_to_string(self.root.join("cgroup.subtree_control"))
                .unwrap_or_default();
            let line = enabled
                .split_whitespace()
                .filter(|c| matches!(*c, "memory" | "pids" | "cpu" | "io"))
                .map(|c| format!("+{c}"))
                .collect::<Vec<_>>()
                .join(" ");
            if !line.is_empty() {
                std::fs::write(dir.join("cgroup.subtree_control"), line)?;
            }
            match std::fs::create_dir(&child) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
            let procs = OpenOptions::new()
                .write(true)
                .open(child.join("cgroup.procs"))?;
            give(ids.uid, ids.gid, false)?;
            Ok((child, procs))
        }

        /// The budget the heavy node runs under (memory of every gate at once).
        pub fn heavy_cap(&self) -> u64 {
            self.heavy.lock().0
        }

        /// A new budget for the heavy jobs; the node, when it exists, is rewritten at once.
        pub fn set_heavy_cap(&self, bytes: u64) -> io::Result<()> {
            let mut heavy = self.heavy.lock();
            heavy.0 = bytes;
            if heavy.1 {
                std::fs::write(
                    self.root.join(super::HEAVY_NODE).join("memory.max"),
                    bytes.to_string(),
                )?;
            }
            Ok(())
        }

        /// A leaf for one heavy job of `user` (a gate): below the crew-wide heavy node, named after the crewmate, outside
        /// its agent leaf. The kernel kills the whole job when the node's budget is exhausted (`memory.oom.group`); the
        /// job's own `oom_kills` says so.
        pub fn heavy_leaf(&self, user: &str) -> io::Result<std::sync::Arc<Leaf>> {
            let slug = super::slug_of(user)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "not a crewmate user"))?;
            let node = self.ensure_heavy()?;
            let job = self
                .next_job
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = node.join(format!("{slug}-{job}"));
            std::fs::create_dir(&dir)?;
            let made = std::fs::write(dir.join("memory.oom.group"), "1").and_then(|()| {
                // Not every pool has the pids controller (the scratch cgroup of a test).
                let _ = std::fs::write(dir.join("pids.max"), PIDS_MAX.to_string());
                OpenOptions::new()
                    .write(true)
                    .open(dir.join("cgroup.procs"))
            });
            match made {
                Ok(procs) => Ok(std::sync::Arc::new(Leaf {
                    join_dir: dir.clone(),
                    node: dir,
                    procs,
                    ephemeral: true,
                })),
                Err(e) => {
                    let _ = std::fs::remove_dir(&dir);
                    Err(e)
                }
            }
        }

        /// The heavy node, made on first use: its budget, no swap, the controllers its leaves need, and an empty
        /// directory where an earlier helper left jobs behind.
        fn ensure_heavy(&self) -> io::Result<PathBuf> {
            let mut heavy = self.heavy.lock();
            let node = self.root.join(super::HEAVY_NODE);
            if !heavy.1 {
                std::fs::create_dir_all(&node)?;
                std::fs::write(node.join("memory.max"), heavy.0.to_string())?;
                let _ = std::fs::write(node.join("memory.swap.max"), "0");
                for old in std::fs::read_dir(&node)?.flatten() {
                    let _ = std::fs::remove_dir(old.path());
                }
                let enabled = std::fs::read_to_string(self.root.join("cgroup.subtree_control"))
                    .unwrap_or_default();
                let line = enabled
                    .split_whitespace()
                    .filter(|c| matches!(*c, "memory" | "pids"))
                    .map(|c| format!("+{c}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                if !line.is_empty() {
                    std::fs::write(node.join("cgroup.subtree_control"), line)?;
                }
                heavy.1 = true;
            }
            Ok(node)
        }
    }

    /// The name of a task's cgroup below its crewmate's leaf.
    fn task_cgroup(task: &str) -> io::Result<String> {
        if crate::crew::pane::is_plain_name(task) {
            Ok(format!("t-{task}"))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a plain task name",
            ))
        }
    }

    /// End every process of the cgroup `dir` and of its children. `cgroup.kill` where the kernel has it (5.14); else each pid of
    /// `cgroup.procs` is signalled until the file is empty. A cgroup that is gone is done.
    /// Wait until no thread of the machine is still running that was in a cgroup whose path ends with `suffix` (`/<parent>/<leaf>`),
    /// or `deadline` passes (an error). `cgroup.procs` and a removed directory say the processes left the cgroup, which a killed
    /// process does while it is still exiting (its files, signals and last system call are not done): `/proc/<pid>/task/<tid>/cgroup`
    /// keeps the path (`... (deleted)` once the directory is gone) until the thread is a zombie or gone, so this is the only place
    /// that says when nothing of the task can still run. `deleted_only`: match the directory of a task that was removed (a task of the
    /// same name started later has the same path, without the mark).
    fn wait_gone(suffix: &str, deleted_only: bool, deadline: std::time::Instant) -> io::Result<()> {
        let mark = format!("{suffix} (deleted)");
        let ours = |line: &str| line.ends_with(&mark) || (!deleted_only && line.ends_with(suffix));
        let live = |pid: &str, tid: &str| {
            let base = format!("/proc/{pid}/task/{tid}");
            let Ok(cg) = std::fs::read_to_string(format!("{base}/cgroup")) else {
                return false;
            };
            if !cg.lines().any(ours) {
                return false;
            }
            std::fs::read_to_string(format!("{base}/stat"))
                .ok()
                .and_then(|s| s.rsplit_once(") ").map(|(_, r)| r.chars().next()))
                .flatten()
                .is_some_and(|state| !matches!(state, 'Z' | 'X'))
        };
        loop {
            let mut any = false;
            for p in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
                let pid = p.file_name().to_string_lossy().into_owned();
                if !pid.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                for t in std::fs::read_dir(format!("/proc/{pid}/task"))
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    if live(&pid, &t.file_name().to_string_lossy()) {
                        any = true;
                    }
                }
            }
            if !any {
                return Ok(());
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::other(
                    "processes are still exiting after the kill",
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    fn kill_cgroup(dir: &Path, end: std::time::Instant) -> io::Result<()> {
        match std::fs::write(dir.join("cgroup.kill"), "1") {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound && !dir.is_dir() => return Ok(()),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            Err(_) => {}
        }
        loop {
            let procs = std::fs::read_to_string(dir.join("cgroup.procs")).unwrap_or_default();
            let mut any = false;
            for pid in procs.lines().filter_map(|l| l.trim().parse::<i32>().ok()) {
                any = true;
                // SAFETY: a plain kill(2); a pid that left already is `ESRCH`.
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            if !any {
                return Ok(());
            }
            if std::time::Instant::now() >= end {
                return Err(io::Error::other("processes are left after SIGKILL"));
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// `memory.max`, group kill and the process cap of one leaf. `memory.swap.max` is 0: swap would
    /// turn "killed at the cap" into a thrashing server.
    fn write_limits(dir: &Path, bytes: u64) -> io::Result<()> {
        std::fs::write(dir.join("memory.max"), bytes.to_string())?;
        std::fs::write(dir.join("memory.oom.group"), "1")?;
        // Not every kernel has swap accounting; a missing file is not a failure.
        let _ = std::fs::write(dir.join("memory.swap.max"), "0");
        std::fs::write(dir.join("pids.max"), PIDS_MAX.to_string())
    }

    /// The child's side, for `pre_exec`: write `0` (itself) to `cgroup.procs`. Only `write(2)` on an
    /// fd opened before the fork, so it is async-signal-safe.
    pub fn join(fd: RawFd) -> io::Result<()> {
        let zero = b"0";
        // SAFETY: write(2) of one byte from a static buffer to an open fd.
        let n = unsafe { libc::write(fd, zero.as_ptr().cast(), 1) };
        if n == 1 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::join;

/// The path of the cgroup the helper's unit owns, for `ReadWritePaths=` in the unit file.
pub fn unit_cgroup_path(unit: &str) -> PathBuf {
    // Joined as text: the CLI writes this into a unit file on whatever OS it runs, and a Windows
    // `Path::join` would put backslashes in a systemd unit.
    PathBuf::from(format!("{CGROUP_MOUNT}/system.slice/{unit}"))
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    use std::path::Path;

    use super::*;

    const GIB: u64 = 1 << 30;
    /// A uid no process of this machine has.
    #[cfg(target_os = "linux")]
    const UNUSED_UID: u32 = 4_000_000_000;

    #[test]
    fn the_default_cap_is_three_quarters_of_memory_shared_by_the_agents() {
        // 16 GiB, 4 agents: 12 GiB / 4 = 3 GiB each.
        assert_eq!(compute_cap(None, 16 * GIB, 4), 3 * GIB);
        // One agent may use three quarters of the machine.
        assert_eq!(compute_cap(None, 16 * GIB, 1), 12 * GIB);
    }

    #[test]
    fn the_default_cap_never_goes_below_one_gib() {
        // 2 GiB shared by 4: 384 MiB each would starve any agent.
        assert_eq!(compute_cap(None, 2 * GIB, 4), GIB);
        // A limit of 0 (settings forbid it, but the arithmetic must not divide by zero).
        assert_eq!(compute_cap(None, 8 * GIB, 0), 6 * GIB);
    }

    #[test]
    fn an_explicit_cap_wins_even_below_the_floor() {
        // The owner asked for it: 512 MiB is theirs to choose.
        assert_eq!(compute_cap(Some(512 << 20), 64 * GIB, 4), 512 << 20);
    }

    #[test]
    fn mem_total_reads_kilobytes_as_bytes() {
        let t = "MemTotal:       16384000 kB\nMemFree:  100 kB\n";
        assert_eq!(mem_total_of(t), Some(16_384_000 * 1024));
        assert_eq!(mem_total_of("MemFree: 1 kB\n"), None);
        assert_eq!(mem_total_of("MemTotal: lots kB\n"), None);
    }

    #[test]
    fn a_leaf_name_comes_only_from_a_crewmate_user() {
        assert_eq!(
            leaf_name("atlas-cm-3f2a9c1e5b7d").as_deref(),
            Some("cm-3f2a9c1e5b7d")
        );
        // These become a path component under a root helper: nothing but the exact shape.
        for bad in [
            "",
            "root",
            "atlas-cm-",
            "atlas-cm-../etc",
            "atlas-cm-3f2a9c1e5b7",
            "atlas-cm-3F2A9C1E5B7D",
            "atlas-cm-3f2a9c1e5b7d/x",
            "atlas-cm-3f2a9c1e5b7d\0",
        ] {
            assert_eq!(leaf_name(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn counter_reads_one_key_of_memory_events() {
        let ev = "low 0\nhigh 0\nmax 12\noom 3\noom_kill 2\noom_group_kill 1\n";
        assert_eq!(counter(ev, "oom_kill"), Some(2));
        // `oom` is not a prefix match of `oom_kill`, and the reverse.
        assert_eq!(counter(ev, "oom"), Some(3));
        assert_eq!(counter(ev, "nope"), None);
        assert_eq!(counter("oom_kill x\n", "oom_kill"), None);
    }

    #[test]
    fn sizes_read_the_way_people_say_them() {
        assert_eq!(human(3 * GIB), "3 GiB");
        assert_eq!(human(1536 << 20), "1.5 GiB");
        assert_eq!(human(512 << 20), "512 MiB");
        assert_eq!(human(64 << 20), "64 MiB");
    }

    #[test]
    fn the_oom_reason_names_the_cap_and_the_setting_to_raise() {
        let oom = |source| Oom {
            cap: 64 << 20,
            source,
            shared: false,
        };
        assert_eq!(
            oom_reason(oom(CapSource::Server)),
            "ran out of memory (cap 64 MiB); raise agent_memory_max"
        );
        assert_eq!(
            oom_reason(oom(CapSource::Group)),
            "ran out of memory (cap 64 MiB); raise the group's agent_memory_max"
        );
        assert_eq!(
            oom_reason(oom(CapSource::Crewmate)),
            "ran out of memory (cap 64 MiB); raise the crewmate's memory_max"
        );
    }

    // Shipped bug (#710): the leaf's `oom_kill` counter is one for every session of a crewmate, so with `concurrency`
    // above 1 the report said "ran out of memory" for a session that may never have used the memory. Alone it is exact;
    // with another session in the leaf it says only what the kernel counted and names the siblings.
    #[test]
    fn with_another_session_in_the_leaf_the_report_never_claims_this_one() {
        let shared = Oom {
            cap: 3 << 30,
            source: CapSource::Crewmate,
            shared: true,
        };
        let msg = oom_reason(shared);
        assert_eq!(
            msg,
            "a process of this crewmate was killed for memory during this run (cap 3 GiB for all its tasks together); raise the crewmate's memory_max"
        );
        assert!(!msg.contains("ran out of memory"), "{msg}");
        assert_eq!(
            with_concurrent_tasks(msg.clone(), &["t-2".into(), "t-3".into()]),
            format!("{msg}; tasks running at the same time: t-2, t-3")
        );
        // Alone, or any other error, is returned as it is.
        assert_eq!(with_concurrent_tasks(msg.clone(), &[]), msg);
        assert_eq!(
            with_concurrent_tasks("agent exited (code 1)".into(), &["t-2".into()]),
            "agent exited (code 1)"
        );
    }

    #[test]
    fn the_helpers_own_cgroup_is_read_from_the_v2_line_only() {
        assert_eq!(
            own_cgroup_of("0::/system.slice/atlas-crew-spawn.service/helper\n"),
            Some("/system.slice/atlas-crew-spawn.service/helper")
        );
        // A v1 or hybrid host lists controller lines too; only `0::` is the unified hierarchy.
        assert_eq!(own_cgroup_of("12:memory:/x\n0::/y\n"), Some("/y"));
        assert_eq!(own_cgroup_of("12:memory:/x\n"), None);
        assert_eq!(own_cgroup_of("0::relative\n"), None);
    }

    #[test]
    fn the_delegated_cgroup_is_the_one_above_the_helper_subgroup() {
        assert_eq!(
            delegated_root_of("/system.slice/atlas-crew-spawn.service/helper"),
            "/system.slice/atlas-crew-spawn.service"
        );
        // Older systemd: the helper is in the unit's cgroup itself.
        assert_eq!(
            delegated_root_of("/system.slice/atlas-crew-spawn.service"),
            "/system.slice/atlas-crew-spawn.service"
        );
    }

    // Incident (#385 CI): the CLI writes this path into a systemd unit; built with `Path::join` it had
    // backslashes when `atlas crew install` ran on Windows.
    #[test]
    fn the_unit_cgroup_path_is_a_unix_path_on_every_os() {
        assert_eq!(
            unit_cgroup_path("atlas-crew-spawn.service").to_str(),
            Some("/sys/fs/cgroup/system.slice/atlas-crew-spawn.service")
        );
    }

    #[test]
    fn the_status_json_is_what_clients_read() {
        let on = serde_json::to_value(Status::on(3 * GIB)).unwrap();
        assert_eq!(on, serde_json::json!({"available": true, "bytes": 3 * GIB}));
        let off = serde_json::to_value(Status::off("macOS has no cgroups")).unwrap();
        assert_eq!(
            off,
            serde_json::json!({"available": false, "reason": "macOS has no cgroups"})
        );
    }

    // ---- the real kernel: run by the root CI job (docs/contributing.md) ----
    //
    // The cap only means something with a real cgroup, so these tests run the production start-up
    // (`Pool::detect`) in a real delegated unit: each outer test re-executes this test binary under
    // `systemd-run` with the helper's cgroup settings, and the matching `inside_*` test does the work
    // there. Outside root + systemd as PID 1 the outer tests print why and pass; the `inside_*` tests do
    // nothing unless the harness started them.

    /// `systemctl --version` first number (`systemd 255 (255.4-1ubuntu8)`), or `None` without systemd.
    #[cfg(target_os = "linux")]
    fn systemd_version() -> Option<u32> {
        let out = std::process::Command::new("systemctl")
            .arg("--version")
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    }

    /// Run `inside` (the name of an `inside_*` test) in a transient unit with the helper's cgroup
    /// settings and return what it printed. `Err(reason)` when this machine cannot (not root, no systemd);
    /// a failing probe panics with its output. Below systemd 254 `DelegateSubgroup=` is left out, which
    /// is the layout `Pool::detect` must handle by moving itself down.
    #[cfg(target_os = "linux")]
    fn in_delegated_unit(inside: &str) -> Result<String, String> {
        // What the production unit asks for (`isolation::service_unit`).
        in_unit_delegating(inside, "memory pids cpu io")
    }

    /// [`in_delegated_unit`] with the controllers the unit delegates given (a unit installed before #710 has `memory pids`).
    #[cfg(target_os = "linux")]
    fn in_unit_delegating(inside: &str, delegate: &str) -> Result<String, String> {
        if atlas_core::sys::euid() != 0 || !Path::new("/run/systemd/system").is_dir() {
            return Err("needs root and systemd as PID 1".into());
        }
        let version = systemd_version().ok_or("no systemctl")?;
        if version < 236 {
            return Err(format!("systemd {version} has no Delegate=memory pids"));
        }
        let unit = format!("atlas-memcap-{inside}-{}", std::process::id());
        let mut cmd = std::process::Command::new("systemd-run");
        cmd.args(["--wait", "--collect", "--pipe", "--quiet"])
            .arg(format!("--unit={unit}"))
            .args([
                "-p",
                &format!("Delegate={delegate}"),
                "-p",
                "ProtectControlGroups=yes",
            ])
            .args([
                "-p",
                &format!(
                    "ReadWritePaths=-{}",
                    unit_cgroup_path(&format!("{unit}.service")).display()
                ),
            ]);
        if version >= 254 {
            cmd.args(["-p", &format!("DelegateSubgroup={HELPER_SUBGROUP}")]);
        }
        let out = cmd
            .args(["-E", &format!("ATLAS_MEMCAP_INSIDE={inside}")])
            .arg(std::env::current_exe().unwrap())
            .args(["--exact", "--ignored", "--nocapture"])
            .arg(format!("crew::spawn::cgroup::tests::{inside}"))
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "{inside} failed inside its unit (systemd {version}):\n{text}"
        );
        Ok(text)
    }

    /// Whether this process was started by [`in_delegated_unit`] for the test `name`.
    #[cfg(target_os = "linux")]
    fn inside(name: &str) -> bool {
        std::env::var("ATLAS_MEMCAP_INSIDE").is_ok_and(|v| v == name)
    }

    // The unit text is only a promise until systemd runs it: with the cgroup settings of
    // `atlas-crew-spawn.service` the helper's start-up finds its delegated cgroup, enables the
    // controllers, makes a leaf with the limits, rewrites them when the cap changes, refuses a name that
    // is not a crewmate, and still cannot write the rest of the hierarchy.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_unit_with_the_helpers_settings_gives_leaves_with_their_limits() {
        if let Err(why) = in_delegated_unit("inside_leaf_limits") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_unit_with_the_helpers_settings_gives_leaves_with_their_limits"]
    fn inside_leaf_limits() {
        if !inside("inside_leaf_limits") {
            return;
        }
        let pool = Pool::detect(256 << 20).expect("the unit's settings must give a usable cgroup");
        let user = "atlas-cm-3f2a9c1e5b7d";
        let leaf = pool.leaf(user).unwrap();
        let read = |f: &str| std::fs::read_to_string(leaf.node().join(f)).unwrap();
        assert_eq!(read("memory.max").trim(), (256u64 << 20).to_string());
        assert_eq!(read("memory.oom.group").trim(), "1");
        assert_eq!(read("pids.max").trim(), PIDS_MAX.to_string());
        // Created once: the same leaf comes back.
        assert_eq!(pool.leaf(user).unwrap().node(), leaf.node());
        // The setting changed: the leaf that exists is rewritten, not only new ones.
        pool.set_cap(128 << 20).unwrap();
        assert_eq!(read("memory.max").trim(), (128u64 << 20).to_string());
        // A name that is not a crewmate's user never becomes a path.
        assert!(pool.leaf("../../etc").is_err());
        // Only the unit's own subtree is writable: the hierarchy root stays read-only.
        assert!(
            std::fs::create_dir(Path::new(CGROUP_MOUNT).join("atlas-memcap-escape")).is_err(),
            "ProtectControlGroups=yes must keep the rest of the hierarchy read-only"
        );
    }

    // #1003: the containers helper's leaf is handed to the crewmate as cgroup v2 delegation wants it: no process in the node, the
    // controllers enabled for its children, node and `daemon` child owned by the crewmate (and the three files it writes), the
    // cap on the root-owned `memory.max` of the node, and the processes joined in the child. Run in a real delegated unit.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_delegated_leaf_belongs_to_the_crewmate_with_the_cap_above_it() {
        if let Err(why) = in_delegated_unit("inside_delegated_leaf") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_delegated_leaf_belongs_to_the_crewmate_with_the_cap_above_it"]
    fn inside_delegated_leaf() {
        use std::os::unix::fs::MetadataExt;
        if !inside("inside_delegated_leaf") {
            return;
        }
        let owner = |_: &str| {
            Ok(super::super::exec::Ids {
                uid: 65534,
                gid: 65534,
            })
        };
        let pool = Pool::detect(256 << 20).unwrap().delegating(owner);
        let leaf = pool.leaf("atlas-cm-3f2a9c1e5b7d").unwrap();
        let node = leaf.node();
        let read = |f: &str| std::fs::read_to_string(node.join(f)).unwrap();
        assert_eq!(read("memory.max").trim(), (256u64 << 20).to_string());
        assert!(
            read("cgroup.subtree_control").contains("memory"),
            "the node enables the controllers for its children"
        );
        assert_eq!(read("cgroup.procs").trim(), "", "no process in the node");
        assert_eq!(leaf.join_dir(), node.join(DAEMON_SUBGROUP));
        for (path, uid) in [
            (node.to_path_buf(), 65534),
            (node.join("cgroup.procs"), 65534),
            (node.join("cgroup.subtree_control"), 65534),
            (leaf.join_dir().to_path_buf(), 65534),
            (leaf.join_dir().join("cgroup.procs"), 65534),
            // The limits stay the helper's: a crewmate cannot raise its own cap.
            (node.join("memory.max"), 0),
            (node.join("pids.max"), 0),
        ] {
            assert_eq!(
                std::fs::metadata(&path).unwrap().uid(),
                uid,
                "{}",
                path.display()
            );
        }
        // The cap written later lands on the node, above the daemon's subtree.
        pool.set_cap(128 << 20).unwrap();
        assert_eq!(read("memory.max").trim(), (128u64 << 20).to_string());
        // The same leaf again, not a second delegation.
        assert_eq!(pool.leaf("atlas-cm-3f2a9c1e5b7d").unwrap().node(), node);
        // A helper that restarted finds the leaf already handed over, which root (no `CAP_DAC_OVERRIDE` needed or given) could
        // not open: it takes it back, joins, and hands it over again.
        let again = Pool::detect(256 << 20).unwrap().delegating(owner);
        let leaf = again.leaf("atlas-cm-3f2a9c1e5b7d").unwrap();
        assert_eq!(leaf.join_dir(), node.join(DAEMON_SUBGROUP));
        assert_eq!(
            std::fs::metadata(node.join("cgroup.procs")).unwrap().uid(),
            65534
        );
    }

    // #807: a crewmate's own cap is the leaf's `memory.max`, a change of the common cap leaves it alone, and taking
    // it off puts the common cap back, in a real delegated unit.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_leaf_with_its_own_cap_keeps_it_when_the_common_cap_changes() {
        if let Err(why) = in_delegated_unit("inside_user_caps") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_leaf_with_its_own_cap_keeps_it_when_the_common_cap_changes"]
    fn inside_user_caps() {
        if !inside("inside_user_caps") {
            return;
        }
        let pool = Pool::detect(256 << 20).expect("the unit's settings must give a usable cgroup");
        let (small, plain) = ("atlas-cm-aaaaaaaaaaaa", "atlas-cm-bbbbbbbbbbbb");
        let read = |user: &str| {
            std::fs::read_to_string(pool.leaf(user).unwrap().node().join("memory.max"))
                .unwrap()
                .trim()
                .to_string()
        };
        // A cap set before the leaf exists is the leaf's first one.
        pool.set_user_cap(small, Some(96 << 20)).unwrap();
        assert_eq!(read(small), (96u64 << 20).to_string());
        assert_eq!(read(plain), (256u64 << 20).to_string());
        assert_eq!(pool.cap_of(small), 96 << 20);
        assert_eq!(pool.cap_of(plain), 256 << 20);
        // The common cap changes: the leaf with its own cap is not touched, the other follows.
        pool.set_cap(128 << 20).unwrap();
        assert_eq!(read(small), (96u64 << 20).to_string());
        assert_eq!(read(plain), (128u64 << 20).to_string());
        // A cap changed while the leaf runs is written at once.
        pool.set_user_cap(small, Some(192 << 20)).unwrap();
        assert_eq!(read(small), (192u64 << 20).to_string());
        // Taking it off puts the common cap back.
        pool.set_user_cap(small, None).unwrap();
        assert_eq!(read(small), (128u64 << 20).to_string());
        assert_eq!(pool.cap_of(small), 128 << 20);
        // Only a crewmate's user has a leaf.
        assert!(pool.set_user_cap("../../etc", Some(1 << 30)).is_err());
    }

    // Incident (security review of the crew isolation, N3): the agent joined its leaf (memory cap, `pids.max`)
    // before `setuid`, but the helper's git request did not, so a hook of the crewmate's repo ran in the
    // helper's own cgroup, outside the crewmate's cap, and could get the helper itself killed for memory. Both now
    // become the crewmate through one function; a hook reads its own cgroup.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_git_request_runs_in_the_crewmates_leaf_under_its_cap() {
        if let Err(why) = in_delegated_unit("inside_git_leaf") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_git_request_runs_in_the_crewmates_leaf_under_its_cap"]
    fn inside_git_leaf() {
        use super::super::exec::{Ids, lookup};
        use super::super::protocol::{GitReq, Response};
        use super::super::server::{Config, Memory};

        fn as_nobody(_: &str) -> std::io::Result<Ids> {
            lookup("nobody")
        }
        if !inside("inside_git_leaf") {
            return;
        }
        let pool = Pool::detect(256 << 20).expect("the unit's settings must give a usable cgroup");
        let user = "atlas-cm-aaaaaaaaaaaa";
        let leaf_dir = pool.leaf(user).unwrap().node().to_path_buf();
        let nobody = lookup("nobody").expect("user nobody");
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("cm");
        let work = root.join("aaaaaaaaaaaa/work");
        std::fs::create_dir_all(&work).unwrap();
        let hook = t.path().join("hook.sh");
        std::fs::write(
            &hook,
            format!(
                "#!/bin/sh\ncat /proc/self/cgroup > {}/cg\nexit 1\n",
                work.display()
            ),
        )
        .unwrap();
        let run = |prog: &str, args: &[&str]| {
            let st = std::process::Command::new(prog)
                .args(args)
                .current_dir(&work)
                .status()
                .unwrap();
            assert!(st.success(), "{prog} {args:?}");
        };
        run("git", &["init", "-q"]);
        run(
            "git",
            &["config", "core.fsmonitor", &hook.to_string_lossy()],
        );
        run("chmod", &["755", &hook.to_string_lossy()]);
        let path = |p: &Path| p.to_string_lossy().into_owned();
        run(
            "chown",
            &[
                "-R",
                &format!("{}:{}", nobody.uid, nobody.gid),
                &path(&work),
            ],
        );
        run(
            "chmod",
            &[
                "755",
                &path(t.path()),
                &path(&root),
                &path(&root.join("aaaaaaaaaaaa")),
            ],
        );
        let cfg = Config {
            crew_uid: 0,
            cm_root: path(&root),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: vec![],
            resolve: as_nobody,
            memory: std::sync::Arc::new(Memory::On(Box::new(pool))),
            egress: || Ok(()),
            netns: |_| Ok(None),
            sessions_file: None,
        };
        let (resp, _) = super::super::git::run(
            &cfg,
            &GitReq {
                user: user.into(),
                args: vec!["status".into()],
                cwd: path(&work),
                token: None,
                timeout_secs: 30,
            },
        );
        assert!(matches!(resp, Response::Git { .. }), "{resp:?}");
        let cg = std::fs::read_to_string(work.join("cg")).expect("the hook never ran");
        let leaf = leaf_dir.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            cg.trim().ends_with(&format!("/{leaf}")),
            "the hook ran in {cg:?}, not in the crewmate's leaf {leaf}"
        );
    }

    // `Reap` (a crewmate's terminal ended, a crewmate deleted) ends everything in its leaf, whoever the processes run as: the
    // processes of a container are its subuids, which a kill by the crewmate's uid never sees. A root-owned process in the leaf
    // stands for them here (nothing but the cgroup can reach it); a process in another crewmate's leaf lives.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_reap_ends_every_process_in_the_crewmates_leaf_whatever_its_uid_and_no_other_leaf() {
        if let Err(why) = in_delegated_unit("inside_reap_leaf") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_reap_ends_every_process_in_the_crewmates_leaf_whatever_its_uid_and_no_other_leaf"]
    fn inside_reap_leaf() {
        use super::super::exec::Ids;
        use super::super::protocol::{Request, Response};
        use super::super::server::{Config, Memory, Server};
        use std::time::{Duration, Instant};

        // A uid nothing runs as. `Reap` also ends every process of the crewmate's uid, and the root tests of this module
        // run in parallel on the one machine: resolving to `nobody` here SIGKILLed the jobs the other tests run as `nobody`
        // (the "fits" gate of `inside_heavy_budget` died with no OOM kill and a 7 MiB peak: #1096).
        fn a_uid_nothing_runs_as(_: &str) -> std::io::Result<Ids> {
            Ok(Ids {
                uid: UNUSED_UID,
                gid: UNUSED_UID,
            })
        }
        if !inside("inside_reap_leaf") {
            return;
        }
        let pool = Pool::detect(256 << 20).expect("the unit's settings must give a usable cgroup");
        let (mine, other) = ("atlas-cm-aaaaaaaaaaaa", "atlas-cm-bbbbbbbbbbbb");
        let (mine_dir, other_dir) = (
            pool.leaf(mine).unwrap().node().to_path_buf(),
            pool.leaf(other).unwrap().node().to_path_buf(),
        );
        let put_in = |dir: &Path| {
            let child = std::process::Command::new("sleep")
                .arg("60")
                .spawn()
                .unwrap();
            std::fs::write(dir.join("cgroup.procs"), child.id().to_string()).unwrap();
            child
        };
        // Root-owned: a kill by the crewmate's uid (one nothing runs as here) cannot touch these two, only the leaf kill can.
        let (mut inside_leaf, mut inside_leaf2) = (put_in(&mine_dir), put_in(&mine_dir));
        let mut elsewhere = put_in(&other_dir);
        let cfg = Config {
            crew_uid: 0,
            cm_root: "/nonexistent".into(),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: vec![],
            resolve: a_uid_nothing_runs_as,
            memory: std::sync::Arc::new(Memory::On(Box::new(pool))),
            egress: || Ok(()),
            netns: |_| Ok(None),
            sessions_file: None,
        };
        let server = Server::new(cfg);
        let who = atlas_core::sys::PeerCred {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let (resp, _) = server.handle(
            who,
            0,
            Request::Reap {
                user: mine.to_string(),
            },
        );
        assert!(matches!(resp, Response::Done), "{resp:?}");
        let end = Instant::now() + Duration::from_secs(5);
        let gone = |c: &mut std::process::Child| loop {
            if c.try_wait().unwrap().is_some() {
                return true;
            }
            if Instant::now() > end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let (a, b) = (gone(&mut inside_leaf), gone(&mut inside_leaf2));
        let alive = elsewhere.try_wait().unwrap().is_none();
        let _ = elsewhere.kill();
        let _ = elsewhere.wait();
        let _ = inside_leaf.kill();
        let _ = inside_leaf2.kill();
        assert!(a && b, "a process of the leaf survived the reap");
        assert!(
            alive,
            "the reap of one crewmate ended a process of another's leaf"
        );
    }

    // #1004 (round 3, N4): a process a task leaves behind with `setsid` outlives the end of its session, and hostd then ran the end-of-task
    // git (and removed the tree) while it still could write there. Each confined task has a cgroup below its crewmate's leaf, and
    // `end_task` ends everything in it, the deserter too, and nothing of the task's sibling or of the crewmate's own leaf.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn ending_a_task_ends_what_it_left_with_setsid_and_nothing_of_its_siblings() {
        if let Err(why) = in_delegated_unit("inside_end_task") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by ending_a_task_ends_what_it_left_with_setsid_and_nothing_of_its_siblings"]
    fn inside_end_task() {
        use std::time::{Duration, Instant};
        if !inside("inside_end_task") {
            return;
        }
        let pool = Pool::detect(256 << 20).expect("the unit's settings must give a usable cgroup");
        let rig = Rig::new(&["aaaaaaaaaaaa"]);
        let user = "atlas-cm-aaaaaaaaaaaa";
        let pidfile = format!("{}/../deserter.pid", rig.root);
        let own = pool.leaf(user).unwrap();
        let (t1, t2) = (
            pool.task_leaf(user, "t1").unwrap(),
            pool.task_leaf(user, "t2").unwrap(),
        );
        assert_eq!(
            t1.node(),
            own.node(),
            "the limits and the counters stay on the crewmate's leaf"
        );
        let mut a = rig.start_in(
            t1.procs_fd(),
            user,
            &format!(
                "setsid sleep 600 </dev/null >/dev/null 2>&1 & echo $! > {pidfile}; exec sleep 600"
            ),
        );
        let mut b = rig.start_in(t2.procs_fd(), user, "exec sleep 600");
        let mut c = rig.start_in(own.procs_fd(), user, "exec sleep 600");
        let started = Instant::now();
        let deserter: i32 = loop {
            if let Some(pid) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|t| t.trim().parse().ok())
            {
                break pid;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no deserter");
            std::thread::sleep(Duration::from_millis(20));
        };
        let alive = |pid: i32| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|s| s.rsplit(") ").next().is_some_and(|r| !r.starts_with('Z')))
        };
        assert!(alive(deserter), "the deserter is not running");
        // The shell wrote the pid before the child had called `setsid`: killing the session's group then kills it too. Wait until
        // it leads a session of its own (field 6 of `stat` is the session id).
        let leads_a_session = |pid: i32| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|s| {
                    s.rsplit_once(") ")
                        .and_then(|(_, r)| r.split(' ').nth(3).map(str::to_owned))
                })
                .is_some_and(|sid| sid == pid.to_string())
        };
        while !leads_a_session(deserter) {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the deserter never left the session"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let task_dir = t1.node().join("t-t1");
        assert!(task_dir.is_dir());
        // The task's own session ending does not reach what called `setsid`: that is the finding.
        atlas_core::sys::kill_group(a.child.id(), atlas_core::sys::SIGKILL).ok();
        a.child.wait().ok();
        assert!(
            alive(deserter),
            "killing the session's group reached the deserter"
        );
        pool.end_task(user, "t1", soon()).unwrap();
        assert!(
            !alive(deserter),
            "the deserter outlived the end of its task"
        );
        assert!(!task_dir.exists(), "the task's cgroup is not removed");
        assert!(
            b.child.try_wait().unwrap().is_none(),
            "a sibling task was ended"
        );
        assert!(
            c.child.try_wait().unwrap().is_none(),
            "the crewmate's own leaf was ended"
        );
        // Ending a task that has none, or twice, is nothing to do; a name that is not a task's is refused.
        pool.end_task(user, "t1", soon()).unwrap();
        pool.end_task(user, "never-ran", soon()).unwrap();
        assert!(pool.end_task(user, "../x", soon()).is_err());
        end(&mut b);
        end(&mut c);
    }

    /// A deadline for an `EndTask` of a test.
    #[cfg(target_os = "linux")]
    fn soon() -> std::time::Instant {
        std::time::Instant::now() + std::time::Duration::from_secs(10)
    }

    // #1004 (round 4, M2): a gate runs in a leaf below the heavy node, not in its task's cgroup, and the leaf was forgotten when the gate's
    // session ended: a process the gate left with `setsid` survived `EndTask` and could write while hostd removed the task's tree.
    // `EndTask` now ends the cgroups of the task's gates too, and answers when they are empty.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn ending_a_task_also_ends_what_its_gate_left_with_setsid() {
        if let Err(why) = in_delegated_unit("inside_end_task_gate") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by ending_a_task_also_ends_what_its_gate_left_with_setsid"]
    fn inside_end_task_gate() {
        use super::super::exec::Ids;
        use super::super::protocol::{Request, Response};
        use super::super::server::{Config, Memory, Server};
        use std::time::{Duration, Instant};
        fn a_uid_nothing_runs_as(_: &str) -> std::io::Result<Ids> {
            Ok(Ids {
                uid: UNUSED_UID,
                gid: UNUSED_UID,
            })
        }
        if !inside("inside_end_task_gate") {
            return;
        }
        let pool = Pool::detect(256 << 20).expect("the unit's settings must give a usable cgroup");
        let rig = Rig::new(&["aaaaaaaaaaaa"]);
        let user = "atlas-cm-aaaaaaaaaaaa";
        let pidfile = format!("{}/../gate-deserter.pid", rig.root);
        let gate = pool.heavy_leaf(user).unwrap();
        // The gate: its session ends at once, and what it left in a session of its own stays in the gate's cgroup.
        let mut s = rig.start_in(
            gate.procs_fd(),
            user,
            &format!("setsid sleep 600 </dev/null >/dev/null 2>&1 & echo $! > {pidfile}"),
        );
        s.child.wait().ok();
        let started = Instant::now();
        let deserter: i32 = loop {
            if let Some(pid) = std::fs::read_to_string(&pidfile)
                .ok()
                .and_then(|t| t.trim().parse().ok())
            {
                break pid;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no deserter");
            std::thread::sleep(Duration::from_millis(20));
        };
        let alive = |pid: i32| {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|s| s.rsplit(") ").next().is_some_and(|r| !r.starts_with('Z')))
        };
        assert!(alive(deserter), "the gate's deserter is not running");
        let cfg = Config {
            crew_uid: 0,
            cm_root: "/nonexistent".into(),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: vec![],
            resolve: a_uid_nothing_runs_as,
            memory: std::sync::Arc::new(Memory::On(Box::new(pool))),
            egress: || Ok(()),
            netns: |_| Ok(None),
            sessions_file: None,
        };
        let server = Server::new(cfg);
        server.remember_gate(user, "t1", gate);
        let who = atlas_core::sys::PeerCred {
            uid: 0,
            gid: 0,
            pid: 1,
        };
        let (resp, _) = server.handle(
            who,
            0,
            Request::EndTask {
                user: user.to_string(),
                task: "t1".to_string(),
            },
        );
        assert!(matches!(resp, Response::Done), "{resp:?}");
        assert!(
            !alive(deserter),
            "the process the gate left outlived EndTask"
        );
    }

    /// A shell that allocates `mb` MiB and holds it: a variable made of that many bytes stays resident
    /// (ubuntu-latest has `head`, `tr` and `sh`; no compiler or python is assumed).
    #[cfg(target_os = "linux")]
    fn hog(mb: u64) -> String {
        format!(
            "x=$(head -c {} /dev/zero | tr '\\0' a); echo allocated; sleep 30",
            mb << 20
        )
    }

    // The point of #296: an agent that allocates past its cap is killed by the kernel, alone; its sibling
    // in another crewmate's leaf lives; and the leaf's `oom_kill` count shows it was a memory kill.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn an_agent_over_its_cap_is_oom_killed_alone_and_the_kill_is_visible() {
        if let Err(why) = in_delegated_unit("inside_oom_kill") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by an_agent_over_its_cap_is_oom_killed_alone_and_the_kill_is_visible"]
    fn inside_oom_kill() {
        use super::super::exec::{Where, lookup, spawn_capped};
        use super::super::protocol::{Mode, SpawnReq};
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::process::ExitStatusExt;
        use std::time::{Duration, Instant};

        if !inside("inside_oom_kill") {
            return;
        }
        // The agents run as `nobody`, as root would drop them for a crewmate.
        let nobody = lookup("nobody").expect("user nobody");
        let pool = Pool::detect(64 << 20).expect("the unit's settings must give a usable cgroup");
        let t = tempfile::tempdir().unwrap();
        let (user_a, user_b) = ("atlas-cm-aaaaaaaaaaaa", "atlas-cm-bbbbbbbbbbbb");
        for slug in ["aaaaaaaaaaaa", "bbbbbbbbbbbb"] {
            std::fs::create_dir_all(t.path().join(format!("cm/{slug}/work"))).unwrap();
        }
        let engines = t.path().join("engines");
        std::fs::create_dir_all(&engines).unwrap();
        let bin = engines.join("claude");
        std::fs::write(&bin, "#!/bin/sh\neval \"$FAKE\"\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The temp tree is root's 0700: open it to `nobody`.
        assert!(
            std::process::Command::new("chmod")
                .args(["-R", "a+rwX"])
                .arg(t.path())
                .status()
                .unwrap()
                .success()
        );
        let engines_s = engines.to_string_lossy().into_owned();
        let root = t.path().join("cm").to_string_lossy().into_owned();
        let start = |user: &str, slug: &str, fake: &str| {
            // The child's PATH is exactly these directories (`exec::pinned_path`): the engine's, then the
            // system's, which is where `head`, `tr` and `sleep` of the hog live.
            let w = Where {
                engines: &[engines_s.as_str(), "/usr/bin", "/bin"],
                cm_root: &root,
                capture: crate::crew::spawn::layout::CAPTURE_DIR,
                rustup_home: crate::crew::spawn::layout::RUSTUP_HOME,
            };
            let req = SpawnReq {
                user: user.into(),
                argv: vec!["claude".into()],
                env: [("FAKE".to_string(), fake.to_string())].into(),
                cwd: format!("{root}/{slug}/work"),
                mode: Mode::Pipe,
                cols: 80,
                rows: 24,
                task: None,
            };
            let leaf = pool.leaf(user).unwrap();
            let before = leaf.oom_kills();
            let s = spawn_capped(&w, &req, nobody, "/tmp", Some(leaf.procs_fd()), None).unwrap();
            (s, leaf, before)
        };
        let (mut sibling, sibling_leaf, _) = start(user_b, "bbbbbbbbbbbb", "echo alive; sleep 600");
        let (mut hogger, leaf, before) = start(user_a, "aaaaaaaaaaaa", &hog(256));

        let t0 = Instant::now();
        let status = loop {
            if let Some(st) = hogger.child.try_wait().unwrap() {
                break st;
            }
            assert!(
                t0.elapsed() < atlas_core::scaling::HANG,
                "the hog was never killed"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(
            status.signal(),
            Some(atlas_core::sys::SIGKILL),
            "{status:?}"
        );
        assert!(
            leaf.oom_kills() > before,
            "memory.events oom_kill did not grow"
        );
        let mut out = String::new();
        std::fs::File::from(hogger.fd.try_clone().unwrap())
            .read_to_string(&mut out)
            .ok();
        assert!(
            !out.contains("allocated"),
            "it must die before it finishes allocating: {out:?}"
        );

        // The sibling, in its own leaf, was not touched and never saw an OOM kill.
        assert!(
            sibling.child.try_wait().unwrap().is_none(),
            "the sibling was killed too"
        );
        assert_eq!(sibling_leaf.oom_kills(), 0);
        sibling.child.kill().ok();
        sibling.child.wait().ok();
    }

    // ---- CPU and disk limits (#710): the kernel half, in a real delegated unit ----

    /// A scratch crew tree and the helper's own spawn path: agents start as `nobody`, as root would drop them for a
    /// crewmate, in the leaf of the user they are given.
    #[cfg(target_os = "linux")]
    struct Rig {
        _dir: tempfile::TempDir,
        engines: String,
        root: String,
        nobody: super::super::exec::Ids,
    }

    #[cfg(target_os = "linux")]
    impl Rig {
        fn new(slugs: &[&str]) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let nobody = super::super::exec::lookup("nobody").expect("user nobody");
            let t = tempfile::tempdir().unwrap();
            for slug in slugs {
                std::fs::create_dir_all(t.path().join(format!("cm/{slug}/work"))).unwrap();
            }
            // The crew's heavy queue (#970): the directory and one slot file.
            std::fs::create_dir_all(t.path().join("cm/heavy")).unwrap();
            std::fs::write(t.path().join("cm/heavy/slot-0.lock"), "").unwrap();
            let engines = t.path().join("engines");
            std::fs::create_dir_all(&engines).unwrap();
            let bin = engines.join("claude");
            std::fs::write(&bin, "#!/bin/sh\neval \"$FAKE\"\n").unwrap();
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            // The temp tree is root's 0700: open it to `nobody`.
            assert!(
                std::process::Command::new("chmod")
                    .args(["-R", "a+rwX"])
                    .arg(t.path())
                    .status()
                    .unwrap()
                    .success()
            );
            Self {
                engines: engines.to_string_lossy().into_owned(),
                root: t.path().join("cm").to_string_lossy().into_owned(),
                _dir: t,
                nobody,
            }
        }

        /// Start `fake` (a shell line) as `user`, joining `procs` (an open `cgroup.procs`).
        fn start_in(
            &self,
            procs: std::os::fd::RawFd,
            user: &str,
            fake: &str,
        ) -> super::super::exec::Started {
            use super::super::protocol::{Mode, SpawnReq};
            let slug = &user["atlas-cm-".len()..];
            // The child's PATH is exactly these directories (`exec::pinned_path`): the engine's, then the system's,
            // which is where `sh`, `taskset`, `dd` and `flock` live.
            let w = super::super::exec::Where {
                engines: &[self.engines.as_str(), "/usr/bin", "/bin"],
                cm_root: &self.root,
                capture: crate::crew::spawn::layout::CAPTURE_DIR,
                rustup_home: crate::crew::spawn::layout::RUSTUP_HOME,
            };
            let req = SpawnReq {
                user: user.into(),
                argv: vec!["claude".into()],
                env: [("FAKE".to_string(), fake.to_string())].into(),
                cwd: format!("{}/{slug}/work", self.root),
                mode: Mode::Pipe,
                cols: 80,
                rows: 24,
                task: None,
            };
            super::super::exec::spawn_capped(&w, &req, self.nobody, "/tmp", Some(procs), None)
                .unwrap()
        }

        /// Start `fake` as `user` in its leaf of `pool`.
        fn start(
            &self,
            pool: &Pool,
            user: &str,
            fake: &str,
        ) -> (super::super::exec::Started, std::sync::Arc<Leaf>) {
            let leaf = pool.leaf(user).unwrap();
            (self.start_in(leaf.procs_fd(), user, fake), leaf)
        }
    }

    /// `n` busy loops of a shell, all pinned to CPU 0 with `taskset`, so that two leaves compete for one core whatever
    /// the machine has.
    #[cfg(target_os = "linux")]
    fn busy_on_one_core(n: u32) -> String {
        format!(
            "exec taskset -c 0 sh -c 'i=0; while [ $i -lt {n} ]; do (while :; do :; done) & i=$((i+1)); done; wait'"
        )
    }

    /// End everything a session started (its own process group), and wait for the leader.
    #[cfg(target_os = "linux")]
    fn end(s: &mut super::super::exec::Started) {
        atlas_core::sys::kill_group(s.child.id(), atlas_core::sys::SIGKILL).ok();
        s.child.kill().ok();
        s.child.wait().ok();
    }

    // The issue's acceptance, on a real kernel: a crewmate with eight busy threads cannot take the CPU from one with a
    // single thread. Both are pinned to one core, so the contention is the same on a 2-core runner and a 64-core
    // server. Before #710 the leaves had no `cpu` controller, every thread competed on its own and the lone one got
    // about 1/9; with the controller on and the kernel's default weight each leaf gets about half. The tolerance is
    // 35 % to 65 % of the CPU the two used together, measured from `cpu.stat` over 5 seconds.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_crewmate_with_many_busy_threads_cannot_starve_one_with_one() {
        if let Err(why) = in_delegated_unit("inside_cpu_fairness") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_crewmate_with_many_busy_threads_cannot_starve_one_with_one"]
    fn inside_cpu_fairness() {
        use std::time::Duration;
        if !inside("inside_cpu_fairness") {
            return;
        }
        let pool = Pool::detect(1 << 30).expect("the unit's settings must give a usable cgroup");
        assert!(
            pool.controllers().cpu.available,
            "the cpu controller must be enabled below the helper's cgroup: {:?}",
            pool.controllers()
        );
        let rig = Rig::new(&["aaaaaaaaaaaa", "bbbbbbbbbbbb"]);
        let (mut many, leaf_a) = rig.start(&pool, "atlas-cm-aaaaaaaaaaaa", &busy_on_one_core(8));
        let (mut one, leaf_b) = rig.start(&pool, "atlas-cm-bbbbbbbbbbbb", &busy_on_one_core(1));
        std::thread::sleep(Duration::from_secs(1));
        let (a0, b0) = (leaf_a.stats().cpu_usage_us, leaf_b.stats().cpu_usage_us);
        std::thread::sleep(Duration::from_secs(5));
        let (a1, b1) = (leaf_a.stats().cpu_usage_us, leaf_b.stats().cpu_usage_us);
        // The leaves' own processes joined the join target of each leaf.
        let procs = std::fs::read_to_string(leaf_b.join_dir().join("cgroup.procs")).unwrap();
        end(&mut many);
        end(&mut one);
        assert!(!procs.trim().is_empty(), "nothing joined the leaf");
        let (da, db) = ((a1 - a0) as f64, (b1 - b0) as f64);
        let share = db / (da + db);
        assert!(
            (0.35..=0.65).contains(&share),
            "the lone busy thread got {:.0} % of the CPU the two crewmates used (8 threads: {da} us, 1 thread: {db} us); \
             fair weights give each about half",
            share * 100.0
        );
    }

    // A hard cap: 50 % of one core holds a busy loop to half a core on an idle machine, `cpu.stat` counts the throttling,
    // and taking the cap off lets it run again.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_cpu_cap_holds_the_leaf_at_its_share_and_counts_the_throttling() {
        if let Err(why) = in_delegated_unit("inside_cpu_cap") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_cpu_cap_holds_the_leaf_at_its_share_and_counts_the_throttling"]
    fn inside_cpu_cap() {
        use super::super::limits::Limits;
        use std::time::Duration;
        if !inside("inside_cpu_cap") {
            return;
        }
        let pool = Pool::detect(1 << 30).expect("the unit's settings must give a usable cgroup");
        let user = "atlas-cm-aaaaaaaaaaaa";
        let rig = Rig::new(&["aaaaaaaaaaaa"]);
        // A limit set before the leaf exists is the leaf's first one.
        pool.set_user_limits(
            user,
            Limits {
                cpu_max_pct: Some(50),
                ..Limits::default()
            },
        )
        .unwrap();
        let (mut s, leaf) = rig.start(&pool, user, "exec sh -c 'while :; do :; done'");
        let used = |secs: u64| {
            let u0 = leaf.stats().cpu_usage_us;
            std::thread::sleep(Duration::from_secs(secs));
            (leaf.stats().cpu_usage_us - u0) as f64 / 1e6 / secs as f64
        };
        std::thread::sleep(Duration::from_secs(1));
        let capped = used(5);
        let stats = leaf.stats();
        assert_eq!(
            std::fs::read_to_string(leaf.node().join("cpu.max"))
                .unwrap()
                .trim(),
            "50000 100000"
        );
        assert!(
            (0.30..=0.60).contains(&capped),
            "a 50 % cap let the loop use {:.0} % of a core",
            capped * 100.0
        );
        assert!(stats.cpu_nr_throttled > 0, "{stats:?}");
        assert!(stats.cpu_throttled_us > 0, "{stats:?}");
        // Taking the cap off rewrites the file of the leaf that runs.
        pool.set_user_limits(user, Limits::default()).unwrap();
        assert_eq!(
            std::fs::read_to_string(leaf.node().join("cpu.max"))
                .unwrap()
                .trim(),
            "max 100000"
        );
        std::thread::sleep(Duration::from_secs(1));
        let free = used(3);
        end(&mut s);
        assert!(
            free >= 0.70,
            "without the cap the loop used {:.0} % of a core",
            free * 100.0
        );
    }

    // A unit installed before #710 delegates `memory pids` only: the memory cap works, CPU and disk say why they do not,
    // and a limit asked for is not an error that stops an agent from starting.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_unit_that_does_not_delegate_cpu_reports_it_and_keeps_the_memory_cap() {
        if let Err(why) = in_unit_delegating("inside_no_cpu", "memory pids") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_unit_that_does_not_delegate_cpu_reports_it_and_keeps_the_memory_cap"]
    fn inside_no_cpu() {
        use super::super::limits::Limits;
        if !inside("inside_no_cpu") {
            return;
        }
        let pool = Pool::detect(256 << 20).expect("memory and pids are delegated");
        let c = pool.controllers();
        // What the unit really delegates is up to systemd (a newer one may enable cpu for a unit that did not ask for
        // it): what the controllers report must be what the kernel then allows below the helper's cgroup.
        for control in [&c.cpu, &c.io] {
            assert_eq!(control.available, control.reason.is_none(), "{c:?}");
        }
        if !c.cpu.available {
            assert!(
                c.cpu
                    .reason
                    .as_deref()
                    .unwrap_or("")
                    .contains("cpu controller"),
                "{c:?}"
            );
        }
        let user = "atlas-cm-aaaaaaaaaaaa";
        pool.set_user_limits(
            user,
            Limits {
                cpu_max_pct: Some(50),
                ..Limits::default()
            },
        )
        .unwrap();
        let leaf = pool.leaf(user).unwrap();
        assert_eq!(
            std::fs::read_to_string(leaf.node().join("memory.max"))
                .unwrap()
                .trim(),
            (256u64 << 20).to_string()
        );
        // A cap on a controller that is not there is not written (and is not an error that stops the agent).
        assert_eq!(leaf.node().join("cpu.max").exists(), c.cpu.available);
    }

    // `io.max` goes to one block device. On this machine: the disk the filesystem of the crew's files is on is found, a
    // cap written for it holds a direct write and a direct read of the leaf's agent, and the kernel's own refusal to
    // limit a partition (decision 4 of the design note) is observed, not assumed.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn an_io_cap_throttles_reads_and_writes_of_the_leaf_on_the_whole_disk() {
        match in_delegated_unit("inside_io_cap") {
            Err(why) => crate::crew::spawn::testing::skipped(format_args!("{why}")),
            Ok(text) => {
                if let Some(line) = text.lines().find(|l| l.contains(IO_CAP_SKIP)) {
                    report_io_cap_skip(line);
                }
            }
        }
    }

    /// What the inside test prints, with the reason, when this machine cannot show an `io.max` cap.
    #[cfg(target_os = "linux")]
    const IO_CAP_SKIP: &str = "io cap not exercised:";

    /// Say, on the real stdout (which the test harness does not capture, so a pass shows it), that the io cap was not
    /// exercised: the disk, the evidence and the runner image. CI's next step lifts the line into a `::warning` annotation
    /// (`.github/workflows/ci.yml`, "Say what the root tests could not show").
    #[cfg(target_os = "linux")]
    fn report_io_cap_skip(evidence: &str) {
        use std::io::Write;
        let image = format!(
            "{} {}",
            std::env::var("ImageOS").unwrap_or_else(|_| "unknown image".into()),
            std::env::var("ImageVersion").unwrap_or_default()
        );
        let _ = writeln!(
            std::io::stdout(),
            "{} (runner image {})",
            evidence.trim(),
            image.trim()
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by an_io_cap_throttles_reads_and_writes_of_the_leaf_on_the_whole_disk"]
    fn inside_io_cap() {
        use super::super::limits::{Limits, io_device_for_path, major_minor};
        use std::os::unix::fs::MetadataExt;
        use std::time::Instant;
        if !inside("inside_io_cap") {
            return;
        }
        let dir = Path::new("/var/tmp/atlas-io-cap-test");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
        let _cleanup = scopeguard_remove(dir);
        let disk = match io_device_for_path(dir) {
            Ok(d) => d,
            Err(why) => {
                eprintln!("{IO_CAP_SKIP} {why}");
                return;
            }
        };
        let pool = Pool::detect(1 << 30)
            .expect("the unit's settings must give a usable cgroup")
            .with_io_device(Ok(disk.clone()));
        assert_eq!(
            pool.controllers().io.device.as_deref(),
            Some(disk.as_str()),
            "{:?}",
            pool.controllers()
        );
        let user = "atlas-cm-aaaaaaaaaaaa";
        let rig = Rig::new(&["aaaaaaaaaaaa"]);
        let file = dir.join("f");
        // `dd`'s own words go to a file: a `dd` that failed at once (no direct I/O on this file system, no permission)
        // would otherwise look like a write the cap did not slow down.
        let err = dir.join("dd.err");
        let write = format!(
            "dd if=/dev/zero of={} bs=1M count=32 oflag=direct 2>>{}",
            file.display(),
            err.display()
        );
        let read = format!(
            "dd if={} of=/dev/null bs=1M iflag=direct 2>>{}",
            file.display(),
            err.display()
        );
        let attempt = |limits: Limits, fake: &str| -> Result<f64, String> {
            pool.set_user_limits(user, limits).unwrap();
            let (mut s, leaf) = rig.start(&pool, user, &format!("exec sh -c '{fake}'"));
            let t = Instant::now();
            let status = s.child.wait().unwrap();
            let took = t.elapsed().as_secs_f64();
            if status.success() {
                return Ok(took);
            }
            Err(format!(
                "`{fake}` failed ({status}) after {took:.2} s: {}\ndisk {disk}, io.max: {}",
                std::fs::read_to_string(&err).unwrap_or_default(),
                std::fs::read_to_string(leaf.node().join("io.max")).unwrap_or_default()
            ))
        };
        let run = |limits: Limits, fake: &str| -> f64 {
            attempt(limits, fake).unwrap_or_else(|e| panic!("{e}"))
        };
        // The cap is on the block layer of `disk`, and only direct I/O that really reaches it is slowed or counted by it.
        // A runner whose /var/tmp is on a file system that answers O_DIRECT some other way (found on a GitHub runner of
        // the ubuntu-26.04 image: 32 MiB "written" at 3.4 GB/s, the direct read refused with EINVAL, `io.stat` empty)
        // cannot show a cap at all. Without the cap, the leaf's own `io.stat` must count what `dd` moved on `disk`;
        // when it does not, the test says so and stops, and when it does, a cap that does not slow it is a failure.
        let counted = |l: &std::sync::Arc<Leaf>| {
            let all = l.stats().io;
            let d = all.iter().find(|d| d.dev == disk);
            (d.map_or(0, |d| d.rbytes), d.map_or(0, |d| d.wbytes), all)
        };
        let probe = (|| -> Result<(), String> {
            attempt(Limits::default(), &write)?;
            attempt(Limits::default(), &read)?;
            let (r, w, all) = counted(&pool.leaf(user).unwrap());
            if r < 32 << 20 || w < 32 << 20 {
                return Err(format!(
                    "io.stat of the leaf counts {r} bytes read and {w} bytes written on {disk} for 32 MiB each way ({all:?})"
                ));
            }
            Ok(())
        })();
        if let Err(why) = probe {
            eprintln!(
                "{IO_CAP_SKIP} direct I/O on {} is not seen by the block layer of {disk}: {}",
                dir.display(),
                // One line: the outer test lifts it into a GitHub annotation.
                why.lines().collect::<Vec<_>>().join("; ")
            );
            return;
        }
        let free_write = run(Limits::default(), &write);
        let capped_write = run(
            Limits {
                io_write_bps_max: Some(8 << 20),
                ..Limits::default()
            },
            &write,
        );
        let free_read = run(Limits::default(), &read);
        let capped_read = run(
            Limits {
                io_read_bps_max: Some(8 << 20),
                ..Limits::default()
            },
            &read,
        );
        let leaf = pool.leaf(user).unwrap();
        let line = std::fs::read_to_string(leaf.node().join("io.max")).unwrap();
        assert!(
            line.contains(&disk) && line.contains("rbps=8388608"),
            "{line}"
        );
        // 32 MiB at 8 MiB/s is 4 seconds; the kernel lets a little through at the start, so 2.5 s is the floor.
        assert!(
            capped_write >= 2.5,
            "a write cap of 8 MiB/s: 32 MiB took {capped_write:.2} s (free: {free_write:.2} s); disk {disk}, file on {:?}, io.max {line:?}, io.stat {:?}, dd said {:?}",
            major_minor(std::fs::metadata(dir).unwrap().dev()),
            std::fs::read_to_string(leaf.node().join("io.stat")).unwrap_or_default(),
            std::fs::read_to_string(&err).unwrap_or_default()
        );
        assert!(
            capped_read >= 2.5,
            "a read cap of 8 MiB/s: 32 MiB took {capped_read:.2} s (free: {free_read:.2} s)"
        );
        // The kernel's own rule about partitions: when the files are on a partition, `io.max` is refused for it and
        // only the whole disk takes the cap.
        let (maj, min) = major_minor(std::fs::metadata(dir).unwrap().dev());
        let fs_dev = format!("{maj}:{min}");
        if fs_dev != disk {
            let refused =
                std::fs::write(leaf.node().join("io.max"), format!("{fs_dev} wbps=1048576"));
            assert!(
                refused.is_err(),
                "the kernel took io.max for the partition {fs_dev}: decision 4 of the design note needs revising"
            );
        }
    }

    /// Remove `dir` when dropped.
    #[cfg(target_os = "linux")]
    fn scopeguard_remove(dir: &Path) -> impl Drop {
        struct Rm(std::path::PathBuf);
        impl Drop for Rm {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).ok();
            }
        }
        Rm(dir.to_path_buf())
    }

    // The two claims of the design note about a leaf per task, observed on this kernel: a cgroup with processes cannot
    // enable controllers for children (so a leaf that runs cannot be turned into an inner node in place), and with
    // `memory.oom.group` and the cap on the inner node, a task leaf below it that goes over the cap takes every other
    // task leaf of the node down with it while a crewmate outside the node lives.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn an_inner_node_at_its_cap_kills_every_task_leaf_and_each_session_names_the_cap() {
        if let Err(why) = in_delegated_unit("inside_inner_node") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by an_inner_node_at_its_cap_kills_every_task_leaf_and_each_session_names_the_cap"]
    fn inside_inner_node() {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::ExitStatusExt;
        use std::time::{Duration, Instant};
        if !inside("inside_inner_node") {
            return;
        }
        let pool = Pool::detect(64 << 20).expect("the unit's settings must give a usable cgroup");
        let rig = Rig::new(&["aaaaaaaaaaaa", "bbbbbbbbbbbb", "cccccccccccc"]);
        let (node_user, other_user, running_user) = (
            "atlas-cm-aaaaaaaaaaaa",
            "atlas-cm-bbbbbbbbbbbb",
            "atlas-cm-cccccccccccc",
        );
        // 1. A leaf that runs cannot get children with controllers.
        let (mut sleeper, running) = rig.start(&pool, running_user, "exec sleep 600");
        let refused = std::fs::write(running.node().join("cgroup.subtree_control"), "+memory");
        end(&mut sleeper);
        assert!(
            refused.is_err(),
            "a cgroup with processes took +memory for its children: a leaf cannot become an inner node in place is not true here"
        );
        // 2. The crewmate's node, empty, with two task leaves below it.
        let node = pool.leaf(node_user).unwrap().node().to_path_buf();
        std::fs::write(node.join("cgroup.subtree_control"), "+memory").unwrap();
        let task = |name: &str| {
            let d = node.join(name);
            std::fs::create_dir(&d).unwrap();
            let procs = std::fs::OpenOptions::new()
                .write(true)
                .open(d.join("cgroup.procs"))
                .unwrap();
            (d, procs)
        };
        let (d1, d1_procs) = task("t-1");
        let (d2, d2_procs) = task("t-2");
        let mut hogger = rig.start_in(d1_procs.as_raw_fd(), node_user, &hog(256));
        let mut bystander = rig.start_in(d2_procs.as_raw_fd(), node_user, "exec sleep 600");
        let (mut other, other_leaf) = rig.start(&pool, other_user, "exec sleep 600");
        let t0 = Instant::now();
        let st = loop {
            if let Some(st) = hogger.child.try_wait().unwrap() {
                break st;
            }
            assert!(
                t0.elapsed() < atlas_core::scaling::HANG,
                "the hog was never killed"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(st.signal(), Some(atlas_core::sys::SIGKILL), "{st:?}");
        // The node's `memory.oom.group` ended the other task leaf's process too.
        let waited = Instant::now();
        let st2 = loop {
            if let Some(st) = bystander.child.try_wait().unwrap() {
                break st;
            }
            assert!(
                waited.elapsed() < Duration::from_secs(10),
                "the other task leaf was not killed with the node's group"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(st2.signal(), Some(atlas_core::sys::SIGKILL), "{st2:?}");
        let kills = |d: &Path| {
            counter(
                &std::fs::read_to_string(d.join("memory.events")).unwrap(),
                "oom_kill",
            )
            .unwrap_or(0)
        };
        // Each task leaf counts the kill of its own process, and the node counts both: the attribution of the later step.
        assert!(kills(&d1) >= 1, "the hog's leaf counted no kill");
        assert!(
            kills(&d2) >= 1,
            "the other task leaf counted no kill of its own process"
        );
        assert!(kills(&node) >= 2, "the node counted {}", kills(&node));
        // The other crewmate's leaf, outside the node, was never touched.
        assert!(other.child.try_wait().unwrap().is_none());
        assert_eq!(other_leaf.oom_kills(), 0);
        end(&mut other);
    }

    // `EndHeavy` against the real kernel (#710): a crewmate's holder of a slot of the heavy queue is ended, a pid that is
    // not provably that crewmate's holder is refused and left alone, and a holder that ignores SIGTERM is killed with what
    // it started once the grace is over, which frees the slot.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn hostd_ends_a_heavy_holder_past_its_hold_and_the_slot_frees() {
        if let Err(why) = in_delegated_unit("inside_end_heavy") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by hostd_ends_a_heavy_holder_past_its_hold_and_the_slot_frees"]
    fn inside_end_heavy() {
        use super::super::exec::{Ids, lookup};
        use super::super::heavy;
        use super::super::protocol::Response;
        use super::super::server::{Config, Memory};
        use std::os::unix::process::ExitStatusExt;
        use std::time::{Duration, Instant};

        fn as_nobody(_: &str) -> std::io::Result<Ids> {
            lookup("nobody")
        }
        if !inside("inside_end_heavy") {
            return;
        }
        let pool = Pool::detect(1 << 30).expect("the unit's settings must give a usable cgroup");
        let user = "atlas-cm-aaaaaaaaaaaa";
        let rig = Rig::new(&["aaaaaaaaaaaa"]);
        let slot = format!("{}/heavy/slot-0.lock", rig.root);
        let cfg = Config {
            crew_uid: 0,
            cm_root: rig.root.clone(),
            capture_dir: crate::crew::spawn::layout::CAPTURE_DIR.into(),
            rustup_home: crate::crew::spawn::layout::RUSTUP_HOME.into(),
            engines: vec![],
            resolve: as_nobody,
            memory: std::sync::Arc::new(Memory::Off("not under test".into())),
            egress: || Ok(()),
            netns: |_| Ok(None),
            sessions_file: None,
        };
        let holds = |pid: u32| {
            std::fs::read_to_string("/proc/locks")
                .map(|t| {
                    super::super::limits::flocks(&t)
                        .iter()
                        .any(|l| l.pid == pid)
                })
                .unwrap_or(false)
        };
        let wait_until = |what: &str, f: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !f() {
                assert!(t.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(50));
            }
        };

        // A holder that takes the slot with its own code: flock(1) takes it and runs `sleep`, the same pid.
        let (mut holder, _) = rig.start(&pool, user, &format!("exec flock {slot} sleep 600"));
        let pid = holder.child.id();
        wait_until("the holder never took the lock", &|| holds(pid));

        // Refused, and nothing signalled: a process of another user (root's own sleep holds nothing and is not nobody's)...
        let mut root_sleep = std::process::Command::new("sleep")
            .arg("600")
            .spawn()
            .unwrap();
        let r = heavy::end(&cfg, user, root_sleep.id(), 0);
        assert!(
            matches!(&r, Response::Error { reason } if reason.contains("not a process of that crewmate")),
            "{r:?}"
        );
        // ...a crewmate's process that holds no lock...
        let (mut idle, _) = rig.start(&pool, user, "exec sleep 600");
        let r = heavy::end(&cfg, user, idle.child.id(), 0);
        assert!(
            matches!(&r, Response::Error { reason } if reason.contains("does not hold the lock")),
            "{r:?}"
        );
        // ...the holder asked for the wrong slot, and pid 1.
        let r = heavy::end(&cfg, user, pid, 1);
        assert!(matches!(r, Response::Error { .. }), "{r:?}");
        let r = heavy::end(&cfg, user, 1, 0);
        assert!(
            matches!(&r, Response::Error { reason } if reason.contains("refusing pid 1")),
            "{r:?}"
        );
        for c in [&mut root_sleep, &mut idle.child, &mut holder.child] {
            assert!(
                c.try_wait().unwrap().is_none(),
                "a refused request signalled a process"
            );
        }
        idle.child.kill().ok();
        idle.child.wait().ok();
        root_sleep.kill().ok();
        root_sleep.wait().ok();

        // Proved: SIGTERM ends it, and the lock goes with it.
        assert!(matches!(heavy::end(&cfg, user, pid, 0), Response::Done));
        let st = loop {
            if let Some(st) = holder.child.try_wait().unwrap() {
                break st;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(st.signal(), Some(atlas_core::sys::SIGTERM), "{st:?}");

        // A holder that ignores SIGTERM, with a child: killed after the grace, the child with it, the slot free.
        let (mut stubborn, _) = rig.start(
            &pool,
            user,
            &format!("exec flock {slot} sh -c 'trap \"\" TERM; sleep 600 & wait'"),
        );
        let pid = stubborn.child.id();
        wait_until("the stubborn holder never took the lock", &|| holds(pid));
        let proved = heavy::prove(
            Path::new("/proc"),
            &Path::new(&rig.root).join("heavy"),
            rig.nobody.uid,
            pid,
            0,
        )
        .unwrap();
        let tree = heavy::tree_of(Path::new("/proc"), pid);
        assert!(!tree.is_empty(), "the holder's child was not found");
        heavy::end_with(Path::new("/proc"), proved, Duration::from_millis(500));
        let child = std::cell::RefCell::new(&mut stubborn.child);
        wait_until(
            "the stubborn holder was not killed after the grace",
            &|| child.borrow_mut().try_wait().unwrap().is_some(),
        );
        for h in &tree {
            wait_until("a child of the holder survived", &|| {
                !Path::new(&format!("/proc/{}", h.pid)).exists()
            });
        }
        // The slot is free: a non-blocking flock by root on the same file takes it.
        let free = std::process::Command::new("flock")
            .args(["-n", &slot, "true"])
            .status()
            .unwrap();
        assert!(free.success(), "the slot is still held");
        let _ = (user, &pool);
    }

    // #992: a gate runs in the crew-wide heavy node, outside the crewmate's agent leaf. One that allocates more than the
    // agent's cap and less than the heavy budget finishes; one over the budget is killed by the kernel, in its own leaf, and
    // the agent leaf of the same crewmate sees no OOM kill. The job's leaf goes when the job does.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_gate_over_the_agents_cap_fits_the_heavy_budget_and_one_over_the_budget_is_the_gates_oom() {
        if let Err(why) = in_delegated_unit("inside_heavy_budget") {
            crate::crew::spawn::testing::skipped(format_args!("{why}"));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run inside a systemd unit by a_gate_over_the_agents_cap_fits_the_heavy_budget_and_one_over_the_budget_is_the_gates_oom"]
    fn inside_heavy_budget() {
        use super::super::exec::{Where, lookup, spawn_capped};
        use super::super::protocol::{Mode, SpawnReq};
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::process::ExitStatusExt;
        use std::time::{Duration, Instant};

        if !inside("inside_heavy_budget") {
            return;
        }
        let nobody = lookup("nobody").expect("user nobody");
        // Agents: 64 MiB each. Heavy jobs: 256 MiB together.
        let pool = Pool::detect(64 << 20).expect("the unit's settings must give a usable cgroup");
        pool.set_heavy_cap(256 << 20).unwrap();
        let t = tempfile::tempdir().unwrap();
        let user = "atlas-cm-aaaaaaaaaaaa";
        std::fs::create_dir_all(t.path().join("cm/aaaaaaaaaaaa/work")).unwrap();
        let engines = t.path().join("engines");
        std::fs::create_dir_all(&engines).unwrap();
        let bin = engines.join("claude");
        std::fs::write(&bin, "#!/bin/sh\neval \"$FAKE\"\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            std::process::Command::new("chmod")
                .args(["-R", "a+rwX"])
                .arg(t.path())
                .status()
                .unwrap()
                .success()
        );
        let engines_s = engines.to_string_lossy().into_owned();
        let root = t.path().join("cm").to_string_lossy().into_owned();
        let agent_leaf = pool.leaf(user).unwrap();
        // A job of the crewmate in a heavy leaf that allocates `mb` MiB and ends.
        let job = |mb: u64| {
            let w = Where {
                engines: &[engines_s.as_str(), "/usr/bin", "/bin"],
                cm_root: &root,
                capture: crate::crew::spawn::layout::CAPTURE_DIR,
                rustup_home: crate::crew::spawn::layout::RUSTUP_HOME,
            };
            // `dd` reads `mb` MiB into one buffer and exits: it touches `mb` MiB plus a few MiB of its own, whatever
            // the allocator. (A shell variable made of that many bytes peaks at about twice that, and more
            // with some allocators; #1096.) `exec` makes dd the job, so an OOM kill is the job's own SIGKILL.
            let fake = format!("exec dd if=/dev/zero of=/dev/null bs={mb}M count=1 2>/dev/null");
            let req = SpawnReq {
                user: user.into(),
                argv: vec!["claude".into()],
                env: [("FAKE".to_string(), fake)].into(),
                cwd: format!("{root}/aaaaaaaaaaaa/work"),
                mode: Mode::Pipe,
                cols: 80,
                rows: 24,
                task: None,
            };
            let leaf = pool.heavy_leaf(user).unwrap();
            let started =
                spawn_capped(&w, &req, nobody, "/tmp", Some(leaf.procs_fd()), None).unwrap();
            (started, leaf)
        };
        let wait = |c: &mut std::process::Child| {
            let t0 = Instant::now();
            loop {
                if let Some(st) = c.try_wait().unwrap() {
                    break st;
                }
                assert!(
                    t0.elapsed() < atlas_core::scaling::HANG,
                    "the job never ended"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        // 96 MiB: over the agent's cap (64 MiB) by 32 MiB, under the budget (256 MiB) by 160 MiB, which is the margin
        // for the job's own few MiB and the page cache of its binaries charged to the leaf.
        let (mut fits, fits_leaf) = job(96);
        let node = fits_leaf.node().parent().unwrap().to_path_buf();
        assert_eq!(node.file_name().unwrap(), HEAVY_NODE, "{}", node.display());
        assert!(!fits_leaf.node().starts_with(agent_leaf.node()));
        let st = wait(&mut fits.child);
        assert!(
            st.success(),
            "a gate under the heavy budget must finish: {st:?}"
        );
        assert_eq!(fits_leaf.oom_kills(), 0);
        // It did hold more than the agent's cap, so the pass is not vacuous.
        let peak: u64 = std::fs::read_to_string(fits_leaf.node().join("memory.peak"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(peak > 64 << 20, "the gate's leaf peaked at {peak} bytes");
        // 600 MiB: over the budget by 344 MiB.
        let (mut over, over_leaf) = job(600);
        let st = wait(&mut over.child);
        assert_eq!(st.signal(), Some(atlas_core::sys::SIGKILL), "{st:?}");
        assert!(
            over_leaf.oom_kills() > 0,
            "memory.events oom_kill did not grow in the gate's leaf"
        );
        // The kill was the gate's: the crewmate's agent leaf has none, and its memory.max is the agent's cap.
        assert_eq!(agent_leaf.oom_kills(), 0);
        let read = |p: &Path| std::fs::read_to_string(p).unwrap().trim().to_string();
        assert_eq!(
            read(&agent_leaf.node().join("memory.max")),
            (64u64 << 20).to_string()
        );
        assert_eq!(read(&node.join("memory.max")), (256u64 << 20).to_string());
        // A leaf is the job's: it goes with it, and its name says whose it was.
        let name = over_leaf
            .node()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        assert!(name.starts_with("aaaaaaaaaaaa-"), "{name}");
        let (dir_fits, dir_over) = (
            fits_leaf.node().to_path_buf(),
            over_leaf.node().to_path_buf(),
        );
        drop((fits_leaf, over_leaf));
        let t0 = Instant::now();
        while dir_fits.exists() || dir_over.exists() {
            assert!(
                t0.elapsed() < Duration::from_secs(20),
                "the jobs' leaves stay behind"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        // A raised budget is written to the node that exists.
        pool.set_heavy_cap(512 << 20).unwrap();
        assert_eq!(read(&node.join("memory.max")), (512u64 << 20).to_string());
    }
}
