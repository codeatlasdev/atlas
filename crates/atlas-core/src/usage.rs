//! The usage signal: off until a person turns it on, then at most one small message a week. A random id made for it
//! and nothing else, the version, the system, the channel and which of three milestones happened. Never names, paths,
//! repositories, prompts, logs, code, addresses or hardware ids: [`Signal`] is the whole message, and
//! `site/functions/api/usage.ts` refuses any other field.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fs::{Mode, write_atomic};
use crate::outbound::{Outbound, Refusal};

const WEEK_S: u64 = 7 * 24 * 3600;
/// The app offers the signal once, this long after it first ran: never in the way of the first run.
const ASK_AFTER_S: u64 = 3 * 24 * 3600;
/// Shown in place of the id while the signal is off: the id does not exist yet.
pub const NO_ID: &str = "<random, made when you turn it on>";

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub enabled: bool,
    pub asked: bool,
    pub first_seen: Option<u64>,
    pub id: Option<String>,
    /// Week (since 1970) of the last message the server accepted.
    pub last_week: Option<u64>,
    stack_healthy: bool,
    agent_session: bool,
    /// An id whose data the server still has to delete.
    pub pending_delete: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub enum Milestone {
    StackHealthy,
    AgentSession,
}

/// The whole message.
#[derive(Debug, Serialize, PartialEq)]
pub struct Signal {
    pub schema: u8,
    pub id: String,
    pub version: String,
    pub os: String,
    pub arch: String,
    pub channel: String,
    pub milestones: Vec<&'static str>,
}

fn file(home: &Path) -> PathBuf {
    home.join("telemetry.json")
}

pub fn load(home: &Path) -> State {
    crate::util::load_json_or_default(&file(home)).unwrap_or_default()
}

fn save(home: &Path, s: &State) -> io::Result<()> {
    std::fs::create_dir_all(home)?;
    write_atomic(&file(home), &serde_json::to_vec_pretty(s)?, Mode::OwnerOnly)
}

/// Note that a milestone happened. Nothing is written while the signal is off.
pub fn mark(home: &Path, milestone: Milestone) {
    let mut s = load(home);
    if !s.enabled {
        return;
    }
    let flag = match milestone {
        Milestone::StackHealthy => &mut s.stack_healthy,
        Milestone::AgentSession => &mut s.agent_session,
    };
    if !*flag {
        *flag = true;
        // Best effort: a milestone is recurring, the next one notes it again.
        let _ = save(home, &s);
    }
}

/// Exactly what would be sent now.
pub fn signal(home: &Path, s: &State) -> Signal {
    let has_project = std::fs::read(home.join("desktop").join("projects.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|v| {
            v.as_array()
                .or_else(|| v["projects"].as_array())
                .is_some_and(|a| !a.is_empty())
        });
    let info = crate::buildinfo::current();
    let milestones = [
        // A healthy stack is a project too, also without the app's list.
        ("project_added", has_project || s.stack_healthy),
        ("stack_healthy", s.stack_healthy),
        ("agent_session", s.agent_session),
    ];
    Signal {
        schema: 1,
        id: s.id.clone().unwrap_or_else(|| NO_ID.to_string()),
        version: info.version.clone(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        channel: info.channel.clone(),
        milestones: milestones
            .into_iter()
            .filter_map(|(name, done)| done.then_some(name))
            .collect(),
    }
}

/// Ask the server to delete what `id` sent; what is not confirmed stays pending.
fn forget(home: &Path, out: &Outbound, s: &mut State) -> io::Result<Result<(), Refusal>> {
    let Some(id) = s.pending_delete.clone() else {
        return Ok(Ok(()));
    };
    let body = serde_json::json!({ "id": id }).to_string();
    let answer = out.send("DELETE", "usage", &body).map(|_| ());
    if answer.is_ok() {
        s.pending_delete = None;
        save(home, s)?;
    }
    Ok(answer)
}

/// Turn the signal on or off. Off forgets the id and the milestones at once, and asks the server to delete what was
/// sent: `Ok(Err(_))` when that request did not get through (it is tried again by [`send_if_due`]).
pub fn set(home: &Path, out: &Outbound, on: bool) -> io::Result<Result<(), Refusal>> {
    let mut s = load(home);
    s.asked = true;
    if on {
        s.enabled = true;
        if s.id.is_none() {
            s.id = Some(crate::report::random_hex16()?);
        }
        save(home, &s)?;
        return Ok(Ok(()));
    }
    let id = s.id.take();
    if s.last_week.take().is_some() {
        s.pending_delete = id;
    }
    s.enabled = false;
    s.stack_healthy = false;
    s.agent_session = false;
    save(home, &s)?;
    forget(home, out, &mut s)
}

/// The weekly message, when the signal is on and this week's was not sent; and any deletion still owed.
pub fn send_if_due(home: &Path, out: &Outbound, now: u64) {
    let mut s = load(home);
    if !out.available() {
        return;
    }
    let _ = forget(home, out, &mut s);
    let week = now / WEEK_S;
    if !s.enabled || s.id.is_none() || s.last_week == Some(week) {
        return;
    }
    let Ok(body) = serde_json::to_string(&signal(home, &s)) else {
        return;
    };
    if out.send("POST", "usage", &body).is_ok() {
        s.last_week = Some(week);
        let _ = save(home, &s);
    }
}

/// Whether the app should offer the signal now. True at most once ever: saying so records it as asked.
pub fn take_ask(home: &Path, out: &Outbound, now: u64) -> bool {
    let mut s = load(home);
    if !out.available() || s.enabled || s.asked {
        return false;
    }
    let due = match s.first_seen {
        Some(t) => now.saturating_sub(t) >= ASK_AFTER_S,
        None => {
            s.first_seen = Some(now);
            false
        }
    };
    s.asked = due;
    // Not recorded means not asked: a folder that cannot be written would ask at every start.
    save(home, &s).is_ok() && due
}

#[cfg(test)]
mod tests;
