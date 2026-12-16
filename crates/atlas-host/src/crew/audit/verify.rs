//! Reading a log back for verification, export and pins: every file of a log in chain order (archives, rotated files,
//! the live one), and the checks over them (`atlas_core::audit_chain`).

use std::path::{Path, PathBuf};

use atlas_core::audit_chain::{self as ac, Pin, PinStatus, Report};

use super::{Archive, Audit, archive_files, files_newest_first, first_seq};
use crate::crew::store::jsonl;

/// One log of a crew server.
#[derive(Debug, Clone)]
pub(crate) struct LogInfo {
    /// `crew`, `mobile` or `crewmate:<id>`.
    pub id: String,
    /// The crewmate's name, when it has one.
    pub name: Option<String>,
    pub path: PathBuf,
}

fn first_seq_of(lines: &[String]) -> u64 {
    lines
        .iter()
        .find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()?["seq"].as_u64())
        .unwrap_or(u64::MAX)
}

fn read_gz(path: &Path) -> Vec<String> {
    let Ok(f) = std::fs::File::open(path) else {
        return vec![];
    };
    let r = std::io::BufReader::new(flate2::read::MultiGzDecoder::new(f));
    jsonl::lines(r).map(|l| l.text).collect()
}

/// The files of a log from one line on (a text file's lines, or an archive's path) and the first and last `seq` kept.
/// What a snapshot is for: the one file that holds a pinned line, or the files a page of lines comes from.
#[derive(PartialEq, Eq, Clone, Copy)]
enum Want {
    First,
    Page,
}

type Snapshot = (Vec<Result<Vec<String>, PathBuf>>, Option<u64>, Option<u64>);

/// The most pins one request is answered for, and the most of one log.
pub(super) const MAX_PINS: usize = 64;
const MAX_PINS_PER_LOG: usize = 8;

impl Audit {
    /// The logs of this server: the crew-wide one, the phones' and one per crewmate. `crewmates` (ids) narrows the
    /// crewmates to those; `None` means every one. Missing files are still listed (an empty log verifies as such).
    pub(crate) fn logs(
        &self,
        crewmates: Option<&[String]>,
        crew: bool,
        mobile: bool,
    ) -> Vec<LogInfo> {
        let mut out = vec![];
        if crew {
            out.push(LogInfo {
                id: "crew".into(),
                name: None,
                path: self.path(None),
            });
        }
        if mobile {
            out.push(LogInfo {
                id: "mobile".into(),
                name: None,
                path: self.mobile_path(),
            });
        }
        for c in self.store.list_crewmates() {
            if crewmates.is_none_or(|ids| ids.contains(&c.id)) {
                out.push(LogInfo {
                    id: format!("crewmate:{}", c.id),
                    name: Some(c.name.clone()),
                    path: self.path(Some(&c.id)),
                });
            }
        }
        out
    }

    /// The lines of the log at `path` in chain order. The live and rotated files are read under the log's lock (never
    /// mid-rotation); the archives, which no writer touches again, after it. `archives`: include them.
    pub(crate) fn lines_of(&self, path: &Path, archives: bool) -> Vec<String> {
        let mut chunks: Vec<(u64, Vec<String>)> = vec![];
        let mut gz: Vec<(u64, PathBuf)> = vec![];
        {
            let log = self.log(path);
            let _writer = log.lock();
            // The cross-process lock too: `atlas hostd --audit-tool` reads while the daemon may rotate.
            let _file = super::lock_log(path);
            for p in files_newest_first(path, self.keep) {
                let lines = jsonl::read_lines(&p);
                if !lines.is_empty() {
                    chunks.push((first_seq_of(&lines), lines));
                }
            }
            for (n, file, state) in archive_files(path) {
                match state {
                    // A rotated file waiting for its archive: still text.
                    Archive::Waiting => {
                        let lines = jsonl::read_lines(&file);
                        if !lines.is_empty() {
                            chunks.push((n, lines));
                        }
                    }
                    Archive::Done if archives => gz.push((n, file)),
                    _ => {}
                }
            }
        }
        for (n, file) in gz {
            // A crash between an archive's rename and its source's removal leaves both: the text was read.
            if chunks.iter().any(|(first, _)| *first == n) {
                continue;
            }
            let lines = read_gz(&file);
            if !lines.is_empty() {
                chunks.push((n, lines));
            }
        }
        chunks.sort_by_key(|(first, _)| *first);
        chunks.into_iter().flat_map(|(_, l)| l).collect()
    }

