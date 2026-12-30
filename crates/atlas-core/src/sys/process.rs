//! One process by pid: is it alive, stop it, its parent, executable and command line.

use super::*;

/// True while `pid` names a live process (EPERM counts as alive on Unix).
pub fn pid_alive(pid: u32) -> bool {
    imp::pid_alive(pid)
}

/// Ask `pid` to stop: `SIGTERM` on Unix. Windows has no polite stop for an arbitrary process, so
/// this ends it (`TerminateProcess`). False when it could not be signalled.
pub fn terminate(pid: u32) -> bool {
    imp::terminate(pid)
}

/// End `pid` now: `SIGKILL` on Unix, `TerminateProcess` on Windows.
pub fn force_kill(pid: u32) -> bool {
    imp::force_kill(pid)
}

/// Whether this process was set to outlive the one that started it, or a person is at it: `nohup` leaves SIGHUP
/// ignored, a script's `command &` leaves SIGINT ignored, `setsid` makes it lead a session, and a terminal is on stdin.
/// Read it before any signal handler is set. Always on Windows, which tells none of these apart.
pub fn outlives_parent() -> bool {
    imp::outlives_parent()
}

/// Our parent's pid (0 when unknown).
pub fn parent_pid() -> u32 {
    imp::parent_pid()
}

/// The executable file of `pid`, `None` when it is gone or unreadable.
pub fn exe_path(pid: u32) -> Option<PathBuf> {
    imp::exe_path(pid)
}

/// The full command line of `pid` (program and arguments, space separated as the OS shows it).
pub fn command_line(pid: u32) -> Option<String> {
    imp::command_line(pid)
}

/// Does the file name `name` (a path's last component, any case) name the program `program`?
/// `atlas` matches `atlas`, and on Windows also `atlas.exe`.
pub fn is_program(name: &str, program: &str) -> bool {
    name == program
        || (cfg!(windows)
            && name
                .to_ascii_lowercase()
                .strip_suffix(".exe")
                .is_some_and(|n| n == program))
}

/// Physical memory `pid` takes: the footprint on macOS, the resident set on Linux; `None` when it is gone, and always on
/// Windows.
pub fn mem_footprint(pid: u32) -> Option<u64> {
    imp::mem_footprint(pid)
}

/// Whether the login this process started in is over while it goes on (macOS: a logout it survived, or the window server
/// was killed). Its way to the system's services is then dead for good, and so is that of all it starts: no window, no
/// SSH, no signing, not even the name of its user. Always `false` on other systems.
pub fn login_ended() -> bool {
    told_login().unwrap_or_else(bootstrap_is_dead)
}

/// Variables that name what belongs to one login: a command handed to a process of another login goes without them.
pub const LOGIN_VARS: &[&str] = &[
    "SSH_AUTH_SOCK",
    "SECURITYSESSIONID",
    "LaunchInstanceID",
    "XPC_FLAGS",
    "XPC_SERVICE_NAME",
    "ATLAS_TEST_LOGIN",
];

/// Tests (debug builds): `ATLAS_TEST_LOGIN` is `over` or `open` for a process and all it starts.
fn told_login() -> Option<bool> {
    if !cfg!(debug_assertions) {
        return None;
    }
    match std::env::var("ATLAS_TEST_LOGIN").ok()?.as_str() {
        "over" => Some(true),
        "open" => Some(false),
        _ => None,
    }
}

#[cfg(target_os = "macos")]
#[allow(deprecated)] // libc points at the `mach2` crate for two declarations this file already has
fn bootstrap_is_dead() -> bool {
    /// `TASK_BOOTSTRAP_PORT`
    const BOOTSTRAP: libc::c_int = 4;
    /// `MACH_PORT_DEAD`: what the kernel answers for a port whose other side is gone.
    const DEAD: libc::mach_port_t = libc::mach_port_t::MAX;
    unsafe extern "C" {
        fn task_get_special_port(
            task: libc::mach_port_t,
            which: libc::c_int,
            port: *mut libc::mach_port_t,
        ) -> libc::kern_return_t;
        fn mach_port_deallocate(
            task: libc::mach_port_t,
            name: libc::mach_port_t,
        ) -> libc::kern_return_t;
    }
    // Asked of the kernel: libSystem's own `bootstrap_port` is 0 in some processes started after the login ended.
    let mut port = 0;
    // SAFETY: writes to `port`, which is this function's; a port it gives comes with a reference that is given back.
    unsafe {
        let task = libc::mach_task_self();
        let answered = task_get_special_port(task, BOOTSTRAP, &mut port) == 0;
        if answered && port != 0 && port != DEAD {
            mach_port_deallocate(task, port);
        }
        answered && port == DEAD
    }
}

