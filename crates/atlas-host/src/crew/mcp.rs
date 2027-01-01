//! Crewmate MCP stdio server (`atlas mcp --crewmate <id>`).
//!
//! Implements a minimal JSON-RPC 2.0 MCP server over stdin/stdout.
//! Exposes these tools to the agent running inside the crewmate:
//!
//! - **`ask_user`**  — post a question to the mobile/desktop UI and block until
//!   answered (up to 30 min).
//! - **`set_profile`**   — update this crewmate's name or role.
//! - **`capture`**   — screenshots of a URL in real browsers (engines, widths, themes),
//!   attached to the task; an incomplete matrix is an error (`crew::capture`).
//! - **`locate`**    — which route, component and selector draw a region of a screenshot
//!   (`crew::locate`); asks for `ask_user` when two candidates are equally likely.
//! - **`ui_gate`**   — the fast UI gate: capture only the scenarios a change needs, rerun only the
//!   failed ones, register a fixed bug as a permanent regression (`crew::uigate`).
//! - **`approve`**   — answer a Claude permission-prompt (used with
//!   `--permission-prompt-tool mcp__atlas__approve`).
//! - **`delegate`**, **`task_status`**, **`my_tasks`** — hand work to another crewmate, read how it went, list what was
//!   handed over (`crew::delegation`).
//! - **`atlas_status`, `atlas_start_service`, `atlas_stop_service`, `atlas_logs`, `atlas_logs_search`,
//!   `atlas_wait_ready`, `atlas_url`** — the project's own tools, scoped to the task's work tree and, for a
//!   service, to what the repository's profile lists (`crew::devenv`): hostd decides each call, this process runs it.
//! - **`gate`**, **`gate_status`** — the profile's gate, run by hostd through the heavy queue; its exit code is recorded. A
//!   run that outlives the tool-call wait answers `running` with a run id, and `gate_status` polls it.
//!
//! Reads from env:
//!   `ATLAS_HOOK_PORT`, `ATLAS_HOOK_TOKEN`, `ATLAS_CREWMATE_ID`, `ATLAS_PANE_KEY`

use std::time::Duration;

use crate::agents::hook_server::CREWMATE_DECISION_WAIT;
use crate::crew::devenv;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

// ─── Entry point ─────────────────────────────────────────────────────────────

/// Serve the crewmate MCP protocol on stdin/stdout until EOF.
pub async fn serve(crewmate_id: &str) -> anyhow::Result<()> {
    // Install the ring crypto provider so rustls-no-provider works.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        // ask_user and approve wait for the owner up to hostd's own wait; this outlives it, so hostd answers first
        // (a clear "nobody answered" and an audit entry) and not a bare HTTP timeout.
        .timeout(CREWMATE_DECISION_WAIT + Duration::from_secs(60))
        .build()?;

    let env = Env::from_env(crewmate_id);

    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    let mut reader = BufReader::new(stdin).lines();
    let mut out = tokio::io::BufWriter::new(stdout);

    while let Some(line) = reader.next_line().await? {
        let line = line.trim().to_string();
        if line.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue, // ignore malformed lines
        };

        // Notifications have no "id"; handle them but send no response.
        if msg.get("id").is_none() {
            handle_notification(&msg, &mut out).await?;
            continue;
        }

        let id = msg["id"].clone();
        let method = msg["method"].as_str().unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        let result = dispatch(method, params, &client, &env).await;

        let response = match result {
            Ok(v) => json!({"jsonrpc":"2.0","id":id,"result":v}),
            Err(e) => json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":e}}),
        };

        write_line(&mut out, &response).await?;
    }

    Ok(())
}

// ─── Env ─────────────────────────────────────────────────────────────────────

struct Env {
    /// Where hostd is for this crewmate: `127.0.0.1`, or its gateway address when it runs in its own network namespace.
    hook_host: String,
    hook_port: String,
    hook_token: String,
    crewmate_id: String,
    pane_key: String,
    /// This turn's own secret (`ATLAS_TURN_SECRET`): the decision route accepts the pane's calls only with it.
    turn_secret: String,
    /// The turn outlives hostd (`engine::held`): it has a file to find hostd by.
    held: bool,
}

impl Env {
    fn from_env(crewmate_id: &str) -> Self {
        Self {
            hook_host: std::env::var("ATLAS_HOOK_HOST")
                .ok()
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| "127.0.0.1".to_string()),
            hook_port: std::env::var("ATLAS_HOOK_PORT").unwrap_or_default(),
            hook_token: std::env::var("ATLAS_HOOK_TOKEN").unwrap_or_default(),
            crewmate_id: std::env::var("ATLAS_CREWMATE_ID")
                .unwrap_or_else(|_| crewmate_id.to_string()),
            pane_key: std::env::var("ATLAS_PANE_KEY").unwrap_or_default(),
            turn_secret: std::env::var("ATLAS_TURN_SECRET").unwrap_or_default(),
            held: std::env::var("ATLAS_HOOK_ENDPOINT").is_ok_and(|f| !f.is_empty()),
        }
    }

    /// `(host, port, token)` to call hostd with now: the endpoint file `ATLAS_HOOK_ENDPOINT` names, read for this call (a live
    /// upgrade rewrites it with the new hostd's port), else what the environment said when this server started.
    fn endpoint(&self) -> (String, String, String) {
        self.endpoint_in(std::env::var("ATLAS_HOOK_ENDPOINT").ok().as_deref())
    }

    fn endpoint_in(&self, file: Option<&str>) -> (String, String, String) {
        let (port, token, host) = file
            .and_then(super::task_hooks::read_endpoint)
            .unwrap_or_default();
        (
            host.unwrap_or_else(|| self.hook_host.clone()),
            port.unwrap_or_else(|| self.hook_port.clone()),
            token.unwrap_or_else(|| self.hook_token.clone()),
        )
    }
}

// ─── Dispatch ────────────────────────────────────────────────────────────────

