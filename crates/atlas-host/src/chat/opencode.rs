//! opencode by turn: `opencode run --format json`, the message on its input, the conversation kept with `--session`.
//! It asks no permission over this stream, and its own rules allow everything: a chat in a mode that asks runs an
//! agent of ours ([`LIMITED`]) that denies what would be asked about. Bypass runs with `--auto`. It takes no steer.
//! Recorded frames: `testdata/opencode.jsonl`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::adapter::{Adapter, Capabilities};
use super::driver::{
    Answer, Ask, BYPASS, Driver, EDITS, Ended, MANUAL, Message, ModelInfo, Options, Out, Outcome,
    Outs, Setting, Unsupported, delta, kept, message, model_label, num, text, tool_ended,
    tool_started,
};
use super::trust::Source;
use crate::engine_events::{ChildKind, FileOp, ItemState, RunEvent, brief};

/// The agent of a turn that may not do everything.
const LIMITED: &str = "atlas-limited";

/// The rules of [`LIMITED`], the last that matches winning (<https://opencode.ai/docs/permissions/>). `opencode run` has
/// no way to answer a question and ends the turn on one, so what would be asked is denied and the model goes on.
fn rules(edits: bool) -> Value {
    let rule = |action: &str, resource: &str, effect: &str| json!({"action": action, "resource": resource, "effect": effect});
    let mut rules = vec![rule("*", "*", "deny")];
    for action in ["read", "glob", "grep", "skill", "atlas_atlas_agent*"] {
        rules.push(rule(action, "*", "allow"));
    }
    rules.push(rule("read", "*.env", "deny"));
    rules.push(rule("read", "*.env.*", "deny"));
    rules.push(rule("read", "*.env.example", "allow"));
    if edits {
        rules.push(rule("edit", "*", "allow"));
    }
    rules.into()
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Opencode {
    cwd: PathBuf,
    session: Option<String>,
    options: Options,
    /// The client id of the turn, until its first line says the message was taken.
    unread: Option<String>,
    held: Option<(String, String)>,
    failed: Option<String>,
    stopped: bool,
    /// The commands moved to the background in this turn: their id and what they run.
    #[serde(default)]
    left: Vec<(String, String)>,
}

pub(crate) struct OpencodeAdapter;

impl Adapter for OpencodeAdapter {
    fn loads(&self) -> &'static [Source] {
        &[
            Source::File("opencode.json"),
            Source::File("opencode.jsonc"),
            Source::File(".opencode/opencode.json"),
            Source::File(".opencode/opencode.jsonc"),
            Source::Tree(".opencode/plugin"),
            Source::Tree(".opencode/plugins"),
            Source::Tree(".opencode/tool"),
            Source::Tree(".opencode/tools"),
        ]
    }

    fn agent(&self) -> &str {
        "opencode"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            models: true,
            modes: true,
            ..Capabilities::default()
        }
    }

    fn args(&self, _session: &str, _resume: bool) -> Option<Vec<String>> {
        None
    }

    fn driver(&self, cwd: PathBuf, resume: Option<String>) -> Box<dyn Driver> {
        Box::new(Opencode::new(cwd, resume))
    }

    fn probe_args(&self) -> Vec<String> {
        vec!["models".into()]
    }

    fn settings_args(&self) -> Option<Vec<String>> {
        Some(vec!["debug".into(), "config".into()])
    }

    /// Its settings files, the person's first: the last that names a model is the one it runs.
    fn read_settings(&self, printed: &Value, own: &mut Options) {
        let said = |m: &Value| match m.as_str() {
            Some(id) => Some(id.to_string()),
            None => Some(format!(
                "{}/{}",
                m["providerID"].as_str()?,
                m["model"].as_str()?
            )),
        };
        let mut files = printed.as_array().into_iter().flatten().rev();
        own.model = files.find_map(|f| said(&f["info"]["model"]));
    }

    fn listed_models(&self, stdout: &str) -> Option<Vec<ModelInfo>> {
        let models = stdout
            .lines()
            .map(str::trim)
            .filter(|l| l.contains('/') && !l.contains(char::is_whitespace))
            .map(|id| ModelInfo {
                resolved: None,
                id: id.into(),
                label: model_label(id, id),
                efforts: Vec::new(),
                roles: Vec::new(),
            })
            .collect();
        Some(models)
    }
}

