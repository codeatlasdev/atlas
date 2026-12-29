//! `atlas crew gate <engine>`: the command codex runs as its `PreToolUse` and `UserPromptSubmit` hook (R16).
//!
//! codex gives the hook one JSON event on stdin and reads what it does: exit 2 with a reason on stderr blocks the call,
//! exit 0 lets it run. **Every other end lets it run too** (measured on 0.172.0: a missing command, exit 1, a timeout, a
//! reply that is not JSON), so this command allows only on an explicit `allow` from hostd and exits 2 on every error of
//! its own: no endpoint, hostd unreachable, a refused token, an answer that is not one.
//!
//! The pane, the port and the crewmate's token come from the environment hostd gave the engine (`TurnCtx::atlas_env`).
//! Nothing is read from the work tree.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::crew::github::app::helper::Endpoint;
use crate::crew::mcp::HOSTD_AWAY;

/// What the command does: the exit code and what it prints.
#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    fn allow(stdout: String) -> Self {
        Self {
            code: 0,
            stdout,
            stderr: String::new(),
        }
    }

    fn block(reason: impl Into<String>) -> Self {
        Self {
            code: 2,
            stdout: String::new(),
            stderr: reason.into(),
        }
    }
}

/// One HTTP exchange with hostd's hook server: `(status, body)`.
type Post<'a> = &'a dyn Fn(&Endpoint, &str, &str, Duration) -> Result<(u16, String), String>;

/// [`Post`], asked again while hostd is away, when the turn has a file that says where hostd is now (it outlives a restart,
/// `engine::held`): as `crew mcp` does for a permission request. All attempts together end by `within`, whatever hostd does:
/// codex *allows* the call of a hook that outlives its limit, so an answer that comes after it is no answer.
fn post_while_away(
    env: &dyn Fn(&str) -> Option<String>,
    post: Post<'_>,
    mut ep: Endpoint,
    path: impl Fn(&Endpoint) -> String,
    body: &str,
    within: Duration,
) -> Result<(u16, String), String> {
    let held = env("ATLAS_HOOK_ENDPOINT").is_some_and(|f| !f.is_empty());
    let end = Instant::now() + within;
    let mut away_until = None;
    let mut left = within;
    loop {
        let sent = post(&ep, &path(&ep), body, left);
        if Instant::now() >= end {
            return Err("nobody answered the approval request in time".to_string());
        }
        let away = *away_until.get_or_insert_with(|| Instant::now() + HOSTD_AWAY);
        if sent.is_ok() || !held || Instant::now() >= away {
            return sent;
        }
        std::thread::sleep(Duration::from_millis(250));
        left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return sent;
        }
        // The next hostd listens on another port.
        ep = Endpoint::from_env(env).unwrap_or(ep);
    }
}

/// The decision of one hook event, given a way to reach hostd (`post`) and the environment (`env`).
pub fn decide(
    kind: &str,
    stdin: &str,
    env: impl Fn(&str) -> Option<String>,
    post: Post<'_>,
) -> Outcome {
    // hostd waits for a person up to its own limit; this outlives it, so hostd's answer (a timeout deny included) comes
    // first, and ends before codex's own limit for the hook (`gate::HOOK_TIMEOUT`).
    let wait = crate::agents::hook_server::CREWMATE_DECISION_WAIT + Duration::from_secs(60);
    decide_within(kind, stdin, env, post, wait)
}

fn decide_within(
    kind: &str,
    stdin: &str,
    env: impl Fn(&str) -> Option<String>,
    post: Post<'_>,
    wait: Duration,
) -> Outcome {
    let Ok(event) = serde_json::from_str::<Value>(stdin) else {
        return Outcome::block(
            "hostd's gate could not read the hook event (not JSON); the call was not run",
        );
    };
    match event["hook_event_name"].as_str() {
        Some("UserPromptSubmit") => {
            // Only a report that the hooks run. Whatever happens, the prompt goes on: the tripwire is hostd's.
            if let Some(ep) = Endpoint::from_env(&env) {
                let body =
                    json!({"pane_key": ep.pane_key, "nonce": env("ATLAS_GATE_NONCE")}).to_string();
                let _ = post_while_away(
                    &env,
                    post,
                    ep,
                    |ep| format!("/crew/{}/gate_ready", ep.crewmate),
                    &body,
                    // Under codex's limit for this hook.
                    Duration::from_secs(25),
                );
            }
            Outcome::allow(String::new())
        }
        Some("PreToolUse") => pre_tool_use(kind, &event, &env, post, wait),
        // An event this command was not registered for: no opinion.
        _ => Outcome::allow(String::new()),
    }
}

