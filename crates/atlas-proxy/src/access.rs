//! The request log (#877): one line per request the proxy forwards, in the checkout's `.logs/proxy-<service>.log`
//! (`atlas_core::proxy::access_log`), so an agent reads traffic next to the service's output with `atlas_logs`. The
//! path is logged without its query string: a query often carries a token.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// How often an open upgraded connection (an HMR WebSocket) refreshes the log's time: it is one request that stays
/// open, and the runner's `idle_stop` reads the log's mtime as the last request.
pub(crate) const KEEPALIVE: Duration = Duration::from_secs(1);

/// A log past this size moves to `proxy-<service>.prev.log` (replacing the previous one) before the next line.
pub(crate) const ROTATE_BYTES: u64 = 2 * 1024 * 1024;

/// Append `HH:MM:SS [proxy] METHOD path status Nms`. Best effort: a log that cannot be written never fails a request.
pub(crate) fn record(
    root: &Path,
    service: &str,
    method: &str,
    path: &str,
    status: u16,
    took: Duration,
) {
    let file = atlas_core::proxy::access_log(root, service);
    let Some(dir) = file.parent() else { return };
    if !dir.is_dir() {
        // No `.logs/`: the run is gone or never wrote one; the proxy does not create a checkout's folders.
        return;
    }
    if std::fs::metadata(&file).is_ok_and(|m| m.len() >= ROTATE_BYTES) {
        let _ = std::fs::rename(&file, file.with_extension("prev.log"));
    }
    let line = format!(
        "{} [proxy] {method} {path} {status} {}ms\n",
        atlas_core::time::local_hms(SystemTime::now()),
        took.as_millis()
    );
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
    {
        // One write per line: lines of concurrent requests never interleave.
        let _ = f.write_all(line.as_bytes());
    }
}

/// Set the log's modification time to now, adding no line. Only an existing log: the proxy creates nothing.
pub(crate) fn touch(root: &Path, service: &str) {
    if let Ok(f) = std::fs::OpenOptions::new()
        .append(true)
        .open(atlas_core::proxy::access_log(root, service))
    {
        let _ = f.set_modified(SystemTime::now());
    }
}
