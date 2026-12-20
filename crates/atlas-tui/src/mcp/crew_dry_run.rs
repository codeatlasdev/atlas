//! The MCP tool `atlas_crew_dry_run` (R11, #708): the owner's coding agent rehearses a policy or trigger edit it just wrote
//! against a recorded Crew task before the owner applies it. It runs `atlas crew dry-run --json` of this same binary, so
//! the tool is the command line: it reads the hostd directory, starts no agent and no process of the crew's, spends nothing
//! and writes nothing in the hostd directory. This server is the owner's; a crewmate's own tools come from hostd's server
//! (`atlas mcp --crewmate`) and never list it.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::tools::{ToolResult, opt_str};

pub(super) fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "crewmate": {"type": "string", "description": "The crewmate's id."},
            "replay": {"type": "string", "description": "A recording of a real turn: `task:<id>[:<turn>]` (see `atlas crew replays <crewmate>`), or the path of a replay file."},
            "policy": {"type": "array", "items": {"type": "object"}, "description": "The change to try: each item has the arguments of `crew_policy_set` (`scope`, `id?`, `rules?`, `budget?`, `delegation?`, ...). Applied to a copy only."},
            "triggers": {"type": "array", "items": {"type": "object"}, "description": "The crewmate's triggers to try, as a whole list. Applied to a copy only."},
            "events": {"type": "array", "items": {"type": "object"}, "description": "A timeline: `{at (unix seconds), kind?, trigger?, text?, key?, repo?}`. Omit it to start one task now."},
            "origin": {"type": "string", "description": "Without `events`: who starts the task: owner (default), automatic, stranger or delegated."},
            "prompt": {"type": "string", "description": "Without `events`: the task's prompt."},
            "read_only": {"type": "boolean", "description": "Without `events`: the one task is read-only, and the report lists the calls hostd refuses it (the rule `read_only`)."},
            "dir": {"type": "string", "description": "The hostd directory to read. Default: this computer's."}
        },
        "required": ["crewmate", "replay"],
        "additionalProperties": false
    })
}

/// Write `v` (an array, or an object) to `name` in `dir` and return the path.
fn write(dir: &std::path::Path, name: &str, v: &Value) -> Result<PathBuf, String> {
    let p = dir.join(name);
    std::fs::write(&p, v.to_string()).map_err(|e| format!("{name}: {e}"))?;
    Ok(p)
}

pub(super) async fn call(args: &Value) -> ToolResult {
    let crewmate = opt_str(args, "crewmate")?.ok_or("crewmate is the id of a crewmate")?;
    let replay =
        opt_str(args, "replay")?.ok_or("replay is task:<id> or the path of a replay file")?;
    let exe = std::env::current_exe().map_err(|e| format!("cannot find atlas: {e}"))?;
    let tmp = std::env::temp_dir().join(format!(
        "atlas-mcp-dry-run-{}-{}",
        std::process::id(),
        nanos()
    ));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let result = run(&exe, &tmp, crewmate, replay, args).await;
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos())
}

async fn run(
    exe: &std::path::Path,
    tmp: &std::path::Path,
    crewmate: &str,
    replay: &str,
    args: &Value,
) -> ToolResult {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(["crew", "dry-run", crewmate, "--replay", replay, "--json"]);
    if let Some(p) = args.get("policy").filter(|v| !v.is_null()) {
        cmd.arg("--policy").arg(write(tmp, "policy.json", p)?);
    }
    if let Some(t) = args.get("triggers").filter(|v| !v.is_null()) {
        cmd.arg("--triggers").arg(write(tmp, "triggers.json", t)?);
    }
    if let Some(e) = args.get("events").filter(|v| !v.is_null()) {
        cmd.arg("--events").arg(write(tmp, "events.json", e)?);
    }
    for (key, flag) in [
        ("origin", "--origin"),
        ("prompt", "--prompt"),
        ("dir", "--dir"),
    ] {
        if let Some(v) = opt_str(args, key)? {
            cmd.arg(flag).arg(v);
        }
    }
    if args.get("read_only").and_then(Value::as_bool) == Some(true) {
        cmd.arg("--read-only");
    }
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("cannot run atlas crew dry-run: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}
