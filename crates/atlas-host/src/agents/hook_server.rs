//! Loopback HTTP endpoint for agent lifecycle events.
//!
//! `POST /hook/<agent>`, header `X-Atlas-Hook-Token`, body ≤ 1 MiB, reply `204`.
//! The port and token (new per daemon run) go to `<dir>/desktop/hook-endpoint.env`
//! (0600; `~/.atlas/desktop/…` by default), which the omp extension and
//! `atlas hook` re-read on every event, so they survive daemon restarts.
//!
//! `POST /github/webhook` is the one route with no hook token: GitHub's deliveries to the crew server's App, which
//! the operator's reverse proxy or tunnel forwards here (Atlas never exposes this server itself). It is authorised
//! by `X-Hub-Signature-256` over the raw body alone (`crew::triggers::github_hook`), never by the token and never
//! through the token-in-path webhook route.
//!
//! `POST /hook/<agent>/decision` (a permission prompt) replies `{"decision": "allow"|"deny"|null}`
//! once a mobile client answers, or `null` at once when none is connected.

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use super::AgentHub;
use super::hook_auth::{Caller, Verdict, authorize, scrub, via_gateway_ok};
use crate::paths;

const MAX_BODY: usize = 1024 * 1024;
/// A GitHub delivery is read whole before its signature can be checked, so the bound is lower than GitHub's own 25 MB
/// (an issue or comment body is at most 65 536 characters; a payload is some hundreds of KiB at the most).
const GITHUB_MAX_BODY: usize = 2 * 1024 * 1024;
/// How long the body of an unauthenticated delivery may take to arrive.
const GITHUB_BODY_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a permission prompt waits for a phone. Below the 60 s timeout the hook is
/// registered with (`atlas setup`); `atlas hook` waits this plus a margin.
pub const DECISION_WAIT: std::time::Duration = std::time::Duration::from_secs(55);
/// How long a crewmate-pane permission prompt waits (30 min). Read from ATLAS_HOOK_DECISION_SECS in the pty env.
pub const CREWMATE_DECISION_WAIT: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Bind the hook server. When crewmates run as their own users, the firewall names the port they may
/// reach on loopback (`fixed`, `spawn::provision::HOOK_PORT`), so it listens there; if that port is
/// taken it falls back to a random one for now, and [`move_to`] takes the fixed one as soon as it is free (the old hostd of a live
/// upgrade holds it until it exits). Otherwise a random port, as always.
async fn bind_loopback(fixed: Option<u16>) -> std::io::Result<TcpListener> {
    // 0 is "any free port": the same as not asking for one.
    if let Some(want) = fixed.filter(|p| *p != 0) {
        match loopback(want) {
            Ok(l) => return Ok(l),
            // i18n-ignore: log
            Err(e) => eprintln!(
                "atlas hostd: hook port {want} unavailable ({e}); serving on a random port and trying again for the fixed one"
            ),
        }
    }
    TcpListener::bind("127.0.0.1:0").await
}

fn loopback(port: u16) -> std::io::Result<TcpListener> {
    // `std` sets nothing that lets a second socket share a taken port (no `SO_REUSEADDR` on Windows, where it would).
    let l = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))?;
    l.set_nonblocking(true)?;
    TcpListener::from_std(l)
}

/// How long [`move_to`] tries for the fixed port: a test shortens it for its own directory.
#[cfg(test)]
pub(crate) static TEST_REBIND_FOR: parking_lot::Mutex<
    Option<(std::path::PathBuf, std::time::Duration)>,
> = parking_lot::Mutex::new(None);

/// The fixed port `want` has been taken since [`start`] bound a random one. Keep trying for it; once it is bound serve on it too, then
/// publish it (the global endpoint file, `info`, the endpoint files of the live tasks and of the isolated crewmates) and let the
/// random listener go. A port that stays taken is logged and audited (`hook_port_unavailable`); hostd stays on its own.
async fn move_to(
    want: u16,
    random: tokio::task::JoinHandle<()>,
    handle: Accept,
    dir: std::path::PathBuf,
    hub: Arc<AgentHub>,
    token: String,
    crew_hub: Option<std::sync::Weak<crate::server::Hub>>,
) {
    #[cfg(test)]
    let within = TEST_REBIND_FOR
        .lock()
        .clone()
        .filter(|(d, _)| *d == dir)
        .map_or(crate::crew::gateway::REBIND_FOR, |(_, t)| t);
    #[cfg(not(test))]
    let within = crate::crew::gateway::REBIND_FOR;
    let from = *hub.port.lock();
    let listener = match crate::crew::gateway::retry_in_use(within, || loopback(want)).await {
        Ok(l) => l,
        Err(e) => {
            // i18n-ignore: log
            eprintln!(
                "atlas hostd: hook port {want} stays unavailable ({e}); isolated crewmates cannot report (hostd serves on {from})"
            );
            if let Some(h) = crew_hub.and_then(|w| w.upgrade()) {
                h.crew.audit.record(
                    None,
                    "hook_port_unavailable",
                    serde_json::json!({
                        "listener": "127.0.0.1", "port": want, "serving_on": from, "error": e.to_string(),
                    }),
                );
            }
            return;
        }
    };
    accept_loop(listener, handle);
    *hub.port.lock() = want;
    if let Some(h) = crew_hub.and_then(|w| w.upgrade()) {
        #[cfg(unix)]
        h.crew.hook_port_moved(want);
        h.crew.audit.record(
            None,
            "hook_port_moved",
            serde_json::json!({"port": want, "from": from}),
        );
    }
    // The global file last: whoever sees the fixed port there finds every other file and the audit already done.
    if let Err(e) = write_endpoint(&dir, want, &token) {
        // i18n-ignore: log
        eprintln!("atlas hostd: cannot publish hook port {want}: {e}");
    }
    // An agent that read the file a moment ago still reaches the random port for a while.
    tokio::time::sleep(RANDOM_GRACE).await;
    random.abort();
}

