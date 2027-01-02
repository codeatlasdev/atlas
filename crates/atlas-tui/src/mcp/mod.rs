//! Minimal MCP server over stdio (JSON-RPC 2.0, newline-delimited), hand-rolled:
//! initialize, ping, tools/*, resources/*, prompts/*, notifications/initialized.
//! stdout carries protocol messages only; diagnostics go to stderr.

mod affected;
#[cfg(test)]
mod affected_tests;
mod agents;
mod channels;
mod chat;
mod crew_dry_run;
pub mod logs;
pub mod prompts;
mod replaced;
pub mod resources;
pub mod tools;
mod work_status;

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio::io::{AsyncWrite, AsyncWriteExt, BufReader};

use crate::control::Caller;

/// Latest protocol revision we implement. Clients requesting anything we don't
/// know get this back from `initialize` and decide whether to proceed (MCP
/// lifecycle → version negotiation).
///
/// 2025-11-25 changelog review (https://modelcontextprotocol.io/specification/2025-11-25/changelog):
/// nothing there changes a tools-only stdio server. Icons, tasks, URL
/// elicitation, sampling-with-tools and the OAuth/HTTP items are optional or
/// HTTP-only; JSON Schema 2020-12 as default dialect is satisfied by our plain
/// `{"type":"object",…}` schemas; SEP-1303 (input-validation failures are tool
/// execution errors, not protocol errors) is how `tools::call` already behaves;
/// stderr may carry any logging (we only use it for diagnostics).
pub const PROTOCOL_VERSION: &str = "2025-11-25";
/// Revisions we accept verbatim in `initialize` (echoed back when requested).
const SUPPORTED_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
/// JSON-RPC batching exists only in this revision: added in 2025-03-26, removed
/// in 2025-06-18 (changelog "Remove support for JSON-RPC batching"), absent from 2024-11-05.
const BATCH_VERSION: &str = "2025-03-26";

const INSTRUCTIONS: &str = "Atlas dev-environment tools for this project. Start with atlas_status. \
To talk to other agents and sessions use atlas_agents and atlas_agent_send/ask/reply/inbox/wait/start, not your \
engine's own agent messaging (that is for your own subagents). \
Read tools (status, logs, logs_search, config) work from files even when `atlas dev` is not running. \
Control tools (restart/stop/start service, reload, run_action, wait_ready) need the stack running: start it with `atlas_up` \
(idempotent, background; the developer's `atlas dev` attaches to it) and re-read atlas.yaml with `atlas_reload`. \
Never run `atlas dev` in a shell; there is no tool that stops the whole stack, that is the developer's `atlas down`. \
Actions with a confirm message need the user's approval before you pass confirmed=true.";

// JSON-RPC error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
/// Implementation-defined server error (JSON-RPC reserves -32000..-32099): too many requests at once.
const SERVER_BUSY: i64 = -32000;

/// Requests running at once; the next one is answered with [`SERVER_BUSY`] (#304).
const MAX_IN_FLIGHT: usize = 32;
/// Replies waiting for stdout. A client that stops reading stalls the reader instead of growing it.
const WRITE_QUEUE: usize = 64;

pub struct Server {
    root: PathBuf,
    /// Version agreed in `initialize` (per connection); gates JSON-RPC batching.
    negotiated: std::sync::Mutex<Option<&'static str>>,
    /// Who is on the other end (`clientInfo` of `initialize`), sent with every control call so
    /// atlas dev can apply the `agents:` policy and audit it. Anonymous until the handshake.
    caller: std::sync::Mutex<Caller>,
}

