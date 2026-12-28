//! The projection of a task's `crew_run` events (N2, `crew::run_events`) onto AG-UI 1.0 (R10, #707): what an AG-UI
//! client is sent about a crewmate's run. A fold over the events, one at a time, with the little it needs from the
//! task's record at a run's start and end ([`Source`]): so the same events always give the same stream, and the
//! tests of the stream (the lifecycle verifier, the schema, the official client) are tests of this function.
//!
//! | `crew_run` event                         | AG-UI                                                              |
//! |------------------------------------------|--------------------------------------------------------------------|
//! | `phase running` (a run is not open)      | `RUN_STARTED {parentRunId?}`                                       |
//! | `tool_started`                           | `TOOL_CALL_START`, `TOOL_CALL_ARGS {"summary"}`, `TOOL_CALL_END`   |
//! | `tool_ended`                             | `TOOL_CALL_RESULT` (`ok`, `failed`, `ended`)                       |
//! | `approval_held` / `approval_resolved`    | `ACTIVITY_SNAPSHOT dev.atlas.approval`: the state, never the call  |
//! | `phase waiting` on a call, question, child | `ACTIVITY_SNAPSHOT dev.atlas.task`; the run stays open           |
//! | `phase waiting` on a card                | `RUN_FINISHED {outcome: interrupt}`                                |
//! | `crew_text` chunks of the reply          | `TEXT_MESSAGE_START`, `_CONTENT` per chunk, `_END`                 |
//! | `text` (the settled reply)               | the end of the open message; a whole message when none streamed    |
//! | `phase running` after a wait             | `ACTIVITY_SNAPSHOT dev.atlas.task {state: running}`                |
//! | `phase done`                             | `RUN_FINISHED {outcome: success, usage}`                           |
//! | `phase failed`                           | `RUN_ERROR`                                                        |
//! | `phase cancelled`                        | `RUN_FINISHED {outcome: cancelled}`                                |
//!
//! | `message`, `reasoning`, `child`, `plan`, `retrying`, `stalled`, `notice`, `context` | [`chat`] |
//!
//! What never leaves: a call's input or output (only its 80-character summary, scrubbed again here), the tool or the
//! request id of a held call, who decided it, the text of any card hostd alone may answer (a secret card is an
//! interrupt with a fixed message and no schema), a hook payload, `rawEvent`. Every optional field is absent, never
//! `null`; hostd's own extras ride in `metadata["dev.atlas"]` or an activity of a `dev.atlas.*` type, because a
//! conforming consumer strips unknown properties.

mod chat;

use std::collections::HashMap;

use serde_json::{Value, json};

use super::types::{
    Body, Content, Event, Interrupt, Outcome, PROTOCOL_VERSION, TextRole, TokenUsage, ToolRole,
};
use crate::crew::store::UsageRecord;
use crate::crew::stream::Chunk;

/// What the projection reads of the task's record, when it needs it.
pub(crate) trait Source {
    /// The first run id of the task this one descends from (a chained or delegated task).
    fn parent_run(&self) -> Option<String>;
    /// The settled record: read when a run ends, not before.
    fn settled(&self) -> Settled;
    /// The crewmate's secrets replaced, as the audit stores a string.
    fn scrub(&self, text: &str) -> String;
}

/// The part of a task's record a run's ending needs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Settled {
    pub usage: Option<UsageRecord>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    /// The card the task is parked on, when it is.
    pub card: Option<Card>,
}

/// A card, as far as an AG-UI client may know it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Card {
    Choose {
        question: String,
        options: Vec<String>,
    },
    Input {
        label: String,
    },
    /// Every other card: what only the owner may answer in Atlas.
    Owner,
}

/// The longest error text a stream carries.
const MAX_ERROR: usize = 500;

/// The fixed text of an interrupt only the owner may answer.
pub(crate) const OWNER_MESSAGE: &str =
    "This task waits for something only its owner can give in Atlas.";

