//! GitHub events about pull requests (#803): `pr_opened`, `pr_review_requested` and `issue_opened` carry a structured
//! origin like `ci_failed` does (number, branch, base), so the progress comment and the branch instruction work for
//! them; `ci_passed` and `pr_synchronize` start a task once per head commit, from a webhook delivery or from the poll.
//! The shapes in `testdata/github_ci/` are GitHub's own, recorded from the live API (trimmed): the events feed
//! lists a pull request as `{base, head, id, number, url}` only (no title, no author), a push as `{before, head, ref}`.

use std::sync::Arc;

use serde_json::{Value, json};

use super::github_fake::{FakeGithub, Write};
use crate::crew::github::reply::Reporter;
use crate::crew::store::{GithubOriginKind, default_authors};
use crate::crew::triggers::github_events::{Cfg, branch_instruction, decide};

pub(super) const REPO: &str = "codeatlasdev/atlas";
/// The pull request of the recordings: `dependabot[bot]`'s #828, `CONTRIBUTOR` to the repository.
pub(super) const NUMBER: u64 = 828;
pub(super) const BRANCH: &str = "dependabot/bun/bun-minor-patch-0facd8e386";

pub(super) fn fixture(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/crew/tests/testdata/github_ci")
        .join(name);
    serde_json::from_str(
        &std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path:?}: {e}")),
    )
    .unwrap()
}

fn cfg(event: &str, authors: &[&str]) -> Cfg {
    Cfg {
        events: vec![event.to_string()],
        authors: authors.iter().map(|a| a.to_string()).collect(),
        handle: "nami".into(),
        assignee: None,
        filters: Vec::new(),
        own_login: "nami-bot".into(),
        followed: Default::default(),
        pr: None,
    }
}

/// What the REST API answers for the recorded pull request: `issues/828` has the title and the author's association.
fn rest() -> FakeGithub {
    let f = FakeGithub::new("nami-bot");
    let pr = fixture("pull_828.json");
    f.issues.lock().insert(
        NUMBER,
        json!({"number": NUMBER, "title": pr["title"], "author_association": pr["author_association"],
               "user": pr["user"]}),
    );
    f
}

/// The recorded feed event, as the poll gets it, with `action` set.
fn feed_pr_event(action: &str) -> Value {
    let mut ev = fixture("pull_request_event_opened.json");
    ev["payload"]["action"] = json!(action);
    ev
}

// Incident #803: `pr_opened` said `PullRequestEvent in <repo>: <title>` and nothing else, so the task had neither the
// PR number nor its branch, no branch instruction and no reply comment: the agent had to find its PR by title.
#[tokio::test]
async fn pr_opened_carries_the_pr_number_branch_and_base() {
    let f = rest();
    let fired = decide(
        &f,
        REPO,
        &feed_pr_event("opened"),
        &cfg("pr_opened", &["contributor"]),
    )
    .await
    .unwrap()
    .expect("the recorded `opened` event fires");

    let o = fired.origin.expect("a structured origin, like ci_failed");
    assert_eq!(o.kind, GithubOriginKind::PrOpened);
    assert_eq!(o.repo, REPO);
    assert_eq!(o.number, Some(NUMBER));
    assert_eq!(o.branch.as_deref(), Some(BRANCH));
    assert_eq!(o.base.as_deref(), Some("main"));
    for needle in [
        &format!("#{NUMBER}"),
        BRANCH,
        "main",
        "Bump the bun-minor-patch group",
    ] {
        assert!(fired.event.contains(needle), "{needle}: {}", fired.event);
    }
    // The branch instruction (trusted text, ahead of the untrusted block) names the PR's own branch.
    let instruction = branch_instruction(&o).expect("pr_opened works on the PR's branch");
    assert!(
        instruction.contains(&format!("git checkout {BRANCH}")),
        "{instruction}"
    );
}

