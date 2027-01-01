//! Commands on a crewmate's tasks: send one, list them, cancel, answer what a task asks, usage.

use serde_json::{Value, json};

use super::super::approval::owner_only;
use super::super::attachments::{self, Sent};
use super::super::budget;
use super::super::members;
use super::super::store::receipts::Done;
use super::super::store::{AskAnswer, SideAsk, Task, TaskAction, TaskState, Trigger, WaitingOn};
use super::super::{events, now_s, runner, triggers};
use super::status;
use crate::paths;
use crate::server::Hub;
use atlas_core::progress::Failure;

/// The longest prompt a task takes (docs/crew.md): characters, not bytes.
pub(crate) const MAX_PROMPT_CHARS: usize = 20_000;

/// What marks a task as more than its words: `crewmate_task`'s `ui`, `dictated` and `read_only`, and the `command_id` that makes a
/// repeat of it harmless.
#[derive(Clone, Copy, Default)]
pub(crate) struct Marks<'a> {
    /// A UI task: it needs the agent's own captures to be `done`.
    pub ui: bool,
    /// The prompt was (partly) dictated: the agent is told to expect homophones (`voice::NOTE`).
    pub dictated: bool,
    /// The task only looks (`crew::read_only`).
    pub read_only: bool,
    /// The finished task this one follows up (`Task::follow_up_of`).
    pub follow_up_of: Option<&'a str>,
    /// What to do when the crewmate cannot start it now (`runner::side`); `None` queues it.
    pub route: Option<SideAsk>,
    pub command_id: Option<&'a str>,
    /// Who sends it (`Hub::origin_of`), for the member a server with members records as its creator.
    pub by: Option<&'a str>,
}

/// `CrewmateTask`
pub(crate) fn send_task(
    hub: &Hub,
    id: String,
    prompt: String,
    source: String,
    tz: Option<String>,
    images: Vec<Sent>,
    marks: Marks,
) -> Result<Value, Failure> {
    let store = &hub.crew.store;
    let first = store.once(&id, marks.command_id, "crewmate_task", || {
        queue_task(hub, &id, prompt, source, tz, &images, marks)
    });
    match first? {
        Done::Acted(task) => Ok(json!({ "task": task })),
        // The first copy made the task: answer with it, and drop the pieces this copy uploaded for nothing.
        Done::Repeat(task_id) => {
            attachments::discard_uploads(store, &id, &images);
            let task = store
                .task(&id, &task_id)
                .map(|t| t.to_client())
                .ok_or_else(|| {
                    format!(
                        "task {task_id} of command {} is gone",
                        marks.command_id.unwrap_or_default()
                    )
                })?;
            Ok(json!({ "task": task }))
        }
    }
}

