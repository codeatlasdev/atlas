//! The hash chain of a crew audit log (R14, #711) and the signed export built from it: pure functions over text, so
//! the crew server (`atlas hostd`), the CLI on any machine and the tests share one verifier.
//!
//! **The chain.** Every line of a log carries `seq` and `prev_hash`, the lowercase hex SHA-256 of the previous line's
//! exact bytes without its `\n` (the first line has [`ZERO`]). A line's hash covers its own `prev_hash`, so the
//! chain is cumulative, and it needs no canonical form: `sha256sum` checks it. [`Chain`] reads lines in order and
//! reports **every** failing pair, not only the first, so the extent of an edit is visible.
//!
//! **Segments.** A log is chained segments with unchained ones between them: lines an older hostd appended (it
//! numbers them but does not chain them). The first line a newer hostd writes after them is a marker
//! (`audit_chain_started` or `audit_chain_resumed`) whose `sealed` object digests those lines ([`seal_digest`]), so
//! they are covered from then on, and verification says where the chain stops instead of failing everything.
//!
//! **The export.** One text file: [`EXPORT_MAGIC`], a header line, the lines of each log (verbatim, or `#elided` when
//! redaction took their content), `## end`, then one or two armored sshsig signatures over every byte before the
//! first one ([`NS_EXPORT`]). [`verify_export`] needs only the file and, to trust it, the server's public key.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::sshsig;

/// The `prev_hash` of the first line of a log.
pub const ZERO: &str = "0000000000000000000000000000000000000000000000000000000000000000";
/// The sshsig namespace of an export.
pub const NS_EXPORT: &str = "atlas-audit";
/// The sshsig namespace of a signed head.
pub const NS_HEAD: &str = "atlas-audit-head";
/// First line of an export file.
pub const EXPORT_MAGIC: &str = "atlas-audit-export 1";
/// Marker kinds a hostd writes when it finds lines it did not chain.
pub const MARKER_KINDS: [&str; 2] = ["audit_chain_started", "audit_chain_resumed"];
/// The most missing sequence numbers one break lists.
const MAX_MISSING: u64 = 50;
/// The most breaks a report keeps (the count of the rest is in `more_breaks`).
const MAX_BREAKS: usize = 100;

/// Hex SHA-256 of a line's bytes (without its newline).
pub fn hash_line(line: &str) -> String {
    hex::encode(Sha256::digest(line.as_bytes()))
}

/// The seal of a run of unchained lines: SHA-256 over the 32-byte SHA-256 of each line, in order.
pub fn seal_digest<'a>(lines: impl IntoIterator<Item = &'a [u8; 32]>) -> String {
    let mut h = Sha256::new();
    for l in lines {
        h.update(l);
    }
    hex::encode(h.finalize())
}

/// The 32-byte SHA-256 of a line, for [`seal_digest`].
pub fn line_digest(line: &str) -> [u8; 32] {
    Sha256::digest(line.as_bytes()).into()
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A log's last line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub seq: u64,
    pub hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Every pair verified, every unchained segment sealed.
    Ok,
    /// No break, but lines no later line seals (an older hostd's, not yet resumed).
    Partial,
    /// At least one failing pair or seal.
    Broken,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    /// `chained` or `unchained`.
    pub kind: String,
    pub from_seq: u64,
    pub to_seq: u64,
    pub lines: u64,
    /// The seq of the marker that sealed an unchained segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sealed_by: Option<u64>,
    /// A marker names this segment but starts its seal before the first line kept here: lines at the start are gone
    /// (retention, or someone removed them) and what is left cannot be checked against the seal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seal_unverifiable: bool,
}

/// A failing pair `(seq, successor)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Break {
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successor: Option<u64>,
    /// `changed`, `missing_lines`, `inserted`, `sealed_mismatch`, `unreadable`.
    pub reason: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub status: Status,
    pub first_seq: Option<u64>,
    pub last_seq: Option<u64>,
    pub lines: u64,
    /// Whether the first line retained is the first line of the log (its `prev_hash` is [`ZERO`]).
    pub complete_from_start: bool,
    pub segments: Vec<Segment>,
    pub breaks: Vec<Break>,
    #[serde(default)]
    pub more_breaks: u64,
    /// Lines that did not parse and sit between two lines that link (a crash mid-write).
    pub torn: u64,
    /// Lines whose hash was taken from an `#elided` envelope and not recomputed (exports only).
    pub unverified: u64,
    pub head: Option<Head>,
}

struct Last {
    seq: u64,
    hash: String,
}

struct Seg {
    chained: bool,
    from: u64,
    to: u64,
    lines: u64,
    /// The digests of an unchained segment's lines, for the seal.
    digests: Vec<(u64, [u8; 32])>,
    sealed_by: Option<u64>,
    seal_unverifiable: bool,
}

/// Reads the lines of one log in order (oldest first, across its files) and builds its [`Report`].
#[derive(Default)]
pub struct Chain {
    last: Option<Last>,
    /// Unparseable lines since the last good one.
    bad: u64,
    lines: u64,
    first_seq: Option<u64>,
    complete: bool,
    segs: Vec<Seg>,
    breaks: Vec<Break>,
    more_breaks: u64,
    torn: u64,
    unverified: u64,
    /// A marker seals lines this log no longer has at its start: the segment it begins cannot be checked against it.
    seal_unverifiable_next: bool,
}

impl Chain {
    pub fn new() -> Self {
        Self::default()
    }

    /// The next line of the log, as it is in the file.
    pub fn push(&mut self, line: &str) {
        self.line(line, false);
    }

    /// The next line, redacted in an export: an envelope with its own `hash`.
    pub fn push_elided(&mut self, line: &str) {
        self.line(line, true);
    }

    fn brk(&mut self, b: Break) {
        if self.breaks.len() < MAX_BREAKS {
            self.breaks.push(b);
        } else {
            self.more_breaks += 1;
        }
    }