pub(crate) const OWNER_REASON: &str = "dev.atlas.owner_action";

/// The id of the interrupt a parked card becomes.
pub(crate) fn card_id(task_id: &str) -> String {
    format!("card:{task_id}")
}

/// The run id of the `n`th run of a task: the task's own id for the first, `<task>.<n>` after a card was answered.
pub(crate) fn run_id(task_id: &str, n: u32) -> String {
    if n <= 1 {
        task_id.to_string()
    } else {
        format!("{task_id}.{n}")
    }
}

pub(crate) struct Projector {
    thread_id: String,
    task_id: String,
    runs: u32,
    open: bool,
    /// Calls started and not answered: answered `unfinished` before the run closes.
    calls: Vec<String>,
    /// The activity message of each held call, by request id.
    approvals: HashMap<String, String>,
    /// The task's activity says `waiting`: a `running` that follows says it is not.
    waiting: bool,
    /// The streamed message that is open (its AG-UI id).
    text: Option<String>,
    /// Characters of each streamed message already sent, by the id `crew_text` gave it.
    sent: HashMap<String, usize>,
    /// The run's text went out as it was written: the settled reply is not sent again.
    streamed: bool,
    /// The settled reply went out whole: a chunk that arrives after it is not sent.
    settled_text: bool,
    /// The thought in progress (its AG-UI id).
    reasoning: Option<String>,
}

impl Projector {
    pub(crate) fn new(crewmate_id: &str, task_id: &str) -> Self {
        Self {
            thread_id: format!("crewmate:{crewmate_id}"),
            task_id: task_id.to_string(),
            runs: 0,
            open: false,
            calls: vec![],
            approvals: HashMap::new(),
            waiting: false,
            text: None,
            sent: HashMap::new(),
            streamed: false,
            settled_text: false,
            reasoning: None,
        }
    }

    /// The thread this run belongs to, when it is not the crewmate's (an end user's own: #1317).
    pub(crate) fn thread(&mut self, thread_id: String) {
        self.thread_id = thread_id;
    }

    fn start(&mut self, src: &dyn Source) -> Event {
        self.runs += 1;
        self.open = true;
        self.calls.clear();
        self.approvals.clear();
        self.waiting = false;
        self.text = None;
        self.sent.clear();
        self.streamed = false;
        self.settled_text = false;
        self.reasoning = None;
        Event::new(Body::RunStarted {
            thread_id: self.thread_id.clone(),
            run_id: run_id(&self.task_id, self.runs),
            protocol_version: Some(PROTOCOL_VERSION.into()),
            parent_run_id: (self.runs == 1).then(|| src.parent_run()).flatten(),
            input: None,
        })
    }

    /// Close the message that is open, if one is.
    fn close_text(&mut self, out: &mut Vec<Event>) {
        if let Some(message_id) = self.text.take() {
            out.push(Event::new(Body::TextMessageEnd { message_id }));
        }
    }

    /// What a run still has open when it ends: the message being written, and every call that never got a result (so no
    /// consumer reads one as a frontend call waiting for its client).
    fn close_open(&mut self, out: &mut Vec<Event>) {
        self.close_text(out);
        self.close_reasoning(out);
        for id in self.calls.drain(..) {
            out.push(
                Event::new(Body::ToolCallResult {
                    message_id: format!("r-{id}"),
                    tool_call_id: id,
                    content: Content::Text("unfinished".into()),
                    role: Some(ToolRole::Tool),
                })
                .with_meta("dev.atlas", json!({"unfinished": true})),
            );
        }
    }

