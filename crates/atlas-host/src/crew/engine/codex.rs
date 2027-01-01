//! Codex engine — `codex exec --json`: one JSONL event per line (`thread.started`, `item.*`, `turn.*`).

use crate::engine_events::{ChildKind, ItemState};
use std::path::Path;

use serde_json::{Value, json};

use crate::crew::store::{CrewmateSession, UsageRecord};
use crate::paths;

use super::launch::McpServer;
use super::{
    TextEvent, ToolEvent, ToolSink, TurnCtx, TurnResult, classify_failure, coded, codes, launch,
    program, tool_result_text,
};
use crate::crew::spawn::layout;

/// The most of the reply file hostd reads from a crewmate's tree.
const MAX_REPLY: u64 = 4 << 20;

/// Build the codex argv (excluding the binary name) for one turn.
///
/// `session_id` is the prior `thread_id`; `None` for first turn.
/// `result_file` receives the final assistant message text.
/// `mcp` is the atlas MCP server, given to this run only as `-c mcp_servers.atlas.*` overrides.
/// `gate` is hostd's decision in front of every tool call (`engine::gate::codex_overrides`).
pub(crate) fn exec_args(
    session_id: Option<&str>,
    result_file: &Path,
    prompt: &str,
    mcp: &McpServer,
    gate: &[String],
) -> Vec<String> {
    let mut v = vec!["exec".to_string()];
    if let Some(id) = session_id {
        v.push("resume".to_string());
        v.push(id.to_string());
    }
    v.push("--json".to_string());
    v.push("--output-last-message".to_string());
    v.push(result_file.to_string_lossy().to_string());
    v.push("--dangerously-bypass-hook-trust".to_string());
    v.push("--skip-git-repo-check".to_string());
    v.extend(mcp.codex_overrides());
    v.extend(gate.iter().cloned());
    v.push(prompt.to_string());
    v
}

/// What names this turn's reply file and the item ids of its stream: the same for the hostd that takes the turn up
/// (`engine::held`), which has the turn's secret.
fn stamp(cancel: &super::TurnCancel) -> String {
    crate::crew::audit::digest(&cancel.secret().map_or_else(paths::new_id, str::to_string))
}

/// `reply`, or for a held turn with none the last message of the stream: a hostd killed after it read and removed the
/// reply file has the same words in the journal.
fn journaled_reply(reply: String, exec: &launch::Exec, stdout: &str) -> String {
    if !reply.is_empty() || !exec.is_held_turn() {
        return reply;
    }
    stdout
        .lines()
        .rev()
        .find_map(agent_message)
        .map_or(reply, |m| m.trim().to_string())
}

/// The reply codex wrote to the file hostd named; a missing one is an empty reply.
fn reply_file(path: &std::path::Path) -> Result<String, String> {
    // tree-access: ctx.crewmate_dir and the result file are hostd's own (crew-runtime under isolation)
    match crate::care::limits::read_text(path, MAX_REPLY) {
        Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Err(e.to_string()),
        read => Ok(read.unwrap_or_default()),
    }
}

