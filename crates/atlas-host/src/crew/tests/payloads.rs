//! Payloads the apps are tested against that are pure functions of a value: the summarized task
//! and the `crewmate_task` push event. No process is spawned, so unlike the other areas these also
//! run on Windows.

use serde_json::{Value, json};

use crate::crew::events;
use crate::crew::store::{
    GithubOrigin, GithubOriginKind, Side, SideAsk, SideReason, SideRoute, SideState, SideWait,
    Task, TaskState, Trigger,
};

#[test]
fn crewmate_task_summarized_fixture_is_real_payload() {
    let mut task = Task::new("desktop", "list the files");
    task.id = "task-sum-1".to_string();
    task.ts = 1700000000;
    task.state = TaskState::Done;
    task.result = Some("Listed 3 files in src/.".to_string());
    task.reply_full = Some(
        "Found the following main files:\n\
         - foo.rs: main module\n\
         - bar.rs: utilities\n\
         - baz.rs: tests\n\n\
         All files are in the src/ directory. No changes were made."
            .to_string(),
    );
    task.summarized = true;
    super::contract::check(
        "crewmate_task_summarized.json",
        &serde_json::to_value(&task).expect("serialize task"),
    );
}

// Incident: the phone read `e['bot']['id']` while hostd sends a flat `crewmate_id`, so its task list
// never refreshed on a real push. The fixture is the event as `events::task` builds it for the
// runner's broadcast (the same function every emitter calls); the mobile test reads this file.
#[test]
fn crewmate_task_event_fixture_is_real_payload() {
    let mut task = Task::new("desktop", "review the PR");
    task.id = "task-event-1".to_string();
    task.ts = 1700000000;
    task.state = TaskState::Running;
    task.started_at = Some(1700000005);
    task.pane = Some("crew:crewmate-working:task-event-1".to_string());
    let live: Value = serde_json::from_str(&events::task("crewmate-working", Some(&task))).unwrap();

    // The keys clients read: a flat id (never a nested crewmate object), the task inside.
    assert_eq!(live["ev"], "crewmate_task");
    assert_eq!(live["crewmate_id"], "crewmate-working");
    assert_eq!(live["task"]["id"], "task-event-1");
    assert!(live.get("crewmate").is_none() && live.get("bot").is_none());

    super::contract::check("crewmate_task_event.json", &live);

    // A push without a task (a task was queued by a trigger, telegram or the scheduler) is just the id.
    let bare: Value = serde_json::from_str(&events::task("crewmate-working", None)).unwrap();
    assert_eq!(
        bare,
        json!({"ev": "crewmate_task", "crewmate_id": "crewmate-working"})
    );
}

