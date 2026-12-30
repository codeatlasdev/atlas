//! What a task carries when its message was answered at once (`runner::side`): the receipt hostd wrote the moment it
//! arrived, the answer of the crewmate's side conversation, and what became of the message.

use serde::{Deserialize, Serialize};

/// What the sender asked to happen (`crewmate_task {route}`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideAsk {
    /// The crewmate says whether the answer settles it or it is work.
    Auto,
    /// Only answer; queued only when no answer could be given.
    Now,
    /// Answer, and queue it whatever the answer is.
    After,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideState {
    Answering,
    Answered,
    /// No answer ([`Side::reason`]): the message is queued like any other.
    Unanswered,
}

/// What became of the message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideRoute {
    /// The answer settled it: the task is `done` with the answer as its reply and never ran.
    Now,
    /// It is in the queue (or about to be).
    After,
}

/// Why the message could not start at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideWait {
    Working,
    Card,
    Queue,
    ServerBusy,
    GroupBusy,
    Paused,
}

/// Why there is no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SideReason {
    /// The engine has no tool-free one-shot (`codex`, `opencode`, a remote agent).
    NoEngine,
    Paused,
    Budget,
    /// The engine did not answer: not signed in, an error, too slow, or words that are no answer.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Side {
    pub ask: SideAsk,
    pub state: SideState,
    pub route: SideRoute,
    pub why: SideWait,
    /// The request of the task the crewmate was on, cut short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing_since: Option<u64>,
    /// The step of that task's plan, from 1, and how many it has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<SideReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<u64>,
}
