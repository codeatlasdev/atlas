//! omp engine — RPC mode.
//!
//! Protocol (per-turn):
//! 1. Spawn `omp --mode rpc --extension <package> [--resume <session.jsonl>]` with piped stdin/stdout. Never
//!    `--auto-approve`: we write a TypeScript extension to `<crewmate_dir>/omp-approval.ts` and load it with
//!    `--extension` (inside the package `<crewmate_dir>/omp-atlas/`, see `write_package`); it blocks tool_call
//!    events via hostd's /decision endpoint, where the crewmate's mode, the rails and the task's grants decide
//!    (`crew::approval`). The same package brings the atlas MCP server in its `.mcp.json`.
//! 2. Send `{"id":"r1","type":"prompt","message":"<prompt>"}` on stdin.
//! 3. Read stdout lines until `prompt_result` for id `r1` arrives.
//!    Collect `agent_end` reply text and `message_end` usage along the way.
//! 4. Send `{"id":"g","type":"get_state"}` and wait for the matching `response`
//!    to learn the session file path for the next turn.
//! 5. Kill the process.
use std::collections::BTreeMap;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use crate::agents::hook_server::CREWMATE_DECISION_WAIT;
use crate::crew::store::{CrewmateSession, UsageRecord};

use super::{TurnCtx, TurnResult, launch, omp_mcp, program, tool_result_text, turn_timeout};

/// How long the approval extension waits for hostd's answer, and the limit omp puts on the extension's handler: each
/// one outlives the one inside it (hostd's own wait, then this, then omp's), so a prompt nobody answers ends where
/// it can say so, with an audit entry, and not as omp's "timed out after Nms" (#524).
pub(crate) const EXTENSION_WAIT: std::time::Duration =
    std::time::Duration::from_secs(CREWMATE_DECISION_WAIT.as_secs() + 60);
pub(crate) const HANDLER_LIMIT: std::time::Duration =
    std::time::Duration::from_secs(EXTENSION_WAIT.as_secs() + 60);

/// Settings every crewmate's omp runs with, as a `--config` overlay.
/// - A crew server is headless: omp's sleep prevention asks systemd-logind over D-Bus, which a server or container
///   often lacks, and every start then waited 25 s for the D-Bus timeout (seen on atlas-test-ship: first step 33 s
///   in, the reply summary always timed out).
/// - omp abandons any extension `tool_call` handler after `extensionHandlers.toolCallTimeoutMs` (default 30 s; time
///   in its own dialogs does not count, a `fetch` to hostd does) and blocks the tool. The approval extension waits
///   for the owner, so the limit is raised above its own wait ([`HANDLER_LIMIT`]; #524: every approval answered
///   after 30 s failed with "omp-approval.ts timed out after 30000ms").
fn crew_overlay() -> String {
    format!(
        "power:\n  sleepPrevention: \"off\"\nextensionHandlers:\n  toolCallTimeoutMs: {}\n",
        HANDLER_LIMIT.as_millis()
    )
}

/// `--config <file>` for an omp started by a crewmate; the file sits in the crewmate's dir and is rewritten when it differs.
pub(crate) fn overlay_args(crewmate_dir: &std::path::Path) -> Vec<String> {
    let path = crewmate_dir.join("omp-crew.yml");
    let overlay = crew_overlay();
    // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    if std::fs::read_to_string(&path).ok().as_deref() != Some(overlay.as_str()) {
        // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
        let _ = std::fs::write(&path, overlay);
    }
    vec!["--config".to_string(), path.to_string_lossy().into_owned()]
}