impl Opencode {
    pub(crate) fn new(cwd: PathBuf, session: Option<String>) -> Self {
        let mut new = Self {
            cwd,
            session,
            ..Self::default()
        };
        new.options.modes = [MANUAL, EDITS, BYPASS].map(String::from).to_vec();
        new
    }

    /// The chat was given a mode, and it is not Bypass.
    fn limited(&self) -> Option<&str> {
        self.options.mode.as_deref().filter(|m| *m != BYPASS)
    }

    fn flush(&mut self, last: bool, out: &mut Outs) {
        if let Some((id, body)) = self.held.take() {
            message(out, id, body, last);
        }
    }

    fn tool(&mut self, part: &Value, out: &mut Outs) {
        let state = &part["state"];
        let failed = match text(&state["status"]) {
            "completed" => state["metadata"]["metadata"]["exit"]
                .as_i64()
                .is_some_and(|c| c != 0),
            "error" => true,
            _ => return,
        };
        self.flush(false, out);
        let (id, tool, input) = (text(&part["id"]), text(&part["tool"]), &state["input"]);
        tool_started(out, id, tool, input, None);
        if tool == "subagent" {
            out.push_back(Out::Event(helper(id, input, state, failed)));
        }
        let ran = &state["metadata"]["metadata"];
        if ran["status"] == "running"
            && let Some(shell) = ran["shellID"].as_str()
        {
            let command = text(&input["command"]);
            self.left.push((shell.into(), command.into()));
            out.push_back(Out::Event(background(
                shell,
                command,
                Some(id),
                ItemState::Running,
            )));
        }
        let files = match input["filePath"].as_str() {
            Some(path) if !failed && matches!(tool, "edit" | "write") => vec![delta(
                &self.cwd,
                path,
                FileOp::Edited,
                input["newString"].as_str().or(input["content"].as_str()),
                input["oldString"].as_str(),
            )],
            _ => Vec::new(),
        };
        tool_ended(
            out,
            Ended {
                call_id: id,
                tool,
                input,
                output: state["output"]
                    .as_str()
                    .or(state["error"].as_str())
                    .unwrap_or_default(),
                ok: Some(!failed),
                duration_ms: state["time"]["end"]
                    .as_u64()
                    .map(|end| end.saturating_sub(num(&state["time"]["start"]))),
                parent: None,
                files,
                pictures: Vec::new(),
            },
        );
    }
}

/// A `subagent` call is reported once it ended, with what it was given and what it said.
fn helper(id: &str, input: &Value, state: &Value, failed: bool) -> RunEvent {
    let said = state["output"].as_str().or(state["error"].as_str());
    let said = said.map(|s| {
        // `<subagent sessionID="…" state="…">` around its words.
        s.strip_suffix("</subagent>")
            .and_then(|s| s.strip_prefix("<subagent ")?.split_once(">"))
            .map_or(s, |(_, words)| words)
            .trim()
            .to_string()
    });
    RunEvent::Child {
        id: id.into(),
        parent: None,
        kind: ChildKind::Subagent,
        name: input["agent"].as_str().unwrap_or("agent").into(),
        title: input["description"].as_str().map(Into::into),
        brief: input["prompt"].as_str().and_then(brief),
        agent: Some("opencode".into()),
        task: None,
        state: if failed {
            ItemState::Failed
        } else {
            ItemState::Done
        },
        result: said,
    }
}

fn background(id: &str, command: &str, call: Option<&str>, state: ItemState) -> RunEvent {
    RunEvent::Child {
        id: id.into(),
        parent: call.map(Into::into),
        kind: ChildKind::Background,
        name: command.into(),
        title: None,
        brief: None,
        agent: None,
        task: None,
        state,
        result: None,
    }
}