    /// Project the `seq`th event of the task (`event` is the `event` object of a `crew_run` push).
    pub(crate) fn push(&mut self, seq: u64, event: &Value, src: &dyn Source) -> Vec<Event> {
        let mut out = vec![];
        let ty = event["type"].as_str().unwrap_or_default();
        // What only the chat reads says nothing outside a run: a child that ends after its parent did opens none.
        if chat::owns(ty) {
            if self.open {
                self.chat(seq, ty, event, src, &mut out);
            }
            return out;
        }
        // A run that is not open yet opens with the first thing that happens in it.
        let opens = !matches!(
            (ty, event["phase"].as_str()),
            ("phase", Some("queued" | "running"))
        );
        if !self.open && opens {
            out.push(self.start(src));
        }
        match ty {
            "phase" => self.phase(event, src, &mut out),
            "tool_started" => {
                let id = s(event, "call_id");
                self.calls.push(id.clone());
                let summary = event["summary"]
                    .as_str()
                    .map(|t| src.scrub(t))
                    .map(|t| json!({"summary": t}))
                    .unwrap_or_else(|| json!({}));
                out.push(Event::new(Body::ToolCallStart {
                    tool_call_id: id.clone(),
                    tool_call_name: s(event, "tool"),
                    parent_message_id: None,
                }));
                out.push(Event::new(Body::ToolCallArgs {
                    tool_call_id: id.clone(),
                    delta: summary.to_string(),
                }));
                out.push(Event::new(Body::ToolCallEnd { tool_call_id: id }));
            }
            "tool_ended" => {
                let id = s(event, "call_id");
                // A call whose start was not seen gets its opening first: a result needs a call.
                if !self.calls.contains(&id) && !self.answered(&out, &id) {
                    out.push(Event::new(Body::ToolCallStart {
                        tool_call_id: id.clone(),
                        tool_call_name: s(event, "tool"),
                        parent_message_id: None,
                    }));
                    out.push(Event::new(Body::ToolCallArgs {
                        tool_call_id: id.clone(),
                        delta: "{}".into(),
                    }));
                    out.push(Event::new(Body::ToolCallEnd {
                        tool_call_id: id.clone(),
                    }));
                }
                self.calls.retain(|c| c != &id);
                let word = match event["ok"].as_bool() {
                    Some(true) => "ok",
                    Some(false) => "failed",
                    None => "ended",
                };
                let mut meta = serde_json::Map::new();
                if let Some(ok) = event["ok"].as_bool() {
                    meta.insert("ok".into(), json!(ok));
                }
                if let Some(ms) = event["duration_ms"].as_u64() {
                    meta.insert("duration_ms".into(), json!(ms));
                }
                chat::tool_meta(event, src, &mut meta);
                let mut e = Event::new(Body::ToolCallResult {
                    message_id: format!("r-{id}"),
                    tool_call_id: id,
                    content: Content::Text(word.into()),
                    role: Some(ToolRole::Tool),
                });
                if !meta.is_empty() {
                    e = e.with_meta("dev.atlas", Value::Object(meta));
                }
                out.push(e);
            }
            "approval_held" => {
                // The state only: not the tool, not the request, nothing of what the call is for.
                let mid = format!("approval-{seq}");
                self.approvals.insert(s(event, "req"), mid.clone());
                out.push(Event::new(Body::ActivitySnapshot {
                    message_id: mid,
                    activity_type: "dev.atlas.approval".into(),
                    content: obj(json!({"state": "held"})),
                    replace: None,
                }));
            }
            "approval_resolved" => {
                let state = match event["decision"].as_str() {
                    Some("allow") => "allowed",
                    Some("deny") => "denied",
                    _ => "timed_out",
                };
                let mid = self
                    .approvals
                    .remove(&s(event, "req"))
                    .unwrap_or_else(|| format!("approval-{seq}"));
                out.push(Event::new(Body::ActivitySnapshot {
                    message_id: mid,
                    activity_type: "dev.atlas.approval".into(),
                    content: obj(json!({"state": state})),
                    replace: Some(true),
                }));
            }
            "text" => {
                // The reply as it settles: the end of what was streamed of it, or all of it when nothing was.
                self.close_text(&mut out);
                self.settled_text = true;
                let t = src.scrub(event["text"].as_str().unwrap_or_default());
                if !self.streamed && !t.trim().is_empty() {
                    let id = format!("m-{}-{seq}", self.task_id);
                    out.push(Event::new(Body::TextMessageStart {
                        message_id: id.clone(),
                        role: Some(TextRole::Assistant),
                        name: None,
                    }));
                    out.push(Event::new(Body::TextMessageContent {
                        message_id: id.clone(),
                        delta: t,
                    }));
                    out.push(Event::new(Body::TextMessageEnd { message_id: id }));
                }
            }
            _ => {}
        }
        out
    }

