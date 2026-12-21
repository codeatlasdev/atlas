//! The run record of a task (`Task::run`, D1 of the crew roadmap): who it descends from, how deep, what taints it,
//! what it waits on and what it may spend. Every field is optional and the whole record is left out of the log and
//! of the wire while it is empty, so a task nothing touched serializes byte for byte as it did before the record
//! existed. An older hostd reads a task with `run` and ignores it (docs/crew.md "What a task record holds").

use serde::{Deserialize, Serialize};

use super::Task;

/// A task's lineage and state of mind. `Default` is the empty record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// The task this one was derived from: a chain trigger or a delegation (`crew::delegation`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<RunParent>,
    /// How many derivations lie between this task and the one a person or an event started: 0 for that one.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub depth: u32,
    /// Set when the task descends from text a stranger can write (`Task::no_auto`); inherited by every task derived
    /// from a tainted one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taint: Option<Taint>,
    /// What the task is blocked on right now; absent when it is not (or while it simply runs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<WaitingOn>,
    /// What the task may spend. `wall_minutes` is enforced (the stricter of it and the crew's `wall_minutes_per_task`,
    /// `crew::budget`); a delegated task's `tokens` and `usd` are its carve of the parent's day (`crew::delegation`),
    /// checked before each further turn and charged to the parent's day as the task spends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<Budget>,
    /// A delegated task's copy of what bound its ancestors when it was made (`crew::delegation::lineage`): it is bound by
    /// this, not by what the ancestors' records and files say later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherited: Option<Inherited>,
    /// The engine account that carries the task now (`engine_accounts`, #1266). Only on a server with more than one account
    /// for the engine; it changes when the task fails over, and the audit says each change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<TaskAccount>,
}

/// The engine account a task runs on, as the task record names it: the id, and the label it had then (an account that is
/// removed later is still named). The default sign-in has the id `default` and no label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskAccount {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

/// The restrictions a delegated task inherits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Inherited {
    /// The narrowest permission mode of the lineage (the crew's `allow_bypass` applied).
    pub(crate) mode: super::Mode,
    /// The `deny` and `hold` rules of each ancestor's files, nearest last, with the origin and engine they were judged for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) levels: Vec<Level>,
    /// Set when an ancestor's files could not be read: every call waits for a person, and the mode is `ask`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unreadable: Option<String>,
}

/// One ancestor's rules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Level {
    pub(crate) origin: crate::crew::policy::Origin,
    pub(crate) engine: String,
    pub(crate) rules: Vec<crate::crew::policy::Rule>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl Run {
    /// Nothing recorded: the record is not written.
    pub fn is_empty(&self) -> bool {
        *self == Run::default()
    }

    /// The record of a task derived from the task `parent_task` of `parent_crewmate`, whose own record is
    /// `parent`: one level deeper, the same taint. What the parent waits on or may spend is its own.
    pub fn derived_from(parent_crewmate: &str, parent_task: &Task) -> Run {
        let parent = &parent_task.run;
        Run {
            parent: Some(RunParent {
                crewmate: parent_crewmate.to_string(),
                task: parent_task.id.clone(),
            }),
            depth: parent.depth + 1,
            taint: parent_task.taint(),
            waiting_on: None,
            budget: None,
            inherited: None,
            account: None,
        }
    }
}

/// The task a run descends from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunParent {
    pub crewmate: String,
    pub task: String,
}

/// Why a run is not trusted: where the text came from, and the rule that made it untrusted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Taint {
    /// Where the untrusted text entered: `github`, `webhook`, `mcp` (the result of an external MCP server's tool).
    pub source: String,
    /// The rule that taints it: [`NO_AUTO`] for a trigger that did not opt in to `allow_auto`, `mcp_output` for a task
    /// that received what an external MCP server returned (`crew::capability`).
    pub reason: String,
}

