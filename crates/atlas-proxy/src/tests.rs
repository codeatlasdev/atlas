//! The proxy over real sockets: a backend that answers raw HTTP, the real `serve` on a random loopback port, and a
//! client that writes raw requests, so nothing here trusts a library to frame what the proxy sends.

use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;

const OWNER: u32 = 4242;
const DEAD_OWNER: u32 = 4343;
fn alive(pid: u32) -> bool {
    pid != DEAD_OWNER
}

/// A backend on a random port. A plain request gets `200` and a body naming `tag` and the headers the proxy set;
/// `/redirect` gets a `302` to its own `localhost` address; a WebSocket upgrade gets `101` and then an echo.
async fn backend(tag: &'static str) -> u16 {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            tokio::spawn(async move {
                let head = read_head(&mut s).await;
                let lower = head.to_ascii_lowercase();
                if lower.contains("upgrade: websocket") {
                    s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n")
                        .await
                        .unwrap();
                    let mut buf = [0u8; 64];
                    while let Ok(n) = s.read(&mut buf).await {
                        if n == 0 || s.write_all(&buf[..n]).await.is_err() {
                            break;
                        }
                    }
                    return;
                }
                let field = |name: &str| {
                    head.lines()
                        .find_map(|l| {
                            l.split_once(':')
                                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                        })
                        .map_or(String::new(), |(_, v)| v.trim().to_string())
                };
                let resp = if head.starts_with("GET /redirect ") {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://localhost:{port}/login?x=1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    let body = format!(
                        "{tag} host={} xfh={} hops={}",
                        field("host"),
                        field("x-forwarded-host"),
                        field("x-atlas-hops")
                    );
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

async fn read_head(s: &mut TcpStream) -> String {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut b).await.unwrap() == 0 {
            break;
        }
        head.push(b[0]);
    }
    String::from_utf8_lossy(&head).into_owned()
}

struct Proxy {
    port: u16,
    _dir: tempfile::TempDir,
    routes: Routes,
}

async fn proxy(routes: &[(&str, u16, u32)]) -> Proxy {
    proxy_settings(routes, Settings::default()).await
}

async fn proxy_settings(routes: &[(&str, u16, u32)], settings: Settings) -> Proxy {
    let dir = tempfile::tempdir().unwrap();
    let table = Routes::at(dir.path().to_path_buf(), alive);
    for (owner, group) in
        [OWNER, DEAD_OWNER].map(|o| (o, routes.iter().filter(|r| r.2 == o).collect::<Vec<_>>()))
    {
        let set = group
            .iter()
            .map(|(h, p, _)| Route {
                hostname: h.to_string(),
                port: *p,
                root: PathBuf::from("/shop"),
                service: h.split('.').next().unwrap().to_string(),
                owner,
                on_request: false,
            })
            .collect();
        table.publish(owner, set).unwrap();
    }
    let (listeners, port) = bind(&[0]).unwrap();
    let serve_routes = Routes::at(dir.path().to_path_buf(), alive);
    tokio::spawn(serve(listeners, Vec::new(), serve_routes, port, settings));
    Proxy {
        port,
        routes: Routes::at(dir.path().to_path_buf(), alive),
        _dir: dir,
    }
}

/// Send `extra` headers to the proxy for `host`, return (status, headers, body).
async fn get(p: &Proxy, host: &str, path: &str, extra: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, p.port))
        .await
        .unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n{extra}\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    let mut out = String::new();
    tokio::time::timeout(Duration::from_secs(10), s.read_to_string(&mut out))
        .await
        .unwrap()
        .unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head.to_string(), body.to_string())
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap_or_else(|e| panic!("not JSON ({e}): {body}"))
}

#[tokio::test]
async fn two_worktrees_of_one_project_are_served_from_one_proxy_by_name() {
    let (main, wt) = (backend("main").await, backend("coral").await);
    let p = proxy(&[
        ("web.shop.localhost", main, OWNER),
        ("web.shop--coral.localhost", wt, OWNER),
    ])
    .await;
    let (s, _, body) = get(&p, "web.shop.localhost", "/", "").await;
    assert_eq!(s, 200);
    assert!(body.starts_with("main "), "{body}");
    let (_, _, body) = get(
        &p,
        &format!("web.shop--coral.localhost:{}", p.port),
        "/",
        "",
    )
    .await;
    assert!(body.starts_with("coral "), "{body}");
    // The service sees its own name, where the request came from, and one hop.
    assert!(
        body.contains(&format!("host=web.shop--coral.localhost:{}", p.port)),
        "{body}"
    );
    assert!(
        body.contains(&format!("xfh=web.shop--coral.localhost:{}", p.port)),
        "{body}"
    );
    assert!(body.contains("hops=1"), "{body}");
}

#[tokio::test]
async fn a_websocket_upgrade_is_switched_and_bytes_flow_both_ways() {
    let port = backend("ws").await;
    let p = proxy(&[("web.shop.localhost", port, OWNER)]).await;
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, p.port))
        .await
        .unwrap();
    s.write_all(b"GET /hmr HTTP/1.1\r\nHost: web.shop.localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n")
        .await
        .unwrap();
    let head = tokio::time::timeout(Duration::from_secs(10), read_head(&mut s))
        .await
        .unwrap();
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    s.write_all(b"ping-hmr").await.unwrap();
    let mut buf = [0u8; 8];
    tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf, b"ping-hmr");
}

#[tokio::test]
async fn a_dead_runners_name_answers_404_json_listing_what_is_served() {
    let port = backend("x").await;
    let p = proxy(&[
        ("api.shop.localhost", port, DEAD_OWNER),
        ("web.shop.localhost", port, OWNER),
    ])
    .await;
    let (s, head, body) = get(&p, "api.shop.localhost", "/", "").await;
    assert_eq!(s, 404);
    assert!(
        head.to_ascii_lowercase().contains("x-atlas-proxy: 1"),
        "{head}"
    );
    let v = json(&body);
    assert_eq!(v["error"], "not_found");
    assert_eq!(v["served"], serde_json::json!(["web.shop.localhost"]));
}

#[tokio::test]
async fn a_service_that_is_not_listening_is_a_502_naming_it_and_the_next_step() {
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let p = proxy(&[("api.shop.localhost", closed, OWNER)]).await;
    let (s, _, body) = get(&p, "api.shop.localhost", "/", "").await;
    assert_eq!(s, 502);
    let v = json(&body);
    assert_eq!(
        (v["error"].as_str(), v["service"].as_str()),
        (Some("bad_gateway"), Some("api"))
    );
    assert!(
        v["next"]
            .as_str()
            .unwrap()
            .contains("atlas_logs service=api"),
        "{v}"
    );
}

#[tokio::test]
async fn names_outside_localhost_loops_and_unknown_names_get_their_own_codes() {
    let port = backend("x").await;
    let p = proxy(&[("web.shop.localhost", port, OWNER)]).await;
    let (s, _, body) = get(&p, "example.com", "/", "").await;
    assert_eq!(
        (s, json(&body)["error"].clone()),
        (421, "misdirected_request".into())
    );
    let (s, _, body) = get(&p, "web.shop.localhost", "/", "x-atlas-hops: 5\r\n").await;
    assert_eq!(
        (s, json(&body)["error"].clone()),
        (508, "loop_detected".into())
    );
    assert!(
        json(&body)["next"]
            .as_str()
            .unwrap()
            .contains("changeOrigin")
    );
    let (s, _, _) = get(&p, "nope.shop.localhost", "/", "").await;
    assert_eq!(s, 404);
}