    /// The task's one activity message, replaced with `state`.
    fn task_activity(&self, state: Value) -> Event {
        Event::new(Body::ActivitySnapshot {
            message_id: format!("task-{}", self.task_id),
            activity_type: "dev.atlas.task".into(),
            content: obj(state),
            replace: Some(true),
        })
    }

    /// Project a chunk of the reply as it is written (`crew_text`): the text of a message the run already sent, up to
    /// where the chunk reaches, is not sent twice (a watcher that joined mid-message is caught up from what hostd
    /// holds, and the chunks that follow overlap it). Nothing outside an open run goes out.
    pub(crate) fn chunk(&mut self, c: &Chunk) -> Vec<Event> {
        let mut out = vec![];
        if !self.open || self.settled_text {
            return out;
        }
        let id = format!("m-{}-{}", self.task_id, c.message_id);
        let sent = self.sent.get(&c.message_id).copied().unwrap_or(0);
        let skip = sent.saturating_sub(c.offset);
        let from = c
            .text
            .char_indices()
            .nth(skip)
            .map_or(c.text.len(), |(i, _)| i);
        let fresh = &c.text[from..];
        if !fresh.is_empty() {
            if self.text.as_deref() != Some(id.as_str()) {
                self.close_text(&mut out);
                out.push(Event::new(Body::TextMessageStart {
                    message_id: id.clone(),
                    role: Some(TextRole::Assistant),
                    name: None,
                }));
                self.text = Some(id.clone());
            }
            out.push(Event::new(Body::TextMessageContent {
                message_id: id.clone(),
                delta: fresh.to_string(),
            }));
            self.sent.insert(
                c.message_id.clone(),
                sent.max(c.offset) + fresh.chars().count(),
            );
            self.streamed = true;
        }
        if c.end && self.text.as_deref() == Some(id.as_str()) {
            self.close_text(&mut out);
        }
        out
    }

    fn answered(&self, out: &[Event], id: &str) -> bool {
        out.iter().any(
            |e| matches!(&e.body, Body::ToolCallStart { tool_call_id, .. } if tool_call_id == id),
        )
    }

