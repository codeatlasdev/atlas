//! `atlas proxy` against the real binary: `start` launches the detached daemon, a route a runner publishes is served
//! by name, `status --json` lists it and `stop` ends it. HOME is a temp dir, so `~/.atlas/proxy` is the test's own,
//! and `ATLAS_PROXY_PORT=0` takes a free port instead of 80.

// HOME is where `~/.atlas` lives on Unix; Windows reads the profile folder instead.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;

use atlas_core::proxy::{Route, Routes};
use serde_json::Value;

mod common;

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

fn atlas(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .args(args)
        .env("HOME", home)
        .env("ATLAS_LANG", "en")
        .env("ATLAS_PROXY_PORT", "0")
        .output()
        .unwrap()
}

fn json_of(out: &std::process::Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
}

/// One-shot HTTP backend: answers the first request with `body`.
fn backend(body: &'static str) -> u16 {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = s.read(&mut buf);
        let _ = write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    port
}

#[test]
fn start_serves_a_published_name_status_lists_it_and_stop_ends_the_daemon() {
    let home = tempfile::tempdir().unwrap();
    let started = json_of(&atlas(home.path(), &["proxy", "start", "--json"]));
    assert_eq!(started["running"], true, "{started}");
    let (port, pid) = (
        started["port"].as_u64().unwrap() as u16,
        started["pid"].as_u64().unwrap() as u32,
    );
    assert!(atlas_core::sys::pid_alive(pid));
    // A second start finds the same proxy instead of launching another.
    assert_eq!(
        json_of(&atlas(home.path(), &["proxy", "start", "--json"]))["pid"],
        pid
    );

    // What `atlas dev` does for each service (this test process stands in for the runner).
    let svc = backend("hello from api");
    Routes::at(home.path().join(".atlas/proxy"), atlas_core::sys::pid_alive)
        .publish(
            std::process::id(),
            vec![Route {
                hostname: "api.shop.localhost".into(),
                port: svc,
                root: "/shop".into(),
                service: "api".into(),
                owner: 0,
                on_request: false,
            }],
        )
        .unwrap();
    let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    write!(
        s,
        "GET / HTTP/1.1\r\nHost: api.shop.localhost:{port}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).unwrap();
    assert!(
        resp.starts_with("HTTP/1.1 200") && resp.ends_with("hello from api"),
        "{resp}"
    );

    let status = json_of(&atlas(home.path(), &["proxy", "status", "--json"]));
    assert_eq!(
        status["routes"][0]["url"],
        format!("http://api.shop.localhost:{port}"),
        "{status}"
    );

    let stop = atlas(home.path(), &["proxy", "stop"]);
    assert!(
        stop.status.success(),
        "{}",
        String::from_utf8_lossy(&stop.stderr)
    );
    assert!(!atlas_core::sys::pid_alive(pid));
    assert_eq!(
        json_of(&atlas(home.path(), &["proxy", "status", "--json"]))["running"],
        false
    );
}

// `atlas url` is for scripts: the URL alone on stdout, exit 3 for a name that is no service, exit 1 with
// `--running` when nothing runs it.
#[test]
fn atlas_url_prints_the_url_and_its_exit_code_says_unknown_or_not_running() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    std::fs::write(
        project.path().join("atlas.yaml"),
        "name: shop\nservices:\n  web: { command: w, port: 24620 }\n",
    )
    .unwrap();
    let url = |args: &[&str]| {
        let mut a = vec!["url"];
        a.extend_from_slice(args);
        a.extend_from_slice(&["--dir", project.path().to_str().unwrap()]);
        atlas(home.path(), &a)
    };
    let out = url(&["web"]);
    assert_eq!(
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).trim()
        ),
        (Some(0), "http://localhost:24620")
    );
    let json = json_of(&url(&["web", "--json"]));
    assert_eq!(
        (json["hostname"].as_str(), json["state"].is_null()),
        (Some("shop.localhost"), true)
    );
    assert_eq!(url(&["nope"]).status.code(), Some(3));
    assert_eq!(url(&["web", "--running"]).status.code(), Some(1));
}