async fn dispatch(
    method: &str,
    params: Value,
    client: &reqwest::Client,
    env: &Env,
) -> Result<Value, String> {
    match method {
        "initialize" => Ok(json!({
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "atlas-crew-mcp", "version": env!("CARGO_PKG_VERSION") }
        })),

        "tools/list" => Ok(json!({
            "tools": offered(client, env).await
        })),

        "tools/call" => {
            let name = params["name"]
                .as_str()
                .ok_or_else(|| "missing tool name".to_string())?;
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or(Value::Object(Default::default()));
            call_tool(name, args, client, env).await
        }

        // ping — no-op, part of MCP spec
        "ping" => Ok(json!({})),

        other => Err(format!("method not found: {other}")),
    }
}

async fn handle_notification(
    msg: &Value,
    _out: &mut tokio::io::BufWriter<tokio::io::Stdout>,
) -> anyhow::Result<()> {
    // notifications/initialized and others: nothing to send back
    let _ = msg; // suppress lint
    Ok(())
}

// ─── Tool dispatch ────────────────────────────────────────────────────────────

async fn call_tool(
    name: &str,
    args: Value,
    client: &reqwest::Client,
    env: &Env,
) -> Result<Value, String> {
    match name {
        "ask_user" => tool_ask_user(args, client, env).await,
        "set_profile" => tool_set_profile(args, client, env).await,
        "capture" => tool_capture(args, client, env).await,
        "locate" => tool_locate(args, client, env).await,
        "ui_gate" => tool_ui_gate(args, client, env).await,
        "set_ui" => tool_set_ui(client, env).await,
        "approve" => tool_approve(args, client, env).await,
        "my_capabilities" => tool_my_capabilities(client, env).await,
        // Hostd does the work: these only relay, as capture and locate do.
        "secrets" => post_task_tool("secrets", Value::Null, client, env).await,
        "delegate" | "task_status" | "my_tasks" | "my_limits" | "knowledge_add"
        | "knowledge_search" | "knowledge_retract" => post_task_tool(name, args, client, env).await,
        "gate" | "gate_status" => post_task_tool(name, args, client, env).await,
        "atlas_agents"
        | "atlas_agent_send"
        | "atlas_channels"
        | "atlas_channel_read"
        | "atlas_channel_send"
        | "atlas_channel_create"
        | "atlas_channel_leave" => post_task_tool(name, args, client, env).await,
        project if devenv::TOOLS.contains(&project) => {
            tool_project(project, args, client, env).await
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

// ─── what this crewmate may use ───────────────────────────────────────────────

/// What hostd says this crewmate has (`POST /crew/<id>/capabilities`, `crew::capability::agent_view`).
async fn capabilities_of(
    client: &reqwest::Client,
    env: &Env,
    tool: &str,
) -> Result<String, String> {
    post_hook(
        client,
        env,
        tool,
        &format!("/crew/{}/capabilities", env.crewmate_id),
        &json!({}),
    )
    .await
}

/// `tools/list`: the tools of this server the crewmate is granted. This is what the model is offered, and no more: hostd
/// refuses a revoked tool at its route whatever is listed here. If hostd cannot be asked, only the core tools (the
/// permission channel, `ask_user`, `my_capabilities`) are offered.
async fn offered(client: &reqwest::Client, env: &Env) -> Value {
    let granted: Option<Vec<String>> = capabilities_of(client, env, "tools/list")
        .await
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|v| {
            v["tools"].as_array().map(|a| {
                a.iter()
                    .filter_map(|n| n.as_str().map(str::to_string))
                    .collect()
            })
        });
    let keep = |name: &str| match &granted {
        Some(g) => g.iter().any(|n| n == name),
        None => crate::crew::capability::CORE.contains(&name),
    };
    let mut all = tools_list();
    if let Value::Array(list) = &mut all {
        list.retain(|t| t["name"].as_str().is_some_and(keep));
    }
    all
}

/// `my_capabilities`: what this crewmate has, what it does not and why.
async fn tool_my_capabilities(client: &reqwest::Client, env: &Env) -> Result<Value, String> {
    Ok(text_result(
        capabilities_of(client, env, "my_capabilities").await?,
    ))
}

// ─── the project's tools ──────────────────────────────────────────────────────

/// A project tool of the task's own work tree. hostd decides first (`POST /crew/<id>/dev`: the task's profile, the
/// service it lists, the work tree to use), then this process, which runs as the crewmate's own user, runs the tool
/// there: the stack it starts is the crewmate's, in its tree, on the port offset hostd gave the task.
async fn tool_project(
    name: &str,
    args: Value,
    client: &reqwest::Client,
    env: &Env,
) -> Result<Value, String> {
    let path = format!("/crew/{}/dev", env.crewmate_id);
    let body = json!({ "pane_key": env.pane_key, "tool": name, "args": args });
    let grant = post_hook(client, env, name, &path, &body).await?;
    let grant: Value = serde_json::from_str(&grant).map_err(|e| format!("{name}: {e}"))?;
    let root = grant["root"]
        .as_str()
        .ok_or_else(|| format!("{name}: hostd named no work tree"))?;
    if let Some(offset) = grant["offset"].as_u64() {
        use_port_offset(offset);
    }
    let caller = atlas_tui::control::Caller::agent(
        Some("atlas-crew".to_string()),
        Some(env!("CARGO_PKG_VERSION").to_string()),
    );
    let root = std::path::Path::new(root);
    let ran = if name == "atlas_start_service" {
        atlas_tui::mcp::tools::start_service_or_runner(root, &args, &caller).await
    } else {
        atlas_tui::mcp::tools::call_with(root, name, &args, &caller).await
    };
    Ok(match ran {
        Ok(text) => text_result(text),
        Err(text) => json!({ "content": [{ "type": "text", "text": text }], "isError": true }),
    })
}

/// The task's `ATLAS_PORT_OFFSET` for everything this process loads or starts (the runtime reads it from the
/// environment, and a runner started from here inherits it).
fn use_port_offset(offset: u64) {
    // SAFETY: one request at a time is served (`serve` awaits each `dispatch`), and nothing of ours reads the
    // environment from another thread while a tool runs.
    unsafe { std::env::set_var(atlas_config::PORT_OFFSET_ENV, offset.to_string()) };
}

/// The project tools as `tools/list` offers them: the project MCP server's own definitions, with the ones that
/// depend on the profile worded for a crewmate, and `gate`.
fn project_tools() -> Vec<Value> {
    let Value::Array(all) = atlas_tui::mcp::tools::catalogue() else {
        return vec![];
    };
    let mut tools: Vec<Value> = all
        .into_iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| devenv::TOOLS.contains(&n)))
        .map(|mut t| {
            let worded = match t["name"].as_str() {
                Some("atlas_start_service") => Some(
                    "Start one service of this repository's profile (`services` in .atlas/crew.yaml) for THIS task's work \
                     tree, on ports of its own (the task's ATLAS_PORT_OFFSET: another task's stack never collides with \
                     it). With no stack running it starts one that runs exactly this service, so start the others one by \
                     one in the order they need each other, then call atlas_wait_ready. A service the profile does not \
                     list is refused with the reason (a repository that lists none does not let an agent start its \
                     stack). What you start stops when the task ends.",
                ),
                Some("atlas_stop_service") => Some(
                    "Stop one service of this repository's profile in this task's stack and mark it disabled (undo with \
                     atlas_start_service). A service the profile does not list is refused with the reason.",
                ),
                _ => None,
            };
            let note = " Scope: this task's own work tree only.";
            t["description"] = match (worded, t["description"].as_str()) {
                (Some(w), _) => json!(w),
                (None, Some(d)) => json!(format!("{d}{note}")),
                _ => t["description"].take(),
            };
            t
        })
        .collect();
    tools.push(json!({
        "name": "gate",
        "description": "Run this repository's gate (`gate` in .atlas/crew.yaml) for your work: the server runs it in your work tree through its heavy queue (`atlas run --heavy`, shared by every build of the machine, so it may wait for a slot), in a memory budget of its own (a gate that runs out of memory fails as the gate, it does not kill you), and answers with the exit code and the end of its output. The exit code is recorded on your task's review. A gate can take longer than a tool call may wait: the call then answers `{run_id, state: \"running\"}` after about 45 seconds and the server goes on with the run, also after your turn ends; call gate_status with that run_id and wait true until it says finished. Run it before you call the work done, and report the exit code it gave. If a run is already going, this call joins it instead of starting another.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "wait": { "type": "boolean", "description": "Hold the call up to about 45 seconds for the result (default true); false answers {run_id, state: \"running\"} at once." }
            }
        }
    }));
    tools.push(json!({
        "name": "gate_status",
        "description": "How a run of the gate stands: {run_id, state: \"running\"} or {state: \"finished\", exit_code, passed, error, output}. With wait true the call holds up to about 45 seconds for a run that is still going (call it again while the state is running). Without run_id it is your task's latest run. The result is also what your task's review shows.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "run_id": { "type": "string", "description": "The run_id the gate tool answered. Default: the latest run of this task." },
                "wait": { "type": "boolean", "description": "Hold the call up to about 45 seconds for the run to end. Default false." }
            }
        }
    }));
    tools
}

