//! An agent's conversation, read from its session `.jsonl` (the path arrives in
//! `AgentStatus.session_file`), as a timeline the phone can render: user and assistant text,
//! the model's thinking, each tool call joined with its result, and the subagents a `task`
//! call started. Context injections and system entries are not part of it.
//!
//! omp writes `{"type":"message","message":{"role","content"}}` with `toolCall` blocks and
//! `toolResult` messages; Claude Code writes `{"type":"user"|"assistant","message":…}` with
//! `tool_use` blocks and `tool_result` blocks inside user messages. omp keeps the session
//! title as a `title` entry on the first line and each subagent's transcript next to the
//! session (`<session>/<Name>.jsonl`, its final report in `<Name>.md`).

use std::collections::{HashMap, VecDeque};

use serde_json::{Value, json};

const TITLE_CHARS: usize = 80;
const NOTICE_CHARS: usize = 600;

/// Longest tool output kept per call; the phone shows a preview, the terminal has the rest.
const OUTPUT_CHARS: usize = 1500;
const THINKING_CHARS: usize = 4000;
const COMPACTION_CHARS: usize = 400;

/// Items a [`Timeline`] keeps in memory: more than the most one reply asks for; older ones are read again by range.
const KEEP_ITEMS: usize = 1200;
const KEEP_BYTES: usize = 4 << 20;
/// One item in this many remembers where its line starts, for reading older ones.
const MARK: usize = 200;
/// Changes remembered, so a client some revisions behind still gets only what changed.
const LOG: usize = 128;
/// Intents still waiting for their call.
const PENDING_INTENTS: usize = 64;

struct Item {
    value: Value,
    bytes: usize,
}

/// A transcript as a conversation, fed one line at a time, holding its newest items only.
#[derive(Default)]
pub struct Timeline {
    items: VecDeque<Item>,
    /// The index of `items[0]` among all the items of the file.
    first: usize,
    bytes: usize,
    /// Tool call id → item index, to attach its result.
    calls: HashMap<String, usize>,
    /// `tool_execution_start` intents whose call has not been seen.
    intents: HashMap<String, String>,
    /// Item count before a line, and where the line starts.
    marks: Vec<(usize, u64)>,
    pub title: Option<String>,
    /// The lowest index changed since the last [`commit`](Self::commit).
    dirty: Option<usize>,
    /// Moves when items or the title change.
    pub version: u64,
    log: VecDeque<(u64, usize)>,
    /// Keep every item (reading a range).
    unbounded: bool,
}

impl Timeline {
    /// The number of items of the file so far.
    pub fn total(&self) -> usize {
        self.first + self.items.len()
    }

    /// Fold one line, which starts at byte `offset`.
    pub fn add(&mut self, v: &Value, offset: u64) {
        if !self.unbounded
            && self
                .marks
                .last()
                .is_none_or(|(n, _)| self.total() >= n + MARK)
        {
            self.marks.push((self.total(), offset));
        }
        match v["type"].as_str() {
            Some("title" | "title_change") => {
                if let Some(t) = clean_title(v["title"].as_str().unwrap_or_default()) {
                    self.retitle(&t);
                }
            }
            Some("session") => {
                if self.title.is_none()
                    && let Some(t) = clean_title(v["title"].as_str().unwrap_or_default())
                {
                    self.retitle(&t);
                }
            }
            Some("message" | "user" | "assistant") => push_message(&v["message"], self),
            Some("response_item") => push_codex(&v["payload"], self),
            Some("custom") if v["customType"] == "tool_execution_start" => {
                if let (Some(id), Some(i)) = (
                    v["data"]["toolCallId"].as_str(),
                    v["data"]["intent"].as_str(),
                ) {
                    self.intent(id, i);
                }
            }
            Some("custom_message") if v["customType"] == "async-result" => push_results(v, self),
            Some("custom_message") if v["customType"] == "advisor" => push_advisor(v, self),
            Some("compaction") => {
                let t = v["shortSummary"]
                    .as_str()
                    .or_else(|| v["summary"].as_str())
                    .unwrap_or_default()
                    .trim();
                self.push(json!({"kind": "compaction", "text": clip(t, COMPACTION_CHARS)}));
            }
            _ => {}
        }
    }

    pub fn retitle(&mut self, title: &str) {
        if self.title.as_deref() != Some(title) {
            self.title = Some(title.to_string());
            self.touch(self.total());
        }
    }

    fn touch(&mut self, index: usize) {
        self.dirty = Some(self.dirty.map_or(index, |d| d.min(index)));
    }

