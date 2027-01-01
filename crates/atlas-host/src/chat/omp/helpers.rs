//! omp's helpers (subagents) as events: `subagent_lifecycle` and `subagent_progress` (`omp://rpc.md`).
//!
//! The subscription level is `progress`, not `events`. `events` forwards every session event of every helper, and each
//! `message_update` of it carries the whole message so far: with 5 to 10 helpers that is hundreds of megabytes through
//! the chat's journal. `progress` is one small frame per helper at most every 150 ms, and says the calls (name, a
//! preview of the arguments, how they ended) and the last lines of the message being written. It has no call ids and no
//! whole messages, so both are rebuilt here, and nothing is told twice.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::super::driver::{Out, Outs, num, summary_of, text, tool_started};
use crate::engine_events::{ChildKind, ItemState, MAX_TEXT, RunEvent, brief};

/// The longest title taken from an assignment, in characters.
const MAX_TITLE: usize = 120;
/// The lines of a message omp's progress keeps: a message with as many may have lost its start.
const OUTPUT_LINES: usize = 8;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Helpers(HashMap<String, Helper>);

#[derive(Default, Serialize, Deserialize)]
struct Helper {
    parent: Option<String>,
    agent: Option<String>,
    description: Option<String>,
    brief: Option<String>,
    running: bool,
    /// The newest text of the message being written, and the last one told.
    said: String,
    told: String,
    messages: u64,
    requests: u64,
    calls: u64,
    open: Vec<Call>,
    /// The ended calls of the last frame, `(tool, args, endMs)`: what is not in it is new.
    recent: Vec<(String, String, u64)>,
}

#[derive(Serialize, Deserialize)]
struct Call {
    id: String,
    tool: String,
    args: String,
    input: Value,
    start: u64,
}

impl Helpers {
    pub(super) fn lifecycle(&mut self, p: &Value, out: &mut Outs) {
        let id = text(&p["id"]);
        if id.is_empty() {
            return;
        }
        let state = match text(&p["status"]) {
            "started" => ItemState::Running,
            "completed" => ItemState::Done,
            "aborted" => ItemState::Cancelled,
            _ => ItemState::Failed,
        };
        // A nested helper is `Outer.Inner`: it runs inside the helper, whose own calls have no id of omp's.
        let outer = id
            .rsplit_once('.')
            .map(|(outer, _)| outer)
            .filter(|outer| self.0.contains_key(*outer));
        let parent = outer.or(p["parentToolCallId"].as_str()).map(str::to_string);
        let h = self.0.entry(id.into()).or_default();
        h.parent = parent;
        if let Some(agent) = p["agent"].as_str() {
            h.agent = Some(agent.into());
        }
        if let Some(description) = p["description"].as_str() {
            h.description = Some(description.into());
        }
        if state == ItemState::Running {
            h.running = true;
            h.said.clear();
            h.told.clear();
            h.requests = 0;
            h.tell(id, state, None, out);
            return;
        }
        h.running = false;
        h.say(id, out);
        for call in std::mem::take(&mut h.open) {
            ended(id, call, None, None, out);
        }
        let result = (!h.told.is_empty()).then(|| h.told.chars().take(MAX_TEXT).collect());
        h.tell(id, state, result, out);
    }