/// The tools a crewmate shares with the agents of a computer, by the same names (`mail::crewmates`).
fn agent_tools() -> Vec<Value> {
    let Value::Array(all) = atlas_tui::mcp::tools::catalogue() else {
        return vec![];
    };
    all.into_iter()
        .filter_map(|mut t| {
            t["description"] = json!(match t["name"].as_str()? {
                "atlas_agents" => {
                    "The other agents working where you do: the crewmates of this computer and, when your person \
                     started this task, their own agents in your project: {agents: [{name, kind, engine, worktree, \
                     state, since, title, files, computer}]}. `files` are what each changes and has not committed. \
                     Look before you edit a file somebody else may have open."
                }
                "atlas_agent_send" => {
                    "Write to another agent by its name from atlas_agents: {id, state, to}. It is told you are \
                     another agent and that you approve nothing. To ask something, say so: the answer comes to you \
                     as a later task."
                }
                "atlas_channels" | "atlas_channel_read" | "atlas_channel_send"
                | "atlas_channel_create" | "atlas_channel_leave" => return Some(t),
                _ => return None,
            });
            Some(t)
        })
        .collect()
}

// ─── ask_user ─────────────────────────────────────────────────────────────────

async fn tool_ask_user(args: Value, client: &reqwest::Client, env: &Env) -> Result<Value, String> {
    let question = args["question"]
        .as_str()
        .ok_or_else(|| "ask_user: missing 'question'".to_string())?;

    let ask_id = crate::paths::new_id();
    let options = args.get("options").cloned().unwrap_or(Value::Array(vec![]));
    let allow_text = args
        .get("allow_text")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let body = json!({
        "question": question,
        "options": options,
        "allow_text": allow_text,
        "pane_key": env.pane_key,
        "ask_id": ask_id,
        "member": args.get("member").and_then(Value::as_str),
    });

    let text = post_hook(
        client,
        env,
        "ask_user",
        &format!("/crew/{}/ask", env.crewmate_id),
        &body,
    )
    .await?;

    // {kind:"key",value:"..."} or {kind:"text",value:"..."}
    let answer_text = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("value").and_then(Value::as_str).map(str::to_string))
        .unwrap_or(text);
    Ok(text_result(answer_text))
}

// ─── set_profile ──────────────────────────────────────────────────────────────────

async fn tool_set_profile(
    args: Value,
    client: &reqwest::Client,
    env: &Env,
) -> Result<Value, String> {
    post_hook(
        client,
        env,
        "set_profile",
        &format!("/crew/{}/set_profile", env.crewmate_id),
        &args,
    )
    .await?;
    Ok(text_result("{\"ok\":true}"))
}

// ─── capture ──────────────────────────────────────────────────────────────────

/// Post the request to hostd, which runs the browsers (they are on the crew server, not in this
/// process) and answers with the combinations visited or `{"error": …}`.
async fn tool_capture(args: Value, client: &reqwest::Client, env: &Env) -> Result<Value, String> {
    post_task_tool("capture", args, client, env).await
}

// ─── locate ───────────────────────────────────────────────────────────────────

/// Same transport as `capture`: hostd reads the work tree and runs the browser.
async fn tool_locate(args: Value, client: &reqwest::Client, env: &Env) -> Result<Value, String> {
    post_task_tool("locate", args, client, env).await
}

