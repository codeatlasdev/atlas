//! What needs a person, across every crewmate (N2 of the crew roadmap, #696): `crew_attention`, and a push when it
//! changes.
//!
//! The list is derived on every read from what hostd already holds, never stored (so it cannot disagree with it): the
//! calls held for a person (`agents::pending_approvals`), the tasks parked on a card (any `TaskAction`), the questions
//! an agent waits on (`ask_user`), and the tasks that failed. An entry is gone the moment it is answered, because what
//! it was made from is.
//!
//! ```text
//! {"id":"card:t7","kind":"card","action_kind":"choose","crewmate_id":"c1","crewmate_name":"Gerente","task_id":"t7",
//!  "since":1700000000,"age_s":42,"answer":{"via":"crewmate_action_answer","values":["staging","production"]}}
//! ```
//!
//! * `kind`: `approval` (a held call: `tool`, and `answer.req` for `agent_approve`), `question` (`ask_user`), `card`
//!   (a parked task: `action_kind` is the card's `kind`), `budget` (the card of a budget stop) or `failed` (`error_code`
//!   when hostd ended the task for a reason a client words itself).
//! * `answer` says what answering means: the command (`via`) and the `values` it takes, or `input` (`text`, `secret`)
//!   for a free answer. A failed task is answered by sending the crewmate another task (`via: crewmate_task`): it is
//!   listed until the crewmate has a newer task or the owner dismisses it (`crew_attention_dismiss`), for seven days
//!   at most.
//! * `for_end_user` (a `card` of kind `choose` or `input`, #1394): the end user of an app (`{kind: "end_user", id, name, via}`) the
//!   question is to. Only they answer it: a client shows the entry read-only, whoever it is `for`.
//! * `since` and `age_s` (unix seconds, and seconds so far by hostd's own clock): a held call has waited since it was
//!   held, a failure since it ended, anything else since hostd first listed it (a restart starts that count again).
//!   The list is oldest first.
//! * Never what a held call is for: an `approval` entry names the tool and the request, and the call itself is
//!   `agent_approval`'s (scope `approve`). A card's question or a task's text is the task's (`crewmate_tasks`).
//!
//! A `crew_attention {count}` push, to a connection that asked for `crew_run_events`, says the list changed: it comes
//! from [`Attention::poke`], which [`Hub::broadcast`](crate::server::Hub::broadcast) calls for the pushes that can move
//! the list, and which looks again once a moment has passed with none (a task is broadcast many times a second).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};

use super::store::{Crewmate, Status, Task, TaskAction, TaskState};
use super::{events, pane};
use crate::agents::hook_server::CREWMATE_DECISION_WAIT;
use crate::protocol::PUSH_RUN_EVENTS;
use crate::server::Hub;

/// How many of a crewmate's newest tasks are looked at.
const SCAN: usize = 50;
/// A failed task stays listed this long when the crewmate gets no newer task (seconds).
const FAILED_FOR_S: u64 = 7 * 24 * 3600;
/// How long after a push that can move the list the list is read again.
const SETTLE: Duration = Duration::from_millis(100);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[derive(Default)]
pub(crate) struct Attention {
    /// When hostd first listed each entry that has no time of its own, in unix milliseconds.
    first_seen: Mutex<HashMap<String, u64>>,
    /// The ids last pushed about, in list order.
    pushed: Mutex<Vec<String>>,
    /// A look is already waiting its moment.
    waiting: AtomicBool,
}

/// One entry before its age is known.
struct Item {
    id: String,
    /// When it began, when something other than hostd's first look knows.
    began_ms: Option<u64>,
    body: Map<String, Value>,
}

fn answer_via(via: &str, rest: Value) -> Value {
    let mut a = json!({ "via": via });
    if let (Some(m), Value::Object(r)) = (a.as_object_mut(), rest) {
        m.extend(r);
    }
    a
}

