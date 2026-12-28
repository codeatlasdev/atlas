//! Delegation through hostd (#694, W2, ADR 0002): a crewmate hands work to another, waits for the result and reads the
//! status of what it asked. A delegation is a **task**, not a message: it has a durable record, a queue, a slot, an
//! audit trail and a card on the board like any other.
//!
//! The delegating agent is untrusted (it may be prompt-injected), and so is the reply that comes back. Everything here
//! is built so that neither can widen what anyone may do:
//!
//! | rule | where |
//! |---|---|
//! | **who may delegate to whom** is the owner's: the `delegation` section of the crew's policy file ([`crate::crew::policy::delegation`]), default **hold** (a card per delegation, `allow` per pair, `deny` per pair) | [`route`] |
//! | **depth** at most [`MAX_DEPTH`]: a task derived through 3 delegations cannot delegate again (`delegation_refused {reason: "depth"}`) | [`route`] |
//! | **cycles**: a crewmate already in the chain of the delegating task, or the delegating crewmate itself, is refused (`reason: "cycle"`): A to B to A stops after one round | [`route`] |
//! | **taint**: a task derived from text a stranger can write is tainted, and so is every delegation it makes; a tainted task runs under the `no_auto` rail (every call held for a person) | [`route`] |
//! | **budget**: the child's tokens, cost and wall time are a **carve** of what the parent has left today, capped by the optional `budget` argument | [`carve`] |
//! | **policy and mode**: the child runs under the stricter of its own and its ancestors', as a **copy** made when it is created (`run.inherited`). Their `deny` and `hold` rules bind it, an `allow` of theirs grants it nothing, and it takes the narrowest permission mode of the lineage. An engine that cannot ask is held for the owner when the lineage is narrower than it runs | [`lineage`] |
//! | **text**: the objective, the context and the paths go to the recipient as quoted data from an agent; the child's reply goes back to the parent the same way | [`text`] |
//! | **rate**: at most `max_per_hour` delegations per crewmate (20), the queue cap of the recipient; one call per delegator at a time ([`book`]) | [`route`] |
//! | **secrets**: text going from one crewmate to the other has its author's secrets taken out | [`route`], [`text`] |
//! | **identity**: a recipient is addressed by id; a task inherits the worst of its crewmate's running tasks | [`route`], [`lineage`] |
//!
//! # The flow
//!
//! `delegate` (the MCP tool of the crew's atlas server, `POST /crew/<id>/delegate`) checks all of the above and hands the
//! child to [`crate::crew::triggers::gate::gate_delegation`], the one gate in front of every start. The child is a `Task`
//! with `source: "delegation"`, `started_by: delegated`, `run.parent = {crewmate, task}`, `run.depth = parent + 1`, the
//! parent's taint, a `run.budget` carve and `chain` = the crewmates before it. With no `allow` rule it is a card
//! ([`TaskAction::Delegation`](crate::crew::store::TaskAction::Delegation)) and **nothing runs** until the owner answers
//! `allow` (the task is queued) or `deny` (it is cancelled with `error_code: crew.delegation.refused`, outcome
//! `refused`): see [`decide`].
//!
//! With `wait: true` the parent records `run.waiting_on = {kind: "child", ref: <child task id>}` and is told to end its
//! turn. When the turn ends the runner does not settle the task: it gives its slot back, waits for the child to end
//! (`runner::delegated`) and takes a **second turn** whose prompt carries the child's outcome (`done`, `failed`,
//! `cancelled` or `refused`) and its reply as quoted data ([`text::follow_up`]). The wait survives a restart: the child
//! is a task of its own. Without `wait` the tool returns the child's task id at once and the parent polls `task_status`.
//!
//! `task_status {task}` answers for a task the caller started (a child of its own) or its own; `my_tasks {limit}` lists
//! the caller's delegations. Both quote another crewmate's reply as untrusted.
//!
//! # What this does not widen
//!
//! * **Egress** (A4) is the **recipient's**: a child uses the recipient's network access, and the parent's allowed hosts are
//!   not carried to it (nor does the delegation narrow the recipient's). The parent's policy **rules** are (they are about
//!   what a call is, not where the process runs). To keep a crewmate from reaching what another can, deny the pair.
//! * **Identity.** Rules by crewmate id mean something only where crewmates run as their own Linux users: without isolation
//!   every crewmate holds the global hook token and can call hostd as another.
//! * **Terminal agents** have no MCP tools: only a crewmate with an `engine` can delegate with `wait`; a terminal crewmate
//!   can still be the recipient. It records no usage, so only its wall time is limited and nothing it spends is charged to
//!   the parent; and the first turn of any child runs before its carve is checked.
//! * `crewmate_task` from a `crewmate:<id>` connection (an `atlas` run inside an agent) is refused: it carried none of
//!   the checks above.