/// A task started by a stranger's text from a trigger without `allow_auto` (`Task::no_auto`).
const NO_AUTO: &str = "no_auto";

impl Taint {
    pub fn no_auto(source: &str) -> Taint {
        Taint {
            source: source.to_string(),
            reason: NO_AUTO.to_string(),
        }
    }

    /// A task that received the result of a tool of an external MCP server (`crew::capability`; the audit names it).
    pub fn mcp() -> Taint {
        Taint {
            source: "mcp".to_string(),
            reason: "mcp_output".to_string(),
        }
    }
}

/// What a task is blocked on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaitingOn {
    pub kind: WaitKind,
    /// The thing it waits for: the approval request id (`approval`), the question id (`input`), the child task
    /// id (`child`), the limit that was hit (`budget`).
    #[serde(rename = "ref")]
    pub reference: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    /// A tool call is held for a person (`agent_approval`, answered with `agent_approve`).
    Approval,
    /// The agent asked a question (`ask_user`) and waits for `crewmate_answer`.
    Input,
    /// The task delegated work with `wait` and takes its next turn when that task ends (`ref` is the child's task id).
    /// Unlike the others it is hostd's own record, not the agent process's: the child exists on its own, so it survives
    /// a restart (`runner::recover`).
    Child,
    Budget,
    /// Parked on an `engine_limit` card: every account of its engine is at its limit (`engine_accounts`); `ref` is the engine.
    Account,
}

impl WaitingOn {
    pub fn approval(req: &str) -> WaitingOn {
        WaitingOn {
            kind: WaitKind::Approval,
            reference: req.to_string(),
        }
    }

    pub fn input(ask_id: &str) -> WaitingOn {
        WaitingOn {
            kind: WaitKind::Input,
            reference: ask_id.to_string(),
        }
    }

    /// Parked on an `engine_limit` card of `engine`.
    pub fn account(engine: &str) -> WaitingOn {
        WaitingOn {
            kind: WaitKind::Account,
            reference: engine.to_string(),
        }
    }

    /// Parked on a budget card: `limit` is the one that was hit (`tokens_per_day`, `usd_per_day`, `tasks_per_day`).
    pub fn budget(limit: &str) -> WaitingOn {
        WaitingOn {
            kind: WaitKind::Budget,
            reference: limit.to_string(),
        }
    }

    /// Waiting for the delegated task `task_id` to end (`crew::delegation`).
    pub fn child(task_id: &str) -> WaitingOn {
        WaitingOn {
            kind: WaitKind::Child,
            reference: task_id.to_string(),
        }
    }
}

/// What a run may spend. A field left out is no limit on that.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wall_minutes: Option<u32>,
    /// US dollars, for the engines that report a cost (`crew::budget::reports_usd`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usd: Option<f64>,
}

impl Task {
    /// The taint of this task: its record, else the one a task started by a stranger's text gets (a task stored
    /// before the record existed has `no_auto` and no taint; where the text came from was not kept).
    pub fn taint(&self) -> Option<Taint> {
        self.run
            .taint
            .clone()
            .or_else(|| self.no_auto.then(|| Taint::no_auto("unknown")))
    }

    /// Whether anything in this task's prompt came from text a stranger can write, here or upstream: the taint of the
    /// run record, or `no_auto`. **The one question the rail, the unattended admission and the conversational runner
    /// ask** (a task derived through a chain trigger or a delegation is tainted and may not have `no_auto`).
    pub fn untrusted(&self) -> bool {
        self.no_auto || self.run.taint.is_some()
    }

    /// Whether the task descends from a stranger's text whose trigger did not opt in (`allow_auto`), not merely one that read an
    /// untrusted tool result (`mcp_output`). The only untrusted task Full bypass still holds (`crew::full_bypass`): the opt-in is
    /// the owner's word per automation.
    pub fn unopted_stranger(&self) -> bool {
        self.taint().is_some_and(|t| t.reason == NO_AUTO)
    }
}