/// GET `/` for `host` through the proxy on `port`: the whole response, or what went wrong. The proxy answers within
/// 2 x `HOLD` (30 s: the start, then the answer's head) whatever its service does, so the 100 s read timeout means the
/// proxy itself is stuck (#1284).
fn get_via(port: u16, host: &str) -> Result<String, String> {
    let mut s =
        TcpStream::connect((Ipv4Addr::LOCALHOST, port)).map_err(|e| format!("connect: {e}"))?;
    s.set_read_timeout(Some(std::time::Duration::from_secs(100)))
        .unwrap();
    write!(
        s,
        "GET / HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|e| format!("write: {e}"))?;
    // Read to the end the request asked for (`Connection: close`). A timeout says what had arrived by then: a whole
    // response with no end means the proxy kept the connection open; nothing means no answer at all.
    let asked = std::time::Instant::now();
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).map_err(|e| {
        format!(
            "no end of the answer for {host} after {:?} ({e}); received {} bytes: {:?}",
            asked.elapsed(),
            resp.len(),
            String::from_utf8_lossy(&resp)
        )
    })?;
    Ok(String::from_utf8_lossy(&resp).into_owned())
}

/// The end of `text`, at most `max` bytes, on a char boundary.
fn tail(text: &str, max: usize) -> &str {
    let mut from = text.len().saturating_sub(max);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

fn run_text(program: &str, args: &[&str]) -> String {
    match Command::new(program).args(args).output() {
        Ok(o) => format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(e) => format!("{program}: {e}"),
    }
}

/// Everything that tells a hung or failed request apart (#1284), read while the run, the proxy and the service still
/// live: the proxy's status, its log and the service's, the sockets of both ports, the processes, and (macOS) a
/// one-second sample of the proxy. Printed in the failure message, since CI keeps no files of a test.
fn proxy_report(home: &Path, root: &Path, status: &Value, service_port: u16) -> String {
    let mut out = String::new();
    let mut section = |title: &str, body: String| {
        out.push_str(&format!("\n===== {title} =====\n{}\n", body.trim_end()));
    };
    section("uptime", run_text("uptime", &[]));
    section(
        "atlas proxy status --json",
        String::from_utf8_lossy(&atlas(home, &["proxy", "status", "--json"]).stdout).into_owned(),
    );
    let proxy_port = status["port"].as_u64().unwrap_or(0);
    let proxy_pid = status["pid"].as_u64().unwrap_or(0);
    for port in [proxy_port, u64::from(service_port)] {
        section(
            &format!("lsof -nP -iTCP:{port}"),
            run_text("lsof", &["-nP", &format!("-iTCP:{port}")]),
        );
    }
    section(
        "ps (python, atlas)",
        run_text("ps", &["-axo", "pid,ppid,stat,etime,command"])
            .lines()
            .filter(|l| l.contains("web.py") || l.contains("atlas"))
            .collect::<Vec<_>>()
            .join("\n"),
    );
    if let Ok(logs) = std::fs::read_dir(root.join(".logs")) {
        let mut files: Vec<_> = logs.flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files.into_iter().filter(|f| f.is_file()) {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            section(&f.display().to_string(), tail(&text, 6000).to_string());
        }
    }
    let proxy_log = home.join(".atlas/proxy/proxy.log");
    section(
        &proxy_log.display().to_string(),
        tail(
            &std::fs::read_to_string(&proxy_log).unwrap_or_default(),
            6000,
        )
        .to_string(),
    );
    if cfg!(target_os = "macos") && proxy_pid != 0 {
        let sampled = run_text("sample", &[&proxy_pid.to_string(), "1"]);
        // Every thread, with Rust's long symbols cut.
        let lines: Vec<String> = sampled
            .lines()
            .take(600)
            .map(|l| l.chars().take(240).collect())
            .collect();
        section(&format!("sample {proxy_pid} 1"), lines.join("\n"));
    }
    out
}

fn api_state(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join(".logs/.tui-status.json")).ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    v["services"]["api"]["state"].as_str().map(str::to_string)
}

