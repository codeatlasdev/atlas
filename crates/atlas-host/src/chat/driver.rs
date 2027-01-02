//! What a chat engine's protocol is to hostd: a sans-IO state machine. Lines of the engine come in, [`Out`]s come out
//! (frames to write, run events, questions, the end of a turn). No driver touches a process, so each is tested on the
//! frames its engine really printed.

use std::collections::VecDeque;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::aside::{Asked, Told};
use super::menu::CommandInfo;
use super::record::Tell;
use super::servers::Server;
use crate::engine_events::summarize;
use crate::engine_events::{FileDelta, FileOp, RunEvent};

/// The most of a tool's output one event's detail carries, in characters.
const MAX_OUTPUT: usize = 20_000;

/// One picture sent with a message, base64.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Image {
    pub mime: String,
    /// Base64, only on its way in or to the engine: what hostd keeps names the file by `hash`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// What the person sends.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Message {
    /// The client's own id: the key that keeps a send from being doubled, and the id of the turn it starts.
    pub client_id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
    /// What the engine is told of the text's `@` marks (`marks::about`). Found when the engine is given the message, and
    /// kept with it: found again later it could be another, and a journal played again must say the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// What the thread shows instead of `text`, when another agent wrote it or Atlas wrapped it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown: Option<Box<super::origin::Shown>>,
}

impl Message {
    /// What was said, without what Atlas wrapped around it for the engine.
    pub(crate) fn words(&self) -> &str {
        self.shown.as_ref().map_or(&self.text, |s| &s.text)
    }

    /// The words for an engine that takes one text; `said`: the person's, as this engine is told them.
    pub(crate) fn with_about(&self, said: &str) -> String {
        match &self.about {
            Some(about) => format!("{said}\n\n{about}"),
            None => said.into(),
        }
    }
}

/// What was given to the running turn and its model has not read yet: each message's client id and its words, in order.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Held(Vec<(String, String)>);

impl Held {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn add(&mut self, client: &str, words: String) {
        self.0.push((client.into(), words));
    }

    /// The first one `is` is true of (by client id and words) is held no more.
    pub(crate) fn take(&mut self, is: impl Fn(&str, &str) -> bool) -> Option<String> {
        let at = self.0.iter().position(|(id, words)| is(id, words))?;
        Some(self.0.remove(at).0)
    }
}

/// How a person answers a card.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Answer {
    /// An approval: allow or deny.
    #[serde(default)]
    pub allow: Option<bool>,
    /// With `allow`: for the rest of the session, where the engine can; only the rules the card shows.
    #[serde(default)]
    pub always: bool,
    /// With `always`: save those rules for good, where the engine says where.
    #[serde(default)]
    pub save: bool,
    /// With a no: the person's words, for an engine whose card says `takes_reason`. An older client sends none.
    #[serde(default)]
    pub reason: Option<String>,
    /// A question: its id → the label(s) or the text.
    #[serde(default)]
    pub answers: Map<String, Value>,
    /// The person closed the card.
    #[serde(default)]
    pub cancel: bool,
}

impl Answer {
    /// Whether this lets the engine go on: a question is answered unless refused, a call only on a yes.
    pub(crate) fn allows(&self, question: bool) -> bool {
        !self.cancel && (self.allow == Some(true) || (question && self.allow.is_none()))
    }
}

impl Answer {
    /// The words that go with a no, if any were written.
    pub(crate) fn why(&self) -> Option<&str> {
        let why = self.reason.as_deref().map(str::trim)?;
        (self.allow != Some(true) && !self.cancel && !why.is_empty()).then(|| cap(why))
    }
}

