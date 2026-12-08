//! Webhook deliveries through a real hostd (#676): a replayed delivery id enqueues one task, also
//! across a hostd restart, and a body longer than the 200-character summary is written whole to a
//! file the task can read — never outside the untrusted wrapper. Unix only: the shared fixture's
//! fake agent is a `/bin/sh` script.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, fake_agent, lock_agent_bin, use_agent_bin};
use crate::HostClient;

const TOKEN: &str = "tok-676";

/// POST `body` with extra raw headers (each already ending in `\r\n`); the whole reply.
async fn post(dir: &Path, id: &str, body: &str, headers: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let env = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", get("ATLAS_HOOK_PORT")))
        .await
        .unwrap();
    let req = format!(
        "POST /crew/{id}/hook/{TOKEN} HTTP/1.1\r\nContent-Length: {}\r\nX-Atlas-Hook-Token: {}\r\n{headers}\r\n{body}",
        body.len(),
        get("ATLAS_HOOK_TOKEN")
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut r = String::new();
    let _ = s.read_to_string(&mut r).await;
    r
}

async fn set_webhook(client: &HostClient, id: &str) {
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "wh1", "kind": {"type": "webhook", "token": TOKEN},
                 "enabled": true, "prompt": "hook: {{event}}"}
            ]}),
        )
        .await
        .expect("crewmate_triggers_set failed");
}

async fn tasks(client: &HostClient, id: &str) -> Vec<Value> {
    let v = client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap();
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["trigger_id"] == "wh1")
        .cloned()
        .collect()
}

async fn wait_tasks(client: &HostClient, id: &str, n: usize) -> Vec<Value> {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        let ts = tasks(client, id).await;
        if ts.len() >= n {
            return ts;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "expected {n} webhook tasks, saw {}",
            ts.len()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn audited(client: &HostClient, id: &str, kind: &str) -> Vec<Value> {
    let v = client
        .call("crewmate_audit", json!({"id": id, "limit": 500}))
        .await
        .unwrap();
    v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == kind)
        .cloned()
        .collect()
}

// Regression #676: the request had no delivery id, so a retried POST fired twice. The claim is
// durable (the same code GitHub deliveries use), so a restart remembers it too.
#[tokio::test(flavor = "multi_thread")]
async fn a_replayed_delivery_id_enqueues_one_task_even_across_a_restart() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "DeliveryMate").await;
    set_webhook(&client, &id).await;

    let r = post(&dir, &id, "first", "X-Atlas-Delivery: d-1\r\n").await;
    assert!(r.contains("204"), "{r}");
    wait_tasks(&client, &id, 1).await;

    let r = post(&dir, &id, "first", "X-Atlas-Delivery: d-1\r\n").await;
    assert!(
        r.contains("200") && r.contains("{\"duplicate\":true}"),
        "a replay must answer 200 duplicate: {r}"
    );
    assert_eq!(
        tasks(&client, &id).await.len(),
        1,
        "one task per delivery id"
    );
    assert!(
        !audited(&client, &id, "trigger_skipped").await.is_empty(),
        "the replay is audited"
    );

    // The Idempotency-Key alias claims the same way.
    let r = post(&dir, &id, "second", "Idempotency-Key: d-2\r\n").await;
    assert!(r.contains("204"), "{r}");
    wait_tasks(&client, &id, 2).await;
    let r = post(&dir, &id, "second", "Idempotency-Key: d-2\r\n").await;
    assert!(r.contains("{\"duplicate\":true}"), "{r}");
    assert_eq!(tasks(&client, &id).await.len(), 2);

    // A hostd restart remembers the ids: the claim is on disk.
    // Wait for the socket to go (as `restart.rs` does): a new daemon started while the old one is still
    // shutting down cannot take its place, and `daemon` would never connect.
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(Duration::from_millis(600)).await;
    let client2 = daemon(&dir).await;
    let r = post(&dir, &id, "first", "X-Atlas-Delivery: d-1\r\n").await;
    assert!(r.contains("{\"duplicate\":true}"), "after a restart: {r}");
    assert_eq!(tasks(&client2, &id).await.len(), 2);

    crate::crew::runner::set_test_agent_bin(None);
    client2.call("shutdown", json!({})).await.ok();
}

// Regression #676: the body was cut to 200 characters before the prompt saw it, so the rest was
// lost. The summary stays in the prompt (inside the untrusted wrapper); the whole body is copied into
// the work dir (an isolated agent cannot enter the crew home), and the prompt names that file.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_body_is_staged_whole_in_the_work_dir_and_named_in_the_prompt() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&dir).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "BodyMate", "role": "r", "agent": "claude", "approval": "auto",
                   "workdir": work.to_string_lossy()}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    set_webhook(&client, &id).await;

    let tail = "TAIL-676-unique";
    let body = format!("{}{tail}", "x".repeat(250));
    let r = post(&dir, &id, &body, "").await;
    assert!(r.contains("204"), "{r}");
    let ts = wait_tasks(&client, &id, 1).await;
    let prompt = ts[0]["prompt"].as_str().unwrap();
    let task_id = ts[0]["id"].as_str().unwrap();

    assert!(
        prompt.contains(crate::crew::triggers::UNTRUSTED_PREAMBLE_MARK),
        "the summary stays untrusted-wrapped: {prompt}"
    );
    assert!(
        prompt.contains(&"x".repeat(200)),
        "the summary is there: {prompt}"
    );
    assert!(
        !prompt.contains(tail),
        "the cut-off rest must not sit in the prompt"
    );

    // The prompt names a path relative to the work dir, never one in the crew home.
    let note = "written to ";
    let start = prompt
        .find(note)
        .expect("the prompt must name the body file")
        + note.len();
    let end = start + prompt[start..].find(' ').expect("the path ends at a space");
    let named = &prompt[start..end];
    assert_eq!(
        named,
        format!(".atlas/attachments/{task_id}/webhook-body.txt")
    );
    assert!(
        !named.contains(dir.to_string_lossy().as_ref()),
        "the agent cannot enter the crew home: {named}"
    );

    // The copy is made when the task starts, before the agent is: the agent finds the whole body where it works. The
    // test watches from outside while hostd writes it (created, then filled), so it waits for the copy to be complete
    // rather than for the name to appear; a copy that never holds the whole body fails at the deadline with what it held.
    let staged = work.join(named);
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        let held = std::fs::read_to_string(&staged).unwrap_or_default();
        if held == body {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{staged:?} never held the whole body; last read {} bytes",
            held.len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Kept out of git, like the task's images. hostd writes the ignore file right after the body, so wait for it
    // the same way (on a loaded macOS runner the gap between the two is wide enough to be seen).
    let ignore = work.join(".atlas/attachments/.gitignore");
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    while !ignore.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "{ignore:?} was not written"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // hostd keeps its own copy under the task id, so a restart stages it again.
    let kept = dir.join(format!("crew/{id}/webhook-bodies/{task_id}"));
    assert_eq!(std::fs::read_to_string(kept).unwrap(), body);

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The id is written to a file and an audit line, so it is bounded and plain like GitHub's.
#[tokio::test(flavor = "multi_thread")]
async fn an_invalid_delivery_id_is_refused() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let fake_bin = fake_agent(tmp.path(), "claude", "exit 0");
    use_agent_bin(&fake_bin);
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "BadIdMate").await;
    set_webhook(&client, &id).await;

    let r = post(&dir, &id, "hello", "X-Atlas-Delivery: bad id!\r\n").await;
    assert!(r.contains("400"), "an invalid delivery id is 400: {r}");
    assert_eq!(tasks(&client, &id).await.len(), 0);

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
