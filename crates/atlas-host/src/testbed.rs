//! The suite's own computer: a HOME and a hostd folder of its own, a PATH without the developer's coding agents, and
//! a failure when a test leaves a process behind. Set up before `main`, so before any thread and any test.
//!
//! Regression (#1571): a test asked the developer's real `opencode` about itself, in their home, and engines that
//! ignore a closed stdin outlived the test process.

use std::path::{Path, PathBuf};

/// Set by the sandbox: what runs under it (a test binary started again by a test) keeps it.
const RUN: &str = "ATLAS_TEST_RUN";
/// Leaves the coding agents on the PATH: set by `engines-real.yml`, whose tests are about the real ones. Without it those
/// tests skip, also where an agent is installed.
const REAL_ENGINES: &str = "ATLAS_TEST_REAL_ENGINES";
/// The pinned browser under the real HOME: a tool of the suite, and nothing of the person's.
#[cfg(unix)]
const BROWSER: &str = ".cache/atlas-browser";
/// Never on the suite's PATH.
fn engines() -> impl Iterator<Item = &'static str> {
    atlas_core::agents::all().iter().map(|a| a.bin.as_str())
}

#[ctor::ctor(unsafe)]
fn sandbox() {
    if std::env::var_os(RUN).is_some() {
        return;
    }
    let root = std::env::temp_dir().join(format!("atlas-host-tests-{}", std::process::id()));
    let home = root.join("home");
    let hostd = root.join("hostd");
    for d in [&home, &hostd] {
        std::fs::create_dir_all(d).expect("the suite's folders");
    }
    let real = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = if std::env::var_os(REAL_ENGINES).is_some() {
        path
    } else {
        without_engines(&root, &path)
    };
    #[cfg(unix)]
    {
        let _ = std::fs::create_dir_all(home.join(".cache"));
        let _ = std::os::unix::fs::symlink(real.join(BROWSER), home.join(BROWSER));
    }
    // SAFETY: before `main`, this is the only thread.
    unsafe {
        for (var, dir) in [("CARGO_HOME", ".cargo"), ("RUSTUP_HOME", ".rustup")] {
            if std::env::var_os(var).is_none() {
                std::env::set_var(var, real.join(dir));
            }
        }
        std::env::set_var("HOME", &home);
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var(crate::paths::DIR_ENV, &hostd);
        std::env::set_var("PATH", path);
        std::env::set_var(RUN, std::process::id().to_string());
        // The suite's clients are the person's: the markers of an agent that runs the tests are not theirs.
        for marker in atlas_core::agents::agent_markers() {
            std::env::remove_var(marker);
        }
    }
    let _ = std::fs::write(
        home.join(".gitconfig"),
        "[user]\n\tname = Atlas Test\n\temail = test@example.com\n[init]\n\tdefaultBranch = main\n",
    );
    #[cfg(unix)]
    unix::watch(root, &home);
}

/// `path`, with each folder that holds a coding agent replaced by one that links to everything else in it.
fn without_engines(root: &Path, path: &std::ffi::OsStr) -> std::ffi::OsString {
    let folders = std::env::split_paths(path).enumerate().map(|(n, dir)| {
        let has = engines().any(|e| dir.join(atlas_core::paths::exe(e)).exists());
        if !has {
            return dir;
        }
        let shim = root.join(format!("path-{n}"));
        let _ = std::fs::create_dir_all(&shim);
        #[cfg(unix)]
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if !engines().any(|e| name == e) {
                let _ = std::os::unix::fs::symlink(entry.path(), shim.join(name));
            }
        }
        shim
    });
    std::env::join_paths(folders).unwrap_or_else(|_| path.to_os_string())
}

