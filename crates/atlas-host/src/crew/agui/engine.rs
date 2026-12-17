//! The `agui` engine (R9, #706): a crewmate whose agent is a remote AG-UI 1.0 agent. hostd is the consumer: one turn
//! POSTs a `RunAgentInput` to the agent's address and folds the stream it answers with into a [`TurnResult`] and
//! the tool events the runner feeds to the journal, the audit and the board.
//!
//! What hostd can enforce depends on who runs a call (docs/architecture/crew-autonomous-organizations/agui.md):
//!
//! * a tool the **agent** runs (a backend tool) is reported in the stream and is only observed: the protocol has no
//!   channel through which hostd could hold it;
//! * a tool hostd **advertised** (`RunAgentInput.tools`, the Atlas tools of `mcp::FRONTEND`) is run by hostd between
//!   two runs, after `approval::decide` (the rails, the policy, the mode, a person), exactly like claude's calls;
//! * a remote **interrupt** becomes a `choose` or an `input` card through the parked-action path every engine uses:
//!   this turn returns a reply that ends with an `ATLAS_ACTION` line, and the answer comes back as the next turn's
//!   prompt, which this module turns into the `resume` entry of the run after.
//!
//! Everything the agent says is untrusted data. A stream that breaks the lifecycle rules, is cut, goes idle or is
//! too long fails the turn by name; a cut stream is never reported as success.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::config::{self, Config, Open, Status, Thread, Tools};
use super::consume::{End, Stream};
use super::sse::Decoder;
use super::types::{
    Body, Content, Context, Event, FunctionCall, Interrupt, Message, PROTOCOL_VERSION, ResumeEntry,
    RunAgentInput, TokenUsage, Tool, ToolCall, ToolCallKind,
};
use crate::crew::engine::{TextEvent, ToolEvent, TurnCtx, TurnResult};
use crate::crew::store::{CrewmateSession, UsageRecord};

/// The engine kind.
pub(crate) const KIND: &str = "agui";

/// The most runs one turn makes: each runs the advertised tools its predecessor left pending.
const MAX_RUNS: usize = 20;
/// What the runs of one turn may send, all kinds of event together (the text and tool arguments of one run have a
/// tighter budget of their own).
const MAX_TURN_BYTES: usize = 16 * 1024 * 1024;

/// `agui.<code>: ...`: a failure a client can tell apart by its prefix. `code` is also the status's.
fn fail(code: &str, message: impl std::fmt::Display) -> String {
    format!("agui.{code}: {message}")
}

pub(crate) async fn run(ctx: TurnCtx<'_>) -> Result<TurnResult, String> {
    let dir = ctx
        .agui_dir
        .ok_or_else(|| fail("config", "no folder for this crewmate's AG-UI files"))?;
    let cfg = config::load_config(dir).map_err(|e| fail("config", e))?;
    let mut thread = Thread::load(dir, ctx.crewmate_id);
    let task_id = ctx
        .pane_key
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .to_string();

    let out = turn(&ctx, &cfg, &mut thread, &task_id).await;

    let at = crate::crew::now_s();
    let status = match &out {
        Ok(t) => Status {
            at,
            ok: true,
            code: if t.reply.contains("ATLAS_ACTION:") {
                "interrupt"
            } else {
                "ok"
            }
            .into(),
            message: None,
        },
        Err(e) => Status {
            at,
            ok: false,
            code: e
                .strip_prefix("agui.")
                .and_then(|r| r.split(':').next())
                .unwrap_or("error")
                .to_string(),
            message: Some(e.chars().take(300).collect()),
        },
    };
    config::save_status(dir, &status);
    let mut result = out?;
    if let Err(e) = thread.save(dir) {
        // The next turn would resend an older history: loud, but the turn's answer stands.
        // i18n-ignore: log
        eprintln!(
            "atlas crew: crewmate {}: cannot save the AG-UI thread: {e}",
            ctx.crewmate_id
        );
    }
    result.session = CrewmateSession {
        session_id: Some(thread.thread_id.clone()),
        session_file: None,
        created_at: ctx.session.created_at,
        fork: false,
    };
    Ok(result)
}