pub(super) async fn run(ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    // tree-access: ctx.crewmate_dir and the result file are hostd's own (crew-runtime under isolation)
    std::fs::create_dir_all(ctx.crewmate_dir)
        .map_err(|e| format!("codex: create crewmate_dir: {e}"))?;

    // codex writes the last agent message to this file. An isolated crewmate cannot write into `crew-runtime`
    // (the agent reads it, never changes it), so its file is a name directly in its work tree, which it owns and
    // hostd (the crew group) reads beneath the tree and removes. Otherwise the crewmate's dir, as before.
    let stamp = stamp(ctx.cancel);
    let name = format!("codex-out-{}.txt", &stamp[..32]);
    let isolated = ctx.exec.is_isolated();
    let work = Path::new(ctx.work_dir);
    let result_file = if isolated {
        work.join(format!(".atlas-{name}"))
    } else {
        ctx.crewmate_dir.join(&name)
    };

    let mut cmd = ctx.command(&program("codex"));
    // An isolated crewmate runs in a CODEX_HOME hostd owns everything codex reads as configuration of (`codex_home`): its own
    // `~/.codex` cannot give codex a hook or trust a project. A home hostd cannot render (the crewmate filled the disk,
    // the root helper is older than the directory) is no reason to run in the crewmate's own: the turn fails and says why.
    if isolated {
        let home = super::codex_home::dir(ctx.crewmate_dir);
        if !super::codex_home::ensure(&home, ctx.engine) {
            return Err(format!(
                "codex: hostd could not make the sealed codex home {} (the root helper may be older than hostd: run atlas crew update); the turn did not start",
                home.display()
            ));
        }
        cmd.env("CODEX_HOME", home.to_string_lossy());
        for (k, v) in super::gate::CODEX_SHELL_ENV {
            cmd.env(k, v);
        }
    }
    // The crewmate's reasoning effort goes with the gate's overrides: `-c` of this run, a resumed thread included.
    let mut overrides = super::gate::codex_overrides(&ctx.engine.kind);
    overrides.extend(super::settings::codex_args(ctx.engine));
    cmd.args(exec_args(
        ctx.session.session_id.as_deref(),
        &result_file,
        ctx.prompt,
        &ctx.mcp_server(),
        &overrides,
    ));

    // Prefix every item id with a turn-unique token so ids like `item_0`, `item_1` do not collide
    // across turns. Codex starts a new process per turn, so the ids reset each time.
    let turn_id = &stamp[32..40]; // 8 hex chars is plenty to distinguish turns
    // The thread, as soon as codex prints it (its first event): a turn hostd cuts at a held call never prints its end.
    let mut printed: Option<String> = None;
    let mut on_line = |line: &str| {
        if printed.is_none() && line.contains("thread.started") {
            printed = thread_started(line);
            if let (Some(id), Some(sink)) = (&printed, ctx.tools) {
                sink(super::ToolEvent::Session(id));
            }
        }
        if let Some(sink) = ctx.tools {
            tool_call(line, sink, turn_id);
        }
        // Codex has no partial messages: a message arrives whole, when it is complete (earlier than the end of the turn).
        if let Some(sink) = ctx.text
            && let Some(text) = agent_message(line)
        {
            sink(TextEvent::Delta(&text));
            sink(TextEvent::End);
        }
        true
    };
    let out = launch::output_lines(ctx.exec, cmd, ctx.cancel, "codex", Some(&mut on_line)).await;
    let (engine, session) = (ctx.engine, ctx.session);
    let out = match out {
        Ok(out) => out,
        // A held call suspended the run (`runner::suspend`): codex cannot end its turn itself, so hostd killed it. Its thread
        // is in codex's store with the call and no result, and `exec resume` continues it.
        Err(e) => {
            let Some(cut) = super::cut_at_hold(ctx.cancel, printed, &session) else {
                return Err(e);
            };
            // tree-access: ctx.crewmate_dir and the result file are hostd's own (crew-runtime under isolation); an isolated
            // crewmate's name in its work tree is removed as the end of any turn does (unlink never follows the last link)
            let _ = std::fs::remove_file(&result_file);
            return Ok(cut);
        }
    };

    if !out.success() {
        return Err(failure(&out, session.session_id.is_some()));
    }

    // Parse JSONL stdout for session id and usage.
    let stdout = out.stdout.as_str();
    let mut thread_id: Option<String> = session.session_id.clone();
    let mut usage = UsageRecord {
        model: engine.model.clone(),
        input_tokens: None,
        output_tokens: None,
        cache_read: None,
        cache_write: None,
        cost_usd: None,
        duration_ms: None,
    };

    for line in stdout.lines() {
        let Ok(val) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match val.get("type").and_then(|t| t.as_str()) {
            Some("thread.started") => {
                if let Some(id) = val.get("thread_id").and_then(|v| v.as_str()) {
                    thread_id = Some(id.to_string());
                }
            }
            // The tokens of the turn (one `turn.completed` per `exec`).
            Some("turn.completed") => {
                let u = &val["usage"];
                usage.input_tokens = u["input_tokens"].as_u64().or(usage.input_tokens);
                usage.output_tokens = u["output_tokens"].as_u64().or(usage.output_tokens);
                usage.cache_read = u["cached_input_tokens"].as_u64().or(usage.cache_read);
                usage.cache_write = u["cache_write_input_tokens"].as_u64().or(usage.cache_write);
            }
            _ => {}
        }
    }

    // Reply is the content of the output file; empty string if missing.
    let reply = if isolated {
        let rel = format!(".atlas-{name}");
        let text = layout::read_beneath(work, &rel, MAX_REPLY).unwrap_or_default();
        // tree-access: the name is ours and `work/` is an entry of the root-owned slug dir; unlink never follows the last link
        let _ = std::fs::remove_file(&result_file);
        text
    } else {
        // tree-access: ctx.crewmate_dir and the result file are hostd's own (crew-runtime under isolation)
        let text = reply_file(&result_file);
        // tree-access: ctx.crewmate_dir and the result file are hostd's own (crew-runtime under isolation)
        let _ = std::fs::remove_file(&result_file);
        text?
    }
    .trim()
    .to_string();
    let reply = journaled_reply(reply, ctx.exec, stdout);

    let usage = (usage.input_tokens.is_some() || usage.output_tokens.is_some()).then_some(usage);

    Ok(TurnResult {
        reply,
        session: CrewmateSession {
            session_id: thread_id,
            session_file: None,
            created_at: session.created_at,
            fork: false,
        },
        usage,
        observed: None,
    })
}

