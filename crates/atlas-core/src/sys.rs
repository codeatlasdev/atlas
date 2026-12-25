//! OS primitives the CLI, runtime, hostd and app share, so their call sites stay platform-neutral:
//! pid probes and kills, advisory file locks, randomness, detached spawns and the command shell.
//! Unix keeps its signal and `flock` semantics; Windows maps them onto Win32.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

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

/// Identity of the file behind an open handle (device + inode on Unix, volume serial + file index
/// on Windows): two handles name the same file exactly when their identities are equal, even
/// after a rename. `None` when the OS will not say.
pub fn file_identity(f: &File) -> Option<(u64, u64)> {
    imp::file_identity(f)
}

/// Files created through `o` are readable by this user only: mode 0600 on Unix. On Windows a new
/// file takes its folder's ACL, and `~/.atlas` lies in the user's private profile.
pub fn owner_only(o: &mut std::fs::OpenOptions) -> &mut std::fs::OpenOptions {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(o, 0o600);
    o
}

/// Give `file` exactly these permission bits (Unix; a no-op elsewhere), whatever the umask was when it was
/// created: the umask narrows the mode a file is created with, and a file that other users must open (a lock
/// on a crew server) cannot take that.
pub fn set_file_mode(file: &File, bits: u32) -> io::Result<()> {
    #[cfg(unix)]
    return file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(bits));
    #[cfg(not(unix))]
    {
        let _ = (file, bits);
        Ok(())
    }
}

/// The name of the account this process runs as (Unix: the user database's name for the effective uid, else
/// `$USER`; Windows: `%USERNAME%`); `"?"` when nothing says.
pub fn current_user() -> String {
    #[cfg(unix)]
    {
        let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0 as libc::c_char; 4096];
        let mut out: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: buffers live for the call; `out` points into `pw` on success and `pw_name` is a NUL-terminated
        // string inside `buf`.
        unsafe {
            let rc = libc::getpwuid_r(
                libc::geteuid(),
                &mut pw,
                buf.as_mut_ptr(),
                buf.len(),
                &mut out,
            );
            if rc == 0 && !out.is_null() && !pw.pw_name.is_null() {
                return std::ffi::CStr::from_ptr(pw.pw_name)
                    .to_string_lossy()
                    .into_owned();
            }
        }
    }
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "?".to_string())
}

/// Is `path` a directory with the sticky bit (Unix: `/tmp`'s `1777`): a place every user may create files in and
/// nobody may remove or rename another user's. Always `false` elsewhere.
pub fn is_sticky_dir(path: &Path) -> bool {
    #[cfg(unix)]
    return std::fs::metadata(path).is_ok_and(|m| {
        m.is_dir() && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o1000 != 0
    });
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

/// Our parent's pid (0 when unknown).
pub fn parent_pid() -> u32 {
    imp::parent_pid()
}

/// Take an exclusive, non-blocking advisory lock on `file`, held until the file is closed.
/// `Ok(false)` when another process holds it. On Windows the lock covers a byte far past the end
/// of the file, so the file's own contents (a pid) stay readable by the processes that lost.
pub fn try_lock(file: &File) -> io::Result<bool> {
    imp::try_lock(file)
}

/// Replace `to` with `from` in one step: anyone opening the name `to` meanwhile gets the old file or the new one.
/// `rename(2)` on Unix, where that is a guarantee. On Windows `std::fs::rename` does not promise it (it can leave the
/// name missing for an instant while a reader holds the old file), so the rename is done with POSIX semantics there,
/// which keeps the name for almost every open but is still not atomic against one: on Windows runners about 7 of 3.6
/// million raw opens found it missing while the replace ran (`NotFound`), so a reader that must not fail reads with
/// [`crate::fs::read_replaced`]. Not for directories. A refusal that outlasts [`RetryBudget::Full`] fails the replace.
pub fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    replace_file_with(from, to, RetryBudget::Full)
}

/// [`replace_file`] with the retry budget the caller chooses (Windows; other OSes rename once).
pub fn replace_file_with(from: &Path, to: &Path, budget: RetryBudget) -> io::Result<()> {
    #[cfg(test)]
    if let Some(code) = refusal::code() {
        return replace_file_via(from, to, budget, |_, _| {
            refusal::count();
            Err(io::Error::from_raw_os_error(code))
        });
    }
    imp::replace_file(from, to, budget)
}

/// What [`replace_file`] does after the POSIX rename failed (Windows).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) enum RenameStep {
    /// A refusal that ends on its own (the antivirus or the indexer holds the new file without delete sharing for a
    /// moment): wait this long, then rename again.
    Retry(std::time::Duration),
    /// Anything else the POSIX rename failed with: the replace fails and the old file stays under its name.
    /// `std::fs::rename` is not an answer to a refusal that is not about the file system (the same open handle refuses
    /// it too) or to an error it would repeat; where it does succeed it is the legacy replace that can leave the name
    /// missing or the old file delete-pending for a reader (#743).
    GiveUp,
    /// Not supported (an old Windows, not NTFS, write-protected media): `std::fs::rename`, all that is left there.
    Fallback,
}

/// How long [`replace_file_with`] keeps retrying a refused POSIX rename (Windows) before it gives up and fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetryBudget {
    /// Writes whose loss matters (registries, config, setup, crew, caches): 28 retries, about 1.2 s. A scan of a new
    /// file by an antivirus under a loaded machine (CI) outlasted 160 ms.
    Full,
    /// Snapshots rewritten every tick anyway (`.tui-status.json`, `.tui-metrics.json`): 6 retries, about 63 ms. The
    /// write is dropped on failure and the next tick lands; the caller is never stalled for long.
    Brief,
}

impl RetryBudget {
    #[cfg_attr(not(any(windows, test)), allow(dead_code))]
    fn retries(self) -> u32 {
        match self {
            Self::Full => 28,
            Self::Brief => 6,
        }
    }
}

/// The step after the POSIX rename's attempt number `attempt` (0-based) failed with Windows error `code`. Waits double
/// from 1 ms and stop at 50 ms each, as many times as the `budget` allows.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn after_posix_rename_error(
    code: Option<i32>,
    attempt: u32,
    budget: RetryBudget,
) -> RenameStep {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    match code {
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION) if attempt < budget.retries() => {
            RenameStep::Retry(std::time::Duration::from_millis(
                (1u64 << attempt.min(6)).min(50),
            ))
        }
        // Invalid function, write protect, not supported, invalid parameter, not implemented: no POSIX rename here.
        Some(1 | 19 | 50 | 87 | 120) | None => RenameStep::Fallback,
        Some(_) => RenameStep::GiveUp,
    }
}

/// The waits [`replace_file_with`] sits through before it gives up on a refusal `code` that never ends (tests).
#[cfg(test)]
pub(crate) fn planned_waits(code: i32, budget: RetryBudget) -> Vec<std::time::Duration> {
    (0..)
        .map_while(
            |attempt| match after_posix_rename_error(Some(code), attempt, budget) {
                RenameStep::Retry(w) => Some(w),
                _ => None,
            },
        )
        .collect()
}

