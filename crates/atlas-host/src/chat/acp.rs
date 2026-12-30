//! The Agent Client Protocol, version 1, spoken as its client over stdio (agentclientprotocol.com/protocol/v1): one
//! adapter for every agent that has it, built-in (`atlas_core::agents::acp_all`) or the person's own. What the chat
//! offers is what the agent declares; nothing is faked, and no permission is ever answered for the person. The agent's
//! requests to the client (files, terminals) are answered by hostd ([`super::acp_host`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use atlas_core::agents::AcpAgent;
use parking_lot::Mutex;
use serde_json::{Value, json};

use super::acp_frames::{changed, diffs, file, input_of, texts, tool_of, values};
use super::adapter::{Adapter, Capabilities};
use super::driver::{
    Answer, Ask, CommandInfo, Driver, Ended, Message, ModelInfo, Options, Out, Outcome, Outs,
    Setting, Unsupported, message, notice, num, text, tool_ended, tool_started, write,
};
use super::trust::Source;
use crate::engine_events::{PlanItem, RunEvent};

/// The protocol version Atlas speaks.
const VERSION: u64 = 1;
/// JSON-RPC: the agent wants the person signed in first.
const AUTH_REQUIRED: i64 = -32000;

pub(crate) struct AcpAdapter {
    def: AcpAgent,
    /// What the agent said it can, the last time one of this hostd's asked it.
    declared: Arc<Mutex<Capabilities>>,
}

/// What any ACP agent does before it is asked: permission requests are part of the protocol, the rest is declared.
fn undeclared() -> Capabilities {
    Capabilities {
        approvals: true,
        ..Capabilities::default()
    }
}

/// The adapter of `def`: the same one for the same definition, so what the agent declared is remembered.
pub(crate) fn of(def: AcpAgent) -> Arc<AcpAdapter> {
    static KNOWN: LazyLock<Mutex<HashMap<String, Arc<AcpAdapter>>>> = LazyLock::new(Mutex::default);
    let mut known = KNOWN.lock();
    if let Some(found) = known.get(&def.id).filter(|a| a.def == def) {
        return found.clone();
    }
    let id = def.id.clone();
    let adapter = Arc::new(AcpAdapter {
        def,
        declared: Arc::new(Mutex::new(undeclared())),
    });
    known.insert(id, adapter.clone());
    adapter
}

impl Adapter for AcpAdapter {
    fn agent(&self) -> &str {
        &self.def.id
    }

    fn command(&self) -> Option<&str> {
        Some(&self.def.command)
    }

    fn capabilities(&self) -> Capabilities {
        *self.declared.lock()
    }

    fn args(&self, _session: &str, _resume: bool) -> Option<Vec<String>> {
        Some(self.def.args.clone())
    }

    fn driver(&self, cwd: PathBuf, resume: Option<String>) -> Box<dyn Driver> {
        Box::new(Acp::new(
            cwd,
            resume,
            self.def.sign_in.clone(),
            self.declared.clone(),
        ))
    }

    fn probe_args(&self) -> Vec<String> {
        self.def.args.clone()
    }

    /// hostd holds its terminals and answers its requests: it cannot be left with a keeper. A new one loads or
    /// resumes the session, where the agent can.
    fn survives(&self) -> bool {
        false
    }

