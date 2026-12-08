//! Command ids (#682): a mutating crew command that carries a `command_id` acts once, however many times a
//! client sends it (a phone that lost the reply, a Telegram update delivered twice). Every test drives a real
//! hostd over its socket; the receipts they check are what the real handlers wrote.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::answers::{Engine, choosing_omp};
use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state,
};
use super::permissions::rig;
use crate::HostClient;

const PROMPT: &str = "PROMPT-TEXT-9c1d7e";
const ANSWER: &str = "ANSWER-TEXT-4b8f02";

async fn stop(client: HostClient) {
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(Duration::from_millis(600)).await;
}

async fn tasks(client: &HostClient, id: &str) -> Vec<Value> {
    let v = client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap();
    v["tasks"].as_array().unwrap().clone()
}

async fn send_with(client: &HostClient, id: &str, command_id: &str) -> Value {
    client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": PROMPT, "source": "test", "command_id": command_id}),
        )
        .await
        .unwrap()
}

fn receipts(dir: &Path, id: &str) -> String {
    std::fs::read_to_string(dir.join("crew").join(id).join("receipts.jsonl")).unwrap_or_default()
}

// Acceptance 1: two `crewmate_task` with one `command_id` return one task id and enqueue one task, also across a
// hostd restart.
#[tokio::test(flavor = "multi_thread")]
async fn two_tasks_with_one_command_id_make_one_task_also_after_a_restart() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Once").await;

    let first = send_with(&client, &id, "phone-1").await;
    let second = send_with(&client, &id, "phone-1").await;
    let task = first["task"]["id"].as_str().unwrap().to_string();
    assert_eq!(second["task"]["id"], task, "the repeat made another task");
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(tasks(&client, &id).await.len(), 1);

    stop(client).await;
    let client = daemon(&dir).await;
    let third = send_with(&client, &id, "phone-1").await;
    assert_eq!(third["task"]["id"], task, "the restart forgot the id");
    assert_eq!(
        tasks(&client, &id).await.len(),
        1,
        "the repeat after the restart enqueued a task"
    );
    // A new id is a new action.
    let other = send_with(&client, &id, "phone-2").await;
    assert_ne!(other["task"]["id"], task);
    assert_eq!(tasks(&client, &id).await.len(), 2);
    client.call("shutdown", json!({})).await.ok();
}

// Two copies sent together (a retry that overtakes its lost original) must not both act.
#[tokio::test(flavor = "multi_thread")]
async fn two_copies_sent_at_once_make_one_task() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Race").await;

    let (a, b) = tokio::join!(
        send_with(&client, &id, "race-1"),
        send_with(&client, &id, "race-1")
    );
    assert_eq!(a["task"]["id"], b["task"]["id"]);
    assert_eq!(tasks(&client, &id).await.len(), 1);
    client.call("shutdown", json!({})).await.ok();
}

// A command that fails leaves no receipt: the retry of the same action is a new attempt.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_task_does_not_use_up_its_command_id() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Retry").await;
    let empty = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "  ", "source": "test", "command_id": "k"}),
        )
        .await;
    assert!(empty.is_err(), "an empty prompt was taken");
    let ok = send_with(&client, &id, "k").await;
    assert!(ok["task"]["id"].is_string(), "{ok}");
    assert_eq!(tasks(&client, &id).await.len(), 1);
    client.call("shutdown", json!({})).await.ok();
}

// The id is a client's token: a bad one is refused, whatever the command.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_id_that_is_not_one_short_line_is_refused() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Strict").await;
    for bad in ["", "a\nb", &"x".repeat(129)] {
        let r = client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "p", "source": "test", "command_id": bad}),
            )
            .await;
        assert!(r.is_err(), "took command_id {bad:?}");
    }
    assert!(tasks(&client, &id).await.is_empty());
    client.call("shutdown", json!({})).await.ok();
}

async fn parked_choose(client: &HostClient) -> (String, String) {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let sent = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": PROMPT, "source": "test"}),
        )
        .await
        .unwrap();
    let task = sent["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(
        client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    (id, task)
}

