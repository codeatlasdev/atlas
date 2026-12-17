//! What a task nobody is watching may ask, and how long its cards wait (#1065).
//!
//! A card (`ATLAS_ACTION`, an `ask_user` question) parks the task until a person answers. For a task the owner sent
//! that is the point; for one an automation started it was a trap: a Monitor on a 15-minute interval raised 6 cards in
//! two hours, each parked its crewmate 19 to 37 minutes until somebody cancelled it, and the rounds behind it waited.
//! Two rules, both per task and read where the task parks, never from anything the agent says:
//!
//! * **`actions: false`** on the automation: nobody answers its tasks. The prompt drops the `ATLAS_ACTION` instruction
//!   and says so, `ask_user` is refused with the same words, and a card the agent raises anyway (a habit from an old
//!   session, a compaction summary that restated the instruction) is ignored and audited (`card_ignored`).
//! * **A time limit on every card** of a task that is not the owner's (an automation, a delegation, a stranger's text):
//!   `card_timeout_minutes` of the automation, [`DEFAULT_CARD_TIMEOUT_MINUTES`] when it names none, `0` for no limit of
//!   its own. A card that is not answered in time expires: the task ends `failed` with
//!   `error_code: crew.card.expired` and a sentence naming what it asked, the audit says `card_expired`, the owner hears
//!   it through the `failed` category, `crew_attention` lists it, and the queue moves on. The task the owner starts
//!   keeps the waits it always had.
//!
//! The wait itself is `action::wait_on`, which every card of every runner goes through: it asks [`timeout_of`] for its
//! limit and leaves a mark ([`mark_expired`]) that `finish_unanswered` turns into the ending above ([`expired`]).

use std::time::Duration;

use super::action::parse_atlas_action_for;
use super::outcome::finish_task;
use crate::crew::policy::Origin;
use crate::crew::store::{Crewmate, DEFAULT_CARD_TIMEOUT_MINUTES, Gate, Task, TaskAction};
use crate::server::Hub;

/// `Task::error_code` of a task whose card nobody answered in time.
pub(crate) const CODE_EXPIRED: &str = "crew.card.expired";

/// What the agent of this task is told when its automation turned actions off, and what an `ask_user` call answers.
pub(crate) const NOBODY_ANSWERS: &str = "Nobody will answer: this task was started by an automation that runs unattended, so you cannot ask the user anything. Decide with what you have; if you cannot go on, say in your reply what is missing and what you did, and end your turn.";

/// The limits of the automation behind `task`: its stored gate, default when the task has no automation (or it is gone).
fn gate_of(hub: &Hub, crewmate_id: &str, task: &Task) -> Gate {
    let Some(trigger_id) = task.trigger_id.as_deref() else {
        return Gate::default();
    };
    hub.crew
        .store
        .load_crewmate(crewmate_id)
        .ok()
        .and_then(|c| c.triggers.into_iter().find(|t| t.id == trigger_id))
        .map(|t| t.gate)
        .unwrap_or_default()
}

/// What `task` may ask a person.
pub(crate) struct Rules {
    /// `false` when its automation said `actions: false`.
    pub actions: bool,
    /// How long a card waits for an answer, in minutes: `None` for a task the owner sent, or an automation that asked
    /// for no limit of its own (`card_timeout_minutes: 0`).
    pub minutes: Option<u32>,
}

/// The rules of `task`, read from its automation as stored now.
pub(crate) fn of(hub: &Hub, crewmate_id: &str, task: &Task) -> Rules {
    let gate = gate_of(hub, crewmate_id, task);
    let minutes = if task.origin() == Origin::Owner {
        None
    } else {
        Some(
            gate.card_timeout_minutes
                .unwrap_or(DEFAULT_CARD_TIMEOUT_MINUTES),
        )
        .filter(|m| *m > 0)
    };
    Rules {
        actions: gate.actions_allowed(),
        minutes,
    }
}

pub(crate) fn actions_allowed(hub: &Hub, crewmate_id: &str, task: &Task) -> bool {
    of(hub, crewmate_id, task).actions
}

pub(crate) fn timeout_minutes(hub: &Hub, crewmate_id: &str, task: &Task) -> Option<u32> {
    of(hub, crewmate_id, task).minutes
}

/// [`timeout_minutes`] of the stored task `task_id`, as a duration: what `wait_on` waits at most.
pub(super) fn timeout_of(hub: &Hub, crewmate_id: &str, task_id: &str) -> Option<Duration> {
    let task = hub.crew.store.task(crewmate_id, task_id)?;
    let limit =
        timeout_minutes(hub, crewmate_id, &task).map(|m| Duration::from_secs(u64::from(m) * 60))?;
    #[cfg(all(test, unix))]
    if let Some(d) = TEST_CARD_TIMEOUT.get() {
        return Some(d);
    }
    Some(limit)
}

