//! `codex app-server`: thread, turn, item, steer, interrupt and approvals, as openai/codex's published JSON schema says
//! (`app-server-protocol/schema/json`). Written from the schema: no recorded frames of a real codex.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

mod side;

use side::Side;

use super::adapter::{Adapter, Capabilities};
use super::aside::{Asked, Told};
use super::driver::{
    Answer, Ask, BYPASS, Driver, Ended, Held, MANUAL, Message, ModelInfo, Options, Out, Outcome,
    Outs, Setting, Unsupported, delta, diff_counts, kept, message, notice, num, pictures, text,
    tool_ended, tool_started, write,
};
use super::menu;
use super::servers;
use super::trust::{self, Source};
use crate::engine_events::PlanItem;
use crate::engine_events::codex_reset;
use crate::engine_events::{ChildKind, FileDelta, FileOp, ItemState, RunEvent, brief};

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Codex {
    cwd: PathBuf,
    /// The thread to resume, else one is started.
    resume: Option<String>,
    thread: Option<String>,
    turn: Option<String>,
    pending: Option<Message>,
    stop_wanted: bool,
    options: Options,
    /// The windows of the plan as codex last said them (`rateLimits`).
    limits: Value,
    /// The approval policy and the sandbox the thread began with (the person's `config.toml`).
    #[serde(default)]
    usual: (Value, Value),
    /// The mode the person chose here; `None`: the thread keeps what it began with.
    #[serde(default)]
    bypass: Option<bool>,
    requests: u64,
    /// What each open request of ours was: its method and the client id of its message.
    sent: HashMap<u64, (String, Option<String>)>,
    #[serde(default)]
    given: Held,
    #[serde(skip)]
    calls: HashMap<String, (String, Value, Instant)>,
    #[serde(skip)]
    thinking: HashMap<String, Instant>,
    /// A message with no phase: the last one of the turn is its answer.
    held: Option<(String, String)>,
    /// Where each skill is, by name: a message that names one says so.
    #[serde(default)]
    skills: HashMap<String, String>,
    /// A turn was given to the thread: there is something to fork.
    #[serde(default)]
    talked: bool,
    #[serde(default)]
    side: Side,
    /// The helpers codex said it has, by their thread: what of theirs is shown under them.
    #[serde(default)]
    helpers: HashMap<String, Helper>,
    /// The commands with a terminal of their own that have not ended, by item: what they run. One can outlive its turn.
    #[serde(default)]
    terminals: BTreeMap<String, String>,
    /// A prober: no thread is started, which would start the person's MCP servers.
    #[serde(skip)]
    asking: bool,
}

#[derive(Serialize, Deserialize)]
struct Helper {
    name: String,
    brief: Option<String>,
    state: ItemState,
}

pub(crate) struct CodexAdapter;

impl Adapter for CodexAdapter {
    fn loads(&self) -> &'static [Source] {
        &[
            Source::File(".codex/config.toml"),
            Source::File(".codex/hooks.json"),
            Source::Tree(".codex/rules"),
            // Each role is a layer of settings of its own.
            Source::Tree(".codex/agents"),
        ]
    }

    fn trusts(&self, home: &Path, folders: &[PathBuf]) -> bool {
        trust::codex_trusts(home, folders)
    }

    fn agent(&self) -> &str {
        "codex"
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

    fn args(&self, _session: &str, _resume: bool) -> Option<Vec<String>> {
        Some(self.probe_args())
    }

    fn driver(&self, cwd: PathBuf, resume: Option<String>) -> Box<dyn Driver> {
        Box::new(Codex::new(cwd, resume))
    }

    fn probe_args(&self) -> Vec<String> {
        vec!["app-server".into()]
    }

    fn prober(&self, folder: PathBuf) -> Box<dyn Driver> {
        let mut asks = Codex::new(folder, None);
        asks.asking = true;
        Box::new(asks)
    }
}

