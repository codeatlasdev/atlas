//! What is read back from a check's log: its last lines, and the slowest tests of nextest and bun.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use serde::Serialize;

const TAIL_LINES: usize = 40;
/// Enough for 40 long lines without reading a log of hundreds of MiB.
const TAIL_BYTES: u64 = 64 * 1024;

pub(super) fn tail(log: &Path) -> Option<String> {
    let mut f = std::fs::File::open(log).ok()?;
    let from = f.metadata().ok()?.len().saturating_sub(TAIL_BYTES);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.lines().collect();
    (!lines.is_empty()).then(|| lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n"))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Slow {
    pub name: String,
    pub seconds: f64,
}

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
    out
}

/// `PASS [   0.012s] (1/3) crate test`
fn nextest(line: &str) -> Option<Slow> {
    let (status, rest) = line.split_once('[')?;
    if !matches!(status.trim(), "PASS" | "FAIL" | "TIMEOUT" | "LEAK") {
        return None;
    }
    let (time, name) = rest.split_once("s]")?;
    let mut name = name.trim();
    if name.starts_with('(') {
        name = name.split_once(')')?.1.trim();
    }
    Some(Slow {
        name: name.to_string(),
        seconds: time.trim().parse().ok()?,
    })
}

/// `(pass) name [12.34ms]`, or `✓` and `✗` in place of the word.
fn bun(line: &str) -> Option<Slow> {
    let rest = ["(pass) ", "(fail) ", "✓ ", "✗ "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))?;
    let (name, time) = rest.strip_suffix(']')?.rsplit_once(" [")?;
    let seconds = match time.strip_suffix("ms") {
        Some(ms) => ms.parse::<f64>().ok()? / 1000.0,
        None => time.strip_suffix('s')?.parse().ok()?,
    };
    Some(Slow {
        name: name.to_string(),
        seconds,
    })
}

/// The five slowest tests the log names; empty for any other output.
pub(super) fn slowest(log: &Path) -> Vec<Slow> {
    let Ok(bytes) = std::fs::read(log) else {
        return Vec::new();
    };
    let mut tests: Vec<Slow> = String::from_utf8_lossy(&bytes)
        .lines()
        .filter_map(|line| {
            let line = plain(line);
            let line = line.trim();
            nextest(line).or_else(|| bun(line))
        })
        .collect();
    tests.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    tests.truncate(5);
    tests
}