#[tokio::test]
async fn a_redirect_to_the_services_own_port_points_back_at_its_name() {
    let port = backend("x").await;
    let p = proxy(&[("web.shop.localhost", port, OWNER)]).await;
    let (s, head, _) = get(&p, "web.shop.localhost", "/redirect", "").await;
    assert_eq!(s, 302);
    assert!(
        head.contains("Location: http://web.shop.localhost/login?x=1")
            || head.contains("location: http://web.shop.localhost/login?x=1"),
        "{head}"
    );
}

#[tokio::test]
async fn the_dashboard_lists_every_live_route_as_json_or_links() {
    let port = backend("x").await;
    let p = proxy(&[
        ("web.shop.localhost", port, OWNER),
        ("api.shop.localhost", port, DEAD_OWNER),
    ])
    .await;
    let (s, _, body) = get(&p, DASHBOARD_HOST, "/", "Accept: application/json\r\n").await;
    assert_eq!(s, 200);
    let v = json(&body);
    assert_eq!(v["routes"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(
        v["routes"][0]["url"],
        format!("http://web.shop.localhost:{}", p.port)
    );
    let (_, _, html) = get(&p, DASHBOARD_HOST, "/", "Accept: text/html\r\n").await;
    assert!(
        html.contains(&format!(
            "<a href=\"http://web.shop.localhost:{}\">",
            p.port
        )),
        "{html}"
    );
    // A route published after the proxy started is served at once: the table is read per request.
    let late = backend("late").await;
    p.routes
        .publish(
            OWNER,
            vec![Route {
                hostname: "late.shop.localhost".into(),
                port: late,
                root: "/shop".into(),
                service: "late".into(),
                owner: OWNER,
                on_request: false,
            }],
        )
        .unwrap();
    let (_, _, body) = get(&p, "late.shop.localhost", "/", "").await;
    assert!(body.starts_with("late "), "{body}");
}

#[test]
fn the_proxy_only_ever_listens_on_loopback() {
    let (listeners, port) = bind(&[0]).unwrap();
    assert_ne!(port, 0);
    for l in &listeners {
        assert!(
            l.local_addr().unwrap().ip().is_loopback(),
            "{:?}",
            l.local_addr()
        );
    }
}

// A dev server bound to `localhost` on macOS listens on `::1` only (Vite does): the proxy must still reach it.
#[tokio::test]
async fn a_service_listening_only_on_ipv6_loopback_is_reached() {
    let Ok(l) = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).await else {
        return; // no IPv6 loopback on this machine
    };
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let _ = read_head(&mut s).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nv6")
            .await;
    });
    let p = proxy(&[("web.shop.localhost", port, OWNER)]).await;
    let (s, _, body) = get(&p, "web.shop.localhost", "/", "").await;
    assert_eq!((s, body.as_str()), (200, "v6"));
}

// A proxy started by a run that then died (or by a test) must not linger: with no live route for the idle time it
// ends, and while a runner publishes names it stays.
#[tokio::test]
async fn the_proxy_ends_itself_after_the_idle_time_without_live_routes_and_stays_while_used() {
    let dir = tempfile::tempdir().unwrap();
    let (listeners, port) = bind(&[0]).unwrap();
    let idle = Duration::from_millis(300);
    let unused = Routes::at(dir.path().to_path_buf(), alive);
    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        serve(
            listeners,
            Vec::new(),
            unused,
            port,
            Settings {
                idle: Some(idle),
                ..Settings::default()
            },
        ),
    )
    .await;
    assert!(matches!(ended, Ok(Ok(()))), "{ended:?}");

    let used = tempfile::tempdir().unwrap();
    let table = Routes::at(used.path().to_path_buf(), alive);
    table
        .publish(
            OWNER,
            vec![Route {
                hostname: "web.shop.localhost".into(),
                port: 1,
                root: "/shop".into(),
                service: "web".into(),
                owner: OWNER,
                on_request: false,
            }],
        )
        .unwrap();
    let (listeners, port) = bind(&[0]).unwrap();
    let served = Routes::at(used.path().to_path_buf(), alive);
    let still = tokio::time::timeout(
        Duration::from_millis(1500),
        serve(
            listeners,
            Vec::new(),
            served,
            port,
            Settings {
                idle: Some(idle),
                ..Settings::default()
            },
        ),
    )
    .await;
    assert!(
        still.is_err(),
        "a proxy with a live route must keep serving past the idle time"
    );
}

/// A proxy with one route into a checkout at `root` (whose `.logs` the test writes), and the given hold.
async fn proxy_into(root: &std::path::Path, port: u16, hold: Duration) -> Proxy {
    proxy_with(
        root,
        port,
        Settings {
            idle: None,
            hold,
            start: None,
            ..Settings::default()
        },
        false,
    )
    .await
}

/// [`proxy_into`] with its own settings, the route marked `on_request` or not.
async fn proxy_with(
    root: &std::path::Path,
    port: u16,
    settings: Settings,
    on_request: bool,
) -> Proxy {
    let dir = tempfile::tempdir().unwrap();
    let table = Routes::at(dir.path().to_path_buf(), alive);
    table
        .publish(
            OWNER,
            vec![Route {
                hostname: "api.shop.localhost".into(),
                port,
                root: root.to_path_buf(),
                service: "api".into(),
                owner: OWNER,
                on_request,
            }],
        )
        .unwrap();
    let (listeners, proxy_port) = bind(&[0]).unwrap();
    let served = Routes::at(dir.path().to_path_buf(), alive);
    tokio::spawn(serve(listeners, Vec::new(), served, proxy_port, settings));
    Proxy {
        port: proxy_port,
        routes: Routes::at(dir.path().to_path_buf(), alive),
        _dir: dir,
    }
}

fn write_state(root: &std::path::Path, state: &str, exit: Option<i64>) {
    std::fs::create_dir_all(root.join(".logs")).unwrap();
    let v = serde_json::json!({ "services": { "api": { "state": state, "exit_code": exit } } });
    std::fs::write(root.join(".logs/.tui-status.json"), v.to_string()).unwrap();
}

/// A loopback port that is this test's alone while the value lives: from a range no OS hands out (20000-29999: Linux
/// starts its ephemeral ports at 32768, macOS and Windows at 49152, so no outgoing connection and no `:0` bind takes
/// one), claimed by a file in the temp dir so two tests (of this process or another, `atlas-cli`'s suites use the same
/// claims) never get the same one. Nothing listens on it unless the test binds it itself.
///
/// A port read off a `:0` listener that was then dropped is neither: it is back in the pool, and a backend that
/// another test binds there answers the proxy with a `200` where the test expects the `502` of a service that is down.
/// Holding it bound is no way out: a bound socket that does not listen makes macOS drop the SYN, so a connect hangs
/// until it times out (7.8 s measured) instead of being refused.
struct Reserved {
    port: u16,
    claim: PathBuf,
}

