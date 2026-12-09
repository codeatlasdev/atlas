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
    let raise = match oom.source {
        CapSource::Server => "agent_memory_max",
        CapSource::Group => "the group's agent_memory_max",
        CapSource::Crewmate => "the crewmate's memory_max",
    };
    if oom.shared {
        return format!(
            "{SHARED_OOM} (cap {} for all its tasks together); raise {raise}",
            human(oom.cap)
        );
    }
    format!("ran out of memory (cap {}); raise {raise}", human(oom.cap))
}

/// `message` (an error a task ends with) with the tasks that ran at the same time named, when it is a [`SHARED_OOM`]
/// report: the reader then knows which siblings to look at. Anything else is returned as it is.
pub fn with_concurrent_tasks(message: String, others: &[String]) -> String {
    if others.is_empty() || !message.contains(SHARED_OOM) {
        return message;
    }
    format!("{message}; tasks running at the same time: {}", others.join(", "))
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
        CGROUP_MOUNT, HELPER_SUBGROUP, PIDS_MAX, Status, counter, delegated_root_of, leaf_name,
        own_cgroup_of,
    };

    /// One crewmate's leaf: its node (where the limits are written and the counters read) and the directory a session
    /// joins through the open `cgroup.procs`. Today they are the same directory; they are two names so that giving each
    /// task its own cgroup below the node later (docs/architecture/crew-autonomous-organizations/resource-limits.md,
    /// "A leaf per task") changes only which directory a session joins, never where a limit lives.
    pub struct Leaf {
        node: PathBuf,
        join_dir: PathBuf,
        procs: File,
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
            })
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
            let procs = OpenOptions::new()
                .write(true)
                .open(dir.join("cgroup.procs"))?;
            let leaf = std::sync::Arc::new(Leaf {
                join_dir: dir.clone(),
                node: dir,
                procs,
            });
            leaves.insert(name, leaf.clone());
            Ok(leaf)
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
                "Delegate=memory pids",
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
            eprintln!("skipped: {why}");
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

    // #807: a crewmate's own cap is the leaf's `memory.max`, a change of the common cap leaves it alone, and taking
    // it off puts the common cap back, in a real delegated unit.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs root and systemd as PID 1 (see docs/contributing.md)"]
    fn a_leaf_with_its_own_cap_keeps_it_when_the_common_cap_changes() {
        if let Err(why) = in_delegated_unit("inside_user_caps") {
            eprintln!("skipped: {why}");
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
            eprintln!("skipped: {why}");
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
            engines: vec![],
            resolve: as_nobody,
            memory: std::sync::Arc::new(Memory::On(pool)),
            egress: || Ok(()),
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
            eprintln!("skipped: {why}");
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
            };
            let req = SpawnReq {
                user: user.into(),
                argv: vec!["claude".into()],
                env: [("FAKE".to_string(), fake.to_string())].into(),
                cwd: format!("{root}/{slug}/work"),
                mode: Mode::Pipe,
                cols: 80,
                rows: 24,
            };
            let leaf = pool.leaf(user).unwrap();
            let before = leaf.oom_kills();
            let s = spawn_capped(&w, &req, nobody, "/tmp", Some(leaf.procs_fd())).unwrap();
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
}
