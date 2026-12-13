//! The owner's acceptance of a history or a signing key that no longer matched what their machine saw: one durable
//! line in the crew-wide log (`audit_history_accepted`, `audit_key_accepted`), so accepting never erases the evidence.
//! Only what is true is recorded: the log exists and the head the owner names is a line of it, the key is the one the
//! server signs with now.

use atlas_core::audit_chain::{Pin, PinStatus};
use serde_json::{Value, json};

use super::Audit;

/// Why an acceptance was not recorded.
pub(crate) enum Refused {
    /// The request does not describe something true.
    Invalid(&'static str),
    /// The signing key could not be read.
    Key(std::io::Error),
}

fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Audit {
    /// Record that `by` accepted: the head `new` of `log` instead of the line `pinned` they held, or (`key_id`) the key
    /// the server signs with.
    pub(crate) fn accept(
        &self,
        by: Value,
        log: &str,
        pinned: (u64, &str),
        new: (u64, &str),
        key_id: Option<&str>,
    ) -> Result<(), Refused> {
        if let Some(key_id) = key_id {
            let current = self.public_keys().map_err(Refused::Key)?.key_id;
            if key_id != current {
                return Err(Refused::Invalid("not the key this server signs with"));
            }
            self.record(
                None,
                "audit_key_accepted",
                json!({"by": by, "key_id": key_id}),
            );
            return Ok(());
        }
        if !hex64(pinned.1) || !hex64(new.1) {
            return Err(Refused::Invalid("two SHA-256 hashes"));
        }
        // A log that is gone (a deleted crewmate) is accepted by name: there is nothing of it to check. One the server
        // has must hold the head the owner names.
        match self.logs(None, true, true).iter().find(|l| l.id == log) {
            Some(l) => {
                let head = Pin {
                    log: log.to_string(),
                    seq: new.0,
                    hash: new.1.to_string(),
                };
                if self.pin_status(&l.path, &head) != PinStatus::Ok {
                    return Err(Refused::Invalid("not a line of that log"));
                }
            }
            // A log the server does not have is a crewmate that was deleted: the crew log must say so.
            None => {
                // Only the live and rotated files are read: a deletion old enough to be in an archive is not
                // something a client asks to accept by name here (it holds a pin for a log, and a pin whose log is
                // gone is decided by the proof, not by this record), and unpacking archives on every miss would let
                // a stranger's guess cost up to 100 MiB. (A `crewmate_deleted` line the owner was shown and accepts,
                // `accept_contradicted_many`, may have aged into an archive since: that path opens the one archive
                // that holds the line.)
                let id = log.strip_prefix("crewmate:").filter(|id| id.len() <= 100);
                let deleted =
                    id.is_some_and(|id| deletes(&self.lines_of(&self.path(None), false), id));
                if !deleted {
                    return Err(Refused::Invalid("not a log of this server"));
                }
            }
        }
        self.record(
            None,
            "audit_history_accepted",
            json!({
                "by": by,
                "log": log, "pinned_seq": pinned.0, "pinned_hash": pinned.1,
                "new_head": {"seq": new.0, "hash": new.1},
            }),
        );
        Ok(())
    }
}

/// A `crewmate_deleted` line the owner accepts: the `crewmate:<id>` log, the pin they hold of it and the line (`seq`,
/// hash).
pub(crate) type Contradicted<'a> = (&'a str, (u64, &'a str), (u64, &'a str));

impl Audit {
    /// Record that `by` accepted a `crewmate_deleted` line of the crew log (`line`: its `seq` and hash) for the crewmate
    /// of `log` (`crewmate:<id>`) whose log is still there. `pin` is the line of that log the owner's machine holds
    /// and has proven: it is both the old and the new head, so nothing of the log's history is replaced; a log the
    /// server has must hold it. Only what is true is recorded: the line exists, in the crew log, for that id.
    pub(crate) fn accept_contradicted(
        &self,
        by: Value,
        log: &str,
        pin: (u64, &str),
        line: (u64, &str),
    ) -> Result<(), Refused> {
        self.accept_contradicted_many(&by, &[(log, pin, line)])
            .remove(0)
    }

