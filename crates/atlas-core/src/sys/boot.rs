//! Which boot of the computer this is, and giving freed memory back.

/// An id of this boot: macOS and Linux have one; on Windows the boot time in seconds since the epoch. Empty when it
/// cannot be read.
pub fn boot_id() -> String {
    #[cfg(target_os = "macos")]
    {
        crate::sys::boot_session_uuid()
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }
    #[cfg(windows)]
    {
        // SAFETY: no arguments, no preconditions.
        let up = unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() } / 1000;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        now.saturating_sub(up).to_string()
    }
}

/// Whether two [`boot_id`]s are the same boot.
pub fn same_boot(a: &str, b: &str) -> bool {
    // Windows derives the boot time from the uptime, which drifts by a little with the clock.
    match (cfg!(windows), a.parse::<u64>(), b.parse::<u64>()) {
        (true, Ok(a), Ok(b)) => a.abs_diff(b) <= 60,
        _ => a == b,
    }
}

/// Ask the allocator to give free pages back to the OS. Nothing where it has no such call.
pub fn release_memory() {
    #[cfg(target_os = "macos")]
    {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut libc::c_void, goal: usize) -> usize;
        }
        // SAFETY: a null zone means every zone, a zero goal means as much as possible.
        unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: no preconditions.
    unsafe {
        libc::malloc_trim(0);
    }
}
