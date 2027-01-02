//! claude as a long-lived process: `-p --input-format stream-json --output-format stream-json`, permission prompts
//! over the control protocol (`--permission-prompt-tool stdio`). Recorded frames: `testdata/claude-*.jsonl`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::adapter::{Adapter, Capabilities};
use super::aside::{Asked, Told};
use super::driver::{
    Answer, Ask, BYPASS, Driver, Ended, MANUAL, Message, ModelInfo, Options, Out, Outcome, Outs,
    Setting, Unsupported, delta, kept, message, notice, num, pictures, printed, summary_of, text,
    tool_ended, tool_started, write,
};
use super::menu;
use super::servers::{self, State};
use super::trust::{self, Source};
use crate::engine_events::usage_reset;
use crate::engine_events::{ChildKind, FileDelta, FileOp, ItemState, RunEvent, brief};

const MODES: [&str; 6] = [MANUAL, "acceptEdits", "plan", "auto", "dontAsk", BYPASS];

/// A helper claude started in the background: its call, and what it was given.
#[derive(Serialize, Deserialize)]
struct Helper {
    call: String,
    parent: Option<String>,
    input: Value,
}

struct Call {
    tool: String,
    input: Value,
    parent: Option<String>,
    at: Instant,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Claude {
    cwd: PathBuf,
    options: Options,
    /// Messages written and not yet `started`: the uuid claude names them by → the client id.
    waiting: HashMap<String, String>,
    /// Steers not yet read: a `result` that leaves one behind does not end the turn.
    steers: HashSet<String>,
    #[serde(skip)]
    calls: HashMap<String, Call>,
    /// The background tasks that run, by claude's id: a command's name, a helper's call.
    #[serde(default)]
    commands: HashMap<String, String>,
    #[serde(default)]
    helpers: HashMap<String, Helper>,
    /// The text of the message being streamed, its id, and why it stopped.
    body: String,
    body_id: String,
    stop_reason: String,
    #[serde(skip)]
    thinking: Option<(i64, String, Instant)>,
    /// A prober: how many answers are still to come.
    #[serde(skip)]
    asking: Option<u8>,
    messages: u64,
    requests: u64,
    /// Settings asked and not yet confirmed, by request id.
    setting: HashMap<String, (Setting, String)>,
    interrupted: bool,
    /// What claude wrote itself, with no model: a command's output, or why the turn failed. The `result` says which.
    #[serde(default)]
    own: String,
    /// The side question being answered: the request that asks it, and its id.
    #[serde(default)]
    aside: Option<(String, String)>,
}

pub(crate) struct ClaudeAdapter;

impl Adapter for ClaudeAdapter {
    fn loads(&self) -> &'static [Source] {
        &[
            Source::ClaudeSettings(".claude/settings.json"),
            Source::ClaudeSettings(".claude/settings.local.json"),
            Source::McpJson(".mcp.json"),
            // Their front matter carries hooks and allowed tools, which run without a terminal's question.
            Source::Tree(".claude/skills"),
            Source::Tree(".claude/commands"),
            Source::Tree(".claude/agents"),
        ]
    }

    fn trusts(&self, home: &Path, folders: &[PathBuf]) -> bool {
        trust::claude_trusts(home, folders)
    }

