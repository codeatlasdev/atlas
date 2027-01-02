//! The outbound AG-UI endpoint (R10, #707): `POST /agui/crewmates/<id>` on a listener of its own, off until the owner
//! turns it on, loopback by default (the operator's HTTPS proxy goes in front of it, as for the GitHub webhook). Not
//! the hook server: crewmates reach that port by design, and this stream is the owner's.
//!
//! One endpoint, three uses, all answered with the SSE binding of AG-UI 1.0 (`project`):
//!
//! * **start a run** (`act`): the newest user message of `messages` becomes a task of the crewmate; `runId` and the
//!   client's history, `state`, `tools` and `context` are not used (hostd owns the session);
//! * **answer a card** (`act`): `resume` with `card:<task>` resolves a parked `choose` or `input` card and the stream
//!   carries the continuation run;
//! * **watch** (`read`): `forwardedProps["dev.atlas"].attach` is a task id or `"latest"`; nothing is made, the run in
//!   progress (or the last one) is replayed from its start and followed. With `Last-Event-ID: <n>` (the `id:` of an
//!   event already received) the replay starts at `RUN_STARTED` and carries only what came after `n`: every event
//!   hostd projects is complete in itself, so a partial replay is a valid stream.
//!
//! Every request needs a token (`tokens`); a refusal before the stream opens is an HTTP status and no stream (401 no
//! or unknown token, 403 scope, 404 a crewmate the token does not reach, 413, 422 invalid input, 429 limits, 503 the
//! crew is held). Per token: 4 open streams, 30 run starts an hour, 256 KiB of body. A token for end users (#1317) also
//! names the person on every request (`end_user`), who has a thread, limits (2 streams, 10 runs an hour) and cards of their own.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::end_user::EndUser;
use super::project::{Card, Projector, Settled, Source};
use super::tokens::{MAX_STREAMS, Refused, STARTS_PER_HOUR, Scope, Token, Tokens};
use super::types::{Body, Event, Message, RunAgentInput};
use crate::crew::policy::Origin;
use crate::crew::store::{Taint, Task, TaskAction, TaskState};
use crate::crew::stream::Chunk;
use crate::paths;
use crate::server::Hub;

const MAX_BODY: usize = 256 * 1024;
const MAX_HEAD: usize = 16 * 1024;
/// One request, head and body together, from the first byte: a client that drips a byte at a time does not hold a
/// connection longer than this.
const REQUEST_DEADLINE: Duration = Duration::from_secs(10);
const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// How often an open stream asks whether its token still opens anything, and the longest a write may take: a client
/// that stops reading holds no slot for ever.
const LIVE_CHECK: Duration = Duration::from_secs(1);
const WRITE_DEADLINE: Duration = Duration::from_secs(30);

/// Test-only: the limits of a stream a test wants short, for the hostd of that test (`test_scope`): how long a write
/// may take, how long a stream may live, and the send buffer of the listener's connections (small, so a client that
/// stops reading blocks a write at once).
#[cfg(test)]
pub(crate) static TEST_LIMITS: crate::crew::test_scope::PerRuntime<(Duration, Duration, usize)> =
    crate::crew::test_scope::PerRuntime::new();

/// How long a write may take, and how long a stream may live: the production values unless a test says otherwise.
fn limits() -> (Duration, Duration) {
    #[cfg(test)]
    if let Some((write, lifetime, _)) = TEST_LIMITS.get() {
        return (write, lifetime);
    }
    (WRITE_DEADLINE, crate::crew::engine::turn_timeout())
}
/// Authenticated connections served at once, all tokens together (the per-token cap of 4 is below this).
const MAX_STREAMS_TOTAL: usize = 48;
const HOUR: Duration = Duration::from_secs(3600);
/// Connections that have not said who they are: at most this many, and the oldest is let go for a newer one, so callers
/// with no token cannot keep a real client out by holding places.
const MAX_UNAUTHENTICATED: usize = 16;
/// How long a connection may take to send its head before it has said who it is.
const HEAD_DEADLINE: Duration = Duration::from_secs(3);
/// Places a single source address may hold among the connections that have not said who they are.
const MAX_UNAUTHENTICATED_PER_IP: usize = 4;
/// Refusals are written to the audit at most this often; the others are counted into the next line.
const REFUSAL_AUDIT_EVERY: Duration = if cfg!(test) {
    Duration::from_secs(3)
} else {
    Duration::from_secs(10)
};
/// Where the listener is when the owner turns it on and names no port.
pub(crate) const DEFAULT_PORT: u16 = 4780;

/// `<crew>/agui/listener.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ListenerConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_bind")]
    pub bind: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Browser origins that may call the endpoint (CORS); none by default.
    #[serde(default)]
    pub cors_origins: Vec<String>,
    /// The owner said the endpoint may listen on an address that is not this computer. It speaks plain HTTP: put an
    /// HTTPS proxy in front of it, or the tokens cross the network in the clear.
    #[serde(default)]
    pub allow_remote: bool,
}

fn default_bind() -> String {
    "127.0.0.1".into()
}
fn default_port() -> u16 {
    DEFAULT_PORT
}

impl Default for ListenerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: default_bind(),
            port: DEFAULT_PORT,
            cors_origins: vec![],
            allow_remote: false,
        }
    }
}

impl ListenerConfig {
    pub(crate) fn validate(&self) -> Result<(), String> {
        let ip = self
            .bind
            .parse::<std::net::IpAddr>()
            .map_err(|_| "bind must be an IP address".to_string())?;
        if !ip.to_canonical().is_loopback() && !self.allow_remote {
            return Err(
                "this endpoint speaks plain HTTP: a bind that is not this computer needs allow_remote, and an HTTPS proxy in front of it"
                    .into(),
            );
        }
        if self.cors_origins.len() > 16
            || self.cors_origins.iter().any(|o| {
                !(o.starts_with("http://") || o.starts_with("https://")) || o.ends_with('/')
            })
        {
            return Err("cors_origins are at most 16 origins like https://app.example.com".into());
        }
        Ok(())
    }
}