    /// The report of the log at `path`.
    pub(crate) fn verify(&self, path: &Path, archives: bool) -> Report {
        let lines = self.lines_of(path, archives);
        ac::verify_lines(lines.iter().map(String::as_str))
    }

    /// Every file of the log that holds numbered lines, oldest first: `(first seq, path, compressed)`. The archives
    /// count: a pin is only "older than the log" when it is older than the oldest archive too.
    fn numbered_files(&self, path: &Path) -> Vec<(u64, PathBuf, bool)> {
        let mut files: Vec<(u64, PathBuf, bool)> = files_newest_first(path, self.keep)
            .into_iter()
            .filter_map(|p| match first_seq(&p) {
                0 => None,
                n => Some((n, p, false)),
            })
            .collect();
        for (n, p, state) in archive_files(path) {
            match state {
                Archive::Waiting => files.push((n, p, false)),
                Archive::Done => files.push((n, p, true)),
                Archive::Torn => {}
            }
        }
        files.sort_by_key(|(n, _, _)| *n);
        files
    }

    /// The archive of the log that holds line `seq`, unpacked, with the first `seq` of that archive (a caller that asks
    /// for several lines of one archive unpacks it once). `None`: the line is in a text file, or older than anything
    /// kept. Archives are immutable, so no lock is held.
    pub(crate) fn archive_holding(&self, path: &Path, seq: u64) -> Option<(u64, Vec<String>)> {
        let files = self.numbered_files(path);
        let (first, file, gz) = files.iter().rev().find(|(n, _, _)| *n <= seq)?;
        gz.then(|| (*first, read_gz(file)))
    }

    /// The files of the log that can hold line `from_seq` onward, read as a snapshot under the log's locks. The live
    /// and rotated files are text read then; an archive is only named (`Err(path)`): it is immutable, so it is
    /// unpacked after the locks are let go, never while a writer or another process waits for them.
    fn snapshot_from(&self, path: &Path, from_seq: u64, want: Want) -> Snapshot {
        let log = self.log(path);
        let _writer = log.lock();
        let _file = super::lock_log(path);
        let files = self.numbered_files(path);
        let tail = super::chain::read_tail(path, self.keep);
        let first = files.first().map(|(n, _, _)| *n);
        let last = (!tail.empty).then_some(tail.seq);
        let start = files
            .iter()
            .rposition(|(n, _, _)| *n <= from_seq)
            .unwrap_or(0);
        let seq_of = |l: &String| {
            serde_json::from_str::<serde_json::Value>(l)
                .ok()
                .and_then(|v| v["seq"].as_u64())
        };
        let mut parts: Vec<Result<Vec<String>, PathBuf>> = vec![];
        let (mut kept_lines, mut kept_bytes) = (0usize, 0usize);
        for (_, p, gz) in &files[start.min(files.len())..] {
            if *gz {
                parts.push(Err(p.clone()));
            } else {
                let mut lines = jsonl::read_lines(p);
                // Numbers only grow in a chained log: the lines below `from_seq` are a prefix, found by bisection.
                let from = lines.partition_point(|l| seq_of(l).is_some_and(|q| q < from_seq));
                lines.drain(..from);
                kept_lines += lines.len();
                kept_bytes += lines.iter().map(String::len).sum::<usize>();
                parts.push(Ok(lines));
            }
            // A pin needs only the file that holds its line; a page stops being read once it is full.
            if want == Want::First
                || kept_lines > ac::PROOF_MAX_LINES
                || kept_bytes > ac::PROOF_MAX_BYTES
            {
                break;
            }
        }
        (parts, first, last)
    }

    /// Whether the line a pin names is still in the log with the same hash. Archives are read too (only the file that
    /// holds the line): `AgedOut` means the pinned line is older than the oldest file the server keeps, which a log
    /// rewritten from just past the pin also looks like, so a client treats it as a change to look at, never as
    /// retention it can ignore. A log that exists but has no readable line is `Shorter` (it ends before the pin), never
    /// `NoLog`: that is for a log the server does not know. A client asks on every sync, so this must not read the
    /// whole log.
    pub(crate) fn pin_status(&self, path: &Path, pin: &Pin) -> PinStatus {
        let (parts, first, last) = self.snapshot_from(path, pin.seq, Want::First);
        if first.is_none() || last.is_none() {
            return PinStatus::Shorter;
        }
        let at = parts
            .into_iter()
            .take(1)
            .flat_map(|p| p.unwrap_or_else(|f| read_gz(&f)))
            .find(|l| {
                serde_json::from_str::<serde_json::Value>(l)
                    .ok()
                    .is_some_and(|v| v["seq"].as_u64() == Some(pin.seq))
            })
            .map(|l| ac::hash_line(&l));
        ac::pin_status(pin, first, last, at.as_deref())
    }

