//! The consumer of an AG-UI stream: parse each event the tolerant way, expand the chunked forms, verify the lifecycle
//! rules and fold the result. Used by the inbound engine (R9) on what a remote agent sends, and by the tests of the
//! outbound projection (R10) as the oracle for what hostd emits: one checker for both directions.
//!
//! The pipeline is the spec's ([processing](https://docs.ag-ui.com/spec/1.0/basic/processing)): an unknown event
//! type is dropped with a warning, an unknown property is stripped with a warning, a malformed known value is fatal;
//! then chunk expansion; then the lifecycle rules. A violation is fatal: it carries the rule's name, and the stream
//! is refused from there on.
//!
//! Lifecycle rules (runs and steps, streaming patterns, subagents):
//!
//! * the first event is `RUN_STARTED` or `RUN_ERROR`; after a run closed only a new `RUN_STARTED` or a late
//!   `RUN_ERROR` may follow; a `RUN_STARTED` inside an active run is fatal;
//! * everything a run opened (messages, tool calls, steps, reasoning spans and messages, announced subagents) is
//!   closed before `RUN_FINISHED`;
//! * content and end events name an open message or call; a closed one may be reopened by a new start; an id's
//!   continuation agrees with its opener's `subagentRunId`;
//! * a chunk stream ends at any event of its lane that is not a chunk of the same kind, except `RAW`.
//!
//! A stream that ends with no terminal event is truncated ([`Stream::finish`]): it has no outcome, and nothing
//! here makes one up.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use super::types::{
    Body, Content, Event, Interrupt, Outcome, SubagentOutcome, TextRole, TokenUsage, unknown_keys,
};

/// A rule of the protocol that the stream broke. Fatal: the stream is refused from the event that broke it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Violation {
    /// The rule's stable name (`first_event`, `open_at_finish`, `malformed`, ...).
    pub rule: &'static str,
    pub message: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

fn violation(rule: &'static str, message: impl Into<String>) -> Violation {
    Violation {
        rule,
        message: message.into(),
    }
}

/// How one run of the stream ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum End {
    /// `RUN_FINISHED` with no outcome or the success outcome. `pending` names the calls left unanswered.
    Success {
        pending: Vec<String>,
    },
    Interrupt(Vec<Interrupt>),
    Cancelled,
    Error {
        message: String,
        code: Option<String>,
    },
}

/// One run of the stream, once it ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RunEnd {
    pub run_id: String,
    pub end: End,
    pub usage: Vec<TokenUsage>,
}

/// A message the stream built up.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Folded {
    pub id: String,
    pub role: String,
    pub content: Content,
    pub tool_call_id: Option<String>,
    pub subagent_run_id: Option<String>,
}

