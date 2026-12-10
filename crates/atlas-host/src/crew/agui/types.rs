//! The AG-UI 1.0 wire types: the events, the run input and what they carry. Our own serde types, written from the
//! hash-pinned schema (`data/agui/schema-1.0.json`, `data/agui/PINNED`), no SDK: the schema is the authority for
//! structure, the spec's prose (`docs/architecture/crew-autonomous-organizations/agui.md`) for behaviour.
//!
//! * **Absent means absent.** Every optional field is `Option` with `skip_serializing_if`, so a value hostd emits
//!   never has a `null` optional (the schema rejects it). The open-by-key objects (`metadata`, `state`, a
//!   `result`, a `payload`) are `serde_json` values: a `null` inside them is data.
//! * **Tolerant reader, strict writer.** Reading ignores a property it does not know; [`unknown_keys`] says which
//!   ones, so the consumer can warn. Writing emits only what the schema defines.
//! * **One envelope.** `timestamp`, `rawEvent`, `metadata` and `subagentRunId` ride in [`Envelope`], flattened next
//!   to the event's own fields, so no variant repeats them.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The protocol version hostd speaks and declares on both `RunAgentInput` and `RUN_STARTED`.
pub(crate) const PROTOCOL_VERSION: &str = "1.0";

/// The fields every event may carry besides its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Envelope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_event: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Map<String, Value>>,
    /// On the events that can be attributed to a subagent, never on `RUN_*` or `MESSAGES_SNAPSHOT`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagent_run_id: Option<String>,
}

/// One event: its body (the `type` and the fields of that type) and the envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Event {
    #[serde(flatten)]
    pub body: Body,
    #[serde(flatten)]
    pub env: Envelope,
}

impl Event {
    pub(crate) fn new(body: Body) -> Self {
        Self {
            body,
            env: Envelope::default(),
        }
    }

    /// The same event with one `metadata` key set (the `dev.atlas` extras of hostd's projection).
    pub(crate) fn with_meta(mut self, key: &str, value: Value) -> Self {
        self.env
            .metadata
            .get_or_insert_with(Map::new)
            .insert(key.to_string(), value);
        self
    }

