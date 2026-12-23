//! Filters on GitHub automations (#1061) and `ci_failed` in poll mode (#1062), through the real decision code
//! (`decide`, `ci_open_prs`, `validate_trigger`) over GitHub's own recorded shapes (`testdata/github_ci/`): PR #1288
//! (labels `type: bug`, `area: cli`, `priority: 1 high`, `area: crew`; head `fix/spawn-old-unit-bounding-set`), and PR
//! #1289 at a commit whose CI failed in 4 of its 24 checks.

use serde_json::{Value, json};

use super::github_fake::FakeGithub;
use super::github_pr_events::{OPEN_PRS, REPO, fixture};
use crate::crew::github::checks::{RequiredCache, check_runs, passed};
use crate::crew::store::{GithubFilter, GithubOriginKind, Trigger, TriggerKind, default_authors};
use crate::crew::triggers::github_events::{Cfg, MAX_CI_PRS, ci_open_prs, decide};
use crate::crew::triggers::validate_trigger;

fn filter(field: &str, op: &str, value: &[&str]) -> GithubFilter {
    GithubFilter {
        field: field.into(),
        op: op.into(),
        value: value.iter().map(|v| v.to_string()).collect(),
    }
}

fn cfg(event: &str, filters: Vec<GithubFilter>) -> Cfg {
    Cfg {
        events: vec![event.to_string()],
        authors: default_authors(),
        handle: "nami".into(),
        assignee: Some("octo".into()),
        filters,
        own_login: "nami-bot".into(),
        followed: Default::default(),
        pr: None,
    }
}

// ─── the feed's events about #1288 ───────────────────────────────────────────────────────────────────────────────────

/// What the REST API answers for #1288 (`issues/1288`, with its labels) and the feed's `opened` event for it.
fn labeled_world() -> (FakeGithub, Value) {
    let f = FakeGithub::new("nami-bot");
    let issue = fixture("issue_1288_labeled.json");
    f.issues.lock().insert(1288, issue);
    let pr = fixture("pull_1288_labeled.json");
    let ev = json!({"id": "1", "type": "PullRequestEvent", "payload": {"action": "opened", "number": 1288,
        "pull_request": {"number": 1288, "head": pr["head"], "base": pr["base"]}}});
    (f, ev)
}

async fn pr_opened(f: &FakeGithub, ev: &Value, filters: Vec<GithubFilter>) -> bool {
    decide(f, REPO, ev, &cfg("pr_opened", filters))
        .await
        .unwrap()
        .is_some()
}

// Incident #923 item 2: 28% of Dev API's and 58% of Dev Web's issue turns ended with "the issue does not carry my
// label". A label filter refuses the event in `decide`, where the issue is already fetched.
#[tokio::test]
async fn a_label_filter_keeps_an_event_whose_pr_carries_none_of_the_labels_from_starting_a_task() {
    let (f, ev) = labeled_world();
    assert!(pr_opened(&f, &ev, vec![]).await);
    assert!(pr_opened(&f, &ev, vec![filter("labels", "any_of", &["area: crew"])]).await);
    // Any of: one match is enough; the comparison ignores case.
    assert!(
        pr_opened(
            &f,
            &ev,
            vec![filter("labels", "any_of", &["area: web", "AREA: Crew"])]
        )
        .await
    );
    assert!(
        !pr_opened(
            &f,
            &ev,
            vec![filter("labels", "any_of", &["area: desktop"])]
        )
        .await
    );
    // Excluded labels win over the ones asked for.
    assert!(
        !pr_opened(
            &f,
            &ev,
            vec![filter("labels", "none_of", &["priority: 1 high"])]
        )
        .await
    );
    assert!(
        pr_opened(
            &f,
            &ev,
            vec![filter("labels", "none_of", &["dependencies"])]
        )
        .await
    );
    assert!(
        !pr_opened(
            &f,
            &ev,
            vec![
                filter("labels", "any_of", &["area: crew"]),
                filter("labels", "none_of", &["type: bug"]),
            ]
        )
        .await
    );
}