#[cfg(unix)]
mod unix {
    use super::*;
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};

    static ROOT: OnceLock<PathBuf> = OnceLock::new();

    /// Every process the tests start inherits an open file of the sandbox (and, on Linux, its variable): whoever still
    /// has it when the suite ends was left behind.
    pub fn watch(root: PathBuf, home: &Path) {
        // The login shell the product asks for its environment: the suite's answers with the suite's own.
        let shell = home.join("sh");
        let _ = std::fs::write(
            &shell,
            "#!/bin/sh\nwhile [ \"$1\" != -c ]; do shift; done\nexec /bin/sh \"$@\"\n",
        );
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o700));
        atlas_core::login_env::set_override(Some(shell.to_string_lossy().into_owned()));
        if let Ok(f) = std::fs::File::create(root.join("alive")) {
            atlas_core::sys::suite::give_to_children(f);
        }
        let _ = ROOT.set(root);
        atlas_core::sys::suite::at_exit(leftovers);
    }

    fn holders(root: &Path) -> Vec<u32> {
        let own = std::process::id();
        #[cfg(target_os = "linux")]
        {
            let _ = root;
            let mark = format!("{RUN}={own}");
            std::fs::read_dir("/proc")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
                .filter(|pid| *pid != own)
                .filter(|pid| {
                    std::fs::read(format!("/proc/{pid}/environ"))
                        .is_ok_and(|env| env.split(|b| *b == 0).any(|v| v == mark.as_bytes()))
                })
                .collect()
        }
        #[cfg(not(target_os = "linux"))]
        {
            // `lsof` inherits the file too, so it lists itself.
            let Ok(lsof) = std::process::Command::new("/usr/sbin/lsof")
                .arg("-t")
                .arg(root.join("alive"))
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
            else {
                return Vec::new();
            };
            let lsof_pid = lsof.id();
            let out = lsof
                .wait_with_output()
                .map(|o| o.stdout)
                .unwrap_or_default();
            let mut found: Vec<u32> = String::from_utf8_lossy(&out)
                .lines()
                .filter_map(|l| l.trim().parse::<u32>().ok())
                .filter(|pid| *pid != own && *pid != lsof_pid)
                .collect();
            found.extend(children(own));
            found
        }
    }

    /// A terminal closes the inherited file, so `lsof` does not see its program: the running children of `own` too.
    /// A daemonized grandchild that also closed the file is still not seen.
    #[cfg(not(target_os = "linux"))]
    fn children(own: u32) -> Vec<u32> {
        let Ok(ps) = std::process::Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid=,stat=,comm="])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
        else {
            return Vec::new();
        };
        let ps_pid = ps.id();
        let out = ps.wait_with_output().map(|o| o.stdout).unwrap_or_default();
        String::from_utf8_lossy(&out)
            .lines()
            .filter_map(|l| {
                let mut field = l.split_whitespace();
                let pid: u32 = field.next()?.parse().ok()?;
                let parent: u32 = field.next()?.parse().ok()?;
                let ended = field.next()?.starts_with('Z');
                (parent == own && !ended && pid != ps_pid).then_some(pid)
            })
            .collect()
    }

    extern "C" fn leftovers() {
        let Some(root) = ROOT.get() else { return };
        // What a finished test just killed gets a moment to be gone.
        let until = Instant::now() + Duration::from_secs(3);
        let mut left = holders(root);
        while !left.is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
            left = holders(root);
        }
        if left.is_empty() {
            let _ = std::fs::remove_dir_all(root);
            return;
        }
        let real = std::env::var_os(REAL_ENGINES).is_some();
        let mut failed = false;
        for pid in &left {
            let what = atlas_core::sys::command_line(*pid).unwrap_or_default();
            // The real omp's per-user daemon outlives its clients on purpose and leaves by itself.
            if real && what.contains("__omp_worker_daemon") {
                atlas_core::sys::suite::kill_one(*pid);
                continue;
            }
            failed = true;
            // i18n-ignore: test output
            eprintln!("LEFT BEHIND by a test: {pid} {what}");
            // An exact pid that holds this suite's own file or variable.
            atlas_core::sys::suite::kill_one(*pid);
        }
        if failed {
            atlas_core::sys::suite::exit_now(101);
        }
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Run by the test below, in a suite of its own.
    #[test]
    #[ignore = "leaves a process behind on purpose"]
    #[allow(clippy::zombie_processes, reason = "the point of this test")]
    fn leave_one() {
        let mut cmd = std::process::Command::new("/bin/sleep");
        cmd.arg("60")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        atlas_core::sys::spawn_detached(&mut cmd).expect("sleep");
    }

    #[test]
    fn the_suite_fails_when_a_test_leaves_a_process_behind() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "testbed::tests::leave_one", "--ignored"])
            .env_remove(RUN)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(101), "{text}");
        assert!(
            text.contains("LEFT BEHIND") && text.contains("sleep 60"),
            "{text}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_suite_started_again_sees_the_pinned_browser_and_real_engines_only_when_asked() {
        let real = tempfile::tempdir().unwrap();
        let browser = real.path().join(BROWSER).join("1/browser");
        std::fs::create_dir_all(&browser).unwrap();
        let bin = real.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let codex = bin.join("codex");
        std::fs::write(&codex, "#!/bin/sh\nexit 1\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
        let look = |engines: bool| {
            let mut c = std::process::Command::new(std::env::current_exe().unwrap());
            c.args([
                "--exact",
                "testbed::tests::say_what_is_here",
                "--ignored",
                "--nocapture",
            ])
            .env_remove(RUN)
            .env_remove(REAL_ENGINES)
            .env("HOME", real.path())
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()));
            if engines {
                c.env(REAL_ENGINES, "1");
            }
            String::from_utf8(c.output().unwrap().stdout).unwrap()
        };
        let usual = look(false);
        assert!(usual.contains("browser=true codex=false"), "{usual}");
        let asked = look(true);
        assert!(asked.contains("browser=true codex=true"), "{asked}");
    }

    #[test]
    #[ignore = "started by a_suite_started_again_sees_the_pinned_browser_and_real_engines_only_when_asked"]
    fn say_what_is_here() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let path = std::env::var_os("PATH").unwrap();
        // i18n-ignore: test output
        println!(
            "browser={} codex={}",
            home.join(BROWSER).join("1/browser").is_dir(),
            std::env::split_paths(&path).any(|d| d.join("codex").exists())
        );
    }

    #[test]
    fn the_suite_has_its_own_home_and_no_coding_agent_on_the_path() {
        let home = std::env::var("HOME").unwrap();
        assert!(home.contains("atlas-host-tests-"), "{home}");
        for e in engines() {
            assert_eq!(atlas_core::login_env::which(e), None, "{e}");
        }
    }
}
