//! A task's project profile (#686): read `.atlas/crew.yaml` of the work tree when the task starts, before the agent's
//! first turn.
//!
//! * A profile that cannot be used, or a `toolchain` program the crewmate's agent cannot find, parks the task on a
//!   card that names it, and the agent never starts. The card is the one the guards use (`Refused`): every client
//!   shows it and answers it. `retry` reads the file and looks for the tools again (the owner installed one, or
//!   the file was fixed); `override` runs the task without the check that failed (without the profile at all when
//!   the file is invalid: the owner's policy files still apply, the repository's rules and prompt do not). The
//!   machine-readable reason is the audit line `profile_blocked`: `task_id`, `code` (`profile_invalid`,
//!   `toolchain_missing`, `profile_gate_queued`) and the `error`, the `tools` or the `gate`. A `gate` that starts with
//!   `atlas run` is refused the same way: the `gate` tool already runs it through the heavy queue. `override` runs the
//!   task with no gate.
//! * A profile that passes puts its deny and hold rules in force for this task ([`PolicyStore::set_repo_rules`],
//!   dropped when the task ends), audits each `allow` it tried as `profile_rule_ignored`, and gives the prompt its
//!   project section.
//!
//! [`PolicyStore::set_repo_rules`]: crate::crew::policy::PolicyStore::set_repo_rules

use std::path::Path;

use serde_json::json;

use super::action::{
    AnswerResult, finish_unanswered, park_task, running_again, wait_for_action_answer,
};
use super::guard::{self, OVERRIDE, RETRY};
use super::outcome::finish_task;
use crate::crew::actor::Actor;
use crate::crew::gitrun::Git;
use crate::crew::profile::toolchain::{Missing, RustGap, agent_path, queue_wrapper};
use crate::crew::profile::{self, Profile};
use crate::crew::store::{Crewmate, Task, TaskAction, TaskState};
use crate::crew::triggers;
use crate::server::Hub;

/// Why a task cannot start yet.
enum Blocked {
    /// The file is there and cannot be used.
    Invalid(String),
    /// Programs of the `toolchain` that are not installed, and what the project's pinned Rust toolchain lacks in the
    /// server's shared home. At least one of the two is not empty.
    Tools(Vec<Missing>, Option<RustGap>),
    /// The `gate` carries its own `atlas run` wrapper, which the `gate` tool already adds.
    Gate(String),
}

impl Blocked {
    fn code(&self) -> &'static str {
        match self {
            Blocked::Invalid(_) => "profile_invalid",
            Blocked::Tools(..) => "toolchain_missing",
            Blocked::Gate(_) => "profile_gate_queued",
        }
    }

    /// What the owner reads: one sentence per cause, in the server's language.
    fn reasons(&self) -> Vec<String> {
        match self {
            Blocked::Invalid(error) => vec![atlas_i18n::t!(
                "cmd_hostd_profile_invalid",
                path = profile::PATH,
                error = error.as_str()
            )],
            Blocked::Tools(tools, rust) => rust
                .iter()
                .map(rust_reason)
                .chain(tools.iter().map(|m| {
                    atlas_i18n::t!(
                        "cmd_hostd_profile_tool_missing",
                        path = profile::PATH,
                        tool = m.tool.as_str(),
                        command = m.command.as_str()
                    )
                }))
                .collect(),
            Blocked::Gate(gate) => vec![atlas_i18n::t!(
                "cmd_hostd_profile_gate_queued",
                path = profile::PATH,
                gate = gate.as_str(),
                wrapper = queue_wrapper(gate)
            )],
        }
    }

    fn audit(&self) -> serde_json::Value {
        match self {
            Blocked::Invalid(error) => json!({"code": self.code(), "error": error}),
            Blocked::Tools(tools, rust) => {
                let mut fields = json!({
                    "code": self.code(),
                    "tools": tools.iter().map(|m| json!({"tool": m.tool, "command": m.command})).collect::<Vec<_>>(),
                });
                if let Some(gap) = rust {
                    fields["rust"] = json!({
                        "file": gap.file,
                        "channel": gap.pin.channel,
                        "toolchain": gap.missing.toolchain,
                        "components": gap.missing.components,
                        "targets": gap.missing.targets,
                        "fix": gap.pin.sync_command(),
                    });
                }
                fields
            }
            Blocked::Gate(gate) => json!({"code": self.code(), "gate": gate}),
        }
    }
}

