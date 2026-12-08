//! The record of a held approval (#688, A5): `approvals.jsonl` in the crewmate's directory, append-only, one JSON
//! object per line, written by hostd alone and flushed to disk (a decision about who may do what must survive a
//! power cut).
//!
//! A call that waits for a person leaves one `asked` line; how the wait ended leaves one more, `decided` (a person,
//! a policy rule, the mode or a grant answered) or `expired` (nobody answered in time, or hostd restarted and the
//! wait died with it). Every line repeats the fields of the request, so each one reads alone:
//!
//! ```text
//! {event, id, task, tool, action_hash, rule?, created_at, expires_at, decided_by?, decision?, reason?, reasked_of?}
//! ```
//!
//! `id` is the prompt's `req`; `rule` the policy rule that held the call; `decided_by` an [`Actor`]; `expires_at` when
//! the wait ends by itself (30 minutes after `created_at`).
//!
//! # The action hash
//!
//! `action_hash` binds an answer to the exact call that was shown: the first 32 hex characters (128 bits) of the
//! SHA-256 of, in this order,
//!
//! 1. `atlas.action.v1`;
//! 2. the tool name, lower-cased;
//! 3. the file paths the call names ([`paths_of`]), relative ones resolved against the work tree (`.` and `..`
//!    removed, nothing touched on disk), sorted and deduplicated;
//! 4. every other string the input holds and every argv list joined with spaces ([`commands_of`]), walking the
//!    objects with their keys sorted, so key order never changes it;
//! 5. the numbers, booleans and nulls of the input, each with its key path.
//!
//! Every field is separated by a NUL byte. It is computed once, when the call is held, and travels in the
//! `agent_approval` event; a client sends back the one it showed (`agent_approve {action_hash}`), and an answer
//! whose hash differs is refused with `crew.approval.stale` while the call keeps waiting.
//!
//! # After a restart
//!
//! A wait dies with hostd. At start every `asked` line without an end is closed with `expired` (`reason: "restart"`)
//! and remembered; when the resumed task makes the same call (same task, tool and hash) the new `asked` line carries
//! `reasked_of: <old id>` and the `approval_asked` audit line `reasked_after_restart: true`, so the owner sees "asked
//! again after a restart" and not an unexplained prompt.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::actor::Actor;
use super::approval::{commands_of, paths_of, resolve};
use super::hub::CrewHub;
use super::store::{CrewStore, jsonl, now_s};

pub(crate) const FILE: &str = "approvals.jsonl";
/// How long "allow for this task" lasts when the policy file does not say: 30 minutes, the length of a wait.
pub(crate) const TTL_DEFAULT_MIN: u32 = 30;
/// A file over this is cut back to its newest half: the record of old approvals is the audit's job.
const MAX_BYTES: u64 = 1024 * 1024;

/// The hash of the call, as the module docs define it. `work`: the work tree relative paths belong to.
pub(crate) fn action_hash(tool: &str, input: &Value, work: Option<&Path>) -> String {
    let mut h = Sha256::new();
    let mut field = |bytes: &[u8]| {
        h.update(bytes);
        h.update([0u8]);
    };
    field(b"atlas.action.v1");
    field(tool.to_ascii_lowercase().as_bytes());
    let raw = paths_of(input);
    let mut paths: Vec<String> = raw
        .iter()
        .map(|p| match work {
            Some(w) => resolve(w, p).to_string_lossy().into_owned(),
            None => p.clone(),
        })
        .collect();
    paths.sort();
    paths.dedup();
    for p in &paths {
        field(format!("path:{p}").as_bytes());
    }
    let sorted = sorted(input);
    let mut strings = vec![];
    // A path is in the hash normalized (above), not as typed: `./a.rs` and `a.rs` are the same file.
    commands_of(&sorted, &mut |s| {
        if !raw.iter().any(|p| p == s) {
            strings.push(s.to_string());
        }
    });
    for s in &strings {
        field(format!("str:{s}").as_bytes());
    }
    let mut scalars = vec![];
    scalars_of(&sorted, "", &mut scalars);
    for s in &scalars {
        field(format!("val:{s}").as_bytes());
    }
    hex::encode(&h.finalize()[..16])
}