impl Reserved {
    fn new() -> Self {
        let dir = std::env::temp_dir().join("atlas-test-ports");
        std::fs::create_dir_all(&dir).unwrap();
        let start = u64::from(std::process::id())
            .wrapping_mul(2_654_435_761)
            .wrapping_add(u64::from(
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .subsec_nanos(),
            ));
        for i in 0..10_000u64 {
            let port = 20_000 + (start.wrapping_add(i) % 10_000) as u16;
            let claim = dir.join(port.to_string());
            let mut held = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&claim);
            if held.is_err() {
                // Left by a process that is gone: take it over. A claim without a pid yet is a creator mid-write: held.
                let gone = std::fs::read_to_string(&claim)
                    .ok()
                    .and_then(|t| t.trim().parse::<u32>().ok())
                    .is_some_and(|pid| !atlas_core::sys::pid_alive(pid));
                if !gone || std::fs::remove_file(&claim).is_err() {
                    continue;
                }
                held = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&claim);
            }
            let Ok(mut file) = held else { continue };
            std::io::Write::write_all(&mut file, std::process::id().to_string().as_bytes())
                .unwrap();
            // Software outside the tests can use this range too.
            if std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
                return Reserved { port, claim };
            }
            let _ = std::fs::remove_file(&claim);
        }
        panic!("no free port in 20000..30000");
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.claim);
    }
}

// Regression: the proxy tests took their "service is down" port from a `:0` listener they released at once, and
// `a_disabled_on_request_service_or_a_plain_stopped_one_is_not_started` saw a `200` from another test's backend that
// had been handed the same port (PR #958 CI, run 48374195981).
#[tokio::test]
async fn a_reserved_port_is_refused_until_its_test_binds_it_and_is_never_given_twice() {
    let a = Reserved::new();
    let b = Reserved::new();
    assert_ne!(a.port, b.port, "two live reservations");
    assert!(
        (20_000..30_000).contains(&a.port),
        "outside every OS's ephemeral range: {}",
        a.port
    );
    let begun = Instant::now();
    assert!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, a.port))
            .await
            .is_err(),
        "nothing listens on a reserved port"
    );
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "refused, not dropped"
    );
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, a.port))
        .await
        .unwrap();
    assert!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, a.port))
            .await
            .is_ok()
    );
    drop(l);
    let freed = a.claim.clone();
    drop(a);
    assert!(
        !freed.exists(),
        "dropping the reservation releases the claim"
    );
}

// #877: a crashed service's 502 says what the run knows, so an agent fixes it without a second lookup.
#[tokio::test]
async fn a_crashed_services_502_carries_its_state_exit_code_last_lines_and_the_fix() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "failed", Some(1));
    let log: String = (1..=30)
        .map(|i| format!("12:00:{i:02} [stderr] line {i}\n"))
        .collect();
    std::fs::write(root.path().join(".logs/api.log"), log).unwrap();
    let down = Reserved::new();
    let p = proxy_into(root.path(), down.port, Duration::from_secs(5)).await;
    let (s, _, body) = get(&p, "api.shop.localhost", "/", "").await;
    assert_eq!(s, 502);
    let v = json(&body);
    assert_eq!(
        (v["state"].as_str(), v["exit_code"].as_i64()),
        (Some("failed"), Some(1))
    );
    let lines = v["last_lines"].as_array().unwrap();
    assert_eq!(lines.len(), 20, "the last 20 lines");
    assert_eq!(lines.last().unwrap(), "12:00:30 [stderr] line 30");
    assert!(
        v["next"]
            .as_str()
            .unwrap()
            .contains("atlas_restart_service api"),
        "{v}"
    );
}

// #877: a request made while the service restarts waits for it instead of failing.
#[tokio::test]
async fn a_request_during_a_restart_waits_for_the_service_and_gets_its_answer() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "starting", None);
    let service = Reserved::new();
    let port = service.port;
    let p = proxy_into(root.path(), port, Duration::from_secs(20)).await;
    let request = tokio::spawn({
        let p_port = p.port;
        async move {
            let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, p_port))
                .await
                .unwrap();
            s.write_all(b"GET / HTTP/1.1\r\nHost: api.shop.localhost\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).await.unwrap();
            out
        }
    });
    // The service comes up after the request arrived, later than the 1 s grace any state gets: only the hold for a
    // `starting` service keeps the request waiting that long.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .unwrap();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let _ = read_head(&mut s).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nready")
            .await;
    });
    write_state(root.path(), "running", None);
    let out = tokio::time::timeout(Duration::from_secs(20), request)
        .await
        .unwrap()
        .unwrap();
    assert!(
        out.starts_with("HTTP/1.1 200") && out.ends_with("ready"),
        "{out}"
    );
}

// #1337: the run reports `running` the moment the service listens, which can be right after a connect failed. A
// request that has waited past the grace must retry then, not answer 502 from a state that is already stale.
#[tokio::test]
async fn a_service_that_turns_running_after_a_failed_connect_is_retried_not_refused() {
    let root = tempfile::tempdir().unwrap();
    let service = Reserved::new();
    let port = service.port;
    let dir = tempfile::tempdir().unwrap();
    let ctx = Ctx {
        routes: Routes::at(dir.path().to_path_buf(), alive),
        port: 0,
        hold: Duration::from_secs(20),
        response: RESPONSE,
        start: None,
        asked: Mutex::default(),
        tls: None,
        lan: false,
    };
    let route = Route {
        hostname: "api.shop.localhost".into(),
        port,
        root: root.path().to_path_buf(),
        service: "api".into(),
        owner: OWNER,
        on_request: false,
    };
    let begun = Instant::now();
    let listener = std::cell::RefCell::new(None);
    // The run's view: `starting` for 1.5 s. The first read after that is the instant the service comes up: it
    // listens and reports `running`, after the connect that has just been refused.
    let state = || {
        if begun.elapsed() < Duration::from_millis(1500) {
            return Some("starting".to_string());
        }
        if listener.borrow().is_none() {
            let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
            l.set_nonblocking(true).unwrap();
            *listener.borrow_mut() = Some(l);
        }
        Some("running".to_string())
    };
    let stream = tokio::time::timeout(
        Duration::from_secs(20),
        connect_waiting(&route, &ctx, state),
    )
    .await
    .unwrap();
    assert!(stream.is_ok(), "{:?}", stream.err());
}

// A service that is starting but never comes up still gets an answer when the hold runs out, naming the wait.
#[tokio::test]
async fn a_service_that_never_finishes_starting_gets_a_502_naming_the_wait() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "starting", None);
    let down = Reserved::new();
    let p = proxy_into(root.path(), down.port, Duration::from_millis(300)).await;
    let (s, _, body) = get(&p, "api.shop.localhost", "/", "").await;
    assert_eq!(s, 502);
    assert!(
        json(&body)["next"]
            .as_str()
            .unwrap()
            .contains("atlas_wait_ready service=api"),
        "{body}"
    );
}

