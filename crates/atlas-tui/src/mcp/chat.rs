//! `atlas_chat_*`: the project chats over MCP, through `atlas chat --json` (hostd is above this crate). An agent reads,
//! sends, queues and stops; what changes a chat goes through the `agents: { chat }` policy and is audited. There is no
//! tool that answers a permission request, trusts a folder or changes a permission mode, and there must be none.

use std::path::Path;

use serde_json::{Value, json};

use super::tools::{ToolResult, opt_str};
use crate::control::Caller;
use crate::control::audit::{self, AuditEntry, Outcome};

/// The events `atlas_chat_read` returns unless `last` says otherwise.
const LAST: u64 = 100;

fn schema(required: &[&str], properties: Value) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

pub(super) fn schema_list() -> Value {
    schema(
        &[],
        json!({"cwd": {"type": "string", "description": "only the chats of this folder"}}),
    )
}

pub(super) fn schema_read() -> Value {
    schema(
        &["conversation"],
        json!({"conversation": {"type": "string", "description": "the chat's id, from atlas_chat_list"},"last": {"type": "integer", "description": "how many events, newest last (default 100)", "minimum": 1}}),
    )
}

pub(super) fn schema_models() -> Value {
    schema(
        &[],
        json!({"refresh": {"type": "boolean", "description": "ask the engines again"},
            "cwd": {"type": "string", "description": "a project's folder: its own settings of an engine count in `default`"}}),
    )
}

pub(super) fn schema_send() -> Value {
    schema(
        &["conversation", "text"],
        json!({"conversation": {"type": "string", "description": "the chat's id, from atlas_chat_list"},"text": {"type": "string", "description": "the message"},"client_id": {"type": "string", "description": "your id for this message: the same one is never sent twice"},"now": {"type": "boolean", "description": "add to the running turn, where the engine can"}}),
    )
}

pub(super) fn schema_tell() -> Value {
    schema(
        &["conversation", "helper", "text"],
        json!({"conversation": {"type": "string", "description": "the chat's id, from atlas_chat_list"},"helper": {"type": "string", "description": "the helper's id: that of its `child` event in atlas_chat_read"},"text": {"type": "string", "description": "the message"},"client_id": {"type": "string", "description": "your id for this message: the same one is never sent twice"}}),
    )
}

pub(super) fn schema_queue() -> Value {
    schema(
        &["conversation"],
        json!({"conversation": {"type": "string", "description": "the chat's id, from atlas_chat_list"},"op": {"type": "string", "description": "leave out to list", "enum": ["edit", "move", "remove", "resume"]},"client_id": {"type": "string", "description": "the waiting message"},"text": {"type": "string", "description": "its new text, for edit"},"place": {"type": "integer", "description": "its new place from 0, for move", "minimum": 0}}),
    )
}

pub(super) fn schema_stop() -> Value {
    schema(
        &["conversation"],
        json!({"conversation": {"type": "string", "description": "the chat's id, from atlas_chat_list"},"dry_run": {"type": "boolean", "description": "only say what would stop"}}),
    )
}

/// `atlas chat --json <args>`: what it printed, an error (`{"error": {code, message, args, next}}`) as the tool's.
async fn chat(args: &[&str]) -> ToolResult {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args(["chat", "--json"])
        .args(args)
        .env(atlas_core::lang::ENV, atlas_core::lang::DEFAULT)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("cannot run atlas: {e}"))?;
    let printed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(printed)
    } else if printed.is_empty() {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    } else {
        Err(printed)
    }
}

fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    opt_str(args, key)?.ok_or_else(|| format!("'{key}' is required"))
}

fn flag(args: &Value, key: &str) -> bool {
    args.get(key).and_then(Value::as_bool) == Some(true)
}

/// Run what changes a chat, after the project's `agents:` policy, and record it (never the message's text).
async fn act(root: &Path, args: &Value, caller: &Caller, tool: &str, argv: &[&str]) -> ToolResult {
    if !caller.is_agent() {
        return chat(argv).await;
    }
    let conversation = required(args, "conversation")?;
    let record = |result, detail: Option<String>| {
        let mut said = args.clone();
        if let Some(said) = said.as_object_mut() {
            said.remove("text");
        }
        audit::record(
            &crate::runtime::log_dir(root),
            &AuditEntry::new(caller, tool, conversation, &said, result, detail),
        );
    };
    // English: a program reads this.
    let (cfg, _) = atlas_config::load_or_detect_in(root, atlas_core::lang::DEFAULT)
        .map_err(|e| format!("{e:#}"))?;
    if let atlas_config::Verdict::Denied(msg) = cfg.agents.decide("chat", conversation, &[]) {
        record(Outcome::Denied, Some(msg.clone()));
        return Err(msg);
    }
    let result = chat(argv).await;
    match &result {
        Ok(_) => record(Outcome::Allowed, None),
        Err(e) => record(Outcome::Error, Some(e.clone())),
    }
    result
}