/// `v` with the keys of every object in sorted order, whatever order `serde_json` keeps.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|k| (k.clone(), sorted(&o[k])))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// The numbers, booleans and nulls of `v` as `key.path=value` (an array index is `[n]`).
fn scalars_of(v: &Value, path: &str, out: &mut Vec<String>) {
    match v {
        Value::Object(o) => o
            .iter()
            .for_each(|(k, x)| scalars_of(x, &format!("{path}.{k}"), out)),
        Value::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, x)| scalars_of(x, &format!("{path}[{i}]"), out)),
        Value::String(_) => {}
        other => out.push(format!("{path}={other}")),
    }
}

/// What a held call is, as every line of its record repeats it.
pub(crate) struct Held<'a> {
    pub id: &'a str,
    pub task: &'a str,
    pub tool: &'a str,
    pub action_hash: &'a str,
    pub rule: Option<&'a str>,
    pub created_at: u64,
    pub expires_at: u64,
    /// The record of the same call a restart interrupted.
    pub reasked_of: Option<&'a str>,
}

impl Held<'_> {
    fn line(&self, event: &str) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("event".into(), event.into());
        m.insert("id".into(), self.id.into());
        m.insert("task".into(), self.task.into());
        m.insert("tool".into(), self.tool.into());
        m.insert("action_hash".into(), self.action_hash.into());
        if let Some(r) = self.rule {
            m.insert("rule".into(), r.into());
        }
        m.insert("created_at".into(), self.created_at.into());
        m.insert("expires_at".into(), self.expires_at.into());
        if let Some(o) = self.reasked_of {
            m.insert("reasked_of".into(), o.into());
        }
        m
    }
}

fn append(store: &CrewStore, crewmate: &str, line: Map<String, Value>) {
    let path = store.crewmate_dir(crewmate).join(FILE);
    let text = Value::Object(line).to_string();
    // A failure is logged, never raised: the record must not stop the work it records, nor fail silently.
    let res = std::fs::create_dir_all(store.crewmate_dir(crewmate))
        .and_then(|()| jsonl::append_line(&path, &text, true))
        .and_then(|len| {
            if len > MAX_BYTES {
                jsonl::trim_to_tail(&path, MAX_BYTES, MAX_BYTES / 2)?;
            }
            Ok(())
        });
    if let Err(e) = res {
        // i18n-ignore: log
        eprintln!("atlas crew: approvals: cannot record for {crewmate}: {e}");
    }
}

/// A call is held for a person.
pub(crate) fn asked(store: &CrewStore, crewmate: &str, held: &Held) {
    append(store, crewmate, held.line("asked"));
}

/// The wait ended with an answer: `decision` is `allow` or `deny`, `by` who or what decided.
pub(crate) fn decided(store: &CrewStore, crewmate: &str, held: &Held, decision: &str, by: &Actor) {
    let mut m = held.line("decided");
    m.insert("decision".into(), decision.into());
    m.insert("decided_by".into(), by.to_value());
    m.insert("decided_at".into(), now_s().into());
    append(store, crewmate, m);
}

/// The wait ended with no answer: `reason` is `timeout` or `restart`.
pub(crate) fn expired(store: &CrewStore, crewmate: &str, held: &Held, reason: &str) {
    let mut m = held.line("expired");
    m.insert("reason".into(), reason.into());
    m.insert(
        "decided_by".into(),
        if reason == "restart" {
            Actor::system("restart", None)
        } else {
            Actor::timeout()
        }
        .to_value(),
    );
    m.insert("decided_at".into(), now_s().into());
    append(store, crewmate, m);
}

/// Calls a restart interrupted, by (crewmate, task, tool, action hash): the id of their record.
pub(crate) type Interrupted = HashMap<(String, String, String, String), String>;

/// At hostd start: close every wait the last process left open and remember the calls to link a re-ask to.
pub(crate) fn sweep_at_start(crew: &CrewHub) -> Interrupted {
    let mut found = Interrupted::new();
    for c in crew.store.list_crewmates() {
        let lines: Vec<Value> = jsonl::read_lines(&crew.store.crewmate_dir(&c.id).join(FILE))
            .iter()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        let linked: HashSet<&str> = lines
            .iter()
            .filter_map(|l| l["reasked_of"].as_str())
            .collect();
        for l in lines.iter().filter(|l| l["event"] == "asked") {
            let (Some(id), Some(task), Some(tool), Some(hash)) = (
                l["id"].as_str(),
                l["task"].as_str(),
                l["tool"].as_str(),
                l["action_hash"].as_str(),
            ) else {
                continue;
            };
            // How the wait ended, if it did: an answer or a timeout is the end of it; so is a re-ask.
            let end = lines.iter().rev().find(|e| {
                e["id"] == id && matches!(e["event"].as_str(), Some("decided" | "expired"))
            });
            let interrupted = match end {
                None => false,
                Some(e) if e["event"] == "expired" && e["reason"] == "restart" => true,
                Some(_) => continue,
            };
            if linked.contains(id) {
                continue;
            }
            if !interrupted {
                let held = Held {
                    id,
                    task,
                    tool,
                    action_hash: hash,
                    rule: l["rule"].as_str(),
                    created_at: l["created_at"].as_u64().unwrap_or(0),
                    expires_at: l["expires_at"].as_u64().unwrap_or(0),
                    reasked_of: None,
                };
                expired(&crew.store, &c.id, &held, "restart");
            }
            found.insert(
                (c.id.clone(), task.into(), tool.into(), hash.into()),
                id.into(),
            );
        }
    }
    found
}