// ─── ui_gate ──────────────────────────────────────────────────────────────────

/// Same road as `capture`: hostd plans, captures and remembers; this process only relays.
async fn tool_ui_gate(args: Value, client: &reqwest::Client, env: &Env) -> Result<Value, String> {
    post_task_tool("ui_gate", args, client, env).await
}

/// `POST /crew/<id>/<tool>` with the pane key and the arguments; the answer text is the tool result.
async fn post_task_tool(
    tool: &str,
    args: Value,
    client: &reqwest::Client,
    env: &Env,
) -> Result<Value, String> {
    let path = format!("/crew/{}/{tool}", env.crewmate_id);
    let body = json!({ "pane_key": env.pane_key, "args": args });
    Ok(text_result(
        post_hook(client, env, tool, &path, &body).await?,
    ))
}

/// `POST <path>` (a hook-server path, query included) with the hook token: the reply body, or the
/// error the agent reads. Every tool that calls a hook route goes through here, so a failure reads the
/// same from all of them: the server's own `{"error": …}` message as is, else
/// `<tool>: server returned <status>: <body>`, or `<tool>: HTTP error: …` when hostd is unreachable.
async fn post_hook(
    client: &reqwest::Client,
    env: &Env,
    tool: &str,
    path: &str,
    body: &Value,
) -> Result<String, String> {
    // A turn that outlives hostd (it has a file to find hostd by) asks again, the same call, until hostd is back: a
    // restart is not a refusal. Only the permission channel: nothing else may be done twice.
    let again = tool == "approve" && env.held;
    let until = tokio::time::Instant::now() + HOSTD_AWAY;
    let resp = loop {
        let (host, port, token) = env.endpoint();
        let sent = client
            .post(format!("http://{host}:{port}{path}"))
            .header("X-Atlas-Hook-Token", token)
            .json(body)
            .send()
            .await;
        // An answer, also a refusal, is hostd's: only one that cannot be reached is waited for.
        if !(again && sent.is_err() && tokio::time::Instant::now() < until) {
            break sent.map_err(|e| format!("{tool}: HTTP error: {e}"))?;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    };
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if status.is_success() {
        return Ok(text);
    }
    Err(serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v["error"].as_str().map(str::to_string))
        .unwrap_or_else(|| format!("{tool}: server returned {status}: {text}")))
}

/// How long a held turn's permission request waits for a hostd that went away.
pub(crate) const HOSTD_AWAY: std::time::Duration = std::time::Duration::from_secs(120);

/// An MCP tool result holding one text block.
fn text_result(text: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": text.into() }] })
}

// ─── set_ui ───────────────────────────────────────────────────────────────────

/// Post the mark to hostd, which records it on the task the pane names.
async fn tool_set_ui(client: &reqwest::Client, env: &Env) -> Result<Value, String> {
    let path = format!("/crew/{}/set_ui", env.crewmate_id);
    let body = json!({ "pane_key": env.pane_key });
    Ok(text_result(
        post_hook(client, env, "set_ui", &path, &body).await?,
    ))
}

// ─── approve ──────────────────────────────────────────────────────────────────

/// What claude's permission-prompt tool is called with (`{tool_name, input, tool_use_id}`, recorded from claude 2.1.340 in
/// `engine/testdata/claude-permission-request.json`) as hostd's decision reads a call: the call's input is `tool_input`. Left
/// as claude names it, hostd saw no input: the approval card was empty and no rule that reads a command or a path matched.
fn decision_payload(mut args: Value) -> Value {
    if let Some(obj) = args.as_object_mut()
        && !obj.contains_key("tool_input")
        && let Some(input) = obj.remove("input")
    {
        obj.insert("tool_input".into(), input);
    }
    args
}

async fn tool_approve(args: Value, client: &reqwest::Client, env: &Env) -> Result<Value, String> {
    // The pane is in the body, as the route reads it.
    let path = "/hook/claude/decision";
    let body = json!({
        "pane_key": env.pane_key,
        "turn": env.turn_secret,
        "payload": decision_payload(args),
    });
    // Any failure to reach hostd's decision (a refused token, a hostd that went away) is a deny, never a tool error: what claude
    // does with a permission-prompt tool that errors is its own business, and an agent hostd cannot reach must not run a call.
    let text = match post_hook(client, env, "approve", path, &body).await {
        Ok(text) => text,
        Err(e) => {
            let denied = json!({
                "behavior": "deny",
                "message": format!("Permission denied: the approval request failed ({e})")
            });
            return Ok(json!({ "content": [{ "type": "text", "text": denied.to_string() }] }));
        }
    };

    // Parse {"decision": "allow"|"deny"|null, "message"?}
    let reply: Value = serde_json::from_str(&text).unwrap_or_default();
    let decision = reply["decision"].as_str();
    let message = reply["message"].as_str().filter(|m| !m.is_empty());

    // Only an explicit allow allows. No decision means nobody answered (no one could, or hostd's wait ran out).
    // A deny carries what hostd says (why, and the person's comment): it is the message claude shows the model.
    let result = match decision {
        Some("allow") => json!({ "behavior": "allow" }),
        // The call is held for the owner and the run ends here (`runner::suspend`): `interrupt` makes claude end the turn
        // itself, with its session whole, so it resumes when the owner has answered.
        Some(_) if reply["suspended"].as_bool() == Some(true) => json!({
            "behavior": "deny",
            "message": message.unwrap_or("Suspended: the owner has not answered yet."),
            "interrupt": true
        }),
        Some(_) => json!({
            "behavior": "deny",
            "message": message.unwrap_or("Permission denied by the user.")
        }),
        None => json!({
            "behavior": "deny",
            "message": message.unwrap_or("Permission denied: nobody answered the approval request.")
        }),
    };

    Ok(json!({
        "content": [{ "type": "text", "text": result.to_string() }]
    }))
}

// ─── the tools hostd runs for an AG-UI agent ──────────────────────────────────