/// How long the random listener goes on serving after the fixed one took over.
const RANDOM_GRACE: std::time::Duration = std::time::Duration::from_secs(10);

fn accept_loop(listener: TcpListener, handle: Accept) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            handle(stream);
        }
    })
}

/// Write the endpoint files of this hostd again: the global one and one for each live task (what its agents read). A successor
/// that took over rewrote them with its own port, and failed before it confirmed.
#[cfg(unix)]
pub(crate) fn republish(dir: &Path, hub: &AgentHub) -> std::io::Result<()> {
    let (port, token) = (*hub.port.lock(), hub.token.lock().clone());
    write_endpoint(dir, port, &token)
}

fn write_endpoint(dir: &Path, port: u16, token: &str) -> std::io::Result<()> {
    paths::write_private(
        &paths::hook_endpoint(dir),
        format!("ATLAS_HOOK_PORT={port}\nATLAS_HOOK_TOKEN={token}\n").as_bytes(),
    )
}

/// A delay before the hook server of the daemon in this directory binds, so a test can show that nothing
/// starts an agent before the endpoint it reports to is published. Keyed by directory: daemons of other
/// tests running at the same time are not slowed.
#[cfg(test)]
pub(crate) static TEST_DELAY_START: parking_lot::Mutex<
    Option<(std::path::PathBuf, std::time::Duration)>,
> = parking_lot::Mutex::new(None);

/// Bind the hook server, publish its endpoint file and serve until the process exits.
/// `mobile` says whether a connected phone may answer a permission prompt.
/// `crew_hub` is an optional weak reference to the full `Hub`; when present, crewmate routes
/// (`/crew/…`) are handled without going through the agent hub.
pub(crate) async fn start(
    dir: &Path,
    hub: Arc<AgentHub>,
    mobile: Arc<crate::mobile::Mobile>,
    crew_hub: Option<std::sync::Weak<crate::server::Hub>>,
    fixed_port: Option<u16>,
) -> std::io::Result<()> {
    #[cfg(test)]
    let delay = TEST_DELAY_START
        .lock()
        .clone()
        .filter(|(d, _)| d == dir)
        .map(|(_, t)| t);
    #[cfg(test)]
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    let listener = bind_loopback(fixed_port).await?;
    let port = listener.local_addr()?.port();
    let token = paths::random_hex(24)?;
    *hub.port.lock() = port;
    hub.token.lock().clone_from(&token);
    write_endpoint(dir, port, &token)?;
    let (agents, token2, crew_hub2) = (hub.clone(), token.clone(), crew_hub.clone());
    let handle: Accept = Arc::new(move |stream| {
        let Ok(peer) = stream.peer_addr() else {
            return;
        };
        let (token, hub, mobile, bh) =
            (token.clone(), hub.clone(), mobile.clone(), crew_hub.clone());
        tokio::spawn(async move {
            let _ = serve(stream, peer, &hub, &mobile, &token, bh).await;
        });
    });
    // The listeners on a crewmate's own address (`crew::gateway`) are served by this very server.
    *ACCEPT.lock() = Some(handle.clone());
    let serving = accept_loop(listener, handle.clone());
    if let Some(want) = fixed_port.filter(|p| *p != 0 && *p != port) {
        tokio::spawn(move_to(
            want,
            serving,
            handle,
            dir.to_path_buf(),
            agents,
            token2,
            crew_hub2,
        ));
    }
    Ok(())
}

type Accept = Arc<dyn Fn(TcpStream) + Send + Sync>;

/// How a connection is served: set by [`start`], used by the listeners on the crewmates' gateway addresses.
static ACCEPT: parking_lot::Mutex<Option<Accept>> = parking_lot::Mutex::new(None);

/// Serve a connection that came in on another listener (a crewmate's gateway address) as the hook server does its own.
/// Dropped when the hook server has not started: a crewmate cannot report to a hostd that is not listening yet.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn accept_extra(stream: TcpStream) {
    let handle = ACCEPT.lock().clone();
    if let Some(h) = handle {
        h(stream);
    }
}