// Issue #204: a task from GitHub carries its origin as structured fields, and a GitHub automation
// carries `handle`/`assignee`/`filters` next to `authors`/`allow_auto`. Both clients read this file; the
// editors must hand every one of those fields back unchanged when an automation is edited, else
// saving it silently resets `authors` and `allow_auto` to their defaults.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host github_origin_fixture_is_real_payload
#[test]
fn github_origin_fixture_is_real_payload() {
    let mut task = Task::new("trigger", "Handle this: [UNTRUSTED CONTENT ...]");
    task.id = "task-gh-1".to_string();
    task.ts = 1700000000;
    task.state = TaskState::Running;
    task.no_auto = true;
    task.trigger_id = Some("gh".to_string());
    task.origin = Some(GithubOrigin {
        repo: "o/r".into(),
        kind: GithubOriginKind::PrReviewComment,
        number: Some(12),
        comment_id: Some(200),
        branch: Some("feat/parser".into()),
        reply_comment_id: Some(9001),
        base: None,
        requester: None,
    });
    let trigger: Trigger = serde_json::from_value(json!({
        "id": "gh", "enabled": true, "prompt": "Handle this: {{event}}",
        "kind": {"type": "github", "repo": "o/r",
                 "events": ["mention", "issue_assigned", "pr_review_comment", "ci_failed", "issue_comment"],
                 "authors": ["owner", "member"], "allow_auto": true,
                 "handle": "nami", "assignee": "nami-bot", "follow_days": 14,
                 "filters": [{"field": "labels", "op": "any_of", "value": ["area: crew"]},
                             {"field": "head_branch", "op": "starts_with", "value": ["fix/"]}]}
    }))
    .unwrap();
    // #803: a task from a PR event carries the PR's base too.
    let mut pr_task = Task::new(
        "trigger",
        "Every check passed on pull request o/r#12 [UNTRUSTED CONTENT ...]",
    );
    pr_task.id = "task-gh-2".to_string();
    pr_task.ts = 1700000100;
    pr_task.state = TaskState::Queued;
    pr_task.no_auto = true;
    pr_task.trigger_id = Some("gh".to_string());
    pr_task.origin = Some(GithubOrigin {
        repo: "o/r".into(),
        kind: GithubOriginKind::CiPassed,
        number: Some(12),
        comment_id: None,
        branch: Some("feat/parser".into()),
        reply_comment_id: None,
        base: Some("main".into()),
        requester: None,
    });
    // #1322: a reply on an issue the crewmate worked on names the comment; a PR's also its branch and base.
    let mut comment_task = Task::new(
        "trigger",
        "New comment on issue o/r#7 [UNTRUSTED CONTENT ...]",
    );
    comment_task.id = "task-gh-3".to_string();
    comment_task.ts = 1700000200;
    comment_task.state = TaskState::Queued;
    comment_task.no_auto = true;
    comment_task.trigger_id = Some("gh".to_string());
    comment_task.origin = Some(GithubOrigin {
        repo: "o/r".into(),
        kind: GithubOriginKind::IssueComment,
        number: Some(7),
        comment_id: Some(101),
        branch: None,
        reply_comment_id: None,
        base: None,
        requester: None,
    });
    let live =
        json!({"task": task, "pr_task": pr_task, "comment_task": comment_task, "trigger": trigger});

    // The keys the clients read.
    assert_eq!(live["task"]["origin"]["kind"], "pr_review_comment");
    assert_eq!(live["task"]["origin"]["reply_comment_id"], 9001);
    assert_eq!(live["pr_task"]["origin"]["kind"], "ci_passed");
    assert_eq!(live["pr_task"]["origin"]["base"], "main");
    assert_eq!(live["comment_task"]["origin"]["kind"], "issue_comment");
    assert_eq!(live["comment_task"]["origin"]["comment_id"], 101);
    assert_eq!(live["trigger"]["kind"]["follow_days"], 14);
    assert_eq!(live["trigger"]["kind"]["handle"], "nami");
    assert_eq!(
        live["trigger"]["kind"]["authors"],
        json!(["owner", "member"])
    );

    super::contract::check("github_origin.json", &live);
}

// #199: a task a hostd restart interrupted goes back to the queue marked `resumed` with its `restarts`
// count; the desktop and the phone read those keys. The fixture is the task exactly as the restart
// recovery (`runner::recover`) leaves it and the serializer writes it.
#[test]
fn crewmate_task_resumed_fixture_is_real_payload() {
    let mut task = Task::new("desktop", "ship the release");
    task.id = "task-resumed-1".to_string();
    task.ts = 1700000000;
    task.state = TaskState::Running;
    task.started_at = Some(1700000005);
    task.pane = Some("crew:crewmate-working:task-resumed-1".to_string());
    let mut task = crate::crew::runner::interrupted_for_fixture(task);
    for step in &mut task.steps {
        step.ts = 1700000010; // the recovery stamps the clock; a fixture must not move
    }
    assert!(task.resumed && task.restarts == 1, "{task:?}");
    super::contract::check(
        "crewmate_task_resumed.json",
        &serde_json::to_value(&task).expect("serialize task"),
    );
}

// #209: a task with images. The phone and the desktop render the thread from these keys and fetch the bytes
// with `crewmate_attachment`. The records come from `attachments::check` (the code that makes them for real),
// the task and its push event from the real serializers, the reply from `attachments::reply`.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_task_attachments_fixtures_are_real_payloads
#[test]
fn crewmate_task_attachments_fixtures_are_real_payloads() {
    use crate::crew::attachments::{self, Incoming};
    const PNG: &[u8] =
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";
    const JPG: &[u8] = &[
        0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1,
    ];

    let mut task = Task::new("mobile", "the header is cut off on this screen");
    task.id = "task-img-1".to_string();
    task.ts = 1700000000;
    task.state = TaskState::Queued;
    let files = attachments::check(
        &task.id,
        &[
            Incoming {
                name: "IMG_0412.PNG".into(),
                bytes: PNG.to_vec(),
            },
            Incoming {
                name: "marked.jpg".into(),
                bytes: JPG.to_vec(),
            },
        ],
    )
    .unwrap();
    task.attachments = files.iter().map(|(a, _)| a.clone()).collect();

    let live = json!({
        "task": task,
        "event": serde_json::from_str::<Value>(&events::task("crewmate-working", Some(&task))).unwrap(),
        "attachment": attachments::reply(&files[0].0, &files[0].1, 0, None),
    });
    // The keys the clients read.
    assert_eq!(live["task"]["attachments"][0]["name"], "IMG_0412.png");
    assert_eq!(live["task"]["attachments"][1]["mime"], "image/jpeg");
    assert_eq!(
        live["event"]["task"]["attachments"][0]["bytes_len"],
        PNG.len()
    );
    assert_eq!(live["attachment"]["last"], true);
    assert!(
        live["task"]["attachments"][0].get("data_b64").is_none(),
        "a task carries records, never bytes"
    );

    super::contract::check("crewmate_task_attachments.json", &live);
}