// Acceptance 2 and 3: a repeated `crewmate_action_answer` does not resume the task twice (the agent's second turn
// ran once), the repeat is answered, not refused, and the receipts hold no prompt or answer text.
#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_action_answer_resumes_once_and_receipts_hold_no_text() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = choosing_omp(tmp.path());
    let _engine = Engine::omp(&bin).await;
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (id, task) = parked_choose(&client).await;

    let answer = || {
        client.call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": ANSWER, "command_id": "tap-1"}),
        )
    };
    answer().await.unwrap();
    wait_task_state(&client, &id, &task, "running", Duration::from_secs(10)).await;
    // The lost reply is retried while the agent works on the answer, and again after a restart of the phone's
    // connection: neither is an error, neither reaches the agent.
    answer().await.expect("the repeat was refused");
    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    answer()
        .await
        .expect("the repeat after the end was refused");

    let turns = std::fs::read_dir(tmp.path().join("run"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("prompt.")
        })
        .count();
    assert_eq!(turns, 2, "the agent was resumed more than once");

    let raw = receipts(&dir, &id);
    assert!(raw.contains("tap-1"), "no receipt: {raw:?}");
    assert!(raw.contains("crewmate_action_answer"), "{raw}");
    assert!(raw.contains(&task), "the result id is the task: {raw}");
    for secret in [PROMPT, ANSWER] {
        assert!(!raw.contains(secret), "receipts hold {secret}: {raw}");
    }
    client.call("shutdown", json!({})).await.ok();
}

// Without an id the second answer is still refused (#524): the id is what makes the repeat harmless.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_answer_with_another_command_id_is_still_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = choosing_omp(tmp.path());
    let _engine = Engine::omp(&bin).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let (id, task) = parked_choose(&client).await;
    let call = |value: &str, cid: &str| {
        client.call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": value, "command_id": cid}),
        )
    };
    call("A", "tap-1").await.unwrap();
    wait_task_state(&client, &id, &task, "running", Duration::from_secs(10)).await;
    assert!(call("B", "tap-2").await.is_err(), "another tap was taken");
    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["answer"], "A", "{done}");
    client.call("shutdown", json!({})).await.ok();
}

// A repeated cancel is answered like the first, not "task not found".
#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_cancel_is_answered_not_refused() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "sleep 600\nexit 0"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Cancel").await;
    let sent = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "p", "source": "test"}),
        )
        .await
        .unwrap();
    let task = sent["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &id, &task, "running", atlas_core::scaling::HANG).await;

    let cancel = || {
        client.call(
            "crewmate_cancel",
            json!({"id": id, "task": task, "command_id": "stop-1"}),
        )
    };
    cancel().await.unwrap();
    wait_task_state(&client, &id, &task, "cancelled", atlas_core::scaling::HANG).await;
    // Once the runner has let go of the task, a cancel without an id is the error it always was...
    let start = std::time::Instant::now();
    loop {
        let plain = client
            .call("crewmate_cancel", json!({"id": id, "task": task}))
            .await;
        if plain.is_err() {
            break;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the task never left the runner"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // ...and the repeat of the first one, with its id, is answered like it.
    cancel().await.expect("the repeat was refused");
    client.call("shutdown", json!({})).await.ok();
}

// A repeated `agent_approve` of a crewmate's prompt answers the second tap instead of "no such pending request".
#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_approval_is_answered_not_refused() {
    let rig = rig("claude", "ask").await;
    let (held, ev) = rig.held("t1", "Bash", json!({"command": "echo hi"})).await;
    let args = |cid: Option<&str>| {
        let mut a = json!({"pane": ev["pane_key"], "req": ev["req"], "allow": true});
        if let Some(c) = cid {
            a["command_id"] = json!(c);
        }
        a
    };
    rig.client
        .call("agent_approve", args(Some("ok-1")))
        .await
        .unwrap();
    let decision = held.await.unwrap();
    assert_eq!(decision["behavior"], "allow", "{decision}");
    rig.client
        .call("agent_approve", args(Some("ok-1")))
        .await
        .expect("the repeat was refused");
    assert!(
        rig.client.call("agent_approve", args(None)).await.is_err(),
        "without an id the second answer is the stale-request error"
    );
    let raw = receipts(&rig.dir, &rig.id);
    assert!(
        raw.contains("ok-1") && raw.contains("agent_approve"),
        "{raw}"
    );
    assert!(!raw.contains("echo hi"), "{raw}");
}
