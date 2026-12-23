//! What one GitHub event means to one `Github` trigger: whether it starts a task, the `{{event}}`
//! text (all of it wrapped as untrusted) and where the crewmate replies.
//!
//! The events feed (`repos/<r>/events`) carries no `author_association` on issues, comments or PRs
//! (checked against the live API), so the author filter cannot read it there. Every writer whose
//! text reaches the prompt is looked up through the REST objects instead; a lookup that fails is an
//! error, never "allowed": the poller then leaves the event unseen and asks again.

use std::collections::HashSet;

use serde_json::Value;

use super::github::created_at;
use super::github_filter::{self, Subject};
use super::{author_allowed, untrusted_event};
use crate::crew::github::checks::{self, RequiredCache};
use crate::crew::github::{GithubApi, REPLY_MARKER};
use crate::crew::store::{
    CrewStore, Crewmate, DEFAULT_FOLLOW_DAYS, GithubFilter, GithubOrigin, GithubOriginKind,
    TaskState, Trigger, TriggerKind,
};

/// The longest `follow_days` an automation may set.
pub(crate) const MAX_FOLLOW_DAYS: u64 = 365;

/// The log tail a failed check puts in the prompt: the end of the log, which is where the failure is.
const LOG_LINES: usize = 200;
const LOG_BYTES: usize = 32 * 1024;
/// An issue body or comment is cut here before it is quoted.
const TEXT_BYTES: usize = 16 * 1024;

/// A trigger's settings as `decide` needs them.
pub(crate) struct Cfg {
    pub events: Vec<String>,
    pub authors: Vec<String>,
    /// Without the `@`.
    pub handle: String,
    pub assignee: Option<String>,
    /// The rules the issue or PR must pass (`github_filter`).
    pub filters: Vec<GithubFilter>,
    /// The login the crew writes as: its own comments never trigger it.
    pub own_login: String,
    /// For `issue_comment`: the numbers of the issues and PRs of the repo that have a task of this crewmate, live or
    /// ended within the automation's `follow_days` ([`followed`]). Empty for an automation that does not want the event.
    pub followed: HashSet<u64>,
    /// A watch: only what is about this pull request.
    pub pr: Option<u64>,
}

impl Cfg {
    /// A `Github` trigger's settings as `decide` needs them, with the repo it watches; `None` for any other kind.
    /// The poll and the webhook both build it here, so what a trigger accepts is decided in one place.
    pub(crate) fn for_trigger(
        crewmate: &Crewmate,
        trigger: &Trigger,
        own_login: String,
        store: &CrewStore,
    ) -> Option<(String, Cfg)> {
        let TriggerKind::Github {
            repo,
            events,
            handle,
            assignee,
            authors,
            filters,
            follow_days,
            pr,
            ..
        } = &trigger.kind
        else {
            return None;
        };
        let followed = if events.iter().any(|e| e == "issue_comment") {
            let days = follow_days.unwrap_or(DEFAULT_FOLLOW_DAYS);
            followed(store, &crewmate.id, repo, days, crate::crew::now_s())
        } else {
            HashSet::new()
        };
        Some((
            repo.clone(),
            Cfg {
                events: events.clone(),
                authors: authors.clone(),
                handle: handle_for(handle.as_deref(), &crewmate.name),
                assignee: assignee.clone(),
                filters: filters.clone(),
                own_login,
                followed,
                pr: *pr,
            },
        ))
    }
}

/// The issues and PRs of `repo` a task of `crewmate_id` is about: the one its GitHub origin names, and the pull request
/// the task opened (`review.pr_url`). A task counts while it is queued, running or waiting, and for `follow_days` after it
/// ended (cancelled and failed ones too: the person who commented may be answering the failure).
pub(crate) fn followed(
    store: &CrewStore,
    crewmate_id: &str,
    repo: &str,
    follow_days: u64,
    now_s: u64,
) -> HashSet<u64> {
    let since = now_s.saturating_sub(follow_days.saturating_mul(86_400));
    let mut numbers = HashSet::new();
    store.scan_tasks(crewmate_id, |t| {
        let live = matches!(
            t.state,
            TaskState::Queued | TaskState::Running | TaskState::WaitingAction
        );
        if !live && t.finished_at.unwrap_or(t.ts) < since {
            return;
        }
        if let Some(o) = &t.origin
            && o.repo.eq_ignore_ascii_case(repo)
        {
            numbers.extend(o.number);
        }
        if let Some(n) = t
            .review
            .as_ref()
            .and_then(|r| r.pr_url.as_deref())
            .and_then(|url| pr_number(url, repo))
        {
            numbers.insert(n);
        }
    });
    numbers
}

/// `https://github.com/o/r/pull/12` -> 12, when it is a pull request of `repo`.
fn pr_number(url: &str, repo: &str) -> Option<u64> {
    let mut segs = url.strip_prefix("https://")?.split('/');
    let (_host, owner, name, kind, number) = (
        segs.next()?,
        segs.next()?,
        segs.next()?,
        segs.next()?,
        segs.next()?,
    );
    (kind == "pull" && format!("{owner}/{name}").eq_ignore_ascii_case(repo))
        .then(|| number.parse().ok())
        .flatten()
}

/// A task to start.
#[derive(Debug)]
pub(crate) struct Fired {
    /// The `{{event}}` text, already wrapped as untrusted.
    pub event: String,
    pub origin: Option<GithubOrigin>,
    /// A key the caller must claim in the trigger's seen file before it fires this task, and drop the task when it was
    /// claimed already: what makes `ci_passed` fire once per head commit however many check runs (or deliveries, or
    /// polls) say the same thing.
    pub claim: Option<String>,
    /// Whoever set the event off is the account the crew writes as, or a bot, not a person (`stamp_actor`). What the
    /// gate needs to know for an assignment or a review request on an issue or PR a crewmate created itself.
    pub by_crew: bool,
}

