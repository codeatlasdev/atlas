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

use super::settings::{self, Observed};
use super::{
    TurnCtx, TurnResult, classify_failure, coded, codes, launch, omp_mcp, program, split_code,
    tool_result_text, turn_timeout,
};

/// hostd's answer to one tool call omp itself asks about (`true`: allow): the same decision (`crew::approval`) the approval
/// extension asks for every call.
type Decision<'a> = std::pin::Pin<Box<dyn Future<Output = bool> + Send + 'a>>;
pub(super) type Approver<'a> = dyn Fn(String, Value) -> Decision<'a> + Send + Sync + 'a;

/// Ask hostd's decision route for `tool` with `input`, as the approval extension does, and fail closed: only an explicit
/// `allow` is a yes.
async fn hostd_allows(
    client: &reqwest::Client,
    ep: (u16, &str, &str, &str),
    tool: String,
    input: Value,
) -> bool {
    let (port, token, pane, turn) = ep;
    let sent = client
        .post(format!("http://127.0.0.1:{port}/hook/omp/decision"))
        .header("x-atlas-hook-token", token)
        .json(&json!({"pane_key": pane, "turn": turn, "payload": {"tool_name": tool, "tool_input": input}}))
        .timeout(EXTENSION_WAIT)
        .send()
        .await;
    match sent {
        Ok(r) if r.status().is_success() => r
            .json::<Value>()
            .await
            .is_ok_and(|v| v["decision"] == "allow"),
        _ => false,
    }
}

/// The answer to an `extension_ui_request` omp sent, and the note for the owner when hostd had to refuse a dialog.
/// `None` for the requests that are only presentation (`notify`, `setStatus`, `setWidget`, `setTitle`, `open_url`, a
/// `cancel` of an earlier dialog): they take no answer. Every dialog is answered, because omp waits for it for ever:
/// - a tool-approval `select` (`approval: true`) takes the `allow` hostd decided: the "Approve" choice, else "Deny";
/// - a `confirm` is answered no, and any other `select`, an `input`, an `editor`, an `ask` or a `form` is cancelled:
///   a crew task has no dialog to show (the owner's questions are the `ask_user` tool's cards).
fn ui_answer(req: &Value, allow: Option<bool>) -> Option<(Value, Option<String>)> {
    let method = req["method"].as_str()?;
    let id = &req["id"];
    let reply = |body: Value| {
        let mut r = json!({"type": "extension_ui_response", "id": id});
        r.as_object_mut()?.extend(body.as_object()?.clone());
        Some(r)
    };
    let title: String = req["title"]
        .as_str()
        .or_else(|| req["message"].as_str())
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(80)
        .collect();
    let refused = |what: &str| {
        Some(format!(
            "omp opened a {what} ({title}) that a crew task cannot show, and it was cancelled; a question for the owner goes through the ask_user tool"
        ))
    };
    match method {
        "select" if req["approval"] == true => {
            let options: Vec<&str> = req["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let pick = if allow == Some(true) {
                options
                    .iter()
                    .find(|o| o.eq_ignore_ascii_case("approve"))
                    .copied()
            } else {
                options
                    .iter()
                    .find(|o| o.eq_ignore_ascii_case("deny"))
                    .copied()
            };
            Some((
                reply(match pick {
                    Some(label) => json!({"value": label}),
                    None => json!({"cancelled": true}),
                })?,
                None,
            ))
        }
        "select" => Some((
            reply(json!({"cancelled": true}))?,
            refused("choice")?.into(),
        )),
        "confirm" => Some((
            reply(json!({"confirmed": false}))?,
            refused("question")?.into(),
        )),
        "input" | "editor" | "ask" | "form" => Some((
            reply(json!({"cancelled": true}))?,
            refused(if method == "form" || method == "ask" {
                "form"
            } else {
                "prompt"
            })?
            .into(),
        )),
        _ => None,
    }
}

