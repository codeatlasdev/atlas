//! A merge hold that resolves on evidence (#1325), through a real hostd and the fake GitHub (`TEST_GITHUB_API`): the owner's
//! `hold` rule with `conditions` lets `gh pr merge` run when the pull request shows what it asks (checks, a crewmate's
//! review, labels, paths), holds it with the failing condition named when one is false, and never lets a task that read or was
//! started by text a stranger can write through.

use std::sync::Arc;

use serde_json::{Value, json};

use super::fixture::lock_agent_bin;
use super::github_fake::FakeGithub;
use super::permissions::{Rig, rig};
use super::policy::{bash, set, store_task};
use crate::crew::github::TEST_GITHUB_API;

const HEAD: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
const MERGE: &str = "gh pr merge 7 --repo acme/app --squash";

/// How a test makes the green pull request fail one condition.
type Spoil = Box<dyn Fn(&FakeGithub)>;

/// Clears the process-wide fake when a test ends, however it ends.
struct Fake;
impl Drop for Fake {
    fn drop(&mut self) {
        *TEST_GITHUB_API.lock() = None;
    }
}

/// A pull request that meets every condition of [`rule`]: green checks, an approval by `rev1` of the head, the label
/// `risk:low`, and files outside `migrations/`.
fn green(api: &FakeGithub) {
    api.stage(
        "pulls/7",
        json!({"number": 7, "state": "open", "head": {"sha": HEAD}, "base": {"ref": "main"},
               "user": {"login": "atlas-crew"}, "labels": [{"name": "Risk:Low"}], "changed_files": 2}),
    );
    api.stage(
        &format!("commits/{HEAD}/check-runs?per_page=100&page=1"),
        json!({"total_count": 2, "check_runs": [
            {"name": "gate", "status": "completed", "conclusion": "success"},
            {"name": "docs", "status": "completed", "conclusion": "skipped"}]}),
    );
    api.stage(
        &format!("commits/{HEAD}/status"),
        json!({"state": "pending", "total_count": 0, "statuses": []}),
    );
    api.stage("rules/branches/main", json!([]));
    api.stage(
        "branches/main/protection/required_status_checks",
        json!({"contexts": ["gate"]}),
    );
    api.stage(
        "pulls/7/files?per_page=100&page=1",
        json!([{"filename": "src/lib.rs"}, {"filename": "docs/a.md"}]),
    );
    api.stage(
        "pulls/7/reviews?per_page=100&page=1",
        json!([{"state": "APPROVED", "commit_id": HEAD, "submitted_at": "2026-12-20T10:00:00Z",
                "user": {"login": "reviewer-bot"}, "body": "looks right\n<!-- atlas-crew:reviewer=rev1 -->"}]),
    );
}

fn rule() -> Value {
    json!({"id": "merge-when-proven", "label": "Merge on evidence",
           "match": {"builtin": ["pr_merge"]}, "effect": "hold",
           "reason": "merging is the owner's unless the pull request proves itself",
           "conditions": {
               "checks": "required_green",
               "review": {"by_crewmate": "rev1"},
               "labels": {"all_of": ["risk:low"]},
               "paths": {"none_of": ["migrations/**", "**/auth/**"]}}})
}

