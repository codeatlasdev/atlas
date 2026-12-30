//! The one place tool-call events become journal lines, for every engine:
//!
//! * a terminal agent's hooks (`POST /hook/<agent>`: Claude's and Codex's `pre_tool_use` / `post_tool_use`, omp's
//!   `tool_call` / `tool_execution_end`, opencode's `post_tool_use`), through [`hook`], called by the hook server
//!   before it answers the hook, so a call's `start` is on disk before the agent runs it;
//! * a headless engine's output (`engine::ToolEvent`), through [`engine_started`] and [`engine_finished`].
//!
//! The same calls are the `tool_started` and `tool_ended` events clients that asked for them are pushed
//! (`crew::run_events`): one feed, so every engine's tool rows read the same. A call of an engine's plan tool is also
//! the `plan` event (`engine_events`).
//!
//! Hook coverage differs and the journal is only as good as the feed: Claude's and Codex's `pre_tool_use` is
//! registered for `Bash` only (`atlas setup`), so another tool of theirs is recorded when it ends; opencode reports
//! the end of every call and never the start. A call recorded only at its end cannot be uncertain, but it is
//! still evidence that it happened ("already done" in the prompt of a run that starts again).

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::classify::{self, Kind};
use super::{Class, Of};
use crate::crew::approval::{self, Call};
use crate::crew::pane;
use crate::crew::run_events;
use crate::crew::run_files;
use crate::crew::store::{Crewmate, Task};
use crate::engine_events;
use crate::engine_events::{FileDelta, RunEvent};
use crate::server::Hub;

/// A hook the agent posted: `path` is the route (`/hook/<agent>`), `v` the body (`pane_key`, `payload`).
pub(crate) fn hook(hub: &Hub, path: &str, v: &Value) {
    let Some(agent) = path.strip_prefix("/hook/") else {
        return;
    };
    if agent.is_empty() || agent.contains('/') {
        return;
    }
    let Some(pane_key) = v["pane_key"].as_str().filter(|p| pane::is_crewmate_pane(p)) else {
        return;
    };
    let p = &v["payload"];
    let Some(event) = p["event"].as_str() else {
        return;
    };
    if !matches!(
        event,
        "pre_tool_use" | "tool_call" | "post_tool_use" | "tool_execution_end"
    ) {
        return;
    }
    let Some(crewmate_id) = pane::crewmate_id(pane_key) else {
        return;
    };
    let Some(task_id) = pane::task_id(pane_key, crewmate_id) else {
        return;
    };
    // The pane key is the agent's own word: only a task this crewmate has gets a journal.
    let Some(feed) = Feed::open(hub, crewmate_id, task_id, None) else {
        return;
    };
    let tool = p["tool_name"].as_str().unwrap_or_default();
    let id = p["tool_use_id"].as_str();
    let input = &p["tool_input"];
    match event {
        "pre_tool_use" | "tool_call" => feed.started(id, tool, input),
        "post_tool_use" => {
            // `tool_response` is not forwarded by status.rs, so there is no output to record.
            // However, a tool that had no `pre_tool_use` (e.g. Edit, whose hook is not registered
            // by atlas setup for Claude/Codex) must still appear in the journal as a finished write,
            // so that the fold can tell it happened. Use `ended_or_finished` with no output (item 9).
            feed.ended_or_finished(id, tool, input, None, None);
        }
        _ => {
            let ok = p["is_error"].as_bool() != Some(true);
            let output = p["tool_output"].as_str();
            feed.ended(id, tool, input, Some(ok), output);
            if !ok {
                crate::crew::refusals::failed_call(
                    hub,
                    crewmate_id,
                    task_id,
                    tool,
                    output.unwrap_or_default(),
                );
            }
        }
    }
}

/// A headless engine says the agent is about to run a tool.
pub(crate) fn engine_started(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    work: &Path,
    (id, tool, input): (&str, &str, &Value),
) {
    if let Some(feed) = Feed::open(hub, crewmate_id, task_id, Some(work)) {
        feed.started(Some(id), tool, input);
    }
}