// The author filter stays: the recorded PR is by a `CONTRIBUTOR`, which the default authors do not accept.
#[tokio::test]
async fn pr_opened_by_an_author_the_trigger_does_not_accept_makes_no_task() {
    let f = rest();
    let fired = decide(
        &f,
        REPO,
        &feed_pr_event("opened"),
        &Cfg {
            authors: default_authors(),
            ..cfg("pr_opened", &[])
        },
    )
    .await
    .unwrap();
    assert!(fired.is_none(), "{fired:?}");
}

// A PR from a fork has a branch the crew's checkout does not have: no branch on the origin, so no instruction to
// `git checkout` a branch that is not there. The recording's head repository id, changed to another one.
#[tokio::test]
async fn a_pr_from_a_fork_has_no_branch_to_work_on() {
    let f = rest();
    let mut ev = feed_pr_event("opened");
    ev["payload"]["pull_request"]["head"]["repo"]["id"] = json!(42);
    let fired = decide(&f, REPO, &ev, &cfg("pr_opened", &["contributor"]))
        .await
        .unwrap()
        .unwrap();
    let o = fired.origin.unwrap();
    assert_eq!((o.number, o.branch.as_deref()), (Some(NUMBER), None));
    assert_eq!(o.base.as_deref(), Some("main"));
    assert!(branch_instruction(&o).is_none());
    assert!(fired.event.contains("fork"), "{}", fired.event);
}

#[tokio::test]
async fn a_review_request_carries_the_pr_but_gets_no_instruction_to_push() {
    let f = rest();
    let fired = decide(
        &f,
        REPO,
        &feed_pr_event("review_requested"),
        &cfg("pr_review_requested", &["contributor"]),
    )
    .await
    .unwrap()
    .unwrap();
    let o = fired.origin.unwrap();
    assert_eq!(o.kind, GithubOriginKind::PrReviewRequested);
    assert_eq!(
        (o.number, o.branch.as_deref(), o.base.as_deref()),
        (Some(NUMBER), Some(BRANCH), Some("main"))
    );
    // A reviewer reads the branch; "make the fix there and push" is not its task.
    assert!(branch_instruction(&o).is_none());
}

#[tokio::test]
async fn issue_opened_carries_the_issue_number() {
    let f = FakeGithub::new("nami-bot");
    f.issues.lock().insert(
        7,
        json!({"number": 7, "title": "Crash on start", "author_association": "MEMBER"}),
    );
    let ev = json!({"id": "i1", "type": "IssuesEvent",
                    "payload": {"action": "opened", "issue": {"number": 7}}});
    let fired = decide(&f, REPO, &ev, &cfg("issue_opened", &["member"]))
        .await
        .unwrap()
        .unwrap();
    let o = fired.origin.unwrap();
    assert_eq!(o.kind, GithubOriginKind::IssueOpened);
    assert_eq!((o.number, o.branch, o.base), (Some(7), None, None));
    assert!(fired.event.contains("#7") && fired.event.contains("Crash on start"));
}

// The point of the origin: the crewmate answers on the PR (the progress comment goes to `origin.number`).
#[tokio::test]
async fn the_progress_comment_of_a_pr_opened_task_goes_to_the_pr() {
    let f = rest();
    let fired = decide(
        &f,
        REPO,
        &feed_pr_event("opened"),
        &cfg("pr_opened", &["contributor"]),
    )
    .await
    .unwrap()
    .unwrap();
    let api = Arc::new(FakeGithub::new("nami-bot"));
    let mut reporter = Reporter::new(api.clone(), fired.origin.unwrap(), "en");
    reporter.start().await.expect("a comment was posted");
    let Write::Create { number, .. } = &api.writes()[0] else {
        panic!("{:?}", api.writes())
    };
    assert_eq!(*number, NUMBER);
}

// ─── ci_passed and pr_synchronize (#803) ─────────────────────────────────────────────────────────────────────────────

