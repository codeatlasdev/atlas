//! Was the last run of the app ended from outside? A crash leaves a report, but a process killed with no chance to
//! write one (out of memory, `kill -9`, a force quit) left no trace and no card.
//!
//! `<base>/desktop/running` holds who is running; every way out on purpose empties it ([`finish`]: quit, the restart
//! into an update, the OS asking us to end). The running app keeps an exclusive lock on the file, so a second instance
//! leaves it alone. A marker still written by a run of **this** boot and login session means that run was killed: a
//! reboot or a logout ends processes without asking on some systems, and is not a crash. Agent instances take no part
//! (their owners kill them routinely).

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use parking_lot::Mutex;

/// The boot and the login session a run belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// An id of this boot; on Windows the boot time in seconds since the epoch.
    pub boot: String,
    /// The login session (`XDG_SESSION_ID` on Linux); empty where the system has none to tell.
    pub login: String,
}

impl Session {
    pub fn current() -> Self {
        Self {
            boot: boot_id(),
            login: if cfg!(target_os = "linux") {
                std::env::var("XDG_SESSION_ID").unwrap_or_default()
            } else {
                String::new()
            },
        }
    }

    fn same(&self, boot: &str, login: &str) -> bool {
        // Windows derives the boot time from the uptime, which drifts by a little with the clock.
        let same_boot = match (cfg!(windows), self.boot.parse::<u64>(), boot.parse::<u64>()) {
            (true, Ok(a), Ok(b)) => a.abs_diff(b) <= 60,
            _ => self.boot == boot,
        };
        same_boot && self.login == login
    }
}

#[cfg(target_os = "linux")]
fn boot_id() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

#[cfg(target_os = "macos")]
fn boot_id() -> String {
    let mut buf = [0u8; 64];
    let mut len = buf.len();
    // SAFETY: a NUL-terminated name, a buffer of `len` bytes and its length.
    let ok = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } == 0;
    let text = if ok { &buf[..len.min(buf.len())] } else { &[] };
    String::from_utf8_lossy(text)
        .trim_end_matches('\0')
        .to_string()
}

