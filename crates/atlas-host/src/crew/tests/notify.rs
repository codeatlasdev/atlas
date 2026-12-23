//! One notification path with a policy per category (#691, N1), through a real hostd: a fake Bot API for Telegram, a
//! fake push relay that keeps what it is asked, a fake agent, and a clock each test moves by hand. Nothing here waits
//! for a time to pass; a negative check waits for a later message that proves the earlier one would have arrived.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::attachments::{daemon_with_telegram, fake_telegram, wait_for};
use super::fixture::{
    Hooks, create_crewmate, fake_agent, hub_of, lock_agent_bin, log_task, stop_daemon,
    use_agent_bin, wait_task_state,
};
use super::prove_ui::post_hook;
use crate::HostClient;
use crate::crew::notify::{self, Body, Category, Report};
use crate::crew::triggers::tick_schedule;
use crate::server::Hub;

/// 2026-03-02T12:00:00Z.
const NOON: u64 = 1_772_452_800;
const HOUR: u64 = 3600;

/// A relay that keeps the JSON body of every notify it is asked.
async fn fake_relay() -> (String, Arc<Mutex<Vec<Value>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(vec![]));
    let kept = seen.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let kept = kept.clone();
            tokio::spawn(async move {
                let mut buf = vec![];
                let mut chunk = [0u8; 4096];
                let (head, mut body) = loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (
                            String::from_utf8_lossy(&buf[..i]).to_lowercase(),
                            buf[i + 4..].to_vec(),
                        );
                    }
                    if n == 0 {
                        return;
                    }
                };
                let want: usize = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                while body.len() < want {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                    kept.lock().push(v);
                }
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
                    )
                    .await;
            });
        }
    });
    (base, seen)
}

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    _relay_env: tokio::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    client: HostClient,
    hub: Arc<Hub>,
    /// The fake Bot API, for a hostd started again on the same state.
    api: String,
    /// Every Telegram message text, in the order the fake Bot API got them.
    sent: Arc<Mutex<Vec<String>>>,
    /// The body of every push the relay got.
    pushes: Arc<Mutex<Vec<Value>>>,
    /// The notifier's clock, unix seconds.
    clock: Arc<AtomicU64>,
    /// A file the fake agent looks for: what it does when it exists is the test's (`script`).
    flag: PathBuf,
}

