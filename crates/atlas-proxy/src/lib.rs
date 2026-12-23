//! `atlas proxy` (#874): one listener per machine that maps a request's `Host` to the port of the right service in
//! the right checkout. The routes come from the runners (`atlas_core::proxy::Routes`), read on every request, so a
//! service that starts, moves or stops is served (or not) at once. HTTP/1.1 with WebSocket upgrades; loopback only.
//!
//! Every response the proxy writes itself is JSON with a stable `error` code, `x-atlas-proxy: 1` and the next step,
//! so an agent can tell "the proxy could not reach api" from an answer of api itself.

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use atlas_core::proxy::{Route, Routes};
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

mod access;
mod facts;
pub mod tls;

type Body = BoxBody<Bytes, hyper::Error>;

/// The port tried when 80 is taken or needs privileges. Outside the `port: auto` range (20000-29999).
pub const FALLBACK_PORT: u16 = 7980;
/// The dashboard of every live route.
pub const DASHBOARD_HOST: &str = "atlas.localhost";
/// Requests that went through this many Atlas proxies are a loop (a dev server proxying back to its own name).
const MAX_HOPS: u32 = 5;
const HOPS: &str = "x-atlas-hops";

/// Bind the first of `ports` that loopback lets us have: `127.0.0.1`, plus `::1` when the machine has IPv6.
/// Returns the listeners and the port. Never binds a non-loopback address: only [`bind_lan`] does, for `--lan`.
pub fn bind(ports: &[u16]) -> io::Result<(Vec<std::net::TcpListener>, u16)> {
    bind_on(Ipv4Addr::LOCALHOST, ports)
}

/// [`bind`] for `atlas proxy start --lan` (#882): IPv4 on every interface, so devices on the network reach the proxy,
/// plus `::1`. Only the http port: https stays on loopback, since a phone does not trust the local CA.
pub fn bind_lan(ports: &[u16]) -> io::Result<(Vec<std::net::TcpListener>, u16)> {
    bind_on(Ipv4Addr::UNSPECIFIED, ports)
}

fn bind_on(v4_addr: Ipv4Addr, ports: &[u16]) -> io::Result<(Vec<std::net::TcpListener>, u16)> {
    let mut last = io::Error::new(io::ErrorKind::InvalidInput, "no port to try");
    for &port in ports {
        let v4 = match std::net::TcpListener::bind((v4_addr, port)) {
            Ok(l) => l,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let port = v4.local_addr()?.port();
        let mut out = vec![v4];
        match std::net::TcpListener::bind((Ipv6Addr::LOCALHOST, port)) {
            Ok(v6) => out.push(v6),
            Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
                last = e;
                continue;
            }
            // No IPv6 on this machine: IPv4 loopback is enough.
            Err(_) => {}
        }
        for l in &out {
            l.set_nonblocking(true)?;
        }
        return Ok((out, port));
    }
    Err(last)
}

/// Starts a service of a route marked `on_request` that the run has not started: `(checkout root, service)`. `Err` is
/// why it could not ask (the run is gone), shown in the 502.
pub type Starter = Arc<
    dyn Fn(PathBuf, String) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
        + Send
        + Sync,
>;

/// How the proxy behaves over time.
#[derive(Clone)]
pub struct Settings {
    /// Return once no live route has existed for this long (counted from the start, so the runner that launched
    /// the proxy has time to publish): a proxy nobody uses never lingers. `None`: serve until the process ends.
    pub idle: Option<std::time::Duration>,
    /// How long a request waits to be connected to a service that is `starting` (a restart, a hot reload) before it
    /// gets a 502. It bounds the ask to start one and every connect.
    pub hold: std::time::Duration,
    /// How long a connected service may take to begin its answer before the request gets a 504, counted while it is
    /// the service's turn, not while the client uploads. Only the answer's head is bounded: a body that streams, a
    /// WebSocket or an event stream is never cut.
    pub response: std::time::Duration,
    /// Starts `autostart: on_request` services (`atlas proxy` asks the run's control socket). `None`: such a request
    /// is answered like any service that is not running.
    pub start: Option<Starter>,
    /// HTTPS (#875): how the TLS listeners passed to [`serve`] answer, and where plain requests are redirected once the
    /// CA is trusted.
    pub tls: Option<Tls>,
    /// `--lan` (#882): also answer each route's `.local` name ([`atlas_core::proxy::lan_name`]) for devices on the
    /// network. `false`: a `.local` name is refused like any other name that is not `.localhost`.
    pub lan: bool,
}

