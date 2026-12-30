//! Reading an ACP agent's frames: what a tool call is, what it acts on and what a diff changes.

use std::path::Path;

use serde_json::Value;

use super::driver::delta;
use crate::engine_events::{FileDelta, FileOp};

/// The agent's `toolCall` kinds as the tool names every client already knows.
pub(super) fn tool_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "read" => "read",
        "edit" | "delete" | "move" => "edit",
        "search" => "grep",
        "execute" => "bash",
        "fetch" => "webfetch",
        _ => return None,
    })
}

pub(super) fn texts(content: &[Value]) -> String {
    content
        .iter()
        .filter(|c| c["type"] == "content")
        .filter_map(|c| c["content"]["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn diffs(content: &[Value]) -> impl Iterator<Item = &Value> {
    content.iter().filter(|c| c["type"] == "diff")
}

/// The lines of `old` and of `new` that are not shared at either end: what a diff of two whole files changes.
pub(super) fn changed<'a>(old: &'a str, new: &'a str) -> (Vec<&'a str>, Vec<&'a str>) {
    let (old, new): (Vec<_>, Vec<_>) = (old.lines().collect(), new.lines().collect());
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    (
        old[head..old.len() - tail].to_vec(),
        new[head..new.len() - tail].to_vec(),
    )
}

/// What a call acts on, from what the agent gave: its raw input, else its diff, its location, its title.
pub(super) fn input_of(update: &Value, title: &str) -> Value {
    let mut input = match &update["rawInput"] {
        Value::Object(map) => map.clone(),
        _ => serde_json::Map::new(),
    };
    let content = update["content"].as_array().map_or(&[][..], Vec::as_slice);
    if let Some(diff) = diffs(content).next() {
        input.entry("file_path").or_insert(diff["path"].clone());
        if let Some(old) = diff["oldText"].as_str() {
            input.entry("old_string").or_insert(old.into());
        }
        input.entry("new_string").or_insert(diff["newText"].clone());
    }
    if let Some(path) = update["locations"][0]["path"].as_str()
        && !["file_path", "path", "command"]
            .iter()
            .any(|k| input.contains_key(*k))
    {
        input.insert("path".into(), path.into());
    }
    if !["file_path", "path", "command", "pattern", "url", "query"]
        .iter()
        .any(|k| input.contains_key(*k))
        && !title.is_empty()
    {
        input.entry("description").or_insert(title.into());
    }
    input.into()
}

pub(super) fn values(options: &Value) -> Vec<(String, String)> {
    options
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|o| match o["options"].as_array() {
            // A group of values.
            Some(group) => group.iter().collect::<Vec<_>>(),
            None => vec![o],
        })
        .filter_map(|o| {
            let value = o["value"].as_str()?;
            Some((value.into(), o["name"].as_str().unwrap_or(value).into()))
        })
        .collect()
}

/// A file a diff changes, its counts of the lines that differ.
pub(super) fn file(
    cwd: &Path,
    path: &str,
    new: bool,
    added: &[&str],
    removed: &[&str],
) -> FileDelta {
    let op = if new { FileOp::Added } else { FileOp::Edited };
    let mut d = delta(cwd, path, op, None, None);
    let count = |l: &[&str]| u32::try_from(l.len()).unwrap_or(u32::MAX);
    d.added = Some(count(added));
    d.removed = (!new).then(|| count(removed));
    d
}
