//! The events the chat reads beyond the steps of a run (`message`, `reasoning`, `child`, `notice`, `context`, and the
//! `parent` of a sub-agent's call): what hostd keeps to number them, and the one place each engine report becomes one.
//!
//! A settled message is **held** until something else happens to the task: only then is it known whether it was the
//! turn's answer (`last`). Any other event of the task sends it first, so the order of the feed is the order things
//! happened in.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use serde_json::Value;

use super::{ChildKind, ChildTask, ItemState, MAX_TEXT, RunEvent, State};
use crate::crew::engine::{TextEvent, ToolEvent};
use crate::crew::store::{Task, TaskState};
use crate::server::Hub;

/// The longest a child's name, title and a notice's parameter are, in characters.
const MAX_NAME: usize = 80;
const MAX_TITLE: usize = 160;

/// What one task's run has open.
#[derive(Default)]
pub(super) struct Open {
    /// A settled message not sent yet (`last` is decided when it goes).
    message: Option<(String, RunEvent)>,
    /// The thought in progress: its id and when it began.
    thinking: Option<(String, Instant)>,
    /// The calls started and not ended, newest last.
    pub(super) running: Vec<String>,
    /// The hashes of the pictures already said; `None` until read from the task's stored events.
    pub(super) pictures: Option<BTreeSet<String>>,
    /// The call each sub-agent's call runs inside.
    parents: BTreeMap<String, String>,
    /// Each child as last said: the same state again is not an event, and a later one keeps what it does not repeat.
    children: BTreeMap<String, RunEvent>,
}

impl Open {
    pub(super) fn take_message(&mut self) -> Option<(String, RunEvent)> {
        self.message.take()
    }

    /// Put on a call's event the call it runs inside.
    pub(super) fn adopt(&mut self, event: &mut RunEvent) {
        match event {
            RunEvent::ToolStarted { call_id, .. } => self.running.push(call_id.clone()),
            RunEvent::ToolEnded { call_id, .. } => self.running.retain(|c| c != call_id),
            _ => {}
        }
        match event {
            RunEvent::ToolStarted {
                call_id, parent, ..
            }
            | RunEvent::ToolEnded {
                call_id, parent, ..
            } if parent.is_none() => *parent = self.parents.get(call_id).cloned(),
            RunEvent::Picture {
                call_id: Some(call),
                parent,
                ..
            } => *parent = self.parents.get(call).cloned(),
            _ => {}
        }
    }
}

/// `text` without the secrets of `crewmate_id`, one line, at most `max` characters.
fn clean(hub: &Hub, crewmate_id: &str, text: &str, max: usize) -> Option<String> {
    let one: String = hub
        .crew
        .audit
        .scrubbed_full(crewmate_id, text)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let one: String = one.trim().chars().take(max).collect();
    (!one.is_empty()).then_some(one)
}

/// The verb and, when it is not the call's summary, the object of a call of `tool` with `input`: what the chat's live row
/// says without knowing an engine's tool names.
pub(crate) fn doing(tool: &str, input: &Value) -> (Option<&'static str>, Option<Value>) {
    let verb = match tool.strip_prefix("mcp__atlas__").unwrap_or(tool) {
        "Read" | "read" | "NotebookRead" | "view_image" => "read",
        "Edit" | "MultiEdit" | "NotebookEdit" | "edit" | "apply_patch" | "patch" => "edit",
        "Write" | "write" => "write",
        "Bash" | "bash" | "shell" | "exec" => "run",
        "Grep" | "grep" | "Glob" | "glob" | "WebSearch" | "web_search" => "search",
        "WebFetch" | "webfetch" => "fetch",
        "browser" | "capture" | "prove_ui" => "browse",
        "Task" | "Agent" | "task" | "delegate" => "delegate",
        "TodoWrite" | "todowrite" | "todo" | "update_plan" => "plan",
        _ => return (None, None),
    };
    let of = |keys: &[&str]| keys.iter().find_map(|k| input[*k].as_str());
    let object = match verb {
        "search" => of(&["pattern", "query"]),
        "browse" => of(&["url", "route"]),
        _ => None,
    };
    (
        Some(verb),
        object.map(|o| serde_json::json!({ "query": o })),
    )
}

/// A child as its source knows it.
pub(crate) struct Child<'a> {
    pub id: &'a str,
    pub parent: Option<&'a str>,
    pub kind: ChildKind,
    pub name: &'a str,
    pub title: Option<&'a str>,
    pub agent: Option<&'a str>,
    pub task: Option<ChildTask>,
    pub state: ItemState,
    pub result: Option<&'a str>,
}