/// The tools hostd offers a remote AG-UI agent as frontend tools and runs itself (`crew::agui`): the ones whose work
/// hostd does (`/crew/<id>/<route>`), never `approve` (claude's permission prompt) and never the project tools,
/// which this process runs in the crewmate's work tree as its own Linux user: hostd must not.
pub(crate) const FRONTEND: [&str; 10] = [
    "ask_user",
    "set_profile",
    "capture",
    "locate",
    "ui_gate",
    "set_ui",
    "delegate",
    "task_status",
    "my_tasks",
    "gate",
];

/// The schemas of [`FRONTEND`], as MCP lists them (`name`, `description`, `inputSchema`).
pub(crate) fn frontend_tools() -> Vec<Value> {
    tools_list()
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["name"].as_str().is_some_and(|n| FRONTEND.contains(&n)))
        .cloned()
        .collect()
}

/// Run one of [`FRONTEND`] as crewmate `crewmate_id` in `pane_key`, through hostd's own hook route (the one the MCP
/// server uses), and return the text it answers. The caller has asked `approval::decide` first.
pub(crate) async fn call_frontend(
    (hook_port, hook_token): (u16, &str),
    crewmate_id: &str,
    pane_key: &str,
    name: &str,
    args: Value,
) -> Result<String, String> {
    if !FRONTEND.contains(&name) {
        return Err(format!("{name} is not a tool hostd runs for this agent"));
    }
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .timeout(CREWMATE_DECISION_WAIT + Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let env = Env {
        // hostd's own process: its hook server always listens on loopback, whatever namespace the crewmate is in.
        hook_host: "127.0.0.1".into(),
        hook_port: hook_port.to_string(),
        hook_token: hook_token.to_string(),
        crewmate_id: crewmate_id.to_string(),
        pane_key: pane_key.to_string(),
        // A frontend tool never asks for a permission (`approve`): the turn secret is that route's.
        turn_secret: String::new(),
        held: false,
    };
    let out = call_tool(name, args, &client, &env).await?;
    Ok(tool_text(&out))
}

/// The text blocks of an MCP tool result, joined.
fn tool_text(result: &Value) -> String {
    result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

// ─── Tool schemas ─────────────────────────────────────────────────────────────

fn tools_list() -> Value {
    let mut tools = crew_tools();
    if let Value::Array(list) = &mut tools {
        list.extend(project_tools());
        list.extend(agent_tools());
    }
    tools
}

fn crew_tools() -> Value {
    let mut all = json!([
        {
            "name": "ask_user",
            "description": "Ask the user a question and block until they answer (up to 30 min). On a crew with several people, `member` names the one to ask; leave it out to ask whoever asked you for the work.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "question": {
                        "type": "string",
                        "description": "The question to present to the user."
                    },
                    "options": {
                        "type": "array",
                        "description": "Optional predefined answer choices.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "key":      { "type": "string" },
                                "title":    { "type": "string" },
                                "subtitle": { "type": "string" }
                            },
                            "required": ["key", "title"]
                        }
                    },
                    "allow_text": {
                        "type": "boolean",
                        "description": "Whether a free-text answer is accepted in addition to option keys."
                    },
                    "member": {
                        "type": "string",
                        "description": "The person to ask, by name (a crew with members only). Write @Name in a reply to tell someone without asking."
                    }
                },
                "required": ["question"]
            }
        },
        {
            "name": "set_profile",
            "description": "Update this crewmate's name or role. Automations are not set here: propose one with the add_trigger action so the user approves it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name":        { "type": "string" },
                    "role":        { "type": "string" }
                }
            }
        },
        {
            "name": "capture",
            "description": "Open a URL in real browsers and attach screenshots to this task: one per engine x width x theme (default every engine, 390 + 1440 px, light + dark, full page). The answer lists every screenshot with its `path` in your working directory: open it with your file-reading tool, never search for it. Fails, naming them, when any combination is missing, so a capture that returns is complete. localhost URLs of a server you started work; where each crewmate runs as its own user, another crewmate's server and private or metadata addresses are refused. Use it to look at a UI change before and after you make it.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "http:// or https:// only." },
                    "widths": { "type": "array", "items": { "type": "integer" }, "description": "Viewport widths in px (200-4000). Default [390, 1440]." },
                    "themes": { "type": "array", "items": { "type": "string", "enum": ["light", "dark"] } },
                    "engines": { "type": "array", "items": { "type": "string", "enum": crate::crew::capture::spec::ENGINES } },
                    "slow_network": { "type": "boolean", "description": "Delay every request (a poor connection)." },
                    "full_page": { "type": "boolean", "description": "Scroll to the end and shoot the whole page. Default true." },
                    "dom": { "type": "boolean", "description": "Also write each cell's element boxes (tag, role, name, text, data-testid, selector, x/y/w/h in CSS px) as <name>.dom.json next to the PNG; each shot then lists it as `dom`. Default false. The `locate` tool does this for you." },
                    "checks": { "type": "boolean", "description": "Also run the UI detectors (empty band, gutter, sibling overlap, raw text, action hierarchy, layout shift, focus after activation) and write each cell's findings as <name>.findings.json. Default false. The `ui_gate` tool does this for you." },
                    "steps": {
                        "type": "array",
                        "description": "Before the screenshot, at most 20: {do:'click'|'fill'|'press'|'wait_for'|'wait_ms', selector?, text?, key?, ms?}. `selector` is a CSS selector; `key` is a KeyboardEvent.key name, with modifiers (Alt, Control, Meta, Shift) joined to it by a plus sign.",
                        "items": { "type": "object" }
                    }
                },
                "required": ["url"]
            }
        },
        {
            "name": "locate",
            "description": "Find where a screenshot is drawn in the code. Give the image (a path in your work tree, e.g. .atlas/attachments/<task>/<name>), optionally a rect [x, y, w, h] in the image's pixels, and the `url` of the page it shows (a dev server on this machine works): atlas opens that page in a real browser, ranks the elements under the rect (or the page's main landmark when there is no rect) and maps the URL to route files (SvelteKit src/routes/**/+page.svelte, Next app/**/page.tsx and pages/**, Flutter GoRoute(path:)) and the element's data-testid or text to the files that contain it. Returns `candidates` [{route_file, component_file, selector, testid, text, score}] best first, and `ambiguous: true` when the top two are within 10% of each other. When `ambiguous` is true you MUST call ask_user with the candidates as options (each option: its selector and text) and only then edit; never pick one yourself.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "image": { "type": "string", "description": "Path of the screenshot inside your work tree." },
                    "rect": { "type": "array", "items": { "type": "number" }, "minItems": 4, "maxItems": 4, "description": "[x, y, w, h] of the region, in the image's pixels. Omit for the whole page." },
                    "url": { "type": "string", "description": "http(s) URL of the page the image shows. Required: the element boxes come from the live page." },
                    "width": { "type": "integer", "description": "Viewport width in px to open the page at. Default: the image's width when it is 390 or 1440, else 1440." }
                },
                "required": ["image", "url"]
            }
        },
        {
            "name": "ui_gate",
            "description": "The fast UI gate. `run {base_url}` plans from your change: the routes the diff touches (atlas.yaml `affected:` rules) plus every registered regression, captures each scenario (every engine, 390 + 1440 px, light + dark) and answers pass/fail per scenario with the capture names. A scenario that already passed over the same project bytes is a cache hit and is not captured again. `rerun_failed` captures only the scenarios that failed last time. `add_regression {url, note}` registers a UI bug you just fixed in `.atlas/ui-regressions.json`: commit that file with your fix, and every later run replays it. Run it before you finish a UI task.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["run", "rerun_failed", "add_regression"] },
                    "base_url": { "type": "string", "description": "run: where the app is served, e.g. http://localhost:5173. Routes are joined to it." },
                    "routes": { "type": "array", "items": { "type": "string" }, "description": "run: pages to check instead of the ones the diff implies (paths starting with /)." },
                    "files": { "type": "array", "items": { "type": "string" }, "description": "run: changed files instead of the git diff, project-relative." },
                    "force": { "type": "boolean", "description": "run: ignore the cache and capture everything (the data behind the page changed)." },
                    "url": { "type": "string", "description": "add_regression: the page that was broken." },
                    "note": { "type": "string", "description": "add_regression: what was wrong." },
                    "widths": { "type": "array", "items": { "type": "integer" }, "description": "add_regression: widths of the scenario (default 390, 1440)." },
                    "themes": { "type": "array", "items": { "type": "string", "enum": ["light", "dark"] } },
                    "engines": { "type": "array", "items": { "type": "string", "enum": crate::crew::capture::spec::ENGINES } }
                },
                "required": ["action"]
            }
        },
        {
            "name": "set_ui",
            "description": "Mark this task as a UI task: it changes what people see. A UI task is only done with at least two captures you took (use the capture tool, before and after your change); finishing without them asks the user instead. Call it when the task turns out to change the interface and nobody said so.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "approve",
            "description": "Answer a Claude permission-prompt (use with --permission-prompt-tool mcp__atlas__approve).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "tool_name":   { "type": "string" },
                    "input":       { "type": "object" },
                    "tool_use_id": { "type": "string" }
                },
                "required": ["tool_name", "input"]
            }
        },
        {
            "name": "my_capabilities",
            "description": "What you may use: the tools of this server you have, the ones you do not (with the reason and which grants decided), and the external MCP servers the owner gave you, with their tools. If you need something you do not have, say so with ask_user: only the owner adds servers and grants tools.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ]);
    // The delegation tools (`crew::delegation`), each backed by a hook route of the same name.
    if let Some(list) = all.as_array_mut() {
        list.extend(crate::crew::delegation::tool_schemas());
        list.extend(crate::crew::resources::tool_schemas());
        list.push(crate::crew::secrets::tool_schema());
        // The organization-memory tools (`crew::knowledge`), each backed by a hook route of the same name.
        list.extend(crate::crew::knowledge::agent::tool_schemas());
    }
    all
}

