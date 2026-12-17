//! An omp that fails ends the task with the engine's stable code and a sentence a person can read, through the runner and the
//! real omp module with a fake `omp` that prints what the real one printed (`engine/testdata/omp-*`).
//!
//! Dogfood N2: the engine's run wrapped its already-coded error once more (`omp: crew.engine.needs_signin: ...`), so the runner
//! found no code, the task had no `error_code`, the chat showed the raw text and no Connect card. The unit tests of the stream
//! called `drive_rpc` directly and never saw the wrap.

use std::path::Path;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};

const AUTH_ERROR: &str = include_str!("../engine/testdata/omp-error-auth.jsonl");
const NO_MODEL: &str = include_str!("../engine/testdata/omp-no-model.txt");

/// A task of a fresh omp crewmate whose omp reads the prompt, prints `output` and exits 1: the failed task.
async fn failed_with(output: &str) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let said = tmp.path().join("said");
    std::fs::write(&said, output).unwrap();
    let bin = fake_agent(
        tmp.path(),
        "omp",
        &format!("read -r _\ncat '{}'\nexit 1", said.display()),
    );
    let _lock = lock_agent_bin().await;
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("omp".into(), bin.to_string_lossy().into_owned())));
    let client = daemon(&tmp.path().join("hostd")).await;
    let made = client
        .call(
            "crewmate_create",
            json!({"name": "Beto", "role": "r", "agent": "omp", "approval": "ask",
                   "engine": {"kind": "omp"}, "workdir": Path::new(tmp.path())}),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap();
    let sent = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = sent["task"]["id"].as_str().unwrap();
    let failed = wait_task_state(&client, id, task, "failed", atlas_core::scaling::HANG).await;
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
    failed
}

#[tokio::test(flavor = "multi_thread")]
async fn an_omp_with_no_model_fails_the_task_with_the_signin_code_and_a_clean_sentence() {
    let failed = failed_with(NO_MODEL).await;
    assert_eq!(failed["error_code"], "crew.engine.needs_signin", "{failed}");
    let e = failed["error"].as_str().unwrap();
    assert!(
        e.starts_with("omp did not start: No default model selected"),
        "{e}"
    );
    assert!(
        !e.contains("crew.engine")
            && !e.contains('|')
            && !e.contains("models.yml")
            && !e.contains("/home/"),
        "no code, no pipes, no path of the server's home: {e}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_omp_the_provider_refused_fails_the_task_with_the_signin_code_and_the_providers_words() {
    let failed = failed_with(AUTH_ERROR).await;
    assert_eq!(failed["error_code"], "crew.engine.needs_signin", "{failed}");
    let e = failed["error"].as_str().unwrap();
    assert!(e.starts_with("omp: ") && e.contains("HTTP 401"), "{e}");
    assert!(
        !e.contains("crew.engine"),
        "the code is not part of the words: {e}"
    );
}