fn pre_tool_use(
    kind: &str,
    event: &Value,
    env: &dyn Fn(&str) -> Option<String>,
    post: Post<'_>,
    wait: Duration,
) -> Outcome {
    let Some(ep) = Endpoint::from_env(env) else {
        return Outcome::block(
            "hostd's gate has no endpoint (the engine was not started by hostd); the call was not run",
        );
    };
    let body = json!({
        "pane_key": ep.pane_key,
        // This turn's own secret: the decision route accepts a pane's calls only with it (`runner::suspend::turn_is_calling`).
        "turn": env("ATLAS_TURN_SECRET"),
        "payload": {"tool_name": event["tool_name"], "tool_input": event["tool_input"]},
    })
    .to_string();
    let path = |_: &Endpoint| format!("/hook/{kind}/decision");
    let (status, reply) = match post_while_away(env, post, ep, path, &body, wait) {
        Ok(r) => r,
        Err(e) => return Outcome::block(format!("the approval request failed: {e}")),
    };
    if status != 200 {
        return Outcome::block(format!(
            "the approval request failed: hostd answered {status}"
        ));
    }
    let Ok(v) = serde_json::from_str::<Value>(&reply) else {
        return Outcome::block("the approval request failed: hostd's answer was not JSON");
    };
    if v["decision"] == "allow" {
        // What hostd wants the agent to read with an allow (a mode change, the owner's comment).
        return Outcome::allow(match v["steer"].as_str().filter(|s| !s.is_empty()) {
            Some(s) => json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "additionalContext": s,
            }})
            .to_string(),
            None => String::new(),
        });
    }
    let reason = match (
        v["message"].as_str().filter(|m| !m.is_empty()),
        v["decision"].as_str(),
    ) {
        (Some(m), _) => m.to_string(),
        (None, Some("deny")) => "the owner denied this tool call".to_string(),
        _ => "nobody answered the approval request in time".to_string(),
    };
    Outcome::block(reason)
}

/// `POST path` to hostd's hook server over loopback with the crewmate's token; `(status, body)`.
pub fn http_post(
    ep: &Endpoint,
    path: &str,
    body: &str,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], ep.port));
    let end = Instant::now() + timeout;
    let limit = timeout.clamp(Duration::from_millis(1), Duration::from_secs(2));
    let mut s = std::net::TcpStream::connect_timeout(&addr, limit)
        .map_err(|e| format!("hostd is not reachable: {e}"))?;
    let _ = s.set_write_timeout(Some(timeout));
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nX-Atlas-Hook-Token: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        ep.token,
        body.len()
    );
    s.write_all(req.as_bytes())
        .map_err(|e| format!("hostd: {e}"))?;
    let mut resp = Vec::new();
    let mut chunk = [0u8; 8192];
    // The limit is of the whole answer: a timeout per read would start over at every byte.
    while resp.len() < 8 << 20 {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err("hostd: the answer took too long".to_string());
        }
        let _ = s.set_read_timeout(Some(left));
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => resp.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("hostd: {e}")),
        }
    }
    let resp = String::from_utf8_lossy(&resp);
    let (head, payload) = resp.split_once("\r\n\r\n").ok_or("hostd sent no answer")?;
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or("hostd sent no status")?;
    Ok((status, payload.to_string()))
}