// `branch_prefix` of the issue: the head branch of a pull request, read from the event's own `head.ref`.
#[tokio::test]
async fn a_branch_filter_reads_the_pr_head_and_base_from_the_event() {
    let (f, ev) = labeled_world();
    assert!(
        pr_opened(
            &f,
            &ev,
            vec![filter("head_branch", "starts_with", &["fix/"])]
        )
        .await
    );
    assert!(
        !pr_opened(
            &f,
            &ev,
            vec![filter(
                "head_branch",
                "starts_with",
                &["dependabot/", "feat/"]
            )]
        )
        .await
    );
    assert!(
        pr_opened(
            &f,
            &ev,
            vec![filter("base_branch", "is_one_of", &["main", "next"])]
        )
        .await
    );
    assert!(
        !pr_opened(
            &f,
            &ev,
            vec![filter("base_branch", "is_one_of", &["release"])]
        )
        .await
    );
    // Branches compare exactly.
    assert!(
        !pr_opened(
            &f,
            &ev,
            vec![filter("head_branch", "starts_with", &["FIX/"])]
        )
        .await
    );
}

#[tokio::test]
async fn title_author_and_draft_rules_read_the_issue_object() {
    let (f, ev) = labeled_world();
    let title = |op: &str, v: &str| vec![filter("title", op, &[v])];
    assert!(pr_opened(&f, &ev, title("starts_with", "FIX(crew)")).await);
    assert!(pr_opened(&f, &ev, title("contains", "stale unit")).await);
    assert!(!pr_opened(&f, &ev, title("contains", "dependabot")).await);
    assert!(pr_opened(&f, &ev, vec![filter("author", "is_one_of", &["MVilaCad"])]).await);
    assert!(!pr_opened(&f, &ev, vec![filter("author", "none_of", &["mvilacad"])]).await);
    assert!(pr_opened(&f, &ev, vec![filter("draft", "is", &["false"])]).await);
    f.issues.lock().get_mut(&1288).unwrap()["draft"] = json!(true);
    assert!(!pr_opened(&f, &ev, vec![filter("draft", "is", &["false"])]).await);
    assert!(pr_opened(&f, &ev, vec![filter("draft", "is", &["true"])]).await);
}

// A rule about branches or drafts is for pull requests: an automation that also listens to issues still starts for them.
#[tokio::test]
async fn a_branch_rule_narrows_pull_requests_and_leaves_issues_alone() {
    let f = FakeGithub::new("nami-bot");
    let mut issue = fixture("issue_1288_labeled.json");
    issue["number"] = json!(7);
    issue.as_object_mut().unwrap().remove("draft");
    issue.as_object_mut().unwrap().remove("pull_request");
    f.issues.lock().insert(7, issue);
    let ev = json!({"id": "i7", "type": "IssuesEvent",
                    "payload": {"action": "opened", "issue": {"number": 7}}});
    let go = async |filters| {
        decide(&f, REPO, &ev, &cfg("issue_opened", filters))
            .await
            .unwrap()
            .is_some()
    };
    let rules = vec![
        filter("head_branch", "starts_with", &["dependabot/"]),
        filter("draft", "is", &["false"]),
    ];
    assert!(go(rules).await);
    // The label rule still applies to the issue.
    assert!(!go(vec![filter("labels", "any_of", &["area: desktop"])]).await);
    assert!(go(vec![filter("labels", "any_of", &["area: crew"])]).await);
}

// A rule this build does not know never lets an event through (a downgraded server must not start work a newer one
// would have refused).
#[tokio::test]
async fn a_rule_the_server_does_not_know_never_passes() {
    let (f, ev) = labeled_world();
    assert!(!pr_opened(&f, &ev, vec![filter("milestone", "is_one_of", &["1.5"])]).await);
    assert!(!pr_opened(&f, &ev, vec![filter("labels", "matches", &["x"])]).await);
}

// ─── saving and reading rules ────────────────────────────────────────────────────────────────────────────────────────

fn github_trigger(extra: Value) -> Trigger {
    let mut kind = json!({"type": "github", "repo": "o/r", "events": ["pr_opened"]});
    for (k, v) in extra.as_object().unwrap() {
        kind[k] = v.clone();
    }
    serde_json::from_value(json!({"id": "t", "kind": kind, "prompt": "p", "enabled": true}))
        .unwrap()
}