/// A card the engine waits on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Ask {
    pub id: String,
    /// A question (else an approval of a call).
    pub question: bool,
    pub tool: String,
    /// What the client draws: `title`, `input`, `questions`, `html`.
    pub show: Value,
    /// What the driver needs to answer it.
    pub raw: Value,
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Outcome {
    Done,
    Stopped,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Out {
    /// One frame for the engine's stdin.
    Write(Value),
    /// All a process of one turn is given on its stdin, as it is: the end of its input follows.
    Words(String),
    Event(RunEvent),
    /// An event and the input or output of its call (the person's own files: never on a crew wire).
    Detail(RunEvent, Value),
    /// The same for a call whose result holds pictures, `{data, mime}` or `{path}`: kept as files, never shown as sent.
    Pictured(RunEvent, Value, Vec<Value>),
    /// More of the message `id` being written.
    Delta {
        id: String,
        text: String,
    },
    /// The last lines a running call printed.
    Peek {
        call_id: String,
        text: String,
    },
    /// The engine named its conversation.
    Session(String),
    /// The engine could not take back the session it was to resume.
    NoResume,
    /// A request of the engine that hostd answers: a file or a command of the project.
    Client(Box<Value>),
    /// The call `call_id` shows the output of hostd's `terminal`.
    Shell {
        call_id: String,
        terminal: String,
    },
    /// The engine took the message with this client id.
    Read(String),
    /// The engine would not add the message with this client id to the turn.
    Refused(String),
    /// The engine has a helper's words with this client id; the helper's model has not been given them.
    Holds(String),
    /// The helper ended and nobody knows whether its model was given the words with this client id.
    Unheard(String),
    Ask(Box<Ask>),
    /// The engine withdrew a card.
    AskGone(String),
    /// [`Driver::options`] changed.
    Options,
    /// What became of the side question with this id.
    Aside(String, Told),
    Turn(Outcome),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct ModelInfo {
    pub id: String,
    pub label: String,
    /// The model the entry runs, where the engine says: what "Default" stands for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    /// What the person uses it for, where the engine has roles (omp's `smol`, `plan`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roles: Vec<String>,
}

/// The name of the model `id` for an engine that builds its own (`said`) from the id: "Claude Opus 5.6".
pub(crate) fn model_label(id: &str, said: &str) -> String {
    let tail = id.rsplit('/').next().unwrap_or_default();
    let read = || {
        let (family, version) = tail.strip_prefix("claude-")?.split_once('-')?;
        let mut parts: Vec<&str> = version.split(['-', '.']).collect();
        // The day it was made.
        if parts.len() > 1 && parts.last().is_some_and(|p| p.len() == 8) {
            parts.pop();
        }
        let number = |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
        let mut family = family.chars();
        let first = family.next()?.to_ascii_uppercase();
        (parts.len() <= 2 && parts.iter().all(number))
            .then(|| format!("Claude {first}{} {}", family.as_str(), parts.join(".")))
    };
    read().unwrap_or_else(|| said.into())
}

/// Only what the engine reports: an empty list means the client shows no pill.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct Options {
    pub models: Vec<ModelInfo>,
    pub efforts: Vec<String>,
    pub modes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<CommandInfo>,
    /// The engine said `commands` in this folder; else they are what it last said outside any project.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub listed: bool,
    /// Its MCP servers, where the engine says them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<Server>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    /// `Some(false)`: the engine says nobody is signed in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<bool>,
}

impl Options {
    pub(crate) fn list(&mut self, commands: Vec<CommandInfo>) {
        self.commands = commands;
        self.listed = true;
    }
}

/// The mode in which no action waits for the person: hostd says yes to every permission the engine asks for
/// (`session::Inner::ask`). Named as claude names it, the engine whose modes a client already knows.
pub(crate) const BYPASS: &str = "bypassPermissions";
/// The mode in which the engine asks before it acts.
pub(crate) const MANUAL: &str = "manual";
/// The mode that edits the project's files without asking.
pub(crate) const EDITS: &str = "acceptEdits";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) enum Setting {
    Model,
    Effort,
    Mode,
}

/// The engine cannot do what was asked.
#[derive(Debug)]
pub(crate) struct Unsupported;

pub(crate) type Outs = VecDeque<Out>;

