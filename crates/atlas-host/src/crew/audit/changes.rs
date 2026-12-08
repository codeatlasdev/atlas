//! The audit lines about what shapes a crewmate's next task: its memory (`memory_changed`) and its profile
//! (`profile_changed`), and the digest a tool call's output leaves (`result_digest`).
//!
//! Memory is the one place a crewmate's agent writes something it reads again later, so a poisoned line there has
//! to be traceable to a task. hostd cannot watch the agent write (it owns the file), so it compares digests:
//! the owner's edits record themselves, and a task's end compares the file with what hostd last saw.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Audit;
use crate::crew::actor::Actor;
use crate::crew::store::Crewmate;

/// The SHA-256 of `text`, in hex: what the audit keeps of an output or a memory instead of the text.
pub(crate) fn digest(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

impl Audit {
    /// `memory_changed{task_id?, bytes, sha, actor}`: `text` is what `memory.md` holds now. The digest becomes what
    /// the next task is compared with.
    pub(crate) fn memory_changed(
        &self,
        crewmate: &str,
        task_id: Option<&str>,
        text: &str,
        actor: &Actor,
    ) {
        let sha = digest(text);
        let mut f = json!({"bytes": text.len(), "sha": sha, "actor": actor.to_value()});
        if let Some(t) = task_id {
            f["task_id"] = json!(t);
        }
        self.memory_seen.lock().insert(crewmate.to_string(), sha);
        self.record(Some(crewmate), "memory_changed", f);
    }

    /// A task starts: if hostd has not seen this crewmate's memory yet (a fresh start of hostd), what the file
    /// holds now is what the task is compared with.
    pub(crate) fn memory_baseline(&self, crewmate: &str) {
        let sha = digest(&self.store.read_memory(crewmate));
        self.memory_seen
            .lock()
            .entry(crewmate.to_string())
            .or_insert(sha);
    }

    /// A task ended: when `memory.md` is not what hostd last saw, the task changed it. With tasks running side by
    /// side, the first to end after the change is the one named.
    pub(crate) fn memory_after_task(&self, crewmate: &str, task_id: &str) {
        let text = self.store.read_memory(crewmate);
        let changed = self
            .memory_seen
            .lock()
            .get(crewmate)
            .is_some_and(|seen| *seen != digest(&text));
        if changed {
            self.memory_changed(crewmate, Some(task_id), &text, &Actor::agent(crewmate));
        }
    }

    /// `profile_changed{fields, by}`: the profile fields (`name`, `role`) that differ between `before` and
    /// `after`; nothing is recorded when none does.
    pub(crate) fn profile_changed(
        &self,
        crewmate: &str,
        before: &Crewmate,
        after: &Crewmate,
        by: &Actor,
    ) {
        let mut fields: Vec<&str> = vec![];
        if before.name != after.name {
            fields.push("name");
        }
        if before.role != after.role {
            fields.push("role");
        }
        if !fields.is_empty() {
            self.record(
                Some(crewmate),
                "profile_changed",
                json!({"fields": fields, "by": by.to_value()}),
            );
        }
    }
}

/// The digest of what a tool printed, as the hooks report it: a string as is, anything else as its JSON.
pub(crate) fn output_digest(output: &Value) -> Option<String> {
    match output {
        Value::Null => None,
        Value::String(s) => Some(digest(s)),
        other => Some(digest(&other.to_string())),
    }
}