    fn phase(&mut self, event: &Value, src: &dyn Source, out: &mut Vec<Event>) {
        match event["phase"].as_str().unwrap_or_default() {
            // `queued`: no run exists yet. `running`: the run opened above, unless one is already open (hostd
            // pushes it again after a restart, for a task that never left it).
            "queued" => {}
            "running" => {
                if !self.open {
                    out.push(self.start(src));
                } else if self.waiting {
                    // The hold ended: the activity the watcher was told `waiting` in says so no more.
                    self.waiting = false;
                    out.push(self.task_activity(json!({"state": "running"})));
                }
            }
            "waiting" => {
                match event["on"].as_str() {
                    Some("card") => {
                        self.close_open(out);
                        let settled = src.settled();
                        let interrupt = interrupt_of(&self.task_id, settled.card.as_ref(), src);
                        self.open = false;
                        out.push(Event::new(Body::RunFinished {
                            thread_id: self.thread_id.clone(),
                            run_id: run_id(&self.task_id, self.runs),
                            result: None,
                            outcome: Outcome::interrupt(vec![interrupt]),
                            usage: None,
                        }));
                    }
                    other => {
                        self.waiting = true;
                        out.push(self.task_activity(
                            json!({"state": "waiting", "on": other.unwrap_or("call")}),
                        ));
                    }
                }
            }
            "done" => {
                self.close_open(out);
                let s = src.settled();
                self.open = false;
                out.push(Event::new(Body::RunFinished {
                    thread_id: self.thread_id.clone(),
                    run_id: run_id(&self.task_id, self.runs),
                    result: None,
                    outcome: Some(Outcome::Success {
                        pending_tool_call_ids: None,
                    }),
                    usage: s.usage.as_ref().and_then(usage_of),
                }));
            }
            "failed" => {
                self.close_open(out);
                let s = src.settled();
                self.open = false;
                let message = s
                    .error
                    .map(|e| src.scrub(&e))
                    .map(|e| e.chars().take(MAX_ERROR).collect::<String>())
                    .filter(|e| !e.trim().is_empty())
                    .unwrap_or_else(|| "the task failed".to_string());
                out.push(Event::new(Body::RunError {
                    message,
                    code: Some(s.error_code.unwrap_or_else(|| "failed".into())),
                    usage: s.usage.as_ref().and_then(usage_of),
                }));
            }
            "cancelled" => {
                // A task cancelled while it waited on a card has no run open (the interrupt ended it): the cancel is a run of its
                // own, so the end user who comes back reads that the team ended it (#1394).
                if !self.open {
                    out.push(self.start(src));
                }
                self.close_open(out);
                self.open = false;
                let reason = src
                    .settled()
                    .error
                    .map(|e| src.scrub(&e))
                    .map(|e| e.chars().take(MAX_ERROR).collect::<String>())
                    .filter(|e| !e.trim().is_empty());
                let mut said = json!({"state": "cancelled", "by": "team"});
                if let Some(reason) = reason {
                    said["reason"] = json!(reason);
                }
                out.push(self.task_activity(said));
                out.push(Event::new(Body::RunFinished {
                    thread_id: self.thread_id.clone(),
                    run_id: run_id(&self.task_id, self.runs),
                    result: None,
                    outcome: Some(Outcome::Cancelled),
                    usage: None,
                }));
            }
            _ => {}
        }
    }
}

fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_string()
}

fn obj(v: Value) -> serde_json::Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The interrupt a parked card is. A card hostd alone may answer says nothing of itself.
fn interrupt_of(task_id: &str, card: Option<&Card>, src: &dyn Source) -> Interrupt {
    let id = card_id(task_id);
    match card {
        Some(Card::Choose { question, options }) => Interrupt {
            id,
            reason: "choose".into(),
            message: Some(src.scrub(question)),
            tool_call_id: None,
            response_schema: Some(json!({"type": "string", "enum": options})),
            expires_at: None,
            metadata: None,
        },
        Some(Card::Input { label }) => Interrupt {
            id,
            reason: "input".into(),
            message: Some(src.scrub(label)),
            tool_call_id: None,
            response_schema: Some(json!({"type": "string"})),
            expires_at: None,
            metadata: None,
        },
        _ => Interrupt {
            id,
            reason: OWNER_REASON.into(),
            message: Some(OWNER_MESSAGE.into()),
            tool_call_id: None,
            response_schema: None,
            expires_at: None,
            metadata: None,
        },
    }
}

/// Atlas's usage as AG-UI reports it: `inputTokens` includes the cache (the reverse of the inbound conversion).
pub(crate) fn usage_of(u: &UsageRecord) -> Option<Vec<TokenUsage>> {
    let any = [u.input_tokens, u.output_tokens, u.cache_read, u.cache_write]
        .iter()
        .any(Option::is_some);
    if !any {
        return None;
    }
    let input = [u.input_tokens, u.cache_read, u.cache_write]
        .into_iter()
        .flatten()
        .reduce(u64::saturating_add);
    Some(vec![TokenUsage {
        provider: None,
        model: u.model.clone(),
        input_tokens: input,
        output_tokens: u.output_tokens,
        total_tokens: None,
        reasoning_tokens: None,
        cached_input_tokens: u.cache_read,
        cache_write_input_tokens: u.cache_write,
    }])
}

#[cfg(test)]
mod tests;