/// Whether the listener is up.
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct ListenerStatus {
    pub running: bool,
    pub addr: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
struct Usage {
    /// Connections of the token between its being known and the end of the request or stream.
    connections: usize,
    streams: usize,
    starts: VecDeque<Instant>,
}

/// The endpoint's state on a crew server: its tokens, its listener and what each token is using.
pub(crate) struct Agui {
    pub(crate) tokens: Tokens,
    dir: std::path::PathBuf,
    config: Mutex<ListenerConfig>,
    status: Mutex<ListenerStatus>,
    usage: Mutex<HashMap<String, Usage>>,
    /// When a refusal was last written to the audit, and how many came since.
    refusals: Mutex<(Option<Instant>, u64)>,
    /// The connections that have not authenticated, oldest first: each can be told to go.
    unauthenticated:
        Mutex<std::collections::VecDeque<(u64, std::net::IpAddr, Arc<tokio::sync::Notify>)>>,
    next_connection: std::sync::atomic::AtomicU64,
    /// The cap of authenticated connections.
    streams: Arc<tokio::sync::Semaphore>,
    stop: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    hub: std::sync::OnceLock<std::sync::Weak<Hub>>,
    /// What the last look for cards nothing can answer any more saw (`end_user::sweep_stranded`).
    pub(super) stranded_seen: Mutex<Option<(usize, bool)>>,
}

impl Agui {
    pub(crate) fn new(crew_dir: &std::path::Path) -> Self {
        // Beside the crewmate store, not in it: a folder among the crewmates is read as one.
        let dir = crew_dir.join("agui");
        let config = std::fs::read(dir.join("listener.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self {
            tokens: Tokens::load(&dir),
            dir,
            config: Mutex::new(config),
            status: Mutex::default(),
            usage: Mutex::default(),
            refusals: Mutex::new((None, 0)),
            unauthenticated: Mutex::default(),
            next_connection: std::sync::atomic::AtomicU64::new(0),
            streams: Arc::new(tokio::sync::Semaphore::new(MAX_STREAMS_TOTAL)),
            stop: Mutex::default(),
            hub: std::sync::OnceLock::new(),
            stranded_seen: Mutex::new(None),
        }
    }

    pub(crate) fn config(&self) -> ListenerConfig {
        self.config.lock().clone()
    }

    pub(crate) fn status(&self) -> ListenerStatus {
        self.status.lock().clone()
    }

    /// Start what the stored config says (hostd's start).
    pub(crate) fn start(self: &Arc<Self>, hub: std::sync::Weak<Hub>) {
        let _ = self.hub.set(hub);
        self.apply();
    }

    /// Store a new config and make the listener match it.
    pub(crate) fn set_config(self: &Arc<Self>, c: ListenerConfig) -> Result<(), String> {
        c.validate()?;
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let data = serde_json::to_vec_pretty(&c).map_err(|e| e.to_string())?;
        paths::write_private(&self.dir.join("listener.json"), &data)
            .map_err(|e| format!("listener.json: {e}"))?;
        *self.config.lock() = c;
        self.apply();
        Ok(())
    }

    /// Stop the listener there is and start the one the config asks for. A bind that fails is the status's error,
    /// not a failure of whoever changed the config.
    fn apply(self: &Arc<Self>) {
        self.flush();
        if let Some(stop) = self.stop.lock().take() {
            let _ = stop.send(());
        }
        *self.status.lock() = ListenerStatus::default();
        let c = self.config();
        if !c.enabled {
            return;
        }
        // A stored file is held to the rules a new setting is: one written before a rule existed is not honoured.
        if let Err(e) = c.validate() {
            *self.status.lock() = ListenerStatus {
                running: false,
                addr: None,
                error: Some(e),
            };
            return;
        }
        let Some(hub) = self.hub.get().cloned() else {
            return;
        };
        let me = self.clone();
        let (tx, mut rx) = tokio::sync::oneshot::channel::<()>();
        *self.stop.lock() = Some(tx);
        // Bound before this returns: a caller that reads the status right after sees where it is.
        let addr = format!("{}:{}", c.bind, c.port);
        let bound = bind(&addr).and_then(|l| {
            l.set_nonblocking(true)?;
            Ok(l)
        });
        let listener = match bound.and_then(TcpListener::from_std) {
            Ok(l) => l,
            Err(e) => {
                *self.status.lock() = ListenerStatus {
                    running: false,
                    addr: None,
                    error: Some(format!("cannot bind {addr}: {e}")),
                };
                return;
            }
        };
        *self.status.lock() = ListenerStatus {
            running: true,
            addr: listener.local_addr().ok().map(|a| a.to_string()),
            error: None,
        };
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => return,
                    accepted = listener.accept() => {
                        let sock = match accepted {
                            Ok((sock, _)) => sock,
                            Err(_) => {
                                // Out of descriptors or a reset: wait, never spin, never leave the loop.
                                tokio::time::sleep(Duration::from_millis(100)).await;
                                continue;
                            }
                        };
                        let (me, hub, cfg) = (me.clone(), hub.clone(), me.config());
                        tokio::spawn(async move {
                            if let Some(hub) = hub.upgrade() {
                                let _ = connection(&me, &hub, &cfg, sock).await;
                            }
                        });
                    }
                }
            }
        });
    }

    /// A connection that has not said who it is takes a place among the unauthenticated, and is always let in: a source
    /// that already holds its share (4) lets its own oldest go, and over the total (16) the oldest of all does. So one
    /// source, at any pace, cannot keep another out. Behind a reverse proxy every connection has the proxy's address, so
    /// the 4 places are shared and the proxy's own limits are what protects the endpoint there. `left()` when it authenticates or ends.
    fn arrive(self: &Arc<Self>, ip: std::net::IpAddr) -> Arrival {
        let ip = source_of(ip);
        let id = self
            .next_connection
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let evicted = Arc::new(tokio::sync::Notify::new());
        let mut q = self.unauthenticated.lock();
        let release =
            if q.iter().filter(|(_, from, _)| *from == ip).count() >= MAX_UNAUTHENTICATED_PER_IP {
                q.iter().position(|(_, from, _)| *from == ip)
            } else if q.len() >= MAX_UNAUTHENTICATED {
                Some(0)
            } else {
                None
            };
        if let Some(at) = release
            && let Some((_, _, oldest)) = q.remove(at)
        {
            oldest.notify_one();
        }
        q.push_back((id, ip, evicted.clone()));
        Arrival {
            agui: self.clone(),
            id,
            evicted,
            here: true,
        }
    }

    /// A refusal for the audit: the first in each window is written; the others are counted and written as one line
    /// when the window ends, so a flood cannot rotate the real entries out of the audit.
    fn audit_refusal(self: &Arc<Self>, hub: &Arc<Hub>, reason: &str) {
        let mut g = self.refusals.lock();
        let due = g.0.is_none_or(|t| t.elapsed() >= REFUSAL_AUDIT_EVERY);
        if !due {
            g.1 += 1;
            if g.1 == 1 {
                let me = self.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(REFUSAL_AUDIT_EVERY).await;
                    me.flush();
                });
            }
            return;
        }
        g.0 = Some(Instant::now());
        drop(g);
        hub.crew.audit.record(
            None,
            "agui_request_refused",
            json!({"reason": reason, "suppressed": 0}),
        );
    }

    /// Write the refusals counted and not yet written: when their window ends, when the listener stops and when hostd
    /// does, so a count is never lost with the process.
    pub(crate) fn flush(&self) {
        let n = std::mem::take(&mut self.refusals.lock().1);
        if n == 0 {
            return;
        }
        if let Some(hub) = self.hub.get().and_then(std::sync::Weak::upgrade) {
            hub.crew.audit.record(
                None,
                "agui_request_refused",
                json!({"reason": "flood", "suppressed": n}),
            );
        }
    }
}

/// The listening socket. A test that shortens the limits also shrinks the send buffer the connections inherit.
fn bind(addr: &str) -> std::io::Result<std::net::TcpListener> {
    #[cfg(test)]
    if let Some((_, _, send)) = TEST_LIMITS.get() {
        let a: std::net::SocketAddr = addr
            .parse()
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
        let sock = if a.is_ipv4() {
            tokio::net::TcpSocket::new_v4()?
        } else {
            tokio::net::TcpSocket::new_v6()?
        };
        sock.set_send_buffer_size(send as u32)?;
        sock.bind(a)?;
        return sock.listen(1024)?.into_std();
    }
    std::net::TcpListener::bind(addr)
}

/// A connection among the unauthenticated: it leaves them when it authenticates or ends.
struct Arrival {
    agui: Arc<Agui>,
    id: u64,
    evicted: Arc<tokio::sync::Notify>,
    here: bool,
}

impl Arrival {
    fn left(&mut self) {
        if self.here {
            self.here = false;
            self.agui
                .unauthenticated
                .lock()
                .retain(|(id, _, _)| *id != self.id);
        }
    }
}

impl Drop for Arrival {
    fn drop(&mut self) {
        self.left();
    }
}

// ── http ─────────────────────────────────────────────────────────────────────

struct Request {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
    /// What the head promised, and the part of the body that came with it.
    len: usize,
    early: Vec<u8>,
}