/// Test hook: make the POSIX rename of this thread's [`replace_file_with`] refuse with a Windows error code, on every
/// OS, and count the attempts, so the retry budgets are asserted by attempts, not by a wall clock.
#[cfg(test)]
pub(crate) mod refusal {
    use std::cell::Cell;
    thread_local! {
        static CODE: Cell<Option<i32>> = const { Cell::new(None) };
        static TRIES: Cell<u32> = const { Cell::new(0) };
    }
    /// Refuse every POSIX rename of this thread with `code` until [`lift`]; the attempt count restarts.
    pub(crate) fn refuse_with(code: i32) {
        CODE.with(|c| c.set(Some(code)));
        TRIES.with(|t| t.set(0));
    }
    pub(crate) fn lift() {
        CODE.with(|c| c.set(None));
    }
    /// Attempts refused since [`refuse_with`].
    pub(crate) fn tries() -> u32 {
        TRIES.with(Cell::get)
    }
    pub(super) fn code() -> Option<i32> {
        CODE.with(Cell::get)
    }
    pub(super) fn count() {
        TRIES.with(|t| t.set(t.get() + 1));
    }
}

/// The Windows replace loop with the POSIX rename given, so tests refuse it on every OS. A refusal that passes is
/// retried, one that outlasts the retries fails the replace with the old file untouched (the name never leaves it),
/// and a rename that cannot be done at all, or a readonly target (which refuses like a scan does, and waiting does
/// not help), goes to `std::fs::rename`, which has its own readonly handling.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub(crate) fn replace_file_via(
    from: &Path,
    to: &Path,
    budget: RetryBudget,
    mut posix_rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        let Err(e) = posix_rename(from, to) else {
            return Ok(());
        };
        let readonly = std::fs::metadata(to).is_ok_and(|m| m.permissions().readonly());
        match after_posix_rename_error(e.raw_os_error(), attempt, budget) {
            _ if readonly => return std::fs::rename(from, to),
            RenameStep::Retry(wait) => {
                std::thread::sleep(wait);
                attempt += 1;
            }
            RenameStep::GiveUp => return Err(e),
            RenameStep::Fallback => return std::fs::rename(from, to),
        }
    }
}

/// Fill `buf` from the OS CSPRNG.
pub fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    imp::random_bytes(buf)
}

/// This machine's host name, `None` when unreadable.
pub fn hostname() -> Option<String> {
    imp::hostname()
}

/// The 1, 5 and 15 minute load averages; `None` where the OS has none (Windows).
pub fn load_avg() -> Option<(f64, f64, f64)> {
    imp::load_avg()
}

/// Percent of physical memory the OS can hand out without hurting (0-100); `None` when unreadable.
/// macOS: `kern.memorystatus_level` (the figure the kernel's own pressure logic uses, free plus
/// reclaimable); Linux: `MemAvailable / MemTotal`; Windows: `GlobalMemoryStatusEx`.
pub fn mem_available_pct() -> Option<u8> {
    imp::mem_available_pct()
}

/// How hard the OS says memory is pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PressureLevel {
    Ok,
    Warn,
    Critical,
}

/// `kern.memorystatus_vm_pressure_level` of macOS (1, 2, 4).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn macos_level(value: u32) -> Option<PressureLevel> {
    match value {
        1 => Some(PressureLevel::Ok),
        2 => Some(PressureLevel::Warn),
        4 => Some(PressureLevel::Critical),
        _ => None,
    }
}

/// The level a `/proc/pressure/memory` (PSI) text means.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn psi_level(text: &str) -> Option<PressureLevel> {
    let avg10 = |kind: &str| {
        let line = text.lines().find_map(|l| l.strip_prefix(kind))?;
        let value = line
            .split_whitespace()
            .find_map(|w| w.strip_prefix("avg10="))?;
        value.parse::<f64>().ok()
    };
    let some = avg10("some ")?;
    // A tenth of the last 10 s stalled on memory: every task at once is critical, any task is a warning.
    Some(if avg10("full ").is_some_and(|full| full >= 10.0) {
        PressureLevel::Critical
    } else if some >= 10.0 {
        PressureLevel::Warn
    } else {
        PressureLevel::Ok
    })
}

/// The level of a Windows commit charge against its limit.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn commit_level(used: u64, limit: u64) -> Option<PressureLevel> {
    let pct = used.saturating_mul(100).checked_div(limit)?;
    Some(match pct {
        95.. => PressureLevel::Critical,
        90.. => PressureLevel::Warn,
        _ => PressureLevel::Ok,
    })
}

/// Swap in use of a `/proc/meminfo` text, in bytes.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn parse_swap_used(text: &str) -> Option<u64> {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
    };
    Some(
        field("SwapTotal")?
            .saturating_sub(field("SwapFree")?)
            .saturating_mul(1024),
    )
}

/// The memory pressure the OS reports: macOS `kern.memorystatus_vm_pressure_level`, Linux PSI
/// (`/proc/pressure/memory`), Windows the commit charge against its limit.
pub fn mem_level() -> Option<PressureLevel> {
    imp::mem_level()
}

/// Bytes of swap in use; `None` on Windows, whose commit charge is not swap.
pub fn swap_used_bytes() -> Option<u64> {
    imp::swap_used_bytes()
}

/// Physical memory `pid` takes: the footprint on macOS, the resident set on Linux; `None` when it is gone, and always on
/// Windows.
pub fn mem_footprint(pid: u32) -> Option<u64> {
    imp::mem_footprint(pid)
}

/// Installed physical memory in bytes, `None` when unreadable.
pub fn mem_total_bytes() -> Option<u64> {
    imp::mem_total_bytes()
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
    usage(pid).map(|(ms, _)| ms)
}

/// `(free, total)` bytes of the volume `path` is on, free as this user may use it.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // the field widths differ between Unixes
pub fn disk_space(path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: a NUL-terminated path and an out struct of the right type.
    let rc = unsafe { libc::statvfs(path.as_ptr(), st.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    // SAFETY: rc == 0 means the kernel filled the struct.
    let st = unsafe { st.assume_init() };
    let block = st.f_frsize as u64;
    Some((st.f_bavail as u64 * block, st.f_blocks as u64 * block))
}

/// `(free, total)` bytes of the volume `path` is on, free as this user may use it.
#[cfg(windows)]
pub fn disk_space(path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: a NUL-terminated path and two out integers; the third is optional.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            &mut total,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some((free, total))
}

/// `(MemAvailable, MemTotal)` of a `/proc/meminfo` text, in kB. Pure so it is testable anywhere.
#[cfg_attr(all(target_os = "macos", not(test)), allow(dead_code))]
#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
    };
    Some((field("MemAvailable")?, field("MemTotal")?)).filter(|(_, total)| *total > 0)
}

/// The executable file of `pid`, `None` when it is gone or unreadable.
pub fn exe_path(pid: u32) -> Option<PathBuf> {
    imp::exe_path(pid)
}

/// The full command line of `pid` (program and arguments, space separated as the OS shows it).
pub fn command_line(pid: u32) -> Option<String> {
    imp::command_line(pid)
}

pub use crate::port_owner::{PortOwner, port_owner};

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

