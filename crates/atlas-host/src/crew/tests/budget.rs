//! Budgets that stop work (#692, W3), through a real hostd and fake engines. A day, and the wall time of a task, run on
//! a clock each test moves by hand (`budget::TEST_CLOCK`); nothing waits for time to pass, and a check that something
//! did not happen waits for a later message that proves it would have arrived.
//!
//! The engines are the real engine modules fed by fake CLIs. What an engine prints is a RECORDED sample where the usage
//! matters (`engine/testdata/omp.jsonl`, real `omp --mode rpc` output, replayed by a fake `omp`), and a one-line
//! `result` for the tests that only need a turn to end.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::attachments::{daemon_with_telegram, fake_telegram, wait_for};
use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, stop_daemon, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::crew::budget::{self, Day};
use crate::crew::notify::{self, Body, Category, Report};
use crate::crew::store::{CrewStore, Task, TaskState, UsageRecord};
use crate::crew::triggers::tick_schedule;
use crate::server::Hub;

const OMP_STREAM: &str = include_str!("../engine/testdata/omp.jsonl");
/// What that recorded omp turn used: two model calls, 4 + 2 input and 83 + 17 output tokens.
const OMP_TOKENS: u64 = 4 + 2 + 83 + 17;

const OK_RESULT: &str =
    "printf '{\"type\":\"result\",\"session_id\":\"s\",\"result\":\"ok\",\"is_error\":false}\\n'";

/// What the fake engine of a test is.
enum Engine {
    /// `TEST_ENGINE_BIN`: the engine module is skipped, the script's stdout is the reply.
    Fake(PathBuf),
    /// `TEST_ENGINE_PROGRAM`: the real module of `kind` runs, `bin` is its CLI.
    Program(&'static str, PathBuf),
    /// Crewmates here run their agent in a terminal (`TEST_AGENT_BIN`).
    Terminal(PathBuf),
}

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
    client: HostClient,
    hub: Arc<Hub>,
    /// The budget clock, unix seconds.
    clock: Arc<AtomicU64>,
    /// Every Telegram message text, in the order the fake Bot API got them.
    sent: Arc<Mutex<Vec<String>>>,
}

impl Rig {
    /// A hostd with Telegram and `engine(tmp)` as its engine, at noon UTC of today: a fresh day for every test, and
    /// far enough from either midnight that a test moving the clock by hours stays inside it (a test that wants the
    /// next day says so with [`Rig::at`] or [`Rig::advance`]).
    async fn new(engine: impl FnOnce(&Path) -> Engine) -> Self {
        Self::at(
            Day::of(crate::crew::now_s(), None).start + 12 * 3600,
            engine,
        )
        .await
    }