fn input(m: &Message, words: &str, skills: &HashMap<String, String>) -> Value {
    let mut input = vec![json!({"type": "text", "text": words})];
    input.extend(
        m.about
            .iter()
            .map(|about| json!({"type": "text", "text": about})),
    );
    let named = words.split_whitespace().filter_map(|w| {
        let name = w.strip_prefix('$')?;
        let name = name.trim_end_matches(['.', ',', ';', '!', '?', ')']);
        skills.get_key_value(name)
    });
    let named: BTreeMap<_, _> = named.collect();
    input.extend(
        named
            .into_iter()
            .map(|(name, path)| json!({"type": "skill", "name": name, "path": path})),
    );
    input.extend(
        m.images
            .iter()
            .map(|i| json!({"type": "image", "url": format!("data:{};base64,{}", i.mime, i.data)})),
    );
    input.into()
}

impl Codex {
    pub(crate) fn new(cwd: PathBuf, resume: Option<String>) -> Self {
        Self {
            cwd,
            resume,
            ..Self::default()
        }
    }

    fn request(
        &mut self,
        out: &mut Outs,
        method: &'static str,
        client: Option<String>,
        params: Value,
    ) {
        self.request_as(method, out, method, client, params);
    }

    /// `name`: what its answer is taken for.
    fn request_as(
        &mut self,
        name: &str,
        out: &mut Outs,
        method: &'static str,
        client: Option<String>,
        params: Value,
    ) {
        self.requests += 1;
        self.sent.insert(self.requests, (name.into(), client));
        write(
            out,
            json!({"id": self.requests, "method": method, "params": params}),
        );
    }

    fn input(&self, m: &Message) -> Value {
        input(
            m,
            &menu::spoken(&m.text, &self.options.commands),
            &self.skills,
        )
    }

    /// The commands codex takes as requests of their own: written in a message, the model would read them as words.
    fn command(&mut self, m: &Message, out: &mut Outs) -> bool {
        let (word, rest) = m.text.trim().split_once(' ').unwrap_or((m.text.trim(), ""));
        let (method, target) = match word {
            "/compact" => ("thread/compact/start", Value::Null),
            "/review" if rest.trim().is_empty() => {
                ("review/start", json!({"type": "uncommittedChanges"}))
            }
            "/review" => {
                let target = json!({"type": "custom", "instructions": rest.trim()});
                ("review/start", target)
            }
            _ => return false,
        };
        let mut params = json!({"threadId": self.thread});
        if !target.is_null() {
            params["target"] = target;
        }
        self.request(out, method, Some(m.client_id.clone()), params);
        true
    }

    fn start_turn(&mut self, m: &Message, out: &mut Outs) {
        self.talked = true;
        if self.command(m, out) {
            return;
        }
        let mut params = json!({
            "threadId": self.thread, "input": self.input(m), "clientUserMessageId": m.client_id,
        });
        if let Some(model) = &self.options.model {
            params["model"] = model.clone().into();
        }
        if let Some(effort) = &self.options.effort {
            params["effort"] = effort.clone().into();
        }
        // Both hold for this turn and the later ones, so going back is said too.
        if let Some(bypass) = self.bypass {
            let (approval, sandbox) = &self.usual;
            let (approval, sandbox) = if bypass {
                (json!("never"), json!({"type": "dangerFullAccess"}))
            } else {
                let never = approval.is_null() || approval == "never";
                let open = sandbox.is_null() || sandbox["type"] == "dangerFullAccess";
                (
                    if never {
                        json!("on-request")
                    } else {
                        approval.clone()
                    },
                    if open {
                        json!({"type": "workspaceWrite"})
                    } else {
                        sandbox.clone()
                    },
                )
            };
            params["approvalPolicy"] = approval;
            params["sandboxPolicy"] = sandbox;
        }
        self.request(out, "turn/start", Some(m.client_id.clone()), params);
    }