pub(crate) async fn decide(
    api: &dyn GithubApi,
    repo: &str,
    ev: &Value,
    cfg: &Cfg,
) -> Result<Option<Fired>, String> {
    let Some(mut fired) = decide_any(api, repo, ev, cfg).await? else {
        return Ok(None);
    };
    if let Some(n) = cfg.pr {
        if fired.origin.as_ref().and_then(|o| o.number) != Some(n) {
            return Ok(None);
        }
        // One task per head commit however many checks fail, the same key the poll claims.
        if let Some(sha) = ev["payload"]["check_run"]["head_sha"].as_str() {
            fired.claim = Some(failed_claim_key(repo, sha));
        }
    }
    Ok(Some(fired))
}

async fn decide_any(
    api: &dyn GithubApi,
    repo: &str,
    ev: &Value,
    cfg: &Cfg,
) -> Result<Option<Fired>, String> {
    let ev_type = ev["type"].as_str().unwrap_or("");
    let action = ev["payload"]["action"].as_str().unwrap_or("");
    let p = &ev["payload"];
    let wants = |name: &str| cfg.events.iter().any(|e| e == name);

    match (ev_type, action) {
        ("IssueCommentEvent", "created") if wants("mention") || wants("issue_comment") => {
            let number = p["issue"]["number"]
                .as_u64()
                .ok_or("comment without issue")?;
            let id = p["comment"]["id"].as_u64().ok_or("comment without id")?;
            let login = p["comment"]["user"]["login"].as_str().unwrap_or("");
            if login.eq_ignore_ascii_case(&cfg.own_login)
                || p["comment"]["body"].as_str().is_some_and(is_ours)
            {
                return Ok(None);
            }
            let comment = api.issue_comment(repo, id).await?;
            if is_ours_obj(&comment, cfg) {
                return Ok(None);
            }
            // A comment that mentions the crewmate is `mention`'s when the automation wants it: one comment, one task.
            if !(wants("mention") && mentions(body_of(&comment), &cfg.handle)) {
                return if wants("issue_comment") {
                    commented(api, repo, number, &comment, cfg).await
                } else {
                    Ok(None)
                };
            }
            let issue = api.issue(repo, number).await?;
            if !trusted(cfg, &[&issue, &comment]) || !filtered_in(cfg, &issue, None) {
                return Ok(None);
            }
            let text = format!(
                "Comment on {repo}#{number} \"{}\".\nIssue body:\n{}\n\nThe comment that mentions you:\n{}",
                title_of(&issue),
                cut(body_of(&issue)),
                cut(body_of(&comment)),
            );
            Ok(Some(fired(
                text,
                repo,
                GithubOriginKind::Mention,
                Some(number),
                Some(id),
                None,
            )))
        }
        ("IssuesEvent", "opened" | "edited") if wants("mention") => {
            let number = p["issue"]["number"]
                .as_u64()
                .ok_or("issue without number")?;
            let issue = api.issue(repo, number).await?;
            if is_ours_obj(&issue, cfg)
                || !mentions(body_of(&issue), &cfg.handle)
                || !trusted(cfg, &[&issue])
                || !filtered_in(cfg, &issue, None)
            {
                return Ok(None);
            }
            let text = format!(
                "Issue {repo}#{number} \"{}\" mentions you:\n{}",
                title_of(&issue),
                cut(body_of(&issue))
            );
            Ok(Some(fired(
                text,
                repo,
                GithubOriginKind::Mention,
                Some(number),
                None,
                None,
            )))
        }
        ("IssuesEvent", "assigned") if wants("issue_assigned") => {
            let assignee = p["assignee"]["login"].as_str().unwrap_or("");
            if cfg
                .assignee
                .as_deref()
                .is_none_or(|a| !a.eq_ignore_ascii_case(assignee))
            {
                return Ok(None);
            }
            let number = p["issue"]["number"]
                .as_u64()
                .ok_or("issue without number")?;
            let issue = api.issue(repo, number).await?;
            if !trusted(cfg, &[&issue]) || !filtered_in(cfg, &issue, None) {
                return Ok(None);
            }
            let text = format!(
                "Issue {repo}#{number} \"{}\" was assigned to you:\n{}",
                title_of(&issue),
                cut(body_of(&issue))
            );
            Ok(Some(fired(
                text,
                repo,
                GithubOriginKind::IssueAssigned,
                Some(number),
                None,
                None,
            )))
        }
        ("PullRequestReviewCommentEvent", "created") if wants("pr_review_comment") => {
            let pr = &p["pull_request"];
            let number = pr["number"].as_u64().ok_or("review comment without PR")?;
            let id = p["comment"]["id"]
                .as_u64()
                .ok_or("review comment without id")?;
            if p["comment"]["user"]["login"]
                .as_str()
                .is_some_and(|l| l.eq_ignore_ascii_case(&cfg.own_login))
            {
                return Ok(None);
            }
            let comment = api.review_comment(repo, id).await?;
            if is_ours_obj(&comment, cfg) {
                return Ok(None);
            }
            let pr_obj = api.issue(repo, number).await?;
            if !trusted(cfg, &[&pr_obj, &comment])
                || !filtered_in(cfg, &pr_obj, Some(&Refs::of(pr)))
            {
                return Ok(None);
            }
            let line = comment["line"]
                .as_u64()
                .or(comment["original_line"].as_u64());
            let text = format!(
                "Review comment on {repo}#{number} \"{}\", file {} line {}:\n{}",
                title_of(&pr_obj),
                comment["path"].as_str().unwrap_or("?"),
                line.map_or("?".to_string(), |l| l.to_string()),
                cut(body_of(&comment)),
            );
            let branch = pr["head"]["ref"].as_str().map(String::from);
            Ok(Some(fired(
                text,
                repo,
                GithubOriginKind::PrReviewComment,
                Some(number),
                Some(id),
                branch,
            )))
        }
        ("CheckRunEvent", _)
            if wants("ci_failed") && p["check_run"]["conclusion"].as_str() == Some("failure") =>
        {
            let run = &p["check_run"];
            let branch = run["check_suite"]["head_branch"].as_str().map(String::from);
            let pr = match branch.as_deref() {
                Some(b) => api.pr_for_branch(repo, b).await.ok().flatten(),
                None => None,
            };
            if !cfg.filters.is_empty() {
                // The labels and the base are the PR's; a branch with no PR is read as one with none.
                let obj = match &pr {
                    Some(p) => api.rest_get(repo, &format!("pulls/{}", p.number)).await?,
                    None => Value::Null,
                };
                let refs = Refs {
                    head: branch.as_deref(),
                    base: None,
                    fork: false,
                };
                if !filtered_in(cfg, &obj, Some(&refs)) {
                    return Ok(None);
                }
            }
            Ok(Some(
                failed_check_fired(api, repo, run, &[], branch, pr.map(|p| p.number)).await,
            ))
        }
        // A check run that ended well: the PR of its commit, if every check of that commit did.
        ("CheckRunEvent", _)
            if wants("ci_passed")
                && matches!(
                    p["check_run"]["conclusion"].as_str(),
                    Some("success" | "neutral" | "skipped")
                ) =>
        {
            let run = &p["check_run"];
            let sha = run["head_sha"]
                .as_str()
                .ok_or("check run without a commit")?;
            let mut numbers: Vec<u64> = run["pull_requests"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|pr| pr["number"].as_u64())
                .collect();
            // A check run of a fork's commit lists no PR: ask GitHub which PRs the commit is in.
            if numbers.is_empty() {
                let prs = api.rest_get(repo, &format!("commits/{sha}/pulls")).await?;
                numbers = prs
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|pr| pr["state"] == "open")
                    .filter_map(|pr| pr["number"].as_u64())
                    .collect();
            }
            let mut required = RequiredCache::new();
            for number in numbers {
                let pr = api.rest_get(repo, &format!("pulls/{number}")).await?;
                // A check of an older commit that ends after a push is not about the PR's head any more.
                if pr["head"]["sha"].as_str() != Some(sha) {
                    continue;
                }
                if let Some(f) = ci_passed_for(api, repo, &pr, cfg, &mut required).await? {
                    return Ok(Some(f));
                }
            }
            Ok(None)
        }
        // Commits pushed to a PR (webhook only: the events feed lists a `PushEvent` instead, below).
        ("PullRequestEvent", "synchronize") if wants("pr_synchronize") => {
            let number = p["pull_request"]["number"]
                .as_u64()
                .ok_or("event without a number")?;
            if ev["actor"]["login"]
                .as_str()
                .is_some_and(|l| l.eq_ignore_ascii_case(&cfg.own_login))
            {
                return Ok(None);
            }
            let pr = api.rest_get(repo, &format!("pulls/{number}")).await?;
            synchronized(repo, &pr, cfg)
        }
        // The poll's `pr_synchronize`: a push to a branch that has an open PR, whose head is the pushed commit.
        ("PushEvent", _) if wants("pr_synchronize") => {
            let Some(branch) = p["ref"]
                .as_str()
                .and_then(|r| r.strip_prefix("refs/heads/"))
            else {
                return Ok(None);
            };
            let (before, head) = (
                p["before"].as_str().unwrap_or(""),
                p["head"].as_str().unwrap_or(""),
            );
            let none = |s: &str| s.is_empty() || s.bytes().all(|b| b == b'0');
            // A branch just created or just deleted, or the crew's own push.
            if none(before)
                || none(head)
                || ev["actor"]["login"]
                    .as_str()
                    .is_some_and(|l| l.eq_ignore_ascii_case(&cfg.own_login))
            {
                return Ok(None);
            }
            let owner = repo.split('/').next().unwrap_or(repo);
            let prs = api
                .rest_get(repo, &format!("pulls?state=open&head={owner}:{branch}"))
                .await?;
            let Some(pr) = prs
                .as_array()
                .into_iter()
                .flatten()
                .find(|pr| pr["head"]["sha"].as_str() == Some(head))
            else {
                return Ok(None);
            };
            // The push that opened the PR is `pr_opened`'s, not a new commit on it.
            if created_at(pr)
                .zip(created_at(ev))
                .is_some_and(|(opened, pushed)| opened >= pushed)
            {
                return Ok(None);
            }
            synchronized(repo, pr, cfg)
        }
        ("IssuesEvent", "opened") if wants("issue_opened") => {
            let number = p["issue"]["number"]
                .as_u64()
                .ok_or("event without a number")?;
            let issue = api.issue(repo, number).await?;
            if !trusted(cfg, &[&issue]) || !filtered_in(cfg, &issue, None) {
                return Ok(None);
            }
            let text = format!("Issue {repo}#{number} \"{}\" was opened.", title_of(&issue));
            Ok(Some(fired(
                text,
                repo,
                GithubOriginKind::IssueOpened,
                Some(number),
                None,
                None,
            )))
        }
        ("PullRequestEvent", "opened") if wants("pr_opened") => {
            about_pr(
                api,
                repo,
                &p["pull_request"],
                (GithubOriginKind::PrOpened, "was opened"),
                cfg,
            )
            .await
        }
        // The feed reports a review request as a PullRequestEvent; the old type name never occurs.
        ("PullRequestEvent", "review_requested") | ("PullRequestReviewRequestedEvent", _)
            if wants("pr_review_requested") =>
        {
            about_pr(
                api,
                repo,
                &p["pull_request"],
                (
                    GithubOriginKind::PrReviewRequested,
                    "has a review requested from you",
                ),
                cfg,
            )
            .await
        }
        // A workflow run that ended (webhook: `workflow_run` `completed`; the poll reads the runs and calls this directly).
        ("WorkflowRunEvent", "completed") if wants("workflow_run") => {
            workflow_run(api, repo, &p["workflow_run"], cfg).await
        }
        // A deployment's new status (webhook: `deployment_status` `created`).
        ("DeploymentStatusEvent", "created") if wants("deployment_status") => {
            deployed(api, repo, &p["deployment"], &p["deployment_status"], cfg).await
        }
        ("ReleaseEvent", _) if wants("release") => {
            let name = p["release"]["name"]
                .as_str()
                .or(p["release"]["tag_name"].as_str());
            let text = format!("{ev_type} in {repo}: {}", name.unwrap_or("(no title)"));
            Ok(Some(Fired {
                event: untrusted_event("a GitHub event", &text),
                origin: None,
                claim: None,
                by_crew: false,
            }))
        }
        _ => Ok(None),
    }
}