    async fn at(now: u64, engine: impl FnOnce(&Path) -> Engine) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        match engine(tmp.path()) {
            Engine::Fake(p) => crate::crew::engine::set_test_engine_bin(Some(&p.to_string_lossy())),
            Engine::Program(kind, p) => crate::crew::engine::TEST_ENGINE_PROGRAM
                .set(Some((kind.to_string(), p.to_string_lossy().into_owned()))),
            Engine::Terminal(p) => use_agent_bin(&p),
        }
        let clock = Arc::new(AtomicU64::new(now));
        budget::TEST_CLOCK.set(Some(clock.clone()));
        let (api, _paths, sent) = fake_telegram(json!([]), vec![], 0).await;
        let client = daemon_with_telegram(&dir, &api).await;
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _tmp: tmp,
            client,
            hub,
            clock,
            sent,
        }
    }

    fn advance(&self, secs: u64) {
        self.clock.fetch_add(secs, Ordering::SeqCst);
    }

    /// A crewmate on the engine `kind` (the headless engine of that name), named after it.
    async fn engine_crewmate(&self, kind: &str) -> String {
        self.client
            .call(
                "crewmate_create",
                json!({"name": "Ana", "role": "r", "agent": kind, "approval": "auto", "engine": {"kind": kind}}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Limits for the crewmate `id`.
    async fn limit(&self, id: &str, budget: Value) {
        self.set("crewmate", Some(id), budget).await;
    }

    /// Limits for the whole crew.
    async fn limit_crew(&self, budget: Value) {
        self.set("crew", None, budget).await;
    }

    async fn set(&self, scope: &str, id: Option<&str>, budget: Value) {
        self.client
            .call(
                "crew_policy_set",
                json!({"scope": scope, "id": id, "budget": budget}),
            )
            .await
            .unwrap_or_else(|e| panic!("crew_policy_set {budget}: {e:#}"));
    }

    async fn task(&self, id: &str) -> String {
        self.client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "go", "source": "test"}),
            )
            .await
            .unwrap()["task"]["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn done(&self, id: &str, task: &str) -> Value {
        wait_task_state(&self.client, id, task, "done", atlas_core::scaling::HANG).await
    }

    async fn parked(&self, id: &str, task: &str) -> Value {
        wait_task_state(
            &self.client,
            id,
            task,
            "waiting_action",
            atlas_core::scaling::HANG,
        )
        .await
    }

    async fn answer(&self, id: &str, task: &str, value: &str) -> Result<Value, String> {
        self.client
            .call(
                "crewmate_action_answer",
                json!({"id": id, "task": task, "value": value}),
            )
            .await
            .map_err(|e| format!("{e:#}"))
    }

    async fn crewmate(&self, id: &str) -> Value {
        let v = self.client.call("crewmate_list", json!({})).await.unwrap();
        v["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .cloned()
            .expect("the crewmate is listed")
    }

    async fn audit(&self, id: &str, kind: &str) -> Vec<Value> {
        let v = self
            .client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": kind, "limit": 50}),
            )
            .await
            .unwrap();
        v["entries"].as_array().cloned().unwrap_or_default()
    }

    fn tmp(&self) -> &Path {
        self._tmp.path()
    }

    /// Wait until the crewmate has `n` tasks; they are returned newest first.
    async fn wait_tasks(&self, id: &str, n: usize) -> Vec<Value> {
        let end = Instant::now() + atlas_core::scaling::HANG;
        loop {
            let tasks = self.tasks(id).await;
            if tasks.len() >= n {
                return tasks;
            }
            assert!(
                Instant::now() < end,
                "only {} of {n} tasks were made",
                tasks.len()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait until the crewmate's audit has an entry of `kind`; a start that was not skipped fails the test with this
    /// message instead of waiting for the runner's timeout.
    async fn wait_audit(&self, id: &str, kind: &str) -> Vec<Value> {
        let end = Instant::now() + atlas_core::scaling::HANG;
        loop {
            let found = self.audit(id, kind).await;
            if !found.is_empty() {
                return found;
            }
            assert!(
                Instant::now() < end,
                "no `{kind}` audit line for {id} (the clock is at {}); did the start go through instead?",
                self.clock.load(Ordering::SeqCst)
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Wait until the task is no longer parked or running, and return it (a final state that `wait_task_state` would
    /// panic on is the answer here).
    async fn ended(&self, id: &str, task: &str) -> Value {
        let end = Instant::now() + atlas_core::scaling::HANG;
        loop {
            let t = self
                .tasks(id)
                .await
                .into_iter()
                .find(|t| t["id"] == task)
                .expect("the task is listed");
            if matches!(t["state"].as_str(), Some("done" | "failed" | "cancelled")) {
                return t;
            }
            assert!(Instant::now() < end, "the task never ended: {t}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn tasks(&self, id: &str) -> Vec<Value> {
        let v = self
            .client
            .call("crewmate_tasks", json!({"id": id, "limit": 50}))
            .await
            .unwrap();
        v["tasks"].as_array().cloned().unwrap_or_default()
    }

    /// Wait until Telegram got the budget notice itself. A notice is sent right after the task parks (or the start is
    /// skipped), from a task of its own, so a later message can reach the fake Bot API first: `told` alone is no proof
    /// that the notice is already there.
    async fn budget_notice(&self) {
        let sent = self.sent.clone();
        wait_for("the budget notice", move || {
            sent.lock()
                .iter()
                .any(|m| m.contains("reached its"))
                .then_some(())
        })
        .await;
    }

    /// Everything Telegram has been told so far, once something later proves nothing earlier is still on its way: a
    /// digest of a crewmate of its own, which must arrive.
    async fn told(&self) -> Vec<String> {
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
        let sent = self.sent.clone();
        wait_for(&format!("the message {marker}"), move || {
            sent.lock().contains(&marker).then_some(())
        })
        .await;
        self.sent.lock().clone()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        budget::TEST_CLOCK.set(None);
        crate::crew::engine::set_test_engine_bin(None);
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        crate::crew::runner::set_test_agent_bin(None);
    }
}

fn ok_engine(tmp: &Path) -> Engine {
    Engine::Fake(fake_agent(tmp, "engine", OK_RESULT))
}

/// A fake `omp` that replays the recorded RPC stream of a turn (it reads the prompt first, as omp does).
fn omp_replay(tmp: &Path) -> Engine {
    let stream = tmp.join("omp.jsonl");
    std::fs::write(&stream, OMP_STREAM).unwrap();
    let bin = fake_agent(
        tmp,
        "omp-replay",
        &format!("read -r _prompt\ncat \"{}\"", stream.display()),
    );
    Engine::Program("omp", bin)
}

fn budget_texts(told: &[String]) -> Vec<&String> {
    told.iter().filter(|m| m.contains("reached")).collect()
}

// ── tasks_per_day: the second task parks, the owner hears once ──────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn the_second_task_of_a_day_parks_on_a_budget_card_and_the_owner_is_told_once() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;

    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let second = r.task(&id).await;
    let t = r.parked(&id, &second).await;

    let a = &t["action"];
    assert_eq!(a["kind"], "budget", "{t}");
    assert_eq!(a["limit"], "tasks_per_day");
    assert_eq!(
        (a["used"].as_f64(), a["max"].as_f64()),
        (Some(1.0), Some(1.0))
    );
    assert_eq!(a["code"], "crew.budget.reached");
    assert!(a["day"].as_str().is_some_and(|d| d.len() == 10), "{a}");
    assert!(a["reason"].as_str().unwrap().contains("tasks_per_day"));
    // Parked on a budget: the run record says what it waits on.
    assert_eq!(
        t["run"]["waiting_on"],
        json!({"kind": "budget", "ref": "tasks_per_day"})
    );
    // The crewmate shows over budget, with what it used.
    let c = r.crewmate(&id).await;
    assert_eq!(c["over_budget"], true, "{c}");
    assert_eq!(c["budget"]["over"], json!(["tasks_per_day"]));
    assert_eq!(c["budget"]["used"]["tasks"], 1);
    assert_eq!(c["budget"]["limits"]["tasks_per_day"], 1);
    // The audit says which limit and how much.
    let reached = r.audit(&id, "budget_reached").await;
    assert_eq!(reached.len(), 1, "{reached:?}");
    assert_eq!(reached[0]["task_id"], second.as_str());
    assert_eq!(reached[0]["limit"], "tasks_per_day");
    assert_eq!(
        (reached[0]["used"].as_f64(), reached[0]["max"].as_f64()),
        (Some(1.0), Some(1.0))
    );
    assert_eq!(reached[0]["parked"], true);

    r.budget_notice().await;
    // Told once, and the card did not also announce itself as a parked card (that would be a second message).
    let told = r.told().await;
    assert_eq!(
        budget_texts(&told),
        [
            "Ana reached its limit of 1 task a day (1 started). New work waits until you raise it for today in Atlas, or until tomorrow."
        ],
        "{told:?}"
    );
    assert_eq!(
        told.len(),
        3,
        "the first task's done, the budget notice and the marker: {told:?}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A limit on the crew binds every crewmate; one on a crewmate can only be stricter.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_can_only_tighten_the_crews_limit() {
    let r = Rig::new(ok_engine).await;
    let strict = r.engine_crewmate("claude").await;
    r.limit_crew(json!({"tasks_per_day": 1})).await;
    // A crewmate's own looser limit changes nothing: the crew's still binds it.
    r.limit(&strict, json!({"tasks_per_day": 5})).await;
    let first = r.task(&strict).await;
    r.done(&strict, &first).await;
    let second = r.task(&strict).await;
    let t = r.parked(&strict, &second).await;
    assert_eq!(t["action"]["max"].as_f64(), Some(1.0), "{t}");
    r.client.call("shutdown", json!({})).await.ok();
}

// ── "raise for today" ───────────────────────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn raising_from_the_card_resumes_the_parked_task_for_the_rest_of_the_day_only() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let second = r.task(&id).await;
    r.parked(&id, &second).await;

    // Only the two answers of the card are answers.
    let bad = r.answer(&id, &second, "maybe").await.unwrap_err();
    assert!(bad.contains("raise") && bad.contains("stop"), "{bad}");

    r.answer(&id, &second, "raise").await.unwrap();
    let done = r.done(&id, &second).await;
    assert!(
        done["run"]["waiting_on"].is_null(),
        "nothing waits any more: {done}"
    );

    // Audited with who raised it, and what the limit allowed before and after.
    let raised = r.audit(&id, "budget_raised").await;
    assert_eq!(raised.len(), 1, "{raised:?}");
    assert_eq!(
        raised[0]["limits"],
        json!([{"limit": "tasks_per_day", "from": 1.0, "to": 2.0}])
    );
    assert_eq!(raised[0]["actor"]["kind"], "person");
    assert_eq!(raised[0]["actor"]["id"], "owner");
    assert!(raised[0]["by"].as_str().is_some_and(|b| !b.is_empty()));

    // One more allowance, not no limit: the next task is held again, at 2.
    let third = r.task(&id).await;
    let t = r.parked(&id, &third).await;
    assert_eq!(
        (t["action"]["used"].as_f64(), t["action"]["max"].as_f64()),
        (Some(2.0), Some(2.0)),
        "{t}"
    );
    let c = r.crewmate(&id).await;
    assert_eq!(c["budget"]["raised"]["tasks"], 1);

    r.budget_notice().await;
    // Told once for the day: the second card of the day (and the third) made no new message.
    let told = r.told().await;
    assert_eq!(budget_texts(&told).len(), 1, "{told:?}");

    // The day ends the raise: tomorrow the limit is 1 again, not 2. The parked task goes on (a raise wakes it; nothing is
    // used up in the new day), and the next one is held at 1.
    r.advance(24 * 3600);
    r.answer(&id, &third, "raise").await.unwrap();
    r.done(&id, &third).await;
    let fourth = r.task(&id).await;
    let t = r.parked(&id, &fourth).await;
    assert_eq!(
        t["action"]["max"].as_f64(),
        Some(1.0),
        "the raise of the day before is gone: {t}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A limit is not a question: Full bypass does not wait to be asked to raise it. The task ends at once, as a stop does.
#[tokio::test(flavor = "multi_thread")]
async fn in_full_bypass_a_limit_stops_the_task_at_once_and_never_parks_it() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.client
        .call("crewmate_set_approval", json!({"id": id, "mode": "full"}))
        .await
        .unwrap();
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let second = r.task(&id).await;

    let t = r.ended(&id, &second).await;
    assert_eq!(t["state"], "cancelled", "{t}");
    assert_eq!(t["error_code"], "crew.budget.stopped", "{t}");
    assert!(t["run"]["waiting_on"].is_null(), "{t}");
    let reached = r.audit(&id, "budget_reached").await;
    assert_eq!(
        (reached[0]["limit"].as_str(), reached[0]["parked"].as_bool()),
        (Some("tasks_per_day"), Some(false)),
        "{reached:?}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_from_the_card_cancels_the_task_with_a_named_reason_and_tells_nobody_it_failed() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let second = r.task(&id).await;
    r.parked(&id, &second).await;

    r.answer(&id, &second, "stop").await.unwrap();
    let t = r.ended(&id, &second).await;
    assert_eq!(t["state"], "cancelled", "{t}");
    assert_eq!(t["error_code"], "crew.budget.stopped");
    assert!(t["run"]["waiting_on"].is_null());
    let told = r.told().await;
    assert!(
        told.iter().all(|m| !m.contains("failed")),
        "an owner's stop is no failure: {told:?}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// ── automatic starts: skipped, with a way to raise ──────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn an_automatic_start_over_budget_is_skipped_audited_and_the_raise_command_lets_it_through() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "nightly", "kind": {"type": "schedule", "cron": "* * * * *"},
                 "enabled": true, "prompt": "nightly"}]}),
        )
        .await
        .unwrap();
    let first = r.task(&id).await;
    r.done(&id, &first).await;

    // Two hours on, still the same UTC day (the rig starts at noon).
    let t0 = r.clock.load(Ordering::SeqCst);
    tick_schedule(&r.hub, t0 + 7200);
    let skipped = r.wait_audit(&id, "trigger_skipped").await;
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(skipped[0]["reason"], "budget");
    assert_eq!(skipped[0]["trigger_id"], "nightly");
    assert_eq!(skipped[0]["limit"], "tasks_per_day");
    assert_eq!(
        (skipped[0]["used"].as_f64(), skipped[0]["max"].as_f64()),
        (Some(1.0), Some(1.0))
    );
    assert_eq!(
        r.tasks(&id).await.len(),
        1,
        "nothing was stored or queued for the skipped start"
    );
    let c = r.crewmate(&id).await;
    assert_eq!(
        c["over_budget"], true,
        "it shows over budget with no card to look at: {c}"
    );
    r.budget_notice().await;
    let told = r.told().await;
    assert_eq!(budget_texts(&told).len(), 1, "told once: {told:?}");

    // "Raise for today" without a card; a repeat of the same command raises nothing more.
    let raised = r
        .client
        .call(
            "crewmate_budget_raise",
            json!({"id": id, "command_id": "raise-1"}),
        )
        .await
        .unwrap();
    assert_eq!(
        raised["raised"],
        json!([{"limit": "tasks_per_day", "from": 1.0, "to": 2.0}])
    );
    let again = r
        .client
        .call(
            "crewmate_budget_raise",
            json!({"id": id, "command_id": "raise-1"}),
        )
        .await
        .unwrap();
    assert_eq!(again["raised"], json!([]), "a repeat does not raise twice");
    assert_eq!(r.audit(&id, "budget_raised").await.len(), 1);

    tick_schedule(&r.hub, t0 + 14_400);
    let tasks = r.wait_tasks(&id, 2).await;
    r.done(&id, tasks[0]["id"].as_str().unwrap()).await;
    assert_eq!(tasks[0]["trigger_id"], "nightly");
    r.client.call("shutdown", json!({})).await.ok();
}

// Incident (#959): the test above ticked two hours past the real clock and, run late in the UTC day, that tick was
// already tomorrow, where the count starts again and the start is rightly not skipped.
#[tokio::test(flavor = "multi_thread")]
async fn an_automatic_start_after_midnight_is_not_held_by_the_day_before() {
    let day = Day::of(crate::crew::now_s(), None);
    let r = Rig::at(day.end - 1800, ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [
                {"id": "nightly", "kind": {"type": "schedule", "cron": "* * * * *"},
                 "enabled": true, "prompt": "nightly"}]}),
        )
        .await
        .unwrap();
    let first = r.task(&id).await;
    r.done(&id, &first).await;

    // Same day: the limit holds the start.
    let t0 = r.clock.load(Ordering::SeqCst);
    tick_schedule(&r.hub, t0 + 600);
    r.wait_audit(&id, "trigger_skipped").await;
    assert_eq!(r.tasks(&id).await.len(), 1);

    // An hour on it is the next day: the count starts again and the same trigger starts a task.
    r.advance(3600);
    tick_schedule(&r.hub, t0 + 3600);
    let tasks = r.wait_tasks(&id, 2).await;
    assert_eq!(tasks[0]["trigger_id"], "nightly");
    r.done(&id, tasks[0]["id"].as_str().unwrap()).await;
    assert_eq!(
        r.audit(&id, "trigger_skipped").await.len(),
        1,
        "only the start before midnight was skipped"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// ── a limit changed in the policy wakes what waited on the old one ───────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_task_parked_on_a_limit_goes_on_when_the_policy_raises_it() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let second = r.task(&id).await;
    r.parked(&id, &second).await;

    r.limit(&id, json!({"tasks_per_day": 3})).await;
    r.done(&id, &second).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// ── the day ends at midnight of the crew's time zone ─────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_day_ends_at_midnight_of_the_crews_time_zone() {
    // Half an hour before midnight in São Paulo, which is 02:30 UTC: UTC's own midnight is hours away either way.
    let day = Day::of(crate::crew::now_s(), Some("America/Sao_Paulo"));
    let r = Rig::at(day.end - 1800, ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit_crew(json!({"tasks_per_day": 1, "tz": "America/Sao_Paulo"}))
        .await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let c = r.crewmate(&id).await;
    assert_eq!(c["budget"]["limits"]["tz"], "America/Sao_Paulo");
    assert_eq!(
        (
            c["budget"]["used"]["tasks"].as_u64(),
            c["over_budget"].as_bool()
        ),
        (Some(1), Some(true))
    );
    let today = c["budget"]["day"].as_str().unwrap().to_string();

    // An hour later it is the next day there (UTC's own midnight is hours away: on UTC's clock it is the same day): the
    // count starts again and the next task runs instead of parking.
    r.advance(3600);
    let c = r.crewmate(&id).await;
    assert_ne!(c["budget"]["day"].as_str().unwrap(), today, "{c}");
    assert_eq!(c["budget"]["used"]["tasks"], 0);
    assert!(c["over_budget"].is_null(), "{c}");
    let next = r.task(&id).await;
    r.done(&id, &next).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// ── tokens and cost, from what the engines print ─────────────────────────────────────────────────────────────

// Incident (#692): omp's turns recorded no tokens at all. Its usage is on the assistant message of each model call
// (`message.usage`), and the parser read a `usage` on the event itself, which omp never prints.
#[tokio::test(flavor = "multi_thread")]
async fn an_omp_turn_records_its_tokens_and_cost_and_the_limit_it_uses_up_holds_the_next_task() {
    let r = Rig::new(omp_replay).await;
    let id = r.engine_crewmate("omp").await;
    r.limit(&id, json!({"tokens_per_day": 50})).await;

    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let usage = r
        .client
        .call("crewmate_usage", json!({"id": id}))
        .await
        .unwrap();
    let records = usage["records"].as_array().unwrap();
    assert_eq!(records.len(), 1, "{usage}");
    assert_eq!(records[0]["input_tokens"], 6);
    assert_eq!(records[0]["output_tokens"], 100);
    assert!(
        records[0]["cost_usd"]
            .as_f64()
            .is_some_and(|c| (c - 0.0922742).abs() < 1e-9),
        "{}",
        records[0]
    );
    assert_eq!(records[0]["model"], "cc/claude-opus-5-5");

    // The turn that used the limit up was not cut short (the task is done) and the owner was told, once.
    let reached = r.audit(&id, "budget_reached").await;
    assert_eq!(reached.len(), 1, "{reached:?}");
    assert_eq!(
        (
            reached[0]["limit"].as_str(),
            reached[0]["used"].as_f64(),
            reached[0]["max"].as_f64(),
            reached[0]["parked"].as_bool()
        ),
        (
            Some("tokens_per_day"),
            Some(OMP_TOKENS as f64),
            Some(50.0),
            Some(false)
        )
    );
    // What comes next is held.
    let second = r.task(&id).await;
    let t = r.parked(&id, &second).await;
    assert_eq!(t["action"]["limit"], "tokens_per_day");
    assert_eq!(
        t["run"]["waiting_on"],
        json!({"kind": "budget", "ref": "tokens_per_day"})
    );
    r.budget_notice().await;
    let told = r.told().await;
    assert_eq!(
        budget_texts(&told),
        [
            "Ana reached its daily token limit (106 of 50 tokens). New work waits until you raise it for today in Atlas, or until tomorrow."
        ],
        "told once, by the turn that used the limit up: {told:?}"
    );
    // A raise gives what is used plus one allowance: 106 + 50, so the turn after it runs, and the one after that waits.
    r.answer(&id, &second, "raise").await.unwrap();
    r.done(&id, &second).await;
    let third = r.task(&id).await;
    let t = r.parked(&id, &third).await;
    assert_eq!(
        (t["action"]["used"].as_f64(), t["action"]["max"].as_f64()),
        (Some(212.0), Some(156.0)),
        "{t}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn usd_per_day_counts_the_cost_an_engine_reports_and_the_list_says_which_engines_do() {
    let r = Rig::new(omp_replay).await;
    let omp = r.engine_crewmate("omp").await;
    r.limit(&omp, json!({"usd_per_day": 0.05})).await;
    let first = r.task(&omp).await;
    r.done(&omp, &first).await;
    let second = r.task(&omp).await;
    let t = r.parked(&omp, &second).await;
    assert_eq!(t["action"]["limit"], "usd_per_day", "{t}");
    assert!(
        t["action"]["used"]
            .as_f64()
            .is_some_and(|u| (u - 0.0922742).abs() < 1e-9)
    );
    assert_eq!(t["action"]["max"].as_f64(), Some(0.05));
    assert_eq!(r.crewmate(&omp).await["budget"]["usd_reported"], true);

    // codex prints tokens and no cost: a dollar limit on it can never stop it, and the list says so.
    let codex = r.engine_crewmate("codex").await;
    r.limit(&codex, json!({"usd_per_day": 1})).await;
    assert_eq!(r.crewmate(&codex).await["budget"]["usd_reported"], false);
    // A crewmate nothing limits has no budget to show.
    let free = r.engine_crewmate("claude").await;
    let c = r.crewmate(&free).await;
    assert!(c["budget"].is_null() && c["over_budget"].is_null(), "{c}");
    r.client.call("shutdown", json!({})).await.ok();
}

// ── wall time ────────────────────────────────────────────────────────────────────────────────────────────────

/// A fake CLI that starts `sleep 600` as a child (only a kill ends it), records the child's pid and waits for it, so
/// killing only the CLI would orphan the `sleep`.
fn hanging(tmp: &Path) -> String {
    format!(
        "sleep 600 &\necho $! > \"{}\"\nwait\nexit 0",
        tmp.join("child.pid").display()
    )
}

async fn recorded_pid(pidfile: &Path) -> u32 {
    let end = Instant::now() + atlas_core::scaling::HANG;
    loop {
        if let Ok(s) = std::fs::read_to_string(pidfile)
            && let Ok(pid) = s.trim().parse::<u32>()
        {
            return pid;
        }
        assert!(
            Instant::now() < end,
            "the fake agent never recorded its child's pid"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `pid` is gone: dead, or a zombie nobody reaped yet.
fn gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => !atlas_core::sys::pid_alive(pid),
    }
}

async fn wait_gone(pid: u32) -> bool {
    let end = Instant::now() + atlas_core::scaling::HANG;
    while Instant::now() < end {
        if gone(pid) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    gone(pid)
}

fn claude_hanging(tmp: &Path) -> Engine {
    Engine::Program("claude", fake_agent(tmp, "claude-hang", &hanging(tmp)))
}

// A task that runs past `wall_minutes_per_task` is stopped: the agent's process tree is killed (the child it started
// too), and the task ends failed with a name a client words itself and the limit it ran under.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_over_its_wall_time_is_stopped_with_its_process_tree_and_a_named_error() {
    let r = Rig::new(claude_hanging).await;
    let id = r.engine_crewmate("claude").await;
    r.limit_crew(json!({"wall_minutes_per_task": 1})).await;
    let task = r.task(&id).await;
    wait_task_state(&r.client, &id, &task, "running", atlas_core::scaling::HANG).await;
    let child = recorded_pid(&r.tmp().join("child.pid")).await;
    assert!(!gone(child), "the agent's child should be running");

    // Under the limit nothing happens; at it the agent is killed.
    r.advance(61);
    let failed = wait_task_state(&r.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    assert_eq!(failed["error_code"], "crew.budget.wall_time", "{failed}");
    assert_eq!(failed["ended_because"]["class"], "wall_time", "{failed}");
    assert_eq!(failed["ended_because"]["detail"], "1", "{failed}");
    assert_eq!(
        failed["error"], "Stopped: the task ran for its limit of 1 minute (wall_minutes_per_task).",
        "{failed}"
    );
    assert_eq!(
        failed["run"]["budget"]["wall_minutes"], 1,
        "the record says what it ran under"
    );
    assert!(
        wait_gone(child).await,
        "the stop left the agent's child {child} running"
    );
    let reached = r.audit(&id, "budget_reached").await;
    assert_eq!(reached.len(), 1, "{reached:?}");
    assert_eq!(
        (
            reached[0]["task_id"].as_str(),
            reached[0]["limit"].as_str(),
            reached[0]["used"].as_u64(),
            reached[0]["max"].as_u64()
        ),
        (
            Some(task.as_str()),
            Some("wall_minutes_per_task"),
            Some(1),
            Some(1)
        )
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// The same limit on a crewmate whose agent runs in a terminal: the pane's own session is ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_task_over_its_wall_time_is_stopped_too() {
    let r = Rig::new(|tmp| Engine::Terminal(fake_agent(tmp, "claude", &hanging(tmp)))).await;
    let id = create_crewmate(&r.client, "Ana").await;
    r.limit(&id, json!({"wall_minutes_per_task": 1})).await;
    let task = r.task(&id).await;
    wait_task_state(&r.client, &id, &task, "running", atlas_core::scaling::HANG).await;
    let child = recorded_pid(&r.tmp().join("child.pid")).await;
    r.advance(61);
    let failed = wait_task_state(&r.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    assert_eq!(failed["error_code"], "crew.budget.wall_time", "{failed}");
    assert!(
        wait_gone(child).await,
        "the stop left the agent's child {child} running"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// Incident (PR #981, Linux CI): the terminal agent's guard was created after the agent, so a clock that moved past the
// limit between the spawn and the guard (a loaded runner; here a pause the runner takes after the spawn) was the
// guard's own start: it never saw the limit pass, and the task ran on past it.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_task_whose_limit_passes_while_its_agent_starts_is_still_stopped() {
    let r = Rig::new(|tmp| Engine::Terminal(fake_agent(tmp, "claude", &hanging(tmp)))).await;
    let id = create_crewmate(&r.client, "Ana").await;
    r.limit(&id, json!({"wall_minutes_per_task": 1})).await;
    *crate::crew::runner::TEST_PAUSE_AFTER_SPAWN.lock() = Some(Duration::from_secs(2));
    let task = r.task(&id).await;
    wait_task_state(&r.client, &id, &task, "running", atlas_core::scaling::HANG).await;
    let child = recorded_pid(&r.tmp().join("child.pid")).await;
    r.advance(61);
    let failed = wait_task_state(&r.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    *crate::crew::runner::TEST_PAUSE_AFTER_SPAWN.lock() = None;
    assert_eq!(failed["error_code"], "crew.budget.wall_time", "{failed}");
    assert!(
        wait_gone(child).await,
        "the stop left the agent's child {child} running"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// Time a task spends parked on a card for a person is not run time: a task that waited ten minutes for an answer is
// stopped one minute after it runs again, not at once.
#[tokio::test(flavor = "multi_thread")]
async fn the_time_a_task_waits_for_an_answer_is_not_run_time() {
    let r = Rig::new(|tmp| {
        let flag = tmp.join("asked");
        let reply = r#"{"type":"result","session_id":"s","is_error":false,"result":"Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"a\",\"b\"]}"}"#;
        let script = format!(
            "if [ -e \"{flag}\" ]; then\n{}\nfi\ntouch \"{flag}\"\ncat <<'EOF'\n{reply}\nEOF",
            hanging(tmp),
            flag = flag.display()
        );
        Engine::Program("claude", fake_agent(tmp, "claude-ask", &script))
    })
    .await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"wall_minutes_per_task": 1})).await;
    let task = r.task(&id).await;
    let t = r.parked(&id, &task).await;
    assert_eq!(t["action"]["kind"], "choose");

    r.advance(600);
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "a"}),
        )
        .await
        .unwrap();
    // It runs again (the second run hangs) and has run for no time yet.
    recorded_pid(&r.tmp().join("child.pid")).await;
    r.advance(59);
    r.advance(2);
    let failed = wait_task_state(&r.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    assert_eq!(failed["error_code"], "crew.budget.wall_time", "{failed}");
    let reached = r.audit(&id, "budget_reached").await;
    assert_eq!(
        reached[0]["used"].as_u64(),
        Some(1),
        "the ten minutes on the card did not count: {reached:?}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// ── terminal agents ──────────────────────────────────────────────────────────────────────────────────────────

// A terminal agent records no usage: tokens and cost never stop it, tasks per day does.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_agent_is_held_by_tasks_per_day_and_never_by_tokens_or_cost() {
    let r = Rig::new(|tmp| {
        Engine::Terminal(fake_agent(tmp, "claude", &Hooks::new().done("ok").script()))
    })
    .await;
    let id = create_crewmate(&r.client, "Ana").await;
    r.limit(
        &id,
        json!({"tokens_per_day": 1, "usd_per_day": 0.01, "tasks_per_day": 1}),
    )
    .await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let c = r.crewmate(&id).await;
    assert_eq!(c["budget"]["used"]["tokens"], 0, "{c}");
    assert_eq!(
        c["budget"]["usd_reported"], false,
        "a terminal agent reports no cost"
    );
    let second = r.task(&id).await;
    let t = r.parked(&id, &second).await;
    assert_eq!(t["action"]["limit"], "tasks_per_day", "{t}");
    r.client.call("shutdown", json!({})).await.ok();
}

// ── what the policy file accepts ─────────────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn the_budget_section_is_checked_scoped_kept_with_the_rules_and_audited() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    let set = |args: Value| {
        let client = r.client.clone();
        async move {
            client
                .call("crew_policy_set", args)
                .await
                .map_err(|e| format!("{e:#}"))
        }
    };

    let zero = set(json!({"scope": "crew", "budget": {"tasks_per_day": 0}}))
        .await
        .unwrap_err();
    assert!(
        zero.contains("budget") && zero.contains("tasks_per_day"),
        "{zero}"
    );
    let typo = set(json!({"scope": "crew", "budget": {"token_per_day": 5}}))
        .await
        .unwrap_err();
    assert!(
        typo.contains("budget") && typo.contains("token_per_day"),
        "{typo}"
    );
    let project =
        set(json!({"scope": "project", "id": "github.com/o/r", "budget": {"tasks_per_day": 1}}))
            .await
            .unwrap_err();
    assert!(project.contains("budget"), "{project}");
    let tz = set(json!({"scope": "crewmate", "id": id, "budget": {"tz": "UTC"}}))
        .await
        .unwrap_err();
    assert!(tz.contains("tz"), "the day is the crew's: {tz}");

    // Rules survive a budget-only write, and the audit names what changed.
    set(json!({"scope": "crew", "rules": [{"id": "no-deploy", "effect": "deny", "match": {"command_words": ["deploy"]}}]}))
        .await
        .unwrap();
    let got =
        set(json!({"scope": "crew", "budget": {"usd_per_day": 5, "tz": "America/Sao_Paulo"}}))
            .await
            .unwrap();
    assert_eq!(
        got["budget"],
        json!({"usd_per_day": 5.0, "tz": "America/Sao_Paulo"})
    );
    assert_eq!(got["rules"].as_array().unwrap().len(), 1, "{got}");
    let changed = r
        .client
        .call("crew_audit", json!({"kind": "config_changed", "limit": 10}))
        .await
        .unwrap();
    let entry = changed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["budget_changed"] == true)
        .expect("a config_changed line that says the budget changed");
    assert_eq!(
        entry["budget"],
        json!({"usd_per_day": 5.0, "tz": "America/Sao_Paulo"})
    );
    assert!(entry["actor"].is_object() && entry["by"].is_string());

    // `{}` takes the limits off; reading says so.
    let cleared = set(json!({"scope": "crew", "budget": {}})).await.unwrap();
    assert_eq!(cleared["budget"], json!({}));
    let read = r
        .client
        .call("crew_policy_get", json!({"scope": "crew"}))
        .await
        .unwrap();
    assert_eq!(read["budget"], json!({}));
    r.client.call("shutdown", json!({})).await.ok();
}

// ── rebuilt from the files ───────────────────────────────────────────────────────────────────────────────────

// The counters are not kept in memory only: a restarted hostd finds today's tokens in `usage.jsonl` and today's tasks
// in the task log, and a raise (a file of its own) is still there.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_rebuilds_the_days_counters_from_the_usage_and_task_files() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    crate::crew::engine::set_test_engine_bin(Some(
        &fake_agent(tmp.path(), "engine", OK_RESULT).to_string_lossy(),
    ));
    let client = daemon(&dir).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Ana", "role": "r", "agent": "claude", "approval": "auto", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    client
        .call(
            "crew_policy_set",
            json!({"scope": "crewmate", "id": id, "budget": {"tokens_per_day": 100, "tasks_per_day": 2}}),
        )
        .await
        .unwrap();
    stop_daemon(client, &dir).await;

    // What the dead daemon left: 110 tokens of today, and two tasks that started today.
    let store = CrewStore::new(&dir);
    let now = crate::crew::now_s();
    store
        .append_usage(
            &id,
            "claude",
            now,
            &UsageRecord {
                model: None,
                input_tokens: Some(90),
                output_tokens: Some(20),
                cache_read: Some(5000),
                cache_write: None,
                cost_usd: None,
                duration_ms: None,
            },
        )
        .unwrap();
    // Yesterday's usage is not today's.
    store
        .append_usage(
            &id,
            "claude",
            now - 2 * 86_400,
            &UsageRecord {
                model: None,
                input_tokens: Some(1_000_000),
                output_tokens: None,
                cache_read: None,
                cache_write: None,
                cost_usd: None,
                duration_ms: None,
            },
        )
        .unwrap();
    for n in 0..2 {
        let mut t = Task::new("test", format!("earlier {n}"));
        t.state = TaskState::Done;
        t.started_at = Some(now);
        t.finished_at = Some(now);
        store.append_task(&id, &t).unwrap();
    }

    let client = daemon(&dir).await;
    let c = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = c["task"]["id"].as_str().unwrap().to_string();
    let t = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    // Tokens are counted as input plus output (cache is not), from today's records only.
    assert_eq!(t["action"]["limit"], "tokens_per_day", "{t}");
    assert_eq!(
        (t["action"]["used"].as_f64(), t["action"]["max"].as_f64()),
        (Some(110.0), Some(100.0))
    );
    // A raise gives every limit that is used up one more allowance: the two tasks that started before the restart were
    // counted too, so the task goes on and the audit shows both.
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "raise"}),
        )
        .await
        .unwrap();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let raised = client
        .call(
            "crewmate_audit",
            json!({"id": id, "kind": "budget_raised", "limit": 10}),
        )
        .await
        .unwrap();
    assert_eq!(
        raised["entries"][0]["limits"],
        json!([
            {"limit": "tokens_per_day", "from": 100.0, "to": 210.0},
            {"limit": "tasks_per_day", "from": 2.0, "to": 4.0},
        ]),
        "{raised}"
    );
    client.call("shutdown", json!({})).await.ok();
    crate::crew::engine::set_test_engine_bin(None);
}

// ── what the clients read ────────────────────────────────────────────────────────────────────────────────────

// Cross-boundary contract: Atlas Desktop and Atlas Mobile read these exact keys of a listed crewmate that is over
// budget and of a task its owner stopped. The fixture is made from what a real hostd answered (a fixed clock, so the
// day is the same every run), never typed by hand: `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::budget`.
#[tokio::test(flavor = "multi_thread")]
async fn the_budget_payloads_the_clients_read_are_real() {
    // 2026-03-02T12:00:00Z.
    let r = Rig::at(1_772_452_800, ok_engine).await;
    let id = r.engine_crewmate("omp").await;
    r.limit_crew(json!({"usd_per_day": 5, "wall_minutes_per_task": 60}))
        .await;
    r.limit(
        &id,
        json!({"tasks_per_day": 1, "tokens_per_day": 2_000_000}),
    )
    .await;
    let first = r.task(&id).await;
    wait_task_state(&r.client, &id, &first, "done", atlas_core::scaling::HANG).await;
    let second = r.task(&id).await;
    r.parked(&id, &second).await;
    let listed = r.crewmate(&id).await;
    r.answer(&id, &second, "stop").await.unwrap();
    let stopped = r.ended(&id, &second).await;

    let fixture = json!({
        "crewmate": {"over_budget": listed["over_budget"], "budget": listed["budget"]},
        "stopped_task": {"state": stopped["state"], "error_code": stopped["error_code"]},
    });
    super::contract::check("crewmate_budget.json", &fixture);
    r.client.call("shutdown", json!({})).await.ok();
}

// ── Telegram ─────────────────────────────────────────────────────────────────────────────────────────────────

impl Rig {
    /// The owner taps `data` under a message of the bot, in the linked chat (42).
    async fn tap(&self, data: &str) {
        self.hub
            .crew
            .telegram
            .handle_update(&json!({"callback_query": {
                "message": {"chat": {"id": 42}, "message_id": 7}, "data": data}}))
            .await;
    }
}

// An owner who lives in Telegram gets the notice; its Raise button must do what the card does in the app: the task
// goes on, and the audit names the chat that raised.
#[tokio::test(flavor = "multi_thread")]
async fn a_tap_on_raise_in_telegram_resumes_the_parked_task_and_the_audit_names_the_chat() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let second = r.task(&id).await;
    r.parked(&id, &second).await;

    r.tap(&format!("b:{second}:r")).await;
    r.done(&id, &second).await;
    let raised = r.audit(&id, "budget_raised").await;
    assert_eq!(raised.len(), 1, "{raised:?}");
    assert_eq!(raised[0]["actor"]["kind"], "person");
    assert_eq!(raised[0]["actor"]["device"], "telegram:42", "{raised:?}");
    assert_eq!(
        raised[0]["limits"],
        json!([{"limit": "tasks_per_day", "from": 1.0, "to": 2.0}])
    );
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tap_on_stop_in_telegram_stops_the_task_and_a_chat_that_is_not_linked_changes_nothing() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    let second = r.task(&id).await;
    r.parked(&id, &second).await;

    // A chat nobody linked cannot spend or stop the crew's work.
    r.hub
        .crew
        .telegram
        .handle_update(&json!({"callback_query": {
            "message": {"chat": {"id": 999}, "message_id": 7}, "data": format!("b:{second}:s")}}))
        .await;
    assert_eq!(r.parked(&id, &second).await["action"]["kind"], "budget");

    r.tap(&format!("b:{second}:s")).await;
    let t = r.ended(&id, &second).await;
    assert_eq!(
        (t["state"].as_str(), t["error_code"].as_str()),
        (Some("cancelled"), Some("crew.budget.stopped"))
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A budget notice that has no task parked (a skipped start) can still be raised from Telegram.
#[tokio::test(flavor = "multi_thread")]
async fn a_tap_on_raise_for_a_crewmate_with_no_parked_task_raises_its_limits() {
    let r = Rig::new(ok_engine).await;
    let id = r.engine_crewmate("claude").await;
    r.limit(&id, json!({"tasks_per_day": 1})).await;
    let first = r.task(&id).await;
    r.done(&id, &first).await;
    r.tap(&format!("c:{id}:r")).await;
    let raised = r.audit(&id, "budget_raised").await;
    assert_eq!(raised[0]["actor"]["device"], "telegram:42", "{raised:?}");
    let second = r.task(&id).await;
    r.done(&id, &second).await;
    r.client.call("shutdown", json!({})).await.ok();
}
