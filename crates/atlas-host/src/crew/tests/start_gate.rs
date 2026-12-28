//! One gate in front of every automatic start (#690, W1): a trigger's cooldown, hourly cap and missed-run
//! policy, a key claimed once per trigger, a queue cap per crewmate, a quiet end that notifies nobody, and the
//! legacy routines migrated to schedule triggers. Each test drives a real hostd with a fake agent; time is the
//! `now` the tick is handed, never a sleep.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::attachments::{daemon_with_telegram, fake_telegram, wait_for};
use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, stop_daemon, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::crew::store::{CrewStore, Routine, TaskState};
use crate::crew::triggers::tick_schedule;
use crate::server::Hub;

const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
/// 2036-02-27T09:00:00Z, a daily 09:00 job's last run in the downtime tests. Ahead of the real clock: hostd's own ticker
/// runs beside every test, and a date in the past is one it finds due.
const NINE_AM: u64 = 1_772_355_600 + 3650 * DAY;

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
    dir: std::path::PathBuf,
    client: HostClient,
    hub: Arc<Hub>,
    /// While this file exists the fake agent hangs, so a task stays running and the next ones queue.
    hang: std::path::PathBuf,
}

impl Rig {
    async fn new() -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let hang = tmp.path().join("hang");
        let script = format!(
            "if [ -e \"{}\" ]; then sleep 600; exit 0; fi\n{}",
            hang.display(),
            Hooks::new().done("ok").script()
        );
        use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
        let client = daemon(&dir).await;
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _tmp: tmp,
            dir,
            client,
            hub,
            hang,
        }
    }

    async fn crewmate(&self, name: &str) -> String {
        create_crewmate(&self.client, name).await
    }

    async fn set_triggers(&self, id: &str, triggers: Value) {
        self.client
            .call(
                "crewmate_triggers_set",
                json!({"id": id, "triggers": triggers}),
            )
            .await
            .expect("crewmate_triggers_set");
    }

    /// The tasks a trigger started (its id on the task, or the prompt the tests give it), oldest first.
    async fn fired(&self, id: &str, trigger: &str) -> Vec<Value> {
        self.fired_in(&self.client, id, trigger).await
    }

    async fn fired_in(&self, client: &HostClient, id: &str, trigger: &str) -> Vec<Value> {
        let mut v: Vec<Value> = client
            .call("crewmate_tasks", json!({"id": id, "limit": 200}))
            .await
            .unwrap()["tasks"]
            .as_array()
            .unwrap()
            .iter()
            // A card the gate left (a dropped start) is on a task of its own, not a run.
            .filter(|t| t["action"].is_null())
            .filter(|t| t["trigger_id"] == trigger || t["prompt"] == format!("run {trigger}"))
            .cloned()
            .collect();
        v.reverse();
        v
    }

    async fn audit(&self, id: &str, kind: &str) -> Vec<Value> {
        self.client
            .call("crewmate_audit", json!({"id": id, "limit": 500}))
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == kind)
            .cloned()
            .collect()
    }

    /// The `reason` of every `trigger_skipped` line of `trigger`.
    async fn skips(&self, id: &str, trigger: &str) -> Vec<String> {
        self.audit(id, "trigger_skipped")
            .await
            .iter()
            .filter(|e| e["trigger_id"] == trigger)
            .map(|e| e["reason"].as_str().unwrap_or("?").to_string())
            .collect()
    }

    /// Set a trigger's `last_fired` as a hostd that had been down since then would find it.
    fn last_fired(&self, id: &str, trigger: &str, at: u64) {
        let store = &self.hub.crew.store;
        let _update = store.lock_crewmate_update();
        let mut c = store.load_crewmate(id).unwrap();
        c.triggers
            .iter_mut()
            .find(|t| t.id == trigger)
            .unwrap()
            .last_fired = Some(at);
        store.save_crewmate(&c).unwrap();
    }

    /// Hold the fake agent, then start a task and wait until it runs: from here the crewmate's own queue fills.
    /// The id of that task.
    async fn busy(&self, id: &str) -> String {
        std::fs::write(&self.hang, "").unwrap();
        let task = self
            .client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "busy", "source": "test"}),
            )
            .await
            .unwrap()["task"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        wait_task_state(
            &self.client,
            id,
            &task,
            "running",
            atlas_core::scaling::HANG,
        )
        .await;
        task
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::runner::set_test_agent_bin(None);
    }
}

fn interval(id: &str, every_secs: u64, gate: Value) -> Value {
    let mut t = json!({"id": id, "kind": {"type": "interval", "every_secs": every_secs},
                       "enabled": true, "prompt": format!("run {id}")});
    t.as_object_mut()
        .unwrap()
        .extend(gate.as_object().unwrap().clone());
    t
}

fn daily(id: &str, gate: Value) -> Value {
    let mut t = json!({"id": id, "kind": {"type": "schedule", "cron": "0 9 * * *"},
                       "enabled": true, "prompt": format!("run {id}")});
    t.as_object_mut()
        .unwrap()
        .extend(gate.as_object().unwrap().clone());
    t
}

fn now() -> u64 {
    crate::crew::now_s()
}

// ── rate, cooldown ───────────────────────────────────────────────────────────