    fn push(&mut self, value: Value) {
        self.touch(self.total());
        let bytes = 120
            + ["text", "detail", "output", "intent", "agents"]
                .iter()
                .map(|k| match &value[*k] {
                    Value::String(s) => s.len(),
                    Value::Array(a) => a.len() * 500,
                    _ => 0,
                })
                .sum::<usize>();
        self.bytes += bytes;
        self.items.push_back(Item { value, bytes });
        while !self.unbounded
            && self.items.len() > 1
            && (self.items.len() > KEEP_ITEMS || self.bytes > KEEP_BYTES)
        {
            if let Some(old) = self.items.pop_front() {
                self.bytes -= old.bytes;
                if let Some(id) = old.value["id"].as_str() {
                    self.calls.remove(id);
                }
                self.first += 1;
            }
        }
    }

    /// Push a tool call, so its result and intent find it.
    fn call(&mut self, id: String, mut item: Value) {
        if let Some(i) = self.intents.remove(&id)
            && item["intent"].is_null()
        {
            item["intent"] = json!(i);
        }
        self.calls.insert(id, self.total());
        self.push(item);
    }

    fn item_of(&mut self, id: &str) -> Option<(usize, &mut Item)> {
        let index = *self.calls.get(id)?;
        let item = self.items.get_mut(index.checked_sub(self.first)?)?;
        Some((index, item))
    }

    fn intent(&mut self, id: &str, intent: &str) {
        match self.item_of(id) {
            Some((index, item)) => {
                if item.value["intent"].is_null() {
                    item.value["intent"] = json!(intent);
                    self.touch(index);
                }
            }
            None => {
                if self.intents.len() >= PENDING_INTENTS {
                    self.intents.clear();
                }
                self.intents.insert(id.to_string(), intent.to_string());
            }
        }
    }

    fn result(&mut self, id: &str, content: &Value, error: bool) {
        let Some((index, item)) = self.item_of(id) else {
            return;
        };
        let grew = attach_result(&mut item.value, content, error);
        item.bytes += grew;
        self.bytes += grew;
        self.touch(index);
    }

    /// Close a batch of lines: one new version when something changed.
    pub fn commit(&mut self) {
        let Some(from) = self.dirty.take() else {
            return;
        };
        self.version += 1;
        if self.log.len() == LOG {
            self.log.pop_front();
        }
        self.log.push_back((self.version, from));
    }

    /// The index from which items differ from what a client saw at `version`; `None` when that is too long ago.
    pub fn changed_since(&self, version: u64) -> Option<usize> {
        if version > self.version || self.log.front().is_some_and(|(v, _)| *v > version + 1) {
            return None;
        }
        Some(
            self.log
                .iter()
                .filter(|(v, _)| *v > version)
                .map(|(_, from)| *from)
                .min()
                .unwrap_or_else(|| self.total()),
        )
    }

    /// The items kept with an index of `from` or later, and the index of the first of them.
    pub fn since(&self, from: usize) -> (usize, impl DoubleEndedIterator<Item = &Value>) {
        let start = from.clamp(self.first, self.total());
        (
            start,
            self.items.range(start - self.first..).map(|i| &i.value),
        )
    }

    /// The last mark at or before item `index`: (item count there, byte offset).
    pub fn mark_before(&self, index: usize) -> (usize, u64) {
        self.marks
            .iter()
            .rev()
            .find(|(n, _)| *n <= index)
            .copied()
            .unwrap_or((0, 0))
    }

    /// A timeline that continues at item `first` and keeps all it is fed.
    pub fn at(first: usize) -> Self {
        Self {
            first,
            unbounded: true,
            ..Self::default()
        }
    }
}

/// The conversation: `{items, messages, title, truncated}`, newest `limit` items, oldest first.
/// `messages` (`[{role, text}]`, user and assistant text only) is what phones before the
/// timeline read. omp's `async-result` (a subagent finished) becomes a `result` item and a
/// `compaction` a short `compaction` item; a tool call without an intent of its own takes
/// the one omp logged when it started it (`tool_execution_start`).
///
/// Reads the file through to its end and returns its newest items (at most [`KEEP_ITEMS`]): for callers nobody
/// waits on. What answers a client goes through `agents::serve`.
pub fn read(path: &str, limit: usize) -> Result<Value, String> {
    let readers = super::reader::Readers::default();
    let file = std::path::Path::new(path);
    // tree-access: omp's session file of an agent the owner runs (a crewmate's hook cannot name one: hook_auth::scrub)
    let meta = std::fs::metadata(file).map_err(|e| format!("{path}: {e}"))?;
    let (entry, _) = readers
        .refresh(
            file,
            super::reader::Stat::of(&meta),
            true,
            &mut super::reader::Budget::all(),
        )
        .map_err(|e| format!("{path}: {e}"))?;
    let entry = entry.lock();
    let Some(t) = &entry.timeline else {
        return Err(format!("{path}: not read"));
    };
    // No title entry yet: the first thing the user typed, never an injected block.
    let title = t.title.clone().or_else(|| first_prompt_title(path));
    let (start, items) = t.since(t.total().saturating_sub(limit));
    let items: Vec<Value> = items.cloned().collect();
    Ok(
        json!({"items": items, "messages": messages(&items), "title": title, "truncated": start > 0}),
    )
}

