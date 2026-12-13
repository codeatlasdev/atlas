//! Audit entries that come from what the agents report: every tool call (`agent_step`), what a terminal omp says a
//! tool printed (`agent_tool_output`) and every approval asked (`agent_approval`). How an approval ended is `approval_decision`, recorded where it is decided
//! (`crew::approval`). One subscriber sees all crewmate panes, so a task in a terminal and
//! one on a headless engine are audited the same way, and no other code path has to remember to.

use std::sync::Weak;

use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::crew::{hub::CrewHub, pane};
use crate::server::Hub;

/// Start recording the agent hub's events. The receiver is taken before this returns (a broadcast
/// receiver only sees what is sent after it subscribes), so a task started right after is covered.
pub(crate) fn observe(hub_w: Weak<Hub>) {
    let Some(h) = hub_w.upgrade() else { return };
    let mut rx = h.agents.subscribe();
    drop(h);
    tokio::spawn(async move {
        loop {
            let ev = match rx.recv().await {
                Ok(v) => v,
                Err(RecvError::Lagged(n)) => {
                    // Say so in the log instead of leaving a silent gap in an audit.
                    // i18n-ignore: log
                    eprintln!("atlas crew: audit: {n} agent events were dropped under load");
                    if let Some(h) = hub_w.upgrade() {
                        h.crew
                            .audit
                            .record(None, "audit_gap", json!({"dropped": n}));
                    }
                    continue;
                }
                Err(RecvError::Closed) => return,
            };
            let Some(h) = hub_w.upgrade() else { return };
            record_event(&h.crew, &ev);
        }
    });
}

/// The digest of what an event says a tool printed: the one hostd computed when the output was too large to keep
/// (`tool_output_omitted`, the digest of the whole), else of the output it carries.
fn event_output_digest(ev: &Value) -> Option<String> {
    match crate::agents::omitted(ev, "tool_output_omitted") {
        Some((_, sha)) => Some(sha.to_string()),
        None => super::output_digest(&ev["tool_output"]),
    }
}

fn record_event(crew: &CrewHub, ev: &Value) {
    let Some(pane_key) = ev["pane_key"]
        .as_str()
        .filter(|p| pane::is_crewmate_pane(p))
    else {
        return;
    };
    let Some(crewmate_id) = pane::crewmate_id(pane_key) else {
        return;
    };
    let task_id = pane_key.rsplit(':').next().unwrap_or_default();
    match ev["ev"].as_str() {
        Some("agent_step") => {
            let mut f = json!({
                "task_id": task_id,
                "tool_name": ev["tool_name"],
                "tool_input": ev["tool_input"],
            });
            // An input too large for the event is not in it: the record says so, with its size and digest.
            if ev.get("tool_input_omitted").is_some() {
                f["tool_input_omitted"] = ev["tool_input_omitted"].clone();
            }
            // A hook that reports what the tool printed (claude's `post_tool_use`): its digest, never the output.
            if let Some(d) = event_output_digest(ev) {
                f["result_digest"] = d.into();
            }
            crew.audit.record(Some(crewmate_id), "tool_call", f);
        }
        // How a prompt ended is `approval_decision`, recorded by `crew::approval::decide` where the decision is made
        // (a person's answer, the mode, a grant, a rail, a timeout), not here.
        // omp, in a terminal, reports what a tool printed apart from the call: its digest is a line of its own.
        Some("agent_tool_output") => {
            if let Some(d) = event_output_digest(ev) {
                crew.audit.record(
                    Some(crewmate_id),
                    "tool_result",
                    json!({
                        "task_id": task_id,
                        "tool_name": ev["tool_name"],
                        "result_digest": d,
                        "is_error": ev["is_error"],
                    }),
                );
            }
        }
        Some("agent_approval") => {
            let mut f = json!({
                "task_id": task_id,
                "req": ev["req"],
                "tool_name": ev["tool_name"],
                "tool_input": ev["tool_input"],
                "rail": ev["rail"],
                // What the answer is bound to, when the wait ends, and the policy rule that held the call.
                "action_hash": ev["action_hash"],
                "expires_at": ev["expires_at"],
            });
            if ev.get("tool_input_omitted").is_some() {
                f["tool_input_omitted"] = ev["tool_input_omitted"].clone();
            }
            if let Some(rule) = ev["rule"]["id"].as_str() {
                f["rule"] = rule.into();
            }
            // The same call a restart interrupted, asked again: the owner is told it is not a new one.
            if ev["reasked_after_restart"] == true {
                f["reasked_after_restart"] = true.into();
                f["reasked_of"] = ev["reasked_of"].clone();
            }
            crew.audit.record(Some(crewmate_id), "approval_asked", f);
        }
        _ => {}
    }
}