    /// Nobody says what each ACP agent reads from a folder, so everything a coding agent is known to load asks first.
    fn loads(&self) -> &'static [Source] {
        &[
            Source::McpJson(".mcp.json"),
            Source::ClaudeSettings(".claude/settings.json"),
            Source::ClaudeSettings(".claude/settings.local.json"),
            Source::File(".gemini/settings.json"),
            Source::Tree(".gemini/extensions"),
            Source::File(".qwen/settings.json"),
            Source::McpJson(".cursor/mcp.json"),
            Source::File(".cursor/hooks.json"),
            Source::McpJson(".vscode/mcp.json"),
            Source::Tree(".github/hooks"),
            Source::File("opencode.json"),
            Source::Tree(".opencode/plugin"),
            Source::File(".omp/settings.json"),
            Source::Tree(".omp/extensions"),
            Source::File(".codex/config.toml"),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sent {
    Initialize,
    New,
    Load,
    Prompt,
    Configure,
    SetMode,
}

/// A selector the agent offers (`configOptions`), by the category Atlas knows.
struct Config {
    what: Setting,
    id: String,
    values: Vec<(String, String)>,
}

struct Call {
    tool: String,
    title: String,
    input: Value,
    content: Vec<Value>,
    raw_output: Value,
    started: Instant,
    ended: bool,
}

struct Acp {
    cwd: PathBuf,
    sign_in: String,
    declared: Arc<Mutex<Capabilities>>,
    /// The session to go on with.
    resume: Option<String>,
    session: Option<String>,
    /// The session is ready for a prompt.
    ready: bool,
    /// `session/load` is replaying what the thread already has.
    loading: bool,
    can_load: bool,
    can_resume: bool,
    /// The agent's names for its ways to sign in.
    methods: Vec<String>,
    /// The agent cannot be used: why, for each message.
    broken: Option<String>,
    pending: Option<Message>,
    /// What the conversation was before, for an agent that could not resume it.
    carry: Option<String>,
    /// The client id of the turn the agent runs.
    prompting: Option<String>,
    read: bool,
    configs: Vec<Config>,
    /// What was chosen before the agent said what it offers.
    wanted: Vec<(Setting, String)>,
    /// The ids of the modes of an agent with no `configOptions`.
    modes: Vec<String>,
    options: Options,
    requests: u64,
    sent: HashMap<u64, (Sent, Option<(Setting, String)>)>,
    calls: HashMap<String, Call>,
    /// The message being streamed: the agent's id of it, ours and the text so far.
    said: Option<(String, String, String)>,
    thought: Option<(String, Instant)>,
    ids: u64,
}

impl Acp {
    fn new(
        cwd: PathBuf,
        resume: Option<String>,
        sign_in: String,
        declared: Arc<Mutex<Capabilities>>,
    ) -> Self {
        Self {
            cwd,
            sign_in,
            declared,
            resume,
            session: None,
            ready: false,
            loading: false,
            can_load: false,
            can_resume: false,
            methods: Vec::new(),
            broken: None,
            pending: None,
            carry: None,
            prompting: None,
            read: false,
            configs: Vec::new(),
            wanted: Vec::new(),
            modes: Vec::new(),
            options: Options::default(),
            requests: 0,
            sent: HashMap::new(),
            calls: HashMap::new(),
            said: None,
            thought: None,
            ids: 0,
        }
    }

    fn request(&mut self, out: &mut Outs, what: Sent, method: &str, params: Value) {
        self.requests += 1;
        self.sent.insert(self.requests, (what, None));
        write(
            out,
            json!({"jsonrpc": "2.0", "id": self.requests, "method": method, "params": params}),
        );
    }

    fn next_id(&mut self) -> String {
        self.ids += 1;
        format!("acp-{}", self.ids)
    }

    fn respond(out: &mut Outs, id: &Value, result: Value) {
        write(out, json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn fail(&mut self, why: String, out: &mut Outs) {
        self.pending = None;
        self.prompting = None;
        out.push_back(Out::Turn(Outcome::Failed(why)));
    }

    fn open_session(&mut self, out: &mut Outs) {
        let params = json!({"cwd": self.cwd, "mcpServers": []});
        let Some(id) = self.resume.clone() else {
            return self.request(out, Sent::New, "session/new", params);
        };
        let params = json!({"sessionId": id, "cwd": self.cwd, "mcpServers": []});
        if self.can_resume {
            self.session = Some(id);
            self.request(out, Sent::Load, "session/resume", params);
        } else if self.can_load {
            self.session = Some(id);
            self.loading = true;
            self.request(out, Sent::Load, "session/load", params);
        } else {
            self.forgot(out);
        }
    }

    /// The agent cannot take the session back: a new one, told what was said.
    fn forgot(&mut self, out: &mut Outs) {
        self.resume = None;
        self.session = None;
        self.loading = false;
        out.push_back(Out::NoResume);
        let params = json!({"cwd": self.cwd, "mcpServers": []});
        self.request(out, Sent::New, "session/new", params);
    }

    fn initialized(&mut self, r: &Value, out: &mut Outs) {
        let version = r["protocolVersion"].as_u64().unwrap_or(0);
        if version != VERSION {
            notice(out, "acp_version", &[("version", &version.to_string())]);
            let why = format!("it speaks ACP version {version}, Atlas speaks {VERSION}");
            self.broken = Some(why.clone());
            if self.pending.is_some() {
                self.fail(why, out);
            }
            return;
        }
        let can = &r["agentCapabilities"];
        self.can_load = can["loadSession"] == true;
        self.can_resume = can["sessionCapabilities"]["resume"].is_object();
        self.methods = r["authMethods"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| m["name"].as_str().or(m["id"].as_str()))
            .map(Into::into)
            .collect();
        self.declared.lock().images = can["promptCapabilities"]["image"] == true;
        self.open_session(out);
    }

    /// The selectors and modes of a session answer or an update.
    fn offers(&mut self, r: &Value, out: &mut Outs) {
        if let Some(list) = r["configOptions"].as_array() {
            self.configs.clear();
            self.options.models.clear();
            self.options.efforts.clear();
            for option in list.iter().filter(|o| o["type"] != "boolean") {
                let id = text(&option["id"]);
                let what = match (option["category"].as_str(), id) {
                    (Some("mode"), _) => Setting::Mode,
                    (Some("model"), _) => Setting::Model,
                    (Some("thought_level"), _) => Setting::Effort,
                    (None, "mode") => Setting::Mode,
                    (None, "model") => Setting::Model,
                    _ => continue,
                };
                let values = values(&option["options"]);
                let current = option["currentValue"].as_str().map(Into::into);
                let ids = values.iter().map(|(v, _)| v.clone());
                match what {
                    Setting::Mode => {
                        self.options.modes = ids.collect();
                        self.options.mode = current;
                    }
                    Setting::Effort => {
                        self.options.efforts = ids.collect();
                        self.options.effort = current;
                    }
                    Setting::Model => {
                        self.options.models = values
                            .iter()
                            .map(|(id, label)| ModelInfo {
                                id: id.clone(),
                                label: label.clone(),
                                ..ModelInfo::default()
                            })
                            .collect();
                        self.options.model = current;
                    }
                }
                self.configs.push(Config {
                    what,
                    id: id.into(),
                    values,
                });
            }
        }
        if let Some(modes) = r["modes"]["availableModes"].as_array()
            && !self.configs.iter().any(|c| c.what == Setting::Mode)
        {
            self.modes = modes
                .iter()
                .filter_map(|m| m["id"].as_str().map(Into::into))
                .collect();
            self.options.modes = self.modes.clone();
            self.options.mode = r["modes"]["currentModeId"].as_str().map(Into::into);
        }
        {
            let mut can = self.declared.lock();
            can.modes = !self.options.modes.is_empty();
            can.models = !self.options.models.is_empty();
            can.effort = !self.options.efforts.is_empty();
        }
        out.push_back(Out::Options);
    }

    /// Ask the agent for `value`. `Unsupported`: it does not offer it.
    fn choose(&mut self, what: Setting, value: &str, out: &mut Outs) -> Result<(), Unsupported> {
        let session = self.session.clone().ok_or(Unsupported)?;
        if let Some(config) = self.configs.iter().find(|c| c.what == what) {
            if !config.values.iter().any(|(v, _)| v == value) {
                return Err(Unsupported);
            }
            let params = json!({"sessionId": session, "configId": config.id, "value": value});
            self.request(out, Sent::Configure, "session/set_config_option", params);
        } else if what == Setting::Mode && self.modes.iter().any(|m| m == value) {
            let params = json!({"sessionId": session, "modeId": value});
            self.request(out, Sent::SetMode, "session/set_mode", params);
        } else {
            return Err(Unsupported);
        }
        if let Some(asked) = self.sent.get_mut(&self.requests) {
            asked.1 = Some((what, value.into()));
        }
        Ok(())
    }

    fn opened(&mut self, r: &Value, out: &mut Outs) {
        let Some(session) = r["sessionId"]
            .as_str()
            .map(String::from)
            .or_else(|| self.session.clone())
        else {
            self.broken = Some("it opened no session".into());
            if self.pending.is_some() {
                self.fail("it opened no session".into(), out);
            }
            return;
        };
        out.push_back(Out::Session(session.clone()));
        self.session = Some(session);
        self.ready = true;
        self.loading = false;
        self.options.signed_in = Some(true);
        self.offers(r, out);
        for (what, value) in std::mem::take(&mut self.wanted) {
            if self.choose(what, &value, out).is_err() {
                notice(
                    out,
                    "option_failed",
                    &[("why", &format!("the agent does not offer {value}"))],
                );
            }
        }
        if let Some(message) = self.pending.take() {
            self.send(&message, out);
        }
    }

    fn send(&mut self, m: &Message, out: &mut Outs) {
        if !m.images.is_empty() && !self.declared.lock().images {
            notice(out, "acp_no_pictures", &[]);
            return self.fail("the agent takes no pictures".into(), out);
        }
        let carried = match self.carry.take() {
            Some(carry) => format!("{carry}\n\n{}", m.text),
            None => m.text.clone(),
        };
        let mut prompt = vec![json!({"type": "text", "text": carried})];
        prompt.extend(
            m.images
                .iter()
                .map(|i| json!({"type": "image", "mimeType": i.mime, "data": i.data})),
        );
        self.prompting = Some(m.client_id.clone());
        self.read = false;
        let params = json!({"sessionId": self.session, "prompt": prompt});
        self.request(out, Sent::Prompt, "session/prompt", params);
    }

    /// The agent has the message: it is doing something with it.
    fn taken(&mut self, out: &mut Outs) {
        if !self.read
            && let Some(client) = &self.prompting
        {
            self.read = true;
            out.push_back(Out::Read(client.clone()));
        }
    }

    fn signed_out(&mut self, out: &mut Outs) {
        self.options.signed_in = Some(false);
        let methods = self.methods.join(", ");
        notice(
            out,
            "sign_in",
            &[("methods", &methods), ("how", &self.sign_in)],
        );
        out.push_back(Out::Options);
    }

    fn response(&mut self, v: &Value, out: &mut Outs) {
        let Some((what, chosen)) = v["id"].as_u64().and_then(|id| self.sent.remove(&id)) else {
            return;
        };
        let error = &v["error"];
        if error.is_object() {
            let why = text(&error["message"]).to_string();
            if error["code"].as_i64() == Some(AUTH_REQUIRED) {
                self.signed_out(out);
                if self.pending.is_some() || self.prompting.is_some() {
                    self.fail(why, out);
                } else {
                    self.broken = Some(why);
                }
                return;
            }
            match what {
                Sent::Load => self.forgot(out),
                Sent::Configure | Sent::SetMode => notice(out, "option_failed", &[("why", &why)]),
                Sent::Prompt => {
                    self.close(false, out);
                    self.fail(why, out);
                }
                Sent::Initialize | Sent::New => {
                    self.broken = Some(why.clone());
                    if self.pending.is_some() {
                        self.fail(why, out);
                    }
                }
            }
            return;
        }
        let r = &v["result"];
        match what {
            Sent::Initialize => self.initialized(r, out),
            Sent::New | Sent::Load => self.opened(r, out),
            Sent::Configure => self.offers(r, out),
            Sent::SetMode => {
                if let Some((_, value)) = chosen {
                    self.options.mode = Some(value);
                    out.push_back(Out::Options);
                }
            }
            Sent::Prompt => self.stopped(text(&r["stopReason"]), out),
        }
    }

    fn stopped(&mut self, reason: &str, out: &mut Outs) {
        self.taken(out);
        let cancelled = reason == "cancelled";
        self.close(!cancelled, out);
        self.prompting = None;
        match reason {
            "end_turn" | "cancelled" => {}
            _ => notice(out, "acp_stop", &[("reason", reason)]),
        }
        out.push_back(Out::Turn(if cancelled {
            Outcome::Stopped
        } else if reason == "refusal" {
            Outcome::Failed("the agent refused".into())
        } else {
            Outcome::Done
        }));
    }

    /// What the turn left open: the message being written, the thought, the calls with no end.
    fn close(&mut self, answered: bool, out: &mut Outs) {
        self.flush_thought(out);
        self.flush(answered, out);
        let open: Vec<String> = self
            .calls
            .iter()
            .filter(|(_, c)| !c.ended)
            .map(|(id, _)| id.clone())
            .collect();
        for id in open {
            self.end(&id, None, out);
        }
        self.calls.clear();
    }

    fn flush(&mut self, last: bool, out: &mut Outs) {
        if let Some((_, id, body)) = self.said.take() {
            message(out, id, body, last);
        }
    }

    fn flush_thought(&mut self, out: &mut Outs) {
        if let Some((id, at)) = self.thought.take() {
            out.push_back(Out::Event(RunEvent::Reasoning {
                id,
                done: true,
                ms: Some(at.elapsed().as_millis() as u64),
            }));
        }
    }

    fn chunk(&mut self, update: &Value, out: &mut Outs) {
        let Some(piece) = update["content"]["text"].as_str() else {
            return;
        };
        self.flush_thought(out);
        let theirs = text(&update["messageId"]);
        if self.said.as_ref().is_some_and(|(id, ..)| id != theirs) {
            self.flush(false, out);
        }
        if self.said.is_none() {
            let id = self.next_id();
            self.said = Some((theirs.into(), id, String::new()));
        }
        if let Some((_, id, body)) = &mut self.said {
            body.push_str(piece);
            out.push_back(Out::Delta {
                id: id.clone(),
                text: piece.into(),
            });
        }
    }

    /// A `tool_call`, a `tool_call_update` or the call a permission request names.
    fn call(&mut self, update: &Value, out: &mut Outs) {
        let id = text(&update["toolCallId"]).to_string();
        if id.is_empty() {
            return;
        }
        if !self.calls.contains_key(&id) {
            self.flush_thought(out);
            self.flush(false, out);
            let title = update["title"].as_str().unwrap_or_default().to_string();
            let tool = tool_of(text(&update["kind"]))
                .map(String::from)
                .or_else(|| update["name"].as_str().map(Into::into))
                .unwrap_or_else(|| "tool".into());
            let input = input_of(update, &title);
            tool_started(out, &id, &tool, &input, None);
            self.calls.insert(
                id.clone(),
                Call {
                    tool,
                    title,
                    input,
                    content: Vec::new(),
                    raw_output: Value::Null,
                    started: Instant::now(),
                    ended: false,
                },
            );
        }
        let Some(call) = self.calls.get_mut(&id) else {
            return;
        };
        if let Some(title) = update["title"].as_str() {
            call.title = title.into();
        }
        // What was not in the first report: the diff and the arguments often come later.
        if update["rawInput"].is_object() || update["content"].is_array() {
            let mut input = input_of(update, &call.title);
            if let (Value::Object(new), Value::Object(old)) = (&mut input, &call.input) {
                for (key, value) in old {
                    new.entry(key.clone()).or_insert(value.clone());
                }
            }
            call.input = input;
        }
        if let Some(content) = update["content"].as_array() {
            call.content.clone_from(content);
            if let Some(shell) = content.iter().find(|c| c["type"] == "terminal") {
                out.push_back(Out::Shell {
                    call_id: id.clone(),
                    terminal: text(&shell["terminalId"]).into(),
                });
            }
        }
        if !update["rawOutput"].is_null() {
            call.raw_output = update["rawOutput"].clone();
        }
        match text(&update["status"]) {
            "completed" => self.end(&id, Some(true), out),
            "failed" => self.end(&id, Some(false), out),
            _ => {}
        }
    }

    fn end(&mut self, id: &str, ok: Option<bool>, out: &mut Outs) {
        let cwd = self.cwd.clone();
        let Some(call) = self.calls.get_mut(id).filter(|c| !c.ended) else {
            return;
        };
        call.ended = true;
        let mut output = texts(&call.content);
        let mut files = Vec::new();
        for diff in diffs(&call.content) {
            let path = text(&diff["path"]);
            let old = diff["oldText"].as_str();
            let (removed, added) = changed(old.unwrap_or_default(), text(&diff["newText"]));
            if ok != Some(false) {
                files.push(file(&cwd, path, old.is_none(), &added, &removed));
            }
            let lines = removed
                .iter()
                .map(|l| format!("-{l}"))
                .chain(added.iter().map(|l| format!("+{l}")))
                .collect::<Vec<_>>()
                .join("\n");
            output = format!("{output}\n{path}\n{lines}")
                .trim_start()
                .to_string();
        }
        if output.is_empty() {
            output = match &call.raw_output {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
        }
        let terminals: Vec<&Value> = call
            .content
            .iter()
            .filter(|c| c["type"] == "terminal")
            .map(|c| &c["terminalId"])
            .collect();
        tool_ended(
            out,
            Ended {
                call_id: id,
                tool: &call.tool,
                input: &call.input,
                output: &output,
                ok,
                duration_ms: Some(call.started.elapsed().as_millis() as u64),
                parent: None,
                files,
                pictures: Vec::new(),
            },
        );
        if !terminals.is_empty()
            && let Some(Out::Pictured(_, detail, _)) = out.back_mut()
        {
            detail["terminals"] = json!(terminals);
        }
    }

    fn update(&mut self, u: &Value, out: &mut Outs) {
        match text(&u["sessionUpdate"]) {
            "available_commands_update" => {
                self.options.commands = u["availableCommands"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| {
                        Some(CommandInfo {
                            name: c["name"].as_str()?.into(),
                            description: c["description"].as_str().map(Into::into),
                        })
                    })
                    .collect();
                out.push_back(Out::Options);
            }
            "current_mode_update" => {
                self.options.mode = u["currentModeId"].as_str().map(Into::into);
                out.push_back(Out::Options);
            }
            "config_option_update" => self.offers(u, out),
            "usage_update" => {
                if num(&u["size"]) > 0 {
                    out.push_back(Out::Event(RunEvent::Context {
                        used: num(&u["used"]),
                        max: num(&u["size"]),
                    }));
                }
            }
            // The rest belongs to a turn: a replay or what comes after one is already in the thread.
            _ if self.loading || self.prompting.is_none() => {}
            "agent_message_chunk" => {
                self.taken(out);
                self.chunk(u, out);
            }
            "agent_thought_chunk" => {
                self.taken(out);
                self.flush(false, out);
                if self.thought.is_none() {
                    let id = self.next_id();
                    self.thought = Some((id.clone(), Instant::now()));
                    out.push_back(Out::Event(RunEvent::Reasoning {
                        id,
                        done: false,
                        ms: None,
                    }));
                }
            }
            "tool_call" | "tool_call_update" => {
                self.taken(out);
                self.call(u, out);
            }
            "plan" => {
                self.taken(out);
                let items = u["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|e| PlanItem {
                        text: text(&e["content"]).into(),
                        status: match text(&e["status"]) {
                            "completed" => "done",
                            "in_progress" => "active",
                            _ => "pending",
                        },
                    })
                    .collect();
                out.push_back(Out::Event(RunEvent::Plan { items }));
            }
            _ => {}
        }
    }

    fn permission(&mut self, v: &Value, out: &mut Outs) {
        let p = &v["params"];
        if self.prompting.is_none() {
            return Self::respond(out, &v["id"], json!({"outcome": {"outcome": "cancelled"}}));
        }
        self.taken(out);
        let shown = &p["toolCall"];
        self.call(shown, out);
        let id = text(&shown["toolCallId"]);
        let (tool, title, input) = self.calls.get(id).map_or_else(
            || ("tool".into(), String::new(), Value::Null),
            |c| (c.tool.clone(), c.title.clone(), c.input.clone()),
        );
        let options = p["options"].as_array().map_or(&[][..], Vec::as_slice);
        let has = |kind: &str| options.iter().any(|o| o["kind"] == kind);
        // Allow once and reject once are a yes and a no. Anything else is shown as the agent wrote it, so the person
        // never grants more than they read.
        let plain = has("allow_once") && has("reject_once");
        let show = if plain {
            json!({"title": title, "input": input, "call_id": id, "always": has("allow_always")})
        } else {
            let names: Vec<Value> = options
                .iter()
                .map(|o| json!({"label": o["name"]}))
                .collect();
            json!({"title": title, "input": input, "call_id": id,
                   "questions": [{"id": "permission", "question": title, "options": names}]})
        };
        out.push_back(Out::Ask(Box::new(Ask {
            id: v["id"].to_string(),
            question: !plain,
            tool,
            show,
            raw: v.clone(),
        })));
    }

    fn server_request(&mut self, v: &Value, out: &mut Outs) {
        match text(&v["method"]) {
            "session/request_permission" => self.permission(v, out),
            method @ ("fs/read_text_file"
            | "fs/write_text_file"
            | "terminal/create"
            | "terminal/output"
            | "terminal/wait_for_exit"
            | "terminal/kill"
            | "terminal/release") => {
                // A file is read at any time; nothing is written or run outside a turn.
                let acts = matches!(method, "fs/write_text_file" | "terminal/create");
                if acts && self.prompting.is_none() {
                    return Self::refuse(out, v, "no turn is running");
                }
                out.push_back(Out::Client(Box::new(v.clone())));
            }
            other => {
                Self::refuse(out, v, "not supported by this client");
                notice(out, "dialog_cancelled", &[("method", other)]);
            }
        }
    }

    fn refuse(out: &mut Outs, v: &Value, why: &str) {
        write(
            out,
            json!({"jsonrpc": "2.0", "id": v["id"], "error": {"code": -32601, "message": why}}),
        );
    }
}

impl Driver for Acp {
    fn hello(&mut self, out: &mut Outs) {
        self.request(
            out,
            Sent::Initialize,
            "initialize",
            json!({
                "protocolVersion": VERSION,
                "clientCapabilities": {
                    "fs": {"readTextFile": true, "writeTextFile": true},
                    "terminal": true,
                },
                "clientInfo": {"name": "atlas", "title": "Atlas", "version": env!("CARGO_PKG_VERSION")},
            }),
        );
    }

    fn line(&mut self, v: &Value, out: &mut Outs) {
        match v["method"].as_str() {
            Some(_) if v.get("id").is_some() => self.server_request(v, out),
            Some("session/update") => {
                let p = &v["params"];
                self.update(&p["update"], out);
            }
            Some(_) => {}
            None => self.response(v, out),
        }
    }

    fn prompt(&mut self, m: &Message, out: &mut Outs) {
        if let Some(why) = self.broken.clone() {
            return self.fail(why, out);
        }
        if self.ready {
            self.send(m, out);
        } else {
            self.pending = Some(m.clone());
        }
    }

    fn unwritten(&self) -> bool {
        self.pending.is_some()
    }

    fn carry(&mut self, words: String) {
        self.carry = Some(words);
    }

    fn interrupt(&mut self, out: &mut Outs) {
        if self.pending.take().is_some() {
            out.push_back(Out::Turn(Outcome::Stopped));
        } else if self.prompting.is_some() {
            write(
                out,
                json!({"jsonrpc": "2.0", "method": "session/cancel",
                       "params": {"sessionId": self.session}}),
            );
        }
    }

    fn answer(&mut self, ask: &Ask, answer: &Answer, out: &mut Outs) {
        let options = ask.raw["params"]["options"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        let of_kind = |kind: &str| options.iter().find(|o| o["kind"] == kind);
        let picked = if answer.cancel {
            None
        } else if ask.question {
            let label = &answer
                .answers
                .get("permission")
                .cloned()
                .unwrap_or_default();
            let label = label.as_array().map_or(label, |a| &a[0]);
            options.iter().find(|o| o["name"] == *label)
        } else if answer.allow == Some(true) {
            answer
                .always
                .then(|| of_kind("allow_always"))
                .flatten()
                .or_else(|| of_kind("allow_once"))
        } else {
            of_kind("reject_once")
        };
        let outcome = match picked {
            Some(o) => json!({"outcome": "selected", "optionId": o["optionId"]}),
            None => json!({"outcome": "cancelled"}),
        };
        Self::respond(out, &ask.raw["id"], json!({ "outcome": outcome }));
    }

    fn set(&mut self, what: Setting, value: &str, out: &mut Outs) -> Result<(), Unsupported> {
        if self.ready {
            self.choose(what, value, out)
        } else {
            self.wanted.push((what, value.into()));
            Ok(())
        }
    }

    fn options(&self) -> &Options {
        &self.options
    }

    // Never held by a keeper, so never rebuilt from a journal.
    fn snapshot(&self) -> Value {
        Value::Null
    }

    fn restore(&mut self, _state: Value) {}
}
