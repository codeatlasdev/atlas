//! The projection of the events only the chat reads.
//!
//! | `crew_run` event          | AG-UI                                                                          |
//! |---------------------------|--------------------------------------------------------------------------------|
//! | `message`                 | what was not streamed of it, then `TEXT_MESSAGE_END`                           |
//! | `reasoning`               | `REASONING_START` / `REASONING_END`, no thought                                |
//! | `child`                   | `ACTIVITY_SNAPSHOT dev.atlas.child`: kind, name and state, never what it said  |
//! | `plan`                    | `ACTIVITY_SNAPSHOT dev.atlas.plan`                                             |
//! | `retrying`, `stalled`, `notice` | `ACTIVITY_SNAPSHOT dev.atlas.notice {code, params}`                      |
//! | `context`                 | `CUSTOM dev.atlas.context {used, max}`                                         |
//! | `picture`                 | `ACTIVITY_SNAPSHOT dev.atlas.picture`: type, size and origin only              |
//! | `files`, `parent` of a call | `metadata["dev.atlas"]` of its `TOOL_CALL_RESULT`                            |

use serde_json::{Map, Value, json};

use super::{Projector, Source, obj, s};
use crate::crew::agui::types::{Body, Event, TextRole};

/// Whether `ty` is one of this module's events.
pub(super) fn owns(ty: &str) -> bool {
    matches!(
        ty,
        "message"
            | "reasoning"
            | "child"
            | "plan"
            | "retrying"
            | "stalled"
            | "notice"
            | "context"
            | "picture"
    )
}

/// What a call's end says beyond whether it worked.
pub(super) fn tool_meta(event: &Value, src: &dyn Source, meta: &mut Map<String, Value>) {
    if let Some(parent) = event["parent"].as_str() {
        meta.insert("parent".into(), json!(parent));
    }
    if let Some(files) = event["files"].as_array() {
        let mut files = files.clone();
        for f in &mut files {
            if let Some(path) = f["path"].as_str() {
                f["path"] = json!(src.scrub(path));
            }
        }
        meta.insert("files".into(), Value::Array(files));
    }
}

/// A key the event did not have is not said as `null`.
fn activity(message_id: String, kind: &str, content: Value) -> Event {
    Event::new(Body::ActivitySnapshot {
        message_id,
        activity_type: format!("dev.atlas.{kind}"),
        content: obj(content)
            .into_iter()
            .filter(|(_, v)| !v.is_null())
            .collect(),
        replace: Some(true),
    })
}

impl Projector {
    pub(super) fn close_reasoning(&mut self, out: &mut Vec<Event>) {
        if let Some(message_id) = self.reasoning.take() {
            out.push(Event::new(Body::ReasoningEnd { message_id }));
        }
    }

    pub(super) fn chat(
        &mut self,
        seq: u64,
        ty: &str,
        event: &Value,
        src: &dyn Source,
        out: &mut Vec<Event>,
    ) {
        match ty {
            "message" => self.message(event, src, out),
            "reasoning" => {
                self.close_reasoning(out);
                if event["done"] != true {
                    let message_id = format!("r-{}-{}", self.task_id, s(event, "id"));
                    self.reasoning = Some(message_id.clone());
                    out.push(Event::new(Body::ReasoningStart { message_id }));
                }
            }
            "child" => {
                let content = json!({"kind": event["kind"], "name": src.scrub(&s(event, "name")),
                                     "state": event["state"]});
                out.push(activity(
                    format!("child-{}", s(event, "id")),
                    "child",
                    content,
                ));
            }
            "plan" => {
                let items: Vec<Value> = event["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| json!({"text": src.scrub(&s(i, "text")), "status": i["status"]}))
                    .collect();
                let id = format!("plan-{}", self.task_id);
                out.push(activity(id, "plan", json!({"items": items})));
            }
            // Its size and where it came from; what it is stays with who may read the task's attachments.
            "picture" => {
                let content = json!({"mime": event["mime"], "width": event["width"],
                                     "height": event["height"], "origin": event["origin"]});
                let id = format!("picture-{}-{seq}", self.task_id);
                out.push(activity(id, "picture", content));
            }
            "context" => out.push(Event::new(Body::Custom {
                name: "dev.atlas.context".into(),
                value: json!({"used": event["used"], "max": event["max"]}),
            })),
            _ => {
                let (code, mut params) = if ty == "notice" {
                    (s(event, "code"), obj(event["params"].clone()))
                } else {
                    let mut params = obj(event.clone());
                    params.remove("type");
                    (ty.to_string(), params)
                };
                for v in params.values_mut() {
                    if let Some(text) = v.as_str() {
                        *v = json!(src.scrub(text));
                    }
                }
                let id = format!("notice-{}-{seq}", self.task_id);
                out.push(activity(
                    id,
                    "notice",
                    json!({"code": code, "params": params}),
                ));
            }
        }
    }

    /// A settled message: what of it was not streamed, and its end. A sub-agent's is not the run's own.
    fn message(&mut self, event: &Value, src: &dyn Source, out: &mut Vec<Event>) {
        if !event["parent"].is_null() || self.settled_text {
            return;
        }
        let message = s(event, "id");
        let id = format!("m-{}-{message}", self.task_id);
        let text = src.scrub(&s(event, "text"));
        let sent = self.sent.get(&message).copied().unwrap_or(0);
        let tail: String = text.chars().skip(sent).collect();
        if !tail.is_empty() {
            if self.text.as_deref() != Some(id.as_str()) {
                // Already ended: its end was said, and a truncated text has no tail to add.
                if sent > 0 {
                    return;
                }
                self.close_text(out);
                out.push(Event::new(Body::TextMessageStart {
                    message_id: id.clone(),
                    role: Some(TextRole::Assistant),
                    name: None,
                }));
                self.text = Some(id.clone());
            }
            self.sent.insert(message, sent + tail.chars().count());
            out.push(Event::new(Body::TextMessageContent {
                message_id: id.clone(),
                delta: tail,
            }));
            self.streamed = true;
        }
        if self.text.as_deref() == Some(id.as_str()) {
            self.close_text(out);
        }
    }
}
