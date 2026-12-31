//! The long lists of `atlas chat`: the sessions a person can go back to, and what `/` starts in a chat.

use std::path::Path;

use atlas_i18n::t;
use atlas_look::{Mark, Out};
use serde_json::{Value, json};

use super::fail::Fail;
use super::{Host, out, str_of};

fn session_row(out: Out, s: &Value) -> [String; 5] {
    let (mark, state) = match (s["open"]["in"].as_str(), str_of(&s["open"], "state")) {
        (Some(_), "waiting" | "blocked") => (Mark::Needs, t!("cmd_chat_session_waits")),
        (Some("chat"), _) | (Some(_), "working") => (Mark::Live, t!("cmd_chat_running")),
        (Some(_), _) => (Mark::Live, t!("cmd_chat_in_terminal")),
        (None, _) => (
            Mark::Off,
            crate::commands::say::ago(s["updated_ms"].as_u64().unwrap_or(0) / 1000),
        ),
    };
    let id = s["session_id"]
        .as_str()
        .unwrap_or(str_of(s, "conversation"));
    let mut folder = atlas_look::tilde(Path::new(str_of(s, "cwd")));
    if s["folder_gone"] == true {
        folder = format!("{folder} ({})", t!("cmd_chat_session_folder_gone"));
    }
    let title: String = str_of(s, "title").chars().take(60).collect();
    [
        format!("{} {}", out.mark(mark), out.strong(str_of(s, "agent"))),
        title,
        state,
        out.dim(id),
        folder,
    ]
}

pub(super) fn sessions(v: &Value) {
    let all = v["sessions"].as_array().map_or(&[][..], Vec::as_slice);
    if all.is_empty() {
        return out(&t!("cmd_chat_sessions_none"));
    }
    let look = Out::stdout();
    let rows: Vec<_> = all.iter().map(|s| session_row(look, s)).collect();
    for line in look.columns(2, &rows) {
        out(&line);
    }
    if v["more"] == true {
        out(&t!("cmd_chat_sessions_more"));
    }
    out(&t!("cmd_chat_sessions_next"));
}

/// `chat_commands` of a chat, or of an engine that is no chat's id; only those with every one of `words`.
pub(super) async fn menu(host: &Host, of: &str, words: &[String]) -> Result<Value, Fail> {
    let engine = atlas_core::agents::get(of).is_some();
    let key = if engine { "agent" } else { "conversation" };
    let mut v = host.call("chat_commands", json!({ (key): of })).await?;
    let words: Vec<_> = words.iter().map(|w| w.to_lowercase()).collect();
    if let Some(all) = v["commands"].as_array_mut() {
        all.retain(|c| {
            let text = format!("{} {}", str_of(c, "name"), str_of(c, "description")).to_lowercase();
            words.iter().all(|w| text.contains(w))
        });
    }
    Ok(v)
}

/// A row says the first sentence: some engines write a paragraph for the model.
fn command_row(look: Out, c: &Value) -> [String; 3] {
    let first = |text: &str| {
        let line = text.lines().next().unwrap_or_default();
        let end = line.find(". ").map_or(line.len(), |at| at + 1);
        line[..end].to_string()
    };
    let name = format!("/{}", str_of(c, "name"));
    [
        look.strong(&name),
        look.dim(str_of(c, "hint")),
        first(str_of(c, "description")),
    ]
}

/// The MCP servers of the engine, as `@mcp:<name>` names them, and how each stands where the engine says.
fn servers(look: Out, all: &[Value]) {
    if all.is_empty() {
        return;
    }
    out(&look.strong(&t!("cmd_chat_servers")));
    let row = |s: &Value| {
        let (mark, state) = match str_of(s, "state") {
            "on" => (Mark::Live, String::new()),
            "starting" => (Mark::Live, t!("cmd_chat_server_starting")),
            "sign_in" => (Mark::Needs, t!("cmd_chat_server_sign_in")),
            "failed" => (
                Mark::Needs,
                t!("cmd_chat_server_failed", why = str_of(s, "why")),
            ),
            "off" => (Mark::Off, t!("cmd_chat_server_off")),
            _ => (Mark::Off, String::new()),
        };
        let name = look.strong(&format!("@mcp:{}", str_of(s, "name")));
        [format!("{} {name}", look.mark(mark)), state]
    };
    let rows: Vec<_> = all.iter().map(row).collect();
    for line in look.columns(2, &rows) {
        out(&line);
    }
}

pub(super) fn commands(v: &Value) {
    let all = v["commands"].as_array().map_or(&[][..], Vec::as_slice);
    if all.is_empty() {
        out(&t!("cmd_chat_commands_none"));
    }
    let look = Out::stdout();
    let kinds = [
        ("command", t!("cmd_chat_commands_own")),
        ("skill", t!("cmd_chat_commands_skills")),
        ("prompt", t!("cmd_chat_commands_prompts")),
    ];
    for (kind, title) in kinds {
        let of: Vec<_> = all.iter().filter(|c| c["kind"] == kind).collect();
        if of.is_empty() {
            continue;
        }
        out(&look.strong(&title));
        let rows: Vec<_> = of.iter().map(|c| command_row(look, c)).collect();
        for line in look.columns(2, &rows) {
            out(&line);
        }
    }
    servers(look, v["servers"].as_array().map_or(&[][..], Vec::as_slice));
    if v["here"] != true {
        out(&t!("cmd_chat_commands_outside"));
    }
}
