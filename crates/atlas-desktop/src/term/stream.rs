//! The reader of a terminal: hostd's raw stream of its pty into the `Vt`, opened again whenever it stops while the
//! program runs.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use atlas_term::Replay;
use tokio::io::AsyncReadExt;

use super::shared::Shared;

/// Feed `pty`'s raw stream into the terminal until the terminal is closed. A program that has left, or a hostd that
/// cannot be asked, leaves the last screen, until the terminal has a new program (`super::returned`).
///
/// A stream that ends while the program runs is opened again, with the replay: hostd cuts a view that takes nothing
/// for 2 s (so the program never waits behind it), and nothing asked again, so the screen stayed as it was while the
/// program worked and took keys (#1573). `super::reattach_all` resumes after a hostd restart.
pub(super) fn spawn_reader(
    sh: Arc<Shared>,
    dir: std::path::PathBuf,
    pty: String,
    mut raw: atlas_host::client::RawPty,
) -> tauri::async_runtime::JoinHandle<()> {
    tauri::async_runtime::spawn(async move {
        sh.ended.store(false, Ordering::Relaxed);
        let mut wait = REATTACH_MIN;
        loop {
            // The program had already left when this stream was opened: it holds all there is.
            let last = !raw.info["exited"].is_null();
            let since = Instant::now();
            feed(&sh, raw).await;
            if last {
                match returned(&sh, &dir, &pty).await {
                    Some(next) => raw = next,
                    None => return,
                }
                continue;
            }
            // A stream that keeps ending at once is not asked for in a loop.
            wait = if since.elapsed() > REATTACH_MAX {
                REATTACH_MIN
            } else {
                (wait * 2).min(REATTACH_MAX)
            };
            tokio::time::sleep(wait).await;
            match atlas_host::client::attach_raw(&dir, &pty, true).await {
                Ok(next) => {
                    sh.tell("cut");
                    raw = next;
                }
                // Closed by the person, or hostd is gone.
                Err(_) => match returned(&sh, &dir, &pty).await {
                    Some(next) => raw = next,
                    None => return,
                },
            }
        }
    })
}

/// The last screen stays until hostd says the terminal runs again; then its new stream.
async fn returned(
    sh: &Shared,
    dir: &std::path::Path,
    pty: &str,
) -> Option<atlas_host::client::RawPty> {
    sh.ended.store(true, Ordering::Relaxed);
    sh.pumped.returned.notified().await;
    let raw = atlas_host::client::attach_raw(dir, pty, true).await.ok()?;
    sh.ended.store(false, Ordering::Relaxed);
    Some(raw)
}

/// The shortest and longest wait before a stream that ended is opened again.
const REATTACH_MIN: Duration = Duration::from_millis(50);
const REATTACH_MAX: Duration = Duration::from_secs(5);

/// One stream into the `Vt`, until EOF. A synchronized update (mode 2026) that never ends is flushed at its
/// deadline, also while output keeps arriving.
async fn feed(sh: &Shared, raw: atlas_host::client::RawPty) {
    // Bind the whole `RawPty`: precise capture would move only `reader` and drop
    // the write half here, which hostd reads as a hang-up.
    let mut raw = raw;
    let mut buf = vec![0u8; 64 * 1024];
    // An older hostd does not say what was seen: everything is answered, as it was.
    let bytes = |key: &str| raw.info[key].as_u64().map(|n| n as usize);
    let mut replay = Replay::new(bytes("replay"), bytes("seen").unwrap_or(0));
    loop {
        let deadline = sh.vt.sync_deadline();
        if deadline.is_some_and(|d| d <= Instant::now()) {
            sh.vt.flush_sync();
            sh.redraw();
            continue;
        }
        let read = raw.reader.read(&mut buf);
        let read = async {
            match deadline {
                Some(d) => tokio::time::timeout_at(d.into(), read).await.ok(),
                None => Some(read.await),
            }
        };
        let read = tokio::select! {
            read = read => read,
            // Open, and nothing came while the program printed (`Shared::activity`): open another.
            () = sh.pumped.restart.notified() => return,
        };
        let Some(read) = read else { continue };
        let Ok(n @ 1..) = read else { return };
        if sh.pumped.heard() {
            sh.tell("");
        }
        if replay.feed(&sh.vt, &buf[..n]) {
            sh.redraw();
        }
    }
}

#[cfg(all(test, unix))]
#[path = "stream_tests.rs"]
mod tests;