/// The agent MCP client's environment for a test: the hook endpoint of the hostd in `hostd_dir`.
#[cfg(all(test, unix))]
fn env_for_test(
    hostd_dir: &std::path::Path,
    crewmate_id: &str,
    pane_key: &str,
) -> Result<Env, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(hostd_dir))
        .map_err(|e| format!("no hook endpoint: {e}"))?;
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    Ok(Env {
        hook_host: Some(get("ATLAS_HOOK_HOST"))
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| "127.0.0.1".to_string()),
        hook_port: get("ATLAS_HOOK_PORT"),
        hook_token: get("ATLAS_HOOK_TOKEN"),
        crewmate_id: crewmate_id.to_string(),
        pane_key: pane_key.to_string(),
        // What the engine of that turn would have in its env: the secret of the turn the hostd has registered for the task. A
        // task with no real turn gets one registered here (a call is made by a turn), with no secret.
        turn_secret: crate::crew::hub::TEST_HUBS
            .lock()
            .iter()
            .rev()
            .find(|(d, _)| d == hostd_dir)
            .and_then(|(_, h)| h.upgrade())
            .and_then(|hub| {
                let task = pane_key.rsplit(':').next()?;
                let mut turns = hub.crew.turn_cancels.lock();
                let cancel = turns
                    .entry(task.to_string())
                    .or_insert_with(crate::crew::engine::TurnCancel::new);
                cancel.secret().map(str::to_string)
            })
            .unwrap_or_default(),
        held: false,
    })
}

/// What the agent's MCP client does for one `tools/call`, against the hostd whose hook endpoint is
/// in `hostd_dir`: the real dispatch, the real HTTP request, as crewmate `crewmate_id` in pane
/// `pane_key`. Lets a test cross the whole path (MCP, hook route, hostd, runner).
#[cfg(all(test, unix))]
pub(crate) async fn call_for_test(
    hostd_dir: &std::path::Path,
    crewmate_id: &str,
    pane_key: &str,
    tool: &str,
    arguments: Value,
) -> Result<Value, String> {
    let env = env_for_test(hostd_dir, crewmate_id, pane_key)?;
    let params = json!({"name": tool, "arguments": arguments});
    dispatch("tools/call", params, &reqwest::Client::new(), &env).await
}