/// A card's `kind` and what answering it takes. **Exhaustive**: a new card is decided here, with the answer values
/// `answer_action_card` accepts for it.
fn card(action: &TaskAction) -> (&'static str, Value) {
    let act = |values: &[&str]| answer_via("crewmate_action_answer", json!({ "values": values }));
    let free = |input: &str| answer_via("crewmate_action_answer", json!({ "input": input }));
    match action {
        TaskAction::ConnectGithub { .. } => (
            "connect_github",
            answer_via("crew_github_connect_resume", json!({})),
        ),
        TaskAction::ProvideSecret { .. } => ("provide_secret", free("secret")),
        TaskAction::Input { .. } => ("input", free("text")),
        TaskAction::Choose { options, .. } => (
            "choose",
            answer_via("crewmate_action_answer", json!({ "values": options })),
        ),
        TaskAction::SignInEngine { .. } => ("sign_in_engine", act(&["done"])),
        TaskAction::AddTrigger { .. } => ("add_trigger", act(&["add", "skip"])),
        TaskAction::Refused { .. } => ("refused", act(&["retry", "override"])),
        TaskAction::Dropped { .. } => ("dropped", act(&["dismiss"])),
        TaskAction::ProveUi { .. } => ("prove_ui", act(&["retry", "override"])),
        TaskAction::UncertainCall { .. } => ("uncertain_call", act(&["happened", "not_happened"])),
        TaskAction::UnattendedEngine { .. } => ("unattended_engine", act(&["retry"])),
        TaskAction::Budget { .. } => ("budget", act(&["raise", "stop"])),
        TaskAction::EngineLimit { .. } => ("engine_limit", act(&["retry", "stop"])),
        // Another crewmate asked this one to work (#694): `allow` queues the task, `deny` cancels it.
        TaskAction::Delegation { .. } => ("delegation", act(&["allow", "deny"])),
        // A suspended call is listed once, as the held call it is (`held_calls`), and answered with `agent_approve`.
        TaskAction::Approval(c) => (
            "approval",
            answer_via(
                "agent_approve",
                json!({ "req": c.req, "values": ["allow", "deny"] }),
            ),
        ),
    }
}

impl Attention {
    /// The list, oldest first. Also keeps the first-seen times of the entries that have none of their own.
    pub(crate) fn list(&self, hub: &Hub) -> Vec<Value> {
        let now = now_ms();
        let pending = hub.agents.pending_approvals();
        let mut items: Vec<Item> = vec![];
        for c in hub.crew.store.list_crewmates() {
            if hub.crew.store.crewmate_status(&c.id) == Status::Archived {
                continue;
            }
            held_calls(hub, &c, &pending, &mut items);
            tasks_of(hub, &c, now / 1000, &mut items);
        }
        for (id, ts, body) in hub.crew.merge_ready.entries() {
            items.push(Item {
                id,
                began_ms: Some(ts * 1000),
                body,
            });
        }
        // On a server with members each entry says who asked for the work and whose it is to answer (#1316).
        if hub.crew.members.active() {
            for i in &mut items {
                whose(hub, i);
            }
        }
        let mut first = self.first_seen.lock();
        let live: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
        first.retain(|id, _| live.contains(id.as_str()));
        let mut dated: Vec<(u64, Item)> = items
            .into_iter()
            .map(|i| {
                let ms = i
                    .began_ms
                    .unwrap_or_else(|| *first.entry(i.id.clone()).or_insert(now));
                (ms.min(now), i)
            })
            .collect();
        drop(first);
        dated.sort_by(|a, b| (a.0, &a.1.id).cmp(&(b.0, &b.1.id)));
        dated
            .into_iter()
            .map(|(ms, mut i)| {
                i.body.insert("id".into(), json!(i.id));
                i.body.insert("since".into(), json!(ms / 1000));
                i.body
                    .insert("age_s".into(), json!(now.saturating_sub(ms) / 1000));
                Value::Object(i.body)
            })
            .collect()
    }

