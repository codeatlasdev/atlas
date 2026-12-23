//! A tool refused again and again (#1233). hostd counts, per task, the same refusal (a policy rule against a tool, or an
//! external server that says it is not signed in, has no grant or lacks a secret). At the limit
//! (`CrewSettings::refusal_limit`, 3; 0 turns it off) the refusal tells the agent to stop, the task gets one line in
//! `needs` and the owner is told once. Nothing is granted here: the line only says which existing setting unblocks it.
//!
//! The counts live in memory and end with the task; `Task::needs` is what persists.

use std::collections::HashMap;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::crew::ended::{Cause, Ended};
use crate::server::Hub;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NeedKind {
    /// A policy rule refuses it (`what` is the rule id).
    Rule,
    /// An MCP server or tool nobody granted to the crewmate (`what` is the server).
    Grant,
    SignIn,
    Secret,
    #[serde(other)]
    Unknown,
}

/// What a task needs from the owner to use a tool again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Need {
    pub kind: NeedKind,
    pub what: String,
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub times: u32,
    pub at: u64,
}

#[derive(Default)]
struct OfTask {
    counts: HashMap<(NeedKind, String), u32>,
    /// The last refusal, for the cause of a task that then fails (`crew::ended`).
    last: Option<Ended>,
}

#[derive(Default)]
pub(crate) struct Refusals(Mutex<HashMap<String, OfTask>>);

impl Refusals {
    pub(crate) fn last(&self, task: &str) -> Option<Ended> {
        self.0.lock().get(task).and_then(|t| t.last.clone())
    }

    /// A person denied a held call of `task`, or nobody answered it.
    pub(crate) fn answered_no(&self, task: &str, class: Cause, tool: &str) {
        self.0.lock().entry(task.to_string()).or_default().last =
            Some(Ended::new(class, Some(tool.to_string())));
    }

    /// What to tell the agent when the refusal `(kind, what)` of `task` is past the limit.
    pub(crate) fn blocked(
        &self,
        task: &str,
        kind: NeedKind,
        what: &str,
        limit: u32,
    ) -> Option<String> {
        let n = *self
            .0
            .lock()
            .get(task)?
            .counts
            .get(&(kind, what.to_string()))?;
        (limit > 0 && n >= limit).then(|| stop(n, kind, what))
    }

    /// The task ended.
    pub(crate) fn forget(&self, task: &str) {
        self.0.lock().remove(task);
    }
}

fn stop(times: u32, kind: NeedKind, what: &str) -> String {
    let needs = match kind {
        NeedKind::Rule => format!("a change to the policy rule {what}, or go on without that call"),
        NeedKind::Grant => format!("a grant for the MCP server {what}, or go on without it"),
        NeedKind::SignIn => format!("a sign-in to {what}, or go on without it"),
        NeedKind::Secret => format!("the secret {what} asks for, or go on without it"),
        NeedKind::Unknown => format!("help with {what}"),
    };
    format!("Refused {times} times. Stop retrying and tell the owner what you need: {needs}.")
}

