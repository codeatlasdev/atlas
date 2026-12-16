//! `atlas hook` in a crewmate pane when hostd cannot answer: the hook must give NO decision
//! (empty stdout, exit 0), so Claude Code / Codex fall back to their own ask mode. A hook
//! that printed `allow` here would auto-approve a crewmate's tool call with nobody watching.
//!
//! Real binary, real loopback sockets, the env a crew claude gets (`ATLAS_HOOK_ENDPOINT` file
//! with port + token, `ATLAS_PANE_KEY=crew:<id>:<task>`). `atlas hook` serves claude-code and
//! codex; omp has no command hook (its approval extension is TypeScript).

// Loopback sockets and a Unix env; same gate as `setup.rs`.
#![cfg(unix)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use atlas_host::agents::hook_server::decision_body;

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

/// What listens on the hook port.
enum Hostd {
    /// Nothing: connect is refused.
    Nothing,
    /// Accepts, reads the request, never answers.
    Hangs,
    /// Answers every request with this JSON body.
    Replies(String),
}

/// A fake hostd hook server (one thread per connection, detached: it ends with the test binary).
/// `requests` yields the text of each request it received.
struct FakeHostd {
    port: u16,
    requests: mpsc::Receiver<String>,
}

impl FakeHostd {
    fn start(mode: &Hostd) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let (req_tx, requests) = mpsc::channel();
        let reply = match mode {
            Hostd::Replies(body) => Some(body.clone()),
            _ => None,
        };
        if matches!(mode, Hostd::Nothing) {
            // Port closed again: nothing listens on it.
            drop(listener);
            return Self { port, requests };
        }
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = listener.accept() {
                let (req_tx, reply) = (req_tx.clone(), reply.clone());
                std::thread::spawn(move || {
                    let _ = req_tx.send(read_request(&mut s));
                    match reply {
                        Some(body) => {
                            let _ = write!(
                                s,
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                        }
                        // Silent: hold the connection open until the hook gives up and closes it.
                        None => {
                            let mut sink = [0u8; 64];
                            while s.read(&mut sink).unwrap_or(0) > 0 {}
                        }
                    }
                });
            }
        });
        Self { port, requests }
    }
}

/// The HTTP request (head + Content-Length body) as text.
fn read_request(s: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = s.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let len = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")?
                        .trim()
                        .parse::<usize>()
                        .ok()
                })
                .unwrap_or(0);
            if body.len() >= len {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    elapsed: Duration,
}