/// The claim key of a workflow run: once per run id, whatever its attempt, however it is told (delivery or poll).
pub(crate) fn run_claim_key(repo: &str, run_id: u64) -> String {
    format!("workflow_run:{}:{run_id}", repo.to_ascii_lowercase())
}

/// The claim key of a deployment's status: once per deployment and state.
pub(crate) fn deployment_claim_key(repo: &str, deployment_id: u64, state: &str) -> String {
    format!(
        "deployment_status:{}:{deployment_id}:{state}",
        repo.to_ascii_lowercase()
    )
}

/// A run `cfg` wants a task for, by what the run itself says (no lookup).
pub(crate) struct WantedRun<'a> {
    pub id: u64,
    sha: &'a str,
    name: &'a str,
    file: &'a str,
    branch: Option<&'a str>,
    conclusion: &'a str,
}

/// Only a finished run of the repository's own code (a fork's pull request runs the fork's workflow file), and by default
/// only one that succeeded (a `conclusion` rule in `filters` says otherwise); the other rules of `filters` (`workflow`: the
/// name or the file, `head_branch`) apply to it.
pub(crate) fn wanted_run<'a>(
    repo: &str,
    run: &'a Value,
    cfg: &Cfg,
) -> Result<Option<WantedRun<'a>>, String> {
    let id = run["id"].as_u64().ok_or("workflow run without an id")?;
    // Not finished yet.
    let Some(conclusion) = run["conclusion"].as_str() else {
        return Ok(None);
    };
    if run["head_repository"]["full_name"]
        .as_str()
        .is_some_and(|r| !r.eq_ignore_ascii_case(repo))
    {
        return Ok(None);
    }
    let sha = run["head_sha"]
        .as_str()
        .ok_or("workflow run without a commit")?;
    let name = run["name"].as_str().unwrap_or("");
    // `.github/workflows/deploy.yml` (a reusable one is listed as `path@ref`).
    let file = run["path"]
        .as_str()
        .and_then(|p| p.split('@').next())
        .and_then(|p| p.rsplit('/').next())
        .unwrap_or("");
    let branch = run["head_branch"].as_str();
    if !has_rule(cfg, "conclusion") && conclusion != "success" {
        return Ok(None);
    }
    let names: Vec<String> = [name, file]
        .into_iter()
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    if !github_filter::passes(
        &cfg.filters,
        &Subject::workflow_run(names, conclusion, branch),
    ) {
        return Ok(None);
    }
    Ok(Some(WantedRun {
        id,
        sha,
        name,
        file,
        branch,
        conclusion,
    }))
}

