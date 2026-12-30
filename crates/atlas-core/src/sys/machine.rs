//! What this machine and account are: user, host name, load, memory, randomness.

use super::*;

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

/// Fill `buf` from the OS CSPRNG.
pub fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    imp::random_bytes(buf)
}

/// `bytes` random bytes as lowercase hex: tokens and ids.
pub fn random_hex(bytes: usize) -> io::Result<String> {
    let mut buf = vec![0u8; bytes];
    random_bytes(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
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

/// Installed physical memory in bytes, `None` when unreadable.
pub fn mem_total_bytes() -> Option<u64> {
    imp::mem_total_bytes()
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

/// Percent of the disk holding `path` that is free for this user (0-100), `None` when unreadable.
pub fn disk_free_pct(path: &std::path::Path) -> Option<u8> {
    let (free, all) = disk_space(path)?;
    Some((free.saturating_mul(100).checked_div(all)?).min(100) as u8)
}

/// Put this thread's disk reads behind those of what the person is doing. Windows has only a mode that all but stops a
/// background thread while anything else reads, so there it stays as it is.
pub fn lower_disk_priority() {
    #[cfg(target_os = "macos")]
    {
        // <sys/resource.h>: IOPOL_TYPE_DISK, IOPOL_SCOPE_THREAD, IOPOL_UTILITY.
        unsafe extern "C" {
            fn setiopolicy_np(iotype: i32, scope: i32, policy: i32) -> i32;
        }
        // SAFETY: plain integers; a refusal leaves the priority as it was.
        unsafe { setiopolicy_np(0, 1, 4) };
    }
    #[cfg(target_os = "linux")]
    {
        // ioprio_set(IOPRIO_WHO_PROCESS, this thread, best effort at its lowest).
        // SAFETY: plain integers; a refusal leaves the priority as it was.
        unsafe { libc::syscall(libc::SYS_ioprio_set, 1, 0, (2 << 13) | 7) };
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
    fn random_bytes_are_not_all_zero() {
        let mut b = [0u8; 32];
        random_bytes(&mut b).unwrap();
        assert!(b.iter().any(|&x| x != 0));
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
