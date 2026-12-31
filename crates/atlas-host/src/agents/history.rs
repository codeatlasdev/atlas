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

use std::io::{BufRead, BufReader};

use serde_json::{Value, json};

use super::timeline::Timeline;

const TITLE_CHARS: usize = 80;
const NOTICE_CHARS: usize = 600;

/// Longest tool output kept per call; the phone shows a preview, the terminal has the rest.
const OUTPUT_CHARS: usize = 1500;
const THINKING_CHARS: usize = 4000;
pub(super) const COMPACTION_CHARS: usize = 400;

/// The conversation: `{items, messages, title, truncated}`, newest `limit` items, oldest first.
/// `messages` (`[{role, text}]`, user and assistant text only) is what phones before the
/// timeline read. omp's `async-result` (a subagent finished) becomes a `result` item and a
/// `compaction` a short `compaction` item; a tool call without an intent of its own takes
/// the one omp logged when it started it (`tool_execution_start`).
///
/// Streams the whole file and keeps every item: for a hand-over between chat and terminal, which counts them.
/// What answers a phone goes through `agents::serve`, which keeps the newest only.
pub fn read(path: &str, limit: usize) -> Result<Value, String> {
    let fail = |e: std::io::Error| format!("{path}: {e}");
    // tree-access: omp's session file of an agent the owner runs (a crewmate's hook cannot name one: hook_auth::scrub)
    let mut lines = BufReader::new(crate::fs::open_regular(path.as_ref()).map_err(fail)?);
    let mut t = Timeline::at(0);
    let mut line = Vec::new();
    loop {
        line.clear();
        if lines.read_until(b'\n', &mut line).map_err(fail)? == 0 {
            break;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&line) {
            t.add(&v, 0);
        }
    }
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

pub(super) fn push_message(m: &Value, out: &mut Timeline) {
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
pub(super) fn push_codex(p: &Value, out: &mut Timeline) {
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
pub(super) fn attach_result(item: &mut Value, content: &Value, error: bool) -> usize {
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
pub(super) fn clip(s: &str, max: usize) -> String {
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

/// What a person typed, as a name of one line: `None` for what a program put in the user's place (an engine's context, a
/// hook's notice, another agent's message).
pub(crate) fn typed(t: &str) -> Option<String> {
    let t = t.trim();
    if t.starts_with('<') || t.starts_with("# AGENTS.md") || classify_user(t)["kind"] != "user" {
        return None;
    }
    prompt_title(t)
}

/// A session title taken from the first prompt: one line, cut short.
fn prompt_title(t: &str) -> Option<String> {
    let line = t.lines().map(str::trim).find(|l| !l.is_empty())?;
    Some(clip(line, TITLE_CHARS))
}

/// omp's `advisor` custom message: one `advisor` item per note (`details.notes[]`, each with a
/// severity), else the text inside `<advisory severity="..">`.
pub(super) fn push_advisor(v: &Value, out: &mut Timeline) {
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
pub(crate) fn clean_title(t: &str) -> Option<String> {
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
    let n = crate::fs::open_regular(path.as_ref())
        .ok()?
        .read(&mut head)
        .ok()?;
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
    crate::fs::open_regular(path.as_ref())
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
pub(super) fn push_results(v: &Value, out: &mut Timeline) {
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
#[path = "history_tests.rs"]
mod tests;
