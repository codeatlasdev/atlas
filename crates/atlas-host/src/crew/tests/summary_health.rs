//! The reply summarizer through a real hostd (#1060): a summarizer that fails shows in `crew_settings_get` (`summarizer`),
//! with what the engine printed, and the next summary that works clears it. Before, it showed as the full reply being sent
//! and one line in hostd's log.

use std::time::Duration;

use serde_json::json;

use super::fixture::{daemon, fake_agent, lock_agent_bin, stop_daemon, wait_task_state};

const HANG: Duration = atlas_core::scaling::HANG;

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_summarizer_shows_in_the_crew_settings_and_a_working_one_clears_it() {
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    // A claude that answers with a reply long enough to be summarized.
    let engine = fake_agent(
        tmp.path(),
        "long-engine",
        r#"PAD=$(seq 1 120 | sed 's/.*/padding words/' | tr '\n' ' ')
printf '{"type":"result","session_id":"s1","result":"done %s","is_error":false}\n' "$PAD""#,
    );
    let summarizer = |name: &str, body: &str| {
        crate::crew::runner::set_test_summarizer_bin(Some(
            &fake_agent(tmp.path(), name, body).to_string_lossy(),
        ));
    };
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
        "claude".into(),
        engine.to_string_lossy().into_owned(),
    )));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Pat", "role": "r", "agent": "claude", "approval": "auto", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    client
        .call("crew_settings_set", json!({"short_replies": true}))
        .await
        .unwrap();
    let run = || async {
        let t = client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "go", "source": "test"}),
            )
            .await
            .unwrap();
        let task_id = t["task"]["id"].as_str().unwrap().to_string();
        wait_task_state(&client, &id, &task_id, "done", HANG).await
    };

    let before = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(before["summarizer"], json!({}), "{before}");

    summarizer("failing", "echo 'Model \"x\" not found'; exit 1");
    let done = run().await;
    assert_eq!(done["summarized"], false, "{done}");
    let seen = client.call("crew_settings_get", json!({})).await.unwrap();
    let claude = &seen["summarizer"]["claude"];
    assert_eq!(claude["ok"], false, "{seen}");
    assert!(
        claude["error"]
            .as_str()
            .unwrap_or_default()
            .contains("Model \"x\" not found"),
        "{seen}"
    );
    assert_eq!(claude["model"], "claude-haiku-4-5", "{seen}");

    summarizer("working", "echo 'Short summary of the work.'");
    let done = run().await;
    assert_eq!(done["summarized"], true, "{done}");
    let seen = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(seen["summarizer"]["claude"]["ok"], true, "{seen}");
    assert!(
        seen["summarizer"]["claude"].get("error").is_none(),
        "{seen}"
    );

    crate::crew::runner::set_test_summarizer_bin(None);
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    stop_daemon(client, &dir).await;
}