use crate::crew::github::checks::{Passed, required_contexts, tally};
use crate::crew::triggers::github_hook::decide_delivery;

pub(super) const HEAD: &str = "2c2960f66eee5fd01204906e1940f573c8514dd2";
pub(super) const OPEN_PRS: &str = "pulls?state=open&sort=updated&direction=desc&per_page=30";

fn runs_path(sha: &str) -> String {
    format!("commits/{sha}/check-runs?per_page=100&page=1")
}

/// The 22 check runs of the recorded green head (20 `success`, 1 `neutral`, 1 `skipped`).
fn recorded_runs() -> Vec<Value> {
    fixture("check_runs_green.json")["check_runs"]
        .as_array()
        .unwrap()
        .clone()
}

/// A check run as GitHub lists it, for the 3-check scenarios.
pub(super) fn run(name: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({"name": name, "status": status, "conclusion": conclusion, "head_sha": HEAD})
}

pub(super) fn pull() -> Value {
    fixture("pull_828.json")
}

/// What GitHub answers about PR #828 at [`HEAD`] with `runs` as its checks: no legacy statuses, no required checks.
pub(super) fn stage_world(f: &FakeGithub, runs: &[Value]) {
    stage_runs(f, runs);
    f.stage("pulls/828", pull());
    f.stage(
        &format!("commits/{HEAD}/pulls"),
        fixture("commit_pulls.json"),
    );
    f.stage(OPEN_PRS, json!([pull()]));
    f.stage(
        &format!("commits/{HEAD}/status"),
        fixture("commit_status_none.json"),
    );
    f.stage("rules/branches/main", json!([]));
}

/// A fake GitHub where PR #828 is open at [`HEAD`] with `runs` as its checks.
fn world(runs: &[Value]) -> Arc<FakeGithub> {
    let f = rest();
    stage_world(&f, runs);
    Arc::new(f)
}

pub(super) fn stage_runs(f: &FakeGithub, runs: &[Value]) {
    f.stage(
        &runs_path(HEAD),
        json!({"total_count": runs.len(), "check_runs": runs}),
    );
}

/// The `check_run` delivery GitHub sends when `Rust (Linux)` of the recorded PR completes.
fn check_run_delivery() -> Value {
    super::github_hook_events::payload("check_run_completed_pr")
}

async fn ci_passed(
    f: &Arc<FakeGithub>,
    payload: &Value,
) -> Option<crate::crew::triggers::github_events::Fired> {
    decide_delivery(
        f.clone(),
        "check_run",
        payload,
        REPO,
        &cfg("ci_passed", &["contributor"]),
    )
    .await
    .unwrap()
}

// Acceptance of #803: a PR whose 3 checks all pass starts one `ci_passed` task, after the last check finishes, with the
// PR number in `{{event}}`.
#[tokio::test]
async fn ci_passed_fires_once_the_last_of_three_checks_completes() {
    let f = world(&[
        run("lint", "completed", Some("success")),
        run("test", "completed", Some("success")),
        run("build", "in_progress", None),
    ]);
    let payload = check_run_delivery();
    // `lint` and `test` completed: the third is still running, so nothing yet.
    assert!(ci_passed(&f, &payload).await.is_none());

    stage_runs(
        &f,
        &[
            run("lint", "completed", Some("success")),
            run("test", "completed", Some("success")),
            run("build", "completed", Some("success")),
        ],
    );
    let fired = ci_passed(&f, &payload)
        .await
        .expect("the last check completed");
    let o = fired.origin.as_ref().unwrap();
    assert_eq!(o.kind, GithubOriginKind::CiPassed);
    assert_eq!(
        (
            o.repo.as_str(),
            o.number,
            o.branch.as_deref(),
            o.base.as_deref()
        ),
        (REPO, Some(NUMBER), Some(BRANCH), Some("main"))
    );
    for needle in [
        format!("#{NUMBER}"),
        BRANCH.to_string(),
        "main".into(),
        HEAD.to_string(),
        "3 ran".into(),
        "0 skipped".into(),
    ] {
        assert!(fired.event.contains(&needle), "{needle}: {}", fired.event);
    }
    assert_eq!(
        fired.claim.as_deref(),
        Some(format!("ci_passed:{REPO}:{HEAD}").as_str())
    );
    assert!(
        branch_instruction(o).is_some(),
        "the same branch instruction as ci_failed"
    );
}