enum ReadErr {
    Closed,
    TooLarge,
    Bad,
}

async fn read_some(
    sock: &mut TcpStream,
    tmp: &mut [u8],
    deadline: Instant,
) -> Result<usize, ReadErr> {
    let n = tokio::time::timeout_at(deadline.into(), sock.read(tmp))
        .await
        .map_err(|_| ReadErr::Closed)?
        .map_err(|_| ReadErr::Closed)?;
    if n == 0 {
        return Err(ReadErr::Closed);
    }
    Ok(n)
}

/// The request line and headers, and nothing of the body: who is calling is decided before the body is read.
async fn read_head(sock: &mut TcpStream, deadline: Instant) -> Result<Request, ReadErr> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD {
            return Err(ReadErr::TooLarge);
        }
        let n = read_some(sock, &mut tmp, deadline).await?;
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().ok_or(ReadErr::Bad)?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or(ReadErr::Bad)?.to_string();
    let path = parts
        .next()
        .ok_or(ReadErr::Bad)?
        .split('?')
        .next()
        .unwrap_or_default()
        .to_string();
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if len > MAX_BODY {
        return Err(ReadErr::TooLarge);
    }
    Ok(Request {
        method,
        path,
        headers,
        body: Vec::new(),
        len,
        early: buf[head_end..].to_vec(),
    })
}