/// Count one refusal of `tool` in `task` of `crewmate_id`. At the limit the task gets its `needs` line and the owner is
/// told, once; from then on the returned sentence goes with the refusal.
pub(crate) fn note(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    kind: NeedKind,
    what: &str,
    label: Option<&str>,
    tool: &str,
) -> Option<String> {
    let limit = hub.crew.store.load_crew_settings().refusal_limit;
    let times = {
        let mut map = hub.crew.refusals.0.lock();
        let of = map.entry(task_id.to_string()).or_default();
        if kind == NeedKind::Rule {
            let mut ended = Ended::new(
                Cause::PolicyRefused,
                Some(label.unwrap_or(what).to_string()),
            );
            ended.rule = Some(what.to_string());
            of.last = Some(ended);
        }
        let n = of.counts.entry((kind, what.to_string())).or_insert(0);
        *n += 1;
        *n
    };
    if limit == 0 || times < limit {
        return None;
    }
    if times == limit {
        let need = Need {
            kind,
            what: what.to_string(),
            tool: tool.to_string(),
            label: label.map(str::to_string),
            times,
            at: crate::crew::notify::now(),
        };
        let stored = hub.crew.store.update_task(crewmate_id, task_id, |t| {
            t.needs.retain(|n| !(n.kind == kind && n.what == what));
            t.needs.push(need.clone());
            Ok(())
        });
        if let Ok(Some((task, ()))) = stored {
            hub.broadcast_task(crewmate_id, &task);
            if let Some(hub) = hub.crew.hub_arc() {
                hub.crew.attention.poke(hub.clone());
            }
            let name = hub
                .crew
                .store
                .load_crewmate(crewmate_id)
                .map_or_else(|_| crewmate_id.to_string(), |c| c.name);
            crate::crew::notify::notify(
                hub,
                crate::crew::notify::Report::needs(crewmate_id, &name, task_id, need),
            );
        }
    }
    Some(stop(times, kind, what))
}

/// What an external server's error says it wants, when it says so.
pub(crate) fn server_wants(output: &str) -> Option<NeedKind> {
    let text: String = output.chars().take(2000).collect::<String>().to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if says(&[
        "not signed in",
        "not logged in",
        "unauthorized",
        "authentication required",
        "sign in required",
    ]) {
        Some(NeedKind::SignIn)
    } else if says(&["no grant", "not granted", "forbidden", "insufficient scope"]) {
        Some(NeedKind::Grant)
    } else if says(&[
        "missing api key",
        "missing secret",
        "api key is required",
        "missing token",
    ]) {
        Some(NeedKind::Secret)
    } else {
        None
    }
}

/// `tool` of an external server answered with an error.
pub(crate) fn failed_call(hub: &Hub, crewmate_id: &str, task_id: &str, tool: &str, output: &str) {
    let Some(server) = server_of(tool) else {
        return;
    };
    if let Some(kind) = server_wants(output) {
        note(hub, crewmate_id, task_id, kind, server, None, tool);
    }
}

/// The server of an `mcp__<server>__<tool>` call; hostd's own tools are not external.
pub(crate) fn server_of(tool: &str) -> Option<&str> {
    let (server, _) = tool.strip_prefix("mcp__")?.split_once("__")?;
    (server != "atlas").then_some(server)
}

/// `crew_task_unblock`: the owner answered the needs card. Without `skip` they fixed it (signed in, granted, changed the
/// rule): the counts start over. With `skip` the task goes on without: the card goes, the refusals keep being answered
/// with the stop sentence.
pub(crate) fn unblock(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    skip: bool,
) -> Result<(), String> {
    let (task, ()) = hub
        .crew
        .store
        .update_task(crewmate_id, task_id, |t| {
            t.needs.clear();
            Ok(())
        })?
        .ok_or_else(|| format!("task {task_id} not found"))?;
    if !skip && let Some(of) = hub.crew.refusals.0.lock().get_mut(task_id) {
        of.counts.clear();
    }
    hub.broadcast_task(crewmate_id, &task);
    if let Some(hub) = hub.crew.hub_arc() {
        hub.crew.attention.poke(hub.clone());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_error_says_what_it_wants() {
        assert_eq!(
            server_wants("Error: Not signed in."),
            Some(NeedKind::SignIn)
        );
        assert_eq!(
            server_wants("403 Forbidden: no grant"),
            Some(NeedKind::Grant)
        );
        assert_eq!(server_wants("missing API key"), Some(NeedKind::Secret));
        assert_eq!(server_wants("issue 42 does not exist"), None);
        assert_eq!(server_of("mcp__linear__list"), Some("linear"));
        assert_eq!(server_of("mcp__atlas__approve"), None);
        assert_eq!(server_of("Bash"), None);
    }
}
