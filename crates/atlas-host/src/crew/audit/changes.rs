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
    /// The file that keeps the digest of a crewmate's memory as hostd last saw it, across restarts of hostd.
    fn digest_file(&self, crewmate: &str) -> std::path::PathBuf {
        self.store.crewmate_dir(crewmate).join("memory.sha256")
    }

    /// The digest hostd last saw of `crewmate`'s memory: in memory, else what the file says (a restart).
    fn seen(&self, crewmate: &str) -> Option<String> {
        if let Some(sha) = self.memory_seen.lock().get(crewmate) {
            return Some(sha.clone());
        }
        let sha = std::fs::read_to_string(self.digest_file(crewmate))
            .ok()?
            .trim()
            .to_string();
        (sha.len() == 64).then_some(sha)
    }

    fn remember(&self, crewmate: &str, sha: String) {
        // A failure only costs the comparison across the next restart: said, not raised.
        if let Err(e) = crate::paths::write_private(&self.digest_file(crewmate), sha.as_bytes()) {
            // i18n-ignore: log
            eprintln!("atlas crew: audit: cannot keep the memory digest of {crewmate}: {e}");
        }
        self.memory_seen.lock().insert(crewmate.to_string(), sha);
    }

    /// `memory_changed{task_id?, bytes, sha, actor}`: `text` is what `memory.md` holds now. The digest becomes what
    /// the next task is compared with.
    pub(crate) fn memory_changed(
        &self,
        crewmate: &str,
        task_id: Option<&str>,
        text: &str,
        actor: &Actor,
    ) {
        self.write_memory_line(crewmate, task_id, &[], false, text, actor);
    }

    fn write_memory_line(
        &self,
        crewmate: &str,
        task_id: Option<&str>,
        task_ids: &[String],
        unattributed: bool,
        text: &str,
        actor: &Actor,
    ) {
        let sha = digest(text);
        let mut f = json!({"bytes": text.len(), "sha": sha, "actor": actor.to_value()});
        if let Some(t) = task_id {
            f["task_id"] = json!(t);
        }
        if task_ids.len() > 1 {
            f["task_ids"] = json!(task_ids);
        }
        if unattributed {
            f["unattributed"] = json!(true);
        }
        self.remember(crewmate, sha);
        self.record(Some(crewmate), "memory_changed", f);
    }

    /// A task starts: if hostd has no digest of this crewmate's memory yet, what the file holds now is what the
    /// task is compared with (kept on disk, so a restart of hostd mid-task does not lose it).
    pub(crate) fn memory_baseline(&self, crewmate: &str) {
        if self.seen(crewmate).is_none() {
            self.remember(crewmate, digest(&self.store.read_memory(crewmate)));
        }
    }

    /// A task ended. `running`: the crewmate's tasks running now (the one that ended may be among them).
    ///
    /// - `memory.md` is not what hostd last saw: a task changed it. With tasks running side by side any of them may
    ///   have, so the line names the one that ended and all the others (`task_ids`).
    /// - hostd never saw the memory (a crewmate from before the digest, a task that ended without starting here) and
    ///   it has content: the line says so (`unattributed`), instead of adopting the content as the baseline.
    pub(crate) fn memory_after_task(&self, crewmate: &str, task_id: &str, running: &[String]) {
        let text = self.store.read_memory(crewmate);
        let sha = digest(&text);
        let seen = self.seen(crewmate);
        let unattributed = match &seen {
            Some(s) if *s == sha => return,
            Some(_) => false,
            None if text.is_empty() => {
                self.remember(crewmate, sha);
                return;
            }
            None => true,
        };
        let mut task_ids: Vec<String> = vec![task_id.to_string()];
        task_ids.extend(running.iter().filter(|t| *t != task_id).cloned());
        self.write_memory_line(
            crewmate,
            Some(task_id),
            &task_ids,
            unattributed,
            &text,
            &Actor::agent(crewmate),
        );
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
        // Too large for an event (`agents::shown`): the digest it carries is the one the whole would have had.
        marker if crate::agents::too_large(marker).is_some() => {
            crate::agents::too_large(marker).map(|(_, sha)| sha.to_string())
        }
        other => Some(digest(&other.to_string())),
    }
}