/// What ended an omp turn: the RPC itself (a reply, or the stream failing), or hostd (cancel, timeout).
enum End<T> {
    Rpc(Result<T, String>),
    Stopped(&'static str),
}

type RpcOut = (String, Option<String>, Option<UsageRecord>);

impl End<RpcOut> {
    /// The process died under the RPC: the stream ended without a reply, or writing/reading it failed (the
    /// kernel can kill omp before hostd even writes the prompt: "Broken pipe"). Only then may the end be a
    /// memory kill (#296) to report as such. A cancel or a timeout is hostd's own doing, never an OOM.
    fn process_died(&self) -> bool {
        match self {
            End::Rpc(Ok((reply, ..))) => reply.is_empty(),
            End::Rpc(Err(_)) => true,
            End::Stopped(_) => false,
        }
    }
}

pub(super) async fn run(ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    let mut cmd = ctx.command(&program("omp"));
    cmd.arg("--mode")
        .arg("rpc")
        .args(overlay_args(ctx.crewmate_dir));

    // Always the approval extension, never `--auto-approve`: hostd decides every call (`crew::approval`) from the
    // crewmate's current mode, so a switch applies to the next call and no flag widens what omp may do.
    // The extension reaches hostd through the ATLAS_* env.
    let ext_path = ctx.crewmate_dir.join("omp-approval.ts");
    write_approval_extension(&ext_path, ctx.hook_port, ctx.hook_token, ctx.pane_key)?;
    // The extension comes in a package that also brings the atlas MCP server (`capture`, `locate`, `ui_gate`,
    // `ask_user`), as claude, codex and opencode get it.
    let servers = ctx.mcp_servers();
    let package = write_package(ctx.crewmate_dir, &servers)?;
    cmd.arg("--extension").arg(&package);
    // The atlas MCP server stays a child of this omp (#951): omp hosts MCP servers in a per-user daemon, shared by
    // every omp of the user, which outlives the task and has no task above it. hostd binds a hook call to the task its
    // process descends from, so a daemon's server would be refused (and, shared, would carry another task's pane key).
    let overlay = write_overlay(ctx.crewmate_dir)?;
    let files = overlay_files(cmd.env.get(OVERLAY_ENV).map(String::as_str), overlay)?;
    cmd.env(OVERLAY_ENV, files);
    // Only the server of that package: omp discovers the user's and the project's MCP servers too, and `atlas setup`
    // writes `atlas mcp` there, the project tools no profile decides. An omp older than the flag runs without it (the
    // runner decided before the turn whether this task may: `runner::exclusive`).
    if omp_mcp::support(ctx.exec, ctx.cancel).await.exclusive {
        let names: Vec<&str> = servers.iter().map(|s| s.name.as_str()).collect();
        cmd.arg("--only-mcp").arg(names.join(","));
    }

    if let Some(session_file) = &ctx.session.session_file {
        cmd.arg("--resume").arg(session_file);
    }

    let launch::Rpc {
        mut writer,
        reader,
        guard,
        oom,
    } = {
        if ctx.cancel.is_fired() {
            return Err("omp: cancelled".into());
        }
        launch::rpc(ctx.exec, cmd, "omp").await?
    };

    let end = tokio::select! {
        r = drive_rpc(&mut writer, reader, ctx.prompt, ctx.tools, ctx.text, ctx.cancel) => End::Rpc(r),
        () = ctx.cancel.fired() => End::Stopped("cancelled"),
        () = tokio::time::sleep(turn_timeout()) => End::Stopped("timed out after 2 h"),
    };
    let died = end.process_died();
    if died
        && let Some(oom) = oom
        && let Ok(Some(oom)) = tokio::task::spawn_blocking(oom).await
    {
        drop(guard);
        return Err(format!(
            "omp: {}",
            crate::crew::spawn::cgroup::oom_reason(oom)
        ));
    }
    let result = match end {
        End::Rpc(r) => r.map_err(|e| format!("omp: {e}")),
        End::Stopped(why) => Err(format!("omp: {why}")),
    };

    // Always end the whole tree: the process is not expected to exit on its own, and the tools it
    // started must not outlive the turn.
    drop(guard);

    let (reply, new_session_file, usage) = result?;

    Ok(TurnResult {
        reply,
        session: CrewmateSession {
            session_id: None,
            session_file: new_session_file.or(ctx.session.session_file),
            created_at: ctx.session.created_at,
        },
        usage,
    })
}

/// [`drive_rpc`] with only a text sink, for a test of what the engine says of the reply.
#[cfg(all(test, unix))]
pub(super) async fn drive_rpc_for_test(
    stdin: &mut (impl tokio::io::AsyncWrite + Unpin),
    stdout: impl tokio::io::AsyncRead + Unpin,
    text: &super::TextSink<'_>,
) -> Result<(String, Option<String>, Option<UsageRecord>), String> {
    drive_rpc(
        stdin,
        stdout,
        "go",
        None,
        Some(text),
        &super::TurnCancel::new(),
    )
    .await
}

/// Send the prompt, collect the reply, obtain the session file path.
async fn drive_rpc(
    stdin: &mut (impl tokio::io::AsyncWrite + Unpin),
    stdout: impl tokio::io::AsyncRead + Unpin,
    prompt: &str,
    tools: Option<&super::ToolSink<'_>>,
    text: Option<&super::TextSink<'_>>,
    cancel: &super::TurnCancel,
) -> Result<(String, Option<String>, Option<UsageRecord>), String> {
    let mut lines = BufReader::new(stdout).lines();
    // Arguments of the tool calls that started, by call id: the end event carries the output only.
    let mut started: BTreeMap<String, (String, Value)> = BTreeMap::new();

    // Send the prompt message.
    let prompt_msg = serde_json::json!({
        "id": "r1",
        "type": "prompt",
        "message": prompt,
    })
    .to_string();
    stdin
        .write_all(format!("{prompt_msg}\n").as_bytes())
        .await
        .map_err(|e| format!("write prompt: {e}"))?;
    stdin.flush().await.map_err(|e| format!("flush: {e}"))?;

    let mut reply = String::new();
    let mut session_file: Option<String> = None;
    // What each model call of the turn used, added up: one turn is several calls (a tool call and the answer after it).
    let mut usage = UsageRecord {
        model: None,
        input_tokens: None,
        output_tokens: None,
        cache_read: None,
        cache_write: None,
        cost_usd: None,
        duration_ms: None,
    };
    let mut prompt_done = false;
    // The turn was asked to stop (a held call suspends the run, `runner::suspend`): omp is told to abort, and the session is
    // read once it has ended what it was doing, so the file holds the call.
    let mut aborted = false;

    loop {
        let next = tokio::select! {
            l = lines.next_line() => l.map_err(|e| e.to_string())?,
            () = cancel.stop_asked(), if !aborted => {
                aborted = true;
                let abort = serde_json::json!({"id": "a", "type": "abort"}).to_string();
                let _ = stdin.write_all(format!("{abort}\n").as_bytes()).await;
                let _ = stdin.flush().await;
                continue;
            }
        };
        let Some(line) = next else { break };
        let Ok(val) = serde_json::from_str::<Value>(&line) else {
            continue;
        };

        match val.get("type").and_then(|t| t.as_str()) {
            Some("tool_execution_start") => {
                let id = val["toolCallId"].as_str().unwrap_or_default().to_string();
                let name = val["toolName"].as_str().unwrap_or_default().to_string();
                let args = val.get("args").cloned().unwrap_or(Value::Null);
                if let Some(sink) = tools {
                    sink(super::ToolEvent::Started {
                        id: &id,
                        tool: &name,
                        input: &args,
                    });
                }
                started.insert(id, (name, args));
            }
            Some("tool_execution_end") => {
                let id = val["toolCallId"].as_str().unwrap_or_default();
                // `todo` answers with the whole list after the call (not for a `view`, nor a call that failed).
                if let Some(sink) = tools
                    && val["toolName"] == "todo"
                    && val["isError"] != true
                    && val["result"]["details"]["op"] != "view"
                    && val["result"]["details"]["phases"].is_array()
                {
                    sink(super::ToolEvent::Todos(&val["result"]["details"]["phases"]));
                }
                if let (Some(sink), Some((name, args))) = (tools, started.remove(id)) {
                    sink(super::ToolEvent::Finished {
                        id,
                        tool: &name,
                        input: &args,
                        output: &tool_result_text(&val["result"]),
                        failed: val["isError"].as_bool() == Some(true),
                    });
                }
            }
            Some("agent_end") => {
                if let Some(text) = last_assistant_text(&val) {
                    reply = text;
                }
                // Aborted, and the agent ended: nothing more comes, the session is complete now.
                if aborted && !prompt_done {
                    prompt_done = true;
                    let get_state = serde_json::json!({"id": "g", "type": "get_state"}).to_string();
                    let _ = stdin.write_all(format!("{get_state}\n").as_bytes()).await;
                    let _ = stdin.flush().await;
                }
            }
            // The usage of a model call is on the assistant's message (`message.usage`, recorded in
            // `testdata/omp.jsonl`): `input`, `output`, `cacheRead`, `cacheWrite` and `cost.total` in US dollars.
            // The reply as it is written: `text_delta`s of an assistant message (thinking and the partial input of a call
            // have their own delta types and are not read), and the message's end.
            Some("message_update") if val["assistantMessageEvent"]["type"] == "text_delta" => {
                if let (Some(sink), Some(delta)) =
                    (text, val["assistantMessageEvent"]["delta"].as_str())
                {
                    sink(super::TextEvent::Delta(delta));
                }
            }
            Some("message_end") if val["message"]["role"] == "assistant" => {
                if let Some(sink) = text {
                    sink(super::TextEvent::End);
                }
                add_usage(&mut usage, &val["message"]);
            }
            Some("prompt_result") if val.get("id").and_then(|v| v.as_str()) == Some("r1") => {
                prompt_done = true;
                // Ask for session state so we can resume next turn.
                let get_state = serde_json::json!({"id": "g", "type": "get_state"}).to_string();
                let _ = stdin.write_all(format!("{get_state}\n").as_bytes()).await;
                let _ = stdin.flush().await;
            }
            Some("prompt_result") => {}
            Some("response") if val.get("id").and_then(|v| v.as_str()) == Some("g") => {
                session_file = val
                    .get("data")
                    .and_then(|d| d.get("sessionFile"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                break; // Have everything we need.
            }
            _ => {}
        }

        // If prompt is done but the process already closed stdout without sending
        // a get_state response, don't hang — exit the loop.
        if prompt_done && session_file.is_none() {
            // Check if the line stream ended (next_line returns None).
            // We can't peek, so we just continue reading; the loop exits naturally
            // when next_line returns Ok(None).
        }
    }

    let usage = (usage.input_tokens.is_some() || usage.output_tokens.is_some()).then_some(usage);

    Ok((reply, session_file, usage))
}
/// Add the usage of the model call `message` (an assistant `message_end`) to the turn's `usage`. A field the message
/// does not carry leaves the total as it was; a message with no `usage` adds nothing.
fn add_usage(usage: &mut UsageRecord, message: &Value) {
    let u = &message["usage"];
    if !u.is_object() {
        return;
    }
    let add = |total: &mut Option<u64>, n: Option<u64>| {
        if let Some(n) = n {
            *total = Some(total.unwrap_or(0).saturating_add(n));
        }
    };
    add(&mut usage.input_tokens, u["input"].as_u64());
    add(&mut usage.output_tokens, u["output"].as_u64());
    add(&mut usage.cache_read, u["cacheRead"].as_u64());
    add(&mut usage.cache_write, u["cacheWrite"].as_u64());
    if let Some(c) = u["cost"]["total"].as_f64() {
        usage.cost_usd = Some(usage.cost_usd.unwrap_or(0.0) + c);
    }
    if let Some(m) = message["model"].as_str() {
        usage.model = Some(m.to_string());
    }
}

/// The extension package omp loads with `--extension`: `<crewmate_dir>/omp-atlas/`, whose `package.json` names the
/// approval extension (`../omp-approval.ts`, written by [`write_approval_extension`]) and whose `.mcp.json` is the
/// MCP servers ([`launch::omp_json`]): hostd's own and the granted external ones. omp reads the MCP servers of an extension package from that file; a
/// bare extension file brings none. Returns the package directory.
pub(crate) fn write_package(
    crewmate_dir: &std::path::Path,
    mcp: &[super::launch::McpServer],
) -> Result<std::path::PathBuf, String> {
    let dir = crewmate_dir.join(PACKAGE);
    // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    std::fs::create_dir_all(&dir).map_err(|e| format!("omp package dir: {e}"))?;
    let manifest = json!({
        "name": "atlas-crew", "private": true,
        "omp": { "extensions": ["../omp-approval.ts"] },
    });
    for (name, body) in [
        ("package.json", manifest),
        (".mcp.json", super::launch::omp_json(mcp)),
    ] {
        // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
        std::fs::write(dir.join(name), body.to_string())
            .map_err(|e| format!("omp package {name}: {e}"))?;
    }
    Ok(dir)
}

/// The env var of omp that names extra `config.yml`-style files overlaid on its settings for one run.
const OVERLAY_ENV: &str = "PI_CONFIG_FILES";

/// `<crewmate_dir>/omp-overlay.yml`: the settings of a task's omp that hostd decides ([`write_package`]'s sibling).
/// `mcp.shared: false` keeps the MCP servers private to this omp, not hosted by its per-user daemon.
fn write_overlay(crewmate_dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let path = crewmate_dir.join("omp-overlay.yml");
    // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    std::fs::write(&path, "mcp:\n  shared: false\n")
        .map_err(|e| format!("omp config overlay: {e}"))?;
    Ok(path)
}

/// The value of `PI_CONFIG_FILES`: the crewmate's own (a secret of that name) first and hostd's overlay last. omp applies the
/// overlays after the global `config.yml` and the project's `.omp/config.yml`, in order, so the last one wins over all of
/// them: neither a file in the shared home or the work tree nor a crewmate's own overlay can turn `mcp.shared` back on.
fn overlay_files(own: Option<&str>, overlay: std::path::PathBuf) -> Result<String, String> {
    let all = std::env::join_paths(
        own.map(std::path::PathBuf::from)
            .into_iter()
            .flat_map(|o| std::env::split_paths(&o).collect::<Vec<_>>())
            .chain([overlay]),
    )
    .map_err(|e| format!("omp config overlay: {e}"))?;
    Ok(all.to_string_lossy().into_owned())
}

/// The folder of the extension package inside the crewmate's dir.
const PACKAGE: &str = "omp-atlas";

/// Public wrapper for use from runner.rs.
pub(crate) fn write_approval_extension_pub(
    path: &std::path::Path,
    hook_port: u16,
    hook_token: &str,
    pane_key: &str,
) -> Result<(), String> {
    write_approval_extension(path, hook_port, hook_token, pane_key)
}

/// Write the TypeScript omp approval extension to `path`.
/// The extension listens for `tool_call` events via the omp Extension API and
/// POSTs to hostd's `/hook/omp/decision` endpoint, blocking until the user
/// allows or denies the tool call (hostd waits [`CREWMATE_DECISION_WAIT`], 30 minutes).
fn write_approval_extension(
    path: &std::path::Path,
    hook_port: u16,
    hook_token: &str,
    pane_key: &str,
) -> Result<(), String> {
    // Embed hook coordinates directly so the extension works even if env vars
    // are not propagated by the omp extension runtime.
    let content = format!(
        r#"// Atlas hostd approval extension — generated, do not edit.
// FAIL-CLOSED: any error, timeout, non-2xx, or malformed reply blocks the tool call.

export default function atlasApproval(pi) {{
    const HOST  = process.env.ATLAS_HOOK_HOST  || "127.0.0.1";
    const PORT  = process.env.ATLAS_HOOK_PORT  || "{port}";
    const TOKEN = process.env.ATLAS_HOOK_TOKEN || "{token}";
    const PANE  = process.env.ATLAS_PANE_KEY   || "{pane}";
    // This turn's own secret, from its env only (a file of the crewmate's is shared by its tasks).
    const TURN  = process.env.ATLAS_TURN_SECRET || "";

    pi.on("tool_call", async (event) => {{
        // Fail-closed: the tool runs only on an explicit "allow"; every other end blocks it and says which.
        let reason = "the approval request failed";
        try {{
            const resp = await fetch(
                `http://${{HOST}}:${{PORT}}/hook/omp/decision`,
                {{
                    method: "POST",
                    headers: {{
                        "Content-Type": "application/json",
                        "x-atlas-hook-token": TOKEN,
                    }},
                    body: JSON.stringify({{
                        pane_key: PANE,
                        turn: TURN,
                        payload: {{ tool_name: event.toolName, tool_input: event.input }},
                    }}),
                    // Longer than hostd's own wait, which answers first (and audits it).
                    signal: AbortSignal.timeout({wait_ms}),
                }},
            );
            if (!resp.ok) {{
                reason = `the approval request failed: hostd answered ${{resp.status}}`;
            }} else {{
                const data = await resp.json();
                // What hostd wants the agent to read as a message of its own (a mode change, an allowed call's
                // comment): a steering message, delivered whatever the decision.
                if (data && typeof data.steer === "string" && data.steer) {{
                    try {{ pi.sendUserMessage(data.steer, {{ deliverAs: "steer" }}); }} catch (_) {{}}
                }}
                if (data && data.decision === "allow") return;
                // The reason hostd gives (the owner's comment, a rail, nobody answered) comes back to the agent as is.
                reason = data && typeof data.message === "string" && data.message
                    ? data.message
                    : data && data.decision === "deny"
                        ? "the owner denied this tool call"
                        : "nobody answered the approval request in time";
            }}
        }} catch (e) {{
            reason = e && e.name === "TimeoutError"
                ? "nobody answered the approval request in time"
                : `the approval request failed: ${{e && e.message}}`;
        }}
        return {{ block: true, reason }};
    }});
}}
"#,
        port = hook_port,
        token = hook_token,
        pane = pane_key,
        wait_ms = EXTENSION_WAIT.as_millis(),
    );
    if let Some(parent) = path.parent() {
        // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
        std::fs::create_dir_all(parent).map_err(|e| format!("omp extension dir: {e}"))?;
    }
    // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    std::fs::write(path, content).map_err(|e| format!("omp extension write: {e}"))
}

/// The text of the last assistant message of an `agent_end` event.
fn last_assistant_text(agent_end: &Value) -> Option<String> {
    agent_end
        .get("messages")?
        .as_array()?
        .iter()
        .rev()
        .filter(|m| m.get("role").and_then(|r| r.as_str()) == Some("assistant"))
        .find_map(extract_text)
}

/// What `omp -p --mode json` answered: the text of the last assistant message of its `agent_end` event. Lines that are not
/// events (what the CLI says on stderr, where the helper merges it into stdout) are not read.
pub(crate) fn print_reply(stdout: &str) -> Option<String> {
    stdout
        .lines()
        .rev()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["type"] == "agent_end")
        .and_then(|v| last_assistant_text(&v))
}

/// Extract plain text from an omp message object.
/// Content can be a bare string or an array of typed content parts.
fn extract_text(msg: &Value) -> Option<String> {
    let content = msg.get("content")?;

    if let Some(s) = content.as_str() {
        return Some(s.to_string());
    }

    if let Some(parts) = content.as_array() {
        let text: String = parts
            .iter()
            .filter(|p| p.get("type").and_then(|t| t.as_str()) == Some("text"))
            .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("");
        if !text.is_empty() {
            return Some(text);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    // #385 CI (plain Linux): the kernel killed the fake omp before hostd wrote the prompt, the write failed with
    // "Broken pipe", and the turn reported the pipe error instead of the memory cap, because only an empty
    // reply was checked for an OOM. Every way the process can die under the RPC is checked now; hostd's own
    // stops never are (a cancel during a memory spike is still a cancel).
    #[test]
    fn every_rpc_death_is_checked_for_a_memory_kill_and_hostds_own_stops_never_are() {
        let out = |reply: &str| -> RpcOut { (reply.to_string(), None, None) };
        assert!(End::Rpc(Err("write prompt: Broken pipe (os error 32)".into())).process_died());
        assert!(End::Rpc(Err("flush: Broken pipe".into())).process_died());
        assert!(
            End::Rpc(Ok(out(""))).process_died(),
            "stream ended without a reply"
        );
        assert!(
            !End::Rpc(Ok(out("done"))).process_died(),
            "a reply is a reply"
        );
        assert!(!End::<RpcOut>::Stopped("cancelled").process_died());
        assert!(!End::<RpcOut>::Stopped("timed out after 2 h").process_died());
    }

    /// An omp RPC stream as the protocol sends it (same shapes as `apps/desktop/src/lib/rpc.test.ts`): a bash call
    /// whose result is text blocks, a read whose result is a plain string, and one failed call.
    const STREAM: &str = concat!(
        r#"{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{"command":"cargo test"}}"#,
        "\n",
        r#"{"type":"tool_execution_end","toolCallId":"c1","toolName":"bash","result":{"content":[{"type":"text","text":"test result: ok. 3 passed"}]},"isError":false}"#,
        "\n",
        r#"{"type":"tool_execution_start","toolCallId":"c2","toolName":"read","args":{"path":"a.rs"}}"#,
        "\n",
        r#"{"type":"tool_execution_end","toolCallId":"c2","toolName":"read","result":"fn main() {}","isError":false}"#,
        "\n",
        r#"{"type":"tool_execution_start","toolCallId":"c3","toolName":"bash","args":{"command":"cargo clippy"}}"#,
        "\n",
        r#"{"type":"tool_execution_end","toolCallId":"c3","toolName":"bash","result":"error: boom","isError":true}"#,
        "\n",
        r#"{"type":"agent_end","messages":[{"role":"assistant","content":"Done. All tests pass."}]}"#,
        "\n",
        r#"{"type":"prompt_result","id":"r1"}"#,
        "\n",
        r#"{"type":"response","id":"g","data":{"sessionFile":"/s.jsonl"}}"#,
        "\n",
    );

    // #951: hostd binds a hook call to the task its process descends from. omp hosts MCP servers in a per-user daemon
    // (shared by default), outside any task: the overlay keeps `atlas mcp` a child of the task's own omp.
    #[test]
    fn the_overlay_keeps_the_mcp_servers_private_to_the_task_omp() {
        let d = tempfile::tempdir().unwrap();
        let path = write_overlay(d.path()).unwrap();
        let yml: serde_json::Value =
            serde_norway::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(yml["mcp"]["shared"], false, "{yml}");
    }

    #[test]
    fn hostds_overlay_is_the_last_of_the_overlays_so_it_wins() {
        let ov = std::path::PathBuf::from("/crew-runtime/omp-overlay.yml");
        assert_eq!(
            overlay_files(None, ov.clone()).unwrap(),
            "/crew-runtime/omp-overlay.yml"
        );
        let own = std::env::join_paths(["/home/own1.yml", "/home/own2.yml"])
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let files = overlay_files(Some(&own), ov).unwrap();
        let parts: Vec<_> = std::env::split_paths(&files).collect();
        assert_eq!(parts.len(), 3, "{files}");
        assert_eq!(
            parts[2],
            std::path::Path::new("/crew-runtime/omp-overlay.yml")
        );
    }

    // The claim above, against the real binary when there is one (skipped without): a global `config.yml` and a project
    // `.omp/config.yml` that turn the shared MCP daemon on do not beat the overlay, and neither does an overlay of the
    // crewmate's own that comes before it. Checked with omp 19.4.9.
    #[test]
    fn a_real_omp_takes_hostds_overlay_over_the_global_and_the_project_settings() {
        let Ok(out) = std::process::Command::new("omp").arg("--version").output() else {
            return;
        };
        if !out.status.success() {
            return;
        }
        let t = tempfile::tempdir().unwrap();
        let (agent, proj) = (t.path().join("agent"), t.path().join("proj"));
        std::fs::create_dir_all(&agent).unwrap();
        std::fs::create_dir_all(proj.join(".omp")).unwrap();
        let on = "mcp:\n  shared: true\n";
        std::fs::write(agent.join("config.yml"), on).unwrap();
        std::fs::write(proj.join(".omp/config.yml"), on).unwrap();
        let theirs = t.path().join("theirs.yml");
        std::fs::write(&theirs, on).unwrap();
        let ours = write_overlay(t.path()).unwrap();
        let shared = |overlays: Option<String>| {
            let mut c = std::process::Command::new("omp");
            c.args(["config", "get", "mcp.shared"])
                .current_dir(&proj)
                .env("PI_CODING_AGENT_DIR", &agent)
                .env_remove("PI_CONFIG_FILES");
            if let Some(o) = overlays {
                c.env("PI_CONFIG_FILES", o);
            }
            String::from_utf8_lossy(&c.output().unwrap().stdout)
                .trim()
                .to_string()
        };
        assert_eq!(shared(None), "true", "control: the settings turn it on");
        let files = overlay_files(Some(theirs.to_str().unwrap()), ours).unwrap();
        assert_eq!(shared(Some(files)), "false");
    }

    #[tokio::test]
    async fn the_rpc_stream_reports_every_finished_tool_with_its_output() {
        let seen: Mutex<Vec<(String, Value, String, bool)>> = Mutex::new(vec![]);
        let sink = |ev: super::super::ToolEvent<'_>| {
            if let super::super::ToolEvent::Finished {
                tool,
                input,
                output,
                failed,
                ..
            } = ev
            {
                seen.lock()
                    .unwrap()
                    .push((tool.into(), input.clone(), output.into(), failed));
            }
        };
        let mut stdin = tokio::io::sink();
        let (reply, session_file, _) = drive_rpc(
            &mut stdin,
            STREAM.as_bytes(),
            "go",
            Some(&sink),
            None,
            &crate::crew::engine::TurnCancel::new(),
        )
        .await
        .unwrap();
        assert_eq!(reply, "Done. All tests pass.");
        assert_eq!(session_file.as_deref(), Some("/s.jsonl"));
        let seen = seen.into_inner().unwrap();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].0, "bash");
        assert_eq!(seen[0].1["command"], "cargo test");
        assert_eq!(seen[0].2, "test result: ok. 3 passed");
        assert!(!seen[0].3);
        assert_eq!(seen[1].2, "fn main() {}");
        assert!(seen[2].3, "an isError result is reported as one");
    }

    // omp's `todo` call is an operation on a list hostd cannot see (`op: done`, `task: ...`); the whole list is in the call's
    // result. A `view` and a call that failed leave it as it was.
    #[tokio::test]
    async fn the_rpc_stream_reports_the_list_a_todo_call_returned_and_never_a_view_or_a_failure() {
        let end = |op: &str, is_error: bool| {
            json!({"type": "tool_execution_end", "toolCallId": "t", "toolName": "todo", "isError": is_error,
                   "result": {"content": [], "details": {"op": op, "phases": [
                       {"name": "Fix", "tasks": [{"content": "Patch", "status": "in_progress"}]}]}}})
            .to_string()
        };
        let stream = [end("start", false), end("view", false), end("done", true)].join("\n") + "\n";
        let seen: Mutex<Vec<Value>> = Mutex::new(vec![]);
        let sink = |ev: super::super::ToolEvent<'_>| {
            if let super::super::ToolEvent::Todos(phases) = ev {
                seen.lock().unwrap().push(phases.clone());
            }
        };
        let mut stdin = tokio::io::sink();
        drive_rpc(
            &mut stdin,
            stream.as_bytes(),
            "go",
            Some(&sink),
            None,
            &crate::crew::engine::TurnCancel::new(),
        )
        .await
        .unwrap();
        let seen = seen.into_inner().unwrap();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0][0]["tasks"][0]["content"], "Patch");
    }

    // The same stream into the crew's tape: the passing test run proves the claim, the failed call does not.
    #[tokio::test]
    async fn a_claim_is_proven_by_an_rpc_stream_and_not_by_a_failed_call() {
        use crate::crew::runner::{Tape, guard_strip_unproven};
        let tape = Tape::default();
        let sink = |ev: super::super::ToolEvent<'_>| {
            if let super::super::ToolEvent::Finished {
                tool,
                input,
                output,
                failed,
                ..
            } = ev
            {
                tape.record_finished("t1", tool, input, output, failed)
            }
        };
        let mut stdin = tokio::io::sink();
        drive_rpc(
            &mut stdin,
            STREAM.as_bytes(),
            "go",
            Some(&sink),
            None,
            &crate::crew::engine::TurnCancel::new(),
        )
        .await
        .unwrap();
        let ran = tape.of("t1");
        assert_eq!(ran.len(), 2, "the read is no command: {ran:?}");
        let (kept, removed) = guard_strip_unproven("All tests pass.", &ran);
        assert_eq!(kept, "All tests pass.");
        assert!(removed.is_empty());
        // Only the failed run: nothing proves it.
        let (kept, removed) = guard_strip_unproven("All tests pass.", &ran[1..]);
        assert!(kept.is_empty() && removed.len() == 1);
    }
}

