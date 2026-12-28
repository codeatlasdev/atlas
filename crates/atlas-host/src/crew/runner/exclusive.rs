//! A task on an omp that cannot be told to load only hostd's MCP server (A3's rule, for the project tools).
//!
//! hostd starts omp with `--only-mcp atlas` so that an `atlas mcp` in the user's own config (the project tools, with no
//! profile deciding what they start) is never loaded beside the scoped server (`engine::omp_mcp`). An omp older than
//! the flag (19.4.3) cannot be told, and the turn must not fail over it:
//!
//! * a task the owner started runs without the flag. The audit says so once per binary (`engine_mcp_not_exclusive`:
//!   `engine`, `version`, `minimum`, `reason`) and the crewmate is listed with `engine_mcp_not_exclusive: true`
//!   (`handlers::crewmates`) for clients to warn;
//! * a task that is not the owner's (`Task::origin()`: a schedule, a delegation, a stranger's text) is refused before
//!   the turn, as `unattended` refuses it on an engine that cannot ask. It parks on the card the guards use
//!   (`Refused`, answered by every client and by Telegram through the notification path) naming the omp version found
//!   and the fix (update omp to the minimum). **Retry** asks the binary again, **Override** runs it anyway (the
//!   owner's word, audited as `engine_mcp_overridden`); `engine_mcp_refused` is audited for each refusal.
//!
//! [`admit`] is asked once per start by `run_one`, after `unattended::admit`.

use serde_json::json;

use super::action::{
    AnswerResult, finish_unanswered, park_task, running_again, wait_for_action_answer,
};
use super::guard::{OVERRIDE, RETRY};
use super::isolation::Ctx;
use crate::crew::engine::omp_mcp::{self, MIN_VERSION, Support};
use crate::crew::engine::{TurnCancel, codes};
use crate::crew::policy::Origin;
use crate::crew::store::{Crewmate, Task, TaskAction, TaskState};
use crate::crew::triggers;
use crate::server::Hub;

/// The machine reason of the audit lines.
pub(crate) const CODE: &str = "crew.engine_mcp.not_exclusive";

fn engine_of(c: &Crewmate) -> Option<&str> {
    c.engine
        .as_ref()
        .map(|e| e.kind.as_str())
        .filter(|k| *k == "omp")
}

/// Whether `crewmate`'s omp is known not to have `--only-mcp` (asked at an earlier start; nothing is run here). What
/// clients show as a warning.
pub(crate) fn warns(hub: &Hub, crewmate: &Crewmate) -> bool {
    engine_of(crewmate).is_some()
        && omp_mcp::known(&Ctx::of(hub, &crewmate.id).exec()).is_some_and(|s| !s.exclusive)
}

fn reason(found: &Support) -> String {
    format!(
        "omp {} has no --only-mcp (added in omp {MIN_VERSION}): an `atlas mcp` in the user's own config can add the \
         project tools no profile decides",
        found.version
    )
}

/// Whether `crewmate_id` runs as its own user behind a helper that cannot start omp. A helper that does not answer
/// is left to the spawn, which says why.
async fn helper_outdated(hub: &Hub, crewmate_id: &str) -> bool {
    #[cfg(unix)]
    if let Some((setup, _)) = hub
        .crew
        .store
        .isolation()
        .zip(hub.crew.store.isolated(crewmate_id))
    {
        let client = crate::crew::spawn::client::Client::at(&setup.socket);
        return tokio::task::spawn_blocking(move || client.starts_in())
            .await
            .is_ok_and(|said| said.is_ok_and(|can| !can));
    }
    let _ = (hub, crewmate_id);
    false
}

/// May `task` start on `crewmate`? `true`: yes (with or without the flag). `false`: it was parked and the answer or a
/// cancel ended the wait; the task is over here, as in `unattended::admit`.
pub(super) async fn admit(hub: &Hub, crewmate: &Crewmate, task: &mut Task) -> bool {
    // A terminal agent has no engine of its own: its agent says what runs.
    if (crewmate.agent == "omp" || engine_of(crewmate).is_some())
        && helper_outdated(hub, &crewmate.id).await
    {
        task.error_code = Some(codes::HELPER_OUTDATED.to_string());
        let why = crate::crew::engine::launch::HELPER_OUTDATED.to_string();
        super::outcome::finish_task(hub, crewmate, task, Err(why), vec![]);
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return false;
    }
    if engine_of(crewmate).is_none() {
        return true;
    }
    loop {
        let exec = Ctx::of(hub, &crewmate.id).exec();
        let found = omp_mcp::support(&exec, &TurnCancel::new()).await;
        if found.exclusive {
            // A card of an earlier start, answered by updating omp: the task goes on.
            if on_our_card(task) {
                task.action = None;
                running_again(hub, crewmate, task);
            }
            return true;
        }
        if omp_mcp::first_report(&exec) {
            hub.crew.audit.record(
                Some(&crewmate.id),
                "engine_mcp_not_exclusive",
                json!({"engine": "omp", "version": found.version, "minimum": MIN_VERSION,
                       "reason": reason(&found), "code": CODE}),
            );
        }
        let origin = task.origin();
        if origin == Origin::Owner {
            if on_our_card(task) {
                task.action = None;
                running_again(hub, crewmate, task);
            }
            return true;
        }
        if crate::crew::full_bypass::overrides(hub, crewmate, task, "omp_mcp", &[reason(&found)]) {
            if on_our_card(task) {
                task.action = None;
                running_again(hub, crewmate, task);
            }
            return true;
        }
        hub.crew.audit.record(
            Some(&crewmate.id),
            "engine_mcp_refused",
            json!({"task_id": task.id, "engine": "omp", "origin": origin, "version": found.version, "code": CODE}),
        );
        park_task(
            hub,
            crewmate,
            task,
            TaskAction::Refused {
                reasons: vec![atlas_i18n::t!(
                    "cmd_hostd_omp_mcp_old",
                    version = found.version.as_str(),
                    minimum = MIN_VERSION,
                    origin = origin.name()
                )],
            },
        );
        let Some(hub_arc) = hub.crew.hub_arc() else {
            super::outcome::finish_task(hub, crewmate, task, Err(reason(&found)), vec![]);
            triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
            return false;
        };
        match wait_for_action_answer(&hub_arc, &crewmate.id, &task.id).await {
            AnswerResult::Answer(a) if a == RETRY => continue,
            AnswerResult::Answer(a) if a == OVERRIDE => {
                hub.crew.audit.record(
                    Some(&crewmate.id),
                    "engine_mcp_overridden",
                    json!({"task_id": task.id, "engine": "omp", "origin": origin}),
                );
                task.action = None;
                running_again(hub, crewmate, task);
                return true;
            }
            AnswerResult::Answer(_) => {
                task.action = None;
                super::outcome::finish_task(hub, crewmate, task, Err(reason(&found)), vec![]);
            }
            AnswerResult::Cancelled | AnswerResult::Timeout => {
                finish_unanswered(hub, crewmate, task)
            }
        }
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        return false;
    }
}

/// The card this module parked a task on: the guards' card, before the agent ever started.
fn on_our_card(task: &Task) -> bool {
    task.state == TaskState::WaitingAction
        && matches!(task.action, Some(TaskAction::Refused { .. }))
        && task.started_at.is_none()
}
