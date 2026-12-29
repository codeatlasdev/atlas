//! The process table and (where the OS allows) a process's environment, the two things session
//! hygiene needs that `sys` (exact-pid probes and kills) does not give: who exists, who is whose
//! parent, when each started (the pair `(pid, start)` names a process for good; a bare pid is
//! reused), and, on Linux, which environment variable a process carries (the owner tag that
//! survives `setsid` and double-fork, where the parent chain does not).
//!
//! macOS reads `libproc` (`proc_listallpids`, `proc_pidinfo`); Linux reads
//! `/proc/<pid>/{stat,environ}`; Windows takes a Toolhelp snapshot. **Only Linux can read another
//! process's environment.** macOS with SIP returns argv but no environment for a process that is
//! not ours to debug (verified on macOS 27, same user, `KERN_PROCARGS2` and `ps -E`), and Windows
//! has no way to. There the owner records who runs under its roots while it lives
//! (`hygiene::Registry::track`) and the tag is not consulted. Nothing here signals a process.

use std::collections::{HashMap, HashSet};

/// One row of the process table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// Process start as Unix seconds (0 when the OS would not say).
    pub start: u64,
    /// Short executable name (`node`, `chrome`, `Google Chrome Helper`).
    pub name: String,
}

/// Snapshot of every process this user can see. Empty when the OS refuses.
pub fn table() -> Vec<Proc> {
    imp::table()
}

/// The rows of `roots` and every process below them by parent links (the rows [`tree`] would walk), without reading the
/// whole machine where the OS lets us: Linux follows the kernel's `children` lists, so the cost is the size of the
/// subtrees, not of the process table. Everywhere else, or on a kernel without those lists, it is [`table`] filtered.
pub fn subtree(roots: &[u32]) -> Vec<Proc> {
    if roots.is_empty() {
        return Vec::new();
    }
    #[cfg(target_os = "linux")]
    if let Some(rows) = imp::subtree(roots) {
        return rows;
    }
    let rows = table();
    let keep: HashSet<u32> = roots.iter().flat_map(|&r| tree(r, &rows)).collect();
    rows.into_iter().filter(|p| keep.contains(&p.pid)).collect()
}

/// Physical memory of `root` and everything below it, `None` when the OS cannot tell ([`crate::sys::mem_footprint`]).
pub fn tree_footprint(root: u32) -> Option<u64> {
    subtree(&[root])
        .iter()
        .filter_map(|p| crate::sys::mem_footprint(p.pid))
        .reduce(u64::saturating_add)
}

/// The processes of the group `leader` led, whether or not it still runs. None on Windows, which has no groups.
pub fn group(leader: u32) -> Vec<u32> {
    #[cfg(unix)]
    {
        table()
            .into_iter()
            .map(|p| p.pid)
            // SAFETY: getpgid only reads; a pid that is gone answers -1.
            .filter(|&p| unsafe { libc::getpgid(p as libc::pid_t) } == leader as libc::pid_t)
            .collect()
    }
    #[cfg(not(unix))]
    {
        let _ = leader;
        Vec::new()
    }
}

/// Start time of `pid` as Unix seconds, `None` when it is gone or unreadable.
pub fn start_time(pid: u32) -> Option<u64> {
    imp::start_time(pid)
}

/// The arguments of `pid` joined by spaces, without starting a process; `None` when unreadable, and always on
/// Windows. `buf` is reused between calls (macOS copies the whole argument area into it).
pub fn command_line(pid: u32, buf: &mut Vec<u8>) -> Option<String> {
    imp::command_line(pid, buf)
}

/// [`command_line`], one string per argument.
pub fn args(pid: u32, buf: &mut Vec<u8>) -> Option<Vec<String>> {
    imp::args(pid, buf)
}

/// The working directory of `pid`; `None` when it is gone or unreadable, and always on Windows.
pub fn cwd(pid: u32) -> Option<std::path::PathBuf> {
    imp::cwd(pid)
}

/// Whether another process's environment can be read here at all (Linux only, see the module doc):
/// elsewhere the tag scans return nothing at once instead of failing once per process.
pub const ENV_READABLE: bool = cfg!(target_os = "linux");