/// The body the head promised, within what is left of the request's time.
async fn read_body(
    sock: &mut TcpStream,
    req: &mut Request,
    deadline: Instant,
) -> Result<(), ReadErr> {
    let mut body = std::mem::take(&mut req.early);
    let mut tmp = [0u8; 4096];
    while body.len() < req.len {
        let n = read_some(sock, &mut tmp, deadline).await?;
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(req.len);
    req.body = body;
    Ok(())
}

fn cors(cfg: &ListenerConfig, req: &Request) -> String {
    match req.headers.get("origin") {
        Some(o) if cfg.cors_origins.iter().any(|a| a == o) => format!(
            "Access-Control-Allow-Origin: {o}\r\nVary: Origin\r\nAccess-Control-Allow-Headers: authorization, content-type, accept, last-event-id\r\nAccess-Control-Allow-Methods: POST, OPTIONS\r\nAccess-Control-Expose-Headers: content-type\r\n"
        ),
        _ => String::new(),
    }
}

async fn respond(sock: &mut TcpStream, status: &str, extra: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}

async fn refuse(sock: &mut TcpStream, status: &str, code: &str, message: &str, extra: &str) {
    respond(
        sock,
        status,
        extra,
        &json!({"error": {"code": code, "message": message}}).to_string(),
    )
    .await;
}

// ── the connection ───────────────────────────────────────────────────────────

fn crewmate_of(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/agui/crewmates/")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

async fn connection(
    agui: &Arc<Agui>,
    hub: &Arc<Hub>,
    cfg: &ListenerConfig,
    mut sock: TcpStream,
) -> std::io::Result<()> {
    let started = Instant::now();
    let deadline = started + REQUEST_DEADLINE;
    let peer = sock
        .peer_addr()
        .map_or(std::net::IpAddr::from([0, 0, 0, 0]), |a| {
            a.ip().to_canonical()
        });
    let mut arrival = agui.arrive(peer);
    let head = tokio::select! {
        h = read_head(&mut sock, started + HEAD_DEADLINE) => h,
        // Let go for a newer connection: nothing is said to it.
        _ = arrival.evicted.notified() => return Ok(()),
    };
    let mut req = match head {
        Ok(r) => r,
        Err(ReadErr::TooLarge) => {
            refuse(
                &mut sock,
                "413 Payload Too Large",
                "too_large",
                "the request is too large",
                "",
            )
            .await;
            return Ok(());
        }
        Err(ReadErr::Bad) => {
            refuse(
                &mut sock,
                "400 Bad Request",
                "bad_request",
                "not an HTTP request",
                "",
            )
            .await;
            return Ok(());
        }
        Err(ReadErr::Closed) => return Ok(()),
    };
    let cors = cors(cfg, &req);
    if req.method == "OPTIONS" {
        respond_empty(&mut sock, &cors).await;
        return Ok(());
    }
    let Some(crewmate_id) = crewmate_of(&req.path).map(str::to_string) else {
        refuse(
            &mut sock,
            "404 Not Found",
            "not_found",
            "no such route",
            &cors,
        )
        .await;
        return Ok(());
    };
    if req.method != "POST" {
        refuse(
            &mut sock,
            "405 Method Not Allowed",
            "method",
            "POST only",
            &cors,
        )
        .await;
        return Ok(());
    }
    let now = crate::crew::now_s();
    // Authenticate before anything else is read of the request.
    let presented = req
        .headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .trim()
        .to_string();
    let token = match agui.tokens.authenticate(&presented, now) {
        Ok(t) => t,
        Err(why) => {
            agui.audit_refusal(
                hub,
                match why {
                    Refused::Unknown => "token",
                    Refused::Revoked => "revoked",
                    Refused::Expired => "expired",
                },
            );
            refuse(
                &mut sock,
                "401 Unauthorized",
                "unauthorized",
                "a valid token is required (Authorization: Bearer)",
                &cors,
            )
            .await;
            return Ok(());
        }
    };
    // Known now: no longer among the unauthenticated.
    arrival.left();
    // A crewmate the token does not reach does not exist for it.
    if !token.reaches(&crewmate_id) || hub.crew.store.load_crewmate(&crewmate_id).is_err() {
        refuse(
            &mut sock,
            "404 Not Found",
            "not_found",
            "no such crewmate",
            &cors,
        )
        .await;
        return Ok(());
    }
    // The token's own connections are counted before anything is waited for: one token cannot hold every place by
    // sending heads and dripping bodies.
    let Some(_conn) = agui.take_connection(&token) else {
        refuse(
            &mut sock,
            "429 Too Many Requests",
            "too_many_streams",
            "limit reached for this token",
            &format!("{cors}Retry-After: 5\r\n"),
        )
        .await;
        return Ok(());
    };
    // Only now, for a caller that is known and may be here, the body.
    if read_body(&mut sock, &mut req, deadline).await.is_err() {
        refuse(
            &mut sock,
            "408 Request Timeout",
            "timeout",
            "the request body did not arrive in time",
            &cors,
        )
        .await;
        return Ok(());
    }
    // A place of the cap on all open connections, taken once the request is whole: a place is not held while a body
    // is waited for.
    let Ok(_place) = agui.streams.clone().try_acquire_owned() else {
        refuse(
            &mut sock,
            "503 Service Unavailable",
            "busy",
            "too many open streams",
            &format!("{cors}Retry-After: 5\r\n"),
        )
        .await;
        return Ok(());
    };
    let input: RunAgentInput = match serde_json::from_slice(&req.body) {
        Ok(i) => i,
        Err(e) => {
            refuse(
                &mut sock,
                "422 Unprocessable Entity",
                "invalid_input",
                &format!("not a RunAgentInput: {e}"),
                &cors,
            )
            .await;
            return Ok(());
        }
    };
    let dev = input
        .forwarded_props
        .as_ref()
        .and_then(|p| p.get("dev.atlas"))
        .cloned()
        .unwrap_or(Value::Null);
    let last_event = req
        .headers
        .get("last-event-id")
        .and_then(|v| v.trim().parse::<u64>().ok());

    let end_user = match end_user_of(hub, &token, &crewmate_id, &dev) {
        Ok(e) => e,
        Err(f) => {
            f.send(&mut sock, &cors).await;
            return Ok(());
        }
    };
    let ctx = Ctx {
        agui,
        hub,
        token: &token,
        end_user: end_user.as_ref(),
        crewmate_id: &crewmate_id,
        cors: &cors,
    };
    // What the request asks for.
    let plan = match plan(&ctx, &input, &dev, last_event) {
        Ok(p) => p,
        Err(f) => {
            f.send(&mut sock, &cors).await;
            return Ok(());
        }
    };
    if plan.needs_act() && !token.allows(Scope::Act) || !token.allows(Scope::Read) {
        hub.crew.audit.record(
            Some(&crewmate_id),
            "agui_request_refused",
            json!({"token": token.prefix, "reason": "scope"}),
        );
        refuse(
            &mut sock,
            "403 Forbidden",
            "forbidden",
            "this token does not allow that (scope act)",
            &cors,
        )
        .await;
        return Ok(());
    }
    // Limits: open streams, and run starts an hour.
    let slot = match agui.take_slot(&token, ctx.end_user, plan.needs_act()) {
        Ok(s) => s,
        Err(over) => {
            hub.crew.audit.record(
                Some(&crewmate_id),
                "agui_request_refused",
                json!({"token": token.prefix, "token_name": token.name, "reason": over.code,
                       "end_user": ctx.end_user.map(|e| json!({"id": e.id, "name": e.name}))}),
            );
            refuse(
                &mut sock,
                "429 Too Many Requests",
                over.code,
                &over.message,
                &format!("{cors}Retry-After: {}\r\n", over.retry),
            )
            .await;
            return Ok(());
        }
    };
    let _slot = slot;

    let (task_id, after_seq) = match execute(&ctx, plan).await {
        Ok(v) => v,
        Err(f) => {
            f.send(&mut sock, &cors).await;
            return Ok(());
        }
    };
    stream_task(&ctx, sock, &task_id, after_seq, last_event).await;
    Ok(())
}

async fn respond_empty(sock: &mut TcpStream, extra: &str) {
    let resp = format!("HTTP/1.1 204 No Content\r\nConnection: close\r\n{extra}\r\n");
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}

struct Ctx<'a> {
    agui: &'a Arc<Agui>,
    hub: &'a Arc<Hub>,
    token: &'a Token,
    /// Who the request is for, when the token is an app's (#1317).
    end_user: Option<&'a EndUser>,
    crewmate_id: &'a str,
    cors: &'a str,
}

/// A refusal before the stream opens.
struct Fail {
    status: &'static str,
    code: &'static str,
    message: String,
}

impl Fail {
    fn new(status: &'static str, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    async fn send(self, sock: &mut TcpStream, cors: &str) {
        refuse(sock, self.status, self.code, &self.message, cors).await;
    }
}

/// Who the request is for. A token for end users names the person on every request; any other token names nobody (an
/// `end_user` it sends would promise limits and a thread it does not give, so it is refused with the fix).
fn end_user_of(
    hub: &Hub,
    token: &Token,
    crewmate_id: &str,
    dev: &Value,
) -> Result<Option<EndUser>, Fail> {
    let refused = |reason: &str, f: Fail| {
        hub.crew.audit.record(
            Some(crewmate_id),
            "agui_request_refused",
            json!({"token": token.prefix, "token_name": token.name, "reason": reason}),
        );
        f
    };
    let bad = |m: String| Fail::new("422 Unprocessable Entity", "invalid_end_user", m);
    let end_user = EndUser::parse(dev).map_err(|m| refused("end_user_invalid", bad(m)))?;
    match (token.end_users, end_user) {
        (true, None) => Err(refused(
            "end_user_missing",
            Fail::new(
                "422 Unprocessable Entity",
                "end_user_required",
                "this token is for end users: every request carries forwardedProps[\"dev.atlas\"].end_user = {id, name}",
            ),
        )),
        (false, Some(_)) => Err(refused(
            "end_user_not_allowed",
            Fail::new(
                "422 Unprocessable Entity",
                "end_user_not_allowed",
                "this token is not for end users: the owner mints one with end_users: true, or the request leaves end_user out",
            ),
        )),
        (_, e) => Ok(e),
    }
}

enum Plan {
    Start {
        prompt: String,
        ignored: Vec<&'static str>,
    },
    Answer {
        task: String,
        value: String,
    },
    Watch {
        task: String,
    },
}

impl Plan {
    fn needs_act(&self) -> bool {
        !matches!(self, Plan::Watch { .. })
    }
}

/// Decide what the request is, and check it can be: nothing is changed here.
fn plan(
    ctx: &Ctx<'_>,
    input: &RunAgentInput,
    dev: &Value,
    _last: Option<u64>,
) -> Result<Plan, Fail> {
    let store = &ctx.hub.crew.store;
    if let Some(attach) = dev["attach"].as_str() {
        // An end user sees their own tasks and no others: one person's conversation is never another's to watch.
        let mine = |t: &Task| ctx.end_user.is_none_or(|e| e.wrote(t));
        let task = if attach == "latest" {
            let mut latest: Option<(u64, String)> = None;
            store.scan_tasks(ctx.crewmate_id, |t| {
                if mine(t) && latest.as_ref().is_none_or(|(ts, _)| t.ts >= *ts) {
                    latest = Some((t.ts, t.id.clone()));
                }
            });
            latest.map(|(_, id)| id).ok_or_else(|| {
                Fail::new("404 Not Found", "not_found", "this crewmate has no task")
            })?
        } else {
            attach.to_string()
        };
        if store.task(ctx.crewmate_id, &task).is_none_or(|t| !mine(&t)) {
            return Err(Fail::new("404 Not Found", "not_found", "no such task"));
        }
        return Ok(Plan::Watch { task });
    }
    if let Some(resume) = input.resume.as_ref().filter(|r| !r.is_empty()) {
        return plan_answer(ctx, resume);
    }
    let prompt = input
        .messages
        .iter()
        .rev()
        .find_map(|m| match m {
            Message::User { content, .. } => Some(content.text()),
            _ => None,
        })
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            Fail::new(
                "422 Unprocessable Entity",
                "invalid_input",
                "no user message to run",
            )
        })?;
    if prompt.chars().count() > crate::crew::handlers::tasks::MAX_PROMPT_CHARS {
        return Err(Fail::new(
            "422 Unprocessable Entity",
            "invalid_input",
            "the message is too long",
        ));
    }
    // What the client sent that hostd does not use (it owns the session): named in the audit, not silently dropped.
    let mut ignored = vec![];
    if input.messages.len() > 1 {
        ignored.push("history");
    }
    if input.tools.as_ref().is_some_and(|t| !t.is_empty()) {
        ignored.push("tools");
    }
    if input.context.as_ref().is_some_and(|c| !c.is_empty()) {
        ignored.push("context");
    }
    if input.state.as_ref().is_some_and(|v| !v.is_null()) {
        ignored.push("state");
    }
    if input
        .forwarded_props
        .as_ref()
        .and_then(Value::as_object)
        .is_some_and(|o| o.keys().any(|k| k != "dev.atlas"))
    {
        ignored.push("forwardedProps");
    }
    Ok(Plan::Start { prompt, ignored })
}

/// Whether a token may answer the choose or input card of this task. A crewmate on a remote AG-UI agent has the record
/// of the interrupt behind the card, and only a plain question is a token's to answer; a card of any other engine comes
/// from the agent's own text and carries no such risk.
fn token_may_answer(hub: &Hub, crewmate_id: &str, task_id: &str, action: &TaskAction) -> bool {
    // Approve and Reject are an approval whoever's text they came from.
    if matches!(action, TaskAction::Choose { options, .. } if super::engine::is_approval(options)) {
        return false;
    }
    let remote = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .ok()
        .and_then(|c| c.engine)
        .is_some_and(|e| e.kind == super::engine::KIND);
    !remote
        || super::config::Thread::load(&hub.crew.store.crewmate_dir(crewmate_id), crewmate_id)
            .token_may_answer(task_id)
}