    /// [`Self::accept_contradicted`] for a list: the `crewmate_deleted` lines of the crew log are read once, and each
    /// line is recorded or refused on its own (the answers are in the order of `items`). A line older than the first
    /// one kept as text (it was listed, and has since rotated into an archive) is looked for in the one archive that
    /// holds its `seq`, unpacked once however many lines of it are asked (the caller is the owner, a call takes at most
    /// 100 lines, and a line inside the text window never opens an archive). A log the server does not have is
    /// recorded with `by_line` (no pin was checked); one it has must hold the pin.
    pub(crate) fn accept_contradicted_many(
        &self,
        by: &Value,
        items: &[Contradicted<'_>],
    ) -> Vec<Result<(), Refused>> {
        let crew_path = self.path(None);
        let text = self.lines_of(&crew_path, false);
        let window = text
            .iter()
            .find_map(|l| serde_json::from_str::<Value>(l).ok()?["seq"].as_u64())
            .unwrap_or(0);
        let mut deletions = deletion_lines(&text);
        let mut opened: Vec<u64> = vec![];
        let logs = self.logs(None, true, true);
        items
            .iter()
            .map(|&(log, pin, line)| {
                let id = log
                    .strip_prefix("crewmate:")
                    .filter(|id| super::super::store::groups::valid_id(id))
                    .ok_or(Refused::Invalid("not a crewmate log"))?;
                if !hex64(pin.1) || !hex64(line.1) {
                    return Err(Refused::Invalid("two SHA-256 hashes"));
                }
                let is_line = |d: &Deleted| d.id == id && d.seq == line.0 && d.hash == line.1;
                if !deletions.iter().any(is_line)
                    && line.0 < window
                    && let Some((first, lines)) = self.archive_holding(&crew_path, line.0)
                    && !opened.contains(&first)
                {
                    opened.push(first);
                    #[cfg(test)]
                    ARCHIVES_OPENED.with(|n| n.set(n.get() + 1));
                    deletions.extend(deletion_lines(&lines));
                }
                if !deletions.iter().any(is_line) {
                    return Err(Refused::Invalid("not a deletion line of the crew log"));
                }
                let live = logs.iter().find(|l| l.id == log);
                if let Some(l) = live {
                    let head = Pin {
                        log: log.to_string(),
                        seq: pin.0,
                        hash: pin.1.to_string(),
                    };
                    if self.pin_status(&l.path, &head) != PinStatus::Ok {
                        return Err(Refused::Invalid("not a line of that log"));
                    }
                }
                self.record(
                    None,
                    "audit_history_accepted",
                    json!({
                        "by": by,
                        "log": log, "reason": "contradicted",
                        "by_line": live.is_none(),
                        "pinned_seq": pin.0, "pinned_hash": pin.1,
                        "new_head": {"seq": pin.0, "hash": pin.1},
                        "deletion": {"seq": line.0, "hash": line.1},
                    }),
                );
                Ok(())
            })
            .collect()
    }
}

/// A `crewmate_deleted` line of the crew log: whom it names, its `seq` and the hash of the line.
struct Deleted {
    id: String,
    seq: u64,
    hash: String,
}

/// The `crewmate_deleted` lines among `lines` (each parsed once, and only those are hashed).
fn deletion_lines(lines: &[String]) -> Vec<Deleted> {
    lines
        .iter()
        .filter_map(|l| {
            let v = serde_json::from_str::<Value>(l).ok()?;
            (v["kind"] == "crewmate_deleted").then(|| Deleted {
                id: v["id"].as_str().unwrap_or_default().to_string(),
                seq: v["seq"].as_u64().unwrap_or(u64::MAX),
                hash: atlas_core::audit_chain::hash_line(l),
            })
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    /// How many archives `accept_contradicted_many` unpacked on this thread (a test reads it).
    pub(crate) static ARCHIVES_OPENED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether the crew log carries a `crewmate_deleted` line for `id`.
fn deletes(lines: &[String], id: &str) -> bool {
    lines.iter().any(|l| {
        serde_json::from_str::<Value>(l)
            .ok()
            .is_some_and(|v| v["kind"] == "crewmate_deleted" && v["id"] == id)
    })
}