    fn agent(&self) -> &str {
        "claude"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            steer: true,
            approvals: true,
            questions: true,
            images: true,
            models: true,
            effort: true,
            modes: true,
            terminal: true,
            aside: true,
            helpers: Default::default(),
        }
    }

    fn mints_session(&self) -> bool {
        true
    }

    fn args(&self, session: &str, resume: bool) -> Option<Vec<String>> {
        Some(args(session, resume))
    }

    fn driver(&self, cwd: PathBuf, _resume: Option<String>) -> Box<dyn Driver> {
        Box::new(Claude::new(cwd))
    }

    fn probe_args(&self) -> Vec<String> {
        let mut a = args("", false);
        a.truncate(a.len() - 2);
        a.push("--no-session-persistence".into());
        a.extend(["--settings".into(), r#"{"disableAllHooks":true}"#.into()]);
        a
    }

    fn prober(&self, folder: PathBuf) -> Box<dyn Driver> {
        let mut asks = Claude::new(folder);
        asks.asking = Some(2);
        Box::new(asks)
    }
}

/// A UUID of the message: a journal played again names it as the first time did.
fn uuid_of(client_id: &str) -> String {
    let mut id = hex::encode(&Sha256::digest(client_id.as_bytes())[..16]).into_bytes();
    id[12] = b'4';
    id[16] = b'8';
    for at in [8, 13, 18, 23] {
        id.insert(at, b'-');
    }
    String::from_utf8(id).unwrap_or_default()
}

/// The arguments after the program. `resume`: the session exists.
fn args(session: &str, resume: bool) -> Vec<String> {
    [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
        "--permission-prompt-tool",
        "stdio",
        if resume { "--resume" } else { "--session-id" },
        session,
    ]
    .map(String::from)
    .to_vec()
}

impl Claude {
    pub(crate) fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            options: Options {
                modes: MODES.map(String::from).to_vec(),
                ..Options::default()
            },
            ..Self::default()
        }
    }

    fn control(&mut self, out: &mut Outs, request: Value) -> String {
        self.requests += 1;
        let id = format!("atlas-{}", self.requests);
        write(
            out,
            json!({"type": "control_request", "request_id": id, "request": request}),
        );
        id
    }

    fn user(&mut self, out: &mut Outs, m: &Message, priority: Option<&str>) -> String {
        let uuid = uuid_of(&m.client_id);
        let words = menu::spoken(&m.text, &self.options.commands);
        let mut content = vec![json!({"type": "text", "text": words})];
        content.extend(
            m.about
                .iter()
                .map(|about| json!({"type": "text", "text": about})),
        );
        content.extend(m.images.iter().map(|i| {
            json!({"type": "image", "source": {"type": "base64", "media_type": i.mime, "data": i.data}})
        }));
        let mut frame = json!({
            "type": "user", "session_id": "", "uuid": uuid, "parent_tool_use_id": null,
            "message": {"role": "user", "content": content},
        });
        if let Some(p) = priority {
            frame["priority"] = p.into();
        }
        self.waiting.insert(uuid.clone(), m.client_id.clone());
        write(out, frame);
        uuid
    }

    fn response(&mut self, v: &Value, out: &mut Outs) {
        let r = &v["response"];
        let id = text(&r["request_id"]);
        let ok = r["subtype"] == "success";
        let body = &r["response"];
        if let Some(left) = &mut self.asking {
            *left = left.saturating_sub(1);
        }
        if let Some((_, aside)) = self.aside.take_if(|(request, _)| request == id) {
            out.push_back(Out::Aside(aside, answered(ok, r)));
        } else if let Some(models) = body["models"].as_array() {
            self.options.models = models
                .iter()
                .map(|m| ModelInfo {
                    id: text(&m["value"]).into(),
                    label: text(&m["displayName"]).into(),
                    resolved: m["resolvedModel"].as_str().map(Into::into),
                    efforts: strings(&m["supportedEffortLevels"]),
                    roles: Vec::new(),
                })
                .collect();
            self.options.list(menu::of_claude(&body["commands"]));
            self.options.mode = body["current_permission_mode"].as_str().map(Into::into);
            let account = &body["account"];
            let none = |k: &str| account[k].as_str().is_none_or(|v| v == "none");
            if account.is_object() && none("tokenSource") && none("apiKeySource") {
                self.options.signed_in = Some(!account["email"].is_null());
            }
            out.push_back(Out::Options);
        } else if let Some(applied) = body["applied"].as_object() {
            // The settings of the person, the project and the organisation, already put together.
            let said = |k: &str| applied.get(k)?.as_str().map(String::from);
            (self.options.model, self.options.effort) = (said("model"), said("effort"));
        } else if body["mcpServers"].is_array() {
            self.servers(&body["mcpServers"], out);
        } else if let Some(max) = body["maxTokens"].as_u64() {
            out.push_back(Out::Event(RunEvent::Context {
                used: num(&body["totalTokens"]),
                max,
            }));
        } else if let Some((what, value)) = self.setting.remove(id) {
            if ok {
                match what {
                    Setting::Model => self.options.model = Some(value),
                    Setting::Effort => self.options.effort = Some(value),
                    Setting::Mode => self.options.mode = Some(value),
                }
                out.push_back(Out::Options);
            } else {
                notice(out, "option_failed", &[("why", text(&r["error"]))]);
            }
        }
    }

    fn servers(&mut self, list: &Value, out: &mut Outs) {
        let now = servers::of_claude(list, &self.options.servers);
        if !now.is_empty() && now != self.options.servers {
            self.options.servers = now;
            out.push_back(Out::Options);
        }
    }

    fn system(&mut self, v: &Value, out: &mut Outs) {
        match text(&v["subtype"]) {
            "init" => {
                out.push_back(Out::Session(text(&v["session_id"]).into()));
                self.servers(&v["mcp_servers"], out);
                if self.options.model.is_none() {
                    self.options.model = v["model"].as_str().map(Into::into);
                    out.push_back(Out::Options);
                }
            }
            "status" => {
                if v["status"] == "compacting" {
                    notice(out, "compaction", &[("state", "start")]);
                }
                let mode = v["permissionMode"].as_str();
                if mode.is_some() && mode != self.options.mode.as_deref() {
                    self.options.mode = mode.map(Into::into);
                    out.push_back(Out::Options);
                }
            }
            "compact_boundary" => notice(out, "compaction", &[]),
            "commands_changed" => {
                self.options.list(menu::of_claude(&v["commands"]));
                out.push_back(Out::Options);
            }
            "api_retry" => out.push_back(Out::Event(RunEvent::Retrying {
                why: if v["usage_limit"].is_object() {
                    "usage_limit".into()
                } else {
                    text(&v["error"]).into()
                },
                attempt: num(&v["attempt"]),
                max: num(&v["max_retries"]),
                delay_ms: num(&v["retry_delay_ms"]),
                resets_at: usage_reset(v),
            })),
            "task_started" if v["is_backgrounded"] == true => self.task_started(v, out),
            "task_notification" => self.task_ended(v, out),
            _ => {}
        }
    }

    fn task_started(&mut self, v: &Value, out: &mut Outs) {
        let (id, call) = (text(&v["task_id"]), text(&v["tool_use_id"]));
        // A helper is its call's row; it works until its task ends.
        if v["task_type"] == "local_agent"
            && let Some(c) = self.calls.get(call)
        {
            let helper = Helper {
                call: call.into(),
                parent: c.parent.clone(),
                input: c.input.clone(),
            };
            self.helpers.insert(id.into(), helper);
            return;
        }
        let name = text(&v["description"]);
        self.commands.insert(id.into(), name.into());
        background(out, id, name, v["tool_use_id"].as_str(), ItemState::Running);
    }

    fn task_ended(&mut self, v: &Value, out: &mut Outs) {
        let state = match text(&v["status"]) {
            "completed" => ItemState::Done,
            "stopped" => ItemState::Cancelled,
            _ => ItemState::Failed,
        };
        let id = text(&v["task_id"]);
        if let Some(h) = self.helpers.remove(id) {
            let mut event = subagent(&h.call, h.parent.as_deref(), &h.input, state);
            if let RunEvent::Child { result, .. } = &mut event {
                *result = v["summary"].as_str().map(Into::into);
            }
            out.push_back(Out::Event(event));
        } else if !self.calls.contains_key(text(&v["tool_use_id"]))
            || self.commands.contains_key(id)
        {
            let name = self.commands.remove(id);
            let name = name.unwrap_or_else(|| text(&v["summary"]).into());
            background(out, id, &name, None, state);
        }
    }

    fn stream(&mut self, v: &Value, out: &mut Outs) {
        // A sub-agent's words are not the agent's.
        if v["parent_tool_use_id"].is_string() {
            return;
        }
        let e = &v["event"];
        match text(&e["type"]) {
            "message_start" => {
                self.messages += 1;
                self.body_id = format!("m{}", self.messages);
                self.body.clear();
                self.stop_reason.clear();
            }
            "content_block_start" if e["content_block"]["type"] == "thinking" => {
                let index = e["index"].as_i64().unwrap_or_default();
                let id = format!("{}-{index}", self.body_id);
                out.push_back(Out::Event(RunEvent::Reasoning {
                    id: id.clone(),
                    done: false,
                    ms: None,
                }));
                self.thinking = Some((index, id, Instant::now()));
            }
            "content_block_delta" if e["delta"]["type"] == "text_delta" => {
                let piece = text(&e["delta"]["text"]);
                self.body.push_str(piece);
                out.push_back(Out::Delta {
                    id: self.body_id.clone(),
                    text: piece.into(),
                });
            }
            "content_block_stop" => {
                if self
                    .thinking
                    .as_ref()
                    .is_some_and(|(i, ..)| e["index"].as_i64() == Some(*i))
                    && let Some((_, id, at)) = self.thinking.take()
                {
                    out.push_back(Out::Event(RunEvent::Reasoning {
                        id,
                        done: true,
                        ms: Some(at.elapsed().as_millis() as u64),
                    }));
                }
            }
            "message_delta" => self.stop_reason = text(&e["delta"]["stop_reason"]).into(),
            "message_stop" if !self.body.is_empty() => {
                let last = matches!(self.stop_reason.as_str(), "end_turn" | "stop_sequence");
                message(
                    out,
                    self.body_id.clone(),
                    std::mem::take(&mut self.body),
                    last,
                );
            }
            _ => {}
        }
    }

    fn assistant(&mut self, v: &Value, out: &mut Outs) {
        let parent = v["parent_tool_use_id"].as_str();
        if v["message"]["model"] == "<synthetic>" && parent.is_none() {
            self.own = text(&v["message"]["content"][0]["text"]).into();
        }
        for block in v["message"]["content"].as_array().into_iter().flatten() {
            if block["type"] != "tool_use" {
                continue;
            }
            let (id, tool, input) = (text(&block["id"]), text(&block["name"]), &block["input"]);
            tool_started(out, id, tool, input, parent);
            if let Some(items) = crate::engine_events::from_call(tool, input, str::to_string) {
                out.push_back(Out::Event(RunEvent::Plan { items }));
            }
            if matches!(tool, "Task" | "Agent") {
                out.push_back(Out::Event(subagent(id, parent, input, ItemState::Running)));
            }
            self.calls.insert(
                id.into(),
                Call {
                    tool: tool.into(),
                    input: input.clone(),
                    parent: parent.map(Into::into),
                    at: Instant::now(),
                },
            );
        }
    }

    fn results(&mut self, v: &Value, out: &mut Outs) {
        for block in v["message"]["content"].as_array().into_iter().flatten() {
            if block["type"] != "tool_result" {
                continue;
            }
            let id = text(&block["tool_use_id"]);
            let Some(call) = self.calls.remove(id) else {
                continue;
            };
            let ok = block["is_error"] != true;
            let output = match &block["content"] {
                Value::String(s) => s.clone(),
                other => other
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            };
            let files = if ok {
                self.files(&call, &v["tool_use_result"])
            } else {
                Vec::new()
            };
            // One still at work in the background is not done because its call returned.
            let works = ok && self.helpers.values().any(|h| h.call == id);
            if matches!(call.tool.as_str(), "Task" | "Agent") && !works {
                let state = if ok {
                    ItemState::Done
                } else {
                    ItemState::Failed
                };
                out.push_back(Out::Event(subagent(
                    id,
                    call.parent.as_deref(),
                    &call.input,
                    state,
                )));
            }
            tool_ended(
                out,
                Ended {
                    call_id: id,
                    tool: &call.tool,
                    input: &call.input,
                    output: &output,
                    ok: Some(ok),
                    duration_ms: Some(call.at.elapsed().as_millis() as u64),
                    parent: call.parent.as_deref(),
                    files,
                    pictures: pictures(&block["content"]),
                },
            );
        }
    }

    fn files(&self, call: &Call, result: &Value) -> Vec<FileDelta> {
        let i = &call.input;
        let Some(path) = i["file_path"].as_str().or(i["notebook_path"].as_str()) else {
            return Vec::new();
        };
        let one = |op, added, removed| vec![delta(&self.cwd, path, op, added, removed)];
        match call.tool.as_str() {
            "Edit" => one(
                FileOp::Edited,
                i["new_string"].as_str(),
                i["old_string"].as_str(),
            ),
            "Write" if result["type"] == "create" => {
                one(FileOp::Added, i["content"].as_str(), None)
            }
            "Write" | "MultiEdit" | "NotebookEdit" => one(FileOp::Edited, None, None),
            _ => Vec::new(),
        }
    }

    fn permission(&mut self, v: &Value, out: &mut Outs) {
        let r = &v["request"];
        let id = text(&v["request_id"]);
        if r["subtype"] != "can_use_tool" {
            write(
                out,
                json!({"type": "control_response", "response":
                    {"subtype": "error", "request_id": id, "error": "not supported by this client"}}),
            );
            return;
        }
        let (tool, input) = (text(&r["tool_name"]), &r["input"]);
        let question = tool == "AskUserQuestion";
        let show = if question {
            let questions: Vec<Value> = input["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|q| {
                    json!({"id": q["question"], "question": q["question"], "header": q["header"],
                           "options": q["options"], "multi": q["multiSelect"]})
                })
                .collect();
            json!({ "questions": questions })
        } else {
            json!({
                "title": r["description"].as_str().map(Into::into).or_else(|| summary_of(input)),
                "input": input,
                "call_id": r["tool_use_id"],
                "takes_reason": true,
                "always": !rules(r).is_empty(),
                "rules": rules(r).iter().flat_map(|s| {
                    s["rules"].as_array().into_iter().flatten().map(|rule| {
                        let (tool, what) = (text(&rule["toolName"]), rule["ruleContent"].as_str());
                        what.map_or_else(|| tool.to_string(), |w| format!("{tool}({w})"))
                    })
                }).collect::<Vec<_>>(),
            })
        };
        out.push_back(Out::Ask(Box::new(Ask {
            id: id.into(),
            question,
            tool: tool.into(),
            show,
            raw: r.clone(),
        })));
    }

    fn result(&mut self, v: &Value, out: &mut Outs) {
        if !self.steers.is_empty() {
            return;
        }
        // The report of a background task is a turn of claude's own: it ends nothing of the person's.
        if v["origin"]["kind"] == "task-notification" {
            return;
        }
        let stopped = std::mem::take(&mut self.interrupted);
        for (id, call) in self.calls.drain() {
            if stopped && matches!(call.tool.as_str(), "Task" | "Agent") {
                let cancelled = ItemState::Cancelled;
                out.push_back(Out::Event(subagent(
                    &id,
                    call.parent.as_deref(),
                    &call.input,
                    cancelled,
                )));
            }
        }
        if stopped {
            for (_, h) in self.helpers.drain() {
                let cancelled = ItemState::Cancelled;
                let event = subagent(&h.call, h.parent.as_deref(), &h.input, cancelled);
                out.push_back(Out::Event(event));
            }
        }
        let own = std::mem::take(&mut self.own);
        if !stopped && v["is_error"] != true {
            printed(out, &own);
        }
        out.push_back(Out::Turn(if stopped {
            Outcome::Stopped
        } else if v["is_error"] == true {
            let why = v["result"]
                .as_str()
                .or_else(|| v["errors"][0].as_str())
                .unwrap_or_else(|| text(&v["subtype"]));
            Outcome::Failed(why.into())
        } else {
            Outcome::Done
        }));
        self.control(out, json!({"subtype": "get_context_usage"}));
    }
}

