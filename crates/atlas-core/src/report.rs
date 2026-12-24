//! A private report: what a person saw go wrong, sent to CodeAtlas without a GitHub account. The preview and the send
//! build the same [`Report`] with [`build`], so what a person reads is what leaves. The receiving side is
//! `site/functions/api/report.ts`; `testdata/report/report.json` holds the shape both sides test against.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fs::{Mode, write_atomic};
use crate::outbound::{Outbound, Refusal};

/// The removable parts, in the order they are shown.
pub const PARTS: [&str; 7] = [
    "error",
    "environment",
    "stack",
    "app_log",
    "stderr_log",
    "host_log",
    "activity",
];
const MAX_PART: usize = 8 * 1024;
const MAX_NOTE: usize = 1000;
/// Seconds a sent report is remembered: the server's retention.
const REMEMBER_S: u64 = 90 * 24 * 3600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    pub text: String,
}

/// What a caller (the CLI, the app) has; [`build`] makes it safe to show and send.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Draft {
    /// `error`, `crash` or `manual`.
    pub kind: String,
    /// The error's fingerprint when the caller has one; computed from the parts otherwise.
    pub fingerprint: Option<String>,
    pub note: String,
    pub parts: Vec<Part>,
}

/// Exactly what is sent, except `key`: a random code made at send time that lets this machine delete the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub schema: u8,
    pub kind: String,
    pub fingerprint: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub channel: String,
    pub note: String,
    pub parts: Vec<Part>,
}

/// The request body. A struct, never a `serde_json::Value`: a map's key order depends on whether some crate of the
/// build turns on `preserve_order`, and the bytes sent are the bytes shown, then the key.
#[derive(Serialize)]
pub(crate) struct Wire<'a> {
    #[serde(flatten)]
    pub report: &'a Report,
    pub key: &'a str,
}

impl From<Report> for Draft {
    fn from(r: Report) -> Self {
        Draft {
            kind: r.kind,
            fingerprint: Some(r.fingerprint),
            note: r.note,
            parts: r.parts,
        }
    }
}

/// Redacted, without control characters (terminal escapes), at most `max` bytes. Logs keep their end.
fn clean(text: &str, max: usize, keep_end: bool) -> String {
    let mut s: String = crate::redact::redact(text)
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    s.truncate(s.trim_end().len());
    if s.len() <= max {
        return s;
    }
    if keep_end {
        let mut at = s.len() - max;
        while !s.is_char_boundary(at) {
            at += 1;
        }
        s.split_off(at)
    } else {
        let mut at = max;
        while !s.is_char_boundary(at) {
            at -= 1;
        }
        s.truncate(at);
        s
    }
}

/// 16 random bytes as hex: from the system's generator, never derived from the machine.
pub(crate) fn random_hex16() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut bytes)
        .map_err(|_| io::Error::other("no random numbers from the system"))?;
    Ok(hex::encode(bytes))
}

pub fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The report a draft stands for. `Err` says why there is nothing to send.
pub fn build(draft: &Draft) -> Result<Report, String> {
    let kind = match draft.kind.as_str() {
        "error" | "crash" | "manual" => draft.kind.clone(),
        other => return Err(format!("unknown report kind {other:?}")),
    };
    if let Some(p) = draft.parts.iter().find(|p| !PARTS.contains(&p.id.as_str())) {
        return Err(format!("unknown report part {:?}", p.id));
    }
    let note = clean(draft.note.trim(), MAX_NOTE, false);
    let parts: Vec<Part> = PARTS
        .iter()
        .filter_map(|id| {
            let p = draft.parts.iter().find(|p| p.id == *id)?;
            let text = clean(&p.text, MAX_PART, id.ends_with("_log") || *id == "activity");
            (!text.trim().is_empty()).then(|| Part {
                id: p.id.clone(),
                text,
            })
        })
        .collect();
    if note.is_empty() && parts.is_empty() {
        return Err("nothing to send".to_string());
    }
    let of = |id: &str| {
        parts
            .iter()
            .find(|p| p.id == id)
            .map_or("", |p| p.text.as_str())
    };
    // What names the bug: the error, else the person's own sentence (all of it, not only its first line).
    let sentence = note.replace('\n', " ");
    let message = match of("error") {
        "" => sentence.as_str(),
        error => error,
    };
    if message.is_empty() {
        return Err("say what happened in one sentence".to_string());
    }
    let fingerprint = draft
        .fingerprint
        .clone()
        .filter(|f| is_hex(f, 16))
        .unwrap_or_else(|| crate::fingerprint::fingerprint(message, of("stack")));
    let info = crate::buildinfo::current();
    Ok(Report {
        schema: 1,
        kind,
        fingerprint,
        version: info.version.clone(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        channel: info.channel.clone(),
        note,
        parts,
    })
}

/// One report this machine sent or tried to send, by fingerprint.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sent {
    /// `None`: the answer never arrived; a retry uses the same key and gets the same number.
    pub number: Option<u64>,
    pub key: String,
    pub at: u64,
}