/// A tool call the stream made.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Call {
    pub id: String,
    pub name: String,
    /// The argument text, complete once `ended`.
    pub args: String,
    pub ended: bool,
    pub subagent_run_id: Option<String>,
    /// The assistant message that made the call, when the stream said.
    pub parent: Option<String>,
    /// The result's text, once the stream answered it.
    pub result: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Lane {
    Text { id: String },
    Tool { id: String },
    Reasoning { id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RunState {
    /// Nothing yet.
    Fresh,
    Active,
    /// `RUN_FINISHED` was seen.
    Closed,
    /// `RUN_ERROR` was seen.
    Failed,
}

/// The consumer. Feed it one decoded SSE `data` payload at a time.
pub(crate) struct Stream {
    run: RunState,
    run_id: Option<String>,
    thread_id: Option<String>,
    /// The producer's declared protocol version, from the last `RUN_STARTED`.
    pub protocol_version: Option<String>,
    lanes: HashMap<Option<String>, Lane>,
    text_open: HashMap<String, Option<String>>,
    tool_open: HashMap<String, Option<String>>,
    steps: Vec<String>,
    spans: HashSet<String>,
    reasoning_open: HashSet<String>,
    subagents: HashSet<String>,
    pub messages: Vec<Folded>,
    pub calls: Vec<Call>,
    pub state: Option<Value>,
    pub runs: Vec<RunEnd>,
    pub warnings: Vec<String>,
    /// A `CUSTOM` event named `on_interrupt` was seen: LangGraph's adapter reports an interrupt that way unless it
    /// emits the structured outcome.
    pub legacy_interrupt: bool,
    /// Ids of messages the consumer already holds (the history it sent). A `MESSAGES_SNAPSHOT` restates them; they are
    /// not what this run said.
    pub known: HashSet<String>,
    /// Bytes of message text and tool arguments held so far: bounded by [`MAX_HELD_BYTES`].
    held: usize,
}

/// What one stream may make hostd hold of message text and tool arguments (the 1 MiB event limit bounds one event, not
/// a stream of them): past it the turn fails as a protocol failure instead of growing until the turn's time limit.
pub(crate) const MAX_HELD_BYTES: usize = 4 * 1024 * 1024;

impl Default for Stream {
    fn default() -> Self {
        Self::new()
    }
}

impl Stream {
    pub(crate) fn new() -> Self {
        Self {
            run: RunState::Fresh,
            run_id: None,
            thread_id: None,
            protocol_version: None,
            lanes: HashMap::new(),
            text_open: HashMap::new(),
            tool_open: HashMap::new(),
            steps: vec![],
            spans: HashSet::new(),
            reasoning_open: HashSet::new(),
            subagents: HashSet::new(),
            messages: vec![],
            calls: vec![],
            state: None,
            runs: vec![],
            warnings: vec![],
            legacy_interrupt: false,
            known: HashSet::new(),
            held: 0,
        }
    }

    fn hold(&mut self, n: usize) -> Result<(), Violation> {
        self.held += n;
        if self.held > MAX_HELD_BYTES {
            return Err(violation(
                "budget",
                format!(
                    "the run sent more than {} MiB of text and tool arguments: over the budget",
                    MAX_HELD_BYTES >> 20
                ),
            ));
        }
        Ok(())
    }

    /// Take one decoded payload. Returns the events that took effect, in long form (a chunk is expanded into its
    /// start, content and end), for a caller that reacts to them; an event dropped as unknown yields nothing.
    pub(crate) fn feed(&mut self, raw: Value) -> Result<Vec<Event>, Violation> {
        let Some(event) = self.parse(raw)? else {
            return Ok(vec![]);
        };
        let mut out = vec![];
        for e in self.expand(event)? {
            self.verify_and_fold(&e)?;
            out.push(e);
        }
        Ok(out)
    }

    /// The end of the body. A run still active has no outcome: the stream was cut, and the answer says so.
    pub(crate) fn finish(&mut self) -> Result<(), Violation> {
        match self.run {
            RunState::Active => Err(violation(
                "truncated",
                "the stream ended with no RUN_FINISHED or RUN_ERROR: the run has no outcome",
            )),
            RunState::Fresh => Err(violation("truncated", "the stream ended with no event")),
            _ => Ok(()),
        }
    }

    // ── parse ────────────────────────────────────────────────────────────────

    fn parse(&mut self, mut raw: Value) -> Result<Option<Event>, Violation> {
        let Some(ty) = raw.get("type").and_then(Value::as_str).map(str::to_string) else {
            return Err(violation(
                "malformed",
                "an event has no string `type` property",
            ));
        };
        if !KNOWN.contains(&ty.as_str()) {
            self.warnings
                .push(format!("dropped an event of an unknown type: {ty}"));
            return Ok(None);
        }
        // An outcome this reader does not know is stripped; one that is no object at all is malformed.
        if ty == "RUN_FINISHED"
            && let Some(o) = raw.get("outcome")
        {
            match o {
                Value::Object(m)
                    if !matches!(
                        m.get("type").and_then(Value::as_str),
                        Some("success" | "interrupt" | "cancelled")
                    ) =>
                {
                    self.warnings
                        .push("stripped an unknown member at /outcome".to_string());
                    raw.as_object_mut().map(|m| m.remove("outcome"));
                }
                Value::Object(_) => {}
                other => {
                    return Err(violation(
                        "malformed",
                        format!(
                            "RUN_FINISHED outcome: expected object, received {}",
                            kind_of(other)
                        ),
                    ));
                }
            }
        }
        // An operation that RFC 6902 does not define is dropped from the patch.
        for key in ["delta", "patch"] {
            if matches!(ty.as_str(), "STATE_DELTA" | "ACTIVITY_DELTA")
                && let Some(Value::Array(ops)) = raw.get_mut(key)
            {
                let mut i = 0;
                ops.retain(|op| {
                    let ok = matches!(
                        op["op"].as_str(),
                        Some("add" | "remove" | "replace" | "move" | "copy" | "test")
                    );
                    if !ok {
                        self.warnings.push(format!(
                            "dropped an unrecognised patch operation at /{key}/{i}"
                        ));
                    }
                    i += 1;
                    ok
                });
            }
        }
        // A content part of a type 1.0 does not define is stripped from its list.
        if ty == "MESSAGES_SNAPSHOT"
            && let Some(Value::Array(msgs)) = raw.get_mut("messages")
        {
            for (i, m) in msgs.iter_mut().enumerate() {
                if let Some(Value::Array(parts)) = m.get_mut("content") {
                    let mut j = 0;
                    parts.retain(|p| {
                        let ok = matches!(
                            p["type"].as_str(),
                            Some("text" | "image" | "audio" | "video" | "document")
                        );
                        if !ok {
                            self.warnings.push(format!(
                                "stripped an unrecognised content part at /messages/{i}/content/{j}"
                            ));
                        }
                        j += 1;
                        ok
                    });
                }
            }
        }
        for k in unknown_keys(&raw) {
            self.warnings
                .push(format!("stripped an unknown property at /{k} of {ty}"));
        }
        let mut event: Event = serde_json::from_value(raw)
            .map_err(|e| violation("malformed", format!("a malformed {ty} event: {e}")))?;
        // The subagent events name the invocation in their own field; the envelope copy is the same key.
        if matches!(
            event.body,
            Body::SubagentStarted { .. }
                | Body::SubagentFinished { .. }
                | Body::SubagentError { .. }
        ) {
            event.env.subagent_run_id = None;
        }
        Ok(Some(event))
    }

    // ── chunk expansion ──────────────────────────────────────────────────────

    fn lane_of(e: &Event) -> Option<String> {
        match &e.body {
            Body::SubagentStarted {
                subagent_run_id, ..
            }
            | Body::SubagentFinished {
                subagent_run_id, ..
            }
            | Body::SubagentError {
                subagent_run_id, ..
            } => Some(subagent_run_id.clone()),
            _ => e.env.subagent_run_id.clone(),
        }
    }

    fn close_lane(&mut self, lane: &Option<String>, out: &mut Vec<Event>) {
        if let Some(open) = self.lanes.remove(lane) {
            let sub = lane.clone();
            let body = match open {
                Lane::Text { id } => Body::TextMessageEnd { message_id: id },
                Lane::Tool { id } => Body::ToolCallEnd { tool_call_id: id },
                Lane::Reasoning { id } => Body::ReasoningMessageEnd { message_id: id },
            };
            let mut e = Event::new(body);
            e.env.subagent_run_id = sub;
            out.push(e);
        }
    }

    fn expand(&mut self, e: Event) -> Result<Vec<Event>, Violation> {
        let lane = Self::lane_of(&e);
        let mut out = vec![];
        let sub = e.env.subagent_run_id.clone();
        let mut ev = |body: Body| {
            let mut x = Event::new(body);
            x.env.subagent_run_id = sub.clone();
            x
        };
        match &e.body {
            Body::TextMessageChunk {
                message_id,
                role,
                delta,
                name,
            } => {
                let open = match self.lanes.get(&lane) {
                    Some(Lane::Text { id }) => Some(id.clone()),
                    _ => None,
                };
                match (open, message_id) {
                    (Some(id), Some(new)) if *new != id => {
                        self.close_lane(&lane, &mut out);
                        self.start_text_chunk(&lane, new, *role, name, &mut out, &mut ev)?;
                    }
                    (Some(_), _) => {
                        if let Some(r) = role
                            && self.chunk_role(&lane) != Some(*r)
                        {
                            return Err(violation(
                                "chunk_conflict",
                                "a text chunk repeats the role with a conflicting value",
                            ));
                        }
                    }
                    (None, Some(new)) => {
                        self.close_lane(&lane, &mut out);
                        self.start_text_chunk(&lane, new, *role, name, &mut out, &mut ev)?;
                    }
                    (None, None) => {
                        return Err(violation(
                            "chunk_first",
                            "the first text chunk of a message must carry `messageId`",
                        ));
                    }
                }
                if let (Some(d), Some(Lane::Text { id })) = (delta, self.lanes.get(&lane)) {
                    let mut c = ev(Body::TextMessageContent {
                        message_id: id.clone(),
                        delta: d.clone(),
                    });
                    c.env.metadata = e.env.metadata.clone();
                    out.push(c);
                }
            }
            Body::ToolCallChunk {
                tool_call_id,
                tool_call_name,
                parent_message_id,
                delta,
            } => {
                let open = match self.lanes.get(&lane) {
                    Some(Lane::Tool { id }) => Some(id.clone()),
                    _ => None,
                };
                let continues = match (&open, tool_call_id) {
                    (Some(id), Some(new)) => id == new,
                    (Some(_), None) => true,
                    _ => false,
                };
                if continues {
                    if tool_call_name.is_some()
                        && self
                            .calls
                            .iter()
                            .rev()
                            .find(|c| Some(&c.id) == open.as_ref())
                            .map(|c| &c.name)
                            != tool_call_name.as_ref()
                    {
                        return Err(violation(
                            "chunk_conflict",
                            "a tool call chunk repeats the name with a conflicting value",
                        ));
                    }
                } else {
                    self.close_lane(&lane, &mut out);
                    let (Some(id), Some(name)) = (tool_call_id, tool_call_name) else {
                        return Err(violation(
                            "chunk_first",
                            "the first tool call chunk must carry `toolCallId` and `toolCallName`",
                        ));
                    };
                    self.lanes
                        .insert(lane.clone(), Lane::Tool { id: id.clone() });
                    out.push(ev(Body::ToolCallStart {
                        tool_call_id: id.clone(),
                        tool_call_name: name.clone(),
                        parent_message_id: parent_message_id.clone(),
                    }));
                }
                if let (Some(d), Some(Lane::Tool { id })) = (delta, self.lanes.get(&lane)) {
                    out.push(ev(Body::ToolCallArgs {
                        tool_call_id: id.clone(),
                        delta: d.clone(),
                    }));
                }
            }
            Body::ReasoningMessageChunk { message_id, delta } => {
                let open = match self.lanes.get(&lane) {
                    Some(Lane::Reasoning { id }) => Some(id.clone()),
                    _ => None,
                };
                let continues = match (&open, message_id) {
                    (Some(id), Some(new)) => id == new,
                    (Some(_), None) => true,
                    _ => false,
                };
                if !continues {
                    self.close_lane(&lane, &mut out);
                    let Some(id) = message_id else {
                        return Err(violation(
                            "chunk_first",
                            "the first reasoning chunk of a message must carry `messageId`",
                        ));
                    };
                    self.lanes
                        .insert(lane.clone(), Lane::Reasoning { id: id.clone() });
                    out.push(ev(Body::ReasoningMessageStart {
                        message_id: id.clone(),
                        role: super::types::ReasoningRole::Reasoning,
                    }));
                }
                if let (Some(d), Some(Lane::Reasoning { id })) = (delta, self.lanes.get(&lane)) {
                    out.push(ev(Body::ReasoningMessageContent {
                        message_id: id.clone(),
                        delta: d.clone(),
                    }));
                }
            }
            // A `RAW` event does not close a chunk stream; any other event ends the one of its lane.
            Body::Raw { .. } => out.push(e.clone()),
            _ => {
                self.close_lane(&lane, &mut out);
                // A run's own events end every lane: nothing stays open across a run boundary.
                if matches!(
                    e.body,
                    Body::RunStarted { .. } | Body::RunFinished { .. } | Body::RunError { .. }
                ) {
                    let lanes: Vec<_> = self.lanes.keys().cloned().collect();
                    for l in lanes {
                        self.close_lane(&l, &mut out);
                    }
                }
                out.push(e.clone());
            }
        }
        Ok(out)
    }

    fn chunk_role(&self, lane: &Option<String>) -> Option<TextRole> {
        let Some(Lane::Text { id }) = self.lanes.get(lane) else {
            return None;
        };
        let m = self.messages.iter().rev().find(|m| &m.id == id)?;
        Some(match m.role.as_str() {
            "developer" => TextRole::Developer,
            "system" => TextRole::System,
            "user" => TextRole::User,
            _ => TextRole::Assistant,
        })
    }

    fn start_text_chunk(
        &mut self,
        lane: &Option<String>,
        id: &str,
        role: Option<TextRole>,
        name: &Option<String>,
        out: &mut Vec<Event>,
        ev: &mut impl FnMut(Body) -> Event,
    ) -> Result<(), Violation> {
        self.lanes
            .insert(lane.clone(), Lane::Text { id: id.to_string() });
        out.push(ev(Body::TextMessageStart {
            message_id: id.to_string(),
            role,
            name: name.clone(),
        }));
        Ok(())
    }

    // ── lifecycle rules and the fold ─────────────────────────────────────────

    fn verify_and_fold(&mut self, e: &Event) -> Result<(), Violation> {
        // The run boundary first.
        let starts = matches!(e.body, Body::RunStarted { .. });
        let errors = matches!(e.body, Body::RunError { .. });
        match self.run {
            RunState::Fresh if !(starts || errors) => {
                return Err(violation(
                    "first_event",
                    "First event must be 'RUN_STARTED' (or 'RUN_ERROR')",
                ));
            }
            RunState::Active if starts => {
                return Err(violation(
                    "nested_run",
                    "Cannot send 'RUN_STARTED' while a run is still active",
                ));
            }
            RunState::Closed if !(starts || errors) => {}
            RunState::Failed if !starts => {}
            _ => {}
        }
        if matches!(self.run, RunState::Closed | RunState::Failed)
            && !(starts || (errors && self.run == RunState::Closed))
        {
            return Err(violation(
                "after_terminal",
                format!(
                    "Cannot send '{}' after the run ended: only a new 'RUN_STARTED' may follow",
                    e.type_name()
                ),
            ));
        }
        let sub = e.env.subagent_run_id.clone();
        match &e.body {
            Body::RunStarted {
                thread_id,
                run_id,
                protocol_version,
                ..
            } => {
                self.run = RunState::Active;
                self.run_id = Some(run_id.clone());
                self.thread_id = Some(thread_id.clone());
                self.protocol_version = protocol_version.clone();
                if let Some(v) = protocol_version {
                    let mut parts = v.split('.').map(|p| p.parse::<u32>());
                    match (parts.next(), parts.next(), parts.next()) {
                        (Some(Ok(1)), Some(Ok(0)), None) => {}
                        (Some(Ok(1)), Some(Ok(minor)), None) => self.warnings.push(format!(
                            "the producer declares protocol version {v}, newer than 1.0: served as 1.0 ({minor} minors ahead)"
                        )),
                        (Some(Ok(_)), Some(Ok(_)), None) => self.warnings.push(format!(
                            "the producer declares protocol version {v}, a major version this reader (1.0) does not speak"
                        )),
                        _ => self.warnings.push(format!(
                            "cannot interpret the producer's protocol version {v:?}"
                        )),
                    }
                }
                self.text_open.clear();
                self.tool_open.clear();
                self.steps.clear();
                self.spans.clear();
                self.reasoning_open.clear();
                self.subagents.clear();
            }
            Body::RunFinished {
                run_id,
                outcome,
                usage,
                ..
            } => {
                self.open_at_finish()?;
                self.run = RunState::Closed;
                let end = match outcome {
                    None | Some(Outcome::Success { .. }) => End::Success {
                        pending: match outcome {
                            Some(Outcome::Success {
                                pending_tool_call_ids: Some(p),
                            }) => p.clone(),
                            _ => self.unanswered_calls(),
                        },
                    },
                    Some(Outcome::Interrupt { interrupts }) => {
                        if interrupts.is_empty() {
                            return Err(violation(
                                "malformed",
                                "RUN_FINISHED interrupt outcome with no interrupt",
                            ));
                        }
                        let mut seen = HashSet::new();
                        if let Some(dup) = interrupts.iter().find(|i| !seen.insert(&i.id)) {
                            return Err(violation(
                                "interrupt_ids",
                                format!("interrupt id {} is not unique within the run", dup.id),
                            ));
                        }
                        End::Interrupt(interrupts.clone())
                    }
                    Some(Outcome::Cancelled) => End::Cancelled,
                };
                self.runs.push(RunEnd {
                    run_id: run_id.clone(),
                    end,
                    usage: usage.clone().unwrap_or_default(),
                });
            }
            Body::RunError {
                message,
                code,
                usage,
            } => {
                self.run = RunState::Failed;
                self.runs.push(RunEnd {
                    run_id: self.run_id.clone().unwrap_or_default(),
                    end: End::Error {
                        message: message.clone(),
                        code: code.clone(),
                    },
                    usage: usage.clone().unwrap_or_default(),
                });
            }
            Body::StepStarted { step_name } => {
                if self.steps.contains(step_name) {
                    return Err(violation(
                        "step",
                        format!("Step '{step_name}' is already active"),
                    ));
                }
                self.steps.push(step_name.clone());
            }
            Body::StepFinished { step_name } => {
                let Some(i) = self.steps.iter().position(|s| s == step_name) else {
                    return Err(violation(
                        "step",
                        format!("Cannot finish step '{step_name}': it was not started"),
                    ));
                };
                self.steps.remove(i);
            }
            Body::TextMessageStart {
                message_id, role, ..
            } => {
                if self.text_open.contains_key(message_id) {
                    return Err(violation(
                        "text",
                        format!("Cannot start message '{message_id}': it is already open"),
                    ));
                }
                self.text_open.insert(message_id.clone(), sub.clone());
                let role = match role {
                    Some(TextRole::Developer) => "developer",
                    Some(TextRole::System) => "system",
                    Some(TextRole::User) => "user",
                    _ => "assistant",
                };
                if !self.messages.iter().any(|m| &m.id == message_id) {
                    self.messages.push(Folded {
                        id: message_id.clone(),
                        role: role.to_string(),
                        content: Content::Text(String::new()),
                        tool_call_id: None,
                        subagent_run_id: sub.clone(),
                    });
                }
            }
            Body::TextMessageContent { message_id, delta } => {
                self.same_owner(self.text_open.get(message_id), &sub, message_id, "message")?;
                self.hold(delta.len())?;
                if let Some(Content::Text(t)) = self
                    .messages
                    .iter_mut()
                    .rev()
                    .find(|m| &m.id == message_id)
                    .map(|m| &mut m.content)
                {
                    t.push_str(delta);
                }
            }
            Body::TextMessageEnd { message_id } => {
                self.same_owner(self.text_open.get(message_id), &sub, message_id, "message")?;
                self.text_open.remove(message_id);
            }
            Body::ToolCallStart {
                tool_call_id,
                tool_call_name,
                parent_message_id,
            } => {
                if self.tool_open.contains_key(tool_call_id) {
                    return Err(violation(
                        "tool_call",
                        format!("Cannot start tool call '{tool_call_id}': it is already open"),
                    ));
                }
                self.tool_open.insert(tool_call_id.clone(), sub.clone());
                match self.calls.iter_mut().find(|c| &c.id == tool_call_id) {
                    Some(c) => c.ended = false,
                    None => self.calls.push(Call {
                        id: tool_call_id.clone(),
                        name: tool_call_name.clone(),
                        args: String::new(),
                        ended: false,
                        subagent_run_id: sub.clone(),
                        parent: parent_message_id.clone(),
                        result: None,
                    }),
                }
                if let Some(p) = parent_message_id
                    && !self.messages.iter().any(|m| &m.id == p)
                {
                    self.messages.push(Folded {
                        id: p.clone(),
                        role: "assistant".into(),
                        content: Content::Text(String::new()),
                        tool_call_id: None,
                        subagent_run_id: sub.clone(),
                    });
                }
            }
            Body::ToolCallArgs {
                tool_call_id,
                delta,
            } => {
                self.same_owner(
                    self.tool_open.get(tool_call_id),
                    &sub,
                    tool_call_id,
                    "tool call",
                )?;
                self.hold(delta.len())?;
                if let Some(c) = self.calls.iter_mut().rev().find(|c| &c.id == tool_call_id) {
                    c.args.push_str(delta);
                }
            }
            Body::ToolCallEnd { tool_call_id } => {
                self.same_owner(
                    self.tool_open.get(tool_call_id),
                    &sub,
                    tool_call_id,
                    "tool call",
                )?;
                self.tool_open.remove(tool_call_id);
                if let Some(c) = self.calls.iter_mut().rev().find(|c| &c.id == tool_call_id) {
                    c.ended = true;
                }
            }
            Body::ToolCallResult {
                message_id,
                tool_call_id,
                content,
                ..
            } => {
                if let Some(c) = self.calls.iter_mut().rev().find(|c| &c.id == tool_call_id) {
                    c.result = Some(content.text());
                }
                self.messages.push(Folded {
                    id: message_id.clone(),
                    role: "tool".into(),
                    content: content.clone(),
                    tool_call_id: Some(tool_call_id.clone()),
                    subagent_run_id: sub.clone(),
                });
            }
            Body::ReasoningStart { message_id } => {
                self.spans.insert(message_id.clone());
            }
            Body::ReasoningEnd { message_id } => {
                if !self.spans.remove(message_id) {
                    return Err(violation(
                        "reasoning",
                        format!("No active reasoning span found with ID '{message_id}'"),
                    ));
                }
            }
            Body::ReasoningMessageStart { message_id, .. } => {
                if !self.reasoning_open.insert(message_id.clone()) {
                    return Err(violation(
                        "reasoning",
                        format!("Reasoning message '{message_id}' is already open"),
                    ));
                }
            }
            Body::ReasoningMessageContent { message_id, .. } => {
                if !self.reasoning_open.contains(message_id) {
                    return Err(violation(
                        "reasoning",
                        format!("No active reasoning message found with ID '{message_id}'"),
                    ));
                }
            }
            Body::ReasoningMessageEnd { message_id } => {
                if !self.reasoning_open.remove(message_id) {
                    return Err(violation(
                        "reasoning",
                        format!("No active reasoning message found with ID '{message_id}'"),
                    ));
                }
            }
            Body::StateSnapshot { snapshot } => self.state = Some(snapshot.clone()),
            Body::StateDelta { delta } => {
                let base = self
                    .state
                    .clone()
                    .unwrap_or_else(|| Value::Object(Map::new()));
                match super::patch::apply(&base, delta) {
                    Ok(next) => self.state = Some(next),
                    Err(e) => self
                        .warnings
                        .push(format!("Failed to apply state patch: {e}")),
                }
            }
            Body::MessagesSnapshot { messages } => {
                let ids: HashSet<&str> = messages.iter().map(|m| m.id()).collect();
                // Held messages the snapshot omits are dropped; activity and reasoning ones stay unless restated.
                self.messages.retain(|m| {
                    ids.contains(m.id.as_str())
                        || matches!(m.role.as_str(), "activity" | "reasoning")
                });
                for m in messages {
                    let folded = fold_message(m);
                    match self.messages.iter_mut().find(|x| x.id == folded.id) {
                        Some(x) => *x = folded,
                        None => self.messages.push(folded),
                    }
                }
            }
            Body::ActivitySnapshot {
                message_id,
                activity_type,
                content,
                replace,
            } => {
                let exists = self.messages.iter().any(|m| &m.id == message_id);
                if !exists || replace.unwrap_or(true) {
                    let f = Folded {
                        id: message_id.clone(),
                        role: "activity".into(),
                        content: Content::Parts(vec![serde_json::json!({
                            "activityType": activity_type, "content": content})]),
                        tool_call_id: None,
                        subagent_run_id: sub.clone(),
                    };
                    match self.messages.iter_mut().find(|m| &m.id == message_id) {
                        Some(m) => *m = f,
                        None => self.messages.push(f),
                    }
                }
            }
            Body::SubagentStarted {
                subagent_run_id, ..
            } => {
                self.subagents.insert(subagent_run_id.clone());
            }
            Body::SubagentFinished {
                subagent_run_id,
                outcome,
                ..
            } => {
                if !self.subagents.remove(subagent_run_id) {
                    return Err(violation(
                        "subagent",
                        format!("Cannot finish subagent '{subagent_run_id}': it was not started"),
                    ));
                }
                let _ = matches!(outcome, Some(SubagentOutcome::Suspended { .. }));
            }
            Body::SubagentError {
                subagent_run_id, ..
            } => {
                if !self.subagents.remove(subagent_run_id) {
                    return Err(violation(
                        "subagent",
                        format!("Cannot end subagent '{subagent_run_id}': it was not started"),
                    ));
                }
            }
            Body::ActivityDelta {
                message_id, patch, ..
            } => {
                let held = self
                    .messages
                    .iter_mut()
                    .find(|m| &m.id == message_id && m.role == "activity");
                let content = held.as_ref().and_then(|m| match &m.content {
                    Content::Parts(p) => p.first().map(|v| v["content"].clone()),
                    _ => None,
                });
                match (held, content) {
                    (Some(m), Some(base)) => match super::patch::apply(&base, patch) {
                        Ok(next) => {
                            if let Content::Parts(p) = &mut m.content {
                                p[0]["content"] = next;
                            }
                        }
                        Err(e) => self
                            .warnings
                            .push(format!("Failed to apply activity patch: {e}")),
                    },
                    _ => self.warnings.push(format!(
                        "Failed to apply activity patch: no activity message '{message_id}'"
                    )),
                }
            }
            Body::ReasoningMessageChunk { .. }
            | Body::TextMessageChunk { .. }
            | Body::ToolCallChunk { .. }
            | Body::ReasoningEncryptedValue { .. }
            | Body::Raw { .. } => {}
            Body::Custom { name, .. } => {
                if name == "on_interrupt" {
                    self.legacy_interrupt = true;
                }
            }
        }
        Ok(())
    }

    /// A continuation agrees with the owner its opener named: a different `subagentRunId` on both is fatal.
    fn same_owner(
        &self,
        opener: Option<&Option<String>>,
        now: &Option<String>,
        id: &str,
        what: &str,
    ) -> Result<(), Violation> {
        let Some(opener) = opener else {
            return Err(violation(
                "not_open",
                format!("No active {what} found with ID '{id}'"),
            ));
        };
        if let (Some(a), Some(b)) = (opener, now)
            && a != b
        {
            return Err(violation(
                "attribution",
                format!(
                    "The subagentRunId '{b}' of {what} '{id}' does not match its opener's '{a}'"
                ),
            ));
        }
        Ok(())
    }

    fn open_at_finish(&self) -> Result<(), Violation> {
        if let Some(id) = self.text_open.keys().next() {
            return Err(violation(
                "open_at_finish",
                format!("Cannot send 'RUN_FINISHED' while messages are still active: {id}"),
            ));
        }
        if let Some(id) = self.tool_open.keys().next() {
            return Err(violation(
                "open_at_finish",
                format!("Cannot send 'RUN_FINISHED' while tool calls are still active: {id}"),
            ));
        }
        if let Some(s) = self.steps.first() {
            return Err(violation(
                "open_at_finish",
                format!("Cannot send 'RUN_FINISHED' while steps are still active: {s}"),
            ));
        }
        if let Some(id) = self.spans.iter().chain(self.reasoning_open.iter()).next() {
            return Err(violation(
                "open_at_finish",
                format!("Cannot send 'RUN_FINISHED' while reasoning is still active: {id}"),
            ));
        }
        if let Some(id) = self.subagents.iter().next() {
            return Err(violation(
                "open_at_finish",
                format!("Cannot send 'RUN_FINISHED' while subagents are still active: {id}"),
            ));
        }
        Ok(())
    }

    /// The calls the stream started and never answered, in the order they were made: what a consumer derives when
    /// the success outcome names none (the spec: absence is never "nothing pending").
    pub(crate) fn unanswered_calls(&self) -> Vec<String> {
        self.calls
            .iter()
            .filter(|c| c.result.is_none())
            .map(|c| c.id.clone())
            .collect()
    }

    /// The text the assistant said: its messages, in order, joined by a blank line. A subagent's are not the run's.
    pub(crate) fn assistant_text(&self) -> String {
        self.messages
            .iter()
            .filter(|m| {
                m.role == "assistant" && m.subagent_run_id.is_none() && !self.known.contains(&m.id)
            })
            .filter_map(|m| match &m.content {
                Content::Text(t) if !t.trim().is_empty() => Some(t.trim().to_string()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

fn fold_message(m: &super::types::Message) -> Folded {
    use super::types::Message as M;
    let (role, content, tool_call_id) = match m {
        M::Developer { content, .. } => ("developer", Content::Text(content.clone()), None),
        M::System { content, .. } => ("system", Content::Text(content.clone()), None),
        M::Assistant { content, .. } => (
            "assistant",
            Content::Text(content.clone().unwrap_or_default()),
            None,
        ),
        M::User { content, .. } => ("user", content.clone(), None),
        M::Tool {
            content,
            tool_call_id,
            ..
        } => ("tool", content.clone(), Some(tool_call_id.clone())),
        M::Activity {
            activity_type,
            content,
            ..
        } => (
            "activity",
            Content::Parts(vec![
                serde_json::json!({"activityType": activity_type, "content": content}),
            ]),
            None,
        ),
        M::Reasoning { content, .. } => ("reasoning", Content::Text(content.clone()), None),
    };
    Folded {
        id: m.id().to_string(),
        role: role.into(),
        content,
        tool_call_id,
        subagent_run_id: None,
    }
}

fn kind_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// The 31 event types of 1.0.
const KNOWN: [&str; 31] = [
    "RUN_STARTED",
    "RUN_FINISHED",
    "RUN_ERROR",
    "STEP_STARTED",
    "STEP_FINISHED",
    "TEXT_MESSAGE_START",
    "TEXT_MESSAGE_CONTENT",
    "TEXT_MESSAGE_END",
    "TEXT_MESSAGE_CHUNK",
    "TOOL_CALL_START",
    "TOOL_CALL_ARGS",
    "TOOL_CALL_END",
    "TOOL_CALL_CHUNK",
    "TOOL_CALL_RESULT",
    "REASONING_START",
    "REASONING_END",
    "REASONING_MESSAGE_START",
    "REASONING_MESSAGE_CONTENT",
    "REASONING_MESSAGE_END",
    "REASONING_MESSAGE_CHUNK",
    "REASONING_ENCRYPTED_VALUE",
    "STATE_SNAPSHOT",
    "STATE_DELTA",
    "MESSAGES_SNAPSHOT",
    "ACTIVITY_SNAPSHOT",
    "ACTIVITY_DELTA",
    "SUBAGENT_STARTED",
    "SUBAGENT_FINISHED",
    "SUBAGENT_ERROR",
    "RAW",
    "CUSTOM",
];
