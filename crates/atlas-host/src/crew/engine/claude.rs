//! Claude engine — headless `-p` mode with `stream-json` output: one JSON event per line, the tool calls
//! as they happen and the result last.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::crew::store::{CrewmateSession, UsageRecord};

use super::{
    TextEvent, ToolEvent, ToolSink, TurnCtx, TurnResult, classify_failure, coded, codes, launch,
    program, tool_result_text,
};

pub(super) async fn run(ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    let path = mcp_config_path(&ctx);
    let ended = run_turn(ctx).await;
    // It names this turn's secret: nothing keeps it once the turn is over.
    // tree-access: hostd's own engine file in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    let _ = std::fs::remove_file(path);
    ended
}

async fn run_turn(ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    let mcp_config_path = write_mcp_config(&ctx)?;

    // Always ask mode, said explicitly, and never a bypass flag: hostd decides every call that needs a decision
    // (`crew::approval`) through the permission-prompt tool, whatever the crewmate's mode is, so a user's
    // `defaultMode` in a settings file cannot widen it and a mode switch applies to the very next call.
    let mut cmd = ctx.command(&program("claude"));
    cmd.arg("-p")
        .arg("--output-format")
        .arg("stream-json")
        // `-p` refuses `stream-json` without it.
        .arg("--verbose")
        // The reply as it is written (`crew::stream`): `stream_event` lines, dropped as they are read.
        .arg("--include-partial-messages")
        .arg("--mcp-config")
        .arg(&mcp_config_path)
        // Only this server: not the user's `~/.claude.json`, the project's `.mcp.json` or a plugin's. Those can carry
        // `atlas mcp` unscoped (what `atlas setup` writes), with the project tools no profile decides.
        .arg("--strict-mcp-config")
        // The resource tools read a server's resources with no `mcp__` name and no prompt: hostd decides what an agent
        // reads from a server only through its tools. (`=` form: the flag takes a list and would swallow the prompt.)
        .arg("--disallowedTools=ListMcpResourcesTool,ReadMcpResourceTool")
        // No settings file at all (an empty list of sources: not the work tree's `.claude/settings.json` or
        // `settings.local.json`, not the crewmate's `~/.claude/settings.json`). Claude runs a call that a
        // `permissions.allow` rule or a `PreToolUse` hook allows without asking the prompt tool, so a repo
        // (a stranger's branch) or the agent itself could take its calls out of hostd's decision (#1006). Sign-in
        // (`~/.claude/.credentials.json`) and the sessions stay where claude keeps them; only managed policy,
        // which the crewmate cannot write, still applies.
        .arg("--setting-sources")
        .arg("")
        .arg("--permission-mode")
        .arg("default")
        .arg("--permission-prompt-tool")
        .arg("mcp__atlas__approve");

    // The crewmate's own model and effort, every turn: claude takes them per run, a resumed conversation too.
    cmd.args(super::settings::claude_args(ctx.engine));
    // The standing rules are the system prompt's, not a line of the conversation: a compaction summary never restates them.
    if !ctx.standing.is_empty() {
        cmd.arg("--append-system-prompt").arg(ctx.standing);
    }

    if let Some(sid) = &ctx.session.session_id {
        cmd.arg("--resume").arg(sid);
        // A `continue` task that starts while another task still uses this conversation: claude appends to the session it
        // resumes, so two turns on one id would write one transcript; the fork gets an id of its own.
        if ctx.session.fork {
            cmd.arg("--fork-session");
        }
    }

    cmd.arg(ctx.prompt);

    let mut started = BTreeMap::new();
    let mut chat = super::claude_chat::Chat::default();
    // The first `system/api_retry` that no retry can mend (a refused sign-in, a credit balance): the turn ends there
    // instead of waiting out the retries.
    let mut fatal: Option<String> = None;
    let mut on_line = |line: &str| {
        // A partial message is only for the live view: it never reaches the parse of the result below.
        if let Some(streamed) = partial_text(line) {
            if let Some(sink) = ctx.tools {
                chat.partial(line, sink);
            }
            if let Some(sink) = ctx.text {
                match streamed {
                    Partial::Delta(t) => sink(TextEvent::Delta(&t)),
                    Partial::End => sink(TextEvent::End),
                    Partial::Ignored => {}
                }
            }
            return false;
        }
        if let Some(sink) = ctx.tools {
            chat.line(line, sink);
            tool_calls(line, &mut started, sink);
            if let Some(id) = init_session(line) {
                sink(ToolEvent::Session(&id));
            }
        }
        if let Some(health) = ctx.health {
            unconnected_servers(line, health);
        }
        match api_retry(line) {
            Some(Retry::Fatal(why)) if fatal.is_none() => {
                fatal = Some(why);
                ctx.cancel.fire();
            }
            Some(Retry::Waiting {
                why,
                attempt,
                max,
                delay_ms,
                resets_at,
            }) => {
                if let Some(sink) = ctx.tools {
                    sink(ToolEvent::Retrying {
                        why: &why,
                        attempt,
                        max,
                        delay_ms,
                        resets_at,
                    });
                }
            }
            _ => {}
        }
        true
    };
    let out = launch::output_lines(ctx.exec, cmd, ctx.cancel, "claude", Some(&mut on_line)).await;
    if let Some(why) = fatal {
        return Err(why);
    }
    let out = out?;
    let (engine, session) = (ctx.engine, ctx.session);

    let stdout = out.stdout.as_str();

    // A non-zero exit that still printed a result is parsed below; one that printed nothing is the error.
    if !out.success() && stdout.trim().is_empty() {
        return Err(launch::exit_error("claude", &out));
    }

    // `-p --output-format stream-json` prints one event per line; the `result` event is the last.
    let result_val: Value = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("type").and_then(|t| t.as_str()) == Some("result"))
        .ok_or_else(|| format!("claude: no result JSON in output:\n{stdout}"))?;

    let is_error = result_val
        .get("is_error")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let reply = result_val
        .get("result")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    // The permission tool answered `interrupt` (a held call that suspends the run, `runner::suspend`): claude ended the turn
    // itself and its session is whole. That is not an error; the runner knows why it ended.
    let interrupted =
        result_val.get("terminal_reason").and_then(|v| v.as_str()) == Some("aborted_streaming");
    if is_error && !interrupted {
        return Err(failure(&result_val, &reply, stdout));
    }

    let new_session_id = result_val
        .get("session_id")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .or(session.session_id);

    // Usage lives in a nested `usage` object; cost/duration are top-level.
    let usage = result_val.get("usage").map(|u| UsageRecord {
        model: engine.model.clone(),
        input_tokens: u.get("input_tokens").and_then(|v| v.as_u64()),
        output_tokens: u.get("output_tokens").and_then(|v| v.as_u64()),
        cache_read: u.get("cache_read_input_tokens").and_then(|v| v.as_u64()),
        cache_write: u
            .get("cache_creation_input_tokens")
            .and_then(|v| v.as_u64()),
        cost_usd: result_val.get("total_cost_usd").and_then(|v| v.as_f64()),
        duration_ms: result_val.get("duration_ms").and_then(|v| v.as_u64()),
    });

    Ok(TurnResult {
        reply,
        session: CrewmateSession {
            session_id: new_session_id,
            session_file: None,
            created_at: session.created_at,
            fork: false,
        },
        usage,
        observed: None,
    })
}

