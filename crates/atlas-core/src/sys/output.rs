//! This process's stdout and stderr, moved onto a pipe and back: how a daemon reads its own log before it reaches
//! the file (`atlas_host::care::log`), so that what C libraries and forked children print is seen too.

use std::fs::File;
use std::io::{self, PipeWriter};
use std::mem::ManuallyDrop;

/// Where stdout and stderr went before [`redirect`].
pub struct Output(imp::Saved);

/// The identity of the file stderr writes to ([`crate::sys::file_identity`]); `None` when it is no file.
pub fn stderr_identity() -> Option<(u64, u64)> {
    let f: ManuallyDrop<File> = imp::stderr();
    f.metadata().ok().filter(|m| m.is_file())?;
    crate::sys::file_identity(&f)
}

/// Send stdout and stderr to `to`.
pub fn redirect(to: &PipeWriter) -> io::Result<Output> {
    imp::redirect(to).map(Output)
}

impl Output {
    /// Send them back where they went, closing this process's ends of the pipe.
    pub fn restore(self) {
        imp::restore(self.0);
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    pub type Saved = [OwnedFd; 2];

    pub fn stderr() -> ManuallyDrop<File> {
        // SAFETY: fd 2 is this process's stderr for its whole life and `ManuallyDrop` never closes it.
        ManuallyDrop::new(unsafe { File::from_raw_fd(2) })
    }

    fn keep(fd: i32) -> io::Result<OwnedFd> {
        // SAFETY: F_DUPFD_CLOEXEC on an fd number; the new fd (>= 3) is owned by nobody else.
        let new = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) };
        if new < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `new` was just opened above.
        Ok(unsafe { OwnedFd::from_raw_fd(new) })
    }

    fn point(at: i32, to: i32) -> io::Result<()> {
        // SAFETY: both are open descriptors; dup2 replaces `at` atomically.
        if unsafe { libc::dup2(to, at) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    pub fn redirect(to: &PipeWriter) -> io::Result<Saved> {
        let saved = [keep(1)?, keep(2)?];
        point(1, to.as_raw_fd())?;
        point(2, to.as_raw_fd())?;
        Ok(saved)
    }

    pub fn restore([out, err]: Saved) {
        let _ = point(1, out.as_raw_fd());
        let _ = point(2, err.as_raw_fd());
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::io::{FromRawHandle, IntoRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle,
    };

    pub struct Saved {
        out: HANDLE,
        err: HANDLE,
        mine: [HANDLE; 2],
    }

    // SAFETY: handles of the process, not of a thread: any thread may use or close them.
    unsafe impl Send for Saved {}

    fn get(which: u32) -> HANDLE {
        // SAFETY: no preconditions.
        unsafe { GetStdHandle(which) }
    }

    pub fn stderr() -> ManuallyDrop<File> {
        // SAFETY: the process's own stderr handle, never closed by `ManuallyDrop`; a null one only fails to stat.
        ManuallyDrop::new(unsafe { File::from_raw_handle(get(STD_ERROR_HANDLE)) })
    }

    pub fn redirect(to: &PipeWriter) -> io::Result<Saved> {
        let mine =
            [to.try_clone()?, to.try_clone()?].map(|w| OwnedHandle::from(w).into_raw_handle());
        let saved = Saved {
            out: get(STD_OUTPUT_HANDLE),
            err: get(STD_ERROR_HANDLE),
            mine,
        };
        // SAFETY: the handles are open and stay open until `restore`.
        let ok = unsafe {
            SetStdHandle(STD_OUTPUT_HANDLE, mine[0]) != 0
                && SetStdHandle(STD_ERROR_HANDLE, mine[1]) != 0
        };
        if !ok {
            let e = io::Error::last_os_error();
            restore(saved);
            return Err(e);
        }
        Ok(saved)
    }

    pub fn restore(s: Saved) {
        // SAFETY: the saved handles are the process's originals; `mine` are ours and unused once replaced.
        unsafe {
            SetStdHandle(STD_OUTPUT_HANDLE, s.out);
            SetStdHandle(STD_ERROR_HANDLE, s.err);
            for h in s.mine {
                CloseHandle(h);
            }
        }
    }
}
