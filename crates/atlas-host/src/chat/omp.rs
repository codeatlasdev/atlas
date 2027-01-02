//! omp as a long-lived process: `--mode rpc-ui` (`omp://rpc.md`). Recorded frames: `testdata/omp-*.jsonl`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

mod helpers;
mod jobs;

use super::adapter::{Adapter, Capabilities, HelperWay};
use super::aside::{Asked, Told};
use super::driver::{
    Answer, Ask, BYPASS, Driver, EDITS, Ended, Held, MANUAL, Message, ModelInfo, Options, Out,
    Outcome, Outs, Setting, Unsupported, delta, diff_counts, kept, message, model_label, notice,
    num, pictures, printed, text, tool_ended, tool_started, write,
};
use super::menu;
use super::record::Tell;
use super::trust::Source;
use crate::engine_events::{FileDelta, FileOp, RunEvent, is_file};

/// The most bytes a chunked frame is reassembled to (omp's own limit).
const MAX_FRAME: usize = 64 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Omp {
    cwd: PathBuf,
    ready: bool,
    pending: Option<Message>,
    options: Options,
    #[serde(skip)]
    calls: HashMap<String, (String, Value, Instant)>,
    #[serde(skip)]
    thinking: Option<(String, Instant)>,
    #[serde(default)]
    helpers: helpers::Helpers,
    #[serde(default)]
    jobs: jobs::Jobs,
    /// The chunked frame being received: its id, the next index, the bytes so far.
    #[serde(skip)]
    chunk: Option<(String, u64, Vec<u8>)>,
    requests: u64,
    /// The client id of the turn's prompt, and of steers not yet acknowledged.
    prompt: Option<String>,
    steers: Vec<String>,
    #[serde(default)]
    held: Held,
    /// Words given to a helper and not answered: omp's request id to the client id.
    #[serde(default)]
    tells: HashMap<String, String>,
    /// Words given to a helper whose model has not had them, by helper and words ([`to_helper`]).
    #[serde(default)]
    unheard: Held,
    setting: HashMap<String, (Setting, String)>,
    /// The side question being answered: its id, and all of it while omp is not ready.
    #[serde(default)]
    aside: Option<String>,
    #[serde(default)]
    aside_waits: Option<Asked>,
    /// A prober: how many answers are still to come.
    #[serde(skip)]
    asking: Option<u8>,
    /// The rows of its picker, until the models came.
    #[serde(skip)]
    picker: Value,
}

pub(crate) struct OmpAdapter;

/// What [`Omp::unheard`] tells words to a helper by.
fn to_helper(helper: &str, words: &str) -> String {
    format!("{helper}\n{words}")
}

