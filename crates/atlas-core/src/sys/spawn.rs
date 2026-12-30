//! How a child is started: detached, without a console window, through the shell.

use super::*;

/// Run the child in its own session (Unix `setsid`) or detached from our console and Ctrl-C
/// group (Windows), so it outlives us and our terminal's signals.
pub fn detach(cmd: &mut std::process::Command) {
    imp::detach(cmd)
}

/// [`detach`] for a tokio command.
pub fn detach_tokio(cmd: &mut tokio::process::Command) {
    imp::detach_tokio(cmd)
}

/// Spawn `cmd` [`detach`]ed so it outlives us. Windows also tries to leave our job object
/// (terminals, IDEs and installers kill their job's processes with them), and spawns plainly
/// detached when the job forbids that.
pub fn spawn_detached(cmd: &mut std::process::Command) -> io::Result<std::process::Child> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(imp::DETACHED | imp::CREATE_BREAKAWAY_FROM_JOB);
        if let Ok(c) = cmd.spawn() {
            return Ok(c);
        }
        cmd.creation_flags(imp::DETACHED);
        cmd.spawn()
    }
    #[cfg(unix)]
    {
        detach(cmd);
        cmd.spawn()
    }
}

/// Pass on none of the handles this process was born with: Windows gives a child a copy of every inheritable handle of its
/// parent, not only its input and output, and that child gives them to its own. A terminal host then held the pipe an update
/// wrote to, and whoever read it waited for as long as the host lived (#1590). They stay ours to use, and `Command`
/// still hands a child its own input and output. Call it first in `main`, before any other thread can start a child.
/// No-op elsewhere: on Unix a child keeps only its first three files.
pub fn keep_handles() {
    #[cfg(windows)]
    imp::keep_handles();
}

/// Spawn options that only mean something on one OS, for std and tokio commands alike.
pub trait CommandExt {
    /// Windows: no console window (`CREATE_NO_WINDOW`), which a child of the console-less app would flash.
    /// hostd's hidden console (see `DETACHED`) depends on how it was started, so its children set this too.
    /// Replaces the creation flags: not for a command also [`detach`]ed. No-op elsewhere.
    fn no_window(&mut self) -> &mut Self;
    /// [`detach`] as a builder method.
    fn detached(&mut self) -> &mut Self;
}

impl CommandExt for std::process::Command {
    fn no_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(self, imp::CREATE_NO_WINDOW);
        self
    }
    fn detached(&mut self) -> &mut Self {
        detach(self);
        self
    }
}

impl CommandExt for tokio::process::Command {
    fn no_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        self.creation_flags(imp::CREATE_NO_WINDOW);
        self
    }
    fn detached(&mut self) -> &mut Self {
        detach_tokio(self);
        self
    }
}