impl Rig {
    /// A hostd with Telegram and one registered phone (not connected), whose fake `claude` runs `script(flag)`.
    async fn new(script: impl FnOnce(&Path) -> String) -> Self {
        static RELAY_ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let relay_env = RELAY_ENV.lock().await;
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let flag = tmp.path().join("flag");
        use_agent_bin(&fake_agent(tmp.path(), "claude", &script(&flag)));
        let (api, _paths, sent) = fake_telegram(json!([]), vec![], 0).await;
        let (relay, pushes) = fake_relay().await;
        // SAFETY: held under RELAY_ENV; read when a push is sent, which only this test's hostd does meanwhile.
        unsafe { std::env::set_var("ATLAS_PUSH_RELAY", &relay) };
        let clock = Arc::new(AtomicU64::new(NOON));
        notify::TEST_CLOCK.set(Some(clock.clone()));
        let client = daemon_with_telegram(&dir, &api).await;
        client
            .call(
                "push_register",
                json!({"token": "fcm-691", "platform": "fcm", "grant": "g-691"}),
            )
            .await
            .unwrap();
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _relay_env: relay_env,
            _tmp: tmp,
            dir,
            client,
            hub,
            api,
            sent,
            pushes,
            clock,
            flag,
        }
    }

    fn set_clock(&self, unix_s: u64) {
        self.clock.store(unix_s, Ordering::SeqCst);
    }

    async fn task(&self, crewmate: &str) -> String {
        self.client
            .call(
                "crewmate_task",
                json!({"id": crewmate, "prompt": "go", "source": "test"}),
            )
            .await
            .unwrap()["task"]["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Wait until Telegram got a message that contains `needle`.
    async fn telegram_has(&self, needle: &str) -> String {
        let sent = self.sent.clone();
        wait_for(&format!("a Telegram message with {needle:?}"), move || {
            sent.lock().iter().find(|m| m.contains(needle)).cloned()
        })
        .await
    }

    /// Wait until the relay got `n` pushes; their `kind`s.
    async fn pushed(&self, n: usize) -> Vec<String> {
        let pushes = self.pushes.clone();
        wait_for(&format!("{n} push(es)"), move || {
            let p = pushes.lock();
            (p.len() >= n).then(|| {
                p.iter()
                    .map(|b| b["kind"].as_str().unwrap_or("?").to_string())
                    .collect()
            })
        })
        .await
    }

    /// Everything the owner has been told so far, once something later proves nothing earlier is still on its way: a
    /// report of a crewmate of its own (so no window, rate or cooldown of the others holds it) that must arrive.
    async fn settled(&self) -> Vec<String> {
        let marker = format!("settled-{}", self.sent.lock().len());
        notify::notify(
            &self.hub,
            Report {
                category: Category::Digest,
                addressed: None,
                task_id: String::new(),
                crewmate_id: marker.clone(),
                crewmate: marker.clone(),
                title: marker.clone(),
                decision_required: false,
                key: marker.clone(),
                body: Body::None,
            },
        );
        self.telegram_has(&marker).await;
        self.sent.lock().clone()
    }

    async fn policy(&self, notify: Value) {
        self.client
            .call(
                "crew_policy_set",
                json!({"scope": "crew", "rules": [], "notify": notify}),
            )
            .await
            .expect("crew_policy_set");
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        // SAFETY: still under RELAY_ENV (a field of self, dropped after this).
        unsafe { std::env::remove_var("ATLAS_PUSH_RELAY") };
        notify::TEST_CLOCK.set(None);
        crate::crew::runner::set_test_agent_bin(None);
    }
}

fn choose_reply() -> String {
    "Which target?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which target?\",\"options\":[\"staging\",\"production\"]}".into()
}

fn failing_agent(_flag: &Path) -> String {
    "exit 3".into()
}

/// An interval that may stack rounds (`max_queued`), so that the crewmate's queue cap is what drops a start.
fn interval(id: &str) -> Value {
    json!({"id": id, "kind": {"type": "interval", "every_secs": 60}, "enabled": true,
           "prompt": format!("run {id}"), "max_queued": 100})
}

// ── a parked card reaches a person ───────────────────────────────────────────

// A choose card used to notify nobody: the owner who lives on Telegram and the phone in a pocket never learned the
// crew was waiting. Now it is a Telegram message with the question and a push with the kind `needs_you` and nothing else.
#[tokio::test(flavor = "multi_thread")]
async fn a_parked_choose_card_sends_telegram_and_push() {
    let r = Rig::new(|_| Hooks::new().done(&choose_reply()).script()).await;
    let id = create_crewmate(&r.client, "Ana").await;
    let task = r.task(&id).await;
    wait_task_state(
        &r.client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;

    let text = r.telegram_has("Which target?").await;
    assert_eq!(
        text,
        "Ana needs a choice: Which target?\n\n- staging\n- production\n\nAnswer in the Atlas app."
    );
    assert_eq!(r.pushed(1).await, ["needs_you"]);
    assert_eq!(
        r.pushes.lock()[0],
        json!({"kind": "needs_you", "token": "fcm-691", "grant": "g-691"}),
        "a push says that it needs you and nothing of what it needs"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// The agent's own question reaches a person the same way.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_user_question_sends_telegram_and_push() {
    let r = Rig::new(|_| Hooks::new().script()).await;
    let id = create_crewmate(&r.client, "Ana").await;
    let task = log_task(&r.dir, &id, "task-ask");
    let (dir, crewmate) = (r.dir.clone(), id.clone());
    let asked = tokio::spawn(async move {
        post_hook(
            &dir,
            &crewmate,
            "ask",
            json!({"ask_id": "q1", "question": "Which domain?", "pane_key": format!("crew:{crewmate}:{task}"),
                   "options": [{"key": "a", "title": "A"}]}),
        )
        .await
    });
    assert_eq!(
        r.telegram_has("Which domain?").await,
        "Ana asks: Which domain?\n\nAnswer in the Atlas app."
    );
    assert_eq!(r.pushed(1).await, ["needs_you"]);
    // The agent goes on once it is answered.
    r.client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q1", "key": "a"}),
        )
        .await
        .unwrap();
    asked.await.unwrap();
    r.client.call("shutdown", json!({})).await.ok();
}

// A start the full queue dropped is a card, and the owner is told about the card once, not on every drop after it.
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_start_card_notifies_once() {
    let r = Rig::new(|flag| {
        format!(
            "if [ -e \"{}\" ]; then sleep 600; exit 0; fi\n{}",
            flag.display(),
            Hooks::new().done("ok").script()
        )
    })
    .await;
    let id = create_crewmate(&r.client, "Capped").await;
    r.client
        .call("crewmate_limits_set", json!({"id": id, "max_queued": 1}))
        .await
        .unwrap();
    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [interval("iv")]}),
        )
        .await
        .unwrap();
    let t0 = crate::crew::now_s();
    // The agent hangs: this task runs, the next start queues, the ones after are dropped.
    std::fs::write(&r.flag, "").unwrap();
    let busy = r.task(&id).await;
    wait_task_state(&r.client, &id, &busy, "running", atlas_core::scaling::HANG).await;
    for k in 1..=4 {
        tick_schedule(&r.hub, t0 + 60 * k);
    }
    r.telegram_has("the queue is full").await;
    let told = r.settled().await;
    assert_eq!(
        told.iter()
            .filter(|m| m.contains("the queue is full"))
            .count(),
        1,
        "{told:?}"
    );
    assert_eq!(told.len(), 2, "the card, then the marker: {told:?}");
    assert_eq!(r.pushed(1).await, ["needs_you"]);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── failures reach a person ──────────────────────────────────────────────────

