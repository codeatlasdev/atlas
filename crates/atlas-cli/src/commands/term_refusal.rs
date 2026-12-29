//! `atlas term kill` refuses a terminal whose end would lose work (#1573); `atlas term send` refuses an agent
//! anything but a prompt for another agent (#1558).

use std::time::Duration;

use anyhow::Result;
use atlas_core::progress::Coded;
use atlas_host::HostClient;
use atlas_i18n::t;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

/// The refusal of `term kill` when ending `pty` would lose work (`pty_running`; no answer is no permission).
fn refusal(pty: &str, running: Option<&Value>) -> Option<Value> {
    let r = running.filter(|r| r["loses"].is_boolean());
    if r.is_some_and(|r| r["loses"] == false) {
        return None;
    }
    let known = r.is_some_and(|r| r["known"] == true);
    let mut args = r.cloned().unwrap_or_else(|| json!({}));
    args["pty"] = json!(pty);
    let code = if known {
        "term.would_lose"
    } else {
        "term.unknown_loss"
    };
    let message = "not closed: ending this terminal would lose work; --force ends it anyway";
    Some(json!({"code": code, "args": args, "message": message}))
}

/// Exit with [`refusal`] when there is one.
pub(super) fn refuse_loss(pty: &str, running: Option<&Value>, json_output: bool) {
    let Some(no) = refusal(pty, running) else {
        return;
    };
    if json_output {
        println!("{no}");
    } else {
        let a = &no["args"];
        let line = if no["code"] == "term.would_lose" {
            t!(
                "cmd_hostd_term_would_lose",
                name = a["name"].as_str().unwrap_or(pty),
                helpers = a["helpers"].as_u64().unwrap_or(0),
                commands = a["command_count"].as_u64().unwrap_or(0)
            )
        } else {
            t!("cmd_hostd_term_unknown_loss", pty = pty)
        };
        eprintln!("{line}");
        for command in a["commands"].as_array().into_iter().flatten() {
            eprintln!("  {}", command.as_str().unwrap_or_default());
        }
    }
    std::process::exit(3);
}

/// `term send` with the app closed: `data` is typed into `pty`.
pub(super) async fn send_hostd(
    c: &HostClient,
    pty: &str,
    data: String,
    json_output: bool,
) -> Result<()> {
    let mut args = json!({"pty": pty, "data": B64.encode(data)});
    if let Some(caller) = agent_caller() {
        // An older hostd would ignore `from_agent` and type it.
        let info = c.call("info", json!({})).await?;
        let checks = info["caps"].as_array().is_some_and(|c| {
            c.iter()
                .any(|c| c == atlas_host::protocol::TERM_AGENT_GUARD)
        });
        if !checks {
            refuse_agent(pty, "unknown", json_output);
        }
        args["from_agent"] = json!(caller);
    }
    if let Err(e) = c.call("pty_write", args).await {
        match e.downcast_ref::<Coded>() {
            Some(no) if no.code == atlas_host::agent_input::REFUSED => {
                let reason = no.args["reason"].as_str().unwrap_or("unknown");
                refuse_agent(pty, reason, json_output);
            }
            _ => return Err(e),
        }
    }
    Ok(())
}

/// `term send` through the open app.
pub(super) fn send_desktop(pty: &str, text: &str, enter: bool, json_output: bool) -> Result<()> {
    use super::wt::call;
    let t = Duration::from_secs(15);
    let mut args = json!({"pty": pty, "text": text, "enter": enter});
    let Some(caller) = agent_caller() else {
        call("terminal_send", args, t)?;
        return Ok(());
    };
    // A command of its own: an older app answers that it does not know it, and types nothing.
    args["caller"] = json!(caller);
    let v = match call("terminal_send_from_agent", args, t) {
        Ok(v) => v,
        Err(e) if e.to_string().contains("unknown command") => {
            refuse_agent(pty, "unknown", json_output)
        }
        Err(e) => return Err(e),
    };
    if let Some(reason) = v["refused"].as_str() {
        refuse_agent(pty, reason, json_output);
    }
    Ok(())
}

/// The caller's own terminal when an agent runs this command (empty outside a terminal); `None` for a person.
fn agent_caller() -> Option<String> {
    let env = |k: &str| std::env::var(k).ok();
    atlas_core::agents::inside_agent(env).then(|| env("ATLAS_PTY_ID").unwrap_or_default())
}

/// Exit 3 with `term.agent_refused`; hostd decided `reason` (`atlas_host::agent_input`).
fn refuse_agent(pty: &str, reason: &str, json_output: bool) -> ! {
    // A chat reaches another agent; nothing stands in for a person's answer, or for talking to oneself.
    let next = matches!(reason, "no_agent" | "unknown").then_some("atlas chat send");
    if json_output {
        let message = atlas_host::agent_input::message(reason);
        println!(
            "{}",
            json!({"code": atlas_host::agent_input::REFUSED, "args": {"pty": pty, "reason": reason},
                   "message": message, "next": next})
        );
    } else {
        let line = match reason {
            "own" => t!("cmd_hostd_term_agent_own", pty = pty),
            "no_agent" => t!("cmd_hostd_term_agent_no_agent", pty = pty),
            "control_keys" => t!("cmd_hostd_term_agent_control_keys", pty = pty),
            "needs_person" => t!("cmd_hostd_term_agent_needs_person", pty = pty),
            _ => t!("cmd_hostd_term_agent_unknown", pty = pty),
        };
        eprintln!("{line}");
    }
    std::process::exit(3);
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn a_terminal_with_helpers_is_refused_with_a_code_and_one_that_loses_nothing_is_not() {
        let busy =
            json!({"loses": true, "known": true, "name": "omp", "helpers": 6, "command_count": 1});
        let no = refusal("abc", Some(&busy)).unwrap();
        assert_eq!(no["code"], "term.would_lose");
        assert_eq!(
            (no["args"]["pty"].as_str(), no["args"]["helpers"].as_u64()),
            (Some("abc"), Some(6))
        );
        assert!(refusal("abc", Some(&json!({"loses": false, "known": true}))).is_none());
        // A hostd that cannot say is not a hostd saying nothing runs.
        assert_eq!(refusal("abc", None).unwrap()["code"], "term.unknown_loss");
    }
}
