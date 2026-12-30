//! What GitHub says, through `gh`: open and merged pull requests and recent runs, one call each.

use std::collections::HashMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use super::decide::{Ci, CiState};
use super::run::run;

/// A GitHub that answers later than this is reported unread.
const TIMEOUT_S: u64 = 10;
const RUNS: usize = 100;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Pr {
    pub number: u64,
    pub url: String,
    pub head_ref_name: String,
    pub head_ref_oid: String,
    pub is_draft: bool,
    pub mergeable: String,
    pub is_cross_repository: bool,
    #[serde(default)]
    pub status_check_rollup: Option<Vec<Check>>,
}

/// A check run, or a commit status of an integration that is not Actions.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Check {
    name: Option<String>,
    context: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    state: Option<String>,
    details_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Merged {
    pub head_ref_oid: String,
    pub base_ref_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Run {
    database_id: u64,
    head_sha: String,
    status: String,
    conclusion: String,
    workflow_name: String,
}

pub(super) struct Answer {
    pub open: Option<Vec<Pr>>,
    pub merged: Vec<Merged>,
    /// `None` when unread. Else the CI of each recent head.
    runs: Option<(HashMap<String, Vec<Run>>, bool)>,
    pub errors: Vec<String>,
}

async fn list<T: serde::de::DeserializeOwned>(
    gh: &Path,
    dir: &Path,
    args: &[&str],
) -> Result<T, String> {
    let o = run(gh, dir, args, TIMEOUT_S).await?;
    if o.code != Some(0) {
        let line = o.stderr.lines().next().unwrap_or("no answer");
        return Err(format!("gh {} {}: {line}", args[0], args[1]));
    }
    serde_json::from_str(&o.stdout).map_err(|e| format!("gh {} {}: {e}", args[0], args[1]))
}

pub(super) async fn read(gh: &Path, dir: &Path) -> Answer {
    let limit = RUNS.to_string();
    let recent = [
        "run",
        "list",
        "--limit",
        &limit,
        "--json",
        "databaseId,headSha,status,conclusion,workflowName",
    ];
    let (open, merged, runs) = tokio::join!(
        list::<Vec<Pr>>(
            gh,
            dir,
            &[
                "pr",
                "list",
                "--state",
                "open",
                "--limit",
                "100",
                "--json",
                "number,url,headRefName,headRefOid,isDraft,mergeable,isCrossRepository,statusCheckRollup",
            ],
        ),
        list::<Vec<Merged>>(
            gh,
            dir,
            &[
                "pr",
                "list",
                "--state",
                "merged",
                "--limit",
                "200",
                "--json",
                "headRefOid,baseRefName",
            ],
        ),
        list::<Vec<Run>>(gh, dir, &recent),
    );
    let mut errors = Vec::new();
    let mut note = |e: String| errors.push(e);
    let open = open.map_err(&mut note).ok();
    let merged = merged.map_err(&mut note).unwrap_or_default();
    let runs = runs.map_err(&mut note).ok().map(|all| {
        let complete = all.len() < RUNS;
        let mut by_head: HashMap<String, Vec<Run>> = HashMap::new();
        for r in all {
            by_head.entry(r.head_sha.clone()).or_default().push(r);
        }
        (by_head, complete)
    });
    Answer {
        open,
        merged,
        runs,
        errors,
    }
}

impl Answer {
    /// The CI of a head with no open pull request; `None` when it cannot be known (unread, or older than the list).
    pub fn ci_of_head(&self, head: &str) -> Option<Ci> {
        let (by_head, complete) = self.runs.as_ref()?;
        let Some(runs) = by_head.get(head) else {
            return complete.then(|| ci(head, &[]));
        };
        let checks: Vec<Check> = runs
            .iter()
            .map(|r| Check {
                name: Some(r.workflow_name.clone()),
                context: None,
                status: Some(r.status.clone()),
                conclusion: Some(r.conclusion.clone()),
                state: None,
                details_url: Some(format!("/actions/runs/{}", r.database_id)),
            })
            .collect();
        Some(ci(head, &checks))
    }
}

/// The conclusion in the REST spelling, whichever API said it; `None` while the check runs.
fn conclusion(c: &Check) -> Option<String> {
    if let Some(state) = &c.state {
        return match state.as_str() {
            "PENDING" | "EXPECTED" => None,
            "SUCCESS" => Some("success".into()),
            _ => Some("failure".into()),
        };
    }
    if c.status
        .as_deref()
        .is_some_and(|s| !s.eq_ignore_ascii_case("completed"))
    {
        return None;
    }
    c.conclusion
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

fn name(c: &Check) -> &str {
    c.name.as_deref().or(c.context.as_deref()).unwrap_or("?")
}

fn id_after(c: &Check, marker: &str) -> Option<u64> {
    let rest = c.details_url.as_deref()?.split_once(marker)?.1;
    rest.split(|ch: char| !ch.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

fn failed(conclusion: &str) -> bool {
    matches!(
        conclusion,
        "failure" | "timed_out" | "startup_failure" | "action_required"
    )
}

pub(super) fn ci(head: &str, checks: &[Check]) -> Ci {
    let ended: Vec<(&Check, Option<String>)> = checks.iter().map(|c| (c, conclusion(c))).collect();
    let pending: Vec<String> = ended
        .iter()
        .filter(|(_, end)| end.is_none())
        .map(|(c, _)| name(c).to_string())
        .collect();
    let red = ended
        .iter()
        .find(|(_, end)| end.as_deref().is_some_and(failed));
    let cancelled = ended
        .iter()
        .find(|(_, end)| end.as_deref() == Some("cancelled"));
    let (state, of) = match (red, cancelled) {
        (Some((c, _)), _) => (CiState::Red, Some(*c)),
        (None, Some((c, _))) => (CiState::Cancelled, Some(*c)),
        _ if checks.is_empty() => (CiState::None, None),
        _ if !pending.is_empty() => (CiState::Running, None),
        _ => (CiState::Green, None),
    };
    Ci {
        state,
        head: head.to_string(),
        done: checks.len() - pending.len(),
        total: checks.len(),
        pending,
        job: of.map(|c| name(c).to_string()),
        run_id: of
            .or_else(|| checks.first())
            .and_then(|c| id_after(c, "/runs/")),
    }
}

/// A red run whose every failure annotation is GitHub losing the machine is not about the change.
pub(super) async fn lost_runner(gh: &Path, dir: &Path, checks: &[Check]) -> bool {
    let failed: Vec<&Check> = checks
        .iter()
        .filter(|c| conclusion(c).as_deref().is_some_and(failed))
        .collect();
    // The usual "all jobs passed" gate is red because another job is; it says nothing of its own.
    let own: Vec<_> = failed
        .iter()
        .filter(|c| name(c) != "CI" || failed.len() == 1)
        .collect();
    if own.is_empty() {
        return false;
    }
    for c in own {
        let Some(job) = id_after(c, "/job/") else {
            return false;
        };
        let path = format!("repos/{{owner}}/{{repo}}/check-runs/{job}/annotations");
        let Ok(found) = list::<Vec<Value>>(gh, dir, &["api", &path]).await else {
            return false;
        };
        let messages: Vec<String> = found
            .iter()
            .filter(|a| a["annotation_level"] == "failure")
            .filter_map(|a| a["message"].as_str().map(str::to_ascii_lowercase))
            .collect();
        let lost = |m: &String| {
            m.contains("lost communication with the server")
                || m.contains("was not acquired by runner")
        };
        if messages.is_empty() || !messages.iter().all(lost) {
            return false;
        }
    }
    true
}
