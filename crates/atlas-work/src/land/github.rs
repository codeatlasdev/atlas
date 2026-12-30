//! What GitHub says, through `gh`: the pull request of a branch, and every check of one commit (the rules of
//! `scripts/pr-merge-decide.ts`: the exact head, the newest run of each check, a required one that never ran is not
//! green).

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::time::Duration;

use atlas_core::sys::CommandExt;
use serde::Deserialize;
use serde_json::Value;

use super::tree::Repo;
use super::{Step, stop};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pr {
    pub number: u64,
    pub state: String,
    pub is_draft: bool,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    pub base_ref_name: String,
    #[serde(default)]
    pub is_cross_repository: bool,
}

const PR_FIELDS: &str = "number,state,isDraft,headRefName,headRefOid,baseRefName,isCrossRepository";

pub(crate) enum Checks {
    Green,
    Pending(Vec<String>),
    Red(Vec<String>),
}

pub(crate) struct Gh<'a> {
    repo: &'a Repo,
}

/// Why `gh` gave no answer.
enum Failed {
    /// No `gh`, or a remote that is not GitHub's.
    Elsewhere,
    Error(String),
}

impl<'a> Gh<'a> {
    pub(crate) fn new(repo: &'a Repo) -> Self {
        Self { repo }
    }

    fn on_github(&self) -> bool {
        self.repo
            .git(&["remote", "get-url", "origin"])
            .is_ok_and(|url| url.contains("github"))
    }

    fn run(&self, args: &[&str]) -> Result<String, Failed> {
        let mut tries = 0;
        loop {
            tries += 1;
            let out = Command::new("gh")
                .args(args)
                .current_dir(&self.repo.top)
                .envs(self.repo.env.iter().map(|(k, v)| (k, v)))
                .no_window()
                .output();
            let said = match out {
                Ok(o) if o.status.success() => {
                    return Ok(String::from_utf8_lossy(&o.stdout).into_owned());
                }
                Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && !self.on_github() => {
                    return Err(Failed::Elsewhere);
                }
                Err(e) => return Err(Failed::Error(format!("cannot run gh: {e}"))),
            };
            let transient = [
                "HTTP 500",
                "HTTP 502",
                "HTTP 503",
                "HTTP 504",
                "timeout",
                "connection reset",
                "EOF",
            ]
            .iter()
            .any(|t| said.contains(t));
            if transient && tries < 4 {
                std::thread::sleep(Duration::from_millis(500 * tries));
                continue;
            }
            return Err(Failed::Error(said));
        }
    }

    /// `None` for no pull request, and for a repository that is not on GitHub.
    pub(crate) fn pr(&self, name: &str) -> Step<Option<Pr>> {
        match self.run(&["pr", "view", name, "--json", PR_FIELDS]) {
            Ok(out) => serde_json::from_str(&out)
                .map(Some)
                .map_err(|e| unreadable(format!("gh pr view: {e}"))),
            Err(Failed::Elsewhere) => Ok(None),
            Err(Failed::Error(e)) if e.contains("no pull requests found") || !self.on_github() => {
                Ok(None)
            }
            Err(Failed::Error(e)) => Err(unreadable(format!("gh pr view {name}: {e}"))),
        }
    }

    /// Every pull request, open and not, in one call. Empty for a repository that is not on GitHub.
    pub(crate) fn prs(&self) -> Step<Vec<Pr>> {
        match self.run(&[
            "pr", "list", "--state", "all", "--limit", "300", "--json", PR_FIELDS,
        ]) {
            Ok(out) => {
                serde_json::from_str(&out).map_err(|e| unreadable(format!("gh pr list: {e}")))
            }
            Err(Failed::Elsewhere) => Ok(Vec::new()),
            Err(Failed::Error(_)) if !self.on_github() => Ok(Vec::new()),
            Err(Failed::Error(e)) => Err(unreadable(format!("gh pr list: {e}"))),
        }
    }

    /// Whether there is a GitHub to ask about checks.
    pub(crate) fn hosted(&self) -> bool {
        self.on_github()
            || self
                .run(&["api", "repos/{owner}/{repo}", "--jq", ".full_name"])
                .is_ok()
    }

