use super::*;
use std::os::unix::io::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;

/// The home the user database gives this account, whatever `$HOME` says.
pub fn account_home() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: an all-zero `passwd` is a valid value for `getpwuid_r` to fill.
    let mut pw: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buf = vec![0 as libc::c_char; 4096];
    let mut out: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: buffers live for the call; `out` points into `pw` on success.
    let rc = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            &mut pw,
            buf.as_mut_ptr(),
            buf.len(),
            &mut out,
        )
    };
    if rc != 0 || out.is_null() || pw.pw_dir.is_null() {
        return None;
    }
    // SAFETY: `pw_dir` is a NUL-terminated string inside `buf`.
    let dir = unsafe { std::ffi::CStr::from_ptr(pw.pw_dir) };
    Some(std::ffi::OsStr::from_bytes(dir.to_bytes()).into())
}

/// The resource and jetsam coalitions of `pid` (macOS): the group a force quit of an app ends. Two processes of one
/// app share them; a launchd job has its own.
#[cfg(target_os = "macos")]
pub fn coalitions(pid: u32) -> Option<[u64; 2]> {
    const PROC_PIDCOALITIONINFO: libc::c_int = 20;
    // `struct proc_pidcoalitioninfo`: two ids and three reserved words.
    let mut info = [0u64; 5];
    let size = std::mem::size_of_val(&info) as libc::c_int;
    // SAFETY: the buffer is `size` bytes and lives for the call.
    let n = unsafe {
        libc::proc_pidinfo(
            libc::c_int::try_from(pid).ok()?,
            PROC_PIDCOALITIONINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        )
    };
    (n == size).then_some([info[0], info[1]])
}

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