    pub(super) fn progress(&mut self, p: &Value, out: &mut Outs) {
        let now = &p["progress"];
        let id = text(&now["id"]);
        // As omp: progress of a helper that did not start, or already ended, says nothing.
        let Some(h) = self.0.get_mut(id).filter(|h| h.running) else {
            return;
        };

        let mut changed = false;
        if let Some(d) = now["description"].as_str()
            && h.description.as_deref() != Some(d)
        {
            h.description = Some(d.into());
            changed = true;
        }
        if h.brief.is_none() {
            h.brief = brief(
                p["assignment"]
                    .as_str()
                    .or_else(|| p["task"].as_str())
                    .unwrap_or_default(),
            );
            changed |= h.brief.is_some();
        }
        if changed {
            h.tell(id, ItemState::Running, None, out);
        }

        let recent: Vec<&Value> = now["recentTools"]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        let mut seen = h.recent.clone();
        // Newest first: told oldest first.
        let new: Vec<&Value> = recent
            .iter()
            .rev()
            .filter(|t| {
                let key = key(t);
                match seen.iter().position(|s| *s == key) {
                    Some(at) => {
                        seen.swap_remove(at);
                        false
                    }
                    None => true,
                }
            })
            .copied()
            .collect();
        h.recent = recent.iter().map(|t| key(t)).collect();

        let current = now["currentTool"].as_str().filter(|tool| {
            let start = num(&now["currentToolStartMs"]);
            !h.open.iter().any(|c| c.tool == *tool && c.start == start)
        });

        // A message ends before the calls it makes, and omp counts it when it ends.
        let lines: Vec<&str> = now["recentOutput"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .filter_map(Value::as_str)
            .collect();
        let writing = lines.join("\n");
        let requests = num(&now["requests"]);
        let over = requests > h.requests || !new.is_empty() || current.is_some();
        h.requests = requests;
        if !writing.is_empty() {
            h.said = writing;
        }
        if over {
            h.say(id, out);
        }

        for t in new {
            let (tool, args, end) = (text(&t["tool"]), text(&t["args"]), num(&t["endMs"]));
            let call = match h.open.iter().position(|c| c.tool == tool && c.args == args) {
                Some(at) => h.open.remove(at),
                None => h.started(id, tool, args, &t["argsKey"], 0, out),
            };
            let ms = (call.start > 0).then(|| end.saturating_sub(call.start));
            ended(id, call, t["isError"].as_bool().map(|e| !e), ms, out);
        }
        if let Some(tool) = current {
            let call = h.started(
                id,
                tool,
                text(&now["currentToolArgs"]),
                &now["currentToolArgsKey"],
                num(&now["currentToolStartMs"]),
                out,
            );
            h.open.push(call);
        }
    }
}

impl Helper {
    fn tell(&self, id: &str, state: ItemState, result: Option<String>, out: &mut Outs) {
        let first = || {
            let line = self
                .brief
                .as_deref()?
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())?;
            Some(match line.char_indices().nth(MAX_TITLE) {
                Some((at, _)) => format!("{}…", &line[..at]),
                None => line.to_string(),
            })
        };
        out.push_back(Out::Event(RunEvent::Child {
            id: id.into(),
            parent: self.parent.clone(),
            kind: ChildKind::Subagent,
            name: id.into(),
            title: self.description.clone().or_else(first),
            brief: self.brief.clone(),
            agent: self.agent.clone(),
            task: None,
            state,
            result,
        }));
    }

    /// Tell the message held, once.
    fn say(&mut self, id: &str, out: &mut Outs) {
        let said = std::mem::take(&mut self.said);
        if said.is_empty() || said == self.told {
            return;
        }
        self.messages += 1;
        let cut = said.char_indices().nth(MAX_TEXT).map(|(at, _)| at);
        out.push_back(Out::Event(RunEvent::Message {
            id: format!("{id}:m{}", self.messages),
            text: cut.map_or_else(|| said.clone(), |at| said[..at].to_string()),
            truncated: cut.is_some() || said.lines().count() >= OUTPUT_LINES,
            last: false,
            parent: Some(id.into()),
        }));
        self.told = said;
    }

    fn started(
        &mut self,
        id: &str,
        tool: &str,
        args: &str,
        args_key: &Value,
        start: u64,
        out: &mut Outs,
    ) -> Call {
        self.calls += 1;
        let mut input = Map::new();
        if !args.is_empty() {
            // omp's preview, under the argument it was taken from; else one `summary_of` reads.
            let key = args_key
                .as_str()
                .filter(|k| summary_of(&json!({ *k: args })).is_some())
                .unwrap_or("description");
            input.insert(key.into(), args.into());
        }
        let call = Call {
            id: format!("{id}:{}", self.calls),
            tool: tool.into(),
            args: args.into(),
            input: input.into(),
            start,
        };
        tool_started(out, &call.id, tool, &call.input, Some(id));
        call
    }
}

