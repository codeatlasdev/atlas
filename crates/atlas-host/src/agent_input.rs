//! What an agent may type into a terminal (#1558): a prompt for another agent, never a command into the person's
//! shell or an answer only the person may give. Checked here, where the bytes are written, for every write: a prompt
//! that appears after the client looked still stops the next one.

use atlas_core::progress::Coded;
use serde_json::json;

use crate::agents::State;
use crate::close::{agent_in_front, at_shell_prompt, is_shell, processes, program_of};
use crate::pty::Session;
use crate::server::Hub;

pub const REFUSED: &str = "term.agent_refused";

/// The English of a refusal, for the log and `--json`.
pub fn message(reason: &str) -> &'static str {
    match reason {
        "control_keys" => "not typed: an agent may only type text, not control keys",
        "quiet" => "not typed: a person turned off the talk between agents",
        "more_power" => "not typed: that agent may do more than this one without asking",
        _ => "not typed: an agent may only type into another agent that is idle or working",
    }
}

pub(crate) fn refused(pty: &str, reason: &str) -> Coded {
    Coded::new(
        REFUSED,
        json!({"pty": pty, "reason": reason}),
        message(reason),
    )
}

/// Whether `data` holds nothing but text: inside one bracketed paste or bare, printable characters, newlines and
/// tabs, then at most one Enter. Anything else is a key press (Ctrl-C, Shift+Tab), and a paste end marker inside the
/// text would turn what follows it into keys.
fn is_text(data: &[u8]) -> bool {
    let body = data.strip_suffix(b"\r").unwrap_or(data);
    let body = body
        .strip_prefix(b"\x1b[200~")
        .and_then(|b| b.strip_suffix(b"\x1b[201~"))
        .unwrap_or(body);
    std::str::from_utf8(body)
        .is_ok_and(|t| t.chars().all(|c| !c.is_control() || c == '\n' || c == '\t'))
}

/// Why the agent in terminal `caller` may not write `data` into `s`. Blocking (a `ps`).
pub(crate) fn check(hub: &Hub, s: &Session, caller: &str, data: &[u8]) -> Result<(), Coded> {
    // The hostd of an instance an agent started for its own tests: every terminal of it is that agent's.
    if std::env::var_os("HOME")
        .is_some_and(|h| atlas_core::agents::agent_instance_home(std::path::Path::new(&h)))
    {
        return Ok(());
    }
    let why = if is_text(data) {
        reason(hub, s, caller)
    } else {
        Some("control_keys")
    };
    match why {
        Some(why) => Err(refused(&s.id, why)),
        None => Ok(()),
    }
}

fn reason(hub: &Hub, s: &Session, caller: &str) -> Option<&'static str> {
    if caller == s.id {
        return Some("own");
    }
    if s.exited().is_some() {
        return Some("no_agent");
    }
    let (Some((pid, front)), Some(rows)) = (s.foreground(), processes()) else {
        return Some("unknown");
    };
    if at_shell_prompt(s) {
        return Some("no_agent");
    }
    let front = front.trim_start_matches('-');
    let pid = Some(pid as u32);
    let pane = s.meta.scope.pane_key.as_deref();
    let Some((pane, st)) = pane.and_then(|p| Some((p, hub.agents.live_status(p)?))) else {
        // An agent that reported nothing may be at a prompt of its own.
        let silent = atlas_core::agents::all()
            .iter()
            .any(|a| agent_in_front(&a.bin, front, pid, Some(&rows)));
        return Some(if silent { "unknown" } else { "no_agent" });
    };
    // A shell's name never stands for the agent: one started inside the person's shell is theirs.
    let own = s
        .meta
        .argv
        .first()
        .map(|a| program_of(a))
        .filter(|a| !is_shell(a));
    if Some(front) != own && !agent_in_front(&st.agent, front, pid, Some(&rows)) {
        return Some("no_agent");
    }
    let asks = matches!(st.state, State::Blocked | State::Waiting)
        || hub
            .agents
            .pending_approvals()
            .iter()
            .any(|a| a["pane_key"] == pane);
    asks.then_some("needs_person")
}