// A failed task used to reach Telegram only: a phone left alone never heard that the crew stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_task_tells_telegram_and_pushes() {
    let r = Rig::new(failing_agent).await;
    let id = create_crewmate(&r.client, "Ana").await;
    let task = r.task(&id).await;
    let failed = wait_task_state(&r.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    let error = failed["error"].as_str().unwrap().to_string();

    assert_eq!(
        r.telegram_has("failed").await,
        format!("Ana: failed: {error}")
    );
    assert_eq!(r.pushed(1).await, ["task_failed"]);
    assert_eq!(
        r.pushes.lock()[0],
        json!({"kind": "task_failed", "token": "fcm-691", "grant": "g-691"})
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// Ten failures of one automation inside a minute: the first is told as it happens, and one message with the count
// follows when the minute ends. The injected clock is the only time in the test.
#[tokio::test(flavor = "multi_thread")]
async fn ten_failures_of_one_trigger_in_a_minute_send_one_message_with_a_count() {
    let r = Rig::new(failing_agent).await;
    let id = create_crewmate(&r.client, "Nightly").await;
    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [interval("iv")]}),
        )
        .await
        .unwrap();
    let t0 = crate::crew::now_s();
    for k in 1..=10u64 {
        // The gate reads the minute a start is due on; the notifier reads its own clock, five seconds a failure.
        r.set_clock(NOON + 5 * k);
        tick_schedule(&r.hub, t0 + 60 * k);
        let (hub, crewmate) = (r.hub.clone(), id.clone());
        wait_for(&format!("failure {k}"), move || {
            let tasks = hub.crew.store.read_tasks(&crewmate, 50);
            (tasks
                .iter()
                .filter(|t| t.state == crate::crew::store::TaskState::Failed)
                .count()
                == k as usize)
                .then_some(())
        })
        .await;
    }
    // The ninth and the tenth are counted before the minute is looked at (a task is stored as failed a moment
    // before it is reported).
    let hub = r.hub.clone();
    wait_for("nine failures counted", move || {
        (hub.crew.notifier.waiting().0 == 9).then_some(())
    })
    .await;
    let first = r.telegram_has("failed").await;
    assert!(
        first.starts_with("Nightly: failed: agent exited"),
        "{first}"
    );
    assert_eq!(
        r.sent.lock().len(),
        1,
        "told at once, once: {:?}",
        r.sent.lock()
    );

    // The minute that opened with the first failure ends (it opened at whatever the clock read when failure 1 was
    // reported, between NOON+5 and NOON+50: a clock far past all of them ends it).
    r.set_clock(NOON + 200);
    notify::sweep(&r.hub);
    assert_eq!(
        r.telegram_has("failed 10 times").await,
        "Nightly: failed 10 times in the last minute"
    );
    let told = r.settled().await;
    assert_eq!(
        told.iter().filter(|m| m.contains("failed")).count(),
        2,
        "the first failure and the count, nothing else: {told:?}"
    );
    assert_eq!(r.pushed(2).await, ["task_failed", "task_failed"]);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── quiet hours ──────────────────────────────────────────────────────────────