    fn line(&mut self, text: &str, elided: bool) {
        if text.trim().is_empty() {
            return;
        }
        let parsed: Option<Value> = serde_json::from_str(text).ok();
        // Only an unparseable fragment can be a crash's torn write. A whole object with no `seq` is a line nobody
        // numbered: the phone log's lines from before the chain (they come first, and the first marker seals them as
        // `seq` 0), or, anywhere after a numbered line, a line somebody put there: a break.
        let Some(v) = parsed.as_ref().filter(|v| v.is_object()) else {
            self.bad += 1;
            return;
        };
        if v["seq"].as_u64().is_none() {
            if self.first_seq.is_some() {
                let at = self.last.as_ref().map_or(0, |l| l.seq);
                self.brk(Break {
                    seq: at,
                    successor: None,
                    reason: "unnumbered".into(),
                    missing: vec![],
                });
                self.bad = 0;
                return;
            }
            let hash = hash_line(text);
            if self.last.is_none() {
                self.complete = true;
            }
            self.lines += 1;
            self.bad = 0;
            self.segment(0, false, v, line_digest(text));
            self.last = Some(Last { seq: 0, hash });
            return;
        }
        let seq = v["seq"].as_u64().unwrap_or(0);
        let prev = v["prev_hash"].as_str().filter(|p| is_hash(p));
        let hash = if elided {
            match v["hash"].as_str().filter(|h| is_hash(h)) {
                Some(h) => h.to_string(),
                None => {
                    self.bad += 1;
                    return;
                }
            }
        } else {
            hash_line(text)
        };
        if elided {
            self.unverified += 1;
        }
        self.lines += 1;
        self.first_seq.get_or_insert(seq);
        let chained = prev.is_some();
        match self.last.take() {
            None => {
                self.complete = match prev {
                    Some(p) => p == ZERO,
                    None => seq == 1,
                };
            }
            Some(last) => {
                if seq <= last.seq {
                    self.brk(Break {
                        seq: last.seq,
                        successor: Some(seq),
                        reason: "inserted".into(),
                        missing: vec![],
                    });
                } else if seq > last.seq.saturating_add(1) {
                    let missing: Vec<u64> = (last.seq.saturating_add(1)..seq)
                        .take(MAX_MISSING as usize)
                        .collect();
                    self.brk(Break {
                        seq: last.seq,
                        successor: Some(seq),
                        reason: "missing_lines".into(),
                        missing,
                    });
                } else if prev.is_some_and(|p| p != last.hash) {
                    self.brk(Break {
                        seq: last.seq,
                        successor: Some(seq),
                        reason: "changed".into(),
                        missing: vec![],
                    });
                } else if self.bad > 0 {
                    // A fragment a crash left, then a line that links the last whole one: not a break.
                    self.torn += self.bad;
                }
            }
        }
        self.bad = 0;
        let digest = if elided {
            hex::decode(&hash)
                .ok()
                .and_then(|b| b.try_into().ok())
                .unwrap_or([0; 32])
        } else {
            line_digest(text)
        };
        self.segment(seq, chained, v, digest);
        self.last = Some(Last { seq, hash });
    }

    fn segment(&mut self, seq: u64, chained: bool, v: &Value, digest: [u8; 32]) {
        let continues = self.segs.last().is_some_and(|s| s.chained == chained);
        if !continues {
            // A marker closes the unchained segment before it: check its seal now.
            if chained
                && MARKER_KINDS.contains(&v["kind"].as_str().unwrap_or(""))
                && let Some(sealed) = v.get("sealed").filter(|s| s.is_object())
            {
                self.check_seal(seq, sealed);
            }
            self.segs.push(Seg {
                chained,
                from: seq,
                to: seq,
                lines: 0,
                digests: vec![],
                sealed_by: None,
                seal_unverifiable: std::mem::take(&mut self.seal_unverifiable_next),
            });
        }
        let Some(s) = self.segs.last_mut() else {
            return;
        };
        s.to = seq;
        s.lines += 1;
        if !chained {
            s.digests.push((seq, digest));
        }
    }

    fn check_seal(&mut self, marker_seq: u64, sealed: &Value) {
        let (from, to, lines) = (
            sealed["from_seq"].as_u64(),
            sealed["to_seq"].as_u64(),
            sealed["lines"].as_u64(),
        );
        let digest = sealed["sha256"].as_str().unwrap_or("");
        let first_segment = self.segs.len() == 1;
        let ok = match self.segs.last_mut() {
            Some(s) if !s.chained => {
                let from_v = from.unwrap_or(u64::MAX);
                if from_v < s.from && first_segment {
                    // The seal starts before the first line kept: the lines at the start are gone (retention, or
                    // someone removed them), and the digest cannot be recomputed for what is left. Not a break, but
                    // never `ok` either: the segment stays unsealed and says why.
                    s.seal_unverifiable = true;
                    return;
                }
                // A seal that starts after the segment does not cover its start, nor does one that starts before it
                // in a segment that is not the first.
                if from_v != s.from {
                    false
                } else {
                    let covered: Vec<&[u8; 32]> = s
                        .digests
                        .iter()
                        .filter(|(q, _)| to.is_some_and(|t| *q <= t))
                        .map(|(_, d)| d)
                        .collect();
                    let ok = to == Some(s.to)
                        && lines == Some(covered.len() as u64)
                        && seal_digest(covered) == digest;
                    if ok {
                        s.sealed_by = Some(marker_seq);
                    }
                    ok
                }
            }
            // The marker is the first line kept: the lines it seals were rotated out (or removed) before it. Nothing
            // here says which, so it is not a break, and not `ok` either.
            None if lines.is_some_and(|n| n > 0) => {
                self.seal_unverifiable_next = true;
                return;
            }
            // Nothing unchained came before it: only a seal of no lines is true.
            _ => lines == Some(0),
        };
        if !ok {
            let at = self.segs.last().map_or(marker_seq, |s| s.from);
            self.brk(Break {
                seq: at,
                successor: Some(marker_seq),
                reason: "sealed_mismatch".into(),
                missing: vec![],
            });
        }
    }

    pub fn finish(self) -> Report {
        let segments: Vec<Segment> = self
            .segs
            .iter()
            .map(|s| Segment {
                kind: if s.chained { "chained" } else { "unchained" }.into(),
                from_seq: s.from,
                to_seq: s.to,
                lines: s.lines,
                sealed_by: s.sealed_by,
                seal_unverifiable: s.seal_unverifiable,
            })
            .collect();
        let unsealed = self
            .segs
            .iter()
            .any(|s| (!s.chained && s.sealed_by.is_none()) || s.seal_unverifiable);
        let status = if self.lines == 0 {
            Status::Empty
        } else if !self.breaks.is_empty() {
            Status::Broken
        } else if unsealed {
            Status::Partial
        } else {
            Status::Ok
        };
        Report {
            status,
            first_seq: self.first_seq,
            last_seq: self.last.as_ref().map(|l| l.seq),
            lines: self.lines,
            complete_from_start: self.complete,
            segments,
            breaks: self.breaks,
            more_breaks: self.more_breaks,
            torn: self.torn,
            unverified: self.unverified,
            head: self.last.map(|l| Head {
                seq: l.seq,
                hash: l.hash,
            }),
        }
    }
}

/// [`Chain`] over a whole log's lines.
pub fn verify_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> Report {
    let mut c = Chain::new();
    for l in lines {
        c.push(l);
    }
    c.finish()
}

// ── pins ─────────────────────────────────────────────────────────────────────

/// A head an owner's machine remembered: the line `seq` of `log` had this hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub log: String,
    pub seq: u64,
    pub hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinStatus {
    /// The line is still there with the same hash: nothing before it changed.
    Ok,
    /// The line at that seq has another hash: the log was edited or re-chained at or before it.
    Changed,
    /// The log now ends before the pinned line: its tail was cut.
    Shorter,
    /// The pinned line is older than the oldest the server keeps: nothing can be said.
    AgedOut,
    /// The server has no such log (a crewmate deleted, or never there).
    NoLog,
    /// The lines between the pin and the head are more than a proof carries: nothing can be checked here.
    TooLong,
}