#[allow(clippy::too_many_lines)]
async fn turn(
    ctx: &TurnCtx<'_>,
    cfg: &Config,
    thread: &mut Thread,
    task_id: &str,
) -> Result<TurnResult, String> {
    let host = cfg.host();
    // Is this prompt the answer to a card this task is parked on, or a new task on the thread?
    let answering = !thread.open.is_empty() && thread.task.as_deref() == Some(task_id);
    let mut resume: Option<Vec<ResumeEntry>> = None;
    let mut messages = thread.messages.clone();
    if answering {
        let i = thread
            .open
            .iter()
            .position(|o| o.answer.is_none())
            .unwrap_or(0);
        match parse_answer(&thread.open[i], ctx.prompt) {
            Ok(payload) => thread.open[i].answer = Some(payload),
            Err(why) => {
                // Nothing reaches the remote: the card asks again, saying why.
                return Ok(card_turn(ctx, &thread.open[i], &host, Some(&why)));
            }
        }
        if let Some(next) = thread.open.iter().find(|o| o.answer.is_none()) {
            return Ok(card_turn(ctx, next, &host, None));
        }
        resume = Some(thread.resume_entries());
        thread.open.clear();
    } else {
        if !thread.open.is_empty() {
            // The task that raised them is over. The thread never continues past an interrupt it has no entry for:
            // every one is abandoned, explicitly.
            resume = Some(thread.resume_entries());
            thread.open.clear();
        }
        messages.push(Message::User {
            id: format!("u-{task_id}"),
            content: Content::Text(ctx.prompt.to_string()),
            name: None,
        });
        thread.task = Some(task_id.to_string());
        thread.runs = 0;
    }

    let tools = advertised(cfg);
    let mut replies: Vec<String> = vec![];
    let mut usage: Vec<TokenUsage> = vec![];
    let client = client_for(cfg).await?;
    // What every run of this turn sent, together: the budget is the turn's, since the runs of a turn pile up in its messages.
    let mut turn_bytes = 0usize;

    for _ in 0..MAX_RUNS {
        thread.runs += 1;
        let run_id = if thread.runs == 1 {
            task_id.to_string()
        } else {
            format!("{task_id}.{}", thread.runs)
        };
        let input = RunAgentInput {
            thread_id: thread.thread_id.clone(),
            run_id,
            protocol_version: Some(PROTOCOL_VERSION.into()),
            parent_run_id: None,
            state: thread.state.clone(),
            messages: messages.clone(),
            tools: (!tools.is_empty()).then(|| tools.clone()),
            context: Some(context_of(ctx)),
            forwarded_props: Some(json!({"dev.atlas": {"task_id": task_id}})),
            resume: resume.take(),
        };
        let stream = post(ctx, cfg, &client, &input, &tools, &mut turn_bytes).await?;
        let end = stream
            .runs
            .last()
            .ok_or_else(|| fail("protocol", "the stream carried no run"))?
            .clone();
        for r in &stream.runs {
            usage.extend(r.usage.iter().cloned());
        }
        if let Some(s) = &stream.state {
            let size = serde_json::to_vec(s).map_or(0, |v| v.len());
            thread.state = if size <= cfg.state_bytes {
                Some(s.clone())
            } else {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: crewmate {}: the agent's state is {size} bytes, over the {} kept: not retained",
                    ctx.crewmate_id, cfg.state_bytes
                );
                None
            };
        }
        let text = without_action_lines(&stream.assistant_text());
        if !text.is_empty() {
            replies.push(text);
        }
        messages.extend(history_of(&stream, &input.run_id));

        match end.end {
            End::Error { message, code } => {
                let code = code.map(|c| format!(" ({c})")).unwrap_or_default();
                return Err(fail(
                    "error",
                    format!("the agent failed the run{code}: {message}"),
                ));
            }
            End::Cancelled => {
                return Err(fail("cancelled", "the agent ended the run as cancelled"));
            }
            End::Interrupt(list) => {
                thread.open = list.iter().map(open_of).collect();
                thread.messages = messages;
                thread.trim(cfg.max_history_bytes);
                let first = thread.open[0].clone();
                let mut t = card_turn(ctx, &first, &host, None);
                if !replies.is_empty() {
                    t.reply = format!("{}\n{}", replies.join("\n\n"), t.reply);
                }
                t.usage = usage_record(&usage, ctx);
                return Ok(t);
            }
            End::Success { pending } => {
                let calls: Vec<_> = stream
                    .calls
                    .iter()
                    .filter(|c| pending.contains(&c.id) && c.ended)
                    .cloned()
                    .collect();
                let mut ran = false;
                for c in calls {
                    if !tools.iter().any(|t| t.name == c.name) {
                        // Not a tool hostd offered: not run, and said so in the journal.
                        let input: Value =
                            serde_json::from_str(&c.args).unwrap_or(Value::String(c.args.clone()));
                        refuse_unoffered(ctx, &c.id, &c.name, &input);
                        messages.push(tool_message(
                            &c.id,
                            "hostd did not offer this tool, so it was not run",
                            true,
                        ));
                        ran = true;
                        continue;
                    }
                    let (content, failed) = run_frontend(ctx, &c.id, &c.name, &c.args).await;
                    messages.push(tool_message(&c.id, &content, failed));
                    ran = true;
                }
                if !ran {
                    thread.messages = messages;
                    thread.trim(cfg.max_history_bytes);
                    let mut t = TurnResult {
                        reply: replies.join("\n\n"),
                        session: CrewmateSession::default(),
                        usage: None,
                        observed: None,
                    };
                    t.usage = usage_record(&usage, ctx);
                    return Ok(t);
                }
            }
        }
    }
    Err(fail(
        "protocol",
        format!("the agent kept asking for tools after {MAX_RUNS} runs"),
    ))
}

