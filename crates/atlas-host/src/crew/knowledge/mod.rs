//! Organization memory (R3, #699): knowledge records any crewmate of a scope may read, each with where it came from.
//! `memory.md` stays a crewmate's private scratch; this is what the crew, a team, a repository or one crewmate wants
//! kept, in `<hostd dir>/knowledge/<scope>.jsonl`, owned by hostd. Design:
//! `docs/architecture/crew-autonomous-organizations/organization-memory.md`.
//!
//! | module    | what it owns                                                                                    |
//! |-----------|-------------------------------------------------------------------------------------------------|
//! | `record`  | one record: its source, taint, state, and the rules for its text (bytes, secrets, line breaks)   |
//! | `scope`   | which scopes a crewmate is in (the one place R1's teams change), parsing, labels                |
//! | `store`   | the files: append, last version wins, compaction, the policy file                               |
//! | `policy`  | what an agent's record becomes per scope kind: active, pending, refused                         |
//! | `prompt`  | the block a task's prompt carries: chosen without a model, quoted, cut to a budget              |
//! | `agent`   | the three hook routes behind the MCP tools `knowledge_add`, `knowledge_search`, `knowledge_retract` |
//! | `owner`   | the owner's commands: list, add, update, decide, policy                                         |
//!
//! What makes it safe to share: an agent can only write what hostd attributes to a task (the token names the crewmate,
//! the pane key a running task of it, the run record the lineage and the taint); a record written under a stranger's
//! text is pending until the owner approves it and then reaches a prompt only as untrusted quoted text; every record is
//! data behind a sentence of hostd's, never an instruction; secrets are replaced before the text is stored and again
//! with the writer's secrets wherever it is read.

pub(crate) mod agent;
mod owner;
mod policy;
pub(crate) mod prompt;
mod record;
pub(crate) mod scope;
mod store;

pub(crate) use owner::handle;
// The coded failures, built for the wire contract test (`protocol::reply_errors_json_contract`).
#[cfg(test)]
pub(crate) use owner::{forbidden, full, not_found};
pub(crate) use store::Knowledge;

use record::Record;

use crate::server::Hub;

/// Longest text of a record, in **bytes**.
pub(crate) const MAX_TEXT: usize = 1500;
/// Records a scope holds that are not retracted or expired.
pub(crate) const MAX_LIVE: usize = 200;
/// Records one task may add.
pub(crate) const MAX_ADDS_PER_TASK: usize = 10;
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