/// `[{role, text}]` of the user and assistant items.
pub(crate) fn messages(items: &[Value]) -> Vec<Value> {
    items
        .iter()
        .filter(|i| matches!(i["kind"].as_str(), Some("user" | "assistant")))
        .map(|i| json!({"role": i["kind"], "text": i["text"]}))
        .collect()
}

fn push_message(m: &Value, out: &mut Timeline) {
    let role = m["role"].as_str().unwrap_or_default();
    match role {
        "toolResult" => {
            let id = m["toolCallId"].as_str().unwrap_or_default();
            out.result(id, &m["content"], m["isError"] == true);
        }
        "user" | "assistant" => {
            let mut text = Vec::new();
            let flush = |text: &mut Vec<String>, out: &mut Timeline| {
                let t = text.join("\n").trim().to_string();
                text.clear();
                if t.is_empty() {
                    return;
                }
                if role == "user" {
                    out.push(classify_user(&t));
                } else {
                    out.push(json!({"kind": role, "text": t}));
                }
            };
            let blocks = match &m["content"] {
                Value::String(s) => vec![json!({"type": "text", "text": s})],
                Value::Array(a) => a.clone(),
                _ => Vec::new(),
            };
            for b in &blocks {
                match b["type"].as_str() {
                    Some("text") => text.push(b["text"].as_str().unwrap_or_default().to_string()),
                    Some("thinking") => {
                        let t = b["thinking"].as_str().unwrap_or_default().trim();
                        if !t.is_empty() {
                            flush(&mut text, out);
                            out.push(json!({"kind": "thinking", "text": clip(t, THINKING_CHARS)}));
                        }
                    }
                    Some("toolCall" | "tool_use") => {
                        flush(&mut text, out);
                        let args = if b["arguments"].is_null() {
                            &b["input"]
                        } else {
                            &b["arguments"]
                        };
                        let id = b["id"].as_str().unwrap_or_default().to_string();
                        let item = tool_item(
                            &id,
                            b["name"].as_str().unwrap_or("tool"),
                            args,
                            b["intent"].as_str(),
                        );
                        out.call(id, item);
                    }
                    Some("tool_result") => {
                        let id = b["tool_use_id"].as_str().unwrap_or_default();
                        out.result(id, &b["content"], b["is_error"] == true);
                    }
                    _ => {}
                }
            }
            flush(&mut text, out);
        }
        _ => {}
    }
}

