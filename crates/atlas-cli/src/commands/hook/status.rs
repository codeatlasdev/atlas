//! Status reporting to `atlas hostd`'s hook server: map a harness event to its
//! vocabulary and POST it over loopback.

use std::io::Read;

use atlas_host::agents::hook_server;
use serde_json::Value;

use super::{Event, Harness};

/// Status event for hostd's hook server, in the vocabulary its `normalize`
/// understands. `None` = not a status change worth sending.
pub fn status_payload(event: Event, input: &Value) -> Option<Value> {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let name = match event {
        Event::SessionStart => "session_start",
        Event::UserPromptSubmit => "user_prompt_submit",
        Event::PreToolUse => "pre_tool_use",
        Event::PostToolUse => "post_tool_use",
        Event::Stop | Event::StopFailure => "stop",
        Event::SessionEnd => "session_end",
        // Not a status change: `run` does not report them.
        Event::Guard | Event::PeerMessage | Event::PrePush => return None,
        Event::PermissionRequest => "permission_request",
        // Claude sends Notification for permission prompts *and* idle reminders;
        // only the former means "blocked".
        Event::Notification => {
            let m = s("message").unwrap_or("").to_ascii_lowercase();
            if !m.contains("permission") && !m.contains("approv") {
                return None;
            }
            "permission_request"
        }
    };
    let mut p = serde_json::json!({ "event": name });
    // What the agent may do without asking, and whether this is a subagent's call: both decide what mail it takes.
    if let Some(v) = s("permission_mode") {
        p["permission_mode"] = v.into();
    }
    if s("agent_id").is_some() {
        p["subagent"] = true.into();
    }
    if let Some(v) = s("session_id") {
        p["session_id"] = v.into();
    }
    if let Some(v) = s("transcript_path") {
        p["session_file"] = v.into();
    }
    if let Some(v) = s("prompt") {
        p["prompt"] = v.into();
    }
    if let Some(v) = s("tool_name") {
        p["tool_name"] = v.into();
    }
    // Where the agent works (#1439): the session's folder, and the file or folder this call acts on. The path is
    // read out of the raw input here, so the input itself never leaves the hook.
    if let Some(v) = s("cwd") {
        p["cwd"] = v.into();
    }
    // Both: `PreToolUse` only reaches Atlas for `Bash` (its matcher), so edits are heard when they are done.
    if matches!(event, Event::PreToolUse | Event::PostToolUse)
        && let Some((path, shell)) =
            atlas_host::agents::place::target(s("tool_name")?, input.get("tool_input")?, s("cwd"))
    {
        let key = if shell { "shell_path" } else { "work_path" };
        p[key] = path.to_string_lossy().into_owned().into();
    }
    // Forward the call's own id so hostd's journal can pair pre-tool and post-tool hooks (#936 item 10).
    // Raw tool_input is NOT forwarded — it may be large (a whole file) and clients never read it
    // from the hook payload; hostd computes the hash and scrubbed summary from the input it receives.
    if matches!(event, Event::PreToolUse | Event::PostToolUse)
        && let Some(v) = s("tool_use_id")
    {
        p["tool_use_id"] = v.into();
    }
    if let Some(v) = s("last_assistant_message")
        .or(s("error_details"))
        .or(s("error"))
    {
        p["text"] = v.into();
    }
    Some(p)
}

/// POST the event to Atlas's hook server (in `atlas hostd`) when the agent runs in one
/// of its terminals (`ATLAS_HOOK_ENDPOINT` set). Loopback only, 1 s timeout, never
/// fails the hook. `Some`: hostd answered with mail for this agent (`atlas agent`).
pub(super) fn report_status(harness: Harness, event: Event, stdin: &str) -> Option<String> {
    let input = serde_json::from_str::<Value>(stdin).ok()?;
    let payload = status_payload(event, &input)?;
    let body = post(harness, "", payload, std::time::Duration::from_secs(1))?;
    // Nothing to carry is an empty answer: not parsed.
    if body.is_empty() {
        return None;
    }
    serde_json::from_str::<Value>(&body).ok()?["mail"]
        .as_str()
        .map(str::to_string)
}