    /// The wire name of the event's type: `TEXT_MESSAGE_START`.
    pub(crate) fn type_name(&self) -> &'static str {
        self.body.type_name()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "SCREAMING_SNAKE_CASE",
    rename_all_fields = "camelCase"
)]
// A wire type read and written one event at a time: the size of its largest variant (a run's input echo) costs nothing
// worth a box on every construction.
#[allow(clippy::large_enum_variant)]
pub(crate) enum Body {
    RunStarted {
        thread_id: String,
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        protocol_version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input: Option<RunAgentInput>,
    },
    RunFinished {
        thread_id: String,
        run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<Outcome>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Vec<TokenUsage>>,
    },
    RunError {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<Vec<TokenUsage>>,
    },
    StepStarted {
        step_name: String,
    },
    StepFinished {
        step_name: String,
    },
    TextMessageStart {
        message_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<TextRole>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    TextMessageContent {
        message_id: String,
        delta: String,
    },
    TextMessageEnd {
        message_id: String,
    },
    TextMessageChunk {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<TextRole>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    ToolCallStart {
        tool_call_id: String,
        tool_call_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
    },
    ToolCallArgs {
        tool_call_id: String,
        delta: String,
    },
    ToolCallEnd {
        tool_call_id: String,
    },
    ToolCallChunk {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_call_name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
    },
    ToolCallResult {
        message_id: String,
        tool_call_id: String,
        /// A string, or an ordered list of content parts (kept as they came).
        content: Content,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<ToolRole>,
    },
    ReasoningStart {
        message_id: String,
    },
    ReasoningEnd {
        message_id: String,
    },
    ReasoningMessageStart {
        message_id: String,
        role: ReasoningRole,
    },
    ReasoningMessageContent {
        message_id: String,
        delta: String,
    },
    ReasoningMessageEnd {
        message_id: String,
    },
    ReasoningMessageChunk {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
    },
    ReasoningEncryptedValue {
        subtype: EncryptedSubtype,
        entity_id: String,
        encrypted_value: String,
    },
    StateSnapshot {
        snapshot: Value,
    },
    StateDelta {
        /// RFC 6902 operations, as they came: an operation this reader does not know is dropped with a warning.
        delta: Vec<Value>,
    },
    MessagesSnapshot {
        messages: Vec<Message>,
    },
    ActivitySnapshot {
        message_id: String,
        activity_type: String,
        content: Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace: Option<bool>,
    },
    ActivityDelta {
        message_id: String,
        activity_type: String,
        patch: Vec<Value>,
    },
    SubagentStarted {
        subagent_run_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_subagent_run_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_tool_call_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
    },
    SubagentFinished {
        subagent_run_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<SubagentOutcome>,
    },
    SubagentError {
        subagent_run_id: String,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    Raw {
        event: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
    Custom {
        name: String,
        value: Value,
    },
}

impl Body {
    pub(crate) fn type_name(&self) -> &'static str {
        match self {
            Body::RunStarted { .. } => "RUN_STARTED",
            Body::RunFinished { .. } => "RUN_FINISHED",
            Body::RunError { .. } => "RUN_ERROR",
            Body::StepStarted { .. } => "STEP_STARTED",
            Body::StepFinished { .. } => "STEP_FINISHED",
            Body::TextMessageStart { .. } => "TEXT_MESSAGE_START",
            Body::TextMessageContent { .. } => "TEXT_MESSAGE_CONTENT",
            Body::TextMessageEnd { .. } => "TEXT_MESSAGE_END",
            Body::TextMessageChunk { .. } => "TEXT_MESSAGE_CHUNK",
            Body::ToolCallStart { .. } => "TOOL_CALL_START",
            Body::ToolCallArgs { .. } => "TOOL_CALL_ARGS",
            Body::ToolCallEnd { .. } => "TOOL_CALL_END",
            Body::ToolCallChunk { .. } => "TOOL_CALL_CHUNK",
            Body::ToolCallResult { .. } => "TOOL_CALL_RESULT",
            Body::ReasoningStart { .. } => "REASONING_START",
            Body::ReasoningEnd { .. } => "REASONING_END",
            Body::ReasoningMessageStart { .. } => "REASONING_MESSAGE_START",
            Body::ReasoningMessageContent { .. } => "REASONING_MESSAGE_CONTENT",
            Body::ReasoningMessageEnd { .. } => "REASONING_MESSAGE_END",
            Body::ReasoningMessageChunk { .. } => "REASONING_MESSAGE_CHUNK",
            Body::ReasoningEncryptedValue { .. } => "REASONING_ENCRYPTED_VALUE",
            Body::StateSnapshot { .. } => "STATE_SNAPSHOT",
            Body::StateDelta { .. } => "STATE_DELTA",
            Body::MessagesSnapshot { .. } => "MESSAGES_SNAPSHOT",
            Body::ActivitySnapshot { .. } => "ACTIVITY_SNAPSHOT",
            Body::ActivityDelta { .. } => "ACTIVITY_DELTA",
            Body::SubagentStarted { .. } => "SUBAGENT_STARTED",
            Body::SubagentFinished { .. } => "SUBAGENT_FINISHED",
            Body::SubagentError { .. } => "SUBAGENT_ERROR",
            Body::Raw { .. } => "RAW",
            Body::Custom { .. } => "CUSTOM",
        }
    }
}

/// The roles a text message may open with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum TextRole {
    Developer,
    System,
    Assistant,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ToolRole {
    Tool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ReasoningRole {
    Reasoning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum EncryptedSubtype {
    #[serde(rename = "tool-call")]
    ToolCall,
    #[serde(rename = "message")]
    Message,
}

/// A tool result or a user message body: a string, or an ordered list of content parts (kept as they came; hostd
/// reads only their text).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Content {
    Text(String),
    Parts(Vec<Value>),
}

impl Content {
    /// The text of the content: the string, or the `text` parts concatenated in order (the lossy rendering the
    /// spec allows a consumer that holds only a string).
    pub(crate) fn text(&self) -> String {
        match self {
            Content::Text(s) => s.clone(),
            Content::Parts(parts) => parts
                .iter()
                .filter(|p| p["type"] == "text")
                .filter_map(|p| p["text"].as_str())
                .collect(),
        }
    }
}

/// How a finished run ended. Absent on the wire means success.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Outcome {
    Success {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending_tool_call_ids: Option<Vec<String>>,
    },
    /// At least one interrupt: the schema refuses an empty list ([`Outcome::interrupt`] cannot build one).
    Interrupt {
        interrupts: Vec<Interrupt>,
    },
    Cancelled,
}

impl Outcome {
    /// An interrupt outcome, or `None` for an empty list.
    pub(crate) fn interrupt(interrupts: Vec<Interrupt>) -> Option<Self> {
        (!interrupts.is_empty()).then_some(Outcome::Interrupt { interrupts })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(crate) enum SubagentOutcome {
    Success,
    Suspended {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interrupt_ids: Option<Vec<String>>,
    },
}

/// What a run needs from outside, and how to answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Interrupt {
    pub id: String,
    /// An open string: the protocol does not classify the reasons.
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// A JSON Schema of the answer, opaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_schema: Option<Value>,
    /// Conventionally ISO 8601; the schema does not constrain it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ResumeStatus {
    Resolved,
    Cancelled,
}

/// One answer of the `resume` list of a run input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResumeEntry {
    pub interrupt_id: String,
    pub status: ResumeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Map<String, Value>>,
}

/// Token counts of one provider and model. `input_tokens` includes cached reads and cache writes; an absent count
/// is not zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TokenUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_input_tokens: Option<u64>,
}

/// A message of the conversation. Kept loose where hostd does not read it (content parts, tool-call arguments).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "role",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Message {
    Developer {
        id: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    System {
        id: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Assistant {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        content: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_calls: Option<Vec<ToolCall>>,
    },
    User {
        id: String,
        content: Content,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Tool {
        id: String,
        content: Content,
        tool_call_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Activity {
        id: String,
        activity_type: String,
        content: Map<String, Value>,
    },
    Reasoning {
        id: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        encrypted_value: Option<String>,
    },
}

impl Message {
    pub(crate) fn id(&self) -> &str {
        match self {
            Message::Developer { id, .. }
            | Message::System { id, .. }
            | Message::Assistant { id, .. }
            | Message::User { id, .. }
            | Message::Tool { id, .. }
            | Message::Activity { id, .. }
            | Message::Reasoning { id, .. } => id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: ToolCallKind,
    pub function: FunctionCall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ToolCallKind {
    Function,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct FunctionCall {
    pub name: String,
    /// The argument text, conventionally a JSON document.
    pub arguments: String,
}

/// A tool the application offers the agent (a frontend tool).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Tool {
    pub name: String,
    pub description: String,
    /// A JSON Schema of the arguments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
}

/// A grounding pair the application injects.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Context {
    pub description: String,
    pub value: String,
}

/// The body of the POST that starts a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunAgentInput {
    pub thread_id: String,
    pub run_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    /// The complete history: the protocol has no side channel through which earlier turns arrive.
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Tool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<Vec<Context>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarded_props: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Vec<ResumeEntry>>,
}

/// The top-level property names of `raw` that the schema does not define for an event of this type, for the
/// consumer's "stripped an unknown property" warning. Nested open objects are never inspected.
pub(crate) fn unknown_keys(raw: &Value) -> Vec<String> {
    let Some(obj) = raw.as_object() else {
        return vec![];
    };
    let known = known_props(obj.get("type").and_then(Value::as_str).unwrap_or_default());
    obj.keys()
        .filter(|k| !known.contains(&k.as_str()))
        .cloned()
        .collect()
}

const ENVELOPE_KEYS: [&str; 5] = ["type", "timestamp", "rawEvent", "metadata", "subagentRunId"];

fn known_props(ty: &str) -> Vec<&'static str> {
    let own: &[&str] = match ty {
        "RUN_STARTED" => &[
            "threadId",
            "runId",
            "protocolVersion",
            "parentRunId",
            "input",
        ],
        "RUN_FINISHED" => &["threadId", "runId", "result", "outcome", "usage"],
        "RUN_ERROR" => &["message", "code", "usage"],
        "STEP_STARTED" | "STEP_FINISHED" => &["stepName"],
        "TEXT_MESSAGE_START" => &["messageId", "role", "name"],
        "TEXT_MESSAGE_CONTENT" => &["messageId", "delta"],
        "TEXT_MESSAGE_END" | "REASONING_START" | "REASONING_END" | "REASONING_MESSAGE_END" => {
            &["messageId"]
        }
        "TEXT_MESSAGE_CHUNK" => &["messageId", "role", "delta", "name"],
        "TOOL_CALL_START" => &["toolCallId", "toolCallName", "parentMessageId"],
        "TOOL_CALL_ARGS" => &["toolCallId", "delta"],
        "TOOL_CALL_END" => &["toolCallId"],
        "TOOL_CALL_CHUNK" => &["toolCallId", "toolCallName", "parentMessageId", "delta"],
        "TOOL_CALL_RESULT" => &["messageId", "toolCallId", "content", "role"],
        "REASONING_MESSAGE_START" => &["messageId", "role"],
        "REASONING_MESSAGE_CONTENT" => &["messageId", "delta"],
        "REASONING_MESSAGE_CHUNK" => &["messageId", "delta"],
        "REASONING_ENCRYPTED_VALUE" => &["subtype", "entityId", "encryptedValue"],
        "STATE_SNAPSHOT" => &["snapshot"],
        "STATE_DELTA" => &["delta"],
        "MESSAGES_SNAPSHOT" => &["messages"],
        "ACTIVITY_SNAPSHOT" => &["messageId", "activityType", "content", "replace"],
        "ACTIVITY_DELTA" => &["messageId", "activityType", "patch"],
        "SUBAGENT_STARTED" => &[
            "subagentRunId",
            "name",
            "description",
            "parentSubagentRunId",
            "parentToolCallId",
            "parentMessageId",
        ],
        "SUBAGENT_FINISHED" => &["subagentRunId", "result", "outcome"],
        "SUBAGENT_ERROR" => &["subagentRunId", "message", "code"],
        "RAW" => &["event", "source"],
        "CUSTOM" => &["name", "value"],
        _ => &[],
    };
    ENVELOPE_KEYS.iter().chain(own).copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_event_serializes_with_its_type_camel_case_fields_and_no_null_optionals() {
        let e = Event::new(Body::ToolCallStart {
            tool_call_id: "c1".into(),
            tool_call_name: "Bash".into(),
            parent_message_id: None,
        })
        .with_meta("dev.atlas", json!({"ok": true}));
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type": "TOOL_CALL_START", "toolCallId": "c1", "toolCallName": "Bash",
                   "metadata": {"dev.atlas": {"ok": true}}})
        );
    }

    #[test]
    fn an_interrupt_outcome_cannot_be_built_empty() {
        assert!(Outcome::interrupt(vec![]).is_none());
        let i = Interrupt {
            id: "i1".into(),
            reason: "choose".into(),
            message: None,
            tool_call_id: None,
            response_schema: None,
            expires_at: None,
            metadata: None,
        };
        let o = Outcome::interrupt(vec![i]).unwrap();
        assert_eq!(
            serde_json::to_value(o).unwrap(),
            json!({"type": "interrupt", "interrupts": [{"id": "i1", "reason": "choose"}]})
        );
    }

    #[test]
    fn a_read_event_keeps_its_envelope_and_ignores_what_it_does_not_know() {
        let raw = json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m", "delta": "hi",
                         "subagentRunId": "s1", "somethingNew": 1});
        let e: Event = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(e.env.subagent_run_id.as_deref(), Some("s1"));
        assert!(matches!(&e.body, Body::TextMessageContent { delta, .. } if delta == "hi"));
        assert_eq!(unknown_keys(&raw), vec!["somethingNew".to_string()]);
    }

    #[test]
    fn a_tool_result_content_is_a_string_or_parts_and_text_reads_only_the_text_parts() {
        let s: Content = serde_json::from_value(json!("3 results")).unwrap();
        assert_eq!(s.text(), "3 results");
        let p: Content = serde_json::from_value(json!([
            {"type": "text", "text": "a"},
            {"type": "document", "source": {"type": "url", "value": "https://x"}},
            {"type": "text", "text": "b"}
        ]))
        .unwrap();
        assert_eq!(p.text(), "ab");
    }
}