    fn response(&mut self, v: &Value, out: &mut Outs) {
        let Some((method, client)) = v["id"].as_u64().and_then(|id| self.sent.remove(&id)) else {
            return;
        };
        if v["error"].is_object() {
            let why = text(&v["error"]["message"]).to_string();
            match method.as_str() {
                "config/read" => self.request(out, "model/list", None, json!({})),
                // A codex from before it, or a skill it cannot read: the chat goes on without the list.
                "skills/list" | "mcpServerStatus/list" | "thread/unsubscribe" => {}
                "aside/thread" | "aside/turn" => {
                    let asked = self.side.asked.as_ref();
                    if asked.is_some_and(|a| Some(&a.id) == client.as_ref()) {
                        self.side_ends(Told::Failed(why), out);
                    }
                }
                "turn/steer" | "model/list" | "turn/interrupt" => {
                    if method == "turn/steer" {
                        self.given.take(|id, _| Some(id) == client.as_deref());
                        out.extend(client.map(Out::Refused));
                    }
                    notice(out, "option_failed", &[("why", &why)]);
                }
                _ => out.push_back(Out::Turn(Outcome::Failed(why))),
            }
            return;
        }
        let r = &v["result"];
        match method.as_str() {
            "initialize" => {
                write(out, json!({"method": "initialized"}));
                if self.asking {
                    self.list_skills(out);
                    return self.request(out, "config/read", None, json!({"cwd": self.cwd}));
                }
                match self.resume.clone() {
                    Some(id) => self.request(
                        out,
                        "thread/resume",
                        None,
                        json!({"threadId": id, "cwd": self.cwd}),
                    ),
                    None => self.request(out, "thread/start", None, json!({"cwd": self.cwd})),
                }
            }
            "thread/start" | "thread/resume" => {
                let id = text(&r["thread"]["id"]).to_string();
                out.push_back(Out::Session(id.clone()));
                self.thread = Some(id);
                self.usual = (r["approvalPolicy"].clone(), r["sandbox"].clone());
                let open = self.usual.0 == "never" && self.usual.1["type"] == "dangerFullAccess";
                // What the person chose here stands; its own settings only speak for a thread nobody set.
                if self.bypass.is_none() {
                    self.options.mode = Some(if open { BYPASS } else { MANUAL }.into());
                }
                self.options.model = self
                    .options
                    .model
                    .take()
                    .or(r["model"].as_str().map(Into::into));
                self.talked |= method == "thread/resume";
                self.list_skills(out);
                self.request(out, "model/list", None, json!({}));
                self.open_side(out);
                if let Some(m) = self.pending.take() {
                    self.start_turn(&m, out);
                }
                // After the message: it starts what is not running yet, and nobody waits for it.
                self.list_servers(out);
            }
            "config/read" => {
                let c = &r["config"];
                let said = |k: &str| c[k].as_str().map(String::from);
                (self.options.model, self.options.effort) =
                    (said("model"), said("model_reasoning_effort"));
                let open =
                    c["approval_policy"] == "never" && c["sandbox_mode"] == "danger-full-access";
                self.options.mode = Some(if open { BYPASS } else { MANUAL }.into());
                self.request(out, "model/list", None, json!({}));
            }
            "model/list" => self.models(r, out),
            "skills/list" => self.offers(r, out),
            "mcpServerStatus/list" => {
                self.options.servers = servers::of_codex(r);
                out.push_back(Out::Options);
            }
            "thread/compact/start" => out.extend(client.map(Out::Read)),
            "turn/start" | "review/start" => {
                self.turn = r["turn"]["id"].as_str().map(Into::into);
                out.extend(client.map(Out::Read));
                if std::mem::take(&mut self.stop_wanted) {
                    self.interrupt(out);
                }
            }
            "aside/thread" | "aside/turn" => {
                self.side_opened(&method, client.as_deref(), r, out);
            }
            _ => {}
        }
    }

    fn list_skills(&mut self, out: &mut Outs) {
        self.request(out, "skills/list", None, json!({"cwds": [self.cwd]}));
    }

    fn list_servers(&mut self, out: &mut Outs) {
        let params = json!({"threadId": self.thread, "detail": "toolsAndAuthOnly"});
        self.request(out, "mcpServerStatus/list", None, params);
    }

