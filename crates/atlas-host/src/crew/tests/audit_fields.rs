//! What an audit line names (O1, #683): the task, the person who decided (`actor`), the policy rule and the
//! result of a tool call; and the two things that shape what a crewmate does next, its memory and its profile, which
//! leave a `memory_changed` / `profile_changed` line with who changed them. Through a real hostd, answering as the
//! clients do (`agent_approve`, `crewmate_memory_set`, `crewmate_update`) and as the agent does (the hook server's
//! `set_profile`, a fake agent writing `memory.md`).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state,
};
use super::isolation::post;
use super::permissions::{Rig, rig};

fn sha(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

fn bash(command: &str) -> Value {
    json!({ "command": command })
}

fn desktop() -> Value {
    json!({"kind": "person", "id": "owner", "device": "desktop"})
}

/// The entries of `kind` of crewmate `id`, newest first, once at least `n` are there.
async fn entries(client: &crate::HostClient, id: &str, kind: &str, n: usize) -> Vec<Value> {
    for _ in 0..400 {
        let v = client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": kind, "limit": 100}),
            )
            .await
            .unwrap();
        let found = v["entries"].as_array().unwrap().clone();
        if found.len() >= n {
            return found;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no {n} {kind} entries");
}

/// The hook server's port and the crewmate's own token: what its agent posts with.
fn hook_of(rig: &Rig) -> (String, String) {
    let store = crate::crew::store::CrewStore::new(&rig.dir);
    let token = store.ensure_hook_token(&rig.id).unwrap();
    let endpoint = std::fs::read_to_string(rig.dir.join("desktop/hook-endpoint.env")).unwrap();
    let port = endpoint
        .lines()
        .find_map(|l| l.strip_prefix("ATLAS_HOOK_PORT="))
        .unwrap()
        .to_string();
    (port, token)
}

// ── decisions ────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_decision_names_the_task_and_whoever_or_whatever_decided() {
    let rig = rig("claude", "ask").await;
    // A person's answer from the desktop.
    let (call, ev) = rig.held("t-held", "Bash", bash("ls")).await;
    rig.answer(&ev, true, None, None).await;
    assert_eq!(call.await.unwrap()["behavior"], "allow");
    // The mode, once the owner switched to bypass.
    rig.set_mode("bypass").await.unwrap();
    assert_eq!(
        rig.decided("t-mode", "Bash", bash("pwd")).await["behavior"],
        "allow"
    );

    let all = rig.audit("approval_decision").await;
    let of = |task: &str| {
        all.iter()
            .find(|d| d["task_id"] == task)
            .unwrap_or_else(|| panic!("no decision of {task}: {all:?}"))
    };
    assert_eq!(of("t-held")["actor"], desktop(), "{all:?}");
    assert_eq!(
        of("t-mode")["actor"],
        json!({"kind": "system", "id": "mode"}),
        "{all:?}"
    );
    for d in &all {
        assert!(d["task_id"].is_string(), "{d}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_decision_a_rule_made_names_the_rule_as_the_actor_and_a_held_one_names_it_beside_the_person()
 {
    let rig = rig("claude", "bypass").await;
    rig.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [
                {"id": "no-deploy", "label": "no deploy", "match": {"argv_prefix": ["make", "deploy"]},
                 "effect": "deny", "reason": "deploys are manual"},
                {"id": "ask-migrate", "label": "ask first", "match": {"argv_prefix": ["make", "migrate"]},
                 "effect": "hold", "reason": "migrations need a person"},
            ]}),
        )
        .await
        .unwrap();
    assert_eq!(
        rig.decided("t1", "Bash", bash("make deploy")).await["behavior"],
        "deny"
    );
    let (call, ev) = rig.held("t2", "Bash", bash("make migrate")).await;
    rig.answer(&ev, true, None, None).await;
    call.await.unwrap();

    let all = rig.audit("approval_decision").await;
    let of = |task: &str| all.iter().find(|d| d["task_id"] == task).unwrap();
    let denied = of("t1");
    assert_eq!(denied["rule"], "no-deploy", "{denied}");
    assert_eq!(
        denied["actor"],
        json!({"kind": "policy", "id": "no-deploy"}),
        "{denied}"
    );
    let held = of("t2");
    assert_eq!(held["rule"], "ask-migrate", "{held}");
    assert_eq!(held["actor"], desktop(), "{held}");
}

// ── memory and profile ───────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn setting_the_memory_leaves_one_line_with_its_size_digest_and_the_person() {
    let rig = rig("claude", "ask").await;
    let text = "- the owner prefers tabs\n";
    rig.client
        .call("crewmate_memory_set", json!({"id": rig.id, "text": text}))
        .await
        .unwrap();
    let lines = entries(&rig.client, &rig.id, "memory_changed", 1).await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    let l = &lines[0];
    assert_eq!(l["bytes"], text.len(), "{l}");
    assert_eq!(l["sha"], sha(text), "{l}");
    assert_eq!(l["actor"], desktop(), "{l}");
    assert!(l.get("task_id").is_none(), "an owner edit has no task: {l}");
    assert!(
        !l.to_string().contains("tabs"),
        "the audit holds the digest, never the memory itself: {l}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_appends_to_the_memory_leaves_a_line_with_its_task_id_and_one_that_does_not_leaves_none()
 {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Learner").await;
    let memory = dir.join("crew").join(&id).join("memory.md");

    let run = |prompt: &'static str| {
        let client = &client;
        let id = id.clone();
        async move {
            let v = client
                .call(
                    "crewmate_task",
                    json!({"id": id, "prompt": prompt, "source": "test"}),
                )
                .await
                .unwrap();
            let task = v["task"]["id"].as_str().unwrap().to_string();
            wait_task_state(client, &id, &task, "done", atlas_core::scaling::HANG).await;
            task
        }
    };
    // A task that leaves the memory alone.
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    run("look around").await;
    // One whose agent writes what it learned (it owns the file, hostd never sees the write).
    let append = format!("echo '- deploys are on friday' >> '{}'", memory.display());
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script_after(&append),
    ));
    let task = run("learn something").await;

    let lines = entries(&client, &id, "memory_changed", 1).await;
    assert_eq!(lines.len(), 1, "only the task that wrote: {lines:?}");
    let on_disk = std::fs::read_to_string(&memory).unwrap();
    assert_eq!(lines[0]["task_id"], task.as_str(), "{lines:?}");
    assert_eq!(lines[0]["bytes"], on_disk.len(), "{lines:?}");
    assert_eq!(lines[0]["sha"], sha(&on_disk), "{lines:?}");
    assert_eq!(
        lines[0]["actor"],
        json!({"kind": "agent", "id": id}),
        "{lines:?}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_changed_by_the_agent_or_the_owner_leaves_a_line_naming_the_fields_and_who() {
    let rig = rig("claude", "ask").await;
    let (port, token) = hook_of(&rig);
    // The agent renames itself and rewrites its role, with its own token, as its MCP tool does.
    assert_eq!(
        post(
            &port,
            &token,
            &format!("/crew/{}/set_profile", rig.id),
            &json!({"name": "Renamed", "role": "reviews pull requests"})
        )
        .await,
        204
    );
    // The owner renames it from a client.
    rig.client
        .call(
            "crewmate_update",
            json!({"id": rig.id, "name": "Owner's pick"}),
        )
        .await
        .unwrap();

    let lines = entries(&rig.client, &rig.id, "profile_changed", 2).await;
    assert_eq!(lines.len(), 2, "{lines:?}");
    // Newest first.
    assert_eq!(lines[0]["fields"], json!(["name"]), "{lines:?}");
    assert_eq!(lines[0]["by"], desktop(), "{lines:?}");
    assert_eq!(lines[1]["fields"], json!(["name", "role"]), "{lines:?}");
    assert_eq!(
        lines[1]["by"],
        json!({"kind": "agent", "id": rig.id}),
        "{lines:?}"
    );
}

