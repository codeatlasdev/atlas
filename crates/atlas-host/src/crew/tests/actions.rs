//! `ATLAS_ACTION` lines: parsed from a reply, parked as `waiting_action`, answered by the user.

use std::time::Duration;

use serde_json::json;

use super::fixture::{daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state};

// ── Test: parse_atlas_action — valid kinds ────────────────────────────────
#[test]
fn parse_atlas_action_valid_kinds() {
    use crate::crew::runner::parse_atlas_action;
    use crate::crew::store::TaskAction;
    let r = parse_atlas_action(
        "text\nATLAS_ACTION: {\"kind\":\"connect_github\",\"reason\":\"to clone x/y\"}\n",
    );
    assert!(matches!(&r, Some(TaskAction::ConnectGithub { reason }) if reason == "to clone x/y"));
    let r2 = parse_atlas_action(
        "ATLAS_ACTION: {\"kind\":\"provide_secret\",\"name\":\"KEY\",\"label\":\"L\",\"reason\":\"R\"}",
    );
    assert!(matches!(&r2, Some(TaskAction::ProvideSecret { name, .. }) if name == "KEY"));
    let r3 = parse_atlas_action(
        "ATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Q?\",\"options\":[\"A\",\"B\"]}",
    );
    assert!(matches!(&r3, Some(TaskAction::Choose { question, .. }) if question == "Q?"));
    let r4 = parse_atlas_action("ATLAS_ACTION: {\"kind\":\"sign_in_engine\",\"engine\":\"omp\"}");
    assert!(matches!(&r4, Some(TaskAction::SignInEngine { engine }) if engine == "omp"));
    // Last line wins
    let r5 = parse_atlas_action(
        "ATLAS_ACTION: {\"kind\":\"connect_github\",\"reason\":\"first\"}\nATLAS_ACTION: {\"kind\":\"sign_in_engine\",\"engine\":\"omp\"}",
    );
    assert!(matches!(&r5, Some(TaskAction::SignInEngine { .. })));
}

#[test]
fn parse_atlas_action_unknown_kind_falls_back_to_input() {
    use crate::crew::runner::parse_atlas_action;
    use crate::crew::store::TaskAction;
    let r = parse_atlas_action(
        "ATLAS_ACTION: {\"kind\":\"future_kind\",\"label\":\"My label\",\"reason\":\"why\"}",
    );
    assert!(matches!(&r, Some(TaskAction::Input { label, .. }) if label == "My label"));
}

#[test]
fn parse_atlas_action_invalid_json_returns_none() {
    use crate::crew::runner::parse_atlas_action;
    assert!(parse_atlas_action("ATLAS_ACTION: not_json").is_none());
    assert!(parse_atlas_action("no action here").is_none());
}