/// Decide a pin from what the server holds for the log: the first and the last seq it keeps and the hash of the line at
/// the pinned seq when it has that line.
pub fn pin_status(
    pin: &Pin,
    first: Option<u64>,
    last: Option<u64>,
    hash_at: Option<&str>,
) -> PinStatus {
    let (Some(first), Some(last)) = (first, last) else {
        return PinStatus::NoLog;
    };
    if pin.seq > last {
        return PinStatus::Shorter;
    }
    if pin.seq < first {
        return PinStatus::AgedOut;
    }
    match hash_at {
        Some(h) if h == pin.hash => PinStatus::Ok,
        _ => PinStatus::Changed,
    }
}

/// The most lines a consistency proof carries, and the most bytes of them.
pub const PROOF_MAX_LINES: usize = 400;
pub const PROOF_MAX_BYTES: usize = 256 * 1024;

impl PinStatus {
    /// The word on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Changed => "changed",
            Self::Shorter => "shorter",
            Self::AgedOut => "aged_out",
            Self::NoLog => "no_log",
            Self::TooLong => "too_long",
        }
    }
}

/// What a client decides about one pin it sent, from what came back for it: `server` is the verdict the server gave
/// that pin (`None`: it left the pin out of its answer), `head` the signed head it gave for the pin's log (`None`:
/// none), and `lines`/`truncated` the first page of the proof. A pin with no answer or no head is `Changed`: a server
/// that wants a pin to vanish only has to leave it out. `NoLog` is returned as it is (the caller decides what a log
/// that is gone means: [`deleted_in`]); `AgedOut` too, which a client reports.
pub fn judge_pin(
    pin: &Pin,
    server: Option<PinStatus>,
    head: Option<&Head>,
    lines: &[String],
    truncated: bool,
) -> Proof {
    match (server, head) {
        (None, _) => Proof::Done(PinStatus::Changed),
        (Some(PinStatus::NoLog), _) => Proof::Done(PinStatus::NoLog),
        (_, None) => Proof::Done(PinStatus::Changed),
        (Some(PinStatus::AgedOut), _) => Proof::Done(PinStatus::AgedOut),
        (_, Some(h)) if h.seq < pin.seq => Proof::Done(PinStatus::Shorter),
        (_, Some(h)) => check_proof(pin, lines, truncated, h),
    }
}

/// Whether the lines of the crew-wide log (that this client has checked against its pin, **up to `head_seq`**: what
/// comes after the head was never proven) say crewmate `id` was deleted **after the line `pin` names**: the line
/// carries the last line of that crewmate's own log (`audit_head`), which must be the pinned line or later. A deletion
/// that does not name the pinned line (or anything after it) is not an answer for this pin.
pub fn deleted_in(lines: &[String], id: &str, pin: &Pin, head_seq: u64) -> bool {
    deletion_head(lines, id, pin, head_seq).is_some()
}

/// [`deleted_in`], and the `seq` of the last line of the crewmate's log that the deletion names (`audit_head`). When it
/// is later than the pinned line, lines this machine never checked went with the log: a client says so.
pub fn deletion_head(lines: &[String], id: &str, pin: &Pin, head_seq: u64) -> Option<u64> {
    lines.iter().find_map(|l| {
        let v = serde_json::from_str::<Value>(l).ok()?;
        if v["kind"] != "crewmate_deleted" || v["id"] != id || v["seq"].as_u64()? > head_seq {
            return None;
        }
        let q = v["audit_head"]["seq"].as_u64()?;
        let same_line = q == pin.seq && v["audit_head"]["hash"].as_str() == Some(pin.hash.as_str());
        (q > pin.seq || same_line).then_some(q)
    })
}

/// The `crewmate_deleted` lines of `lines` numbered at or before `proven_seq`: the part of the crew log a client has
/// proven (to its head, or to the line a sync got to). A client keeps these, so a deletion proven in one sync still
/// answers the `no_log` of a later one ([`deletion_head`] reads them like lines of the crew log).
pub fn proven_deletions(lines: &[String], proven_seq: u64) -> Vec<String> {
    lines
        .iter()
        .filter(|l| {
            serde_json::from_str::<Value>(l).ok().is_some_and(|v| {
                v["kind"] == "crewmate_deleted"
                    && v["audit_head"]["seq"].is_u64()
                    && v["seq"].as_u64().is_some_and(|q| q <= proven_seq)
            })
        })
        .cloned()
        .collect()
}

/// The crewmate a `crewmate_deleted` line names (a client keeps such lines by id, and drops them when the id's log is
/// seen again: a deletion that did not happen, or an id that was reused).
pub fn deletion_id(line: &str) -> Option<String> {
    let v = serde_json::from_str::<Value>(line).ok()?;
    (v["kind"] == "crewmate_deleted").then(|| v["id"].as_str().map(str::to_string))?
}

/// The most pages of a proof a client reads for one pin in one sync (a page is at most [`PROOF_MAX_LINES`] lines or
/// [`PROOF_MAX_BYTES`] bytes): a bound on what one pin can cost the server and a phone's data, above what a log grows
/// in a few days.
pub const PROOF_MAX_PAGES: usize = 32;

/// The most bytes of proof a client reads for one pin in one sync, whatever the pages: past it the pin is `too_long`.
pub const PROOF_MAX_TOTAL_BYTES: usize = 8 * 1024 * 1024;

/// The most bytes of proof a client reads in one sync across all logs: past it the logs not yet read to the end go to
/// `more` (a log with many busy crewmates cannot make one sync read 8 MiB of each).
pub const PROOF_MAX_SYNC_BYTES: usize = 32 * 1024 * 1024;

/// How long, or how many syncs, a log may stay in `more` before a client says it is behind.
pub const BEHIND_AFTER_SYNCS: u32 = 3;
pub const BEHIND_AFTER_SECS: u64 = 86_400;

/// Whether a log that is in `more` (proven part of the way) for the `syncs`-th sync running, since `since`, `gap` lines
/// from its head (it was `prev_gap` lines the sync before) is behind: it stayed there for [`BEHIND_AFTER_SYNCS`] syncs
/// or a day, or the gap is not shrinking. A client shows a chip for it (nothing to accept: it clears when it catches up);
/// without one a server that crawls, or a writer that outpaces the client, would keep a pin short of the tail silently.
pub fn is_behind(syncs: u32, since: u64, now: u64, gap: u64, prev_gap: Option<u64>) -> bool {
    syncs >= BEHIND_AFTER_SYNCS
        || now.saturating_sub(since) > BEHIND_AFTER_SECS
        || (syncs >= 2 && prev_gap.is_some_and(|p| gap >= p))
}