pub(crate) trait Driver: Send {
    /// The frames a long-lived process is greeted with.
    fn hello(&mut self, _out: &mut Outs) {}
    fn line(&mut self, line: &Value, out: &mut Outs);
    /// Start a turn. A driver whose engine is not ready yet keeps the message and writes it when it is.
    fn prompt(&mut self, message: &Message, out: &mut Outs);
    /// The prompt still waits here for the engine to be ready: it was never written.
    fn unwritten(&self) -> bool {
        false
    }
    /// Add to the running turn.
    fn steer(&mut self, _message: &Message, _out: &mut Outs) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
    /// Give words to one helper: taken or refused is an [`Out::Read`] or [`Out::Refused`] of its client id.
    fn tell(&mut self, _tell: &Tell, _out: &mut Outs) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
    fn interrupt(&mut self, out: &mut Outs);
    /// Have a question answered beside the turn ([`super::aside`]): one at a time, each ended by an [`Out::Aside`].
    fn aside(&mut self, _asked: &Asked, _out: &mut Outs) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
    /// Withdraw it: the [`Out::Aside`] that ends it says so.
    fn aside_stop(&mut self, _out: &mut Outs) {}
    /// What was said before [`Out::NoResume`], for the message that still waits.
    fn carry(&mut self, _words: String) {}
    fn answer(&mut self, ask: &Ask, answer: &Answer, out: &mut Outs);
    fn set(&mut self, _what: Setting, _value: &str, _out: &mut Outs) -> Result<(), Unsupported> {
        Err(Unsupported)
    }
    fn options(&self) -> &Options;
    /// A driver that only asks ([`super::adapter::Adapter::prober`]) has every answer it waited for.
    fn told(&self) -> bool {
        !self.options().models.is_empty()
    }
    /// The commands known before the engine says its own.
    fn expect(&mut self, _commands: Vec<CommandInfo>) {}
    /// Somebody looks at the list: ask again what was still starting when it was last said.
    fn look_again(&mut self, _out: &mut Outs) {}
    /// What it holds between turns, for the journal of an engine that outlives hostd.
    fn snapshot(&self) -> Value;
    /// A new driver of the same chat goes on from [`Driver::snapshot`].
    #[cfg_attr(windows, allow(dead_code))]
    fn restore(&mut self, state: Value);
    /// What the next process is told by its environment, over the person's.
    fn turn_env(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    /// It works once its input ends after the message ([`Out::Words`]).
    #[cfg_attr(windows, allow(dead_code))]
    fn input_ends(&self) -> bool {
        false
    }
    /// An engine that runs one process per turn: the arguments of the turn that sends `message`. `None`: the process
    /// stays and reads its stdin.
    fn turn_args(&mut self, _message: &Message) -> Option<Vec<String>> {
        None
    }
    /// The process ended. A per-turn engine ends its turn here; for a long-lived one the end is a failure, which the
    /// session says itself.
    fn eof(&mut self, _success: bool, _out: &mut Outs) {}
}

/// The serde form of a driver: [`Driver::snapshot`] and [`Driver::restore`].
macro_rules! kept {
    () => {
        fn snapshot(&self) -> serde_json::Value {
            serde_json::to_value(self).unwrap_or_default()
        }
        fn restore(&mut self, state: serde_json::Value) {
            if let Ok(state) = serde_json::from_value(state) {
                *self = state;
            }
        }
    };
}
pub(crate) use kept;

/// A random UUID (version 4): the shape claude and omp take for a session id of the host's choosing.
pub(crate) fn uuid() -> String {
    let mut id = crate::paths::new_id().into_bytes();
    id[14] = b'4';
    id[19] = b'8';
    String::from_utf8(id).unwrap_or_default()
}

pub(crate) fn write(out: &mut Outs, frame: Value) {
    out.push_back(Out::Write(frame));
}

pub(crate) fn notice(out: &mut Outs, code: &str, params: &[(&str, &str)]) {
    out.push_back(Out::Event(RunEvent::Notice {
        code: code.into(),
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect(),
    }));
}

/// What a command of the engine printed (`/usage`): shown as that, never as something the agent said.
pub(crate) fn printed(out: &mut Outs, text: &str) {
    let text = text.trim_matches('\n').trim_end();
    if !text.is_empty() {
        notice(out, "command_output", &[("text", cap(text))]);
    }
}

/// One line naming what a call acts on.
pub(crate) fn summary_of(input: &Value) -> Option<String> {
    let text = match input {
        Value::String(s) => s.as_str(),
        _ => [
            "command",
            "file_path",
            "path",
            "pattern",
            "url",
            "query",
            "description",
        ]
        .iter()
        .find_map(|k| input[*k].as_str())?,
    };
    Some(summarize(text))
}

fn cap(s: &str) -> &str {
    s.char_indices()
        .nth(MAX_OUTPUT)
        .map_or(s, |(at, _)| &s[..at])
}

pub(crate) fn tool_started(
    out: &mut Outs,
    call_id: &str,
    tool: &str,
    input: &Value,
    parent: Option<&str>,
) {
    let (verb, object) = crate::engine_events::doing(tool, input);
    let summary = summary_of(input);
    out.push_back(Out::Detail(
        RunEvent::ToolStarted {
            call_id: call_id.into(),
            tool: tool.into(),
            object: object
                .and_then(|o| summary_of(&o))
                .filter(|o| Some(o) != summary.as_ref()),
            summary,
            verb,
            parent: parent.map(Into::into),
        },
        json!({ "input": input }),
    ));
}

/// What a driver knows of a call when it ends.
pub(crate) struct Ended<'a> {
    pub call_id: &'a str,
    pub tool: &'a str,
    pub input: &'a Value,
    pub output: &'a str,
    pub ok: Option<bool>,
    pub duration_ms: Option<u64>,
    pub parent: Option<&'a str>,
    pub files: Vec<FileDelta>,
    /// Pictures of the result, `{data, mime}` or `{path}`: the session keeps them as files.
    pub pictures: Vec<Value>,
}

