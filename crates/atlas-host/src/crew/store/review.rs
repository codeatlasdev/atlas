//! The review of a task (`Task::review`, W4 of the crew roadmap, #695): what a person looks at before they trust the
//! work, built by hostd when the task ends from the work tree, the task's tool-call journal and the evidence the run
//! left (the gate's exit code, the captures, a change to `.atlas/crew.yaml`). The whole object is left out of the log
//! and of the wire while the task has none, so a task that ended with nothing to review serializes as it always did.
//! An older hostd reads a task with `review` and ignores it.

use serde::{Deserialize, Serialize};

/// The most files a review lists; `files_total` always counts all of them.
pub const MAX_FILES: usize = 100;

/// What a finished task changed, and the proof it brought.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// The branch the work is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The pull request the task opened (the URL `gh pr create` printed, else the open PR whose head is `branch`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    /// The files changed since the base the work is measured against, most changed first, at most [`MAX_FILES`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<ReviewFile>,
    /// How many files changed (the list may be shorter).
    #[serde(default)]
    pub files_total: u32,
    #[serde(default)]
    pub additions: u32,
    #[serde(default)]
    pub deletions: u32,
    /// The profile's gate as hostd ran it for the task (`crew::devenv::gate`); absent when the agent never ran it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<ReviewGate>,
    /// The images the agent captured.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub captures: Vec<ReviewCapture>,
    /// The task changed `.atlas/crew.yaml`: the file steers the next task on the repository, so this is what a
    /// reviewer must not miss (#686).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ReviewProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewFile {
    pub path: String,
    pub additions: u32,
    pub deletions: u32,
}

/// The profile's gate for this task: its last run (finished, or still running), or that the agent never ran it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewGate {
    /// Whether the gate ran. `false`: the profile names a gate and the agent never called the `gate` tool, so a
    /// reviewer reads "not run" and not an absence; the fields below are then empty.
    #[serde(default = "ran")]
    pub ran: bool,
    /// The command the profile names.
    pub command: String,
    /// Its exit code; `None` when a signal ended it, it did not run, it is still running or `error` says why not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// When the run ended, or started while it `running`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub ran_at: u64,
    /// Whether it went through the machine-wide heavy queue (`atlas run --heavy`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub heavy: bool,
    /// The run has not ended: the task finished while it went on, and hostd fills this in when it does (a client shows
    /// "gate running", then the result).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub running: bool,
    /// Why the run has no verdict of its own: the gate ran out of memory (and the cap), it was cancelled with its task, it
    /// could not start, hostd restarted before it ended. The run is then a failure; `exit_code` may still say how it died.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Where hostd kept the whole output of the run (`crew/<id>/gates/<run>.log` in its own store), so the failing line of
    /// a gate whose output is longer than what the agent is told is never lost. Absent for a run with no output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log: Option<String>,
}

fn ran() -> bool {
    true
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl ReviewGate {
    /// A run of the gate that ended with `exit_code`.
    pub fn run(command: String, exit_code: Option<i32>, ran_at: u64, heavy: bool) -> Self {
        Self {
            ran: true,
            command,
            exit_code,
            ran_at,
            heavy,
            running: false,
            error: None,
            log: None,
        }
    }

    /// A run of the gate that started at `started_at` and has not ended.
    pub fn running(command: String, started_at: u64) -> Self {
        Self {
            running: true,
            ..Self::run(command, None, started_at, true)
        }
    }

    /// A run that ended without a verdict of its own (`error`, in the words a reviewer reads); `exit_code` when the
    /// process still left one.
    pub fn failed(command: String, exit_code: Option<i32>, error: String, ran_at: u64) -> Self {
        Self {
            error: Some(error),
            ..Self::run(command, exit_code, ran_at, true)
        }
    }

    /// Whether the gate ran and passed: it ended, with no error, and exited 0.
    pub fn passed(&self) -> bool {
        self.ran && !self.running && self.error.is_none() && self.exit_code == Some(0)
    }

    /// The profile names `command` as its gate and the agent never ran it.
    pub fn not_run(command: String) -> Self {
        Self {
            ran: false,
            command,
            exit_code: None,
            ran_at: 0,
            heavy: false,
            running: false,
            error: None,
            log: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewCapture {
    pub name: String,
    pub path: String,
    pub mime: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewProfile {
    /// `added`, `changed` or `deleted`.
    pub status: String,
    /// The top-level keys of the file whose lines changed (`gate`, `deny`...), in file order.
    pub fields: Vec<String>,
}

impl Review {
    /// Nothing to look at: no file changed, no pull request, no gate run, no capture, no change to the profile. A
    /// branch alone is not a review, and the object is not stored.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
            && self.pr_url.is_none()
            && self.gate.is_none()
            && self.captures.is_empty()
            && self.profile.is_none()
    }
}