// ── results ──────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_call_the_agent_reports_finished_carries_the_digest_of_what_it_printed() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let script = Hooks::new()
        .post(json!({"event": "post_tool_use", "tool_name": "Bash",
                     "tool_input": {"command": "ls"}, "tool_response": "a.txt\nb.rs"}))
        .done("ok")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Digest").await;
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "list", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    let calls = entries(&client, &id, "tool_call", 1).await;
    assert_eq!(calls[0]["result_digest"], sha("a.txt\nb.rs"), "{calls:?}");
    assert!(
        !calls[0].to_string().contains("b.rs"),
        "the digest stands for the output, which is not stored: {calls:?}"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// ── origins ──────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_mode_the_owner_switches_names_the_channel_not_the_word_owner() {
    let rig = rig("claude", "bypass").await;
    // `crewmate_update` and the crew's refusal of Bypass both change a mode.
    rig.client
        .call("crewmate_update", json!({"id": rig.id, "approval": "ask"}))
        .await
        .unwrap();
    rig.client
        .call(
            "crewmate_update",
            json!({"id": rig.id, "approval": "bypass"}),
        )
        .await
        .unwrap();
    rig.client
        .call("crew_settings_set", json!({"allow_bypass": false}))
        .await
        .unwrap();
    let changes = entries(&rig.client, &rig.id, "approval_mode_changed", 3).await;
    assert_eq!(changes.len(), 3, "{changes:?}");
    for c in &changes {
        assert_eq!(c["device"], "desktop", "{c}");
        assert_eq!(c["actor"], desktop(), "{c}");
    }
}

// ── results of terminal tool calls ───────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_omp_tool_call_gets_its_result_digest_from_the_output_omp_reports_later() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    // omp reports the call, then (apart) what it printed when it ended.
    let script = Hooks::new()
        .post(json!({"event": "tool_call", "tool_name": "bash", "tool_input": {"command": "ls"}}))
        .post(json!({"event": "tool_execution_end", "tool_name": "bash",
                     "tool_output": "a.txt\nb.rs", "is_error": false}))
        .done("ok")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Omp").await;
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "list", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    let results = entries(&client, &id, "tool_result", 1).await;
    assert_eq!(
        results[0]["result_digest"],
        sha("a.txt\nb.rs"),
        "{results:?}"
    );
    assert_eq!(results[0]["task_id"], task.as_str());
    assert_eq!(results[0]["tool_name"], "bash");
    assert!(
        !results[0].to_string().contains("b.rs"),
        "the output is never stored"
    );

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