// #210/#212: a `ui` task parked on `prove_ui` with the agent's one capture and the owner's own image, the
// card both apps render. Records come from `attachments::add` (agent and owner sources), the task and its
// event from the real serializers.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_task_prove_ui_fixtures_are_real_payloads
#[test]
fn crewmate_task_prove_ui_fixtures_are_real_payloads() {
    use crate::crew::attachments::{self, Incoming, SOURCE_AGENT};
    use crate::crew::store::{CrewStore, TaskAction};
    const PNG: &[u8] =
        b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";

    let tmp = tempfile::tempdir().unwrap();
    let store = CrewStore::new(tmp.path());
    let mut task = Task::new("desktop", "restyle the header");
    task.id = "task-ui-1".to_string();
    task.ts = 1700000000;
    task.ui = true;
    let img = |name: &str| Incoming {
        name: name.into(),
        bytes: PNG.to_vec(),
    };
    attachments::add(&store, "c", &mut task, &[img("mock.png")], "").unwrap();
    attachments::add(
        &store,
        "c",
        &mut task,
        &[img("chromium-390-light.png")],
        SOURCE_AGENT,
    )
    .unwrap();
    task.state = TaskState::WaitingAction;
    task.result = Some("Restyled the header.".to_string());
    task.action = Some(TaskAction::ProveUi {
        reason: "Could not prove it: this is a UI task and the agent attached 1 of 2 captures."
            .to_string(),
    });

    let live = json!({
        "task": task,
        "event": serde_json::from_str::<Value>(&events::task("crewmate-working", Some(&task))).unwrap(),
    });
    // The keys the clients read.
    assert_eq!(live["task"]["ui"], true);
    assert_eq!(live["task"]["action"]["kind"], "prove_ui");
    assert_eq!(live["task"]["attachments"][1]["source"], "agent");
    assert!(
        live["task"]["attachments"][0].get("source").is_none(),
        "an owner's image carries no source"
    );

    super::contract::check("crewmate_task_prove_ui.json", &live);
}

// #1243: a read-only task that ended after hostd refused it two calls: the fields both apps read to show the chip and the "Run
// again with changes allowed" card, from the real serializers. An older client ignores both fields and shows the task.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_task_read_only_fixture_is_a_real_payload
#[test]
fn crewmate_task_read_only_fixture_is_a_real_payload() {
    let mut task = Task::new("desktop", "which of my PRs are stuck");
    task.id = "task-ro-1".to_string();
    task.ts = 1700000000;
    task.read_only = true;
    task.read_only_refused = 2;
    task.state = TaskState::Done;
    task.result =
        Some("Two PRs are stuck: #12 waits for review, #15 has a red check. I could not comment on them.".to_string());
    let plain = {
        let mut t = Task::new("desktop", "look again");
        t.id = "task-plain-1".to_string();
        t.ts = 1700000100;
        t
    };

    let live = json!({
        "task": task,
        "event": serde_json::from_str::<Value>(&events::task("crewmate-working", Some(&task))).unwrap(),
        "plain": plain,
    });
    // The keys the clients read; a task that is not read-only carries neither.
    assert_eq!(live["task"]["read_only"], true);
    assert_eq!(live["task"]["read_only_refused"], 2);
    assert_eq!(live["event"]["task"]["read_only"], true);
    assert!(live["plain"].get("read_only").is_none());
    assert!(live["plain"].get("read_only_refused").is_none());

    super::contract::check("crewmate_task_read_only.json", &live);
}