impl Server {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            negotiated: std::sync::Mutex::new(None),
            caller: std::sync::Mutex::new(Caller::agent(None, None)),
        }
    }

    fn caller(&self) -> Caller {
        self.caller
            .lock()
            .map_or_else(|_| Caller::agent(None, None), |g| g.clone())
    }

    /// Remember `clientInfo.name`/`.version` from `initialize` (a client that skips the
    /// handshake stays an anonymous agent: it is never treated as the developer).
    fn set_client(&self, params: &Value) {
        let text = |k: &str| {
            params["clientInfo"][k]
                .as_str()
                .map(|s| s.chars().take(100).collect::<String>())
                .filter(|s| !s.trim().is_empty())
        };
        if let Ok(mut g) = self.caller.lock() {
            *g = Caller::agent(text("name"), text("version"));
        }
    }

    fn negotiated(&self) -> Option<&'static str> {
        self.negotiated.lock().ok().and_then(|g| *g)
    }

    /// Handle one raw line. `None` = nothing to send (notification or all-notification batch).
    pub async fn handle_line(&self, line: &str) -> Option<Value> {
        match serde_json::from_str(line) {
            Ok(msg) => self.handle_message(msg).await,
            Err(e) => Some(error(Value::Null, PARSE_ERROR, format!("parse error: {e}"))),
        }
    }

    /// Handle one already-parsed JSON value (single message or batch).
    pub async fn handle_message(&self, msg: Value) -> Option<Value> {
        match msg {
            Value::Array(items) => {
                if self.negotiated() != Some(BATCH_VERSION) {
                    return Some(error(
                        Value::Null,
                        INVALID_REQUEST,
                        format!(
                            "JSON-RPC batching is only allowed with protocol version {BATCH_VERSION}"
                        ),
                    ));
                }
                if items.is_empty() {
                    return Some(error(Value::Null, INVALID_REQUEST, "empty batch".into()));
                }
                let replies =
                    futures_util::future::join_all(items.into_iter().map(|m| self.handle(m))).await;
                let replies: Vec<Value> = replies.into_iter().flatten().collect();
                (!replies.is_empty()).then_some(Value::Array(replies))
            }
            other => self.handle(other).await,
        }
    }

    /// Handle one JSON-RPC message object.
    pub async fn handle(&self, msg: Value) -> Option<Value> {
        let Some(obj) = msg.as_object() else {
            return Some(error(
                Value::Null,
                INVALID_REQUEST,
                "request must be a JSON object".into(),
            ));
        };
        // A valid id is a string or number; anything else can't be echoed safely.
        let id = match obj.get("id") {
            None => None,
            Some(v @ (Value::String(_) | Value::Number(_))) => Some(v.clone()),
            Some(_) => {
                return Some(error(
                    Value::Null,
                    INVALID_REQUEST,
                    "id must be a string or number".into(),
                ));
            }
        };
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            // No method: either a client response (ignored) or junk (flagged when it has an id).
            let is_response = obj.contains_key("result") || obj.contains_key("error");
            return match id {
                Some(id) if !is_response => {
                    Some(error(id, INVALID_REQUEST, "missing method".into()))
                }
                None if !is_response => {
                    Some(error(Value::Null, INVALID_REQUEST, "missing method".into()))
                }
                _ => None,
            };
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error(
                id.unwrap_or(Value::Null),
                INVALID_REQUEST,
                "jsonrpc must be \"2.0\"".into(),
            ));
        }
        // No id → notification: never answered, even when the method is unknown.
        let id = id?;
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        Some(match method {
            "initialize" => {
                self.set_client(&params);
                let result = initialize_result(&params);
                if let Some(v) = SUPPORTED_VERSIONS
                    .iter()
                    .find(|s| result["protocolVersion"] == **s)
                    && let Ok(mut g) = self.negotiated.lock()
                {
                    *g = Some(v);
                }
                ok(id, result)
            }
            // ping works in any lifecycle phase; so do tools/* (clients that skip
            // the handshake still get served — the tools are read-mostly and local).
            "ping" => ok(id, json!({})),
            "tools/list" => ok(id, json!({ "tools": tools::catalogue() })),
            "tools/call" => self.tools_call(id, &params).await,
            "resources/list" => ok(id, json!({ "resources": resources::list() })),
            "resources/templates/list" => {
                ok(id, json!({ "resourceTemplates": resources::templates() }))
            }
            "resources/read" => match params.get("uri").and_then(Value::as_str) {
                None => error(
                    id,
                    INVALID_PARAMS,
                    "resources/read requires params.uri".into(),
                ),
                Some(uri) => match resources::read(&self.root, uri) {
                    Ok(r) => ok(id, r),
                    Err(e) => error(id, INVALID_PARAMS, e),
                },
            },
            "prompts/list" => ok(id, json!({ "prompts": prompts::list() })),
            "prompts/get" => {
                let empty = serde_json::Map::new();
                let args = params
                    .get("arguments")
                    .and_then(Value::as_object)
                    .unwrap_or(&empty);
                match params.get("name").and_then(Value::as_str) {
                    None => error(
                        id,
                        INVALID_PARAMS,
                        "prompts/get requires params.name".into(),
                    ),
                    Some(name) => match prompts::get(name, args) {
                        Ok(r) => ok(id, r),
                        Err(e) => error(id, INVALID_PARAMS, e),
                    },
                }
            }
            other => error(id, METHOD_NOT_FOUND, format!("method not found: {other}")),
        })
    }

    async fn tools_call(&self, id: Value, params: &Value) -> Value {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return error(id, INVALID_PARAMS, "tools/call requires params.name".into());
        };
        let args = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(a) if a.is_object() => a.clone(),
            Some(_) => {
                return error(id, INVALID_PARAMS, "arguments must be an object".into());
            }
        };
        // Unknown tool is a protocol error; everything else is a tool-level result.
        if !tools::is_tool(name) {
            return error(id, INVALID_PARAMS, format!("unknown tool: {name}"));
        }
        let caller = self.caller();
        let (text, is_error) = match tools::call_with(&self.root, name, &args, &caller).await {
            Ok(t) => (t, false),
            Err(e) => (e, true),
        };
        ok(
            id,
            json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
        )
    }
}