/// What the owner reads for a Rust pin the server's shared toolchain does not meet: what is missing and the command that
/// installs it.
fn rust_reason(gap: &RustGap) -> String {
    let (file, channel) = (gap.file, gap.pin.channel.as_str());
    let command = gap.pin.sync_command();
    if gap.missing.toolchain {
        atlas_i18n::t!(
            "cmd_hostd_profile_rust_missing",
            file = file,
            channel = channel,
            command = command.as_str()
        )
    } else {
        atlas_i18n::t!(
            "cmd_hostd_profile_rust_parts_missing",
            file = file,
            channel = channel,
            parts = gap.missing.names().as_str(),
            command = command.as_str()
        )
    }
}

/// What the owner answered.
enum Answer {
    Retry,
    Override,
    /// The task ended while it waited (cancelled, timed out, an answer the card does not offer).
    Ended,
}

/// The starting policy of the crewmate's repository, when it has none yet (`profile::templates`).
pub(super) fn template(hub: &Hub, crewmate: &Crewmate) {
    if let Some(project) = &crewmate.project {
        profile::templates::apply(hub, &crewmate.id, project, &Actor::system("profile", None));
    }
}

/// Read the profile of the tree at `work_dir` for `task`. The project section of the prompt (empty when the
/// repository has no profile), or `None` when the task ended here: the owner cancelled it, or it ran out of time
/// waiting. Called once at the start of every task, by both runners (`prompt::prepare_task`).
pub(super) async fn start(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    work_dir: &str,
) -> Option<String> {
    // A crewmate with no project has no repository: its folder is its own, and holds no profile.
    if crewmate.project.is_none() {
        return Some(String::new());
    }
    let work = Path::new(work_dir);
    let isolated = hub.crew.store.isolated(&crewmate.id).is_some();
    let path = agent_path(isolated);
    // The shared Rust home exists only on a server whose crewmates are their own users: any other crewmate runs the
    // crew user's own rustup, which installs what a pin needs for that one user.
    let rustup_home = hub
        .crew
        .store
        .isolation()
        .filter(|_| isolated)
        .map(|s| s.rustup_home.clone());
    // A task a restart brought back to the card of another step (a question the agent asked) is not asked again:
    // the agent already started. Only the rules go back in force.
    let on_other_card =
        task.state == TaskState::WaitingAction && task.action.is_some() && !on_profile_card(task);
    loop {
        let read = profile::read(work);
        let blocked = match &read {
            Err(e) => Some(Blocked::Invalid(e.clone())),
            Ok(Some(p)) => {
                let rust = rustup_home
                    .as_deref()
                    .and_then(|home| p.rust_gap(work, home));
                let missing = p.missing_tools(&path, rust.as_ref());
                // A pin the server's shared home meets blocks nothing: it only stood in for the Rust entries.
                let rust = rust.filter(|g| !g.missing.is_empty());
                if !missing.is_empty() || rust.is_some() {
                    Some(Blocked::Tools(missing, rust))
                } else {
                    p.queued_gate().map(|g| Blocked::Gate(g.to_string()))
                }
            }
            Ok(None) => None,
        };
        let Some(blocked) = blocked else {
            return Some(adopt(hub, crewmate, task, read.ok().flatten(), work_dir).await);
        };
        hub.crew.audit.record(
            Some(&crewmate.id),
            "profile_blocked",
            with_task(task, blocked.audit()),
        );
        if on_other_card {
            return Some(adopt(hub, crewmate, task, None, work_dir).await);
        }
        match ask(hub, crewmate, task, &blocked).await {
            Answer::Retry => continue,
            Answer::Override => {
                hub.crew.audit.record(
                    Some(&crewmate.id),
                    "profile_overridden",
                    with_task(task, json!({"code": blocked.code()})),
                );
                // Without the toolchain check, or without the gate; the file's rules and prompt stay when the file
                // itself is fine.
                let profile = match blocked {
                    Blocked::Tools(..) => read.ok().flatten(),
                    Blocked::Gate(_) => read.ok().flatten().map(|p| Profile { gate: None, ..p }),
                    Blocked::Invalid(_) => None,
                };
                return Some(adopt(hub, crewmate, task, profile, work_dir).await);
            }
            Answer::Ended => return None,
        }
    }
}