/// A starter that plays the run: counts the asks, and after `delay` listens on `port`, marks the service `running`
/// and answers `woke`.
fn starter(
    root: std::path::PathBuf,
    port: u16,
    delay: Duration,
) -> (Starter, Arc<std::sync::atomic::AtomicUsize>) {
    let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = asks.clone();
    let start: Starter = Arc::new(move |r, service| {
        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let root = root.clone();
        Box::pin(async move {
            assert_eq!((r.as_path(), service.as_str()), (root.as_path(), "api"));
            // The run's status file lags: it still says `stopped` until the process listens, so only the proxy's own
            // record of the ask keeps the request waiting.
            tokio::spawn(async move {
                tokio::time::sleep(delay).await;
                let l = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                    .await
                    .unwrap();
                write_state(&root, "running", None);
                loop {
                    let (mut s, _) = l.accept().await.unwrap();
                    tokio::spawn(async move {
                        let _ = read_head(&mut s).await;
                        let _ = s
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nwoke")
                            .await;
                    });
                }
            });
            Ok(())
        })
    });
    (start, asks)
}

// #877 `autostart: on_request`: the first requests to a service the run has not started start it, once, and each of
// them gets its answer, even though the service comes up later than the 1 s grace a stopped service gets.
#[tokio::test]
async fn requests_to_a_stopped_on_request_service_start_it_once_and_all_get_its_answer() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "stopped", None);
    let service = Reserved::new();
    let port = service.port;
    let (start, asks) = starter(root.path().to_path_buf(), port, Duration::from_millis(1500));
    let p = proxy_with(
        root.path(),
        port,
        Settings {
            idle: None,
            hold: Duration::from_secs(20),
            start: Some(start),
            ..Settings::default()
        },
        true,
    )
    .await;
    let page = (
        get(&p, "api.shop.localhost", "/", ""),
        get(&p, "api.shop.localhost", "/app.js", ""),
        get(&p, "api.shop.localhost", "/app.css", ""),
    );
    let ((a, _, ab), (b, _, bb), (c, _, cb)) =
        tokio::time::timeout(Duration::from_secs(20), async {
            tokio::join!(page.0, page.1, page.2)
        })
        .await
        .unwrap();
    assert_eq!((a, b, c), (200, 200, 200), "{ab} {bb} {cb}");
    assert_eq!(ab, "woke");
    assert_eq!(
        asks.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a start is a restart: ask once"
    );
}

// What someone stopped stays stopped, and a route without `on_request` never starts anything.
#[tokio::test]
async fn a_disabled_on_request_service_or_a_plain_stopped_one_is_not_started() {
    for (state, on_request) in [("disabled", true), ("stopped", false)] {
        let root = tempfile::tempdir().unwrap();
        write_state(root.path(), state, None);
        let service = Reserved::new();
        let port = service.port;
        let (start, asks) = starter(root.path().to_path_buf(), port, Duration::ZERO);
        let p = proxy_with(
            root.path(),
            port,
            Settings {
                idle: None,
                hold: Duration::from_secs(20),
                start: Some(start),
                ..Settings::default()
            },
            on_request,
        )
        .await;
        let (s, _, body) = get(&p, "api.shop.localhost", "/", "").await;
        assert_eq!(s, 502, "{state}: {body}");
        assert_eq!(asks.load(std::sync::atomic::Ordering::SeqCst), 0, "{state}");
    }
}

// A start that cannot be asked for (the run is gone) answers at once with why, and the next request asks again.
#[tokio::test]
async fn a_start_that_fails_is_a_502_with_the_cause_and_is_asked_again_next_time() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "stopped", None);
    let service = Reserved::new();
    let port = service.port;
    // The run is gone: every ask fails, and the test notes when.
    let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let failed_at = Arc::new(Mutex::new(None::<Instant>));
    let start: Starter = {
        let (asks, failed_at) = (asks.clone(), failed_at.clone());
        Arc::new(move |_, _| {
            asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *failed_at.lock().unwrap() = Some(Instant::now());
            Box::pin(async { Err("atlas dev is not running".to_string()) })
        })
    };
    let p = proxy_with(
        root.path(),
        port,
        Settings {
            idle: None,
            hold: Duration::from_secs(20),
            start: Some(start),
            ..Settings::default()
        },
        true,
    )
    .await;
    let (s, _, body) = get(&p, "api.shop.localhost", "/", "").await;
    let answered = Instant::now();
    assert_eq!(s, 502);
    assert!(body.contains("atlas dev is not running"), "{body}");
    // No hold for a start that never began: the answer follows the failed ask at once, far inside the 20 s hold. The
    // wait before the ask (a refused connect, seconds on Windows) is the OS's, not the proxy's, so it is not timed.
    let waited = answered.duration_since(failed_at.lock().unwrap().unwrap());
    assert!(
        waited < Duration::from_secs(5),
        "held {waited:?} after a failed ask"
    );
    let _ = get(&p, "api.shop.localhost", "/", "").await;
    assert_eq!(asks.load(std::sync::atomic::Ordering::SeqCst), 2);
}

// #1170: a refused loopback connect takes ~2 s per address on Windows (the TCP stack retries the SYN on RST), and
// the proxy tries IPv4 and IPv6. The ask to start a stopped service must not wait for either: the starter fails
// at once, so the whole request takes as long as the proxy needed to get to the ask.
#[tokio::test]
async fn a_stopped_on_request_service_is_asked_to_start_within_half_a_second() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "stopped", None);
    let service = Reserved::new();
    let port = service.port;
    // The run is gone: every ask fails at once.
    let asks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let start: Starter = {
        let asks = asks.clone();
        Arc::new(move |_, _| {
            asks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Box::pin(async { Err("atlas dev is not running".to_string()) })
        })
    };
    let p = proxy_with(
        root.path(),
        port,
        Settings {
            idle: None,
            hold: Duration::from_secs(20),
            start: Some(start),
            ..Settings::default()
        },
        true,
    )
    .await;
    let begun = Instant::now();
    let (s, _, body) = get(&p, "api.shop.localhost", "/", "").await;
    let took = begun.elapsed();
    assert_eq!(s, 502, "{body}");
    assert_eq!(asks.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(
        took < Duration::from_millis(500),
        "the start was asked after {took:?}"
    );
}