/// A POST of `body` to hostd's hook route `path`, as an agent process of the crewmate would send it (what a gate
/// command of an engine does): the reply body.
#[cfg(all(test, unix))]
pub(crate) async fn post_for_test(
    hostd_dir: &std::path::Path,
    crewmate_id: &str,
    path: &str,
    body: &Value,
) -> Result<String, String> {
    // The turn's secret is the one hostd registered for the pane the body names, as the engine's env would carry it.
    let pane = body["pane_key"].as_str().unwrap_or_default();
    let env = env_for_test(hostd_dir, crewmate_id, pane)?;
    let mut body = body.clone();
    body["turn"] = json!(env.turn_secret);
    post_hook(&reqwest::Client::new(), &env, "test", path, &body).await
}

/// The names `tools/list` offers this crewmate through hostd, as the agent's MCP client reads them.
#[cfg(all(test, unix))]
pub(crate) async fn offered_for_test(
    hostd_dir: &std::path::Path,
    crewmate_id: &str,
    pane_key: &str,
) -> Vec<String> {
    let env = env_for_test(hostd_dir, crewmate_id, pane_key).unwrap();
    offered(&reqwest::Client::new(), &env)
        .await
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect()
}

// ─── Helpers ──────────────────────────────────────────────────────────────────