fn key(t: &Value) -> (String, String, u64) {
    (
        text(&t["tool"]).into(),
        text(&t["args"]).into(),
        num(&t["endMs"]),
    )
}

/// `parent`'s call ended. No output: omp's progress has none.
fn ended(parent: &str, call: Call, ok: Option<bool>, ms: Option<u64>, out: &mut Outs) {
    out.push_back(Out::Event(RunEvent::ToolEnded {
        call_id: call.id,
        tool: call.tool,
        ok,
        duration_ms: ms,
        summary: summary_of(&call.input),
        parent: Some(parent.into()),
        files: Vec::new(),
    }));
}

#[cfg(test)]
mod tests {
    use super::super::super::driver::{Driver, Out, Outs};
    use super::super::Omp;
    use serde_json::{Value, json};

    const RECORDED: &str = include_str!("../../crew/engine/testdata/omp-chat.jsonl");

    /// The events `frames` leave in the chat's record, as the wire carries them.
    fn told(omp: &mut Omp, frames: &[Value]) -> Vec<Value> {
        let mut out = Outs::new();
        for frame in frames {
            omp.line(frame, &mut out);
        }
        out.into_iter()
            .filter_map(|o| match o {
                Out::Event(e) | Out::Detail(e, _) => Some(serde_json::to_value(e).unwrap()),
                _ => None,
            })
            .collect()
    }

