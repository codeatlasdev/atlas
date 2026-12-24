//! `ATLAS_ACTION:` lines: what an agent asks of the user (connect GitHub, a secret, a choice, a
//! sign-in, an automation). Parsing a reply, parking the task as `waiting_action`, waiting for the
//! answer and turning it into the next prompt.

use std::sync::Arc;
use std::time::Duration;

use super::TASK_TIMEOUT;
use super::github::{WaitResult, wait_for_github_connect};
use super::outcome::{broadcast_task, finish_task, persist, was_cancelled};
use crate::crew::journal;
use crate::crew::store::{Crewmate, Task, TaskAction, TaskState, Trigger};
use crate::crew::triggers;
use crate::server::Hub;

const ATLAS_ACTION_PREFIX: &str = "ATLAS_ACTION: ";
/// The `kind` of the action that says there is nothing to report.
const QUIET: &str = "quiet";

/// Whether the last `ATLAS_ACTION` line of `text` is `{"kind":"quiet"}`: the agent has nothing to report. Whether that
/// ends the task quietly is for the automation that started it to say (`quiet_ok`, `outcome::finish_task`).
pub(crate) fn is_quiet(text: &str) -> bool {
    text.lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix(ATLAS_ACTION_PREFIX))
        .and_then(|json| serde_json::from_str::<serde_json::Value>(json).ok())
        .is_some_and(|v| v["kind"] == QUIET)
}

/// Test only: how long a parked card sits before its task goes on to wait for the answer, so a test can answer in
/// the moment a fast owner would (the card is shown the instant it is stored).
#[cfg(all(test, unix))]
pub(crate) static TEST_PARK_DELAY: crate::crew::test_scope::PerRuntime<Duration> =
    crate::crew::test_scope::PerRuntime::new();

pub(super) enum AnswerResult {
    Answer(String),
    Cancelled,
    Timeout,
}

/// Parse the last `ATLAS_ACTION: {…}` line in `text`.
/// Unknown kinds fall back to `Input`.
#[cfg(all(test, unix))]
pub(crate) fn parse_atlas_action(text: &str) -> Option<TaskAction> {
    parse_atlas_action_for(text, None)
}

/// [`parse_atlas_action`] for a crewmate whose group gave it default automation `authors` (#805): an
/// `add_trigger` on GitHub that names none gets them.
pub(crate) fn parse_atlas_action_for(
    text: &str,
    default_authors: Option<&[String]>,
) -> Option<TaskAction> {
    let line = text
        .lines()
        .rev()
        .find(|l| l.trim().starts_with(ATLAS_ACTION_PREFIX))?;
    let json_str = line.trim().strip_prefix(ATLAS_ACTION_PREFIX)?;
    let mut raw: serde_json::Value = serde_json::from_str(json_str).ok()?;
    // `quiet` is no card: it ends the task (`is_quiet`), and an agent that says it where it may not is simply done.
    if raw["kind"] == QUIET {
        return None;
    }
    if let (Some(authors), Some(kind)) = (default_authors, raw.get_mut("trigger")) {
        triggers::fill_default_authors(kind, authors);
    }
    if let Ok(action) = serde_json::from_value::<TaskAction>(raw.clone()) {
        // A refusal, or a missing proof, is Atlas's own verdict (`gate`); an agent cannot raise one, least
        // of all to park itself past the guards or the captures a UI task owes. Nor the question of what a restart
        // cut short, which is the journal's (an agent could answer it for itself by asking it).
        if matches!(
            action,
            TaskAction::Refused { .. }
                | TaskAction::ProveUi { .. }
                | TaskAction::UncertainCall { .. }
                | TaskAction::Dropped { .. }
                | TaskAction::UnattendedEngine { .. }
                | TaskAction::Budget { .. }
                | TaskAction::EngineLimit { .. }
                | TaskAction::Delegation { .. }
        ) {
            return None;
        }
        return Some(match action {
            // An agent writes the list: the card keys each option by its text.
            TaskAction::Choose {
                question,
                mut options,
            } => {
                let mut seen = std::collections::HashSet::new();
                options.retain(|o| seen.insert(o.clone()));
                TaskAction::Choose { question, options }
            }
            other => other,
        });
    }
    // Unknown kind → fall back to Input
    let label = raw["label"]
        .as_str()
        .unwrap_or("Response needed")
        .to_string();
    let reason = raw["reason"].as_str().unwrap_or("").to_string();
    let placeholder = raw["placeholder"].as_str().map(str::to_string);
    Some(TaskAction::Input {
        label,
        reason,
        placeholder,
    })
}