    fn offers(&mut self, r: &Value, out: &mut Outs) {
        let all = r["data"].as_array().into_iter().flatten();
        self.skills = all
            .flat_map(|f| f["skills"].as_array().into_iter().flatten())
            .map(|s| (text(&s["name"]).into(), text(&s["path"]).into()))
            .collect();
        self.options.list(menu::of_codex(r));
        out.push_back(Out::Options);
    }

    fn models(&mut self, r: &Value, out: &mut Outs) {
        self.options.models = r["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["hidden"] != true)
            .map(|m| ModelInfo {
                resolved: None,
                roles: Vec::new(),
                id: text(&m["model"]).into(),
                label: text(&m["displayName"]).into(),
                efforts: m["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e["reasoningEffort"].as_str())
                    .map(Into::into)
                    .collect(),
            })
            .collect();
        if self.asking {
            // What its settings leave open is its own default.
            let list = || r["data"].as_array().into_iter().flatten();
            let runs = match &self.options.model {
                Some(model) => list().find(|m| m["model"] == model.as_str()),
                None => list().find(|m| m["isDefault"] == true),
            };
            if let Some(runs) = runs {
                let said = |k: &str| runs[k].as_str().map(String::from);
                self.options.model = said("model");
                self.options.effort = self
                    .options
                    .effort
                    .take()
                    .or(said("defaultReasoningEffort"));
            }
        }
        out.push_back(Out::Options);
    }

    /// A request of the server: a card, or an error so it never waits.
    fn server_request(&mut self, v: &Value, out: &mut Outs) {
        let p = &v["params"];
        let call = self.calls.get(text(&p["itemId"]));
        let (question, tool, show) = match text(&v["method"]) {
            "item/commandExecution/requestApproval" => (
                false,
                "shell".to_string(),
                json!({"title": p["command"], "input": {"command": p["command"], "cwd": p["cwd"]},
                       "reason": p["reason"], "call_id": p["itemId"]}),
            ),
            "item/fileChange/requestApproval" => (
                false,
                "apply_patch".to_string(),
                json!({"title": p["reason"], "input": call.map(|c| c.1.clone()),
                       "call_id": p["itemId"]}),
            ),
            // Before an MCP tool, in a mode that asks. The other elicitations are forms this client cannot draw.
            "mcpServer/elicitation/request"
                if p["_meta"]["codex_approval_kind"] == "mcp_tool_call" =>
            {
                (
                    false,
                    p["_meta"]["tool_name"]
                        .as_str()
                        .unwrap_or("mcp")
                        .to_string(),
                    json!({"title": p["message"], "input": p["_meta"]["tool_params"]}),
                )
            }
            "item/tool/requestUserInput" => (
                true,
                "request_user_input".to_string(),
                json!({"questions": p["questions"]}),
            ),
            other => {
                write(
                    out,
                    json!({"id": v["id"], "error": {"code": -32601, "message": "not supported by this client"}}),
                );
                notice(out, "dialog_cancelled", &[("method", other)]);
                return;
            }
        };
        out.push_back(Out::Ask(Box::new(Ask {
            id: v["id"].to_string(),
            question,
            tool,
            show,
            raw: v.clone(),
        })));
    }

    fn flush(&mut self, last: bool, out: &mut Outs) {
        if let Some((id, body)) = self.held.take() {
            message(out, id, body, last);
        }
    }

    /// One event for each change of a helper; one that is over stays as it ended.
    fn helper(&mut self, thread: &str, state: ItemState, result: Option<&str>, out: &mut Outs) {
        let Some(h) = self.helpers.get_mut(thread) else {
            return;
        };
        if h.state == state || (state == ItemState::Cancelled && h.state == ItemState::Done) {
            return;
        }
        h.state = state;
        out.push_back(Out::Event(RunEvent::Child {
            id: thread.into(),
            parent: None,
            kind: ChildKind::Subagent,
            name: h.name.clone(),
            title: None,
            brief: h.brief.clone(),
            agent: None,
            task: None,
            state,
            result: result.map(Into::into),
        }));
    }

    fn hire(&mut self, thread: &str, name: &str, brief: Option<String>) {
        self.helpers.entry(thread.into()).or_insert_with(|| Helper {
            name: name.into(),
            brief,
            // Nothing was told yet: the first state is a change.
            state: ItemState::Unknown,
        });
    }

    /// `collabAgentToolCall` and `subAgentActivity`, the two items that say codex's helpers.
    fn collab(&mut self, item: &Value, out: &mut Outs) {
        if item["type"] == "subAgentActivity" {
            let thread = text(&item["agentThreadId"]);
            let path = text(&item["agentPath"]);
            self.hire(thread, path.rsplit('/').next().unwrap_or(path), None);
            let state = match text(&item["kind"]) {
                "completed" => ItemState::Done,
                "interrupted" => ItemState::Cancelled,
                _ => ItemState::Running,
            };
            return self.helper(thread, state, None, out);
        }
        if item["tool"] == "spawnAgent" {
            for thread in item["receiverThreadIds"].as_array().into_iter().flatten() {
                let name = format!("helper {}", self.helpers.len() + 1);
                let prompt = item["prompt"].as_str().and_then(brief);
                self.hire(text(thread), &name, prompt);
            }
        }
        for (thread, at) in item["agentsStates"].as_object().into_iter().flatten() {
            let state = match text(&at["status"]) {
                "pendingInit" | "running" => ItemState::Running,
                "completed" => ItemState::Done,
                "interrupted" | "shutdown" => ItemState::Cancelled,
                _ => ItemState::Failed,
            };
            self.helper(thread, state, at["message"].as_str(), out);
        }
    }

    /// What codex says of a helper's own thread: its calls and words go under it, and nothing else of it is the
    /// conversation's (its turn ending least of all).
    fn helper_line(&mut self, thread: &str, method: &str, item: &Value, out: &mut Outs) {
        match method {
            "item/started" => self.item_started(item, Some(thread), out),
            "item/completed" if item["type"] == "agentMessage" => {
                out.push_back(Out::Event(RunEvent::Message {
                    id: text(&item["id"]).into(),
                    text: text(&item["text"]).into(),
                    truncated: false,
                    last: false,
                    parent: Some(thread.into()),
                }));
            }
            "item/completed" => self.item_completed(item, Some(thread), out),
            _ => {}
        }
    }

    fn item_started(&mut self, item: &Value, parent: Option<&str>, out: &mut Outs) {
        if parent.is_none() {
            self.flush(false, out);
        }
        let id = text(&item["id"]);
        let (tool, input) = match text(&item["type"]) {
            "commandExecution" => ("shell".into(), json!({"command": item["command"]})),
            "fileChange" => (
                "apply_patch".into(),
                json!({"path": item["changes"][0]["path"], "changes": item["changes"]}),
            ),
            "mcpToolCall" => (
                format!("{}.{}", text(&item["server"]), text(&item["tool"])),
                item["arguments"].clone(),
            ),
            "webSearch" => ("web_search".into(), json!({"query": item["query"]})),
            // A message given to the turn reaches the model here, and not with the answer to `turn/steer`. A codex that
            // does not name it still says its words.
            "userMessage" if parent.is_none() => {
                let (named, said) = (item["clientId"].as_str(), text(&item["content"][0]["text"]));
                let read = self
                    .given
                    .take(|id, words| named.map_or(words == said, |n| n == id));
                return out.extend(read.map(Out::Read));
            }
            "reasoning" if parent.is_none() => {
                self.thinking.insert(id.into(), Instant::now());
                out.push_back(Out::Event(RunEvent::Reasoning {
                    id: id.into(),
                    done: false,
                    ms: None,
                }));
                return;
            }
            "imageView" => ("view_image".into(), json!({"path": item["path"]})),
            "contextCompaction" => return notice(out, "compaction", &[("state", "start")]),
            _ => return,
        };
        if parent.is_none() && item["processId"].is_string() {
            let command = text(&item["command"]).to_string();
            self.terminals.insert(id.into(), command);
        }
        tool_started(out, id, &tool, &input, parent);
        self.calls.insert(id.into(), (tool, input, Instant::now()));
    }

    fn item_completed(&mut self, item: &Value, parent: Option<&str>, out: &mut Outs) {
        let id = text(&item["id"]);
        match text(&item["type"]) {
            "collabAgentToolCall" | "subAgentActivity" => self.collab(item, out),
            "contextCompaction" => notice(out, "compaction", &[]),
            "agentMessage" => {
                self.flush(false, out);
                let body = text(&item["text"]).to_string();
                match item["phase"].as_str() {
                    Some(phase) => message(out, id.into(), body, phase == "final_answer"),
                    None => self.held = Some((id.into(), body)),
                }
            }
            "reasoning" if parent.is_none() => out.push_back(Out::Event(RunEvent::Reasoning {
                id: id.into(),
                done: true,
                ms: self
                    .thinking
                    .remove(id)
                    .map(|at| at.elapsed().as_millis() as u64),
            })),
            _ => {
                let left = self.terminals.remove(id);
                let Some((tool, input, at)) = self.calls.remove(id) else {
                    // Its turn is over: only its row in the background is left to end.
                    if let Some(command) = left {
                        let failed = item["status"] != "completed"
                            || item["exitCode"].as_i64().unwrap_or(0) != 0;
                        let state = if failed {
                            ItemState::Failed
                        } else {
                            ItemState::Done
                        };
                        background(out, id, &command, None, state);
                    }
                    return;
                };
                let viewed = item["type"] == "imageView";
                let ok = viewed
                    || item["status"] == "completed" && item["exitCode"].as_i64().unwrap_or(0) == 0;
                let seen = if viewed {
                    vec![json!({"path": item["path"]})]
                } else {
                    pictures(&item["result"]["content"])
                };
                let files = if ok { self.files(item) } else { Vec::new() };
                tool_ended(
                    out,
                    Ended {
                        call_id: id,
                        tool: &tool,
                        input: &input,
                        output: text(&item["aggregatedOutput"]),
                        ok: Some(ok),
                        duration_ms: item["durationMs"]
                            .as_u64()
                            .or(Some(at.elapsed().as_millis() as u64)),
                        parent,
                        files,
                        pictures: seen,
                    },
                );
            }
        }
    }

    fn files(&self, item: &Value) -> Vec<FileDelta> {
        item["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                let op = match text(&c["kind"]["type"]) {
                    "add" => FileOp::Added,
                    "delete" => FileOp::Deleted,
                    _ if c["kind"]["move_path"].is_string() => FileOp::Renamed,
                    _ => FileOp::Edited,
                };
                let mut d = delta(&self.cwd, text(&c["path"]), op, None, None);
                if op != FileOp::Added && op != FileOp::Deleted {
                    let (added, removed) = diff_counts(text(&c["diff"]));
                    (d.added, d.removed) = (Some(added), Some(removed));
                }
                d
            })
            .collect()
    }