/// Spawn options that only mean something on one OS, for std and tokio commands alike.
pub trait CommandExt {
    /// Windows: start the child without a console window (`CREATE_NO_WINDOW`). Atlas Desktop and
    /// hostd have no console, so every console program they run (git, a service, a shell) would
    /// otherwise flash one up. No-op elsewhere.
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

#[cfg(unix)]
static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Unix: from now on SIGINT and SIGTERM only set a flag ([`interrupted`]) instead of ending the process, so a
/// long start can stop what it already launched and exit by itself. The caller must poll [`interrupted`].
#[cfg(unix)]
pub fn watch_interrupts() {
    extern "C" fn on_signal(_: libc::c_int) {
        INTERRUPTED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    for sig in [libc::SIGINT, libc::SIGTERM] {
        // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
        unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) };
    }
}

/// Whether SIGINT or SIGTERM arrived since [`watch_interrupts`].
#[cfg(unix)]
pub fn interrupted() -> bool {
    INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
}

/// A signal that asks a long-running atlas to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopSignal {
    /// `SIGTERM` (`atlas down`'s fallback, service managers); Windows shutdown or logoff.
    Terminate,
    /// `SIGHUP`: the terminal window closed; Windows: the console window closed.
    Hangup,
    /// `SIGINT`: Ctrl+C.
    Interrupt,
}

impl StopSignal {
    /// The POSIX name (`SIGTERM`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Terminate => "SIGTERM",
            Self::Hangup => "SIGHUP",
            Self::Interrupt => "SIGINT",
        }
    }
}

#[cfg(unix)]
static STOP_SENDERS: [std::sync::atomic::AtomicU32; 3] = [
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
    std::sync::atomic::AtomicU32::new(0),
];

#[cfg(unix)]
fn stop_slot(sig: StopSignal) -> &'static std::sync::atomic::AtomicU32 {
    &STOP_SENDERS[sig as usize]
}

/// Unix: remember the pid that sent each [`StopSignal`] (the `si_pid` of its `siginfo`), for [`stop_sender`]. The
/// handler only records and **chains nothing**, so call this immediately before the code that registers the real
/// handler (tokio's `signal`, which chains a previous `SA_SIGINFO` handler): a signal that arrives in between
/// would be swallowed. Idempotent. A no-op elsewhere.
pub fn track_stop_senders() {
    #[cfg(unix)]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        extern "C" fn on_stop(
            sig: libc::c_int,
            info: *mut libc::siginfo_t,
            _ctx: *mut libc::c_void,
        ) {
            let which = match sig {
                libc::SIGTERM => StopSignal::Terminate,
                libc::SIGHUP => StopSignal::Hangup,
                _ => StopSignal::Interrupt,
            };
            let pid = if info.is_null() {
                0
            } else {
                // SAFETY: the kernel hands an `SA_SIGINFO` handler a valid `siginfo_t`.
                unsafe { sender_pid(info) }
            };
            stop_slot(which).store(pid, std::sync::atomic::Ordering::Relaxed);
        }
        ONCE.call_once(|| {
            for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
                // SAFETY: a zeroed `sigaction` is a valid starting value; the handler only stores to an atomic
                // (async-signal-safe).
                unsafe {
                    let mut act: libc::sigaction = std::mem::zeroed();
                    act.sa_sigaction = on_stop as *const () as libc::sighandler_t;
                    act.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
                    libc::sigemptyset(&mut act.sa_mask);
                    libc::sigaction(sig, &act, std::ptr::null_mut());
                }
            }
        });
    }
}

