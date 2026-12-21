//! A dry run (R11, #708): what hostd would decide, without a token spent or a repository touched.
//!
//! [`run`] builds a **scratch hub** (`Hub::scratch`) on a temporary directory, loads a read-only [`snapshot`] of the live
//! one into it, optionally overlays the change under test (policy files, a crewmate's triggers) and drives it: a
//! timeline of events through the real gate (`triggers::gate::gate`, with the simulated clock the gate already takes) or
//! one task, each answered by the recorded turn of a [`script`] through the real engine module
//! (`engine::dry`). Every tool call the recording reports is decided by `approval::classify_pane`, the function
//! `approval::decide` starts with, and written to the report: the decision, its source, the rule and its file, the
//! journal's class. Nobody is asked, nothing waits, and nothing runs: the scratch hub starts no listener, ticker or
//! outbound channel, its `Exec` refuses every process, and its work folder is empty.
//!
//! With a change to try, the script runs twice, on the snapshot as it is and with the change, and the report is the
//! second run with each step's earlier answer beside it.

pub mod report;
pub mod script;
mod snapshot;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use atlas_core::progress::Coded;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

pub use report::{Decision, Report};
use report::{ReplayInfo, Step};

use crate::crew::approval::{self, Auto, Call};
use crate::crew::engine::dry::Replay;
use crate::crew::policy::Effect;
use crate::crew::store::{Taint, Task, TaskState, Trigger, TriggerKind};
use crate::crew::triggers::gate::{self, Event, Kind, Verdict};
use crate::crew::{journal, pane, runner};
use crate::server::Hub;

/// `crew.dry_run.invalid` (`args: {field, reason}`): the request cannot be rehearsed: the replay, the crewmate, the change
/// under test or the events.
pub const INVALID: &str = "crew.dry_run.invalid";

/// How long one task of a rehearsal may take: a recording plays in milliseconds, so this only ends a hang.
const TASK_WAIT: Duration = Duration::from_secs(60);

/// One change to a policy file, the arguments of `crew_policy_set`: what is left out stays as the file has it.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PolicyEdit {
    pub scope: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub rules: Option<Vec<Value>>,
    #[serde(default)]
    pub notify: Option<Value>,
    #[serde(default)]
    pub budget: Option<Value>,
    #[serde(default)]
    pub delegation: Option<Value>,
    #[serde(default)]
    pub allow_unattended_engines: Option<bool>,
    #[serde(default)]
    pub grant_ttl_minutes: Option<u32>,
}

/// An event of the timeline, as a trigger's source would hand it to the gate.
#[derive(Debug, Clone, Deserialize)]
pub struct SimEvent {
    /// Unix seconds on the gate's clock: the cooldown and the hourly count read it.
    pub at: u64,
    /// `schedule`, `interval`, `webhook`, `github`, `file` or `service`; left out, the kind of the trigger.
    #[serde(default)]
    pub kind: Option<String>,
    /// The trigger's id; left out, the first enabled trigger of that kind.
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default)]
    pub text: String,
    /// What makes two events one (a delivery id): claimed once per trigger.
    #[serde(default)]
    pub key: Option<String>,
    /// For a `github` event: the repository it is about (`owner/name`).
    #[serde(default)]
    pub repo: Option<String>,
}

/// What to rehearse.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Request {
    pub crewmate: String,
    /// The replay file's text.
    pub replay: String,
    /// What the report calls the replay (`task:<id>`, a file name).
    #[serde(default)]
    pub replay_ref: String,
    /// The change under test: policy files...
    #[serde(default)]
    pub policy: Vec<PolicyEdit>,
    /// ...and the crewmate's triggers, replaced as a whole.
    #[serde(default)]
    pub triggers: Option<Vec<Value>>,
    /// The timeline. Empty: one task, started now.
    #[serde(default)]
    pub events: Vec<SimEvent>,
    /// For the one task: `owner` (the default), `automatic`, `stranger` or `delegated`.
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    /// For the one task: it is read-only (`Task::read_only`), and the report says which calls hostd refused.
    #[serde(default)]
    pub read_only: bool,
    /// Keep the scratch directories for inspection.
    #[serde(default)]
    pub keep: bool,
}

pub(crate) fn invalid(field: &str, text: impl Into<String>) -> Coded {
    let text = text.into();
    Coded::new(INVALID, json!({"field": field, "reason": text}), text)
}

/// What a dry run's hub knows: the recorded turn its engine plays, and the steps it reports.
pub(crate) struct Session {
    replay: Arc<Replay>,
    steps: Mutex<Vec<Step>>,
    /// The event the steps being recorded belong to, and how many calls it had so far.
    at: Mutex<(String, usize)>,
    /// Tasks that were held or denied once: their later calls are marked.
    stopped: Mutex<HashSet<String>>,
}

