//! Which processes a Windows tree kill may end. Pure, so it is tested on every OS.

/// One row of the process table.
#[cfg(any(windows, test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcRow {
    pub pid: u32,
    pub ppid: u32,
    /// Executable file name (`node.exe`), as the snapshot reports it.
    pub exe: String,
}

/// Every live descendant of `root` (not `root`), parents before children, with `born` the creation time of a
/// pid (`None`: no such process object). A recorded parent pid survives its process on Windows and pids are
/// reused, so a child counts only when it was created no earlier than its parent. A `root` with no creation time
/// has no descendants: read as 0, every process that ever had a parent with that number (any older holder of
/// the pid, the CI runner's own children included) would pass the test above. (An exited process whose handle
/// the caller still holds keeps its creation time, so its real orphans are still found.)
#[cfg(any(windows, test))]
pub(super) fn descendants_by(
    root: u32,
    rows: &[ProcRow],
    born: &dyn Fn(u32) -> Option<u64>,
) -> Vec<u32> {
    let Some(root_born) = born(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut queue = std::collections::VecDeque::from([(root, root_born)]);
    while let Some((p, p_born)) = queue.pop_front() {
        for r in rows {
            if r.ppid == p
                && r.pid != p
                && r.pid != root
                && !out.contains(&r.pid)
                && let Some(b) = born(r.pid)
                && b >= p_born
            {
                out.push(r.pid);
                queue.push_back((r.pid, b));
            }
        }
    }
    out
}

/// Images of the interactive session and the system core. Nothing Atlas starts is one of these, so a kill that
/// reaches one has followed a stale or reused pid (Windows hands a number to a new process within seconds, and a
/// recorded parent pid outlives its process): ending any of them takes the whole session down (winlogon, csrss,
/// wininit, lsass, smss, services), or the desktop (dwm, explorer, fontdrvhost). The CI runner lost its session that
/// way, or looked like it did (#520).
#[cfg(any(windows, test))]
const SYSTEM_IMAGES: [&str; 9] = [
    "winlogon.exe",
    "csrss.exe",
    "dwm.exe",
    "wininit.exe",
    "services.exe",
    "lsass.exe",
    "smss.exe",
    "explorer.exe",
    "fontdrvhost.exe",
];

/// Whether `image` (a file name or a full path) is one of the [`SYSTEM_IMAGES`], whatever its case.
#[cfg(any(windows, test))]
pub(super) fn is_system_image(image: &str) -> bool {
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
    SYSTEM_IMAGES.iter().any(|s| name.eq_ignore_ascii_case(s))
}

/// The pids [`kill_tree`] ends for `root`: `root` and its descendants, and nothing when `root` is not running
/// (its number may belong to a stranger by now) or is `me` or one of `me`'s ancestors (by the table's recorded
/// parents: the test runner, the CI runner) or a system process ([`SYSTEM_IMAGES`]). The process table is never
/// trusted to name a pid that is not ours.
#[cfg(any(windows, test))]
pub(super) fn tree_targets(
    root: u32,
    me: u32,
    rows: &[ProcRow],
    born: &dyn Fn(u32) -> Option<u64>,
) -> Vec<u32> {
    let mut protected = vec![me];
    let mut at = me;
    while let Some(r) = rows.iter().find(|r| r.pid == at)
        && r.ppid != 0
        && !protected.contains(&r.ppid)
    {
        protected.push(r.ppid);
        at = r.ppid;
    }
    let system = |p: u32| {
        rows.iter()
            .find(|r| r.pid == p)
            .is_some_and(|r| is_system_image(&r.exe))
    };
    if protected.contains(&root) || born(root).is_none() || system(root) {
        return Vec::new();
    }
    // Rows of system processes are left out before the walk: nothing below one of them is ours either.
    let ours: Vec<ProcRow> = rows
        .iter()
        .filter(|r| !is_system_image(&r.exe))
        .cloned()
        .collect();
    let mut out = vec![root];
    out.extend(
        descendants_by(root, &ours, born)
            .into_iter()
            .filter(|p| !protected.contains(p)),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use crate::sys::{CommandExt, force_kill, shell};
    #[cfg(windows)]
    use std::path::PathBuf;

    fn row(pid: u32, ppid: u32) -> ProcRow {
        ProcRow {
            pid,
            ppid,
            exe: String::new(),
        }
    }

    /// `born` for a made-up machine: the listed pids run, with that creation time; every other pid is gone.
    fn running(born: &[(u32, u64)]) -> impl Fn(u32) -> Option<u64> {
        let born: std::collections::HashMap<u32, u64> = born.iter().copied().collect();
        move |pid| born.get(&pid).copied()
    }

    // Incident (Windows CI jobs that end in "The hosted runner lost communication with the server"): callers
    // ended the tree of a child they had already waited for. With the root gone its creation time read as 0, so
    // every process whose recorded parent had that number, an older holder of the pid included (Windows keeps
    // `ppid` after the parent ends and reuses the number), counted as its descendant and was killed. Here 300 is
    // such a process: started by an earlier process numbered 100, long before the child that got 100 later.
    #[test]
    fn a_root_that_already_exited_has_no_descendants_and_nothing_to_kill() {
        let rows = [row(7000, 500), row(500, 4), row(300, 100)];
        let born = running(&[(7000, 90), (500, 10), (4, 1), (300, 5)]);
        assert!(descendants_by(100, &rows, &born).is_empty());
        assert!(tree_targets(100, 7000, &rows, &born).is_empty());
    }

    #[test]
    fn a_running_root_takes_its_descendants_but_not_older_strangers_with_its_number() {
        // 100 (born 50) -> 101 (60) -> 102 (70); 300 (born 5) names 100 as its parent but is older: a stranger.
        // 103 names 101 but is gone.
        let rows = [
            row(100, 1),
            row(101, 100),
            row(102, 101),
            row(300, 100),
            row(103, 101),
        ];
        let born = running(&[(100, 50), (101, 60), (102, 70), (300, 5)]);
        assert_eq!(descendants_by(100, &rows, &born), vec![101, 102]);
        assert_eq!(tree_targets(100, 7000, &rows, &born), vec![100, 101, 102]);
    }

    #[test]
    fn the_tree_never_includes_us_or_an_ancestor_of_ours() {
        // 7000 (us) <- 500 (test runner) <- 4 (CI runner): "500's tree" would end us and the job.
        let rows = [row(7000, 500), row(500, 4), row(4, 1), row(100, 500)];
        let born = running(&[(7000, 90), (500, 10), (4, 1), (100, 80)]);
        for root in [7000, 500, 4] {
            assert!(tree_targets(root, 7000, &rows, &born).is_empty(), "{root}");
        }
        // A child of the runner that is not on our own chain is an ordinary root.
        assert_eq!(tree_targets(100, 7000, &rows, &born), vec![100]);
        // A tree with us or an ancestor under it leaves them out.
        let under = [row(7000, 101), row(101, 100), row(100, 4), row(4, 1)];
        let born = running(&[(7000, 90), (101, 80), (100, 10), (4, 1)]);
        assert!(tree_targets(100, 7000, &under, &born).is_empty());
    }

    // Defence in depth (#520): even when a walk of the table wrongly names them, the interactive session and the
    // system core are never in a tree to end.
    #[test]
    fn the_system_images_are_recognised_by_name_path_and_case_and_nothing_else_is() {
        for n in [
            "winlogon.exe",
            "WINLOGON.EXE",
            r"C:\Windows\System32\dwm.exe",
            "csrss.exe",
            "wininit.exe",
            "services.exe",
            "lsass.exe",
            "smss.exe",
            "explorer.exe",
            "fontdrvhost.exe",
        ] {
            assert!(is_system_image(n), "{n}");
        }
        for n in [
            "",
            "node.exe",
            "winlogon",
            "mywinlogon.exe",
            "dwm.exe.bak",
            r"C:\dwm.exe\node.exe",
            "cmd.exe",
        ] {
            assert!(!is_system_image(n), "{n}");
        }
    }

    #[test]
    fn a_tree_never_ends_a_system_process_even_when_the_table_says_it_is_a_child() {
        let sys = |pid, ppid, exe: &str| ProcRow {
            pid,
            ppid,
            exe: exe.to_string(),
        };
        // 100 -> 101 (winlogon, per a fake link that passed the creation-time check) -> 102 (dwm) and 103 (node): its whole subtree is left out.
        let rows = [
            sys(100, 1, "cmd.exe"),
            sys(101, 100, "winlogon.exe"),
            sys(102, 101, "dwm.exe"),
            sys(103, 101, "node.exe"),
            sys(104, 100, "ping.exe"),
        ];
        let born = running(&[(100, 50), (101, 60), (102, 70), (103, 70), (104, 60)]);
        assert_eq!(tree_targets(100, 7000, &rows, &born), vec![100, 104]);
        // A system process as the root itself: nothing, whatever runs below it.
        assert!(tree_targets(101, 7000, &rows, &born).is_empty());
    }

    // The same refusal where it matters, with a real process: a copy of cmd.exe named like the session's winlogon
    // runs under the test and force_kill leaves it alone (the test then ends it itself).
    #[cfg(windows)]
    #[test]
    fn force_kill_refuses_a_process_named_like_the_session_and_ends_any_other() {
        let dir = std::env::temp_dir().join(format!("atlas-sys-guard-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let comspec = std::env::var_os("COMSPEC").map(PathBuf::from).unwrap();
        let fake = dir.join("winlogon.exe");
        std::fs::copy(&comspec, &fake).unwrap();
        let mut guarded = std::process::Command::new(&fake)
            .args(["/d", "/c", "ping -n 60 127.0.0.1 >NUL"])
            .no_window()
            .spawn()
            .unwrap();
        assert!(!force_kill(guarded.id()), "a system image is never killed");
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(guarded.try_wait().unwrap().is_none(), "still running");
        guarded.kill().unwrap();
        guarded.wait().unwrap();
        let mut plain = shell("ping -n 60 127.0.0.1 >NUL").spawn().unwrap();
        assert!(force_kill(plain.id()));
        plain.wait().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