// ── the request ──────────────────────────────────────────────────────────────

fn http_client() -> Result<reqwest::Client, String> {
    client_builder().build().map_err(|e| fail("config", e))
}

fn client_builder() -> reqwest::ClientBuilder {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        // A redirect would carry the credential to another place: it is an error, not a hop.
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .user_agent(concat!("atlas-hostd/", env!("CARGO_PKG_VERSION")))
}

/// The client for the agent's address, made now: what the name resolves to is checked when the request is made (the
/// address was checked when it was set, and a name can point somewhere else since) and the client connects to exactly
/// those addresses, so the check and the connection cannot disagree.
async fn client_for(cfg: &Config) -> Result<reqwest::Client, String> {
    let url = url::Url::parse(&cfg.url).map_err(|_| fail("config", "the address is not a URL"))?;
    let mut builder = client_builder();
    match url.host() {
        Some(url::Host::Domain(name)) if !name.eq_ignore_ascii_case("localhost") => {
            let port = url.port_or_known_default().unwrap_or(443);
            let addrs: Vec<std::net::SocketAddr> = tokio::net::lookup_host((name, port))
                .await
                .map_err(|e| fail("unreachable", format!("{name} does not resolve: {e}")))?
                .collect();
            if addrs.is_empty() || addrs.iter().any(|a| config::ip_refused(a.ip())) {
                return Err(fail(
                    "refused",
                    format!(
                        "{name} resolves to an address that is not an agent (link-local or unspecified)"
                    ),
                ));
            }
            builder = builder.resolve_to_addrs(name, &addrs);
        }
        Some(url::Host::Ipv4(a)) if config::ip_refused(std::net::IpAddr::V4(a)) => {
            return Err(fail(
                "refused",
                "a link-local or unspecified address is not an agent",
            ));
        }
        Some(url::Host::Ipv6(a)) if config::ip_refused(std::net::IpAddr::V6(a)) => {
            return Err(fail(
                "refused",
                "a link-local or unspecified address is not an agent",
            ));
        }
        _ => {}
    }
    builder.build().map_err(|e| fail("config", e))
}

/// The tools hostd offers: the Atlas frontend tools, or none.
fn advertised(cfg: &Config) -> Vec<Tool> {
    if cfg.tools == Tools::None {
        return vec![];
    }
    crate::crew::mcp::frontend_tools()
        .into_iter()
        .filter_map(|t| {
            Some(Tool {
                name: t["name"].as_str()?.to_string(),
                description: t["description"].as_str().unwrap_or_default().to_string(),
                parameters: t.get("inputSchema").cloned(),
            })
        })
        .collect()
}

/// Grounding the agent gets: who it works as, nothing else (no memory, no secret, no other crewmate).
fn context_of(ctx: &TurnCtx<'_>) -> Vec<Context> {
    vec![Context {
        description: "crewmate".into(),
        value: ctx.crewmate_id.to_string(),
    }]
}