impl Adapter for OmpAdapter {
    fn loads(&self) -> &'static [Source] {
        &[
            Source::McpJson(".mcp.json"),
            Source::McpJson(".omp/mcp.json"),
            Source::McpJson(".omp/.mcp.json"),
            Source::McpJson("mcp.json"),
            Source::McpJson(".claude/mcp.json"),
            Source::McpJson(".claude/.mcp.json"),
            Source::File(".codex/config.toml"),
            Source::File("opencode.json"),
            Source::File("opencode.jsonc"),
            Source::Tree(".opencode"),
            Source::ClaudeSettings(".claude/settings.json"),
            Source::ClaudeSettings(".claude/settings.local.json"),
            Source::Tree(".claude/hooks"),
            Source::Tree(".claude/tools"),
            Source::Tree(".claude/extensions"),
            Source::Tree(".omp/commands"),
            Source::Tree(".omp/extensions"),
            Source::Tree(".omp/hooks"),
            Source::Tree(".omp/tools"),
            Source::Tree(".omp/plugins"),
            Source::Tree(".pi/extensions"),
            Source::File(".omp/config.yml"),
            Source::File(".omp/settings.json"),
            Source::File(".omp/lsp.json"),
            Source::File(".omp/lsp.yaml"),
            Source::File(".omp/lsp.yml"),
            Source::File(".omp/.lsp.json"),
            Source::File(".omp/.lsp.yaml"),
            Source::File(".omp/.lsp.yml"),
            Source::File("lsp.json"),
            Source::File("lsp.yaml"),
            Source::File("lsp.yml"),
            Source::File(".lsp.json"),
            Source::File(".lsp.yaml"),
            Source::File(".lsp.yml"),
        ]
    }

    fn agent(&self) -> &str {
        "omp"
    }

    fn servers_file(&self) -> Option<&'static str> {
        Some(".omp/agent/mcp.json")
    }

    fn starts_outside(&self) -> bool {
        true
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
            helpers: HelperWay::Direct,
        }
    }

    fn mints_session(&self) -> bool {
        true
    }

    fn args(&self, session: &str, resume: bool) -> Option<Vec<String>> {
        Some(args(session, resume))
    }

    fn driver(&self, cwd: PathBuf, _resume: Option<String>) -> Box<dyn Driver> {
        Box::new(Omp::new(cwd))
    }

    fn probe_args(&self) -> Vec<String> {
        ["--mode", "rpc-ui", "--no-session"]
            .map(String::from)
            .to_vec()
    }

    fn prober(&self, folder: PathBuf) -> Box<dyn Driver> {
        let mut asks = Omp::new(folder);
        asks.asking = Some(3);
        Box::new(asks)
    }

    fn settings_args(&self) -> Option<Vec<String>> {
        Some(
            ["config", "get", "tools.approvalMode", "--json"]
                .map(String::from)
                .to_vec(),
        )
    }

    fn read_settings(&self, printed: &Value, own: &mut Options) {
        own.mode = match text(&printed["value"]) {
            "yolo" => Some(BYPASS.into()),
            "write" => Some(EDITS.into()),
            "always-ask" | "always-ask-cached" => Some(MANUAL.into()),
            _ => None,
        };
    }

    /// Without one, omp asks what its own settings say: nothing, as it comes. In Bypass hostd says yes to what it asks.
    fn mode_args(&self, mode: Option<&str>) -> Vec<String> {
        let asks = match mode {
            Some(MANUAL) => "always-ask",
            Some(EDITS) => "write",
            _ => return Vec::new(),
        };
        vec!["--approval-mode".into(), asks.into()]
    }
}

fn words(list: &Value) -> Vec<String> {
    let all = list.as_array().into_iter().flatten();
    all.filter_map(Value::as_str).map(Into::into).collect()
}

/// The arguments after the program.
fn args(session: &str, resume: bool) -> Vec<String> {
    let flag = if resume { "--resume" } else { "--session-id" };
    ["--mode", "rpc-ui", flag, session]
        .map(String::from)
        .to_vec()
}

fn images(m: &Message) -> Vec<Value> {
    m.images
        .iter()
        .map(|i| json!({"type": "image", "mimeType": i.mime, "data": i.data}))
        .collect()
}

impl Omp {
    pub(crate) fn new(cwd: PathBuf) -> Self {
        let mut new = Self {
            cwd,
            ..Self::default()
        };
        new.options.modes = [MANUAL, EDITS, BYPASS].map(String::from).to_vec();
        new
    }

    /// omp's picker: its models in the order a person sees in the terminal, with the roles given to each.
    fn ranked(&mut self) {
        let Some(rows) = self.picker.as_array() else {
            return;
        };
        let at = |id: &str| {
            rows.iter()
                .position(|r| id == format!("{}/{}", text(&r["provider"]), text(&r["id"])))
        };
        for m in &mut self.options.models {
            let Some(row) = at(&m.id).map(|i| &rows[i]) else {
                continue;
            };
            m.roles = row["roles"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["auto"] != true)
                .filter_map(|r| r["label"].as_str().map(Into::into))
                .collect();
            m.efforts = words(&row["thinking"]);
        }
        self.options
            .models
            .sort_by_key(|m| at(&m.id).unwrap_or(usize::MAX));
    }

    fn command(&mut self, out: &mut Outs, mut frame: Value) -> String {
        self.requests += 1;
        let id = format!("atlas-{}", self.requests);
        frame["id"] = id.clone().into();
        write(out, frame);
        id
    }

    fn start(&mut self, out: &mut Outs) {
        self.ready = true;
        if self.asking.is_some() {
            self.command(out, json!({"type": "get_state"}));
            self.command(out, json!({"type": "get_model_picker", "limit": 500}));
            self.command(out, json!({"type": "get_available_models"}));
            return;
        }
        for frame in [
            json!({"type": "negotiate_protocol", "protocolVersion": 2}),
            json!({"type": "get_state"}),
            json!({"type": "get_available_models"}),
            json!({"type": "set_subagent_subscription", "level": "progress"}),
        ] {
            self.command(out, frame);
        }
        if let Some(asked) = self.aside_waits.take() {
            self.btw(&asked, out);
        }
        if let Some(m) = self.pending.take() {
            self.prompt(&m, out);
        }
    }