/// A headless engine says a tool call ended (or, for the engines that do not say when it starts, happened).
pub(crate) fn engine_finished(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    work: &Path,
    (id, tool, input): (&str, &str, &Value),
    (output, failed): (&str, bool),
) {
    if let Some(feed) = Feed::open(hub, crewmate_id, task_id, Some(work)) {
        feed.ended_or_finished(Some(id), tool, input, Some(!failed), Some(output));
    }
    if failed {
        crate::crew::refusals::failed_call(hub, crewmate_id, task_id, tool, output);
    }
}

/// A headless omp's `todo` call returned its list (`phases`, as `engine::ToolEvent::Todos` carries it).
pub(crate) fn engine_todos(
    hub: &Hub,
    crewmate_id: &str,
    task_id: &str,
    work: &Path,
    phases: &Value,
) {
    if let Some(feed) = Feed::open(hub, crewmate_id, task_id, Some(work)) {
        feed.plan(engine_events::from_omp(phases, |t| feed.scrub(t)));
    }
}

/// A call hostd's gate allowed for a headless engine that reports plan tools only to the gate (codex's `update_plan`
/// never appears in its stream). `pane` is the crewmate's own word: only a task it has gets the plan.
pub(crate) fn gated_call(hub: &Hub, pane: &str, tool: &str, input: &Value) {
    let Some(crewmate_id) = pane::crewmate_id(pane) else {
        return;
    };
    let Some(task_id) = pane::task_id(pane, crewmate_id) else {
        return;
    };
    if let Some(feed) = Feed::open(hub, crewmate_id, task_id, None) {
        feed.plan_of(tool, input);
    }
}

/// What `call` of a task of `crewmate` is: the built-in list first, then an external MCP server's tool, then the policy labels
/// (read only when the list did not say). **The one answer** the journal records and `crew::read_only` enforces.
pub(crate) fn kind_of(hub: &Hub, crewmate: &Crewmate, task: Option<&Task>, call: &Call) -> Kind {
    let reading = classify::commands(call);
    let mut kind = classify::classify_reading(call, &reading, None);
    if let Some(mcp) = crate::crew::capability::kind_of(hub, crewmate, call.tool) {
        kind = mcp;
    }
    if kind.class != Class::External {
        let project = approval::project_key_of(crewmate);
        let who = approval::who_of(crewmate, task, project.as_deref());
        if let Some(label) = hub.crew.policy.label(&who, call) {
            kind = classify::classify_reading(call, &reading, Some(label));
        }
    }
    kind
}

struct Feed<'a> {
    hub: &'a Hub,
    crewmate: Crewmate,
    task_id: &'a str,
    work: PathBuf,
}

impl<'a> Feed<'a> {
    fn open(
        hub: &'a Hub,
        crewmate_id: &str,
        task_id: &'a str,
        work: Option<&Path>,
    ) -> Option<Self> {
        hub.crew.store.task(crewmate_id, task_id)?;
        let crewmate = hub.crew.store.load_crewmate(crewmate_id).ok()?;
        let work = work.map_or_else(
            || approval::work_dir_of(hub, &crewmate, Some(task_id)),
            Path::to_path_buf,
        );
        Some(Self {
            hub,
            crewmate,
            task_id,
            work,
        })
    }