/// `workflow_run`: a run [`wanted_run`] has ended. The task carries the run, its commit and the pull requests that hold the
/// commit.
pub(crate) async fn workflow_run(
    api: &dyn GithubApi,
    repo: &str,
    run: &Value,
    cfg: &Cfg,
) -> Result<Option<Fired>, String> {
    let Some(WantedRun {
        id,
        sha,
        name,
        file,
        branch,
        conclusion,
    }) = wanted_run(repo, run, cfg)?
    else {
        return Ok(None);
    };
    let prs = pull_requests_of(api, repo, sha, cfg).await?;
    let text = format!(
        "Workflow \"{}\" ({file}) run {id}, attempt {}, ended with conclusion {conclusion} on branch {}, commit {sha}: {}\n{prs}",
        if name.is_empty() { file } else { name },
        run["run_attempt"].as_u64().unwrap_or(1),
        branch.unwrap_or("?"),
        run["html_url"].as_str().unwrap_or("(no link)"),
    );
    let mut f = fired(text, repo, GithubOriginKind::WorkflowRun, None, None, None);
    f.claim = Some(run_claim_key(repo, id));
    Ok(Some(f))
}

/// A deployment state `cfg` wants a task for, by what the deployment and its status say (no lookup).
pub(crate) struct WantedDeployment<'a> {
    pub id: u64,
    pub state: &'a str,
    sha: &'a str,
    environment: Option<&'a str>,
    git_ref: Option<&'a str>,
}

/// `status`: the delivery's `deployment_status`, or the newest of `deployments/<id>/statuses`. By default only `success` (a
/// `state` rule in `filters` says otherwise); the other rules are `environment` and `head_branch` (the ref that was
/// deployed).
pub(crate) fn wanted_deployment<'a>(
    deployment: &'a Value,
    status: &'a Value,
    cfg: &Cfg,
) -> Result<Option<WantedDeployment<'a>>, String> {
    let id = deployment["id"]
        .as_u64()
        .ok_or("deployment without an id")?;
    let state = status["state"]
        .as_str()
        .ok_or("deployment status without a state")?;
    let sha = deployment["sha"]
        .as_str()
        .ok_or("deployment without a commit")?;
    let environment = status["environment"]
        .as_str()
        .or(deployment["environment"].as_str());
    let git_ref = deployment["ref"].as_str();
    if !has_rule(cfg, "state") && state != "success" {
        return Ok(None);
    }
    if !github_filter::passes(
        &cfg.filters,
        &Subject::deployment(environment, state, git_ref),
    ) {
        return Ok(None);
    }
    Ok(Some(WantedDeployment {
        id,
        state,
        sha,
        environment,
        git_ref,
    }))
}