impl super::RunLog {
    pub(super) fn open<R>(&self, task_id: &str, f: impl FnOnce(&mut Open) -> R) -> R {
        let mut st = self.state.lock();
        f(st.open.entry(task_id.to_string()).or_default())
    }

    /// What an engine says of the reply it writes: streamed (`crew::stream`), and, once a message ends, held until the
    /// next thing that happens.
    pub(crate) fn text(&self, hub: &Hub, crewmate_id: &str, task_id: &str, ev: TextEvent<'_>) {
        match ev {
            TextEvent::Delta(t) => hub.crew.streams.delta(hub, crewmate_id, task_id, t),
            TextEvent::End => self.message_ended(hub, crewmate_id, task_id),
        }
    }

    fn message_ended(&self, hub: &Hub, crewmate_id: &str, task_id: &str) {
        let Some(m) = hub.crew.streams.end(hub, crewmate_id, task_id) else {
            return;
        };
        let event = RunEvent::Message {
            id: m.id,
            truncated: m.truncated || m.text.chars().nth(MAX_TEXT).is_some(),
            text: m.text.chars().take(MAX_TEXT).collect(),
            last: false,
            parent: None,
        };
        // The one held before this one was not the answer.
        self.flush(hub, task_id, false);
        self.open(task_id, |o| {
            o.message = Some((crewmate_id.to_string(), event))
        });
    }

    /// Send the message held for `task`, `last` when the turn ended with it.
    fn flush(&self, hub: &Hub, task_id: &str, last: bool) {
        let held = self.open(task_id, Open::take_message);
        if let Some((crewmate_id, mut event)) = held {
            if let RunEvent::Message { last: l, .. } = &mut event {
                *l = last;
            }
            self.emit(hub, &crewmate_id, task_id, event);
        }
    }

    /// The turn of `task` ended: a message and a thought left open are closed and the held message goes, as the answer
    /// when `answered`.
    pub(crate) fn turn_ended(&self, hub: &Hub, crewmate_id: &str, task_id: &str, answered: bool) {
        self.message_ended(hub, crewmate_id, task_id);
        self.reasoning(hub, crewmate_id, task_id, true);
        self.abandon_children(hub, crewmate_id, task_id);
        self.flush(hub, task_id, answered);
    }

    fn reasoning(&self, hub: &Hub, crewmate_id: &str, task_id: &str, done: bool) {
        let event = self.open(task_id, |o| match (done, o.thinking.take()) {
            (true, Some((id, since))) => Some(RunEvent::Reasoning {
                id,
                done,
                ms: Some(since.elapsed().as_millis() as u64),
            }),
            (false, None) => {
                let id = crate::paths::new_id()[..8].to_string();
                o.thinking = Some((id.clone(), Instant::now()));
                Some(RunEvent::Reasoning { id, done, ms: None })
            }
            (false, open) => {
                o.thinking = open;
                None
            }
            (true, None) => None,
        });
        if let Some(event) = event {
            self.emit(hub, crewmate_id, task_id, event);
        }
    }

    /// A child of `task` changed state.
    pub(crate) fn child(&self, hub: &Hub, crewmate_id: &str, task_id: &str, c: Child<'_>) {
        let text = |t: &str, max| clean(hub, crewmate_id, t, max);
        let mut event = RunEvent::Child {
            id: c.id.to_string(),
            parent: c.parent.map(str::to_string),
            kind: c.kind,
            name: text(c.name, MAX_NAME).unwrap_or_default(),
            title: c.title.and_then(|t| text(t, MAX_TITLE)),
            agent: c.agent.and_then(|t| text(t, MAX_NAME)),
            task: c.task,
            state: c.state,
            result: c.result.and_then(|t| text(t, MAX_TEXT)),
        };
        let fresh = self.open(task_id, |o| {
            if let (
                Some(RunEvent::Child {
                    state,
                    title: was_title,
                    agent: was_agent,
                    ..
                }),
                RunEvent::Child {
                    title,
                    agent,
                    state: now,
                    ..
                },
            ) = (o.children.get(c.id), &mut event)
            {
                if state == now {
                    return false;
                }
                *title = title.take().or_else(|| was_title.clone());
                *agent = agent.take().or_else(|| was_agent.clone());
            }
            o.children.insert(c.id.to_string(), event.clone());
            true
        });
        if fresh {
            self.emit(hub, crewmate_id, task_id, event);
        }
    }