/// Tell hostd how this conversation continues after a reboot (`atlas term resume-with`, #1569): once it has a
/// prompt in it, from a hook that runs inside the terminal. Failures are not the agent's problem.
pub(super) async fn register_resume(harness: Harness, event: Event, stdin: &str) {
    if event != Event::UserPromptSubmit || std::env::var_os("ATLAS_PTY_ID").is_none() {
        return;
    }
    let Some(argv) = serde_json::from_str::<Value>(stdin)
        .ok()
        .and_then(|v| resume_argv(harness.agent_id(), v.get("session_id")?.as_str()?))
    else {
        return;
    };
    let register = crate::commands::term_return::resume_with(&argv);
    let _ = tokio::time::timeout(std::time::Duration::from_secs(1), register).await;
}

/// The command of the registry that continues `session` of `agent`.
fn resume_argv(agent: &str, session: &str) -> Option<Vec<String>> {
    let a = atlas_core::agents::get(agent)?;
    (!a.resume.is_empty() && !session.is_empty()).then(|| {
        std::iter::once(a.bin.clone())
            .chain(a.resume.iter().map(|t| t.replace("{session}", session)))
            .collect()
    })
}

/// Ask hostd for a remote decision on a permission request: `Some(true)` allow,
/// `Some(false)` deny, `None` no answer (no phone connected, timeout, no Atlas).
pub(super) fn ask_decision(harness: Harness, stdin: &str) -> Option<bool> {
    let input = serde_json::from_str::<Value>(stdin).ok()?;
    let payload = serde_json::json!({
        "tool_name": input.get("tool_name"),
        "tool_input": input.get("tool_input"),
        "cwd": input.get("cwd"),
    });
    let body = post(harness, "/decision", payload, {
        let wait_secs = std::env::var("ATLAS_HOOK_DECISION_SECS")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(hook_server::DECISION_WAIT.as_secs());
        std::time::Duration::from_secs(wait_secs + 2)
    })?;
    hook_server::parse_decision(&body)
}