/// What `crewmate_task` does once: the task as it was made, and its id.
fn queue_task(
    hub: &Hub,
    id: &str,
    prompt: String,
    source: String,
    tz: Option<String>,
    images: &[Sent],
    marks: Marks,
) -> Result<(Value, String), Failure> {
    let store = &hub.crew.store;
    // Whatever refuses the task also drops the pieces its images were uploaded in.
    let refuse = |e: Failure| {
        attachments::discard_uploads(store, id, images);
        Err(e)
    };
    let crewmate = match store.load_crewmate(id) {
        Ok(c) => c,
        Err(_) => return refuse(format!("crewmate {id} not found").into()),
    };
    // An archived crewmate takes no tasks. A paused one does: the task waits for the resume.
    if hub.crew.is_archived(id) {
        return refuse(status::archived(id).into());
    }
    let prompt = prompt.trim();
    if prompt.is_empty() {
        return refuse("prompt must not be empty".into());
    }
    if prompt.chars().count() > MAX_PROMPT_CHARS {
        return refuse(format!("prompt must be at most {MAX_PROMPT_CHARS} characters").into());
    }
    let mut task = Task::new(source, prompt);
    task.tz = tz;
    task.ui = marks.ui;
    task.dictated = marks.dictated;
    task.read_only = marks.read_only;
    if let Some(earlier) = marks.follow_up_of {
        match follow_up_target(store, id, earlier) {
            Ok(()) => task.follow_up_of = Some(earlier.to_string()),
            Err(e) => return refuse(e.into()),
        }
    }
    // On a server with members the task names who made it, once; a follow-up carries on the people who steered the one it follows.
    if let Some(origin) = marks.by {
        members::made(hub, &mut task, id, origin);
    }
    let incoming = match attachments::resolve(store, id, images) {
        Ok(v) => v,
        Err(e) => return refuse(e),
    };
    attachments::discard_uploads(store, id, images);
    attachments::attach(store, id, &mut task, &incoming)?;
    if let Err(e) = store.append_task(id, &task) {
        // tree-access: attachments of a task hostd just made, under the crew store (task.id is hostd's own)
        let _ = std::fs::remove_dir_all(attachments::task_dir(store, id, &task.id));
        return Err(format!("append_task: {e}").into());
    }
    let task_id = task.id.clone();
    let task_val = runner::side::deliver(hub, &crewmate, task, marks.route);
    hub.broadcast(events::task(id, None));
    Ok((task_val, task_id))
}

/// Whether `earlier` is a task a new one may follow up: one of this crewmate's that has ended, and that nobody else wrote. What a task
/// started from text a stranger can write (a GitHub event, a webhook) said and left must not flow into the owner's next task as
/// if it were the owner's.
fn follow_up_target(
    store: &super::super::store::CrewStore,
    id: &str,
    earlier: &str,
) -> Result<(), String> {
    let Some(prev) = store.task(id, earlier) else {
        return Err(format!(
            "task {earlier} is not a task of this crewmate: there is nothing to follow up"
        ));
    };
    if matches!(
        prev.state,
        TaskState::Queued | TaskState::Running | TaskState::WaitingAction
    ) {
        return Err(
            "that task has not finished: wait for it, or send a message that is not a follow-up"
                .into(),
        );
    }
    if prev.untrusted() {
        return Err("that task was started by text others can write: its words and its work do not carry over to a task of yours".into());
    }
    Ok(())
}