#[test]
fn rules_are_validated_when_the_automation_is_saved() {
    let ok = |f: Value| validate_trigger(&github_trigger(json!({"filters": f})));
    assert!(ok(json!([{"field": "labels", "op": "any_of", "value": ["bug"]}])).is_ok());
    assert!(ok(json!([])).is_ok());
    for bad in [
        json!([{"field": "milestone", "op": "is_one_of", "value": ["1"]}]),
        json!([{"field": "labels", "op": "contains", "value": ["bug"]}]),
        json!([{"field": "labels", "op": "any_of", "value": []}]),
        json!([{"field": "labels", "op": "any_of", "value": ["  "]}]),
        json!([{"field": "draft", "op": "is", "value": ["maybe"]}]),
        json!([{"field": "draft", "op": "is", "value": ["true", "false"]}]),
    ] {
        assert!(ok(bad.clone()).is_err(), "{bad}");
    }
    let many: Vec<Value> = (0..21)
        .map(|i| json!({"field": "labels", "op": "any_of", "value": [format!("l{i}")]}))
        .collect();
    assert!(ok(json!(many)).is_err());
}

// One string is a list of one on the way in; the list is what is stored and sent back, and an automation without rules
// writes no `filters` at all (an older client sees the shape it knows).
#[test]
fn a_rule_value_may_be_one_string_and_is_stored_as_a_list() {
    let t = github_trigger(json!({"filters": [
        {"field": "head_branch", "op": "starts_with", "value": "fix/"}]}));
    let TriggerKind::Github { filters, .. } = &t.kind else {
        panic!()
    };
    assert_eq!(filters, &[filter("head_branch", "starts_with", &["fix/"])]);
    let back = serde_json::to_value(&t.kind).unwrap();
    assert_eq!(back["filters"][0]["value"], json!(["fix/"]));
    assert!(
        serde_json::to_value(&github_trigger(json!({})).kind)
            .unwrap()
            .get("filters")
            .is_none()
    );
}

// ─── ci_failed, by poll (#1062) ──────────────────────────────────────────────────────────────────────────────────────

const FAILED_SHA: &str = "0d6bc54dfd6ebd12260b312a2e7838b4bd6f0d57";
const FAILED_RUN: u64 = 49849818777;

fn runs_path(sha: &str) -> String {
    format!("commits/{sha}/check-runs?per_page=100&page=1")
}

/// GitHub as it was for PR #1289 at the commit whose CI failed: open, no labels, 24 check runs of which 4 failed.
fn failed_world() -> FakeGithub {
    let f = FakeGithub::new("nami-bot");
    f.stage(OPEN_PRS, json!([fixture("pull_1289_failed.json")]));
    f.stage(&runs_path(FAILED_SHA), fixture("check_runs_failed.json"));
    f.logs.lock().insert(
        FAILED_RUN,
        "error[E0432]: unresolved import\nFAILED\n".into(),
    );
    f
}

fn failed_pr() -> Value {
    let mut pr = fixture("pull_1289_failed.json");
    pr["author_association"] = json!("MEMBER");
    pr
}

// Acceptance of #1062: a failed check run on an open PR head starts one `ci_failed` task, once.
#[tokio::test]
async fn the_poll_fires_ci_failed_for_an_open_pr_head_once_per_commit() {
    let f = failed_world();
    let c = cfg("ci_failed", vec![]);
    let round = ci_open_prs(&f, REPO, &c, &|_| false).await.unwrap();
    assert_eq!(round.fired.len(), 1);
    let fired = &round.fired[0];
    let o = fired.origin.as_ref().unwrap();
    assert_eq!(o.kind, GithubOriginKind::CiFailed);
    assert_eq!(
        (o.number, o.branch.as_deref(), o.base.as_deref()),
        (
            Some(1289),
            Some("fix/crew-engine-signin-gate"),
            Some("main")
        )
    );
    // The first failed check is named, with the end of its log; the other failures are listed.
    for needle in [
        "Check \"CI\" failed",
        "(PR #1289)",
        "unresolved import",
        "Rust (Linux)",
        "Rust (Windows, full workspace)",
        "Crew server on real systemd",
    ] {
        assert!(fired.event.contains(needle), "{needle}: {}", fired.event);
    }
    // Skipped, neutral, cancelled and green checks are not failures.
    assert!(
        !fired.event.contains("Windows test telemetry"),
        "{}",
        fired.event
    );
    assert!(!fired.event.contains("Rust (macOS)"), "{}", fired.event);
    let key = format!("ci_failed:codeatlasdev/atlas:{FAILED_SHA}");
    assert_eq!(fired.claim.as_deref(), Some(key.as_str()));

    // Claimed: the same commit is not looked up again and fires nothing.
    let reads = f.reads().len();
    let again = ci_open_prs(&f, REPO, &c, &|k| k == key).await.unwrap();
    assert!(again.fired.is_empty());
    assert_eq!(
        f.reads().len(),
        reads + 1,
        "only the PR list is read: {:?}",
        f.reads()
    );
}