/// The coded error of a codex that exited non-zero: what its stream says (the last `turn.failed`, or the `error` event
/// before it) instead of the exit code and the whole stream. A codex that printed no failure event keeps the exit text; a
/// resume of a thread codex no longer has (`no rollout found for thread id`, printed on stderr, no event) is
/// [`codes::SESSION_LOST`].
fn failure(out: &launch::Output, resumed: bool) -> String {
    let mut message: Option<String> = None;
    let mut info: Option<&'static str> = None;
    for line in out.stdout.lines() {
        let Ok(ev) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match ev["type"].as_str() {
            Some("turn.failed") => {
                message = ev["error"]["message"]
                    .as_str()
                    .map(str::to_string)
                    .or(message);
                info = error_info(&ev["error"]).or(info);
            }
            Some("error") => {
                message = ev["message"].as_str().map(str::to_string).or(message);
            }
            _ => {}
        }
    }
    let Some(message) = message else {
        let text = format!("{}\n{}", out.stdout, out.stderr);
        if resumed && text.contains("no rollout found for thread id") {
            return coded(codes::SESSION_LOST, launch::exit_error("codex", out));
        }
        return launch::exit_error("codex", out);
    };
    let code = info.unwrap_or_else(|| classify_failure(None, &message));
    coded(code, format!("codex: {message}"))
}

/// The code of a `codexErrorInfo` (the app-server protocol's name for why a turn failed: `unauthorized`,
/// `usageLimitExceeded`, `httpConnectionFailed {httpStatusCode}`), when an error event carries one. [INFERENCE] `codex exec
/// --json` 0.177.1 printed none in the recorded failures (`testdata/codex-error-*.jsonl`): the message alone is classified.
fn error_info(error: &Value) -> Option<&'static str> {
    let info = error
        .get("codex_error_info")
        .or(error.get("codexErrorInfo"))?;
    let name = info
        .as_str()
        .or_else(|| info.as_object()?.keys().next().map(String::as_str))?;
    match name {
        "unauthorized" => Some(codes::NEEDS_SIGNIN),
        "usageLimitExceeded" | "usage_limit_exceeded" => Some(codes::USAGE_LIMIT),
        "httpConnectionFailed" | "responseStreamConnectionFailed" => {
            Some(classify_failure(info[name]["httpStatusCode"].as_u64(), ""))
        }
        _ => None,
    }
}

/// The thread id of a `thread.started` line.
fn thread_started(line: &str) -> Option<String> {
    let v = serde_json::from_str::<Value>(line).ok()?;
    (v["type"] == "thread.started")
        .then(|| v["thread_id"].as_str().map(str::to_string))
        .flatten()
}