/// POST one run and read its stream to the end, feeding the consumer and the tool events as they arrive.
async fn post(
    ctx: &TurnCtx<'_>,
    cfg: &Config,
    client: &reqwest::Client,
    input: &RunAgentInput,
    tools: &[Tool],
    turn_bytes: &mut usize,
) -> Result<Stream, String> {
    let mut req = client
        .post(&cfg.url)
        .header("Accept", "text/event-stream")
        .json(input);
    if let Some(a) = &cfg.auth {
        let secret = ctx
            .agui_dir
            .and_then(|d| config::own_secret(d, &a.secret))
            .ok_or_else(|| {
                fail(
                    "config",
                    format!(
                        "the crewmate secret {} (the agent's credential) is not set",
                        a.secret
                    ),
                )
            })?;
        let value = match &a.scheme {
            Some(s) => format!("{s} {secret}"),
            None => secret.clone(),
        };
        req = req.header(a.header.as_str(), value);
    }
    let deadline = Instant::now() + crate::crew::engine::turn_timeout();
    let sent = tokio::select! {
        r = req.send() => r.map_err(|e| fail("unreachable", short(&e.to_string())))?,
        _ = ctx.cancel.fired() => return Err(fail("cancelled", "the task was cancelled")),
    };
    let status = sent.status();
    let ctype = sent
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let mut sent = sent;
    if !status.is_success() {
        let body = read_capped(&mut sent, ctx).await?;
        return Err(fail(
            "refused",
            format!("the agent answered {status}: {}", short(&body)),
        ));
    }
    if !ctype.starts_with("text/event-stream") {
        let body = read_capped(&mut sent, ctx).await?;
        return Err(fail(
            "protocol",
            format!(
                "the agent answered with {ctype:?}, not an event stream: {}",
                short(&body)
            ),
        ));
    }

    let mut resp = sent;
    let mut dec = Decoder::default();
    let mut stream = Stream::new();
    stream.known = input.messages.iter().map(|m| m.id().to_string()).collect();
    let idle = Duration::from_secs(cfg.idle_secs);
    let mut reported = Reported::default();
    loop {
        let chunk = tokio::select! {
            c = tokio::time::timeout(idle, resp.chunk()) => match c {
                Err(_) => return Err(fail("idle", format!("the agent sent nothing for {} s", cfg.idle_secs))),
                Ok(Err(e)) => return Err(fail("truncated", format!("the connection broke: {}", short(&e.to_string())))),
                Ok(Ok(c)) => c,
            },
            _ = ctx.cancel.fired() => return Err(fail("cancelled", "the task was cancelled")),
        };
        if Instant::now() > deadline {
            return Err(fail("idle", "the run outlasted the turn's time limit"));
        }
        let payloads = match &chunk {
            Some(bytes) => dec
                .push(bytes)
                .map_err(|_| fail("protocol", "an event is longer than 1 MiB"))?,
            None => dec.finish().into_iter().collect(),
        };
        for p in payloads {
            // Whatever the event is, it is held for the run (state, snapshots, results): one budget for all of it.
            *turn_bytes += p.len();
            if *turn_bytes > MAX_TURN_BYTES {
                return Err(fail(
                    "protocol",
                    format!(
                        "the turn sent more than {} MiB: over the budget",
                        MAX_TURN_BYTES >> 20
                    ),
                ));
            }
            let raw: Value = serde_json::from_str(&p)
                .map_err(|e| fail("protocol", format!("an event is not JSON: {e}")))?;
            let events = stream
                .feed(raw)
                .map_err(|v| fail("protocol", format!("{} ({})", v.message, v.rule)))?;
            say(ctx, &stream, &events);
            report_calls(ctx, &stream, tools, &mut reported);
        }
        if chunk.is_none() {
            break;
        }
    }
    stream.finish().map_err(|v| fail("truncated", v.message))?;
    legacy_interrupt(&stream)?;
    Ok(stream)
}

/// Tell the turn what the events just taken say while the run is still going: the crewmate's own words as they are
/// written (`crew_text`) and the step it is in. A sub-agent's words and steps are not the crewmate's.
fn say(ctx: &TurnCtx<'_>, s: &Stream, events: &[Event]) {
    for e in events.iter().filter(|e| e.env.subagent_run_id.is_none()) {
        match &e.body {
            Body::TextMessageContent { message_id, delta } if assistant_message(s, message_id) => {
                if let Some(sink) = ctx.text {
                    sink(TextEvent::Delta(delta));
                }
            }
            Body::TextMessageEnd { message_id } if assistant_message(s, message_id) => {
                if let Some(sink) = ctx.text {
                    sink(TextEvent::End);
                }
            }
            Body::StepStarted { step_name } => {
                if let Some(sink) = ctx.tools {
                    sink(ToolEvent::Step(step_name));
                }
            }
            _ => {}
        }
    }
}

fn assistant_message(s: &Stream, id: &str) -> bool {
    s.messages
        .iter()
        .rev()
        .find(|m| m.id == id)
        .is_some_and(|m| m.role == "assistant")
}

/// The start of a response body that is not the stream, for a message: at most [`ERROR_BODY_BYTES`], read under the
/// task's cancel and a deadline, so an address that answers with an endless body costs a few KiB and a few seconds.
const ERROR_BODY_BYTES: usize = 4096;

async fn read_capped(resp: &mut reqwest::Response, ctx: &TurnCtx<'_>) -> Result<String, String> {
    let mut body: Vec<u8> = Vec::new();
    let deadline = Duration::from_secs(10);
    let read = async {
        while body.len() < ERROR_BODY_BYTES {
            match resp.chunk().await {
                Ok(Some(c)) => body.extend_from_slice(&c),
                _ => break,
            }
        }
    };
    tokio::select! {
        _ = tokio::time::timeout(deadline, read) => {}
        _ = ctx.cancel.fired() => return Err(fail("cancelled", "the task was cancelled")),
    }
    body.truncate(ERROR_BODY_BYTES);
    Ok(String::from_utf8_lossy(&body).into_owned())
}

/// LangGraph's adapter reports an interrupt as a `CUSTOM` event and a plain finish unless it is built with
/// `emit_interrupt_outcome=True`: not a run that is done.
fn legacy_interrupt(s: &Stream) -> Result<(), String> {
    let plain = matches!(s.runs.last().map(|r| &r.end), Some(End::Success { .. }));
    if plain && s.legacy_interrupt {
        return Err(fail(
            "legacy_interrupt",
            "this adapter reports interrupts the legacy way (a CUSTOM on_interrupt event and a plain finish); \
             construct it with emit_interrupt_outcome=True so the run ends with the interrupt outcome",
        ));
    }
    Ok(())
}

