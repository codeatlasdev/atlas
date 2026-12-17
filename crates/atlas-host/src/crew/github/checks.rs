//! Did every check of a commit pass? The reads `ci_passed` makes, all over [`GithubApi::rest_get`]: the commit's check
//! runs, its combined legacy status and the checks its base branch requires.
//!
//! "Passed" means: at least one check exists; every check run completed with `success`, `neutral` or `skipped`
//! (anything else, a conclusion nobody knows included, is not a pass); the combined commit status, when the commit has
//! any status, is `success`; and every check the base branch requires (branch protection or a ruleset) is there. A
//! required check that has not started yet has no run to wait for, so it is waited for by name.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::GithubApi;

/// Check runs asked for per page (GitHub's maximum) and pages read: a commit with more than this many runs is
/// reported as an error, never as "passed" on the first 500.
const PER_PAGE: usize = 100;
const MAX_PAGES: usize = 5;

/// How many checks ran and how many were skipped, when all of them completed without a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Passed {
    pub ran: usize,
    pub skipped: usize,
}

/// The check runs, when every one of them completed with `success`, `neutral` or `skipped`. `None` when one is still
/// running or queued, or ended any other way. A run that was re-run is listed once (GitHub lists the latest by name).
pub(crate) fn tally(runs: &[Value]) -> Option<Passed> {
    let mut passed = Passed { ran: 0, skipped: 0 };
    for run in runs {
        if run["status"].as_str() != Some("completed") {
            return None;
        }
        match run["conclusion"].as_str() {
            Some("success" | "neutral") => passed.ran += 1,
            Some("skipped") => passed.skipped += 1,
            _ => return None,
        }
    }
    Some(passed)
}

/// The names of the checks a branch requires: from the rules that apply to it (`rules/branches/<b>`, rulesets) and from
/// classic branch protection (`branches/<b>/protection/required_status_checks`), either of which may say nothing.
pub(crate) fn required_contexts(rules: &Value, protection: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |name: Option<&str>| {
        if let Some(n) = name.filter(|n| !n.is_empty())
            && !names.iter().any(|have| have == n)
        {
            names.push(n.to_string());
        }
    };
    for rule in rules.as_array().into_iter().flatten() {
        if rule["type"] == "required_status_checks" {
            for c in rule["parameters"]["required_status_checks"]
                .as_array()
                .into_iter()
                .flatten()
            {
                add(c["context"].as_str());
            }
        }
    }
    for c in protection["contexts"].as_array().into_iter().flatten() {
        add(c.as_str());
    }
    for c in protection["checks"].as_array().into_iter().flatten() {
        add(c["context"].as_str());
    }
    names
}

/// The required checks of the branches read so far, by branch: one read per base for a whole poll.
#[derive(Debug, Default)]
pub(crate) struct RequiredCache {
    by_base: HashMap<String, Vec<String>>,
    /// The bases whose rules GitHub refused to show (403), for the caller to say so: what the read answered, by base.
    pub unreadable: Vec<(String, String)>,
}

impl RequiredCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }
}

/// Whether every one of `runs` (the check runs of `sha`, read by [`check_runs`]) passed, and how many ran. `base` is the
/// branch the PR merges into, for its required checks. Cheapest answer first: the check runs alone say "not yet" for most
/// calls, and the status and the rules are read only once they all passed. A failed read is an error, never a pass.
pub(crate) async fn passed(
    api: &dyn GithubApi,
    repo: &str,
    base: &str,
    sha: &str,
    runs: &[Value],
    required: &mut RequiredCache,
) -> Result<Option<Passed>, String> {
    let Some(mut passed) = tally(runs) else {
        return Ok(None);
    };
    // An App created before it asked for `statuses: read` is refused (403): its legacy statuses are not seen, the
    // check runs still decide. Any other failure is an error, never a pass.
    let status = match api.rest_get(repo, &format!("commits/{sha}/status")).await {
        Ok(v) => v,
        Err(e) if e.contains("403") => {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: github: {repo}@{sha}: commit statuses not readable ({e}); using the check runs only"
            );
            Value::Null
        }
        Err(e) => return Err(e),
    };
    let statuses = status["total_count"].as_u64().unwrap_or(0) as usize;
    if statuses > 0 {
        if status["state"] != "success" {
            return Ok(None);
        }
        passed.ran += statuses;
    }
    if passed.ran + passed.skipped == 0 {
        return Ok(None);
    }
    let have: HashSet<&str> = runs
        .iter()
        .filter_map(|r| r["name"].as_str())
        .chain(
            status["statuses"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s["context"].as_str()),
        )
        .collect();
    if !required.by_base.contains_key(base) {
        let names = required_checks(api, repo, base, &mut required.unreadable).await?;
        required.by_base.insert(base.to_string(), names);
    }
    let needed = &required.by_base[base];
    if needed.iter().any(|n| !have.contains(n.as_str())) {
        return Ok(None);
    }
    Ok(Some(passed))
}

/// The check runs that ended in failure, in the order GitHub lists them.
pub(crate) fn failed(runs: &[Value]) -> Vec<&Value> {
    runs.iter()
        .filter(|r| r["status"] == "completed" && r["conclusion"] == "failure")
        .collect()
}

/// Every check run of `sha` (the latest of each name), all pages.
pub(crate) async fn check_runs(
    api: &dyn GithubApi,
    repo: &str,
    sha: &str,
) -> Result<Vec<Value>, String> {
    let mut runs: Vec<Value> = Vec::new();
    for page in 1..=MAX_PAGES {
        let body = api
            .rest_get(
                repo,
                &format!("commits/{sha}/check-runs?per_page={PER_PAGE}&page={page}"),
            )
            .await?;
        let got = body["check_runs"].as_array().cloned().unwrap_or_default();
        let total = body["total_count"].as_u64().unwrap_or(0) as usize;
        let last = got.len() < PER_PAGE;
        runs.extend(got);
        if last || runs.len() >= total {
            return Ok(runs);
        }
    }
    Err(format!(
        "{repo}@{sha}: more than {} check runs",
        PER_PAGE * MAX_PAGES
    ))
}

/// The checks `base` requires. Classic protection needs admin, so a refusal or a branch without protection (404, 403)
/// is "nothing required" there. The rules read is public on a public repository; on a private one without a paid plan
/// GitHub answers 403 ("Upgrade to GitHub Pro or make this repository public"), which also means there are no rulesets
/// to enforce: it counts as none, is logged and handed back in `unreadable`. Any other failure is an error.
async fn required_checks(
    api: &dyn GithubApi,
    repo: &str,
    base: &str,
    unreadable: &mut Vec<(String, String)>,
) -> Result<Vec<String>, String> {
    let rules = match api.rest_get(repo, &format!("rules/branches/{base}")).await {
        Ok(v) => v,
        Err(e) if e.contains("403") => {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: github: {repo}: rules of {base} not readable ({e}); counting no rulesets"
            );
            unreadable.push((base.to_string(), e));
            Value::Null
        }
        Err(e) => return Err(e),
    };
    let protection = match api
        .rest_get(
            repo,
            &format!("branches/{base}/protection/required_status_checks"),
        )
        .await
    {
        Ok(v) => v,
        Err(e) if e.contains("404") || e.contains("403") => Value::Null,
        Err(e) => return Err(e),
    };
    Ok(required_contexts(&rules, &protection))
}