fn plan_answer(ctx: &Ctx<'_>, resume: &[super::types::ResumeEntry]) -> Result<Plan, Fail> {
    let bad = |m: &str| Fail::new("422 Unprocessable Entity", "resume_not_applicable", m);
    let [entry] = resume else {
        return Err(bad(
            "hostd raises one interrupt per run: resume answers exactly that one",
        ));
    };
    let task_id = entry
        .interrupt_id
        .strip_prefix("card:")
        .ok_or_else(|| bad("no interrupt of that id is open"))?;
    let task = ctx
        .hub
        .crew
        .store
        .task(ctx.crewmate_id, task_id)
        .filter(|t| t.state == TaskState::WaitingAction)
        .ok_or_else(|| bad("no interrupt of that id is open"))?;
    // A token answers the cards of the tasks it started and no others: a task the owner, a schedule or Telegram started
    // runs with a trust the token never had, and its free-text answer is a prompt.
    if task.source != format!("agui:{}", ctx.token.id) {
        return Err(bad(
            "that interrupt belongs to a task this token did not start",
        ));
    }
    // And an app's end user answers only the cards of the tasks they started: the app's other people are strangers to them.
    if let Some(e) = ctx.end_user
        && !e.wrote(&task)
    {
        ctx.hub.crew.audit.record(
            Some(ctx.crewmate_id),
            "agui_request_refused",
            json!({"token": ctx.token.prefix, "token_name": ctx.token.name, "reason": "end_user_card",
                   "end_user": {"id": e.id, "name": e.name}, "task_id": task_id}),
        );
        return Err(Fail::new(
            "403 Forbidden",
            "forbidden",
            "that card belongs to a task another end user started: only they answer it",
        ));
    }
    // However the interrupt became a card, if it is, or may be, an approval, the owner alone answers it.
    if let Some(action @ (TaskAction::Choose { .. } | TaskAction::Input { .. })) = &task.action
        && !token_may_answer(ctx.hub, ctx.crewmate_id, task_id, action)
    {
        return Err(bad(
            "that interrupt approves something: only the owner in Atlas answers it",
        ));
    }
    let (options, kind) = match &task.action {
        Some(TaskAction::Choose { options, .. }) => (Some(options.clone()), "choose"),
        Some(TaskAction::Input { .. }) => (None, "input"),
        _ => {
            return Err(bad(
                "that interrupt can only be answered by the owner in Atlas",
            ));
        }
    };
    if entry.status != super::types::ResumeStatus::Resolved {
        return Err(bad(
            "an interrupt is abandoned by ending its task, not by a resume entry",
        ));
    }
    let value = match &entry.payload {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        _ => return Err(bad("the answer is a non-empty string")),
    };
    if value.chars().count() > crate::crew::handlers::tasks::MAX_PROMPT_CHARS {
        return Err(bad("the answer is too long"));
    }
    if let Some(o) = options
        && !o.contains(&value)
    {
        return Err(bad(&format!(
            "the answer to a {kind} card is one of its options"
        )));
    }
    Ok(Plan::Answer {
        task: task_id.to_string(),
        value,
    })
}

/// Do it: make the task, answer the card, or just name the task to watch. Returns the task and the number after
/// which events are the request's own (an old event is never a start's or an answer's).
async fn execute(ctx: &Ctx<'_>, plan: Plan) -> Result<(String, u64), Fail> {
    let hub = ctx.hub;
    let audit = |mode: &str, task: &str| {
        hub.crew.audit.record(
            Some(ctx.crewmate_id),
            "agui_run_started",
            json!({"token": ctx.token.prefix, "token_name": ctx.token.name, "mode": mode, "task_id": task, "trusted": ctx.token.trusted,
                   "end_user": ctx.end_user.map(|e| json!({"id": e.id, "name": e.name}))}),
        );
    };
    match plan {
        Plan::Watch { task } => {
            hub.crew.audit.record(
                Some(ctx.crewmate_id),
                "agui_watch",
                json!({"token": ctx.token.prefix, "token_name": ctx.token.name, "task_id": task,
                       "end_user": ctx.end_user.map(|e| json!({"id": e.id, "name": e.name}))}),
            );
            Ok((task, 0))
        }
        Plan::Start { prompt, ignored } => {
            let store = &hub.crew.store;
            if let Err(hold) = hub.crew.may_start(ctx.crewmate_id) {
                return Err(Fail::new(
                    "503 Service Unavailable",
                    "held",
                    format!("the crewmate cannot start work now: {hold:?}"),
                ));
            }
            let cap = store.crewmate_limits(ctx.crewmate_id).queue_cap();
            if hub.crew.runners.queue_len(ctx.crewmate_id) >= cap {
                return Err(Fail::new(
                    "429 Too Many Requests",
                    "queue_full",
                    "the crewmate's queue is full",
                ));
            }
            let crewmate = store
                .load_crewmate(ctx.crewmate_id)
                .map_err(|_| Fail::new("404 Not Found", "not_found", "no such crewmate"))?;
            let mut task = Task::new(format!("agui:{}", ctx.token.id), prompt);
            if let Some(e) = ctx.end_user {
                // A person the owner does not know: a stranger whatever the token's `trusted` says, who may only look
                // (`read_only`), and whose taint follows the task into everything it delegates.
                task.no_auto = true;
                task.run.taint = Some(Taint::no_auto("end_user"));
                task.read_only = true;
                task.author = Some(e.author(ctx.token));
                task.subject = Some(e.subject(ctx.token));
            } else if ctx.token.trusted {
                task.started_by = Some(Origin::Automatic);
            } else {
                // Text from outside: every call is held, as for a stranger's.
                task.no_auto = true;
            }
            let id = task.id.clone();
            store.append_task(ctx.crewmate_id, &task).map_err(|e| {
                Fail::new(
                    "500 Internal Server Error",
                    "internal",
                    format!("append_task: {e}"),
                )
            })?;
            crate::crew::runner::enqueue(hub, store, &crewmate, task);
            hub.broadcast(crate::crew::events::task(ctx.crewmate_id, None));
            audit("start", &id);
            if !ignored.is_empty() {
                hub.crew.audit.record(
                    Some(ctx.crewmate_id),
                    "agui_input_ignored",
                    json!({"token": ctx.token.prefix, "task_id": id, "fields": ignored}),
                );
            }
            Ok((id, 0))
        }
        Plan::Answer { task, value } => {
            let after = last_seq(hub, ctx.crewmate_id, &task);
            let by = ctx.end_user.map(|e| crate::crew::routing::Answered {
                member: e.id.clone(),
                name: e.name.clone(),
                at: crate::crew::notify::now(),
                device: None,
                kind: crate::crew::author::AuthorKind::EndUser,
                via: Some(ctx.token.name.clone()),
            });
            crate::crew::handlers::tasks::action_answer_by(
                hub,
                ctx.crewmate_id.to_string(),
                task.clone(),
                value,
                vec![],
                None,
                &format!("agui:{}", ctx.token.prefix),
                by,
            )
            .map_err(|e| Fail::new("409 Conflict", "conflict", e))?;
            audit("answer", &task);
            Ok((task, after))
        }
    }
}

fn last_seq(hub: &Hub, crewmate: &str, task: &str) -> u64 {
    hub.crew
        .store
        .read_run_events(crewmate, task)
        .0
        .iter()
        .rev()
        .find_map(|l| serde_json::from_str::<Value>(l).ok()?["seq"].as_u64())
        .unwrap_or(0)
}