async fn serve(
    stream: TcpStream,
    peer: std::net::SocketAddr,
    hub: &AgentHub,
    mobile: &crate::mobile::Mobile,
    token: &str,
    crew_hub: Option<std::sync::Weak<crate::server::Hub>>,
) -> std::io::Result<()> {
    // Not loopback: the connection came in on a crewmate's gateway address.
    let via = match stream.local_addr()?.ip() {
        std::net::IpAddr::V4(a) if !a.is_loopback() => Some(a),
        std::net::IpAddr::V6(_) => Some(std::net::Ipv4Addr::UNSPECIFIED),
        _ => None,
    };
    let local = stream.local_addr()?;
    let (r, mut w) = stream.into_split();
    let mut r = BufReader::new(r);
    let mut line = String::new();
    r.read_line(&mut line).await?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    // A query string names nothing here (the pane is in the body): the route is the path.
    let path = parts
        .next()
        .unwrap_or("")
        .split('?')
        .next()
        .unwrap_or("")
        .to_string();
    let (mut len, mut tok) = (0usize, String::new());
    let (mut signature, mut delivery, mut event) = (None, None, None);
    // A webhook trigger's own delivery id: `X-Atlas-Delivery`, else `Idempotency-Key`.
    let (mut atlas_delivery, mut idempotency_key) = (None, None);
    loop {
        line.clear();
        if r.read_line(&mut line).await? == 0 || line.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => len = v.trim().parse().unwrap_or(0),
                "x-atlas-hook-token" => tok = v.trim().to_string(),
                "x-hub-signature-256" => signature = Some(v.trim().to_string()),
                "x-github-delivery" => delivery = Some(v.trim().to_string()),
                "x-github-event" => event = Some(v.trim().to_string()),
                "x-atlas-delivery" => atlas_delivery = Some(v.trim().to_string()),
                "idempotency-key" => idempotency_key = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }
    if path == crate::crew::store::GITHUB_WEBHOOK_PATH {
        let (status, body) = github_webhook(
            &method,
            len,
            &mut r,
            [signature, delivery, event],
            crew_hub.as_ref(),
        )
        .await?;
        return respond(&mut w, status, &body).await;
    }
    let caller = caller_of(&tok, token, crew_hub.as_ref());
    let (status, body) = if method.as_str() != "POST" {
        ("405 Method Not Allowed", String::new())
    } else if caller.is_none() {
        ("401 Unauthorized", String::new())
    } else if len > MAX_BODY {
        ("413 Payload Too Large", String::new())
    } else {
        let mut body_bytes = vec![0u8; len];
        r.read_exact(&mut body_bytes).await?;
        // A crewmate's own token opens its own routes only. Webhook payloads are not JSON, so a body that
        // does not parse is `Null` here (and every rule that needs a field then refuses it).
        let parsed = serde_json::from_slice::<Value>(&body_bytes).unwrap_or(Value::Null);
        let verdict = caller.as_ref().map_or(Verdict::Forbidden, |c| {
            if via_gateway_ok(via, c, gateway_of(c, crew_hub.as_ref())) {
                authorize(c, &path, &parsed)
            } else {
                Verdict::Forbidden
            }
        });
        let bound = if verdict == Verdict::Forbidden {
            None
        } else {
            bind_request(
                caller.as_ref(),
                crew_hub.as_ref(),
                &path,
                &parsed,
                peer,
                local,
            )
            .await
        };
        if bound.is_none() {
            ("403 Forbidden", String::new())
        } else if path.starts_with("/crew/")
            || path.starts_with(crate::crew::triggers::webhook::LEGACY_PREFIX)
        {
            if let Some(bh) = crew_hub.as_ref().and_then(|w| w.upgrade()) {
                let webhook_delivery = atlas_delivery.or(idempotency_key);
                route_crew(
                    &bh,
                    &path,
                    webhook_delivery.as_deref(),
                    &body_bytes,
                    &parsed,
                    bound == Some(true),
                )
                .await
            } else {
                ("503 Service Unavailable", String::new())
            }
        } else {
            match serde_json::from_slice::<Value>(&body_bytes) {
                Err(_) => ("400 Bad Request", String::new()),
                Ok(mut v) => {
                    if let Some(c) = &caller {
                        scrub(c, &mut v);
                    }
                    match crew_decision(crew_hub.as_ref(), &path, &v, mobile.can_approve()).await {
                        Some(reply) => reply,
                        None => {
                            // A crewmate's tool call goes into its journal before the hook is answered, so the
                            // call is on disk before the agent runs it (`crew::journal`).
                            if let Some(h) = crew_hub.as_ref().and_then(|w| w.upgrade()) {
                                crate::crew::journal::feed::hook(&h, &path, &v);
                            }
                            route(hub, mobile.can_approve(), &path, &v).await
                        }
                    }
                }
            }
        }
    };
    respond(&mut w, status, &body).await
}

async fn respond(
    w: &mut tokio::net::tcp::OwnedWriteHalf,
    status: &str,
    body: &str,
) -> std::io::Result<()> {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    w.write_all(resp.as_bytes()).await
}

/// `POST /github/webhook`: read the raw body (bounded, with a deadline: nobody has been authenticated yet) and hand
/// it to `crew::triggers::github_hook::receive`, which checks the signature before anything else.
/// `headers` are `[X-Hub-Signature-256, X-GitHub-Delivery, X-GitHub-Event]`.
async fn github_webhook(
    method: &str,
    len: usize,
    r: &mut BufReader<tokio::net::tcp::OwnedReadHalf>,
    headers: [Option<String>; 3],
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
) -> std::io::Result<(&'static str, String)> {
    if method != "POST" {
        return Ok(("405 Method Not Allowed", String::new()));
    }
    let Some(hub) = crew_hub.and_then(|w| w.upgrade()) else {
        return Ok(("503 Service Unavailable", String::new()));
    };
    if len > GITHUB_MAX_BODY {
        return Ok(("413 Payload Too Large", String::new()));
    }
    let mut raw = vec![0u8; len];
    match tokio::time::timeout(GITHUB_BODY_WAIT, r.read_exact(&mut raw)).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return Err(e),
        Err(_) => return Ok(("408 Request Timeout", String::new())),
    }
    let [signature, delivery, event] = &headers;
    Ok(crate::crew::triggers::github_hook::receive(
        &hub,
        crate::crew::triggers::github_hook::Headers {
            signature: signature.as_deref(),
            delivery: delivery.as_deref(),
            event: event.as_deref(),
        },
        &raw,
    )
    .await)
}

