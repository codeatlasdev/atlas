//! The tool-call journal of a task (D2 of the crew roadmap, #689): what each tool call a task made was, whether it
//! has ended, and for the calls that act outside the work tree (`git push`, `gh pr create`, `curl -X POST` ...)
//! enough to know after a crash whether they may already have happened.
//!
//! One file per task, `<hostd dir>/crew/<crewmate>/runs/<task>.jsonl`, apart from `tasks.jsonl` (an older hostd
//! that compacts that file never drops this one). It is append-only and folded when read ([`fold`]); three lines:
//!
//! ```text
//! {"ev":"start","call_id":"toolu_01","tool":"Bash","class":"external","input_hash":"9f2c...","started_at":1700000000,
//!  "action":"gh_pr_create","summary":"gh pr create --title Fix --body ..."}
//! {"ev":"end","call_id":"toolu_01","ended_at":1700000007,"ok":true,"result_digest":"sha256:ab12cd34ef56:212"}
//! {"ev":"settle","call_id":"toolu_01","at":1700000100,"outcome":"checked"}
//! ```
//!
//! `start` is written when the call is about to run (a terminal agent's `pre_tool_use` hook, a headless engine's
//! `tool_use` or `tool_execution_start` event) and `end` when it ended; the two arrive through one function
//! ([`feed`]), for every engine. `class` is `read`, `write` or `external` ([`classify`]); `action` names an
//! external call's kind of action, and `summary` is its command (secrets scrubbed, one line, bounded). An external
//! call is flushed to disk on both lines.
//!
//! A call with a `start` and no `end` was **uncertain** when hostd stopped: the agent died inside it. On the next
//! run of the task ([`recovery`]) the prompt lists each external one with the instruction to check before repeating
//! it, and a call with no known way to check parks the task on a card for the owner. `settle` records that this
//! was done, so the next restart does not list the call again.
//!
//! Lines this hostd does not know (a newer one's) are skipped when folding and left in the file.

pub(crate) mod classify;
pub(crate) mod feed;
pub(crate) mod recovery;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::crew::store::{CrewStore, now_s};
use classify::Kind;

/// What a call is for recovery. Ordered: a policy label can only raise the class of a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Class {
    /// Only looks: a read tool, a command line of read-only programs.
    Read,
    /// Changes the work tree or runs a program.
    Write,
    /// Acts outside the work tree (a push, a pull request, an HTTP write, a deploy): repeating it may do it twice.
    External,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
enum Line {
    Start {
        call_id: String,
        tool: String,
        class: Class,
        input_hash: String,
        started_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        action: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    End {
        call_id: String,
        ended_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result_digest: Option<String>,
    },
    Settle {
        call_id: String,
        at: u64,
        outcome: String,
    },
}

/// A call of the journal, its lines folded.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Call {
    pub call_id: String,
    pub tool: String,
    pub class: Class,
    pub input_hash: String,
    pub started_at: u64,
    pub ended_at: Option<u64>,
    pub ok: Option<bool>,
    pub result_digest: Option<String>,
    pub action: Option<String>,
    pub summary: Option<String>,
    /// How a recovery settled a call that never ended: [`HAPPENED`], [`NOT_HAPPENED`] (the owner's word) or
    /// [`CHECKED`] (the agent was told to check).
    pub settled: Option<String>,
}

/// The owner says the call did take effect: it must not be repeated.
pub(crate) const HAPPENED: &str = "happened";
/// The owner says the call did not take effect: it may be done again.
pub(crate) const NOT_HAPPENED: &str = "not_happened";
/// The agent was told that the call is uncertain and to check before repeating it.
pub(crate) const CHECKED: &str = "checked";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum State {
    /// It ended.
    Done,
    /// Started, never ended, not settled: uncertain.
    Open,
    /// Started, never ended, and a recovery dealt with it: the outcome as recorded.
    Settled(String),
}

impl Call {
    pub(crate) fn state(&self) -> State {
        match (&self.ended_at, &self.settled) {
            (Some(_), _) => State::Done,
            (None, Some(o)) => State::Settled(o.clone()),
            (None, None) => State::Open,
        }
    }

    pub(crate) fn external(&self) -> bool {
        self.class == Class::External
    }
}