/// The text of a tool-approval prompt's title (`Allow tool: bash\nCommand: ...`): the tool it asks about.
fn approval_tool(title: &str) -> Option<&str> {
    title
        .lines()
        .next()?
        .strip_prefix("Allow tool: ")
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// What an error of omp's provider (`prompt_result.error`, or an assistant message that ended with `stopReason: "error"`)
/// is as a coded task error.
fn provider_error(error: &Value) -> String {
    let message = error["message"]
        .as_str()
        .unwrap_or("the provider answered with an error");
    let status = error["httpStatus"].as_u64();
    let who = match (error["provider"].as_str(), error["model"].as_str()) {
        (Some(p), Some(m)) => format!(" ({p}/{m}"),
        (Some(p), None) => format!(" ({p}"),
        _ => String::new(),
    };
    let tail = match (who.is_empty(), status) {
        (true, Some(s)) => format!(" (HTTP {s})"),
        (false, Some(s)) => format!("{who}, HTTP {s})"),
        (false, None) => format!("{who})"),
        (true, None) => String::new(),
    };
    coded(
        classify_failure(status, message),
        format!("omp: {message}{tail}"),
    )
}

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

type RpcOut = (String, Option<String>, Option<UsageRecord>, Observed);

/// What the owner set for this crewmate that a resumed omp session would not take from its argv (a session keeps the model and
/// the level it was created with: #1064), sent to the live process before the prompt and answered before the prompt goes.
#[derive(Default)]
pub(super) struct Apply<'a> {
    /// `provider/id`: `set_model`. A name without a provider reaches omp as `--model` only.
    pub model: Option<&'a str>,
    /// `set_thinking_level`.
    pub thinking: Option<&'a str>,
}

impl<'a> Apply<'a> {
    fn of(engine: &'a crate::crew::store::EngineConfig) -> Self {
        Self {
            model: engine.model.as_deref().filter(|m| m.contains('/')),
            thinking: engine.settings.thinking.as_deref(),
        }
    }

    /// The commands, in the order omp takes them: the model first (it clamps the level to what the model takes).
    fn commands(&self) -> Vec<Value> {
        let mut v = Vec::new();
        if let Some((provider, id)) = self.model.and_then(|m| m.split_once('/')) {
            v.push(json!({"id": "sm", "type": "set_model", "provider": provider, "modelId": id}));
        }
        if let Some(level) = self.thinking {
            v.push(json!({"id": "th", "type": "set_thinking_level", "level": level}));
        }
        v
    }
}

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
    launch::start_outside(&mut cmd.env, ctx.crewmate_dir)?;
    cmd.arg("--cwd")
        .arg(ctx.work_dir)
        .arg("--mode")
        .arg("rpc")
        // No extension discovery: a dialog of one found in the user's or the project's folders would wait for an answer no one gives
        // (`extension_ui_request`). hostd's own package below is explicit (`--extension`), which loads under this flag.
        .arg("--no-extensions")
        .args(overlay_args(ctx.crewmate_dir))
        .args(compaction_args(ctx.crewmate_dir, ctx.engine)?)
        // The crewmate's model, level and model roles (`engine::settings`), for the session this turn starts; a resumed one
        // is told through the RPC below.
        .args(settings::omp_args(ctx.engine));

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
    } else if !ctx.standing.is_empty() {
        // A session omp starts keeps this system prompt for good (a new one on `--resume` is ignored): the task's rules,
        // apart from the conversation a compaction summary restates.
        cmd.arg("--append-system-prompt").arg(ctx.standing);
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

    // rustls is built without a provider: one is installed before the first client (as the MCP server does).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::new();
    let turn_secret = ctx.cancel.secret().unwrap_or_default();
    let approver = |tool: String, input: Value| -> Decision<'_> {
        let client = &client;
        let ep = (ctx.hook_port, ctx.hook_token, ctx.pane_key, turn_secret);
        Box::pin(async move { hostd_allows(client, ep, tool, input).await })
    };
    let apply = Apply::of(ctx.engine);
    let end = tokio::select! {
        r = drive_rpc(&mut writer, reader, ctx.prompt, ctx.tools, ctx.text, ctx.cancel, Some(&approver), &apply) => End::Rpc(r),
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
        // Most failures of the turn are coded already (`coded`): wrapping one again would hide its code from the runner.
        End::Rpc(r) => r.map_err(|e| {
            if split_code(&e).0.is_some() {
                e
            } else {
                format!("omp: {e}")
            }
        }),
        End::Stopped(why) => Err(format!("omp: {why}")),
    };

    // Always end the whole tree: the process is not expected to exit on its own, and the tools it
    // started must not outlive the turn.
    drop(guard);

    let (reply, new_session_file, usage, observed) = result?;

    Ok(TurnResult {
        reply,
        session: CrewmateSession {
            session_id: None,
            session_file: new_session_file.or(ctx.session.session_file),
            created_at: ctx.session.created_at,
            fork: false,
        },
        usage,
        observed: Some(observed),
    })
}