// #877 acceptance, end to end: a real run and the proxy it launches. `api` has `autostart: on_request`, so it stays
// stopped until the first request to its name, which starts it and gets its answer.
#[test]
fn the_first_request_to_an_on_request_service_starts_it_and_gets_its_answer() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join("wake");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("index.html"), "woke").unwrap();
    // Not `python3 -m http.server`: its name lookup takes longer than the proxy's hold on macOS CI (#1284).
    std::fs::write(root.join("web.py"), common::WEB_SERVER).unwrap();
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    std::fs::write(
        root.join("atlas.yaml"),
        format!(
            "name: wake\nservices:\n  api:\n    command: python3 web.py {port}\n    port: {port}\n    autostart: on_request\n"
        ),
    )
    .unwrap();
    let dir = root.to_str().unwrap();
    let run = |args: &[&str]| {
        let out = atlas(home.path(), &[args, &["--dir", dir]].concat());
        assert!(
            out.status.success(),
            "atlas {args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["dev", "--detach"]);
    let stop_all = || {
        let _ = atlas(home.path(), &["down", "--dir", dir]);
        let _ = atlas(home.path(), &["proxy", "stop"]);
    };
    // Off at boot.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while api_state(&root).as_deref() != Some("stopped") && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let before = api_state(&root);
    let proxy = json_of(&atlas(home.path(), &["proxy", "status", "--json"]));
    let host = json_of(&atlas(home.path(), &["url", "api", "--json", "--dir", dir]))["hostname"]
        .as_str()
        .unwrap()
        .to_string();
    let resp = proxy["port"].as_u64().map(|p| get_via(p as u16, &host));
    // A request that was not answered with the page leaves a report, taken before everything is stopped.
    let report = (!resp.as_ref().is_some_and(|r| {
        r.as_ref()
            .is_ok_and(|r| r.starts_with("HTTP/1.") && r.contains(" 200 ") && r.ends_with("woke"))
    }))
    .then(|| proxy_report(home.path(), &root, &proxy, port));
    stop_all();
    assert_eq!(before.as_deref(), Some("stopped"), "not started at boot");
    // The run published the stopped service's route, under the name `atlas url` gives (the only service with a port
    // is the primary: `wake.localhost`), so the request below reached `api` through it.
    let routed: Vec<(&str, &str, bool)> = proxy["routes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some((
                r["hostname"].as_str()?,
                r["service"].as_str()?,
                r["on_request"].as_bool()?,
            ))
        })
        .collect();
    assert_eq!(routed, [(host.as_str(), "api", true)], "{proxy}");
    assert_eq!(host, "wake.localhost");
    let report = report.unwrap_or_default();
    let resp = resp
        .unwrap_or_else(|| panic!("no proxy: {proxy}{report}"))
        .unwrap_or_else(|e| panic!("{e}{report}"));
    assert!(
        resp.starts_with("HTTP/1.0 200") || resp.starts_with("HTTP/1.1 200"),
        "{resp}{report}"
    );
    assert!(resp.ends_with("woke"), "{resp}{report}");
    // The request is in the service's proxy log, read the way `atlas_logs service=proxy:api` reads it.
    let logged = atlas_tui::mcp::logs::tail(
        &root.join(".logs"),
        &atlas_tui::mcp::logs::TailOpts {
            service: Some("proxy:api"),
            lines: 10,
            since_minutes: None,
            level: None,
            now_secs: 0,
        },
    )
    .unwrap();
    assert!(
        logged.iter().any(|l| l.text.contains("[proxy] GET / 200 ")),
        "{logged:?}"
    );
}