impl Agui {
    /// One of the token's connections, up to the number of streams it may have open: `None` past it.
    fn take_connection(self: &Arc<Self>, token: &Token) -> Option<Conn> {
        let mut usage = self.usage.lock();
        let u = usage.entry(token.id.clone()).or_default();
        if u.connections >= MAX_STREAMS {
            return None;
        }
        u.connections += 1;
        Some(Conn {
            agui: self.clone(),
            token: token.id.clone(),
        })
    }

    /// Take one of the token's open-stream slots (and, for a run start, one of its hour's starts), and one of the end
    /// user's when the request is for one. The end user's limits come first and are the smaller: the one that is over
    /// is named, and a person over theirs takes nothing from the token that the others need. Given back when the guard
    /// drops.
    fn take_slot(
        self: &Arc<Self>,
        token: &Token,
        user: Option<&EndUser>,
        start: bool,
    ) -> Result<Slot, Over> {
        let mut usage = self.usage.lock();
        // Entries of people who are not using anything are dropped when there are many, so the table is as big as the
        // people in use, not as the people there have ever been.
        if usage.len() > 256 {
            usage.retain(|_, u| {
                u.purge();
                u.connections > 0 || u.streams > 0 || !u.starts.is_empty()
            });
        }
        let ukey = user.map(|u| u.usage_key(token));
        if let Some(k) = &ukey {
            let u = usage.entry(k.clone()).or_default();
            u.purge();
            if u.streams >= token.user_streams() {
                return Err(Over::streams(
                    "end_user_too_many_streams",
                    format!(
                        "limit reached for this end user ({} open streams): the token's other end users are not affected",
                        token.user_streams()
                    ),
                ));
            }
            if start && u.starts.len() >= token.user_runs() {
                return Err(Over::runs(
                    "end_user_too_many_runs",
                    format!(
                        "limit reached for this end user ({} runs an hour): the token's other end users are not affected",
                        token.user_runs()
                    ),
                    u.wait(),
                ));
            }
        }
        let t = usage.entry(token.id.clone()).or_default();
        t.purge();
        if t.streams >= MAX_STREAMS {
            return Err(Over::streams(
                "too_many_streams",
                format!(
                    "limit reached for this token ({MAX_STREAMS} open streams, all its end users together)"
                ),
            ));
        }
        if start && t.starts.len() >= STARTS_PER_HOUR {
            return Err(Over::runs(
                "too_many_runs",
                format!(
                    "limit reached for this token ({STARTS_PER_HOUR} runs an hour, all its end users together)"
                ),
                t.wait(),
            ));
        }
        // Over nothing: take them.
        if start {
            t.starts.push_back(Instant::now());
        }
        t.streams += 1;
        if let Some(k) = &ukey {
            let u = usage.entry(k.clone()).or_default();
            if start {
                u.starts.push_back(Instant::now());
            }
            u.streams += 1;
        }
        Ok(Slot {
            agui: self.clone(),
            token: token.id.clone(),
            user: ukey,
        })
    }
}

/// Why a slot was not given: which limit, in words for the caller, and when to try again.
struct Over {
    code: &'static str,
    message: String,
    retry: u64,
}

impl Over {
    fn streams(code: &'static str, message: String) -> Self {
        Self {
            code,
            message,
            retry: 5,
        }
    }

    fn runs(code: &'static str, message: String, retry: u64) -> Self {
        Self {
            code,
            message,
            retry,
        }
    }
}

impl Usage {
    /// Forget the run starts older than an hour.
    fn purge(&mut self) {
        while self.starts.front().is_some_and(|t| t.elapsed() > HOUR) {
            self.starts.pop_front();
        }
    }

    /// Seconds until the oldest start of the hour is out of it.
    fn wait(&self) -> u64 {
        HOUR.saturating_sub(self.starts.front().map_or(HOUR, Instant::elapsed))
            .as_secs()
            .max(1)
    }
}

/// One of a token's connections, counted from its being known until it ends.
struct Conn {
    agui: Arc<Agui>,
    token: String,
}

impl Drop for Conn {
    fn drop(&mut self) {
        if let Some(u) = self.agui.usage.lock().get_mut(&self.token) {
            u.connections = u.connections.saturating_sub(1);
        }
    }
}

struct Slot {
    agui: Arc<Agui>,
    token: String,
    /// The end user's own usage, when the request was for one.
    user: Option<String>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut usage = self.agui.usage.lock();
        for key in std::iter::once(&self.token).chain(self.user.as_ref()) {
            if let Some(u) = usage.get_mut(key) {
                u.streams = u.streams.saturating_sub(1);
            }
        }
    }
}

// ── the stream ───────────────────────────────────────────────────────────────

/// What the projection reads of the task, from the store.
struct TaskSource<'a> {
    hub: &'a Hub,
    crewmate: &'a str,
    task: &'a str,
    /// Who is reading: a parent run is named only when its crewmate is one the token reaches.
    token: &'a Token,
}

impl Source for TaskSource<'_> {
    fn parent_run(&self) -> Option<String> {
        self.hub
            .crew
            .store
            .task(self.crewmate, self.task)?
            .run
            .parent
            .filter(|p| self.token.reaches(&p.crewmate))
            .map(|p| p.task)
    }

    fn settled(&self) -> Settled {
        let Some(t) = self.hub.crew.store.task(self.crewmate, self.task) else {
            return Settled::default();
        };
        let card = match &t.action {
            Some(action @ (TaskAction::Choose { .. } | TaskAction::Input { .. }))
                if !token_may_answer(self.hub, self.crewmate, self.task, action) =>
            {
                Some(Card::Owner)
            }
            Some(TaskAction::Choose { question, options }) => Some(Card::Choose {
                question: question.clone(),
                options: options.clone(),
            }),
            Some(TaskAction::Input { label, .. }) => Some(Card::Input {
                label: label.clone(),
            }),
            Some(_) => Some(Card::Owner),
            None => (t.state == TaskState::WaitingAction).then_some(Card::Owner),
        };
        Settled {
            usage: t.usage.clone(),
            error: t.error.clone(),
            error_code: t.error_code.clone(),
            card,
        }
    }

    fn scrub(&self, text: &str) -> String {
        self.hub.crew.audit.scrubbed(self.crewmate, text)
    }
}

/// One SSE frame: the event, numbered with the `crew_run` event it came from.
fn frame(seq: u64, e: &Event) -> String {
    format!(
        "id: {seq}\ndata: {}\n\n",
        serde_json::to_string(e).unwrap_or_default()
    )
}

fn terminal(e: &Event) -> bool {
    matches!(e.body, Body::RunFinished { .. } | Body::RunError { .. })
}

