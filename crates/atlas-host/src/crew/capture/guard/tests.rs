//! The decision (ranges, listener ownership from a `/proc/net/tcp` text, names) and the proxy with real sockets.

use super::*;
use crate::crew::capture::spec::open_egress;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The lookup of denied names a test gives: none resolve to anything (the system's resolver is never asked in a test).
fn no_names() -> Arc<DenyNames> {
    DenyNames::new(|_| vec![])
}

const ME: u32 = 1001;
const OTHER: u32 = 1002;

/// A `/proc/net/tcp` text: one LISTEN row per `(address, port, uid)`, plus the header and a row in each state that is
/// not LISTEN (an open connection and a socket in TIME_WAIT hold a port too, but nothing answers there).
pub(crate) fn tcp(rows: &[(&str, u16, u32)]) -> String {
    let mut t = String::from(
        "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n",
    );
    for (i, (ip, port, uid)) in rows.iter().enumerate() {
        t.push_str(&format!(
            "  {i}: {}:{port:04X} 00000000:0000 0A 00000000:00000000 00:00000000 00000000  {uid}        0 {} 1 0000000000000000 100 0 0 10 0\n",
            hex_ip(ip),
            10_000 + i
        ));
    }
    t.push_str("   9: 0100007F:1770 0100007F:D431 01 00000000:00000000 00:00000000 00000000  1001        0 99 1 0\n");
    t.push_str("  10: 0100007F:1771 0100007F:D432 06 00000000:00000000 00:00000000 00000000  1001        0 0 1 0\n");
    t
}

/// An address the way the kernel prints it (IPv4: one little-endian word; IPv6: four).
fn hex_ip(ip: &str) -> String {
    match ip.parse::<IpAddr>().unwrap() {
        IpAddr::V4(v4) => format!("{:08X}", u32::from(v4).swap_bytes()),
        IpAddr::V6(v6) => {
            let b = u128::from(v6);
            (0..4)
                .map(|i| format!("{:08X}", ((b >> (96 - 32 * i)) as u32).swap_bytes()))
                .collect()
        }
    }
}

fn judged(ip: &str, port: u16, table: &str, local: bool) -> Result<(), String> {
    judge(
        ip,
        ip.parse().unwrap(),
        port,
        ME,
        table,
        local,
        &open_egress(),
    )
}

// Security review 4, C1: the metadata service and every private range a crewmate's firewall chain drops were open
// to a capture, which runs as the crew user outside that chain. The ranges are the chain's (`NEVER`, `NEVER6`).
#[test]
fn private_link_local_metadata_and_cgnat_addresses_are_refused_in_every_notation() {
    for ip in [
        "10.0.0.1",
        "10.255.255.255",
        "172.16.0.1",
        "172.31.255.255",
        "192.168.1.1",
        "169.254.169.254",
        "169.254.0.1",
        "100.64.0.1",
        "100.127.255.255",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        // NAT64 carries IPv4 addresses, the private ones too (security review 5).
        "64:ff9b::a00:1",
        "64:ff9b::a9fe:a9fe",
        // The local-use NAT64 prefix (RFC 8215) too (review 6).
        "64:ff9b:1::a00:1",
        "64:ff9b:1:ffff:ffff:ffff:a9fe:a9fe",
        // The same address in IPv6 clothes.
        "::ffff:169.254.169.254",
        "::ffff:10.1.2.3",
        "0.0.0.0",
        "::",
        "::ffff:0.0.0.0",
        "255.255.255.255",
        "224.0.0.1",
    ] {
        let why = judged(ip, 80, &tcp(&[]), false).unwrap_err();
        assert!(
            why.contains("private, link-local or metadata"),
            "{ip}: {why}"
        );
    }
    // A listener of the asking user's own does not open a private address: only this machine's ports are decided by owner.
    assert!(judged("10.0.0.5", 5173, &tcp(&[("10.0.0.5", 5173, ME)]), false).is_err());
}

// Security review 5, N2: a connect to `::` lands on `::1` (and to `0.0.0.0` on 127.0.0.1), so the unspecified address
// was a way to reach another crewmate's `[::1]` server while only one's own `0.0.0.0` socket was looked at.
#[test]
fn an_unspecified_address_is_refused_even_when_my_own_wildcard_listener_is_on_the_port() {
    let table = tcp(&[
        ("::1", 5173, OTHER),
        ("0.0.0.0", 5173, ME),
        ("::", 5174, ME),
    ]);
    for ip in ["::", "0.0.0.0"] {
        for local in [true, false] {
            let why = judged(ip, 5173, &table, local).unwrap_err();
            assert!(
                why.contains("private, link-local or metadata"),
                "{ip}: {why}"
            );
        }
        assert!(
            judged(ip, 5174, &table, true).is_err(),
            "{ip} even for my own `::` server"
        );
    }
}

// An IPv4 wildcard socket is IPv4 only: it never stands for an IPv6 address (an IPv6 wildcard may stand for IPv4).
#[test]
fn an_ipv4_wildcard_listener_does_not_cover_an_ipv6_address() {
    let table = tcp(&[("0.0.0.0", 5173, ME), ("::", 5175, ME)]);
    assert!(
        judged("::1", 5173, &table, true).is_err(),
        "::1 is not served by 0.0.0.0"
    );
    assert!(judged("127.0.0.1", 5173, &table, true).is_ok());
    assert!(
        judged("::1", 5175, &table, true).is_ok()
            && judged("127.0.0.1", 5175, &table, true).is_ok()
    );
    // B on `[::1]` only, me on `0.0.0.0`: the very listener table of the attack, asking for ::1 itself.
    let table = tcp(&[("::1", 5173, OTHER), ("0.0.0.0", 5173, ME)]);
    assert!(judged("::1", 5173, &table, true).is_err());
}

#[test]
fn the_edges_of_the_private_ranges_are_public() {
    for ip in [
        "172.15.255.255",
        "172.32.0.1",
        "100.63.255.255",
        "100.128.0.1",
        "11.0.0.1",
        "169.253.255.255",
        "169.255.0.1",
        "192.167.255.255",
        "192.169.0.1",
        "8.8.8.8",
        "2606:4700::1111",
        "fbff::1",
        "fec0::1",
    ] {
        assert_eq!(judged(ip, 443, &tcp(&[]), false), Ok(()), "{ip}");
    }
}

// The decision for this machine's own ports is by who listens: the page of crewmate A may load A's server and nobody
// else's. Rows are real `/proc/net/tcp` lines (see `tcp`): IPv4 words are little-endian, the port is hex.
#[test]
fn a_port_of_this_machine_is_loaded_only_when_every_socket_listening_on_it_is_the_askers() {
    let table = tcp(&[
        ("127.0.0.1", 5173, ME),
        ("127.0.0.1", 5174, OTHER),
        ("0.0.0.0", 8080, OTHER),
        ("::1", 3000, OTHER),
        ("::", 9000, ME),
        ("127.0.0.1", 7000, ME),
        ("127.0.0.1", 7000, OTHER),
    ]);
    let ok = |ip: &str, port| judged(ip, port, &table, true).is_ok();
    assert!(ok("127.0.0.1", 5173), "my own server");
    assert!(!ok("127.0.0.1", 5174), "another crewmate's server");
    assert!(
        !ok("127.0.0.1", 8080),
        "another crewmate's, on every address"
    );
    assert!(!ok("::1", 3000), "another crewmate's, over IPv6");
    assert!(
        ok("::1", 9000) && ok("127.0.0.1", 9000),
        "mine on `::` is reached on both"
    );
    assert!(
        !ok("127.0.0.1", 7000),
        "a port both of us listen on (SO_REUSEPORT) is not only mine"
    );
    assert!(!ok("127.0.0.1", 6000), "nothing listens");
    // An open connection or a TIME_WAIT row of mine on a port is not a server of mine.
    assert!(!ok("127.0.0.1", 0x1770) && !ok("127.0.0.1", 0x1771));
    // The wildcard `0.0.0.0` row of another user covers 127.0.0.2 as well.
    assert!(!ok("127.0.0.2", 8080));
    // This machine's other address (an interface's) is decided the same way, not waved through as "public".
    let table = tcp(&[("203.0.113.5", 3000, OTHER), ("0.0.0.0", 3001, ME)]);
    assert!(judged("203.0.113.5", 3000, &table, true).is_err());
    assert!(judged("203.0.113.5", 3001, &table, true).is_ok());
    // Not this machine's: the table is not asked.
    assert!(judged("203.0.113.5", 3000, &table, false).is_ok());
}

#[test]
fn the_kernels_address_notation_is_read_back_exactly() {
    assert_eq!(parse_hex_ip("0100007F"), Some("127.0.0.1".parse().unwrap()));
    assert_eq!(parse_hex_ip("00000000"), Some("0.0.0.0".parse().unwrap()));
    assert_eq!(parse_hex_ip(&hex_ip("::1")), Some("::1".parse().unwrap()));
    assert_eq!(
        parse_hex_ip(&hex_ip("fe80::dead:beef")),
        Some("fe80::dead:beef".parse().unwrap())
    );
    // A dual-stack socket's address is printed as IPv4-mapped IPv6.
    assert_eq!(
        parse_hex_ip("0000000000000000FFFF00000100007F"),
        Some("127.0.0.1".parse().unwrap())
    );
    assert_eq!(parse_hex_ip("zz"), None);
    let l = listeners(&tcp(&[("127.0.0.1", 5173, ME)]));
    assert_eq!(
        l,
        [Listener {
            ip: "127.0.0.1".parse().unwrap(),
            port: 5173,
            uid: ME
        }]
    );
}

// The URL a check or a proxy request names: userinfo is not the host (`http://127.0.0.1@evil.com` goes to evil.com;
// `http://evil.com@127.0.0.1` to loopback), brackets hold an IPv6 literal, and the scheme gives the port.
#[test]
fn the_host_of_a_url_is_the_one_a_browser_connects_to() {
    let a = |u| authority(u);
    assert_eq!(
        a("http://127.0.0.1:5173/x"),
        Some(("127.0.0.1".into(), 5173))
    );
    assert_eq!(a("https://example.com/"), Some(("example.com".into(), 443)));
    assert_eq!(
        a("http://example.com?q=1"),
        Some(("example.com".into(), 80))
    );
    assert_eq!(
        a("http://evil.com@127.0.0.1:80/"),
        Some(("127.0.0.1".into(), 80))
    );
    assert_eq!(
        a("http://127.0.0.1@example.com/"),
        Some(("example.com".into(), 80))
    );
    assert_eq!(a("http://[::1]:3000/"), Some(("::1".into(), 3000)));
    assert_eq!(a("http://[fe80::1]/"), Some(("fe80::1".into(), 80)));
    assert_eq!(a("HTTP://Localhost/"), Some(("Localhost".into(), 80)));
    assert_eq!(a("file:///etc/passwd"), None);
    assert_eq!(a("http://:80/"), None);
    assert_eq!(a("http://host:notaport/"), None);
}

#[test]
fn an_address_of_this_machine_is_told_from_a_remote_one() {
    assert!(is_local("127.0.0.1".parse().unwrap()));
    assert!(is_local("::1".parse().unwrap()));
    // TEST-NET-3 is on no interface.
    assert!(!is_local("203.0.113.9".parse().unwrap()));
}

async fn check(url: &str, table: &str) -> Result<(), String> {
    let t = table.to_string();
    let (host, port) = authority(url).unwrap();
    decide(
        &host,
        port,
        ME,
        &(Arc::new(move || t.clone()) as Tables),
        &open_egress(),
        &DenyNames::new(|_| vec![]),
    )
    .await
    .map(|_| ())
}

// A hostname is judged by what it resolves to: `localhost` is this machine whatever the URL's spelling.
#[tokio::test]
async fn a_name_that_resolves_to_this_machine_is_judged_as_this_machine() {
    let t = tcp(&[
        ("127.0.0.1", 5173, ME),
        ("::1", 5173, ME),
        ("127.0.0.1", 5174, OTHER),
        ("::1", 5174, OTHER),
    ]);
    assert_eq!(check("http://localhost:5173/", &t).await, Ok(()));
    let why = check("http://localhost:5174/", &t).await.unwrap_err();
    assert!(why.contains("no server of yours"), "{why}");
    let why = check("http://169.254.169.254/latest/meta-data/", &t)
        .await
        .unwrap_err();
    assert!(why.contains("metadata"), "{why}");
    let why = check("http://[::ffff:a9fe:a9fe]/", &t).await.unwrap_err();
    assert!(why.contains("metadata"), "{why}");
    let why = check("http://nosuch.invalid/", &t).await.unwrap_err();
    assert!(why.contains("cannot resolve"), "{why}");
}

// ── the proxy, with real sockets ────────────────────────────────────────────────────────────────────────

/// A server on 127.0.0.1 that answers every request with `reply` (a whole HTTP response) and counts connections.
async fn origin(reply: String) -> (u16, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = Arc::new(AtomicUsize::new(0));
    let n = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = l.accept().await {
            n.fetch_add(1, Ordering::SeqCst);
            let reply = reply.clone();
            tokio::spawn(async move {
                let mut b = [0u8; 4096];
                let _ = c.read(&mut b).await;
                let _ = c.write_all(reply.as_bytes()).await;
                let _ = c.shutdown().await;
            });
        }
    });
    (port, seen)
}