/// The gateway address of the crewmate a token belongs to, when it runs in a namespace.
fn gateway_of(
    caller: &Caller,
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
) -> Option<std::net::Ipv4Addr> {
    let Caller::Crewmate(id) = caller else {
        return None;
    };
    let hub = crew_hub?.upgrade()?;
    let iso = hub.crew.store.isolated(id)?;
    hub.crew.gateways.addr(&iso.user)
}

/// How a request of an isolated crewmate's token stands with the binding (#951, see `crew::hook_binding`): `None` when it
/// is refused because the process that made it is not the live task its pane key names (audited with its reason),
/// else `Some(bound)`, `bound` being whether the kernel said which task made it. The global token is never bound (hostd's
/// own agents, the desktop's, a terminal's `atlas hook`).
async fn bind_request(
    caller: Option<&Caller>,
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
    path: &str,
    body: &Value,
    peer: std::net::SocketAddr,
    local: std::net::SocketAddr,
) -> Option<bool> {
    let Some(Caller::Crewmate(id)) = caller else {
        return Some(false);
    };
    let Some(hub) = crew_hub.and_then(|w| w.upgrade()) else {
        return Some(false);
    };
    // A crewmate's agent always sends one JSON object. Anything else (bytes that are not UTF-8, truncated JSON, `null`, a
    // list) has no claim to compare, so it is refused here, before anything reads it another way (#951, F1).
    if !body.is_object() {
        hub.crew.audit.record(
            Some(id),
            "hook_refused",
            serde_json::json!({
                "code": crate::crew::hook_binding::CODE_REFUSED,
                "reason": "unparsable_body",
                "route": path,
                "claimed": Value::Null,
            }),
        );
        return None;
    }
    let claim = super::hook_auth::claim_of(id, body);
    match hub
        .crew
        .hook_binding
        .check(&hub, id, claim, peer, local)
        .await
    {
        crate::crew::hook_binding::Verdict::Serve { bound } => Some(bound),
        crate::crew::hook_binding::Verdict::Refuse(why) => {
            hub.crew.audit.record(
                Some(id),
                "hook_refused",
                serde_json::json!({
                    "code": crate::crew::hook_binding::CODE_REFUSED,
                    "reason": why,
                    "route": path,
                    "claimed": match claim {
                        super::hook_auth::Claim::Task(t) => Value::String(t.to_string()),
                        _ => Value::Null,
                    },
                }),
            );
            None
        }
    }
}

/// Who a presented token is: the global one, a crewmate's own, or nobody (`None`: 401). Compared without
/// stopping at the first different byte.
fn caller_of(
    presented: &str,
    global: &str,
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
) -> Option<Caller> {
    use crate::crew::store::constant_time_eq;
    if constant_time_eq(presented.as_bytes(), global.as_bytes()) {
        return Some(Caller::Global);
    }
    let hub = crew_hub?.upgrade()?;
    // A task's own token (a crewmate that is not its own Linux user): good while the task is live. `finish_task` revokes
    // it; the store's word is checked too, as a cancel stores the end before the agent is gone (#1091).
    if let Some((crewmate, task)) = hub.crew.task_hooks.resolve(presented) {
        return hub
            .crew
            .store
            .task(&crewmate, &task)
            .is_some_and(|t| is_live(t.state))
            .then_some(Caller::Task { crewmate, task });
    }
    hub.crew
        .store
        .crewmate_of_hook_token(presented)
        .map(Caller::Crewmate)
}

/// A crewmate pane's permission prompt (`POST /hook/<agent>/decision`): decided by hostd, not held for any
/// phone that happens to be there: the rails, the crewmate's mode and the task's grants first, a person after
/// (`crew::approval`). `None` for every other request, which `route` answers.
async fn crew_decision(
    crew_hub: Option<&std::sync::Weak<crate::server::Hub>>,
    path: &str,
    v: &Value,
    can_approve: bool,
) -> Option<(&'static str, String)> {
    let agent = path.strip_prefix("/hook/")?.strip_suffix("/decision")?;
    if agent.is_empty() || agent.contains('/') {
        return None;
    }
    let pane = v["pane_key"]
        .as_str()
        .filter(|p| crate::crew::pane::is_crewmate_pane(p))?;
    let hub = crew_hub?.upgrade()?;
    let turn = v["turn"].as_str();
    let reply =
        crate::crew::approval::decide(&hub, agent, pane, turn, &v["payload"], can_approve).await;
    Some(("200 OK", reply.body()))
}