/// Run `atlas hook <harness> <event>` as a crewmate's agent would, hostd on `port`.
/// `decision_secs` is `ATLAS_HOOK_DECISION_SECS` (a crew sets 1800; kept short here).
fn run_hook(harness: &str, event: &str, port: u16, decision_secs: u64) -> Ran {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let endpoint = dir.join("hook-endpoint");
    std::fs::write(
        &endpoint,
        format!("ATLAS_HOOK_PORT={port}\nATLAS_HOOK_TOKEN=t0k3n\n"),
    )
    .unwrap();
    let input = serde_json::json!({
        "session_id": "s1", "cwd": dir, "hook_event_name": event,
        "tool_name": "Bash", "tool_input": {"command": "rm -rf build"}, "tool_use_id": "tu1",
    })
    .to_string();
    let start = Instant::now();
    let mut child = Command::new(BIN)
        .args(["hook", harness, event])
        .current_dir(&dir)
        .env("HOME", &dir)
        .env("ATLAS_HOOK_ENDPOINT", &endpoint)
        .env("ATLAS_PANE_KEY", "crew:cm1:task1")
        .env("ATLAS_CREWMATE_ID", "cm1")
        .env("ATLAS_HOOK_DECISION_SECS", decision_secs.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let o = child.wait_with_output().unwrap();
    Ran {
        code: o.status.code(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        elapsed: start.elapsed(),
    }
}

/// No decision: exit 0 and not one byte on stdout (no allow, no deny, no `permissionDecision`).
#[track_caller]
fn assert_no_opinion(r: &Ran, what: &str) {
    assert_eq!(r.code, Some(0), "{what}: exit; stderr={:?}", r.stderr);
    assert!(
        r.stdout.is_empty(),
        "{what}: the hook decided without hostd: {:?}",
        r.stdout
    );
}

const EVENTS: [&str; 2] = ["pre-tool-use", "permission-request"];
const HARNESSES: [&str; 2] = ["claude-code", "codex"];
/// The registered `PreToolUse` hook is killed by the harness after 10 s
/// (`setup/hooks_json.rs` `TIMEOUT_SECS`): the hook has to be done well before that.
const PRE_TOOL_USE_BOUND: Duration = Duration::from_secs(8);

#[test]
fn crewmate_hook_gives_no_decision_when_nothing_listens_on_the_hostd_port() {
    for harness in HARNESSES {
        for event in EVENTS {
            let hostd = FakeHostd::start(&Hostd::Nothing);
            let r = run_hook(harness, event, hostd.port, 1800);
            assert_no_opinion(&r, &format!("{harness} {event} (connection refused)"));
            // Refused is immediate: it must not wait out the 30 min decision window.
            assert!(
                r.elapsed < PRE_TOOL_USE_BOUND,
                "{harness} {event}: took {:?}",
                r.elapsed
            );
        }
    }
}

#[test]
fn crewmate_hook_gives_no_decision_and_returns_in_time_when_hostd_never_answers() {
    for harness in HARNESSES {
        for event in EVENTS {
            let hostd = FakeHostd::start(&Hostd::Hangs);
            // 1 s decision window: `atlas hook` waits that + 2 s for a permission prompt.
            let r = run_hook(harness, event, hostd.port, 1);
            assert_no_opinion(&r, &format!("{harness} {event} (hostd silent)"));
            // The hook did reach hostd (the scenario is real), on the endpoint its event uses.
            let mut seen = Vec::new();
            let decision = loop {
                match hostd.requests.recv_timeout(Duration::from_secs(5)) {
                    Ok(req) => {
                        seen.push(req);
                        if seen.last().unwrap().contains("/decision") || event == "pre-tool-use" {
                            break seen.last().unwrap().contains("/decision");
                        }
                    }
                    Err(_) => panic!("{harness} {event}: hostd saw {seen:?}"),
                }
            };
            assert_eq!(
                decision,
                event == "permission-request",
                "{harness} {event}: {seen:?}"
            );
            assert!(
                seen.iter().all(|r| r.contains("crew:cm1:task1")),
                "{harness} {event}: not a crewmate request: {seen:?}"
            );
            assert!(
                r.elapsed < PRE_TOOL_USE_BOUND,
                "{harness} {event}: a silent hostd held the hook for {:?}",
                r.elapsed
            );
        }
    }
}

#[test]
fn crewmate_hook_gives_no_decision_when_hostd_has_no_answer_for_the_prompt() {
    // Hostd's own reply when nobody answered (`{"decision":null}`), and noise that is no verdict.
    let replies = [
        decision_body(None),
        "{}".to_string(),
        "not json".to_string(),
        r#"{"decision":"maybe"}"#.to_string(),
    ];
    for body in replies {
        for harness in HARNESSES {
            let hostd = FakeHostd::start(&Hostd::Replies(body.clone()));
            let r = run_hook(harness, "permission-request", hostd.port, 1);
            assert_no_opinion(&r, &format!("{harness} permission-request, reply {body:?}"));
        }
    }
}

#[test]
fn crewmate_permission_request_prints_hostds_verdict_so_the_no_opinion_checks_can_fail() {
    // Control: the same setup does print a decision when hostd gives one, so empty stdout above
    // is the hook's choice, not a harness that cannot see output.
    for harness in HARNESSES {
        for (verdict, behavior) in [(true, "allow"), (false, "deny")] {
            let hostd = FakeHostd::start(&Hostd::Replies(decision_body(Some(verdict))));
            let r = run_hook(harness, "permission-request", hostd.port, 1);
            assert_eq!(r.code, Some(0), "{harness}: {}", r.stderr);
            let v: serde_json::Value = serde_json::from_str(r.stdout.trim())
                .unwrap_or_else(|_| panic!("{harness} {behavior}: {:?}", r.stdout));
            assert_eq!(
                v["hookSpecificOutput"]["hookEventName"],
                "PermissionRequest"
            );
            assert_eq!(v["hookSpecificOutput"]["decision"]["behavior"], behavior);
        }
    }
}

#[test]
fn crewmate_pre_tool_use_never_allows_even_when_hostd_says_allow() {
    // `PreToolUse` only ever denies (the `atlas dev` guard); a hostd `allow` reply is not
    // something it may echo as a `permissionDecision`.
    for harness in HARNESSES {
        let hostd = FakeHostd::start(&Hostd::Replies(decision_body(Some(true))));
        let r = run_hook(harness, "pre-tool-use", hostd.port, 1);
        assert_no_opinion(&r, &format!("{harness} pre-tool-use, hostd says allow"));
    }
}