/// `deployment_status`: a deployment of `repo` reached a state [`wanted_deployment`]. The task carries the deployment, its
/// commit and the pull requests that hold the commit.
pub(crate) async fn deployed(
    api: &dyn GithubApi,
    repo: &str,
    deployment: &Value,
    status: &Value,
    cfg: &Cfg,
) -> Result<Option<Fired>, String> {
    let Some(WantedDeployment {
        id,
        state,
        sha,
        environment,
        git_ref,
    }) = wanted_deployment(deployment, status, cfg)?
    else {
        return Ok(None);
    };
    let prs = pull_requests_of(api, repo, sha, cfg).await?;
    let text = format!(
        "Deployment {id} to environment \"{}\" is {state}: ref {}, commit {sha}.\n{prs}",
        environment.unwrap_or("?"),
        git_ref.unwrap_or("?"),
    );
    let mut f = fired(
        text,
        repo,
        GithubOriginKind::DeploymentStatus,
        None,
        None,
        None,
    );
    f.claim = Some(deployment_claim_key(repo, id, state));
    Ok(Some(f))
}

/// Whether `filters` has a rule on `field`: it then says what the automation wants of it, and the default does not apply.
fn has_rule(cfg: &Cfg, field: &str) -> bool {
    cfg.filters.iter().any(|f| f.field == field)
}

/// The most pull requests a run's or a deployment's text lists.
const MAX_PRS: usize = 10;
/// How much of a pull request's body reaches the prompt.
const PR_BODY_BYTES: usize = 2000;

/// The pull requests that hold `sha`, as lines of a prompt: number, title and the start of the body of each one an
/// accepted author opened; the others by number alone (a stranger's words never reach the prompt, as everywhere here). A
/// failed lookup is an error: the event is asked again, not told without them.
async fn pull_requests_of(
    api: &dyn GithubApi,
    repo: &str,
    sha: &str,
    cfg: &Cfg,
) -> Result<String, String> {
    let prs = api.rest_get(repo, &format!("commits/{sha}/pulls")).await?;
    let mut lines = Vec::new();
    for pr in prs.as_array().into_iter().flatten().take(MAX_PRS) {
        let Some(number) = pr["number"].as_u64() else {
            continue;
        };
        if trusted(cfg, &[pr]) {
            let body = cut_to(body_of(pr), PR_BODY_BYTES);
            lines.push(format!("- #{number} \"{}\"\n{body}", title_of(pr)));
        } else {
            lines.push(format!(
                "- #{number} (opened by an author this automation does not read)"
            ));
        }
    }
    Ok(if lines.is_empty() {
        "No pull request holds this commit.".to_string()
    } else {
        format!("Pull requests that hold this commit:\n{}", lines.join("\n"))
    })
}

/// `issue_comment`: a new comment, with no mention, on an issue or PR that has a task of this crewmate (`cfg.followed`),
/// or that passes the automation's filters when it has any. The commenter must be an accepted author. The conversation
/// of a followed issue skips the filters and the issue author's check (a labelled issue loses its label, a PR the crew
/// opened is written by the crew's own account); an issue followed only through the filters needs both. A PR carries
/// its branch and base, so the task works on the PR's branch like a review comment.
async fn commented(
    api: &dyn GithubApi,
    repo: &str,
    number: u64,
    comment: &Value,
    cfg: &Cfg,
) -> Result<Option<Fired>, String> {
    let followed = cfg.followed.contains(&number);
    if (!followed && cfg.filters.is_empty()) || !trusted(cfg, &[comment]) {
        return Ok(None);
    }
    let issue = api.issue(repo, number).await?;
    let pr = if issue["pull_request"].is_object() {
        Some(api.rest_get(repo, &format!("pulls/{number}")).await?)
    } else {
        None
    };
    let refs = pr.as_ref().map(Refs::of);
    if !followed && (!trusted(cfg, &[&issue]) || !filtered_in(cfg, &issue, refs.as_ref())) {
        return Ok(None);
    }
    let what = if pr.is_some() {
        "pull request"
    } else {
        "issue"
    };
    let text = format!(
        "New comment on {what} {repo}#{number} \"{}\"{}.\nBody of the {what}:\n{}\n\nThe new comment:\n{}",
        title_of(&issue),
        refs.as_ref().map_or(String::new(), Refs::describe),
        cut(body_of(&issue)),
        cut(body_of(comment)),
    );
    let id = comment["id"].as_u64();
    let fired = fired(
        text,
        repo,
        GithubOriginKind::IssueComment,
        Some(number),
        id,
        refs.as_ref().and_then(Refs::branch),
    );
    Ok(Some(match &refs {
        Some(r) => fired.base(r.base),
        None => fired,
    }))
}

/// An event the trigger wants that says "this happened to that PR": its number, branch and base from the event's
/// `pull_request` (the feed lists only `{base, head, number}`), and the title once the real association of whoever opened
/// it is known to be accepted.
async fn about_pr(
    api: &dyn GithubApi,
    repo: &str,
    pr: &Value,
    (kind, what): (GithubOriginKind, &str),
    cfg: &Cfg,
) -> Result<Option<Fired>, String> {
    let number = pr["number"].as_u64().ok_or("event without a number")?;
    let obj = api.issue(repo, number).await?;
    let refs = Refs::of(pr);
    if !trusted(cfg, &[&obj]) || !filtered_in(cfg, &obj, Some(&refs)) {
        return Ok(None);
    }
    let text = format!(
        "Pull request {repo}#{number} \"{}\" {what}{}.",
        title_of(&obj),
        refs.describe()
    );
    Ok(Some(
        fired(text, repo, kind, Some(number), None, refs.branch()).base(refs.base),
    ))
}