/// One step of checking a pin against the lines a server returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proof {
    /// Decided.
    Done(PinStatus),
    /// The page was good but ended before the head (the server had more than a page carries): ask again with this pin,
    /// the last line of the page, and go on from it.
    More(Pin),
}

/// What a client decides from a page of a proof, **without trusting the server's verdict**: `lines` are the raw lines
/// of the log from the pinned `seq` onward, in order. The pinned line must be there with the pinned hash, every next
/// line must be the next `seq` and name the hash of the one before it (a line an older hostd wrote has no `prev_hash`
/// and is taken as numbered, but never after a chained line: that one is `changed`), and the line at `head.seq` must
/// be `head` (lines after it, if the log grew meanwhile, are not looked at). A `truncated` page that is good but stops
/// short of the head is [`Proof::More`]; one that makes no progress is [`PinStatus::TooLong`].
pub fn check_proof(pin: &Pin, lines: &[String], truncated: bool, head: &Head) -> Proof {
    let seq_of = |l: &str| {
        serde_json::from_str::<Value>(l)
            .ok()
            .and_then(|v| v["seq"].as_u64())
    };
    let Some(first) = lines.first() else {
        return Proof::Done(if truncated {
            PinStatus::TooLong
        } else if head.seq == pin.seq && head.hash == pin.hash {
            PinStatus::Ok
        } else {
            PinStatus::Changed
        });
    };
    if seq_of(first) != Some(pin.seq) || hash_line(first) != pin.hash {
        return Proof::Done(PinStatus::Changed);
    }
    let chained = |l: &str| {
        serde_json::from_str::<Value>(l)
            .ok()
            .is_some_and(|v| v["prev_hash"].is_string())
    };
    let (mut prev_seq, mut prev_hash, mut prev_chained) =
        (pin.seq, pin.hash.clone(), chained(first));
    for l in &lines[1..] {
        if prev_seq >= head.seq {
            break;
        }
        let v: Option<Value> = serde_json::from_str(l).ok();
        let Some(v) = v.filter(|v| v["seq"].as_u64() == prev_seq.checked_add(1)) else {
            return Proof::Done(PinStatus::Changed);
        };
        match v["prev_hash"].as_str() {
            Some(p) if p != prev_hash => return Proof::Done(PinStatus::Changed),
            // A line with no link after one that has it: someone took the link off.
            None if prev_chained => return Proof::Done(PinStatus::Changed),
            p => prev_chained = p.is_some(),
        }
        prev_seq += 1;
        prev_hash = hash_line(l);
    }
    if prev_seq == head.seq {
        return Proof::Done(if prev_hash == head.hash {
            PinStatus::Ok
        } else {
            PinStatus::Changed
        });
    }
    // Short of the head: the page can only be asked to go on when it said it had more, got us further, **and was a full
    // page** (a page shorter than both limits is what a server gives that wants the proof to crawl: one line at a
    // time keeps a pin from ever reaching the tail, so it is no progress).
    let full = lines.len() >= PROOF_MAX_LINES
        || lines.iter().map(String::len).sum::<usize>() >= PROOF_MAX_BYTES;
    if truncated && full && prev_seq > pin.seq && prev_seq < head.seq {
        return Proof::More(Pin {
            log: pin.log.clone(),
            seq: prev_seq,
            hash: prev_hash,
        });
    }
    Proof::Done(if truncated {
        PinStatus::TooLong
    } else {
        PinStatus::Changed
    })
}

// ── export ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub host: String,
    pub atlas: String,
    /// The OpenSSH public key line of the server's audit key.
    pub key: String,
    pub key_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Window {
    pub since: Option<u64>,
    pub until: Option<u64>,
    pub task: Option<String>,
}

/// One log of an export, as the header names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogHead {
    /// `crew`, `mobile` or `crewmate:<id>`.
    pub log: String,
    pub name: Option<String>,
    pub first_seq: Option<u64>,
    pub last_seq: Option<u64>,
    pub lines: u64,
    pub complete_from_start: bool,
    pub status: Status,
    pub head: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Elided {
    pub log: String,
    pub seq: u64,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub created_at: String,
    pub server: ServerInfo,
    /// `envelope` (no line carries its content) or `content`.
    pub detail: String,
    /// What redaction can and cannot find: `exact-values`.
    pub redaction: String,
    pub window: Window,
    pub logs: Vec<LogHead>,
    /// Lines elided because they held a secret (in `envelope` detail every line is elided and none is listed).
    pub elided: Vec<Elided>,
    /// Whether every crewmate of the server ran as its own user (the key is out of a crewmate's reach).
    pub isolated: bool,
}

/// An export file split into what the signatures cover and the signatures.
pub struct Split<'a> {
    pub body: &'a str,
    pub signatures: Vec<String>,
}

const SIG_BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
const SIG_END: &str = "-----END SSH SIGNATURE-----";

/// Everything before the first signature, and each armored signature after it.
pub fn split_export(text: &str) -> Option<Split<'_>> {
    let mut at = 0;
    let mut start = None;
    for line in text.split_inclusive('\n') {
        if line.trim_end() == SIG_BEGIN {
            start = Some(at);
            break;
        }
        at += line.len();
    }
    let start = start?;
    let (body, rest) = text.split_at(start);
    let mut sigs = vec![];
    let mut cur = String::new();
    for line in rest.lines() {
        cur.push_str(line);
        cur.push('\n');
        if line.trim() == SIG_END {
            sigs.push(std::mem::take(&mut cur));
        }
    }
    Some(Split {
        body,
        signatures: sigs,
    })
}

