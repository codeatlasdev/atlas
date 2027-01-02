//! `atlas hook <harness> <event>` — the agent-side hook behind `atlas setup claude-code|codex`.
//!
//! The harness runs this as a command hook: the event JSON arrives on stdin, the
//! harness-specific JSON response goes to stdout. Except for `pre-push` it never fails (any problem =
//! no output, exit 0, i.e. "no opinion"), never touches the network and only reads local
//! files, mirroring the OMP hook (`setup/atlas_hook.ts`):
//!
//! 1. `session-start`: inside an Atlas project (an `atlas.yaml` in the session's cwd or
//!    a parent) inject `atlas dev --status` as context, and tell the agent never to run
//!    `atlas dev` itself.
//! 2. `pre-tool-use` (`Bash`): deny commands that would start the interactive `atlas dev` TUI, and ask the agent
//!    guard (`atlas_work::guard`), inside a repository or not.
//! 3. `guard`: the agent guard alone, for the tools that write files and for omp. An older `atlas` does not know
//!    the event and fails before reading stdin, so a repository can write `atlas hook … guard || <its own guard>`.
//! 4. `pre-push`: the git hook. It fails closed.
//!
//! Wire formats (both verified against the primary docs and identical for these events):
//! * Claude Code: SessionStart `hookSpecificOutput.additionalContext`
//!   (<https://code.claude.com/docs/en/hooks#sessionstart-decision-control>), PreToolUse
//!   `hookSpecificOutput.permissionDecision = "deny"` + `permissionDecisionReason`
//!   (<https://code.claude.com/docs/en/hooks#pretooluse-decision-control>).
//! * Codex: same shapes (<https://developers.openai.com/codex/hooks#sessionstart>,
//!   <https://developers.openai.com/codex/hooks#pretooluse>).
//!
//! * `guard`  — session context, the `atlas dev` denial rules and the call into the agent guard
//! * `status` — event reporting to Atlas Desktop
//! * `stop`   — the stop gate and the failed-service notice

mod guard;
mod status;
mod stop;

use std::io::Read;
use std::path::PathBuf;

use anyhow::Result;
use clap::{Args, ValueEnum};
use serde_json::{Value, json};

use super::AtlasCommand;
use guard::{guard_denial, pre_push, pre_tool_use_denial, session_context};
use status::report_status;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Harness {
    #[value(name = "claude-code")]
    ClaudeCode,
    Codex,
    /// The hook `atlas setup omp` installs, `guard` only.
    Omp,
    /// The git `pre-push` hook.
    Git,
}

impl Harness {
    /// The name used on the command line and inside registered hook commands.
    pub fn name(self) -> &'static str {
        match self {
            Harness::ClaudeCode => "claude-code",
            Harness::Codex => "codex",
            Harness::Omp => "omp",
            Harness::Git => "git",
        }
    }

    /// Agent id in Atlas Desktop's registry.
    pub fn agent_id(self) -> &'static str {
        match self {
            Harness::ClaudeCode => "claude",
            Harness::Codex => "codex",
            Harness::Omp => "omp",
            Harness::Git => "git",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Event {
    #[value(name = "session-start")]
    SessionStart,
    #[value(name = "pre-tool-use")]
    PreToolUse,
    #[value(name = "user-prompt-submit")]
    UserPromptSubmit,
    #[value(name = "post-tool-use")]
    PostToolUse,
    Stop,
    /// Claude Code: permission prompts and idle notices.
    Notification,
    /// Codex: an approval is pending.
    #[value(name = "permission-request")]
    PermissionRequest,
    /// Claude Code: the turn ended with an API error (auth, rate limit…).
    #[value(name = "stop-failure")]
    StopFailure,
    /// Claude Code: the session closed.
    #[value(name = "session-end")]
    SessionEnd,
    /// The agent guard alone.
    Guard,
    /// Claude Code: its own `SendMessage`, which does not reach the agents of Atlas.
    #[value(name = "peer-message")]
    PeerMessage,
    /// git `pre-push`: the refs on stdin.
    #[value(name = "pre-push")]
    PrePush,
}

impl Event {
    pub fn name(self) -> &'static str {
        match self {
            Event::SessionStart => "session-start",
            Event::PreToolUse => "pre-tool-use",
            Event::UserPromptSubmit => "user-prompt-submit",
            Event::PostToolUse => "post-tool-use",
            Event::Stop => "stop",
            Event::Notification => "notification",
            Event::PermissionRequest => "permission-request",
            Event::StopFailure => "stop-failure",
            Event::SessionEnd => "session-end",
            Event::Guard => "guard",
            Event::PeerMessage => "peer-message",
            Event::PrePush => "pre-push",
        }
    }

    /// `hookEventName` inside `hookSpecificOutput` (identical for both harnesses).
    fn json_name(self) -> &'static str {
        match self {
            Event::SessionStart => "SessionStart",
            Event::PreToolUse | Event::Guard | Event::PeerMessage => "PreToolUse",
            Event::PrePush => "PrePush",
            Event::UserPromptSubmit => "UserPromptSubmit",
            Event::PostToolUse => "PostToolUse",
            Event::Stop => "Stop",
            Event::Notification => "Notification",
            Event::PermissionRequest => "PermissionRequest",
            Event::StopFailure => "StopFailure",
            Event::SessionEnd => "SessionEnd",
        }
    }
}