fn ok_reply(body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// What a browser does for one `http://` URL through the proxy: `(status, location, body)`.
async fn get_via(proxy: &Guard, url: &str) -> (u16, Option<String>, String) {
    let mut c = TcpStream::connect(("127.0.0.1", proxy.port)).await.unwrap();
    let host = authority(url).unwrap().0;
    c.write_all(
        format!("GET {url} HTTP/1.1\r\nHost: {host}\r\nProxy-Connection: keep-alive\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut raw = String::new();
    let mut buf = Vec::new();
    c.read_to_end(&mut buf).await.unwrap();
    raw.push_str(&String::from_utf8_lossy(&buf));
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let location = head
        .lines()
        .find_map(|l| {
            l.strip_prefix("Location: ")
                .or_else(|| l.strip_prefix("location: "))
        })
        .map(str::to_string);
    (status, location, body.to_string())
}

async fn connect_via(proxy: &Guard, target: &str) -> String {
    let mut c = TcpStream::connect(("127.0.0.1", proxy.port)).await.unwrap();
    c.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut b = vec![0u8; 4096];
    let n = c.read(&mut b).await.unwrap();
    String::from_utf8_lossy(&b[..n]).into_owned()
}

async fn guard(table: String) -> Guard {
    Guard::start_with(
        ME,
        Arc::new(move || table.clone()),
        fixed(Arc::new(open_egress())),
        no_names(),
    )
    .await
    .unwrap()
}

// The tunnel is proven by a request through it and the origin's answer: the proxy answers `200` to CONNECT once its
// own connect succeeds, before the origin's accept loop has counted it, so a count read right after the `200` raced
// under a loaded gate (left 1, right 2).
#[tokio::test]
async fn the_proxy_carries_a_request_to_the_askers_own_server_and_tunnels_to_it() {
    let (port, seen) = origin(ok_reply("A's own page")).await;
    let g = guard(tcp(&[("127.0.0.1", port, ME)])).await;
    let (status, _, body) = get_via(&g, &format!("http://127.0.0.1:{port}/index.html?x=1")).await;
    assert_eq!((status, body.as_str()), (200, "A's own page"));
    let mut c = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
    c.write_all(
        format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes(),
    )
    .await
    .unwrap();
    let mut head = [0u8; 4096];
    let n = c.read(&mut head).await.unwrap();
    let head = String::from_utf8_lossy(&head[..n]).into_owned();
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    c.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
        .await
        .unwrap();
    let mut through = Vec::new();
    c.read_to_end(&mut through).await.unwrap();
    assert!(
        String::from_utf8_lossy(&through).ends_with("A's own page"),
        "{}",
        String::from_utf8_lossy(&through)
    );
    assert_eq!(seen.load(Ordering::SeqCst), 2);
}

// Incident: the crew user's capture loaded another crewmate's dev server (and the metadata service). The refusal is
// before any connection: the other server never sees the request.
#[tokio::test]
async fn the_proxy_never_connects_to_another_crewmates_port_or_to_the_metadata_service() {
    let (port, seen) = origin(ok_reply("B's secret")).await;
    let g = guard(tcp(&[("127.0.0.1", port, OTHER)])).await;
    let (status, _, body) = get_via(&g, &format!("http://127.0.0.1:{port}/src/App.tsx")).await;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("no server of yours"), "{body}");
    assert!(
        connect_via(&g, &format!("127.0.0.1:{port}"))
            .await
            .starts_with("HTTP/1.1 403")
    );
    // The name `localhost` is the same machine.
    assert_eq!(
        get_via(&g, &format!("http://localhost:{port}/")).await.0,
        403
    );
    let (status, _, body) = get_via(
        &g,
        "http://169.254.169.254/latest/meta-data/iam/security-credentials/",
    )
    .await;
    assert_eq!(status, 403, "{body}");
    assert!(
        connect_via(&g, "169.254.169.254:80")
            .await
            .starts_with("HTTP/1.1 403")
    );
    assert!(
        connect_via(&g, "10.0.0.7:443")
            .await
            .starts_with("HTTP/1.1 403")
    );
    assert_eq!(
        seen.load(Ordering::SeqCst),
        0,
        "B's server saw a connection"
    );
}

// Incident (review 4, C1, last step): the URL is allowed, the page is the asker's own, and its server answers with a
// redirect to another crewmate's port. Playwright's `route` is not called for the hop, the browser follows it itself:
// the hop reaches the proxy as one more request and is decided like the first.
#[tokio::test]
async fn a_redirect_from_the_askers_server_to_another_crewmates_port_is_refused_at_the_hop() {
    let (b_port, b_seen) = origin(ok_reply("B's secret")).await;
    let to_b = format!(
        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{b_port}/secret\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let (a_port, a_seen) = origin(to_b).await;
    let g = guard(tcp(&[
        ("127.0.0.1", a_port, ME),
        ("127.0.0.1", b_port, OTHER),
    ]))
    .await;
    let (status, location, _) = get_via(&g, &format!("http://127.0.0.1:{a_port}/start")).await;
    assert_eq!(status, 302, "the first hop is the asker's own");
    let next = location.expect("a Location");
    assert!(next.contains(&b_port.to_string()), "{next}");
    let (status, _, body) = get_via(&g, &next).await;
    assert_eq!(status, 403, "the hop to B's port: {body}");
    assert_eq!(
        (a_seen.load(Ordering::SeqCst), b_seen.load(Ordering::SeqCst)),
        (1, 0)
    );
    // And a redirect to the metadata service.
    let to_meta = "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string();
    let (m_port, _) = origin(to_meta).await;
    let g = guard(tcp(&[("127.0.0.1", m_port, ME)])).await;
    let (_, location, _) = get_via(&g, &format!("http://127.0.0.1:{m_port}/")).await;
    assert_eq!(get_via(&g, &location.unwrap()).await.0, 403);
}

// The connection goes to the address that was checked, not to a second lookup of the name; and the table is read at
// each request (a server that stops, or one that starts, is seen at once).
#[tokio::test]
async fn the_proxy_reads_who_listens_at_every_request() {
    let (port, _) = origin(ok_reply("hi")).await;
    let t = Arc::new(parking_lot::Mutex::new(tcp(&[("127.0.0.1", port, ME)])));
    let t2 = t.clone();
    let g = Guard::start_with(
        ME,
        Arc::new(move || t2.lock().clone()),
        fixed(Arc::new(open_egress())),
        no_names(),
    )
    .await
    .unwrap();
    let url = format!("http://127.0.0.1:{port}/");
    assert_eq!(get_via(&g, &url).await.0, 200);
    *t.lock() = tcp(&[("127.0.0.1", port, OTHER)]);
    assert_eq!(get_via(&g, &url).await.0, 403, "the port changed hands");
}

#[tokio::test]
async fn a_request_the_proxy_cannot_read_is_a_400_and_a_dead_target_a_502() {
    let g = guard(tcp(&[])).await;
    let mut c = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
    c.write_all(b"GET /not-absolute HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    let mut b = String::new();
    let mut raw = Vec::new();
    c.read_to_end(&mut raw).await.unwrap();
    b.push_str(&String::from_utf8_lossy(&raw));
    assert!(b.starts_with("HTTP/1.1 400"), "{b}");
    // A public address nothing answers on in this sandbox is not the proxy's to judge; the connect error is a 502.
    // (A loopback port of mine with no listener: allowed by the table, refused by the kernel.)
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = l.local_addr().unwrap().port();
    let g = guard(tcp(&[("127.0.0.1", dead, ME)])).await;
    drop(l);
    assert_eq!(
        get_via(&g, &format!("http://127.0.0.1:{dead}/")).await.0,
        502
    );
}

// `Reach::check_url` is the first line: the URL is refused before any browser starts, with the same words.
#[tokio::test]
async fn check_url_refuses_what_the_proxy_would() {
    let r = Reach::of_uid(u32::MAX - 7);
    let why = r
        .check_url("http://169.254.169.254/latest/meta-data/")
        .await
        .unwrap_err();
    assert!(why.contains("metadata"), "{why}");
    // Real /proc/net/tcp: this test process listens, as someone who is not `r.uid`.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let why = r
        .check_url(&format!("http://127.0.0.1:{port}/"))
        .await
        .unwrap_err();
    assert!(why.contains("no server of yours"), "{why}");
    #[cfg(target_os = "linux")]
    {
        let me = Reach::of_uid(atlas_core::sys::euid());
        assert_eq!(
            me.check_url(&format!("http://127.0.0.1:{port}/")).await,
            Ok(())
        );
    }
}

// ── whose connection it is (#693) ────────────────────────────────────────────────────────────────────────────────

/// The row of `/proc/net/tcp` that the client end of a loopback connection has: its own port, the proxy's as remote,
/// ESTABLISHED, owned by `uid`.
fn established(client_port: u16, proxy_port: u16, uid: u32) -> String {
    format!(
        "  7: 0100007F:{client_port:04X} 0100007F:{proxy_port:04X} 01 00000000:00000000 00:00000000 00000000  {uid}        0 777 1 0\n"
    )
}

/// The status of a GET of `ME`'s own server through a proxy that serves only connections `ME`'s sockets made, from a
/// client socket whose owner the table says is `owner` (`None`: the table has no row for it). The client binds its port
/// before it connects, so the table can name it.
async fn status_through_an_own_connections_proxy(owner: Option<u32>) -> u16 {
    let (origin_port, _) = origin(ok_reply("A's own page")).await;
    let client = tokio::net::TcpSocket::new_v4().unwrap();
    client.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let client_port = client.local_addr().unwrap().port();
    let proxy_port = Arc::new(std::sync::atomic::AtomicU16::new(0));
    let (pp, listeners) = (proxy_port.clone(), tcp(&[("127.0.0.1", origin_port, ME)]));
    let ports = free_ports(8);
    let g = Guard::bind(
        ports.iter().copied(),
        ME,
        Arc::new(move || {
            let row = owner.map(|uid| established(client_port, pp.load(Ordering::SeqCst), uid));
            format!("{listeners}{}", row.unwrap_or_default())
        }),
        fixed(Arc::new(open_egress())),
        no_names(),
        true,
    )
    .await
    .unwrap();
    assert!(
        ports.contains(&g.port),
        "{} is not one of the ports it was given",
        g.port
    );
    proxy_port.store(g.port, Ordering::SeqCst);
    let mut c = client
        .connect(([127, 0, 0, 1], g.port).into())
        .await
        .unwrap();
    let _ = c
        .write_all(
            format!("GET http://127.0.0.1:{origin_port}/ HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
                .as_bytes(),
        )
        .await;
    // A connection that is not the crewmate's is answered with a short 403 and closed without reading the request: a client
    // that was still writing may see the connection reset instead of the answer. Either way nothing was served.
    let mut raw = Vec::new();
    let read = c.read_to_end(&mut raw).await;
    if owner != Some(ME) && (read.is_err() || raw.is_empty()) {
        return 403;
    }
    String::from_utf8_lossy(&raw)
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap()
}

// A crewmate's capture proxy listens where every crewmate's chain lets a connection through, and what it lets a page load
// is that crewmate's own servers: another crewmate that connects to the port is refused, and so is a connection the table
// has no row for. Only a socket of the crewmate the proxy was started for is served.
#[tokio::test]
async fn a_proxy_on_the_shared_ports_serves_only_connections_of_the_crewmate_it_was_started_for() {
    assert_eq!(
        status_through_an_own_connections_proxy(Some(ME)).await,
        200,
        "the crewmate's own browser"
    );
    assert_eq!(
        status_through_an_own_connections_proxy(Some(OTHER)).await,
        403,
        "another crewmate on the same port"
    );
    assert_eq!(
        status_through_an_own_connections_proxy(None).await,
        403,
        "a connection the kernel has no row for"
    );
}

#[test]
fn the_owner_of_a_connection_is_the_established_socket_whose_remote_is_the_proxy() {
    let (peer, local): (SocketAddr, SocketAddr) = (
        ([127, 0, 0, 1], 40001).into(),
        ([127, 0, 0, 1], 47640).into(),
    );
    let row = |state: &str, a: u16, b: u16, uid: u32| {
        format!(
            "  1: 0100007F:{a:04X} 0100007F:{b:04X} {state} 00000000:00000000 00:00000000 00000000  {uid}        0 5 1 0\n"
        )
    };
    // The proxy's own end of the same connection (local and remote swapped) is hostd's: never taken for the client's.
    let table = format!(
        "{}{}",
        row("01", 47640, 40001, 999),
        row("01", 40001, 47640, 1004)
    );
    assert_eq!(client_uid(&table, peer, local), Some(1004));
    // Not established, or the right port on the wrong remote.
    assert_eq!(
        client_uid(&row("06", 40001, 47640, 1004), peer, local),
        None
    );
    assert_eq!(
        client_uid(&row("01", 40001, 47641, 1004), peer, local),
        None
    );
    assert_eq!(client_uid("garbage\n", peer, local), None);
}

// ── the crewmate's own egress rules, in the proxy (F1) ───────────────────────────────────────────────────────────

fn egress_of(ssh: bool, hosts: &[(&str, &[&str])], ports: &[u16]) -> Applied {
    Applied {
        ssh,
        hosts: hosts
            .iter()
            .map(|(n, a)| (n.to_string(), a.iter().map(|s| s.to_string()).collect()))
            .collect(),
        ports: ports.to_vec(),
        unresolved: vec![],
    }
}

// Before: any public address on any port was allowed, and the proxy's sockets are hostd's (no chain), so a capture, or
// `curl -x 127.0.0.1:<port>` during one, reached a denied host and TCP 22 (CONNECT :22) that the crewmate's chain refuses.
#[test]
fn a_public_destination_is_judged_by_the_crewmates_own_egress_rules() {
    let judge_with = |e: &Applied, ip: &str, port: u16| {
        judge(ip, ip.parse().unwrap(), port, ME, &tcp(&[]), false, e)
    };
    let strict = egress_of(
        false,
        &[
            ("prod.example.com", &["203.0.113.7"]),
            ("198.51.100.0/24", &["198.51.100.0/24"]),
        ],
        &[80, 443],
    );
    // A denied host, by an address of its name and by a range.
    for ip in ["203.0.113.7", "198.51.100.9"] {
        let why = judge_with(&strict, ip, 443).unwrap_err();
        assert!(
            why.contains("denied by this crewmate's egress rules"),
            "{ip}: {why}"
        );
    }
    // Port 22 with ssh denied (CONNECT :22 through the proxy is an ssh connection), and a port the policy did not open.
    let why = judge_with(&strict, "203.0.113.50", 22).unwrap_err();
    assert!(why.contains("ssh is denied"), "{why}");
    assert!(
        judge_with(&strict, "203.0.113.50", 8080)
            .unwrap_err()
            .contains("not open")
    );
    // What is open is open: web ports to an address that is not denied, and 22 or an extra port once the policy allows them.
    assert_eq!(judge_with(&strict, "203.0.113.50", 443), Ok(()));
    let open = egress_of(true, &[], &[22, 80, 443, 8080]);
    assert_eq!(
        (
            judge_with(&open, "203.0.113.50", 22),
            judge_with(&open, "203.0.113.50", 8080)
        ),
        (Ok(()), Ok(()))
    );
    // Nothing applied (an empty set) fails closed: no public destination at all.
    assert!(judge_with(&Applied::default(), "203.0.113.50", 443).is_err());
    // The crewmate's own server on this machine is not a destination of its chain: the listener rule decides it, as before.
    let table = tcp(&[("127.0.0.1", 5173, ME)]);
    assert_eq!(
        judge(
            "127.0.0.1",
            "127.0.0.1".parse().unwrap(),
            5173,
            ME,
            &table,
            true,
            &strict
        ),
        Ok(())
    );
}

// The same through the real proxy: a CONNECT to :22 and a request to a denied host are refused with the reason, and the
// origin never sees them.
#[tokio::test]
async fn the_proxy_refuses_ssh_and_a_denied_host_when_the_crewmates_rules_say_so() {
    let strict = Arc::new(egress_of(
        false,
        &[("prod.example.com", &["127.0.0.2"])],
        &[80, 443],
    ));
    let g = Guard::start_with(ME, Arc::new(String::new), fixed(strict), no_names())
        .await
        .unwrap();
    assert!(
        connect_via(&g, "203.0.113.50:22")
            .await
            .starts_with("HTTP/1.1 403"),
        "ssh over CONNECT"
    );
    let (status, _, body) = get_via(&g, "http://203.0.113.50:8080/").await;
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("not open"), "{body}");
}

// ── the ports are held by hostd (F2) ─────────────────────────────────────────────────────────────────────────────

/// `n` ports of the loopback that were free a moment ago, all different. Never the range hostd uses (`GUARD_PORTS`): a
/// capture of another worktree's tests, or a hostd of this machine, may hold any of it (#1420).
fn free_ports(n: usize) -> Vec<u16> {
    // Held together until all are taken, so no port is named twice.
    let held: Vec<_> = (0..n)
        .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    held.iter()
        .map(|l| l.local_addr().unwrap().port())
        .collect()
}

/// A pool of `n` ports that are free and that it holds. A port found free by binding and letting go can be taken by a test
/// running beside this one before the pool binds it (a pool then leases only the others): picked again until the pool holds
/// every one.
pub(crate) fn pool_of_free_ports(n: usize) -> (Arc<PortPool>, Vec<u16>) {
    for _ in 0..20 {
        let free = free_ports(n);
        let pool = PortPool::bind(free.clone(), Arc::new(NoHolders), None);
        if pool.slots.lock().iter().all(|s| s.listener.is_some()) {
            return (pool, free);
        }
    }
    panic!("no {n} free ports the pool could hold in 20 tries");
}

#[test]
fn a_pooled_port_cannot_be_bound_by_anyone_else_and_is_handed_out_once_at_a_time() {
    let (pool, free) = pool_of_free_ports(3);
    for p in &free {
        let e = std::net::TcpListener::bind(("127.0.0.1", *p)).unwrap_err();
        assert_eq!(
            e.kind(),
            std::io::ErrorKind::AddrInUse,
            "a crewmate must not be able to take {p}"
        );
    }
    let leases: Vec<_> = (0..3).map(|_| pool.lease().unwrap()).collect();
    let mut ports: Vec<u16> = leases.iter().map(|(_, l)| l.port).collect();
    ports.sort_unstable();
    let mut want = free.clone();
    want.sort_unstable();
    assert_eq!(ports, want, "each lease is another port");
    assert!(pool.lease().is_err(), "a fourth capture finds no port");
    // A lease that ends gives its port back, and the port stays bound in between.
    let (l, lease) = leases.into_iter().next().unwrap();
    let given = lease.port;
    drop((l, lease));
    assert!(std::net::TcpListener::bind(("127.0.0.1", given)).is_err());
    assert_eq!(pool.lease().unwrap().1.port, given);
}

// A client that connects to a pooled port and has no capture behind it is not served: the proxy accepts on a clone of the
// held socket, so a connection that arrives while no proxy runs just waits and is closed with the pool, never answered by
// another crewmate's capture.
#[tokio::test]
async fn a_leased_port_serves_through_a_clone_of_the_held_socket() {
    let (pool, free) = pool_of_free_ports(1);
    let free = free[0];
    let (l, lease) = pool.lease().unwrap();
    l.set_nonblocking(true).unwrap();
    let g = Guard::serving(
        TcpListener::from_std(l).unwrap(),
        ME,
        Arc::new(|| tcp(&[])),
        fixed(Arc::new(open_egress())),
        no_names(),
        false,
        None,
        Some(lease),
    );
    assert_eq!(g.port, free);
    assert!(
        connect_via(&g, "10.0.0.7:443")
            .await
            .starts_with("HTTP/1.1 403")
    );
}

// ── what a connection may cost (review round) ────────────────────────────────────────────────────────────────────

/// A proxy that serves only `ME`'s own connections, on a free port, judging by `table` (no row for the client: foreign).
fn own_connections_guard(table: String) -> Guard {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    Guard::serving(
        TcpListener::from_std(l).unwrap(),
        ME,
        Arc::new(move || table.clone()),
        fixed(Arc::new(open_egress())),
        no_names(),
        true,
        None,
        None,
    )
}

// Before: each connection was a detached task, so a tunnel outlived the guard (the capture) that opened it and kept the
// browser's page, and a descriptor of hostd's, for as long as either end held it.
#[tokio::test]
async fn a_tunnel_ends_with_the_guard_that_opened_it() {
    // An upstream that accepts and then says nothing, holding the tunnel open.
    let hold = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hold_port = hold.local_addr().unwrap().port();
    let _held = tokio::spawn(async move {
        let mut keep = Vec::new();
        while let Ok((c, _)) = hold.accept().await {
            keep.push(c);
        }
    });
    let g = guard(tcp(&[("127.0.0.1", hold_port, ME)])).await;
    let mut c = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
    let target = format!("127.0.0.1:{hold_port}");
    c.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut b = [0u8; 64];
    let n = c.read(&mut b).await.unwrap();
    assert!(b[..n].starts_with(b"HTTP/1.1 200"), "the tunnel is open");
    drop(g);
    let end = tokio::time::timeout(Duration::from_secs(5), c.read(&mut b))
        .await
        .expect("the tunnel stayed open after its guard ended");
    assert!(matches!(end, Ok(0) | Err(_)), "{end:?}");
}

// Before: the uid was checked after the head was read, so a connection of another user that sent nothing held a task for
// as long as it liked (the ports are open to every crewmate's chain).
#[tokio::test]
async fn another_users_silent_connection_is_answered_and_closed_without_waiting_for_its_request() {
    let g = own_connections_guard(tcp(&[]));
    // A refused connection is reset right after it is accepted, and on macOS the reset can be seen before `connect` returns:
    // a reset at connect is the refusal too.
    let Ok(mut c) = TcpStream::connect(("127.0.0.1", g.port)).await else {
        return;
    };
    let mut raw = Vec::new();
    // Closed with a reset: the answer may or may not survive it, but the connection ends at once and nothing is served.
    let _ = tokio::time::timeout(Duration::from_secs(3), c.read_to_end(&mut raw))
        .await
        .expect("a silent foreign connection was kept waiting");
    assert!(
        raw.is_empty() || String::from_utf8_lossy(&raw).starts_with("HTTP/1.1 403"),
        "{}",
        String::from_utf8_lossy(&raw)
    );
}

// Before: no limit on connections, and none on how long a head took: silent clients piled up without end.
#[tokio::test]
async fn silent_clients_are_held_to_a_cap_and_a_freed_slot_serves_again() {
    let g = guard(tcp(&[])).await;
    let mut silent = Vec::new();
    for _ in 0..MAX_CONNECTIONS {
        silent.push(TcpStream::connect(("127.0.0.1", g.port)).await.unwrap());
    }
    // The next one is closed at once: read gives EOF (or a reset), not a wait.
    let mut over = None;
    for _ in 0..50 {
        let mut c = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
        let mut b = [0u8; 8];
        match tokio::time::timeout(Duration::from_millis(200), c.read(&mut b)).await {
            Ok(Ok(0) | Err(_)) => {
                over = Some(());
                break;
            }
            _ => tokio::time::sleep(Duration::from_millis(20)).await, // the silent ones were not all accepted yet
        }
    }
    assert!(over.is_some(), "a connection over the cap was kept");
    drop(silent.pop());
    let served = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            // A connection over the cap is reset, and may be before the request is written: that is a retry, not a failure.
            let mut c = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
            let sent = c
                .write_all(b"CONNECT 10.0.0.7:443 HTTP/1.1\r\nHost: x\r\n\r\n")
                .await;
            let mut b = vec![0u8; 64];
            if sent.is_ok()
                && let Ok(n) = c.read(&mut b).await
                && b[..n].starts_with(b"HTTP/1.1 403")
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        served.is_ok(),
        "the slot a closed client held was not freed"
    );
}

// Before: a denied name was judged only by the addresses it resolved to when the rules were written; a lookup that failed
// then (no address recorded) left the name loading, and one that resolved elsewhere now loaded too.
#[tokio::test]
async fn a_denied_name_is_refused_as_a_name_even_with_no_address_recorded() {
    let rules = egress_of(true, &[("prod.example.com", &[])], &[80, 443]);
    let tables: Tables = Arc::new(String::new);
    for host in ["prod.example.com", "PROD.Example.COM.", "prod.example.com."] {
        let e = decide(host, 443, ME, &tables, &rules, &DenyNames::new(|_| vec![]))
            .await
            .unwrap_err();
        assert!(
            e.contains("denied by this crewmate's egress rules"),
            "{host}: {e}"
        );
    }
}

// Before: the proxy judged by the set read when the capture started, so a policy change made during it did not apply.
#[tokio::test]
async fn the_proxy_follows_the_rules_as_they_are_at_each_request() {
    let now = Arc::new(parking_lot::Mutex::new(egress_of(true, &[], &[80, 443])));
    let n2 = now.clone();
    let g = Guard::start_with(
        ME,
        Arc::new(String::new),
        Arc::new(move || n2.lock().clone()),
        no_names(),
    )
    .await
    .unwrap();
    let (_, _, body) = get_via(&g, "http://203.0.113.50:8080/").await;
    assert!(body.contains("not open to this crewmate"), "{body}");
    *now.lock() = egress_of(
        true,
        &[("203.0.113.50", &["203.0.113.50"])],
        &[80, 443, 8080],
    );
    let (status, _, body) = get_via(&g, "http://203.0.113.50:8080/").await;
    assert_eq!(status, 403, "{body}");
    assert!(
        body.contains("denied by this crewmate's egress rules"),
        "{body}"
    );
}

// ── a port held at hostd's start (review round) ──────────────────────────────────────────────────────────────────

/// A machine where nobody holds a port of the range (these tests bind free ports): nothing is asked.
struct NoHolders;

impl PortHolders for NoHolders {
    fn tables(&self) -> String {
        String::new()
    }
    fn user_name(&self, _: u32) -> Option<String> {
        None
    }
    fn reap(&self, user: &str) -> std::io::Result<()> {
        panic!("nothing was held, yet {user} was reaped")
    }
}

/// `port` held by uid `uid` whose name is `name`, in `state` of `/proc/net/tcp` (`0A` a listener, `01` a connection whose
/// local port it is, `06` TIME_WAIT); `reap` records the user and, like the helper ending the crewmate's processes, lets
/// go of the port. `visible: false`: the socket is held but the table does not list it (bound and never listening).
pub(crate) struct Held {
    uid: u32,
    name: Option<&'static str>,
    state: &'static str,
    visible: bool,
    pub(crate) socket: parking_lot::Mutex<Option<std::net::TcpListener>>,
    pub(crate) port: u16,
    reaped: parking_lot::Mutex<Vec<String>>,
}

impl Held {
    pub(crate) fn new(uid: u32, name: Option<&'static str>) -> Self {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        Self {
            uid,
            name,
            state: "0A",
            visible: true,
            socket: parking_lot::Mutex::new(Some(socket)),
            port,
            reaped: Default::default(),
        }
    }

    fn in_state(mut self, state: &'static str) -> Self {
        self.state = state;
        self
    }

    pub(crate) fn hidden(mut self) -> Self {
        self.visible = false;
        self
    }
}

impl PortHolders for Held {
    fn tables(&self) -> String {
        if !self.visible {
            return tcp(&[]);
        }
        tcp(&[("127.0.0.1", self.port, self.uid)]).replace(" 0A ", &format!(" {} ", self.state))
    }
    fn user_name(&self, uid: u32) -> Option<String> {
        (uid == self.uid).then(|| self.name.map(str::to_string))?
    }
    fn reap(&self, user: &str) -> std::io::Result<()> {
        self.reaped.lock().push(user.to_string());
        self.socket.lock().take();
        Ok(())
    }
}

// Before: a port of the range that something held when hostd started was skipped, and the pool went on with fewer ports (a
// restart of hostd left the crewmate's old process on it for good: every capture after it failed for want of a port).
#[test]
fn a_port_a_crewmates_process_kept_across_a_restart_is_freed_through_the_helpers_reap_and_bound() {
    let held = Arc::new(Held::new(1005, Some("atlas-cm-3f2a9c1e5b7d")));
    let pool = PortPool::bind([held.port], held.clone(), None);
    assert_eq!(
        *held.reaped.lock(),
        ["atlas-cm-3f2a9c1e5b7d"],
        "the crewmate's user is reaped by name"
    );
    assert!(pool.taken().is_empty());
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", held.port)).is_err(),
        "the pool holds the port now"
    );
    assert!(pool.lease().is_ok());
}

// Never kill by what a port table says: anyone who is not a crewmate (hostd's own user, root, a uid with no name, a user
// whose name only looks like one) keeps its process, the port is recorded, and no capture runs.
#[test]
fn a_port_held_by_anyone_else_is_left_alone_audited_and_refuses_captures() {
    for (uid, name) in [
        (0, Some("root")),
        (1001, Some("atlas")),
        (4242, None),
        (1006, Some("atlas-cm-3f2a9c1e5b7")),
        (1007, Some("atlas-cm-3F2A9C1E5B7D")),
        (1008, Some("atlas-cm-3f2a9c1e5b7d/../x")),
    ] {
        let held = Arc::new(Held::new(uid, name));
        let dir = tempfile::tempdir().unwrap();
        let audit = Arc::new(crate::crew::audit::Audit::new(dir.path()));
        let pool = PortPool::bind([held.port], held.clone(), Some(audit.clone()));
        assert!(
            held.reaped.lock().is_empty(),
            "uid {uid} ({name:?}) was reaped"
        );
        assert!(
            held.socket.lock().is_some(),
            "uid {uid}'s socket was touched"
        );
        assert_eq!(pool.taken(), [(held.port, uid)]);
        let e = pool.lease().err().expect("a capture was given a port");
        assert!(e.to_string().contains(&format!("held by uid {uid}")), "{e}");
        let log = std::fs::read_to_string(dir.path().join("crew-audit.jsonl")).unwrap();
        assert!(log.contains("capture_port_taken"), "{log}");
        assert!(log.contains(&format!("\"uid\":{uid}")), "{log}");
        assert!(log.contains(&format!("\"port\":{}", held.port)), "{log}");
    }
}

// Before: the table was read for sockets in LISTEN only, so a port a crewmate held by an open connection (its local port is
// one of ours: the kernel hands these out as ephemeral ports) had no holder found, was taken for someone else's, and every
// capture of every crewmate was refused until hostd restarted.
#[test]
fn a_crewmates_connection_on_a_proxy_port_is_found_in_any_state_and_reaped() {
    let held = Arc::new(Held::new(1005, Some("atlas-cm-3f2a9c1e5b7d")).in_state("01"));
    let pool = PortPool::bind([held.port], held.clone(), None);
    assert_eq!(*held.reaped.lock(), ["atlas-cm-3f2a9c1e5b7d"]);
    assert!(pool.taken().is_empty());
    assert!(pool.lease().is_ok());
}

// Before: a port nobody could be found for (a socket bound and never listening is not in the table; a connection that has
// just closed) was refused for good. Now it is tried again, 1 s then 2 s ..., and the captures run once it is free.
#[test]
fn a_port_with_no_holder_found_is_tried_again_and_serves_captures_once_it_is_free() {
    let held = Arc::new(Held::new(1005, Some("atlas-cm-3f2a9c1e5b7d")).hidden());
    let t0 = Instant::now();
    let pool = PortPool::bind([held.port], held.clone(), None);
    assert!(
        held.reaped.lock().is_empty(),
        "nobody was found: nobody is reaped"
    );
    assert!(pool.taken().is_empty(), "not someone else's either");
    let e = pool.lease_at(t0).err().expect("the port is held");
    assert!(e.to_string().contains("try in a moment"), "{e}");
    // Still held a second later (the retry is due after the first second, and finds it held again: the wait doubles).
    assert!(pool.lease_at(t0 + Duration::from_millis(1500)).is_err());
    // The holder goes; the next try is due 2 s after that one.
    held.socket.lock().take();
    assert!(
        pool.lease_at(t0 + Duration::from_millis(2000)).is_err(),
        "not due yet"
    );
    assert!(
        pool.lease_at(t0 + Duration::from_secs(4)).is_ok(),
        "free and due"
    );
}

// A socket in TIME_WAIT belongs to nobody (uid 0 in the table) and is gone in a minute: not a holder, never reaped, not
// "someone else's".
#[test]
fn a_time_wait_row_is_not_a_holder() {
    let held = Arc::new(Held::new(0, Some("root")).in_state("06"));
    let pool = PortPool::bind([held.port], held.clone(), None);
    assert!(held.reaped.lock().is_empty());
    assert!(pool.taken().is_empty(), "{:?}", pool.taken());
}

// A port held by someone else costs the captures that port and no more: the other ports serve.
#[test]
fn one_port_held_by_someone_else_leaves_the_other_ports_to_the_captures() {
    let foreign = Arc::new(Held::new(0, Some("root")));
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let pool = PortPool::bind([foreign.port, free], foreign.clone(), None);
    assert_eq!(pool.taken(), [(foreign.port, 0)]);
    let (_l, lease) = pool.lease().expect("the free port serves");
    assert_eq!(lease.port, free);
}

// ── another user's flood (review round 3) ───────────────────────────────────────────────────────────────────────

// Before: a connection of another uid took a slot of the guard (and up to half a second of its task), so one that
// reconnected a hundred times a second kept every slot of the crewmate's own proxy full and its captures failed.
#[tokio::test]
async fn a_flood_of_another_users_connections_leaves_the_crewmates_own_capture_its_slots() {
    let (origin_port, _) = origin(ok_reply("A's own page")).await;
    let client = tokio::net::TcpSocket::new_v4().unwrap();
    client.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let client_port = client.local_addr().unwrap().port();
    let proxy_port = Arc::new(std::sync::atomic::AtomicU16::new(0));
    let (pp, listeners) = (proxy_port.clone(), tcp(&[("127.0.0.1", origin_port, ME)]));
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let g = Guard::serving(
        TcpListener::from_std(l).unwrap(),
        ME,
        // Only the one socket of A's is A's; any other connection has no row (not A's).
        Arc::new(move || {
            format!(
                "{listeners}{}",
                established(client_port, pp.load(Ordering::SeqCst), ME)
            )
        }),
        fixed(Arc::new(open_egress())),
        no_names(),
        true,
        None,
        None,
    );
    proxy_port.store(g.port, Ordering::SeqCst);
    // Three times the guard's cap of silent connections of someone else, all open at once. Each is turned away with a reset,
    // and on macOS the reset can be seen before `connect` returns (or the connect is refused): that is the refusal working,
    // counted, not a failure of the test.
    let (mut flood, mut refused) = (Vec::new(), 0);
    for _ in 0..3 * MAX_CONNECTIONS {
        match TcpStream::connect(("127.0.0.1", g.port)).await {
            Ok(c) => flood.push(c),
            Err(_) => refused += 1,
        }
    }
    let mut c = client
        .connect(([127, 0, 0, 1], g.port).into())
        .await
        .unwrap();
    c.write_all(
        format!("GET http://127.0.0.1:{origin_port}/ HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), c.read_to_end(&mut raw))
        .await
        .expect("the crewmate's capture waited behind the flood")
        .unwrap();
    assert!(
        String::from_utf8_lossy(&raw).starts_with("HTTP/1.1 200"),
        "{}",
        String::from_utf8_lossy(&raw)
    );
    // And not one of the flood was served: whatever it was answered is the refusal, never a page.
    let mut served = 0;
    for c in &flood {
        let mut b = [0u8; 256];
        if let Ok(n) = c.try_read(&mut b)
            && b[..n].starts_with(b"HTTP/1.1 200")
        {
            served += 1;
        }
    }
    assert_eq!(
        served,
        0,
        "{served} of {} flood connections were served",
        flood.len()
    );
    assert!(
        refused + flood.len() == 3 * MAX_CONNECTIONS,
        "every flood connection is accounted for"
    );
}

// ── a tunnel follows the rules (review round 3) ─────────────────────────────────────────────────────────────────

// Before: a tunnel was judged once when it opened and lived up to five minutes under the rules of that moment.
#[tokio::test]
async fn a_tunnel_ends_when_its_destination_stops_being_allowed() {
    let hold = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hold_port = hold.local_addr().unwrap().port();
    let _held = tokio::spawn(async move {
        let mut keep = Vec::new();
        while let Ok((c, _)) = hold.accept().await {
            keep.push(c);
        }
    });
    // The crewmate's own server now; another crewmate's a moment later.
    let table = Arc::new(parking_lot::Mutex::new(tcp(&[(
        "127.0.0.1",
        hold_port,
        ME,
    )])));
    let t2 = table.clone();
    let g = Guard::start_with(
        ME,
        Arc::new(move || t2.lock().clone()),
        fixed(Arc::new(open_egress())),
        no_names(),
    )
    .await
    .unwrap();
    let mut c = TcpStream::connect(("127.0.0.1", g.port)).await.unwrap();
    let target = format!("127.0.0.1:{hold_port}");
    c.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut b = [0u8; 64];
    let n = c.read(&mut b).await.unwrap();
    assert!(b[..n].starts_with(b"HTTP/1.1 200"));
    *table.lock() = tcp(&[("127.0.0.1", hold_port, OTHER)]);
    let end = tokio::time::timeout(Duration::from_secs(5), c.read(&mut b))
        .await
        .expect("the tunnel outlived the rules that allowed it");
    assert!(matches!(end, Ok(0) | Err(_)), "{end:?}");
}

// A tunnel to a public address is judged again by the rules as they are now (the connect itself needs a real address, so
// this is the judgement the tunnel's timer makes).
#[tokio::test]
async fn a_public_destination_that_the_rules_now_deny_fails_the_recheck() {
    let addr: SocketAddr = "203.0.113.7:443".parse().unwrap();
    let tables: Tables = Arc::new(String::new);
    let open = egress_of(true, &[], &[80, 443]);
    assert_eq!(
        recheck("a.example.com", addr, ME, &tables, &open, &no_names()).await,
        Ok(())
    );
    let closed_port = egress_of(true, &[], &[80]);
    assert!(
        recheck(
            "a.example.com",
            addr,
            ME,
            &tables,
            &closed_port,
            &no_names()
        )
        .await
        .is_err()
    );
    let denied = egress_of(true, &[("203.0.113.7", &["203.0.113.7"])], &[80, 443]);
    assert!(
        recheck("a.example.com", addr, ME, &tables, &denied, &no_names())
            .await
            .is_err()
    );
    let by_name = egress_of(true, &[("a.example.com", &[])], &[80, 443]);
    assert!(
        recheck("A.Example.com.", addr, ME, &tables, &by_name, &no_names())
            .await
            .is_err()
    );
}

// ── a name that is an alias of a denied host (review round 3) ───────────────────────────────────────────────────

// Before: only the addresses hostd recorded at its last refresh were denied, so an alias (a CNAME) of a denied host, or a
// denied name that had moved since, loaded while those were stale or empty.
#[tokio::test]
async fn a_destination_a_denied_name_resolves_to_now_is_refused_even_when_the_recorded_addresses_are_stale()
 {
    let calls = Arc::new(AtomicUsize::new(0));
    let c2 = calls.clone();
    let names = DenyNames::new(move |n| {
        c2.fetch_add(1, Ordering::SeqCst);
        if n == "prod.example.com" {
            vec!["203.0.113.7".parse().unwrap()]
        } else {
            vec![]
        }
    });
    let tables: Tables = Arc::new(String::new);
    // Recorded: nothing (the last lookup failed), or the old address.
    for recorded in [&[][..], &["203.0.113.99"][..]] {
        let rules = egress_of(true, &[("prod.example.com", recorded)], &[80, 443]);
        // The alias resolves to the host's current address.
        let e = decide("203.0.113.7", 443, ME, &tables, &rules, &names)
            .await
            .unwrap_err();
        assert!(e.contains("denied by this crewmate's egress rules"), "{e}");
    }
    // Looked up once and kept for a few seconds, then again.
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let rules = egress_of(true, &[("prod.example.com", &[])], &[80, 443]);
    let t0 = Instant::now();
    names
        .merged_at(&rules, t0 + NAMES_FRESH + Duration::from_secs(1))
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    // An address that is not the denied host's is not affected.
    assert!(
        decide("203.0.113.8", 443, ME, &tables, &rules, &names)
            .await
            .is_ok()
    );
}

// Before: refused connections were closed the ordinary way, so hostd's side of each stayed as a TIME_WAIT socket, and the
// table that every other lookup reads (once per connection) grew with the flood.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn refused_connections_leave_no_time_wait_socket_on_hostds_side() {
    let g = own_connections_guard(tcp(&[]));
    for _ in 0..40 {
        // A reset at connect is the refusal too (macOS can show it before `connect` returns).
        let Ok(mut c) = TcpStream::connect(("127.0.0.1", g.port)).await else {
            continue;
        };
        let _ = c.write_all(b"GET / HTTP/1.1\r\n\r\n").await;
        let mut b = [0u8; 256];
        let _ = tokio::time::timeout(Duration::from_secs(2), c.read(&mut b)).await;
    }
    // Everything has been answered; whatever the kernel kept is in its table now. Only hostd's side counts (local port
    // = the guard's): a client whose read timed out before the reset arrived closes first and keeps its own TIME_WAIT,
    // which says nothing about hostd.
    let table = proc_tables();
    let hostds_side = |state: &str| {
        table
            .lines()
            .filter(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                f.len() > 3 && f[3] == state && f[1].ends_with(&format!(":{:04X}", g.port))
            })
            .count()
    };
    // The same match finds the guard's own listening socket, so a zero below is a count, not a filter that matches nothing.
    assert!(
        hostds_side("0A") >= 1,
        "the guard's listener is not in the table"
    );
    let waiting = hostds_side("06");
    assert_eq!(
        waiting, 0,
        "TIME_WAIT sockets of refused connections: {waiting}"
    );
}

// Before: `recover` reaped through the helper and waited for the port with the pool's lock held, so a slow reap froze every
// capture (a lease, the drop of a lease) for as long as it took.
#[test]
fn a_slow_reap_does_not_hold_the_pools_lock() {
    use std::sync::mpsc;
    struct SlowReap {
        port: u16,
        arrived: parking_lot::Mutex<Option<mpsc::Sender<()>>>,
        release: parking_lot::Mutex<mpsc::Receiver<()>>,
    }
    impl PortHolders for SlowReap {
        fn tables(&self) -> String {
            tcp(&[("127.0.0.1", self.port, 1005)])
        }
        fn user_name(&self, _: u32) -> Option<String> {
            Some("atlas-cm-3f2a9c1e5b7d".into())
        }
        fn reap(&self, _: &str) -> std::io::Result<()> {
            if let Some(tx) = self.arrived.lock().take() {
                let _ = tx.send(());
            }
            let _ = self.release.lock().recv();
            Ok(())
        }
    }
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let held_port = held.local_addr().unwrap().port();
    let free = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let (arrived_tx, arrived_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let pool = PortPool::unbound(
        [free, held_port],
        Arc::new(SlowReap {
            port: held_port,
            arrived: parking_lot::Mutex::new(Some(arrived_tx)),
            release: parking_lot::Mutex::new(release_rx),
        }),
        None,
    );
    let p2 = pool.clone();
    let recovering = std::thread::spawn(move || p2.recover(Instant::now()));
    arrived_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the reap never started");
    // The reap is in progress: the pool answers (taken, a lease of the port that is free, the end of that lease).
    let (done_tx, done_rx) = mpsc::channel();
    let p3 = pool.clone();
    std::thread::spawn(move || {
        let _ = p3.taken();
        let got = p3.lease_at(Instant::now());
        let ok = got.is_ok();
        drop(got);
        let _ = done_tx.send(ok);
    });
    let served = done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the pool was locked while the helper reaped");
    assert!(served, "the free port was not leased");
    drop(held);
    release_tx.send(()).unwrap();
    recovering.join().unwrap();
}

// The reason a refusal gives is the right one. An address that is not the server's own is judged by the crewmate's egress rules
// and by nothing that could mask them (a listener of someone else's on that very address and port in the table does not turn
// "ssh is denied" into "this server's"); one that IS the server's own is judged by the listeners and never by egress. The e2e
// once put its "public" hosts on `lo`, so every refusal it saw was the second kind, and it proved nothing about the first.
#[test]
fn a_public_address_is_refused_for_the_egress_reason_and_a_local_one_for_the_listener() {
    let ip: IpAddr = "203.0.113.50".parse().unwrap();
    let other_listens = tcp(&[("203.0.113.50", 22, OTHER)]);
    let no_ssh = egress_of(false, &[], &[80, 443]);
    let e = judge("203.0.113.50", ip, 22, ME, &other_listens, false, &no_ssh).unwrap_err();
    assert!(e.contains("ssh is denied for this crewmate"), "{e}");
    assert!(!e.contains("this server's"), "{e}");
    let denied = egress_of(
        true,
        &[("prod.example.com", &["203.0.113.50"])],
        &[80, 443, 22],
    );
    let e = judge("203.0.113.50", ip, 443, ME, &other_listens, false, &denied).unwrap_err();
    assert!(e.contains("denied by this crewmate's egress rules"), "{e}");
    assert!(!e.contains("this server's"), "{e}");
    // The same address as the server's own: the listener decides, egress is not asked.
    let e = judge(
        "203.0.113.50",
        ip,
        22,
        ME,
        &other_listens,
        true,
        &open_egress(),
    )
    .unwrap_err();
    assert!(e.contains("this server's"), "{e}");
    assert_eq!(
        judge(
            "203.0.113.50",
            ip,
            22,
            ME,
            &tcp(&[("203.0.113.50", 22, ME)]),
            true,
            &no_ssh
        ),
        Ok(())
    );
}

// ---- a crewmate in its own network namespace (#968) ---------------------------------------------------------------------

fn net_reach() -> crate::crew::capture::spec::Reach {
    let mut r = crate::crew::capture::spec::Reach::of_uid(ME);
    r.net = Some(crate::crew::capture::spec::NetReach {
        gateway: std::net::Ipv4Addr::new(127, 77, 1, 1),
        peer: std::net::Ipv4Addr::new(127, 77, 1, 2),
        prefix: "198.18.0.0/15".into(),
    });
    r
}

// In its own namespace `localhost` is the crewmate's: the browser, which runs there, finds its server or nothing. Asking the
// host's own table (as the shared-loopback mode does) would refuse a server the crewmate really has.
#[tokio::test]
async fn in_its_own_namespace_a_loopback_url_is_the_crewmates_and_needs_no_listener_of_the_hosts() {
    let r = net_reach();
    for url in [
        "http://localhost:3000/",
        "http://127.0.0.1:36552/x",
        "http://[::1]:5173/",
        "http://app.localhost:8080/",
    ] {
        assert_eq!(r.check_url(url).await, Ok(()), "{url}");
    }
    // Everything that is not its own loopback is judged as before: a private address, the metadata address, and the block
    // of every crewmate's address (another crewmate's namespace is a private network of this server).
    for url in [
        "http://10.1.2.3/",
        "http://169.254.169.254/latest",
        "http://192.168.1.1:80/",
    ] {
        assert!(r.check_url(url).await.is_err(), "{url}");
    }
    let e = r.check_url("http://198.18.0.6:3000/").await.unwrap_err();
    assert!(e.contains("denied by this crewmate's egress rules"), "{e}");
    // Without a namespace the old rule stands: this machine's loopback, no listener of the crewmate's there.
    let old = crate::crew::capture::spec::Reach::of_uid(ME);
    assert!(old.check_url("http://127.0.0.1:1/").await.is_err());
}

// The proxy of a crewmate in a namespace listens on its gateway and takes connections from its own address alone: another
// crewmate's veth address, or anything else that reaches the gateway, is turned away before it holds a slot.
// (Linux only: another 127.x.y.z address is the machine's own there; macOS has 127.0.0.1 alone.)
#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_proxy_of_a_crewmate_in_a_namespace_takes_connections_from_its_own_address_only() {
    let r = net_reach();
    // The loopback range stands in for the veth: every 127.x.y.z is this machine's, so the addresses can be bound.
    let mut r = r;
    r.runner = None;
    let net = r.net.clone().unwrap();
    let g = Guard::start_on_gateway(&net, ME, r.rules(), r.names())
        .await
        .unwrap();
    assert_eq!(g.url(), format!("http://127.77.1.1:{}", g.port));

    let from = |src: std::net::Ipv4Addr| async move {
        let sock = tokio::net::TcpSocket::new_v4().unwrap();
        sock.bind(std::net::SocketAddr::from((src, 0))).unwrap();
        let mut c = sock
            .connect(std::net::SocketAddr::from(([127, 77, 1, 1], g.port)))
            .await
            .unwrap();
        c.write_all(b"CONNECT 10.1.2.3:443 HTTP/1.1\r\nHost: x\r\n\r\n")
            .await
            .unwrap();
        let mut buf = vec![0u8; 512];
        let n = tokio::time::timeout(Duration::from_secs(3), c.read(&mut buf))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    };
    // Its own address is served: the proxy judges the request (a private destination is refused for its own reason).
    let mine = from(std::net::Ipv4Addr::new(127, 77, 1, 2)).await;
    assert!(
        mine.contains("private, link-local or metadata address"),
        "served: {mine:?}"
    );
    // Another address is turned away before its request is read.
    let other = from(std::net::Ipv4Addr::new(127, 77, 1, 3)).await;
    assert!(
        other.contains("is not that crewmate's"),
        "not served: {other:?}"
    );
}

// The block of the crewmates' addresses reaches the proxy's judge as a denied range, whatever the owner's policy says.
#[tokio::test]
async fn the_block_of_the_crewmates_addresses_is_refused_by_the_proxy_in_a_namespace() {
    let r = net_reach();
    let names = r.names();
    let merged = names.merged(&r.egress).await;
    let (v4, _) = crate::crew::spawn::egress::deny_sets(&merged);
    assert!(v4.iter().any(|c| c == "198.18.0.0/15"), "{v4:?}");
    // The shared-loopback mode adds nothing.
    let plain = crate::crew::capture::spec::Reach::of_uid(ME);
    let merged = plain.names().merged(&plain.egress).await;
    assert!(crate::crew::spawn::egress::deny_sets(&merged).0.is_empty());
}
