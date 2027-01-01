//! `atlas_agent*`: the other agents of this computer and messages to them, through `atlas agent --json` (hostd is
//! above this crate). hostd proves which agent sends from the process that calls, never from an argument, and there is
//! no tool that lets the talk start again once a person stopped it.

use serde_json::{Value, json};

use super::tools::{ToolResult, opt_str};

/// How long `atlas_agent_ask` waits for the answer unless `wait_seconds` says otherwise.
const WAIT: u64 = 120;

fn schema(required: &[&str], properties: Value) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

fn who() -> Value {
    json!({"type": "string", "description": "the agent's name, from atlas_agents"})
}

pub(super) fn schema_start() -> Value {
    schema(
        &["task"],
        json!({"engine": {"type": "string", "description": "the helper's engine: claude, codex, omp or opencode; may be left out with a role that says it"},
            "role": {"type": "string", "description": "a role of this repository (.atlas/agents/<name>.md)"},
            "task": {"type": "string", "description": "what the helper is to do, with all it needs to know: it does not see your conversation"},
            "name": {"type": "string", "description": "a name for it"},
            "model": {"type": "string", "description": "the model it uses"},
            "effort": {"type": "string", "description": "how hard it thinks"},
            "worktree": {"type": "boolean", "description": "work in a new worktree of the project"},
            "client_id": {"type": "string", "description": "your id for this helper: the same one is never started twice"}}),
    )
}

pub(super) async fn start(args: &Value) -> ToolResult {
    let (engine, task) = (opt_str(args, "engine")?, required(args, "task")?);
    let mut argv = vec!["start".to_string()];
    for (key, flag) in [
        ("name", "--name"),
        ("role", "--role"),
        ("model", "--model"),
        ("effort", "--effort"),
        ("client_id", "--client-id"),
    ] {
        if let Some(value) = opt_str(args, key)? {
            argv.push(format!("{flag}={value}"));
        }
    }
    if args.get("worktree").and_then(Value::as_bool) == Some(true) {
        argv.push("--worktree".into());
    }
    argv.push("--".into());
    argv.extend(engine.map(String::from));
    argv.push(task.into());
    atlas(&argv.iter().map(String::as_str).collect::<Vec<_>>()).await
}

pub(super) fn schema_send() -> Value {
    schema(
        &["to", "text"],
        json!({"to": who(), "text": {"type": "string", "description": "the message, 8 KB at most: more goes in a file whose path you send"}, "client_id": {"type": "string", "description": "your id for this message: the same one is never sent twice"}}),
    )
}

pub(super) fn schema_ask() -> Value {
    schema(
        &["to", "text"],
        json!({"to": who(), "text": {"type": "string", "description": "the question"}, "wait_seconds": {"type": "integer", "description": "how long to wait for the answer (default 120); 0 does not wait", "minimum": 0}, "client_id": {"type": "string", "description": "your id for this message"}}),
    )
}

pub(super) fn schema_reply() -> Value {
    schema(
        &["id", "text"],
        json!({"id": {"type": "string", "description": "the id of the message you answer"}, "text": {"type": "string", "description": "the answer"}}),
    )
}

pub(super) fn schema_read() -> Value {
    schema(&["who"], json!({"who": who()}))
}

fn required<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    opt_str(args, key)?.ok_or_else(|| format!("'{key}' is required"))
}

/// `atlas agent --json <args>`: what it printed, a refusal (`{ok: false, code, message, next}`) as the tool's error.
async fn atlas(args: &[&str]) -> ToolResult {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut cmd = tokio::process::Command::new(exe);
    atlas_core::sys::CommandExt::no_window(&mut cmd)
        .args(["agent", "--json"])
        .args(args)
        .env(atlas_core::lang::ENV, atlas_core::lang::DEFAULT)
        // What an MCP tool sends is an agent's, whatever started the server: never the person's.
        .env("ATLAS_AGENT", "mcp")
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

pub(super) async fn list() -> ToolResult {
    atlas(&["ls"]).await
}

pub(super) async fn send(args: &Value) -> ToolResult {
    let (to, text) = (required(args, "to")?, required(args, "text")?);
    let id = opt_str(args, "client_id")?.map(|id| format!("--client-id={id}"));
    let mut argv = vec!["send"];
    argv.extend(id.as_deref());
    argv.extend(["--", to, text]);
    atlas(&argv).await
}

pub(super) async fn ask(args: &Value) -> ToolResult {
    let (to, text) = (required(args, "to")?, required(args, "text")?);
    let id = opt_str(args, "client_id")?.map(|id| format!("--client-id={id}"));
    let wait = args
        .get("wait_seconds")
        .and_then(Value::as_u64)
        .unwrap_or(WAIT);
    let wait = format!("--wait={wait}");
    let mut argv = vec!["ask"];
    argv.extend(id.as_deref());
    if wait != "--wait=0" {
        argv.push(&wait);
    }
    argv.extend(["--", to, text]);
    atlas(&argv).await
}

pub(super) async fn reply(args: &Value) -> ToolResult {
    let (id, text) = (required(args, "id")?, required(args, "text")?);
    atlas(&["reply", "--", id, text]).await
}

pub(super) async fn read(args: &Value) -> ToolResult {
    atlas(&["read", "--", required(args, "who")?]).await
}