fn short(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(300).collect()
}

/// What was already told to the runner.
#[derive(Default)]
struct Reported {
    started: std::collections::HashSet<String>,
    finished: std::collections::HashSet<String>,
}

/// Tell the runner about the calls the stream made, as they are known: a backend call at its end (its arguments are
/// complete then, and not before), its result at the result. The calls hostd runs itself report at their own run.
fn report_calls(ctx: &TurnCtx<'_>, s: &Stream, tools: &[Tool], done: &mut Reported) {
    let Some(sink) = ctx.tools else {
        return;
    };
    let offered = |n: &str| tools.iter().any(|t| t.name == n);
    for c in s.calls.iter().filter(|c| c.ended && !offered(&c.name)) {
        let input: Value = serde_json::from_str(&c.args).unwrap_or(Value::String(c.args.clone()));
        if done.started.insert(c.id.clone()) {
            sink(ToolEvent::Started {
                id: &c.id,
                tool: &c.name,
                input: &input,
            });
        }
        if let Some(result) = &c.result
            && done.finished.insert(c.id.clone())
        {
            sink(ToolEvent::Finished {
                id: &c.id,
                tool: &c.name,
                input: &input,
                output: result,
                failed: false,
            });
        }
    }
}

fn refuse_unoffered(ctx: &TurnCtx<'_>, id: &str, tool: &str, input: &Value) {
    if let Some(sink) = ctx.tools {
        sink(ToolEvent::Started { id, tool, input });
        sink(ToolEvent::Finished {
            id,
            tool,
            input,
            output: "hostd did not offer this tool, so it was not run",
            failed: true,
        });
    }
}

// ── the tools hostd runs ─────────────────────────────────────────────────────

fn tool_message(call_id: &str, content: &str, failed: bool) -> Message {
    Message::Tool {
        id: format!("t-{call_id}"),
        content: Content::Text(content.to_string()),
        tool_call_id: call_id.to_string(),
        error: failed.then(|| content.to_string()),
    }
}

/// Decide, then run, one advertised tool the agent called. Returns what goes back as the tool message.
async fn run_frontend(ctx: &TurnCtx<'_>, id: &str, name: &str, args: &str) -> (String, bool) {
    let input: Value = serde_json::from_str(args).unwrap_or(Value::Object(Default::default()));
    if let Some(sink) = ctx.tools {
        sink(ToolEvent::Started {
            id,
            tool: name,
            input: &input,
        });
    }
    let finish = |out: String, failed: bool| {
        if let Some(sink) = ctx.tools {
            sink(ToolEvent::Finished {
                id,
                tool: name,
                input: &input,
                output: &out,
                failed,
            });
        }
        (out, failed)
    };
    let decision = match decide(ctx, name, &input).await {
        Ok(d) => d,
        Err(e) => return finish(format!("hostd could not decide this call: {e}"), true),
    };
    match decision {
        Err(why) => finish(why, true),
        Ok(()) => match crate::crew::mcp::call_frontend(
            (ctx.hook_port, ctx.hook_token),
            ctx.crewmate_id,
            ctx.pane_key,
            name,
            input.clone(),
        )
        .await
        {
            Ok(text) => finish(text, false),
            Err(e) => finish(e, true),
        },
    }
}

/// `approval::decide`, through hostd's own decision route (the one an agent's hook posts to). `Ok(Ok(()))` allowed,
/// `Ok(Err(reason))` denied or nobody answered.
async fn decide(
    ctx: &TurnCtx<'_>,
    tool: &str,
    input: &Value,
) -> Result<Result<(), String>, String> {
    let client = http_client()?;
    let url = format!("http://127.0.0.1:{}/hook/{KIND}/decision", ctx.hook_port);
    let body = json!({
        "pane_key": ctx.pane_key,
        // This turn's own secret: the decision route takes a pane's calls only from its turn (`runner::suspend::turn_is_calling`).
        "turn": ctx.cancel.secret(),
        "payload": {"tool_name": format!("mcp__atlas__{tool}"), "tool_input": input},
    });
    let resp = client
        .post(url)
        .header("X-Atlas-Hook-Token", ctx.hook_token)
        .timeout(crate::agents::hook_server::CREWMATE_DECISION_WAIT + Duration::from_secs(60))
        .json(&body)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("hostd answered {}", resp.status()));
    }
    let v: Value = resp.json().await.map_err(|e| e.to_string())?;
    Ok(match v["decision"].as_str() {
        Some("allow") => Ok(()),
        _ => Err(v["message"]
            .as_str()
            .filter(|m| !m.is_empty())
            .unwrap_or("denied: nobody allowed this call")
            .to_string()),
    })
}

// ── history ──────────────────────────────────────────────────────────────────