/// The HTTPS side of the proxy.
#[derive(Clone)]
pub struct Tls {
    pub config: Arc<rustls::ServerConfig>,
    /// The port the TLS listeners are on (443 when the OS allowed it).
    pub port: u16,
    /// `~/.atlas/proxy`: a browser's plain request is redirected to https only while the CA there is trusted.
    pub dir: PathBuf,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            idle: None,
            hold: HOLD,
            response: RESPONSE,
            start: None,
            tls: None,
            lan: false,
        }
    }
}

/// How long a request waits for a starting service by default.
pub const HOLD: std::time::Duration = std::time::Duration::from_secs(30);
/// How long a service may take to begin its answer by default. Minutes, not seconds: a cold compile, a debugger
/// breakpoint, a long model call or a big export are alive and take that long.
pub const RESPONSE: std::time::Duration = std::time::Duration::from_secs(600);
/// How long a request retries a service in any other state: a restart passes through `stopped` for an instant.
const GRACE: std::time::Duration = std::time::Duration::from_secs(1);
/// How long the first connect to a service's loopback port waits. A listening port answers in microseconds, but on
/// Windows a refused one takes ~2 s (the TCP stack retries the SYN on RST), and the proxy must know the port is down
/// to ask the run to start the service (#1170).
const CONNECT_FIRST: std::time::Duration = std::time::Duration::from_millis(250);
/// How long each later connect waits, at most (and never past what is left of the hold). A service that has bound its
/// port and does not listen yet (python's `http.server` looks the host name up in between, which took 35 s on a
/// macOS CI runner) leaves the SYN unanswered on macOS, and a connect with no limit then waits for the OS's own
/// give-up (seconds to over a minute on macOS, about two minutes on Linux), which can end far past the hold. A cut
/// connect is retried with a fresh SYN, which is answered the moment the service listens. Above the ~2 s a refusal
/// takes on Windows, so that one is still seen as a refusal.
const CONNECT_RETRY: std::time::Duration = std::time::Duration::from_secs(3);
/// Log lines a failure explains itself with.
const LAST_LINES: usize = 20;

/// Serve `listeners` (plain http) and `tls_listeners` (https, with `settings.tls`), routing through `routes`.
pub async fn serve(
    listeners: Vec<std::net::TcpListener>,
    tls_listeners: Vec<std::net::TcpListener>,
    routes: Routes,
    port: u16,
    settings: Settings,
) -> io::Result<()> {
    let idle = settings.idle;
    let acceptor = settings
        .tls
        .as_ref()
        .map(|t| tokio_rustls::TlsAcceptor::from(t.config.clone()));
    let ctx = Arc::new(Ctx {
        routes,
        port,
        hold: settings.hold,
        response: settings.response,
        start: settings.start,
        asked: Mutex::new(HashMap::new()),
        tls: settings.tls,
        lan: settings.lan,
    });
    let mut tasks = tokio::task::JoinSet::new();
    for l in listeners {
        let l = TcpListener::from_std(l)?;
        let ctx = ctx.clone();
        tasks.spawn(async move { accept_loop(l, ctx).await });
    }
    if let Some(acceptor) = acceptor {
        for l in tls_listeners {
            let l = TcpListener::from_std(l)?;
            let (ctx, acceptor) = (ctx.clone(), acceptor.clone());
            tasks.spawn(async move { accept_tls_loop(l, acceptor, ctx).await });
        }
    }
    if let Some(idle) = idle {
        let ctx = ctx.clone();
        tasks.spawn(async move {
            let tick = (idle / 4).clamp(
                std::time::Duration::from_millis(50),
                std::time::Duration::from_secs(5),
            );
            let mut used_at = std::time::Instant::now();
            loop {
                tokio::time::sleep(tick).await;
                if ctx.routes.live().is_ok_and(|r| !r.is_empty()) {
                    used_at = std::time::Instant::now();
                } else if used_at.elapsed() >= idle {
                    return Ok(());
                }
            }
        });
    }
    // The first task to end ends the proxy: the idle watcher, or a listener that failed.
    match tasks.join_next().await {
        Some(r) => r.map_err(io::Error::other)?,
        None => Ok(()),
    }
}