/// What [`verify_export`] found, by log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportLog {
    pub log: String,
    pub report: Report,
    /// The header's line count, first and last seq and head hash match what the section holds.
    pub header_matches: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignatureCheck {
    /// The fingerprint of the key that signed, when the signature parses.
    pub key_id: Option<String>,
    /// Valid over the body for the key it names.
    pub valid: bool,
    /// The key is the one the reader trusts (`--key`); false when none was given.
    pub trusted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportReport {
    pub header: Header,
    pub server_signature: SignatureCheck,
    /// A signature after the server's: the owner's own, over the same bytes.
    pub countersignature: Option<SignatureCheck>,
    pub logs: Vec<ExportLog>,
    /// Lines the header's `elided` list does not account for (`content` detail only).
    pub unlisted_elisions: u64,
}

impl ExportReport {
    /// 0 everything verified and trusted; 1 a chain broke or the header disagrees with the body; 3 no break but
    /// unchained lines; 4 the signature does not verify, or its key is not trusted.
    pub fn exit_code(&self) -> i32 {
        let chain_bad = self.unlisted_elisions > 0
            || self
                .logs
                .iter()
                .any(|l| l.report.status == Status::Broken || !l.header_matches);
        if chain_bad {
            return 1;
        }
        let sig = &self.server_signature;
        let counter_bad = self
            .countersignature
            .as_ref()
            .is_some_and(|c| !c.valid || !c.trusted);
        if !sig.valid || !sig.trusted || counter_bad {
            return 4;
        }
        if self.logs.iter().any(|l| l.report.status == Status::Partial) {
            return 3;
        }
        0
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("not an atlas audit export")]
    NotAnExport,
    #[error("the export has no signature")]
    Unsigned,
    #[error("the export header does not read: {0}")]
    Header(String),
}

fn signature_check(body: &str, sig: &str, trusted: &[Vec<u8>]) -> SignatureCheck {
    match sshsig::parse(sig, NS_EXPORT) {
        Err(_) => SignatureCheck {
            key_id: None,
            valid: false,
            trusted: false,
        },
        Ok(p) => SignatureCheck {
            key_id: Some(sshsig::fingerprint(&p.key_blob)),
            valid: p.verify(body.as_bytes()).is_ok(),
            trusted: trusted.contains(&p.key_blob),
        },
    }
}

/// Verify an export file offline: the signatures over its body, then the chain of every log in it. `trusted` are the
/// key blobs the reader trusts (the server's key, and the owner's for a countersignature); with none, no signature
/// is trusted and the exit code says so.
///
/// A file whose line ends became `\r\n` (copied through Windows, `git` with `autocrlf`, a mail gateway) is read as
/// the `\n` that was signed: every line of an export is JSON, which escapes a carriage return, so a raw `\r\n` is
/// never part of a genuine one and nothing a signature covers is lost. Any other change still fails.
pub fn verify_export(text: &str, trusted: &[Vec<u8>]) -> Result<ExportReport, ExportError> {
    let text = if text.contains("\r\n") {
        std::borrow::Cow::Owned(text.replace("\r\n", "\n"))
    } else {
        std::borrow::Cow::Borrowed(text)
    };
    let text = &*text;
    if !text.starts_with(EXPORT_MAGIC) {
        return Err(ExportError::NotAnExport);
    }
    let split = split_export(text).ok_or(ExportError::Unsigned)?;
    let mut lines = split.body.lines();
    lines.next();
    let header_line = lines.next().unwrap_or("");
    let header: Header = serde_json::from_str::<Value>(header_line)
        .map_err(|e| ExportError::Header(e.to_string()))
        .and_then(|v| {
            serde_json::from_value(v["header"].clone())
                .map_err(|e| ExportError::Header(e.to_string()))
        })?;
    let mut chains: Vec<(String, Chain)> = vec![];
    for line in lines {
        if let Some(name) = line.strip_prefix("## log ") {
            chains.push((name.to_string(), Chain::new()));
        } else if line == "## end" {
            break;
        } else if let Some((_, c)) = chains.last_mut() {
            match line.strip_prefix("#elided ") {
                Some(env) => c.push_elided(env),
                None => c.push(line),
            }
        }
    }
    let logs: Vec<ExportLog> = chains
        .into_iter()
        .map(|(log, c)| {
            let report = c.finish();
            let head = header.logs.iter().find(|h| h.log == log);
            let header_matches = head.is_some_and(|h| {
                h.lines == report.lines
                    && h.first_seq == report.first_seq
                    && h.last_seq == report.last_seq
                    && h.head == report.head.as_ref().map(|x| x.hash.clone())
            });
            ExportLog {
                log,
                report,
                header_matches,
            }
        })
        .collect();
    let listed: BTreeSet<(&str, u64)> = header
        .elided
        .iter()
        .map(|e| (e.log.as_str(), e.seq))
        .collect();
    // Every line elided for a secret must be in the header's list: the signature then says which ones.
    let mut unlisted_elisions = 0;
    let mut log = "";
    for line in split.body.lines() {
        if let Some(name) = line.strip_prefix("## log ") {
            log = name;
        } else if let Some(env) = line.strip_prefix("#elided ")
            && let Some(v) = serde_json::from_str::<Value>(env).ok()
            && v["elided"] == "secret"
            && !v["seq"]
                .as_u64()
                .is_some_and(|s| listed.contains(&(log, s)))
        {
            unlisted_elisions += 1;
        }
    }
    let mut sigs = split.signatures.iter();
    let server_signature = signature_check(
        split.body,
        sigs.next().ok_or(ExportError::Unsigned)?,
        trusted,
    );
    let countersignature = sigs.next().map(|s| signature_check(split.body, s, trusted));
    Ok(ExportReport {
        header,
        server_signature,
        countersignature,
        logs,
        unlisted_elisions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Lines of a chain of `n` entries, the way the writer makes them.
    fn chain(n: u64) -> Vec<String> {
        let mut prev = ZERO.to_string();
        (1..=n)
            .map(|i| {
                let l = format!(r#"{{"ts":{i},"kind":"k","seq":{i},"prev_hash":"{prev}"}}"#);
                prev = hash_line(&l);
                l
            })
            .collect()
    }

    /// A proof that has to be decided in one page.
    fn cp(pin: &Pin, lines: &[String], truncated: bool, head: &Head) -> PinStatus {
        match check_proof(pin, lines, truncated, head) {
            Proof::Done(s) => s,
            Proof::More(p) => panic!("wanted a decision, got a request for more from {}", p.seq),
        }
    }

    fn run(lines: &[String]) -> Report {
        verify_lines(lines.iter().map(String::as_str))
    }

    #[test]
    fn a_whole_chain_is_ok_and_names_its_head() {
        let l = chain(5);
        let r = run(&l);
        assert_eq!(r.status, Status::Ok);
        assert!(r.complete_from_start && r.breaks.is_empty());
        assert_eq!(
            r.head,
            Some(Head {
                seq: 5,
                hash: hash_line(&l[4])
            })
        );
    }

    #[test]
    fn editing_one_line_breaks_the_pair_at_that_line_and_only_that_pair() {
        let mut l = chain(10);
        l[4] = l[4].replace(r#""kind":"k""#, r#""kind":"x""#);
        let r = run(&l);
        assert_eq!(r.status, Status::Broken);
        assert_eq!(
            r.breaks,
            vec![Break {
                seq: 5,
                successor: Some(6),
                reason: "changed".into(),
                missing: vec![]
            }]
        );
    }

    #[test]
    fn editing_the_prev_hash_of_a_line_names_it_twice() {
        let mut l = chain(10);
        let at = l[4].find("\"prev_hash\":\"").unwrap() + 13;
        let flipped = if &l[4][at..=at] == "0" { "1" } else { "0" };
        l[4].replace_range(at..=at, flipped);
        let r = run(&l);
        let seqs: Vec<(u64, Option<u64>)> = r.breaks.iter().map(|b| (b.seq, b.successor)).collect();
        assert_eq!(seqs, vec![(4, Some(5)), (5, Some(6))]);
    }

    #[test]
    fn a_deleted_line_is_missing_and_an_inserted_one_is_found() {
        let l = chain(8);
        let mut gone = l.clone();
        gone.remove(3);
        let r = run(&gone);
        assert_eq!(r.breaks.len(), 1);
        assert_eq!(
            (r.breaks[0].seq, r.breaks[0].reason.as_str()),
            (3, "missing_lines")
        );
        assert_eq!(r.breaks[0].missing, vec![4]);
        let mut dup = l.clone();
        dup.insert(4, l[3].clone());
        let r = run(&dup);
        assert_eq!(r.breaks[0].reason, "inserted");
        let mut swapped = l.clone();
        swapped.swap(3, 4);
        assert_eq!(run(&swapped).status, Status::Broken);
    }

    #[test]
    fn editing_the_last_line_is_not_found_by_the_chain_alone() {
        // The limit of the design (the head and a pin close it); pinned here so it is not forgotten.
        let mut l = chain(6);
        l[5] = l[5].replace(r#""kind":"k""#, r#""kind":"x""#);
        assert_eq!(run(&l).status, Status::Ok);
    }

    #[test]
    fn a_torn_fragment_between_linking_lines_is_not_a_break_but_garbage_in_place_of_a_line_is() {
        let l = chain(6);
        let mut torn = l.clone();
        torn.insert(3, r#"{"ts":4,"kind":"k","se"#.into());
        let r = run(&torn);
        assert_eq!((r.status, r.torn), (Status::Ok, 1), "{r:?}");
        let mut replaced = l.clone();
        replaced[3] = "garbage".into();
        let r = run(&replaced);
        assert_eq!(r.status, Status::Broken);
        assert_eq!(r.breaks[0].reason, "missing_lines");
    }

    #[test]
    fn a_log_that_starts_mid_chain_says_so_and_is_still_checked() {
        let l = chain(10);
        let r = run(&l[4..]);
        assert!(!r.complete_from_start);
        assert_eq!(r.status, Status::Ok);
        let mut edited = l[4..].to_vec();
        edited[1] = edited[1].replace(r#""kind":"k""#, r#""kind":"x""#);
        assert_eq!(run(&edited).breaks[0].seq, 6);
    }

    /// Lines an older hostd appended, then the marker a newer one writes, then its own lines.
    fn with_older_segment(edit: bool) -> Vec<String> {
        let mut l = chain(3);
        let mut old: Vec<String> = (4..=6)
            .map(|i| format!(r#"{{"ts":{i},"kind":"k","seq":{i}}}"#))
            .collect();
        let digests: Vec<[u8; 32]> = old.iter().map(|x| line_digest(x)).collect();
        let sealed = serde_json::json!({"from_seq": 4, "to_seq": 6, "lines": 3, "sha256": seal_digest(&digests)});
        if edit {
            old[1] = old[1].replace(r#""kind":"k""#, r#""kind":"x""#);
        }
        let prev = hash_line(&old[2]);
        l.extend(old);
        let marker = format!(
            r#"{{"ts":7,"kind":"audit_chain_resumed","sealed":{sealed},"seq":7,"prev_hash":"{prev}"}}"#
        );
        let p = hash_line(&marker);
        l.push(marker);
        l.push(format!(
            r#"{{"ts":8,"kind":"k","seq":8,"prev_hash":"{p}"}}"#
        ));
        l
    }

    #[test]
    fn an_older_hostds_lines_are_a_named_segment_sealed_by_the_next_hostd() {
        let r = run(&with_older_segment(false));
        assert_eq!(r.status, Status::Ok, "{r:?}");
        let kinds: Vec<(&str, u64, u64, Option<u64>)> = r
            .segments
            .iter()
            .map(|s| (s.kind.as_str(), s.from_seq, s.to_seq, s.sealed_by))
            .collect();
        assert_eq!(
            kinds,
            vec![
                ("chained", 1, 3, None),
                ("unchained", 4, 6, Some(7)),
                ("chained", 7, 8, None)
            ]
        );
    }

    #[test]
    fn an_unchained_segment_nothing_seals_is_partial_not_a_failure_and_an_edit_inside_a_sealed_one_breaks()
     {
        let l = with_older_segment(false);
        let r = run(&l[..6]);
        assert_eq!(r.status, Status::Partial);
        assert_eq!(
            r.segments
                .last()
                .map(|s| (s.kind.as_str(), s.from_seq, s.to_seq)),
            Some(("unchained", 4, 6))
        );
        let r = run(&with_older_segment(true));
        assert_eq!(r.status, Status::Broken);
        assert!(
            r.breaks
                .iter()
                .any(|b| b.reason == "sealed_mismatch" && b.seq == 4),
            "{r:?}"
        );
    }

    #[test]
    fn a_pin_is_ok_changed_shorter_or_aged_out() {
        let pin = Pin {
            log: "crew".into(),
            seq: 10,
            hash: "a".repeat(64),
        };
        let same = Some(pin.hash.as_str());
        assert_eq!(pin_status(&pin, Some(1), Some(20), same), PinStatus::Ok);
        assert_eq!(
            pin_status(&pin, Some(1), Some(20), Some("b")),
            PinStatus::Changed
        );
        assert_eq!(pin_status(&pin, Some(1), Some(9), None), PinStatus::Shorter);
        assert_eq!(
            pin_status(&pin, Some(11), Some(30), None),
            PinStatus::AgedOut
        );
        assert_eq!(pin_status(&pin, None, None, None), PinStatus::NoLog);
    }

    // L2: a whole object with no `seq` is not a crash's fragment.
    #[test]
    fn a_whole_object_without_seq_after_numbered_lines_is_a_break_not_a_torn_write() {
        let mut l = chain(6);
        l.insert(3, r#"{"ts":9,"kind":"injected"}"#.into());
        let r = run(&l);
        assert_eq!(r.status, Status::Broken, "{r:?}");
        assert_eq!(r.breaks[0].reason, "unnumbered");
        assert_eq!(r.torn, 0);
    }

    // The phone log's lines from before the chain have no `seq`: the first marker seals them as seq 0.
    #[test]
    fn lines_with_no_seq_before_the_first_numbered_line_are_a_legacy_segment_a_marker_seals() {
        let old: Vec<String> = (0..3)
            .map(|i| format!(r#"{{"ts":{i},"cmd":"pair"}}"#))
            .collect();
        let digests: Vec<[u8; 32]> = old.iter().map(|x| line_digest(x)).collect();
        let sealed = serde_json::json!({"from_seq": 0, "to_seq": 0, "lines": 3, "sha256": seal_digest(&digests)});
        let marker = format!(
            r#"{{"ts":5,"kind":"audit_chain_started","sealed":{sealed},"seq":1,"prev_hash":"{}"}}"#,
            hash_line(&old[2])
        );
        let mut l = old.clone();
        l.push(marker);
        let r = run(&l);
        assert_eq!(r.status, Status::Ok, "{r:?}");
        assert!(r.complete_from_start);
        // Edit a legacy line: the seal no longer matches.
        l[1] = l[1].replace("pair", "unpair");
        assert_eq!(run(&l).status, Status::Broken);
        // Unsealed they are partial.
        assert_eq!(run(&old).status, Status::Partial);
    }

    // L5: a seal that covers only the end of an unchained run is not a full seal.
    #[test]
    fn a_seal_that_starts_after_its_segment_does_is_a_mismatch() {
        let mut l = chain(3);
        let old: Vec<String> = (4..=7)
            .map(|i| format!(r#"{{"ts":{i},"kind":"k","seq":{i}}}"#))
            .collect();
        let covered: Vec<[u8; 32]> = old[2..].iter().map(|x| line_digest(x)).collect();
        let sealed = serde_json::json!({"from_seq": 6, "to_seq": 7, "lines": 2, "sha256": seal_digest(&covered)});
        let prev = hash_line(&old[3]);
        l.extend(old);
        l.push(format!(
            r#"{{"ts":8,"kind":"audit_chain_resumed","sealed":{sealed},"seq":8,"prev_hash":"{prev}"}}"#
        ));
        let r = run(&l);
        assert_eq!(r.status, Status::Broken, "{r:?}");
        assert!(r.breaks.iter().any(|b| b.reason == "sealed_mismatch"));
    }

    // M2: the client decides from the lines, not from the server's word.
    #[test]
    fn a_proof_links_the_pinned_line_to_the_head_and_a_rewrite_that_re_chains_does_not() {
        let l = chain(12);
        let pin = Pin {
            log: "crew".into(),
            seq: 5,
            hash: hash_line(&l[4]),
        };
        let head = Head {
            seq: 12,
            hash: hash_line(&l[11]),
        };
        let proof: Vec<String> = l[4..].to_vec();
        assert_eq!(cp(&pin, &proof, false, &head), PinStatus::Ok);
        // A page the server says has more, that already reaches the head, is the whole proof.
        assert_eq!(cp(&pin, &proof, true, &head), PinStatus::Ok);
        // The log re-chained from line 3 with one field changed: every link is valid, the pinned line is not.
        let mut prev = hash_line(&l[1]);
        let mut forged: Vec<String> = vec![];
        for (i, line) in l[2..].iter().enumerate() {
            let mut e: Value = serde_json::from_str(line).unwrap();
            if i == 0 {
                e["kind"] = "x".into();
            }
            e["prev_hash"] = prev.clone().into();
            let t = e.to_string();
            prev = hash_line(&t);
            forged.push(t);
        }
        let fhead = Head {
            seq: 12,
            hash: prev,
        };
        assert_eq!(cp(&pin, &forged[2..], false, &fhead), PinStatus::Changed);
        // A proof that skips a line, or ends elsewhere than the signed head, is not a proof.
        let mut gap = proof.clone();
        gap.remove(2);
        assert_eq!(cp(&pin, &gap, false, &head), PinStatus::Changed);
        assert_eq!(cp(&pin, &proof[..4], false, &head), PinStatus::Changed);
        // Nothing to prove when the log did not move.
        let same = Head {
            seq: 5,
            hash: pin.hash.clone(),
        };
        assert_eq!(cp(&pin, &[], false, &same), PinStatus::Ok);
        assert_eq!(cp(&pin, &[], false, &head), PinStatus::Changed);
    }

    // N3: a proof longer than a page is read page by page, each page starting at the last line of the one before.
    #[test]
    fn a_long_proof_is_read_in_pages_and_a_page_that_makes_no_progress_is_too_long() {
        let l = chain(1000);
        let pin = Pin {
            log: "c".into(),
            seq: 1,
            hash: hash_line(&l[0]),
        };
        let head = Head {
            seq: 1000,
            hash: hash_line(&l[999]),
        };
        let page = PROOF_MAX_LINES;
        let mut at = pin.clone();
        let mut pages = 0;
        let status = loop {
            let from = (at.seq - 1) as usize;
            let end = (from + page).min(1000);
            pages += 1;
            match check_proof(&at, &l[from..end], end < 1000, &head) {
                Proof::Done(s) => break s,
                Proof::More(next) => at = next,
            }
        };
        assert_eq!((status, pages), (PinStatus::Ok, 3)); // lines 1-400, 400-799, 799-1000
        // A page that stops short and says there is more, but gets nowhere, is not a loop.
        assert_eq!(cp(&pin, &l[..1], true, &head), PinStatus::TooLong);
        assert_eq!(cp(&pin, &[], true, &head), PinStatus::TooLong);
        // R5-1: a short page that says there is more is no progress, however far it gets: a server that answers a
        // line or ten at a time must not be able to keep a pin from the tail.
        assert_eq!(cp(&pin, &l[..10], true, &head), PinStatus::TooLong);
        assert_eq!(cp(&pin, &l[..page - 1], true, &head), PinStatus::TooLong);
        // A forged page 2 is caught where it is, never "more".
        let mut bad = l[399..799].to_vec();
        bad[3] = bad[3].replace(r#""kind":"k""#, r#""kind":"x""#);
        let mid = Pin {
            log: "c".into(),
            seq: 400,
            hash: hash_line(&l[399]),
        };
        assert_eq!(cp(&mid, &bad, true, &head), PinStatus::Changed);
        // The log grew while the pages were read: lines after the head are not looked at.
        let grown = chain(1200);
        assert_eq!(cp(&pin, &grown, false, &head), PinStatus::Ok);
    }

    // L-a: after a chained line the link cannot be taken off.
    #[test]
    fn a_line_without_prev_hash_after_a_chained_pin_is_a_change_but_legacy_lines_after_a_legacy_pin_are_not()
     {
        let mut l = chain(6);
        let pin = Pin {
            log: "c".into(),
            seq: 2,
            hash: hash_line(&l[1]),
        };
        let mut v: Value = serde_json::from_str(&l[3]).unwrap();
        v.as_object_mut().unwrap().remove("prev_hash");
        l[3] = v.to_string();
        let head = Head {
            seq: 6,
            hash: hash_line(&l[5]),
        };
        assert_eq!(cp(&pin, &l[1..], false, &head), PinStatus::Changed);
        // A log an older hostd wrote: the pin is on a legacy line, and so are the ones after it.
        let old: Vec<String> = (1..=4)
            .map(|i| format!(r#"{{"ts":{i},"kind":"k","seq":{i}}}"#))
            .collect();
        let p = Pin {
            log: "c".into(),
            seq: 1,
            hash: hash_line(&old[0]),
        };
        let h = Head {
            seq: 4,
            hash: hash_line(&old[3]),
        };
        assert_eq!(cp(&p, &old, false, &h), PinStatus::Ok);
    }

    // N2: the pre-chain part of a log cannot be edited while verify says ok.
    #[test]
    fn a_log_whose_older_lines_lost_their_start_is_partial_not_ok_whatever_is_edited() {
        let old: Vec<String> = (1..=4)
            .map(|i| format!(r#"{{"ts":{i},"kind":"k","seq":{i}}}"#))
            .collect();
        let digests: Vec<[u8; 32]> = old.iter().map(|x| line_digest(x)).collect();
        let sealed = serde_json::json!({"from_seq": 1, "to_seq": 4, "lines": 4, "sha256": seal_digest(&digests)});
        let marker = format!(
            r#"{{"ts":5,"kind":"audit_chain_resumed","sealed":{sealed},"seq":5,"prev_hash":"{}"}}"#,
            hash_line(&old[3])
        );
        let mut whole = old.clone();
        whole.push(marker);
        assert_eq!(run(&whole).status, Status::Ok);
        // Line 1 removed, the rest edited: not ok.
        let mut cut: Vec<String> = whole[1..].to_vec();
        cut[1] = cut[1].replace(r#""kind":"k""#, r#""kind":"forged""#);
        let r = run(&cut);
        assert_ne!(r.status, Status::Ok, "{r:?}");
        assert!(
            r.segments
                .iter()
                .any(|s| s.kind == "unchained" && s.seal_unverifiable),
            "{r:?}"
        );
    }

    #[test]
    fn a_pin_the_server_left_out_or_gave_no_head_for_is_a_change_and_a_deleted_crewmate_needs_its_line()
     {
        let l = chain(4);
        let pin = Pin {
            log: "crew".into(),
            seq: 2,
            hash: hash_line(&l[1]),
        };
        let head = Head {
            seq: 4,
            hash: hash_line(&l[3]),
        };
        let done = |p: Proof| match p {
            Proof::Done(s) => s,
            Proof::More(_) => panic!(),
        };
        let ok = Some(PinStatus::Ok);
        assert_eq!(
            done(judge_pin(&pin, ok, Some(&head), &l[1..], false)),
            PinStatus::Ok
        );
        assert_eq!(
            done(judge_pin(&pin, None, Some(&head), &l[1..], false)),
            PinStatus::Changed
        );
        assert_eq!(
            done(judge_pin(&pin, ok, None, &l[1..], false)),
            PinStatus::Changed
        );
        // A server that says ok with no lines to show for it.
        assert_eq!(
            done(judge_pin(&pin, ok, Some(&head), &[], false)),
            PinStatus::Changed
        );
        assert_eq!(
            done(judge_pin(
                &pin,
                Some(PinStatus::AgedOut),
                Some(&head),
                &[],
                false
            )),
            PinStatus::AgedOut
        );
        assert_eq!(
            done(judge_pin(&pin, Some(PinStatus::NoLog), None, &[], false)),
            PinStatus::NoLog
        );
        let short = Head {
            seq: 1,
            hash: "0".repeat(64),
        };
        assert_eq!(
            done(judge_pin(&pin, ok, Some(&short), &[], false)),
            PinStatus::Shorter
        );
        let del = |id: &str, seq: u64, head: Value| {
            vec![json!({"kind":"crewmate_deleted","id":id,"seq":seq,"audit_head":head}).to_string()]
        };
        let pin = Pin {
            log: "crewmate:c1".into(),
            seq: 7,
            hash: "a".repeat(64),
        };
        // R3-2: a deletion counts for the pin only when it names the pinned line, or a later one, and is inside the
        // part of the crew log that was proven.
        let same = json!({"seq": 7, "hash": "a".repeat(64)});
        assert!(deleted_in(&del("c1", 3, same.clone()), "c1", &pin, 10));
        assert!(
            !deleted_in(&del("c2", 3, same.clone()), "c1", &pin, 10),
            "another crewmate"
        );
        assert!(
            !deleted_in(&del("c1", 11, same), "c1", &pin, 10),
            "after the head: never proven"
        );
        assert!(
            !deleted_in(
                &del("c1", 3, json!({"seq": 7, "hash": "b".repeat(64)})),
                "c1",
                &pin,
                10
            ),
            "same seq, another line"
        );
        assert!(
            !deleted_in(
                &del("c1", 3, json!({"seq": 6, "hash": "a".repeat(64)})),
                "c1",
                &pin,
                10
            ),
            "before the pin"
        );
        assert!(
            !deleted_in(&del("c1", 3, Value::Null), "c1", &pin, 10),
            "no last line named"
        );
        assert!(
            deleted_in(
                &del("c1", 3, json!({"seq": 9, "hash": "c".repeat(64)})),
                "c1",
                &pin,
                10
            ),
            "the log went on"
        );
    }

    // A marker that is the first line kept, its unchained lines rotated out: not broken, not ok.
    #[test]
    fn a_marker_as_the_first_line_kept_is_partial_not_broken() {
        let old: Vec<String> = (1..=3)
            .map(|i| format!(r#"{{"ts":{i},"kind":"k","seq":{i}}}"#))
            .collect();
        let digests: Vec<[u8; 32]> = old.iter().map(|x| line_digest(x)).collect();
        let sealed = serde_json::json!({"from_seq": 1, "to_seq": 3, "lines": 3, "sha256": seal_digest(&digests)});
        let marker = format!(
            r#"{{"ts":4,"kind":"audit_chain_started","sealed":{sealed},"seq":4,"prev_hash":"{}"}}"#,
            hash_line(&old[2])
        );
        let next = format!(
            r#"{{"ts":5,"kind":"k","seq":5,"prev_hash":"{}"}}"#,
            hash_line(&marker)
        );
        let r = run(&[marker, next]);
        assert_eq!(r.status, Status::Partial, "{r:?}");
        assert!(r.breaks.is_empty());
    }

    #[test]
    fn a_log_is_behind_after_a_few_syncs_a_day_or_a_gap_that_does_not_shrink() {
        assert!(!is_behind(1, 100, 110, 5000, None));
        assert!(!is_behind(2, 100, 110, 3000, Some(5000)), "shrinking");
        assert!(is_behind(2, 100, 110, 5000, Some(5000)), "not shrinking");
        assert!(is_behind(2, 100, 110, 6000, Some(5000)), "growing");
        assert!(is_behind(BEHIND_AFTER_SYNCS, 100, 110, 10, Some(5000)));
        assert!(is_behind(1, 100, 100 + BEHIND_AFTER_SECS + 1, 10, None));
    }

    #[test]
    fn only_the_deletions_inside_the_proven_part_are_kept() {
        let l: Vec<String> = [
            r#"{"kind":"crewmate_deleted","id":"a","seq":3,"audit_head":{"seq":2,"hash":"x"}}"#,
            r#"{"kind":"crewmate_deleted","id":"b","seq":9,"audit_head":{"seq":2,"hash":"x"}}"#,
            r#"{"kind":"crewmate_deleted","id":"c","seq":4}"#,
            r#"{"kind":"paused","seq":5}"#,
        ]
        .map(str::to_string)
        .into();
        let kept = proven_deletions(&l, 5);
        assert_eq!(kept.len(), 1);
        assert!(kept[0].contains(r#""id":"a""#));
    }
}
