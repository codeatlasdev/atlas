//! What a test suite needs of the OS to fail when a test leaves a process behind (`atlas-host`'s `testbed`).

use std::fs::File;
use std::os::fd::IntoRawFd;

/// Give `file` to every process this one starts from now on, for good: it is never closed here.
pub fn give_to_children(file: File) {
    let fd = file.into_raw_fd();
    // SAFETY: an fd this process owns and keeps; clearing close-on-exec lets children keep it.
    unsafe { libc::fcntl(fd, libc::F_SETFD, 0) };
}

/// Run `f` when the process exits.
pub fn at_exit(f: extern "C" fn()) {
    // SAFETY: a plain function that lives as long as the process.
    unsafe { libc::atexit(f) };
}

/// SIGKILL the one process `pid`.
pub fn kill_one(pid: u32) {
    let Ok(pid) = libc::pid_t::try_from(pid) else {
        return;
    };
    if pid > 0 {
        // SAFETY: a signal to one positive pid.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

/// End the process at once with `code`, running nothing of it: also from within an [`at_exit`] function, or when the
/// process is stuck.
pub fn exit_now(code: i32) -> ! {
    // SAFETY: no preconditions.
    unsafe { libc::_exit(code) }
}