/// Tell `sink` of the tool call an `item.started` (a shell command, an MCP call) or a finished `item.completed` event
/// is. Codex's item types: a shell command
/// (`command_execution`, reported as `Bash`, the name its hooks give it), a patch (`file_change`, as
/// `apply_patch`), an MCP call (`mcp__<server>__<tool>`) and a web search; messages, reasoning and the plan
/// are not tool calls.
fn tool_call(line: &str, sink: &ToolSink<'_>, turn_id: &str) {
    let Ok(ev) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let item = &ev["item"];
    // Prefix with the turn-unique token so codex's per-process `item_0`, `item_1` ids do not
    // collide across turns in the journal's fold (item 1b of review #936).
    let raw_id = item["id"].as_str().unwrap_or_default();
    let prefixed_id: String;
    let id = if raw_id.is_empty() {
        raw_id
    } else {
        prefixed_id = format!("{turn_id}:{raw_id}");
        &prefixed_id
    };
    // Sub-agents (`collab_tool_call` of codex's exec events): one child per thread the call reaches.
    if item["type"] == "collab_tool_call" {
        return collab(item, sink);
    }
    // The summary of a thought arrives whole and only when it is over: that it thought is said, never what.
    if ev["type"] == "item.completed" && item["type"] == "reasoning" {
        sink(ToolEvent::Reasoning { done: false });
        sink(ToolEvent::Reasoning { done: true });
        return;
    }
    if ev["type"] == "item.started" {
        return started_call(item, id, sink);
    }
    if ev["type"] != "item.completed" {
        return;
    }
    let status_failed = matches!(item["status"].as_str(), Some("failed" | "declined"));
    match item["type"].as_str() {
        Some("command_execution") => {
            let failed = status_failed || item["exit_code"].as_i64().is_some_and(|c| c != 0);
            sink(ToolEvent::Finished {
                id,
                tool: "Bash",
                input: &json!({"command": unwrap_shell(item["command"].as_str().unwrap_or_default())}),
                output: item["aggregated_output"].as_str().unwrap_or_default(),
                failed,
            });
        }
        Some("file_change") => {
            let changes = item["changes"].as_array().map_or(&[][..], Vec::as_slice);
            let output = changes
                .iter()
                .map(|c| {
                    format!(
                        "{} {}",
                        c["kind"].as_str().unwrap_or("update"),
                        c["path"].as_str().unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            let input =
                json!({"path": changes.first().map(|c| c["path"].clone()), "changes": changes});
            sink(ToolEvent::Finished {
                id,
                tool: "apply_patch",
                input: &input,
                output: &output,
                failed: status_failed,
            });
        }
        Some("mcp_tool_call") => {
            let failed = status_failed || item["error"].is_object();
            let output = match item["error"]["message"].as_str() {
                Some(m) => m.to_string(),
                None => tool_result_text(&item["result"]),
            };
            super::pictures_of(
                (id, &mcp_name(item), &item["arguments"]),
                &item["result"]["content"],
                sink,
            );
            sink(ToolEvent::Finished {
                id,
                tool: &mcp_name(item),
                input: &item["arguments"],
                output: &output,
                failed,
            });
        }
        Some("web_search") => sink(ToolEvent::Finished {
            id,
            tool: "web_search",
            input: &json!({"query": item["query"]}),
            output: "",
            failed: false,
        }),
        _ => {}
    }
}

/// The call is about to run: only the two kinds that run something the agent cannot take back.
fn started_call(item: &Value, id: &str, sink: &ToolSink<'_>) {
    match item["type"].as_str() {
        Some("command_execution") => sink(ToolEvent::Started {
            id,
            tool: "Bash",
            input: &json!({"command": unwrap_shell(item["command"].as_str().unwrap_or_default())}),
        }),
        Some("mcp_tool_call") => sink(ToolEvent::Started {
            id,
            tool: &mcp_name(item),
            input: &item["arguments"],
        }),
        _ => {}
    }
}

/// `{tool, receiver_thread_ids, prompt?, agents_states: {<thread>: {status, message?}}}`.
fn collab(item: &Value, sink: &ToolSink<'_>) {
    let title = item["prompt"].as_str().and_then(|p| p.lines().next());
    for (id, agent) in item["agents_states"].as_object().into_iter().flatten() {
        let state = match agent["status"].as_str() {
            Some("pending_init" | "running") => ItemState::Running,
            Some("completed") => ItemState::Done,
            Some("errored" | "not_found") => ItemState::Failed,
            Some("interrupted" | "shutdown") => ItemState::Cancelled,
            _ => ItemState::Unknown,
        };
        sink(ToolEvent::Child {
            id,
            parent: None,
            kind: ChildKind::Subagent,
            name: "agent",
            title,
            brief: None,
            agent: None,
            state,
            result: agent["message"].as_str(),
        });
    }
}

/// `mcp__<server>__<tool>`, the name a hook gives an MCP call.
fn mcp_name(item: &Value) -> String {
    format!(
        "mcp__{}__{}",
        item["server"].as_str().unwrap_or_default(),
        item["tool"].as_str().unwrap_or_default()
    )
}

/// The command a model wrote, from the `<shell> -c <command>` line codex reports it as (`-lc` when a login shell is allowed, which
/// hostd turns off: `allow_login_shell=false`, P4 of the re-review) (the command is one shell word, quoted
/// the way a shell would), so the step and the audit read like a terminal agent's hook (`Bash ls -1`), the guards match the
/// command itself, and the tripwire can tell the call the hook saw from the call the stream shows (M1 of the review of
/// #962). Anything that is not one such word is returned as it is.
pub(crate) fn unwrap_shell(line: &str) -> String {
    // The earliest of the two wrappers: a quoted word may hold the other one.
    let Some((shell, rest)) = [" -c ", " -lc "]
        .iter()
        .filter_map(|w| line.find(w).map(|i| (i, w.len())))
        .min()
        .map(|(i, n)| (&line[..i], &line[i + n..]))
    else {
        return line.to_string();
    };
    let shell = shell.rsplit('/').next().unwrap_or(shell);
    match unquote_word(rest) {
        Some(cmd) if shell.ends_with("sh") => cmd,
        _ => line.to_string(),
    }
}

/// The text of a finished `agent_message` item of a codex event line.
fn agent_message(line: &str) -> Option<String> {
    if !line.contains("agent_message") {
        return None;
    }
    let ev = serde_json::from_str::<Value>(line).ok()?;
    (ev["type"] == "item.completed" && ev["item"]["type"] == "agent_message")
        .then(|| ev["item"]["text"].as_str().map(str::to_string))?
}

/// `s` as a POSIX shell reads it when it is exactly one word: single quotes, double quotes (with a backslash before `$`, a
/// backtick, `"`, a backslash and a newline), a backslash, and plain characters. `None` when it is more than one word or a
/// quote is open.
fn unquote_word(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => return None,
            '\'' => loop {
                match chars.next()? {
                    '\'' => break,
                    c => out.push(c),
                }
            },
            '"' => loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => match chars.next()? {
                        e @ ('$' | '`' | '"' | '\\') => out.push(e),
                        '\n' => {}
                        other => {
                            out.push('\\');
                            out.push(other);
                        }
                    },
                    c => out.push(c),
                }
            },
            '\\' => out.push(chars.next()?),
            c => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::unwrap_shell;

    #[test]
    fn the_shell_wrapper_codex_reports_is_taken_off() {
        assert_eq!(unwrap_shell("/bin/zsh -lc 'ls -1'"), "ls -1");
        // Without a login shell (`allow_login_shell=false`) codex reports `-c`, which reads the same.
        assert_eq!(unwrap_shell("/bin/zsh -c 'ls -1'"), "ls -1");
        assert_eq!(
            unwrap_shell("bash -c 'sh -lc '\\''echo ok'\\'''"),
            "sh -lc 'echo ok'"
        );
        assert_eq!(unwrap_shell("python -c 'x'"), "python -c 'x'");
        assert_eq!(unwrap_shell("bash -lc \"cargo test\""), "cargo test");
        // A command with quotes of its own is quoted the way a shell would: it comes back as the model wrote it.
        assert_eq!(unwrap_shell("sh -lc 'echo '\\''x'\\'''"), "echo 'x'");
        assert_eq!(
            unwrap_shell("/bin/zsh -lc 'bash -c '\\''echo ok'\\'''"),
            "bash -c 'echo ok'"
        );
        assert_eq!(
            unwrap_shell("bash -lc \"echo \\\"$HOME\\\"\""),
            "echo \"$HOME\""
        );
        // Not a wrapper, or not one word: as reported.
        assert_eq!(unwrap_shell("ls -1"), "ls -1");
        assert_eq!(unwrap_shell("sh -lc 'echo ' x"), "sh -lc 'echo ' x");
        assert_eq!(unwrap_shell("sh -lc 'unterminated"), "sh -lc 'unterminated");
        assert_eq!(unwrap_shell("python -lc 'x'"), "python -lc 'x'");
    }
}

#[cfg(test)]
mod limit_tests {
    #[test]
    fn a_result_file_over_its_limit_fails_the_turn_with_the_code() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("reply");
        assert_eq!(super::reply_file(&p).unwrap(), "");
        std::fs::write(&p, "a".repeat(5 << 20)).unwrap();
        let e = super::reply_file(&p).expect_err("refused");
        assert!(e.contains(crate::protocol::FILE_TOO_LARGE), "{e}");
    }
}
