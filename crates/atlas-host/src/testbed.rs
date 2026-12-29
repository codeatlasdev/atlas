//! The suite's own computer: a HOME and a hostd folder of its own, a PATH without the developer's coding agents, and
//! a failure when a test leaves a process behind. Set up before `main`, so before any thread and any test.
//!
//! Regression (#1571): a test asked the developer's real `opencode` about itself, in their home, and engines that
//! ignore a closed stdin outlived the test process.

use std::path::{Path, PathBuf};

/// Set by the sandbox: what runs under it (a test binary started again by a test) keeps it.
const RUN: &str = "ATLAS_TEST_RUN";
/// Never on the suite's PATH.
const ENGINES: [&str; 6] = ["claude", "codex", "omp", "opencode", "gemini", "cursor-agent"];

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
    let real = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path = without_engines(&root, &path);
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
        let has = ENGINES
            .iter()
            .any(|e| dir.join(atlas_core::paths::exe(e)).exists());
        if !has {
            return dir;
        }
        let shim = root.join(format!("path-{n}"));
        let _ = std::fs::create_dir_all(&shim);
        #[cfg(unix)]
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if !ENGINES.iter().any(|e| name == *e) {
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
    use std::os::fd::IntoRawFd;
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
            let fd = f.into_raw_fd();
            // SAFETY: an fd this process owns for good; clearing close-on-exec lets children keep it.
            unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
        }
        let _ = ROOT.set(root);
        // SAFETY: the handler is a plain function that lives as long as the process.
        unsafe { libc::atexit(leftovers) };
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
            let out = lsof.wait_with_output().map(|o| o.stdout).unwrap_or_default();
            String::from_utf8_lossy(&out)
                .lines()
                .filter_map(|l| l.trim().parse::<u32>().ok())
                .filter(|pid| *pid != own && *pid != lsof_pid)
                .collect()
        }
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
        for pid in &left {
            let what = atlas_core::sys::command_line(*pid).unwrap_or_default();
            // i18n-ignore: test output
            eprintln!("LEFT BEHIND by a test: {pid} {what}");
            // SAFETY: an exact pid that holds this suite's own file or variable.
            unsafe { libc::kill(*pid as libc::pid_t, libc::SIGKILL) };
        }
        // SAFETY: ends the process with a failure from within `atexit`.
        unsafe { libc::_exit(101) };
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Run by the test below, in a suite of its own.
    #[test]
    #[ignore = "leaves a process behind on purpose"]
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
        assert!(text.contains("LEFT BEHIND") && text.contains("sleep 60"), "{text}");
    }

    #[test]
    fn the_suite_has_its_own_home_and_no_coding_agent_on_the_path() {
        let home = std::env::var("HOME").unwrap();
        assert!(home.contains("atlas-host-tests-"), "{home}");
        for e in ENGINES {
            assert_eq!(atlas_core::login_env::which(e), None, "{e}");
        }
    }
}