fn access_lines(root: &std::path::Path) -> Vec<String> {
    std::fs::read_to_string(root.join(".logs/proxy-api.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// `HH:MM:SS [proxy] <rest>` with a real clock and a whole number of milliseconds at the end: `<rest>` without them.
fn shape(line: &str) -> String {
    let (clock, rest) = line.split_at(8);
    assert!(
        clock.len() == 8 && clock.as_bytes()[2] == b':' && clock.as_bytes()[5] == b':',
        "{line}"
    );
    let rest = rest
        .strip_prefix(" [proxy] ")
        .unwrap_or_else(|| panic!("{line}"));
    let (rest, ms) = rest.rsplit_once(' ').unwrap();
    assert!(
        ms.strip_suffix("ms")
            .is_some_and(|n| n.parse::<u64>().is_ok()),
        "{line}"
    );
    rest.to_string()
}

// #877: every request through the proxy is one line in the checkout's `.logs/proxy-<service>.log`, the 502s too, and
// the query string (often a token) is never written.
#[tokio::test]
async fn each_forwarded_request_is_one_line_in_the_services_proxy_log_without_its_query() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "running", None);
    let p = proxy_into(root.path(), backend("api").await, Duration::from_secs(5)).await;
    let (s, _, _) = get(&p, "api.shop.localhost", "/orders?token=s3cret", "").await;
    assert_eq!(s, 200);
    let down = tempfile::tempdir().unwrap();
    write_state(down.path(), "failed", Some(1));
    let closed = Reserved::new();
    let q = proxy_into(down.path(), closed.port, Duration::from_millis(200)).await;
    let (s, _, _) = get(&q, "api.shop.localhost", "/health", "").await;
    assert_eq!(s, 502);

    let lines = access_lines(root.path());
    assert_eq!(
        lines.iter().map(|l| shape(l)).collect::<Vec<_>>(),
        ["GET /orders 200"]
    );
    assert!(!lines[0].contains("s3cret"), "{lines:?}");
    assert_eq!(
        access_lines(down.path())
            .iter()
            .map(|l| shape(l))
            .collect::<Vec<_>>(),
        ["GET /health 502"]
    );
}

// A long-running proxy keeps one previous generation: past the size cap the log moves to `.prev.log`. A checkout
// without `.logs/` (no run wrote one) gets nothing created.
#[tokio::test]
async fn the_proxy_log_rotates_past_its_cap_and_is_never_created_without_a_logs_folder() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "running", None);
    let big = "x".repeat(access::ROTATE_BYTES as usize);
    std::fs::write(root.path().join(".logs/proxy-api.log"), &big).unwrap();
    let p = proxy_into(root.path(), backend("api").await, Duration::from_secs(5)).await;
    let _ = get(&p, "api.shop.localhost", "/", "").await;
    assert_eq!(
        std::fs::read_to_string(root.path().join(".logs/proxy-api.prev.log")).unwrap(),
        big
    );
    assert_eq!(access_lines(root.path()).len(), 1);

    let bare = tempfile::tempdir().unwrap();
    let q = proxy_into(bare.path(), backend("api").await, Duration::from_secs(5)).await;
    let _ = get(&q, "api.shop.localhost", "/", "").await;
    assert!(!bare.path().join(".logs").exists());
}

// `idle_stop` reads the proxy log's mtime as the last request; an HMR socket is one request that stays open, so while
// an upgraded connection lives the proxy keeps that time fresh (without adding lines), and a page in use never looks
// idle.
#[tokio::test]
async fn an_open_websocket_keeps_the_proxy_log_fresh_without_new_lines() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "running", None);
    let p = proxy_into(root.path(), backend("api").await, Duration::from_secs(5)).await;
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, p.port))
        .await
        .unwrap();
    s.write_all(b"GET /hmr HTTP/1.1\r\nHost: api.shop.localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n")
        .await
        .unwrap();
    assert!(read_head(&mut s).await.starts_with("HTTP/1.1 101"));
    let log = root.path().join(".logs/proxy-api.log");
    let mtime = || std::fs::metadata(&log).unwrap().modified().unwrap();
    // The 101 line is written once the switch is answered.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !log.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let first = mtime();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let later = mtime();
    assert!(
        later.duration_since(first).unwrap_or_default() >= Duration::from_secs(1),
        "an open socket must count as activity: {first:?} -> {later:?}"
    );
    assert_eq!(access_lines(root.path()).len(), 1, "no line per keep-alive");
    drop(s);
}

/// Wait until the proxy marks the service as used again: the log's time, set far back here, is recent.
async fn marked_in_use(root: &std::path::Path, while_: &str) {
    let log = root.join(".logs/proxy-api.log");
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    if let Ok(f) = std::fs::OpenOptions::new().append(true).open(&log) {
        f.set_modified(long_ago).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let at = std::fs::metadata(&log).and_then(|m| m.modified()).ok();
        if at.is_some_and(|t| t > long_ago + Duration::from_secs(1800)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "nothing marked the service as in use while {while_}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// A request is written to the log when it is answered, so a long one (a model call, an export, a chat stream) looked
// like silence and `idle_stop` could stop the service under it. It counts as use from the request to the last byte.
#[tokio::test]
async fn a_request_in_flight_keeps_the_service_in_use_until_its_last_byte() {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (step, mut steps) = tokio::sync::mpsc::channel::<&'static str>(1);
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        read_head(&mut s).await;
        while let Some(bytes) = steps.recv().await {
            s.write_all(bytes.as_bytes()).await.unwrap();
        }
    });
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "running", None);
    let p = proxy_into(root.path(), port, Duration::from_secs(5)).await;
    let answer = tokio::spawn(async move { get(&p, "api.shop.localhost", "/slow", "").await });

    marked_in_use(root.path(), "the service had not answered yet").await;
    step.send("HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nab")
        .await
        .unwrap();
    while access_lines(root.path()).is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    marked_in_use(root.path(), "the response was still streaming").await;
    step.send("cd").await.unwrap();
    assert_eq!(answer.await.unwrap().2, "abcd");
    assert_eq!(access_lines(root.path()).len(), 1, "one line per request");
}

// ── HTTPS (#875) ─────────────────────────────────────────────────────────────

/// A backend that answers with the scheme and host the proxy forwarded: `proto=<x-forwarded-proto> host=<Host>`.
async fn proto_backend() -> u16 {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            tokio::spawn(async move {
                let head = read_head(&mut s).await;
                let field = |name: &str| {
                    head.lines()
                        .find_map(|l| {
                            l.split_once(':')
                                .filter(|(k, _)| k.eq_ignore_ascii_case(name))
                        })
                        .map_or(String::new(), |(_, v)| v.trim().to_string())
                };
                let body = format!(
                    "proto={} host={}",
                    field("x-forwarded-proto"),
                    field("host")
                );
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    port
}

struct Https {
    tls_port: u16,
    http_port: u16,
    ca_der: rustls::pki_types::CertificateDer<'static>,
    dir: tempfile::TempDir,
    _routes: tempfile::TempDir,
}

/// The proxy with https on a free port, its CA in its own dir, `api.shop.localhost` routed to `backend_port`.
async fn https_proxy(backend_port: u16) -> Https {
    use rustls::pki_types::pem::PemObject;
    let dir = tempfile::tempdir().unwrap();
    let ca = tls::Ca::load_or_create(dir.path()).unwrap();
    let config = tls::server_config(Arc::new(tls::Resolver::new(ca)));
    let routes_dir = tempfile::tempdir().unwrap();
    Routes::at(routes_dir.path().to_path_buf(), alive)
        .publish(
            OWNER,
            vec![Route {
                hostname: "api.shop.localhost".into(),
                port: backend_port,
                root: PathBuf::from("/shop"),
                service: "api".into(),
                owner: OWNER,
                on_request: false,
            }],
        )
        .unwrap();
    let (plain, http_port) = bind(&[0]).unwrap();
    let (secure, tls_port) = bind(&[0]).unwrap();
    let settings = Settings {
        tls: Some(Tls {
            config,
            port: tls_port,
            dir: dir.path().to_path_buf(),
        }),
        ..Settings::default()
    };
    tokio::spawn(serve(
        plain,
        secure,
        Routes::at(routes_dir.path().to_path_buf(), alive),
        http_port,
        settings,
    ));
    let pem = std::fs::read(atlas_core::proxy::ca_cert_path(dir.path())).unwrap();
    Https {
        tls_port,
        http_port,
        ca_der: rustls::pki_types::CertificateDer::from_pem_slice(&pem).unwrap(),
        dir,
        _routes: routes_dir,
    }
}

/// A TLS connection to the proxy as a client that trusts only the Atlas CA, asking for `name` (SNI) and offering
/// HTTP/2 then HTTP/1.1.
async fn tls_connect(
    h: &Https,
    name: &str,
) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(h.ca_der.clone()).unwrap();
    let mut cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let tcp = TcpStream::connect((Ipv4Addr::LOCALHOST, h.tls_port)).await?;
    let name = rustls::pki_types::ServerName::try_from(name.to_string()).unwrap();
    tokio_rustls::TlsConnector::from(Arc::new(cfg))
        .connect(name, tcp)
        .await
}

// A browser that trusts the CA reaches a route over https: the certificate for the name it asked (SNI) chains to the
// CA, HTTP/2 is negotiated, and the backend (HTTP/1.1) sees `x-forwarded-proto: https` and the host from `:authority`.
#[tokio::test]
async fn https_serves_a_route_by_its_name_over_http2_to_an_http1_backend() {
    let h = https_proxy(proto_backend().await).await;
    let stream = tls_connect(&h, "api.shop.localhost").await.unwrap();
    assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));
    let (mut sender, conn) = hyper::client::conn::http2::handshake(
        hyper_util::rt::TokioExecutor::new(),
        TokioIo::new(stream),
    )
    .await
    .unwrap();
    tokio::spawn(conn);
    let req = Request::get("https://api.shop.localhost/orders")
        .body(http_body_util::Empty::<Bytes>::new())
        .unwrap();
    let resp = sender.send_request(req).await.unwrap();
    assert_eq!(resp.status(), 200);
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&body[..], b"proto=https host=api.shop.localhost");
}