/// `rate_limit_info` of a `rate_limit_event`: said only when requests are refused (`rejected`, with no paid usage
/// covering it) and claude says when the window resets.
fn limit(info: &Value, out: &mut Outs) {
    let covered = text(&info["overageStatus"]).starts_with("allowed");
    if info["status"] != "rejected" || covered {
        return;
    }
    if let Some(resets_at) = info["resetsAt"].as_u64() {
        out.push_back(Out::Event(RunEvent::Retrying {
            why: "usage_limit".into(),
            attempt: 0,
            max: 0,
            delay_ms: 0,
            resets_at: Some(resets_at),
        }));
    }
}

/// The suggestions of a permission request that only add allow rules.
fn rules(request: &Value) -> Vec<Value> {
    request["permission_suggestions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["type"] == "addRules" && s["behavior"] == "allow")
        .cloned()
        .collect()
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(Into::into)
        .collect()
}

fn subagent(id: &str, parent: Option<&str>, input: &Value, state: ItemState) -> RunEvent {
    RunEvent::Child {
        id: id.into(),
        parent: parent.map(Into::into),
        kind: ChildKind::Subagent,
        name: input["subagent_type"].as_str().unwrap_or("agent").into(),
        title: input["description"].as_str().map(Into::into),
        brief: input["prompt"].as_str().and_then(brief),
        agent: Some("claude".into()),
        task: None,
        state,
        result: None,
    }
}

/// `call`: the one that started it, which its row stands for.
fn background(out: &mut Outs, id: &str, name: &str, call: Option<&str>, state: ItemState) {
    out.push_back(Out::Event(RunEvent::Child {
        id: id.into(),
        parent: call.map(Into::into),
        kind: ChildKind::Background,
        name: name.into(),
        title: None,
        brief: None,
        agent: None,
        task: None,
        state,
        result: None,
    }));
}

impl Driver for Claude {
    fn hello(&mut self, out: &mut Outs) {
        self.control(out, json!({"subtype": "initialize", "hooks": null}));
        let next = if self.asking.is_some() {
            "get_settings"
        } else {
            "mcp_status"
        };
        self.control(out, json!({"subtype": next}));
    }

    fn line(&mut self, v: &Value, out: &mut Outs) {
        match text(&v["type"]) {
            "control_response" => self.response(v, out),
            "control_request" => self.permission(v, out),
            "control_cancel_request" => {
                out.push_back(Out::AskGone(text(&v["request_id"]).into()));
            }
            "command_lifecycle" if v["state"] == "started" => {
                let uuid = text(&v["command_uuid"]);
                self.steers.remove(uuid);
                if let Some(id) = self.waiting.remove(uuid) {
                    out.push_back(Out::Read(id));
                }
            }
            "system" => self.system(v, out),
            "rate_limit_event" => limit(&v["rate_limit_info"], out),
            "stream_event" => self.stream(v, out),
            "assistant" => self.assistant(v, out),
            "user" => self.results(v, out),
            "result" => self.result(v, out),
            _ => {}
        }
    }

    fn prompt(&mut self, m: &Message, out: &mut Outs) {
        self.interrupted = false;
        self.user(out, m, None);
    }

    fn steer(&mut self, m: &Message, out: &mut Outs) -> Result<(), Unsupported> {
        let uuid = self.user(out, m, Some("next"));
        self.steers.insert(uuid);
        Ok(())
    }

    fn interrupt(&mut self, out: &mut Outs) {
        self.interrupted = true;
        // What claude has not read would run by itself after the interrupt. An older one only knows the withdrawal
        // of each message; a newer one also takes `cancel_queued`.
        for uuid in std::mem::take(&mut self.steers) {
            self.control(
                out,
                json!({"subtype": "cancel_async_message", "message_uuid": uuid}),
            );
        }
        self.control(out, json!({"subtype": "interrupt", "cancel_queued": true}));
    }

    fn aside(&mut self, asked: &Asked, out: &mut Outs) -> Result<(), Unsupported> {
        let mut request = json!({"subtype": "side_question", "question": asked.question});
        if !asked.before.is_empty() {
            request["history"] = asked
                .before
                .iter()
                .map(|(question, answer)| json!({"question": question, "response": answer}))
                .collect();
        }
        let id = self.control(out, request);
        self.aside = Some((id, asked.id.clone()));
        Ok(())
    }

    fn aside_stop(&mut self, out: &mut Outs) {
        if let Some((request, id)) = self.aside.take() {
            write(
                out,
                json!({"type": "control_cancel_request", "request_id": request}),
            );
            out.push_back(Out::Aside(id, Told::Stopped));
        }
    }

    fn answer(&mut self, ask: &Ask, answer: &Answer, out: &mut Outs) {
        let input = &ask.raw["input"];
        let allow = answer.allows(ask.question);
        let response = if allow {
            let mut updated = input.clone();
            if ask.question {
                updated["answers"] = answer
                    .answers
                    .iter()
                    .map(|(q, a)| (q.clone(), Value::String(joined(a))))
                    .collect::<serde_json::Map<_, _>>()
                    .into();
            }
            let mut r = json!({"behavior": "allow", "updatedInput": updated});
            if answer.always {
                // Never a change of mode or another folder: only the rules the card showed.
                r["updatedPermissions"] = rules(&ask.raw)
                    .into_iter()
                    .map(|mut s| {
                        if !answer.save {
                            s["destination"] = "session".into();
                        }
                        s
                    })
                    .collect();
            }
            r
        } else {
            let message = answer.why().map_or_else(
                || "The person said no.".to_string(),
                |why| format!("The person said no: {why}"),
            );
            json!({"behavior": "deny", "message": message})
        };
        write(
            out,
            json!({"type": "control_response", "response":
                {"subtype": "success", "request_id": ask.id, "response": response}}),
        );
    }

    fn set(&mut self, what: Setting, value: &str, out: &mut Outs) -> Result<(), Unsupported> {
        // claude refuses its own bypass unless it was started for it, and still asks in it: it stays in the mode that asks,
        // and hostd says yes (`Inner::ask`).
        let value = if value == BYPASS { MANUAL } else { value };
        let request = match what {
            Setting::Model => json!({"subtype": "set_model", "model": value}),
            Setting::Mode => json!({"subtype": "set_permission_mode", "mode": value}),
            Setting::Effort => {
                json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": value}})
            }
        };
        let id = self.control(out, request);
        self.setting.insert(id, (what, value.into()));
        Ok(())
    }

    fn look_again(&mut self, out: &mut Outs) {
        let starting = |s: &servers::Server| s.state == Some(State::Starting);
        if self.options.servers.iter().any(starting) {
            self.control(out, json!({"subtype": "mcp_status"}));
        }
    }

    kept!();

    fn options(&self) -> &Options {
        &self.options
    }

    fn told(&self) -> bool {
        self.asking == Some(0)
    }

    fn expect(&mut self, commands: Vec<menu::CommandInfo>) {
        self.options.commands = commands;
    }
}

/// What became of a side question. Words claude itself wrote (`synthetic`: no login, no connection) answer nothing.
fn answered(ok: bool, r: &Value) -> Told {
    let body = &r["response"];
    let said = body["response"].as_str().unwrap_or_default();
    if ok && !said.is_empty() && body["synthetic"] != true {
        return Told::Done(said.into());
    }
    let bare = said.strip_prefix('(').and_then(|s| s.strip_suffix(')'));
    let why = r["error"].as_str().or(bare).unwrap_or(said);
    Told::Failed(why.into())
}

/// An answer as claude reads it: the label, or several joined.
fn joined(a: &Value) -> String {
    match a {
        Value::Array(list) => list
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        other => other.as_str().unwrap_or_default().into(),
    }
}
