//! Organization memory (R3, #699): knowledge records any crewmate of a scope may read, each with where it came from.
//! `memory.md` stays a crewmate's private scratch; this is what the crew, a team, a repository or one crewmate wants
//! kept, in `<hostd dir>/knowledge/<scope>.jsonl`, owned by hostd. Design:
//! `docs/architecture/crew-autonomous-organizations/organization-memory.md`.
//!
//! | module    | what it owns                                                                                    |
//! |-----------|-------------------------------------------------------------------------------------------------|
//! | `record`  | one record: its source, taint, state, and the rules for its text (bytes, secrets, line breaks)   |
//! | `scope`   | which scopes a crewmate is in (its R1 team is one), parsing, labels                               |
//! | `store`   | the files: append, last version wins, compaction, the policy file                               |
//! | `policy`  | what an agent's record becomes per scope kind: active, pending, refused                         |
//! | `prompt`  | the block a task's prompt carries: chosen without a model, quoted, cut to a budget              |
//! | `conflict`| a record a writer says replaces another, and records of one scope that overlap (the owner's review) |
//! | `agent`   | the three hook routes behind the MCP tools `knowledge_add`, `knowledge_search`, `knowledge_retract` |
//! | `owner`   | the owner's commands: list, add, update, decide, policy                                         |
//!
//! What makes it safe to share: an agent can only write what hostd attributes to a task (the token names the crewmate,
//! the pane key a running task of it, the run record the lineage and the taint); a record written under a stranger's
//! text is pending until the owner approves it and then reaches a prompt only as untrusted quoted text; every record is
//! data behind a sentence of hostd's, never an instruction; secrets are replaced before the text is stored and again
//! with the writer's secrets wherever it is read.

pub(crate) mod agent;
mod conflict;
mod owner;
mod policy;
pub(crate) mod prompt;
mod record;
pub(crate) mod scope;
mod store;
pub(crate) mod taint;

pub(crate) use owner::handle;
// The coded failures, built for the wire contract test (`protocol::reply_errors_json_contract`).
#[cfg(test)]
pub(crate) use owner::{forbidden, full, not_found};
pub(crate) use store::Knowledge;

use record::{Decided, Record, SourceKind, Status, digest};

use crate::server::Hub;

/// Longest text of a record, in **bytes**.
pub(crate) const MAX_TEXT: usize = 1500;
/// Records a scope holds that crewmates read (active, not expired); pending ones do not count.
pub(crate) const MAX_LIVE: usize = 200;
/// Records one task may add, and one crewmate in a day (a forged pane key gets around the first).
pub(crate) const MAX_ADDS_PER_TASK: usize = 10;
pub(crate) const MAX_ADDS_PER_DAY: usize = 50;
/// Records of one writer that wait for the owner in one scope.
pub(crate) const MAX_PENDING_PER_WRITER: usize = 20;
/// A prompt's trusted block: entries and rendered bytes.
pub(crate) const PROMPT_RECORDS: usize = 24;
pub(crate) const PROMPT_BYTES: usize = 6000;
/// A prompt's block of approved records that carry a taint.
pub(crate) const UNTRUSTED_RECORDS: usize = 5;
pub(crate) const UNTRUSTED_BYTES: usize = 1500;
/// What one `knowledge_search` answers: records and bytes of text.
pub(crate) const SEARCH_RECORDS: usize = 20;
pub(crate) const SEARCH_BYTES: usize = 8000;

pub const NOT_FOUND: &str = "crew.knowledge.not_found";
pub const FULL: &str = "crew.knowledge.full";
pub const FORBIDDEN: &str = "crew.knowledge.forbidden";

/// The text of `r` as another reader may see it: the **writer's** secrets (and the hook token) replaced, now, not only when
/// it was written: a secret set after the record was recorded is covered. A record the owner wrote has no crewmate's
/// secrets, only the token.
pub(crate) fn shown_text(hub: &Hub, r: &Record) -> String {
    match r.writer() {
        Some(writer) => hub.crew.audit.scrubbed_full(writer, &r.text),
        None => hub.crew.audit.scrubbed_owner(&r.text),
    }
}

/// Why hostd set a record back to pending (`Decided::reason`; clients write their own sentence from it).
pub(crate) const WRITER_DELETED: &str = "writer_deleted";
pub(crate) const WRITER_MOVED: &str = "writer_moved";
/// Why a record was retracted by the record that replaced it (`conflict`).
pub(crate) const SUPERSEDED: &str = "superseded";