// ── Test: provide_secret value never in task JSON ─────────────────────────
#[tokio::test(flavor = "multi_thread")]
async fn provide_secret_value_never_in_task_json() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd-secret");
    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name":"SecMate","role":"r","agent":"claude","approval":"auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();
    // Call crewmate_action_answer on a non-existent task (expects error).
    // The error message must not contain the secret value.
    let result = client
        .call(
            "crewmate_action_answer",
            json!({"id": crewmate_id, "task": "nonexistent", "value": "supersecret"}),
        )
        .await;
    let err_str = format!("{result:?}");
    assert!(
        !err_str.contains("supersecret"),
        "secret value leaked into error: {err_str}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// ── Test: task_action fixture serialization ────────────────────────────────
#[test]
fn task_action_fixture_is_real_payload() {
    use crate::crew::store::TaskAction;
    let actions: Vec<TaskAction> = vec![
        TaskAction::ConnectGithub {
            reason: "to clone owner/repo".to_string(),
        },
        TaskAction::ProvideSecret {
            name: "API_KEY".to_string(),
            label: "API Key".to_string(),
            reason: "needed for the API".to_string(),
        },
        TaskAction::Input {
            label: "Enter value".to_string(),
            reason: "configuration needed".to_string(),
            placeholder: Some("e.g. my-value".to_string()),
        },
        TaskAction::Choose {
            question: "Which deployment target?".to_string(),
            options: vec!["staging".to_string(), "production".to_string()],
        },
        TaskAction::SignInEngine {
            engine: "omp".to_string(),
        },
        TaskAction::Refused {
            reasons: vec![
                "removes 1 assertion(s) from src/tests.rs (2 removed, 1 added)".to_string(),
                "cites #999, which does not exist in o/r".to_string(),
            ],
        },
        TaskAction::ProveUi {
            reason: "Could not prove it: this is a UI task and the agent attached 1 of 2 captures."
                .to_string(),
        },
        TaskAction::UnattendedEngine {
            engine: "codex".to_string(),
            origin: crate::crew::policy::Origin::Automatic,
            code: crate::crew::runner::unattended::CODE.to_string(),
            reason: "codex cannot ask for approval, so nothing in the crew's policy can hold what this automatic task does on it."
                .to_string(),
        },
        TaskAction::Dropped {
            trigger_id: "t-interval".to_string(),
            cap: 20,
            dropped: 3,
        },
        // Built by the producer's own constructor, not typed field by field.
        crate::crew::budget::Stop {
            limit: crate::crew::budget::Limit::TokensPerDay,
            used: 2_150_000.0,
            max: 2_000_000.0,
            day: "2026-03-02".to_string(),
        }
        .card(),
        TaskAction::Delegation {
            from_crewmate: "crewmate-1".to_string(),
            from_name: "Builder".to_string(),
            from_task: "task-builder".to_string(),
            objective: crate::crew::delegation::text::card_objective("review PR 7"),
            context: "the branch is feat/x; the failing test is in crew/tests".to_string(),
            context_chars: 54,
            paths: vec!["crates/atlas-host/src/crew".to_string()],
            code: crate::crew::delegation::CODE_HOLD.to_string(),
            reason: "no delegation rule names this pair: the owner approves each delegation"
                .to_string(),
        },
        // A call of a codex crewmate held for the owner, nothing running (R15): engine-agnostic for the clients, which read the
        // tool and the expiry; the pin names the engine hostd resumes.
        TaskAction::Approval(Box::new(crate::crew::store::ApprovalCard {
            req: "c0ffee000001".to_string(),
            tool: "Bash".to_string(),
            tool_input: serde_json::json!({"command": "rm build/old.log"}),
            action_hash: "9f2c1d7a4b8e3f60a1c5d2e7b94f0386".to_string(),
            rail: None,
            rule: None,
            created_at: 1700000010,
            suspended_at: 1700000130,
            expires_at: 1700259210,
            session: crate::crew::store::SessionPin {
                engine: "codex".to_string(),
                id: Some("0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".to_string()),
                file: None,
            },
            tree: None,
            holds_queue: false,
            decision: None,
            code: crate::crew::runner::suspend::CODE_SUSPENDED.to_string(),
            reason: "A tool call waits for the owner's answer and nothing runs meanwhile; the task continues when it is answered."
                .to_string(),
        })),
        TaskAction::UncertainCall {
            reason: crate::crew::store::UNCERTAIN_REASON.to_string(),
            calls: vec![crate::crew::store::UncertainCall {
                call_id: "toolu_01".to_string(),
                tool: "Bash".to_string(),
                summary: "gh api -X POST repos/o/r/issues -f title=Bug".to_string(),
            }],
        },
    ];
    super::contract::check(
        "task_actions.json",
        &serde_json::Value::Array(actions.iter().map(|a| a.to_client()).collect()),
    );
}

// ── Test: github project not logged in → waiting_action ───────────────────
#[tokio::test(flavor = "multi_thread")]
async fn github_project_not_logged_in_yields_waiting_action() {
    let _bin_lock = lock_agent_bin().await;
    crate::crew::runner::TEST_FORCE_GITHUB_AUTH.set(Some("to clone test/repo".to_string()));
    crate::crew::runner::TEST_GITHUB_LOGGED_IN.set(Some(false));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd-gh-auth");
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&dir).await;
    let crewmate = client
        .call(
            "crewmate_create",
            json!({"name":"GhMate","role":"r","agent":"claude","approval":"auto"}),
        )
        .await
        .unwrap();
    let crewmate_id = crewmate["id"].as_str().unwrap().to_string();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate_id, "prompt": "do stuff", "source": "test"}),
        )
        .await
        .unwrap();
    let task_id = v["task"]["id"].as_str().unwrap().to_string();
    let task = wait_task_state(
        &client,
        &crewmate_id,
        &task_id,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(task["action"]["kind"], "connect_github");
    assert_eq!(task["action"]["reason"], "to clone test/repo");
    // Now connect: set logged in and call resume.
    crate::crew::runner::TEST_GITHUB_LOGGED_IN.set(Some(true));
    client
        .call("crew_github_connect_resume", json!({}))
        .await
        .unwrap();
    // Task should leave waiting_action state.
    let start = std::time::Instant::now();
    loop {
        let v2 = client
            .call("crewmate_tasks", json!({"id": crewmate_id, "limit": 5}))
            .await
            .unwrap();
        let t = v2["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == task_id)
            .unwrap()
            .clone();
        if t["state"] != "waiting_action" {
            break;
        }
        if start.elapsed() > atlas_core::scaling::HANG {
            panic!("task never left waiting_action");
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    crate::crew::runner::TEST_FORCE_GITHUB_AUTH.set(None);
    crate::crew::runner::TEST_GITHUB_LOGGED_IN.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
