//! A tool refused again and again says once what it needs (#1233), through a real hostd.

use serde_json::{Value, json};

use super::fixture::{hub_of, log_task};
use super::permissions::rig;
use super::policy::{bash, deny, set};

fn text(reply: &Value) -> String {
    reply["message"].as_str().unwrap_or_default().to_string()
}

async fn record(dir: &std::path::Path, id: &str, task: &str) -> Value {
    hub_of(dir)
        .await
        .crew
        .store
        .task(id, task)
        .unwrap()
        .to_client()
}

async fn audited(client: &crate::HostClient) -> usize {
    let page = client
        .call(
            "crew_audit",
            json!({"kind": "approval_decision", "limit": 100}),
        )
        .await
        .unwrap();
    page["entries"].as_array().unwrap().len()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deny_rule_hit_three_times_asks_the_owner_once_and_is_not_audited_again() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-refused");
    set(
        &r,
        "crew",
        None,
        json!([deny("no-push", &["git", "push"], "no pushes")]),
    )
    .await
    .unwrap();
    for _ in 0..2 {
        r.decided(&task, "Bash", bash("git push")).await;
    }
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    let third = text(&r.decided(&task, "Bash", bash("git push")).await);
    assert!(third.contains("Refused 3 times"), "{third}");
    assert!(third.contains("tell the owner"), "{third}");
    let needs = record(&r.dir, &r.id, &task).await["needs"].clone();
    assert_eq!(needs.as_array().map(Vec::len), Some(1), "{needs}");
    assert_eq!(needs[0]["kind"], "rule", "{needs}");
    assert_eq!(needs[0]["what"], "no-push", "{needs}");
    let lines = audited(&r.client).await;
    let fourth = text(&r.decided(&task, "Bash", bash("git push")).await);
    assert!(fourth.contains("Refused 3 times"), "{fourth}");
    assert_eq!(audited(&r.client).await, lines);
    // Another tool refused twice raises nothing more, and clearing starts the count over.
    r.client
        .call("crew_task_unblock", json!({"id": r.id, "task": task}))
        .await
        .unwrap();
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    let again = text(&r.decided(&task, "Bash", bash("git push")).await);
    assert!(!again.contains("Refused 3 times"), "{again}");
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_that_is_not_signed_in_is_not_reached_a_fourth_time() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-signin");
    let hub = hub_of(&r.dir).await;
    for n in 0..3 {
        crate::crew::journal::feed::hook(
            &hub,
            "/hook/claude",
            &json!({"pane_key": r.pane(&task), "payload": {
                "event": "tool_execution_end", "tool_name": "mcp__linear__list_issues", "tool_use_id": format!("c{n}"),
                "is_error": true, "tool_output": "Error: not signed in. Run the OAuth flow."}}),
        );
    }
    let needs = record(&r.dir, &r.id, &task).await["needs"].clone();
    assert_eq!(needs.as_array().map(Vec::len), Some(1), "{needs}");
    assert_eq!(
        (needs[0]["kind"].as_str(), needs[0]["what"].as_str()),
        (Some("sign_in"), Some("linear"))
    );
    let next = text(
        &r.decided(&task, "mcp__linear__list_issues", json!({}))
            .await,
    );
    assert!(next.contains("Refused 3 times"), "{next}");
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_of_zero_turns_it_off() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-off");
    r.client
        .call("crew_settings_set", json!({"refusal_limit": 0}))
        .await
        .unwrap();
    set(
        &r,
        "crew",
        None,
        json!([deny("no-push", &["git", "push"], "no pushes")]),
    )
    .await
    .unwrap();
    for _ in 0..5 {
        let m = text(&r.decided(&task, "Bash", bash("git push")).await);
        assert!(!m.contains("Refused"), "{m}");
    }
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    r.client.call("shutdown", json!({})).await.ok();
}