    fn btw(&mut self, asked: &Asked, out: &mut Outs) {
        self.command(
            out,
            json!({"type": "btw", "question": asked.words(), "inject": false}),
        );
    }

    fn aside_ends(&mut self, told: Told, out: &mut Outs) {
        if let Some(id) = self.aside.take() {
            out.push_back(Out::Aside(id, told));
        }
    }

    /// One runs at a time, and only this driver asks: a record that ends is of the one asked.
    fn btw_record(&mut self, record: &Value, out: &mut Outs) {
        let told = match text(&record["status"]) {
            "running" => return,
            "complete" => Told::Done(text(&record["answer"]).into()),
            "cancelled" => Told::Stopped,
            _ => Told::Failed(text(&record["error"]).into()),
        };
        self.aside_ends(told, out);
    }

    fn chunk(&mut self, v: &Value, out: &mut Outs) {
        let (id, index, count) = (text(&v["chunkId"]), num(&v["index"]), num(&v["count"]));
        let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(text(&v["data"])) else {
            self.chunk = None;
            return;
        };
        if index == 0 {
            self.chunk = Some((id.into(), 0, Vec::new()));
        }
        let Some((have, next, all)) = &mut self.chunk else {
            return;
        };
        if have != id || *next != index || all.len() + bytes.len() > MAX_FRAME {
            self.chunk = None;
            return;
        }
        all.extend_from_slice(&bytes);
        *next += 1;
        if *next == count
            && let Some((_, _, all)) = self.chunk.take()
            && let Ok(frame) = serde_json::from_slice::<Value>(&all)
            && frame["type"] != "rpc_chunk"
        {
            self.line(&frame, out);
        }
    }

    fn response(&mut self, v: &Value, out: &mut Outs) {
        let id = text(&v["id"]);
        let ok = v["success"] == true;
        let data = &v["data"];
        if let Some(left) = &mut self.asking {
            *left = left.saturating_sub(1);
        }
        match text(&v["command"]) {
            "prompt" => {
                if !ok {
                    out.push_back(Out::Turn(Outcome::Failed(text(&v["error"]).into())));
                } else if let Some(client) = self.prompt.take() {
                    out.push_back(Out::Read(client));
                    if data["agentInvoked"] == false {
                        out.push_back(Out::Turn(Outcome::Done));
                    }
                }
            }
            "steer" if !self.steers.is_empty() => {
                let client = self.steers.remove(0);
                // Yes only says that omp holds it: its model is given it at `message_start`.
                if !ok {
                    self.held.take(|id, _| id == client);
                    out.push_back(Out::Refused(client));
                }
            }
            // An omp from before it: the turn still ends.
            "abort_and_restore_queue" if !ok => {
                self.command(out, json!({"type": "abort"}));
            }
            "steer_subagent" => {
                if let Some(client) = self.tells.remove(id) {
                    // Yes only says that the helper holds them.
                    if ok {
                        out.push_back(Out::Holds(client));
                    } else {
                        self.unheard.take(|id, _| id == client);
                        out.push_back(Out::Refused(client));
                        self.listen(out);
                    }
                }
            }
            "btw" if !ok => self.aside_ends(Told::Failed(text(&v["error"]).into()), out),
            "get_state" if ok => self.state(data, out),
            "get_model_picker" if ok => {
                self.picker = data["rows"].clone();
                self.ranked();
            }
            "get_available_models" if ok => {
                self.options.models = data["models"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|m| {
                        let id = format!("{}/{}", text(&m["provider"]), text(&m["id"]));
                        let label = model_label(&id, m["name"].as_str().unwrap_or(&id));
                        ModelInfo {
                            resolved: None,
                            id,
                            label,
                            efforts: words(&m["thinking"]["efforts"]),
                            roles: Vec::new(),
                        }
                    })
                    .collect();
                self.ranked();
                out.push_back(Out::Options);
            }
            "set_model" | "set_thinking_level" => {
                let asked = self.setting.remove(id);
                if !ok {
                    notice(out, "option_failed", &[("why", text(&v["error"]))]);
                } else if let Some((what, value)) = asked {
                    match what {
                        Setting::Model => self.options.model = Some(value),
                        _ => self.options.effort = Some(value),
                    }
                    out.push_back(Out::Options);
                    self.command(out, json!({"type": "get_state"}));
                }
            }
            _ => {}
        }
    }

