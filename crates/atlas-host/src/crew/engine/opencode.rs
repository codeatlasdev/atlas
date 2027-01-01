//! OpenCode engine — `opencode run --format json --standalone`: one JSON event per line (`step_start`,
//! `tool_use`, `text`, `step_finish`), each carrying its `sessionID` and a `part`.

use serde_json::Value;

use crate::crew::store::{CrewmateSession, UsageRecord};
use crate::engine_events::{ChildKind, ItemState};

use super::{TextEvent, ToolEvent, ToolSink, TurnCtx, TurnResult, launch, program};

pub(super) async fn run(ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    let mut cmd = ctx.command(&program("opencode"));
    cmd.arg("run")
        .arg("--format")
        .arg("json")
        .arg("--standalone");

    if let Some(ses_id) = &ctx.session.session_id {
        cmd.arg("--session").arg(ses_id);
        // As claude's `--fork-session`: the conversation another running task uses is carried on in a copy.
        if ctx.session.fork {
            cmd.arg("--fork");
        }
    }

    // No `--auto`: every call is decided by hostd's plugin (`engine::gate`), and a call nobody decided is rejected by the
    // permission floor of the config below instead of run.
    cmd.arg(ctx.prompt);

    // The crew tools and hostd's gate, for this run only and never written into the user's repo. Set after the
    // crewmate's secrets (`ctx.command`), so a secret of this name cannot replace them.
    let plugin = super::gate::write_opencode_plugin(ctx.crewmate_dir)?;
    let mut config = ctx.mcp_server().opencode_config();
    if let (Some(base), Value::Object(gate)) = (
        config.as_object_mut(),
        super::gate::opencode_config(&plugin),
    ) {
        base.extend(gate);
    }
    cmd.env("OPENCODE_CONFIG_CONTENT", config.to_string());
    // A repository's own `opencode.json` and `.opencode/plugins/` are not loaded: a plugin there would run in the
    // engine's process before ours (measured), and the owner never chose it for this crewmate.
    cmd.env("OPENCODE_DISABLE_PROJECT_CONFIG", "1");
    // opencode 2 takes its working directory from `PWD`, not from the process's (measured, 2.0.16): hostd's own `PWD` would
    // run the crewmate's shell, and look for its project, wherever hostd was started.
    cmd.env("PWD", ctx.work_dir);
    // An isolated crewmate's opencode loads plugins and config only from a directory hostd owns (`opencode_home`): a plugin in
    // its own `~/.config/opencode` runs in opencode's process before ours and could answer for it. A directory hostd cannot
    // render is no reason to run in the crewmate's own: the turn fails and says why.
    // The owner's `OPENCODE_CONFIG` secret (a custom provider) is never handed over: the file may sit where the crewmate can write
    // it, and a `plugin` entry in it would run in opencode's process. hostd keeps its model and providers in the directory it
    // owns (`opencode_home::owner_config`). `OPENCODE_CONFIG_DIR` would replace that directory, so it never reaches the engine.
    cmd.env.remove("OPENCODE_CONFIG_DIR");
    let owner_file = if ctx.exec.is_isolated() {
        cmd.env.remove("OPENCODE_CONFIG")
    } else {
        None
    };
    if ctx.exec.is_isolated() {
        let owner = match owner_file {
            Some(file) => {
                // As the crewmate, through the helper: a path it controls (a link to another crewmate's sealed config, a FIFO, a
                // device) can reach no more than the crewmate's own user reaches, and never stalls or fills hostd.
                // The owner named a provider file, so a turn that cannot read it fails and says why (an older root helper does not know
                // the request: `atlas crew update`) instead of running without the owner's provider.
                let exec = ctx.exec.clone();
                let path = file.clone();
                let raw = tokio::task::spawn_blocking(move || exec.read_file_as_crewmate(&path))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r)
                    .map_err(|e| {
                        format!(
                            "opencode: hostd could not read the OPENCODE_CONFIG file {file} as the crewmate ({e}); it must be a regular file of at most 64 KiB the crewmate can read, and an older root helper does not know the request: run atlas crew update; the turn did not start"
                        )
                    })?;
                Some(super::opencode_home::owner_config(&raw))
            }
            None => None,
        };
        let home = super::opencode_home::dir(ctx.crewmate_dir);
        if !super::opencode_home::ensure(&home, ctx.engine, owner.as_ref()) {
            return Err(format!(
                "opencode: hostd could not make the sealed config directory {}; the turn did not start",
                home.display()
            ));
        }
        cmd.env("XDG_CONFIG_HOME", home.to_string_lossy());
    }

    // The session, as soon as opencode prints it (every event carries it): a turn hostd cuts at a held call never prints its end.
    let mut printed: Option<String> = None;
    let mut on_line = |line: &str| {
        if printed.is_none() && line.contains("sessionID") {
            printed = serde_json::from_str::<Value>(line)
                .ok()
                .and_then(|ev| ev["sessionID"].as_str().map(str::to_string));
            if let Some(id) = &printed {
                ctx.cancel.note_session(id);
                if let Some(sink) = ctx.tools {
                    sink(super::ToolEvent::Session(id));
                }
            }
        }
        if let Some(sink) = ctx.tools {
            tool_call(line, sink);
        }
        // A `text` part arrives whole: no deltas to stream, only an earlier arrival than the end of the turn.
        if let Some(sink) = ctx.text
            && let Some(text) = text_part(line)
        {
            sink(TextEvent::Delta(&text));
            sink(TextEvent::End);
        }
        true
    };
    let out = launch::output_lines(ctx.exec, cmd, ctx.cancel, "opencode", Some(&mut on_line)).await;
    let (engine, session) = (ctx.engine, ctx.session);
    let out = match out {
        Ok(out) => out,
        // A held call suspended the run (`runner::suspend`): opencode cannot end its turn itself (a plugin that throws gives the
        // model an error to work around), so hostd killed it. Its session is in opencode's database with the call and no result,
        // and `--session` continues it.
        Err(e) => {
            return super::cut_at_hold(ctx.cancel, printed, &session).ok_or(e);
        }
    };

    if !out.success() {
        return Err(launch::exit_error("opencode", &out));
    }

    // The reply is the text of the last step that said anything (earlier steps narrate their tool calls); the
    // final step ends the stream with its text and no `step_finish`. The tokens and the cost are the sum of
    // the steps that finished.
    let mut reply = String::new();
    let mut step_text = String::new();
    let mut session_id = None;
    let mut usage = UsageRecord {
        model: engine.model.clone(),
        input_tokens: None,
        output_tokens: None,
        cache_read: None,
        cache_write: None,
        cost_usd: None,
        duration_ms: None,
    };
    let mut any_event = false;
    let add = |total: &mut Option<u64>, n: Option<u64>| {
        if let Some(n) = n {
            *total = Some(total.unwrap_or(0) + n);
        }
    };
    for ev in out
        .stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
    {
        session_id = ev["sessionID"].as_str().map(str::to_string).or(session_id);
        any_event |= ev["type"].is_string();
        let part = &ev["part"];
        match ev["type"].as_str() {
            Some("step_start") => step_text.clear(),
            Some("text") => step_text.push_str(part["text"].as_str().unwrap_or_default()),
            Some("step_finish") => {
                if !step_text.trim().is_empty() {
                    reply = std::mem::take(&mut step_text);
                }
                let t = &part["tokens"];
                add(&mut usage.input_tokens, t["input"].as_u64());
                add(&mut usage.output_tokens, t["output"].as_u64());
                add(&mut usage.cache_read, t["cache"]["read"].as_u64());
                add(&mut usage.cache_write, t["cache"]["write"].as_u64());
                if let Some(c) = part["cost"].as_f64() {
                    usage.cost_usd = Some(usage.cost_usd.unwrap_or(0.0) + c);
                }
            }
            _ => {}
        }
    }
    if !step_text.trim().is_empty() {
        reply = step_text;
    }
    if !any_event {
        return Err(format!("opencode: no events in output:\n{}", out.stdout));
    }

    Ok(TurnResult {
        reply,
        session: CrewmateSession {
            session_id: session_id.or(session.session_id),
            session_file: None,
            created_at: session.created_at,
            fork: false,
        },
        usage: (usage.input_tokens.is_some() || usage.output_tokens.is_some()).then_some(usage),
        observed: None,
    })
}