// #881 `atlas proxy alias`: a tool started by hand gets a name on this machine, outside any project; `status` marks it,
// `--remove` takes it back, and a name that cannot be a hostname is refused.
#[test]
fn an_alias_serves_a_hand_started_backend_by_name_until_it_is_removed() {
    let home = tempfile::tempdir().unwrap();
    let backend_port = backend("hello from mailpit");
    let added = json_of(&atlas(
        home.path(),
        &[
            "proxy",
            "alias",
            "mailpit",
            &backend_port.to_string(),
            "--json",
        ],
    ));
    let proxy_port = json_of(&atlas(home.path(), &["proxy", "status", "--json"]))["port"]
        .as_u64()
        .unwrap() as u16;
    assert_eq!(
        added["url"],
        format!("http://mailpit.localhost:{proxy_port}"),
        "{added}"
    );
    let resp = get_via(proxy_port, "mailpit.localhost").unwrap_or_else(|e| panic!("{e}"));
    let status = json_of(&atlas(home.path(), &["proxy", "status", "--json"]));
    let bad = atlas(home.path(), &["proxy", "alias", "Mail Pit", "1"]);
    let removed = atlas(home.path(), &["proxy", "alias", "mailpit", "--remove"]);
    let after = json_of(&atlas(home.path(), &["proxy", "status", "--json"]));
    let again = atlas(home.path(), &["proxy", "alias", "mailpit", "--remove"]);
    let _ = atlas(home.path(), &["proxy", "stop"]);

    assert!(
        resp.starts_with("HTTP/1.1 200") && resp.ends_with("hello from mailpit"),
        "{resp}"
    );
    assert_eq!(
        (
            status["routes"][0]["hostname"].as_str(),
            status["routes"][0]["alias"].as_bool()
        ),
        (Some("mailpit.localhost"), Some(true)),
        "{status}"
    );
    assert_eq!(bad.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("cannot be a hostname"));
    assert!(removed.status.success());
    assert_eq!(after["routes"], serde_json::json!([]), "{after}");
    assert_eq!(
        again.status.code(),
        Some(1),
        "removing it twice says there is none"
    );
}