/// A rig on `bypass` with the conditional rule in the crew's file and the fake GitHub staged green.
async fn setup() -> (
    Rig,
    Arc<FakeGithub>,
    Fake,
    tokio::sync::MutexGuard<'static, ()>,
) {
    let lock = lock_agent_bin().await;
    let rig = rig("claude", "bypass").await;
    let api = Arc::new(FakeGithub::new("crew"));
    green(&api);
    *TEST_GITHUB_API.lock() = Some(api.clone());
    set(&rig, "crew", None, json!([rule()])).await.unwrap();
    store_task(&rig, "t-auto", Some("automatic"));
    (rig, api, Fake, lock)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_runs_when_every_condition_holds_and_the_audit_says_which_passed() {
    let (rig, api, _fake, _lock) = setup().await;

    let reply = rig.decided("t-auto", "Bash", bash(MERGE)).await;
    assert_eq!(reply, json!({"behavior": "allow"}), "{reply}");

    let entries: Vec<Value> = rig
        .audit("approval_decision")
        .await
        .into_iter()
        .filter(|d| d["task_id"] == "t-auto")
        .collect();
    assert_eq!(entries.len(), 1, "{entries:?}");
    let e = &entries[0];
    assert_eq!(
        (
            e["source"].as_str(),
            e["rule"].as_str(),
            e["decision"].as_str()
        ),
        (Some("policy"), Some("merge-when-proven"), Some("allow")),
        "{e}"
    );
    let c = &e["conditions"][0];
    assert_eq!(c["rule"], "merge-when-proven", "{e}");
    assert_eq!(
        c["passed"],
        json!(["checks", "review", "labels", "paths"]),
        "{e}"
    );
    assert_eq!(c["failed"], json!([]), "{e}");
    assert_eq!(
        (c["pr"].as_str(), c["head"].as_str()),
        (Some("acme/app#7"), Some(HEAD))
    );
    // It asked GitHub about this pull request and nothing else.
    assert!(
        api.reads()
            .iter()
            .all(|p| p.contains("7") || p.contains(HEAD) || p.contains("main")),
        "{:?}",
        api.reads()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_merge_whose_pull_request_fails_one_condition_is_held_with_a_card_that_names_it() {
    let cases: [(&str, Spoil, &str); 6] = [
        (
            "labels",
            Box::new(|api| {
                api.stage(
                    "pulls/7",
                    json!({"number": 7, "state": "open", "head": {"sha": HEAD}, "base": {"ref": "main"},
                           "user": {"login": "atlas-crew"}, "labels": [{"name": "risk:high"}], "changed_files": 2}),
                )
            }),
            "lacks the label risk:low",
        ),
        (
            "paths",
            Box::new(|api| {
                api.stage(
                    "pulls/7/files?per_page=100&page=1",
                    json!([{"filename": "src/lib.rs"},
                           {"filename": "db/new.sql", "previous_filename": "migrations/001.sql"}]),
                )
            }),
            "migrations/001.sql",
        ),
        (
            "checks",
            Box::new(|api| {
                api.stage(
                    &format!("commits/{HEAD}/check-runs?per_page=100&page=1"),
                    json!({"total_count": 1, "check_runs": [
                        {"name": "gate", "status": "completed", "conclusion": "failure"}]}),
                )
            }),
            "the check gate failed",
        ),
        (
            "review",
            Box::new(|api| {
                // Approved, then the branch moved: the approval is of an earlier commit.
                api.stage(
                    "pulls/7/reviews?per_page=100&page=1",
                    json!([{"state": "APPROVED", "commit_id": "0000000000000000000000000000000000000000",
                            "submitted_at": "2026-12-20T10:00:00Z", "user": {"login": "reviewer-bot"},
                            "body": "<!-- atlas-crew:reviewer=rev1 -->"}]),
                )
            }),
            "earlier commit",
        ),
        (
            "review",
            Box::new(|api| {
                // Another crewmate's approval, and a human's with no marker, are not rev1's.
                api.stage(
                    "pulls/7/reviews?per_page=100&page=1",
                    json!([{"state": "APPROVED", "commit_id": HEAD, "body": "<!-- atlas-crew:reviewer=rev2 -->"},
                           {"state": "APPROVED", "commit_id": HEAD, "body": "lgtm"}]),
                )
            }),
            "rev1 has not reviewed",
        ),
        (
            "review",
            Box::new(|api| {
                // The marker, from the pull request's own author: GitHub would not have taken the approval, so it is not one.
                api.stage(
                    "pulls/7/reviews?per_page=100&page=1",
                    json!([{"state": "APPROVED", "commit_id": HEAD, "user": {"login": "Atlas-Crew"},
                            "body": "<!-- atlas-crew:reviewer=rev1 -->"}]),
                )
            }),
            "another account",
        ),
    ];
    for (name, spoil, text) in cases {
        let (rig, api, _fake, _lock) = setup().await;
        spoil(&api);
        let (call, ev) = rig.held("t-auto", "Bash", bash(MERGE)).await;
        assert_eq!(ev["rule"]["id"], "merge-when-proven", "{name}: {ev}");
        let reason = ev["rule"]["reason"].as_str().unwrap();
        assert!(
            reason.contains("Conditions not met") && reason.contains(name) && reason.contains(text),
            "{name}: the card must say what failed: {reason}"
        );
        let c = &ev["rule"]["conditions"][0];
        assert_eq!(c["failed"][0]["condition"], name, "{ev}");
        // The other conditions were read and passed: only the false one is named.
        assert_eq!(c["failed"].as_array().unwrap().len(), 1, "{ev}");
        assert_eq!(c["passed"].as_array().unwrap().len(), 3, "{ev}");
        rig.answer(&ev, false, None, Some("no")).await;
        assert_eq!(call.await.unwrap()["behavior"], "deny");
        let held = rig.audit("approval_decision").await;
        assert_eq!(held[0]["source"], "person", "{held:?}");
        assert_eq!(
            held[0]["conditions"][0]["failed"][0]["condition"], name,
            "{held:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_read_of_github_holds_every_condition() {
    let (rig, api, _fake, _lock) = setup().await;
    api.stage_error("pulls/7", "GitHub answered 502: bad gateway");
    let (call, ev) = rig.held("t-auto", "Bash", bash(MERGE)).await;
    let c = &ev["rule"]["conditions"][0];
    assert_eq!(c["passed"], json!([]), "{ev}");
    assert_eq!(c["failed"].as_array().unwrap().len(), 4, "{ev}");
    assert!(
        ev["rule"]["reason"].as_str().unwrap().contains("502"),
        "{ev}"
    );
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();

    // A read of the checks that fails after the pull request was read holds only through the condition that needed it.
    green(&api);
    api.rest_errors.lock().clear();
    api.stage_error(
        "pulls/7/reviews?per_page=100&page=1",
        "GitHub answered 403: rate limited",
    );
    let (call, ev) = rig
        .held("t-auto", "Bash", bash("gh pr merge 7 --repo acme/app"))
        .await;
    assert_eq!(
        ev["rule"]["conditions"][0]["failed"][0]["condition"], "review",
        "{ev}"
    );
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_a_strangers_text_started_never_passes_by_conditions_and_asks_github_nothing() {
    let (rig, api, _fake, _lock) = setup().await;
    for (task, mark) in [
        ("t-gh", json!({"no_auto": true})),
        (
            "t-taint",
            json!({"run": {"taint": {"reason": "mcp_output", "source": "an external tool"}}}),
        ),
    ] {
        let mut v = serde_json::to_value(crate::crew::store::Task::new("test", "do it")).unwrap();
        v["id"] = json!(task);
        for (k, val) in mark.as_object().unwrap() {
            v[k] = val.clone();
        }
        crate::crew::store::CrewStore::new(&rig.dir)
            .append_task(&rig.id, &serde_json::from_value(v).unwrap())
            .unwrap();
        let (call, ev) = rig.held(task, "Bash", bash(MERGE)).await;
        // The rail holds it before any rule is read: a card, never an allow.
        assert_eq!(ev["rail"], "no_auto", "{task}: {ev}");
        rig.answer(&ev, false, None, None).await;
        assert_eq!(call.await.unwrap()["behavior"], "deny", "{task}");
    }
    assert!(
        api.reads().is_empty(),
        "nothing was read for them: {:?}",
        api.reads()
    );
}

#[tokio::test]
async fn the_evaluation_itself_refuses_an_untrusted_task_whatever_the_pull_request_says() {
    use crate::crew::approval::Call;
    use crate::crew::policy::{Hit, conditions, matching};

    let api = FakeGithub::new("crew");
    green(&api);
    let input = bash(MERGE);
    let call = Call {
        tool: "Bash",
        input: &input,
        work_dir: None,
        no_auto: false,
    };
    let rule: crate::crew::policy::Rule = serde_json::from_value(rule()).unwrap();
    let rules = [("crew", &rule)];
    let ctx = matching::Context {
        origin: crate::crew::policy::rule::Origin::Automatic,
        engine: "claude",
    };
    let found = matching::best(rules, &ctx, &call).unwrap().unwrap();
    let hit = Hit::of(found.scope, found.rule);
    assert!(hit.effect == crate::crew::policy::Effect::Hold);
    let mut conditional = hit.clone();
    conditional.conditions = found
        .lifts
        .iter()
        .map(|r| conditions::Lift::new(r))
        .collect();
    // Trusted: the same pull request passes.
    let ok = conditions::evaluate(&api, conditional.clone(), &call, None, "pat", false).await;
    assert_eq!(
        ok.effect,
        crate::crew::policy::Effect::Allow,
        "{}",
        ok.reason
    );
    // Untrusted: never, and GitHub is not asked.
    let reads = api.reads().len();
    let no = conditions::evaluate(&api, conditional, &call, None, "pat", true).await;
    assert_eq!(no.effect, crate::crew::policy::Effect::Hold);
    assert!(
        no.reason.contains("never passes by conditions"),
        "{}",
        no.reason
    );
    assert_eq!(api.reads().len(), reads);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_merge_that_names_one_pull_request_hostd_can_read_passes() {
    let (rig, _api, _fake, _lock) = setup().await;
    // Each of these would merge a pull request, and none says which one, or when, or past which rules.
    for line in [
        "gh pr merge --squash",
        "gh pr merge my-branch",
        "gh pr merge 7 --repo acme/app --auto",
        "gh pr merge 7 --repo acme/app --admin",
        "gh pr merge 7 8 --repo acme/app",
        "gh pr merge 7 --repo acme/app --match-head-commit 0000000000000000000000000000000000000000",
        "gh pr merge 7",
        "gh pr merge 7 --repo acme/app && gh pr merge 8 --repo acme/app",
        "gh api graphql -f query='mutation { mergePullRequest(input: {pullRequestId: \"x\"}) { clientMutationId } }'",
        "gh api repos/acme/app/pulls/7/merge -X PUT -f merge_method=squash -f sha=0000000000000000000000000000000000000000",
        "bun run pr:merge 7",
    ] {
        let (call, ev) = rig.held("t-auto", "Bash", bash(line)).await;
        assert!(ev["rule"]["id"].is_string(), "{line}: {ev}");
        rig.answer(&ev, false, None, None).await;
        assert_eq!(call.await.unwrap()["behavior"], "deny", "{line}");
    }
    // The ways to name the same pull request run.
    for line in [
        "gh pr merge 7 --repo acme/app",
        "gh pr merge https://github.com/acme/app/pull/7 --squash --delete-branch",
        "gh pr merge 7 -R acme/app -s",
        "gh pr merge 7 --repo=acme/app --match-head-commit=a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
        "gh api repos/acme/app/pulls/7/merge -X PUT -f merge_method=squash",
        "gh api repos/acme/app/pulls/7/merge --method PUT -f sha=a1b2c3d4e5f60718293a4b5c6d7e8f9012345678",
    ] {
        let reply = rig.decided("t-auto", "Bash", bash(line)).await;
        assert_eq!(reply["behavior"], "allow", "{line}: {reply}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn conditions_never_lift_another_hold_that_stands_next_to_the_merge() {
    let (rig, api, _fake, _lock) = setup().await;
    // The owner also holds every merge for a person: that hold has no conditions, so it stands.
    set(
        &rig,
        "crew",
        None,
        json!([rule(), {"id": "always-ask", "match": {"builtin": ["pr_merge"]}, "effect": "hold"}]),
    )
    .await
    .unwrap();
    let (call, ev) = rig.held("t-auto", "Bash", bash(MERGE)).await;
    // A plain hold decides (the first of equals: the shipped one), carries no conditions and asks GitHub nothing.
    assert!(ev["rule"].get("conditions").is_none(), "{ev}");
    assert!(api.reads().is_empty(), "{:?}", api.reads());
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();

    // A destructive command in the same call is held by its shipped rule, merge or not.
    set(&rig, "crew", None, json!([rule()])).await.unwrap();
    let (call, ev) = rig
        .held("t-auto", "Bash", bash(&format!("rm -rf ~ ; {MERGE}")))
        .await;
    assert_eq!(ev["rule"]["id"], "default.destructive", "{ev}");
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rule_with_conditions_that_cannot_work_is_refused_when_written() {
    async fn bad(rig: &Rig, rule: Value, want: &str) {
        let err = set(rig, "crew", None, json!([rule]))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains(want), "wanted {want:?} in {err}");
    }
    let rig = rig("claude", "bypass").await;
    let on = |effect: &str, matcher: Value, cond: Value| json!({"id": "x", "match": matcher, "effect": effect, "conditions": cond});
    let merge = json!({"builtin": ["pr_merge"]});
    bad(
        &rig,
        on("allow", merge.clone(), json!({"checks": "required_green"})),
        "only a hold",
    )
    .await;
    bad(
        &rig,
        on("deny", merge.clone(), json!({"checks": "required_green"})),
        "only a hold",
    )
    .await;
    bad(
        &rig,
        on(
            "hold",
            json!({"argv_prefix": ["make"]}),
            json!({"checks": "required_green"}),
        ),
        "pr_merge",
    )
    .await;
    bad(
        &rig,
        on("hold", merge.clone(), json!({"checks": "some_green"})),
        "some_green",
    )
    .await;
    bad(
        &rig,
        on("hold", merge.clone(), json!({"labels": {"all_of": []}})),
        "labels.all_of",
    )
    .await;
    bad(
        &rig,
        on("hold", merge.clone(), json!({"paths": {"none_of": ["[x"]}})),
        "not a glob",
    )
    .await;
    bad(
        &rig,
        on(
            "hold",
            merge.clone(),
            json!({"review": {"by_crewmate": "a b"}}),
        ),
        "by_crewmate",
    )
    .await;
    bad(
        &rig,
        on("hold", merge.clone(), json!({"speed": "fast"})),
        "speed",
    )
    .await;
    // A rule with no conditions says nothing new.
    set(&rig, "crew", None, json!([on("hold", merge, json!({}))]))
        .await
        .unwrap();
    let got = rig.client.call("crew_policy_get", json!({})).await.unwrap();
    assert!(got["rules"][0].get("conditions").is_none(), "{got}");
}

/// The held call as every client receives it (`agent_approval`, `rule.conditions`): the contract the desktop's and the phone's
/// cards read (`testdata/crew/crew_approval_merge_conditions.json`).
#[tokio::test]
async fn the_held_merge_reaches_clients_with_the_failing_condition_named() {
    use crate::agents::AgentHub;
    use crate::crew::approval::Call;
    use crate::crew::approval_records::{EventFields, event_fields};
    use crate::crew::policy::{Hit, conditions, matching, rule::Origin};

    let api = FakeGithub::new("crew");
    green(&api);
    api.stage(
        "pulls/7",
        json!({"number": 7, "state": "open", "head": {"sha": HEAD}, "base": {"ref": "main"},
               "user": {"login": "atlas-crew"}, "labels": [{"name": "risk:high"}], "changed_files": 2}),
    );
    api.stage(
        "pulls/7/files?per_page=100&page=1",
        json!([{"filename": "src/lib.rs"}, {"filename": "migrations/001.sql"}]),
    );
    let input = bash(MERGE);
    let call = Call {
        tool: "Bash",
        input: &input,
        work_dir: None,
        no_auto: false,
    };
    let rule: crate::crew::policy::Rule = serde_json::from_value(rule()).unwrap();
    let ctx = matching::Context {
        origin: Origin::Automatic,
        engine: "claude",
    };
    let found = matching::best([("crew", &rule)], &ctx, &call)
        .unwrap()
        .unwrap();
    let mut hit = Hit::of(found.scope, found.rule);
    hit.conditions = found
        .lifts
        .iter()
        .map(|r| conditions::Lift::new(r))
        .collect();
    let hit = conditions::evaluate(&api, hit, &call, None, "pat", false).await;

    let hub = AgentHub::default();
    let _prompt = hub
        .open_as(
            Some("c0ffee000002"),
            "crew:crewmate-working:task-merge-1",
            "claude",
            &json!({"tool_name": "Bash", "tool_input": input}),
            true,
            None,
            Some(hit.event()),
            Some(event_fields(&EventFields {
                action_hash: "5d1e9a0c7b3f4826a9d0e1c2b3a49587",
                expires_at: 1700259210,
                created_at: 1700000010,
                reasked_of: None,
                suspendable: false,
                suspended: false,
            })),
        )
        .expect("someone can answer");
    let pending = hub.pending_approvals();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let failed = &pending[0]["rule"]["conditions"][0]["failed"];
    assert_eq!(failed.as_array().unwrap().len(), 2, "{pending:?}");
    super::contract::check("crew_approval_merge_conditions.json", &pending[0]);
}