async fn route(hub: &AgentHub, can_approve: bool, path: &str, v: &Value) -> (&'static str, String) {
    let Some(rest) = path.strip_prefix("/hook/") else {
        return ("404 Not Found", String::new());
    };
    let (agent, decision) = match rest.strip_suffix("/decision") {
        Some(a) => (a, true),
        None => (rest, false),
    };
    if agent.is_empty() || agent.contains('/') {
        return ("404 Not Found", String::new());
    }
    if !decision {
        hub.apply(agent, v);
        return ("204 No Content", String::new());
    }
    // Permission prompt: block until a phone answers (or `DECISION_WAIT`). Hooks without a
    // pane key cannot be routed to a tab, so they get no remote answer.
    let answer = match v["pane_key"].as_str() {
        Some(pane) => {
            let wait = if crate::crew::pane::is_crewmate_pane(pane) {
                CREWMATE_DECISION_WAIT
            } else {
                DECISION_WAIT
            };
            hub.ask(pane, agent, &v["payload"], wait, can_approve).await
        }
        None => None,
    };
    ("200 OK", decision_body(answer))
}

/// Route a crewmate-specific request (path under `/crew/`, or a pre-rename `/bots/` webhook).
///
/// Handles:
/// - `POST /crew/<id>/hook/<token>`  — webhook trigger (`webhook::parse_webhook_path` owns the shape; the optional
///   `X-Atlas-Delivery` / `Idempotency-Key` header makes a retry a no-op)
/// - `POST /crew/<id>/ask`           — ask_user call from an engine; blocks until answered
/// - `POST /crew/<id>/set_profile`   — update crewmate name/role from within a task
/// - `POST /crew/<id>/capture`       — the capture tool: Playwright screenshots, attached to the task
/// - `POST /crew/<id>/locate`        — the locate tool: route, component and selector of a screenshot region
/// - `POST /crew/<id>/ui_gate`       — the ui_gate tool: plan per change, rerun failures, regressions
/// - `POST /crew/<id>/set_ui`        — the agent marks its task as a UI task (needs captures to be done)
/// - `POST /crew/<id>/delegate`      — the delegate tool: hand work to another crewmate (`crew::delegation`)
/// - `POST /crew/<id>/task_status`   — the task_status tool: how a task the crewmate delegated (or its own) stands
/// - `POST /crew/<id>/my_tasks`      — the my_tasks tool: what the crewmate delegated
/// - `POST /crew/<id>/my_limits`     — the my_limits tool: what the task may use (`crew::resources`)
/// - `POST /crew/<id>/knowledge_add|knowledge_search|knowledge_retract` — the organization-memory tools (`crew::knowledge`)
/// - `POST /crew/<id>/dev`           — may the task's agent call a project tool (`atlas_start_service`...)? Answers with the
///   work tree to run it in (`crew::devenv`), or the reason it may not
/// - `POST /crew/<id>/gate`          — the gate tool: start the profile's gate through the heavy queue and answer the result, or the
///   run id of a run that outlives the tool-call wait (`crew::devenv::gate`)
/// - `POST /crew/<id>/gate_status`   — the gate_status tool: how a gate run stands, optionally waiting for it
/// - `POST /crew/<id>/git_credential` — the git credential helper: an installation token for one git operation
/// - `POST /crew/<id>/secret`         — a secret as a lease for one operation (`crew::secrets`)
/// - `POST /crew/<id>/secrets`        — the secrets the task may use, by name (the `secrets` tool): never a value
async fn route_crew(
    hub: &Arc<crate::server::Hub>,
    path: &str,
    webhook_delivery: Option<&str>,
    raw: &[u8],
    v: &Value,
    bound: bool,
) -> (&'static str, String) {
    if let Some((crewmate_id, token)) = crate::crew::triggers::webhook::parse_webhook_path(path) {
        // A webhook's payload is the outsider's text, not JSON of ours: the one place the raw bytes are read as text.
        return crate::crew::triggers::webhook::handle(
            hub,
            &crewmate_id,
            &token,
            webhook_delivery,
            &String::from_utf8_lossy(raw),
        );
    }
    let Some((crewmate_id, subpath)) = path
        .strip_prefix("/crew/")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(id, _)| !id.is_empty())
    else {
        return ("404 Not Found", String::new());
    };
    // `v` is the body parsed once for the whole request (the binding decided on this same value): no handler reads the
    // bytes again, so no byte sequence can make two parsers disagree about the pane key (#951, F1 of the review).
    // The grants of the registry (`crew::capability`): a tool revoked for this crewmate is refused at its route, so an
    // agent that posts the route with its own token meets the same answer as one that calls the tool.
    if let Some(refused) = crate::crew::capability::guard(hub, crewmate_id, subpath, v) {
        return refused;
    }
    match subpath {
        "ask" => handle_ask(hub, crewmate_id, v).await,
        "set_profile" => handle_set_profile(hub, crewmate_id, v),
        "capture" => handle_capture(hub, crewmate_id, v).await,
        "locate" => handle_locate(hub, crewmate_id, v).await,
        "ui_gate" => handle_ui_gate(hub, crewmate_id, v).await,
        "set_ui" => handle_set_ui(hub, crewmate_id, v),
        "delegate" => tool_reply(crate::crew::delegation::delegate(hub, crewmate_id, v)),
        "task_status" => tool_reply(crate::crew::delegation::task_status(hub, crewmate_id, v)),
        "my_tasks" => tool_reply(crate::crew::delegation::my_tasks(hub, crewmate_id, v)),
        "my_limits" => tool_reply(crate::crew::resources::my_limits(hub, crewmate_id, v)),
        "capabilities" => match hub.crew.store.load_crewmate(crewmate_id) {
            Ok(c) => (
                "200 OK",
                crate::crew::capability::agent_view(hub, &c).to_string(),
            ),
            Err(_) => ("404 Not Found", String::new()),
        },
        "knowledge_add" => tool_reply(crate::crew::knowledge::agent::add(
            hub,
            crewmate_id,
            v,
            bound,
        )),
        "knowledge_search" => tool_reply(crate::crew::knowledge::agent::search(
            hub,
            crewmate_id,
            v,
            bound,
        )),
        "knowledge_retract" => tool_reply(crate::crew::knowledge::agent::retract(
            hub,
            crewmate_id,
            v,
            bound,
        )),
        "dev" => handle_dev(hub, crewmate_id, v),
        "gate" => handle_gate(hub, crewmate_id, v, false).await,
        "gate_status" => handle_gate(hub, crewmate_id, v, true).await,
        "git_credential" => crate::crew::github::app::credential_reply(hub, crewmate_id, v).await,
        "secret" => crate::crew::secrets::route::reply(hub, crewmate_id, v).await,
        "secrets" => crate::crew::secrets::route::list(hub, crewmate_id, v),
        "containers_needed" => {
            crate::crew::containers::needed(hub, crewmate_id, v);
            ("200 OK", "{}".to_string())
        }
        "gate_ready" => handle_gate_ready(hub, crewmate_id, v),
        _ => ("404 Not Found", String::new()),
    }
}