/// The value of environment variable `key` in `pid`'s environment as it was at `exec`. `None`
/// when the process is gone, belongs to someone else, does not carry the variable, or the
/// platform will not say (**always on Windows, and on macOS for a process that is not our own
/// child under SIP**: do not build discovery on it there).
pub fn env_var(pid: u32, key: &str) -> Option<String> {
    imp::environ(pid).and_then(|e| find_var(&e, key))
}

/// The value of `key` in a raw environment block: `KEY=value` entries separated by NUL.
pub fn find_var(block: &[u8], key: &str) -> Option<String> {
    let want = key.as_bytes();
    block.split(|&b| b == 0).find_map(|kv| {
        let rest = kv.strip_prefix(want)?.strip_prefix(b"=")?;
        Some(String::from_utf8_lossy(rest).into_owned())
    })
}

/// Every live process whose environment says `key=value`. The parent chain is NOT consulted: a
/// daemonized grandchild (`setsid`, double fork) reparents to init and only the tag still names
/// its owner. Never includes this process.
pub fn tagged(key: &str, value: &str) -> Vec<Proc> {
    if !ENV_READABLE {
        return Vec::new();
    }
    let me = std::process::id();
    table()
        .into_iter()
        .filter(|p| p.pid != me && p.pid > 1)
        .filter(|p| env_var(p.pid, key).as_deref() == Some(value))
        .collect()
}

/// Every live process carrying `key`, with its value and the value of `also` (`None` when it has
/// none): the whole tagged population in one pass (what `doctor --hygiene` and the periodic sweep
/// group by owner). Never includes this process.
pub fn tagged_any(key: &str, also: &str) -> Vec<(Proc, String, Option<String>)> {
    if !ENV_READABLE {
        return Vec::new();
    }
    let me = std::process::id();
    table()
        .into_iter()
        .filter(|p| p.pid != me && p.pid > 1)
        .filter_map(|p| {
            let env = imp::environ(p.pid)?;
            let v = find_var(&env, key)?;
            let o = find_var(&env, also);
            Some((p, v, o))
        })
        .collect()
}

/// `root` and every process below it by parent links, parents before children. A child counts
/// only when it started no earlier than its parent (a recorded ppid outlives its parent and pids
/// are reused). A parent that is not in `rows` or whose start is unknown (0) has no children: read
/// as "started at 0", every process that ever recorded that pid as its parent would pass the test
/// above, and on Windows that is winlogon, csrss and the rest of the interactive session whenever
/// a pid the session recorded at boot has gone to a short-lived process of ours (#520). Never
/// includes pid 0/1 or this process.
pub fn tree(root: u32, rows: &[Proc]) -> Vec<u32> {
    tree_excluding(std::process::id(), root, rows)
}