struct Ctx {
    routes: Routes,
    port: u16,
    hold: std::time::Duration,
    response: std::time::Duration,
    start: Option<Starter>,
    /// When each on-request service was last asked to start. A start is a restart for the run, so the requests of
    /// one page load must ask once, not once each; the others wait for the same start.
    asked: Mutex<HashMap<(PathBuf, String), Instant>>,
    tls: Option<Tls>,
    lan: bool,
}

impl Ctx {
    /// Ask the run to start `route`'s service unless this proxy asked within the hold. `Ok(true)`: a start is under
    /// way (asked now or a moment ago), so the request waits for it like for a `starting` service.
    async fn start_on_request(
        &self,
        route: &Route,
        within: std::time::Duration,
    ) -> Result<bool, String> {
        let Some(start) = &self.start else {
            return Ok(false);
        };
        let key = (route.root.clone(), route.service.clone());
        {
            let mut asked = self
                .asked
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if asked.get(&key).is_some_and(|t| t.elapsed() < self.hold) {
                return Ok(true);
            }
            asked.insert(key.clone(), Instant::now());
        }
        // The run answers on its own clock (35 s at most); a run that is stuck must not hold the request past `within`.
        let asked = tokio::time::timeout(within, start(key.0, key.1))
            .await
            .unwrap_or_else(|_| {
                Err(format!(
                    "the run did not answer the ask to start {} within {within:?}",
                    route.service
                ))
            });
        match asked {
            Ok(()) => Ok(true),
            Err(e) => {
                // A failed ask is not a start under way: the next request asks again.
                self.asked
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&(route.root.clone(), route.service.clone()));
                Err(e)
            }
        }
    }
}