pub fn outlives_parent() -> bool {
    let ignored = |signal| {
        let mut now = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
        // SAFETY: no new action is given; `now` is filled with the current one.
        let rc = unsafe { libc::sigaction(signal, std::ptr::null(), now.as_mut_ptr()) };
        // SAFETY: rc 0 means it was filled.
        rc == 0 && unsafe { now.assume_init() }.sa_sigaction == libc::SIG_IGN
    };
    // SAFETY: plain queries about this process.
    let (leads, at_terminal) = unsafe { (libc::getsid(0) == libc::getpid(), libc::isatty(0) == 1) };
    ignored(libc::SIGHUP) || ignored(libc::SIGINT) || leads || at_terminal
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

/// The process the system holds responsible for `pid` (macOS): the app behind a web view or an XPC service, whose
/// parent is launchd. `None` where the system does not say.
#[cfg(target_os = "macos")]
pub fn responsible_pid(pid: u32) -> Option<u32> {
    type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;
    static F: std::sync::OnceLock<Option<Responsible>> = std::sync::OnceLock::new();
    let f = F.get_or_init(|| {
        // Private but long-standing in libSystem: looked up so a system without it just answers None.
        let name = c"responsibility_get_pid_responsible_for_pid";
        // SAFETY: `name` is NUL-terminated; RTLD_DEFAULT searches the images already loaded.
        let at = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
        // SAFETY: a non-null answer is that function, of this signature.
        (!at.is_null())
            .then(|| unsafe { std::mem::transmute::<*mut libc::c_void, Responsible>(at) })
    });
    // SAFETY: takes a pid by value and only reads the kernel's records.
    let app = unsafe { (*f)?(libc::pid_t::try_from(pid).ok()?) };
    u32::try_from(app).ok().filter(|&app| app > 1)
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

/// macOS: the id of this boot (`kern.bootsessionuuid`), empty when it cannot be read.
#[cfg(target_os = "macos")]
pub fn boot_session_uuid() -> String {
    let mut buf = [0u8; 64];
    let mut len = buf.len();
    // SAFETY: `buf` is `len` writable bytes; the name is NUL-terminated; no new value is set.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.bootsessionuuid".as_ptr(),
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    let text = if rc == 0 {
        &buf[..len.min(buf.len())]
    } else {
        &[]
    };
    String::from_utf8_lossy(text)
        .trim_end_matches('\0')
        .to_string()
}

// Each reader takes its source, so a test can hand it one that cannot be read.

#[cfg(target_os = "macos")]
const PCT: &std::ffi::CStr = c"kern.memorystatus_level";
#[cfg(target_os = "macos")]
const LEVEL: &std::ffi::CStr = c"kern.memorystatus_vm_pressure_level";
#[cfg(target_os = "macos")]
const SWAP: &std::ffi::CStr = c"vm.swapusage";
#[cfg(not(target_os = "macos"))]
const PCT: &str = "/proc/meminfo";
#[cfg(not(target_os = "macos"))]
const LEVEL: &str = "/proc/pressure/memory";
#[cfg(not(target_os = "macos"))]
const SWAP: &str = "/proc/meminfo";

#[cfg(target_os = "macos")]
fn pct_at(name: &std::ffi::CStr) -> Option<u8> {
    sysctl_int::<u32>(name).map(|p| p.min(100) as u8)
}

#[cfg(not(target_os = "macos"))]
fn pct_at(path: &str) -> Option<u8> {
    let (avail, total) = parse_meminfo(&std::fs::read_to_string(path).ok()?)?;
    Some((avail.saturating_mul(100) / total).min(100) as u8)
}

#[cfg(target_os = "macos")]
fn level_at(name: &std::ffi::CStr) -> Option<super::PressureLevel> {
    super::macos_level(sysctl_int::<u32>(name)?)
}

#[cfg(not(target_os = "macos"))]
fn level_at(path: &str) -> Option<super::PressureLevel> {
    super::psi_level(&std::fs::read_to_string(path).ok()?)
}

#[cfg(target_os = "macos")]
fn swap_at(name: &std::ffi::CStr) -> Option<u64> {
    let mut v = std::mem::MaybeUninit::<libc::xsw_usage>::zeroed();
    let mut len = std::mem::size_of::<libc::xsw_usage>();
    // SAFETY: `v` is `len` writable bytes; the name is NUL-terminated; no new value is set.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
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
fn swap_at(path: &str) -> Option<u64> {
    super::parse_swap_used(&std::fs::read_to_string(path).ok()?)
}

pub fn mem_available_pct() -> Option<u8> {
    pct_at(PCT)
}

pub fn mem_level() -> Option<super::PressureLevel> {
    level_at(LEVEL)
}

pub fn swap_used_bytes() -> Option<u64> {
    swap_at(SWAP)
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
        let n =
            unsafe { libc::proc_pidpath(pid as i32, buf.as_mut_ptr().cast(), buf.len() as u32) };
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

/// A write to a closed pipe is an error, not the end of this process.
pub fn ignore_broken_pipe() {
    // SAFETY: ignoring a signal has no preconditions.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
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

/// What the system calls signal `signal` (`Hangup: 1`).
pub fn signal_name(signal: i32) -> String {
    // SAFETY: `strsignal` takes any number and returns a C string, or null.
    let name = unsafe { libc::strsignal(signal) };
    if name.is_null() {
        return format!("signal {signal}");
    }
    // SAFETY: a non-null result of `strsignal` is NUL-terminated and copied at once.
    unsafe { std::ffi::CStr::from_ptr(name) }
        .to_string_lossy()
        .into_owned()
}

/// Send `SIGINT` to the foreground group of the terminal whose master is `fd`, when that terminal turns its interrupt
/// key into a signal. `false`: it takes the key as data, or nothing could be sent.
pub fn interrupt_terminal(fd: std::os::fd::RawFd) -> bool {
    // SAFETY: `termios` is a plain struct the call fills, and `TIOCSIG` takes the signal by value and sends it to the
    // terminal's own foreground group; a bad `fd` makes either call fail.
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        libc::tcgetattr(fd, &mut t) == 0
            && t.c_lflag & libc::ISIG != 0
            && libc::ioctl(fd, libc::TIOCSIG as _, libc::SIGINT) == 0
    }
}

#[cfg(test)]
mod unreadable {
    use super::*;

    #[test]
    fn a_memory_signal_this_system_cannot_read_is_null_in_the_status_json() {
        #[cfg(target_os = "macos")]
        let gone = c"kern.atlas_no_such_signal";
        #[cfg(not(target_os = "macos"))]
        let gone = "/proc/atlas-no-such-signal";
        crate::sys::assert_null_in_status(pct_at(gone), level_at(gone), swap_at(gone));
    }
}
