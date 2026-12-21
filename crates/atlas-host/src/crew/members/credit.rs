//! Who steered a task, and who is credited for it on a pull request (#1254).
//!
//! A task made by a member records its `creator` where it is made (`handlers::tasks::send_task`). The people whose words
//! steered it are `Task::steered_by`: its creator, whoever answered a question the agent asked or a card that gave it
//! something to work with (a choice, a text), and everyone who steered the task it follows up. Approving a call is
//! not steering: the approver's name is in the audit, not on the commit.
//!
//! `Co-authored-by` extends what a GitHub event already does (`ATLAS_CO_AUTHOR`, `github::app::hooks`): one trailer for each
//! of those people who linked a GitHub identity, added by the `commit-msg` hook of the agent's own git. Someone who did not link
//! one gets no trailer, and the task says so (the agent is told, the audit has a line).

use serde_json::json;

use crate::crew::actor::{Actor, Kind};
use crate::crew::author::Author;
use crate::crew::github::app::env::co_author;
use crate::crew::store::Task;
use crate::server::Hub;

/// The trailers of a task and the people left without one.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Credit {
    /// `login <id+login@users.noreply.github.com>`, one per credited member, in the order they steered the task.
    pub trailers: Vec<String>,
    /// The members (id, name) who steered it with no GitHub identity linked.
    pub missing: Vec<(String, String)>,
}

/// Record the person behind `origin` among the ones who steered task `task_id` of `crewmate_id`: nothing on a server with no
/// members, and nothing for a channel that is not a person (a crewmate, the clock).
pub fn steer(hub: &Hub, crewmate_id: &str, task_id: &str, origin: &str) {
    if !hub.crew.members.active() {
        return;
    }
    let actor = Actor::of(hub, origin);
    if actor.kind != Kind::Person {
        return;
    }
    let store = &hub.crew.store;
    if store
        .task(crewmate_id, task_id)
        .is_none_or(|t| t.steered_by.contains(&actor.id))
    {
        return;
    }
    // Under the task log's lock: the runner's copy of the task cannot take it back (`TaskLog::push_task`).
    let _ = store.update_task(crewmate_id, task_id, |t| {
        if !t.steered_by.contains(&actor.id) {
            t.steered_by.push(actor.id.clone());
        }
        Ok(())
    });
}

/// Name who made `task` before it is stored: on a server with members its `creator` and first `steered_by`, plus the people who
/// steered the task it follows up. Nothing on a server without members, and nothing for a sender that is not a person.
pub(crate) fn made(hub: &Hub, task: &mut Task, crewmate_id: &str, origin: &str) {
    if !hub.crew.members.active() {
        return;
    }
    let actor = Actor::of(hub, origin);
    if actor.kind != Kind::Person {
        return;
    }
    task.steered_by.push(actor.id.clone());
    task.creator = Some(actor);
    task.author = Some(Author::member(hub, origin));
    let earlier = task
        .follow_up_of
        .as_deref()
        .and_then(|e| hub.crew.store.task(crewmate_id, e));
    for id in earlier.into_iter().flat_map(|t| t.steered_by) {
        if !task.steered_by.contains(&id) {
            task.steered_by.push(id);
        }
    }
}

/// A card or a question of `task_id` was answered by the person behind `origin`: on a server with members the audit says who
/// (`card_answered`, `ask_answered`), and when the answer is something the agent works from (`steers`: a choice, a text) they
/// are among the people who steered the task. `by` is an end user who answered through an app (#1317): the audit names them, and
/// they never steer, so nobody is credited on the commits for an answer the person behind the app's token did not give.
pub(crate) fn answered(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    card: &str,
    origin: &str,
    steers: bool,
    by: Option<&crate::crew::routing::Answered>,
) {
    if !hub.crew.members.active() {
        return;
    }
    let end_user = by.filter(|a| a.is_end_user());
    let actor = match end_user {
        Some(a) => Actor::end_user(a, origin),
        None => Actor::of(hub, origin),
    };
    hub.crew.audit.record(
        Some(crewmate_id),
        if card == "ask" {
            "ask_answered"
        } else {
            "card_answered"
        },
        json!({"task_id": task_id, "card": card, "actor": actor.to_value()}),
    );
    if steers && end_user.is_none() {
        steer(hub, crewmate_id, task_id, origin);
    }
}

/// The trailers of `task` and the members it leaves out. A member removed since has no record to take an identity from.
pub fn credit(hub: &Hub, task: &Task) -> Credit {
    let mut out = Credit::default();
    for id in &task.steered_by {
        let Some(member) = hub.crew.members.get(id) else {
            continue;
        };
        match member.github {
            Some(g) => {
                let trailer = co_author(&g.login, g.id);
                if !out.trailers.contains(&trailer) {
                    out.trailers.push(trailer);
                }
            }
            None => out.missing.push((member.id, member.name)),
        }
    }
    out
}

/// Say once, in the audit, that the members of `credit.missing` steered `task` and get no trailer.
pub fn note_missing(hub: &Hub, crewmate_id: &str, task: &Task, credit: &Credit) {
    let new: Vec<&str> = {
        let mut seen = hub.crew.members.reported.lock();
        if seen.len() > 4096 {
            seen.clear();
        }
        credit
            .missing
            .iter()
            .filter(|(id, _)| seen.insert((task.id.clone(), id.clone())))
            .map(|(id, _)| id.as_str())
            .collect()
    };
    if new.is_empty() {
        return;
    }
    hub.crew.audit.record(
        Some(crewmate_id),
        "co_author_skipped",
        json!({"task_id": task.id, "members": new, "reason": "no_github_identity"}),
    );
}