#[derive(Debug, Args)]
pub struct HookArgs {
    /// Agent that invoked the hook
    #[arg(value_enum)]
    pub harness: Harness,
    /// Hook event to handle (event JSON on stdin)
    #[arg(value_enum)]
    pub event: Event,
    /// What git passes to `pre-push` (the remote's name and URL)
    #[arg(hide = true)]
    pub rest: Vec<String>,
}

impl AtlasCommand for HookArgs {
    async fn run(self) -> Result<()> {
        let mut raw = String::new();
        // Unreadable stdin = no input = no opinion.
        let _ = std::io::stdin().take(1 << 20).read_to_string(&mut raw);
        if self.event == Event::PrePush {
            if let Err(refusal) = pre_push(&raw) {
                eprintln!("{refusal}");
                std::process::exit(1);
            }
            return Ok(());
        }
        if self.event == Event::PeerMessage {
            // Only an agent of Atlas can write through it: anywhere else its own tool is all there is.
            if !super::agent_intro::inside_atlas() {
                return Ok(());
            }
            let agents = super::agent_intro::listed().await;
            if let Some(reason) = native_message_refusal(&raw, &agents) {
                println!("{}", wire(self.harness, Event::Guard, &reason));
            }
            return Ok(());
        }
        // omp's own extension reports to Atlas Desktop (`atlas_status.ts`).
        let mut mail = None;
        if self.event != Event::Guard && self.harness != Harness::Omp {
            mail = report_status(self.harness, self.event, &raw);
            status::register_resume(self.harness, self.event, &raw).await;
        }
        if self.event == Event::PermissionRequest {
            if let Some(allow) = status::ask_decision(self.harness, &raw) {
                println!("{}", permission_decision(allow));
            }
            return Ok(());
        }
        let mut out = respond(self.harness, self.event, &raw);
        if self.event == Event::SessionStart
            && let Some(intro) = super::agent_intro::intro().await
        {
            out = Some(with_mail(self.event, out, &intro));
        }
        if let Some(out) = match mail {
            Some(mail) => Some(with_mail(self.event, out, &mail)),
            None => out,
        } {
            println!("{out}");
        }
        Ok(())
    }
}

/// Why a `SendMessage` of the engine is refused: it names an agent of Atlas, which only Atlas reaches. Any other
/// target (its own subagents and teammates, sessions Atlas does not know) is the engine's business.
fn native_message_refusal(stdin: &str, agents: &[Value]) -> Option<String> {
    let input: Value = serde_json::from_str(stdin).ok()?;
    let to = input["tool_input"]["to"].as_str()?.trim_start_matches('@');
    agents
        .iter()
        .any(|a| a["you"] != true && a["name"] == to)
        .then(|| {
            format!(
                "\"{to}\" is an agent of Atlas: send it with the tool atlas_agent_send (or atlas_agent_ask to wait for the answer), with to=\"{to}\"."
            )
        })
}

/// The hook's answer with the mail hostd gave in it: added context after a tool and at the start of a session; at
/// the end of a turn the turn goes on with it. What the hook already had to say is kept.
fn with_mail(event: Event, answer: Option<String>, mail: &str) -> String {
    let mut out = answer
        .and_then(|a| serde_json::from_str::<Value>(&a).ok())
        .unwrap_or_else(|| json!({}));
    let joined = |had: &Value| match had.as_str() {
        Some(had) => format!("{had}\n\n{mail}"),
        None => mail.to_string(),
    };
    if event == Event::Stop {
        out["reason"] = joined(&out["reason"]).into();
        out["decision"] = "block".into();
    } else {
        let had = joined(&out["hookSpecificOutput"]["additionalContext"]);
        out["hookSpecificOutput"] =
            json!({"hookEventName": event.json_name(), "additionalContext": had});
    }
    out.to_string()
}

/// `PermissionRequest` answer; Claude Code and Codex share this shape
/// (<https://code.claude.com/docs/en/hooks#permissionrequest-decision-control>,
/// codex `permission-request.command.output.schema.json`).
pub fn permission_decision(allow: bool) -> String {
    let decision = if allow {
        json!({"behavior": "allow"})
    } else {
        json!({"behavior": "deny", "message": "Denied from Atlas Mobile"})
    };
    json!({
        "hookSpecificOutput": {
            "hookEventName": Event::PermissionRequest.json_name(),
            "decision": decision,
        }
    })
    .to_string()
}