#[cfg(all(unix, any(target_os = "linux", target_os = "android")))]
unsafe fn sender_pid(info: *const libc::siginfo_t) -> u32 {
    // SAFETY: the caller passes a valid `siginfo_t`.
    unsafe { (*info).si_pid() }.max(0) as u32
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
unsafe fn sender_pid(info: *const libc::siginfo_t) -> u32 {
    // SAFETY: the caller passes a valid `siginfo_t`.
    unsafe { (*info).si_pid }.max(0) as u32
}

/// The pid that last sent `sig` to this process, when [`track_stop_senders`] ran first and the sender is known
/// (a signal from the kernel, such as Ctrl+C at a terminal, has none). Always `None` on Windows.
pub fn stop_sender(sig: StopSignal) -> Option<u32> {
    #[cfg(unix)]
    {
        let pid = stop_slot(sig).load(std::sync::atomic::Ordering::Relaxed);
        (pid != 0).then_some(pid)
    }
    #[cfg(not(unix))]
    {
        let _ = sig;
        None
    }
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

/// Copy-on-write clone of a directory tree or of one file; `Unsupported` where the file system
/// cannot (never a full copy). See `sys_clone`.
pub use crate::sys_clone::{clone_dir, clone_file};

/// What installing and uninstalling does per OS: `chmod 755`, replacing a possibly running program
/// file, moving the running exe aside, the user's `Path`. See `sys_install`.
pub use crate::sys_install::{
    make_executable, move_running_exe_aside, replace_program, user_path_add, user_path_has,
    user_path_remove,
};

/// Who this process is, signals to a process group (`kill_tree` is the Windows one's twin: the group the root leads
/// here, its descendants there), the umask and Unix socket peers. For the unix-only crew modules. See `sys_unix`.
#[cfg(unix)]
pub use crate::sys_unix::{
    PeerCred, SIGKILL, SIGSTOP, SIGTERM, egid, euid, kill_group, kill_tree, peer_cred, set_umask,
    uid,
};

/// [`shell`] for a tokio command.
pub fn shell_tokio(script: &str) -> tokio::process::Command {
    imp::shell_tokio(script)
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::io::AsRawFd;
    use std::os::unix::process::CommandExt;

    pub fn pid_alive(pid: u32) -> bool {
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: signal 0 only checks existence.
        let sent = unsafe { libc::kill(pid as libc::pid_t, 0) } == 0;
        sent || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    fn signal(pid: u32, sig: libc::c_int) -> bool {
        // Never 0 or a negative number: those address process groups.
        if pid == 0 || pid > i32::MAX as u32 {
            return false;
        }
        // SAFETY: kill(2) with an exact positive pid has no memory preconditions.
        unsafe { libc::kill(pid as libc::pid_t, sig) == 0 }
    }

    pub fn terminate(pid: u32) -> bool {
        signal(pid, libc::SIGTERM)
    }

    pub fn force_kill(pid: u32) -> bool {
        signal(pid, libc::SIGKILL)
    }

    pub fn parent_pid() -> u32 {
        // SAFETY: getppid has no preconditions.
        unsafe { libc::getppid() as u32 }
    }

    pub fn file_identity(f: &File) -> Option<(u64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata().ok()?;
        Some((m.dev(), m.ino()))
    }

    pub fn try_lock(file: &File) -> io::Result<bool> {
        // SAFETY: the fd is open for the lifetime of `file`.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
            Ok(false)
        } else {
            Err(e)
        }
    }

    pub fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
        use std::io::Read;
        File::open("/dev/urandom")?.read_exact(buf)
    }

    pub fn hostname() -> Option<String> {
        let mut buf = [0u8; 256];
        // SAFETY: buf is valid for buf.len() bytes; gethostname NUL-terminates on success.
        let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
        if rc != 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..end]).into_owned())
    }

    pub fn load_avg() -> Option<(f64, f64, f64)> {
        let mut l = [0f64; 3];
        // SAFETY: `l` holds the 3 doubles getloadavg writes.
        (unsafe { libc::getloadavg(l.as_mut_ptr(), 3) } == 3).then_some((l[0], l[1], l[2]))
    }

    /// `sysctlbyname` of a fixed-size integer (`u32` or `u64`), `None` when the name is unknown.
    #[cfg(target_os = "macos")]
    fn sysctl_int<T: Default>(name: &std::ffi::CStr) -> Option<T> {
        let mut v = T::default();
        let mut len = std::mem::size_of::<T>();
        // SAFETY: `v` is `len` writable bytes; `name` is NUL-terminated; no new value is set.
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&mut v as *mut T).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (rc == 0 && len == std::mem::size_of::<T>()).then_some(v)
    }

    pub fn mem_available_pct() -> Option<u8> {
        #[cfg(target_os = "macos")]
        {
            sysctl_int::<u32>(c"kern.memorystatus_level").map(|p| p.min(100) as u8)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let (avail, total) = parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)?;
            Some((avail.saturating_mul(100) / total).min(100) as u8)
        }
    }

    pub fn mem_level() -> Option<super::PressureLevel> {
        #[cfg(target_os = "macos")]
        {
            super::macos_level(sysctl_int::<u32>(c"kern.memorystatus_vm_pressure_level")?)
        }
        #[cfg(not(target_os = "macos"))]
        {
            super::psi_level(&std::fs::read_to_string("/proc/pressure/memory").ok()?)
        }
    }

    pub fn swap_used_bytes() -> Option<u64> {
        #[cfg(target_os = "macos")]
        {
            let mut v = std::mem::MaybeUninit::<libc::xsw_usage>::zeroed();
            let mut len = std::mem::size_of::<libc::xsw_usage>();
            // SAFETY: `v` is `len` writable bytes; the name is NUL-terminated; no new value is set.
            let rc = unsafe {
                libc::sysctlbyname(
                    c"vm.swapusage".as_ptr(),
                    v.as_mut_ptr().cast(),
                    &mut len,
                    std::ptr::null_mut(),
                    0,
                )
            };
            // SAFETY: zeroed plain data, filled by the kernel when rc is 0.
            (rc == 0).then(|| unsafe { v.assume_init() }.xsu_used)
        }
        #[cfg(not(target_os = "macos"))]
        {
            super::parse_swap_used(&std::fs::read_to_string("/proc/meminfo").ok()?)
        }
    }

    pub fn mem_footprint(pid: u32) -> Option<u64> {
        #[cfg(target_os = "macos")]
        {
            let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
            // SAFETY: the buffer is a rusage_info_v2, matching the RUSAGE_INFO_V2 flavor.
            let rc = unsafe {
                libc::proc_pid_rusage(
                    pid as libc::c_int,
                    libc::RUSAGE_INFO_V2,
                    info.as_mut_ptr().cast(),
                )
            };
            // SAFETY: rc == 0 means the kernel filled the struct.
            (rc == 0).then(|| unsafe { info.assume_init() }.ri_phys_footprint)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let statm = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
            let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
            // SAFETY: sysconf has no preconditions.
            let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            Some(pages.saturating_mul(u64::try_from(page).ok()?))
        }
    }

    pub fn mem_total_bytes() -> Option<u64> {
        #[cfg(target_os = "macos")]
        {
            sysctl_int::<u64>(c"hw.memsize").filter(|t| *t > 0)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let (_, total_kb) = parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)?;
            Some(total_kb.saturating_mul(1024))
        }
    }

    pub fn exe_path(pid: u32) -> Option<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            // SAFETY: buf is valid for buf.len() bytes.
            let n = unsafe {
                libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32)
            };
            (n > 0).then(|| PathBuf::from(String::from_utf8_lossy(&buf[..n as usize]).as_ref()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            std::fs::read_link(format!("/proc/{pid}/exe")).ok()
        }
    }

    pub fn command_line(pid: u32) -> Option<String> {
        let out = std::process::Command::new("ps")
            .args(["-o", "command=", "-p"])
            .arg(pid.to_string())
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (!s.is_empty()).then_some(s)
    }

    pub fn detach(cmd: &mut std::process::Command) {
        // SAFETY: setsid is async-signal-safe and touches no parent state.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }

    pub fn detach_tokio(cmd: &mut tokio::process::Command) {
        // SAFETY: as in `detach`.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }

    pub fn shell(script: &str) -> std::process::Command {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg(script);
        c
    }

    pub fn shell_tokio(script: &str) -> tokio::process::Command {
        let mut c = tokio::process::Command::new("sh");
        c.arg("-c").arg(script);
        c
    }

    pub fn replace_file(from: &Path, to: &Path, _budget: super::RetryBudget) -> io::Result<()> {
        std::fs::rename(from, to)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
        QueryFullProcessImageNameW, TerminateProcess,
    };

    pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    /// Out of a job object that would kill the child with us (terminals and IDEs run their
    /// children in one). Spawning fails when the job forbids it: retry without.
    pub const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

    /// `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`: no Ctrl-C from our console group, and a
    /// console of its own that nobody sees, which its own children inherit (so they never flash
    /// a window either). Not `DETACHED_PROCESS`: a console-less parent makes every console child
    /// open a visible window.
    pub const DETACHED: u32 = 0x0000_0200 | CREATE_NO_WINDOW;

    /// An open process handle, closed on drop.
    pub(crate) struct Proc(HANDLE);

    impl Proc {
        pub(crate) fn open(pid: u32, access: u32) -> Option<Self> {
            if pid == 0 {
                return None;
            }
            // SAFETY: OpenProcess has no memory preconditions; a null handle means failure.
            let h = unsafe { OpenProcess(access, 0, pid) };
            (!h.is_null()).then_some(Self(h))
        }
        pub(crate) fn raw(&self) -> HANDLE {
            self.0
        }
    }

    impl Drop for Proc {
        fn drop(&mut self) {
            // SAFETY: we own the handle.
            unsafe { CloseHandle(self.0) };
        }
    }

    pub fn pid_alive(pid: u32) -> bool {
        let Some(p) = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
            // Access denied still means it exists.
            return io::Error::last_os_error().raw_os_error() == Some(5);
        };
        let mut code = 0u32;
        // SAFETY: valid handle and out pointer.
        unsafe { GetExitCodeProcess(p.raw(), &mut code) != 0 && code == STILL_ACTIVE as u32 }
    }

    pub fn terminate(pid: u32) -> bool {
        force_kill(pid)
    }

    pub fn force_kill(pid: u32) -> bool {
        if pid == std::process::id() {
            return false;
        }
        // Defence in depth (#520): whatever walked here, never end the system or the interactive session.
        let system = exe_path(pid).is_some_and(|p| super::is_system_image(&p.to_string_lossy()));
        if system {
            return false;
        }
        let Some(p) = Proc::open(pid, PROCESS_TERMINATE) else {
            return false;
        };
        // SAFETY: valid handle opened with PROCESS_TERMINATE.
        unsafe { TerminateProcess(p.raw(), 1) != 0 }
    }

    pub fn file_identity(f: &File) -> Option<(u64, u64)> {
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
        };
        // SAFETY: zeroed out struct; the handle is open for the lifetime of `f`.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(f.as_raw_handle() as HANDLE, &mut info) } == 0 {
            return None;
        }
        let index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
        Some((info.dwVolumeSerialNumber as u64, index))
    }

    /// Rename `from` over `to` with POSIX semantics (`FILE_RENAME_FLAG_POSIX_SEMANTICS`): one call in which the
    /// name `to` goes from the old file to the new one, even while readers hold the old one open (an open of the name
    /// can still land inside the call and find it missing, rarely: see [`super::replace_file`]). `std::fs::rename`
    /// is `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, which Windows documents without that guarantee: a reader opening
    /// the name meanwhile can find it missing (`NotFound`) or, the old file being delete-pending, be refused (`Access
    /// is denied`) (#545). The retry loop and what follows a refusal are in [`super::replace_file_via`]. (`ReplaceFileW`
    /// is no better: measured on a Windows runner, a reader opening the name all along got `NotFound` in a third of
    /// its opens and "sharing violation" in another 6%, #744.)
    pub fn replace_file(from: &Path, to: &Path, budget: super::RetryBudget) -> io::Result<()> {
        super::replace_file_via(from, to, budget, posix_rename)
    }

    pub(super) fn posix_rename(from: &Path, to: &Path) -> io::Result<()> {
        use std::os::windows::ffi::OsStrExt;
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            DELETE, FILE_RENAME_INFO, FileRenameInfoEx, SetFileInformationByHandle,
        };
        const REPLACE_IF_EXISTS: u32 = 0x1; // FILE_RENAME_FLAG_REPLACE_IF_EXISTS
        const POSIX_SEMANTICS: u32 = 0x2; // FILE_RENAME_FLAG_POSIX_SEMANTICS

        // A rename by handle takes a full name: the parent in its verbatim form, then the file.
        let name = to
            .file_name()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let parent = to.parent().filter(|p| !p.as_os_str().is_empty());
        let full = std::fs::canonicalize(parent.unwrap_or(Path::new(".")))?.join(name);
        let wide: Vec<u16> = full.as_os_str().encode_wide().collect();
        let name_bytes = wide.len() * 2;

        // The struct ends in a variable-length name: a u64-aligned buffer big enough for the header and the name.
        let header = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
        let size = header + name_bytes + 2;
        let mut buf = vec![0u64; size.div_ceil(8)];
        let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: `buf` is zeroed, aligned for the struct and `size` bytes long; every write stays inside it, and
        // the name (a NUL after it already, the buffer being zeroed) is copied to where `FileName` starts.
        unsafe {
            (*info).Anonymous.Flags = REPLACE_IF_EXISTS | POSIX_SEMANTICS;
            (*info).FileNameLength = name_bytes as u32;
            std::ptr::copy_nonoverlapping(
                wide.as_ptr(),
                buf.as_mut_ptr().cast::<u8>().add(header).cast::<u16>(),
                wide.len(),
            );
        }
        // DELETE is the access a rename needs; the share mode stays the default (read, write, delete) so a
        // concurrent reader of `from` is not locked out either.
        let src = std::fs::OpenOptions::new().access_mode(DELETE).open(from)?;
        // SAFETY: the handle is open for the lifetime of `src`; `buf` holds a complete FILE_RENAME_INFO of `size` bytes.
        let ok = unsafe {
            SetFileInformationByHandle(
                src.as_raw_handle() as HANDLE,
                FileRenameInfoEx,
                buf.as_ptr().cast(),
                size as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn parent_pid() -> u32 {
        let me = std::process::id();
        process_rows()
            .into_iter()
            .find(|r| r.pid == me)
            .map_or(0, |r| r.ppid)
    }

    pub fn try_lock(file: &File) -> io::Result<bool> {
        use windows_sys::Win32::Storage::FileSystem::{
            LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
        };
        use windows_sys::Win32::System::IO::OVERLAPPED;
        // SAFETY: zeroed OVERLAPPED is valid; offset set below.
        let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
        // One byte at offset 2^63: past any real content, so readers of the file are not blocked.
        ov.Anonymous.Anonymous.Offset = 0;
        ov.Anonymous.Anonymous.OffsetHigh = 0x8000_0000;
        // SAFETY: the handle is open for the lifetime of `file`; `ov` outlives the call.
        let ok = unsafe {
            LockFileEx(
                file.as_raw_handle() as HANDLE,
                LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
                0,
                1,
                0,
                &mut ov,
            )
        };
        if ok != 0 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        // ERROR_LOCK_VIOLATION
        if e.raw_os_error() == Some(33) {
            Ok(false)
        } else {
            Err(e)
        }
    }

    pub fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
        use windows_sys::Win32::Security::Cryptography::{
            BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
        };
        for chunk in buf.chunks_mut(u32::MAX as usize) {
            // SAFETY: chunk is valid for its length.
            let st = unsafe {
                BCryptGenRandom(
                    std::ptr::null_mut(),
                    chunk.as_mut_ptr(),
                    chunk.len() as u32,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            };
            if st != 0 {
                return Err(io::Error::other(format!("BCryptGenRandom: {st:#x}")));
            }
        }
        Ok(())
    }

    pub fn hostname() -> Option<String> {
        std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty())
    }

    /// Windows has no load average.
    pub fn load_avg() -> Option<(f64, f64, f64)> {
        None
    }

    fn mem_status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: an all-zero MEMORYSTATUSEX is valid; dwLength is set before the call as required.
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: `m` is a valid, correctly sized MEMORYSTATUSEX.
        (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m)
    }

    pub fn mem_available_pct() -> Option<u8> {
        let m = mem_status()?;
        (m.ullTotalPhys > 0)
            .then(|| (m.ullAvailPhys.saturating_mul(100) / m.ullTotalPhys).min(100) as u8)
    }

    pub fn mem_level() -> Option<super::PressureLevel> {
        let m = mem_status()?;
        super::commit_level(
            m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile),
            m.ullTotalPageFile,
        )
    }

    pub fn swap_used_bytes() -> Option<u64> {
        None
    }

    pub fn mem_footprint(_pid: u32) -> Option<u64> {
        None
    }

    pub fn mem_total_bytes() -> Option<u64> {
        mem_status().map(|m| m.ullTotalPhys).filter(|t| *t > 0)
    }

    pub fn exe_path(pid: u32) -> Option<PathBuf> {
        let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        // SAFETY: buf is valid for `len` u16s; len is updated to the written length.
        let ok = unsafe { QueryFullProcessImageNameW(p.raw(), 0, buf.as_mut_ptr(), &mut len) };
        (ok != 0).then(|| std::ffi::OsString::from_wide(&buf[..len as usize]).into())
    }

    pub fn command_line(pid: u32) -> Option<String> {
        use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
        use windows_sys::Win32::Foundation::UNICODE_STRING;
        // ProcessCommandLineInformation (Windows 8.1+): a UNICODE_STRING followed by its buffer.
        const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;
        let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let mut need = 0u32;
        // SAFETY: a null buffer of length 0 only asks for the size.
        unsafe {
            NtQueryInformationProcess(
                p.raw(),
                PROCESS_COMMAND_LINE_INFORMATION,
                std::ptr::null_mut(),
                0,
                &mut need,
            )
        };
        if need == 0 {
            return None;
        }
        // u64 storage keeps the UNICODE_STRING header aligned.
        let mut buf = vec![0u64; (need as usize).div_ceil(8)];
        // SAFETY: buf holds `need` bytes.
        let st = unsafe {
            NtQueryInformationProcess(
                p.raw(),
                PROCESS_COMMAND_LINE_INFORMATION,
                buf.as_mut_ptr().cast(),
                need,
                &mut need,
            )
        };
        if st != 0 {
            return None;
        }
        // SAFETY: on success the buffer starts with a UNICODE_STRING whose Buffer points inside it.
        let s = unsafe { &*(buf.as_ptr() as *const UNICODE_STRING) };
        if s.Buffer.is_null() {
            return None;
        }
        // SAFETY: Length bytes of UTF-16 at Buffer, inside `buf`.
        let wide = unsafe { std::slice::from_raw_parts(s.Buffer, s.Length as usize / 2) };
        Some(String::from_utf16_lossy(wide))
    }

    pub fn detach(cmd: &mut std::process::Command) {
        cmd.creation_flags(DETACHED);
    }

    pub fn detach_tokio(cmd: &mut tokio::process::Command) {
        cmd.creation_flags(DETACHED);
    }

    fn comspec() -> std::ffi::OsString {
        std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into())
    }

    /// `/s /c "<script>"`: with `/s`, cmd strips exactly the outer quotes and runs the rest
    /// verbatim, so the script keeps its own quoting. `raw_arg` stops Rust from re-escaping it.
    fn cmd_tail(script: &str) -> String {
        format!("/d /s /c \"{script}\"")
    }

    pub fn shell(script: &str) -> std::process::Command {
        let mut c = std::process::Command::new(comspec());
        c.raw_arg(cmd_tail(script));
        c
    }

    pub fn shell_tokio(script: &str) -> tokio::process::Command {
        let mut c = tokio::process::Command::new(comspec());
        c.raw_arg(cmd_tail(script));
        c
    }

    /// Snapshot of every process (`CreateToolhelp32Snapshot`). Empty on failure.
    pub fn process_rows() -> Vec<ProcRow> {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        };
        // SAFETY: no preconditions; INVALID_HANDLE_VALUE means failure.
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if snap == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let mut out = Vec::new();
        // SAFETY: zeroed PROCESSENTRY32W with dwSize set is the documented input.
        let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: valid snapshot handle and entry.
        let mut ok = unsafe { Process32FirstW(snap, &mut e) };
        while ok != 0 {
            let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
            out.push(ProcRow {
                pid: e.th32ProcessID,
                ppid: e.th32ParentProcessID,
                exe: String::from_utf16_lossy(&e.szExeFile[..end]),
            });
            // SAFETY: as above.
            ok = unsafe { Process32NextW(snap, &mut e) };
        }
        // SAFETY: we own the snapshot handle.
        unsafe { CloseHandle(snap) };
        out
    }

    /// Every live descendant of `root` (not `root`), parents before children; none when `root` is not
    /// running. See [`super::descendants_by`].
    pub fn descendants(root: u32, rows: &[ProcRow]) -> Vec<u32> {
        super::descendants_by(root, rows, &start_time_secs)
    }

    /// End `root` and its whole tree (Windows has no process groups to signal). Never ourselves or
    /// an ancestor of ours, and nothing when no process object has `root`'s pid: after the last handle of
    /// a child is closed its number is anyone's (see [`super::tree_targets`]), so call this while you still
    /// hold the `Child` (a running or exited one), never after it was consumed or dropped.
    pub fn kill_tree(root: u32) {
        for pid in super::tree_targets(root, std::process::id(), &process_rows(), &start_time_secs)
        {
            force_kill(pid);
        }
    }

    /// Creation time of `pid` as Unix seconds.
    pub fn start_time_secs(pid: u32) -> Option<u64> {
        use windows_sys::Win32::System::Threading::GetProcessTimes;
        let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let z = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        // SAFETY: valid handle and out pointers.
        if unsafe { GetProcessTimes(p.raw(), &mut c, &mut e, &mut k, &mut u) } == 0 {
            return None;
        }
        let ticks = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
        // FILETIME counts 100 ns since 1601-01-01; Unix time starts 11644473600 s later.
        (ticks / 10_000_000).checked_sub(11_644_473_600)
    }

    /// CPU time (user + kernel) in milliseconds and working set in bytes of `pid`.
    pub fn usage(pid: u32) -> Option<(u64, u64)> {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetProcessTimes;
        let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let z = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let (mut c, mut e, mut k, mut u) = (z, z, z, z);
        // SAFETY: valid handle and out pointers.
        if unsafe { GetProcessTimes(p.raw(), &mut c, &mut e, &mut k, &mut u) } == 0 {
            return None;
        }
        let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
        let cpu_ms = (ft(k) + ft(u)) / 10_000;
        // SAFETY: zeroed counters with cb set is the documented input.
        let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: valid handle and out struct of size cb.
        let ok = unsafe { GetProcessMemoryInfo(p.raw(), &mut m, m.cb) };
        Some((cpu_ms, if ok != 0 { m.WorkingSetSize as u64 } else { 0 }))
    }
}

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
fn descendants_by(root: u32, rows: &[ProcRow], born: &dyn Fn(u32) -> Option<u64>) -> Vec<u32> {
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
fn is_system_image(image: &str) -> bool {
    let name = image.rsplit(['\\', '/']).next().unwrap_or(image);
    SYSTEM_IMAGES.iter().any(|s| name.eq_ignore_ascii_case(s))
}

/// The pids [`kill_tree`] ends for `root`: `root` and its descendants, and nothing when `root` is not running
/// (its number may belong to a stranger by now) or is `me` or one of `me`'s ancestors (by the table's recorded
/// parents: the test runner, the CI runner) or a system process ([`SYSTEM_IMAGES`]). The process table is never
/// trusted to name a pid that is not ours.
#[cfg(any(windows, test))]
fn tree_targets(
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

#[cfg(windows)]
pub use imp::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, DETACHED, descendants, kill_tree, process_rows,
    start_time_secs, usage,
};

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

    /// #545 again, after the POSIX rename landed: `replacing_a_file_never_leaves_its_name_missing_for_a_reader_that_
    /// opens_it` still failed on a Windows runner, the reader getting "Access is denied". That is the old file in
    /// delete-pending, which only the `MoveFileExW` fallback leaves behind: the POSIX rename had failed for a moment
    /// (something such as the antivirus holding the new file without delete sharing) and the fallback ran at once.
    /// A transient refusal is now retried, a little longer each time and briefly in total; only what will not get
    /// better by waiting goes straight to the fallback.
    #[test]
    fn a_refused_posix_rename_is_retried_briefly_and_only_an_unsupported_one_falls_back_at_once() {
        const ACCESS_DENIED: i32 = 5;
        const SHARING_VIOLATION: i32 = 32;
        for code in [ACCESS_DENIED, SHARING_VIOLATION] {
            let mut waits = Vec::new();
            let mut attempt = 0;
            while let RenameStep::Retry(w) =
                after_posix_rename_error(Some(code), attempt, RetryBudget::Full)
            {
                waits.push(w);
                attempt += 1;
                assert!(attempt < 100, "never stops retrying");
            }
            assert!(
                waits.len() >= 5,
                "{code}: too few retries to outlast a scan: {waits:?}"
            );
            assert!(
                waits.windows(2).all(|w| w[0] <= w[1]),
                "{code}: waits shrink: {waits:?}"
            );
            let total: std::time::Duration = waits.iter().sum();
            assert!(
                total <= std::time::Duration::from_millis(1500),
                "{code}: a write may stall {total:?}"
            );
        }
        // Past the last retry the replace gives up: the old file keeps its name.
        assert_eq!(
            after_posix_rename_error(Some(ACCESS_DENIED), 28, RetryBudget::Full),
            RenameStep::GiveUp
        );
        // Not supported (old Windows, not NTFS: invalid function, not supported, invalid parameter, not implemented),
        // write-protected media, or no OS code at all: the fallback, without waiting. (A readonly target also says
        // "access denied"; `replace_file_via` checks the attribute and skips the retries.)
        for code in [Some(1), Some(50), Some(87), Some(120), Some(19), None] {
            assert_eq!(
                after_posix_rename_error(code, 0, RetryBudget::Full),
                RenameStep::Fallback,
                "{code:?}"
            );
        }
        // Anything else (a lost race, a path that is gone, a full disk) is the caller's to see: the legacy rename would
        // only fail the same way, or replace the name non-atomically.
        for code in [Some(2), Some(3), Some(112), Some(1224)] {
            assert_eq!(
                after_posix_rename_error(code, 0, RetryBudget::Full),
                RenameStep::GiveUp,
                "{code:?}"
            );
        }
    }

    /// The two budgets, counted in attempts and planned waits (no clock): a writer whose loss matters keeps trying for
    /// about 1.2 s; a per-tick snapshot, rewritten by the next tick anyway, gives up after about 63 ms.
    #[test]
    fn the_brief_budget_gives_up_in_a_fraction_of_the_full_one() {
        use std::time::Duration;
        for code in [5, 32] {
            let full: Duration = planned_waits(code, RetryBudget::Full).iter().sum();
            let brief: Duration = planned_waits(code, RetryBudget::Brief).iter().sum();
            assert!(
                full >= Duration::from_millis(1000) && full <= Duration::from_millis(1500),
                "{code}: full {full:?}"
            );
            assert!(
                brief <= Duration::from_millis(160),
                "{code}: brief {brief:?}"
            );
            assert!(
                planned_waits(code, RetryBudget::Brief).len() >= 4,
                "{code}: the brief budget still outlasts a passing refusal"
            );
        }
        assert_eq!(
            after_posix_rename_error(Some(5), 6, RetryBudget::Brief),
            RenameStep::GiveUp
        );
    }

    /// #743 (`status_write_is_atomic_under_concurrent_reads`, Windows, `NotFound` at the reader): the fallback after a
    /// refusal that outlasted the retries was `std::fs::rename`, the legacy replace that can leave the name missing
    /// (or the old file delete-pending) for a reader. Now a refusal that does not end fails the replace instead, and
    /// the old file keeps its name for the whole time, the new file stays beside it and is the caller's to clean up.
    #[test]
    fn a_refusal_that_outlasts_the_retries_fails_the_replace_and_the_name_never_leaves_the_old_file()
     {
        let dir = tempfile::tempdir().unwrap();
        let (to, from) = (
            dir.path().join("status.json"),
            dir.path().join("status.json.tmp"),
        );
        std::fs::write(&to, "old").unwrap();
        std::fs::write(&from, "new").unwrap();
        let missing = watch_name(&to);
        let mut tries = 0;
        let err = replace_file_via(&from, &to, RetryBudget::Full, |_, _| {
            tries += 1;
            Err(io::Error::from_raw_os_error(5)) // ERROR_ACCESS_DENIED, every time
        })
        .unwrap_err();
        let missing = missing.stop();
        assert_eq!(err.raw_os_error(), Some(5));
        assert_eq!(
            tries as usize,
            planned_waits(5, RetryBudget::Full).len() + 1
        );
        assert_eq!(
            missing, 0,
            "the name was missing for a reader {missing} times"
        );
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(&from).unwrap(), "new");
    }

    /// The normal path on Windows, the POSIX-semantics rename, with nothing around it (no retries): a reader that
    /// reads with `read_replaced` never fails while the name is replaced 299 times. The guarantee is the reader's, not
    /// the raw name's: a raw `File::open` in a loop found the name missing in about 7 of 3.6 million opens on Windows
    /// runners (#744 measured 0 in 3684, too few to see it; `ReplaceFileW` got `NotFound` in 5000 of 13839 and a
    /// sharing violation in 954, so it is not used), which is what `read_replaced`'s `NotFound` retry is for.
    #[cfg(windows)]
    #[test]
    fn a_read_replaced_reader_never_fails_while_the_posix_rename_replaces() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("status.json");
        std::fs::write(&to, "0").unwrap();
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let reader = {
            let (to, done) = (to.clone(), done.clone());
            std::thread::spawn(move || {
                let mut reads = 0u32;
                while !done.load(Ordering::Relaxed) {
                    let got = crate::fs::read_to_string_replaced(&to)
                        .unwrap_or_else(|e| panic!("a read failed after {reads} reads: {e}"));
                    assert!(got.parse::<u32>().is_ok(), "{got:?}");
                    reads += 1;
                }
                reads
            })
        };
        for n in 1..300 {
            let from = dir.path().join(format!("status.json.tmp-{n}"));
            std::fs::write(&from, n.to_string()).unwrap();
            imp::posix_rename(&from, &to).unwrap();
        }
        done.store(true, Ordering::Relaxed);
        assert!(reader.join().unwrap() > 0);
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "299");
    }

    /// The fallback itself (the POSIX rename "not supported", forced on every OS), where the legacy `std::fs::rename`
    /// replaces: it makes no promise to a raw open (on Windows the old file can be delete-pending and refuse it), so
    /// what is asserted is the contract of a reader that reads with `read_replaced`: every read is the old file or
    /// the new one, never an error, and the last write wins.
    #[test]
    fn a_read_replaced_reader_never_fails_while_the_fallback_replaces() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("status.json");
        std::fs::write(&to, "0").unwrap();
        let done = std::sync::Arc::new(AtomicBool::new(false));
        let reader = {
            let (to, done) = (to.clone(), done.clone());
            std::thread::spawn(move || {
                let mut reads = 0u32;
                while !done.load(Ordering::Relaxed) {
                    let got = crate::fs::read_to_string_replaced(&to)
                        .unwrap_or_else(|e| panic!("a read failed after {reads} reads: {e}"));
                    assert!(got.parse::<u32>().is_ok(), "{got:?}");
                    reads += 1;
                }
                reads
            })
        };
        for n in 1..300 {
            let from = dir.path().join(format!("status.json.tmp-{n}"));
            std::fs::write(&from, n.to_string()).unwrap();
            // ERROR_NOT_SUPPORTED: the case for which the fallback exists.
            replace_file_via(&from, &to, RetryBudget::Full, |_, _| {
                Err(io::Error::from_raw_os_error(50))
            })
            .unwrap();
        }
        done.store(true, Ordering::Relaxed);
        assert!(reader.join().unwrap() > 0);
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "299");
    }

    /// A thread that opens `path` in a loop, as a reader does, and counts the opens that found no file.
    struct NameWatch {
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        thread: std::thread::JoinHandle<(u32, u32)>,
    }

    fn watch_name(path: &Path) -> NameWatch {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let (path, flag) = (path.to_path_buf(), stop.clone());
        let thread = std::thread::spawn(move || {
            let (mut opens, mut missing) = (0, 0);
            while !flag.load(Ordering::Relaxed) {
                match File::open(&path) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => missing += 1,
                    _ => opens += 1,
                }
            }
            (opens, missing)
        });
        NameWatch { stop, thread }
    }

    impl NameWatch {
        /// How many opens found the name missing; at least one open must have happened.
        fn stop(self) -> u32 {
            self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let (opens, missing) = self.thread.join().unwrap();
            assert!(opens > 0, "the watcher never opened the file");
            missing
        }
    }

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

    #[cfg(unix)]
    #[test]
    fn sigint_and_sigterm_set_a_flag_once_watched_instead_of_ending_the_process() {
        watch_interrupts();
        assert!(!interrupted());
        // SAFETY: raise(3) to ourselves with the handler installed above.
        unsafe { libc::raise(libc::SIGTERM) };
        assert!(interrupted());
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

    #[test]
    fn a_second_lock_on_the_same_file_fails_and_the_contents_stay_readable() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("x.lock");
        std::fs::write(&p, "1234").unwrap();
        let a = File::options().read(true).write(true).open(&p).unwrap();
        let b = File::options().read(true).write(true).open(&p).unwrap();
        assert!(try_lock(&a).unwrap());
        assert!(!try_lock(&b).unwrap());
        // The loser reads the holder's pid (Windows byte-range locks are mandatory).
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "1234");
        drop(a);
        // A sibling test that forks between `open` and `exec` holds the open file description for
        // that instant, so the release is bounded, not instant (the lock is per description).
        let end = std::time::Instant::now() + crate::scaling::HANG;
        while !try_lock(&b).unwrap() {
            assert!(
                std::time::Instant::now() < end,
                "the lock was never released"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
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

    #[test]
    fn program_names_match_exactly_and_windows_accepts_the_exe_suffix() {
        assert!(is_program("atlas", "atlas"));
        assert!(!is_program("atlas-mcp", "atlas"));
        assert!(!is_program("xatlas", "atlas"));
        assert_eq!(is_program("atlas.exe", "atlas"), cfg!(windows));
        assert_eq!(is_program("ATLAS.EXE", "atlas"), cfg!(windows));
    }

    #[test]
    fn file_identity_follows_the_file_across_a_rename_and_tells_files_apart() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.log"), d.path().join("b.log"));
        std::fs::write(&a, "1").unwrap();
        std::fs::write(&b, "2").unwrap();
        let held = File::open(&a).unwrap();
        let id = file_identity(&held).unwrap();
        assert_ne!(Some(id), file_identity(&File::open(&b).unwrap()));
        let moved = d.path().join("a.prev.log");
        std::fs::rename(&a, &moved).unwrap();
        assert_eq!(Some(id), file_identity(&File::open(&moved).unwrap()));
        // A new file at the old name is a different file.
        std::fs::write(&a, "3").unwrap();
        assert_ne!(Some(id), file_identity(&File::open(&a).unwrap()));
    }

    /// The sender's pid comes from the signal's own `siginfo`, per signal: a SIGHUP from this process is
    /// recorded for SIGHUP and says nothing about SIGTERM. (The handler records and chains nothing, so the
    /// signal does not end the test process.)
    #[cfg(unix)]
    #[test]
    fn the_sender_of_a_stop_signal_is_recorded_per_signal() {
        track_stop_senders();
        assert_eq!(stop_sender(StopSignal::Hangup), None, "nothing sent yet");
        // SAFETY: raising a signal at ourselves; the handler installed above only stores an atomic.
        assert_eq!(
            unsafe { libc::kill(std::process::id() as libc::pid_t, libc::SIGHUP) },
            0
        );
        let me = std::process::id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while stop_sender(StopSignal::Hangup).is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(stop_sender(StopSignal::Hangup), Some(me));
        assert_eq!(stop_sender(StopSignal::Terminate), None);
        assert_eq!(StopSignal::Hangup.name(), "SIGHUP");
    }

    #[test]
    fn random_bytes_are_not_all_zero() {
        let mut b = [0u8; 32];
        random_bytes(&mut b).unwrap();
        assert!(b.iter().any(|&x| x != 0));
    }

    #[test]
    fn each_os_signal_maps_to_a_level_and_what_cannot_be_read_is_none() {
        use PressureLevel::{Critical, Ok, Warn};
        assert_eq!(
            [1, 2, 4, 0, 3].map(macos_level),
            [Some(Ok), Some(Warn), Some(Critical), None, None]
        );
        let psi = |some, full| {
            psi_level(&format!(
                "some avg10={some} avg60=0.00 avg300=0.00 total=1\nfull avg10={full} avg60=0.00 avg300=0.00 total=1\n"
            ))
        };
        assert_eq!(psi("0.00", "0.00"), Some(Ok));
        assert_eq!(psi("25.00", "1.00"), Some(Warn));
        assert_eq!(psi("60.00", "20.00"), Some(Critical));
        assert_eq!(psi_level(""), None);
        assert_eq!(commit_level(50, 100), Some(Ok));
        assert_eq!(commit_level(91, 100), Some(Warn));
        assert_eq!(commit_level(96, 100), Some(Critical));
        assert_eq!(commit_level(1, 0), None);
        assert_eq!(
            parse_swap_used("SwapTotal: 4096 kB\nSwapFree: 1024 kB\n"),
            Some(3072 * 1024)
        );
        assert_eq!(parse_swap_used("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn meminfo_gives_available_and_total_and_rejects_what_it_cannot_use() {
        let text = "MemTotal:       16384000 kB\nMemFree:          100000 kB\nMemAvailable:    4096000 kB\nBuffers: 1 kB\n";
        assert_eq!(parse_meminfo(text), Some((4_096_000, 16_384_000)));
        // A name that merely starts with the field name is not the field.
        assert_eq!(parse_meminfo("MemTotalX: 5 kB\nMemAvailable: 1 kB\n"), None);
        // Old kernels have no MemAvailable: unknown, never a made-up figure.
        assert_eq!(parse_meminfo("MemTotal: 8 kB\nMemFree: 1 kB\n"), None);
        assert_eq!(parse_meminfo("MemTotal: 0 kB\nMemAvailable: 0 kB\n"), None);
        assert_eq!(parse_meminfo(""), None);
    }

    #[test]
    fn this_machines_memory_is_readable_and_sane() {
        let total = mem_total_bytes().expect("every supported OS reports its memory");
        assert!(total >= 256 << 20, "{total}");
        let pct = mem_available_pct().expect("every supported OS reports free memory");
        assert!(pct <= 100, "{pct}");
    }
}