/// Linux: start the child with `PR_SET_NO_NEW_PRIVS`, so it never gains the file capabilities of its binary. Why it
/// matters: `/usr/bin/sway` carries `cap_sys_nice=ep`, and a process that gained capabilities at exec has an unreadable
/// `/proc/<pid>/environ` even for its owner, so the `ATLAS_SESSION` tag the hygiene sweep finds orphans by is
/// invisible and a sway left behind by a crash is never reaped. The child only loses what the capability gave
/// (sway: realtime priority). No-op elsewhere.
pub fn no_new_privs(cmd: &mut std::process::Command) {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: the closure runs between fork and exec and only calls prctl(2), which is async-signal-safe.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(cmd, || {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cmd;
}

/// A command that runs `script` through the platform shell: `sh -c` on Unix, `cmd.exe /d /s /c`
/// on Windows (what npm uses for scripts).
pub fn shell(script: &str) -> std::process::Command {
    imp::shell(script)
}

/// The argv that runs `script` through the platform shell, for requests that carry an argv (a
/// hostd `exec`, a terminal): `sh -c <script>`, or `cmd.exe /d /s /c <script>` on Windows, which
/// hostd recognises ([`shell_script`]) and hands to cmd verbatim.
pub fn shell_argv(script: &str) -> Vec<String> {
    let shell: &[&str] = if cfg!(windows) {
        &["cmd.exe", "/d", "/s", "/c"]
    } else {
        &["sh", "-c"]
    };
    shell
        .iter()
        .copied()
        .chain([script])
        .map(String::from)
        .collect()
}

/// The script of a Windows [`shell_argv`]; `None` for any other argv (and always on Unix, where
/// `sh -c` takes its script as an ordinary argument).
pub fn shell_script(argv: &[String]) -> Option<&str> {
    match argv {
        [exe, d, s, c, script]
            if cfg!(windows)
                && is_program(
                    &std::path::Path::new(exe)
                        .file_name()?
                        .to_string_lossy()
                        .to_ascii_lowercase(),
                    "cmd",
                )
                && d.eq_ignore_ascii_case("/d")
                && s.eq_ignore_ascii_case("/s")
                && c.eq_ignore_ascii_case("/c") =>
        {
            Some(script)
        }
        _ => None,
    }
}

/// [`shell`] for a tokio command.
pub fn shell_tokio(script: &str) -> tokio::process::Command {
    imp::shell_tokio(script)
}

/// Windows: open `target` (an `http`, `https` or `mailto` URL the caller already checked) with the user's default
/// handler, through `ShellExecuteW` as a browser link does. The URL is ONE string: nothing parses a command line out
/// of it, unlike `explorer.exe <string>`, which reads commas and switches (`/select,`).
#[cfg(windows)]
pub fn shell_open(target: &str) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    const SW_SHOWNORMAL: i32 = 1;
    if target.contains('\0') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a link has no NUL in it",
        ));
    }
    let wide = |s: &str| -> Vec<u16> {
        std::ffi::OsStr::new(s)
            .encode_wide()
            .chain(Some(0))
            .collect()
    };
    let (verb, file) = (wide("open"), wide(target));
    // SAFETY: both strings are NUL-terminated and outlive the call; the optional arguments are null.
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as usize;
    // Values above 32 mean it started; the rest are error codes.
    if code > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!("ShellExecuteW returned {code}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn a_child_started_with_no_new_privs_reports_the_flag_and_a_plain_one_does_not() {
        // Regression: a sway with file capabilities hid its environment from its owner, so a crash left it unreapable.
        let status = |harden: bool| {
            let mut c = std::process::Command::new("grep");
            c.args(["NoNewPrivs", "/proc/self/status"]);
            if harden {
                no_new_privs(&mut c);
            }
            String::from_utf8(c.output().unwrap().stdout).unwrap()
        };
        assert!(status(true).contains("1"), "{}", status(true));
        // The test runner itself may already run under no_new_privs (containers); only compare when it does not.
        if status(false).contains('0') {
            assert!(!status(false).contains('1'));
        }
    }

    #[test]
    fn the_shell_runs_a_script_with_its_own_quoting_and_exit_code() {
        let out = shell("echo \"a b\"&& exit 3").output().unwrap();
        assert_eq!(out.status.code(), Some(3));
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("a b"), "{text:?}");
    }

    #[test]
    fn a_shell_argv_is_recognised_only_in_its_exact_windows_form() {
        let argv = shell_argv("echo \"a b\"");
        assert_eq!(argv.last().map(String::as_str), Some("echo \"a b\""));
        if cfg!(windows) {
            assert_eq!(shell_script(&argv), Some("echo \"a b\""));
            let upper: Vec<String> = ["C:\\Windows\\System32\\CMD.EXE", "/D", "/S", "/C", "x"]
                .map(String::from)
                .into();
            assert_eq!(shell_script(&upper), Some("x"));
        } else {
            assert_eq!(argv[..2], ["sh", "-c"]);
        }
        // Anything else is an ordinary program with arguments.
        for other in [
            vec!["cmd.exe", "/c", "x"],
            vec!["cmd.exe", "/d", "/s", "/c", "x", "extra"],
            vec!["node", "/d", "/s", "/c", "x"],
            vec!["sh", "-c", "x"],
        ] {
            let v: Vec<String> = other.iter().map(|s| s.to_string()).collect();
            assert_eq!(shell_script(&v), None, "{other:?}");
        }
    }
}