// #875 `atlas proxy trust`: an agent (no terminal) changes nothing and is told the command a person must run; with the
// trust step done (here a stand-in for the system's), the proxy's URLs turn https.
#[test]
fn trust_tells_an_agent_what_to_run_and_once_done_urls_are_https() {
    let home = tempfile::tempdir().unwrap();
    let with = |extra: &[(&str, &str)], args: &[&str]| {
        let mut c = Command::new(BIN);
        c.args(args)
            .env("HOME", home.path())
            .env("ATLAS_LANG", "en")
            .env("ATLAS_PROXY_PORT", "0")
            .env("ATLAS_PROXY_TLS_PORT", "0")
            .env_remove("ATLAS_PROXY_TRUST_BIN")
            .stdin(std::process::Stdio::null());
        for (k, v) in extra {
            c.env(k, v);
        }
        c.output().unwrap()
    };
    let agent = with(&[], &["proxy", "trust"]);
    assert_eq!(
        agent.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&agent.stderr)
    );
    let v: Value = serde_json::from_slice(&agent.stdout).unwrap();
    assert_eq!(
        (v["needs"].as_str(), v["command"].as_str()),
        (Some("trust"), Some("atlas dev proxy trust"))
    );
    assert!(!home.path().join(".atlas/proxy/ca.trusted").exists());
    let printed = with(&[], &["proxy", "trust", "--print"]);
    assert!(printed.status.success());
    assert!(String::from_utf8_lossy(&printed.stdout).contains("ca.pem"));

    let started = json_of(&with(&[], &["proxy", "start", "--json"]));
    let routes = Routes::at(home.path().join(".atlas/proxy"), atlas_core::sys::pid_alive);
    let route = |owner: u32| Route {
        hostname: "api.shop.localhost".into(),
        port: 1,
        root: "/shop".into(),
        service: "api".into(),
        owner,
        on_request: false,
    };
    routes.publish(std::process::id(), vec![route(0)]).unwrap();
    let url = |s: &Value| {
        s["routes"][0]["url"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let before = json_of(&with(&[], &["proxy", "status", "--json"]));
    let done = with(
        &[("ATLAS_PROXY_TRUST_BIN", "true")],
        &["proxy", "trust", "--json"],
    );
    let after = json_of(&with(&[], &["proxy", "status", "--json"]));
    let _ = with(&[], &["proxy", "stop"]);

    assert!(started["running"] == true, "{started}");
    assert!(
        url(&before).starts_with("http://api.shop.localhost:"),
        "{before}"
    );
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    assert!(
        url(&after).starts_with("https://api.shop.localhost:"),
        "{after}"
    );
}

// #882: `start --lan` announces each served name over mDNS while its route lives, withdraws it with the route, and
// leaves no publisher behind when the proxy stops. A shell script stands in for dns-sd / avahi-publish: it records its
// arguments under its own pid and waits.
#[test]
fn a_lan_proxy_announces_each_served_name_and_withdraws_it_with_the_route() {
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let calls = home.path().join("mdns");
    std::fs::create_dir_all(&calls).unwrap();
    let fake = home.path().join("publisher");
    std::fs::write(
        &fake,
        format!(
            "#!/bin/sh\necho \"$@\" > '{}'/$$\nexec sleep 600\n",
            calls.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let lan = |args: &[&str]| {
        Command::new(BIN)
            .args(args)
            .env("HOME", home.path())
            .env("ATLAS_LANG", "en")
            .env("ATLAS_PROXY_PORT", "0")
            .env("ATLAS_PROXY_TLS", "0")
            .env("ATLAS_PROXY_LAN_ADDRESS", "192.0.2.7")
            .env("ATLAS_MDNS_BIN", &fake)
            .output()
            .unwrap()
    };
    let started = json_of(&lan(&["proxy", "start", "--lan", "--json"]));
    assert_eq!(started["lan"], "192.0.2.7", "{started}");
    let port = started["port"].as_u64().unwrap();

    let table = Routes::at(home.path().join(".atlas/proxy"), atlas_core::sys::pid_alive);
    let web = Route {
        hostname: "web.shop.localhost".into(),
        port: 4100,
        root: "/shop".into(),
        service: "web".into(),
        owner: 0,
        on_request: false,
    };
    table
        .publish(std::process::id(), vec![web.clone()])
        .unwrap();
    let publisher = wait_for_publisher(&calls, "web-shop.local 192.0.2.7");
    let status = json_of(&lan(&["proxy", "status", "--json"]));
    assert_eq!(
        status["routes"][0]["lan_url"],
        format!("http://web-shop.local:{port}"),
        "{status}"
    );

    table.publish(std::process::id(), vec![]).unwrap();
    wait_dead(publisher, "the name to be withdrawn with its route");

    table.publish(std::process::id(), vec![web]).unwrap();
    std::fs::remove_file(calls.join(publisher.to_string())).unwrap();
    let again = wait_for_publisher(&calls, "web-shop.local");
    assert!(lan(&["proxy", "stop"]).status.success());
    wait_dead(again, "the publisher to end with the proxy");
}

/// The pid of the fake publisher whose arguments contain `needle`.
fn wait_for_publisher(calls: &Path, needle: &str) -> u32 {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        for e in std::fs::read_dir(calls).unwrap().flatten() {
            let args = std::fs::read_to_string(e.path()).unwrap_or_default();
            if args.contains(needle) {
                return e.file_name().to_string_lossy().parse().unwrap();
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no publisher with {needle:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn wait_dead(pid: u32, what: &str) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while atlas_core::sys::pid_alive(pid) {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