    /// One page of raw lines from `from_seq` onward for a client to check a pin against a head by itself
    /// (`atlas_core::audit_chain::check_proof`): at most [`ac::PROOF_MAX_LINES`] lines and [`ac::PROOF_MAX_BYTES`]
    /// bytes, and `true` when the log goes on past them (the client asks again from the last line). The files are read
    /// from the one that holds `from_seq` and no further than the page needs; inside a file the first line is found
    /// by bisection, not by reading every line.
    pub(crate) fn proof_page(&self, path: &Path, from_seq: u64) -> (Vec<String>, bool) {
        let (parts, _, _) = self.snapshot_from(path, from_seq, Want::Page);
        let mut out: Vec<String> = vec![];
        let mut bytes = 0usize;
        for part in parts {
            let lines = part.unwrap_or_else(|f| read_gz(&f));
            let seq_of = |l: &String| {
                serde_json::from_str::<serde_json::Value>(l)
                    .ok()
                    .and_then(|v| v["seq"].as_u64())
            };
            // Numbers only grow in a chained log: the lines below `from_seq` are a prefix.
            let start = lines.partition_point(|l| seq_of(l).is_some_and(|q| q < from_seq));
            for l in lines.into_iter().skip(start) {
                if seq_of(&l).is_none_or(|q| q < from_seq) {
                    continue;
                }
                if out.len() >= ac::PROOF_MAX_LINES || bytes >= ac::PROOF_MAX_BYTES {
                    return (out, true);
                }
                bytes += l.len();
                out.push(l);
            }
            if out.len() >= ac::PROOF_MAX_LINES || bytes >= ac::PROOF_MAX_BYTES {
                // Full at the end of a file: whether the log goes on is the next file's to say.
                return (out, true);
            }
        }
        (out, false)
    }

    /// The answers to a client's pins: each distinct pin once, at most [`MAX_PINS_PER_LOG`] of a log and [`MAX_PINS`] in
    /// all (every pin costs a read of the log's files; a client holds one per log and asks in batches).
    pub(crate) fn pin_results(&self, known: &[LogInfo], pins: &[Pin]) -> Vec<serde_json::Value> {
        let mut seen = std::collections::HashSet::new();
        let mut per_log: std::collections::HashMap<&str, usize> = Default::default();
        pins.iter()
            .filter(|p| seen.insert((p.log.as_str(), p.seq)))
            .filter(|p| {
                let n = per_log.entry(p.log.as_str()).or_default();
                *n += 1;
                *n <= MAX_PINS_PER_LOG
            })
            .take(MAX_PINS)
            .map(|p| self.pin_result(known, p))
            .collect()
    }

    /// What a client holding `pin` is told: the server's verdict, and the raw lines from the pinned `seq` to the head
    /// (`proof`: the first page, `null` when the log has not moved past it, `truncated` when more follows), so it
    /// decides by itself (`atlas_core::audit_chain::check_proof`).
    pub(crate) fn pin_result(&self, known: &[LogInfo], pin: &Pin) -> serde_json::Value {
        use serde_json::json;
        // `no_log` is for a log id the server does not know (a crewmate that was deleted): a log it has and cannot
        // read is `shorter`, which a client always reports.
        let Some(l) = known.iter().find(|l| l.id == pin.log) else {
            return json!({"log": pin.log, "seq": pin.seq, "status": PinStatus::NoLog, "proof": null});
        };
        let status = self.pin_status(&l.path, pin);
        let proof = match self.head(&l.path) {
            Some(h) if h.seq > pin.seq => {
                let (lines, truncated) = self.proof_page(&l.path, pin.seq);
                json!({"lines": lines, "truncated": truncated})
            }
            _ => serde_json::Value::Null,
        };
        json!({"log": pin.log, "seq": pin.seq, "status": status, "proof": proof})
    }
}