/// What a finished run adds to the retained thread: its assistant messages (with the calls they made) and the tool
/// messages the stream answered. Activity and reasoning are not kept: they never go back to the agent.
fn history_of(s: &Stream, run_id: &str) -> Vec<Message> {
    let mut out: Vec<Message> = vec![];
    let mut calls: Vec<&super::consume::Call> = s
        .calls
        .iter()
        .filter(|c| c.subagent_run_id.is_none())
        .collect();
    let call_of = |c: &super::consume::Call| ToolCall {
        id: c.id.clone(),
        kind: ToolCallKind::Function,
        function: FunctionCall {
            name: c.name.clone(),
            arguments: c.args.clone(),
        },
    };
    let mut any_assistant = false;
    for m in s
        .messages
        .iter()
        .filter(|m| m.subagent_run_id.is_none() && !s.known.contains(&m.id))
    {
        match (m.role.as_str(), &m.content) {
            ("assistant", Content::Text(t)) => {
                any_assistant = true;
                let (mine, rest): (Vec<_>, Vec<_>) = calls
                    .into_iter()
                    .partition(|c| c.parent.as_deref() == Some(m.id.as_str()));
                calls = rest;
                let tool_calls: Vec<ToolCall> = mine.iter().map(|c| call_of(c)).collect();
                if t.is_empty() && tool_calls.is_empty() {
                    continue;
                }
                out.push(Message::Assistant {
                    id: m.id.clone(),
                    content: (!t.is_empty()).then(|| t.clone()),
                    name: None,
                    tool_calls: (!tool_calls.is_empty()).then_some(tool_calls),
                });
            }
            ("tool", content) => {
                if let Some(tc) = &m.tool_call_id {
                    // The call this answers must be on an assistant message before it.
                    out.push(Message::Tool {
                        id: m.id.clone(),
                        content: content.clone(),
                        tool_call_id: tc.clone(),
                        error: None,
                    });
                }
            }
            _ => {}
        }
    }
    // Calls that named no parent belong to the run's last assistant message, or to one of their own.
    if !calls.is_empty() {
        let extra: Vec<ToolCall> = calls.iter().map(|c| call_of(c)).collect();
        let pos = out
            .iter()
            .rposition(|m| matches!(m, Message::Assistant { .. }));
        match pos {
            Some(i) => {
                if let Message::Assistant { tool_calls, .. } = &mut out[i] {
                    tool_calls.get_or_insert_with(Vec::new).extend(extra);
                }
            }
            None => out.insert(
                0,
                Message::Assistant {
                    id: format!("a-{run_id}"),
                    content: None,
                    name: None,
                    tool_calls: Some(extra),
                },
            ),
        }
    }
    let _ = any_assistant;
    // A tool message belongs after the assistant message that made its call: move each behind its caller.
    reorder(out)
}

/// Put every tool message right after the assistant message that holds its call.
fn reorder(msgs: Vec<Message>) -> Vec<Message> {
    let (tools, mut rest): (Vec<_>, Vec<_>) = msgs
        .into_iter()
        .partition(|m| matches!(m, Message::Tool { .. }));
    for t in tools {
        let Message::Tool { tool_call_id, .. } = &t else {
            continue;
        };
        let at = rest.iter().rposition(|m| {
            matches!(m, Message::Assistant { tool_calls: Some(c), .. } if c.iter().any(|c| &c.id == tool_call_id))
        });
        // A result with no call in this run's messages (the call came in an earlier run) goes last.
        match at {
            Some(i) => {
                // After the caller and any tool messages already placed there.
                let mut j = i + 1;
                while matches!(rest.get(j), Some(Message::Tool { .. })) {
                    j += 1;
                }
                rest.insert(j, t);
            }
            None => rest.push(t),
        }
    }
    rest
}

// ── interrupts and cards ─────────────────────────────────────────────────────

/// The card an interrupt becomes. A schema that is an enum or a list of constants is a `choose`; a boolean (or an
/// object with an `approved` boolean) is a `choose` between approving and rejecting; anything else is an `input`.
fn open_of(i: &Interrupt) -> Open {
    let schema = i.response_schema.clone();
    let options = schema.as_ref().map(options_of).unwrap_or_default();
    Open {
        id: i.id.clone(),
        reason: i.reason.clone(),
        question: i
            .message
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or_else(|| describe(i)),
        options,
        schema,
        answer: None,
        tool: i.tool_call_id.clone(),
    }
}

/// What an interrupt with no message says: its reason, and the tool it is about when an adapter names one in its
/// metadata (`{"mastra": {"toolName": ...}}`).
fn describe(i: &Interrupt) -> String {
    let tool = i.metadata.as_ref().and_then(|m| {
        m.values()
            .find_map(|v| v.get("toolName").and_then(Value::as_str))
    });
    match tool {
        Some(t) => format!("{} ({t})", i.reason),
        None => i.reason.clone(),
    }
}

const APPROVE: &str = "Approve";
const REJECT: &str = "Reject";