#[cfg(not(target_os = "macos"))]
fn bootstrap_is_dead() -> bool {
    false
}

/// CPU time `pid` has used, in milliseconds; `None` when it is gone or another user's.
#[cfg(target_os = "macos")]
#[allow(deprecated)] // libc points at the `mach2` crate for two declarations this file already links
pub fn cpu_ms(pid: u32) -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: the buffer is a rusage_info_v2, matching the RUSAGE_INFO_V2 flavor.
    let rc = unsafe {
        libc::proc_pid_rusage(
            pid as libc::c_int,
            libc::RUSAGE_INFO_V2,
            info.as_mut_ptr().cast(),
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: rc == 0 means the kernel filled the struct.
    let info = unsafe { info.assume_init() };
    let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: a valid out struct.
    unsafe { libc::mach_timebase_info(&mut base) };
    let ticks = u128::from(info.ri_user_time) + u128::from(info.ri_system_time);
    let ns = ticks * u128::from(base.numer) / u128::from(base.denom.max(1));
    u64::try_from(ns / 1_000_000).ok()
}

/// CPU time `pid` has used, in milliseconds; `None` when it is gone.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn cpu_ms(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name may hold spaces and parentheses: fields count from after the last `)`; utime and stime are 14 and 15.
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace().skip(11);
    let ticks = fields.next()?.parse::<u64>().ok()? + fields.next()?.parse::<u64>().ok()?;
    // SAFETY: sysconf has no preconditions.
    let per_s = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    Some(ticks * 1000 / per_s.max(1))
}

/// CPU time `pid` has used, in milliseconds; `None` when it is gone or unreadable.
#[cfg(windows)]
pub fn cpu_ms(pid: u32) -> Option<u64> {
    imp::usage(pid).map(|(ms, _)| ms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// launchd is asked the same thing another way: it names the login of whoever asks, and cannot for one that is over.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_login_is_over_when_launchd_no_longer_knows_it() {
        let named = std::process::Command::new("/bin/launchctl")
            .arg("managername")
            .output()
            .unwrap();
        assert_eq!(login_ended(), !named.status.success());
    }

    #[test]
    fn our_own_pid_is_alive_and_a_freed_one_is_not() {
        assert!(pid_alive(std::process::id()));
        assert!(!pid_alive(0));
        let mut child = shell("exit 0").spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        // Reaped and gone (a recycled pid within this window is vanishingly unlikely).
        assert!(!pid_alive(pid));
    }

    #[test]
    fn a_spawned_child_is_found_by_exe_and_command_line_and_can_be_killed() {
        let mut child = if cfg!(windows) {
            shell("ping -n 30 127.0.0.1 >NUL").spawn().unwrap()
        } else {
            shell("sleep 30").spawn().unwrap()
        };
        let pid = child.id();
        let exe = exe_path(pid).expect("exe path");
        let name = exe.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            is_program(&name, "cmd") || is_program(&name, "sh") || name.contains("sh"),
            "{name}"
        );
        assert!(command_line(pid).is_some());
        assert!(force_kill(pid));
        child.wait().unwrap();
        assert!(!pid_alive(pid));
    }

    #[cfg(windows)]
    #[test]
    fn kill_tree_ends_the_grandchildren_of_a_shell() {
        // cmd -> ping: killing cmd alone would orphan ping (no process groups on Windows).
        let mut child = shell("ping -n 60 127.0.0.1 >NUL").spawn().unwrap();
        let pid = child.id();
        let mut kids = Vec::new();
        let end = std::time::Instant::now() + crate::scaling::HANG;
        while std::time::Instant::now() < end {
            kids = descendants(pid, &process_rows());
            if !kids.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!kids.is_empty(), "ping never showed up under cmd");
        kill_tree(pid);
        child.wait().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        for k in kids {
            assert!(!pid_alive(k), "descendant {k} survived");
        }
    }

    #[test]
    fn program_names_match_exactly_and_windows_accepts_the_exe_suffix() {
        assert!(is_program("atlas", "atlas"));
        assert!(!is_program("atlas-mcp", "atlas"));
        assert!(!is_program("xatlas", "atlas"));
        assert_eq!(is_program("atlas.exe", "atlas"), cfg!(windows));
        assert_eq!(is_program("ATLAS.EXE", "atlas"), cfg!(windows));
    }
}