    /// An update is sparse: what it leaves out still stands. Other limits than codex's own are not the plan's.
    fn rate_limits(&mut self, update: &Value) {
        if update["limitId"].as_str().is_some_and(|id| id != "codex") {
            return;
        }
        for window in ["primary", "secondary"] {
            if update[window].is_object() {
                self.limits[window] = update[window].clone();
            }
        }
    }

    /// When the limit `error` says was reached resets, if codex said both.
    fn reset_of(&self, error: &Value) -> Option<u64> {
        (error["codexErrorInfo"] == "usageLimitExceeded")
            .then(|| codex_reset(&self.limits))
            .flatten()
    }

    fn turn_completed(&mut self, turn: &Value, out: &mut Outs) {
        let status = text(&turn["status"]);
        self.flush(status == "completed", out);
        self.turn = None;
        for (id, command) in &self.terminals {
            if self.calls.contains_key(id) {
                background(out, id, command, Some(id), ItemState::Running);
            }
        }
        self.calls.clear();
        if let Some(resets_at) = self.reset_of(&turn["error"]) {
            out.push_back(Out::Event(RunEvent::Retrying {
                why: "usage_limit".into(),
                attempt: 0,
                max: 0,
                delay_ms: 0,
                resets_at: Some(resets_at),
            }));
        }
        out.push_back(Out::Turn(match status {
            "completed" => Outcome::Done,
            "interrupted" => Outcome::Stopped,
            _ => Outcome::Failed(text(&turn["error"]["message"]).into()),
        }));
    }
}