async fn stream_task(
    ctx: &Ctx<'_>,
    mut sock: TcpStream,
    task_id: &str,
    after_seq: u64,
    last_event: Option<u64>,
) {
    let hub = ctx.hub;
    let (write, lifetime) = limits();
    // Subscribed before the stored events are read: nothing falls between the two.
    let mut rx = hub.crew.runs.subscribe();
    let mut trx = hub.crew.streams.subscribe();
    let mut pending: VecDeque<Arc<Chunk>> = VecDeque::new();
    let stored: Vec<(u64, Value)> = hub
        .crew
        .store
        .read_run_events(ctx.crewmate_id, task_id)
        .0
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| Some((v["seq"].as_u64()?, v["event"].clone())))
        .collect();
    let src = TaskSource {
        hub,
        crewmate: ctx.crewmate_id,
        task: task_id,
        token: ctx.token,
    };
    // An end user's runs carry the thread that is theirs on this crewmate, not the crewmate's (#1317).
    let mut proj = Projector::new(ctx.crewmate_id, task_id);
    if let Some(e) = ctx.end_user {
        proj.thread(e.thread(ctx.crewmate_id));
    }
    let mut batches: Vec<(u64, Vec<Event>)> = vec![];
    let mut seen = 0u64;
    for (seq, ev) in &stored {
        batches.push((*seq, proj.push(*seq, ev, &src)));
        seen = seen.max(*seq);
    }
    // The reply as far as it is written, for a watcher that joins mid-message: text is never stored, hostd holds it.
    if let Ok(held) = hub.crew.streams.since(hub, ctx.crewmate_id, task_id, None) {
        let mut caught_up = vec![];
        for m in held["messages"].as_array().into_iter().flatten() {
            caught_up.extend(proj.chunk(&Chunk {
                task_id: task_id.to_string(),
                message_id: m["message_id"].as_str().unwrap_or_default().to_string(),
                offset: m["start"].as_u64().unwrap_or(0) as usize,
                text: m["text"].as_str().unwrap_or_default().to_string(),
                after_seq: seen,
                end: m["ended"].as_bool().unwrap_or(false),
            }));
        }
        batches.push((seen, caught_up));
    }
    // What goes out of the replay: an own request's events (after `after_seq`); else the current run, from its start
    // or, with `Last-Event-ID`, from RUN_STARTED and what came after that id.
    let run_start = batches.iter().rposition(|(_, evs)| {
        evs.iter()
            .any(|e| matches!(e.body, Body::RunStarted { .. }))
    });
    let mut out: Vec<(u64, Event)> = vec![];
    if after_seq > 0 {
        for (seq, evs) in &batches {
            if *seq > after_seq {
                out.extend(evs.iter().cloned().map(|e| (*seq, e)));
            }
        }
    } else if let Some(start) = run_start {
        let from = &batches[start..];
        let skip_to = last_event.unwrap_or(0);
        if skip_to > 0 && skip_to >= from[0].0 {
            // The run is already known to the client up to `skip_to`: say which run, then what is new.
            let marker = from[0]
                .1
                .iter()
                .find(|e| matches!(e.body, Body::RunStarted { .. }))
                .cloned();
            if let Some(m) = marker {
                out.push((skip_to, m));
            }
            for (seq, evs) in from {
                if *seq > skip_to {
                    out.extend(
                        evs.iter()
                            .filter(|e| !matches!(e.body, Body::RunStarted { .. }))
                            .cloned()
                            .map(|e| (*seq, e)),
                    );
                }
            }
        } else {
            for (seq, evs) in from {
                out.extend(evs.iter().cloned().map(|e| (*seq, e)));
            }
        }
    }
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nX-Accel-Buffering: no\r\nConnection: close\r\n{}\r\n",
        ctx.cors
    );
    if !put(&mut sock, head.as_bytes(), write).await {
        return;
    }
    let dropped = |reason: &str| {
        hub.crew.audit.record(
            Some(ctx.crewmate_id),
            "agui_stream_dropped",
            json!({"token": ctx.token.prefix, "task_id": task_id, "reason": reason}),
        );
    };
    let mut ended = false;
    for (seq, e) in &out {
        if !live(ctx) {
            dropped("token");
            return;
        }
        if !put(&mut sock, frame(*seq, e).as_bytes(), write).await {
            dropped("write");
            return;
        }
        ended = terminal(e);
    }
    // The run in the replay is over, and the request is not one that waits for the next (an answer or a start asks
    // for the run that follows what it did; a watch of an ended run is complete).
    if ended {
        let _ = sock.shutdown().await;
        return;
    }
    let mut keep_alive = tokio::time::interval(KEEP_ALIVE);
    keep_alive.tick().await;
    let mut check = tokio::time::interval(LIVE_CHECK);
    check.tick().await;
    // A stream does not outlive the longest turn a task may take.
    let ends = tokio::time::sleep(lifetime);
    tokio::pin!(ends);
    let slow = |missed: u64| {
        // Too slow: the stream ends with no terminal event (a truncation, honestly), and says why.
        hub.crew.audit.record(
            Some(ctx.crewmate_id),
            "agui_stream_dropped",
            json!({"token": ctx.token.prefix, "task_id": task_id, "reason": "slow", "missed": missed}),
        );
    };
    loop {
        let (seq, evs) = tokio::select! {
            fed = rx.recv() => {
                let fed = match fed {
                    Ok(f) => f,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        slow(n);
                        return;
                    }
                    Err(_) => return,
                };
                if fed.task_id != task_id || fed.seq <= seen.max(after_seq) {
                    continue;
                }
                // The text written before this event goes before it, what was written after it goes after.
                loop {
                    match trx.try_recv() {
                        Ok(c) if c.task_id == task_id => pending.push_back(c),
                        Ok(_) => {}
                        Err(tokio::sync::broadcast::error::TryRecvError::Lagged(n)) => {
                            slow(n);
                            return;
                        }
                        Err(_) => break,
                    }
                }
                let mut evs = release(&mut pending, &mut proj, fed.seq - 1);
                evs.extend(proj.push(fed.seq, &fed.event, &src));
                seen = fed.seq;
                evs.extend(release(&mut pending, &mut proj, seen));
                (fed.seq, evs)
            }
            c = trx.recv() => {
                let c = match c {
                    Ok(c) => c,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        slow(n);
                        return;
                    }
                    Err(_) => return,
                };
                if c.task_id != task_id {
                    continue;
                }
                // A chunk written after an event this loop has not taken yet waits for it.
                pending.push_back(c);
                (seen, release(&mut pending, &mut proj, seen))
            }
            _ = check.tick() => {
                if !live(ctx) {
                    dropped("token");
                    return;
                }
                continue;
            }
            _ = keep_alive.tick() => {
                if !put(&mut sock, b": keep-alive\n\n", write).await {
                    dropped("write");
                    return;
                }
                continue;
            }
            _ = &mut ends => {
                dropped("lifetime");
                return;
            }
        };
        for e in &evs {
            // A token revoked meanwhile gets no further event.
            if !live(ctx) {
                dropped("token");
                return;
            }
            if !put(&mut sock, frame(seq, e).as_bytes(), write).await {
                dropped("write");
                return;
            }
            if terminal(e) {
                let _ = sock.shutdown().await;
                return;
            }
        }
    }
}

/// The chunks at the head of `pending` that were written at or before event `upto`, projected.
fn release(pending: &mut VecDeque<Arc<Chunk>>, proj: &mut Projector, upto: u64) -> Vec<Event> {
    let mut out = vec![];
    while pending.front().is_some_and(|c| c.after_seq <= upto) {
        if let Some(c) = pending.pop_front() {
            out.extend(proj.chunk(&c));
        }
    }
    out
}

/// Whether the stream's token still opens anything.
fn live(ctx: &Ctx<'_>) -> bool {
    ctx.agui.tokens.live(&ctx.token.id, crate::crew::now_s())
}

/// A write that gives up: a client that stops reading holds nothing for longer than `deadline`.
async fn put(sock: &mut TcpStream, bytes: &[u8], deadline: Duration) -> bool {
    matches!(
        tokio::time::timeout(deadline, sock.write_all(bytes)).await,
        Ok(Ok(()))
    )
}