// A re-run adds a check run on the same commit and its completion is a new delivery; the claim key it makes is the
// head commit's, the same as before, so the caller drops it (`the_seen_file_claims_...` in `github_webhook`).
#[tokio::test]
async fn a_rerun_on_the_same_commit_makes_the_same_claim() {
    let f = world(&[run("lint", "completed", Some("success"))]);
    let first = ci_passed(&f, &check_run_delivery()).await.unwrap();
    stage_runs(
        &f,
        &[
            run("lint", "completed", Some("success")),
            run("lint", "completed", Some("success")),
        ],
    );
    let mut rerun = check_run_delivery();
    rerun["check_run"]["id"] = json!(999);
    let second = ci_passed(&f, &rerun).await.unwrap();
    assert_eq!(first.claim, second.claim);
}

#[tokio::test]
async fn a_failed_cancelled_or_timed_out_check_never_makes_ci_passed() {
    for bad in [
        "failure",
        "cancelled",
        "timed_out",
        "action_required",
        "stale",
        "startup_failure",
    ] {
        let f = world(&[
            run("lint", "completed", Some("success")),
            run("test", "completed", Some(bad)),
        ]);
        assert!(
            ci_passed(&f, &check_run_delivery()).await.is_none(),
            "{bad}"
        );
    }
}

// Not a vacuous pass: every check skipped says so, and a commit with no check at all is not "passed".
#[tokio::test]
async fn all_skipped_is_reported_as_such_and_no_checks_is_not_a_pass() {
    let f = world(&[
        run("a", "completed", Some("skipped")),
        run("b", "completed", Some("skipped")),
        run("c", "completed", Some("skipped")),
    ]);
    let fired = ci_passed(&f, &check_run_delivery()).await.unwrap();
    assert!(
        fired.event.contains("0 ran")
            && fired.event.contains("3 skipped")
            && fired.event.contains("all skipped"),
        "{}",
        fired.event
    );

    stage_runs(&f, &[]);
    assert!(ci_passed(&f, &check_run_delivery()).await.is_none());
}

#[tokio::test]
async fn the_recorded_green_head_counts_what_ran_and_what_was_skipped() {
    let f = world(&recorded_runs());
    let fired = ci_passed(&f, &check_run_delivery()).await.unwrap();
    // 20 success + 1 neutral ran; 1 skipped.
    assert!(
        fired.event.contains("21 ran") && fired.event.contains("1 skipped"),
        "{}",
        fired.event
    );
}

#[test]
fn tally_reads_the_recorded_runs_and_holds_on_anything_unfinished() {
    assert_eq!(
        tally(&recorded_runs()),
        Some(Passed {
            ran: 21,
            skipped: 1
        })
    );
    let mut runs = recorded_runs();
    runs[3]["status"] = json!("in_progress");
    runs[3]["conclusion"] = Value::Null;
    assert_eq!(tally(&runs), None, "one still running");
    let mut runs = recorded_runs();
    runs[3]["conclusion"] = json!("failure");
    assert_eq!(tally(&runs), None, "one failed");
    let mut runs = recorded_runs();
    runs[3]["conclusion"] = json!("something_new");
    assert_eq!(
        tally(&runs),
        None,
        "a conclusion nobody knows is not a pass"
    );
}