// A commit whose checks are still running with none failed yet starts nothing; the first failure does.
#[tokio::test]
async fn the_poll_waits_for_a_failure_and_ignores_a_green_commit() {
    let f = failed_world();
    let c = cfg("ci_failed", vec![]);
    let running = json!({"total_count": 2, "check_runs": [
        {"name": "lint", "status": "completed", "conclusion": "success"},
        {"name": "test", "status": "in_progress", "conclusion": null}]});
    f.stage(&runs_path(FAILED_SHA), running);
    assert!(
        ci_open_prs(&f, REPO, &c, &|_| false)
            .await
            .unwrap()
            .fired
            .is_empty()
    );
    let fail = json!({"total_count": 2, "check_runs": [
        {"name": "lint", "status": "completed", "conclusion": "success"},
        {"name": "test", "status": "completed", "conclusion": "failure", "html_url": "https://github.com/o/r/actions/runs/5/job/6"}]});
    f.stage(&runs_path(FAILED_SHA), fail);
    let fired = ci_open_prs(&f, REPO, &c, &|_| false).await.unwrap().fired;
    assert_eq!(fired.len(), 1);
    // No log for run 5 in the fake: the task still starts and says so.
    assert!(
        fired[0].event.contains("failed log is not available"),
        "{}",
        fired[0].event
    );
}

// The same poll asks for both events from one read of the checks, and a failed commit is never a passed one.
#[tokio::test]
async fn one_read_of_the_checks_serves_ci_failed_and_ci_passed() {
    let f = failed_world();
    let c = Cfg {
        events: vec!["ci_failed".into(), "ci_passed".into()],
        ..cfg("ci_failed", vec![])
    };
    let fired = ci_open_prs(&f, REPO, &c, &|_| false).await.unwrap().fired;
    let kinds: Vec<_> = fired
        .iter()
        .map(|f| f.origin.as_ref().unwrap().kind)
        .collect();
    assert_eq!(kinds, [GithubOriginKind::CiFailed]);
    assert_eq!(
        f.reads()
            .iter()
            .filter(|p| p.contains("/check-runs"))
            .count(),
        1
    );
}

// A `ci_passed`-only automation never reads for failures, and a `ci_failed`-only one never fires for a pass.
#[tokio::test]
async fn each_automation_hears_only_the_events_it_listens_to() {
    let f = failed_world();
    let passed_only = cfg("ci_passed", vec![]);
    assert!(
        ci_open_prs(&f, REPO, &passed_only, &|_| false)
            .await
            .unwrap()
            .fired
            .is_empty()
    );
    let green = json!({"total_count": 1, "check_runs": [
        {"name": "lint", "status": "completed", "conclusion": "success"}]});
    f.stage(&runs_path(FAILED_SHA), green);
    f.stage(
        &format!("commits/{FAILED_SHA}/status"),
        fixture("commit_status_none.json"),
    );
    f.stage("rules/branches/main", json!([]));
    let failed_only = cfg("ci_failed", vec![]);
    assert!(
        ci_open_prs(&f, REPO, &failed_only, &|_| false)
            .await
            .unwrap()
            .fired
            .is_empty()
    );
}

