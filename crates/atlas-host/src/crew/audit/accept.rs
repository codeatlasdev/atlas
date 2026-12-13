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
                // something a client asks to accept by name (it holds a pin for a log, and a pin whose log is gone
                // is decided by the proof, not by this record), and unpacking archives on every miss would let a
                // stranger's guess cost up to 100 MiB.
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

    /// [`Self::accept_contradicted`] for a list: the crew log is read once, and each line is recorded or refused on its
    /// own (the answers are in the order of `items`). A line that is not in the live and rotated files is looked for in
    /// the archives, which are unpacked once for the whole call and only when a line asked for is missing (one that
    /// was listed and has since rotated into an archive must stay acceptable; the caller is the owner and a call takes
    /// at most 100 lines). A pin of `(0, 64 zeros)` is a line accepted without a pin (its log is gone): recorded with
    /// `by_line`, and refused while the server has the log.
    pub(crate) fn accept_contradicted_many(
        &self,
        by: &Value,
        items: &[Contradicted<'_>],
    ) -> Vec<Result<(), Refused>> {
        let crew_path = self.path(None);
        let mut crew = self.lines_of(&crew_path, false);
        let mut archived = false;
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
                if !crew.iter().any(|l| is_deletion_of(l, id, line)) && !archived {
                    archived = true;
                    crew = self.lines_of(&crew_path, true);
                }
                if !crew.iter().any(|l| is_deletion_of(l, id, line)) {
                    return Err(Refused::Invalid("not a deletion line of the crew log"));
                }
                if let Some(l) = logs.iter().find(|l| l.id == log) {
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
                        "by_line": pin.0 == 0 && pin.1.bytes().all(|b| b == b'0'),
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

/// Whether `l` is the line `line` (`seq`, hash) of the crew log saying `id` was deleted.
fn is_deletion_of(l: &str, id: &str, line: (u64, &str)) -> bool {
    serde_json::from_str::<Value>(l).ok().is_some_and(|v| {
        v["kind"] == "crewmate_deleted"
            && v["id"] == id
            && v["seq"].as_u64() == Some(line.0)
            && atlas_core::audit_chain::hash_line(l) == line.1
    })
}

/// Whether the crew log carries a `crewmate_deleted` line for `id`.
fn deletes(lines: &[String], id: &str) -> bool {
    lines.iter().any(|l| {
        serde_json::from_str::<Value>(l)
            .ok()
            .is_some_and(|v| v["kind"] == "crewmate_deleted" && v["id"] == id)
    })
}