// Branch protection: a required check that has not started yet (so no run lists it) holds `ci_passed`, else the first
// quick check to finish would fire it while the slow required one is still to be queued.
#[tokio::test]
async fn a_required_check_that_has_not_started_holds_ci_passed() {
    let f = world(&[run("CI", "completed", Some("success"))]);
    f.stage("rules/branches/main", fixture("rules_main.json"));
    assert!(ci_passed(&f, &check_run_delivery()).await.is_none());
    stage_runs(
        &f,
        &[
            run("CI", "completed", Some("success")),
            run("Signed-off-by", "completed", Some("success")),
            run("Conventional title", "completed", Some("success")),
        ],
    );
    assert!(ci_passed(&f, &check_run_delivery()).await.is_some());
}

#[test]
fn the_required_checks_come_from_rulesets_and_from_classic_protection() {
    assert_eq!(
        required_contexts(&fixture("rules_main.json"), &Value::Null),
        ["CI", "Signed-off-by", "Conventional title"]
    );
    // What `branches/<b>/protection/required_status_checks` answers.
    let classic = json!({"strict": true, "contexts": ["lint"], "checks": [{"context": "lint", "app_id": 15368}, {"context": "test", "app_id": null}]});
    assert_eq!(required_contexts(&json!([]), &classic), ["lint", "test"]);
    assert!(required_contexts(&json!([]), &Value::Null).is_empty());
}

// Combined commit statuses (what a CI that is not GitHub Actions writes) count when there are any.
#[tokio::test]
async fn a_commit_status_that_is_pending_or_failed_holds_ci_passed() {
    for (state, held) in [
        ("pending", true),
        ("failure", true),
        ("error", true),
        ("success", false),
    ] {
        let f = world(&[run("lint", "completed", Some("success"))]);
        f.stage(
            &format!("commits/{HEAD}/status"),
            json!({"state": state, "total_count": 1, "statuses": [{"context": "ci/jenkins", "state": state}]}),
        );
        assert_eq!(
            ci_passed(&f, &check_run_delivery()).await.is_none(),
            held,
            "{state}"
        );
    }
}

// A check of an older commit completing after a newer push is not about the PR's head any more.
#[tokio::test]
async fn a_check_of_a_commit_that_is_no_longer_the_head_makes_no_task() {
    let f = world(&[run("lint", "completed", Some("success"))]);
    let mut moved = pull();
    moved["head"]["sha"] = json!("f".repeat(40));
    f.stage("pulls/828", moved);
    assert!(ci_passed(&f, &check_run_delivery()).await.is_none());
}

// A fork's check runs carry no `pull_requests`: the PR is found from the commit.
#[tokio::test]
async fn a_check_run_without_pull_requests_finds_its_pr_from_the_commit() {
    let f = world(&[run("lint", "completed", Some("success"))]);
    let mut payload = check_run_delivery();
    payload["check_run"]["pull_requests"] = json!([]);
    let fired = ci_passed(&f, &payload)
        .await
        .expect("found through commits/<sha>/pulls");
    assert_eq!(fired.origin.unwrap().number, Some(NUMBER));
    assert!(f.reads().contains(&format!("commits/{HEAD}/pulls")));
}

// The branch of a commit that has no PR (a push to a branch nobody opened a PR for): nothing.
#[tokio::test]
async fn a_commit_without_a_pr_makes_no_ci_passed() {
    let f = world(&[run("lint", "completed", Some("success"))]);
    f.stage(&format!("commits/{HEAD}/pulls"), json!([]));
    let mut payload = check_run_delivery();
    payload["check_run"]["pull_requests"] = json!([]);
    assert!(ci_passed(&f, &payload).await.is_none());
}

// The same author filter as the other events, and a PR by someone the trigger does not accept costs no check-run read.
#[tokio::test]
async fn a_pr_by_an_author_the_trigger_does_not_accept_is_not_looked_up() {
    let f = world(&[run("lint", "completed", Some("success"))]);
    let fired = decide_delivery(
        f.clone(),
        "check_run",
        &check_run_delivery(),
        REPO,
        &cfg("ci_passed", &["owner", "member", "collaborator"]),
    )
    .await
    .unwrap();
    assert!(fired.is_none());
    assert!(
        !f.reads().iter().any(|p| p.contains("check-runs")),
        "{:?}",
        f.reads()
    );
}