// Done is held through the night and told once at 07:00; a card in the middle of the night is told at once.
#[tokio::test(flavor = "multi_thread")]
async fn quiet_hours_hold_done_until_they_end_and_never_hold_needs_you() {
    let r = Rig::new(|flag| {
        format!(
            "if [ -e \"{}\" ]; then\n{}\nfi\n{}",
            flag.display(),
            Hooks::new().done(&choose_reply()).script(),
            Hooks::new().done("ok").script()
        )
    })
    .await;
    r.policy(json!({"quiet_hours": {"from": "22:00", "to": "07:00"}}))
        .await;
    // 23:00 UTC.
    r.set_clock(NOON + 11 * HOUR);

    let ana = create_crewmate(&r.client, "Ana").await;
    let task = r.task(&ana).await;
    wait_task_state(&r.client, &ana, &task, "done", atlas_core::scaling::HANG).await;
    let hub = r.hub.clone();
    wait_for("the done report held", move || {
        (hub.crew.notifier.waiting().1 == 1).then_some(())
    })
    .await;

    std::fs::write(&r.flag, "").unwrap();
    let bia = create_crewmate(&r.client, "Bia").await;
    let task = r.task(&bia).await;
    wait_task_state(
        &r.client,
        &bia,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    r.telegram_has("Which target?").await;
    assert_eq!(r.pushed(1).await, ["needs_you"]);
    assert_eq!(
        r.sent.lock().len(),
        1,
        "the card was told in the middle of the night, the done was not: {:?}",
        r.sent.lock()
    );

    // 07:00 the next morning: the hours are over.
    r.set_clock(NOON + 19 * HOUR);
    notify::sweep(&r.hub);
    assert_eq!(r.telegram_has("Ana: done").await, "Ana: done\n\nok");
    let told = r.settled().await;
    assert_eq!(
        told.iter().filter(|m| m.contains("Ana: done")).count(),
        1,
        "{told:?}"
    );
    assert_eq!(r.pushed(2).await, ["needs_you", "task_done"]);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── a quiet run ──────────────────────────────────────────────────────────────

// The quiet end goes through the same path and reaches nobody: the next report proves nothing else was on its way.
#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_run_sends_nothing() {
    let reply = "Nothing to report.\nATLAS_ACTION: {\"kind\":\"quiet\"}";
    let r = Rig::new(|_| Hooks::new().done(reply).script()).await;
    let id = create_crewmate(&r.client, "Calm").await;
    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [json!({"id": "iv", "kind": {"type": "interval", "every_secs": 60},
                "enabled": true, "prompt": "run iv", "quiet_ok": true})]}),
        )
        .await
        .unwrap();
    tick_schedule(&r.hub, crate::crew::now_s() + 60);
    let hub = r.hub.clone();
    let crewmate = id.clone();
    wait_for("the quiet task", move || {
        hub.crew
            .store
            .read_tasks(&crewmate, 5)
            .into_iter()
            .find(|t| t.outcome.is_some())
    })
    .await;

    let told = r.settled().await;
    assert_eq!(told.len(), 1, "only the marker: {told:?}");
    assert!(r.pushes.lock().is_empty(), "{:?}", r.pushes.lock());
    r.client.call("shutdown", json!({})).await.ok();
}

// ── the privacy of a push ────────────────────────────────────────────────────