async fn accept_loop(listener: TcpListener, ctx: Arc<Ctx>) -> io::Result<()> {
    loop {
        let (stream, peer) = listener.accept().await?;
        let ctx = ctx.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req| {
                let ctx = ctx.clone();
                async move { Ok::<_, Infallible>(handle(req, peer, &ctx, false).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .preserve_header_case(true)
                .serve_connection(TokioIo::new(stream), svc)
                .with_upgrades()
                .await;
        });
    }
}

/// HTTPS: the TLS handshake (certificate by SNI), then HTTP/2 or HTTP/1.1 as the client chose (ALPN). WebSockets go
/// over HTTP/1.1: the proxy never offers them over HTTP/2, so browsers open a HTTP/1.1 connection for them.
async fn accept_tls_loop(
    listener: TcpListener,
    acceptor: tokio_rustls::TlsAcceptor,
    ctx: Arc<Ctx>,
) -> io::Result<()> {
    loop {
        let (stream, peer) = listener.accept().await?;
        let (ctx, acceptor) = (ctx.clone(), acceptor.clone());
        tokio::spawn(async move {
            let Ok(stream) = acceptor.accept(stream).await else {
                return;
            };
            let svc = hyper::service::service_fn(move |req| {
                let ctx = ctx.clone();
                async move { Ok::<_, Infallible>(handle(req, peer, &ctx, true).await) }
            });
            let _ =
                hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
                    .serve_connection_with_upgrades(TokioIo::new(stream), svc)
                    .await;
        });
    }
}

/// One request. A browser's page load (`text/html` in `Accept`) gets the proxy's own error answers as a page.
async fn handle(
    req: Request<Incoming>,
    peer: SocketAddr,
    ctx: &Ctx,
    secure: bool,
) -> Response<Body> {
    let html = wants_html(req.headers());
    let resp = answer(req, peer, ctx, secure).await;
    if html {
        as_page(resp, ctx.port).await
    } else {
        resp
    }
}

/// The proxy's own JSON error (`x-atlas-proxy`) as a page: the same JSON, readable, with the names it lists as links (a
/// `404` lists what is served). Data only, like the dashboard: nothing to translate. Any other answer passes as it is.
async fn as_page(resp: Response<Body>, port: u16) -> Response<Body> {
    let own_json = resp.headers().contains_key("x-atlas-proxy")
        && resp
            .headers()
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    if !own_json || resp.status().is_success() {
        return resp;
    }
    let status = resp.status();
    // The proxy's own bodies are in-memory `Full` bodies: collecting them cannot fail.
    let bytes = resp
        .into_body()
        .collect()
        .await
        .map(|c| c.to_bytes())
        .unwrap_or_default();
    let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let base = atlas_core::proxy::State {
        port,
        ..Default::default()
    };
    let links: String = v["served"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(|h| {
            let url = esc(&base.url(h));
            format!("<li><a href=\"{url}\">{url}</a></li>")
        })
        .collect();
    let code = esc(v["error"].as_str().unwrap_or_default());
    let pretty = esc(&serde_json::to_string_pretty(&v).unwrap_or_default());
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>{} {code}</title>\
         <style>body{{font:14px system-ui;margin:2rem}}pre{{white-space:pre-wrap}}</style>\
         <h1>{} {code}</h1><ul>{links}</ul><pre>{pretty}</pre>",
        status.as_u16(),
        status.as_u16()
    );
    proxy_response(
        status,
        "text/html; charset=utf-8",
        Full::new(Bytes::from(page)).map_err(|n| match n {}).boxed(),
    )
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

async fn answer(
    mut req: Request<Incoming>,
    peer: SocketAddr,
    ctx: &Ctx,
    secure: bool,
) -> Response<Body> {
    // HTTP/2 names the host in `:authority`, not in a `Host` header.
    let Some(host_header) = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(str::to_string)
        .or_else(|| req.uri().authority().map(|a| a.as_str().to_string()))
    else {
        return error(
            StatusCode::BAD_REQUEST,
            "missing_host",
            "",
            "the request has no Host header",
            None,
        );
    };
    let host = host_header
        .rsplit_once(':')
        .filter(|(_, p)| p.chars().all(|c| c.is_ascii_digit()))
        .map_or(host_header.as_str(), |(h, _)| h)
        .trim_end_matches('.')
        .to_ascii_lowercase();
    // A device on the network asks for `<name>.local`, served only with `--lan`.
    let from_lan = ctx.lan && host.ends_with(".local");
    if host != "localhost" && !host.ends_with(".localhost") && !from_lan {
        return error(
            StatusCode::MISDIRECTED_REQUEST,
            "misdirected_request",
            &host,
            "the Atlas proxy only serves *.localhost names (and *.local ones when started with --lan)",
            None,
        );
    }
    let hops: u32 = req
        .headers()
        .get(HOPS)
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .unwrap_or(0);
    if hops >= MAX_HOPS {
        return error(
            StatusCode::LOOP_DETECTED,
            "loop_detected",
            &host,
            "this request came back through the Atlas proxy again and again: a dev server proxies to its own name",
            Some(
                "set changeOrigin: true (Vite, webpack-dev-server) on the dev server's proxy so it rewrites Host",
            ),
        );
    }
    let routes = match ctx.routes.live() {
        Ok(r) => r,
        Err(e) => {
            return error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "routes_unreadable",
                &host,
                &e.to_string(),
                None,
            );
        }
    };
    let matching: Vec<&Route> = routes
        .iter()
        .filter(|r| {
            r.hostname == host
                || (from_lan && atlas_core::proxy::lan_name(&r.hostname).as_deref() == Some(&host))
        })
        .collect();
    // Hostnames are unique; two only share a `.local` name, and then neither is the one the device meant for sure.
    if matching.len() > 1 {
        let names: Vec<&str> = matching.iter().map(|r| r.hostname.as_str()).collect();
        return error(
            StatusCode::CONFLICT,
            "ambiguous_name",
            &host,
            &format!("{host} is the .local name of {}", names.join(" and ")),
            Some(
                "rename one of the services (`host:` in atlas.yaml) so their names differ by more than punctuation",
            ),
        );
    }
    let Some(route) = matching.first().map(|r| (*r).clone()) else {
        if host == DASHBOARD_HOST {
            return dashboard(&routes, ctx.port, wants_html(req.headers()));
        }
        let served: Vec<&str> = routes.iter().map(|r| r.hostname.as_str()).collect();
        return proxy_response(
            StatusCode::NOT_FOUND,
            "application/json",
            json_body(serde_json::json!({
                "error": "not_found",
                "host": host,
                "message": "no running atlas dev serves this name",
                "next": "start the project with atlas dev, or open atlas.localhost for every name served now",
                "served": served,
            })),
        );
    };
    // Never to https from the network: a phone does not trust the local CA, and https listens on loopback only.
    if !secure
        && !from_lan
        && let Some(to) = https_redirect(&req, &host, ctx)
    {
        return to;
    }
    let (method, path) = (req.method().to_string(), req.uri().path().to_string());
    let began = Instant::now();
    // The dev server gets its `.localhost` name, which a host allowlist already admits (Vite's default does); the
    // `.local` one the device typed stays in `x-forwarded-host`.
    if from_lan {
        set(req.headers_mut(), "host", &route.hostname);
    }
    let in_use = access::InUse::new(route.root.clone(), route.service.clone());
    let resp = forward(req, peer, &host_header, &route, hops, ctx, secure).await;
    access::record(
        &route.root,
        &route.service,
        &method,
        &path,
        resp.status().as_u16(),
        began.elapsed(),
    );
    resp.map(|body| {
        Streaming {
            body,
            _in_use: in_use,
        }
        .boxed()
    })
}

/// A browser's page load over http (`Upgrade-Insecure-Requests: 1` on a GET) goes to https once the CA is trusted.
/// Programs (curl, agents, `fetch`) send no such header and keep their http answer.
fn https_redirect(req: &Request<Incoming>, host: &str, ctx: &Ctx) -> Option<Response<Body>> {
    let tls = ctx.tls.as_ref()?;
    let wants = req.method() == hyper::Method::GET
        && req
            .headers()
            .get("upgrade-insecure-requests")
            .is_some_and(|v| v.as_bytes() == b"1");
    if !wants || !atlas_core::proxy::ca_trusted(&tls.dir) {
        return None;
    }
    let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
    let to = match tls.port {
        443 => format!("https://{host}{path}"),
        p => format!("https://{host}:{p}{path}"),
    };
    let mut resp = proxy_response(
        StatusCode::PERMANENT_REDIRECT,
        "text/plain; charset=utf-8",
        Full::new(Bytes::from(to.clone()))
            .map_err(|n| match n {})
            .boxed(),
    );
    resp.headers_mut()
        .insert(header::LOCATION, HeaderValue::from_str(&to).ok()?);
    Some(resp)
}

async fn forward(
    mut req: Request<Incoming>,
    peer: SocketAddr,
    host_header: &str,
    route: &Route,
    hops: u32,
    ctx: &Ctx,
    secure: bool,
) -> Response<Body> {
    let proxy_port = match (&ctx.tls, secure) {
        (Some(t), true) => t.port,
        _ => ctx.port,
    };
    let upgrade = is_upgrade(req.headers());
    let client_upgrade = upgrade.then(|| hyper::upgrade::on(&mut req));
    let stream = match connect_held(route, ctx).await {
        Ok(s) => s,
        Err(e) => return unreachable(route, &e.to_string()),
    };
    let (mut sender, conn) = match hyper::client::conn::http1::Builder::new()
        .preserve_header_case(true)
        .handshake(TokioIo::new(stream))
        .await
    {
        Ok(x) => x,
        Err(e) => return unreachable(route, &e.to_string()),
    };
    tokio::spawn(conn.with_upgrades());

    let path = req
        .uri()
        .path_and_query()
        .map_or("/".to_string(), |p| p.as_str().to_string());
    let (mut parts, body) = req.into_parts();
    parts.uri = match path.parse() {
        Ok(u) => u,
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                "bad_uri",
                &route.hostname,
                "unparsable request path",
                None,
            );
        }
    };
    strip_hop_by_hop(&mut parts.headers, upgrade);
    // An HTTP/2 request names its host in `:authority`; the HTTP/1.1 backend needs a `Host`.
    if !parts.headers.contains_key(header::HOST) {
        set(&mut parts.headers, "host", host_header);
    }
    set(
        &mut parts.headers,
        "x-forwarded-for",
        &peer.ip().to_string(),
    );
    set(&mut parts.headers, "x-forwarded-host", host_header);
    set(
        &mut parts.headers,
        "x-forwarded-proto",
        if secure { "https" } else { "http" },
    );
    set(
        &mut parts.headers,
        "x-forwarded-port",
        &proxy_port.to_string(),
    );
    set(&mut parts.headers, HOPS, &(hops + 1).to_string());

    // Connected, the service has `response` to begin its answer each time it is its turn: a slow but alive one (a cold
    // compile, a breakpoint) is not cut at the hold. A client that goes away drops this future and a service that
    // closes fails `send_request`, so neither waits for it. What follows the head (a stream, an upgrade) is unbounded.
    let (turn, service_turn) = watch::channel(Some(tokio::time::Instant::now()));
    let body = Watched { body, turn };
    let mut resp = tokio::select! {
        r = sender.send_request(Request::from_parts(parts, body)) => match r {
            Ok(r) => r,
            Err(e) => return unreachable(route, &e.to_string()),
        },
        () = silent_for(service_turn, ctx.response) => return no_answer(route, ctx.response),
    };
    if resp.status() == StatusCode::SWITCHING_PROTOCOLS
        && let Some(client_upgrade) = client_upgrade
    {
        let backend_upgrade = hyper::upgrade::on(&mut resp);
        // An open socket (HMR) is a page in use for as long as it lives.
        let in_use = access::InUse::new(route.root.clone(), route.service.clone());
        tokio::spawn(async move {
            let _in_use = in_use;
            if let (Ok(client), Ok(backend)) = tokio::join!(client_upgrade, backend_upgrade) {
                let (mut client, mut backend) = (TokioIo::new(client), TokioIo::new(backend));
                let _ = tokio::io::copy_bidirectional(&mut client, &mut backend).await;
            }
        });
        let (parts, _) = resp.into_parts();
        return Response::from_parts(
            parts,
            Full::new(Bytes::new()).map_err(|n| match n {}).boxed(),
        );
    }
    let (mut parts, body) = resp.into_parts();
    strip_hop_by_hop(&mut parts.headers, false);
    rewrite_location(&mut parts.headers, route.port, host_header, secure);
    Response::from_parts(parts, body.boxed())
}