// The CA is name-constrained to `localhost` and the resolver issues nothing else: a name outside it gets no handshake.
#[tokio::test]
async fn a_name_outside_localhost_gets_no_certificate() {
    let h = https_proxy(proto_backend().await).await;
    assert!(tls_connect(&h, "example.com").await.is_err());
}

// Fifty tabs opening a new name at once: one certificate is issued for it, and all get the same one.
#[test]
fn fifty_first_requests_for_a_name_issue_one_certificate() {
    let dir = tempfile::tempdir().unwrap();
    let resolver = Arc::new(tls::Resolver::new(
        tls::Ca::load_or_create(dir.path()).unwrap(),
    ));
    let keys: Vec<_> = (0..50)
        .map(|_| {
            let r = resolver.clone();
            std::thread::spawn(move || r.for_host("web.shop.localhost").unwrap())
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|t| t.join().unwrap())
        .collect();
    assert_eq!(resolver.issued_count(), 1);
    assert!(keys.iter().all(|k| Arc::ptr_eq(k, &keys[0])));
}

// The CA survives a restart of the proxy (a browser that trusts it keeps trusting it), and its key is the owner's only.
#[test]
fn the_ca_is_made_once_and_its_key_is_private() {
    let dir = tempfile::tempdir().unwrap();
    tls::Ca::load_or_create(dir.path()).unwrap();
    let first = std::fs::read(atlas_core::proxy::ca_cert_path(dir.path())).unwrap();
    tls::Ca::load_or_create(dir.path()).unwrap();
    assert_eq!(
        std::fs::read(atlas_core::proxy::ca_cert_path(dir.path())).unwrap(),
        first
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("ca-key.pem"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

// Once the CA is trusted, a browser's page load over http goes to https; a program (no `Upgrade-Insecure-Requests`)
// keeps its http answer, and before the CA is trusted nothing is redirected.
#[tokio::test]
async fn a_browser_page_load_is_sent_to_https_only_once_the_ca_is_trusted() {
    let h = https_proxy(proto_backend().await).await;
    let p = Proxy {
        port: h.http_port,
        _dir: tempfile::tempdir().unwrap(),
        routes: Routes::at(PathBuf::new(), alive),
    };
    let browser = "Upgrade-Insecure-Requests: 1\r\n";
    let (before, _, _) = get(&p, "api.shop.localhost", "/a?b=1", browser).await;
    assert_eq!(before, 200, "not trusted yet");
    atlas_core::proxy::mark_trusted(h.dir.path()).unwrap();
    let (s, headers, _) = get(&p, "api.shop.localhost", "/a?b=1", browser).await;
    assert_eq!(s, 308);
    assert!(
        headers.to_ascii_lowercase().contains(&format!(
            "location: https://api.shop.localhost:{}/a?b=1",
            h.tls_port
        )),
        "{headers}"
    );
    let (program, _, body) = get(&p, "api.shop.localhost", "/a", "").await;
    assert_eq!(
        (program, body.as_str()),
        (200, "proto=http host=api.shop.localhost")
    );
}

// A Node service calls an https Atlas URL with only `NODE_EXTRA_CA_CERTS` (what the runner injects), never
// `NODE_TLS_REJECT_UNAUTHORIZED=0`.
#[tokio::test]
async fn node_trusts_the_proxy_with_node_extra_ca_certs() {
    let h = https_proxy(proto_backend().await).await;
    let script = format!(
        "require('https').get({{host:'127.0.0.1',port:{},servername:'api.shop.localhost',headers:{{host:'api.shop.localhost'}}}},r=>{{let b='';r.on('data',d=>b+=d);r.on('end',()=>console.log(r.statusCode+' '+b))}}).on('error',e=>{{console.log('ERR '+e.code);process.exit(1)}})",
        h.tls_port
    );
    let out = tokio::process::Command::new("node")
        .args(["-e", &script])
        .env(
            "NODE_EXTRA_CA_CERTS",
            atlas_core::proxy::ca_cert_path(h.dir.path()),
        )
        .env_remove("NODE_TLS_REJECT_UNAUTHORIZED")
        .output()
        .await
        .expect("node is installed where the tests run");
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        text.trim(),
        "200 proto=https host=api.shop.localhost",
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

// #882: a phone on the network asks for `web-shop.local`. Only a proxy started with `--lan` answers that name, and the
// dev server gets the `.localhost` name it already accepts, not the one the phone typed.
#[tokio::test]
async fn a_lan_proxy_serves_the_local_name_with_the_services_own_host_and_a_loopback_proxy_refuses_it()
 {
    let port = backend("web").await;
    let routes = [("web.shop.localhost", port, OWNER)];
    let lan = proxy_settings(
        &routes,
        Settings {
            lan: true,
            ..Settings::default()
        },
    )
    .await;
    let (s, _, body) = get(&lan, "web-shop.local", "/", "").await;
    assert_eq!(s, 200, "{body}");
    assert!(
        body.contains("host=web.shop.localhost ") && body.contains("xfh=web-shop.local "),
        "{body}"
    );
    let (s, _, body) = get(&lan, "web.shop.localhost", "/", "").await;
    assert_eq!(
        s, 200,
        "the .localhost name still works on a LAN proxy: {body}"
    );
    let (s, _, _) = get(&lan, "other-shop.local", "/", "").await;
    assert_eq!(s, 404, "a .local name no route has");

    let local = proxy(&routes).await;
    let (s, _, _) = get(&local, "web-shop.local", "/", "").await;
    assert_eq!(s, 421, "a proxy without --lan serves no .local name");
}

#[test]
fn only_a_lan_bind_listens_beyond_loopback() {
    let (ls, _) = bind(&[0]).unwrap();
    assert!(
        ls.iter()
            .all(|l| l.local_addr().unwrap().ip().is_loopback())
    );
    let (ls, _) = bind_lan(&[0]).unwrap();
    assert!(
        ls.iter()
            .any(|l| l.local_addr().unwrap().ip().is_unspecified())
    );
}

// #882: flattening to one `.local` label can give two hostnames the same name (`web-shop.x` and `web.shop-x` are both
// `web-shop-x.local`). Neither is picked silently: the device gets a 409 that names both.
#[tokio::test]
async fn a_local_name_two_routes_flatten_to_is_refused_and_names_both() {
    let port = backend("web").await;
    let lan = proxy_settings(
        &[
            ("web-shop.x.localhost", port, OWNER),
            ("web.shop-x.localhost", port, OWNER),
        ],
        Settings {
            lan: true,
            ..Settings::default()
        },
    )
    .await;
    let (s, _, body) = get(&lan, "web-shop-x.local", "/", "").await;
    assert_eq!(s, 409, "{body}");
    assert!(
        body.contains("ambiguous_name")
            && body.contains("web-shop.x.localhost")
            && body.contains("web.shop-x.localhost"),
        "{body}"
    );
    let (s, _, _) = get(&lan, "web.shop-x.localhost", "/", "").await;
    assert_eq!(s, 200, "each .localhost name still works");
}

// #880: a browser (the desktop's embedded one, or any) that opens a name nothing serves got raw JSON. It gets the same
// JSON as a page, with the served names as links; a program (no `text/html` in Accept) keeps the JSON byte for byte.
#[tokio::test]
async fn a_browser_gets_the_proxys_own_error_as_a_page_with_links_and_a_program_keeps_the_json() {
    let port = backend("web").await;
    let p = proxy(&[("web.shop.localhost", port, OWNER)]).await;
    let (s, head, body) = get(&p, "api.shop.localhost", "/", "Accept: text/html,*/*\r\n").await;
    assert_eq!(s, 404);
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: text/html"),
        "{head}"
    );
    assert!(body.contains("not_found"), "{body}");
    assert!(
        body.contains(&format!("href=\"http://web.shop.localhost:{}\"", p.port)),
        "the served name is a link: {body}"
    );
    let (s, head, body) = get(&p, "api.shop.localhost", "/", "").await;
    assert_eq!(s, 404);
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: application/json"),
        "{head}"
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&body).unwrap()["error"],
        "not_found"
    );
    // A page the service itself answers is never rewritten, whatever the browser accepts.
    let (s, _, body) = get(&p, "web.shop.localhost", "/", "Accept: text/html\r\n").await;
    assert_eq!(s, 200);
    assert!(body.starts_with("web host="), "{body}");
}

// The page reflects the request's Host (client-controlled): every value is escaped, so a name with markup is text.
// A `502` page carries the same facts as its JSON (state, next step).
#[tokio::test]
async fn the_error_page_escapes_what_the_client_sent_and_a_502_page_keeps_its_facts() {
    let p = proxy(&[]).await;
    let (s, _, body) = get(
        &p,
        "<script>alert(1)</script>.localhost",
        "/",
        "Accept: text/html\r\n",
    )
    .await;
    assert_eq!(s, 404);
    assert!(!body.contains("<script>"), "{body}");
    assert!(body.contains("&lt;script&gt;"), "{body}");

    let closed = {
        let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        l.local_addr().unwrap().port()
    };
    let p = proxy(&[("api.shop.localhost", closed, OWNER)]).await;
    let (s, head, body) = get(&p, "api.shop.localhost", "/", "Accept: text/html\r\n").await;
    assert_eq!(s, 502);
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: text/html"),
        "{head}"
    );
    assert!(
        body.contains("bad_gateway") && body.contains("&quot;next&quot;"),
        "{body}"
    );
}

// #1284: the proxy answers every request, whatever the upstream does. `hold` bounds getting connected, `response` the
// wait for the answer's head; a slow but alive service, a stream, a websocket or a slow upload is never cut.

/// A backend whose connections are handled by `f` (each in its own task).
async fn scripted<F, Fut>(f: F) -> u16
where
    F: Fn(TcpStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let (s, _) = l.accept().await.unwrap();
            tokio::spawn(f(s));
        }
    });
    port
}

