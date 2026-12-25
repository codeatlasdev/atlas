//! Stop signals: watching for them and remembering who sent them.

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

/// Unix: empty `file` (which must stay open) when SIGTERM, SIGINT or SIGHUP ends the process, then end as the signal
/// would. A disposition someone else set for a signal is left alone.
#[cfg(unix)]
pub fn truncate_on_stop_signal(file: &std::fs::File) {
    use std::os::fd::AsRawFd;
    use std::sync::atomic::{AtomicI32, Ordering};
    static FD: AtomicI32 = AtomicI32::new(-1);
    extern "C" fn on_signal(signal: libc::c_int) {
        // SAFETY: `ftruncate`, `signal` and `raise` are async-signal-safe.
        unsafe {
            libc::ftruncate(FD.load(Ordering::Relaxed), 0);
            libc::signal(signal, libc::SIG_DFL);
            libc::raise(signal);
        }
    }
    FD.store(file.as_raw_fd(), Ordering::Relaxed);
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler is async-signal-safe; a disposition someone else set is put back.
        unsafe {
            let before = libc::signal(signal, on_signal as *const () as libc::sighandler_t);
            if before != libc::SIG_DFL {
                libc::signal(signal, before);
            }
        }
    }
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn sigint_and_sigterm_set_a_flag_once_watched_instead_of_ending_the_process() {
        watch_interrupts();
        assert!(!interrupted());
        // SAFETY: raise(3) to ourselves with the handler installed above.
        unsafe { libc::raise(libc::SIGTERM) };
        assert!(interrupted());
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
}