impl Session {
    pub(crate) fn new(replay: Replay) -> Arc<Self> {
        Arc::new(Self {
            replay: Arc::new(replay),
            steps: Mutex::new(vec![]),
            at: Mutex::new((String::new(), 0)),
            stopped: Mutex::new(HashSet::new()),
        })
    }

    pub(crate) fn replay(&self) -> &Arc<Replay> {
        &self.replay
    }

    fn begin(&self, event: usize) {
        *self.at.lock() = (format!("e{event}"), 0);
    }

    fn push(&self, mut step: Step) {
        let mut steps = self.steps.lock();
        step.n = steps.len() + 1;
        steps.push(step);
    }

    /// What hostd decides for a tool call the recording reports: the decision `approval::decide` starts from, with
    /// nobody asked.
    pub(crate) fn decided(
        &self,
        hub: &Hub,
        crewmate_id: &str,
        task_id: &str,
        work: &Path,
        tool: &str,
        args: &Value,
    ) {
        let pane = pane::key(crewmate_id, task_id);
        let payload = json!({"tool_name": tool, "tool_input": args});
        let auto = approval::classify_pane(hub, &pane, &payload);
        let decision = decision_of(&auto);
        let task = hub.crew.store.task(crewmate_id, task_id);
        let call = Call {
            tool,
            input: args,
            work_dir: Some(work),
            no_auto: task.as_ref().is_some_and(Task::untrusted),
        };
        let label = hub
            .crew
            .store
            .load_crewmate(crewmate_id)
            .ok()
            .and_then(|c| {
                let project = approval::project_key_of(&c);
                hub.crew.policy.label(
                    &approval::who_of(&c, task.as_ref(), project.as_deref()),
                    &call,
                )
            });
        let kind =
            journal::classify::classify_reading(&call, &journal::classify::commands(&call), label);
        let held = decision.decision != "allow";
        let after_stop = {
            let mut stopped = self.stopped.lock();
            let already = stopped.contains(task_id);
            if held {
                stopped.insert(task_id.to_string());
            }
            already
        };
        let key = {
            let mut at = self.at.lock();
            at.1 += 1;
            format!("{}.c{}", at.0, at.1)
        };
        self.push(Step {
            kind: "call",
            key,
            task: Some(task_id.to_string()),
            tool: Some(tool.to_string()),
            input: Some(one_line(args)),
            class: serde_json::to_value(kind.class)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string)),
            action: kind.action.map(str::to_string),
            action_hash: held.then(|| approval::action_hash_of(hub, &pane, tool, args)),
            decision: Some(decision),
            after_stop,
            ..Step::default()
        });
    }
}

/// The input of a call as one line of at most 200 characters: what it acts on (a command, a path, an address), else its
/// first text.
fn one_line(input: &Value) -> String {
    let obj = input.as_object();
    let text = [
        "command",
        "cmd",
        "file_path",
        "path",
        "url",
        "pattern",
        "query",
    ]
    .iter()
    .find_map(|k| obj?.get(*k)?.as_str())
    .or_else(|| obj?.values().find_map(Value::as_str))
    .map_or_else(|| input.to_string(), str::to_string);
    text.replace('\n', " ").chars().take(200).collect()
}

fn decision_of(auto: &Auto) -> Decision {
    match auto {
        Auto::Allow(source) => Decision {
            decision: "allow",
            source: (*source).to_string(),
            rule: None,
            scope: None,
            rail: None,
            conditions: None,
        },
        Auto::Hold(rail) => Decision {
            decision: "hold",
            source: if rail.is_some() { "rail" } else { "mode" }.into(),
            rule: None,
            scope: None,
            rail: rail.map(str::to_string),
            conditions: None,
        },
        Auto::Rule(hit) => Decision {
            decision: match hit.effect {
                Effect::Allow => "allow",
                Effect::Hold => "hold",
                Effect::Deny => "deny",
            },
            source: if hit.scope == "default" {
                "default"
            } else {
                "policy"
            }
            .into(),
            rule: Some(hit.id.clone()),
            scope: Some(hit.scope.to_string()),
            rail: None,
            conditions: hit.conditions_value(),
        },
        // Full bypass runs what another mode would have held; the audit names what it stood in front of.
        Auto::Full { rail, rule } => Decision {
            decision: "allow",
            source: super::full_bypass::SOURCE.into(),
            rule: rule.as_ref().map(|h| h.id.clone()),
            scope: rule.as_ref().map(|h| h.scope.to_string()),
            rail: rail.map(str::to_string),
            conditions: None,
        },
        Auto::FullAnswered => Decision {
            decision: "deny",
            source: super::full_bypass::SOURCE.into(),
            rule: None,
            scope: None,
            rail: None,
            conditions: None,
        },
    }
}