    /// The turn's process is gone: a sub-agent it left running ends unseen. A delegated task runs on its own.
    fn abandon_children(&self, hub: &Hub, crewmate_id: &str, task_id: &str) {
        let left: Vec<RunEvent> = self.open(task_id, |o| {
            o.children
                .values_mut()
                .filter_map(|e| match e {
                    RunEvent::Child {
                        kind: ChildKind::Subagent | ChildKind::Background,
                        state: state @ (ItemState::Running | ItemState::Waiting),
                        ..
                    } => {
                        *state = ItemState::Unknown;
                        Some(e.clone())
                    }
                    _ => None,
                })
                .collect()
        });
        for event in left {
            self.emit(hub, crewmate_id, task_id, event);
        }
    }

    /// What happened to the run that is not a step.
    pub(crate) fn notice(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        code: &str,
        params: &[(&str, &str)],
    ) {
        let params = params
            .iter()
            .filter_map(|(k, v)| Some((k.to_string(), clean(hub, crewmate_id, v, MAX_TITLE)?)))
            .collect();
        let code = code.to_string();
        self.emit(hub, crewmate_id, task_id, RunEvent::Notice { code, params });
    }

    /// What an engine reported that only the chat reads; `false` for every other report.
    pub(crate) fn engine(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        ev: &ToolEvent<'_>,
    ) -> bool {
        match *ev {
            ToolEvent::Reasoning { done } => self.reasoning(hub, crewmate_id, task_id, done),
            ToolEvent::CallParent { call, parent } => self.open(task_id, |o| {
                o.parents.insert(call.to_string(), parent.to_string());
            }),
            ToolEvent::Child {
                id,
                parent,
                kind,
                name,
                title,
                agent,
                state,
                result,
            } => {
                let child = Child {
                    id,
                    parent,
                    kind,
                    name,
                    title,
                    agent,
                    task: None,
                    state,
                    result,
                };
                self.child(hub, crewmate_id, task_id, child);
            }
            ToolEvent::Notice { code, params } => {
                self.notice(hub, crewmate_id, task_id, code, params)
            }
            ToolEvent::Pictures {
                call,
                tool,
                input,
                sources,
            } => self.engine_pictures(hub, crewmate_id, task_id, (call, tool, input), sources),
            ToolEvent::Context { used, max } => {
                if used > 0 && max > 0 {
                    self.emit(hub, crewmate_id, task_id, RunEvent::Context { used, max });
                }
            }
            _ => return false,
        }
        true
    }
}

/// The delegated task `child` of `crewmate_id` was made or changed: the task that delegated it says so in its own feed.
pub(crate) fn delegated(hub: &Hub, crewmate_id: &str, child: &Task) {
    let Some(parent) = child
        .run
        .parent
        .as_ref()
        .filter(|_| child.source == crate::crew::delegation::SOURCE)
    else {
        return;
    };
    let state = match child.state {
        TaskState::Queued | TaskState::WaitingAction => ItemState::Waiting,
        TaskState::Running if child.run.waiting_on.is_some() => ItemState::Waiting,
        TaskState::Running => ItemState::Running,
        TaskState::Done => ItemState::Done,
        TaskState::Failed => ItemState::Failed,
        TaskState::Cancelled => ItemState::Cancelled,
    };
    let name = hub
        .crew
        .store
        .load_crewmate(crewmate_id)
        .map_or_else(|_| crewmate_id.to_string(), |c| c.name);
    // What the child said, without its own secrets before the parent's are taken out.
    let result = child
        .reply
        .as_deref()
        .or(child.result.as_deref())
        .filter(|_| state == ItemState::Done)
        .map(|r| hub.crew.audit.scrubbed_full(crewmate_id, r));
    let title = crate::crew::delegation::title_of(&child.prompt)
        .map(|t| hub.crew.audit.scrubbed_full(crewmate_id, t));
    if hub
        .crew
        .store
        .task(&parent.crewmate, &parent.task)
        .is_none()
    {
        return;
    }
    hub.crew.runs.child(
        hub,
        &parent.crewmate,
        &parent.task,
        Child {
            id: &child.id,
            parent: None,
            kind: ChildKind::Delegation,
            name: &name,
            title: title.as_deref(),
            agent: None,
            task: Some(ChildTask {
                crewmate_id: crewmate_id.to_string(),
                task_id: child.id.clone(),
            }),
            state,
            result: result.as_deref(),
        },
    );
}

pub(super) fn open_of<'a>(st: &'a mut State, task_id: &str) -> Option<&'a mut Open> {
    st.open.get_mut(task_id)
}
