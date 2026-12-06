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