/// The response for one hook invocation, or `None` for "no output". Pure over the
/// filesystem and git state it reads (`atlas.yaml`, `package.json`, the status file, checkouts).
pub fn respond(harness: Harness, event: Event, stdin: &str) -> Option<String> {
    // A hook payload is an object; anything else (`[1,2]`, `3`) is noise, not a cwd-less
    // request. Without this the fallback to the current dir answered for whatever atlas.yaml
    // sat there (it failed `malformed_stdin_means_no_output` in a checkout with one).
    let input = serde_json::from_str::<Value>(stdin)
        .ok()
        .filter(Value::is_object)?;
    let cwd = input
        .get("cwd")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())?;
    match event {
        Event::Stop => return stop::answer(harness, &input, &cwd),
        Event::PostToolUse => return stop::service_notice(harness, &input, &cwd),
        Event::SessionStart => stop::begin(&input, &cwd),
        _ => {}
    }
    let answer = match event {
        Event::SessionStart => Ok(Some(session_context(&cwd)?)),
        Event::PreToolUse => pre_tool_use_denial(&input, &cwd),
        Event::Guard => guard_denial(harness, &input, &cwd),
        // Status-only events: no opinion for the harness.
        _ => return None,
    };
    match answer {
        Ok(body) => Some(wire(harness, event, &body?)),
        Err(broken) => Some(json!({ "systemMessage": broken }).to_string()),
    }
}

/// Harness-specific JSON for a context message (session-start) or a denial (pre-tool-use).
fn wire(harness: Harness, event: Event, text: &str) -> String {
    // Claude Code and Codex accept the same `hookSpecificOutput` shape for these two
    // events, so there is one encoding; the match keeps each harness an explicit decision
    // if their schemas ever diverge.
    let out = match (harness, event) {
        (Harness::Omp, _) => json!({ "block": true, "reason": text }),
        (Harness::ClaudeCode | Harness::Codex, Event::SessionStart) => json!({
            "hookSpecificOutput": {
                "hookEventName": event.json_name(),
                "additionalContext": text,
            }
        }),
        (Harness::ClaudeCode | Harness::Codex, Event::PreToolUse | Event::Guard) => json!({
            "hookSpecificOutput": {
                "hookEventName": event.json_name(),
                "permissionDecision": "deny",
                "permissionDecisionReason": text,
            }
        }),
        // Unreachable: `respond` returns before `wire` for status-only events.
        (_, _) => return String::new(),
    };
    out.to_string()
}

#[cfg(test)]
mod decision_tests {
    use super::*;

    #[test]
    fn a_native_message_to_an_atlas_agent_names_the_atlas_tool_and_others_pass() {
        let agents = [
            json!({"name": "shop/omp", "you": false}),
            json!({"name": "shop/claude", "you": true}),
        ];
        let call = |to: &str| {
            json!({"tool_name": "SendMessage", "tool_input": {"to": to, "message": "hi"}})
                .to_string()
        };
        let reason = native_message_refusal(&call("@shop/omp"), &agents).unwrap();
        assert!(reason.contains("atlas_agent_send"), "{reason}");
        assert_eq!(native_message_refusal(&call("researcher"), &agents), None);
    }

    #[test]
    fn mail_joins_what_the_hook_already_said() {
        let after = with_mail(Event::PostToolUse, None, "M");
        assert_eq!(
            serde_json::from_str::<Value>(&after).unwrap(),
            json!({"hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": "M"}})
        );
        let start = json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": "S"}});
        let start = with_mail(Event::SessionStart, Some(start.to_string()), "M");
        assert!(start.contains("S\\n\\nM"), "{start}");
        let stop = json!({"decision": "block", "reason": "checks failed"});
        let stop: Value =
            serde_json::from_str(&with_mail(Event::Stop, Some(stop.to_string()), "M")).unwrap();
        assert_eq!(
            stop,
            json!({"decision": "block", "reason": "checks failed\n\nM"})
        );
    }

    /// Both harnesses parse exactly this shape (codex fails closed on unknown fields).
    #[test]
    fn permission_decision_matches_the_harness_schema() {
        let allow: Value = serde_json::from_str(&permission_decision(true)).unwrap();
        assert_eq!(
            allow,
            json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": {"behavior": "allow"}}})
        );
        let deny: Value = serde_json::from_str(&permission_decision(false)).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        let keys: Vec<_> = deny["hookSpecificOutput"]["decision"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(keys, ["behavior", "message"]);
    }

    // `atlas hook <harness>` is registered by `atlas setup <setup>` for the agents whose hooks are commands
    // (Claude Code, Codex): the harness name and agent id must be the registry's, or the hooks `setup` writes
    // report under an id Atlas Desktop does not know.
    #[test]
    fn a_hook_harness_is_named_and_identified_as_its_registry_entry() {
        for h in [Harness::ClaudeCode, Harness::Codex] {
            let def = atlas_core::agents::get(h.agent_id())
                .unwrap_or_else(|| panic!("{}: not a built-in agent", h.agent_id()));
            assert_eq!(h.name(), def.setup);
        }
    }
}
