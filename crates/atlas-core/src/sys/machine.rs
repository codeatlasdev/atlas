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

/// Installed physical memory in bytes, `None` when unreadable.
pub fn mem_total_bytes() -> Option<u64> {
    imp::mem_total_bytes()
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