/// Connect, waiting while the service is `starting` (up to `hold`) or for a short grace in any other state, so a
/// request made during a restart reaches the new process instead of failing. The grace counts from the last change
/// of state the run reported: a service that turns `running` right after a connect was refused has not been given
/// its chance yet, however long the request had already waited. A route marked `on_request` whose
/// service the run has not started (`stopped`) is started first, and the request waits for it.
async fn connect_held(route: &Route, ctx: &Ctx) -> io::Result<TcpStream> {
    connect_waiting(route, ctx, || {
        facts::state(&route.root, &route.service).map(|(s, _)| s)
    })
    .await
}

/// [`connect_held`] reading the service's state through `state`, so a test decides what the run reports and when.
async fn connect_waiting(
    route: &Route,
    ctx: &Ctx,
    mut state: impl FnMut() -> Option<String>,
) -> io::Result<TcpStream> {
    let started = Instant::now();
    let mut waking = false;
    let mut limit = CONNECT_FIRST;
    let (mut seen, mut changed) = (None, started);
    loop {
        match connect(route.port, limit).await {
            Ok(s) => return Ok(s),
            Err(e) => {
                let state = state();
                if seen.as_ref() != Some(&state) {
                    changed = Instant::now();
                    seen = Some(state.clone());
                }
                // Only `stopped`: a service someone stopped (`disabled`) or that crashed (`failed`) stays down.
                if route.on_request && !waking && state.as_deref() == Some("stopped") {
                    waking = ctx
                        .start_on_request(route, ctx.hold.saturating_sub(started.elapsed()))
                        .await
                        .map_err(io::Error::other)?;
                }
                let starting = waking || state.as_deref() == Some("starting");
                let waited = if starting {
                    started.elapsed() >= ctx.hold
                } else {
                    // A service that keeps changing state cannot hold a request past `hold` either.
                    changed.elapsed() >= GRACE || started.elapsed() >= ctx.hold
                };
                if waited {
                    return Err(e);
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                limit = CONNECT_RETRY.min(ctx.hold.saturating_sub(started.elapsed()));
            }
        }
    }
}

/// Connect to `127.0.0.1` and `::1` at once (a refusal on Windows is slow per address, so one after the other adds
/// up), each for at most `limit`: the first to answer wins. A service that listens only on `::1`
/// (a dev server bound to `localhost` on macOS) is reached too. Both failing is the IPv4 error.
async fn connect(port: u16, limit: std::time::Duration) -> io::Result<TcpStream> {
    let one = |ip: IpAddr| async move {
        tokio::time::timeout(limit, TcpStream::connect((ip, port)))
            .await
            .unwrap_or_else(|_| {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("the connection was not accepted within {limit:?}"),
                ))
            })
    };
    let (mut v4, mut v6) = (
        std::pin::pin!(one(Ipv4Addr::LOCALHOST.into())),
        std::pin::pin!(one(Ipv6Addr::LOCALHOST.into())),
    );
    let (mut e4, mut e6) = (None, None);
    loop {
        tokio::select! {
            r = &mut v4, if e4.is_none() => match r {
                Ok(s) => return Ok(s),
                Err(e) => e4 = Some(e),
            },
            r = &mut v6, if e6.is_none() => match r {
                Ok(s) => return Ok(s),
                Err(e) => e6 = Some(e),
            },
        }
        if e4.is_some() && e6.is_some() {
            return Err(e4.take().expect("checked"));
        }
    }
}

