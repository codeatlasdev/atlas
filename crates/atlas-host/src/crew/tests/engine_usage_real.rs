//! The usage of an omp turn (#1059), on the REAL omp (the version `engines-real.yml` pins): a turn of the real engine module
//! against `engine/testdata/fake_anthropic.mjs`, which reports four different token counts for each model call, must give a
//! usage record with all four counts, and the record must be what `crewmate_usage` returns. `engine/testdata/omp-usage.jsonl`
//! is what this run prints, kept for the test that needs no binary (`engine::tests`): this one fails when a release of omp
//! moves where it puts `usage`. Skips, saying so, where omp or `node` is absent; the workflow treats a skip as a failure.

use std::collections::BTreeMap;

use serde_json::json;

use super::permissions::rig;
use super::secrets::task;
use crate::crew::engine::tests::claude_settings_tests::{FakeApi, STUB, installed};
use crate::crew::engine::{Exec, TurnCancel, TurnCtx, run_turn};
use crate::crew::store::{CrewStore, CrewmateSession, EngineConfig};

#[tokio::test(flavor = "multi_thread")]
async fn the_real_omp_reports_all_four_token_counts_and_crewmate_usage_returns_them() {
    for bin in ["omp", "node"] {
        if !installed(bin) {
            eprintln!("SKIP: {bin} is not installed");
            return;
        }
    }
    let rig = rig("omp", "bypass").await;
    let pane = task(&rig, "t1", |_| {}).await;
    let tmp = tempfile::tempdir().unwrap();
    // The atlas MCP server of the turn is a stub (`engine::launch::TEST_MCP_SERVER`): the test binary is not `atlas`.
    let stub = tmp.path().join("stub_mcp.mjs");
    std::fs::write(&stub, STUB).unwrap();
    crate::crew::engine::launch::TEST_MCP_SERVER.set(Some((
        "node".into(),
        vec![
            stub.to_string_lossy().into_owned(),
            tmp.path()
                .join("stub-calls.jsonl")
                .to_string_lossy()
                .into_owned(),
        ],
    )));
    // Two model calls: a `bash` call, then the answer. Each reports 11 input, 7 output, 5 cache-read and 3 cache-write tokens.
    let api = FakeApi::start_with_usage(
        tmp.path(),
        &json!([{"name": "bash", "input": {"command": "ls -1"}}]),
        &json!({"input": 11, "output": 7, "cache_read": 5, "cache_write": 3}),
    );
    let (home, crewmate_dir) = (tmp.path().join("home"), tmp.path().join("crewmate"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&crewmate_dir).unwrap();
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&rig.dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .trim()
            .to_string()
    };
    let (port, token) = (
        get("ATLAS_HOOK_PORT").parse::<u16>().unwrap(),
        get("ATLAS_HOOK_TOKEN"),
    );
    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-not-a-real-key".into()),
        ("ANTHROPIC_BASE_URL".into(), api.url.clone()),
    ]);
    let out = run_turn(TurnCtx {
        engine: &EngineConfig {
            kind: "omp".into(),
            provider: None,
            base_url: None,
            model: None,
            settings: Default::default(),
        },
        session: CrewmateSession::default(),
        prompt: "go",
        crewmate_dir: &crewmate_dir,
        crewmate_id: &rig.id,
        hook_port: port,
        hook_token: &token,
        pane_key: &pane,
        gate_nonce: "",
        extra_env: &env,
        work_dir: rig.work.to_str().unwrap(),
        tools: None,
        mcp: &[],
        health: None,
        cancel: &TurnCancel::new(),
        exec: &Exec::local(),
        text: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    crate::crew::engine::launch::TEST_MCP_SERVER.set(None);
    let out = out.unwrap_or_else(|e| panic!("the real omp turn failed: {e}"));
    let u = out.usage.expect("the real omp reports usage");
    assert_eq!(
        (u.input_tokens, u.output_tokens, u.cache_read, u.cache_write),
        (Some(22), Some(14), Some(10), Some(6)),
        "{u:?}"
    );

    // What the runner does with a turn's usage (`runner::conversation`), read back the way a client does.
    CrewStore::new(&rig.dir)
        .append_usage_of_task(&rig.id, "omp", crate::crew::now_s(), "t1", &u)
        .unwrap();
    let usage = rig
        .client
        .call("crewmate_usage", json!({"id": rig.id}))
        .await
        .unwrap();
    let records = usage["records"].as_array().unwrap();
    assert_eq!(records.len(), 1, "{usage}");
    let r = &records[0];
    assert_eq!(
        (
            &r["input_tokens"],
            &r["output_tokens"],
            &r["cache_read"],
            &r["cache_write"]
        ),
        (&json!(22), &json!(14), &json!(10), &json!(6)),
        "{usage}"
    );
}