/// A proxy for `api.shop.localhost` -> `port` with these limits.
async fn limited(port: u16, hold: Duration, response: Duration) -> Proxy {
    proxy_settings(
        &[("api.shop.localhost", port, OWNER)],
        Settings {
            hold,
            response,
            ..Settings::default()
        },
    )
    .await
}

/// [`get`] that must be answered within `bound`; the answer and how long it took.
async fn answered_within(p: &Proxy, bound: Duration) -> ((u16, String, String), Duration) {
    let began = Instant::now();
    let r = tokio::time::timeout(bound, get(p, "api.shop.localhost", "/", ""))
        .await
        .unwrap_or_else(|_| panic!("no answer within {bound:?}"));
    (r, began.elapsed())
}

#[tokio::test]
async fn an_upstream_that_accepts_and_never_answers_gets_a_504_naming_the_service_at_the_response_limit()
 {
    let port = scripted(|mut s| async move {
        let _ = read_head(&mut s).await;
        std::future::pending::<()>().await;
    })
    .await;
    let p = limited(port, Duration::from_millis(300), Duration::from_secs(1)).await;
    let ((status, head, body), took) = answered_within(&p, Duration::from_secs(4)).await;
    assert_eq!(status, 504, "{head}\n{body}");
    assert!(
        head.to_ascii_lowercase().contains("x-atlas-proxy: 1"),
        "{head}"
    );
    let v = json(&body);
    assert_eq!(v["error"], "gateway_timeout");
    assert_eq!(v["service"], "api");
    let message = v["message"].as_str().unwrap();
    assert!(
        message.contains("api") && message.contains("no answer"),
        "{message}"
    );
    assert!(took >= Duration::from_secs(1), "cut early: {took:?}");
}

/// A loopback port where a connect never completes, and what keeps it so. macOS drops the SYN of a socket that is
/// bound and does not listen (what python's `http.server` is for as long as it looks its host name up); Linux drops
/// the SYN once the accept queue of a listener is full.
#[cfg(unix)]
fn handshake_never_completes() -> (u16, Vec<Box<dyn std::any::Any>>) {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let port = socket.local_addr().unwrap().port();
    let mut keep: Vec<Box<dyn std::any::Any>> = Vec::new();
    if cfg!(target_os = "macos") {
        keep.push(Box::new(socket));
    } else {
        keep.push(Box::new(socket.listen(0).unwrap()));
        for _ in 0..64 {
            match std::net::TcpStream::connect_timeout(
                &(Ipv4Addr::LOCALHOST, port).into(),
                Duration::from_millis(200),
            ) {
                Ok(s) => keep.push(Box::new(s)),
                Err(_) => break,
            }
        }
    }
    let probe = std::net::TcpStream::connect_timeout(
        &(Ipv4Addr::LOCALHOST, port).into(),
        Duration::from_millis(300),
    );
    assert!(
        probe
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::TimedOut),
        "expected a connect that hangs, got {probe:?}"
    );
    (port, keep)
}