/// What a `system/api_retry` line says (Claude Code 2.1.340: `error`, `error_status`, `attempt`, `max_retries`,
/// `retry_delay_ms`, and from 2.1.348 `usage_limit {resets_at}` while a usage limit is waited out).
enum Retry {
    /// A retry cannot mend it: the coded error that ends the turn.
    Fatal(String),
    /// The provider refused for now and claude tries again.
    Waiting {
        why: String,
        attempt: u64,
        max: u64,
        delay_ms: u64,
        resets_at: Option<u64>,
    },
}

/// When the usage limit an `api_retry` line waits out resets, in unix seconds, where claude says it.
pub(crate) fn usage_reset(retry: &Value) -> Option<u64> {
    retry["usage_limit"]["resets_at"].as_u64()
}

/// `Some` for an `api_retry` line.
fn api_retry(line: &str) -> Option<Retry> {
    if !line.contains(r#""subtype":"api_retry""#) {
        return None;
    }
    let ev: Value = serde_json::from_str(line).ok()?;
    if ev["type"] != "system" || ev["subtype"] != "api_retry" {
        return None;
    }
    let error = ev["error"].as_str().unwrap_or("unknown");
    let status = ev["error_status"].as_u64();
    let at = status.map_or(String::new(), |s| format!(" (HTTP {s})"));
    let fatal =
        |code: &str, what: &str| Some(Retry::Fatal(coded(code, format!("claude: {what}{at}"))));
    match error {
        "authentication_failed" | "oauth_org_not_allowed" => fatal(
            codes::NEEDS_SIGNIN,
            "the sign-in was refused, sign in to Claude again",
        ),
        "account_on_hold" | "billing_error" => fatal(
            codes::BILLING,
            "the account cannot be charged (billing or account hold)",
        ),
        "model_not_found" => fatal(
            codes::MODEL_UNAVAILABLE,
            "the model is unavailable to this account",
        ),
        _ => {
            let resets_at = usage_reset(&ev);
            Some(Retry::Waiting {
                why: if ev["usage_limit"].is_object() {
                    "usage_limit".to_string()
                } else {
                    error.to_string()
                },
                attempt: ev["attempt"].as_u64().unwrap_or(0),
                max: ev["max_retries"].as_u64().unwrap_or(0),
                delay_ms: ev["retry_delay_ms"].as_u64().unwrap_or(0),
                resets_at,
            })
        }
    }
}