/// A record is scrubbed with its **writer's** secrets (and its group's) wherever it is read, but its stored text is the one
/// that stays on disk. So when those secrets are about to stop being applied, the stored text of what the writer wrote is
/// scrubbed one last time, now: when the writer is **deleted or moved** to another group (`reason` is set, and what it wrote
/// to a shared scope also goes back to pending for the owner to decide again, its own scope staying its own), and when a
/// **secret of it or of its group changes** (`reason` is `None`: only the text changes, so the value that is going away
/// never shows in clear). Call it **before** the secrets change, and, for a value that is new, after.
///
/// Every record is read again inside the one write that replaces it, and its current version is the one scrubbed; it is
/// skipped if it is gone or no longer the writer's: a record the owner deleted or rewrote meanwhile does not come back.
pub(crate) fn writer_removed(hub: &Hub, writer: &str, reason: &'static str) {
    rescrub(hub, writer, Some(reason));
}

/// [`writer_removed`] without the reset: a secret of `writer` (or of its group) changes.
pub(crate) fn secrets_changing(hub: &Hub, writer: &str) {
    rescrub(hub, writer, None);
}

/// The members of group `group_id` (a group secret changes).
pub(crate) fn group_secrets_changing(hub: &Hub, group_id: &str) {
    for member in hub
        .crew
        .store
        .group_members()
        .remove(group_id)
        .unwrap_or_default()
    {
        secrets_changing(hub, &member);
    }
}

#[cfg(test)]
type Hook = std::sync::Arc<dyn Fn() + Send + Sync>;
#[cfg(test)]
static TEST_AFTER_LISTING: crate::crew::test_scope::PerRuntime<Hook> =
    crate::crew::test_scope::PerRuntime::new();

/// Run `f` between the listing of a writer's records and their rewriting (`None` stops).
#[cfg(all(test, unix))]
pub(crate) fn set_test_after_listing(f: Option<impl Fn() + Send + Sync + 'static>) {
    TEST_AFTER_LISTING.set(f.map(|f| -> Hook { std::sync::Arc::new(f) }));
}

fn rescrub(hub: &Hub, writer: &str, reason: Option<&'static str>) {
    let now = crate::crew::now_s();
    let own = format!("crewmate:{writer}");
    let mine: Vec<Record> = hub
        .crew
        .knowledge
        .all()
        .into_iter()
        .filter(|r| r.source.kind == SourceKind::Agent && r.writer() == Some(writer))
        .collect();
    // A test changes the world here: after the records were listed and before any is rewritten.
    #[cfg(test)]
    if let Some(f) = TEST_AFTER_LISTING.get() {
        f();
    }
    for seen in mine {
        let Ok(scope) = scope::Scope::parse(&seen.scope) else {
            continue;
        };
        let shared = seen.scope != own;
        let changed = hub.crew.knowledge.write(|tx| {
            // Read again under the lock, and take the version that is there now: what is gone, or is no longer this
            // writer's (the owner rewrote it), is left alone; what the writer changed meanwhile is scrubbed as it is.
            let mut rec = tx.read(&scope).into_iter().find(|r| {
                r.id == seen.id && r.source.kind == SourceKind::Agent && r.writer() == Some(writer)
            })?;
            let text = hub.crew.audit.scrubbed_full(writer, &rec.text);
            let reset = reason.is_some() && shared && rec.status == Status::Active;
            if text == rec.text && !reset {
                return None;
            }
            if reset && let Some(reason) = reason {
                rec.decided = Some(Decided {
                    by: crate::crew::actor::Actor::system(reason, None),
                    ts: now,
                    reason: Some(reason.to_string()),
                    from: Some(Status::Active),
                });
                rec.status = Status::Pending;
            }
            rec.sha = digest(&text);
            rec.text = text;
            rec.rev += 1;
            rec.updated = now;
            // Rewritten, not appended: an older version of the record still holds the text that was not scrubbed.
            let stored = tx
                .remove(&scope, &rec.id)
                .and_then(|()| tx.append(&rec, now));
            match stored {
                Ok(()) => Some(rec),
                Err(e) => {
                    // i18n-ignore: log
                    eprintln!("atlas crew: knowledge: cannot rewrite {}: {e}", rec.id);
                    None
                }
            }
        });
        let Some(rec) = changed else { continue };
        let action = if reason.is_some() {
            "writer_removed"
        } else {
            "rescrubbed"
        };
        let actor = crate::crew::actor::Actor::system(reason.unwrap_or("secret_changed"), None);
        hub.crew.audit.record(
            None,
            "knowledge_changed",
            serde_json::json!({
                "id": rec.id, "scope": rec.scope, "action": action, "rev": rec.rev, "sha": rec.sha,
                "reason": reason, "crewmate": writer, "actor": actor.to_value(),
            }),
        );
        hub.broadcast(crate::crew::events::knowledge_changed(&rec.scope, &rec.id));
    }
}