/// The calls of a journal, in the order they started. A line that does not parse is skipped; an `end` or a `settle`
/// of a call that has no `start` is skipped (the start was never written); a call id started twice is one call.
pub(crate) fn fold(lines: &[String]) -> Vec<Call> {
    let mut calls: Vec<Call> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    for line in lines {
        let Ok(l) = serde_json::from_str::<Line>(line) else {
            continue;
        };
        match l {
            Line::Start {
                call_id,
                tool,
                class,
                input_hash,
                started_at,
                action,
                summary,
            } => {
                if let Some(&i) = at.get(&call_id) {
                    // A duplicate id is kept as one call only while it is still open (a post arriving
                    // after a restart via `finished`). If it already ended or settled, it is a new turn's
                    // call that happens to reuse the same id (codex's per-process `item_0`, `item_1`…):
                    // start a fresh call rather than silently treating it as done.
                    if calls[i].ended_at.is_none() && calls[i].settled.is_none() {
                        continue;
                    }
                    // Remove the stale mapping so the new call gets its own slot.
                    at.remove(&call_id);
                }
                at.insert(call_id.clone(), calls.len());
                calls.push(Call {
                    call_id,
                    tool,
                    class,
                    input_hash,
                    started_at,
                    ended_at: None,
                    ok: None,
                    result_digest: None,
                    action,
                    summary,
                    settled: None,
                });
            }
            Line::End {
                call_id,
                ended_at,
                ok,
                result_digest,
            } => {
                if let Some(c) = at.get(&call_id).map(|i| &mut calls[*i]) {
                    c.ended_at = Some(ended_at);
                    c.ok = ok;
                    c.result_digest = result_digest;
                }
            }
            Line::Settle {
                call_id, outcome, ..
            } => {
                if let Some(c) = at.get(&call_id).map(|i| &mut calls[*i]) {
                    c.settled = Some(outcome);
                }
            }
        }
    }
    calls
}

/// The journal of a task as the store has it, folded.
pub(crate) fn read(store: &CrewStore, crewmate_id: &str, task_id: &str) -> Vec<Call> {
    fold(&store.read_journal(crewmate_id, task_id))
}

/// A hash of `text`, short: enough to tell two inputs apart in a journal, not to recover one.
fn short_hash(text: &[u8]) -> String {
    Sha256::digest(text)
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `sha256:<12 hex>:<bytes>` of what a call printed: a way to tell two results apart without keeping the output.
fn digest(output: &str) -> String {
    format!(
        "sha256:{}:{}",
        &short_hash(output.as_bytes())[..12],
        output.len()
    )
}

struct Pending {
    call_id: String,
    tool: String,
    external: bool,
    started: std::time::Instant,
    /// The line a person reads for the call (`run_events::summary`), kept for the event that ends it.
    summary: Option<String>,
}

/// A call [`Journal::end`] closed: what its `tool_ended` event says.
pub(crate) struct Ended {
    pub call_id: String,
    pub tool: String,
    pub duration_ms: u64,
    pub summary: Option<String>,
}

/// The writer: remembers, per task, the calls that started and have not ended, to pair an end with its start when
/// the hook does not carry the call's id (omp's, before its extension reports one).
#[derive(Default)]
pub(crate) struct Journal {
    pending: Mutex<HashMap<String, Vec<Pending>>>,
    seq: AtomicU64,
}

/// Which task a line is for.
#[derive(Clone, Copy)]
pub(crate) struct Of<'a> {
    pub crewmate: &'a str,
    pub task: &'a str,
}

impl Journal {
    fn new_id(&self) -> String {
        let n = self.seq.fetch_add(1, Ordering::Relaxed);
        format!("j{}-{n}", &crate::paths::new_id()[..8])
    }

    fn write(&self, store: &CrewStore, of: Of, lines: &[Line], external: bool) {
        let text: Vec<String> = lines
            .iter()
            .filter_map(|l| serde_json::to_string(l).ok())
            .collect();
        let refs: Vec<&str> = text.iter().map(String::as_str).collect();
        if let Err(e) = store.append_journal(of.crewmate, of.task, &refs, external, external) {
            // The journal must not stop the work it records, but it must not fail silently either.
            // i18n-ignore: log
            eprintln!(
                "atlas crew: crewmate {} task {}: cannot write the tool-call journal: {e}",
                of.crewmate, of.task
            );
        }
    }

    fn start_line(id: &str, tool: &str, input: &Value, kind: &Kind) -> Line {
        Line::Start {
            call_id: id.to_string(),
            tool: tool.to_string(),
            class: kind.class,
            input_hash: short_hash(input.to_string().as_bytes()),
            started_at: now_s(),
            action: kind.action.map(str::to_string),
            summary: kind.summary.clone(),
        }
    }

    fn end_line(id: &str, ok: Option<bool>, output: Option<&str>) -> Line {
        Line::End {
            call_id: id.to_string(),
            ended_at: now_s(),
            ok,
            result_digest: output.filter(|o| !o.is_empty()).map(digest),
        }
    }

