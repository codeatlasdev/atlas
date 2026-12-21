//! `atlas crew dry-run`, `replays`, `record` and `eval` (R11, #708): rehearse a policy, trigger or budget change against a
//! recorded task without a token spent or a repository touched, and run the scenario suite.
//!
//! `dry-run` and `eval` run in this process: they read the hostd directory (`--dir`, default the one `atlas hostd` uses)
//! and write nothing in it, so they need no running hostd. `replays` and `record` ask the running hostd.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use atlas_host::HostClient;
use atlas_host::crew::dry_run::{self, PolicyEdit, Request, SimEvent};
use atlas_i18n::t;
use clap::Args;
use serde_json::{Value, json};

use super::AtlasCommand;

/// The exit status of `--fail-on-change` when a decision moved.
const CHANGED: i32 = 3;

#[derive(Debug, Args)]
pub struct DryRunArgs {
    /// The crewmate (its id)
    pub crewmate: String,
    /// What to replay: a replay file, or `task:<id>[:<turn>]` for a recording of the crewmate
    #[arg(long)]
    pub replay: String,
    /// The policy change to try: a JSON file with the arguments of `crew_policy_set` (an object, or a list of them)
    #[arg(long = "policy")]
    pub policy: Vec<PathBuf>,
    /// The crewmate's triggers to try, as a JSON list
    #[arg(long)]
    pub triggers: Option<PathBuf>,
    /// A timeline of events: a JSON list of `{at, kind?, trigger?, text?, key?, repo?}`
    #[arg(long)]
    pub events: Option<PathBuf>,
    /// Who starts the one task when there are no events: owner, automatic, stranger or delegated
    #[arg(long)]
    pub origin: Option<String>,
    /// The task's prompt when there are no events
    #[arg(long)]
    pub prompt: Option<String>,
    /// The one task is read-only: the report lists the calls hostd refuses it (the rule `read_only`)
    #[arg(long)]
    pub read_only: bool,
    /// The hostd directory to read (default: this computer's)
    #[arg(long)]
    pub dir: Option<PathBuf>,
    /// Exit with status 3 when a change moves any decision
    #[arg(long)]
    pub fail_on_change: bool,
    /// Keep the scratch directories for inspection
    #[arg(long)]
    pub keep: bool,
    /// Print the report as JSON
    #[arg(long)]
    pub json: bool,
}

fn dir_of(dir: Option<PathBuf>) -> PathBuf {
    dir.unwrap_or_else(atlas_host::paths::base)
}

fn read_json(path: &PathBuf) -> Result<Value> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    serde_json::from_str(&text).with_context(|| path.display().to_string())
}

fn list(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a,
        other => vec![other],
    }
}

impl AtlasCommand for DryRunArgs {
    async fn run(self) -> Result<()> {
        let dir = dir_of(self.dir);
        let replay = match self.replay.strip_prefix("task:") {
            Some(_) => {
                dry_run::recording(&dir, &self.crewmate, &self.replay).with_context(|| {
                    t!(
                        "cmd_crew_dry_run_no_recording",
                        replay = self.replay.as_str(),
                        crewmate = self.crewmate.as_str()
                    )
                })?
            }
            None => std::fs::read_to_string(&self.replay).with_context(|| self.replay.clone())?,
        };
        let mut policy = vec![];
        for f in &self.policy {
            for v in list(read_json(f)?) {
                policy.push(
                    serde_json::from_value::<PolicyEdit>(v)
                        .with_context(|| f.display().to_string())?,
                );
            }
        }
        let events: Vec<SimEvent> = match &self.events {
            Some(f) => {
                serde_json::from_value(read_json(f)?).with_context(|| f.display().to_string())?
            }
            None => vec![],
        };
        let triggers = match &self.triggers {
            Some(f) => Some(list(read_json(f)?)),
            None => None,
        };
        let req = Request {
            crewmate: self.crewmate,
            replay,
            replay_ref: self.replay,
            policy,
            triggers,
            events,
            origin: self.origin,
            prompt: self.prompt,
            read_only: self.read_only,
            keep: self.keep,
        };
        let report = match dry_run::run(&dir, &req).await {
            Ok(r) => r,
            Err(e) => bail!("{}", e.message),
        };
        if self.json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            // i18n-ignore: the report's words are the protocol's (decision, source, rule ids), like the audit's
            print!("{}", report.text());
        }
        if self.fail_on_change && report.summary.changed > 0 {
            std::process::exit(CHANGED);
        }
        Ok(())
    }
}

