//! The OS asking this process to stop, as one type on every platform: `SIGTERM` and `SIGHUP`
//! on Unix; on Windows a shutdown or logoff, and the console window closing.

use std::io;

#[cfg(unix)]
pub(crate) struct Signal(tokio::signal::unix::Signal);

#[cfg(unix)]
impl Signal {
    pub(crate) async fn recv(&mut self) -> Option<()> {
        self.0.recv().await
    }
}

/// `SIGTERM` (`atlas down` falls back to it, so do service managers).
#[cfg(unix)]
pub(crate) fn terminate() -> io::Result<Signal> {
    use tokio::signal::unix::{SignalKind, signal};
    // Before tokio's registration, which chains it: the sender of the signal for `last_exit`.
    atlas_core::sys::track_stop_senders();
    signal(SignalKind::terminate()).map(Signal)
}

/// `SIGHUP`: the terminal window was closed.
#[cfg(unix)]
pub(crate) fn hangup() -> io::Result<Signal> {
    use tokio::signal::unix::{SignalKind, signal};
    atlas_core::sys::track_stop_senders();
    signal(SignalKind::hangup()).map(Signal)
}

#[cfg(windows)]
pub(crate) enum Signal {
    Shutdown(tokio::signal::windows::CtrlShutdown),
    Close(tokio::signal::windows::CtrlClose),
    /// No console to listen on: never fires.
    Never,
}

#[cfg(windows)]
impl Signal {
    pub(crate) async fn recv(&mut self) -> Option<()> {
        match self {
            Signal::Shutdown(s) => s.recv().await,
            Signal::Close(s) => s.recv().await,
            Signal::Never => std::future::pending().await,
        }
    }
}

/// Windows shuts down or logs off.
#[cfg(windows)]
pub(crate) fn terminate() -> io::Result<Signal> {
    Ok(tokio::signal::windows::ctrl_shutdown().map_or(Signal::Never, Signal::Shutdown))
}

/// The console window was closed (the `SIGHUP` of Windows; the process then has ~5 s).
#[cfg(windows)]
pub(crate) fn hangup() -> io::Result<Signal> {
    Ok(tokio::signal::windows::ctrl_close().map_or(Signal::Never, Signal::Close))
}

/// Why this process is stopping because of `sig`, one line for the status file's `last_exit`:
/// `signal SIGTERM from pid 4182` (`signal SIGTERM` when the sender is unknown). Machine text, never translated.
#[cfg(unix)]
pub(crate) fn cause(sig: atlas_core::sys::StopSignal) -> String {
    match atlas_core::sys::stop_sender(sig) {
        Some(pid) => format!("signal {} from pid {pid}", sig.name()),
        None => format!("signal {}", sig.name()),
    }
}

/// The Windows events that stop a process: a shutdown or logoff, the console window closing, a console interrupt.
#[cfg(windows)]
pub(crate) fn cause(sig: atlas_core::sys::StopSignal) -> String {
    use atlas_core::sys::StopSignal;
    match sig {
        StopSignal::Terminate => "windows shutdown or logoff",
        StopSignal::Hangup => "console window closed",
        StopSignal::Interrupt => "console interrupt (CTRL_C_EVENT)",
    }
    .to_string()
}

/// What the TUI's signal task heard, for the TUI's own exit path to record (the task only sends `Quit`).
static HEARD: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(crate) fn note_heard(cause: String) {
    if let Ok(mut h) = HEARD.lock() {
        *h = Some(cause);
    }
}

pub(crate) fn take_heard() -> Option<String> {
    HEARD.lock().ok().and_then(|mut h| h.take())
}