/// Run as `atlas crew gate <engine>`: the event on stdin, the answer on stdout and stderr, the exit code for the engine.
pub fn run(kind: &str) -> i32 {
    let mut input = String::new();
    // tree-access: the engine's own stdin, no path
    let _ = std::io::stdin().take(8 << 20).read_to_string(&mut input);
    let out = decide(kind, &input, |k| std::env::var(k).ok(), &http_post);
    if !out.stdout.is_empty() {
        println!("{}", out.stdout);
    }
    if !out.stderr.is_empty() {
        eprintln!("{}", out.stderr);
    }
    out.code
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    // #1574: a turn that outlives hostd has a file that says where hostd is now. A call made while hostd is away is made
    // again, to the new port, and is not refused.
    #[test]
    fn a_held_turns_call_is_asked_again_until_hostd_is_back() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("endpoint");
        let at = |port: u16| {
            std::fs::write(
                &file,
                format!("ATLAS_HOOK_PORT={port}\nATLAS_HOOK_TOKEN=tok\n"),
            )
            .unwrap();
        };
        at(4000);
        let ports = RefCell::new(vec![]);
        let post = |ep: &Endpoint, _: &str, _: &str, _: Duration| {
            ports.borrow_mut().push(ep.port);
            if ep.port == 4000 {
                at(4001);
                return Err("hostd is not reachable".to_string());
            }
            Ok((200, r#"{"decision":"allow"}"#.to_string()))
        };
        let path = file.to_string_lossy().into_owned();
        let out = decide(
            "codex",
            &pre("Bash", json!({"command": "ls"})),
            |k| {
                if k == "ATLAS_HOOK_ENDPOINT" {
                    Some(path.clone())
                } else {
                    env(k)
                }
            },
            &post,
        );
        assert_eq!(out.code, 0, "{}", out.stderr);
        assert_eq!(*ports.borrow(), [4000, 4001]);
    }

    // codex allows the call of a hook that outlives its limit: one deadline covers every attempt, and an answer after it
    // is refused.
    #[test]
    fn an_answer_after_the_deadline_is_refused_however_the_attempts_went() {
        let within = Duration::from_millis(600);
        let asked = RefCell::new(vec![]);
        let post = |_: &Endpoint, _: &str, _: &str, left: Duration| {
            asked.borrow_mut().push(left);
            if asked.borrow().len() == 1 {
                std::thread::sleep(Duration::from_millis(100));
                return Err("hostd is not reachable".to_string());
            }
            std::thread::sleep(within);
            Ok((200, r#"{"decision":"allow"}"#.to_string()))
        };
        let out = decide_within(
            "codex",
            &pre("Bash", json!({"command": "ls"})),
            |k| {
                if k == "ATLAS_HOOK_ENDPOINT" {
                    Some("/nowhere".to_string())
                } else {
                    env(k)
                }
            },
            &post,
            within,
        );
        assert_eq!(out.code, 2, "{}", out.stdout);
        let asked = asked.borrow();
        assert_eq!(asked.len(), 2);
        assert!(asked[1] < within - Duration::from_millis(100), "{asked:?}");
    }

    type Reply = Result<(u16, String), String>;

    const PANE: &str = "crew:3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b:t1";

    fn env(k: &str) -> Option<String> {
        match k {
            "ATLAS_HOOK_PORT" => Some("4000".into()),
            "ATLAS_HOOK_TOKEN" => Some("tok".into()),
            "ATLAS_PANE_KEY" => Some(PANE.into()),
            "ATLAS_TURN_SECRET" => Some("turn-secret".into()),
            "ATLAS_CREWMATE_ID" => Some("3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b".into()),
            _ => None,
        }
    }

    fn pre(tool: &str, input: Value) -> String {
        json!({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input, "tool_use_id": "c1"}).to_string()
    }

    fn with(
        reply: Result<(u16, String), String>,
        stdin: &str,
        env: impl Fn(&str) -> Option<String>,
    ) -> (Outcome, Vec<(String, String)>) {
        let seen = RefCell::new(vec![]);
        let post = |_: &Endpoint, path: &str, body: &str, _: Duration| {
            seen.borrow_mut().push((path.to_string(), body.to_string()));
            reply.clone()
        };
        let out = decide("codex", stdin, env, &post);
        (out, seen.into_inner())
    }

    #[test]
    fn an_explicit_allow_runs_the_call_and_asks_hostd_about_exactly_this_call() {
        let (out, seen) = with(
            Ok((200, r#"{"decision":"allow"}"#.into())),
            &pre("Bash", json!({"command": "ls"})),
            env,
        );
        assert_eq!(
            out,
            Outcome {
                code: 0,
                stdout: String::new(),
                stderr: String::new()
            }
        );
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "/hook/codex/decision");
        let body: Value = serde_json::from_str(&seen[0].1).unwrap();
        assert_eq!(body["pane_key"], PANE);
        assert_eq!(body["turn"], "turn-secret");
        assert_eq!(body["payload"]["tool_name"], "Bash");
        assert_eq!(body["payload"]["tool_input"]["command"], "ls");
    }

    #[test]
    fn an_allow_with_a_steer_hands_it_to_codex_as_context() {
        let (out, _) = with(
            Ok((200, r#"{"decision":"allow","steer":"mode is ask"}"#.into())),
            &pre("Bash", json!({})),
            env,
        );
        assert_eq!(out.code, 0);
        let v: Value = serde_json::from_str(&out.stdout).unwrap();
        assert_eq!(v["hookSpecificOutput"]["additionalContext"], "mode is ask");
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    }

    // codex lets a call run on anything but exit 2 (measured), so every one of these must be exit 2.
    #[test]
    fn everything_that_is_not_an_explicit_allow_blocks_with_a_reason() {
        let ok = |s: &str| Ok((200, s.to_string()));
        let cases: Vec<(Reply, &str)> = vec![
            (
                ok(r#"{"decision":"deny","message":"policy rule x: no"}"#),
                "policy rule x: no",
            ),
            (ok(r#"{"decision":"deny"}"#), "denied"),
            (
                ok(r#"{"decision":null,"message":"nobody is connected"}"#),
                "nobody is connected",
            ),
            (ok(r#"{"decision":null}"#), "nobody answered"),
            (ok(r#"{}"#), "nobody answered"),
            (ok("not json"), "not JSON"),
            (ok(r#"{"decision":"ALLOW"}"#), "nobody answered"),
            (Ok((403, String::new())), "403"),
            (Ok((500, r#"{"decision":"allow"}"#.into())), "500"),
            (
                Err("hostd is not reachable: refused".into()),
                "not reachable",
            ),
        ];
        for (reply, expect) in cases {
            let (out, _) = with(reply.clone(), &pre("Bash", json!({"command": "ls"})), env);
            assert_eq!(out.code, 2, "{reply:?}");
            assert!(
                out.stdout.is_empty(),
                "{reply:?}: a block must print nothing for codex to parse"
            );
            assert!(out.stderr.contains(expect), "{reply:?}: {}", out.stderr);
        }
    }

    #[test]
    fn no_endpoint_no_pane_and_a_bad_event_block_without_calling_hostd() {
        let allow = || Ok((200, r#"{"decision":"allow"}"#.to_string()));
        for (stdin, e) in [
            (
                pre("Bash", json!({})),
                (|_: &str| None) as fn(&str) -> Option<String>,
            ),
            ("not json".to_string(), env),
        ] {
            let (out, seen) = with(allow(), &stdin, e);
            assert_eq!(out.code, 2, "{stdin}");
            assert!(seen.is_empty(), "{stdin}: hostd was asked");
        }
        // The pane key is what says whose call it is: without it there is nothing to ask about.
        let no_pane = |k: &str| if k == "ATLAS_PANE_KEY" { None } else { env(k) };
        let (out, seen) = with(allow(), &pre("Bash", json!({})), no_pane);
        assert_eq!((out.code, seen.len()), (2, 0));
    }

    #[test]
    fn the_readiness_hook_reports_in_and_never_blocks_the_prompt() {
        let stdin = json!({"hook_event_name": "UserPromptSubmit", "prompt": "x"}).to_string();
        let (out, seen) = with(Ok((204, String::new())), &stdin, env);
        assert_eq!(out.code, 0);
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].0,
            "/crew/3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b/gate_ready"
        );
        // hostd down: the prompt still goes on (the tripwire notices that no hook reported in).
        let (out, _) = with(Err("down".into()), &stdin, env);
        assert_eq!(out.code, 0);
        // An event this command is not for.
        let (out, seen) = with(
            Ok((204, String::new())),
            &json!({"hook_event_name": "Stop"}).to_string(),
            env,
        );
        assert_eq!((out.code, seen.len()), (0, 0));
    }
}
