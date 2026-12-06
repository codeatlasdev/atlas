//! What the run knows about a route's service (#877), read from the checkout it belongs to: its row in
//! `<root>/.logs/.tui-status.json` (state, exit code) and the end of `<root>/.logs/<service>.log`. The proxy uses it
//! to hold a request while the service starts and to say why a request failed, instead of a bare 502.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// How much of the end of a log is read for its last lines.
const TAIL_BYTES: u64 = 32 * 1024;

/// The service's state and last exit code from the run's status file; `None` when there is no readable row.
pub(crate) fn state(root: &Path, service: &str) -> Option<(String, Option<i64>)> {
    let bytes = atlas_core::fs::read_replaced(&root.join(".logs/.tui-status.json")).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let row = v["services"].get(service)?;
    let state = if row["deselected"].as_bool() == Some(true) {
        "off".to_string()
    } else {
        row["state"].as_str()?.to_string()
    };
    Some((state, row["exit_code"].as_i64()))
}

/// The last `n` lines of the service's log (`HH:MM:SS [stdout|stderr] text`), oldest first. Only the end of the
/// file is read, so a large log costs nothing.
pub(crate) fn last_lines(root: &Path, service: &str, n: usize) -> Vec<String> {
    let Ok(mut f) = std::fs::File::open(root.join(".logs").join(format!("{service}.log"))) else {
        return Vec::new();
    };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let from = len.saturating_sub(TAIL_BYTES);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if f.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    // A read that starts mid-file cuts its first line: drop it.
    let mut lines: Vec<&str> = text
        .lines()
        .skip(usize::from(from > 0))
        .filter(|l| !l.trim().is_empty())
        .collect();
    let keep = lines.len().saturating_sub(n);
    lines.drain(..keep);
    lines.into_iter().map(str::to_string).collect()
}

/// What an agent should do next for a service in `state` that did not answer.
pub(crate) fn next_step(service: &str, state: Option<&str>) -> String {
    match state {
        Some("failed") | Some("unhealthy") => format!(
            "it crashed: read atlas_logs service={service} level=error, fix it, then atlas_restart_service {service}"
        ),
        Some("stopped") | Some("disabled") | Some("off") => {
            format!("it is not running: atlas_start_service {service}")
        }
        Some("starting") => format!("it is still starting: atlas_wait_ready service={service}"),
        _ => format!("atlas_logs service={service} level=error, or atlas dev --status"),
    }
}
