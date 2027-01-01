//! What hostd types into an agent's terminal for a client: a prompt, or Escape.

use std::sync::Arc;

use serde_json::{Value, json};

use super::Hub;
use crate::pty::Session;

/// Type a prompt into an agent's terminal: text, then Enter as a separate write (TUI
/// agents such as omp treat a pasted `\r` inside the text as part of it). Refused while
/// the agent works, so a phone never interleaves keystrokes with a running turn, except as
/// `steer` to omp, which queues it for the turn ([`crate::agents::send_allowed`]).
pub(super) async fn agent_send(
    hub: &Hub,
    pane: &str,
    text: &str,
    steer: bool,
) -> Result<Value, String> {
    let st = hub.agents.status_of(pane).ok_or("unknown agent pane")?;
    if st.ended {
        return Err(ENDED.into());
    }
    crate::agents::send_allowed(st.state, &st.agent, steer).map_err(str::to_string)?;
    let s = agent_pty(hub, pane)?;
    still_there(hub, pane, &s)?;
    s.write(text.as_bytes()).map_err(|e| format!("{e:#}"))?;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    // It may have left while the words were typed: Enter would run them in the shell.
    still_there(hub, pane, &s)?;
    s.write(b"\r").map_err(|e| format!("{e:#}"))?;
    Ok(json!({}))
}

const ENDED: &str = "that agent has ended";

/// The agent is still the one that reads: its session goes on, and the terminal is not back at its shell (an agent
/// that was killed says nothing).
fn still_there(hub: &Hub, pane: &str, s: &Session) -> Result<(), String> {
    if hub.agents.ended(pane) || crate::close::at_shell_prompt(s) {
        return Err(ENDED.into());
    }
    Ok(())
}

/// The live terminal of an agent pane.
fn agent_pty(hub: &Hub, pane: &str) -> Result<Arc<Session>, String> {
    hub.sessions_snapshot()
        .into_iter()
        .find(|s| s.meta.scope.pane_key.as_deref() == Some(pane) && s.exited().is_none())
        .ok_or_else(|| "no terminal for pane".to_string())
}

/// Escape stops a running turn in omp, Claude Code and Codex alike. Refused unless the agent
/// works, so a stale tap never clears a prompt the user is typing on the desktop.
pub(super) fn agent_interrupt(hub: &Hub, pane: &str) -> Result<Value, String> {
    use crate::agents::State;
    match hub.agents.state_of(pane) {
        Some(State::Working | State::Blocked | State::Waiting) => {}
        None => return Err("unknown agent pane".into()),
        Some(_) => return Err("agent is not working".into()),
    }
    agent_pty(hub, pane)?
        .write(b"\x1b")
        .map_err(|e| format!("{e:#}"))?;
    Ok(json!({}))
}
