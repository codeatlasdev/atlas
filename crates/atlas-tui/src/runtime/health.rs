use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::LazyLock;
use std::time::Duration;

use tokio::net::TcpStream;

/// One shared client: redirects are not followed (a 3xx already proves the app
/// is serving) and system proxies are ignored (health targets are local).
static HTTP: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
    // `ring` instead of aws-lc-rs: no C/cmake build (42 s of every clean build). reqwest then
    // needs the provider installed by us, once, before the first client.
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .ok()
});

/// Real HTTP probe for a service's `health:` URL: `GET`, healthy on 2xx/3xx.
/// The whole request is bounded by `timeout`. Connection errors, timeouts,
/// 4xx and 5xx are unhealthy. `https://` works (rustls).
pub async fn check_http(url: &str, timeout: Duration) -> bool {
    let Some(client) = HTTP.as_ref() else {
        return false;
    };
    match client.get(url).timeout(timeout).send().await {
        Ok(resp) => {
            let s = resp.status();
            s.is_success() || s.is_redirection()
        }
        Err(_) => false,
    }
}

/// `GET url`, bounded by `timeout`: the status code, or a one-line reason
/// (`timed out after 2s`, `connection refused`, …). The readiness probe judges the code.
pub async fn http_status(url: &str, timeout: Duration) -> Result<u16, String> {
    let Some(client) = HTTP.as_ref() else {
        return Err("http client unavailable".into());
    };
    match client.get(url).timeout(timeout).send().await {
        Ok(resp) => Ok(resp.status().as_u16()),
        Err(e) if e.is_timeout() => Err(format!("timed out after {}s", timeout.as_secs())),
        Err(e) if e.is_connect() => Err("connection refused".into()),
        Err(e) => Err(e.without_url().to_string()),
    }
}

pub async fn check_port(host: &str, port: u16, timeout: Duration) -> bool {
    tokio::time::timeout(timeout, TcpStream::connect((host, port)))
        .await
        .map(|r| r.is_ok())
        .unwrap_or(false)
}

/// The loopback addresses a dev server may listen on. A server bound to `localhost` takes whichever
/// family the host resolves first (`::1` on macOS with Node), so a probe of `127.0.0.1` alone reports a
/// serving site as down.
const LOOPBACKS: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::LOCALHOST),
    IpAddr::V6(Ipv6Addr::LOCALHOST),
];

/// The loopback address (`127.0.0.1` first, then `::1`) that accepts a connection on `port`, or `None`
/// when neither does. Both are tried at once, so a hung family costs one `timeout`, never two.
pub async fn loopback_listener(port: u16, timeout: Duration) -> Option<IpAddr> {
    let connect = |ip: IpAddr| async move {
        tokio::time::timeout(timeout, TcpStream::connect(SocketAddr::new(ip, port)))
            .await
            .is_ok_and(|r| r.is_ok())
    };
    first_up(connect(LOOPBACKS[0]), connect(LOOPBACKS[1]))
        .await
        .map(|i| LOOPBACKS[i])
}

/// The first of two connections, tried at once, that is up. The second is waited for only when the first is down.
async fn first_up(
    first: impl Future<Output = bool>,
    second: impl Future<Output = bool>,
) -> Option<usize> {
    tokio::pin!(first, second);
    tokio::select! {
        biased;
        up = &mut first => if up { Some(0) } else { second.await.then_some(1) },
        other = &mut second => if first.await { Some(0) } else { other.then_some(1) },
    }
}

/// [`loopback_listener`] as a yes/no: a service listening on either loopback family is up.
pub async fn check_loopback_port(port: u16, timeout: Duration) -> bool {
    loopback_listener(port, timeout).await.is_some()
}

/// One probe of a service's declared endpoint: its `health:` URL, else its port (on either loopback).
/// `None` when it declares neither (the caller decides what "alive" means then).
pub async fn probe(health_url: Option<&str>, port: Option<u16>, timeout: Duration) -> Option<bool> {
    if let Some(url) = health_url {
        Some(check_http(url, timeout).await)
    } else if let Some(port) = port {
        Some(check_loopback_port(port, timeout).await)
    } else {
        None
    }
}

/// How long a web server has to say something before the connection counts as unanswered. Longer than a liveness
/// probe: a dev server compiles its first page while the request waits.
const ANSWER_WAIT: Duration = Duration::from_secs(10);