    /// A push that can move the list went by: look again once a moment has passed, and push when the list changed.
    pub(crate) fn poke(&self, hub: Arc<Hub>) {
        if self.waiting.swap(true, Ordering::SeqCst) {
            return;
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            self.waiting.store(false, Ordering::SeqCst);
            return;
        };
        rt.spawn(async move {
            tokio::time::sleep(SETTLE).await;
            // Before the look: a push that arrives while it runs asks for another.
            hub.crew.attention.waiting.store(false, Ordering::SeqCst);
            let _ = tokio::task::spawn_blocking(move || hub.crew.attention.settle(&hub)).await;
        });
    }

    pub(crate) fn settle(&self, hub: &Hub) {
        let list = self.list(hub);
        let count = list.iter().filter(|e| super::merge_ready::asks(e)).count();
        let mut ids: Vec<String> = list
            .iter()
            .filter_map(|e| e["id"].as_str().map(str::to_string))
            .collect();
        // A `merge_ready` entry keeps its id while its pull requests change.
        ids.push(hub.crew.merge_ready.revision());
        {
            let mut pushed = self.pushed.lock();
            if *pushed == ids {
                return;
            }
            pushed.clone_from(&ids);
        }
        hub.broadcast_cap(PUSH_RUN_EVENTS, events::attention(count));
    }
}

/// Say on `item` who asked for the task (`asked_by`, the task's author) and whose it is to answer (`for`, a member id): the member
/// a question is addressed to, else whoever made the task, else the owner (a task nobody made, or by someone who is gone). The
/// People screen and the chat filter **Mine** by it.
fn whose(hub: &Hub, item: &mut Item) {
    let (Some(crewmate), Some(task)) = (
        item.body.get("crewmate_id").and_then(Value::as_str),
        item.body.get("task_id").and_then(Value::as_str),
    ) else {
        return;
    };
    let Some(t) = hub.crew.store.task(crewmate, task) else {
        return;
    };
    // Merging is the owner's, whoever asked for the work.
    if item.id.starts_with("merge_ready:") {
        item.body.insert("for".into(), json!(super::members::OWNER));
        return;
    }
    let addressed = item
        .id
        .starts_with("question:")
        .then(|| t.ask.as_ref().and_then(|a| a.member.clone()))
        .flatten();
    let creator = t
        .creator
        .as_ref()
        .filter(|a| a.kind == super::actor::Kind::Person)
        .map(|a| a.id.clone());
    let owner = || super::members::OWNER.to_string();
    let target = addressed
        .into_iter()
        .chain(creator)
        .find(|id| hub.crew.members.get(id).is_some())
        .unwrap_or_else(owner);
    item.body.insert("for".into(), json!(target));
    if let Some(a) = &t.author {
        item.body.insert(
            "asked_by".into(),
            serde_json::to_value(a).unwrap_or_default(),
        );
    }
}

/// The calls held for a person that belong to `c`.
fn held_calls(hub: &Hub, c: &Crewmate, pending: &[Value], items: &mut Vec<Item>) {
    for ev in pending {
        let Some(pane_key) = ev["pane_key"].as_str() else {
            continue;
        };
        let Some(task) = pane::task_id(pane_key, &c.id) else {
            continue;
        };
        let Some(req) = ev["req"].as_str() else {
            continue;
        };
        let mut body = base("approval", c, task);
        if let Some(t) = hub.crew.store.task(&c.id, task) {
            unreached(&t, &mut body);
        }
        body.insert("tool".into(), ev["tool_name"].clone());
        body.insert(
            "answer".into(),
            answer_via(
                "agent_approve",
                json!({ "req": req, "values": ["allow", "deny"] }),
            ),
        );
        // It waits until `expires_at`, 30 minutes after it was held: that is when it was held.
        let began_ms = ev["created_at"].as_u64().map(|c| c * 1000).or_else(|| {
            ev["expires_at"]
                .as_u64()
                .map(|e| e.saturating_sub(CREWMATE_DECISION_WAIT.as_secs()) * 1000)
        });
        items.push(Item {
            id: format!("approval:{req}"),
            began_ms,
            body,
        });
    }
}

fn base(kind: &str, c: &Crewmate, task_id: &str) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("kind".into(), json!(kind));
    m.insert("crewmate_id".into(), json!(c.id));
    m.insert("crewmate_name".into(), json!(c.name));
    m.insert("task_id".into(), json!(task_id));
    m
}