    /// The call is about to run. `id` is the engine's own id for it, when it has one. Returns the id the journal
    /// uses.
    pub(crate) fn start(
        &self,
        store: &CrewStore,
        of: Of,
        id: Option<&str>,
        tool: &str,
        input: &Value,
        kind: &Kind,
    ) -> String {
        let id = id
            .filter(|i| !i.is_empty())
            .map_or_else(|| self.new_id(), str::to_string);
        let external = kind.class == Class::External;
        self.pending
            .lock()
            .entry(of.task.to_string())
            .or_default()
            .push(Pending {
                call_id: id.clone(),
                tool: tool.to_string(),
                external,
                started: std::time::Instant::now(),
                summary: None,
            });
        self.write(
            store,
            of,
            &[Self::start_line(&id, tool, input, kind)],
            external,
        );
        id
    }

    /// Remember the line a person reads for the open call `id` of `task_id`, for the event that will end it.
    pub(crate) fn describe(&self, task_id: &str, id: &str, summary: Option<String>) {
        if let Some(p) = self
            .pending
            .lock()
            .get_mut(task_id)
            .and_then(|l| l.iter_mut().find(|p| p.call_id == id))
        {
            p.summary = summary;
        }
    }

    /// A call ended. It is the one with this `id`, else the oldest call of `tool` that has not ended. An end that
    /// matches no start (the start was never seen) is dropped: there is nothing it could settle. Returns the call it
    /// closed.
    pub(crate) fn end(
        &self,
        store: &CrewStore,
        of: Of,
        id: Option<&str>,
        tool: &str,
        ok: Option<bool>,
        output: Option<&str>,
    ) -> Option<Ended> {
        let found = {
            let mut map = self.pending.lock();
            let list = map.get_mut(of.task)?;
            Self::find(list, id, tool).map(|i| list.remove(i))
        };
        let p = found?;
        self.write(
            store,
            of,
            &[Self::end_line(&p.call_id, ok, output)],
            p.external,
        );
        Some(Ended {
            call_id: p.call_id,
            tool: p.tool,
            duration_ms: p.started.elapsed().as_millis() as u64,
            summary: p.summary,
        })
    }

    /// Whether the call is one the journal saw start and that has not ended.
    pub(crate) fn is_open(&self, task_id: &str, id: Option<&str>, tool: &str) -> bool {
        self.pending
            .lock()
            .get(task_id)
            .is_some_and(|l| Self::find(l, id, tool).is_some())
    }

    /// The call an end is for: the one with this id, else the newest call of `tool` that has not ended (a stream
    /// that does not name calls ends them in the order they run, one at a time).
    fn find(list: &[Pending], id: Option<&str>, tool: &str) -> Option<usize> {
        match id {
            // Named: use only the matching id; never fall back to the tool name when an id was given
            // but did not match (an unmatched named end must not close a different call of the same tool).
            Some(i) => list.iter().position(|p| p.call_id == i),
            // Unnamed: the newest call of that tool that has not ended (a stream that names calls in order).
            None => list.iter().rposition(|p| p.tool.eq_ignore_ascii_case(tool)),
        }
    }

    /// A call that is already over when it is first heard of (a stream that reports start and end together, or whose
    /// start was not seen): its start and end, together.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn finished(
        &self,
        store: &CrewStore,
        of: Of,
        id: Option<&str>,
        tool: &str,
        input: &Value,
        kind: &Kind,
        (ok, output): (Option<bool>, &str),
    ) -> String {
        let id = id
            .filter(|i| !i.is_empty())
            .map_or_else(|| self.new_id(), str::to_string);
        self.write(
            store,
            of,
            &[
                Self::start_line(&id, tool, input, kind),
                Self::end_line(&id, ok, Some(output)),
            ],
            kind.class == Class::External,
        );
        id
    }

    /// Mark `calls` of a task as dealt with by a recovery, with `outcome` ([`HAPPENED`], [`NOT_HAPPENED`],
    /// [`CHECKED`]).
    pub(crate) fn settle(&self, store: &CrewStore, of: Of, calls: &[&str], outcome: &str) {
        let lines: Vec<Line> = calls
            .iter()
            .map(|c| Line::Settle {
                call_id: (*c).to_string(),
                at: now_s(),
                outcome: outcome.to_string(),
            })
            .collect();
        if !lines.is_empty() {
            self.write(store, of, &lines, true);
        }
    }

    /// A new run of the task starts: the calls the last one had open are not running any more.
    pub(crate) fn forget(&self, task_id: &str) {
        self.pending.lock().remove(task_id);
    }
}