pub(super) async fn list(args: &Value) -> ToolResult {
    match opt_str(args, "cwd")? {
        Some(cwd) => chat(&["list", &format!("--cwd={cwd}")]).await,
        None => chat(&["list"]).await,
    }
}

pub(super) async fn read(args: &Value) -> ToolResult {
    let conversation = required(args, "conversation")?;
    let last = args.get("last").and_then(Value::as_u64).unwrap_or(LAST);
    let printed = chat(&["export", "--", conversation]).await?;
    let mut v: Value = serde_json::from_str(&printed).map_err(|e| e.to_string())?;
    if let Some(events) = v["events"].as_array_mut() {
        let cut = events
            .len()
            .saturating_sub(usize::try_from(last).unwrap_or(usize::MAX));
        if cut > 0 {
            events.drain(..cut);
            v["truncated"] = true.into();
        }
    }
    Ok(v.to_string())
}

pub(super) async fn models(args: &Value) -> ToolResult {
    let cwd = opt_str(args, "cwd")?.map(|c| format!("--cwd={c}"));
    let mut argv = vec!["models"];
    if flag(args, "refresh") {
        argv.push("--refresh");
    }
    argv.extend(cwd.as_deref());
    chat(&argv).await
}

pub(super) async fn send(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    let conversation = required(args, "conversation")?;
    let text = required(args, "text")?;
    // `-` is the command's "read the input", which here is closed.
    if text == "-" {
        return Err("'text' cannot be just '-'".into());
    }
    let id = opt_str(args, "client_id")?.map(|id| format!("--client-id={id}"));
    let mut argv = vec!["send"];
    argv.extend(id.as_deref());
    if flag(args, "now") {
        argv.push("--now");
    }
    argv.extend(["--", conversation, text]);
    act(root, args, caller, "chat_send", &argv).await
}

pub(super) async fn tell(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    let conversation = required(args, "conversation")?;
    let helper = required(args, "helper")?;
    let text = required(args, "text")?;
    // `-` is the command's "read the input", which here is closed.
    if text == "-" {
        return Err("'text' cannot be just '-'".into());
    }
    let id = opt_str(args, "client_id")?.map(|id| format!("--client-id={id}"));
    let mut argv = vec!["tell"];
    argv.extend(id.as_deref());
    argv.extend(["--", conversation, helper, text]);
    act(root, args, caller, "chat_tell", &argv).await
}

pub(super) async fn queue(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    let conversation = required(args, "conversation")?;
    let Some(op) = opt_str(args, "op")? else {
        return chat(&["queue", "--", conversation]).await;
    };
    let place = args
        .get("place")
        .and_then(Value::as_u64)
        .map(|p| p.to_string());
    let mut argv = vec!["queue", conversation];
    match op {
        "edit" => argv.extend([
            "--edit",
            required(args, "client_id")?,
            required(args, "text")?,
        ]),
        "move" => argv.extend([
            "--move",
            required(args, "client_id")?,
            place.as_deref().ok_or("'place' is required")?,
        ]),
        "remove" => argv.extend(["--remove", required(args, "client_id")?]),
        "resume" => argv.push("--resume"),
        other => return Err(format!("unknown op: {other}")),
    }
    // It ends up in a command line.
    if conversation.starts_with('-') {
        return Err("that is no conversation id".into());
    }
    act(root, args, caller, "chat_queue", &argv).await
}

pub(super) async fn stop(root: &Path, args: &Value, caller: &Caller) -> ToolResult {
    let conversation = required(args, "conversation")?;
    if flag(args, "dry_run") {
        return chat(&["stop", "--dry-run", "--", conversation]).await;
    }
    act(
        root,
        args,
        caller,
        "chat_stop",
        &["stop", "--", conversation],
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    // A project that says agents drive no chat: nothing is run, and the try is on record without the message's words.
    #[tokio::test]
    async fn an_agent_is_denied_by_the_projects_chat_policy_and_no_tool_answers() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("atlas.yaml"),
            "name: p\nservices: {}\nagents:\n  chat: deny\n",
        )
        .unwrap();
        let caller = Caller::agent(None, None);
        for (name, args) in [
            (
                "atlas_chat_send",
                json!({"conversation": "ab", "text": "secret words"}),
            ),
            (
                "atlas_chat_queue",
                json!({"conversation": "ab", "op": "resume"}),
            ),
            ("atlas_chat_stop", json!({"conversation": "ab"})),
        ] {
            let err = super::super::tools::call_with(dir.path(), name, &args, &caller)
                .await
                .unwrap_err();
            assert!(err.contains("denies agents chat"), "{name}: {err}");
        }
        let audit =
            std::fs::read_to_string(crate::runtime::log_dir(dir.path()).join("atlas-audit.log"))
                .unwrap();
        assert!(
            audit.contains("chat_send") && !audit.contains("secret words"),
            "{audit}"
        );
        for tool in super::super::tools::catalogue().as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            assert!(
                !["answer", "trust", "switch"]
                    .iter()
                    .any(|w| name.contains(w)),
                "{name}"
            );
        }
    }
}
