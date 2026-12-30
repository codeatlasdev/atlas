//! Contract with the phone's crew screens (`apps/mobile/lib/features/crew/{audit,usage,settings}`): the
//! replies of `crewmate_audit`, `crew_audit`, `crewmate_usage`, `engine_limits` and `crew_settings_get`
//! as a real hostd answers them, written to `testdata/crew/` and read by the Dart model tests.
//! Volatile values (clock, random ids) are fixed before the comparison.
//! Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::mobile_payloads

use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state,
};

/// `memory_budget` of the settings reply is the sum of the caps and the memory of the machine the test runs on
/// (none on a Mac): the shape is the real one, the numbers are fixed so the fixture is the same on every runner.
fn pin_machine(settings: &mut Value) {
    let b = &mut settings["memory_budget"];
    assert!(b["caps_sum"].is_u64(), "{b}");
    assert!(b["over"].is_boolean(), "{b}");
    *b = json!({"caps_sum": 3u64 << 30, "mem_total": 16u64 << 30, "over": false});
    // The heavy budget follows the machine's memory too: what it computes on 16 GiB with 4 agents.
    let h = &mut settings["heavy_memory"];
    assert!(h["bytes"].is_u64() && h["applied"].is_boolean(), "{h}");
    h["bytes"] = json!(13u64 << 30);
    h["mem_total"] = json!(16u64 << 30);
}