/// [`drive_rpc`] with only a text sink, for a test of what the engine says of the reply.
#[cfg(all(test, unix))]
pub(super) async fn drive_rpc_for_test(
    stdin: &mut (impl tokio::io::AsyncWrite + Unpin),
    stdout: impl tokio::io::AsyncRead + Unpin,
    text: &super::TextSink<'_>,
) -> Result<(String, Option<String>, Option<UsageRecord>), String> {
    let (reply, file, usage, _) = drive_rpc(
        stdin,
        stdout,
        "go",
        None,
        Some(text),
        &super::TurnCancel::new(),
        None,
        &Apply::default(),
    )
    .await?;
    Ok((reply, file, usage))
}

/// [`drive_rpc`] with the owner's settings, for a test of what is sent before the prompt and what is read back.
#[cfg(all(test, unix))]
pub(super) async fn drive_rpc_applying_for_test(
    stdin: &mut (impl tokio::io::AsyncWrite + Unpin),
    stdout: impl tokio::io::AsyncRead + Unpin,
    apply: Apply<'_>,
    tools: Option<&super::ToolSink<'_>>,
) -> Result<RpcOut, String> {
    drive_rpc(
        stdin,
        stdout,
        "go",
        tools,
        None,
        &super::TurnCancel::new(),
        None,
        &apply,
    )
    .await
}