/// Handle `POST /crew/<id>/gate_ready`: the engine's hooks (codex) or plugin (opencode) of this turn are running, so
/// the tripwire of `crew::approval` need not end the turn for a call it sees. `204` when the pane is a task of this
/// crewmate, else the `422` of any tool route.
fn handle_gate_ready(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    match task_of_pane(hub, crewmate_id, v, "gate_ready") {
        Ok(_) => {
            // Taken once per turn and only with the turn's nonce (`approval::State::gate_ready`): a refused report is not told apart.
            hub.crew.approvals.gate_ready(
                v["pane_key"].as_str().unwrap_or_default(),
                v["nonce"].as_str().unwrap_or_default(),
            );
            ("204 No Content", String::new())
        }
        Err(e) => e,
    }
}

/// The task a crewmate's tool call belongs to (the pane key names it), or the `422` body that says
/// only a task can call `tool`. The pane key is the crewmate's own word: the task must be one this
/// crewmate has in the store, and a plain name (hostd builds folders from it), never a path.
fn task_of_pane(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    v: &Value,
    tool: &str,
) -> Result<String, (&'static str, String)> {
    task_of_pane_where(hub, crewmate_id, v, tool, is_live)
}

/// [`task_of_pane`] for a task in any state that has `ok`: `gate_status` reports a run the task started after its turn
/// ended (a read of the task's own run, nothing a leftover could rewrite), so it answers for a `done` task too.
fn task_of_pane_where(
    hub: &crate::server::Hub,
    crewmate_id: &str,
    v: &Value,
    tool: &str,
    ok: fn(crate::crew::store::TaskState) -> bool,
) -> Result<String, (&'static str, String)> {
    v["pane_key"]
        .as_str()
        .and_then(|p| crate::crew::pane::task_id(p, crewmate_id))
        .filter(|t| {
            hub.crew
                .store
                .task(crewmate_id, t)
                .is_some_and(|t| ok(t.state))
        })
        .map(str::to_string)
        .ok_or_else(|| {
            (
                "422 Unprocessable Entity",
                serde_json::json!({"error": format!("{tool}: only a crewmate's task can call it (no task pane)")})
                    .to_string(),
            )
        })
}

/// Whether a task in `state` may call the agent's tools: its agent runs or waits for an answer. An ended task has none,
/// so a pane key that names one is a leftover's (#951), on every platform.
pub(crate) fn is_live(state: crate::crew::store::TaskState) -> bool {
    use crate::crew::store::TaskState::{Running, WaitingAction};
    matches!(state, Running | WaitingAction)
}

/// `200` with the tool's answer, or `422 {"error": …}` with what the agent must read.
fn tool_reply(r: Result<Value, String>) -> (&'static str, String) {
    match r {
        Ok(r) => ("200 OK", r.to_string()),
        Err(e) => (
            "422 Unprocessable Entity",
            serde_json::json!({ "error": e }).to_string(),
        ),
    }
}

/// Handle `POST /crew/<id>/capture`: run the capture for the crewmate's current task (the pane key
/// names it). Answers `200` with the combinations visited, or `422 {"error": …}` with what the agent
/// must read: a bad request, no browsers installed, a missing combination.
async fn handle_capture(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let task_id = match task_of_pane(hub, crewmate_id, v, "capture") {
        Ok(t) => t,
        Err(e) => return e,
    };
    tool_reply(
        crate::crew::capture::handle_with(
            &hub.crew.dir,
            &hub.crew.store,
            crewmate_id,
            &task_id,
            &v["args"],
            Some(hub.crew.audit.clone()),
        )
        .await,
    )
}

