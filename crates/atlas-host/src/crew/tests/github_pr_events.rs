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

const REPO: &str = "codeatlasdev/atlas";
/// The pull request of the recordings: `dependabot[bot]`'s #828, `CONTRIBUTOR` to the repository.
const NUMBER: u64 = 828;
const BRANCH: &str = "dependabot/bun/bun-minor-patch-0facd8e386";

fn fixture(name: &str) -> Value {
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
        own_login: "nami-bot".into(),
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
    for needle in [&format!("#{NUMBER}"), BRANCH, "main", "Bump the bun-minor-patch group"] {
        assert!(fired.event.contains(needle), "{needle}: {}", fired.event);
    }
    // The branch instruction (trusted text, ahead of the untrusted block) names the PR's own branch.
    let instruction = branch_instruction(&o).expect("pr_opened works on the PR's branch");
    assert!(instruction.contains(&format!("git checkout {BRANCH}")), "{instruction}");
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
    let mut reporter = Reporter::new(api.clone(), fired.origin.unwrap());
    reporter.start().await.expect("a comment was posted");
    let Write::Create { number, .. } = &api.writes()[0] else {
        panic!("{:?}", api.writes())
    };
    assert_eq!(*number, NUMBER);
}
