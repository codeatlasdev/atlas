//! The writer's side of the hash chain (R14, #711): where a log's chain stands on disk, and the marker line a hostd
//! writes when it finds lines it did not chain. The pure rules (what a line is, how a log verifies) are
//! `atlas_core::audit_chain`.

use std::path::Path;

use atlas_core::audit_chain::{self as ac, ZERO};
use serde_json::{Value, json};

use super::files_newest_first;
use crate::crew::store::jsonl;

/// Where a log's chain stands: the last numbered line and its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cursor {
    pub seq: u64,
    pub hash: String,
    /// The file's length after the last write this process made (a length that is not this means another writer, or a
    /// cut, touched the log).
    pub len: u64,
}

/// What the files of a log say about their own end.
pub(super) struct Tail {
    pub seq: u64,
    pub hash: String,
    /// The log has no numbered line at all.
    pub empty: bool,
    /// The last numbered line carries `prev_hash`.
    pub chained: bool,
    /// The unchained lines at the end of the log (what an older hostd appended), oldest first: `(seq, digest)`.
    pub unchained: Vec<(u64, [u8; 32])>,
    /// A chained line precedes them in the files read.
    pub saw_chained: bool,
}

/// Read the end of the log at `path` from its live and rotated files (never the archives).
pub(super) fn read_tail(path: &Path, keep: usize) -> Tail {
    let mut t = Tail {
        seq: 0,
        hash: ZERO.to_string(),
        empty: true,
        chained: true,
        unchained: vec![],
        saw_chained: false,
    };
    for p in files_newest_first(path, keep) {
        let Ok(f) = std::fs::File::open(&p) else {
            continue;
        };
        let lines: Vec<String> = jsonl::lines(std::io::BufReader::new(f))
            .map(|l| l.text)
            .collect();
        for text in lines.iter().rev() {
            let Ok(v) = serde_json::from_str::<Value>(text) else {
                continue;
            };
            let Some(seq) = v["seq"].as_u64() else {
                continue;
            };
            let chained = v["prev_hash"].as_str().is_some();
            if t.empty {
                t.empty = false;
                t.seq = seq;
                t.hash = ac::hash_line(text);
                t.chained = chained;
            }
            if chained {
                t.saw_chained = true;
                t.unchained.reverse();
                return t;
            }
            t.unchained.push((seq, ac::line_digest(text)));
        }
    }
    t.unchained.reverse();
    t
}

/// The marker a hostd writes before its first line when the log's tail is unchained: `audit_chain_started` when no
/// chained line was seen, `audit_chain_resumed` otherwise. Its `sealed` object digests those lines
/// (`atlas_core::audit_chain::seal_digest`), which covers them from then on.
pub(super) fn marker(tail: &Tail) -> (&'static str, Value) {
    let kind = if tail.saw_chained {
        "audit_chain_resumed"
    } else {
        "audit_chain_started"
    };
    let digests: Vec<&[u8; 32]> = tail.unchained.iter().map(|(_, d)| d).collect();
    let mut f = json!({
        "sealed": {
            "from_seq": tail.unchained.first().map_or(0, |(s, _)| *s),
            "to_seq": tail.seq,
            "lines": tail.unchained.len(),
            "sha256": ac::seal_digest(digests),
        },
    });
    if tail.saw_chained {
        f["reason"] = "unchained_tail".into();
    }
    (kind, f)
}

/// The marker for a log that is shorter than this process left it (its tail was cut while hostd ran).
pub(super) fn shorter_marker(expected: &Cursor, found_seq: u64) -> (&'static str, Value) {
    (
        "audit_chain_resumed",
        json!({
            "reason": "shorter",
            "expected_seq": expected.seq,
            "expected_hash": expected.hash,
            "found_seq": found_seq,
        }),
    )
}