// Whatever a report says, a push says its kind and nothing else: no title, no prompt, no reply, no question, no pane,
// for every category that can push. (A report of the quiet category pushes nothing at all.)
#[tokio::test(flavor = "multi_thread")]
async fn a_push_carries_its_kind_and_nothing_else_for_every_category() {
    let r = Rig::new(|_| Hooks::new().script()).await;
    // A digest reaches Telegram only unless the policy says push too: the policy is what makes the kind reachable.
    r.policy(json!({"channels": {"digest": ["telegram", "push"]}}))
        .await;
    let secret = "SECRET-TEXT-NEVER-PUSHED";
    let outcome = Body::Outcome {
        result: Some(secret.into()),
        error: Some(secret.into()),
        ended: None,
        read_only: None,
    };
    let cards = [
        (Category::Done, "task_done", outcome.clone()),
        (Category::Failed, "task_failed", outcome),
        (
            Category::NeedsYou,
            "needs_you",
            Body::Ask {
                question: secret.into(),
            },
        ),
        (Category::Budget, "budget", Body::None),
        (Category::Digest, "digest", Body::None),
    ];
    for (n, (category, kind, body)) in cards.iter().enumerate() {
        // A crewmate of its own for each: one kind of one crewmate pushes at most every 30 seconds.
        let crewmate = format!("c{n}");
        notify::notify(
            &r.hub,
            Report {
                category: *category,
                addressed: None,
                task_id: format!("secret-task-{secret}"),
                crewmate_id: crewmate.clone(),
                crewmate: secret.into(),
                title: secret.into(),
                decision_required: matches!(category, Category::NeedsYou),
                key: format!("{crewmate}:{secret}"),
                body: body.clone(),
            },
        );
        let kinds = r.pushed(n + 1).await;
        assert_eq!(kinds[n], *kind);
    }
    // The quiet one: nothing, proven by the marker.
    notify::notify(
        &r.hub,
        Report {
            category: Category::Quiet,
            addressed: None,
            task_id: String::new(),
            crewmate_id: "cq".into(),
            crewmate: secret.into(),
            title: secret.into(),
            decision_required: false,
            key: "cq".into(),
            body: Body::None,
        },
    );
    let told = r.settled().await;
    assert!(
        !told.iter().any(|m| m.contains("cq")),
        "a quiet report sent a message: {told:?}"
    );
    // Telegram and push leave independently: the marker's push may still be on its way when its message is here.
    r.pushed(6).await;
    let pushes = r.pushes.lock().clone();
    // The five, and the marker (a digest, which this policy pushes too); the quiet report added none.
    assert_eq!(pushes.len(), 6, "{pushes:?}");
    assert_eq!(pushes[5]["kind"], "digest");
    for (body, (_, kind, _)) in pushes.iter().zip(&cards) {
        assert_eq!(
            body,
            &json!({"kind": kind, "token": "fcm-691", "grant": "g-691"}),
            "{body}"
        );
        assert!(!body.to_string().contains("SECRET"), "{body}");
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// ── the policy commands ──────────────────────────────────────────────────────

// `crew_policy_set` takes the section, checks it as a whole, keeps it while rules change, and `{}` brings the
// defaults back; `crew_policy_get` reads it.
#[tokio::test(flavor = "multi_thread")]
async fn the_notify_section_is_set_read_and_checked_through_the_policy_commands() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = super::fixture::daemon(&dir).await;
    let file = dir.join("crew/policy/crew.json");

    let got = client.call("crew_policy_get", json!({})).await.unwrap();
    assert_eq!(got["notify"], json!({}), "no section: the defaults");

    let section = json!({"channels": {"done": ["push"]}, "window_min": 2,
                         "quiet_hours": {"from": "22:00", "to": "07:00", "tz": "America/Sao_Paulo"}});
    let set = client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [], "notify": section}),
        )
        .await
        .unwrap();
    assert_eq!(set["notify"], section, "{set}");
    let on_disk: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(on_disk["notify"], section);
    assert_eq!(
        client.call("crew_policy_get", json!({})).await.unwrap()["notify"],
        section
    );

    // Editing the rules leaves the section alone.
    let rule = json!({"id": "no-rm", "match": {"argv_prefix": ["rm"]}, "effect": "deny"});
    let kept = client
        .call("crew_policy_set", json!({"scope": "crew", "rules": [rule]}))
        .await
        .unwrap();
    assert_eq!(kept["notify"], section);
    assert_eq!(kept["rules"].as_array().unwrap().len(), 1);

    // Nothing is written for a section that does not check, whatever else the call says.
    for (bad, why) in [
        (json!({"channels": {"needs_you": []}}), "a stuck crew"),
        (
            json!({"quiet_hours": {"from": "25:00", "to": "07:00"}}),
            "HH:MM",
        ),
        (
            json!({"quiet_hours": {"from": "22:00", "to": "07:00", "hold": ["needs_you"]}}),
            "is never held",
        ),
        (json!({"colour": "red"}), "unknown field"),
    ] {
        let e = client
            .call(
                "crew_policy_set",
                json!({"scope": "crew", "rules": [], "notify": bad}),
            )
            .await
            .unwrap_err();
        assert!(format!("{e:#}").contains(why), "{why}: {e:#}");
    }
    let still: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(still["notify"], section, "a refused set changed nothing");

    // Only the crew's file carries it.
    let e = client
        .call(
            "crew_policy_set",
            json!({"scope": "project", "id": "github.com/o/r", "rules": [], "notify": {}}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("only the crew's policy"), "{e:#}");

    // `{}` is the defaults again: the section leaves the file.
    let reset = client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [rule], "notify": {}}),
        )
        .await
        .unwrap();
    assert_eq!(reset["notify"], json!({}));
    let on_disk: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(on_disk.get("notify").is_none(), "{on_disk}");

    // The change is audited.
    let audit = client
        .call("crew_audit", json!({"kind": "config_changed"}))
        .await
        .unwrap();
    let changed: Vec<_> = audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["notify_changed"].as_bool())
        .collect();
    assert!(
        changed.contains(&Some(true)) && changed.contains(&Some(false)),
        "{changed:?}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// Someone joining with an invite is news for the owner (#1313): Telegram says who and as what, a phone that is not
// connected gets the `member_joined` kind and no name, and the policy decides like for every other category.
#[tokio::test(flavor = "multi_thread")]
async fn someone_joining_with_an_invite_tells_the_owner_by_the_policy() {
    use crate::crew::members::invites::{Join, redeem};
    let r = Rig::new(|_| "exit 0".to_string()).await;
    for (n, (name, node)) in [("Luan", "node-luan"), ("Bia", "node-bia")]
        .iter()
        .enumerate()
    {
        let made = r
            .client
            .call("invite_create", json!({"role": "operator"}))
            .await
            .unwrap();
        let join = Join {
            token: made["token"].as_str().unwrap(),
            name,
            device: "Atlas Desktop",
            kind: Some("desktop"),
            github: None,
        };
        redeem(&r.hub, node, join).await.unwrap();
        let told = r.telegram_has(&format!("{name} joined")).await;
        assert!(told.contains("as operator"), "{told}");
        if n == 0 {
            // The push is the kind and nothing else: no name leaves the machine.
            let kinds = r.pushed(1).await;
            assert_eq!(kinds, ["member_joined"]);
            assert!(
                !r.pushes.lock()[0].to_string().contains("Luan"),
                "{:?}",
                r.pushes.lock()
            );
            // The owner turns the push off for this category: the next one is Telegram only.
            r.policy(json!({"channels": {"people": ["telegram"]}}))
                .await;
        }
    }
    let _ = r.settled().await;
    assert_eq!(r.pushes.lock().len(), 1, "{:?}", r.pushes.lock());
}

// #1267: an account past 90% of a plan window is told once per account and window: not again at the next read, and not
// again after a restart, when the notifier remembers nothing and only what hostd wrote down does.
#[tokio::test(flavor = "multi_thread")]
async fn a_plan_window_past_ninety_percent_is_told_once_also_after_a_restart() {
    let mut r = Rig::new(|flag| {
        format!(
            "if [ \"$1 $2 $3\" = \"-p --input-format stream-json\" ]; then read -r line; cat \"{}\"; exit 0; fi",
            flag.with_file_name("usage").display()
        )
    })
    .await;
    let usage = include_str!("../plan_usage/testdata/claude-2.1.340.jsonl")
        .replace("\"utilization\":85", "\"utilization\":92");
    std::fs::write(r.flag.with_file_name("usage"), usage).unwrap();
    let _path = crate::crew::engine_login::TestPath::set(r.flag.with_file_name("bin"));
    let plan_clock = Arc::new(AtomicU64::new(crate::crew::now_s()));
    crate::crew::budget::TEST_CLOCK.set(Some(plan_clock.clone()));
    r.client
        .call(
            "crewmate_create",
            json!({"name": "Ana", "role": "r", "agent": "claude", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap();
    let told = |m: &[String]| m.iter().filter(|m| m.contains("92%")).count();

    r.client.call("crew_plan_usage", json!({})).await.unwrap();
    r.telegram_has("92%").await;
    plan_clock.fetch_add(61, Ordering::SeqCst);
    r.client
        .call("crew_plan_usage", json!({"refresh": true}))
        .await
        .unwrap();
    assert_eq!(told(&r.settled().await), 1);

    stop_daemon(&r.client, &r.dir).await;
    r.client = daemon_with_telegram(&r.dir, &r.api).await;
    r.hub = hub_of(&r.dir).await;
    plan_clock.fetch_add(61, Ordering::SeqCst);
    r.client.call("crew_plan_usage", json!({})).await.unwrap();
    let after = r.settled().await;
    assert_eq!(told(&after), 1, "{after:?}");
    crate::crew::budget::TEST_CLOCK.set(None);
}

// #1245: a headless turn running through an upgrade is ended by the old hostd and resumed by the new one. Neither tells
// the owner it failed: no Telegram message, no push, no failed task on a client (what the desktop notifies from).
#[tokio::test(flavor = "multi_thread")]
async fn an_upgrade_under_a_running_task_raises_no_failure_notice() {
    let rig = Rig::new(|_| "exit 0".into()).await;
    // The engine's first turn stays running; the one after the upgrade answers.
    let bin = fake_agent(
        rig.dir.parent().unwrap(),
        "claude-engine",
        &format!(
            "if [ -e {f} ]; then printf '{{\"type\":\"result\",\"session_id\":\"s\",\"result\":\"resumed once\",\"is_error\":false}}\\n'; exit 0; fi\ntouch {f}; exec sleep 600",
            f = rig.flag.display()
        ),
    );
    crate::crew::engine::set_test_engine_bin(Some(&bin.to_string_lossy()));
    // A headless engine: its turn is what an upgrade ends and resumes (a terminal agent moves with its pty,
    // `crew_upgrade.rs`).
    let id = rig
        .client
        .call(
            "crewmate_create",
            json!({"name": "Worker", "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut before = rig.client.events();
    let task = rig.task(&id).await;
    wait_for("the turn to run", || rig.flag.exists().then_some(())).await;

    crate::crew::runner::handoff::end_turns(&rig.hub).await;
    rig.client.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let new = daemon_with_telegram(&rig.dir, &rig.api).await;
    let mut after = new.events();
    let done = wait_task_state(&new, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "resumed once", "{done}");
    assert_eq!(done["resumed"], true, "{done}");
    rig.telegram_has("resumed once").await;

    let sent = rig.sent.lock().clone();
    assert!(
        sent.iter().all(|m| !m.to_lowercase().contains("fail")),
        "{sent:?}"
    );
    let kinds: Vec<String> = rig
        .pushes
        .lock()
        .iter()
        .map(|p| p["kind"].as_str().unwrap_or("?").to_string())
        .collect();
    assert!(kinds.iter().all(|k| !k.contains("fail")), "{kinds:?}");
    for events in [&mut before, &mut after] {
        while let Ok(e) = events.try_recv() {
            assert_ne!(e["task"]["state"], "failed", "{e}");
        }
    }
    crate::crew::engine::set_test_engine_bin(None);
    new.call("shutdown", json!({})).await.ok();
}