/// A scratch directory, removed when it is dropped unless it is kept.
pub(crate) struct Scratch {
    pub(crate) dir: PathBuf,
    keep: bool,
}

impl Scratch {
    pub(crate) fn new(keep: bool) -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("atlas-dry-run-{}", crate::paths::new_id()));
        std::fs::create_dir_all(&dir)?;
        #[cfg(unix)]
        std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(Self { dir, keep })
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// What one run of the script left.
struct Once {
    steps: Vec<Step>,
    engine: String,
    usage: Option<Value>,
}

/// The recording `reference` (`task:<id>[:<turn>]`) of crewmate `id` in the hostd directory `live`, read without opening
/// the store (which may move a legacy folder): for a command line that has no hostd to ask.
pub fn recording(live: &Path, id: &str, reference: &str) -> Option<String> {
    if !crate::crew::store::groups::valid_id(id) {
        return None;
    }
    let base = ["crew", "bots"]
        .iter()
        .map(|d| live.join(d))
        .find(|d| d.is_dir())?;
    crate::crew::record::read_from(&base.join(id).join("transcripts"), reference)
}

/// Rehearse `req` against the hostd directory `live`, which is only read.
pub async fn run(live: &Path, req: &Request) -> Result<Report, Coded> {
    if !crate::crew::store::groups::valid_id(&req.crewmate) {
        return Err(invalid(
            "crewmate",
            format!("crewmate {} not found", req.crewmate),
        ));
    }
    let parsed = script::parse(&req.replay, None)?;
    let overlay = !req.policy.is_empty() || req.triggers.is_some();
    let before = run_once(live, req, &parsed.replay, false).await?;
    let mut steps = before.steps.clone();
    let after = if overlay {
        let after = run_once(live, req, &parsed.replay, true).await?;
        steps = merge(&before.steps, after.steps.clone());
        after
    } else {
        before
    };
    let summary = Report::summarise(&steps);
    Ok(Report {
        report: 1,
        id: format!("dr_{}", &crate::paths::new_id()[..8]),
        crewmate: req.crewmate.clone(),
        engine: after.engine,
        replay: ReplayInfo {
            reference: req.replay_ref.clone(),
            format: parsed.version,
            origin: parsed.origin,
            body: parsed.replay.body.name(),
            cli: parsed.cli,
        },
        overlay: req
            .policy
            .iter()
            .map(|p| match &p.id {
                Some(id) => format!("policy:{}:{id}", p.scope),
                None => format!("policy:{}", p.scope),
            })
            .chain(req.triggers.iter().map(|_| "triggers".to_string()))
            .collect(),
        spent: json!({"tokens": 0, "usd": 0}),
        recorded_usage: after.usage,
        steps,
        summary,
    })
}

/// The run with the change, each step beside what the run without it said at the same place.
fn merge(before: &[Step], after: Vec<Step>) -> Vec<Step> {
    let mut seen = HashSet::new();
    let mut out: Vec<Step> = after
        .into_iter()
        .map(|mut s| {
            if let Some(b) = before.iter().find(|b| b.key == s.key) {
                seen.insert(b.key.clone());
                s.changed = b.outcome() != s.outcome();
                s.before = Some(b.as_before());
            } else {
                s.changed = true;
            }
            s
        })
        .collect();
    for b in before.iter().filter(|b| !seen.contains(&b.key)) {
        let mut s = b.clone();
        s.removed = true;
        s.changed = true;
        s.before = Some(b.as_before());
        s.decision = None;
        s.n = out.len() + 1;
        out.push(s);
    }
    for (i, s) in out.iter_mut().enumerate() {
        s.n = i + 1;
    }
    out
}

