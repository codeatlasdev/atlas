//! The namespace functions: one thread does each, because `setns` and `unshare` change the calling thread only.

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};

/// A new network namespace, held by the descriptor returned (it lives while one is open or a process is in it).
pub fn new_namespace() -> io::Result<OwnedFd> {
    std::thread::scope(|s| {
        s.spawn(|| -> io::Result<OwnedFd> {
            // SAFETY: unshare of this thread's network namespace; no memory is involved.
            if unsafe { libc::unshare(libc::CLONE_NEWNET) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(File::open("/proc/thread-self/ns/net")?.into())
        })
        .join()
        .map_err(|_| io::Error::other("the namespace thread panicked"))?
    })
}

/// Join the network namespace `fd` for the calling thread. What a forked child does before it changes uid.
pub fn join(fd: RawFd) -> io::Result<()> {
    // SAFETY: setns on a descriptor the caller holds; no memory is involved.
    if unsafe { libc::setns(fd, libc::CLONE_NEWNET) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Run `f` on a thread that has joined the namespace `fd`. What `f` opens (a socket, a process it starts) is in it.
pub fn in_namespace<T: Send>(
    fd: &impl AsRawFd,
    f: impl FnOnce() -> io::Result<T> + Send,
) -> io::Result<T> {
    in_namespace_with(fd, None, f)
}

/// [`in_namespace`] on a thread of `stack` bytes of stack (`None`: the default). The size is what a test uses to make the
/// OS refuse the thread, which in production is a crewmate's capped pids.
pub(crate) fn in_namespace_with<T: Send>(
    fd: &impl AsRawFd,
    stack: Option<usize>,
    f: impl FnOnce() -> io::Result<T> + Send,
) -> io::Result<T> {
    let raw = fd.as_raw_fd();
    std::thread::scope(|s| {
        // `Builder`: a thread the OS cannot create (the pids of a crewmate's leaves are capped) is an error, not a panic.
        let mut thread = std::thread::Builder::new().name("netns-lookup".into());
        if let Some(stack) = stack {
            thread = thread.stack_size(stack);
        }
        thread
            .spawn_scoped(s, move || {
                join(raw)?;
                f()
            })?
            .join()
            .map_err(|_| io::Error::other("the namespace thread panicked"))?
    })
}

/// The namespace of this process's main thread: where `ip link add ... netns <pid>` puts the host end.
pub fn same_namespace(a: RawFd, b: RawFd) -> bool {
    // SAFETY: two valid descriptors; `fstat` fills a local struct.
    unsafe {
        let (mut x, mut y): (libc::stat, libc::stat) = (std::mem::zeroed(), std::mem::zeroed());
        libc::fstat(a, &mut x) == 0
            && libc::fstat(b, &mut y) == 0
            && x.st_ino == y.st_ino
            && x.st_dev == y.st_dev
    }
}