/// Codex's rollout (`~/.codex/sessions/…/rollout-*.jsonl`): `response_item` payloads.
/// User messages that are context (`<environment_context>`, `<user_instructions>`, AGENTS.md)
/// start with a tag and are not turns; developer messages never are.
fn push_codex(p: &Value, out: &mut Timeline) {
    match p["type"].as_str() {
        Some("message") => {
            let role = p["role"].as_str().unwrap_or_default();
            if role != "user" && role != "assistant" {
                return;
            }
            let text = p["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let text = text.trim();
            if text.is_empty()
                || (role == "user" && (text.starts_with('<') || text.starts_with("# AGENTS.md")))
            {
                return;
            }
            out.push(json!({"kind": role, "text": text}));
        }
        Some("reasoning") => {
            let t = p["summary"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if !t.trim().is_empty() {
                out.push(json!({"kind": "thinking", "text": clip(t.trim(), THINKING_CHARS)}));
            }
        }
        Some("function_call" | "custom_tool_call" | "local_shell_call") => {
            let id = p["call_id"].as_str().unwrap_or_default().to_string();
            // `arguments` is a JSON string; `input` (custom tools) is free text.
            let args = match p["arguments"].as_str().map(serde_json::from_str::<Value>) {
                Some(Ok(v)) => v,
                _ => json!({"command": p["input"].as_str().or(p["arguments"].as_str())
                    .map(|s| clip(s, 300))}),
            };
            let args = match &args["cmd"] {
                Value::String(c) => json!({"command": c}),
                Value::Array(a) => {
                    json!({"command": a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")})
                }
                _ => args,
            };
            let item = tool_item(&id, p["name"].as_str().unwrap_or("shell"), &args, None);
            out.call(id, item);
        }
        Some("function_call_output" | "custom_tool_call_output") => {
            let id = p["call_id"].as_str().unwrap_or_default();
            let output = match &p["output"] {
                Value::String(s) => serde_json::from_str::<Value>(s)
                    .ok()
                    .and_then(|v| v["output"].as_str().map(str::to_string))
                    .map_or_else(|| p["output"].clone(), Value::String),
                other => other.clone(),
            };
            out.result(id, &output, false);
        }
        _ => {}
    }
}

/// One tool call: `{kind: tool, id, name, intent, detail, status: running}`; a `task` call
/// also lists the subagents it starts (`agents: [{name, agent, task}]`).
fn tool_item(id: &str, name: &str, args: &Value, intent: Option<&str>) -> Value {
    let intent = intent.or_else(|| args["i"].as_str()).map(str::to_string);
    let detail = [
        "command",
        "path",
        "pattern",
        "query",
        "url",
        "file_path",
        "description",
    ]
    .iter()
    .find_map(|k| args[*k].as_str())
    .map(|s| clip(s.trim(), 300));
    let mut item = json!({"kind": "tool", "id": id, "name": name, "intent": intent,
                          "detail": detail, "status": "running"});
    if (name == "task" || name == "Task")
        && let Some(tasks) = args["tasks"].as_array()
    {
        item["agents"] = tasks
            .iter()
            .map(|t| {
                json!({"name": t["name"], "agent": t["agent"],
                       "task": clip(t["task"].as_str().unwrap_or_default().trim(), 400)})
            })
            .collect();
    }
    item
}

/// Join a result to its call; returns how many bytes the item grew by.
fn attach_result(item: &mut Value, content: &Value, error: bool) -> usize {
    item["status"] = json!(if error { "error" } else { "ok" });
    let out = text_of(content);
    let out = out.trim();
    if out.is_empty() {
        return 0;
    }
    let out = clip(out, OUTPUT_CHARS);
    let bytes = out.len();
    item["output"] = json!(out);
    bytes
}

/// `s` cut to `max` chars, with `…` when cut.
fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// Text of a message `content` (string or blocks).
pub fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// `value` of attribute `name` in an opening tag (`from="parent"`).
fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!(" {name}=\"");
    let from = tag.find(&key)? + key.len();
    let to = tag[from..].find('"')?;
    Some(tag[from..from + to].to_string())
}

/// `Some((from, agent, text))` when `t` is an omp IRC message: `<irc from=".." agent="..">…</irc>`,
/// optionally behind the `[Wait interrupted by message]` marker omp prepends when it woke the
/// turn. Anything around the block means the user typed it: not IRC.
fn parse_irc(t: &str) -> Option<(String, String, String)> {
    let t = t.trim();
    let t = t
        .strip_prefix("[Wait interrupted by message]")
        .unwrap_or(t)
        .trim_start();
    let rest = t.strip_prefix("<irc")?;
    let open_end = rest.find('>')?;
    let tag = &rest[..open_end];
    let body = rest[open_end + 1..].strip_suffix("</irc>")?;
    Some((
        attr(tag, "from").unwrap_or_default(),
        attr(tag, "agent").unwrap_or_default(),
        body.trim().to_string(),
    ))
}

/// Text of an injected `<system-notice>`/`<system-injection>`/`<system-reminder>` block, tags
/// stripped; `None` when `t` is not one.
fn parse_notice(t: &str) -> Option<String> {
    let t = t.trim();
    for tag in ["system-notice", "system-injection", "system-reminder"] {
        if let Some(rest) = t.strip_prefix(&format!("<{tag}>")) {
            let body = rest.split(&format!("</{tag}>")).next().unwrap_or(rest);
            return Some(clip(body.trim(), NOTICE_CHARS));
        }
    }
    None
}

/// A user message as the timeline shows it: an IRC card, a notice card, or what the user typed.
fn classify_user(t: &str) -> Value {
    if let Some((from, agent, text)) = parse_irc(t) {
        return json!({"kind": "irc", "from": from, "agent": agent, "text": text});
    }
    if let Some(text) = parse_notice(t) {
        return json!({"kind": "notice", "text": text});
    }
    json!({"kind": "user", "text": t})
}

/// A session title taken from the first prompt: one line, cut short.
fn prompt_title(t: &str) -> Option<String> {
    let line = t.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(clip(line, TITLE_CHARS))
}

/// omp's `advisor` custom message: one `advisor` item per note (`details.notes[]`, each with a
/// severity), else the text inside `<advisory severity="..">`.
fn push_advisor(v: &Value, out: &mut Timeline) {
    let notes = v["details"]["notes"].as_array();
    if let Some(notes) = notes.filter(|n| !n.is_empty()) {
        for n in notes {
            let text = n["note"].as_str().unwrap_or_default().trim();
            if !text.is_empty() {
                out.push(json!({"kind": "advisor",
                    "severity": n["severity"].as_str().unwrap_or("note"),
                    "text": clip(text, NOTICE_CHARS)}));
            }
        }
        return;
    }
    let content = v["content"].as_str().unwrap_or_default();
    let Some(start) = content.find("<advisory") else {
        return;
    };
    let rest = &content[start + "<advisory".len()..];
    let Some(open_end) = rest.find('>') else {
        return;
    };
    let severity = attr(&rest[..open_end], "severity").unwrap_or_else(|| "note".into());
    let body = rest[open_end + 1..]
        .split("</advisory>")
        .next()
        .unwrap_or_default()
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let body = body.trim();
    if !body.is_empty() {
        out.push(
            json!({"kind": "advisor", "severity": severity, "text": clip(body, NOTICE_CHARS)}),
        );
    }
}

/// A title without the leading icon glyphs omp puts in it (private-use code points).
fn clean_title(t: &str) -> Option<String> {
    let t = t
        .trim_start_matches(|c: char| {
            c.is_whitespace() || ('\u{e000}'..='\u{f8ff}').contains(&c) || c >= '\u{f0000}'
        })
        .trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// The session's title, read from the head of the file where omp keeps it (rewritten in
/// place), so a list can name an agent without reading its whole transcript.
pub fn title(path: &str) -> Option<String> {
    use std::io::Read;
    let mut head = vec![0; 8192];
    // tree-access: omp's session file of an agent the owner runs (a crewmate's hook cannot name one: hook_auth::scrub)
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let head: Vec<Value> = String::from_utf8_lossy(&head[..n])
        .lines()
        .take(4)
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .collect();
    let named = |kind: &str, key: &str| {
        head.iter()
            .find(|v| v["type"] == kind)
            .and_then(|v| clean_title(v[key].as_str()?))
    };
    named("title", "title")
        .or_else(|| named("session", "title"))
        .or_else(|| first_prompt_title(path))
}

/// The first thing the user typed in the transcript, as a one-line title: never an injected
/// block (irc, notice, attachment, context) and never the assignment omp gives a subagent.
/// Reads at most the first 256 KiB: the opening prompt is always there.
pub(crate) fn first_prompt_title(path: &str) -> Option<String> {
    use std::io::Read;
    let mut buf = Vec::new();
    // tree-access: omp's session file of an agent the owner runs (a crewmate's hook cannot name one: hook_auth::scrub)
    std::fs::File::open(path)
        .ok()?
        .take(256 * 1024)
        .read_to_end(&mut buf)
        .ok()?;
    let text = String::from_utf8_lossy(&buf);
    // A cut last line is not JSON and is skipped by the parse.
    let is_sub = text
        .lines()
        .take(8)
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .any(|v| {
            v["type"] == "session_init"
                || v["role"]
                    .as_str()
                    .is_some_and(|r| r.starts_with("subagent:"))
        });
    if is_sub {
        return None;
    }
    text.lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|v| v["message"]["role"] == "user")
        .find_map(|v| {
            let t = text_of(&v["message"]["content"]);
            match classify_user(&t) {
                c if c["kind"] == "user" => prompt_title(c["text"].as_str()?),
                _ => None,
            }
        })
}

/// omp's `async-result`: one `result` item per finished task, `{id, status, duration}`
/// (`duration` as omp wrote it, `27m20s`; a bare `details.jobs[]` entry carries ms).
fn push_results(v: &Value, out: &mut Timeline) {
    let text = v["content"].as_str().unwrap_or_default();
    let from_text = super::tree::task_results(text);
    if !from_text.is_empty() {
        for (id, status, duration) in from_text {
            out.push(json!({"kind": "result", "id": id, "status": status, "duration": duration}));
        }
        return;
    }
    for j in v["details"]["jobs"].as_array().into_iter().flatten() {
        if j["type"] == "task"
            && let (Some(id), Some(status)) = (j["jobId"].as_str(), j["status"].as_str())
        {
            let duration = j["durationMs"].as_u64().map(|ms| format!("{}s", ms / 1000));
            out.push(json!({"kind": "result", "id": id, "status": status, "duration": duration}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(lines: &[String]) -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        std::fs::write(&p, lines.join("\n")).unwrap();
        let p = p.to_string_lossy().into_owned();
        (dir, p)
    }

    fn msg(kind: &str, role: &str, content: Value) -> String {
        json!({"type": kind, "message": {"role": role, "content": content}}).to_string()
    }

    fn kinds(v: &Value) -> Vec<String> {
        v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["kind"].as_str().unwrap().to_string())
            .collect()
    }

    /// Older phones read `messages`: still only user and assistant text, in both formats.
    #[test]
    fn messages_keep_user_and_assistant_text_only_in_both_session_formats() {
        let (_d, p) = session(&[
            json!({"type": "session", "id": "x"}).to_string(),
            msg("message", "user", json!("oi")),
            msg("message", "toolResult", json!("ls output")),
            msg(
                "message",
                "assistant",
                json!([{"type": "toolCall", "id": "c", "name": "bash", "arguments": {}}]),
            ),
            msg(
                "message",
                "assistant",
                json!([{"type": "text", "text": "oi do Mac"}]),
            ),
            json!({"type": "custom_message", "content": "atlas dev is RUNNING"}).to_string(),
            "not json".to_string(),
            msg("user", "user", json!([{"type": "text", "text": "lista"}])),
            msg(
                "assistant",
                "assistant",
                json!([{"type": "text", "text": "- api"}, {"type": "text", "text": "- web"}]),
            ),
        ]);
        let v = read(&p, 200).unwrap();
        let got: Vec<(&str, &str)> = v["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| (x["role"].as_str().unwrap(), x["text"].as_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            [
                ("user", "oi"),
                ("assistant", "oi do Mac"),
                ("user", "lista"),
                ("assistant", "- api\n- web")
            ]
        );
    }

    /// The phone shows what the agent is doing: each tool call with its intent, joined to
    /// its result by id (omp `toolResult` messages and Claude `tool_result` blocks), an
    /// error flagged, and a call still without a result shown as running.
    #[test]
    fn tool_calls_carry_intent_and_their_result_in_both_formats() {
        let (_d, p) = session(&[
            msg("message", "assistant", json!([
                {"type": "thinking", "thinking": "plan it"},
                {"type": "text", "text": "Vou olhar."},
                {"type": "toolCall", "id": "a", "name": "bash", "intent": "Listing files", "arguments": {"command": "ls -la"}},
                {"type": "toolCall", "id": "b", "name": "read", "arguments": {"path": "x.rs", "i": "Reading x"}},
            ])),
            json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "b", "isError": true,
                   "content": [{"type": "text", "text": "no such file"}]}}).to_string(),
            msg("assistant", "assistant", json!([{"type": "tool_use", "id": "c", "name": "Grep", "input": {"pattern": "fn main"}}])),
            msg("user", "user", json!([{"type": "tool_result", "tool_use_id": "c", "content": "src/main.rs:1"}])),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(kinds(&v), ["thinking", "assistant", "tool", "tool", "tool"]);
        let it = &v["items"];
        assert_eq!(
            (
                it[2]["intent"].as_str(),
                it[2]["detail"].as_str(),
                it[2]["status"].as_str()
            ),
            (Some("Listing files"), Some("ls -la"), Some("running"))
        );
        assert_eq!(
            (
                it[3]["intent"].as_str(),
                it[3]["status"].as_str(),
                it[3]["output"].as_str()
            ),
            (Some("Reading x"), Some("error"), Some("no such file"))
        );
        assert_eq!(
            (
                it[4]["detail"].as_str(),
                it[4]["status"].as_str(),
                it[4]["output"].as_str()
            ),
            (Some("fn main"), Some("ok"), Some("src/main.rs:1"))
        );
        // A Claude tool result is a user message, but never a user turn.
        assert_eq!(v["messages"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_task_call_lists_its_subagents() {
        let (_d, p) = session(&[msg(
            "message",
            "assistant",
            json!([{"type": "toolCall", "id": "t", "name": "task",
            "arguments": {"tasks": [{"name": "HostScout", "agent": "scout", "task": "map hostd"}, {"name": "UiFix", "task": "edit"}]}}]),
        )]);
        let v = read(&p, 200).unwrap();
        let agents = v["items"][0]["agents"].as_array().unwrap();
        assert_eq!(agents.len(), 2);
        assert_eq!(
            (
                agents[0]["name"].as_str(),
                agents[0]["agent"].as_str(),
                agents[0]["task"].as_str()
            ),
            (Some("HostScout"), Some("scout"), Some("map hostd"))
        );
    }

    /// Codex rollouts: context messages are not turns, function calls join their output.
    #[test]
    fn codex_rollout_becomes_a_timeline() {
        let ri = |p: Value| json!({"type": "response_item", "payload": p}).to_string();
        let (_d, p) = session(&[
            ri(
                json!({"type": "message", "role": "developer", "content": [{"type": "input_text", "text": "rules"}]}),
            ),
            ri(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<environment_context>x"}]}),
            ),
            ri(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "roda os testes"}]}),
            ),
            ri(
                json!({"type": "reasoning", "summary": [{"type": "summary_text", "text": "run cargo"}]}),
            ),
            ri(
                json!({"type": "function_call", "call_id": "c1", "name": "shell", "arguments": "{\"cmd\":[\"cargo\",\"test\"]}"}),
            ),
            ri(
                json!({"type": "function_call_output", "call_id": "c1", "output": "{\"output\":\"ok 3 passed\"}"}),
            ),
            ri(
                json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "Passou."}]}),
            ),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(kinds(&v), ["user", "thinking", "tool", "assistant"]);
        let t = &v["items"][2];
        assert_eq!(
            (
                t["detail"].as_str(),
                t["status"].as_str(),
                t["output"].as_str()
            ),
            (Some("cargo test"), Some("ok"), Some("ok 3 passed"))
        );
    }

    /// A long tool output never ships whole to the phone.
    #[test]
    fn long_output_is_clipped_on_a_char_boundary() {
        let big = "é".repeat(OUTPUT_CHARS + 10);
        let (_d, p) = session(&[
            msg("message", "assistant", json!([{"type": "toolCall", "id": "a", "name": "bash", "arguments": {}}])),
            json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "a", "content": big}}).to_string(),
        ]);
        let out = read(&p, 200).unwrap()["items"][0]["output"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(out.chars().count(), OUTPUT_CHARS + 1);
        assert!(out.ends_with('…'));
    }

    /// omp rewrites the title line in place; the last title wins and its icon glyph goes.
    #[test]
    fn title_is_read_without_its_icon_and_empty_titles_are_none() {
        let (_d, p) = session(&[
            json!({"type": "title", "title": "\u{f011c} MOBILE: Improve omp agents"}).to_string(),
            msg("message", "user", json!("oi")),
        ]);
        assert_eq!(title(&p).as_deref(), Some("MOBILE: Improve omp agents"));
        assert_eq!(read(&p, 10).unwrap()["title"], "MOBILE: Improve omp agents");
        let (_d2, p2) = session(&[json!({"type": "title", "title": ""}).to_string()]);
        assert_eq!(title(&p2), None);
        assert_eq!(title("/nope.jsonl"), None);
    }

    #[test]
    fn limit_keeps_the_newest_items_and_says_so() {
        let lines: Vec<String> = (0..10)
            .map(|i| msg("message", "user", json!(format!("m{i}"))))
            .collect();
        let (_d, p) = session(&lines);
        let v = read(&p, 3).unwrap();
        assert_eq!(v["truncated"], true);
        let texts: Vec<&str> = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["text"].as_str().unwrap())
            .collect();
        assert_eq!(texts, ["m7", "m8", "m9"]);
        assert!(read("/nope/missing.jsonl", 3).is_err());
    }

    /// Subagents are listed from the session dir: a report means done, a fresh transcript
    /// A subagent that ended shows in its parent's timeline as a `result`, whether omp wrote
    /// the `<task-result>` wrapper or only the `details.jobs[]` entry; a bash job is not one.
    #[test]
    fn async_results_become_result_items() {
        let (_d, p) = session(&[
            json!({"type": "custom_message", "customType": "async-result",
                   "content": "<system-notice>\nBackground job Scout has completed.\n<task-result id=\"Scout\" agent=\"scout\" status=\"completed\" duration=\"27m20s\">\n<output>x</output>"})
            .to_string(),
            json!({"type": "custom_message", "customType": "async-result", "content": "done",
                   "details": {"jobs": [
                       {"jobId": "Fixer", "type": "task", "status": "failed", "durationMs": 4200},
                       {"jobId": "bg_240", "type": "bash", "status": "completed", "durationMs": 9}]}})
            .to_string(),
            json!({"type": "custom_message", "customType": "atlas-context", "content": "ctx"}).to_string(),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(kinds(&v), ["result", "result"]);
        let it = &v["items"];
        assert_eq!(
            (
                it[0]["id"].as_str(),
                it[0]["status"].as_str(),
                it[0]["duration"].as_str()
            ),
            (Some("Scout"), Some("completed"), Some("27m20s"))
        );
        assert_eq!(
            (
                it[1]["id"].as_str(),
                it[1]["status"].as_str(),
                it[1]["duration"].as_str()
            ),
            (Some("Fixer"), Some("failed"), Some("4s"))
        );
        assert!(v["messages"].as_array().unwrap().is_empty());
    }

    #[test]
    fn a_compaction_becomes_a_short_item() {
        let (_d, p) = session(&[
            json!({"type": "compaction", "summary": "long long summary", "shortSummary": "Mapped hostd",
                   "firstKeptEntryId": "a", "tokensBefore": 9000})
            .to_string(),
            json!({"type": "compaction", "summary": "only the long one"}).to_string(),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(kinds(&v), ["compaction", "compaction"]);
        assert_eq!(v["items"][0]["text"], "Mapped hostd");
        assert_eq!(v["items"][1]["text"], "only the long one");
    }

    /// omp logs the intent of a call in `tool_execution_start`, after the call itself.
    #[test]
    fn a_tool_without_an_intent_takes_the_one_omp_logged_at_start() {
        let (_d, p) = session(&[
            msg(
                "message",
                "assistant",
                json!([
                    {"type": "toolCall", "id": "a", "name": "bash", "arguments": {"command": "ls"}},
                    {"type": "toolCall", "id": "b", "name": "read", "intent": "Own intent", "arguments": {"path": "x"}},
                ]),
            ),
            json!({"type": "custom", "customType": "tool_execution_start",
                   "data": {"toolCallId": "a", "toolName": "bash", "intent": "Listing files"}})
            .to_string(),
            json!({"type": "custom", "customType": "tool_execution_start",
                   "data": {"toolCallId": "b", "toolName": "read", "intent": "Logged intent"}})
            .to_string(),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(v["items"][0]["intent"], "Listing files");
        assert_eq!(v["items"][1]["intent"], "Own intent");
    }

    /// omp wakes a turn with a peer's message as a user turn: `<irc from agent>` behind an
    /// optional marker. It is a card, never what the user typed; text around it is typed.
    #[test]
    fn irc_user_turns_become_irc_items() {
        let irc = "[Wait interrupted by message]\n<irc from=\"parent\" agent=\"Main\">\nFYI: use SCORE_TIER_LABEL\n</irc>";
        let plain = "<irc from=\"Scout\" agent=\"Scout\">pong</irc>";
        let typed = "olha <irc from=\"x\" agent=\"y\">isso</irc> aqui";
        let (_d, p) = session(&[
            msg("message", "user", json!(irc)),
            msg("message", "user", json!([{"type": "text", "text": plain}])),
            msg("message", "user", json!(typed)),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(kinds(&v), ["irc", "irc", "user"]);
        let it = &v["items"];
        assert_eq!(
            (
                it[0]["from"].as_str(),
                it[0]["agent"].as_str(),
                it[0]["text"].as_str()
            ),
            (
                Some("parent"),
                Some("Main"),
                Some("FYI: use SCORE_TIER_LABEL")
            )
        );
        assert_eq!(
            (it[1]["from"].as_str(), it[1]["text"].as_str()),
            (Some("Scout"), Some("pong"))
        );
        assert_eq!(it[2]["text"], typed);
        // Older phones read `messages`: only the typed turn is a user message there.
        assert_eq!(v["messages"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn injected_system_blocks_become_notice_items() {
        let (_d, p) = session(&[
            msg(
                "message",
                "user",
                json!("<system-notice>\nBackground job X has completed.\n</system-notice>"),
            ),
            msg(
                "message",
                "user",
                json!([{"type": "text", "text": "<system-reminder>Plan mode is on</system-reminder>"}]),
            ),
            msg("message", "user", json!("oi")),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(kinds(&v), ["notice", "notice", "user"]);
        assert_eq!(v["items"][0]["text"], "Background job X has completed.");
        assert_eq!(v["items"][1]["text"], "Plan mode is on");
    }

    /// omp's advisor note carries a severity per note; without `details`, the tag has it.
    #[test]
    fn advisor_messages_carry_severity_and_unescaped_text() {
        let (_d, p) = session(&[
            json!({"type": "custom_message", "customType": "advisor", "content": "x",
                   "details": {"notes": [{"note": "Ask the user first", "severity": "blocker"},
                                         {"note": "Nit: naming", "severity": "nit"}]}})
            .to_string(),
            json!({"type": "custom_message", "customType": "advisor",
                   "content": "review...\n<advisory severity=\"concern\" turns_ago=\"6\" guidance=\"weigh\">\nrun `a &amp;&amp; b`\n</advisory>"})
            .to_string(),
            json!({"type": "custom_message", "customType": "advisor", "content": "no tag"}).to_string(),
        ]);
        let v = read(&p, 200).unwrap();
        assert_eq!(kinds(&v), ["advisor", "advisor", "advisor"]);
        let it = &v["items"];
        assert_eq!(
            (it[0]["severity"].as_str(), it[0]["text"].as_str()),
            (Some("blocker"), Some("Ask the user first"))
        );
        assert_eq!(it[1]["severity"], "nit");
        assert_eq!(
            (it[2]["severity"].as_str(), it[2]["text"].as_str()),
            (Some("concern"), Some("run `a && b`"))
        );
    }

    /// The root's title: omp's slot, else the session header, else the first real prompt;
    /// never an irc/notice turn, never the assignment of a subagent transcript.
    #[test]
    fn title_falls_back_to_the_first_real_prompt_never_an_injection_or_an_assignment() {
        let (_d, p) = session(&[
            json!({"type": "title", "title": ""}).to_string(),
            json!({"type": "session", "id": "x"}).to_string(),
            msg(
                "message",
                "user",
                json!("<system-notice>boot</system-notice>"),
            ),
            msg(
                "message",
                "user",
                json!("<irc from=\"parent\" agent=\"Main\">psst</irc>"),
            ),
            msg(
                "message",
                "user",
                json!("  \nCorrige o sheet\nmais detalhes"),
            ),
        ]);
        assert_eq!(title(&p).as_deref(), Some("Corrige o sheet"));
        assert_eq!(read(&p, 10).unwrap()["title"], "Corrige o sheet");
        let long = "a".repeat(200);
        let (_d2, p2) = session(&[msg("message", "user", json!(long))]);
        assert_eq!(title(&p2).unwrap().chars().count(), TITLE_CHARS + 1);
        // A session header title wins over the prompt.
        let (_d3, p3) = session(&[
            json!({"type": "session", "id": "x", "title": "From header"}).to_string(),
            msg("message", "user", json!("prompt")),
        ]);
        assert_eq!(title(&p3).as_deref(), Some("From header"));
        // A subagent transcript's first user turn is its assignment: no title.
        let (_d4, p4) = session(&[
            json!({"type": "session", "id": "x", "parentSession": "/p.jsonl"}).to_string(),
            json!({"type": "session_init", "agent": "task", "task": "Complete assignment"})
                .to_string(),
            msg(
                "message",
                "user",
                json!("Complete assignment thoroughly: do X"),
            ),
        ]);
        assert_eq!(title(&p4), None);
        assert_eq!(read(&p4, 10).unwrap()["title"], Value::Null);
    }
}