/// POST `{pane_key,…, payload}` to `/hook/<agent><suffix>`; the response body, if any.
fn post(
    harness: Harness,
    suffix: &str,
    payload: Value,
    timeout: std::time::Duration,
) -> Option<String> {
    let endpoint = std::env::var("ATLAS_HOOK_ENDPOINT").ok()?;
    let file = std::fs::read_to_string(endpoint).ok()?;
    let get = |k: &str| {
        file.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(str::trim)
            .map(str::to_string)
    };
    let (port, token) = (get("ATLAS_HOOK_PORT")?, get("ATLAS_HOOK_TOKEN")?);
    // hostd's address for this agent: its gateway when it runs in its own network namespace, else loopback.
    let host = get("ATLAS_HOOK_HOST")
        .or_else(|| std::env::var("ATLAS_HOOK_HOST").ok())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let env = |k: &str| std::env::var(k).ok();
    let body = serde_json::json!({
        "pane_key": env("ATLAS_PANE_KEY"),
        "launch_token": env("ATLAS_LAUNCH_TOKEN"),
        "tab_id": env("ATLAS_TAB_ID"),
        "worktree_id": env("ATLAS_WORKTREE_ID"),
        "agent": harness.agent_id(),
        "payload": payload,
    })
    .to_string();
    let req = format!(
        "POST /hook/{}{suffix} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nX-Atlas-Hook-Token: {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        harness.agent_id(),
        body.len()
    );
    let addr = format!("{host}:{port}").parse().ok()?;
    let mut s =
        std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(1)).ok()?;
    use std::io::Write;
    let _ = s.set_read_timeout(Some(timeout));
    s.write_all(req.as_bytes()).ok()?;
    let mut resp = String::new();
    let _ = s.take(1 << 20).read_to_string(&mut resp);
    resp.split_once("\r\n\r\n").map(|(_, b)| b.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::hook::respond;
    use serde_json::json;

    // The crew server journals a terminal agent's tool calls by the call id the hook reports.
    // Raw tool_input is NOT forwarded to avoid large payloads and needless broadcast to clients.
    #[test]
    fn a_tool_call_status_carries_its_id_but_not_raw_input() {
        let call = json!({"tool_name": "Bash", "tool_use_id": "toolu_01",
                          "tool_input": {"command": "gh pr create --fill"}});
        for event in [Event::PreToolUse, Event::PostToolUse] {
            let p = status_payload(event, &call).unwrap();
            assert_eq!(p["tool_use_id"], "toolu_01");
            assert!(
                p.get("tool_input").is_none(),
                "raw input must not reach clients"
            );
        }
        // Non-tool events do not carry the id.
        assert!(
            status_payload(Event::Stop, &call)
                .unwrap()
                .get("tool_use_id")
                .is_none()
        );
    }

    // #1439: Claude and Codex report where they work without the call's input.
    #[test]
    fn a_tool_call_status_says_where_it_acts() {
        let edit = json!({"tool_name": "Edit", "cwd": "/w/shop", "tool_input": {"file_path": "/w/shop-fix/a.rs"}});
        let p = status_payload(Event::PreToolUse, &edit).unwrap();
        assert_eq!(p["cwd"], "/w/shop");
        assert_eq!(p["work_path"], "/w/shop-fix/a.rs");
        let sh = json!({"tool_name": "Bash", "cwd": "/w/shop", "tool_input": {"command": "cd /w/shop-fix && ls"}});
        assert_eq!(
            status_payload(Event::PreToolUse, &sh).unwrap()["shell_path"],
            "/w/shop-fix"
        );
        // Claude's and Codex's `PreToolUse` hook is registered for `Bash` only: an edit is heard after it ran.
        assert_eq!(
            status_payload(Event::PostToolUse, &edit).unwrap()["work_path"],
            "/w/shop-fix/a.rs"
        );
        // A call that names no file still reports the session's folder.
        let read =
            json!({"tool_name": "Read", "cwd": "/w/shop", "tool_input": {"file_path": "/w/x"}});
        let p = status_payload(Event::PreToolUse, &read).unwrap();
        assert!(p.get("work_path").is_none() && p["cwd"] == "/w/shop");
    }

    #[test]
    fn status_payloads_map_events_and_skip_idle_notifications() {
        let p = status_payload(
            Event::UserPromptSubmit,
            &json!({"session_id": "s", "transcript_path": "/t.jsonl", "prompt": "hi"}),
        )
        .unwrap();
        assert_eq!(p["event"], "user_prompt_submit");
        assert_eq!(
            (p["session_file"].as_str(), p["prompt"].as_str()),
            (Some("/t.jsonl"), Some("hi"))
        );
        assert_eq!(
            status_payload(Event::Stop, &json!({})).unwrap()["event"],
            "stop"
        );
        let ask = json!({"message": "Claude needs your permission to use Bash"});
        assert_eq!(
            status_payload(Event::Notification, &ask).unwrap()["event"],
            "permission_request"
        );
        let idle = json!({"message": "Claude is waiting for your input"});
        assert!(status_payload(Event::Notification, &idle).is_none());
        // A failed turn still ends the turn, with the error as the last message.
        let fail = status_payload(
            Event::StopFailure,
            &json!({"error": "authentication_failed"}),
        )
        .unwrap();
        assert_eq!(
            (fail["event"].as_str(), fail["text"].as_str()),
            (Some("stop"), Some("authentication_failed"))
        );
        // Status-only events never answer the harness.
        assert!(respond(Harness::ClaudeCode, Event::Stop, r#"{"cwd":"/"}"#).is_none());
    }
}