    /// A helper's own events come only while it holds words of the person's: they are many.
    fn helper_event(&mut self, p: &Value, out: &mut Outs) {
        let (event, message) = (&p["event"], &p["event"]["message"]);
        if event["type"] != "message_start" || message["role"] != "user" {
            return;
        }
        let said = to_helper(text(&p["id"]), text(&message["content"][0]["text"]));
        if let Some(client) = self.unheard.take(|_, words| words == said) {
            out.push_back(Out::Read(client));
            self.listen(out);
        }
    }

    /// Back to the summaries once no helper holds anything.
    fn listen(&mut self, out: &mut Outs) {
        if self.unheard.is_empty() {
            self.subscribe(out, "progress");
        }
    }

    fn subscribe(&mut self, out: &mut Outs, level: &str) {
        self.command(
            out,
            json!({"type": "set_subagent_subscription", "level": level}),
        );
    }

    fn state(&mut self, data: &Value, out: &mut Outs) {
        out.push_back(Out::Session(text(&data["sessionId"]).into()));
        let model = &data["model"];
        if model.is_object() {
            self.options.model = Some(format!(
                "{}/{}",
                text(&model["provider"]),
                text(&model["id"])
            ));
        }
        self.options.effort = data["thinkingLevel"].as_str().map(Into::into);
        if data["thinkingLevels"].is_array() {
            self.options.efforts = words(&data["thinkingLevels"]);
        }
        out.push_back(Out::Options);
        let usage = &data["contextUsage"];
        if let Some(max) = usage["contextWindow"].as_u64() {
            out.push_back(Out::Event(RunEvent::Context {
                used: num(&usage["tokens"]),
                max,
            }));
        }
    }

    fn update(&mut self, v: &Value, out: &mut Outs) {
        let e = &v["assistantMessageEvent"];
        let id = text(&v["messageId"]);
        match text(&e["type"]) {
            "text_delta" => out.push_back(Out::Delta {
                id: id.into(),
                text: text(&e["delta"]).into(),
            }),
            "thinking_start" => {
                let id = format!("{id}-{}", num(&e["contentIndex"]));
                out.push_back(Out::Event(RunEvent::Reasoning {
                    id: id.clone(),
                    done: false,
                    ms: None,
                }));
                self.thinking = Some((id, Instant::now()));
            }
            "thinking_end" => {
                if let Some((id, at)) = self.thinking.take() {
                    out.push_back(Out::Event(RunEvent::Reasoning {
                        id,
                        done: true,
                        ms: Some(at.elapsed().as_millis() as u64),
                    }));
                }
            }
            _ => {}
        }
    }

    /// A message held for the turn is given to the model. An omp that does not mark it still says its words.
    fn message_start(&mut self, m: &Value, out: &mut Outs) {
        if m["role"] == "custom" {
            return self.jobs.custom(m, out);
        }
        if m["role"] != "user" {
            return;
        }
        let marked = m["steering"] == true && m["attribution"] == "user";
        let said = text(&m["content"][0]["text"]);
        let read = self.held.take(|_, words| marked || words == said);
        out.extend(read.map(Out::Read));
    }

    fn message_end(v: &Value, out: &mut Outs) {
        let m = &v["message"];
        if m["role"] != "assistant" {
            return;
        }
        let body: String = m["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        if !body.is_empty() {
            let last = m["stopReason"] == "stop";
            message(out, text(&v["messageId"]).into(), body, last);
        }
    }