mod book;
pub(crate) mod carve;
mod decide;
pub(crate) mod lineage;
mod request;
mod route;
pub(crate) mod text;
mod tools;
mod wakes;

pub(crate) use book::Book;
pub(crate) use decide::{ALLOW, DENY, answer, cancel_card};
pub(crate) use route::{child_ended, delegate, my_tasks, task_status};
pub(crate) use tools::tool_schemas;
pub(crate) use wakes::Wakes;

use serde_json::{Value, json};

use crate::crew::store::{Task, TaskState};
use crate::server::Hub;

/// `Task::source` of a delegated task.
pub(crate) const SOURCE: &str = "delegation";
/// Delegations deep a task may be: a task of depth 3 cannot delegate (its child would be depth 4).
pub(crate) const MAX_DEPTH: u32 = 3;
/// What a `crewmate_task` from a `crewmate:<id>` connection is told.
pub(crate) const NOT_FROM_A_CREWMATE: &str = "a crewmate hands work to another with the delegate tool of the atlas MCP server: hostd applies the delegation policy, the depth limit and the budget there. crewmate_task is for the owner";
/// `Task::error_code` of a delegation the owner denied.
pub(crate) const CODE_REFUSED: &str = "crew.delegation.refused";
/// The `code` of the card.
pub(crate) const CODE_HOLD: &str = "crew.delegation.hold";

/// The first line of the objective a delegated task's `prompt` quotes ([`text::child_prompt`]): what its row in the chat
/// of the task that delegated it is called.
pub(crate) fn title_of(prompt: &str) -> Option<&str> {
    prompt.lines().find_map(|l| l.strip_prefix("> "))
}

/// How a task ended, as the delegating agent reads it: `done`, `failed`, `cancelled`, or `refused` (the owner denied the
/// delegation); `None` while it is not over.
pub(crate) fn outcome_of(task: &Task) -> Option<&'static str> {
    match task.state {
        TaskState::Done => Some("done"),
        TaskState::Failed => Some("failed"),
        TaskState::Cancelled if task.error_code.as_deref() == Some(CODE_REFUSED) => Some("refused"),
        TaskState::Cancelled => Some("cancelled"),
        TaskState::Queued | TaskState::Running | TaskState::WaitingAction => None,
    }
}

/// `task_id` of `crewmate_id` is about to read what `child` said. When the child is untrusted (it descends from a stranger's
/// text) the reader is from now on: its taint and `no_auto` are set, in the log and on `task` when it is the runner's own
/// copy, so the rail holds the rest of its calls. A reader that already is tainted keeps its own taint.
pub(crate) fn taint_reader(hub: &Hub, crewmate_id: &str, task_id: &str, child: &Task) {
    let Some(taint) = child.taint().filter(|_| child.untrusted()) else {
        return;
    };
    let marked = hub.crew.store.update_task(crewmate_id, task_id, |t| {
        if t.run.taint.is_none() {
            t.run.taint = Some(taint.clone());
        }
        t.no_auto = true;
        Ok(())
    });
    if let Ok(Some((t, ()))) = marked {
        hub.broadcast(crate::crew::events::task(crewmate_id, Some(&t)));
    }
}

/// The task `id` and the crewmate it belongs to, wherever it is on this server.
pub(crate) fn find_task(hub: &Hub, id: &str) -> Option<(String, Task)> {
    hub.crew
        .store
        .list_crewmates()
        .into_iter()
        .find_map(|c| hub.crew.store.task(&c.id, id).map(|t| (c.id, t)))
}

/// The tasks a delegation of `crewmate_id` made (any state), newest first: read from the delegator's index
/// ([`Book::children`]), so a busy recipient's older tasks are not missed.
pub(crate) fn children_of(hub: &Hub, crewmate_id: &str) -> Vec<(String, Task)> {
    let store = &hub.crew.store;
    let mut out: Vec<(String, Task)> = hub
        .crew
        .delegation_book
        .children(store, crewmate_id)
        .into_iter()
        .filter_map(|(owner, id)| store.task(&owner, &id).map(|t| (owner, t)))
        .collect();
    out.sort_by_key(|(_, t)| std::cmp::Reverse(t.ts));
    out
}