/// Who a connection counts as: an IPv4 address by itself, an IPv6 one by its /64 (a host holds a whole /64 and can
/// rotate through it, so the address alone would be no limit).
fn source_of(ip: std::net::IpAddr) -> std::net::IpAddr {
    match ip.to_canonical() {
        std::net::IpAddr::V6(v6) => {
            std::net::IpAddr::V6((u128::from(v6) & (u128::MAX << 64)).into())
        }
        v4 => v4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> std::net::IpAddr {
        s.parse().unwrap()
    }

    // Callers with no token cannot keep a real client out by churning connections: one source holds at most a few of
    // the places for connections that have not said who they are, whatever the pace, so another source always gets in.
    #[tokio::test]
    async fn one_source_cannot_keep_another_out_of_the_unauthenticated_places() {
        let dir = tempfile::tempdir().unwrap();
        let agui = Arc::new(Agui::new(dir.path()));
        let mut mine = vec![];
        for _ in 0..500 {
            // As fast as it can open them, with no pause for any age.
            mine.push(agui.arrive(ip("203.0.113.9")));
        }
        let held = agui.unauthenticated.lock().len();
        assert!(held <= 4, "one source holds {held} places");
        // Another source arrives in the middle of the flood, and is served (not turned away).
        let other = agui.arrive(ip("198.51.100.7"));
        assert!(
            agui.unauthenticated
                .lock()
                .iter()
                .any(|(id, _, _)| *id == other.id),
            "another source was turned away"
        );
        // A flood from many sources still never exceeds the total.
        let mut many = vec![];
        for i in 0..200u32 {
            many.push(agui.arrive(std::net::IpAddr::from([10, 0, (i >> 8) as u8, i as u8])));
        }
        assert!(agui.unauthenticated.lock().len() <= MAX_UNAUTHENTICATED);
        // And a newcomer is always let in, the oldest of its own source or of all making room.
        let last = agui.arrive(ip("192.0.2.1"));
        assert!(
            agui.unauthenticated
                .lock()
                .iter()
                .any(|(id, _, _)| *id == last.id)
        );
    }

    // A host has a whole /64 of IPv6 addresses: rotating through them does not get it more places.
    #[tokio::test]
    async fn rotating_addresses_of_one_ipv6_network_hold_the_places_of_one_source() {
        let dir = tempfile::tempdir().unwrap();
        let agui = Arc::new(Agui::new(dir.path()));
        let mut held = vec![];
        for i in 0..500u16 {
            held.push(agui.arrive(ip(&format!("2001:db8:1:2::{i:x}"))));
        }
        let places = agui.unauthenticated.lock().len();
        assert!(places <= 4, "one /64 holds {places} places");
        // Another network is served, and an IPv4 address is still told apart exactly.
        let other = agui.arrive(ip("2001:db8:1:3::1"));
        let v4 = agui.arrive(ip("192.0.2.9"));
        let q = agui.unauthenticated.lock();
        assert!(
            q.iter().any(|(id, _, _)| *id == other.id) && q.iter().any(|(id, _, _)| *id == v4.id)
        );
    }

    fn user(n: u32) -> EndUser {
        EndUser {
            id: format!("u{n}"),
            name: format!("P{n}"),
        }
    }

    fn app(agui: &Agui, name: &str, grant: super::super::tokens::Grant) -> Token {
        agui.tokens
            .create(name, vec![Scope::Act], vec!["*".into()], grant, None, 0)
            .unwrap()
            .0
    }

    // The token's own limit binds all its people together and says it is the token's.
    #[tokio::test]
    async fn the_tokens_limit_binds_every_end_user_together_and_names_the_token() {
        use super::super::tokens::Grant;
        let dir = tempfile::tempdir().unwrap();
        let agui = Arc::new(Agui::new(dir.path()));
        let token = app(
            &agui,
            "Koatla",
            Grant {
                end_users: true,
                end_user_streams: Some(MAX_STREAMS),
                ..Grant::default()
            },
        );
        let people: Vec<_> = (0..8).map(user).collect();
        let held: Vec<_> = people[..MAX_STREAMS]
            .iter()
            .map(|p| agui.take_slot(&token, Some(p), true).ok().unwrap())
            .collect();
        let over = agui
            .take_slot(&token, Some(&people[MAX_STREAMS]), true)
            .err()
            .unwrap();
        assert_eq!(over.code, "too_many_streams");
        assert!(
            over.message.contains("this token") && over.message.contains("all its end users"),
            "{}",
            over.message
        );
        // The refusal took nothing from the person it refused.
        drop(held);
        assert!(
            agui.take_slot(&token, Some(&people[MAX_STREAMS]), true)
                .is_ok()
        );
    }

    // A person's own limit is named as theirs, takes nothing from the token, and giving a place back gives it to both.
    #[tokio::test]
    async fn an_end_users_limit_is_named_theirs_and_leaves_the_others_their_places() {
        use super::super::tokens::{END_USER_STREAMS, Grant};
        let dir = tempfile::tempdir().unwrap();
        let agui = Arc::new(Agui::new(dir.path()));
        let token = app(
            &agui,
            "Koatla",
            Grant {
                end_users: true,
                ..Grant::default()
            },
        );
        let (eduardo, maria) = (user(1), user(2));
        let mut mine: Vec<_> = (0..END_USER_STREAMS)
            .map(|_| agui.take_slot(&token, Some(&eduardo), false).ok().unwrap())
            .collect();
        let over = agui.take_slot(&token, Some(&eduardo), false).err().unwrap();
        assert_eq!(over.code, "end_user_too_many_streams");
        assert!(over.message.contains("this end user"), "{}", over.message);
        // The token has places left for the others: the refusal took none.
        let _hers: Vec<_> = (0..MAX_STREAMS - END_USER_STREAMS)
            .map(|_| agui.take_slot(&token, Some(&maria), false).ok().unwrap())
            .collect();
        // The token is full now (Eduardo's two and Maria's two). Giving one of Eduardo's back gives a place to him and to the
        // token, and the place is his to take again: the refusal that follows is his own limit's, not the token's.
        mine.pop();
        let again = agui.take_slot(&token, Some(&eduardo), false).ok().unwrap();
        let over = agui.take_slot(&token, Some(&eduardo), false).err().unwrap();
        assert_eq!(over.code, "end_user_too_many_streams", "{}", over.message);
        // With the token full, a third person is refused as the token's.
        let over = agui.take_slot(&token, Some(&user(3)), false).err().unwrap();
        assert_eq!(over.code, "too_many_streams");
        drop((again, mine));
    }

    // Runs an hour: the person's own count is theirs, and a run refused for the person is not counted against the token.
    #[tokio::test]
    async fn an_end_users_runs_an_hour_are_counted_apart_from_the_tokens() {
        use super::super::tokens::Grant;
        let dir = tempfile::tempdir().unwrap();
        let agui = Arc::new(Agui::new(dir.path()));
        let token = app(
            &agui,
            "Koatla",
            Grant {
                end_users: true,
                end_user_runs: Some(2),
                ..Grant::default()
            },
        );
        let (a, b) = (user(1), user(2));
        for _ in 0..2 {
            drop(agui.take_slot(&token, Some(&a), true).ok().unwrap());
        }
        let over = agui.take_slot(&token, Some(&a), true).err().unwrap();
        assert_eq!(over.code, "end_user_too_many_runs");
        assert!(over.retry > 0 && over.retry <= 3600);
        // Watching is not a run start: it still goes through.
        assert!(agui.take_slot(&token, Some(&a), false).is_ok());
        // Maria's two are hers; the token has counted four starts, two refused for Eduardo not among them.
        for _ in 0..2 {
            drop(agui.take_slot(&token, Some(&b), true).ok().unwrap());
        }
        let u = agui.usage.lock();
        assert_eq!(u.get(&token.id).unwrap().starts.len(), 4);
    }
}