/// Send the prompt, collect the reply, obtain the session file path.
#[allow(clippy::too_many_arguments)]
async fn drive_rpc(
    stdin: &mut (impl tokio::io::AsyncWrite + Unpin),
    stdout: impl tokio::io::AsyncRead + Unpin,
    prompt: &str,
    tools: Option<&super::ToolSink<'_>>,
    text: Option<&super::TextSink<'_>>,
    cancel: &super::TurnCancel,
    approver: Option<&Approver<'_>>,
    apply: &Apply<'_>,
) -> Result<RpcOut, String> {
    let mut lines = BufReader::new(stdout).lines();
    // Arguments of the tool calls that started, by call id: the end event carries the output only.
    let mut started: BTreeMap<String, (String, Value)> = BTreeMap::new();

    let prompt_msg = serde_json::json!({
        "id": "r1",
        "type": "prompt",
        "message": prompt,
    });
    // With the sub-agents' subscription right behind it, so both places that send the prompt send both.
    let prompt_msg = format!("{prompt_msg}\n{}", super::omp_chat::SUBSCRIBE);
    // The owner's settings first, and the prompt only once each was answered: a prompt sent beside them could start the turn on
    // the model and level the session was created with, and a refused one must cost no model call.
    let setup = apply.commands();
    let mut awaiting = setup.len();
    for cmd in &setup {
        stdin
            .write_all(format!("{cmd}\n").as_bytes())
            .await
            .map_err(|e| format!("write settings: {e}"))?;
    }
    if awaiting == 0 {
        stdin
            .write_all(format!("{prompt_msg}\n").as_bytes())
            .await
            .map_err(|e| format!("write prompt: {e}"))?;
    }
    stdin.flush().await.map_err(|e| format!("flush: {e}"))?;
    let mut observed = Observed::default();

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
    // omp printed its `ready` frame: it started. The first line it printed that is not an event says why when it did not.
    let mut ready = false;
    let mut stray: Option<String> = None;
    // The call omp started last: the tool-approval prompt that follows is about it.
    let mut last_started: Option<(String, Value)> = None;
    // The text of the last assistant message, for a turn whose `agent_end` carried none; and the error of the last one that
    // ended with `stopReason: "error"`.
    let mut last_text = String::new();
    let mut last_error: Option<Value> = None;
    let mut steered = false;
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
            // The first line says it; what follows tells how to mend it (variables, a file in the server's home) or is a stack
            // trace: not for a person who reads the chat.
            if stray.is_none() && !line.trim().is_empty() {
                stray = Some(line.trim().chars().take(300).collect());
            }
            continue;
        };

        if let Some(sink) = tools {
            super::omp_chat::frame(&val, sink);
        }
        match val.get("type").and_then(|t| t.as_str()) {
            Some("ready") => ready = true,
            // omp says why it cannot go on (a saved session whose model is gone, a session file it cannot write): the turn is over.
            Some("notice") if val["level"] == "error" => {
                let message = val["message"].as_str().unwrap_or("omp reported an error");
                return Err(if val["source"] == "session-model-restore" {
                    coded(
                        codes::SESSION_LOST,
                        format!("omp: {message} (the saved conversation cannot be continued)"),
                    )
                } else {
                    coded(codes::PROVIDER_ERROR, format!("omp: {message}"))
                });
            }
            // omp asks the host for an answer and waits for ever without one (`extension_ui_request`): its own tool-approval prompt,
            // the `ask` tool's form, a dialog of an extension. Every one is answered.
            Some("extension_ui_request") => {
                let allow = if val["method"] == "select" && val["approval"] == true {
                    let tool = approval_tool(val["title"].as_str().unwrap_or_default());
                    match (approver, tool) {
                        (Some(ask), Some(tool)) => {
                            let input = last_started
                                .as_ref()
                                .filter(|(n, _)| n == tool)
                                .map_or(Value::Null, |(_, a)| a.clone());
                            Some(ask(tool.to_string(), input).await)
                        }
                        _ => Some(false),
                    }
                } else {
                    None
                };
                if let Some((answer, note)) = ui_answer(&val, allow) {
                    let _ = stdin.write_all(format!("{answer}\n").as_bytes()).await;
                    if let Some(note) = note {
                        if let Some(sink) = tools {
                            sink(super::ToolEvent::Note(&note));
                            sink(super::ToolEvent::Notice {
                                code: "dialog_cancelled",
                                params: &[("dialog", val["method"].as_str().unwrap_or_default())],
                            });
                        }
                        // omp's tool gets "cancelled"; the agent is also told what to do instead, once.
                        if !steered {
                            steered = true;
                            let steer = json!({"id": "s1", "type": "steer", "message":
                                "Atlas cannot show you dialogs, so yours was cancelled. To ask the owner something, call the atlas ask_user tool."});
                            let _ = stdin.write_all(format!("{steer}\n").as_bytes()).await;
                        }
                    }
                    let _ = stdin.flush().await;
                }
            }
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
                last_started = Some((name.clone(), args.clone()));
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
                    super::pictures_of((id, &name, &args), &val["result"]["content"], sink);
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
                if val["message"]["stopReason"] == "error" {
                    last_error = Some(json!({
                        "message": val["message"]["errorMessage"],
                        "httpStatus": val["message"]["errorStatus"],
                        "provider": val["message"]["provider"],
                        "model": val["message"]["model"],
                    }));
                } else if let Some(t) = extract_text(&val["message"]) {
                    last_text = t;
                }
            }
            Some("prompt_result") if val.get("id").and_then(|v| v.as_str()) == Some("r1") => {
                // A failed provider turn is not a failed command: `agent_end` comes as usual and the failure is here.
                match val["status"].as_str() {
                    Some("error") => return Err(provider_error(&val["error"])),
                    Some("aborted") if !aborted => {
                        return Err(coded(codes::PROVIDER_ERROR, "omp: the turn was aborted"));
                    }
                    _ => {}
                }
                prompt_done = true;
                // Ask for session state so we can resume next turn.
                let get_state = serde_json::json!({"id": "g", "type": "get_state"}).to_string();
                let _ = stdin.write_all(format!("{get_state}\n").as_bytes()).await;
                let _ = stdin.flush().await;
            }
            Some("prompt_result") => {}
            // omp's answer to a setting of the owner's (`Apply`): refused, the turn does not start; the last one answered sends the prompt.
            Some("response") if matches!(val["id"].as_str(), Some("sm" | "th")) => {
                if val["success"] != true {
                    let what = val["error"].as_str().unwrap_or("omp refused it");
                    return Err(if val["id"] == "sm" {
                        coded(codes::MODEL_UNAVAILABLE, format!("omp: {what}"))
                    } else {
                        coded(
                            codes::PROVIDER_ERROR,
                            format!("omp: it did not take the thinking level: {what}"),
                        )
                    });
                }
                awaiting = awaiting.saturating_sub(1);
                if awaiting == 0 {
                    stdin
                        .write_all(format!("{prompt_msg}\n").as_bytes())
                        .await
                        .map_err(|e| format!("write prompt: {e}"))?;
                    stdin.flush().await.map_err(|e| format!("flush: {e}"))?;
                }
            }
            Some("response") if val.get("id").and_then(|v| v.as_str()) == Some("g") => {
                let state = &val["data"];
                observed = Observed {
                    thinking: state["thinkingLevel"].as_str().map(str::to_string),
                    model: state["model"]["id"]
                        .as_str()
                        .map(|id| match state["model"]["provider"].as_str() {
                            Some(p) => format!("{p}/{id}"),
                            None => id.to_string(),
                        }),
                };
                if let (Some(sink), Some(wanted)) = (tools, apply.thinking)
                    && let Some(note) = settings::clamped_note("omp", wanted, &observed)
                {
                    sink(super::ToolEvent::Note(&note));
                }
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

    // The stream ended before the prompt was answered: omp never started (it prints `ready` first), or it died mid-turn.
    if !prompt_done && !aborted {
        return Err(if ready {
            coded(codes::PROVIDER_ERROR, "omp ended before the turn did")
        } else if let Some(said) = stray {
            // What it printed says why: no model or no sign-in is the sign-in's code, anything else is "did not start".
            let code = match classify_failure(None, &said) {
                codes::PROVIDER_ERROR => codes::NOT_STARTED,
                other => other,
            };
            coded(code, format!("omp did not start: {said}"))
        } else {
            coded(
                codes::NOT_STARTED,
                "omp did not start: it exited before it was ready",
            )
        });
    }
    if reply.trim().is_empty() {
        reply = last_text;
    }
    // A turn that was not cut short by hostd ends with words, or with an error that says why not.
    if !aborted && reply.trim().is_empty() {
        return Err(match last_error {
            Some(e) => provider_error(&e),
            None => coded(codes::NO_REPLY, "omp ended the turn without a reply"),
        });
    }

    let usage = (usage.input_tokens.is_some() || usage.output_tokens.is_some()).then_some(usage);

    Ok((reply, session_file, usage, observed))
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

/// `--config omp-compaction.yml` when the crewmate has a compaction threshold: its own file, so hostd's own overlay (shared with the
/// one-shots) never changes under another task of the crewmate.
fn compaction_args(
    crewmate_dir: &std::path::Path,
    engine: &crate::crew::store::EngineConfig,
) -> Result<Vec<String>, String> {
    let body = settings::omp_overlay(&engine.settings);
    if body.is_empty() {
        return Ok(vec![]);
    }
    let path = crewmate_dir.join("omp-compaction.yml");
    // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
    if std::fs::read_to_string(&path).ok().as_deref() != Some(body.as_str()) {
        // tree-access: hostd's own engine files in ctx.crewmate_dir (crew-runtime under isolation, which the crewmate cannot write)
        std::fs::write(&path, body).map_err(|e| format!("omp compaction overlay: {e}"))?;
    }
    Ok(vec!["--config".into(), path.to_string_lossy().into_owned()])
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
        let out = |reply: &str| -> RpcOut { (reply.to_string(), None, None, Observed::default()) };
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
        // Its own home: asking a version must not touch the person's.
        let own = tempfile::tempdir().unwrap();
        let Ok(out) = std::process::Command::new("omp")
            .env("HOME", own.path())
            .env("PI_CODING_AGENT_DIR", own.path())
            .arg("--version")
            .output()
        else {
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
                .env("HOME", t.path())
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
        let (reply, session_file, ..) = drive_rpc(
            &mut stdin,
            STREAM.as_bytes(),
            "go",
            Some(&sink),
            None,
            &crate::crew::engine::TurnCancel::new(),
            None,
            &Apply::default(),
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
        // The turn ends with words, as every completed turn does.
        let stream = [end("start", false), end("view", false), end("done", true)].join("\n")
            + "\n{\"type\":\"agent_end\",\"messages\":[{\"role\":\"assistant\",\"content\":\"ok\"}]}\n{\"type\":\"prompt_result\",\"id\":\"r1\"}\n";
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
            None,
            &Apply::default(),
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
            None,
            &Apply::default(),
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
                    settings: Default::default(),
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

/// How a turn ends when omp reports a failure, and how its dialogs are answered. `testdata/omp-error-auth.jsonl`,
/// `omp-approval-prompt.jsonl` and `omp-notice-restore.jsonl` are RECORDED from omp 19.6.1 `--mode rpc`: the first against a
/// stand-in Anthropic API that answers 401, the second with `tools.approvalMode: always-ask` (omp's own approval prompt for
/// a `bash` call, `testdata/fake_anthropic.mjs` as the model; the stream is cut at the prompt), the third by resuming a
/// session file whose model no longer exists (omp prints the notice and exits 1 with no `ready`). Bulky `message_update`,
/// `available_commands_update` and status widgets removed. The others are written by hand and say so.
#[cfg(all(test, unix))]
mod failure_tests {
    use std::sync::Mutex;

    use super::*;
    use crate::crew::engine::{TurnCancel, split_code};

    const AUTH_ERROR: &str = include_str!("testdata/omp-error-auth.jsonl");
    const APPROVAL: &str = include_str!("testdata/omp-approval-prompt.jsonl");
    const RESTORE: &str = include_str!("testdata/omp-notice-restore.jsonl");

    async fn drive(
        stream: &str,
        approver: Option<&Approver<'_>>,
    ) -> (Result<RpcOut, String>, String, Vec<String>) {
        let notes = Mutex::new(vec![]);
        let sink = |ev: crate::crew::engine::ToolEvent<'_>| {
            if let crate::crew::engine::ToolEvent::Note(n) = ev {
                notes.lock().unwrap().push(n.to_string());
            }
        };
        let mut stdin: Vec<u8> = vec![];
        let r = drive_rpc(
            &mut stdin,
            stream.as_bytes(),
            "go",
            Some(&sink),
            None,
            &TurnCancel::new(),
            approver,
            &Apply::default(),
        )
        .await;
        (
            r,
            String::from_utf8(stdin).unwrap(),
            notes.into_inner().unwrap(),
        )
    }

    fn err(r: &Result<RpcOut, String>) -> (Option<&'static str>, &str) {
        split_code(
            r.as_ref()
                .err()
                .unwrap_or_else(|| panic!("the turn must fail: {r:?}")),
        )
    }

    // Before: `prompt_result.status: "error"` fell into `_ => {}`, the reply was "" and the task ended `done` with no text.
    #[tokio::test]
    async fn a_provider_error_fails_the_turn_with_the_providers_message_and_a_code() {
        let (r, ..) = drive(AUTH_ERROR, None).await;
        let (code, msg) = err(&r);
        assert_eq!(code, Some(codes::NEEDS_SIGNIN));
        assert!(msg.contains("invalid x-api-key"), "{msg}");
        assert!(
            msg.contains("HTTP 401") && msg.contains("anthropic/claude-haiku-4-5"),
            "{msg}"
        );
    }

    #[tokio::test]
    async fn a_model_call_that_ended_in_error_is_the_error_when_the_prompt_result_does_not_say() {
        // [hand-written] an older omp's `prompt_result` has no status; the assistant message says it.
        let stream = concat!(
            r#"{"type":"message_end","message":{"role":"assistant","content":[],"provider":"openai","model":"gpt-x","stopReason":"error","errorStatus":429,"errorMessage":"Rate limit reached"}}"#,
            "\n",
            r#"{"type":"agent_end","messages":[{"role":"assistant","content":[]}]}"#,
            "\n",
            r#"{"type":"prompt_result","id":"r1"}"#,
            "\n",
            r#"{"type":"response","id":"g","data":{"sessionFile":"/s.jsonl"}}"#,
            "\n",
        );
        let (r, ..) = drive(stream, None).await;
        let (code, msg) = err(&r);
        assert_eq!(code, Some(codes::RATE_LIMITED));
        assert!(msg.contains("Rate limit reached"), "{msg}");
    }

    #[tokio::test]
    async fn an_error_notice_before_ready_is_the_error_and_a_lost_session_is_said_so() {
        let (r, ..) = drive(RESTORE, None).await;
        let (code, msg) = err(&r);
        assert_eq!(code, Some(codes::SESSION_LOST));
        assert!(
            msg.contains("Could not restore model nopeprov/no-such-model-9"),
            "{msg}"
        );
        // [hand-written] any other error notice is a provider error.
        let other = r#"{"type":"notice","level":"error","message":"cannot write the session","source":"session-persistence"}"#;
        let (r, ..) = drive(&format!("{other}\n"), None).await;
        assert_eq!(err(&r).0, Some(codes::PROVIDER_ERROR));
    }

    #[tokio::test]
    async fn an_omp_that_exits_before_ready_did_not_start_and_says_what_it_printed() {
        let (r, ..) = drive("", None).await;
        assert_eq!(err(&r).0, Some(codes::NOT_STARTED));
        let (r, ..) = drive("error: unknown option '--nope'\n", None).await;
        let (code, msg) = err(&r);
        assert_eq!(code, Some(codes::NOT_STARTED));
        assert!(msg.contains("unknown option '--nope'"), "{msg}");
        // RECORDED (omp 19.6.1, an agent dir with no credentials, no key in the environment): omp says it has no model and exits
        // before `ready`. Dogfood B4: the task ended `done` with an empty reply. It is the sign-in's code, and says what omp said.
        let (r, ..) = drive(include_str!("testdata/omp-no-model.txt"), None).await;
        let (code, msg) = err(&r);
        assert_eq!(code, Some(codes::NEEDS_SIGNIN));
        assert!(msg.contains("No default model selected"), "{msg}");
        // After `ready` the same end is a death mid-turn, not "did not start".
        let (r, ..) = drive("{\"type\":\"ready\"}\n", None).await;
        assert_eq!(err(&r).0, Some(codes::PROVIDER_ERROR));
    }

    #[tokio::test]
    async fn a_turn_that_ends_with_no_text_fails_instead_of_finishing_done() {
        // [hand-written] a completed prompt whose assistant message has no text.
        let stream = concat!(
            r#"{"type":"agent_end","messages":[{"role":"assistant","content":[{"type":"toolCall","id":"c"}]}]}"#,
            "\n",
            r#"{"type":"prompt_result","id":"r1","status":"completed"}"#,
            "\n",
            r#"{"type":"response","id":"g","data":{"sessionFile":"/s.jsonl"}}"#,
            "\n",
        );
        let (r, ..) = drive(stream, None).await;
        assert_eq!(err(&r).0, Some(codes::NO_REPLY));
    }

    #[tokio::test]
    async fn a_prompt_that_was_aborted_by_nobody_here_fails() {
        let stream = "{\"type\":\"prompt_result\",\"id\":\"r1\",\"status\":\"aborted\"}\n";
        let (r, ..) = drive(stream, None).await;
        assert_eq!(err(&r).0, Some(codes::PROVIDER_ERROR));
    }

    fn approver<'a>(
        seen: &'a Mutex<Vec<(String, Value)>>,
        allow: bool,
    ) -> impl Fn(String, Value) -> Decision<'a> + Send + Sync + 'a {
        move |tool, input| {
            seen.lock().unwrap().push((tool, input));
            Box::pin(async move { allow })
        }
    }

    // Before: omp's own approval prompt was never answered, and the tool call waited for the 2 h cap.
    #[tokio::test]
    async fn omps_own_approval_prompt_gets_hostds_decision_about_the_call_it_names() {
        for (allow, label) in [(true, "Approve"), (false, "Deny")] {
            let seen = Mutex::new(vec![]);
            let ask = approver(&seen, allow);
            let (_, stdin, notes) = drive(APPROVAL, Some(&ask)).await;
            let answer = stdin
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v["type"] == "extension_ui_response")
                .unwrap_or_else(|| panic!("no answer in {stdin}"));
            assert_eq!(answer["id"], "15f6abe13b9fc036");
            assert_eq!(answer["value"], label, "allow={allow}");
            // hostd is asked about the call omp named, with the arguments omp started it with.
            assert_eq!(
                *seen.lock().unwrap(),
                [("bash".to_string(), json!({"command": "echo hi"}))]
            );
            assert!(
                notes.is_empty(),
                "an approval is no refused dialog: {notes:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_approval_prompt_with_nobody_to_decide_is_denied() {
        let (_, stdin, _) = drive(APPROVAL, None).await;
        assert!(stdin.contains(r#""value":"Deny""#), "{stdin}");
    }

    #[tokio::test]
    async fn every_other_dialog_is_answered_and_the_task_says_what_was_cancelled() {
        // [hand-written] shapes of docs `rpc.md` "Extension UI Sub-Protocol"; presentation requests take no answer.
        let req = |id: &str, extra: Value| {
            let mut v = json!({"type": "extension_ui_request", "id": id});
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            format!("{v}\n")
        };
        let stream = [
            req("n1", json!({"method": "notify", "message": "hi"})),
            req(
                "s1",
                json!({"method": "select", "title": "Pick one", "options": ["a", "b"]}),
            ),
            req(
                "c1",
                json!({"method": "confirm", "title": "Sure?", "message": "Really?"}),
            ),
            req("i1", json!({"method": "input", "title": "Name?"})),
            req("e1", json!({"method": "editor", "title": "Edit"})),
            req("f1", json!({"method": "form", "html": "<form></form>"})),
            req("a1", json!({"method": "ask", "questions": []})),
        ]
        .concat();
        let (_, stdin, notes) = drive(&stream, None).await;
        let answers: Vec<Value> = stdin
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] == "extension_ui_response")
            .collect();
        let ids: Vec<&str> = answers.iter().filter_map(|a| a["id"].as_str()).collect();
        assert_eq!(ids, ["s1", "c1", "i1", "e1", "f1", "a1"], "{stdin}");
        for a in &answers {
            if a["id"] == "c1" {
                assert_eq!(a["confirmed"], false);
            } else {
                assert_eq!(a["cancelled"], true, "{a}");
            }
        }
        assert_eq!(notes.len(), 6, "one note per refused dialog: {notes:?}");
        assert!(
            notes[0].contains("Pick one") && notes[0].contains("cancelled"),
            "{notes:?}"
        );
        // The agent is told once what to do instead.
        assert_eq!(stdin.matches(r#""type":"steer""#).count(), 1, "{stdin}");
        assert!(stdin.contains("ask_user"), "{stdin}");
    }

    // What the real omp 19.7 printed for `set_model`, `set_thinking_level`, a prompt and `get_state` (`systemPrompt` and `dumpTools`
    // of the state left out: 37 KB hostd never reads).
    const THINKING: &str = include_str!("testdata/omp-thinking.jsonl");

    fn commands_written(stdin: &[u8]) -> Vec<Value> {
        String::from_utf8_lossy(stdin)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    // The setting reaches a session that already has a level: the RPC commands go first, the prompt only after both were answered,
    // and the level the engine reports at the end is what the turn ran at (`effective` of `crewmate_list`).
    #[tokio::test]
    async fn the_owners_model_and_level_are_set_on_the_live_session_before_the_prompt_goes() {
        let mut stdin: Vec<u8> = vec![];
        let apply = Apply {
            model: Some("anthropic/claude-haiku-4-5"),
            thinking: Some("low"),
        };
        let (reply, _, _, seen) =
            drive_rpc_applying_for_test(&mut stdin, THINKING.as_bytes(), apply, None)
                .await
                .unwrap();
        assert_eq!(reply, "done");
        let sent = commands_written(&stdin);
        let kinds: Vec<_> = sent.iter().map(|c| c["type"].as_str().unwrap()).collect();
        assert_eq!(
            kinds,
            [
                "set_model",
                "set_thinking_level",
                "prompt",
                "set_subagent_subscription",
                "get_state"
            ]
        );
        assert_eq!(sent[0]["provider"], "anthropic");
        assert_eq!(sent[0]["modelId"], "claude-haiku-4-5");
        assert_eq!(sent[1]["level"], "low");
        assert_eq!(seen.thinking.as_deref(), Some("low"));
        assert_eq!(seen.model.as_deref(), Some("anthropic/claude-haiku-4-5"));
    }

    // No setting, no extra command: an omp with nothing set is spoken to as before.
    #[tokio::test]
    async fn with_nothing_set_the_prompt_is_the_first_command() {
        let mut stdin: Vec<u8> = vec![];
        let stream = THINKING
            .lines()
            .filter(|l| !l.contains(r#""id":"sm""#) && !l.contains(r#""id":"th""#))
            .collect::<Vec<_>>()
            .join("\n");
        drive_rpc_applying_for_test(&mut stdin, stream.as_bytes(), Apply::default(), None)
            .await
            .unwrap();
        let kinds: Vec<_> = commands_written(&stdin)
            .iter()
            .map(|c| c["type"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(kinds, ["prompt", "set_subagent_subscription", "get_state"]);
    }

    // omp clamps a level its model does not take: the task says so, and the observed level is what is kept.
    #[tokio::test]
    async fn a_level_omp_ran_differently_is_said_in_the_task() {
        let notes = Mutex::new(Vec::<String>::new());
        let sink = |ev: crate::crew::engine::ToolEvent<'_>| {
            if let crate::crew::engine::ToolEvent::Note(n) = ev {
                notes.lock().unwrap().push(n.to_string());
            }
        };
        let mut stdin: Vec<u8> = vec![];
        let apply = Apply {
            model: None,
            thinking: Some("xhigh"),
        };
        let (.., seen) =
            drive_rpc_applying_for_test(&mut stdin, THINKING.as_bytes(), apply, Some(&sink))
                .await
                .unwrap();
        assert_eq!(seen.thinking.as_deref(), Some("low"));
        let notes = notes.into_inner().unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(
            notes[0].contains("'low'") && notes[0].contains("'xhigh'"),
            "{notes:?}"
        );
    }

    // A model omp does not have refuses the turn with the model code, and no prompt was sent: no call is made on the old model.
    #[tokio::test]
    async fn a_refused_model_ends_the_turn_before_any_prompt() {
        let refused = concat!(
            r#"{"type":"ready","protocolVersion":1}"#,
            "\n",
            r#"{"id":"sm","type":"response","command":"set_model","success":false,"error":"Model not found: nope/x"}"#,
            "\n"
        );
        let mut stdin: Vec<u8> = vec![];
        let apply = Apply {
            model: Some("nope/x"),
            thinking: Some("low"),
        };
        let r = drive_rpc_applying_for_test(&mut stdin, refused.as_bytes(), apply, None).await;
        let e = r.unwrap_err();
        let (code, msg) = split_code(&e);
        assert_eq!(code, Some(codes::MODEL_UNAVAILABLE));
        assert!(msg.contains("Model not found: nope/x"), "{msg}");
        assert!(
            commands_written(&stdin)
                .iter()
                .all(|c| c["type"] != "prompt"),
            "no prompt after a refused model"
        );
    }
}
