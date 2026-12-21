//! What a dry run reports: one document for the CLI (`--json`), the wire reply and the MCP tool.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Value, json};

/// What hostd decides for a call: the audit's `approval_decision` vocabulary (`Auto` and `Hit`, as they are).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Decision {
    /// `allow`, `hold` (a person is asked) or `deny`.
    pub decision: &'static str,
    /// `rail`, `policy` (a rule of a file), `default` (a rule hostd ships), `mode` or `grant`.
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The file of the rule: `crew`, `project`, `crewmate`, `repo`, `parent` or `default`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// `protected_path` or `no_auto`, for a call a rail holds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rail: Option<String>,
    /// For a merge a conditional hold (`conditions` of a rule) holds: what the pull request must show for the call to run,
    /// `[{rule, required}]`. A dry run reads no pull request, so the call is reported as held.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conditions: Option<Value>,
}

impl Decision {
    /// One line that two runs can be compared by.
    pub fn outcome(&self) -> String {
        let mut s = format!("{} by {}", self.decision, self.source);
        if let Some(r) = &self.rule {
            s.push_str(&format!(" {r}"));
        }
        if let Some(r) = &self.rail {
            s.push_str(&format!(" {r}"));
        }
        if self.conditions.is_some() {
            s.push_str(" (unless its conditions hold)");
        }
        s
    }
}

/// One step of a run, in the order it happened. `kind`: `event` (the gate's verdict on an event), `call` (the decision
/// on a tool call of the replay) or `end` (how the task ended).
#[derive(Debug, Clone, Serialize, Default)]
pub struct Step {
    pub n: usize,
    pub kind: &'static str,
    /// Which step this is in another run of the same script (`e1`, `e1.c3`, `e1.end`).
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    /// `fired`, `skipped`, `held`, `gone` or `failed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    /// Why an event started nothing: the gate's reason (`cooldown`, `rate`, `budget`, `duplicate`, `cap`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The call's input as one line (at most 200 characters).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// `read`, `write` or `external` (the tool-call journal's classes).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// For an external call, which action of the list (`git_push`, `gh_pr_create`, ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<Decision>,
    /// What a person would be asked to approve: the hash an answer is bound to (`agent_approve {action_hash}`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_hash: Option<String>,
    /// A call after the first one that was held or denied: a real agent would have taken another path.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub after_stop: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What the run without the change said at this step (a decision for a call, else the outcome text).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// A step of the run without the change that the run with it never reached.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

impl Step {
    /// What two runs are compared by at this step.
    pub fn outcome(&self) -> String {
        match self.kind {
            "call" => self
                .decision
                .as_ref()
                .map(Decision::outcome)
                .unwrap_or_default(),
            "event" => match &self.reason {
                Some(r) => format!("{} {r}", self.verdict.as_deref().unwrap_or_default()),
                None => self.verdict.clone().unwrap_or_default(),
            },
            _ => self.state.clone().unwrap_or_default(),
        }
    }

    /// The comparison value stored as `before` in the run with the change.
    pub fn as_before(&self) -> Value {
        match &self.decision {
            Some(d) => serde_json::to_value(d).unwrap_or(Value::Null),
            None => json!(self.outcome()),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayInfo {
    #[serde(rename = "ref")]
    pub reference: String,
    pub format: u64,
    /// `recorded`, `vendor` or `authored`.
    pub origin: String,
    pub body: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Summary {
    pub events: BTreeMap<String, usize>,
    pub calls: BTreeMap<String, usize>,
    /// Steps whose outcome differs from the run without the change.
    pub changed: usize,
    /// Calls after the first held or denied one, counted apart from `calls`.
    pub after_stop: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub report: u32,
    pub id: String,
    pub crewmate: String,
    /// The engine kind of the crewmate: what `can_ask` and the rules saw.
    pub engine: String,
    pub replay: ReplayInfo,
    /// What the run tried: `policy:crew`, `policy:crewmate:<id>`, `triggers`.
    pub overlay: Vec<String>,
    /// Always zero: a dry run starts no process and opens no connection.
    pub spent: Value,
    /// What the recording says its real run used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recorded_usage: Option<Value>,
    pub steps: Vec<Step>,
    pub summary: Summary,
}

impl Report {
    /// The summary of `steps`.
    pub fn summarise(steps: &[Step]) -> Summary {
        let mut s = Summary::default();
        for st in steps.iter().filter(|s| !s.removed) {
            match st.kind {
                "event" => {
                    *s.events
                        .entry(st.verdict.clone().unwrap_or_default())
                        .or_default() += 1;
                }
                "call" if st.after_stop => s.after_stop += 1,
                "call" => {
                    *s.calls
                        .entry(st.decision.as_ref().map_or("", |d| d.decision).to_string())
                        .or_default() += 1;
                }
                _ => {}
            }
        }
        s.changed = steps.iter().filter(|s| s.changed).count();
        s
    }

    /// A table for a person: the changed steps first when there are any.
    pub fn text(&self) -> String {
        let mut out = format!(
            "dry run {} of {} on {} ({} replay {}): {} tokens spent\n",
            self.id, self.crewmate, self.engine, self.replay.origin, self.replay.reference, 0
        );
        let line = |s: &Step| {
            let what = match s.kind {
                "event" => format!("event {}", s.event.as_deref().unwrap_or("")),
                "call" => format!(
                    "{} {}",
                    s.tool.as_deref().unwrap_or(""),
                    s.input.as_deref().unwrap_or("")
                ),
                _ => "task end".to_string(),
            };
            let after = if s.after_stop { " (after a stop)" } else { "" };
            match &s.before {
                Some(b) if s.changed => format!(
                    "{:>3} {what}: {} -> {}{after}\n",
                    s.n,
                    before_text(b),
                    s.outcome()
                ),
                _ => format!("{:>3} {what}: {}{after}\n", s.n, s.outcome()),
            }
        };
        for s in self.steps.iter().filter(|s| s.changed || s.removed) {
            out.push_str(&line(s));
        }
        if self.summary.changed == 0 && !self.overlay.is_empty() {
            out.push_str("no decision changed\n");
        }
        for s in self.steps.iter().filter(|s| !s.changed && !s.removed) {
            out.push_str(&line(s));
        }
        out
    }
}

fn before_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        _ => {
            let d = &v["decision"];
            let mut s = format!(
                "{} by {}",
                d.as_str().unwrap_or("?"),
                v["source"].as_str().unwrap_or("?")
            );
            if let Some(r) = v["rule"].as_str() {
                s.push_str(&format!(" {r}"));
            }
            if let Some(r) = v["rail"].as_str() {
                s.push_str(&format!(" {r}"));
            }
            s
        }
    }
}
