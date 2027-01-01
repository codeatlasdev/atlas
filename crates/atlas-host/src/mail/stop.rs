//! `atlas agent stop`: the person stops any agent's turn, an agent only the helpers it started and theirs.

use std::sync::Arc;

use atlas_core::progress::Failure;
use serde_json::{Value, json};

use super::directory::{self, Row};
use super::send::{receiver, unknown_sender};
use super::{Caller, refusal, refusal_with};
use crate::server::Hub;

pub(super) fn stop(hub: &Arc<Hub>, caller: &Caller, who: &str) -> Result<Value, Failure> {
    let me = match caller {
        Caller::Person => None,
        Caller::Agent(a) => Some(a),
        Caller::Unknown => return Err(unknown_sender()),
    };
    let row = hub.mail.with(hub, |store| {
        let rows = directory::rows(hub, store, None);
        receiver(hub, store, &rows, who)
    })?;
    if let Some(me) = me {
        let mine = row
            .conversation
            .as_deref()
            .is_some_and(|c| crate::chat::delegate::descends(hub, &me.key, c));
        if !mine {
            return Err(refusal_with(
                "not_your_helper",
                json!({"agent": row.name}),
                "atlas agent ls",
                "an agent stops only the helpers it started: ask your person to stop that one",
            ));
        }
    }
    let stopped = halt(hub, &row, me.is_some())?;
    Ok(json!({"name": row.name, "stopped": stopped}))
}

/// Whether there was a turn to stop.
fn halt(hub: &Arc<Hub>, row: &Row, by_agent: bool) -> Result<bool, Failure> {
    let failed = |why: String| refusal("stop_failed", "atlas agent ls", &why);
    if row.far.is_some() {
        return Err(refusal(
            "elsewhere",
            "atlas agent ls",
            "that agent is on another computer: stop it there",
        ));
    }
    if let Some(conversation) = &row.conversation {
        return Ok(crate::chat::delegate::stop_one(hub, conversation, by_agent));
    }
    if let Some(id) = &row.crewmate {
        let tasks = hub.crew.runners.running_tasks(id);
        for task in &tasks {
            crate::crew::handlers::tasks::cancel(hub, id.clone(), task.clone(), None)
                .map_err(failed)?;
        }
        return Ok(!tasks.is_empty());
    }
    let pane = row.pane.as_deref().unwrap_or_default();
    if !matches!(row.state, "working" | "waiting") {
        return Ok(false);
    }
    crate::server::agent_interrupt(hub, pane).map_err(failed)?;
    Ok(true)
}