/// The event fields every `agent_approval` of a crewmate's pane carries (`AgentHub::open`).
pub(crate) fn event_fields(action_hash: &str, expires_at: u64, reasked_of: Option<&str>) -> Value {
    let mut v = json!({"action_hash": action_hash, "expires_at": expires_at});
    if let Some(old) = reasked_of {
        v["reasked_after_restart"] = true.into();
        v["reasked_of"] = old.into();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: &str = "/srv/crew/c1/work";

    fn hash(tool: &str, input: Value) -> String {
        action_hash(tool, &input, Some(Path::new(WORK)))
    }

    #[test]
    fn the_same_call_hashes_the_same_however_it_is_written() {
        let a = hash(
            "Edit",
            json!({"file_path": "src/a.rs", "old": "x", "new": "y", "replace_all": true}),
        );
        // Key order, a relative path against the work tree or an absolute one, the tool's case.
        let b = hash(
            "edit",
            json!({"replace_all": true, "new": "y", "old": "x", "file_path": "./src/../src/a.rs"}),
        );
        let c = hash(
            "Edit",
            json!({"new": "y", "file_path": format!("{WORK}/src/a.rs"), "old": "x", "replace_all": true}),
        );
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert_eq!(a.len(), 32);
        assert!(
            a.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "{a}"
        );
    }

    #[test]
    fn a_change_to_any_material_detail_changes_the_hash() {
        let base = json!({"file_path": "a.rs", "old": "x", "new": "y", "count": 1, "dry": false});
        let h = hash("Edit", base.clone());
        let changed = [
            (
                "the command text",
                hash(
                    "Edit",
                    json!({"file_path": "a.rs", "old": "x", "new": "z", "count": 1, "dry": false}),
                ),
            ),
            (
                "the file",
                hash(
                    "Edit",
                    json!({"file_path": "b.rs", "old": "x", "new": "y", "count": 1, "dry": false}),
                ),
            ),
            (
                "a number",
                hash(
                    "Edit",
                    json!({"file_path": "a.rs", "old": "x", "new": "y", "count": 2, "dry": false}),
                ),
            ),
            (
                "a boolean",
                hash(
                    "Edit",
                    json!({"file_path": "a.rs", "old": "x", "new": "y", "count": 1, "dry": true}),
                ),
            ),
            ("the tool", hash("Write", base.clone())),
            // Two values swapped between keys: the strings are the same, the call is not.
            (
                "which key holds what",
                hash(
                    "Edit",
                    json!({"file_path": "a.rs", "old": "y", "new": "x", "count": 1, "dry": false}),
                ),
            ),
            (
                "an extra argument",
                hash(
                    "Edit",
                    json!({"file_path": "a.rs", "old": "x", "new": "y", "count": 1, "dry": false, "extra": "1"}),
                ),
            ),
        ];
        for (what, other) in changed {
            assert_ne!(h, other, "{what} must change the hash");
        }
    }

    #[test]
    fn an_argv_list_is_the_command_it_runs() {
        let argv = hash("Bash", json!({"argv": ["rm", "-rf", "build"]}));
        assert_ne!(argv, hash("Bash", json!({"argv": ["rm", "-rf", "src"]})));
        // Where a path is relative to matters: the same words in another tree are another file.
        let here = action_hash(
            "Write",
            &json!({"file_path": "a.rs"}),
            Some(Path::new("/w/one")),
        );
        let there = action_hash(
            "Write",
            &json!({"file_path": "a.rs"}),
            Some(Path::new("/w/two")),
        );
        assert_ne!(here, there);
    }
}
