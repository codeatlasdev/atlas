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

/// One run of the profile's gate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewGate {
    /// The command the profile names.
    pub command: String,
    /// Its exit code; `None` when a signal ended it.
    pub exit_code: Option<i32>,
    pub ran_at: u64,
    /// Whether it went through the machine-wide heavy queue (`atlas run --heavy`).
    pub heavy: bool,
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