#[tokio::test]
async fn a_failed_check_run_delivery_is_not_a_pass() {
    let f = world(&[run("lint", "completed", Some("success"))]);
    let mut payload = check_run_delivery();
    payload["check_run"]["conclusion"] = json!("failure");
    assert!(ci_passed(&f, &payload).await.is_none());
}

fn synchronize() -> Value {
    super::github_hook_events::payload("pull_request_synchronize")
}

async fn synchronized(
    f: &Arc<FakeGithub>,
    payload: &Value,
    authors: &[&str],
) -> Option<crate::crew::triggers::github_events::Fired> {
    decide_delivery(
        f.clone(),
        "pull_request",
        payload,
        REPO,
        &cfg("pr_synchronize", authors),
    )
    .await
    .unwrap()
}

// Acceptance of #803: a push to an open PR starts one `pr_synchronize` task with the same payload.
#[tokio::test]
async fn a_synchronize_delivery_makes_a_pr_synchronize_task_with_the_prs_origin() {
    let f = Arc::new(FakeGithub::new("nami-bot"));
    let fired = synchronized(&f, &synchronize(), &["contributor"])
        .await
        .expect("new commits on an open PR");
    let o = fired.origin.as_ref().unwrap();
    assert_eq!(o.kind, GithubOriginKind::PrSynchronize);
    assert_eq!(
        (o.number, o.branch.as_deref(), o.base.as_deref()),
        (Some(NUMBER), Some(BRANCH), Some("main"))
    );
    assert_eq!(o.requester.as_ref().unwrap().login, "dev");
    for needle in [
        format!("#{NUMBER}"),
        BRANCH.to_string(),
        "main".into(),
        HEAD.to_string(),
    ] {
        assert!(fired.event.contains(&needle), "{needle}: {}", fired.event);
    }
    assert!(fired.claim.is_none());
    assert!(branch_instruction(o).is_some());
    assert!(
        f.reads().is_empty(),
        "the delivery alone is enough: {:?}",
        f.reads()
    );
}

#[tokio::test]
async fn the_crews_own_push_does_not_start_a_pr_synchronize_task() {
    let f = Arc::new(FakeGithub::new("nami-bot"));
    let mut p = synchronize();
    p["sender"] = json!({"login": "Nami-Bot", "id": 77, "type": "Bot"});
    assert!(synchronized(&f, &p, &["contributor"]).await.is_none());
}

#[tokio::test]
async fn pr_synchronize_keeps_the_author_filter_and_ignores_closed_prs() {
    let f = Arc::new(FakeGithub::new("nami-bot"));
    assert!(
        synchronized(&f, &synchronize(), &["owner", "member", "collaborator"])
            .await
            .is_none()
    );
    let mut closed = synchronize();
    closed["pull_request"]["state"] = json!("closed");
    assert!(synchronized(&f, &closed, &["contributor"]).await.is_none());
}

// ─── The poll: no GitHub App, so no webhook ──────────────────────────────────────────────────────────────────────────

/// The recorded `PushEvent` to a branch, moved onto `branch` at `head`, listed at `created_at`.
pub(super) fn push_event(branch: &str, head: &str, created_at: &str) -> Value {
    let mut ev = fixture("push_event_branch.json");
    ev["payload"]["ref"] = json!(format!("refs/heads/{branch}"));
    ev["payload"]["head"] = json!(head);
    ev["created_at"] = json!(created_at);
    ev
}

pub(super) fn branch_query(branch: &str) -> String {
    format!("pulls?state=open&head=codeatlasdev:{branch}")
}