fn background(out: &mut Outs, id: &str, command: &str, call: Option<&str>, state: ItemState) {
    out.push_back(Out::Event(RunEvent::Child {
        id: format!("terminal:{id}"),
        parent: call.map(Into::into),
        kind: ChildKind::Background,
        name: command.into(),
        title: None,
        brief: None,
        agent: None,
        task: None,
        state,
        result: None,
    }));
}

fn plan(steps: &Value) -> Vec<PlanItem> {
    steps
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| PlanItem {
            text: text(&s["step"]).into(),
            status: match text(&s["status"]) {
                "completed" => "done",
                "inProgress" => "active",
                _ => "pending",
            },
        })
        .collect()
}

impl Driver for Codex {
    fn hello(&mut self, out: &mut Outs) {
        self.request(
            out,
            "initialize",
            None,
            json!({"clientInfo": {"name": "atlas", "title": "Atlas", "version": env!("CARGO_PKG_VERSION")}}),
        );
    }

    fn line(&mut self, v: &Value, out: &mut Outs) {
        let Some(method) = v["method"].as_str() else {
            return self.response(v, out);
        };
        if v.get("id").is_some() {
            return self.server_request(v, out);
        }
        let p = &v["params"];
        if p["threadId"].is_string() && p["threadId"].as_str() == self.side.thread.as_deref() {
            return self.side_line(method, p, out);
        }
        if let Some(thread) = p["threadId"]
            .as_str()
            .filter(|t| self.helpers.contains_key(*t))
        {
            return self.helper_line(thread, method, &p["item"], out);
        }
        match method {
            "item/started" => self.item_started(&p["item"], None, out),
            "item/completed" => self.item_completed(&p["item"], None, out),
            "item/agentMessage/delta" => out.push_back(Out::Delta {
                id: text(&p["itemId"]).into(),
                text: text(&p["delta"]).into(),
            }),
            "item/commandExecution/outputDelta" => out.push_back(Out::Peek {
                call_id: text(&p["itemId"]).into(),
                text: text(&p["delta"]).into(),
            }),
            "turn/plan/updated" => out.push_back(Out::Event(RunEvent::Plan {
                items: plan(&p["plan"]),
            })),
            "thread/tokenUsage/updated" => {
                let usage = &p["tokenUsage"];
                if let Some(max) = usage["modelContextWindow"].as_u64() {
                    out.push_back(Out::Event(RunEvent::Context {
                        used: num(&usage["last"]["totalTokens"]),
                        max,
                    }));
                }
            }
            // A compaction says its turn here only.
            "turn/started" if self.turn.is_none() => {
                self.turn = p["turn"]["id"].as_str().map(Into::into);
            }
            "skills/changed" if self.thread.is_some() => self.list_skills(out),
            "mcpServer/startupStatus/updated" => {
                if servers::told_by_codex(&mut self.options.servers, p) {
                    out.push_back(Out::Options);
                }
            }
            "account/rateLimits/updated" => self.rate_limits(&p["rateLimits"]),
            "turn/completed" => self.turn_completed(&p["turn"], out),
            "error" if p["willRetry"] == true => {
                let why = text(&p["error"]["message"]);
                // codex says which attempt only in words: `Reconnecting... 1/5`.
                let (attempt, max) = why
                    .rsplit(' ')
                    .next()
                    .and_then(|n| n.split_once('/'))
                    .and_then(|(a, m)| Some((a.parse().ok()?, m.parse().ok()?)))
                    .unwrap_or_default();
                out.push_back(Out::Event(RunEvent::Retrying {
                    why: why.into(),
                    attempt,
                    max,
                    delay_ms: 0,
                    resets_at: self.reset_of(&p["error"]),
                }));
            }
            "serverRequest/resolved" => {
                out.push_back(Out::AskGone(p["requestId"].to_string()));
            }
            _ => {}
        }
    }