/// The parked tasks, open questions and failure of `c`'s newest tasks.
fn tasks_of(hub: &Hub, c: &Crewmate, now_s: u64, items: &mut Vec<Item>) {
    for (i, t) in hub.crew.store.read_tasks(&c.id, SCAN).iter().enumerate() {
        match (&t.state, &t.action) {
            // Listed with the held calls, once.
            (TaskState::WaitingAction, Some(TaskAction::Approval(_))) => {}
            (TaskState::WaitingAction, Some(action)) => {
                let (action_kind, answer) = card(action);
                let kind = if matches!(action, TaskAction::Budget { .. }) {
                    "budget"
                } else {
                    "card"
                };
                let mut body = base(kind, c, &t.id);
                body.insert("action_kind".into(), json!(action_kind));
                body.insert("answer".into(), answer);
                unreached(t, &mut body);
                // A question to an end user: members read it, they do not answer it (#1394).
                if let Some(who) = t.end_user_card() {
                    body.insert(
                        "for_end_user".into(),
                        serde_json::to_value(who).unwrap_or_default(),
                    );
                }
                items.push(Item {
                    id: format!("card:{}", t.id),
                    began_ms: None,
                    body,
                });
            }
            (TaskState::Failed, _) if i == 0 && !t.acknowledged => {
                // A newer task of the crewmate is the owner moving on; an old failure is no longer news.
                let ended = t.finished_at.unwrap_or(t.ts);
                if now_s.saturating_sub(ended) <= FAILED_FOR_S {
                    items.push(failed(c, t, ended));
                }
            }
            _ => {}
        }
        if !matches!(
            t.state,
            TaskState::Done | TaskState::Failed | TaskState::Cancelled
        ) {
            for need in &t.needs {
                let mut body = base("needs", c, &t.id);
                body.insert("need".into(), json!(need));
                body.insert(
                    "answer".into(),
                    answer_via("crew_task_unblock", json!({ "values": ["retry", "skip"] })),
                );
                items.push(Item {
                    id: format!("needs:{}:{}", t.id, need.what),
                    began_ms: Some(need.at * 1000),
                    body,
                });
            }
        }
        if let Some(ask) = t.ask.as_ref().filter(|a| a.answered.is_none())
            && hub.crew.ask_waiting(&ask.id)
        {
            let keys: Vec<&String> = ask.options.iter().map(|o| &o.key).collect();
            let mut rest = json!({ "ask_id": ask.id, "values": keys });
            if ask.allow_text {
                rest["input"] = json!("text");
            }
            let mut body = base("question", c, &t.id);
            unreached(t, &mut body);
            body.insert("answer".into(), answer_via("crewmate_answer", rest));
            items.push(Item {
                id: format!("question:{}", ask.id),
                began_ms: None,
                body,
            });
        }
    }
}

/// A decision whose message did not arrive: whoever is looking now should know the person was not reached.
fn unreached(t: &Task, body: &mut Map<String, Value>) {
    let lost: Vec<_> = t
        .deliveries
        .iter()
        .filter(|d| d.state == crate::crew::delivery::DeliveryState::Failed)
        .collect();
    if !lost.is_empty() {
        body.insert("unreached".into(), json!(lost));
    }
}

fn failed(c: &Crewmate, t: &Task, ended: u64) -> Item {
    let mut body = base("failed", c, &t.id);
    if let Some(code) = &t.error_code {
        body.insert("error_code".into(), json!(code));
    }
    if let Some(ended) = &t.ended_because {
        body.insert("ended_because".into(), json!(ended));
    }
    body.insert("answer".into(), answer_via("crewmate_task", json!({})));
    Item {
        id: format!("failed:{}", t.id),
        began_ms: Some(ended * 1000),
        body,
    }
}

/// `CrewAttention`.
pub(crate) fn read(hub: &Hub) -> Value {
    hub.crew.merge_ready.kick_if_stale(hub);
    json!({ "entries": hub.crew.attention.list(hub) })
}