#[cfg(windows)]
fn boot_id() -> String {
    // SAFETY: no arguments, no preconditions.
    let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    (now_ms() / 1000).saturating_sub(up).to_string()
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn marker_path(base: &Path) -> PathBuf {
    base.join("desktop").join("running")
}

/// The marker of this run; holding it is holding the lock.
pub struct Held(File);

impl Held {
    /// This run ends on purpose: nothing to report next time.
    pub fn finish(&self) {
        let _ = self.0.set_len(0);
    }
}

/// Take the marker for this run: the handle to keep while running (`None` when another instance holds it, or the file
/// cannot be written), and when the run that was killed started (ms since the epoch), if the last one was.
pub fn claim(base: &Path, session: &Session) -> (Option<Held>, Option<u64>) {
    let path = marker_path(base);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(mut file) = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
    else {
        return (None, None);
    };
    if file.try_lock().is_err() {
        return (None, None);
    }
    let mut before = String::new();
    let _ = file.read_to_string(&mut before);
    let mut lines = before.lines();
    let killed = match (lines.next(), lines.next(), lines.next()) {
        (Some(started), Some(boot), login) if session.same(boot, login.unwrap_or("")) => {
            started.parse().ok()
        }
        _ => None,
    };
    let now = format!("{}\n{}\n{}\n", now_ms(), session.boot, session.login);
    let written = file
        .set_len(0)
        .and_then(|()| file.seek(SeekFrom::Start(0)))
        .and_then(|_| file.write_all(now.as_bytes()));
    (written.is_ok().then(|| Held(file)), killed)
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

/// At startup, before the window: claim the marker and, when the last run was killed and left no crash report, write
/// the incident the crash card shows (`crash_card.rs`).
pub fn start(base: &Path, crash_dir: &Path) {
    let (held, killed) = claim(base, &Session::current());
    if let Some(started) = killed
        && !atlas_core::probe::crash_entries(crash_dir).any(|c| c.at_ms >= started)
    {
        crate::diag::log_in(base, "app-killed: Atlas stopped without closing");
    }
    #[cfg(unix)]
    if let Some(held) = &held {
        clear_on_signal(&held.0);
    }
    *HELD.lock() = held;
}

/// The app is ending on purpose (`app_exit::exit`, `RunEvent::Exit`, the end of the Windows session).
pub fn finish() {
    if let Some(held) = HELD.lock().as_ref() {
        held.finish();
    }
}

#[cfg(unix)]
static MARKER_FD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

/// A logout, a shutdown or a plain `kill` asks with a signal: empty the marker, then end as the signal would.
#[cfg(unix)]
fn clear_on_signal(file: &File) {
    use std::os::fd::AsRawFd;
    extern "C" fn on_signal(signal: libc::c_int) {
        let fd = MARKER_FD.load(std::sync::atomic::Ordering::Relaxed);
        // SAFETY: `ftruncate`, `signal` and `raise` are async-signal-safe; `fd` stays open while the app runs.
        unsafe {
            libc::ftruncate(fd, 0);
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }
    MARKER_FD.store(file.as_raw_fd(), std::sync::atomic::Ordering::Relaxed);
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler is async-signal-safe; a disposition someone else set is put back.
        unsafe {
            let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
            let before = libc::signal(signal, handler);
            if before != libc::SIG_DFL {
                libc::signal(signal, before);
            }
        }
    }
}

/// Windows tells the windows, not the process, that the user is logging off or shutting down.
#[cfg(windows)]
pub fn watch_session_end(win: &tauri::WebviewWindow) {
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::WM_ENDSESSION;

    unsafe extern "system" fn proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        if msg == WM_ENDSESSION && wparam.0 != 0 {
            finish();
        }
        // SAFETY: the arguments Windows gave this subclass.
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    if let Ok(hwnd) = win.hwnd() {
        // SAFETY: the main window, subclassed on its own (main) thread; `proc` lives as long as the process.
        let _ = unsafe { SetWindowSubclass(hwnd, Some(proc), 0x4154_4c53, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(boot: &str, login: &str) -> Session {
        Session {
            boot: boot.into(),
            login: login.into(),
        }
    }

    /// Run once and end it: `clean` is a quit or a restart into an update, otherwise it is killed.
    fn run(base: &Path, s: &Session, clean: bool) -> Option<u64> {
        let (held, killed) = claim(base, s);
        let held = held.expect("nobody else holds it");
        if clean {
            held.finish();
        }
        killed
    }

    #[test]
    fn a_killed_run_is_told_to_the_next_one_once() {
        let dir = tempfile::tempdir().unwrap();
        let s = session("b1", "1");
        assert_eq!(run(dir.path(), &s, false), None, "the first run ever");
        assert!(
            run(dir.path(), &s, true).is_some(),
            "the one before was killed"
        );
        assert_eq!(run(dir.path(), &s, true), None);
    }

    /// Quit and the restart into an update both end through `app_exit::exit`, which finishes the marker.
    #[test]
    fn a_run_that_ended_on_purpose_is_not_reported() {
        let dir = tempfile::tempdir().unwrap();
        let s = session("b1", "1");
        run(dir.path(), &s, true);
        assert_eq!(run(dir.path(), &s, true), None);
    }

    /// A shutdown or a logout may end the process without asking.
    #[test]
    fn a_run_of_another_boot_or_login_is_not_reported() {
        for after in [session("b2", "1"), session("b1", "2")] {
            let dir = tempfile::tempdir().unwrap();
            run(dir.path(), &session("b1", "1"), false);
            assert_eq!(run(dir.path(), &after, true), None, "{after:?}");
        }
    }

    #[test]
    fn a_second_instance_neither_reports_nor_disturbs_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let s = session("b1", "1");
        let (first, _) = claim(dir.path(), &s);
        let (second, killed) = claim(dir.path(), &s);
        assert!(second.is_none());
        assert_eq!(killed, None);
        drop(first); // and now the first is killed
        assert!(run(dir.path(), &s, true).is_some());
    }

    /// The signal of a logout or a plain `kill`, sent to a real process holding the marker.
    #[cfg(unix)]
    #[test]
    fn a_run_ended_by_sigterm_is_not_reported() {
        const HOME: &str = "ATLAS_TEST_MARKER_HOME";
        if let Some(base) = std::env::var_os(HOME) {
            start(Path::new(&base), Path::new(&base));
            // SAFETY: ends this child process through the handler under test.
            unsafe { libc::raise(libc::SIGTERM) };
            unreachable!("SIGTERM ends the process");
        }
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "run_marker::tests::a_run_ended_by_sigterm_is_not_reported",
            ])
            .env(HOME, dir.path())
            .status()
            .unwrap();
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(
            status.signal(),
            Some(libc::SIGTERM),
            "it still dies of the signal"
        );
        assert_eq!(run(dir.path(), &Session::current(), true), None);
    }
}