async fn run_once(
    live: &Path,
    req: &Request,
    replay: &Replay,
    overlay: bool,
) -> Result<Once, Coded> {
    let scratch = Scratch::new(req.keep).map_err(|e| invalid("scratch", e.to_string()))?;
    snapshot::take(live, &req.crewmate, &scratch.dir)?;
    let hub = Hub::scratch(&scratch.dir).map_err(|e| invalid("scratch", e.to_string()))?;
    let session = Session::new(replay.clone());
    hub.crew.set_dry_run(session.clone());
    let id = req.crewmate.as_str();
    // A crewmate that runs its agent in a terminal runs the engine of the same name headless here: a dry run has no pty.
    let mut crewmate = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|e| invalid("crewmate", e.to_string()))?;
    if crewmate.engine.is_none() {
        crewmate.engine = Some(crate::crew::store::EngineConfig {
            kind: crewmate.agent.clone(),
            provider: None,
            base_url: None,
            model: None,
            settings: Default::default(),
        });
        hub.crew
            .store
            .save_crewmate(&crewmate)
            .map_err(|e| invalid("crewmate", e.to_string()))?;
    }
    if overlay {
        apply(&hub, req)?;
    }
    drive(&hub, &session, req).await?;
    settle(&hub, id).await;
    let steps = std::mem::take(&mut *session.steps.lock());
    let engine = crewmate
        .engine
        .as_ref()
        .map_or_else(|| crewmate.agent.clone(), |e| e.kind.clone());
    let usage = hub
        .crew
        .store
        .read_tasks(id, 1000)
        .iter()
        .rev()
        .find_map(|t| t.usage.as_ref())
        .and_then(|u| serde_json::to_value(u).ok());
    Ok(Once {
        steps,
        engine,
        usage,
    })
}

/// Put the change under test in the scratch hub: the same code `crew_policy_set` runs, and the crewmate's triggers.
fn apply(hub: &Arc<Hub>, req: &Request) -> Result<(), Coded> {
    use crate::crew::handlers::policy::{Changes, set};
    for p in &req.policy {
        let changes = Changes {
            rules: p.rules.clone(),
            notify: p.notify.clone(),
            budget: p.budget.clone(),
            delegation: p.delegation.clone(),
            allow_unattended_engines: p.allow_unattended_engines,
            grant_ttl_minutes: p.grant_ttl_minutes,
            // A dry run never touches a firewall.
            egress: None,
            capture_sandbox: None,
            // How long a held call waits is no decision a replay makes.
            approvals: None,
        };
        set(hub, p.scope.clone(), p.id.clone(), changes, "dry_run").map_err(|e| {
            let text = format!("{e:?}");
            invalid("policy", text)
        })?;
    }
    if let Some(list) = &req.triggers {
        let mut triggers = Vec::new();
        for (i, v) in list.iter().enumerate() {
            let t: Trigger = serde_json::from_value(v.clone())
                .map_err(|e| invalid("triggers", format!("trigger {}: {e}", i + 1)))?;
            crate::crew::triggers::validate_trigger(&t).map_err(|e| invalid("triggers", e))?;
            triggers.push(t);
        }
        let mut c = hub
            .crew
            .store
            .load_crewmate(&req.crewmate)
            .map_err(|e| invalid("crewmate", e.to_string()))?;
        c.triggers = triggers;
        hub.crew
            .store
            .save_crewmate(&c)
            .map_err(|e| invalid("triggers", e.to_string()))?;
    }
    Ok(())
}

fn kind_of(t: &TriggerKind) -> Option<(Kind, &'static str)> {
    Some(match t {
        TriggerKind::Schedule { .. } => (Kind::Schedule, "schedule"),
        TriggerKind::Interval { .. } => (Kind::Interval, "interval"),
        TriggerKind::Webhook { .. } => (Kind::Webhook, "webhook"),
        TriggerKind::Github { .. } => (Kind::Github, "github"),
        TriggerKind::File { .. } => (Kind::File, "file"),
        TriggerKind::Service { .. } => (Kind::Service, "service"),
        TriggerKind::Crewmate { .. } => return None,
    })
}

