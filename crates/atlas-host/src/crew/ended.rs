//! Where a task that did not finish stopped and why (#1229): a coded cause on the task (`Task::ended_because`), computed
//! once from what hostd already knows. The words are the clients' and the notice's; the error text stays in `error`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crew::engine::codes;
use crate::crew::store::{Task, TaskAction, TaskState};
use crate::server::Hub;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cause {
    EngineLimit,
    Budget,
    WallTime,
    ApprovalExpired,
    ApprovalDenied,
    PolicyRefused,
    OomOrCgroup,
    EngineError,
    Paused,
    ServerRestart,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ended {
    pub class: Cause,
    /// What the cause names: the tool that waited, the rule's label, the engine's code, the limit in minutes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The rule to open for `policy_refused`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The plan item that was active, else the last tool call that ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
    /// The place of that plan item, from 1, and the length of the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
}

impl Ended {
    pub(crate) fn new(class: Cause, detail: Option<String>) -> Self {
        Self {
            class,
            detail,
            rule: None,
            stopped_at: None,
            item: None,
            of: None,
        }
    }
}

/// The cause and position of `task` of `crewmate_id`, which has just failed. A caller that already knows the cause (an
/// approval that expired) set it: only the position is added.
pub(crate) fn of(hub: &Hub, crewmate_id: &str, task: &Task, wall_minutes: Option<u32>) -> Ended {
    let mut ended = task
        .ended_because
        .clone()
        .unwrap_or_else(|| cause(hub, task, wall_minutes));
    position(hub, crewmate_id, task, &mut ended);
    ended
}

fn cause(hub: &Hub, task: &Task, wall_minutes: Option<u32>) -> Ended {
    if let Some(minutes) = wall_minutes {
        return Ended::new(Cause::WallTime, Some(minutes.to_string()));
    }
    let code = task.error_code.as_deref();
    let error = task.error.as_deref().unwrap_or_default();
    match code {
        Some(crate::crew::budget::CODE_WALL_TIME) => return Ended::new(Cause::WallTime, None),
        Some(c @ crate::crew::budget::CODE_STOPPED) => {
            return Ended::new(Cause::Budget, Some(c.to_string()));
        }
        Some(c) if c == crate::crew::delegation::CODE_REFUSED => {
            return Ended::new(Cause::ApprovalDenied, None);
        }
        _ => {}
    }
    // A held call whose card nobody answered. Any other card that expired says so in its own error.
    if let Some(TaskAction::Approval(c)) = &task.action
        && task.state == TaskState::Failed
    {
        return Ended::new(Cause::ApprovalExpired, Some(c.tool.clone()));
    }
    match code {
        Some(c @ (codes::USAGE_LIMIT | codes::RATE_LIMITED | codes::BILLING)) => {
            return Ended::new(Cause::EngineLimit, Some(c.to_string()));
        }
        Some(c) if c == crate::crew::engine_accounts::AT_LIMIT => {
            return Ended::new(Cause::EngineLimit, Some(c.to_string()));
        }
        _ => {}
    }
    if crate::crew::spawn::cgroup::is_oom(error) {
        return Ended::new(Cause::OomOrCgroup, None);
    }
    // What hostd refused this task, when nothing about the engine explains the end better.
    if let Some(refused) = hub.crew.refusals.last(&task.id) {
        return refused;
    }
    match code {
        Some(c) if c.starts_with("crew.engine.") => {
            Ended::new(Cause::EngineError, Some(c.to_string()))
        }
        _ => Ended::new(Cause::Unknown, None),
    }
}

/// The active item of the last plan of the task, else its last finished tool call.
fn position(hub: &Hub, crewmate_id: &str, task: &Task, ended: &mut Ended) {
    let (lines, _) = hub.crew.store.read_run_events(crewmate_id, &task.id);
    let mut tool = None;
    for line in lines.iter().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let event = v.get("event").unwrap_or(&v);
        match event["type"].as_str() {
            Some("plan") => {
                let items = event["items"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default();
                let at = items
                    .iter()
                    .position(|i| i["status"] == "active")
                    .or_else(|| items.iter().position(|i| i["status"] == "pending"));
                if let Some(at) = at {
                    ended.stopped_at = items[at]["text"].as_str().map(str::to_string);
                    ended.item = u32::try_from(at + 1).ok();
                    ended.of = u32::try_from(items.len()).ok();
                    return;
                }
                break;
            }
            Some("tool_ended") if tool.is_none() => {
                tool = event["summary"].as_str().map(str::to_string);
            }
            _ => {}
        }
    }
    ended.stopped_at = tool.or_else(|| task.steps.last().map(|s| s.text.clone()));
}