// A message answered beside a crewmate's work (`runner::side`): the receipt while the answer is written, a question the
// answer settled, work that is queued with a word, and one no answer came for. The desktop words all four from this file.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_task_side_fixture_is_a_real_payload
#[test]
fn crewmate_task_side_fixture_is_a_real_payload() {
    let task = |id: &str, prompt: &str, side: Side| {
        let mut t = Task::new("desktop", prompt);
        t.id = id.to_string();
        t.ts = 1700000000;
        t.side = Some(side);
        t
    };
    let answering = Side {
        ask: SideAsk::Auto,
        state: SideState::Answering,
        route: SideRoute::After,
        why: SideWait::Working,
        doing: Some("fix the coupon".to_string()),
        doing_since: Some(1699999280),
        step: Some(4),
        of: Some(5),
        answer: None,
        reason: None,
        answered_at: None,
    };
    let answered = |route, answer: &str| Side {
        state: SideState::Answered,
        route,
        answer: Some(answer.to_string()),
        answered_at: Some(1700000003),
        ..answering.clone()
    };
    let mut now = task(
        "task-side-now",
        "are you still on the coupon?",
        answered(SideRoute::Now, "Yes, the tests are running."),
    );
    now.state = TaskState::Done;
    now.reply = Some("Yes, the tests are running.".to_string());
    now.started_at = Some(1700000003);
    now.finished_at = Some(1700000003);

    let live = json!({
        "answering": task("task-side-answering", "how far are you?", answering.clone()),
        "now": now,
        "after": task(
            "task-side-after",
            "write the release note",
            answered(SideRoute::After, "I write it after the coupon."),
        ),
        "unanswered": task(
            "task-side-unanswered",
            "still there?",
            Side {
                state: SideState::Unanswered,
                why: SideWait::Card,
                reason: Some(SideReason::Failed),
                ..answering
            },
        ),
    });
    super::contract::check("crewmate_task_side.json", &live);
}

// The words hostd sends that a client keeps a message for: every `TaskState`, every step of a queued task
// (`StageCode`) and what it waits for. The
// desktop's tests read this file instead of the Rust source, so a new variant without a message fails there.
#[test]
fn task_words_fixture_is_real_payload() {
    let states = [
        TaskState::Queued,
        TaskState::Running,
        TaskState::Done,
        TaskState::Failed,
        TaskState::Cancelled,
        TaskState::WaitingAction,
    ];
    // A variant added to the enum fails to compile here until it is in the list above.
    for s in states {
        match s {
            TaskState::Queued
            | TaskState::Running
            | TaskState::Done
            | TaskState::Failed
            | TaskState::Cancelled
            | TaskState::WaitingAction => {}
        }
    }
    super::contract::check(
        "crew_task_words.json",
        &json!({
            "task_states": states,
            "waiting_for": {
                "server_busy": crate::crew::runner::SERVER_BUSY,
                "group_busy": crate::crew::runner::GROUP_BUSY,
            },
            "stage_codes": crate::crew::runner::StageCode::ALL.iter().map(|c| c.as_str()).collect::<Vec<_>>(),
        }),
    );
}