/// `CrewmateAttachmentPut`: one piece of an image on its way to a task.
pub(crate) fn attachment_put(
    hub: &Hub,
    id: String,
    upload: String,
    seq: u32,
    data_b64: String,
    last: bool,
) -> Result<Value, Failure> {
    hub.crew
        .store
        .load_crewmate(&id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let staged = attachments::put_piece(&hub.crew.store, &id, &upload, seq, &data_b64)?;
    Ok(json!({ "staged": staged, "last": last }))
}

/// `CrewmateAttachment`: a piece of a stored image, base64, at most 512 KiB raw.
pub(crate) fn attachment(
    hub: &Hub,
    id: String,
    task: String,
    name: String,
    offset: u64,
    limit: Option<u64>,
) -> Result<Value, String> {
    hub.crew
        .store
        .load_crewmate(&id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let task = hub
        .crew
        .store
        .task(&id, &task)
        .ok_or_else(|| format!("task {task} not found"))?;
    let (a, bytes) = attachments::read(&hub.crew.store, &id, &task, &name)
        .or_else(|e| crate::crew::run_events::engine_file(hub, &id, &task.id, &name).ok_or(e))?;
    Ok(attachments::reply(&a, &bytes, offset, limit))
}

/// `CrewmateTasks`
pub(crate) fn tasks(hub: &Hub, id: String, limit: usize) -> Result<Value, String> {
    let tasks: Vec<Value> = hub
        .crew
        .store
        .read_tasks(&id, limit)
        .iter()
        .map(Task::to_client)
        .collect();
    Ok(json!({ "tasks": tasks }))
}

/// `CrewmateCancel`
pub(crate) fn cancel(
    hub: &Hub,
    id: String,
    task: String,
    command_id: Option<&str>,
) -> Result<Value, String> {
    hub.crew
        .store
        .once(&id, command_id, "crewmate_cancel", || {
            runner::cancel(hub, &hub.crew.store, &id, &task).map(|()| ((), task.clone()))
        })?;
    Ok(json!({}))
}

/// `CrewAttentionDismiss`: a failed task, or a pull request that is ready, that the owner has seen leaves the attention
/// list.
pub(crate) fn attention_dismiss(hub: &Hub, id: &str, task: &str) -> Result<Value, String> {
    hub.crew
        .store
        .update_task(id, task, |t| {
            let has_pr = t.review.as_ref().is_some_and(|r| r.pr_url.is_some());
            if t.state != TaskState::Failed && !(t.state == TaskState::Done && has_pr) {
                return Err(format!("task {task} did not fail: nothing to dismiss"));
            }
            t.acknowledged = true;
            Ok(())
        })?
        .ok_or_else(|| format!("task {task} not found"))?;
    hub.crew.merge_ready.dismiss(task);
    if let Some(hub) = hub.crew.hub_arc() {
        hub.crew.attention.poke(hub.clone());
    }
    Ok(json!({}))
}

/// `CrewmateBudgetRaise`: "raise for today" without a card. The tasks parked on a budget card go on (`budget::raise`).
pub(crate) fn budget_raise(
    hub: &Hub,
    id: String,
    command_id: Option<&str>,
    origin: &str,
) -> Result<Value, Failure> {
    owner_only(origin, "raise a budget")?;
    if hub.crew.store.load_crewmate(&id).is_err() {
        return Err(format!("crewmate {id} not found").into());
    }
    let raised = hub
        .crew
        .store
        .once(&id, command_id, "crewmate_budget_raise", || {
            let raised = budget::raise(
                hub,
                &id,
                budget::now(),
                &crate::crew::actor::Actor::of(hub, origin),
                origin,
            );
            let list: Vec<Value> = raised
                .iter()
                .map(|r| json!({"limit": r.limit.name(), "from": r.from, "to": r.to}))
                .collect();
            Ok::<_, String>((list, id.clone()))
        })?;
    // A repeat does not raise again: it says nothing was raised this time.
    Ok(json!({"raised": match raised { Done::Acted(l) => l, Done::Repeat(_) => vec![] }}))
}

/// `CrewmateAnswer`. `origin` is who answers (`Hub::origin_of`): on a server with members, what steers the task is
/// recorded with them.
pub(crate) fn answer(
    hub: &Hub,
    id: String,
    ask_id: String,
    key: Option<String>,
    text: Option<String>,
    command_id: Option<&str>,
    origin: &str,
) -> Result<Value, String> {
    hub.crew
        .store
        .once(&id, command_id, "crewmate_answer", || {
            answer_ask(hub, &id, &ask_id, key, text, origin).map(|()| ((), ask_id.clone()))
        })?;
    Ok(json!({}))
}

fn answer_ask(
    hub: &Hub,
    id: &str,
    ask_id: &str,
    key: Option<String>,
    text: Option<String>,
    origin: &str,
) -> Result<(), String> {
    let answer = if let Some(k) = key {
        AskAnswer::Key { value: k }
    } else if let Some(t) = text {
        AskAnswer::Text { value: t }
    } else {
        return Err("key or text required".into());
    };
    // A question takes one answer, and only while the agent is blocked on it: the answer is recorded on the task
    // (the one source of truth the cards read) only when the agent will get it.
    if !hub.crew.ask_waiting(ask_id) {
        return Err(format!(
            "ask {ask_id} is not waiting for an answer (it already got one, or the agent stopped waiting)"
        ));
    }
    // Who answers, and from where, on a server with members.
    let by = hub
        .crew
        .members
        .active()
        .then(|| crate::crew::routing::answerer(hub, origin, now_s()));
    let holder = hub
        .crew
        .store
        .read_tasks(id, usize::MAX)
        .into_iter()
        .find(|t| t.ask.as_ref().is_some_and(|a| a.id == ask_id))
        .map(|t| t.id);
    let recorded = match holder {
        // Recorded on the task as it stands now: the runner may have written it since the read above.
        Some(task_id) => hub
            .crew
            .store
            .update_task(id, &task_id, |t| match &mut t.ask {
                Some(ask) if ask.id == ask_id && ask.answered.is_some() => {
                    Err(format!("ask {ask_id} already has an answer"))
                }
                Some(ask) if ask.id == ask_id => {
                    ask.answered = Some(answer.clone());
                    ask.answered_by = by.clone();
                    // The answer is what it waited on: both change in the one write.
                    if t.run.waiting_on == Some(WaitingOn::input(ask_id)) {
                        t.run.waiting_on = None;
                    }
                    Ok(())
                }
                _ => Err(format!("ask {ask_id} is no longer open on task {task_id}")),
            })?,
        None => None,
    };
    if recorded.is_none() {
        return Err(format!("ask {ask_id} not found for crewmate {id}"));
    }
    if !hub.crew.answer_ask(ask_id, answer) {
        return Err(format!("ask {ask_id}: the agent stopped waiting for it"));
    }
    if let Some(task_id) = recorded.as_ref().map(|(t, ())| t.id.as_str()) {
        members::answered(hub, id, task_id, "ask", origin, true, None);
    }
    crate::crew::routing::settled(hub, ask_id, origin, None);
    Ok(())
}

/// `CrewmateActionAnswer`. A repeat of the same `command_id` is answered like the first, and the task is not
/// resumed again (its images, sent again, are dropped). `origin` is who answers (`Hub::origin_of`): a budget raise
/// is audited with it.
pub(crate) fn action_answer(
    hub: &Hub,
    id: String,
    task_id: String,
    value: String,
    images: Vec<Sent>,
    command_id: Option<&str>,
    origin: &str,
) -> Result<Value, Failure> {
    action_answer_by(hub, id, task_id, value, images, command_id, origin, None)
}

/// [`action_answer`] for an answer whose person hostd does not know as a member: `by` is who answered (an end user of an
/// app, #1317), kept on the task as `answer_by` even on a server with no members.
#[allow(clippy::too_many_arguments)]
pub(crate) fn action_answer_by(
    hub: &Hub,
    id: String,
    task_id: String,
    value: String,
    images: Vec<Sent>,
    command_id: Option<&str>,
    origin: &str,
    by: Option<crate::crew::routing::Answered>,
) -> Result<Value, Failure> {
    // What this card needs of a member on top of answering (a secret, a budget, a guard's override): decided before
    // anything is stored, delivered or dropped.
    let card = hub.crew.store.task(&id, &task_id).and_then(|t| t.action);
    members::check_card(hub, origin, card.as_ref(), &value).inspect_err(|_| {
        attachments::discard_uploads(&hub.crew.store, &id, &images);
    })?;
    crate::crew::routing::check_end_user_only(hub, &id, &task_id, by.as_ref()).inspect_err(
        |_| {
            attachments::discard_uploads(&hub.crew.store, &id, &images);
        },
    )?;
    let kind = card.as_ref().map(card_kind);
    let steers = matches!(
        card,
        Some(TaskAction::Choose { .. } | TaskAction::Input { .. })
    );
    // Somebody was first: say who, as a coded refusal, rather than "this task is not waiting".
    let first = answer_card(
        hub,
        &id,
        &task_id,
        value,
        images,
        command_id,
        origin,
        by.as_ref(),
    )
    .map_err(
        // Said of a task of this crewmate only: the id of another one's is not a way to hear about it.
        |e| match crate::crew::routing::card_answered(hub, &task_id)
            .filter(|_| hub.crew.store.task(&id, &task_id).is_some())
        {
            Some(a) if e == NOT_WAITING || e.starts_with("no waiting-action task") => {
                Failure::from(a.coded())
            }
            _ => Failure::from(e),
        },
    )?;
    if let Done::Acted(()) = first {
        members::answered(
            hub,
            &id,
            &task_id,
            kind.as_deref().unwrap_or(""),
            origin,
            steers,
            by.as_ref(),
        );
        // What a person picks or types is their message in the chat: say whose and from where. The task log keeps it against
        // the runner's own copy, which never knew (`tasklog::people`).
        if steers && (by.is_some() || hub.crew.members.active()) {
            let by = by.unwrap_or_else(|| crate::crew::routing::answerer(hub, origin, now_s()));
            let _ = hub.crew.store.update_task(&id, &task_id, |t| {
                t.answer_by = Some(by.clone());
                Ok(())
            });
        }
    }
    Ok(json!({}))
}

/// The wire name of a card's `kind`.
fn card_kind(action: &TaskAction) -> String {
    serde_json::to_value(action)
        .ok()
        .and_then(|v| v["kind"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Deliver the answer `value` to the card of `task_id`, once per `command_id`: what `crewmate_action_answer` does, without the
/// record a server with members keeps of who answered (`members::answered`), which the caller owns. `by` is the answerer
/// when hostd does not know them as a member (an end user).
#[allow(clippy::too_many_arguments)]
pub(crate) fn answer_card(
    hub: &Hub,
    id: &str,
    task_id: &str,
    value: String,
    images: Vec<Sent>,
    command_id: Option<&str>,
    origin: &str,
    by: Option<&crate::crew::routing::Answered>,
) -> Result<Done<()>, String> {
    let first = hub
        .crew
        .store
        .once(id, command_id, "crewmate_action_answer", || {
            answer_action_card(hub, id, task_id, value, &images, origin)
                .map(|()| ((), task_id.to_string()))
        })?;
    match first {
        Done::Repeat(_) => attachments::discard_uploads(&hub.crew.store, id, &images),
        Done::Acted(()) => crate::crew::routing::settled(hub, task_id, origin, by),
    }
    Ok(first)
}

fn answer_action_card(
    hub: &Hub,
    id: &str,
    task_id: &str,
    value: String,
    images: &[Sent],
    origin: &str,
) -> Result<(), String> {
    let tasks = hub.crew.store.read_tasks(id, usize::MAX);
    let Some(task) = tasks
        .iter()
        .find(|t| t.id == task_id && t.state == TaskState::WaitingAction)
        .cloned()
    else {
        attachments::discard_uploads(&hub.crew.store, id, images);
        return Err(format!(
            "no waiting-action task {task_id} for crewmate {id}"
        ));
    };
    // The card of a start the gate dropped has no runner behind it: the answer ends the task it lives on.
    if let Some(TaskAction::Dropped { .. }) = &task.action {
        attachments::discard_uploads(&hub.crew.store, id, images);
        if value != DROPPED_DISMISS {
            return Err(format!("this card is answered with \"{DROPPED_DISMISS}\""));
        }
        let (ended, ()) = hub
            .crew
            .store
            .update_task(id, task_id, |t| {
                t.state = TaskState::Cancelled;
                t.finished_at = Some(now_s());
                t.answer = Some(value.clone());
                Ok(())
            })?
            .ok_or_else(|| NOT_WAITING.to_string())?;
        hub.broadcast_task(id, &ended);
        return Ok(());
    }
    // The card of a delegation has no runner behind it either: the owner's answer queues the task or ends it.
    if let Some(TaskAction::Delegation { .. }) = &task.action {
        attachments::discard_uploads(&hub.crew.store, id, images);
        return crate::crew::delegation::answer(hub, id, &task, &value, origin);
    }
    // Images only mean something on a card that can be retried.
    if !images.is_empty()
        && !matches!(
            task.action,
            Some(TaskAction::Refused { .. } | TaskAction::ProveUi { .. })
        )
    {
        attachments::discard_uploads(&hub.crew.store, id, images);
        return Err("only a refused or unproven task takes images with its answer".into());
    }
    // A card takes one answer, from a runner that is waiting for it: an answer nobody will read is an error, and
    // has none of the side effects below (a secret stored, an automation added, images kept). (#524)
    if !matches!(task.action, Some(TaskAction::ConnectGithub { .. }))
        && !hub.crew.action_waiting(task_id)
    {
        attachments::discard_uploads(&hub.crew.store, id, images);
        return Err(NOT_WAITING.into());
    }
    match &task.action {
        Some(TaskAction::ProvideSecret { name, .. }) => {
            let name = name.clone();
            // A card's secret is a lease like any other: the agent reads it with `atlas crew secret exec`.
            super::secrets::put(
                hub,
                &crate::crew::store::secrets::Owner::Crewmate(id.to_string()),
                &name,
                &value,
                (None, None, None),
            )
            .map_err(|e| format!("set_secret: {}", String::from(e)))?;
            deliver_action(hub, task_id, name)?;
        }
        Some(TaskAction::ConnectGithub { .. }) => {
            return Err("use crew_github_connect_resume for connect_github actions".into());
        }
        Some(TaskAction::Refused { .. } | TaskAction::ProveUi { .. }) => {
            let refused = |e: String| {
                attachments::discard_uploads(&hub.crew.store, id, images);
                Err(e)
            };
            if value != runner::REFUSAL_OVERRIDE && value != runner::REFUSAL_RETRY {
                return refused(format!(
                    "this card is answered with \"{}\" or \"{}\"",
                    runner::REFUSAL_OVERRIDE,
                    runner::REFUSAL_RETRY
                ));
            }
            if !images.is_empty() {
                // The owner's marked screenshot belongs to a new attempt: an override has nothing to
                // carry it. It is stored on the task before the answer is delivered, so the retry's
                // prompt (and the agent's work dir) has it.
                if value != runner::REFUSAL_RETRY {
                    return refused("images go with a retry, not with an override".into());
                }
                let incoming = match attachments::resolve(&hub.crew.store, id, images) {
                    Ok(v) => v,
                    Err(e) => return refused(e.into()),
                };
                attachments::discard_uploads(&hub.crew.store, id, images);
                let mut stored = task.clone();
                attachments::add(&hub.crew.store, id, &mut stored, &incoming, "")?;
                hub.crew
                    .store
                    .append_task(id, &stored)
                    .map_err(|e| format!("append_task: {e}"))?;
            }
            deliver_action(hub, task_id, value)?;
        }
        Some(TaskAction::UncertainCall { .. }) => {
            if value != crate::crew::journal::HAPPENED
                && value != crate::crew::journal::NOT_HAPPENED
            {
                return Err(format!(
                    "this card is answered with \"{}\" or \"{}\"",
                    crate::crew::journal::HAPPENED,
                    crate::crew::journal::NOT_HAPPENED
                ));
            }
            deliver_action(hub, task_id, value)?;
        }
        Some(TaskAction::UnattendedEngine { .. }) => {
            if value != runner::REFUSAL_RETRY {
                return Err(format!(
                    "this card is answered with \"{}\"",
                    runner::REFUSAL_RETRY
                ));
            }
            deliver_action(hub, task_id, value)?;
        }
        // Every account of the engine is at its plan limit (`runner::accounts`): the task tries them again now, or ends.
        Some(TaskAction::EngineLimit { .. }) => {
            if value != runner::accounts::RETRY && value != runner::accounts::STOP {
                return Err(format!(
                    "this card is answered with \"{}\" or \"{}\"",
                    runner::accounts::RETRY,
                    runner::accounts::STOP
                ));
            }
            deliver_action(hub, task_id, value)?;
        }
        Some(TaskAction::Budget { .. }) => match value.as_str() {
            // The raise wakes this task and every other of the crewmate parked on a budget card (`budget::raise`).
            budget::RAISE => {
                budget::raise(
                    hub,
                    id,
                    budget::now(),
                    &crate::crew::actor::Actor::of(hub, origin),
                    origin,
                );
            }
            budget::STOP => deliver_action(hub, task_id, value)?,
            _ => {
                return Err(format!(
                    "this card is answered with \"{}\" or \"{}\"",
                    budget::RAISE,
                    budget::STOP
                ));
            }
        },
        Some(TaskAction::AddTrigger {
            trigger: trigger_kind,
            prompt: trigger_prompt,
            ..
        }) => {
            if value == "add" {
                add_automation(hub, id, trigger_kind, trigger_prompt, task.tz.as_ref())
                    .map_err(String::from)?;
            }
            deliver_action(hub, task_id, value)?;
        }
        _ => deliver_action(hub, task_id, value)?,
    }
    Ok(())
}

/// Add the automation an agent proposed (`add_trigger`) to crewmate `id`: the owner said "add", or its task is in Bypass.
/// `tz`: the zone of the task that proposed it.
pub(crate) fn add_automation(
    hub: &Hub,
    id: &str,
    kind: &crate::crew::store::TriggerKind,
    prompt: &str,
    tz: Option<&String>,
) -> Result<(), Failure> {
    // Load fresh crewmate to avoid overwriting concurrent changes.
    let mut fresh = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|e| format!("load_crewmate: {e}"))?;
    let mut new_trigger = Trigger {
        id: paths::new_id(),
        kind: kind.clone(),
        enabled: true,
        prompt: prompt.to_string(),
        last_fired: Some(now_s()), // baseline: next fire at real schedule time
        tz: tz.cloned(),
        next_fire: None,
        session: None,
        gate: Default::default(),
    };
    // A proposed watch of one pull request gets the limits and the conversation of the switch.
    if let crate::crew::store::TriggerKind::Github {
        repo, pr: Some(n), ..
    } = kind
    {
        let watch: Trigger =
            serde_json::from_value(crate::crew::merge_ready::watch_trigger(repo, *n))
                .map_err(|e| e.to_string())?;
        new_trigger.gate = watch.gate;
        new_trigger.session = crate::crew::merge_ready::session_for(&fresh);
        crate::crew::merge_ready::adopt_subject(hub, id, repo, *n);
    }
    triggers::validate_trigger(&new_trigger)?;
    // A GitHub automation names a repository of the crewmate's group (#806).
    if let Some(g) = hub.crew.store.group_of_crewmate(id)
        && let Some(outside) = g.outside(None, std::slice::from_ref(&new_trigger))
    {
        return Err(super::groups::project_outside(&g, &outside).into());
    }
    fresh.triggers.push(new_trigger);
    hub.crew
        .store
        .save_crewmate(&fresh)
        .map_err(|e| format!("save_crewmate: {e}"))?;
    hub.broadcast(events::crewmate_updated(id));
    Ok(())
}

/// The one answer of the card of a dropped start (`TaskAction::Dropped`).
const DROPPED_DISMISS: &str = "dismiss";

/// What a client is told when it answers a card that no runner waits on any more.
const NOT_WAITING: &str =
    "this task is not waiting for an answer (it already got one, or it ended)";

/// Hand the answer to the runner waiting for it; it is an error when none took it (an answer dropped silently left
/// the owner believing it had been read).
fn deliver_action(hub: &Hub, task_id: &str, value: String) -> Result<(), String> {
    if hub.crew.answer_action(task_id, value) {
        Ok(())
    } else {
        Err(NOT_WAITING.into())
    }
}

/// `CrewmateUsage`
pub(crate) fn usage(hub: &Hub, id: Option<String>, since: Option<u64>) -> Result<Value, Failure> {
    let (records, over) = hub
        .crew
        .store
        .read_usage_over(id.as_deref(), since.unwrap_or(0));
    // Never a smaller sum passed off as the whole one.
    match over {
        Some(refusal) => Err(refusal.into()),
        None => Ok(json!({ "records": records })),
    }
}