/// The 502 for a service that did not answer, with what the run knows: its state, last exit, last log lines and
/// the step that fixes it.
fn unreachable(route: &Route, cause: &str) -> Response<Body> {
    not_answering(
        route,
        StatusCode::BAD_GATEWAY,
        "bad_gateway",
        format!(
            "{} is not answering on port {}: {cause}",
            route.service, route.port
        ),
    )
}

/// The 504 for a service that took the request and sent no answer within `waited` (#1284).
fn no_answer(route: &Route, waited: std::time::Duration) -> Response<Body> {
    not_answering(
        route,
        StatusCode::GATEWAY_TIMEOUT,
        "gateway_timeout",
        format!(
            "{} took the request on port {} and sent no answer within {waited:.0?}",
            route.service, route.port
        ),
    )
}

fn not_answering(route: &Route, status: StatusCode, code: &str, message: String) -> Response<Body> {
    let (state, exit_code) = match facts::state(&route.root, &route.service) {
        Some((s, e)) => (Some(s), e),
        None => (None, None),
    };
    proxy_response(
        status,
        "application/json",
        json_body(serde_json::json!({
            "error": code,
            "host": route.hostname,
            "service": route.service,
            "port": route.port,
            "state": state,
            "exit_code": exit_code,
            "message": message,
            "last_lines": facts::last_lines(&route.root, &route.service, LAST_LINES),
            "next": facts::next_step(&route.service, state.as_deref()),
        })),
    )
}