#[cfg(all(test, unix))]
mod kill_tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::crew::engine::TurnCancel;
    use crate::crew::store::EngineConfig;

    fn gone(pid: u32) -> bool {
        match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => stat
                .rsplit(')')
                .next()
                .is_some_and(|r| r.trim_start().starts_with('Z')),
            Err(_) => !atlas_core::sys::pid_alive(pid),
        }
    }

    // #290: omp killed only its direct child, so the tool process omp had started (here a `bash` call's
    // `sleep`, a grandchild) outlived the turn. A fake omp speaks the RPC (a tool call starts, and
    // never ends), starts that tool process, and the turn is cancelled: nothing may be left.
    #[tokio::test]
    async fn cancelling_an_omp_turn_also_kills_the_tool_process_omp_started() {
        let tmp = tempfile::tempdir().unwrap();
        let pidfile = tmp.path().join("tool.pid");
        let bin = tmp.path().join("omp");
        std::fs::write(
            &bin,
            format!(
                "#!/bin/sh\nread -r _prompt\n\
                 printf '{{\"type\":\"tool_execution_start\",\"toolCallId\":\"c1\",\"toolName\":\"bash\",\"args\":{{}}}}\\n'\n\
                 (sleep 600 & echo $! > \"{}\"; wait) &\nwait\n",
                pidfile.display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let _lock = crate::crew::runner::TEST_BIN_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        crate::crew::engine::TEST_ENGINE_PROGRAM
            .set(Some(("omp".into(), bin.to_string_lossy().into_owned())));
        let cancel = TurnCancel::new();
        let turn = {
            let (dir, cancel) = (tmp.path().to_path_buf(), cancel.clone());
            tokio::spawn(async move {
                let engine = EngineConfig {
                    kind: "omp".into(),
                    provider: None,
                    base_url: None,
                    model: None,
                };
                let env = BTreeMap::new();
                run(TurnCtx {
                    engine: &engine,
                    session: CrewmateSession::default(),
                    prompt: "go",
                    crewmate_dir: &dir,
                    crewmate_id: "c1",
                    hook_port: 0,
                    hook_token: "",
                    pane_key: "",
                    gate_nonce: "",
                    extra_env: &env,
                    work_dir: dir.to_str().unwrap(),
                    tools: None,
                    text: None,
                    cancel: &cancel,
                    exec: &crate::crew::engine::Exec::local(),
                    mcp: &[],
                    health: None,
                    agui_dir: None,
                    standing: "",
                })
                .await
            })
        };
        let start = Instant::now();
        let tool = loop {
            if let Ok(s) = std::fs::read_to_string(&pidfile)
                && let Ok(pid) = s.trim().parse::<u32>()
            {
                break pid;
            }
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "omp never ran its tool"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert!(!gone(tool));

        cancel.fire();
        let err = turn
            .await
            .unwrap()
            .err()
            .expect("a cancelled turn is an error");
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        assert!(err.contains("cancel"), "{err}");
        let start = Instant::now();
        while !gone(tool) && start.elapsed() < atlas_core::scaling::HANG {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            gone(tool),
            "the tool process {tool} outlived the cancelled omp turn"
        );
    }
}