// `max_per_hour: 2` lets two fires through in an hour and audits the third as `rate`; the skip uses up the
// occurrence (one line, not one per tick), and an hour on the window has room again.
#[tokio::test(flavor = "multi_thread")]
async fn max_per_hour_fires_twice_then_audits_rate() {
    let r = Rig::new().await;
    let id = r.crewmate("Rate").await;
    // Rounds are not left waiting here: the fake agent ends each at once, but a tick that comes first would find the
    // last one still queued, and this test is about the hourly cap.
    r.set_triggers(
        &id,
        json!([interval(
            "iv",
            60,
            json!({"max_per_hour": 2, "max_queued": 100})
        )]),
    )
    .await;
    let t0 = now();

    for k in 1..=3 {
        tick_schedule(&r.hub, t0 + 60 * k);
    }
    assert_eq!(
        r.fired(&id, "iv").await.len(),
        2,
        "two fires, the third is held back"
    );
    assert_eq!(r.skips(&id, "iv").await, ["rate"]);

    // The skipped occurrence counts as handled: the next tick, before the interval is up again, adds nothing.
    tick_schedule(&r.hub, t0 + 200);
    assert_eq!(r.skips(&id, "iv").await, ["rate"]);

    // An hour after the first two, the window is empty.
    tick_schedule(&r.hub, t0 + 60 + HOUR + 200);
    assert_eq!(r.fired(&id, "iv").await.len(), 3);
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cooldown_holds_the_next_fire_back_until_it_is_over() {
    let r = Rig::new().await;
    let id = r.crewmate("Cool").await;
    r.set_triggers(
        &id,
        json!([interval(
            "iv",
            60,
            json!({"cooldown_s": 600, "max_queued": 100})
        )]),
    )
    .await;
    let t0 = now();

    tick_schedule(&r.hub, t0 + 60);
    tick_schedule(&r.hub, t0 + 180);
    assert_eq!(r.fired(&id, "iv").await.len(), 1);
    assert_eq!(r.skips(&id, "iv").await, ["cooldown"]);

    tick_schedule(&r.hub, t0 + 60 + 700);
    assert_eq!(
        r.fired(&id, "iv").await.len(),
        2,
        "600 s after the fire it runs again"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// ── the same key ─────────────────────────────────────────────────────────────

const TOKEN_A: &str = "tok-a-690";
const TOKEN_B: &str = "tok-b-690";

/// POST `body` to the webhook `token` of `id` with the extra raw headers; the whole reply.
async fn post(dir: &Path, id: &str, token: &str, body: &str, headers: &str) -> String {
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
        "POST /crew/{id}/hook/{token} HTTP/1.1\r\nContent-Length: {}\r\nX-Atlas-Hook-Token: {}\r\n{headers}\r\n{body}",
        body.len(),
        get("ATLAS_HOOK_TOKEN")
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply).await;
    reply
}

fn webhook(id: &str, token: &str, gate: Value) -> Value {
    let mut t = json!({"id": id, "kind": {"type": "webhook", "token": token},
                       "enabled": true, "prompt": "hook: {{event}}"});
    t.as_object_mut()
        .unwrap()
        .extend(gate.as_object().unwrap().clone());
    t
}

// The key is claimed per trigger: the same one twice is one task and a `duplicate` skip, and another automation
// of the same crewmate that is sent the same id is its own event.
#[tokio::test(flavor = "multi_thread")]
async fn the_same_webhook_key_twice_enqueues_one_task_per_trigger() {
    let r = Rig::new().await;
    let id = r.crewmate("Keys").await;
    r.set_triggers(
        &id,
        json!([
            webhook("wa", TOKEN_A, json!({})),
            webhook("wb", TOKEN_B, json!({}))
        ]),
    )
    .await;
    let key = "X-Atlas-Delivery: d-690\r\n";

    assert!(post(&r.dir, &id, TOKEN_A, "one", key).await.contains("204"));
    let again = post(&r.dir, &id, TOKEN_A, "one", key).await;
    assert!(
        again.contains("200") && again.contains(r#"{"duplicate":true}"#),
        "{again}"
    );
    assert_eq!(r.fired(&id, "wa").await.len(), 1);
    assert_eq!(r.skips(&id, "wa").await, ["duplicate"]);

    assert!(post(&r.dir, &id, TOKEN_B, "one", key).await.contains("204"));
    assert_eq!(r.fired(&id, "wb").await.len(), 1);
    r.client.call("shutdown", json!({})).await.ok();
}

// An event that is a skip is answered, not retried: a sender that gets a 2xx stops, one that gets an error
// retries into the same limit.
#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_over_its_hourly_cap_is_answered_and_audited() {
    let r = Rig::new().await;
    let id = r.crewmate("Hooks").await;
    r.set_triggers(
        &id,
        json!([webhook("wa", TOKEN_A, json!({"max_per_hour": 1}))]),
    )
    .await;

    assert!(
        post(&r.dir, &id, TOKEN_A, "one", "X-Atlas-Delivery: a\r\n")
            .await
            .contains("204")
    );
    let over = post(&r.dir, &id, TOKEN_A, "two", "X-Atlas-Delivery: b\r\n").await;
    assert!(
        over.contains("200") && over.contains(r#""skipped":"rate""#),
        "{over}"
    );
    assert_eq!(r.fired(&id, "wa").await.len(), 1);
    assert_eq!(r.skips(&id, "wa").await, ["rate"]);
    r.client.call("shutdown", json!({})).await.ok();
}

// A crewmate chain and a service trigger go through the same limits as a schedule: no source has a path of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_chain_trigger_and_a_service_trigger_obey_their_limits_too() {
    use crate::crew::triggers::service::{State, check};
    let r = Rig::new().await;
    let source = r.crewmate("Source").await;
    let id = r.crewmate("Listener").await;
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(project.path().join(".logs")).unwrap();
    std::fs::write(
        project.path().join(".logs").join("web.log"),
        "crash: boom\n",
    )
    .unwrap();
    r.set_triggers(
        &id,
        json!([
            {"id": "chain", "kind": {"type": "crewmate", "from_crewmate": source, "on": "done"},
             "enabled": true, "prompt": "{{event}}", "cooldown_s": 3600},
            {"id": "svc", "kind": {"type": "service", "project_dir": project.path(), "service": "web", "on": "failed"},
             "enabled": true, "prompt": "{{event}}", "max_per_hour": 1},
        ]),
    )
    .await;

    for n in 0..2 {
        crate::crew::triggers::on_task_finished(
            &r.hub,
            &source,
            &format!("t-{n}"),
            TaskState::Done,
        );
    }
    assert_eq!(r.fired(&id, "chain").await.len(), 1);
    assert_eq!(r.skips(&id, "chain").await, ["cooldown"]);

    let crewmate = r.hub.crew.store.load_crewmate(&id).unwrap();
    let svc = crewmate.triggers.iter().find(|t| t.id == "svc").unwrap();
    for _ in 0..2 {
        let mut states = std::collections::HashMap::from([("svc".to_string(), State::Running)]);
        check(
            &r.hub,
            &id,
            svc,
            &project.path().to_string_lossy(),
            "web",
            "failed",
            &mut states,
        );
    }
    assert_eq!(r.fired(&id, "svc").await.len(), 1);
    assert_eq!(r.skips(&id, "svc").await, ["rate"]);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── missed runs ──────────────────────────────────────────────────────────────

// A daily job whose last run was 36 hours ago, found by a hostd that boots 12 hours after its last 09:00:
// `skip` lets that occurrence go; at the next 09:00, on time, it runs.
#[tokio::test(flavor = "multi_thread")]
async fn missed_skip_does_not_fire_on_boot_after_downtime() {
    let r = Rig::new().await;
    let id = r.crewmate("Missed").await;
    r.set_triggers(&id, json!([daily("skip", json!({"missed": "skip"}))]))
        .await;
    r.last_fired(&id, "skip", NINE_AM);

    let boot = NINE_AM + DAY + 12 * HOUR;
    tick_schedule(&r.hub, boot);
    assert!(
        r.fired(&id, "skip").await.is_empty(),
        "the missed 09:00 is not made up"
    );
    assert_eq!(r.skips(&id, "skip").await, ["missed"]);

    // Not the policy refusing to fire: the next 09:00, on time, runs.
    tick_schedule(&r.hub, NINE_AM + 2 * DAY + 30);
    assert_eq!(r.fired(&id, "skip").await.len(), 1);
    r.client.call("shutdown", json!({})).await.ok();
}

// The default is today's behaviour: one run on boot, however many occurrences were missed.
#[tokio::test(flavor = "multi_thread")]
async fn missed_run_once_is_the_default_and_fires_once() {
    let r = Rig::new().await;
    let id = r.crewmate("Once").await;
    r.set_triggers(
        &id,
        json!([
            daily("a", json!({})),
            daily("b", json!({"missed": "run_once"}))
        ]),
    )
    .await;
    for t in ["a", "b"] {
        r.last_fired(&id, t, NINE_AM);
    }
    tick_schedule(&r.hub, NINE_AM + 3 * DAY + 12 * HOUR);
    for t in ["a", "b"] {
        assert_eq!(r.fired(&id, t).await.len(), 1, "{t}");
        assert!(r.skips(&id, t).await.is_empty(), "{t}");
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// `catch_up` runs every missed occurrence, as many as the job would have run had hostd been up.
#[tokio::test(flavor = "multi_thread")]
async fn missed_catch_up_runs_every_missed_occurrence() {
    let r = Rig::new().await;
    let id = r.crewmate("Catch").await;
    r.set_triggers(&id, json!([daily("c", json!({"missed": "catch_up"}))]))
        .await;
    r.last_fired(&id, "c", NINE_AM);
    // Three 09:00s have passed since the last run (day 2, 3 and 4).
    tick_schedule(&r.hub, NINE_AM + 3 * DAY + 12 * HOUR);
    assert_eq!(r.fired(&id, "c").await.len(), 3);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── one round waits at a time (#1057) ────────────────────────────────────────

// The Approver's `interval: 600` had 27-29 identical rounds queued at once (a crewmate busy for hours, a round
// every ten minutes, each one answering "nothing changed"). An automation whose last task still waits adds nothing:
// the skip is audited, the occurrence is handled, and the next one runs once the waiting round has started.
#[tokio::test(flavor = "multi_thread")]
async fn an_interval_that_finds_its_last_round_still_waiting_adds_nothing() {
    let r = Rig::new().await;
    let id = r.crewmate("Approver").await;
    r.set_triggers(&id, json!([interval("iv", 60, json!({}))]))
        .await;
    let busy_task = r.busy(&id).await;
    let t0 = now();

    tick_schedule(&r.hub, t0 + 60);
    tick_schedule(&r.hub, t0 + 120);
    let fired = r.fired(&id, "iv").await;
    assert_eq!(fired.len(), 1, "one round waits, not two: {fired:?}");
    assert_eq!(fired[0]["state"], "queued");
    assert_eq!(r.skips(&id, "iv").await, ["already_queued"]);
    let line = &r.audit(&id, "trigger_skipped").await[0];
    assert_eq!(
        (line["trigger_id"].as_str(), line["queued"].as_u64()),
        (Some("iv"), Some(1)),
        "{line}"
    );
    assert!(r.audit(&id, "task_dropped").await.is_empty(), "not a cap");

    // The skipped occurrence is handled: a tick before the next one is due says nothing more.
    tick_schedule(&r.hub, t0 + 150);
    assert_eq!(r.skips(&id, "iv").await, ["already_queued"]);

    // Once the round that waited has started, the next occurrence is a new round.
    std::fs::remove_file(&r.hang).unwrap();
    r.client
        .call("crewmate_cancel", json!({"id": id, "task": busy_task}))
        .await
        .unwrap();
    wait_task_state(
        &r.client,
        &id,
        fired[0]["id"].as_str().unwrap(),
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    tick_schedule(&r.hub, t0 + 240);
    assert_eq!(r.fired(&id, "iv").await.len(), 2);
    r.client.call("shutdown", json!({})).await.ok();
}

// `max_queued` is the automation's own number: two may wait. The count is of this automation's tasks, not the
// crewmate's, so another automation of the same crewmate still queues its own round.
#[tokio::test(flavor = "multi_thread")]
async fn max_queued_lets_that_many_rounds_wait_and_counts_per_automation() {
    let r = Rig::new().await;
    let id = r.crewmate("Two").await;
    r.set_triggers(
        &id,
        json!([
            interval("two", 60, json!({"max_queued": 2})),
            interval("one", 60, json!({})),
        ]),
    )
    .await;
    r.busy(&id).await;
    let t0 = now();
    for k in 1..=3 {
        tick_schedule(&r.hub, t0 + 60 * k);
    }
    assert_eq!(r.fired(&id, "two").await.len(), 2);
    assert_eq!(r.skips(&id, "two").await, ["already_queued"]);
    assert_eq!(r.fired(&id, "one").await.len(), 1);
    assert_eq!(
        r.skips(&id, "one").await,
        ["already_queued", "already_queued"]
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A chain trigger's rounds are the same pile: two finishes of the crewmate it follows while the first round waits
// start one. A webhook's events are each their own, and a schedule that asked to `catch_up` wants every occurrence.
#[tokio::test(flavor = "multi_thread")]
async fn a_chain_waits_once_and_the_kinds_with_events_of_their_own_are_not_limited() {
    let r = Rig::new().await;
    let source = r.crewmate("Source").await;
    let id = r.crewmate("Listener").await;
    r.set_triggers(
        &id,
        json!([
            {"id": "chain", "kind": {"type": "crewmate", "from_crewmate": source, "on": "done"},
             "enabled": true, "prompt": "{{event}}"},
            webhook("hook", TOKEN_A, json!({})),
            daily("c", json!({"missed": "catch_up"})),
        ]),
    )
    .await;
    r.last_fired(&id, "c", NINE_AM);
    r.busy(&id).await;

    for n in 0..2 {
        crate::crew::triggers::on_task_finished(
            &r.hub,
            &source,
            &format!("t-{n}"),
            TaskState::Done,
        );
    }
    assert_eq!(r.fired(&id, "chain").await.len(), 1);
    assert_eq!(r.skips(&id, "chain").await, ["already_queued"]);

    for k in 0..2 {
        post(&r.dir, &id, TOKEN_A, &format!("{{\"n\":{k}}}"), "").await;
    }
    assert_eq!(r.fired(&id, "hook").await.len(), 2);

    tick_schedule(&r.hub, NINE_AM + 3 * DAY + 12 * HOUR);
    assert_eq!(r.fired(&id, "c").await.len(), 3);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── the queue cap ────────────────────────────────────────────────────────────

// With a crewmate busy and two tasks queued under a cap of 2, the next automatic start is dropped, audited twice
// over (`task_dropped`, `trigger_skipped`) and the owner gets one card, counting what was dropped since.
#[tokio::test(flavor = "multi_thread")]
async fn a_full_queue_drops_the_start_audits_it_and_leaves_the_owner_a_card() {
    let r = Rig::new().await;
    let id = r.crewmate("Capped").await;
    r.client
        .call("crewmate_limits_set", json!({"id": id, "max_queued": 2}))
        .await
        .expect("crewmate_limits_set");
    // The automation may stack rounds (`max_queued`) so that it is the crewmate's cap that stops it, not its own.
    r.set_triggers(&id, json!([interval("iv", 60, json!({"max_queued": 100}))]))
        .await;
    r.busy(&id).await;
    let t0 = now();

    for k in 1..=4 {
        tick_schedule(&r.hub, t0 + 60 * k);
    }
    let fired = r.fired(&id, "iv").await;
    assert_eq!(fired.len(), 2, "two queued, the rest dropped: {fired:?}");
    assert!(fired.iter().all(|t| t["state"] == "queued"));
    assert_eq!(r.skips(&id, "iv").await, ["cap", "cap"]);
    let dropped = r.audit(&id, "task_dropped").await;
    assert_eq!(dropped.len(), 2);
    assert_eq!(dropped[0]["trigger_id"], "iv");
    assert_eq!(dropped[0]["cap"], 2);

    let listed = r.client.call("crewmate_list", json!({})).await.unwrap();
    let me = listed["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id.as_str())
        .unwrap();
    assert_eq!(me["state"], "needs_you", "{me}");
    assert_eq!(me["waiting_task"]["action"]["kind"], "dropped");
    assert_eq!(me["waiting_task"]["action"]["trigger_id"], "iv");
    assert_eq!(
        me["waiting_task"]["action"]["dropped"], 2,
        "one card, counting both drops"
    );

    // The card is dismissed with one answer, and the task it lives on ends.
    let card = me["waiting_task"]["id"].as_str().unwrap().to_string();
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": card, "value": "dismiss"}),
        )
        .await
        .expect("a dropped card takes its answer with no runner behind it");
    wait_task_state(
        &r.client,
        &id,
        &card,
        "cancelled",
        atlas_core::scaling::HANG,
    )
    .await;
    r.client.call("shutdown", json!({})).await.ok();
}

// Nothing was configured: the cap is 20, and it counts queued tasks, not the one that runs.
#[tokio::test(flavor = "multi_thread")]
async fn the_queue_cap_is_twenty_unless_the_crewmate_says_otherwise() {
    let r = Rig::new().await;
    let id = r.crewmate("Default").await;
    r.set_triggers(&id, json!([interval("iv", 60, json!({"max_queued": 100}))]))
        .await;
    r.busy(&id).await;
    let t0 = now();
    for k in 1..=22 {
        tick_schedule(&r.hub, t0 + 60 * k);
    }
    assert_eq!(r.fired(&id, "iv").await.len(), 20);
    assert_eq!(r.audit(&id, "task_dropped").await.len(), 2);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── quiet ────────────────────────────────────────────────────────────────────

/// A relay that counts what it is asked to push.
async fn fake_relay() -> (String, Arc<parking_lot::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let hits = Arc::new(parking_lot::Mutex::new(vec![]));
    let h = hits.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let h = h.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                h.lock().push(req.lines().next().unwrap_or("").to_string());
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
                    )
                    .await;
            });
        }
    });
    (base, hits)
}

// A reply that ends with the quiet action is `done` with `outcome: quiet`, and no Telegram message and no push
// goes out for it: from an automation that said it may be quiet. From one that did not, the same line is
// nothing special and the task is announced as any other.
#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_reply_sends_no_telegram_message_and_no_push() {
    static RELAY_ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _relay_env = RELAY_ENV.lock().await;
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let reply = "Nothing to report.\nATLAS_ACTION: {\"kind\":\"quiet\"}";
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done(reply).script(),
    ));
    let (api, _paths, sent) = fake_telegram(json!([]), vec![], 0).await;
    let (relay, pushes) = fake_relay().await;
    // SAFETY: held under RELAY_ENV; read when a push is sent, which only this test's hostd does meanwhile.
    unsafe { std::env::set_var("ATLAS_PUSH_RELAY", &relay) };

    let client = daemon_with_telegram(&dir, &api).await;
    client
        .call(
            "push_register",
            json!({"token": "fcm-690", "platform": "fcm", "grant": "g-690"}),
        )
        .await
        .unwrap();
    let hub = hub_of(&dir).await;
    let calm = create_crewmate(&client, "Calm").await;
    let loud = create_crewmate(&client, "Loud").await;
    let task_of = |id: String| {
        let client = &client;
        async move {
            let v = client
                .call("crewmate_tasks", json!({"id": id, "limit": 5}))
                .await
                .unwrap();
            v["tasks"][0].clone()
        }
    };
    // One after the other, the quiet one first: when the loud one has been announced on both channels the quiet one
    // finished long before, so anything it sent would already be here. No sleep stands in for "it never came".
    for (n, (id, gate)) in [(&calm, json!({"quiet_ok": true})), (&loud, json!({}))]
        .into_iter()
        .enumerate()
    {
        client
            .call(
                "crewmate_triggers_set",
                json!({"id": id, "triggers": [interval("iv", 60, gate)]}),
            )
            .await
            .unwrap();
        tick_schedule(&hub, now() + 60 + n as u64);
        let t = task_of(id.clone()).await;
        wait_task_state(
            &client,
            id,
            t["id"].as_str().unwrap(),
            "done",
            atlas_core::scaling::HANG,
        )
        .await;
    }
    wait_for("the loud task's Telegram message", || {
        sent.lock().iter().any(|m| m.contains("Loud")).then_some(())
    })
    .await;
    wait_for("the loud task's push", || {
        (!pushes.lock().is_empty()).then_some(())
    })
    .await;

    assert!(
        !sent.lock().iter().any(|m| m.contains("Calm")),
        "{:?}",
        sent.lock()
    );
    assert_eq!(
        pushes.lock().len(),
        1,
        "one push, for the task that was not quiet"
    );
    assert_eq!(task_of(calm.clone()).await["outcome"], "quiet");
    assert!(task_of(loud.clone()).await.get("outcome").is_none());
    // The ATLAS_ACTION line is for Atlas, never in what people read.
    assert!(
        !task_of(calm).await["result"]
            .as_str()
            .unwrap()
            .contains("ATLAS_ACTION")
    );

    unsafe { std::env::remove_var("ATLAS_PUSH_RELAY") };
    client.call("shutdown", json!({})).await.ok();
}

// ── routines ─────────────────────────────────────────────────────────────────

fn routine(id: &str, cron: &str, last_run: Option<u64>) -> Routine {
    Routine {
        id: id.into(),
        cron: cron.into(),
        prompt: format!("run {id}"),
        enabled: true,
        last_run,
    }
}

// A crewmate saved with routines (what every server before this one wrote) has them as schedule triggers after
// the next start, one audit line says so, and they fire at the instants the routines did: the routine ticker
// is gone, so nothing else could.
#[tokio::test(flavor = "multi_thread")]
async fn old_routines_become_schedule_triggers_that_fire_at_the_same_times() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Routines").await;
    stop_daemon(&client, &dir).await;

    // Far enough ahead that hostd's own ticker, on the real clock, has nothing due while the test drives time.
    let ran = now() + 10 * DAY;
    let store = CrewStore::new(&dir);
    let mut c = store.load_crewmate(&id).unwrap();
    c.routines = vec![
        routine("r-hourly", "0 * * * *", Some(ran)),
        routine("r-new", "30 8 * * *", None),
    ];
    c.routines[1].enabled = false;
    store.save_crewmate(&c).unwrap();

    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let c = hub.crew.store.load_crewmate(&id).unwrap();
    assert!(c.routines.is_empty(), "migrated once: {:?}", c.routines);
    let hourly = c
        .triggers
        .iter()
        .find(|t| t.id == "r-hourly")
        .expect("the routine's id is kept");
    assert_eq!(hourly.last_fired, Some(ran));
    assert_eq!(hourly.prompt, "run r-hourly");
    assert!(hourly.enabled);
    assert!(!c.triggers.iter().find(|t| t.id == "r-new").unwrap().enabled);
    let migrated = client
        .call("crewmate_audit", json!({"id": id, "limit": 50}))
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "config_changed" && e["field"] == "routines")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(migrated.len(), 1, "audited once: {migrated:?}");
    assert_eq!(migrated[0]["migrated"], json!(["r-hourly", "r-new"]));

    // The same instants as the routine ticker: due at the next 0 minute after its last run, not before.
    let before_due = (ran / HOUR + 1) * HOUR - 1;
    tick_schedule(&hub, before_due);
    let count = || async {
        client
            .call("crewmate_tasks", json!({"id": id, "limit": 20}))
            .await
            .unwrap()["tasks"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(count().await, 0, "not due a second early");
    tick_schedule(&hub, before_due + 1);
    assert_eq!(count().await, 1, "due on the minute, once");
    client.call("shutdown", json!({})).await.ok();
}

// ── the fields on the wire ───────────────────────────────────────────────────

fn limit_triggers() -> Value {
    json!([
        {"id": "daily", "kind": {"type": "schedule", "cron": "0 9 * * 1-5"}, "enabled": true,
         "prompt": "Review the open PRs.", "tz": "America/Sao_Paulo",
         "missed": "catch_up", "cooldown_s": 3600, "read_only": true},
        {"id": "watch", "kind": {"type": "interval", "every_secs": 300}, "enabled": true,
         "prompt": "Check the deploy.", "max_per_hour": 6, "max_queued": 2, "quiet_ok": true, "missed": "skip",
         "actions": false, "card_timeout_minutes": 10},
        {"id": "hook", "kind": {"type": "webhook", "token": "tok-fixture"}, "enabled": true,
         "prompt": "Handle {{event}}.", "cooldown_s": 60, "max_per_hour": 30},
        {"id": "plain", "kind": {"type": "interval", "every_secs": 3600}, "enabled": true, "prompt": "No limits."},
    ])
}

// The limits are fields of the automation, come back from `crewmate_list` as they were sent, and an automation
// that sets none carries none; an explicit null clears one. The reply is the fixture of both apps' parsers
// (`testdata/crew/trigger_limits.json`, read by the desktop's test too).
// Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host the_limits_of_an_automation_round_trip
#[tokio::test(flavor = "multi_thread")]
async fn the_limits_of_an_automation_round_trip_through_crewmate_list() {
    let r = Rig::new().await;
    let id = r.crewmate("Limits").await;
    r.set_triggers(&id, limit_triggers()).await;

    let listed = r.client.call("crewmate_list", json!({})).await.unwrap();
    let mut triggers = listed["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id.as_str())
        .unwrap()["triggers"]
        .clone();
    for t in triggers.as_array_mut().unwrap() {
        let t = t.as_object_mut().unwrap();
        t.remove("last_fired");
        if t["next_fire"].is_u64() {
            t.insert("next_fire".into(), json!(1_700_100_000u64));
        }
    }
    let plain = triggers
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == "plain")
        .unwrap();
    for key in [
        "cooldown_s",
        "max_per_hour",
        "max_queued",
        "missed",
        "quiet_ok",
        "read_only",
        "actions",
        "card_timeout_minutes",
    ] {
        assert!(
            plain.get(key).is_none(),
            "{key} on an automation with no limits"
        );
    }
    assert_eq!(
        triggers[0]["missed"], "catch_up",
        "the wire name of the policy"
    );

    let fixture = json!({ "triggers": triggers });
    super::contract::check("trigger_limits.json", &fixture);

    // Echoed back whole (what an editor does for an edit it has nothing to say about), nothing changes; null, a
    // limit is taken off.
    r.set_triggers(&id, triggers.clone()).await;
    let after = CrewStore::new(&r.dir).load_crewmate(&id).unwrap();
    assert_eq!(after.triggers[0].gate.cooldown_s, Some(3600));
    assert!(after.triggers[0].gate.read_only);
    assert!(!after.triggers[1].gate.read_only);
    assert_eq!(after.triggers[1].gate.max_per_hour, Some(6));
    assert_eq!(after.triggers[1].gate.max_queued, Some(2));
    assert!(after.triggers[1].gate.quiet_ok);
    assert_eq!(after.triggers[1].gate.actions, Some(false));
    assert_eq!(after.triggers[1].gate.card_timeout_minutes, Some(10));
    let mut bare = triggers.clone();
    for k in [
        "max_per_hour",
        "max_queued",
        "quiet_ok",
        "missed",
        "actions",
        "card_timeout_minutes",
    ] {
        bare[1][k] = Value::Null;
    }
    r.set_triggers(&id, bare).await;
    let after = CrewStore::new(&r.dir).load_crewmate(&id).unwrap();
    assert!(
        after.triggers[1].gate.is_empty(),
        "{:?}",
        after.triggers[1].gate
    );
    assert_eq!(after.triggers[0].gate.cooldown_s, Some(3600));
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_that_means_nothing_is_refused_not_ignored() {
    let r = Rig::new().await;
    let id = r.crewmate("Strict").await;
    for (what, trigger) in [
        (
            "max_per_hour must be at least 1",
            interval("a", 60, json!({"max_per_hour": 0})),
        ),
        (
            "max_queued must be at least 1",
            interval("a2", 60, json!({"max_queued": 0})),
        ),
        (
            "missed applies to schedule and interval automations only",
            webhook("b", TOKEN_A, json!({"missed": "skip"})),
        ),
        (
            "unknown variant",
            interval("c", 60, json!({"missed": "sometimes"})),
        ),
    ] {
        let e = r
            .client
            .call(
                "crewmate_triggers_set",
                json!({"id": id, "triggers": [trigger]}),
            )
            .await
            .unwrap_err();
        assert!(e.to_string().contains(what), "{what}: {e}");
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// ── a card does not run ──────────────────────────────────────────────────────

// The card of a dropped start lives on a task that nothing runs: a restart leaves it for the owner (a recovered
// task that waits on a card is queued again to wait for its answer, and this one has no run to wait with).
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_card_is_left_for_the_owner_across_a_restart() {
    let r = Rig::new().await;
    let id = r.crewmate("Cards").await;
    r.client
        .call("crewmate_limits_set", json!({"id": id, "max_queued": 1}))
        .await
        .unwrap();
    r.set_triggers(&id, json!([interval("iv", 60, json!({"max_queued": 100}))]))
        .await;
    r.busy(&id).await;
    let t0 = now();
    for k in 1..=2 {
        tick_schedule(&r.hub, t0 + 60 * k);
    }
    let tasks = |client: HostClient, id: String| async move {
        client
            .call("crewmate_tasks", json!({"id": id, "limit": 50}))
            .await
            .unwrap()["tasks"]
            .as_array()
            .unwrap()
            .clone()
    };
    let card = tasks(r.client.clone(), id.clone())
        .await
        .into_iter()
        .find(|t| t["action"]["kind"] == "dropped")
        .expect("a card");

    // The agent can finish now; hostd restarts on the same files.
    std::fs::remove_file(&r.hang).unwrap();
    r.client.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let client = daemon(&r.dir).await;
    let queued = r
        .fired_in(&client, &id, "iv")
        .await
        .first()
        .cloned()
        .expect("the queued run");
    wait_task_state(
        &client,
        &id,
        queued["id"].as_str().unwrap(),
        "done",
        atlas_core::scaling::HANG,
    )
    .await;

    let after = tasks(client.clone(), id.clone()).await;
    let kept = after.iter().find(|t| t["id"] == card["id"]).unwrap();
    assert_eq!(kept["state"], "waiting_action", "{kept}");
    assert!(kept["started_at"].is_null(), "the card was run: {kept}");
    client.call("shutdown", json!({})).await.ok();
}

// ── review of #937 ───────────────────────────────────────────────────────────

fn with_routines(id: &str, routines: Value) -> crate::crew::store::Crewmate {
    serde_json::from_value(json!({
        "id": id, "name": "Late", "role": "r", "agent": "claude", "approval": "auto",
        "created_at": 7, "routines": routines,
    }))
    .unwrap()
}

// Routines that arrive after hostd started (an import, `crew transfer`, a migration whose save failed) must not
// be stranded: they are schedule triggers, listed and run, as the ones at startup are.
#[tokio::test(flavor = "multi_thread")]
async fn routines_that_arrive_after_startup_are_run_and_listed() {
    let r = Rig::new().await;
    let routines = json!([{"id": "r-late", "cron": "0 * * * *", "prompt": "run r-late", "enabled": true, "last_run": NINE_AM}]);

    // An import: the archive of another server, whose crewmate still has routines.
    let src_dir = tempfile::tempdir().unwrap();
    let src = CrewStore::new(src_dir.path());
    src.save_crewmate(&with_routines("imported", routines.clone()))
        .unwrap();
    let mut bytes = Vec::new();
    crate::crew::store::archive::export(&src, &[], &[], false, &mut bytes).unwrap();
    crate::crew::store::archive::import(&r.hub.crew.store, &bytes[..], false).unwrap();
    // A crewmate saved with routines by anything else after startup: the migration at startup missed it.
    r.hub
        .crew
        .store
        .save_crewmate(&with_routines("straggler", routines))
        .unwrap();

    // hostd's own ticker, which runs beside every test on the real clock, finds nothing due.
    tick_schedule(&r.hub, now());
    tick_schedule(&r.hub, NINE_AM + 2 * HOUR);
    for id in ["imported", "straggler"] {
        assert_eq!(
            r.fired(id, "r-late").await.len(),
            1,
            "{id} runs its routine"
        );
        let listed = r.client.call("crewmate_list", json!({})).await.unwrap();
        let me = listed["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap();
        assert_eq!(me["routines"], json!([]), "{id}");
        assert!(
            me["triggers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["id"] == "r-late"),
            "{id}: {me}"
        );
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// A client from before the card cancels it like any task: it must end, or the crewmate is needs_you for good.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_clients_cancel_clears_the_dropped_card() {
    let r = Rig::new().await;
    let id = r.crewmate("OldClient").await;
    r.client
        .call("crewmate_limits_set", json!({"id": id, "max_queued": 1}))
        .await
        .unwrap();
    r.set_triggers(&id, json!([interval("iv", 60, json!({"max_queued": 100}))]))
        .await;
    r.busy(&id).await;
    let t0 = now();
    for k in 1..=2 {
        tick_schedule(&r.hub, t0 + 60 * k);
    }
    let card = r
        .client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap()["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["action"]["kind"] == "dropped")
        .expect("a card")["id"]
        .as_str()
        .unwrap()
        .to_string();
    r.client
        .call("crewmate_cancel", json!({"id": id, "task": card}))
        .await
        .expect("cancel takes the card");
    wait_task_state(
        &r.client,
        &id,
        &card,
        "cancelled",
        atlas_core::scaling::HANG,
    )
    .await;
    r.client.call("shutdown", json!({})).await.ok();
}

// Deliveries accepted before the upgrade are in the old per-crewmate file: after it, the same delivery is a replay.
#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_delivery_taken_before_the_upgrade_is_not_taken_again() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 0"));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Upgraded").await;
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [webhook("wa", TOKEN_A, json!({}))]}),
        )
        .await
        .unwrap();
    stop_daemon(&client, &dir).await;
    std::fs::write(
        dir.join("crew").join(&id).join("webhook-deliveries.jsonl"),
        "d-old\n",
    )
    .unwrap();

    let client = daemon(&dir).await;
    let again = post(&dir, &id, TOKEN_A, "one", "X-Atlas-Delivery: d-old\r\n").await;
    assert!(again.contains(r#"{"duplicate":true}"#), "{again}");
    let fresh = post(&dir, &id, TOKEN_A, "two", "X-Atlas-Delivery: d-new\r\n").await;
    assert!(fresh.contains("204"), "{fresh}");
    let n = client
        .call("crewmate_tasks", json!({"id": id, "limit": 10}))
        .await
        .unwrap()["tasks"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(n, 1, "one task: the replay started nothing");
    assert!(
        !dir.join("crew")
            .join(&id)
            .join("webhook-deliveries.jsonl")
            .exists(),
        "the old file is folded in and removed"
    );
    client.call("shutdown", json!({})).await.ok();
}

// A phone from before the limits drops the fields it does not know: an edit that does not mention them leaves them
// alone, and a client that means to clear one says so with an explicit null.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_that_does_not_mention_the_limits_keeps_them_and_null_clears_them() {
    let r = Rig::new().await;
    let id = r.crewmate("Phone").await;
    r.set_triggers(
        &id,
        json!([interval(
            "iv",
            300,
            json!({"cooldown_s": 600, "max_per_hour": 4, "max_queued": 3, "quiet_ok": true, "missed": "skip"})
        )]),
    )
    .await;
    let old_shape = json!([{"id": "iv", "kind": {"type": "interval", "every_secs": 600}, "enabled": true, "prompt": "edited"}]);
    r.set_triggers(&id, old_shape).await;
    let t = &CrewStore::new(&r.dir).load_crewmate(&id).unwrap().triggers[0];
    assert_eq!(
        (t.prompt.as_str(), t.gate.cooldown_s, t.gate.max_per_hour),
        ("edited", Some(600), Some(4))
    );
    assert!(t.gate.quiet_ok && t.gate.missed.is_some());
    assert_eq!(t.gate.max_queued, Some(3));

    // An editor from before `max_queued` sends the other four every time and none of it: the limit it never heard
    // of stays, and what it sends is what the other four become.
    let four = json!([{"id": "iv", "kind": {"type": "interval", "every_secs": 600}, "enabled": true, "prompt": "edited",
        "cooldown_s": 900, "max_per_hour": null, "missed": null, "quiet_ok": false}]);
    r.set_triggers(&id, four).await;
    let t = &CrewStore::new(&r.dir).load_crewmate(&id).unwrap().triggers[0];
    assert_eq!(
        (t.gate.cooldown_s, t.gate.max_per_hour, t.gate.max_queued),
        (Some(900), None, Some(3))
    );

    let cleared = json!([{"id": "iv", "kind": {"type": "interval", "every_secs": 600}, "enabled": true, "prompt": "edited",
        "cooldown_s": null, "max_per_hour": null, "max_queued": null, "missed": null, "quiet_ok": false}]);
    r.set_triggers(&id, cleared).await;
    assert!(
        CrewStore::new(&r.dir).load_crewmate(&id).unwrap().triggers[0]
            .gate
            .is_empty()
    );

    // A new trigger has nothing to keep.
    r.set_triggers(&id, json!([{"id": "other", "kind": {"type": "interval", "every_secs": 600}, "enabled": true, "prompt": "p"}])).await;
    assert!(
        CrewStore::new(&r.dir).load_crewmate(&id).unwrap().triggers[0]
            .gate
            .is_empty()
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A read-only automation (#1243): each task it starts carries the flag; the flag is the automation's as it was when the task
// was made, so editing the automation later changes the next task and no task already queued. An editor from before the
// field, that sends the other limits and not it, does not lift it; `false` does.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_automation_starts_read_only_tasks_and_an_edit_changes_only_the_next_one() {
    let r = Rig::new().await;
    let id = r.crewmate("Morning").await;
    r.set_triggers(
        &id,
        json!([interval(
            "iv",
            60,
            json!({"read_only": true, "max_queued": 5})
        )]),
    )
    .await;
    tick_schedule(&r.hub, now() + 60);
    let first = r.fired(&id, "iv").await;
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(first[0]["read_only"], true, "{first:?}");

    // An older editor's save: it sends four limits and none of read_only. The flag stays.
    let four = json!([{"id": "iv", "kind": {"type": "interval", "every_secs": 60}, "enabled": true, "prompt": "p",
        "cooldown_s": null, "max_per_hour": null, "missed": null, "quiet_ok": false}]);
    r.set_triggers(&id, four).await;
    let t = &CrewStore::new(&r.dir).load_crewmate(&id).unwrap().triggers[0];
    assert!(
        t.gate.read_only,
        "an editor that never heard of the flag does not lift it"
    );

    // Turned off on purpose: the next task is not read-only, the one made before still is.
    r.set_triggers(
        &id,
        json!([interval(
            "iv",
            60,
            json!({"read_only": false, "max_queued": 5})
        )]),
    )
    .await;
    tick_schedule(&r.hub, now() + 120);
    let both = r.fired(&id, "iv").await;
    assert_eq!(both.len(), 2, "{both:?}");
    assert_eq!(
        both[0]["read_only"], true,
        "the task already made keeps what it was made with: {both:?}"
    );
    assert!(both[1].get("read_only").is_none(), "{both:?}");
    r.client.call("shutdown", json!({})).await.ok();
}

// ── a crewmate's own issues and pull requests (#1058) ────────────────────────

fn github_trigger(events: &[&str]) -> Value {
    json!({"id": "gh", "kind": {"type": "github", "repo": "o/r", "events": events, "handle": "nami",
                                "assignee": "dev", "authors": ["anyone"]},
           "enabled": true, "prompt": "{{event}}"})
}

const OWN_EVENTS: [&str; 4] = [
    "issue_opened",
    "pr_opened",
    "issue_assigned",
    "pr_review_requested",
];

/// A task of `id` ran `command` and it printed `output` (`failed`: the engine said the call failed); what hostd keeps
/// of it for the crewmate is what the next GitHub event is decided against.
fn ran(r: &Rig, id: &str, task: &str, command: &str, output: &str, failed: bool) {
    r.hub
        .crew
        .tape
        .record_finished(task, "bash", &json!({"command": command}), output, failed);
    crate::crew::created::note(&r.hub, id, task);
}

/// The gate's verdict for a GitHub event of `kind` about `o/r#number` that `by_crew` or a person set off.
fn github_event(
    r: &Rig,
    id: &str,
    kind: crate::crew::store::GithubOriginKind,
    number: u64,
    by_crew: bool,
) -> crate::crew::triggers::gate::Verdict {
    use crate::crew::store::GithubOrigin;
    let origin = GithubOrigin {
        repo: "o/r".into(),
        kind,
        number: Some(number),
        comment_id: None,
        branch: None,
        base: None,
        reply_comment_id: None,
        requester: None,
    };
    crate::crew::triggers::gate::gate(
        &r.hub,
        id,
        "gh",
        now(),
        crate::crew::triggers::gate::Event::github(&format!("o/r#{number}"), "o/r", Some(origin))
            .by_crew(by_crew),
    )
}

// Incident #923 item 9: 193 of the Manager's 268 `issue_opened` turns were issues it opened itself. What its tasks
// create is what is told apart (every crewmate acts as the same GitHub login), per creator: a person's issue, or the
// same issue for another crewmate that listens for it, still starts a task.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_crewmate_created_does_not_start_it_but_starts_everybody_else() {
    use crate::crew::store::GithubOriginKind::{IssueOpened, PrOpened};
    use crate::crew::triggers::gate::{Reason, Verdict};
    let r = Rig::new().await;
    let manager = r.crewmate("Manager").await;
    let triager = r.crewmate("Triager").await;
    for id in [&manager, &triager] {
        r.set_triggers(id, json!([github_trigger(&OWN_EVENTS)]))
            .await;
    }
    ran(
        &r,
        &manager,
        "t1",
        "gh issue create --title x --body y",
        "https://github.com/o/r/issues/7\n",
        false,
    );
    ran(
        &r,
        &manager,
        "t1",
        "git push && gh pr create --fill",
        "Creating pull request for feat/x into main in o/r\n\nhttps://github.com/o/r/pull/8\n",
        false,
    );

    assert_eq!(
        github_event(&r, &manager, IssueOpened, 7, true),
        Verdict::Skipped(Reason::OwnCreation)
    );
    assert_eq!(
        github_event(&r, &manager, PrOpened, 8, true),
        Verdict::Skipped(Reason::OwnCreation)
    );
    assert_eq!(
        r.skips(&manager, "gh").await,
        ["own_creation", "own_creation"]
    );

    // Somebody else's issue is not its own.
    assert!(matches!(
        github_event(&r, &manager, IssueOpened, 9, true),
        Verdict::Fired(_)
    ));
    // The Triager did not create #7: it still listens for it.
    assert!(matches!(
        github_event(&r, &triager, IssueOpened, 7, true),
        Verdict::Fired(_)
    ));
    assert!(r.skips(&triager, "gh").await.is_empty());
    r.client.call("shutdown", json!({})).await.ok();
}

// An assignment or a review request is somebody's act: when a person makes it on an issue or PR the crewmate created,
// the crewmate starts; when the crew's own account (or a bot) made it (`gh issue create --assignee`), it does not.
#[tokio::test(flavor = "multi_thread")]
async fn a_person_assigning_or_requesting_a_review_is_never_suppressed() {
    use crate::crew::store::GithubOriginKind::{IssueAssigned, PrReviewRequested};
    use crate::crew::triggers::gate::{Reason, Verdict};
    let r = Rig::new().await;
    let id = r.crewmate("Dev").await;
    r.set_triggers(&id, json!([github_trigger(&OWN_EVENTS)]))
        .await;
    ran(
        &r,
        &id,
        "t1",
        "gh issue create",
        "https://github.com/o/r/issues/7",
        false,
    );
    ran(
        &r,
        &id,
        "t1",
        "gh pr create",
        "https://github.com/o/r/pull/8",
        false,
    );

    for (kind, number) in [(IssueAssigned, 7), (PrReviewRequested, 8)] {
        assert_eq!(
            github_event(&r, &id, kind, number, true),
            Verdict::Skipped(Reason::OwnCreation),
            "{kind:?} by the crew's own account"
        );
        assert!(
            matches!(
                github_event(&r, &id, kind, number, false),
                Verdict::Fired(_)
            ),
            "{kind:?} by a person"
        );
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// A command that made nothing records nothing: one the engine said failed, and `gh pr create` finding the pull request
// that existed (somebody else's, made earlier) printing its URL.
#[tokio::test(flavor = "multi_thread")]
async fn a_creation_that_failed_or_found_an_existing_pr_is_not_the_crewmates_own() {
    use crate::crew::store::GithubOriginKind::{IssueOpened, PrOpened};
    use crate::crew::triggers::gate::Verdict;
    let r = Rig::new().await;
    let id = r.crewmate("Dev").await;
    r.set_triggers(&id, json!([github_trigger(&OWN_EVENTS)]))
        .await;
    ran(
        &r,
        &id,
        "t1",
        "gh issue create",
        "https://github.com/o/r/issues/5",
        true,
    );
    ran(
        &r,
        &id,
        "t1",
        "gh pr create",
        "a pull request for branch \"x\" into branch \"main\" already exists:\nhttps://github.com/o/r/pull/6",
        false,
    );
    assert!(matches!(
        github_event(&r, &id, IssueOpened, 5, true),
        Verdict::Fired(_)
    ));
    assert!(matches!(
        github_event(&r, &id, PrOpened, 6, true),
        Verdict::Fired(_)
    ));
    r.client.call("shutdown", json!({})).await.ok();
}

// ── run now ──────────────────────────────────────────────────────────────────

fn code_of(e: &anyhow::Error) -> atlas_core::progress::Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<atlas_core::progress::Coded>())
        .unwrap_or_else(|| panic!("not a coded failure: {e:#}"))
        .clone()
}

// "Run now" starts an automation that no clock has made due, and it goes through the same gate as a tick: a second
// press inside the cooldown is refused with the reason (and audited), an automation that is off, one that does not exist
// and a paused crewmate each say why nothing started. Nothing starts in silence.
#[tokio::test(flavor = "multi_thread")]
async fn run_now_starts_through_the_gate_and_says_why_it_refuses() {
    let r = Rig::new().await;
    let id = r.crewmate("Now").await;
    let mut off = daily("off", json!({}));
    off["enabled"] = json!(false);
    r.set_triggers(
        &id,
        json!([
            // 09:00 on 29 February: never due while the test runs.
            json!({"id": "far", "kind": {"type": "schedule", "cron": "0 9 29 2 *"}, "enabled": true,
                   "prompt": "run far", "cooldown_s": 600}),
            off,
        ]),
    )
    .await;
    let run = |trigger: &'static str| {
        r.client.call(
            "crewmate_trigger_run",
            json!({"id": id, "trigger": trigger}),
        )
    };

    let task = run("far").await.expect("run now")["task_id"]
        .as_str()
        .unwrap()
        .to_string();
    let fired = r.fired(&id, "far").await;
    assert_eq!(fired.len(), 1);
    assert_eq!(fired[0]["id"], task.as_str());

    let e = code_of(&run("far").await.unwrap_err());
    assert_eq!(e.code, "crew.trigger.skipped", "{e:?}");
    assert_eq!(e.args["reason"], "cooldown");
    assert_eq!(r.skips(&id, "far").await, ["cooldown"]);
    assert_eq!(
        r.fired(&id, "far").await.len(),
        1,
        "the refused press started nothing"
    );

    assert_eq!(
        code_of(&run("off").await.unwrap_err()).code,
        "crew.trigger.disabled"
    );
    assert_eq!(
        code_of(&run("nope").await.unwrap_err()).code,
        "crew.trigger.not_found"
    );

    r.client
        .call("crewmate_pause", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(
        code_of(&run("far").await.unwrap_err()).code,
        "crew.trigger.held"
    );
    r.client.call("shutdown", json!({})).await.ok();
}