async fn write_line(
    out: &mut tokio::io::BufWriter<tokio::io::Stdout>,
    v: &Value,
) -> anyhow::Result<()> {
    let mut line = serde_json::to_string(v)?;
    line.push('\n');
    out.write_all(line.as_bytes()).await?;
    out.flush().await?;
    Ok(())
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // A live upgrade of hostd rewrites the endpoint file the agent was started with: this server, started before it, calls the port and
    // the token the file names now, and the ones it started with only when there is no file.
    #[test]
    fn the_endpoint_file_wins_over_what_the_server_started_with() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hook-endpoint.env");
        std::fs::write(
            &file,
            "ATLAS_HOOK_PORT=4242\nATLAS_HOOK_TOKEN=new-token-new-token\n",
        )
        .unwrap();
        let env = Env {
            hook_host: "127.0.0.1".into(),
            hook_port: "1".into(),
            hook_token: "old-token".into(),
            crewmate_id: "c".into(),
            pane_key: "p".into(),
            turn_secret: String::new(),
            held: false,
        };
        let (host, port, token) = env.endpoint_in(file.to_str());
        assert_eq!(
            (host.as_str(), port.as_str(), token.as_str()),
            ("127.0.0.1", "4242", "new-token-new-token")
        );
        // No file (or one that cannot be read): what the environment said.
        for missing in [None, Some("/no/such/endpoint")] {
            let (_, port, token) = env.endpoint_in(missing);
            assert_eq!((port.as_str(), token.as_str()), ("1", "old-token"));
        }
    }

    /// A one-shot hook server on 127.0.0.1 that answers the first request with `status` and `body`.
    async fn answering(status: &'static str, body: &'static str) -> Env {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
        });
        Env {
            hook_port: port.to_string(),
            hook_host: "127.0.0.1".into(),
            hook_token: "tok".into(),
            crewmate_id: "c1".into(),
            pane_key: "crew:c1:t1".into(),
            turn_secret: String::new(),
            held: false,
        }
    }

    // Every tool that calls a hook route reports a failure the same way. Before, capture/locate/ui_gate/
    // set_ui returned the server's `{"error"}` message while ask_user/set_profile/approve returned the raw
    // `server returned 422: {"error":…}`, and capture's fallback had no tool name: the agent read two
    // formats for the same kind of failure.
    #[tokio::test]
    async fn a_hook_route_failure_reads_the_same_from_every_tool() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::new();
        let env = answering("422 Unprocessable Entity", r#"{"error":"not your task"}"#).await;
        let err = post_hook(
            &client,
            &env,
            "set_profile",
            "/crew/c1/set_profile",
            &json!({}),
        )
        .await
        .unwrap_err();
        assert_eq!(err, "not your task", "the server's own message, as is");

        let env = answering("400 Bad Request", "").await;
        let err = post_hook(&client, &env, "ask_user", "/crew/c1/ask", &json!({}))
            .await
            .unwrap_err();
        assert_eq!(err, "ask_user: server returned 400 Bad Request: ");

        let env = answering("200 OK", r#"{"value":"yes"}"#).await;
        let ok = post_hook(&client, &env, "capture", "/crew/c1/capture", &json!({}))
            .await
            .unwrap();
        assert_eq!(ok, r#"{"value":"yes"}"#);

        let dead = Env {
            hook_port: "1".into(),
            hook_host: "127.0.0.1".into(),
            ..env
        };
        let err = post_hook(&client, &dead, "locate", "/crew/c1/locate", &json!({}))
            .await
            .unwrap_err();
        assert!(err.starts_with("locate: HTTP error: "), "{err}");
    }

    /// What `mcp__atlas__approve` tells Claude Code for hostd's reply to the prompt.
    async fn approve_behavior(reply: &'static str) -> Value {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let env = answering("200 OK", reply).await;
        let out = tool_approve(
            json!({"tool_name": "Bash", "input": {"command": "ls"}}),
            &reqwest::Client::new(),
            &env,
        )
        .await
        .unwrap();
        serde_json::from_str(out["content"][0]["text"].as_str().unwrap()).unwrap()
    }

    // After a live upgrade of hostd the old headless claude keeps running with a token that died with the old hostd: its
    // approvals get 401 (or no answer at all). That is a deny, not a tool error (#1091).
    #[tokio::test]
    async fn an_approval_hostd_refuses_or_cannot_answer_is_a_deny() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let call = |env: Env| async move {
            let out = tool_approve(
                json!({"tool_name": "Bash", "input": {"command": "ls"}}),
                &reqwest::Client::new(),
                &env,
            )
            .await
            .expect("a deny, not an error");
            serde_json::from_str::<Value>(out["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        let refused = call(answering("401 Unauthorized", "").await).await;
        assert_eq!(refused["behavior"], "deny", "{refused}");
        assert!(
            refused["message"].as_str().unwrap().contains("401"),
            "{refused}"
        );
        let mut gone = answering("200 OK", "{}").await;
        gone.hook_port = "1".into();
        assert_eq!(call(gone).await["behavior"], "deny");
    }

    // A revoked turn's token is refused at once by the hostd that is there: that is an answer, not a hostd that is away, and
    // the engine is told so instead of waiting out a restart.
    #[tokio::test]
    async fn a_held_turn_does_not_wait_on_a_refused_token() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut env = answering("401 Unauthorized", "").await;
        env.held = true;
        let out = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            tool_approve(
                json!({"tool_name": "Bash", "input": {"command": "ls"}}),
                &reqwest::Client::new(),
                &env,
            ),
        )
        .await
        .expect("still asking a hostd that refused it")
        .unwrap();
        let said: Value =
            serde_json::from_str(out["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(said["behavior"], "deny", "{said}");
    }

    // #524 review of the same class: an approval nobody answered (no one could, or the 30 minutes ran out) came
    // back from hostd as `{"decision":null}` and `mcp__atlas__approve` ALLOWED the tool, so a headless Claude crewmate
    // with `approval: ask` ran every command nobody was there to approve. Only an explicit allow allows.
    #[tokio::test]
    async fn only_an_explicit_allow_lets_a_headless_claude_tool_run() {
        assert_eq!(
            approve_behavior(r#"{"decision":"allow"}"#).await["behavior"],
            "allow"
        );
        let denied = approve_behavior(r#"{"decision":"deny"}"#).await;
        assert_eq!(denied["behavior"], "deny");
        assert_eq!(denied["message"], "Permission denied by the user.");
        for unanswered in [r#"{"decision":null}"#, "{}"] {
            let r = approve_behavior(unanswered).await;
            assert_eq!(r["behavior"], "deny", "{unanswered}: nobody approved it");
            assert!(
                r["message"].as_str().unwrap().contains("nobody answered"),
                "the agent is told it was not the owner's no: {r}"
            );
        }
    }

    // The permission request as claude 2.1.340 sent it (`engine/testdata/claude-permission-request.json`): the call's input is
    // `input`. hostd's decision reads `tool_input`, so it is renamed on the way; one already named `tool_input` is left alone.
    #[test]
    fn claudes_permission_request_reaches_hostd_with_its_input_as_tool_input() {
        let real: Value = serde_json::from_str(include_str!(
            "engine/testdata/claude-permission-request.json"
        ))
        .unwrap();
        let sent = decision_payload(real.clone());
        assert_eq!(sent["tool_name"], "Bash");
        assert_eq!(sent["tool_input"], real["input"]);
        assert!(
            sent["tool_input"]["command"]
                .as_str()
                .unwrap()
                .starts_with("touch "),
            "{sent}"
        );
        assert!(sent.get("input").is_none(), "{sent}");
        assert_eq!(sent["tool_use_id"], real["tool_use_id"]);
        let named = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
        assert_eq!(decision_payload(named.clone()), named);
    }

    #[test]
    fn tools_list_names_every_tool_exactly_once() {
        // By name, not by count: a count went stale every time two branches each added a tool.
        let list = tools_list();
        let mut all: Vec<&str> = list
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        all.sort_unstable();
        assert_eq!(
            all,
            [
                "approve",
                "ask_user",
                "atlas_agent_send",
                "atlas_agents",
                "atlas_channel_create",
                "atlas_channel_leave",
                "atlas_channel_read",
                "atlas_channel_send",
                "atlas_channels",
                "atlas_logs",
                "atlas_logs_search",
                "atlas_start_service",
                "atlas_status",
                "atlas_stop_service",
                "atlas_url",
                "atlas_wait_ready",
                "capture",
                "delegate",
                "gate",
                "gate_status",
                "knowledge_add",
                "knowledge_retract",
                "knowledge_search",
                "locate",
                "my_capabilities",
                "my_limits",
                "my_tasks",
                "secrets",
                "set_profile",
                "set_ui",
                "task_status",
                "ui_gate"
            ]
        );
    }

    // The description is the only place the agent learns the ask_user rule.
    #[test]
    fn the_locate_description_tells_the_agent_to_ask_when_ambiguous() {
        let list = tools_list();
        let t = list
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == "locate")
            .unwrap();
        let d = t["description"].as_str().unwrap();
        assert!(
            d.contains("ambiguous") && d.contains("ask_user") && d.contains("10%"),
            "{d}"
        );
        assert_eq!(t["inputSchema"]["required"], json!(["image", "url"]));
    }

    #[tokio::test]
    async fn dispatch_initialize() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::new();
        let env = Env {
            hook_port: "9999".into(),
            hook_host: "127.0.0.1".into(),
            hook_token: "tok".into(),
            crewmate_id: "bot1".into(),
            pane_key: "pane1".into(),
            turn_secret: String::new(),
            held: false,
        };
        let result = dispatch("initialize", Value::Null, &client, &env)
            .await
            .unwrap();
        assert_eq!(result["protocolVersion"], "2024-11-05");
        assert!(result["capabilities"]["tools"].is_object());
    }

    #[tokio::test]
    async fn dispatch_tools_list() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::new();
        let env = Env {
            hook_port: "9999".into(),
            hook_host: "127.0.0.1".into(),
            hook_token: "tok".into(),
            crewmate_id: "bot1".into(),
            pane_key: "pane1".into(),
            turn_secret: String::new(),
            held: false,
        };
        let result = dispatch("tools/list", Value::Null, &client, &env)
            .await
            .unwrap();
        // Nobody answers on that port: hostd cannot say what this crewmate has, so only the core tools are offered
        // (the permission channel, `ask_user`, `my_capabilities`); the rest wait for hostd to say.
        let mut offered: Vec<&str> = result["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        offered.sort_unstable();
        assert_eq!(offered, ["approve", "ask_user", "my_capabilities"]);
        // Each is the definition the full list carries.
        for t in result["tools"].as_array().unwrap() {
            assert!(tools_list().as_array().unwrap().contains(t), "{t}");
        }
    }

    #[tokio::test]
    async fn dispatch_unknown_method() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let client = reqwest::Client::new();
        let env = Env {
            hook_port: "9999".into(),
            hook_host: "127.0.0.1".into(),
            hook_token: "tok".into(),
            crewmate_id: "bot1".into(),
            pane_key: "pane1".into(),
            turn_secret: String::new(),
            held: false,
        };
        let result = dispatch("nonexistent/method", Value::Null, &client, &env).await;
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("method not found"));
    }
}
