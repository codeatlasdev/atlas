//! A tool refused again and again (#1233). hostd counts, per task, the same refusal (a policy rule against one tool, or an
//! external server that says it is not signed in, has no grant or lacks a secret). At the limit
//! (`CrewSettings::refusal_limit`, 3; 0 turns it off) the refusal tells the agent to stop, the task gets one line in
//! `needs` and the owner is told once. Nothing is granted here: the line only says which existing setting unblocks it.
//!
//! What an external server answers is read from the engine's output, a channel apart from the one that asks for the next
//! call: a call already on its way when the last refusal is counted still reaches the server, the ones after it do not.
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
    /// By [`counted`]: a rule's refusals of each tool apart.
    counts: HashMap<(NeedKind, String, String), u32>,
    /// The external servers that refused this task themselves, and how: hostd stops calling them at the limit. A
    /// capability hostd denies is not here: a grant lets the next call through with nothing else to do.
    servers: HashMap<String, NeedKind>,
    /// The last refusal, for the cause of a task that then fails (`crew::ended`).
    last: Option<Ended>,
}

/// What one count is of. Two tools a rule refuses are two counts; an external server is one, whatever tool was asked.
fn counted(kind: NeedKind, what: &str, tool: &str) -> (NeedKind, String, String) {
    let tool = if kind == NeedKind::Rule { tool } else { "" };
    (kind, what.to_string(), tool.to_string())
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

    /// What to tell the agent when the refusal `(kind, what)` of `tool` in `task` is past the limit.
    pub(crate) fn blocked(
        &self,
        task: &str,
        kind: NeedKind,
        what: &str,
        tool: &str,
        limit: u32,
    ) -> Option<String> {
        let n = *self
            .0
            .lock()
            .get(task)?
            .counts
            .get(&counted(kind, what, tool))?;
        (limit > 0 && n >= limit).then(|| stop(n, kind, what))
    }

    /// What to tell the agent instead of calling `server` again, once it refused the task as often as the limit.
    pub(crate) fn server_blocked(&self, task: &str, server: &str, limit: u32) -> Option<String> {
        let kind = *self.0.lock().get(task)?.servers.get(server)?;
        self.blocked(task, kind, server, "", limit)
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
        let n = of.counts.entry(counted(kind, what, tool)).or_insert(0);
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

/// What a third party's refusal asks for, from the OAuth error code it sends (RFC 6750 §3.1): `invalid_token` is a
/// sign-in, `insufficient_scope` a grant. An MCP server answers over HTTP and the engine hands hostd the body or the
/// `WWW-Authenticate` header as text, so the code is looked for where a server writes it, quoted. Any other error says
/// nothing hostd can act on: it is not guessed from its words.
pub(crate) fn third_party_refusal(output: &str) -> Option<NeedKind> {
    let carries = |code: &str| output.contains(&format!("\"{code}\""));
    if carries("invalid_token") {
        Some(NeedKind::SignIn)
    } else if carries("insufficient_scope") {
        Some(NeedKind::Grant)
    } else {
        None
    }
}

/// `tool` of an external server answered with an error.
pub(crate) fn failed_call(hub: &Hub, crewmate_id: &str, task_id: &str, tool: &str, output: &str) {
    let Some(server) = crate::crew::capability::external_server(hub, crewmate_id, tool) else {
        return;
    };
    let server = server.as_str();
    if let Some(kind) = third_party_refusal(output) {
        hub.crew
            .refusals
            .0
            .lock()
            .entry(task_id.to_string())
            .or_default()
            .servers
            .insert(server.to_string(), kind);
        note(hub, crewmate_id, task_id, kind, server, None, tool);
    }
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

    // What real servers answer a request with a bad token (2026-12-23): the body of https://mcp.linear.app/mcp, and
    // the `WWW-Authenticate` of https://api.githubcopilot.com/mcp/ and https://mcp.notion.com/mcp.
    const LINEAR: &str = r#"{"error":"invalid_token","error_description":"Invalid access token"}"#;
    const GITHUB: &str = r#"Bearer error="invalid_token", error_description="Invalid token", resource_metadata="https://api.githubcopilot.com/.well-known/oauth-protected-resource/mcp/""#;
    const NOTION: &str = r#"Bearer realm="OAuth", resource_metadata="https://mcp.notion.com/.well-known/oauth-protected-resource/mcp", error="invalid_token", scope="default""#;

    #[test]
    fn a_refusal_is_read_from_the_code_the_server_sends_never_from_its_words() {
        for real in [LINEAR, GITHUB, NOTION] {
            assert_eq!(third_party_refusal(real), Some(NeedKind::SignIn), "{real}");
        }
        // RFC 6750 §3.1's other code a person can fix.
        assert_eq!(
            third_party_refusal(r#"{"error":"insufficient_scope"}"#),
            Some(NeedKind::Grant)
        );
        for words in [
            "Error: not signed in. Run the OAuth flow.",
            "403 Forbidden",
            "missing API key",
            "the invalid_token test in issue 42 fails",
        ] {
            assert_eq!(third_party_refusal(words), None, "{words}");
        }
    }
}
