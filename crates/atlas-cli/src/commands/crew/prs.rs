//! `atlas crew prs <ssh-target>`: the pull requests of the crew's finished tasks, merging them, and watching one until it
//! merges (#1236, #1247). It asks the running hostd through its client (`atlas hostd --crew-call`), as the crew user, the
//! same commands the desktop and the phone send. A crewmate's own `atlas` is refused by hostd.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::{SshPort, resources::script};
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct PrsArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print the reply as JSON
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// List the open pull requests of finished tasks, with what keeps each from merging
    Ready,
    /// Merge pull requests in the order given (`<url>` or `<url>@<head commit>`)
    Merge {
        #[arg(required = true, value_name = "URL[@SHA]")]
        prs: Vec<String>,
        /// Say what would be merged and why not, and merge nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Have a crewmate fix a pull request's failed checks and review comments until it merges
    Watch {
        /// The crewmate's id
        crewmate: String,
        /// The pull request's address on GitHub
        url: String,
        /// Stop watching
        #[arg(long)]
        off: bool,
    },
}

/// `https://github.com/o/r/pull/7` as `("o/r", 7)`.
fn pr_of(url: &str) -> Result<(String, u64)> {
    url.strip_prefix("https://github.com/")
        .and_then(|p| p.split_once("/pull/"))
        .and_then(|(repo, n)| Some((repo.to_string(), n.parse().ok()?)))
        .with_context(|| t!("cmd_crew_prs_bad_url", url = url))
}

/// What `crew_prs_merge` is sent for `wanted`: the head named after `@`, else the one the list shows now.
fn pressed(wanted: &[String], ready: &Value) -> Result<Vec<Value>> {
    wanted
        .iter()
        .map(|w| {
            let (url, head) = match w.split_once('@') {
                Some((url, head)) => (url, head.to_string()),
                None => {
                    let head = ready["prs"]
                        .as_array()
                        .and_then(|p| p.iter().find(|p| p["url"] == w.as_str()))
                        .and_then(|p| p["head"].as_str())
                        .with_context(|| t!("cmd_crew_prs_not_listed", url = w.as_str()))?;
                    (w.as_str(), head.to_string())
                }
            };
            Ok(json!({"url": url, "head": head}))
        })
        .collect()
}

impl PrsArgs {
    async fn call(&self, cmd: &str, args: Value) -> Result<Value> {
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec(&script(cmd, &args))
            .await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            bail!(
                "{}",
                t!(
                    "cmd_crew_prs_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        serde_json::from_str(o.stdout.trim()).with_context(|| {
            t!(
                "cmd_crew_prs_failed",
                target = self.ssh_target.as_str(),
                reason = o.stdout.trim()
            )
        })
    }
}

/// One line per pull request: its address and where it stands (hostd's codes, which `--json` also carries).
fn lines(rows: &Value) -> Vec<String> {
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            let state = p["outcome"]
                .as_str()
                .or_else(|| p["ready"].as_bool().filter(|r| *r).map(|_| "ready"))
                .unwrap_or("blocked");
            let why = p["blocker"]["code"]
                .as_str()
                .or(p["code"].as_str())
                .map(|c| format!(" ({c})"))
                .unwrap_or_default();
            format!("{}  {state}{why}", p["url"].as_str().unwrap_or("?"))
        })
        .collect()
}

impl AtlasCommand for PrsArgs {
    async fn run(self) -> Result<()> {
        let reply = match &self.action {
            Action::Ready => self.call("crew_prs_ready", json!({})).await?,
            Action::Merge { prs, dry_run } => {
                let ready = if prs.iter().all(|p| p.contains('@')) {
                    Value::Null
                } else {
                    self.call("crew_prs_ready", json!({})).await?
                };
                self.call(
                    "crew_prs_merge",
                    json!({"prs": pressed(prs, &ready)?, "dry_run": dry_run}),
                )
                .await?
            }
            Action::Watch { crewmate, url, off } => {
                let (repo, number) = pr_of(url)?;
                self.call(
                    "crewmate_pr_watch",
                    json!({"crewmate": crewmate, "repo": repo, "number": number, "enabled": !off}),
                )
                .await?
            }
        };
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            return Ok(());
        }
        let out = match &self.action {
            Action::Ready => lines(&reply["prs"]),
            Action::Merge { .. } => lines(&reply["results"]),
            Action::Watch { off: false, .. } => vec![t!("cmd_crew_prs_watching")],
            Action::Watch { off: true, .. } => vec![t!("cmd_crew_prs_not_watching")],
        };
        if out.is_empty() {
            println!("{}", t!("cmd_crew_prs_none"));
        }
        for l in out {
            println!("{l}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_carries_the_head_named_or_the_one_listed_and_never_guesses() {
        let listed = json!({"prs": [{"url": "https://github.com/o/r/pull/1", "head": "a1"}]});
        let got = pressed(
            &[
                "https://github.com/o/r/pull/1".into(),
                "https://github.com/o/r/pull/2@b2".into(),
            ],
            &listed,
        )
        .unwrap();
        assert_eq!(got[0]["head"], "a1");
        assert_eq!(
            got[1],
            json!({"url": "https://github.com/o/r/pull/2", "head": "b2"})
        );
        assert!(pressed(&["https://github.com/o/r/pull/3".into()], &listed).is_err());
    }
}