#[derive(Debug, Args)]
pub struct ReplaysArgs {
    /// The crewmate (its id)
    pub crewmate: String,
    /// The hostd directory of the running hostd (default: this computer's)
    #[arg(long)]
    pub dir: Option<PathBuf>,
    /// Print the reply as JSON
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for ReplaysArgs {
    async fn run(self) -> Result<()> {
        let c = HostClient::connect_dir(&dir_of(self.dir), "cli").await?;
        let v = c
            .call("crew_replays", json!({"crewmate": self.crewmate}))
            .await?;
        if self.json {
            println!("{}", serde_json::to_string_pretty(&v)?);
        } else {
            // i18n-ignore: file names and sizes, the same as `--json`
            println!(
                "recording {}",
                if v["recording"]["enabled"] == true {
                    "on"
                } else {
                    "off"
                }
            );
            for r in v["replays"].as_array().into_iter().flatten() {
                // i18n-ignore: file names and sizes, the same as `--json`
                println!("{}  {} bytes", r["ref"].as_str().unwrap_or(""), r["bytes"]);
            }
        }
        Ok(())
    }
}

#[derive(Debug, Args)]
pub struct RecordArgs {
    /// The crewmate (its id)
    pub crewmate: String,
    /// `on` or `off`
    pub state: String,
    /// How many recordings to keep (1 to 200, default 20)
    #[arg(long)]
    pub keep: Option<usize>,
    /// The hostd directory of the running hostd (default: this computer's)
    #[arg(long)]
    pub dir: Option<PathBuf>,
}

impl AtlasCommand for RecordArgs {
    async fn run(self) -> Result<()> {
        let enabled = match self.state.as_str() {
            "on" => true,
            "off" => false,
            other => bail!("{}", t!("cmd_crew_record_state", state = other)),
        };
        let c = HostClient::connect_dir(&dir_of(self.dir), "cli").await?;
        let v = c
            .call(
                "crewmate_recording_set",
                json!({"id": self.crewmate, "enabled": enabled, "keep": self.keep}),
            )
            .await?;
        println!("{}", serde_json::to_string(&v)?);
        Ok(())
    }
}

#[derive(Debug, Args)]
pub struct EvalArgs {
    /// One scenario, A to H (default: all)
    #[arg(long)]
    pub scenario: Option<char>,
    /// Print the results as JSON
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for EvalArgs {
    async fn run(self) -> Result<()> {
        use atlas_host::crew::eval;
        let suite = eval::run(self.scenario)
            .await
            .map_err(|e| anyhow::anyhow!(e))?;
        // i18n-ignore: a file name in an error chain
        let baseline = serde_json::from_str(eval::BASELINE).context("baseline.json")?;
        let (regressions, improvements) = suite.against(&baseline);
        if self.json {
            let mut v = serde_json::to_value(&suite)?;
            v["regressions"] = json!(regressions);
            v["improvements"] = json!(improvements);
            println!("{}", serde_json::to_string_pretty(&v)?);
        } else {
            // i18n-ignore: the suite's table: scenario letters, scores and capability ids
            print!("{}", suite.table());
            for line in regressions.iter().chain(&improvements) {
                // i18n-ignore: names the bullet and its result
                println!("{line}");
            }
        }
        if !regressions.is_empty() {
            std::process::exit(1);
        }
        Ok(())
    }
}