    fn tool_end(&mut self, v: &Value, out: &mut Outs) {
        let id = text(&v["toolCallId"]);
        let (tool, input, at) = self.calls.remove(id).map_or_else(
            || (text(&v["toolName"]).to_string(), Value::Null, None),
            |(t, i, at)| (t, i, Some(at)),
        );
        let result = &v["result"];
        let ok = v["isError"] != true && result["isError"] != true;
        let output: Vec<&str> = result["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|b| b["text"].as_str())
            .collect();
        let details = &result["details"];
        if tool == "todo" && details["phases"].is_array() {
            out.push_back(Out::Event(RunEvent::Plan {
                items: crate::engine_events::from_omp(&details["phases"], str::to_string),
            }));
        }
        self.jobs.call((id, &tool), &input, details, ok, out);
        let files = if ok {
            self.files(&tool, &input, details)
        } else {
            Vec::new()
        };
        tool_ended(
            out,
            Ended {
                call_id: id,
                tool: &tool,
                input: &input,
                output: &output.join("\n"),
                ok: Some(ok),
                duration_ms: at.map(|a| a.elapsed().as_millis() as u64),
                parent: None,
                files,
                pictures: pictures(&result["content"]),
            },
        );
    }

    fn files(&self, tool: &str, input: &Value, details: &Value) -> Vec<FileDelta> {
        let Some(path) = details["path"].as_str().or(input["path"].as_str()) else {
            return Vec::new();
        };
        if !is_file(path) {
            return Vec::new();
        }
        match tool {
            "write" => vec![delta(
                &self.cwd,
                path,
                FileOp::Edited,
                input["content"].as_str(),
                None,
            )],
            "edit" => {
                let mut d = delta(&self.cwd, path, FileOp::Edited, None, None);
                if let Some(diff) = details["diff"].as_str() {
                    let (added, removed) = diff_counts(diff);
                    (d.added, d.removed) = (Some(added), Some(removed));
                }
                vec![d]
            }
            _ => Vec::new(),
        }
    }

    fn dialog(&mut self, v: &Value, out: &mut Outs) {
        let method = text(&v["method"]);
        let (question, show) = match method {
            "select" if v["approval"] == true => (
                false,
                // A plan approval: the title previews the plan, the file holds the rest.
                json!({"title": v["title"], "call_id": v["toolCallId"],
                       "plan": v["planFilePath"].as_str().map(|_| text(&v["title"])),
                       "plan_file": v["planFilePath"]}),
            ),
            "select" => (
                true,
                one_question(v, labels(&v["options"], &v["optionDetails"])),
            ),
            "confirm" => (
                true,
                one_question(v, json!([{"label": "yes"}, {"label": "no"}])),
            ),
            "input" | "editor" => (true, one_question(v, json!([]))),
            "ask" => (true, json!({"questions": v["questions"]})),
            "form" => (true, json!({"html": v["html"]})),
            "cancel" => {
                out.push_back(Out::AskGone(text(&v["targetId"]).into()));
                return;
            }
            "notify" | "setStatus" | "setWidget" | "setTitle" | "set_editor_text" | "open_url" => {
                return;
            }
            other => {
                write(
                    out,
                    json!({"type": "extension_ui_response", "id": v["id"], "cancelled": true}),
                );
                notice(out, "dialog_cancelled", &[("method", other)]);
                return;
            }
        };
        let tool = v["toolCallId"]
            .as_str()
            .and_then(|c| self.calls.get(c))
            .map_or_else(|| "ask".to_string(), |(t, ..)| t.clone());
        out.push_back(Out::Ask(Box::new(Ask {
            id: text(&v["id"]).into(),
            question,
            tool,
            show,
            raw: v.clone(),
        })));
    }
}

fn labels(options: &Value, details: &Value) -> Value {
    options
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, o)| json!({"label": o, "description": details[i]["description"]}))
        .collect()
}

/// A one-field dialog as a card with one question, `value`.
fn one_question(v: &Value, options: Value) -> Value {
    let question = v["message"].as_str().unwrap_or_else(|| text(&v["title"]));
    json!({"questions": [{"id": "value", "header": v["title"], "question": question,
                          "options": options, "prefill": v["prefill"], "secret": v["secret"]}]})
}

/// The answer to the dialog `raw`.
fn reply(raw: &Value, answer: &Answer) -> Value {
    let mut r = json!({"type": "extension_ui_response", "id": raw["id"]});
    let value = || match answer.answers.get("value") {
        Some(Value::Array(l)) => l.first().cloned().unwrap_or_default(),
        other => other.cloned().unwrap_or_default(),
    };
    match text(&raw["method"]) {
        _ if answer.cancel => r["cancelled"] = true.into(),
        "select" if raw["approval"] == true => {
            let options = raw["options"].as_array().map_or(&[][..], Vec::as_slice);
            let pick = match (answer.allow, answer.always && options.len() > 2) {
                (Some(true), true) => options.get(1),
                (Some(true), false) => options.first(),
                _ => options.last(),
            };
            r["value"] = pick.cloned().unwrap_or_default();
        }
        "confirm" => r["confirmed"] = (value() == "yes").into(),
        "ask" => r["answers"] = ask_answers(raw, &answer.answers),
        "form" => r["data"] = form_data(text(&raw["html"]), &answer.answers),
        _ => r["value"] = value(),
    }
    r
}