/// [`tree`] with the caller's pid as a parameter: a test's table has fixed pids, and the test process may hold any of
/// them (#899).
fn tree_excluding(me: u32, root: u32, rows: &[Proc]) -> Vec<u32> {
    let start: HashMap<u32, u64> = rows.iter().map(|r| (r.pid, r.start)).collect();
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for r in rows {
        kids.entry(r.ppid).or_default().push(r.pid);
    }
    let mut seen: HashSet<u32> = HashSet::from([root]);
    let mut out = Vec::new();
    if start.get(&root).is_some_and(|&b| b > 0) && root > 1 && root != me {
        out.push(root);
    }
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(p) = queue.pop_front() {
        let Some(&born) = start.get(&p).filter(|&&b| b > 0) else {
            continue;
        };
        for &c in kids.get(&p).into_iter().flatten() {
            if c > 1 && c != me && seen.insert(c) && start.get(&c).copied().unwrap_or(0) >= born {
                out.push(c);
                queue.push_back(c);
            }
        }
    }
    out
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Proc;

    pub fn table() -> Vec<Proc> {
        // SAFETY: a null buffer asks for the size only.
        let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if n <= 0 {
            return Vec::new();
        }
        // Room for processes born between the two calls.
        let mut pids = vec![0 as libc::pid_t; n as usize + 64];
        // SAFETY: the buffer is valid for the byte length passed.
        let got = unsafe {
            libc::proc_listallpids(
                pids.as_mut_ptr().cast(),
                (pids.len() * std::mem::size_of::<libc::pid_t>()) as libc::c_int,
            )
        };
        if got <= 0 {
            return Vec::new();
        }
        pids.truncate(got as usize);
        pids.into_iter()
            .filter(|&p| p > 0)
            .filter_map(|p| info(p as u32))
            .collect()
    }

    fn info(pid: u32) -> Option<Proc> {
        // SAFETY: zeroed plain-old-data, filled by proc_pidinfo.
        let mut i: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: `i` is a valid, correctly sized out buffer.
        let ret = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut i as *mut libc::proc_bsdinfo).cast(),
                size,
            )
        };
        if ret != size {
            return None;
        }
        let name = i
            .pbi_name
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect::<Vec<u8>>();
        let name = if name.is_empty() {
            i.pbi_comm
                .iter()
                .take_while(|&&c| c != 0)
                .map(|&c| c as u8)
                .collect()
        } else {
            name
        };
        Some(Proc {
            pid,
            ppid: i.pbi_ppid,
            start: i.pbi_start_tvsec,
            name: String::from_utf8_lossy(&name).into_owned(),
        })
    }

    pub fn cwd(pid: u32) -> Option<std::path::PathBuf> {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: zeroed plain-old-data, filled by proc_pidinfo.
        let mut i: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
        // SAFETY: `i` is a valid, correctly sized out buffer.
        let ret = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDVNODEPATHINFO,
                0,
                (&mut i as *mut libc::proc_vnodepathinfo).cast(),
                size,
            )
        };
        if ret != size {
            return None;
        }
        let path: Vec<u8> = i
            .pvi_cdir
            .vip_path
            .iter()
            .flatten()
            .take_while(|&&c| c != 0)
            .map(|&c| c as u8)
            .collect();
        (!path.is_empty()).then(|| std::ffi::OsStr::from_bytes(&path).into())
    }

    pub fn start_time(pid: u32) -> Option<u64> {
        info(pid).map(|p| p.start)
    }

    /// `KERN_PROCARGS2`: `argc`, the executable path, NULs, argv, then the environment block.
    pub fn command_line(pid: u32, buf: &mut Vec<u8>) -> Option<String> {
        args(pid, buf).map(|a| a.join(" "))
    }

    pub fn args(pid: u32, buf: &mut Vec<u8>) -> Option<Vec<String>> {
        // `KERN_ARGMAX` on every macOS.
        buf.resize(1 << 20, 0);
        let mut len = buf.len();
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        // SAFETY: `buf` is valid for `len` bytes.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return None;
        }
        parse_args(&buf[..len])
    }

    /// The arguments of a `KERN_PROCARGS2` buffer: the count, the executable path and its padding, then the strings.
    fn parse_args(buf: &[u8]) -> Option<Vec<String>> {
        let argc = usize::try_from(i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?)).ok()?;
        let rest = &buf[4..];
        let rest = &rest[rest.iter().position(|&b| b == 0)?..];
        let rest = &rest[rest.iter().position(|&b| b != 0)?..];
        let args: Vec<_> = rest
            .split(|&b| b == 0)
            .take(argc)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        (!args.is_empty()).then_some(args)
    }

    pub fn environ(pid: u32) -> Option<Vec<u8>> {
        let mut max: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>();
        let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
        // SAFETY: valid mib and out pointers of the stated sizes.
        if unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                2,
                (&mut max as *mut libc::c_int).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        } != 0
            || max <= 0
        {
            return None;
        }
        let mut buf = vec![0u8; max as usize];
        let mut len = buf.len();
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as libc::c_int];
        // SAFETY: `buf` is valid for `len` bytes.
        if unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        } != 0
        {
            return None;
        }
        buf.truncate(len);
        parse_procargs2(&buf)
    }

    /// The environment block of a `KERN_PROCARGS2` buffer.
    pub(super) fn parse_procargs2(buf: &[u8]) -> Option<Vec<u8>> {
        let argc = i32::from_ne_bytes(buf.get(..4)?.try_into().ok()?);
        let mut i = 4;
        // The executable path, then its NUL padding.
        while *buf.get(i)? != 0 {
            i += 1;
        }
        while buf.get(i) == Some(&0) {
            i += 1;
        }
        // argc arguments, each NUL terminated.
        for _ in 0..argc.max(0) {
            while *buf.get(i)? != 0 {
                i += 1;
            }
            i += 1;
        }
        buf.get(i..).map(<[u8]>::to_vec)
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Proc;
    use std::path::Path;

    pub fn table() -> Vec<Proc> {
        table_in(Path::new("/proc"), &boot_time)
    }

    /// The rows of `roots` and every process below them, read from the kernel's per-thread `children` lists instead of
    /// a scan of every process of the machine. `None` when the kernel has no such lists (no `CONFIG_PROC_CHILDREN`):
    /// the caller scans the table.
    pub fn subtree(roots: &[u32]) -> Option<Vec<Proc>> {
        subtree_in(Path::new("/proc"), &boot_time, roots)
    }

    pub(super) fn subtree_in(
        root: &Path,
        boot: &dyn Fn() -> Option<u64>,
        roots: &[u32],
    ) -> Option<Vec<Proc>> {
        let boot = boot()?;
        let mut seen: std::collections::HashSet<u32> = roots.iter().copied().collect();
        let mut queue: std::collections::VecDeque<u32> = seen.iter().copied().collect();
        let mut rows = Vec::new();
        while let Some(pid) = queue.pop_front() {
            let Some(row) = stat(root, pid, boot) else {
                continue;
            };
            rows.push(row);
            let Ok(tasks) = std::fs::read_dir(root.join(pid.to_string()).join("task")) else {
                continue;
            };
            // A child is listed under the thread that forked it: every thread's list is read.
            for task in tasks.flatten() {
                match std::fs::read_to_string(task.path().join("children")) {
                    Ok(kids) => {
                        for kid in kids
                            .split_whitespace()
                            .filter_map(|k| k.parse::<u32>().ok())
                        {
                            if seen.insert(kid) {
                                queue.push_back(kid);
                            }
                        }
                    }
                    // The thread is listed and the file is not: either the kernel has no such file, or the thread
                    // exited since the listing. The table scan answers both.
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
                    Err(_) => {}
                }
            }
        }
        Some(rows)
    }

    /// The table of the `/proc`-shaped tree at `root`; `boot` reads the boot time (injected so a test
    /// can count the reads).
    pub(super) fn table_in(root: &Path, boot: &dyn Fn() -> Option<u64>) -> Vec<Proc> {
        let Ok(dir) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        // One read for the whole scan: it used to be one per process (405 x 3 KB every 2 s in hostd).
        let Some(boot) = boot() else {
            return Vec::new();
        };
        dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| stat(root, pid, boot))
            .collect()
    }

    /// `/proc/<pid>/stat`: `pid (comm) state ppid ... starttime(22)`.
    fn stat(root: &Path, pid: u32, boot: u64) -> Option<Proc> {
        let s = std::fs::read_to_string(root.join(pid.to_string()).join("stat")).ok()?;
        // comm may hold spaces and parentheses: the fields resume after the LAST ')'.
        let (head, rest) = s.rsplit_once(')')?;
        let name = head.split_once('(')?.1.to_string();
        let f: Vec<&str> = rest.split_whitespace().collect();
        let ppid: u32 = f.get(1)?.parse().ok()?;
        let ticks: u64 = f.get(19)?.parse().ok()?;
        Some(Proc {
            pid,
            ppid,
            start: boot + ticks / clk_tck(),
            name,
        })
    }

    fn clk_tck() -> u64 {
        // SAFETY: sysconf has no preconditions.
        (unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).max(1) as u64
    }

    /// Boot time as Unix seconds. Constant for the life of this process, so `/proc/stat` is read once, not
    /// per scan (a failed read is not cached).
    fn boot_time() -> Option<u64> {
        static BOOT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        if let Some(b) = BOOT.get() {
            return Some(*b);
        }
        let b = std::fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix("btime ")?.trim().parse().ok())?;
        Some(*BOOT.get_or_init(|| b))
    }

    pub fn cwd(pid: u32) -> Option<std::path::PathBuf> {
        std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
    }

    pub fn start_time(pid: u32) -> Option<u64> {
        stat(Path::new("/proc"), pid, boot_time()?).map(|p| p.start)
    }

    pub fn command_line(pid: u32, buf: &mut Vec<u8>) -> Option<String> {
        args(pid, buf).map(|a| a.join(" "))
    }

    pub fn args(pid: u32, _buf: &mut Vec<u8>) -> Option<Vec<String>> {
        let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let args: Vec<_> = raw
            .split(|&b| b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        (!args.is_empty()).then_some(args)
    }

    pub fn environ(pid: u32) -> Option<Vec<u8>> {
        std::fs::read(format!("/proc/{pid}/environ")).ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::Cell;

        /// A `/proc` of `n` processes: `<pid>/stat` lines in the kernel's format.
        fn fake_proc(n: u32) -> tempfile::TempDir {
            let d = tempfile::tempdir().unwrap();
            for pid in 2..2 + n {
                let dir = d.path().join(pid.to_string());
                std::fs::create_dir(&dir).unwrap();
                // pid (comm) state ppid pgrp session tty tpgid flags minflt cminflt majflt cmajflt utime stime
                // cutime cstime priority nice threads itrealvalue starttime(22)
                let stat = format!(
                    "{pid} (weird) name) S 1 0 0 0 0 0 0 0 0 0 0 0 0 0 20 0 1 0 {}",
                    pid * 100
                );
                std::fs::write(dir.join("stat"), stat).unwrap();
            }
            std::fs::create_dir(d.path().join("self")).unwrap(); // not a pid
            d
        }

        // Incident (#289, docs/perf/linux-webkit-study.md): hostd's 2 s sweep read /proc/stat once per
        // process of the machine (405 x 3 KB per scan, 2.9 % of a core per open terminal, doing nothing).
        #[test]
        fn a_scan_reads_the_boot_time_once_however_many_processes_there_are() {
            let proc = fake_proc(50);
            let reads = Cell::new(0);
            let boot = || {
                reads.set(reads.get() + 1);
                Some(1_700_000_000)
            };
            let rows = table_in(proc.path(), &boot);
            assert_eq!(
                rows.len(),
                50,
                "every numeric entry is a row, `self` is not"
            );
            assert!(
                reads.get() <= 1,
                "read the boot time {} times for 50 processes",
                reads.get()
            );
            let tck = clk_tck();
            let row = rows.iter().find(|r| r.pid == 7).unwrap();
            assert_eq!(row.name, "weird) name", "comm may hold parentheses");
            assert_eq!(row.ppid, 1);
            assert_eq!(row.start, 1_700_000_000 + 700 / tck);
        }

        #[test]
        fn an_unreadable_boot_time_gives_no_rows_rather_than_start_times_of_zero() {
            let proc = fake_proc(3);
            assert!(table_in(proc.path(), &|| None).is_empty());
        }

        /// `<pid>/task/<tid>/children` of the fake `/proc` (the kernel's file: space separated pids).
        fn children(d: &std::path::Path, pid: u32, tid: u32, kids: &str) {
            let t = d.join(pid.to_string()).join("task").join(tid.to_string());
            std::fs::create_dir_all(&t).unwrap();
            std::fs::write(t.join("children"), kids).unwrap();
        }

        #[test]
        fn a_subtree_follows_the_children_files_of_every_thread_and_ignores_the_rest_of_the_machine()
         {
            let proc = fake_proc(500);
            let d = proc.path();
            // 10 -> 11, 12 (the second one forked by another thread of 10); 11 -> 13. Everything else is unrelated.
            children(d, 10, 10, "11 ");
            children(d, 10, 11, "12 ");
            children(d, 11, 11, "13 ");
            let boot = || Some(1_700_000_000);
            let mut pids: Vec<u32> = subtree_in(d, &boot, &[10])
                .expect("children files exist")
                .iter()
                .map(|r| r.pid)
                .collect();
            pids.sort_unstable();
            assert_eq!(pids, [10, 11, 12, 13]);
            // A root that is gone gives no row; two roots are walked once each even when one is below the other.
            assert!(subtree_in(d, &boot, &[900_000]).unwrap().is_empty());
            assert_eq!(subtree_in(d, &boot, &[10, 11]).unwrap().len(), 4);
        }

        // A kernel built without CONFIG_PROC_CHILDREN has no such file: the caller must scan the table instead, not
        // conclude that nothing runs below its terminals (that would let a session's leftovers outlive it).
        #[test]
        fn a_kernel_without_children_files_says_so_instead_of_returning_an_empty_subtree() {
            let proc = fake_proc(5);
            std::fs::create_dir_all(proc.path().join("3").join("task").join("3")).unwrap();
            assert!(subtree_in(proc.path(), &|| Some(1_700_000_000), &[3]).is_none());
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::Proc;

    pub fn table() -> Vec<Proc> {
        crate::sys::process_rows()
            .into_iter()
            .map(|r| Proc {
                start: crate::sys::start_time_secs(r.pid).unwrap_or(0),
                pid: r.pid,
                ppid: r.ppid,
                name: r.exe,
            })
            .collect()
    }

    pub fn cwd(_pid: u32) -> Option<std::path::PathBuf> {
        None
    }

    pub fn start_time(pid: u32) -> Option<u64> {
        crate::sys::start_time_secs(pid)
    }

    /// Windows cannot read another process's environment without a debugger-grade handle:
    /// its trees are found by parent chain and the job object, not by tag.
    pub fn command_line(_pid: u32, _buf: &mut Vec<u8>) -> Option<String> {
        None
    }

    pub fn args(_pid: u32, _buf: &mut Vec<u8>) -> Option<Vec<String>> {
        None
    }

    pub fn environ(_pid: u32) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_var_matches_the_whole_key_and_keeps_equals_signs_in_the_value() {
        let block = b"A=1\0ATLAS_SESSION_X=no\0ATLAS_SESSION=s=1\0EMPTY=\0";
        assert_eq!(find_var(block, "ATLAS_SESSION").as_deref(), Some("s=1"));
        assert_eq!(find_var(block, "A").as_deref(), Some("1"));
        assert_eq!(find_var(block, "EMPTY").as_deref(), Some(""));
        assert_eq!(find_var(block, "ATLAS"), None);
        assert_eq!(find_var(b"", "A"), None);
    }

    #[test]
    fn our_own_row_has_our_parent_a_start_time_and_a_name() {
        let me = std::process::id();
        let rows = table();
        let row = rows.iter().find(|r| r.pid == me).expect("own row");
        assert_eq!(row.ppid, crate::sys::parent_pid());
        assert!(row.start > 1_600_000_000, "start {}", row.start);
        assert!(!row.name.is_empty());
        assert_eq!(start_time(me), Some(row.start));
    }

    #[cfg(unix)]
    // Linux only: macOS (SIP) returns argv but no environment for another process, even the same
    // user's, and Windows has no way to read it. Discovery there rests on recorded membership
    // (`hygiene::Registry::track`), which `hygiene/tests.rs` covers.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_environment_is_read_back_from_another_process() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .env("ATLAS_PROCS_TEST", "v a=l")
            .spawn()
            .unwrap();
        let pid = child.id();
        // exec has happened once the table shows the child as `sleep`.
        let mut got = None;
        let end = std::time::Instant::now() + crate::scaling::HANG;
        while std::time::Instant::now() < end {
            got = env_var(pid, "ATLAS_PROCS_TEST");
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(got.as_deref(), Some("v a=l"));
        assert_eq!(env_var(pid, "ATLAS_PROCS_TEST"), None, "gone process");
    }

    #[test]
    fn tree_follows_parents_and_ignores_a_child_older_than_its_parent() {
        let p = |pid, ppid, start| Proc {
            pid,
            ppid,
            start,
            name: String::new(),
        };
        let rows = vec![
            p(100, 1, 50),
            p(200, 100, 60),
            p(300, 200, 70),
            // Same ppid as a live parent but born before it: a reused parent pid, not a child.
            p(400, 100, 10),
            p(500, 999, 80),
        ];
        assert_eq!(tree_excluding(0, 100, &rows), vec![100, 200, 300]);
        assert_eq!(tree_excluding(0, 200, &rows), vec![200, 300]);
        assert!(tree_excluding(0, 7777, &rows).is_empty());
        // The caller is never returned, nor what is only below it.
        assert_eq!(tree_excluding(200, 100, &rows), vec![100]);
        assert_eq!(tree_excluding(100, 100, &rows), vec![200, 300]);
        let me = std::process::id();
        assert!(tree(me, &[p(me, 1, 10)]).is_empty(), "this process");
    }

    // Incident (#520, the Windows CI runner lost its interactive session during the manager tests): a service's root
    // exited and its pid went to a short-lived process of ours within the same second, so `reap_session` saw the root
    // as still running (pid and start second unchanged) while the table it had read a moment earlier did not list it
    // any more. Walking down from a root missing from the table read its start as 0 and returned every process that
    // ever recorded the number as its parent: here winlogon (7000) and csrss (7001) of a session whose smss (7140) is
    // long gone, with dwm below winlogon.
    #[test]
    fn a_root_missing_from_the_table_or_with_an_unknown_start_has_no_tree() {
        let p = |pid, ppid, start| Proc {
            pid,
            ppid,
            start,
            name: String::new(),
        };
        let session = [
            p(7000, 7140, 100),
            p(7001, 7140, 100),
            p(7002, 7000, 100),
            p(4, 0, 1),
        ];
        assert!(
            tree_excluding(0, 7140, &session).is_empty(),
            "root not in the table"
        );
        let mut blind = session.to_vec();
        blind.push(p(7140, 4, 0));
        assert!(
            tree_excluding(0, 7140, &blind).is_empty(),
            "root start unknown"
        );
        // The same number held by a live process that started after the session: only its own child follows it.
        let mut real = session.to_vec();
        real.push(p(7140, 4, 150));
        real.push(p(7200, 7140, 160));
        assert_eq!(tree_excluding(0, 7140, &real), vec![7140, 7200]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn procargs2_skips_argc_exe_and_argv_to_reach_the_environment() {
        let mut b = 2i32.to_ne_bytes().to_vec();
        b.extend(b"/bin/x\0\0\0");
        b.extend(b"x\0-a\0");
        b.extend(b"K=V\0ATLAS_SESSION=s1\0");
        let env = imp::parse_procargs2(&b).unwrap();
        assert_eq!(find_var(&env, "ATLAS_SESSION").as_deref(), Some("s1"));
        // argv words are not mistaken for variables.
        assert_eq!(find_var(&env, "x"), None);
        assert!(imp::parse_procargs2(&b[..6]).is_none());
    }

    // Incident (Linux idle, #289): hostd's 2 s session tracker read `/proc/<pid>/stat` of EVERY process of the machine to
    // find the few below its terminals (0.5-0.6 % of a core on a machine with ~450 processes, per tick of nothing).
    #[cfg(unix)]
    #[test]
    fn a_subtree_is_the_root_and_everything_below_it_and_nothing_else() {
        let mut sh = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & sleep 30 & wait"])
            .spawn()
            .unwrap();
        let root = sh.id();
        let end = std::time::Instant::now() + crate::scaling::HANG;
        let mut rows = subtree(&[root]);
        while rows.len() < 3 && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(20));
            rows = subtree(&[root]);
        }
        let _ = sh.kill();
        let _ = sh.wait();
        let me = std::process::id();
        let pids: Vec<u32> = rows.iter().map(|r| r.pid).collect();
        assert_eq!(rows.len(), 3, "the shell and its two sleeps: {rows:?}");
        assert!(pids.contains(&root) && !pids.contains(&me));
        assert!(
            rows.iter().filter(|r| r.ppid == root).count() == 2,
            "{rows:?}"
        );
        assert!(subtree(&[]).is_empty());
    }
}