#[cfg(unix)]
#[tokio::test]
async fn an_upstream_that_never_completes_the_handshake_gets_an_answer_within_the_hold() {
    let (port, _kept) = handshake_never_completes();
    let p = limited(port, Duration::from_millis(500), Duration::from_secs(60)).await;
    let ((status, head, body), took) = answered_within(&p, Duration::from_secs(4)).await;
    assert!(matches!(status, 502 | 504), "{status} {head}\n{body}");
    let v = json(&body);
    assert_eq!(v["service"], "api", "{body}");
    assert!(
        v["message"].as_str().unwrap().contains(&port.to_string()),
        "{body}"
    );
    assert!(took < Duration::from_secs(3), "held {took:?}");
}

#[tokio::test]
async fn an_answer_that_begins_after_the_hold_is_over_passes_through() {
    let port = scripted(|mut s| async move {
        let _ = read_head(&mut s).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nslow")
            .await;
    })
    .await;
    let p = limited(port, Duration::from_millis(300), Duration::from_secs(10)).await;
    let ((status, _, body), took) = answered_within(&p, Duration::from_secs(5)).await;
    assert_eq!((status, body.as_str()), (200, "slow"));
    assert!(took >= Duration::from_millis(1500), "{took:?}");
}

#[tokio::test]
async fn a_client_that_goes_away_frees_the_service_at_once() {
    let (seen, mut events) = tokio::sync::mpsc::unbounded_channel();
    let port = scripted(move |mut s| {
        let seen = seen.clone();
        async move {
            let _ = read_head(&mut s).await;
            let _ = seen.send("asked");
            let _ = s.read(&mut [0u8; 1]).await;
            let _ = seen.send("closed");
        }
    })
    .await;
    let p = limited(port, Duration::from_millis(300), RESPONSE).await;
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, p.port))
        .await
        .unwrap();
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: api.shop.localhost\r\n\r\n")
        .await
        .unwrap();
    for expected in ["asked", "closed"] {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
        assert_eq!(event, Ok(Some(expected)));
        if expected == "asked" {
            client.shutdown().await.unwrap();
        }
    }
}

#[tokio::test]
async fn a_service_that_closes_without_answering_is_a_502_at_once() {
    let port = scripted(|mut s| async move {
        let _ = read_head(&mut s).await;
    })
    .await;
    let p = limited(port, Duration::from_millis(300), RESPONSE).await;
    let ((status, _, body), _) = answered_within(&p, Duration::from_secs(5)).await;
    assert_eq!(status, 502, "{body}");
}

#[tokio::test]
async fn a_websocket_open_for_longer_than_the_hold_is_not_cut() {
    let port = backend("ws").await;
    let p = limited(port, Duration::from_millis(300), Duration::from_millis(300)).await;
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, p.port))
        .await
        .unwrap();
    s.write_all(b"GET /hmr HTTP/1.1\r\nHost: api.shop.localhost\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n")
        .await
        .unwrap();
    let head = tokio::time::timeout(Duration::from_secs(5), read_head(&mut s))
        .await
        .unwrap();
    assert!(head.starts_with("HTTP/1.1 101"), "{head}");
    tokio::time::sleep(Duration::from_millis(1000)).await;
    s.write_all(b"late").await.unwrap();
    let mut buf = [0u8; 4];
    tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&buf, b"late");
}

// Server-sent events: the head comes at once, the body goes on for longer than the hold.
#[tokio::test]
async fn a_response_body_that_streams_for_longer_than_the_hold_is_not_cut() {
    let port = scripted(|mut s| async move {
        let _ = read_head(&mut s).await;
        let _ = s
            .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\none\r\n")
            .await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        let _ = s.write_all(b"3\r\ntwo\r\n0\r\n\r\n").await;
    })
    .await;
    let p = limited(port, Duration::from_millis(300), Duration::from_millis(300)).await;
    let ((status, _, body), took) = answered_within(&p, Duration::from_secs(5)).await;
    assert_eq!(status, 200);
    assert!(body.contains("one") && body.contains("two"), "{body:?}");
    assert!(took >= Duration::from_millis(900), "{took:?}");
}

// The clock for the answer starts once the request has been sent: a slow upload is not a hung upstream.
#[tokio::test]
async fn an_upload_slower_than_the_hold_is_answered_once_it_is_sent() {
    let port = scripted(|mut s| async move {
        let head = read_head(&mut s).await;
        let len: usize = head
            .lines()
            .find_map(|l| {
                l.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .map(|v| v.trim().parse().unwrap())
            })
            .unwrap();
        let mut body = vec![0u8; len];
        s.read_exact(&mut body).await.unwrap();
        let out = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = s.write_all(out.as_bytes()).await;
        let _ = s.write_all(&body).await;
    })
    .await;
    let p = limited(port, Duration::from_millis(300), Duration::from_millis(300)).await;
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, p.port))
        .await
        .unwrap();
    s.write_all(b"POST /up HTTP/1.1\r\nHost: api.shop.localhost\r\nContent-Length: 4\r\nConnection: close\r\n\r\nab")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    s.write_all(b"cd").await.unwrap();
    let mut out = String::new();
    tokio::time::timeout(Duration::from_secs(5), s.read_to_string(&mut out))
        .await
        .unwrap()
        .unwrap();
    assert!(
        out.starts_with("HTTP/1.1 200") && out.ends_with("abcd"),
        "{out}"
    );
}

// The ask to start a service is part of the hold: a run that takes the ask and never replies cannot hold a request.
#[tokio::test]
async fn a_run_that_never_answers_the_start_ask_cannot_hold_a_request_past_the_hold() {
    let root = tempfile::tempdir().unwrap();
    write_state(root.path(), "stopped", None);
    let service = Reserved::new();
    let start: Starter = Arc::new(|_, _| Box::pin(std::future::pending()));
    let p = proxy_with(
        root.path(),
        service.port,
        Settings {
            hold: Duration::from_millis(500),
            start: Some(start),
            ..Settings::default()
        },
        true,
    )
    .await;
    let ((status, _, body), took) = answered_within(&p, Duration::from_secs(4)).await;
    assert_eq!(status, 502, "{body}");
    assert!(
        json(&body)["message"].as_str().unwrap().contains("start"),
        "{body}"
    );
    assert!(took < Duration::from_secs(3), "{took:?}");
}

// A service that stops reading the upload is as hung as one that never answers.
#[tokio::test]
async fn an_upstream_that_stops_reading_an_upload_gets_a_504() {
    let port = scripted(|mut s| async move {
        let _ = read_head(&mut s).await;
        std::future::pending::<()>().await;
    })
    .await;
    let p = limited(port, Duration::from_millis(300), Duration::from_millis(500)).await;
    let (mut read, mut write) = TcpStream::connect((Ipv4Addr::LOCALHOST, p.port))
        .await
        .unwrap()
        .into_split();
    // Far more than the socket buffers on the way hold.
    tokio::spawn(async move {
        let _ = write
            .write_all(b"POST /up HTTP/1.1\r\nHost: api.shop.localhost\r\nContent-Length: 67108864\r\n\r\n")
            .await;
        let _ = write.write_all(&vec![0u8; 64 << 20]).await;
    });
    let mut status = [0u8; 12];
    tokio::time::timeout(Duration::from_secs(5), read.read_exact(&mut status))
        .await
        .expect("no answer within 5s")
        .unwrap();
    assert_eq!(&status, b"HTTP/1.1 504");
}