/// The reply as people should read it: without the `ATLAS_ACTION:` line, which is for Atlas (it becomes the card),
/// and without the `spoken:` line, which is for listening (`Task::spoken`).
pub(crate) fn visible_reply(text: &str) -> String {
    text.lines()
        .filter(|l| !l.trim().starts_with(ATLAS_ACTION_PREFIX) && !super::spoken::is_line(l))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// What the chat shows as the user's own message after an action: what they picked or typed. Secrets, GitHub and
/// sign-ins resolve with a system note ("The secret X is now set") that is not something the user said.
pub(crate) fn user_answer(action: &TaskAction, resolved: &str) -> Option<String> {
    matches!(action, TaskAction::Choose { .. } | TaskAction::Input { .. })
        .then(|| resolved.to_string())
}

/// The next turn after the user answered an action. A terminal agent starts fresh each run, so it gets its own last
/// reply and the answer; re-sending only the original prompt made it ask the same question again.
pub(crate) fn continuation_prompt(base: &str, reply: &str, answer: &str) -> String {
    format!(
        "{base}\n\n\
         You already replied, and asked the user a question:\n\
         ---\n{said}\n---\n\
         The user answered: {answer}\n\
         Continue from that answer. Do not ask it again.",
        said = visible_reply(reply),
    )
}

pub(super) async fn wait_for_action_answer(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task_id: &str,
) -> AnswerResult {
    let rx = hub.crew.wait_action(task_id.to_string());
    wait_on(hub, crewmate_id, task_id, rx).await
}

/// [`wait_for_action_answer`] on a waiter registered earlier (`CrewHub::wait_action`): a card that is shown before it
/// is awaited registers first, so an answer that arrives the moment a client sees the card is taken, not refused as
/// "not waiting".
pub(super) async fn wait_on(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task_id: &str,
    rx: tokio::sync::oneshot::Receiver<String>,
) -> AnswerResult {
    // A card of a task nobody is watching expires on its own time (`cards`); every other waits as long as it always did.
    let limit = super::cards::timeout_of(hub, crewmate_id, task_id);
    let deadline = tokio::time::sleep(limit.unwrap_or(TASK_TIMEOUT));
    tokio::pin!(deadline);
    tokio::pin!(rx);
    loop {
        let cancel_check = tokio::time::sleep(Duration::from_secs(30));
        tokio::select! {
            biased;
            _ = &mut deadline => {
                if limit.is_some() {
                    super::cards::mark_expired(hub, task_id);
                }
                return AnswerResult::Timeout;
            }
            result = &mut rx => match result {
                Ok(value) => return AnswerResult::Answer(value),
                Err(_) if was_cancelled(hub, crewmate_id, task_id) => return AnswerResult::Cancelled,
                Err(_) => return AnswerResult::Timeout,
            },
            _ = cancel_check => {
                if was_cancelled(hub, crewmate_id, task_id) {
                    return AnswerResult::Cancelled;
                }
            }
        }
    }
}

/// Park `task` as WaitingAction with `action`, store, broadcast, and tell the owner (`notify`).
pub(super) fn park_task(hub: &Hub, crewmate: &Crewmate, task: &mut Task, action: TaskAction) {
    // The card is shown the moment it is stored: the answer is accepted from then on, not from when the runner gets to
    // waiting for it (a client that answers at once was refused as "not waiting").
    if !matches!(action, TaskAction::ConnectGithub { .. }) {
        hub.crew.expect_action(&task.id);
    }
    task.state = TaskState::WaitingAction;
    task.action = Some(action);
    // A card with no answer yet: the one before it (a task that asks again after an answer) is not this card's.
    task.answer = None;
    task.answer_by = None;
    // A parked task the log does not know would come back as "running" after a restart; say so.
    let _ = persist(hub, &crewmate.id, task);
    broadcast_task(hub, &crewmate.id, task);
    // Every card reaches a person through the one notification path: Telegram, and the phones that are away.
    if let Some(action) = task.action.as_ref() {
        crate::crew::notify::notify(
            hub,
            crate::crew::notify::Report::parked(&crewmate.id, &crewmate.name, task, action),
        );
    }
    #[cfg(all(test, unix))]
    if let Some(d) = TEST_PARK_DELAY.get() {
        // Off the worker's queue: a request that waits there for this thread would be answered after the pause.
        tokio::task::block_in_place(|| std::thread::sleep(d));
    }
}

/// The owner's answer to the card was taken: the task is running again, stored and broadcast, so every client
/// stops showing a live card the moment the answer is accepted and not when the follow-up turn ends (#524: the card
/// stayed live for the whole turn and the next click was dropped). The card stays on the task, with `answer`, so
/// the chat can show what was asked and what was picked.
pub(super) fn answer_accepted(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    action: &TaskAction,
    resolved: &str,
) {
    task.answer = user_answer(action, resolved);
    running_again(hub, crewmate, task);
}

/// Store and broadcast `task` as running (again, after a card, or after waiting for a slot that said "server busy").
pub(super) fn running_again(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    task.state = TaskState::Running;
    task.waiting_for = None;
    let _ = persist(hub, &crewmate.id, task);
    broadcast_task(hub, &crewmate.id, task);
}

/// The action got no answer (it was cancelled, or timed out): a cancelled task stays cancelled, any
/// other ends failed. Both runners end an unanswered action here.
pub(super) fn finish_unanswered(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    let expired = super::cards::take_expired(hub, &task.id);
    if was_cancelled(hub, &crewmate.id, &task.id) {
        task.state = TaskState::Cancelled;
    } else if expired {
        super::cards::expired(hub, crewmate, task);
    } else {
        finish_task(
            hub,
            crewmate,
            task,
            Err("timed out waiting for action response".into()),
            vec![],
        );
    }
}

/// The owner's answer to what a restart cut short, on a waiter registered before the card was shown
/// (`CrewHub::wait_action`): recorded in the journal, so it is asked once, and said to the agent.
pub(super) async fn answer_uncertain(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task_id: &str,
    calls: &[crate::crew::store::UncertainCall],
    rx: tokio::sync::oneshot::Receiver<String>,
) -> Option<String> {
    match wait_on(hub, crewmate_id, task_id, rx).await {
        AnswerResult::Answer(a) if a == journal::HAPPENED || a == journal::NOT_HAPPENED => {
            let ids: Vec<&str> = calls.iter().map(|c| c.call_id.as_str()).collect();
            hub.crew.journal.settle(
                &hub.crew.store,
                journal::Of {
                    crewmate: crewmate_id,
                    task: task_id,
                },
                &ids,
                &a,
            );
            let list = calls
                .iter()
                .map(|c| format!("- `{}`", c.summary))
                .collect::<Vec<_>>()
                .join("\n");
            Some(if a == journal::HAPPENED {
                format!(
                    "The owner confirmed that these calls did take effect; do not repeat them:\n{list}\nContinue."
                )
            } else {
                format!(
                    "The owner confirmed that these calls did not take effect; you may do them again:\n{list}\nContinue."
                )
            })
        }
        _ => None,
    }
}

/// Wait for the action to be resolved; return the follow-up message or None (cancelled/timeout).
pub(super) async fn resolve_action(
    hub: &Arc<Hub>,
    crewmate_id: &str,
    task_id: &str,
    action: &TaskAction,
) -> Option<String> {
    match action {
        TaskAction::ConnectGithub { .. } => {
            match wait_for_github_connect(hub, crewmate_id, task_id).await {
                WaitResult::Connected => Some("GitHub is connected now. Continue.".to_string()),
                _ => None,
            }
        }
        TaskAction::ProvideSecret { .. } => {
            match wait_for_action_answer(hub, crewmate_id, task_id).await {
                AnswerResult::Answer(received_name) => {
                    Some(format!("The secret {received_name} is now set. Continue."))
                }
                _ => None,
            }
        }
        TaskAction::Input { .. } => match wait_for_action_answer(hub, crewmate_id, task_id).await {
            AnswerResult::Answer(text) => Some(text),
            _ => None,
        },
        TaskAction::Choose { .. } => {
            match wait_for_action_answer(hub, crewmate_id, task_id).await {
                AnswerResult::Answer(choice) => Some(choice),
                _ => None,
            }
        }
        TaskAction::SignInEngine { engine } => {
            let engine = engine.clone();
            match wait_for_action_answer(hub, crewmate_id, task_id).await {
                AnswerResult::Answer(_) => {
                    Some(format!("The sign-in for {engine} is complete. Continue."))
                }
                _ => None,
            }
        }
        // Decided by `gate` (a recovered one by `resume_refusal`), never by a continuation prompt.
        TaskAction::Refused { .. } | TaskAction::ProveUi { .. } | TaskAction::Dropped { .. } => {
            None
        }
        // Decided by `unattended::admit`, which waits for it itself.
        TaskAction::UnattendedEngine { .. } => None,
        // Decided by `budget::admit` and `budget::before_turn`, which wait for it themselves.
        TaskAction::Budget { .. } => None,
        // Decided by `accounts::select`, which waits for it itself.
        TaskAction::EngineLimit { .. } => None,
        // Decided by `suspend`: the task is not waiting in a runner, its watcher settles it and queues the task again.
        TaskAction::Approval(_) => None,
        // The card of a delegation has no runner: the owner's answer queues or ends the task (`delegation::answer`).
        TaskAction::Delegation { .. } => None,
        // The owner says whether the calls a restart cut short took effect: recorded in the journal, so it is
        // asked once, and said to the agent.
        TaskAction::UncertainCall { calls, .. } => {
            let rx = hub.crew.wait_action(task_id.to_string());
            answer_uncertain(hub, crewmate_id, task_id, calls, rx).await
        }
        TaskAction::AddTrigger { trigger, .. } => {
            // Validate the trigger before waiting; if invalid, resolve immediately so
            // the agent can correct and retry (no user card is shown for a bad proposal).
            if let Err(e) = triggers::validate_trigger(&Trigger {
                id: String::new(),
                kind: trigger.clone(),
                enabled: true,
                prompt: String::new(),
                last_fired: None,
                tz: None,
                next_fire: None,
                session: None,
                gate: Default::default(),
            }) {
                hub.crew.cancel_action(task_id);
                return Some(format!(
                    "The automation was invalid: {e}. Please fix it and try again."
                ));
            }
            // A GitHub automation names a repository of the crewmate's group (#806).
            if let Some(g) = hub.crew.store.group_of_crewmate(crewmate_id)
                && let crate::crew::store::TriggerKind::Github { repo, .. } = trigger
                && !g.allows_github(repo)
            {
                hub.crew.cancel_action(task_id);
                return Some(format!(
                    "The automation was refused: {repo} is not a repository of this crewmate's group. Propose one of the group's repositories."
                ));
            }
            match wait_for_action_answer(hub, crewmate_id, task_id).await {
                AnswerResult::Answer(v) if v == "add" => {
                    Some("The user added the automation.".to_string())
                }
                AnswerResult::Answer(_) => Some("The user did not add the automation.".to_string()),
                _ => None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Regression: a crewmate offering one option twice killed the crew chat (`each_key_duplicate`).
    #[test]
    fn a_choice_offers_each_option_once() {
        let text = "ATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"q\",\"options\":[\"A\",\"B\",\"A\"]}";
        let Some(TaskAction::Choose { options, .. }) = parse_atlas_action_for(text, None) else {
            panic!("a choice");
        };
        assert_eq!(options, ["A", "B"]);
    }

    // Incident: carlos offered "DANFE / Pix / …" as a choice, the user picked DANFE, and carlos asked the very same
    // question again. The terminal runner re-ran the ORIGINAL prompt after the answer, so the agent never saw it.
    #[test]
    fn the_follow_up_carries_the_answer_and_what_was_asked() {
        let reply = "Sugiro DANFE ou Pix.\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Por onde?\",\"options\":[\"DANFE\",\"Pix\"]}";
        let p = continuation_prompt("BASE", reply, "DANFE");
        assert!(p.starts_with("BASE"));
        assert!(
            p.contains("Sugiro DANFE ou Pix."),
            "the agent sees its own last reply"
        );
        assert!(p.contains("DANFE"), "and the user's answer");
        assert!(
            !p.contains("ATLAS_ACTION"),
            "not the machine line it already resolved"
        );
        assert!(p.to_lowercase().contains("do not ask it again"));
    }

    // The action line is for Atlas, not for people: it was shown raw at the end of the reply.
    #[test]
    fn the_reply_shown_to_the_user_drops_the_action_line() {
        let reply = "Posso fazer A ou B.\n\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"q\",\"options\":[\"A\"]}\n";
        assert_eq!(visible_reply(reply), "Posso fazer A ou B.");
        assert_eq!(visible_reply("Sem ação."), "Sem ação.");
    }

    // Incident: the user picked "Baixar o DANFE" on a choice card and the conversation showed nothing; the pick must be
    // recorded as their message, while a secret's note must never pose as something they said.
    #[test]
    fn only_picks_and_typed_answers_become_the_users_message() {
        let choose = TaskAction::Choose {
            question: "q".into(),
            options: vec!["DANFE".into()],
        };
        assert_eq!(user_answer(&choose, "DANFE").as_deref(), Some("DANFE"));
        let secret = TaskAction::ProvideSecret {
            name: "K".into(),
            label: "K".into(),
            reason: "r".into(),
        };
        assert_eq!(
            user_answer(&secret, "The secret K is now set. Continue."),
            None
        );
        assert_eq!(
            user_answer(
                &TaskAction::ConnectGithub { reason: "r".into() },
                "GitHub is connected now."
            ),
            None
        );
    }
}