/// Handle `POST /crew/<id>/dev`: `{pane_key, tool, args}`. `200 {root, offset}` when the task's profile lets its agent
/// call `tool` (the root is the task's own work tree, never one the agent names), `422 {"error": reason}` otherwise.
fn handle_dev(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let task_id = match task_of_pane(hub, crewmate_id, v, "dev") {
        Ok(t) => t,
        Err(e) => return e,
    };
    let tool = v["tool"].as_str().unwrap_or_default();
    tool_reply(
        hub.crew
            .devenv
            .authorize(hub, crewmate_id, &task_id, tool, &v["args"]),
    )
}

/// Handle `POST /crew/<id>/gate` and `/gate_status`: `{pane_key, args}`. The gate of the crewmate's task runs through the
/// heavy queue and goes on in hostd whatever the agent does; the answer is its result, or `{run_id, state: "running"}`.
async fn handle_gate(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
    status: bool,
) -> (&'static str, String) {
    let tool = if status { "gate_status" } else { "gate" };
    let task_id = match task_of_pane_where(
        hub,
        crewmate_id,
        v,
        tool,
        if status { |_| true } else { is_live },
    ) {
        Ok(t) => t,
        Err(e) => return e,
    };
    let args = &v["args"];
    tool_reply(if status {
        crate::crew::devenv::gate::status(hub, crewmate_id, &task_id, args).await
    } else {
        crate::crew::devenv::gate::call(hub, crewmate_id, &task_id, args).await
    })
}

/// Handle `POST /crew/<id>/ui_gate`: plan, capture, rerun failures or register a regression for the
/// crewmate's current task. Same answers as `capture`.
async fn handle_ui_gate(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let task_id = match task_of_pane(hub, crewmate_id, v, "ui_gate") {
        Ok(t) => t,
        Err(e) => return e,
    };
    tool_reply(
        crate::crew::uigate::handle_with(
            &hub.crew.dir,
            &hub.crew.store,
            crewmate_id,
            &task_id,
            &v["args"],
            Some(hub.crew.audit.clone()),
        )
        .await,
    )
}

/// Handle `POST /crew/<id>/set_ui`: the agent marks its own task as a UI task (`Task.ui`), so it only
/// ends `done` with captures. Only a task of this crewmate (the pane key names it); `422` otherwise.
/// The mark only ever turns the rule on: a task cannot be un-marked by the agent that must satisfy it.
fn handle_set_ui(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let err = |msg: &str| {
        (
            "422 Unprocessable Entity",
            serde_json::json!({ "error": msg }).to_string(),
        )
    };
    // A live task only (the same rule as the other tools, #951): an ended task's pane key is a leftover's.
    let task_id = match task_of_pane(hub, crewmate_id, v, "set_ui") {
        Ok(t) => t,
        Err(_) => return err("set_ui: only a crewmate's task can be marked (no task pane)"),
    };
    match hub.crew.store.update_task(crewmate_id, &task_id, |t| {
        let was = t.ui;
        t.ui = true;
        Ok(was)
    }) {
        Ok(None) => return err("set_ui: task not found"),
        Err(e) => return err(&format!("set_ui: cannot record it: {e}")),
        Ok(Some((task, was))) => {
            if !was {
                hub.broadcast_task(crewmate_id, &task);
            }
        }
    }
    ("200 OK", serde_json::json!({ "ui": true }).to_string())
}

/// Handle `POST /crew/<id>/locate`: rank the elements a screenshot region points at and map them to
/// the crewmate's work tree. Only a crewmate's own task may call it (same pane rule as `capture`),
/// because it reads that crewmate's files. `200` with the candidates, or `422 {"error": …}`.
async fn handle_locate(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let in_task = v["pane_key"]
        .as_str()
        .is_some_and(|p| crate::crew::pane::is_pane_of(p, crewmate_id));
    if !in_task {
        return (
            "422 Unprocessable Entity",
            serde_json::json!({"error": "locate: only a crewmate's task can locate (no task pane)"})
                .to_string(),
        );
    }
    match crate::crew::locate::handle_with(
        &hub.crew.dir,
        &hub.crew.store,
        crewmate_id,
        &v["args"],
        Some(hub.crew.audit.clone()),
    )
    .await
    {
        Ok(r) => ("200 OK", r.to_string()),
        Err(e) => (
            "422 Unprocessable Entity",
            serde_json::json!({ "error": e }).to_string(),
        ),
    }
}

/// Test only: how long an `ask_user` call sits after its question is shown on the task, before it goes on, so a test
/// can answer in the moment a fast owner would.
#[cfg(all(test, unix))]
pub(crate) static TEST_ASK_DELAY: crate::crew::test_scope::PerRuntime<std::time::Duration> =
    crate::crew::test_scope::PerRuntime::new();