// Filters keep a PR's CI out before a single check run is read (#1061 on #1062's path): no API call is spent on it.
#[tokio::test]
async fn a_filtered_out_pr_costs_no_check_run_read() {
    let f = failed_world();
    let skip = cfg(
        "ci_failed",
        vec![filter("labels", "any_of", &["area: crew"])],
    );
    let round = ci_open_prs(&f, REPO, &skip, &|_| false).await.unwrap();
    assert!(round.fired.is_empty());
    assert_eq!(f.reads(), [OPEN_PRS], "{:?}", f.reads());

    let mut pr = failed_pr();
    pr["labels"] = fixture("pull_1288_labeled.json")["labels"].clone();
    f.stage(OPEN_PRS, json!([pr]));
    assert_eq!(
        ci_open_prs(&f, REPO, &skip, &|_| false)
            .await
            .unwrap()
            .fired
            .len(),
        1
    );
    // The head branch prefix is checked on the same object.
    let wrong = cfg(
        "ci_failed",
        vec![filter("head_branch", "starts_with", &["dependabot/"])],
    );
    assert!(
        ci_open_prs(&f, REPO, &wrong, &|_| false)
            .await
            .unwrap()
            .fired
            .is_empty()
    );
}

// The bound holds for failures as it does for passes.
#[tokio::test]
async fn the_poll_reads_the_checks_of_a_bounded_number_of_open_prs_for_ci_failed() {
    let f = FakeGithub::new("nami-bot");
    let prs: Vec<Value> = (1..=40u64)
        .map(|i| {
            let mut p = failed_pr();
            p["number"] = json!(i);
            p["head"]["sha"] = json!(format!("{i:040x}"));
            p
        })
        .collect();
    let running = json!({"total_count": 1, "check_runs": [
        {"name": "lint", "status": "in_progress", "conclusion": null}]});
    for p in &prs {
        f.stage(
            &runs_path(p["head"]["sha"].as_str().unwrap()),
            running.clone(),
        );
    }
    f.stage(OPEN_PRS, json!(prs));
    let c = cfg("ci_failed", vec![]);
    assert!(
        ci_open_prs(&f, REPO, &c, &|_| false)
            .await
            .unwrap()
            .fired
            .is_empty()
    );
    assert_eq!(f.reads().len(), 1 + MAX_CI_PRS, "{:?}", f.reads());
}

// ─── the branch rules read answers 403 (#1062, #923 item 3) ──────────────────────────────────────────────────────────

const RULES_403: &str = "gh api: gh: Upgrade to GitHub Pro or make this repository public to enable this feature. (HTTP 403)";

fn green_world() -> FakeGithub {
    let f = failed_world();
    f.stage(
        &runs_path(FAILED_SHA),
        json!({"total_count": 1, "check_runs": [
            {"name": "lint", "status": "completed", "conclusion": "success"}]}),
    );
    f.stage(
        &format!("commits/{FAILED_SHA}/status"),
        fixture("commit_status_none.json"),
    );
    f
}

// The private repository of #923: `GET repos/<repo>/rules/branches/<base>` answers 403 on every poll. It means no
// rulesets, like the classic protection read: `ci_passed` fires on the checks that exist, and the poll reports which
// read was refused so the audit can say it.
#[tokio::test]
async fn a_refused_rules_read_counts_as_no_rulesets_and_is_reported() {
    let f = green_world();
    f.stage_error("rules/branches/main", RULES_403);
    f.stage_error(
        "branches/main/protection/required_status_checks",
        "gh api: Not Found (HTTP 404)",
    );
    let round = ci_open_prs(&f, REPO, &cfg("ci_passed", vec![]), &|_| false)
        .await
        .unwrap();
    assert_eq!(round.fired.len(), 1);
    assert_eq!(
        round.fired[0].origin.as_ref().unwrap().kind,
        GithubOriginKind::CiPassed
    );
    assert_eq!(round.rules_unreadable.len(), 1);
    assert_eq!(round.rules_unreadable[0].0, "main");
    assert!(round.rules_unreadable[0].1.contains("403"));
}

// Only the refusal is forgiven: a server error on the rules is not "nothing required".
#[tokio::test]
async fn any_other_failure_of_the_rules_read_is_still_an_error() {
    let f = green_world();
    f.stage_error("rules/branches/main", "GitHub answered 502: bad gateway");
    let mut cache = RequiredCache::new();
    assert!(
        passed(
            &f,
            REPO,
            "main",
            FAILED_SHA,
            &check_runs(&f, REPO, FAILED_SHA).await.unwrap(),
            &mut cache,
        )
        .await
        .is_err()
    );
    assert!(cache.unreadable.is_empty());
}