pub(crate) fn tool_ended(out: &mut Outs, e: Ended<'_>) {
    out.push_back(Out::Pictured(
        RunEvent::ToolEnded {
            call_id: e.call_id.into(),
            tool: e.tool.into(),
            ok: e.ok,
            duration_ms: e.duration_ms,
            summary: summary_of(e.input),
            parent: e.parent.map(Into::into),
            files: e.files,
        },
        json!({ "output": cap(e.output) }),
        e.pictures,
    ));
}

/// The message `id` is complete. `last`: the turn's answer.
pub(crate) fn message(out: &mut Outs, id: String, text: String, last: bool) {
    out.push_back(Out::Event(RunEvent::Message {
        id,
        text,
        truncated: false,
        last,
        parent: None,
    }));
}

/// A file a call changed: its path relative to the worktree, and the line counts of the text it replaced and wrote,
/// where the call's input shows them.
pub(crate) fn delta(
    cwd: &Path,
    path: &str,
    op: FileOp,
    added: Option<&str>,
    removed: Option<&str>,
) -> FileDelta {
    let lines = |s: &str| u32::try_from(s.lines().count()).unwrap_or(u32::MAX);
    let path = Path::new(path)
        .strip_prefix(cwd)
        .map_or_else(|_| path.to_string(), |p| p.to_string_lossy().into_owned());
    FileDelta {
        path,
        op,
        added: added.map(lines),
        removed: removed.map(lines),
    }
}

/// The pictures among content blocks: claude's `source`, or `data` beside its type (omp, MCP).
pub(crate) fn pictures(content: &Value) -> Vec<Value> {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "image")
        .map(|b| {
            let held = if b["source"].is_object() {
                &b["source"]
            } else {
                b
            };
            let mime = held["media_type"].as_str().or(held["mimeType"].as_str());
            json!({"data": held["data"], "mime": mime})
        })
        .collect()
}

/// The line counts of a unified diff: (added, removed).
pub(crate) fn diff_counts(diff: &str) -> (u32, u32) {
    diff.lines().fold((0, 0), |(a, r), l| {
        if l.starts_with('+') && !l.starts_with("+++") {
            (a + 1, r)
        } else if l.starts_with('-') && !l.starts_with("---") {
            (a, r + 1)
        } else {
            (a, r)
        }
    })
}

/// `get(key)` as a `u64`, 0 when absent.
pub(crate) fn num(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// The string at `v`, empty when it is none.
pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
