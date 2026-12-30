//! Read-only runs (#1243): a task that only looks.
//!
//! A task is read-only when [`Task::read_only`] says so, set where the task is made and never lowered afterwards:
//! `crewmate_task {read_only: true}` (Desktop's composer, the phone, Telegram's `/readonly`), an automation's
//! `read_only: true` (next to `quiet_ok`; each task it starts carries the flag, so editing the automation never changes a
//! task already queued), `delegate {read_only: true}` (a task a read-only task delegates is read-only whatever it asks), and
//! whoever makes a task for somebody hostd does not trust (an end user of an app, #1317: it sets `read_only` and the
//! external taint `no_auto` + `run.taint`, and nothing else).
//!
//! hostd enforces it in [`approval::classify_pane`](crate::crew::approval::classify_pane), before the capability registry,
//! the policy, the rails, the mode and the grants: a call whose journal class is `write` or `external` (the one answer of
//! [`journal::feed::kind_of`](crate::crew::journal::feed::kind_of), so the list grows with the journal) is a deny by the
//! pseudo rule [`RULE`], in every mode including Full bypass, and no `allow` rule or grant lowers it. What stays allowed:
//! reads, the agent's `ask_user`, the tools of hostd's own server that only look, and a note in the crewmate's own memory
//! file (an edit whose every target is that file). The agent reads [`Hit::feedback`](crate::crew::policy::Hit): "this run is
//! read-only: <class> calls are not allowed". Each refusal is audited as `read_only_refused`
//! `{task_id, tool, class, summary}` and counted on the task ([`Task::read_only_refused`]); a task that ends having been
//! refused something shows the owner a **Run again with changes allowed** card: a new task, never a silent upgrade.

use serde_json::{Value, json};

use crate::crew::approval::{self, Call};
use crate::crew::journal::{Class, classify, feed};
use crate::crew::policy::{Effect, Hit};
use crate::crew::store::{Crewmate, Task};
use crate::server::Hub;

/// The id of the pseudo rule a refusal is made by: the `rule` of the `approval_decision` audit line.
pub(crate) const RULE: &str = "read_only";

/// The `scope` of the hit: the task's own flag, not a file.
pub(crate) const SCOPE: &str = "task";

/// The audit kind of a refusal.
pub(crate) const AUDIT: &str = "read_only_refused";

/// How much of a refused call the audit keeps: its first words.
const SUMMARY_CHARS: usize = 100;

/// The line the agent reads before its first call, in the prompt (`approval::prelude`).
pub(crate) const PROMPT_LINE: &str = "[Atlas read-only] This run is read-only: you may read, search and write your reply, but every call that changes a file, runs a program that is not a plain read, or reaches outside this work tree (a push, a pull request or comment, an HTTP write, a deploy, another crewmate's task) is refused. If the job needs one, say so in your reply and stop.";

/// Why a call is refused: its class, and what the call was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub class: Class,
    /// The first words of the call, secrets scrubbed, one line.
    pub summary: String,
}

impl Refusal {
    fn word(&self) -> &'static str {
        match self.class {
            Class::Read => "read",
            Class::Write => "write",
            Class::External => "external",
        }
    }

    /// The hit [`approval::classify_pane`] answers with.
    pub(crate) fn hit(&self) -> Hit {
        Hit {
            id: RULE.into(),
            label: "Read-only run".into(),
            reason: format!(
                "this run is read-only: {} calls are not allowed. Say what you would have changed in your reply instead",
                self.word()
            ),
            effect: Effect::Deny,
            scope: SCOPE,
            conditions: vec![],
        }
    }
}

/// Why a read-only task does not start on an engine whose calls hostd cannot hold.
pub(crate) fn unenforceable(engine: &str) -> String {
    format!(
        "{engine} cannot ask hostd before it runs a tool, so hostd cannot keep this run read-only and it did not start. Run it on a crewmate whose engine can ask (claude or omp), or send it without read_only"
    )
}

/// What a read-only `task` of `crewmate` may not do in `call`: `None` when the call only looks (or the task is not read-only).
pub(crate) fn refusal(
    hub: &Hub,
    crewmate: &Crewmate,
    task: Option<&Task>,
    call: &Call,
) -> Option<Refusal> {
    let task = task.filter(|t| t.read_only)?;
    let class = feed::kind_of(hub, crewmate, Some(task), call).class;
    if class == Class::Read || writes_own_memory(hub, crewmate, call) {
        return None;
    }
    Some(Refusal {
        class,
        summary: summary(hub, crewmate, call),
    })
}

/// The first words of a call: its command line, else its tool and the first file it names.
fn summary(hub: &Hub, crewmate: &Crewmate, call: &Call) -> String {
    let text = match classify::commands(call).cmds.first() {
        Some(c) => c.argv.join(" "),
        None => match approval::paths_of(call.input).first() {
            Some(p) => format!("{} {p}", call.tool),
            None => call.tool.to_string(),
        },
    };
    let text = hub.crew.audit.scrubbed(&crewmate.id, &text);
    let one = crate::engine_events::summarize(&text);
    match one.char_indices().nth(SUMMARY_CHARS) {
        Some((at, _)) => format!("{}...", &one[..at]),
        None => one,
    }
}

/// Whether `call` is an edit whose every target is the crewmate's own memory file (`CrewStore::memory_path`): the note a
/// read-only run may still keep. A link in its place is not the file.
fn writes_own_memory(hub: &Hub, c: &Crewmate, call: &Call) -> bool {
    approval::is_edit_tool(call.tool) && approval::names_only(hub, c, call)
}

/// Record a refusal: the audit line, and the count on the task that the "Run again with changes allowed" card reads.
pub(crate) fn refused(hub: &Hub, crewmate_id: &str, task_id: &str, tool: &str, payload: &Value) {
    let Some(crewmate) = hub.crew.store.load_crewmate(crewmate_id).ok() else {
        return;
    };
    let Some(task) = hub.crew.store.task(crewmate_id, task_id) else {
        return;
    };
    let work = approval::work_dir_of(hub, &crewmate, Some(task_id));
    let call = Call {
        tool,
        input: &payload["tool_input"],
        work_dir: Some(&work),
        no_auto: task.untrusted(),
    };
    let Some(r) = refusal(hub, &crewmate, Some(&task), &call) else {
        return;
    };
    hub.crew.audit.record(
        Some(crewmate_id),
        AUDIT,
        json!({"task_id": task_id, "tool": tool, "class": r.word(), "summary": r.summary}),
    );
    if let Ok(Some((t, ()))) = hub.crew.store.update_task(crewmate_id, task_id, |t| {
        t.read_only_refused = t.read_only_refused.saturating_add(1);
        Ok(())
    }) {
        hub.broadcast(crate::crew::events::task(crewmate_id, Some(&t)));
    }
}