impl Driver for Opencode {
    fn line(&mut self, v: &Value, out: &mut Outs) {
        // Only a line of the session says the message was taken.
        if let Some(id) = v["sessionID"].as_str() {
            if self.session.as_deref() != Some(id) {
                self.session = Some(id.into());
                out.push_back(Out::Session(id.into()));
            }
            out.extend(self.unread.take().map(Out::Read));
        }
        let part = &v["part"];
        match text(&v["type"]) {
            "tool_use" => self.tool(part, out),
            "text" => {
                self.flush(false, out);
                let (id, body) = (text(&part["id"]).to_string(), text(&part["text"]));
                out.push_back(Out::Delta {
                    id: id.clone(),
                    text: body.into(),
                });
                self.held = Some((id, body.into()));
            }
            "error" => {
                let why = v["error"]["data"]["message"]
                    .as_str()
                    .or(v["error"]["message"].as_str())
                    .or(v["error"]["name"].as_str());
                self.failed = Some(why.unwrap_or("opencode reported an error").into());
            }
            _ => {}
        }
    }

    fn prompt(&mut self, message: &Message, out: &mut Outs) {
        out.push_back(Out::Words(message.with_about(&message.text)));
    }

    fn input_ends(&self) -> bool {
        true
    }

    /// Atlas's tools for agents, and the rules of a turn that asks. Over the person's and the project's settings.
    fn turn_env(&self) -> Vec<(String, String)> {
        let mut config = json!({});
        if let Ok(atlas) = std::env::current_exe() {
            config["mcp"]["servers"]["atlas"] =
                json!({"type": "local", "command": [atlas, "mcp"], "codemode": false});
        }
        if let Some(mode) = self.limited() {
            config["agents"][LIMITED] =
                json!({"mode": "primary", "permissions": rules(mode == EDITS)});
        }
        vec![("OPENCODE_CONFIG_CONTENT".into(), config.to_string())]
    }

    fn turn_args(&mut self, m: &Message) -> Option<Vec<String>> {
        self.unread = Some(m.client_id.clone());
        (self.failed, self.stopped, self.held) = (None, false, None);
        // Its own server for the turn: with the shared background one, a stopped turn would go on inside it.
        let mut args: Vec<String> = ["run", "--format", "json", "--standalone"]
            .map(String::from)
            .to_vec();
        for (flag, value) in [
            ("--session", &self.session),
            ("--model", &self.options.model),
        ] {
            if let Some(value) = value {
                args.extend([flag.to_string(), value.clone()]);
            }
        }
        if self.options.mode.as_deref() == Some(BYPASS) {
            args.push("--auto".into());
        } else if self.limited().is_some() {
            args.extend(["--agent".into(), LIMITED.into()]);
        }
        Some(args)
    }

    fn interrupt(&mut self, _out: &mut Outs) {
        // Its process is the turn: the session ends it.
        self.stopped = true;
    }

    fn answer(&mut self, _ask: &Ask, _answer: &Answer, _out: &mut Outs) {}

    fn set(&mut self, what: Setting, value: &str, out: &mut Outs) -> Result<(), Unsupported> {
        match what {
            Setting::Model => self.options.model = Some(value.into()),
            Setting::Mode => self.options.mode = Some(value.into()),
            Setting::Effort => return Err(Unsupported),
        }
        out.push_back(Out::Options);
        Ok(())
    }

    kept!();

    fn options(&self) -> &Options {
        &self.options
    }

    fn eof(&mut self, success: bool, out: &mut Outs) {
        let outcome = match self.failed.take() {
            _ if self.stopped => Outcome::Stopped,
            Some(why) => Outcome::Failed(why),
            None if success => Outcome::Done,
            None => Outcome::Failed("opencode ended before the turn did".into()),
        };
        self.flush(outcome == Outcome::Done, out);
        // Its server ends with the turn: how such a command ended is never said.
        for (shell, command) in std::mem::take(&mut self.left) {
            out.push_back(Out::Event(background(
                &shell,
                &command,
                None,
                ItemState::Unknown,
            )));
        }
        out.push_back(Out::Turn(outcome));
    }
}
