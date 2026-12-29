//! A service that turned `failed` is told once, with its last error line. The caller reads which services are failed
//! (the status file is the runner's); here: which of them are news.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// The end of a service's log that is searched.
const LOG_BYTES: u64 = 16 * 1024;
const LINE_CHARS: usize = 300;

/// Without terminal colors.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            chars.by_ref().find(char::is_ascii_alphabetic);
        } else {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// The last line that says what broke, else the last line of the log.
fn last_error(log: &Path) -> Option<String> {
    let mut file = std::fs::File::open(log).ok()?;
    let from = file.metadata().ok()?.len().saturating_sub(LOG_BYTES);
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let lines: Vec<String> = String::from_utf8_lossy(&bytes)
        .lines()
        .map(plain)
        .filter(|l| !l.is_empty())
        .collect();
    let says = |l: &&String| {
        let l = l.to_ascii_lowercase();
        ["error", "panic", "fatal", "exception"]
            .iter()
            .any(|w| l.contains(w))
    };
    let line = lines.iter().rev().find(says).or_else(|| lines.last())?;
    Some(line.chars().take(LINE_CHARS).collect())
}

/// The lines to add to the session's context: one per service of `failed` it has not heard about since that service was
/// last well. `logs` is the project's log folder; what was told is kept there.
pub fn service_notice(logs: &Path, session: &str, failed: &[&str]) -> Option<String> {
    let path = logs.join(format!(".agent-notices-{}", super::file_name(session)));
    let told: Vec<String> = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let now: Vec<String> = failed.iter().map(ToString::to_string).collect();
    if now == told {
        return None;
    }
    // Not recorded, it would be said after every tool call.
    atlas_core::fs::write_atomic(
        &path,
        &serde_json::to_vec(&now).ok()?,
        atlas_core::fs::Mode::Default,
    )
    .ok()?;
    let lines: Vec<String> = now
        .iter()
        .filter(|name| !told.contains(name))
        .map(|name| {
            let why = last_error(&logs.join(format!("{name}.log")))
                .map_or_else(String::new, |l| format!(" Last error: {l}"));
            format!(
                "atlas dev: service '{name}' failed.{why} Read more: atlas_logs(service=\"{name}\")"
            )
        })
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}
