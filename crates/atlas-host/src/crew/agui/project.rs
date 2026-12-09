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
//! | `text`                                   | `TEXT_MESSAGE_START`, `_CONTENT`, `_END`                           |
//! | `phase done`                             | `RUN_FINISHED {outcome: success, usage}`                           |
//! | `phase failed`                           | `RUN_ERROR`                                                        |
//! | `phase cancelled`                        | `RUN_FINISHED {outcome: cancelled}`                                |
//!
//! What never leaves: a call's input or output (only its 80-character summary, scrubbed again here), the tool or the
//! request id of a held call, who decided it, the text of any card hostd alone may answer (a secret card is an
//! interrupt with a fixed message and no schema), a hook payload, `rawEvent`. Every optional field is absent, never
//! `null`; hostd's own extras ride in `metadata["dev.atlas"]` or an activity of a `dev.atlas.*` type, because a
//! conforming consumer strips unknown properties.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::types::{
    Body, Content, Event, Interrupt, Outcome, PROTOCOL_VERSION, TextRole, TokenUsage, ToolRole,
};
use crate::crew::store::UsageRecord;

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
        }
    }

    /// The id of the run being projected (the one a client sees), or of the next one when none is open.
    pub(crate) fn current_run(&self) -> String {
        run_id(&self.task_id, self.runs.max(1))
    }

    pub(crate) fn thread_id(&self) -> &str {
        &self.thread_id
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    fn start(&mut self, src: &dyn Source) -> Event {
        self.runs += 1;
        self.open = true;
        self.calls.clear();
        self.approvals.clear();
        Event::new(Body::RunStarted {
            thread_id: self.thread_id.clone(),
            run_id: run_id(&self.task_id, self.runs),
            protocol_version: Some(PROTOCOL_VERSION.into()),
            parent_run_id: (self.runs == 1).then(|| src.parent_run()).flatten(),
            input: None,
        })
    }

    /// The `RUN_STARTED` of the current run, again: what a client that reconnects mid-run is sent first.
    pub(crate) fn restart_marker(&self, src: &dyn Source) -> Event {
        Event::new(Body::RunStarted {
            thread_id: self.thread_id.clone(),
            run_id: self.current_run(),
            protocol_version: Some(PROTOCOL_VERSION.into()),
            parent_run_id: (self.runs <= 1).then(|| src.parent_run()).flatten(),
            input: None,
        })
    }

    /// Answer every call that never got a result, so no consumer reads it as a frontend call waiting for its client.
    fn close_calls(&mut self, out: &mut Vec<Event>) {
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
                let t = src.scrub(event["text"].as_str().unwrap_or_default());
                if !t.trim().is_empty() {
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
                }
            }
            "waiting" => match event["on"].as_str() {
                Some("card") => {
                    self.close_calls(out);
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
                    let state = json!({"state": "waiting", "on": other.unwrap_or("call")});
                    out.push(Event::new(Body::ActivitySnapshot {
                        message_id: format!("task-{}", self.task_id),
                        activity_type: "dev.atlas.task".into(),
                        content: obj(state),
                        replace: Some(true),
                    }));
                }
            },
            "done" => {
                self.close_calls(out);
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
                self.close_calls(out);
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
                self.close_calls(out);
                self.open = false;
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
mod tests {
    use super::*;
    use crate::crew::agui::consume::{End, Stream};

    struct Fixed(Settled);
    impl Source for Fixed {
        fn parent_run(&self) -> Option<String> {
            None
        }
        fn settled(&self) -> Settled {
            self.0.clone()
        }
        fn scrub(&self, text: &str) -> String {
            text.replace("SECRET", "[redacted]")
        }
    }

    fn project(events: &[Value], settled: Settled) -> Vec<Event> {
        let mut p = Projector::new("c1", "t1");
        let src = Fixed(settled);
        events
            .iter()
            .enumerate()
            .flat_map(|(i, e)| p.push(i as u64 + 1, e, &src))
            .collect()
    }

    /// The projection read back by the consumer that verifies hostd's own inbound streams: it must pass.
    fn verified(events: &[Event]) -> Stream {
        let mut s = Stream::new();
        for e in events {
            s.feed(serde_json::to_value(e).unwrap())
                .unwrap_or_else(|v| panic!("{v}: {}", serde_json::to_string(e).unwrap()));
        }
        s.finish().unwrap();
        s
    }

    #[test]
    fn a_done_task_is_a_verified_run_with_its_tools_text_and_usage() {
        let ev = [
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "cargo test"}),
            json!({"type": "tool_ended", "call_id": "c1", "tool": "Bash", "ok": true, "duration_ms": 1200}),
            json!({"type": "text", "text": "All green."}),
            json!({"type": "phase", "phase": "done"}),
        ];
        let settled = Settled {
            usage: Some(UsageRecord {
                model: Some("m".into()),
                input_tokens: Some(100),
                output_tokens: Some(30),
                cache_read: Some(20),
                ..Default::default()
            }),
            ..Default::default()
        };
        let out = project(&ev, settled);
        let s = verified(&out);
        assert_eq!(s.assistant_text(), "All green.");
        assert_eq!(s.calls[0].name, "Bash");
        assert_eq!(s.calls[0].args, "{\"summary\":\"cargo test\"}");
        assert_eq!(s.calls[0].result.as_deref(), Some("ok"));
        assert_eq!(s.runs[0].run_id, "t1");
        assert_eq!(s.runs[0].end, End::Success { pending: vec![] });
        // AG-UI's inputTokens include the cache: 100 + 20.
        assert_eq!(s.runs[0].usage[0].input_tokens, Some(120));
        assert_eq!(s.runs[0].usage[0].cached_input_tokens, Some(20));
        assert_eq!(s.runs[0].usage[0].cache_write_input_tokens, None);
    }

    #[test]
    fn a_secret_in_a_summary_a_reply_or_an_error_never_leaves() {
        let ev = [
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "curl -H SECRET x"}),
            json!({"type": "text", "text": "the key is SECRET"}),
            json!({"type": "phase", "phase": "failed"}),
        ];
        let out = project(
            &ev,
            Settled {
                error: Some("exit 1: SECRET".into()),
                error_code: Some("budget.stopped".into()),
                ..Default::default()
            },
        );
        let wire = serde_json::to_string(&out).unwrap();
        assert!(!wire.contains("SECRET"), "{wire}");
        let last = serde_json::to_value(out.last().unwrap()).unwrap();
        assert_eq!(last["type"], "RUN_ERROR");
        assert_eq!(last["code"], "budget.stopped");
        assert_eq!(last["message"], "exit 1: [redacted]");
        verified(&out);
    }

    #[test]
    fn a_held_call_is_a_state_and_nothing_of_the_call() {
        let ev = [
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "approval_held", "req": "REQ-9", "tool": "Bash", "expires_at": 1}),
            json!({"type": "approval_resolved", "req": "REQ-9", "decision": "deny", "source": "policy"}),
            json!({"type": "phase", "phase": "cancelled"}),
        ];
        let out = project(&ev, Settled::default());
        let wire = serde_json::to_string(&out).unwrap();
        for leak in ["REQ-9", "Bash", "policy", "expires"] {
            assert!(!wire.contains(leak), "{leak} leaked: {wire}");
        }
        assert!(wire.contains("\"state\":\"held\"") && wire.contains("\"state\":\"denied\""));
        let s = verified(&out);
        assert_eq!(s.runs[0].end, End::Cancelled);
    }

    #[test]
    fn a_parked_card_ends_the_run_as_an_interrupt_and_the_answer_starts_the_next_run() {
        let ev = [
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "ls"}),
            json!({"type": "phase", "phase": "waiting", "on": "card"}),
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "text", "text": "Sent."}),
            json!({"type": "phase", "phase": "done"}),
        ];
        let card = Settled {
            card: Some(Card::Choose {
                question: "Which?".into(),
                options: vec!["A".into(), "B".into()],
            }),
            ..Default::default()
        };
        let mut p = Projector::new("c1", "t1");
        let mut all = vec![];
        for (i, e) in ev.iter().enumerate() {
            let src = Fixed(if i == 2 {
                card.clone()
            } else {
                Settled::default()
            });
            all.extend(p.push(i as u64 + 1, e, &src));
        }
        let s = verified(&all);
        assert_eq!(s.runs.len(), 2);
        assert_eq!(s.runs[0].run_id, "t1");
        assert_eq!(s.runs[1].run_id, "t1.2", "a parked task is two runs");
        let End::Interrupt(i) = &s.runs[0].end else {
            panic!("{:?}", s.runs[0].end)
        };
        assert_eq!(i[0].id, "card:t1");
        assert_eq!(i[0].reason, "choose");
        assert_eq!(
            i[0].response_schema.as_ref().unwrap()["enum"],
            json!(["A", "B"])
        );
        // The call that never got a result is answered "unfinished" before the run closes.
        assert_eq!(s.calls[0].result.as_deref(), Some("unfinished"));
    }

    #[test]
    fn a_card_only_the_owner_may_answer_says_nothing_of_itself() {
        let ev = [
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "phase", "phase": "waiting", "on": "card"}),
        ];
        let out = project(
            &ev,
            Settled {
                card: Some(Card::Owner),
                ..Default::default()
            },
        );
        let s = verified(&out);
        let End::Interrupt(i) = &s.runs[0].end else {
            panic!()
        };
        assert_eq!(i[0].reason, OWNER_REASON);
        assert_eq!(i[0].message.as_deref(), Some(OWNER_MESSAGE));
        assert!(i[0].response_schema.is_none());
    }

    #[test]
    fn a_repeated_running_and_a_late_start_do_not_open_two_runs_or_a_run_without_a_start() {
        // After a restart hostd pushes `running` again; an event of a run whose `running` was never seen opens it.
        let ev = [
            json!({"type": "tool_started", "call_id": "c1", "tool": "Read", "summary": "a"}),
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "tool_ended", "call_id": "c1", "tool": "Read", "ok": null}),
            json!({"type": "tool_ended", "call_id": "c9", "tool": "Bash", "ok": false}),
            json!({"type": "phase", "phase": "done"}),
        ];
        let out = project(&ev, Settled::default());
        let s = verified(&out);
        assert_eq!(s.runs.len(), 1);
        assert_eq!(
            s.calls
                .iter()
                .find(|c| c.id == "c1")
                .unwrap()
                .result
                .as_deref(),
            Some("ended")
        );
        assert_eq!(
            s.calls
                .iter()
                .find(|c| c.id == "c9")
                .unwrap()
                .result
                .as_deref(),
            Some("failed")
        );
    }

    #[test]
    fn the_same_events_give_the_same_stream_and_no_optional_is_null() {
        let ev = [
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "text", "text": "x"}),
            json!({"type": "phase", "phase": "done"}),
        ];
        let a = serde_json::to_string(&project(&ev, Settled::default())).unwrap();
        let b = serde_json::to_string(&project(&ev, Settled::default())).unwrap();
        assert_eq!(a, b);
        assert!(!a.contains("null"), "{a}");
    }

    #[test]
    fn usage_without_counts_is_left_out_and_cache_adds_to_the_input() {
        assert!(usage_of(&UsageRecord::default()).is_none());
        let u = usage_of(&UsageRecord {
            input_tokens: Some(5),
            cache_read: Some(10),
            cache_write: Some(1),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(u[0].input_tokens, Some(16));
        assert_eq!(u[0].output_tokens, None, "absent is not zero");
    }

    /// Golden streams (`testdata/agui/streams`): what the projection emits for the scenarios that matter, written by the
    /// real code (`UPDATE_FIXTURES=1`) and read by `scripts/agui/validate.test.ts`, which validates each against the
    /// pinned schema and feeds it to the official `@ag-ui/client`.
    fn golden(name: &str, events: &[Event]) {
        let v = serde_json::to_value(events).unwrap();
        let rendered = serde_json::to_string_pretty(&v).unwrap() + "\n";
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/agui/streams")
            .join(format!("{name}.json"));
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &rendered).unwrap();
        }
        let stored = std::fs::read_to_string(&path).unwrap_or_else(|_| {
            panic!(
                "{name} is missing: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::agui::project"
            )
        });
        assert_eq!(
            stored, rendered,
            "{name}: the projection changed; regenerate with UPDATE_FIXTURES=1"
        );
    }

    #[test]
    fn the_golden_streams_are_what_the_projection_emits() {
        let usage = Settled {
            usage: Some(UsageRecord {
                model: Some("claude-x".into()),
                input_tokens: Some(100),
                output_tokens: Some(30),
                cache_read: Some(20),
                ..Default::default()
            }),
            ..Default::default()
        };
        let running = json!({"type": "phase", "phase": "running"});
        let done = [
            running.clone(),
            json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "cargo test -p atlas-host"}),
            json!({"type": "tool_ended", "call_id": "c1", "tool": "Bash", "ok": true, "duration_ms": 1200}),
            json!({"type": "text", "text": "All green."}),
            json!({"type": "phase", "phase": "done"}),
        ];
        golden("done", &project(&done, usage));
        golden(
            "failed",
            &project(
                &[running.clone(), json!({"type": "phase", "phase": "failed"})],
                Settled {
                    error: Some("agent exited 1".into()),
                    error_code: Some("crew.budget.stopped".into()),
                    ..Default::default()
                },
            ),
        );
        golden(
            "cancelled",
            &project(
                &[
                    running.clone(),
                    json!({"type": "tool_started", "call_id": "c2", "tool": "Read", "summary": "src/lib.rs"}),
                    json!({"type": "phase", "phase": "cancelled"}),
                ],
                Settled::default(),
            ),
        );
        golden(
            "held_call",
            &project(
                &[
                    running.clone(),
                    json!({"type": "approval_held", "req": "r1", "tool": "Bash", "expires_at": 1}),
                    json!({"type": "phase", "phase": "waiting", "on": "call"}),
                    json!({"type": "approval_resolved", "req": "r1", "decision": "allow", "source": "person"}),
                    json!({"type": "phase", "phase": "done"}),
                ],
                Settled::default(),
            ),
        );
        let parked = |card: Card| {
            let ev = [
                running.clone(),
                json!({"type": "text", "text": "I need an answer."}),
                json!({"type": "phase", "phase": "waiting", "on": "card"}),
                json!({"type": "phase", "phase": "running"}),
                json!({"type": "text", "text": "Thanks."}),
                json!({"type": "phase", "phase": "done"}),
            ];
            let mut p = Projector::new("c1", "t1");
            let mut all = vec![];
            for (i, e) in ev.iter().enumerate() {
                let settled = if i == 2 {
                    Settled {
                        card: Some(card.clone()),
                        ..Default::default()
                    }
                } else {
                    Settled::default()
                };
                all.extend(p.push(i as u64 + 1, e, &Fixed(settled)));
            }
            all
        };
        golden(
            "choose",
            &parked(Card::Choose {
                question: "Which format?".into(),
                options: vec!["DANFE".into(), "Pix".into()],
            }),
        );
        golden(
            "input",
            &parked(Card::Input {
                label: "What is the invoice number?".into(),
            }),
        );
        golden("owner_action", &parked(Card::Owner));
    }
}