    /// One JSON value per line of `gh api --paginate --jq`.
    fn list(&self, path: &str, jq: &str) -> Step<Vec<Value>> {
        match self.run(&["api", "--paginate", path, "--jq", jq]) {
            Ok(out) => out
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    serde_json::from_str(l).map_err(|e| unreadable(format!("gh api {path}: {e}")))
                })
                .collect(),
            Err(Failed::Elsewhere) => Ok(Vec::new()),
            // A branch without rules, or a plan without them.
            Err(Failed::Error(e)) if e.contains("HTTP 404") => Ok(Vec::new()),
            Err(Failed::Error(e)) => Err(unreadable(format!("gh api {path}: {e}"))),
        }
    }

    fn check_runs(&self, sha: &str) -> Step<Vec<Value>> {
        self.list(
            &format!("repos/{{owner}}/{{repo}}/commits/{sha}/check-runs?filter=all&per_page=100"),
            ".check_runs[]",
        )
    }

    fn statuses(&self, sha: &str) -> Step<Vec<Value>> {
        self.list(
            &format!("repos/{{owner}}/{{repo}}/commits/{sha}/statuses?per_page=100"),
            ".[]",
        )
    }

    /// Whether this repository checks commits at all: what makes "no check yet" pending instead of fine.
    fn checks_commits(&self, base: &str) -> Step<bool> {
        let workflows = format!("{base}:.github/workflows");
        if self.repo.git(&["cat-file", "-e", &workflows]).is_ok() {
            return Ok(true);
        }
        Ok(!self.check_runs(base)?.is_empty() || !self.statuses(base)?.is_empty())
    }

    /// Every check of `head`; `base` and `branch` of the base say what is required.
    pub(crate) fn checks(&self, head: &str, base: &str, branch: &str) -> Step<Checks> {
        let runs = self.check_runs(head)?;
        let workflows: BTreeMap<u64, String> = if runs.is_empty() {
            BTreeMap::new()
        } else {
            self.list(
                &format!("repos/{{owner}}/{{repo}}/actions/runs?head_sha={head}&per_page=100"),
                ".workflow_runs[]",
            )?
            .iter()
            .filter_map(|r| {
                Some((
                    r["check_suite_id"].as_u64()?,
                    r["path"].as_str()?.to_string(),
                ))
            })
            .collect()
        };
        // The newest run of each (workflow, name): a rerun replaces what it ran again, and nothing else does.
        let mut newest: BTreeMap<(String, String), &Value> = BTreeMap::new();
        for run in &runs {
            let workflow = run["check_suite"]["id"]
                .as_u64()
                .and_then(|id| workflows.get(&id).cloned())
                .unwrap_or_else(|| run["app"]["slug"].as_str().unwrap_or_default().to_string());
            let name = run["name"].as_str().unwrap_or_default().to_string();
            let seen = newest.entry((workflow, name)).or_insert(run);
            if run["id"].as_u64() > seen["id"].as_u64() {
                *seen = run;
            }
        }
        let (mut pending, mut red, mut reported) = (Vec::new(), Vec::new(), BTreeSet::new());
        for ((_, name), run) in &newest {
            reported.insert(name.clone());
            match (run["status"].as_str(), run["conclusion"].as_str()) {
                (Some("completed"), Some("success" | "skipped" | "neutral")) => {}
                (Some("completed"), conclusion) => {
                    red.push(format!(
                        "{name} concluded {}",
                        conclusion.unwrap_or("nothing")
                    ));
                }
                _ => pending.push(name.clone()),
            }
        }
        // Statuses come newest first.
        let mut contexts = BTreeSet::new();
        for s in self.statuses(head)? {
            let name = s["context"].as_str().unwrap_or_default().to_string();
            if !contexts.insert(name.clone()) {
                continue;
            }
            match s["state"].as_str() {
                Some("success") => {}
                Some("pending") => pending.push(name.clone()),
                state => red.push(format!("{name} is {}", state.unwrap_or("unknown"))),
            }
            reported.insert(name);
        }
        let required = self.list(
            &format!("repos/{{owner}}/{{repo}}/rules/branches/{branch}"),
            r#".[] | select(.type=="required_status_checks") | .parameters.required_status_checks[].context | tojson"#,
        )?;
        for context in required.iter().filter_map(Value::as_str) {
            if !reported.contains(context) {
                pending.push(format!("{context} (required, not started)"));
            }
        }
        Ok(if !red.is_empty() {
            Checks::Red(red)
        } else if !pending.is_empty() {
            Checks::Pending(pending)
        } else if reported.is_empty() && self.checks_commits(base)? {
            Checks::Pending(vec!["the first check of the head".into()])
        } else {
            Checks::Green
        })
    }
}

fn unreadable(message: String) -> Box<super::Stop> {
    stop("land.github", message, Some("gh auth status".into()))
}