/// A delegation that was not made, and why. `reason` is the stable word the audit and the agent read.
#[derive(Debug)]
pub(crate) enum Refusal {
    /// The recipient is unknown or ambiguous.
    Recipient(String),
    /// The recipient takes no work now: archived, paused, or held by its group or the server.
    Unavailable(String),
    Depth {
        depth: u32,
    },
    Cycle {
        chain: Vec<String>,
    },
    /// The delegation policy denies the pair.
    Policy {
        rule: Option<String>,
        reason: String,
    },
    Rate {
        max: u32,
    },
    /// The parent has nothing left to carve, or the recipient used up a daily limit.
    Budget {
        who: &'static str,
        limit: String,
    },
    /// The recipient's queue is full.
    QueueFull {
        cap: usize,
    },
    /// `wait` while the task already waits for a child.
    AlreadyWaiting {
        child: String,
    },
    /// `wait` from a crewmate that runs its agent in a terminal: it cannot be resumed with a second turn.
    NoEngine,
}

impl Refusal {
    /// The `reason` of the audit line.
    pub(crate) fn reason(&self) -> &'static str {
        match self {
            Refusal::Recipient(_) => "recipient",
            Refusal::Unavailable(_) => "unavailable",
            Refusal::Depth { .. } => "depth",
            Refusal::Cycle { .. } => "cycle",
            Refusal::Policy { .. } => "policy",
            Refusal::Rate { .. } => "rate",
            Refusal::Budget { .. } => "budget",
            Refusal::QueueFull { .. } => "queue_full",
            Refusal::AlreadyWaiting { .. } => "waiting",
            Refusal::NoEngine => "no_engine",
        }
    }

    /// What the agent reads.
    pub(crate) fn message(&self) -> String {
        match self {
            Refusal::Recipient(m) | Refusal::Unavailable(m) => m.clone(),
            Refusal::Depth { depth } => format!(
                "delegation refused (depth): this task is already {depth} delegation(s) deep and at most {MAX_DEPTH} are allowed. Do the work yourself, or report back to the task that delegated it."
            ),
            Refusal::Cycle { chain } => format!(
                "delegation refused (cycle): that crewmate is already in the chain that led to this task ({}). Work that comes back to the crewmate that handed it over cannot be handed over again.",
                chain.join(" -> ")
            ),
            Refusal::Policy { reason, .. } => format!(
                "delegation refused (policy): {}. This is a rule, not a glitch: do not retry it.",
                reason.trim_end_matches('.')
            ),
            Refusal::Rate { max } => format!(
                "delegation refused (rate): you already made {max} delegations in the last hour, which is the limit. Wait, or do the work yourself."
            ),
            Refusal::Budget { who, limit } => match *who {
                "parent" => format!(
                    "delegation refused (budget): nothing is left of your {limit} today to give the task. Do the work yourself or stop."
                ),
                _ => format!(
                    "delegation refused (budget): the recipient has used up its {limit} for today."
                ),
            },
            Refusal::QueueFull { cap } => format!(
                "delegation refused (queue_full): the recipient already has {cap} tasks waiting. Try later, or ask another crewmate."
            ),
            Refusal::AlreadyWaiting { child } => format!(
                "delegation refused (waiting): this task already waits for task {child}. End your turn to be resumed with its result, or delegate without `wait`."
            ),
            Refusal::NoEngine => "delegation refused (no_engine): `wait` needs a crewmate whose agent can be resumed with a second turn (an engine); delegate without `wait` and poll task_status.".to_string(),
        }
    }

    /// The fields the audit line adds to `{from_task, to, reason}`.
    fn fields(&self) -> Value {
        match self {
            Refusal::Depth { depth } => json!({"depth": depth, "max_depth": MAX_DEPTH}),
            Refusal::Cycle { chain } => json!({"chain": chain}),
            Refusal::Policy { rule, .. } => json!({"rule": rule}),
            Refusal::Rate { max } => json!({"max_per_hour": max}),
            Refusal::Budget { who, limit } => json!({"who": who, "limit": limit}),
            Refusal::QueueFull { cap } => json!({"cap": cap}),
            Refusal::AlreadyWaiting { child } => json!({"child": child}),
            Refusal::Recipient(_) | Refusal::Unavailable(_) | Refusal::NoEngine => json!({}),
        }
    }

    /// `delegation_refused {from_task, to, reason, ..}` on the delegating crewmate's audit.
    pub(crate) fn audit(&self, hub: &Hub, from: &str, from_task: &str, to: &str) {
        let mut f = json!({"from_task": from_task, "to": to, "reason": self.reason()});
        if let (Some(m), Value::Object(extra)) = (f.as_object_mut(), self.fields()) {
            m.extend(extra);
        }
        hub.crew.audit.record(Some(from), "delegation_refused", f);
    }
}