/// A request body that says whose turn it is: `None` while the proxy waits for the client to send more, else when the
/// service was last handed something to take or to answer.
struct Watched {
    body: Incoming,
    turn: watch::Sender<Option<tokio::time::Instant>>,
}

impl hyper::body::Body for Watched {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, hyper::Error>>> {
        let polled = Pin::new(&mut self.body).poll_frame(cx);
        self.turn
            .send_replace((!polled.is_pending()).then(tokio::time::Instant::now));
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}

/// A response body that keeps its service in use until the last byte is sent or the client leaves.
struct Streaming {
    body: Body,
    _in_use: access::InUse,
}

impl hyper::body::Body for Streaming {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, hyper::Error>>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        self.body.size_hint()
    }
}

/// Returns once it has been the service's turn for `allowance`: it neither took more of the request nor answered.
async fn silent_for(
    mut turn: watch::Receiver<Option<tokio::time::Instant>>,
    allowance: std::time::Duration,
) {
    loop {
        let since = *turn.borrow_and_update();
        let deadline = async {
            match since {
                Some(since) => tokio::time::sleep_until(since + allowance).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = deadline => return,
            changed = turn.changed() => if changed.is_err() {
                // The body is done with: from here on it is the service's turn.
                let since = turn.borrow().unwrap_or_else(tokio::time::Instant::now);
                return tokio::time::sleep_until(since + allowance).await;
            }
        }
    }
}

fn is_upgrade(h: &HeaderMap) -> bool {
    h.contains_key(header::UPGRADE)
        && h.get_all(header::CONNECTION)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|v| {
                v.split(',')
                    .any(|t| t.trim().eq_ignore_ascii_case("upgrade"))
            })
}

