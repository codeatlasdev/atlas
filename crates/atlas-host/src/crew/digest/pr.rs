//! What became of the pull requests a window's tasks opened. hostd never records a merge, so the state is asked of
//! GitHub when the report is made, through the crew's GitHub App installation token (`GithubApi::app_get`) and never the
//! `gh` login: a repository no installation covers, a failed call, a call past its time and a pull request past the
//! cap all stay `unknown`, with no `checked_at`. Nothing is kept between reports: a state is a fact about a moment.

use std::time::Duration;

use serde_json::Value;

use super::value::{PR_STATE_UNCHECKED, Pr, Report};
use crate::crew::github::GithubApi;

/// The most pull requests one report asks about.
pub(crate) const MAX_LOOKUPS: usize = 25;
/// How long one answer is waited for.
const EACH: Duration = Duration::from_secs(5);
/// How long all of them are waited for.
const ALL: Duration = Duration::from_secs(60);

/// `https://github.com/<owner>/<repo>/pull/<n>` as `("<owner>/<repo>", n)`.
fn parts(url: &str) -> Option<(String, u64)> {
    let rest = url.strip_prefix("https://github.com/")?;
    let mut it = rest.split('/');
    let (owner, repo, kind, n) = (it.next()?, it.next()?, it.next()?, it.next()?);
    (kind == "pull" && it.next().is_none() && !owner.is_empty() && !repo.is_empty())
        .then(|| Some((format!("{owner}/{repo}"), n.parse().ok()?)))
        .flatten()
}

/// `merged`, `closed` or `open` from the pull request object; `None` for anything else.
fn state_of(v: &Value) -> Option<&'static str> {
    if v["merged_at"].is_string() || v["merged"] == true {
        return Some("merged");
    }
    match v["state"].as_str()? {
        "closed" => Some("closed"),
        "open" => Some("open"),
        _ => None,
    }
}

/// Fill the state of `report`'s pull requests. With `api` `None` (lookup off, or no daemon to ask with) every state
/// stays `unknown` and the report says so in `not_measured`.
pub(crate) async fn look_up(report: &mut Report, api: Option<&dyn GithubApi>, now: u64) {
    let Some(api) = api else {
        unchecked(report);
        return;
    };
    let Some(work) = report.work.as_mut() else {
        return;
    };
    let ask = async {
        for pr in work.prs_opened.iter_mut().take(MAX_LOOKUPS) {
            asked(api, pr, now).await;
        }
    };
    let _ = tokio::time::timeout(ALL, ask).await;
}

/// Say that the states of `report`'s pull requests were not asked for.
pub(crate) fn unchecked(report: &mut Report) {
    if report
        .work
        .as_ref()
        .is_some_and(|w| !w.prs_opened.is_empty())
    {
        report.not_measured.push(PR_STATE_UNCHECKED);
    }
}

async fn asked(api: &dyn GithubApi, pr: &mut Pr, now: u64) {
    let Some((repo, n)) = parts(&pr.url) else {
        return;
    };
    let call = api.app_get(&repo, &format!("pulls/{n}"));
    if let Ok(Ok(v)) = tokio::time::timeout(EACH, call).await
        && let Some(state) = state_of(&v)
    {
        pr.state = state.into();
        pr.checked_at = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_a_github_pull_request_url_has_parts() {
        assert_eq!(
            parts("https://github.com/o/r/pull/812"),
            Some(("o/r".into(), 812))
        );
        for no in [
            "https://github.com/o/r/issues/812",
            "https://github.com/o/r/pull/812/files",
            "https://example.com/o/r/pull/812",
            "https://github.com/o/r/pull/x",
            "https://github.com//r/pull/1",
        ] {
            assert_eq!(parts(no), None, "{no}");
        }
    }

    #[test]
    fn merged_wins_over_closed() {
        assert_eq!(
            state_of(&json!({"state": "closed", "merged_at": "2026-12-01T00:00:00Z"})),
            Some("merged")
        );
        assert_eq!(
            state_of(&json!({"state": "closed", "merged_at": null})),
            Some("closed")
        );
        assert_eq!(state_of(&json!({"state": "open"})), Some("open"));
        assert_eq!(state_of(&json!({"state": "weird"})), None);
        assert_eq!(state_of(&json!({})), None);
    }
}