async fn pushed(f: &FakeGithub, ev: &Value) -> Option<crate::crew::triggers::github_events::Fired> {
    decide(f, REPO, ev, &cfg("pr_synchronize", &["contributor"]))
        .await
        .unwrap()
}

// Acceptance of #803: a push to an open PR starts one task; a push to a branch with no PR starts none.
#[tokio::test]
async fn a_push_to_an_open_pr_starts_pr_synchronize_and_a_push_to_a_branch_without_a_pr_none() {
    let f = rest();
    f.stage(&branch_query(BRANCH), json!([pull()]));
    let fired = pushed(&f, &push_event(BRANCH, HEAD, "2026-11-30T13:10:00Z"))
        .await
        .expect("a push after the PR was opened");
    let o = fired.origin.as_ref().unwrap();
    assert_eq!(o.kind, GithubOriginKind::PrSynchronize);
    assert_eq!(
        (o.number, o.branch.as_deref(), o.base.as_deref()),
        (Some(NUMBER), Some(BRANCH), Some("main"))
    );
    assert!(fired.event.contains(HEAD));

    // The recorded push to `main`, and one to a branch nobody opened a PR for.
    f.stage(&branch_query("main"), json!([]));
    f.stage(&branch_query("docs/crew-agent-platforms-study"), json!([]));
    let to_main = fixture("push_event_main.json");
    assert!(pushed(&f, &to_main).await.is_none());
    assert!(
        pushed(&f, &fixture("push_event_branch.json"))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn the_push_that_opened_the_pr_deleted_the_branch_or_was_the_crews_own_makes_no_task() {
    let f = rest();
    f.stage(&branch_query(BRANCH), json!([pull()]));
    // The PR was created at 12:48:56; the push is older or the same second: it is the PR's opening, `pr_opened` has it.
    for at in ["2026-11-30T12:48:40Z", "2026-11-30T12:48:56Z"] {
        assert!(
            pushed(&f, &push_event(BRANCH, HEAD, at)).await.is_none(),
            "{at}"
        );
    }
    // A branch just created (`before` is all zeros) and one just deleted (`head` is).
    let zeros = "0".repeat(40);
    let mut created = push_event(BRANCH, HEAD, "2026-11-30T13:10:00Z");
    created["payload"]["before"] = json!(zeros);
    assert!(pushed(&f, &created).await.is_none());
    assert!(
        pushed(&f, &push_event(BRANCH, &zeros, "2026-11-30T13:10:00Z"))
            .await
            .is_none()
    );
    // The crew's own push.
    let mut own = push_event(BRANCH, HEAD, "2026-11-30T13:10:00Z");
    own["actor"]["login"] = json!("nami-bot");
    assert!(pushed(&f, &own).await.is_none());
}

// Two pushes between two polls: the older event's commit is no longer the PR's head, only the newest one is told.
#[tokio::test]
async fn an_older_push_whose_commit_is_not_the_head_any_more_makes_no_task() {
    let f = rest();
    f.stage(&branch_query(BRANCH), json!([pull()]));
    let old = "a".repeat(40);
    assert!(
        pushed(&f, &push_event(BRANCH, &old, "2026-11-30T13:00:00Z"))
            .await
            .is_none()
    );
    assert!(
        pushed(&f, &push_event(BRANCH, HEAD, "2026-11-30T13:05:00Z"))
            .await
            .is_some()
    );
}

// ─── What the poll spends ────────────────────────────────────────────────────────────────────────────────────────────

use crate::crew::triggers::github_events::{MAX_CI_PRS, ci_open_prs};

/// `n` open PRs, each at a commit of its own, with `runs` as the checks of every one of them.
fn many_prs(n: u64, runs: &[Value]) -> FakeGithub {
    let f = FakeGithub::new("nami-bot");
    let prs: Vec<Value> = (1..=n)
        .map(|i| {
            let mut p = pull();
            p["number"] = json!(i);
            p["head"]["sha"] = json!(format!("{i:040x}"));
            p
        })
        .collect();
    for p in &prs {
        stage_runs_of(&f, p["head"]["sha"].as_str().unwrap(), runs);
        f.stage(
            &format!("commits/{}/status", p["head"]["sha"].as_str().unwrap()),
            fixture("commit_status_none.json"),
        );
    }
    f.stage(OPEN_PRS, json!(prs));
    f.stage("rules/branches/main", json!([]));
    f
}

fn stage_runs_of(f: &FakeGithub, sha: &str, runs: &[Value]) {
    f.stage(
        &runs_path(sha),
        json!({"total_count": runs.len(), "check_runs": runs}),
    );
}

// "Bounded in API calls per poll": a repository with 40 open PRs costs the same as one with ten, whether their checks
// are still running or all passed.
#[tokio::test]
async fn the_poll_looks_up_the_checks_of_a_bounded_number_of_open_prs() {
    let c = cfg("ci_passed", &["contributor"]);
    let none = |_: &str| false;

    let running = many_prs(40, &[run("lint", "in_progress", None)]);
    assert!(
        ci_open_prs(&running, REPO, &c, &none)
            .await
            .unwrap()
            .fired
            .is_empty()
    );
    assert_eq!(
        running.reads().len(),
        1 + MAX_CI_PRS,
        "{:?}",
        running.reads()
    );

    let green = many_prs(40, &[run("lint", "completed", Some("success"))]);
    let fired = ci_open_prs(&green, REPO, &c, &none).await.unwrap().fired;
    assert_eq!(fired.len(), MAX_CI_PRS);
    // The list, then per PR its runs and its status, and the base's rules once for all of them (2 reads).
    assert_eq!(
        green.reads().len(),
        1 + 2 * MAX_CI_PRS + 2,
        "{:?}",
        green.reads()
    );
}

// A commit that was claimed costs no lookup at all, so the PRs behind it are reached.
#[tokio::test]
async fn a_claimed_commit_costs_nothing_and_the_next_pr_is_looked_at() {
    let f = many_prs(12, &[run("lint", "completed", Some("success"))]);
    let c = cfg("ci_passed", &["contributor"]);
    let first_ten: Vec<String> = (1..=10)
        .map(|i| format!("ci_passed:{REPO}:{i:040x}"))
        .collect();
    let claimed = |k: &str| first_ten.iter().any(|c| c == k);
    let fired = ci_open_prs(&f, REPO, &c, &claimed).await.unwrap().fired;
    let numbers: Vec<_> = fired
        .iter()
        .map(|f| f.origin.as_ref().unwrap().number.unwrap())
        .collect();
    assert_eq!(numbers, [11, 12]);
}

// An App made before it asked for `statuses: read` gets a 403 on the commit status: the check runs decide then, and any
// other failure of that read is an error (nothing fires on a guess).
#[tokio::test]
async fn an_unreadable_commit_status_degrades_on_403_and_fails_on_anything_else() {
    use crate::crew::github::checks::{check_runs, passed};
    let f = world(&[run("lint", "completed", Some("success"))]);
    let status = format!("commits/{HEAD}/status");
    let mut cache = Default::default();
    f.stage_error(
        &status,
        "GitHub answered 403: Resource not accessible by integration",
    );
    assert_eq!(
        passed(
            &*f,
            REPO,
            "main",
            HEAD,
            &check_runs(&*f, REPO, HEAD).await.unwrap(),
            &mut cache
        )
        .await,
        Ok(Some(Passed { ran: 1, skipped: 0 }))
    );
    f.stage_error(&status, "GitHub answered 502: bad gateway");
    assert!(
        passed(
            &*f,
            REPO,
            "main",
            HEAD,
            &check_runs(&*f, REPO, HEAD).await.unwrap(),
            &mut cache
        )
        .await
        .is_err()
    );
}