fn with_task(task: &Task, mut fields: serde_json::Value) -> serde_json::Value {
    fields["task_id"] = json!(task.id);
    fields
}

/// A task parked by [`ask`]: the card of the guards, before the agent ever started (a guard's card comes after).
fn on_profile_card(task: &Task) -> bool {
    task.state == TaskState::WaitingAction
        && matches!(task.action, Some(TaskAction::Refused { .. }))
        && task.started_at.is_none()
}

/// Put the profile's rules in force for the task and answer with its prompt section. The task is running again.
async fn adopt(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &mut Task,
    profile: Option<Profile>,
    work_dir: &str,
) -> String {
    // What the agent may do with the project's services and gate: this profile's, as read now (`crew::devenv`).
    hub.crew
        .devenv
        .adopt(hub, &crewmate.id, &task.id, work_dir, profile.as_ref());
    let Some(p) = profile else {
        hub.crew.policy.forget_repo_rules(&task.id);
        clear_card(hub, crewmate, task);
        return String::new();
    };
    // The comment a GitHub task answers in speaks the language this profile names.
    super::reporting::set_language(hub, &task.id, p.language.as_deref()).await;
    for ignored in &p.ignored {
        hub.crew.audit.record(
            Some(&crewmate.id),
            "profile_rule_ignored",
            with_task(
                task,
                json!({
                    "rule": ignored.id,
                    "list": ignored.list,
                    "reason": "a repository's profile can only restrict: an allow has no effect",
                }),
            ),
        );
    }
    hub.crew.policy.set_repo_rules(&task.id, p.rules.clone());
    clear_card(hub, crewmate, task);
    p.section()
}

/// The card is answered: the task is running again, stored and shown so.
fn clear_card(hub: &Hub, crewmate: &Crewmate, task: &mut Task) {
    if on_profile_card(task) {
        task.action = None;
        running_again(hub, crewmate, task);
    }
}

/// Park the task on a card that names why (parking tells the owner, `notify`), and wait for the owner.
async fn ask(hub: &Hub, crewmate: &Crewmate, task: &mut Task, blocked: &Blocked) -> Answer {
    let reasons = blocked.reasons();
    // Bypass never waits for an owner: the task starts as if they had overridden the card.
    if crate::crew::bypass::overrides(hub, crewmate, task, "profile", &reasons) {
        return Answer::Override;
    }
    park_task(
        hub,
        crewmate,
        task,
        TaskAction::Refused {
            reasons: reasons.clone(),
        },
    );
    let ended = |hub: &Hub, task: &mut Task| {
        triggers::on_task_finished(hub, &crewmate.id, &task.id, task.state);
        Answer::Ended
    };
    let Some(hub_arc) = hub.crew.hub_arc() else {
        finish_task(hub, crewmate, task, Err(reasons.join("; ")), vec![]);
        return ended(hub, task);
    };
    match wait_for_action_answer(&hub_arc, &crewmate.id, &task.id).await {
        AnswerResult::Answer(a) if a == RETRY => Answer::Retry,
        AnswerResult::Answer(a) if a == OVERRIDE => Answer::Override,
        AnswerResult::Answer(_) => {
            task.action = None;
            finish_task(hub, crewmate, task, Err(reasons.join("; ")), vec![]);
            ended(hub, task)
        }
        AnswerResult::Cancelled | AnswerResult::Timeout => {
            finish_unanswered(hub, crewmate, task);
            ended(hub, task)
        }
    }
}

/// A task that changed `.atlas/crew.yaml` in its own work says so in its result, and in the audit
/// (`project_profile_changed`: `task_id`, `status`, `fields`): the review evidence ([`profile::evidence`]).
pub(super) async fn note_changes(
    hub: &Hub,
    crewmate: &Crewmate,
    task: &Task,
    git: &Git,
    dir: &Path,
    result: &mut String,
) {
    let tree = guard::Tree { dir, git };
    let Ok(span) = super::start::span(tree, task.work_start.as_ref()).await else {
        return;
    };
    let Some(change) = profile::evidence::changed(git, dir, &span.from, span.to.as_deref()).await
    else {
        return;
    };
    result.push_str(&change.note());
    hub.crew.audit.record(
        Some(&crewmate.id),
        "project_profile_changed",
        with_task(
            task,
            json!({"status": change.status, "fields": change.fields}),
        ),
    );
}
