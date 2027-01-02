//! What omp runs behind the turn (a `bash` or `eval` call it went on without) and what its advisors say. A `task`'s
//! jobs are its helpers, which [`super::helpers`] shows.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chat::driver::{Out, Outs, notice};
use crate::engine_events::{ChildKind, ItemState, RunEvent, summarize};

/// The jobs still running: omp's id to what was run.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Jobs(BTreeMap<String, String>);

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// `call`: the one that left it behind, which its row stands for.
fn told(id: &str, command: &str, call: Option<&str>, state: ItemState, out: &mut Outs) {
    out.push_back(Out::Event(RunEvent::Child {
        id: id.into(),
        parent: call.map(Into::into),
        kind: ChildKind::Background,
        name: if command.is_empty() { id } else { command }.into(),
        title: None,
        brief: None,
        agent: None,
        task: None,
        state,
        result: None,
    }));
}

impl Jobs {
    fn ended(&mut self, id: &str, status: &str, out: &mut Outs) {
        let state = match status {
            "completed" => ItemState::Done,
            "failed" => ItemState::Failed,
            "cancelled" | "aborted" => ItemState::Cancelled,
            _ => return,
        };
        if let Some(title) = self.0.remove(id) {
            told(id, &title, None, state, out);
        }
    }

    /// A call of `tool` ended: it may have left a job behind, brought the end of some, or stopped one.
    pub(super) fn call(
        &mut self,
        (call, tool): (&str, &str),
        input: &Value,
        details: &Value,
        ok: bool,
        out: &mut Outs,
    ) {
        let left = &details["async"];
        if left["state"] == "running" && matches!(text(&left["type"]), "bash" | "eval") {
            let id = text(&left["jobId"]);
            let run = input["command"].as_str().or(input["title"].as_str());
            let title = summarize(run.unwrap_or_default());
            if !id.is_empty() {
                told(id, &title, Some(call), ItemState::Running, out);
                self.0.insert(id.into(), title);
            }
        }
        // What a `cmd &` leaves running: no row of the call's, which ran on past it.
        for job in details["backgroundJobs"].as_array().into_iter().flatten() {
            let (id, title) = (text(&job["id"]), summarize(text(&job["label"])));
            if !id.is_empty() {
                told(id, &title, None, ItemState::Running, out);
                self.0.insert(id.into(), title);
            }
        }
        if tool == "wait" {
            for job in details["jobs"].as_array().into_iter().flatten() {
                self.ended(text(&job["id"]), text(&job["status"]), out);
            }
        }
        let stopped = text(&input["path"])
            .strip_prefix("proc://")
            .and_then(|p| p.strip_suffix("/kill"));
        if ok && let Some(id) = stopped.filter(|_| tool == "write") {
            self.ended(id, "cancelled", out);
        }
    }

    /// A record omp put in the conversation by itself.
    pub(super) fn custom(&mut self, message: &Value, out: &mut Outs) {
        let details = &message["details"];
        match text(&message["customType"]) {
            "async-result" => {
                for job in details["jobs"].as_array().into_iter().flatten() {
                    self.ended(text(&job["jobId"]), text(&job["status"]), out);
                }
            }
            "advisor" => {
                for note in details["notes"].as_array().into_iter().flatten() {
                    let said = text(&note["note"]);
                    if !said.is_empty() {
                        let severity = text(&note["severity"]);
                        notice(out, "advisor", &[("note", said), ("severity", severity)]);
                    }
                }
            }
            _ => {}
        }
    }

    /// omp says nothing can wake it any more: how what is still listed ended was not said.
    pub(super) fn settled(&mut self, out: &mut Outs) {
        for (id, title) in std::mem::take(&mut self.0) {
            told(&id, &title, None, ItemState::Unknown, out);
        }
    }
}

/// What another of omp's own agents wrote to this one.
pub(super) fn heard(message: &Value, out: &mut Outs) {
    let details = &message["details"];
    let (from, said) = (text(&details["from"]), text(&details["message"]));
    if message["customType"] == "irc:incoming" && !said.is_empty() {
        notice(out, "heard", &[("from", from), ("message", said)]);
    }
}