/// The two ends of a pull request, as the event or the REST object names them.
struct Refs<'a> {
    head: Option<&'a str>,
    base: Option<&'a str>,
    /// The head lives in another repository: its branch is not one the crew's checkout has.
    fork: bool,
}

impl<'a> Refs<'a> {
    fn of(pr: &'a Value) -> Self {
        let (head, base) = (&pr["head"], &pr["base"]);
        // Both the feed's trimmed object and the REST one carry the repository id.
        let fork = matches!(
            (head["repo"]["id"].as_u64(), base["repo"]["id"].as_u64()),
            (Some(h), Some(b)) if h != b
        );
        let name = |r: &'a Value| r["ref"].as_str().filter(|s| !s.is_empty());
        Self {
            head: name(head),
            base: name(base),
            fork,
        }
    }

    /// The branch the work is on; none for a fork.
    fn branch(&self) -> Option<String> {
        self.head.filter(|_| !self.fork).map(String::from)
    }

    /// ` (branch x into y)`, ` (branch x from a fork into y)`, or nothing when the event names neither end.
    fn describe(&self) -> String {
        let from = self
            .head
            .map(|h| format!("branch {h}{}", if self.fork { " from a fork" } else { "" }));
        match (from, self.base) {
            (Some(h), Some(b)) => format!(" ({h} into {b})"),
            (Some(h), None) => format!(" ({h})"),
            (None, Some(b)) => format!(" (into {b})"),
            (None, None) => String::new(),
        }
    }
}

impl Fired {
    /// Say who set the event off (the feed's `actor`, a delivery's `sender`): the requester of the task, and whether it
    /// was the crew's own account (`own_login`) or a bot.
    pub(super) fn stamp_actor(&mut self, ev: &Value, own_login: &str) {
        let actor = super::github::actor_of(ev);
        self.by_crew = actor
            .as_ref()
            .is_some_and(|a| a.login.eq_ignore_ascii_case(own_login) || a.login.ends_with("[bot]"));
        if let Some(origin) = &mut self.origin {
            origin.requester = actor;
        }
    }

    fn base(mut self, base: Option<&str>) -> Self {
        if let Some(o) = &mut self.origin {
            o.base = base.map(String::from);
        }
        self
    }
}

fn fired(
    text: String,
    repo: &str,
    kind: GithubOriginKind,
    number: Option<u64>,
    comment_id: Option<u64>,
    branch: Option<String>,
) -> Fired {
    Fired {
        event: untrusted_event("a GitHub event", &text),
        claim: None,
        by_crew: false,
        origin: Some(GithubOrigin {
            repo: repo.to_string(),
            kind,
            number,
            comment_id,
            branch,
            base: None,
            reply_comment_id: None,
            requester: None,
        }),
    }
}

/// The claim key of `ci_passed` for a commit: once per head commit, in the trigger's seen file.
fn claim_key(repo: &str, sha: &str) -> String {
    format!("ci_passed:{}:{sha}", repo.to_ascii_lowercase())
}

/// The claim key of the poll's `ci_failed` for a commit: once per head commit, however many of its checks fail.
fn failed_claim_key(repo: &str, sha: &str) -> String {
    format!("ci_failed:{}:{sha}", repo.to_ascii_lowercase())
}

/// `pr_synchronize` for an open PR whose author is accepted. `pr` is the REST object (`pulls/<n>`).
fn synchronized(repo: &str, pr: &Value, cfg: &Cfg) -> Result<Option<Fired>, String> {
    let number = pr["number"].as_u64().ok_or("PR without a number")?;
    if pr["state"] != "open" || !trusted(cfg, &[pr]) || !filtered_in(cfg, pr, None) {
        return Ok(None);
    }
    let refs = Refs::of(pr);
    let text = format!(
        "New commits were pushed to pull request {repo}#{number} \"{}\"{}, head {}.",
        title_of(pr),
        refs.describe(),
        pr["head"]["sha"].as_str().unwrap_or("?"),
    );
    Ok(Some(
        fired(
            text,
            repo,
            GithubOriginKind::PrSynchronize,
            Some(number),
            None,
            refs.branch(),
        )
        .base(refs.base),
    ))
}

/// Which of the two CI events a caller asks about for one PR.
#[derive(Clone, Copy)]
struct CiWant {
    passed: bool,
    failed: bool,
}

/// `ci_passed` for an open PR (the REST object): its head commit's checks, when its author is accepted. `required`
/// caches the required checks per base branch for the caller's round.
async fn ci_passed_for(
    api: &dyn GithubApi,
    repo: &str,
    pr: &Value,
    cfg: &Cfg,
    required: &mut RequiredCache,
) -> Result<Option<Fired>, String> {
    let want = CiWant {
        passed: true,
        failed: false,
    };
    Ok(ci_for(api, repo, pr, cfg, want, required).await?.pop())
}