    fn of(&self) -> Of<'_> {
        Of {
            crewmate: &self.crewmate.id,
            task: self.task_id,
        }
    }

    /// What the call is, scrubbed of the crewmate's secrets (what a person reads later).
    fn kind(&self, tool: &str, input: &Value) -> Kind {
        let task = self.hub.crew.store.task(&self.crewmate.id, self.task_id);
        let call = Call {
            tool,
            input,
            work_dir: Some(&self.work),
            no_auto: task.as_ref().is_some_and(|t| t.untrusted()),
        };
        let mut kind = kind_of(self.hub, &self.crewmate, task.as_ref(), &call);
        // What a person reads later (the card) never carries a secret of the crewmate.
        kind.summary = kind.summary.map(|s| {
            engine_events::summarize(&self.hub.crew.audit.scrubbed(&self.crewmate.id, &s))
        });
        kind
    }

    /// `text` without the crewmate's secrets.
    fn scrub(&self, text: &str) -> String {
        self.hub.crew.audit.scrubbed_full(&self.crewmate.id, text)
    }

    /// The plan a call of `tool` publishes, when it is a plan tool (`engine_events`).
    fn plan_of(&self, tool: &str, input: &Value) {
        if let Some(items) = engine_events::from_call(tool, input, |t| self.scrub(t)) {
            self.plan(items);
        }
    }

    fn plan(&self, items: Vec<engine_events::PlanItem>) {
        self.hub
            .crew
            .runs
            .emit_plan(self.hub, &self.crewmate.id, self.task_id, items);
    }

    /// Tell the clients that asked (`crew::run_events`): the same call, once, whatever engine it came from.
    fn emit(&self, event: RunEvent) {
        self.hub
            .crew
            .runs
            .emit(self.hub, &self.crewmate.id, self.task_id, event);
    }

    fn emit_started(&self, call_id: String, tool: &str, input: &Value, summary: Option<String>) {
        let (verb, object) = engine_events::doing(tool, input);
        let object = object.and_then(|o| run_events::summary(self.hub, &self.crewmate.id, &o));
        self.emit(RunEvent::ToolStarted {
            call_id,
            tool: tool.to_string(),
            object: object.filter(|o| Some(o) != summary.as_ref()),
            summary,
            verb,
            parent: None,
        });
    }

    fn started(&self, id: Option<&str>, tool: &str, input: &Value) {
        let kind = self.kind(tool, input);
        let call_id =
            self.hub
                .crew
                .journal
                .start(&self.hub.crew.store, self.of(), id, tool, input, &kind);
        let summary = run_events::summary(self.hub, &self.crewmate.id, input);
        self.hub
            .crew
            .journal
            .describe(self.task_id, &call_id, summary.clone());
        self.emit_started(call_id, tool, input, summary);
        self.plan_of(tool, input);
    }

    /// The files a call that did not fail changed, as its `input` shows them (`crew::run_files`).
    fn files(&self, tool: &str, input: &Value, ok: Option<bool>) -> Vec<FileDelta> {
        if ok == Some(false) {
            return vec![];
        }
        let mut files = run_files::of(tool, input, &self.work);
        for f in &mut files {
            f.path = self.scrub(&f.path);
        }
        files
    }

    fn ended(
        &self,
        id: Option<&str>,
        tool: &str,
        input: &Value,
        ok: Option<bool>,
        output: Option<&str>,
    ) {
        let closed =
            self.hub
                .crew
                .journal
                .end(&self.hub.crew.store, self.of(), id, tool, ok, output);
        if let Some(c) = closed {
            self.emit(RunEvent::ToolEnded {
                call_id: c.call_id,
                tool: c.tool,
                ok,
                duration_ms: Some(c.duration_ms),
                summary: c.summary,
                parent: None,
                files: self.files(tool, input, ok),
            });
        }
    }

    /// The end of a call the journal saw start; else the whole call, when its input is known.
    fn ended_or_finished(
        &self,
        id: Option<&str>,
        tool: &str,
        input: &Value,
        ok: Option<bool>,
        output: Option<&str>,
    ) {
        if self.hub.crew.journal.is_open(self.task_id, id, tool) {
            return self.ended(id, tool, input, ok, output);
        }
        // Never seen to start and nothing to classify it by: not recorded (it would only say "write").
        if input.is_null() {
            return;
        }
        let kind = self.kind(tool, input);
        let call_id = self.hub.crew.journal.finished(
            &self.hub.crew.store,
            self.of(),
            id,
            tool,
            input,
            &kind,
            (ok, output.unwrap_or_default()),
        );
        // Its start was not seen: both events at once, and no duration.
        let summary = run_events::summary(self.hub, &self.crewmate.id, input);
        self.emit_started(call_id.clone(), tool, input, summary.clone());
        self.emit(RunEvent::ToolEnded {
            call_id,
            tool: tool.to_string(),
            ok,
            duration_ms: None,
            summary,
            parent: None,
            files: self.files(tool, input, ok),
        });
        self.plan_of(tool, input);
    }
}