    fn unwritten(&self) -> bool {
        self.pending.is_some()
    }

    fn prompt(&mut self, m: &Message, out: &mut Outs) {
        self.stop_wanted = false;
        if self.thread.is_some() {
            self.start_turn(m, out);
        } else {
            self.pending = Some(m.clone());
        }
    }

    fn steer(&mut self, m: &Message, out: &mut Outs) -> Result<(), Unsupported> {
        let turn = self.turn.clone().ok_or(Unsupported)?;
        let input = self.input(m);
        self.given.add(&m.client_id, text(&input[0]["text"]).into());
        let params = json!({"threadId": self.thread, "expectedTurnId": turn, "input": input,
                            "clientUserMessageId": m.client_id});
        self.request(out, "turn/steer", Some(m.client_id.clone()), params);
        Ok(())
    }

    fn interrupt(&mut self, out: &mut Outs) {
        if self.pending.take().is_some() {
            out.push_back(Out::Turn(Outcome::Stopped));
        } else if let Some(turn) = self.turn.clone() {
            let params = json!({"threadId": self.thread, "turnId": turn});
            self.request(out, "turn/interrupt", None, params);
        } else {
            self.stop_wanted = true;
        }
    }

    fn aside(&mut self, asked: &Asked, out: &mut Outs) -> Result<(), Unsupported> {
        self.side.asked = Some(asked.clone());
        // A thread not open yet asks it when it is.
        if self.thread.is_some() {
            self.open_side(out);
        }
        Ok(())
    }

