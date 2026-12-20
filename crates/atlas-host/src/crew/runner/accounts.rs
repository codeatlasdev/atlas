//! The task side of engine accounts (#1266, `crew::engine_accounts`): which account carries a task, the move to the next one
//! when the plan of the first is used up, and the wait when none is left.
//!
//! [`select`] is asked once per start (`admit_start`) and again before every turn (`Turn::run`): it names the account on the
//! task record, and when that is not the one the task was on, says so in the task, the audit and (once a day) the notifier.
//! [`failed`] is asked of a turn that failed: when the error is the account's (its plan is used up, it cannot pay, its
//! sign-in is refused) the account is held, and the turn is tried again on the next one **only if it ran no tool call**: a
//! turn that did one is never repeated, so nothing a tool did happens twice (`docs/crew.md` "The tool-call journal"). With
//! every account at its limit the task parks on an [`TaskAction::EngineLimit`] card, holds no slot, and goes on by itself
//! when the earliest account is back; it ends only when the owner stops or cancels it.

use super::action::{finish_unanswered, running_again};
use super::outcome::{broadcast_task, persist, was_cancelled};
use crate::crew::engine::{self, split_code};
use crate::crew::engine_accounts::pick::{self, Picked};
use crate::crew::engine_accounts::{AT_LIMIT, DEFAULT, Limited};
use crate::crew::notify::{Body, Report};
use crate::crew::run::Held;
use crate::crew::store::{Crewmate, Task, TaskAccount, TaskAction, TaskState, WaitingOn};
use crate::crew::{budget, now_s};
use crate::server::Hub;

/// The answer to the card that tries the accounts again now.
pub(crate) const RETRY: &str = "retry";
/// The error `Turn::run` returns when the task was parked on the card and ended there (stopped, cancelled): the task is
/// recorded already, and the caller ends nothing a second time.
pub(crate) const ENDED: &str = "ended while waiting for an engine account";

/// The answer to the card that ends the task.
pub(crate) const STOP: &str = "stop";

/// How often a parked task looks for a cancel and for the return of an account while it waits.
const CANCEL_POLL: std::time::Duration = std::time::Duration::from_secs(30);

/// Test-only: a shorter [`CANCEL_POLL`], so a test that moves the clock past a hold sees the task go on at once.
#[cfg(test)]
pub(crate) static TEST_POLL: crate::crew::test_scope::PerRuntime<std::time::Duration> =
    crate::crew::test_scope::PerRuntime::new();

fn poll() -> std::time::Duration {
    #[cfg(test)]
    if let Some(d) = TEST_POLL.get() {
        return d;
    }
    CANCEL_POLL
}