/// Whether a `choose` card's options are a remote agent's approval (its boolean or `{approved}` schema): a call that
/// would run if the answer is Approve. Tokens never approve.
pub(crate) fn is_approval(options: &[String]) -> bool {
    options.len() == 2 && options[0] == APPROVE && options[1] == REJECT
}

fn options_of(schema: &Value) -> Vec<String> {
    if let Some(e) = schema["enum"].as_array() {
        let o: Vec<String> = e
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if o.len() == e.len() {
            return o;
        }
    }
    for key in ["oneOf", "anyOf"] {
        if let Some(l) = schema[key].as_array() {
            let o: Vec<String> = l
                .iter()
                .filter_map(|v| v["const"].as_str().map(str::to_string))
                .collect();
            if !o.is_empty() && o.len() == l.len() {
                return o;
            }
        }
    }
    if schema["type"] == "boolean" || schema["properties"]["approved"]["type"] == "boolean" {
        return vec![APPROVE.into(), REJECT.into()];
    }
    vec![]
}

/// What a remote agent said, without any line the runner would read as a card: only [`action_line`] makes one, from an
/// interrupt the agent raised the standard way. A remote must not be able to raise a secret prompt, a trigger or a
/// sign-in by writing the line in its text.
fn without_action_lines(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim_start().starts_with("ATLAS_ACTION:"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The `ATLAS_ACTION` line for an open interrupt.
fn action_line(o: &Open, host: &str) -> String {
    let action = if o.options.is_empty() {
        json!({"kind": "input", "label": o.question, "reason": host})
    } else {
        json!({"kind": "choose", "question": o.question, "options": o.options})
    };
    format!("ATLAS_ACTION: {action}")
}

fn card_turn(ctx: &TurnCtx<'_>, o: &Open, host: &str, note: Option<&str>) -> TurnResult {
    let mut reply = String::new();
    if let Some(n) = note {
        reply.push_str(n);
        reply.push('\n');
    }
    reply.push_str(&action_line(o, host));
    TurnResult {
        reply,
        session: CrewmateSession {
            created_at: ctx.session.created_at,
            ..Default::default()
        },
        usage: None,
        observed: None,
    }
}

/// An answer, as the resume payload the interrupt's schema wants. `Err` says why it cannot be used.
fn parse_answer(o: &Open, answer: &str) -> Result<Value, String> {
    let answer = answer.trim();
    let Some(schema) = &o.schema else {
        return Ok(Value::String(answer.to_string()));
    };
    if !o.options.is_empty() {
        if schema["type"] == "boolean" {
            return Ok(Value::Bool(answer == APPROVE));
        }
        if schema["properties"]["approved"]["type"] == "boolean" {
            return Ok(json!({"approved": answer == APPROVE}));
        }
        if !o.options.iter().any(|x| x == answer) {
            return Err("that is not one of the options".into());
        }
        return Ok(Value::String(answer.to_string()));
    }
    match schema["type"].as_str() {
        Some("string") | None => Ok(Value::String(answer.to_string())),
        Some("integer" | "number" | "boolean" | "object" | "array") => {
            let v: Value = serde_json::from_str(answer).map_err(|_| {
                "the answer must be JSON of the shape the agent asked for".to_string()
            })?;
            if shape_ok(schema, &v) {
                Ok(v)
            } else {
                Err("the answer does not have the shape the agent asked for".into())
            }
        }
        Some(_) => Ok(Value::String(answer.to_string())),
    }
}

/// The part of JSON Schema this checks: the type, an object's required keys and their types. The agent validates the
/// rest; this keeps an answer of the wrong kind from leaving hostd.
fn shape_ok(schema: &Value, v: &Value) -> bool {
    let type_ok = |t: &str, v: &Value| match t {
        "string" => v.is_string(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "null" => v.is_null(),
        _ => true,
    };
    if let Some(t) = schema["type"].as_str()
        && !type_ok(t, v)
    {
        return false;
    }
    if let (Some(req), Some(obj)) = (schema["required"].as_array(), v.as_object()) {
        for k in req.iter().filter_map(Value::as_str) {
            if !obj.contains_key(k) {
                return false;
            }
        }
    }
    if let (Some(props), Some(obj)) = (schema["properties"].as_object(), v.as_object()) {
        for (k, p) in props {
            if let (Some(t), Some(x)) = (p["type"].as_str(), obj.get(k))
                && !type_ok(t, x)
            {
                return false;
            }
        }
    }
    true
}

// ── usage ────────────────────────────────────────────────────────────────────

/// The turn's usage in Atlas's terms. AG-UI's `inputTokens` includes cached reads and cache writes; Atlas's
/// `input_tokens` does not. A count the agent did not send stays absent. No usage at all records none.
pub(crate) fn usage_record(entries: &[TokenUsage], _ctx: &TurnCtx<'_>) -> Option<UsageRecord> {
    usage_of(entries)
}

pub(crate) fn usage_of(entries: &[TokenUsage]) -> Option<UsageRecord> {
    if entries.is_empty() {
        return None;
    }
    let sum = |f: fn(&TokenUsage) -> Option<u64>| -> Option<u64> {
        entries.iter().filter_map(f).reduce(u64::saturating_add)
    };
    let input = sum(|u| u.input_tokens);
    let cached = sum(|u| u.cached_input_tokens);
    let written = sum(|u| u.cache_write_input_tokens);
    let model = {
        let mut ms = entries.iter().filter_map(|u| u.model.clone());
        let first = ms.next();
        first.filter(|f| ms.all(|m| &m == f))
    };
    Some(UsageRecord {
        model,
        input_tokens: input.map(|i| {
            i.saturating_sub(cached.unwrap_or(0))
                .saturating_sub(written.unwrap_or(0))
        }),
        output_tokens: sum(|u| u.output_tokens),
        cache_read: cached,
        cache_write: written,
        cost_usd: None,
        duration_ms: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: u64, cached: Option<u64>) -> TokenUsage {
        TokenUsage {
            model: Some("m".into()),
            input_tokens: Some(input),
            output_tokens: Some(7),
            cached_input_tokens: cached,
            ..Default::default()
        }
    }

    #[test]
    fn agui_input_tokens_include_cache_and_atlas_input_tokens_do_not() {
        let r = usage_of(&[usage(120, Some(20))]).unwrap();
        assert_eq!(r.input_tokens, Some(100));
        assert_eq!(r.cache_read, Some(20));
        assert_eq!(r.cache_write, None, "an absent count is not zero");
        assert_eq!(r.output_tokens, Some(7));
        assert_eq!(r.cost_usd, None);
    }

    #[test]
    fn usage_of_several_runs_is_summed_and_none_records_none() {
        let r = usage_of(&[usage(100, None), usage(50, Some(10))]).unwrap();
        assert_eq!(r.input_tokens, Some(140));
        assert_eq!(r.output_tokens, Some(14));
        assert_eq!(r.model.as_deref(), Some("m"));
        assert!(usage_of(&[]).is_none());
        let mut other = usage(1, None);
        other.model = Some("n".into());
        assert_eq!(usage_of(&[usage(1, None), other]).unwrap().model, None);
    }

    fn open(schema: Option<Value>) -> Open {
        let options = schema.as_ref().map(options_of).unwrap_or_default();
        Open {
            id: "i".into(),
            reason: "r".into(),
            question: "q".into(),
            options,
            schema,
            answer: None,
            tool: None,
        }
    }

    #[test]
    fn an_interrupts_schema_decides_the_card_and_the_shape_of_the_answer() {
        // An enum: a choose; the answer is the picked string and nothing else.
        let o = open(Some(json!({"type": "string", "enum": ["DANFE", "Pix"]})));
        assert_eq!(o.options, ["DANFE", "Pix"]);
        assert_eq!(parse_answer(&o, "Pix").unwrap(), json!("Pix"));
        assert!(parse_answer(&o, "Boleto").is_err());
        // A boolean and Mastra's `{approved}`: approve or reject.
        let b = open(Some(json!({"type": "boolean"})));
        assert_eq!(parse_answer(&b, APPROVE).unwrap(), json!(true));
        assert_eq!(parse_answer(&b, REJECT).unwrap(), json!(false));
        let m = open(Some(
            json!({"type": "object", "properties": {"approved": {"type": "boolean"}}}),
        ));
        assert_eq!(
            parse_answer(&m, APPROVE).unwrap(),
            json!({"approved": true})
        );
        // No schema or a string: an input, taken as typed. An object: JSON that fits, or the card asks again.
        assert_eq!(parse_answer(&open(None), " hi ").unwrap(), json!("hi"));
        let f = open(Some(
            json!({"type": "object", "required": ["n"], "properties": {"n": {"type": "integer"}}}),
        ));
        assert!(f.options.is_empty());
        assert_eq!(parse_answer(&f, "{\"n\": 3}").unwrap(), json!({"n": 3}));
        assert!(parse_answer(&f, "{\"n\": \"x\"}").is_err());
        assert!(parse_answer(&f, "{}").is_err());
        assert!(parse_answer(&f, "not json").is_err());
    }

    #[test]
    fn the_card_line_names_the_host_for_an_input_and_the_options_for_a_choose() {
        let line = action_line(&open(None), "agents.example.com");
        let v: Value = serde_json::from_str(line.strip_prefix("ATLAS_ACTION: ").unwrap()).unwrap();
        assert_eq!(v["kind"], "input");
        assert_eq!(v["reason"], "agents.example.com");
        let line = action_line(&open(Some(json!({"enum": ["a", "b"]}))), "h");
        let v: Value = serde_json::from_str(line.strip_prefix("ATLAS_ACTION: ").unwrap()).unwrap();
        assert_eq!(v["kind"], "choose");
        assert_eq!(v["options"], json!(["a", "b"]));
    }
}