    fn aside_stop(&mut self, out: &mut Outs) {
        match (&self.side.thread, &self.side.turn) {
            (Some(thread), Some(turn)) => {
                let params = json!({"threadId": thread, "turnId": turn});
                self.request(out, "turn/interrupt", None, params);
            }
            _ => self.side_ends(Told::Stopped, out),
        }
    }

    fn answer(&mut self, ask: &Ask, answer: &Answer, out: &mut Outs) {
        let result = if ask.raw["method"] == "mcpServer/elicitation/request" {
            let yes = !answer.cancel && answer.allow == Some(true);
            let mut result =
                json!({"action": if yes { "accept" } else { "decline" }, "content": {}});
            if yes && answer.always {
                result["_meta"] = json!({"persist": "session"});
            }
            result
        } else if ask.question {
            let answers: serde_json::Map<_, _> = answer
                .answers
                .iter()
                .map(|(id, a)| {
                    let list = if a.is_array() { a.clone() } else { json!([a]) };
                    (id.clone(), json!({ "answers": list }))
                })
                .collect();
            json!({ "answers": answers })
        } else {
            let decision = match (answer.cancel, answer.allow, answer.always) {
                (false, Some(true), false) => "accept",
                (false, Some(true), true) => "acceptForSession",
                _ => "decline",
            };
            json!({ "decision": decision })
        };
        write(out, json!({"id": ask.raw["id"], "result": result}));
    }

    fn set(&mut self, what: Setting, value: &str, out: &mut Outs) -> Result<(), Unsupported> {
        match what {
            Setting::Model => self.options.model = Some(value.into()),
            Setting::Effort => self.options.effort = Some(value.into()),
            Setting::Mode => {
                self.bypass = Some(value == BYPASS);
                self.options.mode = Some(value.into());
            }
        }
        out.push_back(Out::Options);
        Ok(())
    }

    kept!();

    fn options(&self) -> &Options {
        &self.options
    }

    fn told(&self) -> bool {
        !self.options.models.is_empty() && self.sent.is_empty()
    }

    fn expect(&mut self, commands: Vec<menu::CommandInfo>) {
        self.options.commands = commands;
    }
}