/// The CI events of an open PR (the REST object) at its head commit, from one read of the commit's check runs: a
/// `ci_failed` when one of them failed (the first, named, with the end of its log, the others listed) and a `ci_passed`
/// when all of them passed. Each carries the claim key of its event and commit: once per head commit, however often it
/// is asked. Nothing is read when the PR's author is not accepted or its labels, title or branches fail the filters.
async fn ci_for(
    api: &dyn GithubApi,
    repo: &str,
    pr: &Value,
    cfg: &Cfg,
    want: CiWant,
    required: &mut RequiredCache,
) -> Result<Vec<Fired>, String> {
    let number = pr["number"].as_u64().ok_or("PR without a number")?;
    let (Some(sha), Some(base)) = (pr["head"]["sha"].as_str(), pr["base"]["ref"].as_str()) else {
        return Ok(Vec::new());
    };
    // The author and the filters are checked before anything is looked up: a stranger's PR costs no API call.
    if pr["state"] != "open" || !trusted(cfg, &[pr]) || !filtered_in(cfg, pr, None) {
        return Ok(Vec::new());
    }
    let runs = checks::check_runs(api, repo, sha).await?;
    let refs = Refs::of(pr);
    let mut out = Vec::new();
    if want.failed {
        let failed = checks::failed(&runs);
        if let Some((first, rest)) = failed.split_first() {
            let also: Vec<&str> = rest.iter().filter_map(|r| r["name"].as_str()).collect();
            let mut f =
                failed_check_fired(api, repo, first, &also, refs.branch(), Some(number)).await;
            f = f.base(refs.base);
            f.claim = Some(failed_claim_key(repo, sha));
            out.push(f);
        }
    }
    if want.passed
        && let Some(passed) = checks::passed(api, repo, base, sha, &runs, required).await?
    {
        let ran = if passed.ran == 0 {
            format!("0 ran, {} skipped (all skipped)", passed.skipped)
        } else {
            format!("{} ran, {} skipped", passed.ran, passed.skipped)
        };
        let text = format!(
            "Every check passed on pull request {repo}#{number} \"{}\"{}, head {sha}: {ran}.",
            title_of(pr),
            refs.describe(),
        );
        let mut f = fired(
            text,
            repo,
            GithubOriginKind::CiPassed,
            Some(number),
            None,
            refs.branch(),
        )
        .base(refs.base);
        f.claim = Some(claim_key(repo, sha));
        out.push(f);
    }
    Ok(out)
}

/// The task of a failed check run: the check's name, where it failed and the end of its log (the failure is there).
/// `also` names the other checks of the commit that failed.
async fn failed_check_fired(
    api: &dyn GithubApi,
    repo: &str,
    run: &Value,
    also: &[&str],
    branch: Option<String>,
    pr: Option<u64>,
) -> Fired {
    let log = match run_id_of(run) {
        Some(id) => api
            .failed_log(repo, id)
            .await
            .inspect_err(|e| {
                // i18n-ignore: log
                eprintln!("atlas crew: github: no failed log for run {id} in {repo}: {e}")
            })
            .ok(),
        None => None,
    };
    let mut text = format!(
        "Check \"{}\" failed in {repo} on branch {}{}.",
        run["name"].as_str().unwrap_or("?"),
        branch.as_deref().unwrap_or("?"),
        pr.map_or(String::new(), |n| format!(" (PR #{n})")),
    );
    if !also.is_empty() {
        text.push_str(&format!(
            "\nAlso failed on that commit: {}.",
            also.join(", ")
        ));
    }
    match log {
        Some(l) if !l.trim().is_empty() => {
            text.push_str(&format!("\nEnd of the failed log:\n{}", tail(&l)));
        }
        _ => text.push_str("\n(The failed log is not available.)"),
    }
    fired(text, repo, GithubOriginKind::CiFailed, pr, None, branch)
}

/// How many open PRs one poll looks the checks of up: the most recently updated, so a repository with hundreds of open
/// PRs costs the same as one with ten. At most `1 + 2 × MAX_CI_PRS` calls, plus 2 per base branch once checks pass.
pub(crate) const MAX_CI_PRS: usize = 10;

/// What one poll of the open PRs' checks found.
#[derive(Default)]
pub(crate) struct CiRound {
    /// The `ci_failed` and `ci_passed` tasks to start, newest PR first, each with its claim key.
    pub fired: Vec<Fired>,
    /// `(base, what GitHub answered)` for each base branch whose rules read was refused (403) and counted as no
    /// rulesets: the caller says so in the audit.
    pub rules_unreadable: Vec<(String, String)>,
}

/// The poll's `ci_failed` and `ci_passed`: the open PRs of `repo` whose head commit has a failed check, or whose checks
/// all passed, and that `claimed` does not know yet, newest first. A PR whose lookup fails is logged and left for the
/// next poll.
pub(crate) async fn ci_open_prs(
    api: &dyn GithubApi,
    repo: &str,
    cfg: &Cfg,
    claimed: &(dyn Fn(&str) -> bool + Sync),
) -> Result<CiRound, String> {
    // A watch reads its own pull request, however long ago it was updated.
    let list = match cfg.pr {
        Some(n) => Value::Array(vec![api.rest_get(repo, &format!("pulls/{n}")).await?]),
        None => {
            api.rest_get(
                repo,
                "pulls?state=open&sort=updated&direction=desc&per_page=30",
            )
            .await?
        }
    };
    let wants = |name: &str| cfg.events.iter().any(|e| e == name);
    let (passed, failed) = (wants("ci_passed"), wants("ci_failed"));
    let mut required = RequiredCache::new();
    let (mut out, mut looked) = (Vec::new(), 0);
    for pr in list.as_array().into_iter().flatten() {
        if looked == MAX_CI_PRS {
            break;
        }
        let Some(sha) = pr["head"]["sha"].as_str() else {
            continue;
        };
        let want = CiWant {
            passed: passed && !claimed(&claim_key(repo, sha)),
            failed: failed && !claimed(&failed_claim_key(repo, sha)),
        };
        if !(want.passed || want.failed) || !trusted(cfg, &[pr]) || !filtered_in(cfg, pr, None) {
            continue;
        }
        looked += 1;
        match ci_for(api, repo, pr, cfg, want, &mut required).await {
            Ok(f) => out.extend(f),
            Err(e) => {
                // i18n-ignore: log
                eprintln!(
                    "triggers/github: {repo}: checks of PR {}: {e}; will retry",
                    pr["number"]
                );
            }
        }
    }
    Ok(CiRound {
        fired: out,
        rules_unreadable: required.unreadable,
    })
}