/// What choosing an account came to.
pub(super) enum Selection {
    /// The task runs: its record names the account when the server has several.
    Ready,
    /// The task ends with this `Task::error_code` and text (no account can carry it: not installed, signed out).
    Refused(&'static str, String),
    /// The task was parked and ended there (cancelled, stopped); it is recorded, nothing more runs.
    Ended,
}

/// The id of the account `task` runs on now.
pub(crate) fn current(task: &Task) -> &str {
    task.run.account.as_ref().map_or(DEFAULT, |a| a.id.as_str())
}

/// Choose the account for the next turn of `task` and name it on the record. `tried`: accounts a turn of this task just failed
/// on. `slot`: the agent slot the caller holds, given back while the task waits for an account.
pub(super) async fn select(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    tried: &[String],
    mut slot: Option<&mut Option<super::slots::Slot>>,
) -> Selection {
    // Parked on the card when hostd stopped: the same wait, no new notice.
    if task.state == TaskState::WaitingAction
        && let Some(TaskAction::EngineLimit { until, .. }) = &task.action
    {
        let until = *until;
        if !wait(hub, crewmate, task, until, TaskState::Queued, None).await {
            return Selection::Ended;
        }
    }
    let agent_env = super::prompt::load_agent_env(&hub.dir, &crewmate.agent);
    let mut tried = tried.to_vec();
    loop {
        match pick::pick(hub, crewmate, &agent_env, &tried).await {
            Picked::Legacy => return Selection::Ready,
            Picked::Refuse(code, text) => return Selection::Refused(code, text),
            Picked::On(id) => {
                name(hub, crewmate, task, &id);
                return Selection::Ready;
            }
            Picked::AllHeld(limited) => {
                let resume = if task.state == TaskState::Running {
                    TaskState::Running
                } else {
                    TaskState::Queued
                };
                // A parked task holds no agent: another crewmate's may run meanwhile.
                if let Some(s) = slot.as_deref_mut() {
                    drop(s.take());
                }
                let until = pick::earliest(&limited);
                if !wait(hub, crewmate, task, until, resume, Some(limited)).await {
                    return Selection::Ended;
                }
                if let Some(s) = slot.as_deref_mut() {
                    match super::slots::take(hub, crewmate, task).await {
                        Some(taken) => *s = Some(taken),
                        None => {
                            finish_unanswered(hub, crewmate, task);
                            return Selection::Ended;
                        }
                    }
                }
                // The holds that ended are over: every account is tried again.
                tried.clear();
            }
        }
    }
}

/// Name `id` on the record of `task` (only on a server with several accounts for the engine), and say a move: the audit line,
/// a step the chat shows, and the once-a-day notice.
fn name(hub: &Hub, crewmate: &Crewmate, task: &mut Task, id: &str) {
    let Some(pool) = pick::pool(hub, crewmate) else {
        return;
    };
    if !pool.named {
        return;
    }
    let label = pick::label_of(hub, id);
    let new = TaskAccount {
        id: id.to_string(),
        label: label.clone(),
    };
    let from = task.run.account.clone();
    if from.as_ref() == Some(&new) {
        return;
    }
    task.run.account = Some(new);
    let _ = persist(hub, &crewmate.id, task);
    broadcast_task(hub, &crewmate.id, task);
    let Some(from) = from else {
        return;
    };
    hub.crew.audit.record(
        Some(&crewmate.id),
        "engine_account_moved",
        serde_json::json!({
            "task_id": task.id, "engine": pool.engine.id,
            "from": from.id, "from_label": from.label, "to": id, "to_label": label,
        }),
    );
    let text = atlas_i18n::t_in!(
        hub.crew.telegram.lang(),
        "cmd_hostd_account_moved_step",
        from = describe(pool.engine.id, &from.label),
        to = describe(pool.engine.id, &label)
    );
    super::outcome::push_step(hub, &crewmate.id, task, &text);
    let day = budget::Day::of(budget::now(), None).key;
    crate::crew::notify::notify(
        hub,
        Report::accounts(
            &crewmate.id,
            &crewmate.name,
            &task.id,
            Body::Accounts {
                engine: pool.engine.id.to_string(),
                from: from.label,
                to: label,
                until: 0,
            },
            &day,
        ),
    );
}

/// `claude` for the default sign-in, `claude account "Work"` for an added one: what a step says.
fn describe(engine: &str, label: &str) -> String {
    if label.is_empty() {
        engine.to_string()
    } else {
        format!("{engine} account \"{label}\"")
    }
}

/// A turn of `task` failed with `error`: whether it is tried again on another account. When the error is the account's the
/// account is held (or flipped to `needs_signin`) and audited; the turn goes again only if the crewmate has another account
/// and the turn ran no tool call (`ran_tool`). `resets_at` is when the engine said the plan resets.
pub(super) fn failed(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    error: &str,
    ran_tool: bool,
    resets_at: Option<u64>,
) -> bool {
    let (code, message) = split_code(error);
    if !pick::is_account_failure(code) {
        return false;
    }
    let (Some(code), Some(pool)) = (code, pick::pool(hub, crewmate)) else {
        return false;
    };
    let id = current(task).to_string();
    let label = pick::label_of(hub, &id);
    let now = budget::now();
    let hold = pick::hold_after(hub, pool.engine.id, &id, code, resets_at, now);
    if code == engine::codes::NEEDS_SIGNIN {
        crate::crew::engine_login::note_account_signin(
            hub,
            &crewmate.id,
            pool.engine.id,
            &id,
            message,
        );
    }
    let again = pool.several() && !ran_tool;
    hub.crew.audit.record(
        Some(&crewmate.id),
        "engine_account_failed",
        serde_json::json!({
            "task_id": task.id, "engine": pool.engine.id, "account": id, "label": label, "code": code,
            "until": hold.as_ref().map(|h| h.until), "known": hold.as_ref().map(|h| h.known),
            // A turn that ran a tool call is never repeated: its task ends, and the next one runs on the next account.
            "moves_on": again, "repeated": false,
        }),
    );
    hub.broadcast(crate::crew::events::crewmate_updated(&crewmate.id));
    again
}

/// Park `task` on the card of `limited` (`None`: it is parked already, from before a restart) and wait until the first account
/// is back, the owner answers `retry` or `stop`, or the task is cancelled. `true`: go on (the task is `resume` again).
async fn wait(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    until: u64,
    resume: TaskState,
    limited: Option<Vec<Limited>>,
) -> bool {
    let engine = crewmate
        .engine
        .as_ref()
        .map_or(crewmate.agent.as_str(), |e| e.kind.as_str())
        .to_string();
    // Registered before the card can be seen: an answer that arrives with the first look at it is taken.
    let mut rx = hub.crew.wait_action(task.id.clone());
    if let Some(limited) = limited {
        park(hub, crewmate, task, &engine, until, limited);
    }
    // Cleared however the wait ends.
    let _held = Held::new(hub, &crewmate.id, &task.id, WaitingOn::account(&engine));
    let answer = loop {
        let left = until.saturating_sub(budget::now());
        let nap = std::time::Duration::from_secs(left.max(1)).min(poll());
        tokio::select! {
            biased;
            r = &mut rx => break r.ok(),
            _ = tokio::time::sleep(nap) => {
                if was_cancelled(hub, &crewmate.id, &task.id) || hub.crew.handoff.is_over() {
                    break None;
                }
                if budget::now() >= until {
                    break Some(RETRY.to_string());
                }
            }
        }
    };
    match answer.as_deref() {
        Some(RETRY) => {
            task.action = None;
            if resume == TaskState::Running {
                running_again(hub, crewmate, task);
            } else {
                task.state = resume;
                let _ = persist(hub, &crewmate.id, task);
                broadcast_task(hub, &crewmate.id, task);
            }
            true
        }
        Some(STOP) => {
            stopped(hub, crewmate, task);
            false
        }
        _ => {
            finish_unanswered(hub, crewmate, task);
            false
        }
    }
}

/// Park `task` on the card: the state, the card and what it waits on are one write.
fn park(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    engine: &str,
    until: u64,
    limited: Vec<Limited>,
) {
    let card = TaskAction::EngineLimit {
        engine: engine.to_string(),
        until,
        accounts: limited.clone(),
        code: AT_LIMIT.to_string(),
        reason: format!(
            "every {engine} account this crewmate may use is at its plan limit; the first is back at unix time {until}. It goes on by itself, or stop it"
        ),
    };
    let wait = WaitingOn::account(engine);
    task.state = TaskState::WaitingAction;
    task.action = Some(card.clone());
    task.waiting_for = None;
    task.run.waiting_on = Some(wait.clone());
    let stored = hub.crew.store.update_task(&crewmate.id, &task.id, |t| {
        t.state = TaskState::WaitingAction;
        t.action = Some(card.clone());
        t.waiting_for = None;
        t.run.waiting_on = Some(wait);
        Ok(())
    });
    match stored {
        Ok(Some((t, ()))) => hub.broadcast_task(&crewmate.id, &t),
        _ => {
            let _ = persist(hub, &crewmate.id, task);
            broadcast_task(hub, &crewmate.id, task);
        }
    }
    hub.crew.audit.record(
        Some(&crewmate.id),
        "engine_accounts_parked",
        serde_json::json!({"task_id": task.id, "engine": engine, "until": until, "accounts": limited}),
    );
    let day = budget::Day::of(budget::now(), None).key;
    crate::crew::notify::notify(
        hub,
        Report::accounts(
            &crewmate.id,
            &crewmate.name,
            &task.id,
            Body::Accounts {
                engine: engine.to_string(),
                from: String::new(),
                to: String::new(),
                until,
            },
            &day,
        ),
    );
}

/// The owner stopped `task` on its card: cancelled, with its stable name (the store's word, which `finish_task` takes).
fn stopped(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    let error = "Stopped while every engine account was at its plan limit".to_string();
    let _ = hub.crew.store.update_task(&crewmate.id, &task.id, |t| {
        t.state = TaskState::Cancelled;
        t.finished_at = Some(now_s());
        t.error = Some(error.clone());
        t.error_code = Some(AT_LIMIT.to_string());
        t.run.waiting_on = None;
        Ok(())
    });
    task.action = None;
    task.run.waiting_on = None;
    super::outcome::finish_task(hub, crewmate, task, Err(error), vec![]);
}