#[cfg(test)]
mod tests {
    use super::super::Omp;
    use crate::chat::driver::{Driver, Out, Outs};
    use serde_json::{Value, json};

    // The shapes are those omp 19 writes to its session file for the same records.
    fn told(omp: &mut Omp, frames: &[Value]) -> Vec<Value> {
        let mut out = Outs::new();
        for frame in frames {
            omp.line(frame, &mut out);
        }
        out.into_iter()
            .filter_map(|o| match o {
                Out::Event(e) => Some(serde_json::to_value(e).unwrap()),
                _ => None,
            })
            .collect()
    }

    fn backgrounded(id: &str, command: &str) -> [Value; 2] {
        [
            json!({"type": "tool_execution_start", "toolCallId": id, "toolName": "bash", "args": {"command": command}}),
            json!({"type": "tool_execution_end", "toolCallId": id, "toolName": "bash", "isError": false, "result": {
                "content": [{"type": "text", "text": "backgrounded"}],
                "details": {"async": {"state": "running", "jobId": id, "type": "bash"}}}}),
        ]
    }

    fn children(events: &[Value]) -> Vec<(&str, &str, &str)> {
        events
            .iter()
            .filter(|e| e["type"] == "child")
            .map(|e| {
                (
                    e["id"].as_str().unwrap(),
                    e["state"].as_str().unwrap(),
                    e["name"].as_str().unwrap_or_default(),
                )
            })
            .collect()
    }

    // The chat said only "Working": nothing showed what ran behind the turn, or that it ended.
    #[test]
    fn a_background_job_is_listed_until_its_end_is_said() {
        let mut omp = Omp::default();
        let mut frames = Vec::new();
        for (id, command) in [
            ("a", "cargo test"),
            ("b", "bun run check"),
            ("c", "sleep 9"),
            ("d", "x"),
        ] {
            frames.extend(backgrounded(id, command));
        }
        frames.push(json!({"type": "message_start", "message": {"role": "custom", "customType": "async-result",
            "details": {"jobs": [{"jobId": "a", "type": "bash", "status": "completed", "durationMs": 9}]}}}));
        frames.push(json!({"type": "tool_execution_end", "toolCallId": "w", "toolName": "wait", "isError": false,
            "result": {"content": [], "details": {"op": "wait", "jobs": [
                {"id": "b", "type": "bash", "status": "failed"}, {"id": "c", "type": "bash", "status": "running"}]}}}));
        frames.push(
            json!({"type": "tool_execution_start", "toolCallId": "k", "toolName": "write",
            "args": {"path": "proc://c/kill", "content": ""}}),
        );
        frames.push(json!({"type": "tool_execution_end", "toolCallId": "k", "toolName": "write", "isError": false,
            "result": {"content": []}}));
        frames.push(json!({"type": "session_settled"}));
        let events = told(&mut omp, &frames);
        let first = events.iter().find(|e| e["type"] == "child").unwrap();
        // Its row stands for the call, which would read as finished.
        assert_eq!(first["parent"], "a");
        assert_eq!(
            children(&events),
            [
                ("a", "running", "cargo test"),
                ("b", "running", "bun run check"),
                ("c", "running", "sleep 9"),
                ("d", "running", "x"),
                ("a", "done", "cargo test"),
                ("b", "failed", "bun run check"),
                ("c", "cancelled", "sleep 9"),
                ("d", "unknown", "x"),
            ]
        );
    }

    #[test]
    fn an_advisors_notes_and_a_compaction_are_said() {
        let events = told(
            &mut Omp::default(),
            &[
                json!({"type": "message_start", "message": {"role": "custom", "customType": "advisor",
                    "details": {"notes": [{"note": "Check the disk first.", "severity": "concern"}]}}}),
                json!({"type": "auto_compaction_start", "reason": "threshold"}),
                json!({"type": "auto_compaction_end", "aborted": false}),
            ],
        );
        assert_eq!(events[0]["code"], "advisor", "{events:#?}");
        assert_eq!(events[0]["params"]["note"], "Check the disk first.");
        assert_eq!(events[0]["params"]["severity"], "concern");
        assert_eq!(events[1]["params"]["state"], "start");
        assert!(events[2]["params"]["state"].is_null(), "{events:#?}");
    }
}