/// Test only: how long a card of a task that is not the owner's waits, in place of its minutes, so a test can watch one
/// expire.
#[cfg(all(test, unix))]
pub(crate) static TEST_CARD_TIMEOUT: crate::crew::test_scope::PerRuntime<Duration> =
    crate::crew::test_scope::PerRuntime::new();

/// A wait ended because the card's time ran out: `finish_unanswered` will end the task as expired.
pub(super) fn mark_expired(hub: &Hub, task_id: &str) {
    hub.crew.expired_cards.lock().insert(task_id.to_string());
}

/// Whether the wait of `task_id` ended by expiry; taken once.
pub(super) fn take_expired(hub: &Hub, task_id: &str) -> bool {
    hub.crew.expired_cards.lock().remove(task_id)
}

/// The last `ATLAS_ACTION` card of `reply`, unless the task's automation turned actions off: then none, with the audit
/// saying what the agent asked for (the card's kind only).
pub(crate) fn parse(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &Task,
    reply: &str,
) -> Option<TaskAction> {
    let authors = hub.crew.store.crewmate_authors(&crewmate.id);
    let action = parse_atlas_action_for(reply, authors.as_deref())?;
    if actions_allowed(hub, &crewmate.id, task) {
        return Some(action);
    }
    hub.crew.audit.record(
        Some(&crewmate.id),
        "card_ignored",
        serde_json::json!({
            "task_id": task.id, "trigger_id": task.trigger_id, "card": kind_of(&action),
        }),
    );
    None
}

/// The `kind` of a card, as it is written on the wire.
fn kind_of(action: &TaskAction) -> String {
    serde_json::to_value(action)
        .ok()
        .and_then(|v| v["kind"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// What the card asked, in a line: the agent's own words, cut short.
fn asked(action: &TaskAction) -> String {
    let text = match action {
        TaskAction::Choose { question, .. } => question.clone(),
        TaskAction::Input { label, reason, .. }
        | TaskAction::ProvideSecret { label, reason, .. } => {
            if reason.is_empty() {
                label.clone()
            } else {
                format!("{label}: {reason}")
            }
        }
        TaskAction::ConnectGithub { reason } | TaskAction::AddTrigger { reason, .. } => {
            reason.clone()
        }
        _ => String::new(),
    };
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = one_line.chars().take(160).collect();
    if cut.is_empty() {
        kind_of(action)
    } else {
        format!("{}: {cut}", kind_of(action))
    }
}

/// End `task` because its card was not answered in time (`finish_unanswered` found the mark): `failed`, with the
/// code, a sentence naming what it asked, and an audit line. The attention list and the failed notification do the rest.
pub(super) fn expired(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    let minutes = timeout_minutes(hub, &crewmate.id, task).unwrap_or(DEFAULT_CARD_TIMEOUT_MINUTES);
    let card = task.action.as_ref().map(asked).unwrap_or_default();
    let waited = hub
        .crew
        .store
        .task(&crewmate.id, &task.id)
        .and_then(|t| t.waiting_since)
        .map(|s| crate::crew::now_s().saturating_sub(s));
    hub.crew.audit.record(
        Some(&crewmate.id),
        "card_expired",
        serde_json::json!({
            "task_id": task.id, "trigger_id": task.trigger_id, "card": task.action.as_ref().map(kind_of),
            "minutes": minutes, "waited_s": waited,
        }),
    );
    task.error_code = Some(CODE_EXPIRED.to_string());
    finish_task(
        hub,
        crewmate,
        task,
        Err(atlas_i18n::t_in!(
            hub.crew.telegram.lang(),
            "cmd_hostd_card_expired",
            minutes = minutes,
            card = card
        )),
        vec![],
    );
}

/// The line of the task prompt about asking: the `ATLAS_ACTION` instruction (`Some`) when the agent may ask, with the
/// time a card waits when that is limited; the refusal when it may not.
pub(super) fn prompt_note(hub: &Hub, crewmate_id: &str, task: &Task) -> Option<Note> {
    if !actions_allowed(hub, crewmate_id, task) {
        return Some(Note::Nobody);
    }
    timeout_minutes(hub, crewmate_id, task).map(Note::Limited)
}

/// What the prompt says about asking, besides the instruction itself.
pub(super) enum Note {
    /// `actions: false`: nobody answers, so no instruction.
    Nobody,
    /// Cards expire after this many minutes.
    Limited(u32),
}