    fn recorded() -> Vec<Value> {
        RECORDED
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| {
                matches!(
                    v["type"].as_str(),
                    Some("subagent_lifecycle" | "subagent_progress")
                )
            })
            .collect()
    }

    fn of<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
        events.iter().filter(|e| e["type"] == kind).collect()
    }

    // Regression: helpers showed a name and "Working", and an empty screen: every `subagent_progress` was dropped.
    #[test]
    fn a_recorded_helper_shows_its_assignment_call_words_and_result() {
        let events = told(&mut Omp::default(), &recorded());

        let child = of(&events, "child");
        assert_eq!(child.len(), 3, "started, described, done: {events:#?}");
        assert_eq!(child[0]["state"], "running");
        assert_eq!(child[1]["title"], "SUBWORK: read a.txt");
        assert_eq!(child[1]["brief"], "SUBWORK: read a.txt");
        assert_eq!(child[2]["state"], "done");
        assert_eq!(child[2]["title"], "SUBWORK: read a.txt");
        assert_eq!(child[2]["brief"], "SUBWORK: read a.txt");
        assert_eq!(child[2]["result"], "The file says alpha.");
        assert_eq!(child[2]["parent"], "toolu_main_0");

        let started = of(&events, "tool_started");
        let ended = of(&events, "tool_ended");
        assert_eq!((started.len(), ended.len()), (1, 1), "{events:#?}");
        assert_eq!(started[0]["call_id"], ended[0]["call_id"]);
        assert_eq!(started[0]["tool"], "bash");
        assert_eq!(started[0]["summary"], "cat a.txt");
        assert_eq!(started[0]["parent"], "Helper");
        assert_eq!(ended[0]["parent"], "Helper");
        assert_eq!(ended[0]["ok"], true);

        let said = of(&events, "message");
        assert_eq!(said.len(), 1, "{events:#?}");
        assert_eq!(said[0]["text"], "The file says alpha.");
        assert_eq!(said[0]["parent"], "Helper");
        assert_eq!(said[0]["last"], false);
    }

    #[test]
    fn a_repeated_progress_frame_adds_nothing() {
        let frames = recorded();
        let once = told(&mut Omp::default(), &frames);
        let twice: Vec<Value> = frames
            .iter()
            .flat_map(|f| {
                let n = if f["type"] == "subagent_progress" {
                    2
                } else {
                    1
                };
                std::iter::repeat_n(f.clone(), n)
            })
            .collect();
        assert_eq!(told(&mut Omp::default(), &twice), once);
    }

    fn life(id: &str, status: &str) -> Value {
        json!({"type": "subagent_lifecycle",
               "payload": {"id": id, "agent": "task", "parentToolCallId": "call_main", "status": status}})
    }

    fn progress(id: &str, requests: u64, now: Value) -> Value {
        let mut p = json!({"id": id, "requests": requests, "recentTools": [], "recentOutput": []});
        for (k, v) in now.as_object().unwrap() {
            p[k] = v.clone();
        }
        json!({"type": "subagent_progress",
               "payload": {"assignment": format!("\n  Work of {id}\nmore"), "progress": p}})
    }

    #[test]
    fn two_helpers_at_once_and_a_nested_one_stay_apart() {
        let running = |args: &str, start: u64| json!({"currentTool": "read", "currentToolArgs": args, "currentToolArgsKey": "path", "currentToolStartMs": start});
        let done = |args: &str, end: u64| json!({"tool": "read", "args": args, "argsKey": "path", "isError": false, "endMs": end});
        let events = told(
            &mut Omp::default(),
            &[
                life("A", "started"),
                life("B", "started"),
                progress("A", 1, running("a.txt", 10)),
                progress("B", 1, running("b.txt", 11)),
                life("A.Inner", "started"),
                progress("A.Inner", 1, running("c.txt", 12)),
                progress(
                    "B",
                    2,
                    json!({"recentTools": [done("b.txt", 40)], "recentOutput": ["second", "first"]}),
                ),
                progress("A", 1, running("a.txt", 10)),
                life("A.Inner", "completed"),
                life("A", "aborted"),
                life("B", "completed"),
            ],
        );
        let calls: Vec<(&str, &str, &str)> = of(&events, "tool_started")
            .iter()
            .map(|e| {
                (
                    e["parent"].as_str().unwrap(),
                    e["call_id"].as_str().unwrap(),
                    e["summary"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            calls,
            [
                ("A", "A:1", "a.txt"),
                ("B", "B:1", "b.txt"),
                ("A.Inner", "A.Inner:1", "c.txt")
            ]
        );
        // B's ended with its result; those still open when their helper ended close without one.
        let ends: Vec<(&str, &Value, &Value)> = of(&events, "tool_ended")
            .iter()
            .map(|e| (e["call_id"].as_str().unwrap(), &e["ok"], &e["duration_ms"]))
            .collect();
        assert_eq!(
            ends,
            [
                ("B:1", &json!(true), &json!(29)),
                ("A.Inner:1", &Value::Null, &Value::Null),
                ("A:1", &Value::Null, &Value::Null)
            ]
        );
        let said = of(&events, "message");
        assert_eq!(said.len(), 1, "{events:#?}");
        assert_eq!(
            (said[0]["parent"].as_str(), said[0]["text"].as_str()),
            (Some("B"), Some("first\nsecond"))
        );
        let last = |id: &str| {
            (*of(&events, "child")
                .iter()
                .rfind(|c| c["id"] == id)
                .unwrap())
            .clone()
        };
        assert_eq!(last("A.Inner")["parent"], "A");
        assert_eq!(last("A")["parent"], "call_main");
        assert_eq!(last("A")["title"], "Work of A");
        assert_eq!(last("B")["result"], "first\nsecond");
        assert_eq!(last("A")["result"], Value::Null);
    }

    #[test]
    fn a_long_assignment_is_bounded_and_a_late_description_is_the_title_to_the_end() {
        let long = "é".repeat(5000);
        let mut first = progress("A", 0, json!({}));
        first["payload"]["assignment"] = long.into();
        let events = told(
            &mut Omp::default(),
            &[
                life("A", "started"),
                first,
                progress("A", 0, json!({"description": "Read the files"})),
                life("A", "completed"),
                progress("A", 1, json!({"recentOutput": ["late"]})),
            ],
        );
        let child = of(&events, "child");
        assert_eq!(child[1]["brief"].as_str().unwrap().chars().count(), 4000);
        assert_eq!(child[1]["title"].as_str().unwrap().chars().count(), 121);
        assert_eq!(child[2]["title"], "Read the files");
        assert_eq!(child[3]["title"], "Read the files");
        assert_eq!(events.len(), 4, "an ended helper says nothing: {events:#?}");
    }
}