/// Handle `POST /crew/<id>/ask`: record the ask on the task, block until answered (≤30 min).
async fn handle_ask(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    use crate::crew::store::{AskAnswer, AskOption, AskRequest, WaitingOn};

    let ask_id = v["ask_id"].as_str().unwrap_or("").to_string();
    let question = v["question"].as_str().unwrap_or("").to_string();
    if ask_id.is_empty() || question.is_empty() {
        return ("400 Bad Request", String::new());
    }
    let options: Vec<AskOption> = serde_json::from_value(v["options"].clone()).unwrap_or_default();
    let allow_text = v["allow_text"].as_bool().unwrap_or(false);
    let pane_key = v["pane_key"].as_str().unwrap_or("").to_string();

    let ask = AskRequest {
        id: ask_id.clone(),
        question,
        options,
        allow_text,
        answered: None,
    };

    // The call is waiting, and the task says what it waits on, before any client can see the question: a question
    // that is shown is a question that takes its answer (an answer in between was refused, #1131). Block until
    // answered or timed out ([`CREWMATE_DECISION_WAIT`], 30 min).
    let rx = hub.crew.wait_ask(ask_id.clone());
    let _waiting = pane_key.splitn(3, ':').nth(2).map(|task_id| {
        crate::crew::run::Held::new(hub, crewmate_id, task_id, WaitingOn::input(&ask_id))
    });

    // Attach ask to the running task so clients can display it.
    if !pane_key.is_empty() {
        // pane_key format: "crew:<crewmate_id>:<task_id>" (`crew::pane`)
        let parts: Vec<&str> = pane_key.splitn(3, ':').collect();
        if parts.len() == 3 {
            let task_id = parts[2];
            if let Ok(Some((t, ()))) = hub.crew.store.update_task(crewmate_id, task_id, |t| {
                t.ask = Some(ask.clone());
                Ok(())
            }) {
                hub.broadcast_task(crewmate_id, &t);
            }
        }
    }

    #[cfg(all(test, unix))]
    if let Some(d) = TEST_ASK_DELAY.get() {
        tokio::time::sleep(d).await;
    }

    // The owner is told the agent waits for an answer (`notify`).
    if let Some(task_id) = pane_key.splitn(3, ':').nth(2)
        && let Ok(c) = hub.crew.store.load_crewmate(crewmate_id)
    {
        crate::crew::notify::notify(
            hub,
            crate::crew::notify::Report::ask(crewmate_id, &c.name, task_id, &ask_id, &ask.question),
        );
    }
    match tokio::time::timeout(CREWMATE_DECISION_WAIT, rx).await {
        Ok(Ok(answer)) => {
            let text = match &answer {
                AskAnswer::Key { value } => value.clone(),
                AskAnswer::Text { value } => value.clone(),
            };
            (
                "200 OK",
                serde_json::json!({"answer": text, "answer_raw": answer}).to_string(),
            )
        }
        _ => ("504 Gateway Timeout", String::new()),
    }
}

/// Handle `POST /crew/<id>/set_profile`: update name/role on the crewmate from within a task.
fn handle_set_profile(
    hub: &Arc<crate::server::Hub>,
    crewmate_id: &str,
    v: &Value,
) -> (&'static str, String) {
    let Ok(mut crewmate) = hub.crew.store.load_crewmate(crewmate_id) else {
        return ("404 Not Found", String::new());
    };
    let before = crewmate.clone();
    if let Some(name) = v["name"].as_str() {
        let name = name.trim().to_string();
        if name.is_empty() || name.len() > 40 {
            return ("400 Bad Request", String::new());
        }
        crewmate.name = name;
    }
    if let Some(role) = v["role"].as_str() {
        if role.len() > 2000 {
            return ("400 Bad Request", String::new());
        }
        crewmate.role = role.to_string();
    }
    match hub.crew.store.save_crewmate(&crewmate) {
        Ok(()) => {
            // The agent changed who it is: on record, naming the fields and that it was the agent.
            hub.crew.audit.profile_changed(
                crewmate_id,
                &before,
                &crewmate,
                &crate::crew::actor::Actor::agent(crewmate_id),
            );
            ("204 No Content", String::new())
        }
        Err(_) => ("500 Internal Server Error", String::new()),
    }
}

/// The `/decision` reply: `{"decision": "allow"|"deny"|null}`. One place writes it and
/// [`parse_decision`] (used by `atlas hook`) reads it.
pub fn decision_body(answer: Option<bool>) -> String {
    let d = answer.map(|a| if a { "allow" } else { "deny" });
    serde_json::json!({ "decision": d }).to_string()
}

/// Read a `/decision` reply: `Some(true)` allow, `Some(false)` deny, `None` no answer.
pub fn parse_decision(body: &str) -> Option<bool> {
    let v: Value = serde_json::from_str(body).ok()?;
    match v["decision"].as_str()? {
        "allow" => Some(true),
        "deny" => Some(false),
        _ => None,
    }
}

/// Test helper: run `ask` (a hook asking for a permission prompt, blocking on its socket) and return its body,
/// failing at once if the daemon HELD the prompt: a held prompt announces itself as an `agent_approval` on `events`
/// before it waits [`DECISION_WAIT`] for an answer, so seeing that event is the proof, where timing the call is not
/// (a loaded runner makes any "answered within N seconds" budget flake).
#[cfg(all(test, unix))]
pub(crate) async fn answered_without_holding(
    events: &mut tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
    ask: impl FnOnce() -> String + Send + 'static,
) -> String {
    use tokio::sync::broadcast::error::RecvError;
    let call = tokio::task::spawn_blocking(ask);
    tokio::pin!(call);
    loop {
        tokio::select! {
            body = &mut call => return body.unwrap(),
            ev = events.recv() => match ev {
                Ok(e) if e["ev"] == "agent_approval" => panic!("the prompt was held for an answer: {e}"),
                Err(RecvError::Closed) => return call.await.unwrap(),
                _ => {}
            },
        }
    }
}