/// The coded error of a `result` that says `is_error`: the provider's own words (`result`, or `errors` of a run that
/// never started), classified by what the assistant's error line and the result say (`error`, `api_error_status`).
fn failure(result: &Value, reply: &str, stdout: &str) -> String {
    let text = if reply.trim().is_empty() {
        let errors: Vec<&str> = result["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if errors.is_empty() {
            match result["subtype"].as_str() {
                Some("error_max_turns") => "stopped after the maximum number of turns".to_string(),
                Some(s) => format!("the run ended with {s}"),
                None => "the run ended with an error".to_string(),
            }
        } else {
            errors.join("; ")
        }
    } else {
        reply.trim().to_string()
    };
    // The error the assistant's own line carries (`authentication_failed`, `billing_error`, `model_not_found`, ...).
    let kind = stdout
        .lines()
        .filter(|l| l.starts_with(r#"{"type":"assistant""#))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find_map(|v| v["error"].as_str().map(str::to_string));
    let code = if result["startup_failure_reason"] == "resume_target_not_found"
        || text.contains("No conversation found")
    {
        codes::SESSION_LOST
    } else {
        match kind.as_deref() {
            Some("authentication_failed" | "oauth_org_not_allowed") => codes::NEEDS_SIGNIN,
            Some("billing_error" | "account_on_hold") => codes::BILLING,
            Some("model_not_found") => codes::MODEL_UNAVAILABLE,
            _ => classify_failure(result["api_error_status"].as_u64(), &text),
        }
    };
    let denied: Vec<&str> = result["permission_denials"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| d["tool_name"].as_str())
        .collect();
    let denied = if denied.is_empty() {
        String::new()
    } else {
        format!(" (calls denied: {})", denied.join(", "))
    };
    coded(code, format!("claude: {text}{denied}"))
}

/// `<crewmate_dir>/mcp-config.<task>.json`: one file per task, because it names the turn's own pane and secret and a crewmate's
/// tasks may run at once (one shared file let a turn start with another's).
fn mcp_config_path(ctx: &TurnCtx<'_>) -> std::path::PathBuf {
    let task = ctx.pane_key.rsplit(':').next().unwrap_or("turn");
    ctx.crewmate_dir.join(format!("mcp-config.{task}.json"))
}

/// Write the MCP config for the claude `--mcp-config` flag and return its path.
fn write_mcp_config(ctx: &TurnCtx<'_>) -> Result<std::path::PathBuf, String> {
    // tree-access: ctx.crewmate_dir is hostd's own (crew-runtime under isolation, which the crewmate cannot write)
    std::fs::create_dir_all(ctx.crewmate_dir)
        .map_err(|e| format!("claude: create crewmate_dir: {e}"))?;

    let json = serde_json::to_string_pretty(&launch::claude_json(&ctx.mcp_servers()))
        .map_err(|e| format!("claude: serialize mcp config: {e}"))?;

    let path = mcp_config_path(ctx);
    // tree-access: ctx.crewmate_dir is hostd's own (crew-runtime under isolation, which the crewmate cannot write)
    std::fs::write(&path, json).map_err(|e| format!("claude: write {}: {e}", path.display()))?;
    Ok(path)
}

/// The session id the `system/init` event of the stream names.
fn init_session(line: &str) -> Option<String> {
    if !line.contains(r#""subtype":"init""#) {
        return None;
    }
    let ev = serde_json::from_str::<Value>(line).ok()?;
    (ev["type"] == "system" && ev["subtype"] == "init")
        .then(|| ev["session_id"].as_str().map(str::to_string))
        .flatten()
}

/// Tell `health` of each MCP server the `system/init` event of the stream says is not connected (Claude Code 2.1.332:
/// `mcp_servers: [{"name": "x", "status": "connected" | "failed" | ...}]`).
fn unconnected_servers(line: &str, health: &launch::HealthSink<'_>) {
    if !line.contains(r#""subtype":"init""#) {
        return;
    }
    let Ok(ev) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if ev["type"] != "system" || ev["subtype"] != "init" {
        return;
    }
    for s in ev["mcp_servers"].as_array().into_iter().flatten() {
        if let (Some(name), Some(status)) = (s["name"].as_str(), s["status"].as_str())
            && status != "connected"
        {
            health(name, status);
        }
    }
}

/// Tell `sink` of the tool call a stream line finishes. A `tool_use` block (in an `assistant` event) names
/// the call and its input; the `tool_result` block of the next `user` event carries what it printed.
/// `started` holds the calls waiting for their result, by `tool_use` id.
fn tool_calls(line: &str, started: &mut BTreeMap<String, (String, Value)>, sink: &ToolSink<'_>) {
    let Ok(ev) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let blocks = ev["message"]["content"].as_array().into_iter().flatten();
    match ev["type"].as_str() {
        Some("assistant") => {
            for b in blocks.filter(|b| b["type"] == "tool_use") {
                let id = b["id"].as_str().unwrap_or_default().to_string();
                let name = b["name"].as_str().unwrap_or_default().to_string();
                sink(ToolEvent::Started {
                    id: &id,
                    tool: &name,
                    input: &b["input"],
                });
                started.insert(id, (name, b["input"].clone()));
            }
        }
        Some("user") => {
            for b in blocks.filter(|b| b["type"] == "tool_result") {
                let id = b["tool_use_id"].as_str().unwrap_or_default();
                if let Some((name, input)) = started.remove(id) {
                    let failed = b["is_error"].as_bool() == Some(true);
                    super::pictures_of((id, &name, &input), &b["content"], sink);
                    sink(ToolEvent::Finished {
                        id,
                        tool: &name,
                        input: &input,
                        output: &tool_result_text(&b["content"]),
                        failed,
                    });
                }
            }
        }
        _ => {}
    }
}

/// What a `stream_event` line (`--include-partial-messages`) says of the reply.
enum Partial {
    /// More text of the crewmate's own message.
    Delta(String),
    /// The API message is complete.
    End,
    /// A delta that is not the crewmate's words: thinking, the partial input of a tool call, a signature, a sub-agent.
    Ignored,
}

/// `Some` for a `stream_event` line, whatever it says (the caller drops it); `None` for any other line. The check is on
/// the start of the line, so a line that is not one is not parsed twice.
fn partial_text(line: &str) -> Option<Partial> {
    if !line.starts_with(r#"{"type":"stream_event""#) {
        return None;
    }
    let Ok(ev) = serde_json::from_str::<Value>(line) else {
        return Some(Partial::Ignored);
    };
    // A sub-agent's words are not the crewmate's.
    if !ev["parent_tool_use_id"].is_null() {
        return Some(Partial::Ignored);
    }
    Some(match ev["event"]["type"].as_str() {
        // A text block that ends is a message that settled: said here, before the call that follows it in the same
        // API message starts. Any other block's end finds no message open.
        Some("content_block_stop") => Partial::End,
        Some("content_block_delta") if ev["event"]["delta"]["type"] == "text_delta" => ev["event"]
            ["delta"]["text"]
            .as_str()
            .map_or(Partial::Ignored, |t| Partial::Delta(t.to_string())),
        _ => Partial::Ignored,
    })
}

/// [`partial_text`] as a test reads it: `None` for a line that is not a partial message, `Some(None)` for one that is
/// said as nothing, `Some(Some(text))` for text.
#[cfg(all(test, unix))]
pub(super) fn partial_text_for_test(line: &str) -> Option<Option<String>> {
    partial_text(line).map(|p| match p {
        Partial::Delta(t) => Some(t),
        Partial::End | Partial::Ignored => None,
    })
}