/// Whether the automation's `filters` let the issue or PR `obj` through. `refs` names the PR's two branches when the
/// event does and the object (an `issues/<n>` one) does not.
fn filtered_in(cfg: &Cfg, obj: &Value, refs: Option<&Refs>) -> bool {
    if cfg.filters.is_empty() {
        return true;
    }
    let subject = Subject::of(obj);
    let subject = match refs {
        Some(r) => subject.branches(r.head, r.base),
        None => subject,
    };
    github_filter::passes(&cfg.filters, &subject)
}

/// Every object whose text reaches the prompt must come from an accepted author. No association
/// (`null`) is not accepted: that is what an unresolved or odd object looks like.
fn trusted(cfg: &Cfg, objs: &[&Value]) -> bool {
    objs.iter().all(|o| match o["author_association"].as_str() {
        Some(a) => author_allowed(&cfg.authors, Some(a)),
        None => false,
    })
}

fn is_ours(body: &str) -> bool {
    body.contains(REPLY_MARKER)
}

fn is_ours_obj(o: &Value, cfg: &Cfg) -> bool {
    o["user"]["login"]
        .as_str()
        .is_some_and(|l| l.eq_ignore_ascii_case(&cfg.own_login))
        || is_ours(body_of(o))
}

fn body_of(o: &Value) -> &str {
    o["body"].as_str().unwrap_or("")
}

fn title_of(o: &Value) -> &str {
    o["title"].as_str().unwrap_or("(no title)")
}

fn cut(s: &str) -> &str {
    cut_to(s, TEXT_BYTES)
}

fn cut_to(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// `@handle` as a whole word: not `@handles`, not the middle of an address (`a@handle.com`).
pub(crate) fn mentions(text: &str, handle: &str) -> bool {
    let want = format!("@{}", handle.to_ascii_lowercase());
    let lower = text.to_ascii_lowercase();
    lower.match_indices(&want).any(|(i, _)| {
        let before_ok = lower[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'));
        let after_ok = lower[i + want.len()..]
            .chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-'));
        before_ok && after_ok
    })
}

/// `https://github.com/o/r/actions/runs/77/job/1` -> 77.
fn run_id_of(run: &Value) -> Option<u64> {
    let url = run["html_url"].as_str()?;
    let rest = url.split("/actions/runs/").nth(1)?;
    rest.split('/').next()?.parse().ok()
}

/// The last [`LOG_LINES`] lines, within [`LOG_BYTES`], the end of the log kept.
fn tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().collect();
    let mut kept: Vec<&str> = lines[lines.len().saturating_sub(LOG_LINES)..].to_vec();
    let mut total: usize = kept.iter().map(|l| l.len() + 1).sum();
    while total > LOG_BYTES && kept.len() > 1 {
        total -= kept.remove(0).len() + 1;
    }
    // A single enormous line is cut from its start, on a char boundary.
    let last = kept.last().copied().unwrap_or("");
    if kept.len() == 1 && last.len() > LOG_BYTES {
        let mut start = last.len() - LOG_BYTES;
        while !last.is_char_boundary(start) {
            start += 1;
        }
        return last[start..].to_string();
    }
    kept.join("\n")
}

/// A GitHub login: letters, digits and single hyphens, 1 to 39 characters.
pub(crate) fn valid_handle(h: &str) -> bool {
    (1..=39).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// The `@handle` a trigger answers to: its own, else the crewmate's name as a slug (`Code Reviewer`
/// -> `code-reviewer`).
pub(crate) fn handle_for(handle: Option<&str>, crewmate_name: &str) -> String {
    if let Some(h) = handle {
        return h.to_string();
    }
    crewmate_name
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// A git ref name that is safe to put in the trusted instructions: plain characters only. The name
/// is written by whoever opened the PR, so anything that could pass for a shell command, a git
/// option or a new instruction (spaces, newlines, quotes, `$`, a leading `-`, `..`) is refused.
fn plain_ref(b: &str) -> bool {
    !b.is_empty()
        && b.len() <= 100
        && !b.starts_with(['-', '/'])
        && !b.ends_with('/')
        && !b.contains("..")
        && b.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'/' | b'-'))
}

/// The branch a task about a PR's own work (a CI failure or success, a review comment, a new PR, new commits) works on
/// instead of the project's, when it is a plain ref name. A review request is read, not pushed to: it has none. The one
/// place that decides it: the instruction below and the tree the task starts on (`project::start_task`) both read it.
pub(crate) fn pr_branch(origin: &GithubOrigin) -> Option<&str> {
    if !matches!(
        origin.kind,
        GithubOriginKind::CiFailed
            | GithubOriginKind::PrReviewComment
            | GithubOriginKind::PrOpened
            | GithubOriginKind::CiPassed
            | GithubOriginKind::PrSynchronize
            | GithubOriginKind::IssueComment
    ) {
        return None;
    }
    origin.branch.as_deref().filter(|b| plain_ref(b))
}

/// The instruction that makes a task about a PR's own work work on its branch: the one part of such a task the
/// crewmate's instructions (not the untrusted block) must carry. `None` for any other task (a review request is read,
/// not pushed to) and for a branch name that is not a plain ref.
pub(crate) fn branch_instruction(origin: &GithubOrigin) -> Option<String> {
    let b = pr_branch(origin)?;
    Some(format!(
        "This task is about the branch {b} of {}. Before changing anything run `git fetch origin {b} && git checkout {b}`, \
         make the fix there, and push to that same branch.\n",
        origin.repo
    ))
}