async fn drive(hub: &Arc<Hub>, session: &Arc<Session>, req: &Request) -> Result<(), Coded> {
    let id = req.crewmate.as_str();
    if req.events.is_empty() {
        session.begin(0);
        let (task_id, _) = start_one(hub, req)?;
        end_step(hub, session, id, &task_id).await;
        return Ok(());
    }
    for (i, ev) in req.events.iter().enumerate() {
        session.begin(i);
        let crewmate = hub
            .crew
            .store
            .load_crewmate(id)
            .map_err(|e| invalid("crewmate", e.to_string()))?;
        let want = ev.kind.as_deref();
        let trigger = crewmate
            .triggers
            .iter()
            .filter(|t| t.enabled)
            .find(|t| match (&ev.trigger, kind_of(&t.kind)) {
                (Some(id), Some(_)) => &t.id == id,
                (None, Some((_, name))) => want.is_none_or(|w| w == name),
                _ => false,
            })
            .ok_or_else(|| {
                invalid(
                    "events",
                    format!(
                        "event {}: the crewmate has no enabled trigger{} to give it to",
                        i + 1,
                        want.map(|k| format!(" of kind {k}")).unwrap_or_default()
                    ),
                )
            })?;
        let (kind, name) = kind_of(&trigger.kind).expect("matched above");
        let github_text;
        let event = match kind {
            Kind::Webhook => Event::stranger(kind, "a webhook request body", &ev.text, None),
            Kind::Github => {
                let repo_of_trigger = match &trigger.kind {
                    TriggerKind::Github { repo, .. } => repo.as_str(),
                    _ => "",
                };
                github_text = crate::crew::triggers::untrusted_event("a GitHub event", &ev.text);
                Event::github(
                    &github_text,
                    ev.repo.as_deref().unwrap_or(repo_of_trigger),
                    None,
                )
            }
            _ => Event::own(kind, &ev.text),
        };
        let event = match &ev.key {
            Some(k) => event.keyed(k),
            None => event,
        };
        let verdict = gate::gate(hub, id, &trigger.id, ev.at, event);
        let (word, reason, task) = match &verdict {
            Verdict::Fired(t) => ("fired", None, Some(t.clone())),
            Verdict::Skipped(r) => ("skipped", Some(r.name().to_string()), None),
            Verdict::Held => ("held", None, None),
            Verdict::Gone => ("gone", None, None),
            Verdict::Failed(e) => ("failed", Some(e.clone()), None),
        };
        session.push(Step {
            kind: "event",
            key: format!("e{i}"),
            event: Some(format!("{name}:{}", trigger.id)),
            at: Some(ev.at),
            verdict: Some(word.into()),
            reason,
            task: task.clone(),
            ..Step::default()
        });
        if let Some(task_id) = task {
            end_step(hub, session, id, &task_id).await;
        }
    }
    Ok(())
}

/// The one task of a rehearsal with no timeline.
fn start_one(hub: &Arc<Hub>, req: &Request) -> Result<(String, Task), Coded> {
    use crate::crew::policy::Origin;
    let id = req.crewmate.as_str();
    let crewmate = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|e| invalid("crewmate", e.to_string()))?;
    let mut task = Task::new(
        "dry_run",
        req.prompt.clone().unwrap_or_else(|| "(dry run)".into()),
    );
    task.ts = crate::crew::now_s();
    task.read_only = req.read_only;
    match req.origin.as_deref().unwrap_or("owner") {
        "owner" => {}
        "automatic" => task.started_by = Some(Origin::Automatic),
        "delegated" => task.started_by = Some(Origin::Delegated),
        "stranger" => {
            task.started_by = Some(Origin::Stranger);
            task.no_auto = true;
            task.run.taint = Some(Taint::no_auto("a dry run"));
        }
        other => {
            return Err(invalid(
                "origin",
                format!("origin is owner, automatic, stranger or delegated, not {other:?}"),
            ));
        }
    }
    hub.crew
        .store
        .append_task(id, &task)
        .map_err(|e| invalid("task", e.to_string()))?;
    runner::enqueue(hub, &hub.crew.store, &crewmate, task.clone());
    Ok((task.id.clone(), task))
}

/// Wait for the task to leave the queue and the agent, and say how it ended.
async fn end_step(hub: &Arc<Hub>, session: &Arc<Session>, crewmate_id: &str, task_id: &str) {
    let deadline = tokio::time::Instant::now() + TASK_WAIT;
    let task = loop {
        let t = hub.crew.store.task(crewmate_id, task_id);
        match t {
            Some(t) if !matches!(t.state, TaskState::Queued | TaskState::Running) => break Some(t),
            _ if tokio::time::Instant::now() > deadline => break None,
            _ => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    };
    let key = format!("{}.end", session.at.lock().0);
    let step = match task {
        Some(t) => Step {
            kind: "end",
            key,
            task: Some(task_id.to_string()),
            state: serde_json::to_value(t.state)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string)),
            reply: t.result.as_deref().map(|r| r.chars().take(200).collect()),
            error: t.error.clone(),
            ..Step::default()
        },
        None => Step {
            kind: "end",
            key,
            task: Some(task_id.to_string()),
            state: Some("timeout".into()),
            ..Step::default()
        },
    };
    session.push(step);
}

/// End what is still running or waiting on a person, so no worker outlives the rehearsal.
async fn settle(hub: &Arc<Hub>, crewmate_id: &str) {
    runner::cancel_all(hub, "dry run over");
    for t in hub.crew.store.read_tasks(crewmate_id, 1000) {
        if matches!(t.state, TaskState::Queued | TaskState::WaitingAction) {
            let _ = runner::cancel(hub, &hub.crew.store, crewmate_id, &t.id);
        }
    }
    for _ in 0..200 {
        if hub.crew.runners.running_tasks(crewmate_id).is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