/// A form's fields by name. The app answers each with a list; a field of one value takes it alone (omp refuses the
/// list), a checkbox and a `<select multiple>` keep theirs.
fn form_data(html: &str, answers: &Map<String, Value>) -> Value {
    let many = |name: &str| {
        let named = format!("name=\"{name}\"");
        html.split('<')
            .filter_map(|tag| tag.split('>').next())
            .filter(|tag| tag.contains(&named))
            .any(|tag| {
                tag.contains("type=\"checkbox\"")
                    || (tag.starts_with("select") && tag.contains(" multiple"))
            })
    };
    answers
        .iter()
        .map(|(name, v)| {
            let one = match v {
                Value::Array(l) if l.len() == 1 && !many(name) => l[0].clone(),
                other => other.clone(),
            };
            (name.clone(), one)
        })
        .collect::<Map<_, _>>()
        .into()
}

/// `ask`: one entry per question, in order; a text that is no option is the free text.
fn ask_answers(raw: &Value, answers: &Map<String, Value>) -> Value {
    raw["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| {
            let id = text(&q["id"]);
            let given: Vec<Value> = match answers.get(id) {
                Some(Value::Array(l)) => l.clone(),
                Some(v) => vec![v.clone()],
                None => Vec::new(),
            };
            let (picked, typed): (Vec<Value>, Vec<Value>) = given.into_iter().partition(|g| {
                q["options"]
                    .as_array()
                    .is_some_and(|o| o.iter().any(|o| o["label"] == *g))
            });
            let mut entry = json!({"id": id, "selectedOptions": picked});
            if let Some(t) = typed.first() {
                entry["customInput"] = t.clone();
            }
            entry
        })
        .collect()
}

impl Driver for Omp {
    fn line(&mut self, v: &Value, out: &mut Outs) {
        match text(&v["type"]) {
            "ready" => self.start(out),
            "rpc_chunk" => self.chunk(v, out),
            "response" => self.response(v, out),
            "message_update" => self.update(v, out),
            "message_start" => self.message_start(&v["message"], out),
            "message_end" => Self::message_end(v, out),
            "tool_execution_start" => {
                let (id, tool, input) = (text(&v["toolCallId"]), text(&v["toolName"]), &v["args"]);
                self.calls
                    .insert(id.into(), (tool.into(), input.clone(), Instant::now()));
                tool_started(out, id, tool, input, None);
            }
            "tool_execution_update" => {
                let printed = v["partialResult"]["content"][0]["text"].as_str();
                if let Some(printed) = printed.filter(|t| !t.trim().is_empty()) {
                    out.push_back(Out::Peek {
                        call_id: text(&v["toolCallId"]).into(),
                        text: printed.into(),
                    });
                }
            }
            "tool_execution_end" => self.tool_end(v, out),
            "btw_delta" => {
                if let Some(id) = &self.aside {
                    let more = Told::More(text(&v["delta"]).into());
                    out.push_back(Out::Aside(id.clone(), more));
                }
            }
            "btw_record" => self.btw_record(&v["record"], out),
            "available_commands_update" => {
                self.options.list(menu::of_omp(&v["commands"]));
                out.push_back(Out::Options);
            }
            "extension_ui_request" => self.dialog(v, out),
            "subagent_lifecycle" => {
                let p = &v["payload"];
                self.helpers.lifecycle(p, out);
                if p["status"] != "started" {
                    let gone = to_helper(text(&p["id"]), "");
                    while let Some(client) = self.unheard.take(|_, w| w.starts_with(&gone)) {
                        out.push_back(Out::Unheard(client));
                        self.listen(out);
                    }
                }
            }
            "subagent_event" => self.helper_event(&v["payload"], out),
            "subagent_progress" => self.helpers.progress(&v["payload"], out),
            "prompt_result" => {
                out.push_back(Out::Turn(match text(&v["status"]) {
                    "completed" => Outcome::Done,
                    "aborted" => Outcome::Stopped,
                    _ => Outcome::Failed(text(&v["error"]["message"]).into()),
                }));
                self.command(out, json!({"type": "get_state"}));
            }
            "command_output" => printed(out, text(&v["text"])),
            "auto_compaction_start" | "manual_compaction_start" => {
                notice(out, "compaction", &[("state", "start")]);
            }
            "auto_compaction_end" | "manual_compaction_end" => notice(out, "compaction", &[]),
            "session_settled" => self.jobs.settled(out),
            "irc_message" => jobs::heard(&v["message"], out),
            "auto_retry_start" => out.push_back(Out::Event(RunEvent::Retrying {
                why: text(&v["errorMessage"]).into(),
                attempt: num(&v["attempt"]),
                max: num(&v["maxAttempts"]),
                delay_ms: num(&v["delayMs"]),
                resets_at: None,
            })),
            "retry_fallback_applied" => {
                notice(out, "retry_fallback", &[("to", text(&v["to"]))]);
            }
            "notice" if v["level"] == "error" => {
                notice(out, "engine_notice", &[("message", text(&v["message"]))]);
            }
            _ => {}
        }
    }

