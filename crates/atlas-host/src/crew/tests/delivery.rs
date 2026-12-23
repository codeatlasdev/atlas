//! Whether a result reached a person (#1221): a real hostd against a fake Telegram Bot API that answers as Telegram
//! does when it is busy (429 with `retry_after`), when the person blocked the bot (403) and when it cannot be reached.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::attachments::wait_for;
use super::channels::{OWNER_CHAT, telegram_daemon};
use super::fixture::{
    Hooks, daemon, fake_agent, hub_of, lock_agent_bin, stop_daemon, use_agent_bin, wait_task_state,
};
use crate::HostClient;
use crate::crew::notify;
use crate::crew::store::{Task, TaskState};

/// 2026-03-02T12:00:00Z.
const NOON: u64 = 1_772_452_800;

/// A Bot API that answers each `sendMessage` with the next of `script` (status, body), then 200. It counts them.
async fn bot(script: Vec<(u16, Value)>) -> (String, Arc<Mutex<u32>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let sends = Arc::new(Mutex::new(0u32));
    let script = Arc::new(Mutex::new(std::collections::VecDeque::from(script)));
    let count = sends.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let (count, script) = (count.clone(), script.clone());
            tokio::spawn(async move {
                let mut buf = [0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let (status, body) = if head.contains("/getUpdates") {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    (200, json!({"ok": true, "result": []}))
                } else if head.contains("/sendMessage") {
                    *count.lock() += 1;
                    script
                        .lock()
                        .pop_front()
                        .unwrap_or((200, json!({"ok": true, "result": {"message_id": 1}})))
                } else {
                    (200, json!({"ok": true, "result": {}}))
                };
                let body = body.to_string();
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 {status} x\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (base, sends)
}

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
    client: HostClient,
    hub: Arc<crate::server::Hub>,
    dir: std::path::PathBuf,
    id: String,
    clock: Arc<AtomicU64>,
}

impl Rig {
    async fn new(api: &str, reply: &str) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        use_agent_bin(&fake_agent(
            tmp.path(),
            "claude",
            &Hooks::new().done(reply).script(),
        ));
        let clock = Arc::new(AtomicU64::new(NOON));
        notify::TEST_CLOCK.set(Some(clock.clone()));
        std::fs::write(
            dir.join("telegram.json"),
            json!({"token": "123:abc", "chats": [OWNER_CHAT]}).to_string(),
        )
        .unwrap();
        crate::crew::telegram::speak_in(&dir, "en");
        let client = telegram_daemon(&dir, api).await;
        let id = client
            .call(
                "crewmate_create",
                json!({"name": "Pat", "role": "r", "agent": "claude", "approval": "ask", "workdir": work}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _tmp: tmp,
            client,
            hub,
            dir,
            id,
            clock,
        }
    }

    async fn task(&self) -> String {
        self.send("done").await
    }

    /// A task, once it is in `state`.
    async fn send(&self, state: &str) -> String {
        let task = self
            .client
            .call(
                "crewmate_task",
                json!({"id": self.id, "prompt": "go", "source": "test"}),
            )
            .await
            .unwrap()["task"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        wait_task_state(
            &self.client,
            &self.id,
            &task,
            state,
            atlas_core::scaling::HANG,
        )
        .await;
        task
    }

    /// The Telegram line of the task record a client reads, once it says `state`.
    async fn telegram(&self, task: &str, state: &str) -> Value {
        let (hub, id) = (self.hub.clone(), self.id.clone());
        wait_for(&format!("a telegram delivery {state}"), move || {
            let t = hub.crew.store.task(&id, task)?.to_client();
            t["deliveries"]
                .as_array()?
                .iter()
                .find(|d| d["channel"] == "telegram" && d["state"] == state)
                .cloned()
        })
        .await
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        notify::TEST_CLOCK.set(None);
        crate::crew::runner::set_test_agent_bin(None);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_person_who_blocked_the_bot_is_recorded_as_failed_and_never_retried() {
    let (api, sends) = bot(vec![(
        403,
        json!({"ok": false, "error_code": 403, "description": "Forbidden: bot was blocked by the user"}),
    )])
    .await;
    let r = Rig::new(&api, "token=sk-ant-api03-aaaaaaaaaaaaaaaaaaaaaaaa").await;
    let task = r.task().await;
    let d = r.telegram(&task, "failed").await;
    assert_eq!(d["reason"], "blocked", "{d}");
    assert_eq!(d["status"], 403, "{d}");
    assert!(d["at"].as_u64().is_some());
    assert_eq!(*sends.lock(), 1);
    let record = r.hub.crew.store.task(&r.id, &task).unwrap().to_client()["deliveries"].to_string();
    assert!(!record.contains("sk-ant"), "{record}");
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_429_is_sent_again_after_the_time_telegram_names() {
    let (api, sends) = bot(vec![(
        429,
        json!({"ok": false, "error_code": 429, "parameters": {"retry_after": 1}}),
    )])
    .await;
    let r = Rig::new(&api, "ok").await;
    let task = r.task().await;
    r.telegram(&task, "sent").await;
    assert_eq!(*sends.lock(), 2);
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unreachable_telegram_is_recorded_as_a_network_failure() {
    // Bound and dropped: nothing listens there.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let r = Rig::new(&format!("http://127.0.0.1:{port}"), "ok").await;
    let task = r.task().await;
    let d = r.telegram(&task, "failed").await;
    assert_eq!(d["reason"], "network", "{d}");
    // No phone is registered: the push says so instead of saying nothing.
    let t = r.hub.crew.store.task(&r.id, &task).unwrap().to_client();
    let push = t["deliveries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["channel"] == "push")
        .unwrap_or_else(|| panic!("{t}"))
        .clone();
    assert_eq!(
        (push["state"].as_str(), push["reason"].as_str()),
        (Some("skipped"), Some("no_phone"))
    );
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_result_held_by_quiet_hours_says_until_when_and_then_that_it_was_sent() {
    let (api, _) = bot(vec![]).await;
    let r = Rig::new(&api, "ok").await;
    r.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [], "notify": {"quiet_hours": {"from": "11:00", "to": "13:00"}}}),
        )
        .await
        .unwrap();
    let task = r.task().await;
    let d = r.telegram(&task, "held").await;
    assert_eq!(d["reason"], "quiet_hours", "{d}");
    assert_eq!(d["until"], NOON + 3600, "{d}");
    r.clock.store(NOON + 3601, Ordering::SeqCst);
    notify::sweep(&r.hub);
    r.telegram(&task, "sent").await;
    r.client.call("shutdown", json!({})).await.ok();
}

// A card nobody could be told about says so in the "Needs you" list, where the owner is looking.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_whose_message_failed_is_listed_as_unreached() {
    let (api, _) = bot(vec![(
        403,
        json!({"ok": false, "error_code": 403, "description": "Forbidden: bot was blocked by the user"}),
    )])
    .await;
    let r = Rig::new(
        &api,
        "Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"a\",\"b\"]}",
    )
    .await;
    let task = r.send("waiting_action").await;
    r.telegram(&task, "failed").await;
    let listed = r.client.call("crew_attention", json!({})).await.unwrap();
    let mut entry = listed["entries"][0].clone();
    assert_eq!(entry["unreached"][0]["reason"], "blocked", "{listed}");
    entry["crewmate_id"] = json!("crewmate-1");
    entry["task_id"] = json!("task-1");
    entry["id"] = json!("card:task-1");
    entry["since"] = json!(1_700_000_000);
    entry["age_s"] = json!(0);
    entry["unreached"][0]["at"] = json!(1_700_000_000);
    super::contract::check(
        "crew_attention_unreached.json",
        &json!({"entries": [entry]}),
    );
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_error_is_sent_again_twice_and_the_record_shows_the_last_result() {
    let fail = (502, json!({"ok": false, "error_code": 502}));
    let (api, sends) = bot(vec![fail.clone(), fail.clone()]).await;
    let r = Rig::new(&api, "ok").await;
    let task = r.task().await;
    r.telegram(&task, "sent").await;
    assert_eq!(*sends.lock(), 3);
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_keeps_failing_is_tried_three_times_and_no_more() {
    let fail = (500, json!({"ok": false, "error_code": 500}));
    let (api, sends) = bot(vec![fail.clone(), fail.clone(), fail]).await;
    let r = Rig::new(&api, "ok").await;
    let task = r.task().await;
    let d = r.telegram(&task, "failed").await;
    assert_eq!(
        (d["reason"].as_str(), d["status"].as_u64()),
        (Some("server"), Some(500)),
        "{d}"
    );
    assert_eq!(*sends.lock(), 3);
    r.client.call("shutdown", json!({})).await.ok();
}

// Reports of one automation inside a window are one message: each task it covered says it waits, then that it was sent.
#[tokio::test(flavor = "multi_thread")]
async fn a_folded_burst_is_recorded_on_every_task_it_covered() {
    let (api, _) = bot(vec![]).await;
    let r = Rig::new(&api, "ok").await;
    let ids = ["b1", "b2", "b3"];
    for id in ids {
        let mut t = Task::new("trigger", "go");
        t.id = id.into();
        t.state = TaskState::Done;
        t.trigger_id = Some("iv".into());
        r.hub.crew.store.append_task(&r.id, &t).unwrap();
        notify::notify(&r.hub, notify::Report::outcome(&r.id, "Pat", &t).unwrap());
    }
    for id in &ids[1..] {
        let d = r.telegram(id, "held").await;
        assert_eq!(d["reason"], "folded", "{d}");
    }
    r.clock.store(NOON + 61, Ordering::SeqCst);
    notify::sweep(&r.hub);
    for id in &ids[1..] {
        let d = r.telegram(id, "sent").await;
        assert_eq!(d["count"], 3, "{d}");
    }
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_record_is_still_there_after_hostd_restarts() {
    let (api, _) = bot(vec![]).await;
    let r = Rig::new(&api, "ok").await;
    let task = r.task().await;
    let before = r.telegram(&task, "sent").await;
    stop_daemon(&r.client, &r.dir).await;
    let again = daemon(&r.dir).await;
    let list = again
        .call("crewmate_tasks", json!({"id": r.id}))
        .await
        .unwrap();
    let kept = list["tasks"][0]["deliveries"]
        .as_array()
        .unwrap_or_else(|| panic!("{list}"))
        .iter()
        .find(|d| d["channel"] == "telegram")
        .cloned();
    assert_eq!(kept, Some(before));
    again.call("shutdown", json!({})).await.ok();
}