/// When opencode created the session `id`, in unix milliseconds modulo 2^36 (about 795 days): its ids are descending, 6 bytes of
/// `!(time_ms * 4096 + counter)` in hex after `ses_` and 14 random letters and digits (measured on 2.0.16: the id of a session
/// the `session list` of the same install dates 44 ms before its `created`). `None` for anything that is not such an id.
pub(crate) fn session_created_ms36(id: &str) -> Option<u64> {
    let rest = id.strip_prefix("ses_")?;
    if rest.len() != 26 || !rest.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let bits = u64::from_str_radix(rest.get(..12)?, 16).ok()?;
    Some(((!bits) & 0xffff_ffff_ffff) >> 12)
}

/// Whether the session `id` was created between `start_ms` and `end_ms` (unix milliseconds, `start_ms` before `end_ms`, less than
/// 2^35 ms apart): the session a turn made is not one that existed before it.
pub(crate) fn session_created_within(id: &str, start_ms: u64, end_ms: u64) -> bool {
    const WRAP: u64 = 1 << 36;
    let Some(created) = session_created_ms36(id) else {
        return false;
    };
    let after_start = (created + WRAP - start_ms % WRAP) % WRAP;
    after_start <= end_ms.saturating_sub(start_ms)
}

/// Tell `sink` of a finished tool call: a `tool_use` event whose part is `completed` or `error` (the
/// tool's name, its input, and what it printed or the error it ended with).
fn tool_call(line: &str, sink: &ToolSink<'_>) {
    let Ok(ev) = serde_json::from_str::<Value>(line) else {
        return;
    };
    if ev["type"] != "tool_use" {
        return;
    }
    let (tool, state) = (&ev["part"]["tool"], &ev["part"]["state"]);
    // A shell command that exited non-zero is still a `completed` call: its exit code is in the metadata.
    let failed = match state["status"].as_str() {
        Some("completed") => state["metadata"]["metadata"]["exit"]
            .as_i64()
            .is_some_and(|c| c != 0),
        Some("error") => true,
        _ => return,
    };
    let output = state["output"].as_str().or(state["error"].as_str());
    // The `task` tool is a sub-agent; the stream only says it once, when it is over.
    if tool == "task" {
        let input = &state["input"];
        let agent = input["subagent_type"].as_str();
        sink(ToolEvent::Child {
            id: ev["part"]["id"].as_str().unwrap_or_default(),
            parent: None,
            kind: ChildKind::Subagent,
            name: agent.unwrap_or("agent"),
            title: input["description"].as_str(),
            brief: None,
            agent,
            state: if failed {
                ItemState::Failed
            } else {
                ItemState::Done
            },
            result: output,
        });
    }
    sink(ToolEvent::Finished {
        id: ev["part"]["id"].as_str().unwrap_or_default(),
        tool: tool.as_str().unwrap_or_default(),
        input: &state["input"],
        output: output.unwrap_or_default(),
        failed,
    });
}

/// The text of a `text` event line.
fn text_part(line: &str) -> Option<String> {
    if !line.starts_with(r#"{"type":"text""#) {
        return None;
    }
    let ev = serde_json::from_str::<Value>(line).ok()?;
    ev["part"]["text"].as_str().map(str::to_string)
}