/// Whether the server on `port` answers a request: `None` when nothing listens, `Some(false)` when it accepts the
/// connection and stays silent. Any bytes count, and so does the server closing: a `404`, a `500`, a TLS alert from an
/// HTTPS-only server or a database hanging up on a request it cannot read are all a server that is serving.
pub async fn answers(port: u16, connect: Duration, silent: impl FnOnce()) -> Option<bool> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let ip = loopback_listener(port, connect).await?;
    let mut stream = TcpStream::connect(SocketAddr::new(ip, port)).await.ok()?;
    silent();
    let request = format!("GET / HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n");
    Some(
        tokio::time::timeout(ANSWER_WAIT, async {
            // A write or read error is the server ending the connection: it answered.
            if stream.write_all(request.as_bytes()).await.is_ok() {
                let _ = stream.read(&mut [0u8; 1]).await;
            }
        })
        .await
        .is_ok(),
    )
}

/// Poll `host:port` every 500 ms until it accepts a connection or `timeout` expires.
/// Use this instead of `check_port` when a service may need time to start (e.g. postgres).
pub async fn wait_for_port(host: &str, port: u16, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if TcpStream::connect((host, port)).await.is_ok() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Poll until `host:port` stops accepting connections (port is free) or timeout expires.
/// Use before spawning a session that needs exclusive access to a port.
pub async fn wait_port_free(host: &str, port: u16, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if TcpStream::connect((host, port)).await.is_err() {
            return true; // port is free
        }
        if tokio::time::Instant::now() >= deadline {
            return false; // timed out waiting
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

pub async fn check_process_alive(pid: u32) -> bool {
    #[cfg(unix)]
    {
        use nix::sys::signal;
        use nix::unistd::Pid;
        signal::kill(Pid::from_raw(pid as i32), None).is_ok()
    }
    #[cfg(windows)]
    {
        atlas_core::sys::pid_alive(pid)
    }
}

/// A listener on `[::1]` only, and an unlistened IPv4 socket holding the same port number on `127.0.0.1` so that nothing
/// else can listen there: the tests of a service on the IPv6 loopback alone. `None` when this host has no IPv6 loopback
/// (`ATLAS_REQUIRE_IPV6=1`, set on the CI runners that have one, makes that a panic: a silent skip there would let the
/// test pass without running).
///
/// Why not `[::1]:0`: the ports of the two families are separate, so the kernel may hand out a number that a stranger's
/// `127.0.0.1` listener already holds, or hand it to one a moment later. `port_owner` then names the stranger as the
/// holder of the service's port (the watcher never promotes it, the `Elapsed` of #1202 after 60 s) and a probe of
/// `127.0.0.1` answers. The port comes from 20000-29999, a range no OS gives to a `:0` bind (Linux starts at 32768,
/// macOS and Windows at 49152); the IPv4 socket is bound without `SO_REUSEADDR`, which keeps every other bind of that
/// number on `127.0.0.1` out.
#[cfg(test)]
pub(crate) async fn listen_ipv6_only() -> Option<(tokio::net::TcpListener, tokio::net::TcpSocket)> {
    const FIRST: u64 = 20_000;
    const COUNT: u64 = 10_000;
    let start = u64::from(std::process::id())
        .wrapping_mul(2_654_435_761)
        .wrapping_add(u64::from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos(),
        ));
    for i in 0..COUNT {
        let port = (FIRST + start.wrapping_add(i) % COUNT) as u16;
        let reservation = tokio::net::TcpSocket::new_v4().unwrap();
        if reservation
            .bind(SocketAddr::from(([127, 0, 0, 1], port)))
            .is_err()
        {
            continue; // a listener of another test or program holds it
        }
        match tokio::net::TcpListener::bind(SocketAddr::new(LOOPBACKS[1], port)).await {
            Ok(listener) => return Some((listener, reservation)),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => continue,
            Err(e) => {
                assert!(
                    !std::env::var("ATLAS_REQUIRE_IPV6").is_ok_and(|v| v == "1"),
                    "ATLAS_REQUIRE_IPV6=1 but this host cannot listen on [::1]: {e}"
                );
                // i18n-ignore: a test diagnostic, never shown to a user
                eprintln!("skipped: this host has no IPv6 loopback ({e})");
                return None;
            }
        }
    }
    panic!("no free port in {FIRST}..{}", FIRST + COUNT);
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn test_check_port_localhost() {
        // Port 1 should be closed (reserved, no service running)
        let result = check_port("127.0.0.1", 1, Duration::from_millis(100)).await;
        assert!(!result);
    }

    #[tokio::test]
    async fn test_check_process_alive_self() {
        let pid = std::process::id();
        assert!(check_process_alive(pid).await);
    }

    #[tokio::test]
    async fn test_check_process_alive_nonexistent() {
        // PID 999999 almost certainly doesn't exist
        assert!(!check_process_alive(999_999).await);
    }

    /// Serve one canned status line per connection, in order; `None` = accept and never
    /// answer, holding the connection until the client drops it (to exercise the timeout).
    async fn serve(statuses: Vec<Option<&'static str>>) -> u16 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for status in statuses {
                let (mut sock, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    match status {
                        Some(line) => {
                            let resp = format!(
                                "HTTP/1.1 {line}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = sock.write_all(resp.as_bytes()).await;
                            let _ = sock.shutdown().await;
                        }
                        None => while sock.read(&mut buf).await.is_ok_and(|n| n > 0) {},
                    }
                });
            }
        });
        port
    }

    #[tokio::test]
    async fn http_unhealthy_on_500_then_healthy_on_200() {
        let port = serve(vec![Some("500 Internal Server Error"), Some("200 OK")]).await;
        let url = format!("http://127.0.0.1:{port}/health");
        let t = Duration::from_secs(2);
        assert!(!check_http(&url, t).await, "500 must be unhealthy");
        assert!(check_http(&url, t).await, "200 must be healthy");
    }

    #[tokio::test]
    async fn http_3xx_healthy_4xx_unhealthy_redirect_not_followed() {
        let port = serve(vec![
            Some("302 Found"),
            Some("404 Not Found"),
            Some("503 Service Unavailable"),
        ])
        .await;
        let url = format!("http://127.0.0.1:{port}/");
        let t = Duration::from_secs(2);
        assert!(check_http(&url, t).await, "302 counts as healthy");
        assert!(!check_http(&url, t).await, "404 is unhealthy");
        assert!(!check_http(&url, t).await, "503 is unhealthy");
    }

    #[tokio::test]
    async fn http_timeout_and_refused_are_unhealthy() {
        let port = serve(vec![None]).await;
        let url = format!("http://127.0.0.1:{port}/");
        // The server holds the connection open and never answers: only the request timeout can end
        // the call. Without it the probe waits for ever, and the hang ceiling fails the test.
        let hung = tokio::time::timeout(
            atlas_core::scaling::HANG,
            check_http(&url, Duration::from_millis(300)),
        )
        .await;
        assert_eq!(
            hung,
            Ok(false),
            "a server that never answers is unhealthy, not waited for"
        );
        assert!(!check_http("http://127.0.0.1:1/", Duration::from_millis(300)).await);
        assert!(!check_http("not a url", Duration::from_millis(300)).await);
    }

    /// A port nothing listens on: bind to learn a free one, then drop the listener.
    async fn closed_port() -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    }

    // Field report #838: Astro/Vite on macOS listen on `[::1]` only (Node resolves `localhost` to `::1`),
    // and a probe of `127.0.0.1` alone kept the service `starting` while it answered every request.
    #[tokio::test]
    async fn a_service_listening_on_ipv6_loopback_only_is_up() {
        let Some((listener, _v4_reservation)) = listen_ipv6_only().await else {
            return;
        };
        let port = listener.local_addr().unwrap().port();
        let t = Duration::from_secs(2);
        assert!(
            !check_port("127.0.0.1", port, t).await,
            "precondition: the IPv4 loopback refuses (single-family listener)"
        );
        assert_eq!(
            loopback_listener(port, t).await,
            Some(IpAddr::V6(Ipv6Addr::LOCALHOST))
        );
        assert_eq!(probe(None, Some(port), t).await, Some(true));
        drop(listener);
        assert_eq!(
            probe(None, Some(port), t).await,
            Some(false),
            "closed again"
        );
    }

    // Windows takes about 2 s to refuse a connection to the family nobody listens on: every probe of a server on
    // `127.0.0.1` waited for `::1` too, and a start timeout of 1 s passed before the answer it already had.
    #[tokio::test]
    async fn an_address_that_accepts_is_not_held_up_by_the_other() {
        let slow = std::future::pending::<bool>;
        let up = tokio::time::timeout(atlas_core::scaling::HANG, first_up(async { true }, slow()));
        assert_eq!(up.await, Ok(Some(0)));
        assert_eq!(first_up(async { false }, async { true }).await, Some(1));
        assert_eq!(first_up(async { true }, async { true }).await, Some(0));
        assert_eq!(first_up(async { false }, async { false }).await, None);
    }

    #[tokio::test]
    async fn a_service_listening_on_ipv4_loopback_only_is_up_and_a_closed_port_is_not() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let t = Duration::from_secs(2);
        assert_eq!(
            loopback_listener(port, t).await,
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST))
        );
        drop(listener);
        assert_eq!(loopback_listener(closed_port().await, t).await, None);
        assert_eq!(probe(None, None, t).await, None, "nothing declared");
    }
}