fn initialize_result(params: &Value) -> Value {
    let version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|v| SUPPORTED_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSION);
    json!({
        "protocolVersion": version,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false },
            "prompts": { "listChanged": false },
        },
        "serverInfo": { "name": "atlas", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

fn ok(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: Value, code: i64, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

async fn write_msg<W: AsyncWrite + Unpin>(out: &mut W, v: &Value) -> std::io::Result<()> {
    let mut s = v.to_string();
    s.push('\n');
    out.write_all(s.as_bytes()).await?;
    out.flush().await
}

/// The "busy" answer for a request refused at the in-flight cap: an error with the request's id, an
/// array of them (one per request id) for a batch, nothing for a notification.
fn busy_reply(msg: &Value) -> Option<Value> {
    let busy = |id: Value| {
        error(
            id,
            SERVER_BUSY,
            format!("busy: {MAX_IN_FLIGHT} requests already running"),
        )
    };
    match msg {
        Value::Array(items) => {
            let errs: Vec<Value> = items
                .iter()
                .filter_map(|m| match m.get("id") {
                    Some(id) => Some(busy(id.clone())),
                    None => (!m.is_object()).then(|| busy(Value::Null)),
                })
                .collect();
            (!errs.is_empty()).then_some(Value::Array(errs))
        }
        _ => msg.get("id").map(|id| busy(id.clone())),
    }
}

/// Serve MCP on stdin/stdout until stdin closes. Requests run concurrently so a
/// long `atlas_wait_ready` never blocks `ping` or other calls.
pub async fn serve(root: &Path) -> anyhow::Result<()> {
    let binary = replaced::Binary::current();
    if serve_watching(root, tokio::io::stdin(), tokio::io::stdout(), binary).await? {
        // Every response is written. Returning would wait on tokio's blocking stdin read, which
        // only ends when the client closes its end.
        std::process::exit(0);
    }
    Ok(())
}

pub async fn serve_io<R, W>(root: &Path, input: R, output: W) -> anyhow::Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    serve_watching(root, input, output, None).await.map(drop)
}

/// [`serve_io`] that also watches its own `binary`; `true` when it stopped because that binary was
/// replaced and the client will start the new one.
async fn serve_watching<R, W>(
    root: &Path,
    input: R,
    output: W,
    binary: Option<replaced::Binary>,
) -> anyhow::Result<bool>
where
    R: tokio::io::AsyncRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let server = std::sync::Arc::new(Server::new(root));
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(WRITE_QUEUE);
    let writer = tokio::spawn(async move {
        let mut output = output;
        while let Some(v) = rx.recv().await {
            if write_msg(&mut output, &v).await.is_err() {
                break;
            }
        }
    });

    let mut input = BufReader::new(input);
    let mut inflight = tokio::task::JoinSet::new();
    let mut buf = Vec::new();
    let mut result = Ok(());
    let mut restart = false;
    let binary = binary.map(std::sync::Arc::new);
    let mut check = tokio::time::interval(replaced::CHECK_EVERY);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        buf.clear();
        // Byte-oriented, bounded read: invalid UTF-8 becomes a parse error, not a
        // dead server; a line past the limit ends the session instead of eating RAM.
        // The read stays pinned across checks, so a half-read line is never dropped.
        let line = {
            let read = crate::control::read_bounded_line(&mut input, &mut buf);
            tokio::pin!(read);
            loop {
                tokio::select! {
                    line = &mut read => break Some(line),
                    _ = check.tick(), if binary.is_some() => {
                        while inflight.try_join_next().is_some() {}
                        if inflight.is_empty()
                            && replaced::respawns(server.caller().client_label().as_deref())
                            && binary.as_ref().is_some_and(|b| b.replaced())
                        {
                            break None;
                        }
                    }
                }
            }
        };
        let Some(line) = line else {
            restart = true;
            break;
        };
        match line {
            Ok(Some(())) => {}
            Ok(None) => break,
            Err(e) => {
                // i18n-ignore: the MCP server's error is read by an agent, never translated
                result = Err(anyhow::anyhow!(
                    "stdin line exceeds {} bytes or failed to read: {e}",
                    crate::control::MAX_LINE_BYTES
                ));
                break;
            }
        }
        let line = String::from_utf8_lossy(&buf);
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                let _ = tx
                    .send(error(Value::Null, PARSE_ERROR, format!("parse error: {e}")))
                    .await;
                continue;
            }
        };
        // `initialize` fixes the protocol version that later lines (batching) depend on,
        // so it is handled in arrival order; everything else runs concurrently.
        if msg.get("method").and_then(Value::as_str) == Some("initialize") {
            if let Some(resp) = server.handle_message(msg).await {
                let _ = tx.send(resp).await;
            }
            continue;
        }
        while inflight.try_join_next().is_some() {}
        if inflight.len() >= MAX_IN_FLIGHT {
            if let Some(busy) = busy_reply(&msg) {
                let _ = tx.send(busy).await;
            }
            continue;
        }
        let server = server.clone();
        let tx = tx.clone();
        let binary = binary.clone();
        inflight.spawn(async move {
            let tool_call = msg.get("method").and_then(Value::as_str) == Some("tools/call");
            if let Some(mut resp) = server.handle_message(msg).await {
                if tool_call
                    && !replaced::respawns(server.caller().client_label().as_deref())
                    && binary.is_some_and(|b| b.replaced())
                {
                    replaced::add_notice(&mut resp);
                }
                let _ = tx.send(resp).await;
            }
        });
    }
    // stdin closed: let in-flight calls answer before exiting.
    while inflight.join_next().await.is_some() {}
    drop(tx);
    let _ = writer.await;
    result.map(|()| restart)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncBufReadExt;

    async fn rpc(server: &Server, v: Value) -> Option<Value> {
        server.handle_line(&v.to_string()).await
    }

    fn server() -> (tempfile::TempDir, Server) {
        let d = tempfile::TempDir::new().unwrap();
        let s = Server::new(d.path());
        (d, s)
    }

    #[tokio::test]
    async fn initialize_negotiates_version_and_declares_tools() {
        let (_d, s) = server();
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}))
            .await
            .unwrap();
        assert_eq!(r["id"], 1);
        assert_eq!(r["result"]["protocolVersion"], "2024-11-05");
        assert!(r["result"]["capabilities"]["tools"].is_object());
        assert_eq!(r["result"]["serverInfo"]["name"], "atlas");

        // Unknown future version → we answer with our latest.
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2099-01-01"}}))
            .await
            .unwrap();
        assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSION);
        let caps = &r["result"]["capabilities"];
        assert!(caps["resources"].is_object() && caps["prompts"].is_object());
    }

    #[test]
    fn caller_is_the_initialize_client_info_and_never_the_developer_before_it() {
        let (_d, s) = server();
        // A client that skips the handshake is still an agent (policy applies), just anonymous.
        assert_eq!(s.caller().kind(), "agent");
        assert_eq!(s.caller().client_label(), None);
        s.set_client(&json!({"clientInfo": {"name": "omp", "version": "14.1"}}));
        assert_eq!(s.caller().client_label().as_deref(), Some("omp/14.1"));
        // Hostile or odd values: blank is dropped, length is capped, wrong types are ignored.
        s.set_client(&json!({"clientInfo": {"name": "  ", "version": 7}}));
        assert_eq!(s.caller().client_label(), None);
        s.set_client(&json!({"clientInfo": {"name": "x".repeat(10_000)}}));
        assert_eq!(s.caller().client_label().unwrap().chars().count(), 100);
    }

    // The MCP server end to end against a real control socket whose policy denies agents:
    // `tools/call` must come back as a tool error and must not reach the run loop.
    #[tokio::test]
    async fn control_tool_through_the_mcp_server_is_denied_by_the_socket_policy() {
        let d = tempfile::TempDir::new().unwrap();
        let cfg: atlas_config::ProjectConfig = serde_norway::from_str(
            "name: p\nservices:\n  api: { command: x }\nagents: { control: deny }\n",
        )
        .unwrap();
        let (_server, mut rx) = crate::control::ControlServer::bind(
            d.path(),
            crate::control::Guard::new(&cfg, d.path()),
        )
        .unwrap();
        let s = Server::new(d.path());
        rpc(&s, json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","clientInfo":{"name":"omp","version":"14.1"}}})).await;
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"atlas_restart_service","arguments":{"service":"api"}}}))
            .await
            .unwrap();
        assert_eq!(r["result"]["isError"], true, "{r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("atlas.yaml denies agents restart_service on api"),
            "{text}"
        );
        assert!(
            rx.try_recv().is_err(),
            "a denied call must not reach the run loop"
        );
        let log = crate::control::audit::read_recent(&d.path().join(".logs"), 10, false);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].client.as_deref(), Some("omp/14.1"));
    }

    #[tokio::test]
    async fn resources_list_and_read_status_and_logs() {
        let (d, s) = server();
        std::fs::create_dir_all(d.path().join(".logs")).unwrap();
        std::fs::write(
            d.path().join(".logs/api.log"),
            "10:00:00 [stdout] one\n10:00:01 [stdout] two\n10:00:02 [stderr] three\n",
        )
        .unwrap();
        let r = rpc(
            &s,
            json!({"jsonrpc":"2.0","id":1,"method":"resources/list"}),
        )
        .await
        .unwrap();
        assert_eq!(r["result"]["resources"].as_array().unwrap().len(), 2);
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"atlas://logs/api"}}))
            .await
            .unwrap();
        let text = r["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(text.contains("one") && text.contains("two") && text.contains("three"));
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"atlas://status"}}))
            .await
            .unwrap();
        assert!(
            r["result"]["contents"][0]["text"]
                .as_str()
                .unwrap()
                .contains("\"running\": false")
        );
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri":"atlas://nope"}}))
            .await
            .unwrap();
        assert_eq!(r["error"]["code"], INVALID_PARAMS);
    }

    #[tokio::test]
    async fn prompts_list_and_get_diagnose_substitutes_service() {
        let (_d, s) = server();
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":1,"method":"prompts/list"}))
            .await
            .unwrap();
        assert_eq!(r["result"]["prompts"].as_array().unwrap().len(), 3);
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":2,"method":"prompts/get","params":{"name":"diagnose","arguments":{"service":"api"}}}))
            .await
            .unwrap();
        let text = r["result"]["messages"][0]["content"]["text"]
            .as_str()
            .unwrap();
        assert!(text.contains("atlas_restart_service(\"api\")"));
        let r = rpc(
            &s,
            json!({"jsonrpc":"2.0","id":3,"method":"prompts/get","params":{"name":"diagnose"}}),
        )
        .await
        .unwrap();
        assert_eq!(r["error"]["code"], INVALID_PARAMS);
    }

    #[tokio::test]
    async fn notifications_get_no_reply() {
        let (_d, s) = server();
        assert!(
            rpc(
                &s,
                json!({"jsonrpc":"2.0","method":"notifications/initialized"})
            )
            .await
            .is_none()
        );
    }

    #[tokio::test]
    async fn ping_and_tools_list() {
        let (_d, s) = server();
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":"a","method":"ping"}))
            .await
            .unwrap();
        assert_eq!(r["id"], "a");
        assert_eq!(r["result"], json!({}));
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}))
            .await
            .unwrap();
        assert_eq!(
            r["result"]["tools"].as_array().unwrap().len(),
            tools::tool_count()
        );
    }

    #[tokio::test]
    async fn unknown_method_and_bad_json_are_jsonrpc_errors() {
        let (_d, s) = server();
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":4,"method":"nope"}))
            .await
            .unwrap();
        assert_eq!(r["error"]["code"], METHOD_NOT_FOUND);
        let r = s.handle_line("{not json").await.unwrap();
        assert_eq!(r["error"]["code"], PARSE_ERROR);
        assert_eq!(r["id"], Value::Null);
    }

    #[tokio::test]
    async fn tools_call_dispatches_and_wraps_tool_errors_as_is_error() {
        let (_d, s) = server();
        let r = rpc(
            &s,
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"atlas_status"}}),
        )
        .await
        .unwrap();
        assert_eq!(r["result"]["isError"], false);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("\"running\": false"));

        // Control tool without a running atlas: tool-level error, not protocol error.
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"atlas_restart_service","arguments":{"service":"api"}}}))
            .await
            .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert_eq!(
            r["result"]["content"][0]["text"],
            "atlas dev is not running; start it with atlas_up"
        );
    }

    #[tokio::test]
    async fn tools_call_rejects_unknown_tool_and_bad_params() {
        let (_d, s) = server();
        let r = rpc(
            &s,
            json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"rm"}}),
        )
        .await
        .unwrap();
        assert_eq!(r["error"]["code"], INVALID_PARAMS);
        let r = rpc(
            &s,
            json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{}}),
        )
        .await
        .unwrap();
        assert_eq!(r["error"]["code"], INVALID_PARAMS);
        let r = rpc(&s, json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"atlas_logs","arguments":[1]}}))
            .await
            .unwrap();
        assert_eq!(r["error"]["code"], INVALID_PARAMS);
    }

    #[tokio::test]
    async fn serve_io_round_trips_lines_and_exits_on_eof() {
        let d = tempfile::TempDir::new().unwrap();
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
        let (client, server_out) = tokio::io::duplex(4096);
        serve_io(d.path(), &input[..], server_out).await.unwrap();
        let mut lines = BufReader::new(client).lines();
        let first = lines.next_line().await.unwrap().unwrap();
        assert_eq!(serde_json::from_str::<Value>(&first).unwrap()["id"], 1);
        assert!(lines.next_line().await.unwrap().is_none());
    }

    #[tokio::test]
    async fn serve_io_rejects_oversized_line() {
        let d = tempfile::TempDir::new().unwrap();
        let input = vec![b'a'; crate::control::MAX_LINE_BYTES * 2];
        let (_client, server_out) = tokio::io::duplex(4096);
        let r = serve_io(d.path(), &input[..], server_out).await;
        assert!(r.is_err());
    }

    /// `serve_io` over a control socket whose run loop never answers, with `MAX_IN_FLIGHT` calls
    /// already stuck in flight: what the next request meets. Returns the held resources, the
    /// client's stdin and a reader of its stdout.
    async fn saturated() -> (
        tempfile::TempDir,
        (
            crate::control::ControlServer,
            tokio::sync::mpsc::Receiver<crate::control::ControlRequest>,
        ),
        tokio::task::JoinHandle<anyhow::Result<()>>,
        tokio::io::DuplexStream,
        tokio::io::Lines<BufReader<tokio::io::DuplexStream>>,
    ) {
        let d = tempfile::TempDir::new().unwrap();
        let cfg: atlas_config::ProjectConfig =
            serde_norway::from_str("name: p\nservices:\n  api: { command: x }\n").unwrap();
        let held = crate::control::ControlServer::bind(
            d.path(),
            crate::control::Guard::new(&cfg, d.path()),
        )
        .unwrap();
        // The receiver is never read: every control call stays in flight.
        let (mut stdin, input) = tokio::io::duplex(1 << 20);
        let (output, stdout) = tokio::io::duplex(1 << 20);
        let root = d.path().to_path_buf();
        let serving = tokio::spawn(async move { serve_io(&root, input, output).await });
        for id in 1..=MAX_IN_FLIGHT {
            stdin
                .write_all(format!("{}\n", stuck_call(id)).as_bytes())
                .await
                .unwrap();
        }
        (d, held, serving, stdin, BufReader::new(stdout).lines())
    }

    fn stuck_call(id: usize) -> Value {
        json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"atlas_restart_service","arguments":{"service":"api"}}})
    }

    async fn next_reply(lines: &mut tokio::io::Lines<BufReader<tokio::io::DuplexStream>>) -> Value {
        let line = tokio::time::timeout(atlas_core::scaling::HANG, lines.next_line())
            .await
            .expect("no busy answer: requests past the cap were not refused")
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }

    // Regression #304: in-flight requests were uncapped, so a stuck control socket let a chatty
    // client pile up tasks without limit. Past the cap a request is answered "busy" at once.
    #[tokio::test]
    async fn requests_past_the_in_flight_cap_are_answered_busy() {
        let (_d, _server, serving, mut stdin, mut lines) = saturated().await;
        for id in MAX_IN_FLIGHT + 1..=MAX_IN_FLIGHT + 3 {
            stdin
                .write_all(format!("{}\n", stuck_call(id)).as_bytes())
                .await
                .unwrap();
        }
        for id in MAX_IN_FLIGHT + 1..=MAX_IN_FLIGHT + 3 {
            let v = next_reply(&mut lines).await;
            assert_eq!(v["error"]["code"], SERVER_BUSY, "{v}");
            assert_eq!(v["id"], id);
        }
        serving.abort();
    }

    // A batch refused at the cap is answered like a batch: an array with one busy error per request
    // id and none for its notification (JSON-RPC 2.0 §6), not one object a client cannot match.
    #[tokio::test]
    async fn a_batch_past_the_in_flight_cap_gets_one_busy_error_per_request() {
        let (_d, _server, serving, mut stdin, mut lines) = saturated().await;
        let batch = json!([
            stuck_call(100),
            {"jsonrpc":"2.0","method":"notifications/initialized"},
            stuck_call(101),
        ]);
        stdin
            .write_all(format!("{batch}\n").as_bytes())
            .await
            .unwrap();
        let v = next_reply(&mut lines).await;
        let replies = v
            .as_array()
            .unwrap_or_else(|| panic!("a batch got a single reply: {v}"));
        let ids: Vec<_> = replies.iter().map(|r| r["id"].clone()).collect();
        assert_eq!(ids, [json!(100), json!(101)]);
        assert!(
            replies.iter().all(|r| r["error"]["code"] == SERVER_BUSY),
            "{v}"
        );
        serving.abort();
    }
}