// R15 (#712, #1093): a call of a codex crewmate held for the owner with nothing running: the card on its task, and the prompt
// every client lists (`pending_approvals`) with `suspended`. The clients render the card and answer the prompt the same way
// whatever the engine is, which this fixture, read by both apps' tests, pins for an engine behind hostd's gate.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host suspended_approval_fixtures_are_real_payloads
#[test]
fn suspended_approval_fixtures_are_real_payloads() {
    use crate::agents::AgentHub;
    use crate::crew::approval_records::{EventFields, event_fields};
    use crate::crew::store::{ApprovalCard, SessionPin, TaskAction};

    let command = "rm build/old.log";
    let input = json!({ "command": command });
    let pane = "crew:crewmate-working:task-codex-1";
    let hash = "9f2c1d7a4b8e3f60a1c5d2e7b94f0386";
    let mut task = Task::new("desktop", "clean the build directory");
    task.id = "task-codex-1".to_string();
    task.ts = 1700000000;
    task.state = TaskState::WaitingAction;
    task.action = Some(TaskAction::Approval(Box::new(ApprovalCard {
        req: "c0ffee000001".into(),
        tool: "Bash".into(),
        tool_input: input.clone(),
        action_hash: hash.into(),
        rail: None,
        rule: None,
        created_at: 1700000010,
        suspended_at: 1700000130,
        expires_at: 1700259210,
        session: SessionPin {
            engine: "codex".into(),
            id: Some("0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into()),
            file: None,
        },
        tree: Some("head:digest".into()),
        holds_queue: false,
        decision: None,
        code: crate::crew::runner::suspend::CODE_SUSPENDED.into(),
        reason: "A tool call waits for the owner's answer and nothing runs meanwhile; the task continues when it is answered."
            .into(),
    })));

    let hub = AgentHub::default();
    let _prompt = hub
        .open_as(
            Some("c0ffee000001"),
            pane,
            "codex",
            &json!({"tool_name": "Bash", "tool_input": input}),
            true,
            None,
            None,
            Some(event_fields(&EventFields {
                action_hash: hash,
                expires_at: 1700259210,
                created_at: 1700000010,
                reasked_of: None,
                suspendable: true,
                suspended: false,
            })),
        )
        .expect("someone can answer");
    hub.mark_suspended("c0ffee000001");
    let pending = hub.pending_approvals();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0]["suspended"], true);
    assert_eq!(pending[0]["agent"], "codex");

    let live = json!({
        "task": task.to_client(),
        "event": serde_json::from_str::<Value>(&events::task("crewmate-working", Some(&task))).unwrap(),
        "pending": pending[0],
    });
    assert_eq!(live["task"]["action"]["kind"], "approval");
    assert_eq!(live["task"]["action"]["tool"], "Bash");
    assert_eq!(live["task"]["action"]["expires_at"], 1700259210);
    // What only hostd resumes with never reaches a client.
    for card in [&live["task"]["action"], &live["event"]["task"]["action"]] {
        assert!(
            card.get("session").is_none() && card.get("tree").is_none(),
            "{card}"
        );
    }
    super::contract::check("crew_approval_suspended_codex.json", &live);
}

// #1221 #1229 #1233: a failed automation run with its cause and position, what happened to the messages about it, and a
// running task that needs a sign-in. Both apps read these fields; an older client ignores them.
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_task_delivery_fixture_is_a_real_payload
#[test]
fn crewmate_task_delivery_fixture_is_a_real_payload() {
    use crate::crew::delivery::{Delivery, DeliveryState};
    use crate::crew::ended::{Cause, Ended};
    use crate::crew::refusals::{Need, NeedKind};

    let line = |channel: &str, state, reason: Option<&str>| {
        let mut d = Delivery::new("owner", channel, state, reason);
        d.at = 1700000500;
        d
    };
    let mut failed = Task::new("trigger", "nightly changelog");
    failed.id = "task-ended-1".to_string();
    failed.ts = 1700000000;
    failed.state = TaskState::Failed;
    failed.trigger_id = Some("iv".into());
    failed.finished_at = Some(1700000400);
    failed.error =
        Some("Stopped: the task ran for its limit of 30 minutes (wall_minutes_per_task).".into());
    failed.error_code = Some("crew.budget.wall_time".into());
    let mut ended = Ended::new(Cause::WallTime, Some("30".into()));
    ended.stopped_at = Some("Update the changelog".into());
    (ended.item, ended.of) = (Some(3), Some(5));
    failed.ended_because = Some(ended);
    let mut lost = line("telegram", DeliveryState::Failed, Some("blocked"));
    lost.status = Some(403);
    failed.deliveries = vec![lost, line("push", DeliveryState::Skipped, Some("no_phone"))];

    let mut waiting = Task::new("desktop", "open the issues");
    waiting.id = "task-needs-1".to_string();
    waiting.ts = 1700000100;
    waiting.state = TaskState::Running;
    waiting.needs = vec![Need {
        kind: NeedKind::SignIn,
        what: "linear".into(),
        tool: "mcp__linear__list_issues".into(),
        label: None,
        times: 3,
        at: 1700000200,
    }];
    let mut held = line("telegram", DeliveryState::Held, Some("quiet_hours"));
    held.until = Some(1700003600);
    waiting.deliveries = vec![held, line("push", DeliveryState::Sent, None)];

    let live = json!({ "failed": failed.to_client(), "needs": waiting.to_client() });
    assert_eq!(live["failed"]["ended_because"]["class"], "wall_time");
    assert_eq!(live["needs"]["needs"][0]["kind"], "sign_in");
    super::contract::check("crewmate_task_delivery.json", &live);
    // A client that syncs gets the slim push: its notification of the failure needs the cause and the step too.
    let slim: Value =
        serde_json::from_str(&crate::crew::events::task_slim("c1", &failed, 1)).unwrap();
    assert_eq!(
        slim["task"]["ended_because"]["class"], "wall_time",
        "{slim}"
    );
}