#[tokio::test(flavor = "multi_thread")]
async fn audit_fixtures_are_real_payloads() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let script = Hooks::new()
        .tool("Bash", json!({"command": "cargo test -p atlas-host"}))
        .done("ok")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Fixture").await;
    client
        .call(
            "crewmate_secret_set",
            json!({"mode": "env", "id": id, "key": "GITHUB_TOKEN", "value": "ghp_fixture_value_1"}),
        )
        .await
        .unwrap();
    // What shapes the next task is on record too: the owner's edit of the memory and of the role.
    client
        .call(
            "crewmate_memory_set",
            json!({"id": id, "text": "- run the tests before a push\n"}),
        )
        .await
        .unwrap();
    client
        .call(
            "crewmate_update",
            json!({"id": id, "role": "keeps the tests green"}),
        )
        .await
        .unwrap();
    client
        .call("crewmate_update", json!({"id": id, "approval": "edits"}))
        .await
        .unwrap();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "run the tests", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    client.call("crew_pause", json!({})).await.unwrap();
    client.call("crew_resume", json!({})).await.unwrap();
    // The task is `done` a beat before its `task_finished` entry is written: wait for the entry.
    for _ in 0..1200 {
        let a = client
            .call("crewmate_audit", json!({"id": id, "kind": "task_finished"}))
            .await
            .unwrap();
        if !a["entries"].as_array().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let mut mate = client
        .call("crewmate_audit", json!({"id": id}))
        .await
        .unwrap();
    let mut crew = client.call("crew_audit", json!({})).await.unwrap();
    for (reply, expect) in [
        (
            &mate,
            &[
                "task_queued",
                "task_started",
                "tool_call",
                "task_finished",
                "config_changed",
                "secret_set",
                "memory_changed",
                "profile_changed",
            ][..],
        ),
        (&crew, &["crewmate_created", "paused", "resumed"][..]),
    ] {
        let kinds: Vec<&str> = reply["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap())
            .collect();
        for k in expect {
            assert!(kinds.contains(k), "no {k} entry in {kinds:?}");
        }
    }
    // The contract the phone reads: newest first.
    for reply in [&mate, &crew] {
        let seqs: Vec<u64> = reply["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["seq"].as_u64().unwrap())
            .collect();
        assert!(
            seqs.windows(2).all(|w| w[0] > w[1]),
            "entries are not newest first: {seqs:?}"
        );
    }
    // Stable ids, times and order: hooks, the task's end and the approval are written by different tasks,
    // so how they interleave varies between runs (as in the desktop fixture, #231); pin the shapes.
    // Keys sorted at every level, so the order does not depend on serde_json's `preserve_order`.
    fn canon(v: &Value) -> String {
        match v {
            Value::Object(m) => {
                let mut kv: Vec<_> = m
                    .iter()
                    .map(|(k, v)| format!("{k:?}:{}", canon(v)))
                    .collect();
                kv.sort();
                format!("{{{}}}", kv.join(","))
            }
            Value::Array(a) => format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(",")),
            v => v.to_string(),
        }
    }
    for reply in [&mut mate, &mut crew] {
        let entries = reply["entries"].as_array_mut().unwrap();
        for e in entries.iter_mut() {
            for key in ["crewmate_id", "id"] {
                if e[key].is_string() {
                    e[key] = json!("crewmate-fixture");
                }
            }
            if e["task_id"].is_string() {
                e["task_id"] = json!("task-fixture");
            }
            if e["key_id"].is_string() {
                e["key_id"] = json!("SHA256:fixture"); // a fresh random key per run
            }
            e["ts"] = json!(0);
            e["seq"] = json!(0);
            e["prev_hash"] = json!("0".repeat(64)); // varies with the clock and the ids
        }
        entries.sort_by_cached_key(canon);
        let n = entries.len() as u64;
        for (i, e) in entries.iter_mut().enumerate() {
            e["seq"] = json!(n - i as u64);
            e["ts"] = json!(1_700_000_000 + n - i as u64);
        }
    }
    super::contract::check("crewmate_audit.json", &mate);
    super::contract::check("crew_audit.json", &crew);

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The test engine path (`run_fake`) reports no usage, so the record is appended by the writer the runner
// calls after a real turn (`CrewStore::append_usage`) and read back by the real `crewmate_usage`.
#[tokio::test(flavor = "multi_thread")]
async fn usage_limits_and_settings_fixtures_are_real_payloads() {
    use crate::crew::store::{CrewStore, UsageRecord};

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "UsageMate").await;
    let store = CrewStore::new(&dir);
    for (ts, input, output) in [(1_700_000_000, 1200, 340), (1_700_000_100, 800, 90)] {
        store
            .append_usage(
                &id,
                "claude",
                ts,
                &UsageRecord {
                    model: Some("claude-sonnet-4".into()),
                    input_tokens: Some(input),
                    output_tokens: Some(output),
                    cache_read: Some(9000),
                    cache_write: Some(150),
                    cost_usd: Some(0.0123),
                    duration_ms: Some(4200),
                },
            )
            .unwrap();
    }

    let mut usage = client
        .call("crewmate_usage", json!({"id": id, "since": 0}))
        .await
        .unwrap();
    let records = usage["records"].as_array_mut().unwrap();
    assert_eq!(records.len(), 2, "{records:?}");
    for r in records.iter_mut() {
        assert!(r["input_tokens"].is_number(), "input_tokens: {r}");
        r["crewmate_id"] = json!("crewmate-fixture");
    }
    super::contract::check("crewmate_usage.json", &usage);

    let limits = client.call("engine_limits", json!({})).await.unwrap();
    assert!(limits["limits"].is_object(), "{limits}");
    super::contract::check("engine_limits.json", &limits);

    // The default (nothing saved), then an explicit model: both shapes the settings screen reads.
    let mut default = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(default["short_replies"], true, "{default}");
    pin_machine(&mut default);
    super::contract::check("crew_settings.json", &default);
    client
        .call(
            "crew_settings_set",
            json!({"short_replies": false, "short_replies_model": "haiku"}),
        )
        .await
        .unwrap();
    let mut custom = client.call("crew_settings_get", json!({})).await.unwrap();
    assert_eq!(custom["short_replies"], false, "{custom}");
    pin_machine(&mut custom);
    super::contract::check("crew_settings_custom.json", &custom);

    client.call("shutdown", json!({})).await.ok();
}

// Guards PhoneCrewAudit gap 3: `ask_user` blocks the agent for up to 30 min on a question only the phone
// could answer, and the phone's `CrewmateTask` never parsed `ask`. The fixture is the task as hostd really
// reports it while the agent waits (a real `POST /crew/<id>/ask` from the agent's MCP server, read back
// with `crewmate_tasks`), the answer goes in with `crewmate_answer` exactly as the phone sends it, and
// the agent's call returns it. Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::mobile_payloads
#[tokio::test(flavor = "multi_thread")]
async fn ask_user_fixtures_are_real_payloads_and_the_phones_answer_wakes_the_agent() {
    use super::prove_ui::{post_hook, send, task_of};
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "sleep 600"));
    let client = daemon(&dir).await;
    // The run events of the wait too: the desktop reads what the task waits on (`phase waiting on=question`) from them.
    client
        .call("push_wants", json!({"caps": ["crew_run_events"]}))
        .await
        .expect("push_wants");
    let mut run = client.events();
    // The store says `running` a moment before the push does: open that window, so the agent's question can land in it.
    crate::crew::runner::TEST_PAUSE_BEFORE_START_PUSH.set(Some(Duration::from_millis(500)));
    let id = create_crewmate(&client, "Asker").await;
    let task = send(&client, &id, "pick a deploy target", false).await;
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;
    let pane = crate::crew::pane::key(&id, &task);
    // The store says `running` before the push does (the runner stores, then tells). A real agent asks after the push,
    // so the run's first line is its start; here the question is posted by hand, and must wait for that line too.
    let mut lines: Vec<Value> = vec![];
    let started = tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let ev = run.recv().await.expect("events");
            if ev["ev"] == "crew_run" && ev["task_id"] == task.as_str() {
                lines.push((*ev).clone());
                if ev["event"]["phase"] == "running" {
                    return;
                }
            }
        }
    })
    .await;
    assert!(
        started.is_ok(),
        "the start never reached the run events: {lines:#?}"
    );

    // The agent asks and blocks, as `tool_ask_user` does.
    let (d2, id2, pane2) = (dir.clone(), id.clone(), pane.clone());
    let asked = tokio::spawn(async move {
        post_hook(
            &d2,
            &id2,
            "ask",
            json!({"pane_key": pane2, "ask_id": "ask-fixture-1",
                   "question": "Deploy to which environment?",
                   "options": [{"key": "stg", "title": "Staging", "subtitle": "safe"},
                               {"key": "prod", "title": "Production"}],
                   "allow_text": true}),
        )
        .await
    });
    let mut open = Value::Null;
    for _ in 0..1200 {
        open = task_of(&client, &id, &task).await;
        // The question lands on the task first and the wait it holds a moment later: the fixture shows both.
        if open["ask"].is_object() && open["run"]["waiting_on"].is_object() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(open["ask"]["id"], "ask-fixture-1", "{open}");
    assert!(open["ask"].get("answered").is_none(), "unanswered: {open}");

    let mut waiting = json!({"tasks": [open.clone()]});
    waiting["tasks"][0]["id"] = json!("task-asking");
    waiting["tasks"][0]["ts"] = json!(1700000000);
    waiting["tasks"][0]["started_at"] = json!(1700000005);
    waiting["tasks"][0]["pane"] = json!("crew:crewmate-fixture:task-asking");
    waiting["tasks"][0]["steps"] = json!([]);
    // The moment the wait began is the clock of the run; the shape (a wait that has begun) is what the clients read.
    assert!(waiting["tasks"][0]["waiting_since"].is_u64(), "{waiting}");
    waiting["tasks"][0]["waiting_since"] = json!(1700000010);
    waiting["tasks"][0]["tz"] = Value::Null;
    if let Some(o) = waiting["tasks"][0].as_object_mut() {
        o.remove("tz");
    }

    // The phone's answer, as `crewmate_answer {id, ask_id, key}` (Act scope) carries it.
    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "ask-fixture-1", "key": "stg"}),
        )
        .await
        .unwrap();
    let (status, reply) = tokio::time::timeout(atlas_core::scaling::HANG, asked)
        .await
        .expect("the agent's ask never returned")
        .unwrap();
    assert!(status.contains("200"), "{status} {reply}");
    assert_eq!(reply["answer"], "stg", "{reply}");
    let after = task_of(&client, &id, &task).await;
    assert_eq!(
        after["ask"]["answered"],
        json!({"kind": "key", "value": "stg"}),
        "{after}"
    );

    super::contract::check("crewmate_task_ask.json", &waiting);

    // The run of that wait as the desktop is pushed it: the task waits on a question, then runs again once answered.
    let drained = tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let ev = run.recv().await.expect("events");
            if ev["ev"] == "crew_run" && ev["task_id"] == task.as_str() {
                lines.push((*ev).clone());
                let waited = lines.iter().any(|l| l["event"]["on"] == "question");
                if waited && ev["event"]["phase"] == "running" {
                    return;
                }
            }
        }
    })
    .await;
    assert!(
        drained.is_ok(),
        "the wait never ended in the run events: {lines:#?}"
    );
    super::run_events::fixture(
        "crew_run_question.json",
        &json!(lines),
        &[(&id, "crewmate-fixture"), (&task, "task-asking")],
    );
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
}