fn folder(home: &Path) -> PathBuf {
    home.join("reports")
}

/// The reports this machine remembers.
pub fn ledger(home: &Path, now: u64) -> BTreeMap<String, Sent> {
    let mut all: BTreeMap<String, Sent> = std::fs::read(folder(home).join("sent.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    all.retain(|_, s| now.saturating_sub(s.at) < REMEMBER_S);
    all
}

fn save_ledger(home: &Path, all: &BTreeMap<String, Sent>) -> io::Result<()> {
    std::fs::create_dir_all(folder(home))?;
    write_atomic(
        &folder(home).join("sent.json"),
        &serde_json::to_vec_pretty(all)?,
        Mode::OwnerOnly,
    )
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Sent {
        number: u64,
    },
    /// This error was already reported from this machine; nothing was sent.
    Already {
        number: u64,
    },
    /// Nothing was accepted; the report is in `saved`.
    NotSent {
        why: Refusal,
        saved: PathBuf,
    },
}

/// Send `report`, once per fingerprint.
pub fn send(home: &Path, out: &Outbound, report: &Report, now: u64) -> io::Result<Outcome> {
    let mut all = ledger(home, now);
    let known = all.get(&report.fingerprint).cloned();
    if let Some(number) = known.as_ref().and_then(|s| s.number) {
        return Ok(Outcome::Already { number });
    }
    let file = folder(home).join(format!("{}.json", report.fingerprint));
    let why = if out.available() {
        let entry = match known {
            Some(s) => s,
            None => Sent {
                number: None,
                key: random_hex16()?,
                at: now,
            },
        };
        let key = entry.key.clone();
        all.insert(report.fingerprint.clone(), entry);
        // Before the request: if the answer is lost, the retry carries the same key.
        save_ledger(home, &all)?;
        let body = serde_json::to_string(&Wire { report, key: &key })?;
        let answer = out.send("POST", "report", &body).and_then(|answer| {
            serde_json::from_str::<serde_json::Value>(&answer)
                .ok()
                .and_then(|v| v["number"].as_u64())
                .ok_or(Refusal::Offline)
        });
        match answer {
            Ok(number) => {
                if let Some(s) = all.get_mut(&report.fingerprint) {
                    s.number = Some(number);
                }
                save_ledger(home, &all)?;
                let _ = std::fs::remove_file(file);
                return Ok(Outcome::Sent { number });
            }
            Err(why) => why,
        }
    } else {
        Refusal::Disabled
    };
    std::fs::create_dir_all(folder(home))?;
    write_atomic(&file, &serde_json::to_vec_pretty(report)?, Mode::OwnerOnly)?;
    Ok(Outcome::NotSent { why, saved: file })
}

/// Delete report `number` from the server. `Ok(false)`: this machine did not send that number.
pub fn delete(
    home: &Path,
    out: &Outbound,
    number: u64,
    now: u64,
) -> io::Result<Result<bool, Refusal>> {
    let mut all = ledger(home, now);
    let Some((fingerprint, key)) = all
        .iter()
        .find(|(_, s)| s.number == Some(number))
        .map(|(f, s)| (f.clone(), s.key.clone()))
    else {
        return Ok(Ok(false));
    };
    let body = serde_json::json!({ "number": number, "key": key }).to_string();
    if let Err(why) = out.send("DELETE", "report", &body) {
        return Ok(Err(why));
    }
    all.remove(&fingerprint);
    save_ledger(home, &all)?;
    Ok(Ok(true))
}

#[cfg(test)]
pub(crate) mod tests;