    fn unwritten(&self) -> bool {
        self.pending.is_some()
    }

    fn prompt(&mut self, m: &Message, out: &mut Outs) {
        if !self.ready {
            self.pending = Some(m.clone());
            return;
        }
        self.prompt = Some(m.client_id.clone());
        let words = m.with_about(&menu::spoken(&m.text, &self.options.commands));
        self.command(
            out,
            json!({"type": "prompt", "message": words, "images": images(m)}),
        );
    }

    fn steer(&mut self, m: &Message, out: &mut Outs) -> Result<(), Unsupported> {
        self.steers.push(m.client_id.clone());
        let words = m.with_about(&menu::spoken(&m.text, &self.options.commands));
        self.held.add(&m.client_id, words.clone());
        self.command(
            out,
            json!({"type": "steer", "message": words, "images": images(m)}),
        );
        Ok(())
    }

    fn tell(&mut self, tell: &Tell, out: &mut Outs) -> Result<(), Unsupported> {
        // Asked for first: it is the only frame that says the helper's model got them.
        self.subscribe(out, "events");
        self.unheard
            .add(&tell.client_id, to_helper(&tell.helper, &tell.text));
        let id = self.command(
            out,
            json!({"type": "steer_subagent", "subagentId": tell.helper, "message": tell.text}),
        );
        self.tells.insert(id, tell.client_id.clone());
        Ok(())
    }

    fn interrupt(&mut self, out: &mut Outs) {
        if self.pending.take().is_some() {
            out.push_back(Out::Turn(Outcome::Stopped));
            return;
        }
        // A plain abort leaves omp what it holds of the person's, and it starts a turn with it at once. Taken back, it
        // waits in the queue.
        let held = !self.held.is_empty();
        let kind = if held {
            "abort_and_restore_queue"
        } else {
            "abort"
        };
        self.command(out, json!({ "type": kind }));
    }

    fn aside(&mut self, asked: &Asked, out: &mut Outs) -> Result<(), Unsupported> {
        self.aside = Some(asked.id.clone());
        if self.ready {
            self.btw(asked, out);
        } else {
            self.aside_waits = Some(asked.clone());
        }
        Ok(())
    }

    fn aside_stop(&mut self, out: &mut Outs) {
        if self.aside_waits.take().is_some() {
            self.aside_ends(Told::Stopped, out);
        } else if self.aside.is_some() {
            self.command(out, json!({"type": "btw_cancel"}));
        }
    }

    fn answer(&mut self, ask: &Ask, answer: &Answer, out: &mut Outs) {
        write(out, reply(&ask.raw, answer));
    }

    fn set(&mut self, what: Setting, value: &str, out: &mut Outs) -> Result<(), Unsupported> {
        let frame = match what {
            Setting::Model => {
                let (provider, model) = value.split_once('/').ok_or(Unsupported)?;
                json!({"type": "set_model", "provider": provider, "modelId": model})
            }
            Setting::Effort => json!({"type": "set_thinking_level", "level": value}),
            // Taken at its start ([`OmpAdapter::mode_args`]); in Bypass hostd answers what it asks (`Inner::ask`).
            Setting::Mode => return Ok(()),
        };
        let id = self.command(out, frame);
        self.setting.insert(id, (what, value.into()));
        Ok(())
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
