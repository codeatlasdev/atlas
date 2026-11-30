//! Contract with the clients' tolerance (#680): an old phone or desktop talks to a newer crew server, whose
//! replies hold values the old client has never seen (a task state, a card kind, a trigger type, a crewmate
//! state, a GitHub origin kind, a GitHub event). The fixture is what hostd serializes, with exactly one value of
//! each set replaced by [`replace`]; both apps load it (desktop `lib/crew/unknown.test.ts`, phone
//! `test/crew_unknown_values_test.dart`) and must show a neutral "Update Atlas to see this" and never throw.
//! Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::unknown_values

use std::path::Path;

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin};
use crate::crew::store::{
    GithubOrigin, GithubOriginKind, Task, TaskAction, TaskState, TriggerKind,
};

const UNKNOWN: &str = "from_the_future";

/// Replace the value at `pointer`, which must hold `was` (so the fixture can never drift from the real
/// serializer's output without this test failing).
fn replace(v: &mut Value, pointer: &str, was: &str) {
    let slot = v
        .pointer_mut(pointer)
        .unwrap_or_else(|| panic!("no {pointer} in the payload"));
    assert_eq!(slot, was, "{pointer} is not what the serializer writes");
    *slot = json!(UNKNOWN);
}

fn task(id: &str, state: TaskState) -> Task {
    let mut t = Task::new("desktop", format!("prompt of {id}"));
    t.id = id.to_string();
    t.ts = 1700000000;
    t.state = state;
    t
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_values_fixture_is_real_payload() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;

    // `crewmate_list` as the server answers it: one crewmate to carry the unknown state, one to carry triggers.
    let newer = create_crewmate(&client, "Newer").await;
    let automated = create_crewmate(&client, "Automated").await;
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": automated, "triggers": [
                {"id": "t-sched", "enabled": true, "prompt": "Review open PRs",
                 "kind": {"type": "schedule", "cron": "0 9 * * 1-5"}},
                {"id": "t-future", "enabled": true, "prompt": "Handle {{event}}",
                 "kind": {"type": "webhook", "token": "tok123"}},
                {"id": "t-gh", "enabled": false, "prompt": "Handle {{event}}",
                 "kind": {"type": "github", "repo": "o/r", "events": ["mention", "ci_failed"]}},
            ]}),
        )
        .await
        .unwrap();
    let mut list = client.call("crewmate_list", json!({})).await.unwrap();
    for c in list["crewmates"].as_array_mut().unwrap() {
        let id = c["id"].as_str().unwrap().to_string();
        c["id"] = json!(if id == newer {
            "crewmate-newer"
        } else {
            "crewmate-automated"
        });
        assert_eq!(c["state"], "idle");
        for t in c["triggers"].as_array_mut().into_iter().flatten() {
            let t = t.as_object_mut().unwrap();
            t.remove("last_fired");
            t.remove("next_fire");
        }
    }
    let crewmates = list["crewmates"].as_array_mut().unwrap();
    crewmates.sort_by_key(|c| c["name"].as_str().unwrap().to_string());
    let (auto, newer) = (0, 1);
    assert_eq!(crewmates[newer]["id"], "crewmate-newer");
    replace(&mut list, &format!("/crewmates/{newer}/state"), "idle");
    replace(
        &mut list,
        &format!("/crewmates/{auto}/triggers/1/kind/type"),
        "webhook",
    );
    replace(
        &mut list,
        &format!("/crewmates/{auto}/triggers/2/kind/events/1"),
        "ci_failed",
    );

    // `crewmate_tasks`: the real `Task` serializer, one task per unknown value, and a known one to sit beside them.
    let mut parked = task("task-card", TaskState::WaitingAction);
    parked.action = Some(TaskAction::Choose {
        question: "Which?".into(),
        options: vec!["A".into(), "B".into()],
    });
    let mut proposes = task("task-add-trigger", TaskState::WaitingAction);
    proposes.action = Some(TaskAction::AddTrigger {
        trigger: TriggerKind::Schedule {
            cron: "0 9 * * *".into(),
        },
        prompt: "Review".into(),
        reason: "every morning".into(),
    });
    let mut from_github = task("task-origin", TaskState::Running);
    from_github.origin = Some(GithubOrigin {
        repo: "o/r".into(),
        kind: GithubOriginKind::CiFailed,
        number: Some(7),
        comment_id: None,
        branch: Some("feat/x".into()),
        reply_comment_id: None,
        base: None,
        requester: None,
    });
    let mut tasks = json!({"tasks": [
        task("task-done", TaskState::Done),
        task("task-state", TaskState::Running),
        parked,
        proposes,
        from_github,
    ]});
    replace(&mut tasks, "/tasks/1/state", "running");
    replace(&mut tasks, "/tasks/2/action/kind", "choose");
    replace(&mut tasks, "/tasks/3/action/trigger/type", "schedule");
    replace(&mut tasks, "/tasks/4/origin/kind", "ci_failed");

    let live = json!({
        "unknown": UNKNOWN,
        "list": list,
        "tasks": tasks,
    });
    let name = "crew_unknown_values.json";
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let paths = [
        root.join("apps/mobile/test/fixtures").join(name),
        root.join("apps/desktop/src/__fixtures__").join(name),
    ];
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        for p in &paths {
            std::fs::write(p, serde_json::to_string_pretty(&live).unwrap() + "\n").unwrap();
        }
    }
    for p in &paths {
        let stored: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap_or_else(|_| {
            panic!("{name} missing: run UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::unknown_values")
        }))
        .unwrap();
        assert_eq!(
            stored,
            live,
            "{} changed: rerun with UPDATE_FIXTURES=1",
            p.display()
        );
    }
    crate::crew::runner::set_test_agent_bin(None);
}