/// Headers meaningful for one hop only (RFC 9110 7.6.1), plus the ones `Connection` names. An upgrade keeps
/// `Connection: upgrade` and `Upgrade`, which the backend needs to switch protocols.
fn strip_hop_by_hop(h: &mut HeaderMap, keep_upgrade: bool) {
    let named: Vec<HeaderName> = h
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(',').map(|t| t.trim().to_ascii_lowercase()))
        .filter(|t| t != "upgrade")
        .filter_map(|t| HeaderName::from_bytes(t.as_bytes()).ok())
        .collect();
    for n in named {
        h.remove(n);
    }
    for n in [
        "keep-alive",
        "proxy-connection",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailer",
        "transfer-encoding",
    ] {
        h.remove(n);
    }
    if !keep_upgrade {
        h.remove(header::CONNECTION);
        h.remove(header::UPGRADE);
    }
}

/// A redirect the service builds from its own address (`http://localhost:20001/login`) points back at the name.
fn rewrite_location(h: &mut HeaderMap, port: u16, host_header: &str, secure: bool) {
    let Some(loc) = h.get(header::LOCATION).and_then(|v| v.to_str().ok()) else {
        return;
    };
    for origin in [
        format!("http://localhost:{port}"),
        format!("http://127.0.0.1:{port}"),
        format!("http://[::1]:{port}"),
    ] {
        if let Some(rest) = loc.strip_prefix(&origin)
            && (rest.is_empty() || rest.starts_with('/') || rest.starts_with('?'))
        {
            let scheme = if secure { "https" } else { "http" };
            let new = format!("{scheme}://{host_header}{rest}");
            if let Ok(v) = HeaderValue::from_str(&new) {
                h.insert(header::LOCATION, v);
            }
            return;
        }
    }
}

fn set(h: &mut HeaderMap, name: &'static str, value: &str) {
    if let Ok(v) = HeaderValue::from_str(value) {
        h.insert(name, v);
    }
}

fn wants_html(h: &HeaderMap) -> bool {
    h.get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/html"))
}

fn json_body(v: serde_json::Value) -> Body {
    Full::new(Bytes::from(v.to_string()))
        .map_err(|n| match n {})
        .boxed()
}

/// A response the proxy writes itself: JSON with a stable `error` code, the host, the cause and the next step.
fn error(
    status: StatusCode,
    code: &str,
    host: &str,
    message: &str,
    next: Option<&str>,
) -> Response<Body> {
    let mut v = serde_json::json!({ "error": code, "host": host, "message": message });
    if let Some(n) = next {
        v["next"] = n.into();
    }
    proxy_response(status, "application/json", json_body(v))
}

fn proxy_response(status: StatusCode, content_type: &'static str, body: Body) -> Response<Body> {
    let mut resp = Response::new(body);
    *resp.status_mut() = status;
    resp.headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    resp.headers_mut()
        .insert("x-atlas-proxy", HeaderValue::from_static("1"));
    resp.headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Accept"));
    resp
}

/// Every live route: JSON for programs, a table of links for a browser (data only, nothing to translate).
fn dashboard(routes: &[Route], port: u16, html: bool) -> Response<Body> {
    let base = atlas_core::proxy::State {
        pid: 0,
        port,
        ..Default::default()
    };
    if !html {
        let rows: Vec<_> = routes
            .iter()
            .map(|r| {
                serde_json::json!({
                    "hostname": r.hostname, "url": base.url(&r.hostname), "service": r.service,
                    "root": r.root, "port": r.port,
                })
            })
            .collect();
        return proxy_response(
            StatusCode::OK,
            "application/json",
            json_body(serde_json::json!({ "proxy": { "port": port }, "routes": rows })),
        );
    }
    let rows: String = routes
        .iter()
        .map(|r| {
            let url = esc(&base.url(&r.hostname));
            format!(
                "<tr><td><a href=\"{url}\">{url}</a></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                esc(&r.service),
                r.port,
                esc(&r.root.to_string_lossy())
            )
        })
        .collect();
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>atlas</title>\
         <style>body{{font:14px system-ui;margin:2rem}}td{{padding:.2rem 1rem .2rem 0}}</style>\
         <table>{rows}</table>"
    );
    proxy_response(
        StatusCode::OK,
        "text/html; charset=utf-8",
        Full::new(Bytes::from(page)).map_err(|n| match n {}).boxed(),
    )
}

#[cfg(test)]
mod tests;
