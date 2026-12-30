//! Digests and value reports (R4, #701), through a real hostd: what `crew_value` says of records written the way hostd
//! writes them, what the digest job makes of a period, and what Telegram is told. The data is made through the store's
//! own writers (`append_task`, `append_usage_of_task`); a clock each test moves by hand drives the notifier and the
//! job, so nothing waits for a time to pass.
//!
//! Two of the tests run real turns of a fake `claude` to prove what the engine path records: a task's usage is every
//! turn it took, each usage record names its task, and the seconds a task waited on a card are counted.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::attachments::{daemon_with_telegram, fake_telegram, wait_for};
use super::fixture::{create_crewmate, fake_agent, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::budget;
use crate::crew::digest::{self, config::Files};
use crate::crew::github::{GithubApi, TEST_GITHUB_API};
use crate::crew::notify::{self, Body, Category, Report};
use crate::crew::store::review::{Review, ReviewGate};
use crate::crew::store::{GithubOrigin, Outcome, Task, TaskState, UsageRecord};
use crate::server::Hub;

/// 2026-03-02T12:00:00Z.
const T0: u64 = 1_772_452_800;
const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
/// The window of most tests: the day that ends at `T0 + DAY`.
const SINCE: u64 = T0;
const UNTIL: u64 = T0 + DAY;

struct Rig {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    client: HostClient,
    hub: Arc<Hub>,
    /// Every Telegram message text, in the order the fake Bot API got them.
    sent: Arc<Mutex<Vec<String>>>,
    clock: Arc<AtomicU64>,
}

impl Rig {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let (api, _paths, sent) = fake_telegram(json!([]), vec![], 0).await;
        let clock = Arc::new(AtomicU64::new(T0));
        notify::TEST_CLOCK.set(Some(clock.clone()));
        budget::TEST_CLOCK.set(Some(clock.clone()));
        let client = daemon_with_telegram(&dir, &api).await;
        let hub = hub_of(&dir).await;
        Self {
            _tmp: tmp,
            dir,
            client,
            hub,
            sent,
            clock,
        }
    }

    fn set_clock(&self, s: u64) {
        self.clock.store(s, Ordering::SeqCst);
    }

    async fn crewmate(&self, name: &str) -> String {
        create_crewmate(&self.client, name).await
    }

    /// A task of `crewmate` as the runner leaves it, written through the task log.
    fn put(&self, crewmate: &str, mut t: Task) -> String {
        let id = t.id.clone();
        t.pane = None;
        self.hub.crew.store.append_task(crewmate, &t).unwrap();
        id
    }

    async fn value(&self, since: u64, until: u64) -> Value {
        self.client
            .call(
                "crew_value",
                json!({"since": since, "until": until, "lookup": false}),
            )
            .await
            .unwrap()
    }

    async fn history(&self) -> Vec<Value> {
        self.client
            .call("crew_digest_list", json!({}))
            .await
            .unwrap()["entries"]
            .as_array()
            .cloned()
            .unwrap()
    }

    /// Enable `digests` (a list of entries) at the current clock.
    async fn digests(&self, list: Value) -> Value {
        self.client
            .call("crew_digest_set", json!({"digests": list}))
            .await
            .unwrap()
    }

    /// Everything Telegram has been told so far, once something later proves nothing earlier is still on its way: a
    /// failure report, which no policy of these tests holds.
    async fn told(&self) -> Vec<String> {
        let marker = format!("settled-{}", self.sent.lock().len());
        notify::notify(
            &self.hub,
            Report {
                category: Category::Failed,
                addressed: None,
                task_id: String::new(),
                crewmate_id: marker.clone(),
                crewmate: "Settle".into(),
                title: String::new(),
                decision_required: false,
                key: marker.clone(),
                body: Body::Outcome {
                    result: None,
                    error: Some(marker.clone()),
                    ended: None,
                    read_only: None,
                },
            },
        );
        let sent = self.sent.clone();
        wait_for(&format!("the message {marker}"), move || {
            sent.lock()
                .iter()
                .any(|m| m.contains(&marker))
                .then_some(())
        })
        .await;
        self.sent.lock().clone()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        notify::TEST_CLOCK.set(None);
        budget::TEST_CLOCK.set(None);
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    }
}

/// A task that ended in `state` at `finished`, started at `started`, from `source`.
fn ended(state: TaskState, started: Option<u64>, finished: u64, source: &str) -> Task {
    let mut t = Task::new(source, "PROMPT-TEXT");
    t.state = state;
    t.started_at = started;
    t.finished_at = Some(finished);
    t
}

/// Every key of every object in `v`.
fn keys(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                out.push(k.clone());
                keys(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| keys(x, out)),
        _ => {}
    }
}

fn usage_record(input: u64, output: u64, cost: Option<f64>) -> UsageRecord {
    UsageRecord {
        input_tokens: Some(input),
        output_tokens: Some(output),
        cost_usd: cost,
        ..Default::default()
    }
}

// ── the counts ───────────────────────────────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn counts_match_the_task_log() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    let bia = r.crewmate("Bia").await;
    let at = T0 + 100;
    for source in ["desktop", "trigger", "delegation"] {
        r.put(&ana, ended(TaskState::Done, Some(at - 10), at, source));
    }
    let mut quiet = ended(TaskState::Done, Some(at - 10), at, "trigger");
    quiet.outcome = Some(Outcome::Quiet);
    r.put(&bia, quiet);
    let mut failed = ended(TaskState::Failed, Some(at - 10), at + 5, "trigger");
    failed.error = Some("agent exited (code 1)".into());
    failed.error_code = Some("crew.budget.wall_time".into());
    failed.origin = Some(
        serde_json::from_value::<GithubOrigin>(
            json!({"repo": "o/r", "kind": "mention", "number": 7}),
        )
        .unwrap(),
    );
    r.put(&ana, failed);
    r.put(&bia, ended(TaskState::Failed, None, at + 9, "telegram"));
    r.put(
        &bia,
        ended(TaskState::Cancelled, Some(at), at + 1, "desktop"),
    );
    // Not in the window: finished before it, and still running / parked now.
    r.put(
        &ana,
        ended(TaskState::Done, Some(T0 - 500), T0 - 400, "desktop"),
    );
    let mut running = Task::new("desktop", "p");
    running.state = TaskState::Running;
    running.started_at = Some(at);
    r.put(&bia, running);
    let mut parked = Task::new("desktop", "p");
    parked.state = TaskState::WaitingAction;
    r.put(&bia, parked);

    let v = r.value(SINCE, UNTIL).await;
    let t = &v["tasks"];
    assert_eq!(
        (
            t["done"].as_u64(),
            t["quiet"].as_u64(),
            t["failed"].as_u64(),
            t["cancelled"].as_u64()
        ),
        (Some(3), Some(1), Some(2), Some(1)),
        "{v}"
    );
    assert_eq!(t["now"], json!({"in_progress": 1, "parked": 1}), "{v}");
    assert_eq!(t["by_source"]["delegation"], 1);
    assert_eq!(t["by_source"]["trigger"], 3);
    let failed = t["failed_list"].as_array().unwrap();
    assert_eq!(failed.len(), 2);
    assert_eq!(failed[0]["crewmate"], "Bia", "newest first: {failed:?}");
    assert_eq!(failed[1]["error_code"], "crew.budget.wall_time");
    assert_eq!(failed[1]["url"], "https://github.com/o/r/issues/7");
    // One row per crewmate with something in the window.
    let rows = v["rows"].as_array().unwrap();
    let row = |n: &str| rows.iter().find(|r| r["name"] == n).unwrap().clone();
    assert_eq!(
        (row("Ana")["done"].as_u64(), row("Ana")["failed"].as_u64()),
        (Some(3), Some(1))
    );
    assert_eq!(row("Bia")["quiet"], 1);
    // The window is half open: a task that finished exactly at `until` is the next one's.
    r.put(
        &ana,
        ended(TaskState::Done, Some(UNTIL - 5), UNTIL, "desktop"),
    );
    assert_eq!(r.value(SINCE, UNTIL).await["tasks"]["done"], 3);
    assert_eq!(r.value(SINCE, UNTIL + 1).await["tasks"]["done"], 4);
}

// ── no figure the data does not contain ──────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn absent_data_is_absent_not_zero() {
    let r = Rig::new().await;
    let terminal = r.crewmate("Terminal").await;
    let codex = r.crewmate("Codex").await;
    r.put(&terminal, ended(TaskState::Done, None, T0 + 50, "desktop"));
    // A turn with tokens and no cost (codex), and one with both (another engine).
    let store = &r.hub.crew.store;
    store
        .append_usage_of_task(
            &codex,
            "codex",
            T0 + 60,
            "t1",
            &usage_record(1000, 200, None),
        )
        .unwrap();
    store
        .append_usage_of_task(
            &codex,
            "claude",
            T0 + 70,
            "t2",
            &usage_record(10, 5, Some(0.25)),
        )
        .unwrap();

    let v = r.value(SINCE, UNTIL).await;
    // The terminal crewmate recorded no usage: its row has no spend, not "0 tokens".
    let rows = v["rows"].as_array().unwrap();
    let terminal_row = rows.iter().find(|x| x["name"] == "Terminal").unwrap();
    assert!(terminal_row.get("spend").is_none(), "{terminal_row}");
    // The cost covers the one turn that reported it, and says so.
    assert_eq!(v["spend"]["turns"], 2, "{v}");
    assert_eq!(v["spend"]["usd"], 0.25);
    assert_eq!(v["spend"]["usd_turns"], 1);
    assert_eq!(v["spend"]["tokens"]["input"], 1010);
    // A crew with no usage at all has no spend section.
    let only_terminal = r
        .client
        .call(
            "crew_value",
            json!({"since": SINCE, "until": UNTIL, "scope": "crewmate", "id": terminal, "lookup": false}),
        )
        .await
        .unwrap();
    assert!(only_terminal.get("spend").is_none(), "{only_terminal}");
    // A task with no start time is not in the sums.
    assert_eq!(v["elapsed"]["unknown"], 1, "{v}");
    assert_eq!(v["elapsed"]["tasks"], 0);

    // What the report never claims is named, and is a key nowhere.
    let named: Vec<&str> = v["not_measured"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        named.contains(&"time_saved") && named.contains(&"value_usd"),
        "{v}"
    );
    let mut all = vec![];
    keys(&v, &mut all);
    for n in &named {
        assert!(
            !all.iter().any(|k| k == n),
            "{n} must be named, never reported"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn spend_counts_the_records_of_the_window() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    let s = &r.hub.crew.store;
    s.append_usage_of_task(
        &ana,
        "claude",
        SINCE - 1,
        "a",
        &usage_record(1, 1, Some(1.0)),
    )
    .unwrap();
    s.append_usage_of_task(&ana, "claude", SINCE, "b", &usage_record(10, 10, Some(2.0)))
        .unwrap();
    s.append_usage_of_task(
        &ana,
        "claude",
        UNTIL - 1,
        "c",
        &usage_record(100, 100, Some(4.0)),
    )
    .unwrap();
    s.append_usage_of_task(
        &ana,
        "claude",
        UNTIL,
        "d",
        &usage_record(1000, 1000, Some(8.0)),
    )
    .unwrap();
    let v = r.value(SINCE, UNTIL).await;
    assert_eq!(v["spend"]["tokens"]["input"], 110, "{v}");
    assert_eq!(v["spend"]["usd"], 6.0);
    assert_eq!(v["spend"]["turns"], 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn elapsed_takes_waits_out_only_where_they_were_counted() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    let mut counted = ended(TaskState::Done, Some(T0 + 100), T0 + 400, "desktop");
    counted.waited_s = Some(100);
    r.put(&ana, counted);
    // Began before waits were counted: its waits are unknown, which is not none.
    let mut old = ended(TaskState::Done, Some(T0), T0 + 60, "desktop");
    old.waited_s = None;
    r.put(&ana, old);
    r.put(&ana, ended(TaskState::Failed, None, T0 + 70, "desktop"));
    let e = &r.value(SINCE, UNTIL).await["elapsed"];
    assert_eq!(
        (
            e["tasks"].as_u64(),
            e["sum_s"].as_u64(),
            e["max_s"].as_u64(),
            e["unknown"].as_u64()
        ),
        (Some(2), Some(360), Some(300), Some(1)),
        "{e}"
    );
    assert_eq!(
        e["waits"],
        json!({"tasks": 1, "waited_s": 100, "work_s": 200}),
        "{e}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn work_counts_prs_files_and_the_gate_of_the_tasks_in_the_window() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    for (n, exit) in [(1, Some(0)), (2, Some(1))] {
        let mut t = ended(TaskState::Done, Some(T0), T0 + 10 * n, "desktop");
        t.review = Some(Review {
            pr_url: Some(format!("https://github.com/o/r/pull/{n}")),
            files_total: 3,
            additions: 10,
            deletions: 2,
            gate: Some(ReviewGate::run("bun run check".into(), exit, T0, false)),
            ..Default::default()
        });
        r.put(&ana, t);
    }
    let v = r.value(SINCE, UNTIL).await;
    let w = &v["work"];
    assert_eq!(w["files_changed"], 6, "{v}");
    assert_eq!(
        (w["additions"].as_u64(), w["deletions"].as_u64()),
        (Some(20), Some(4))
    );
    assert_eq!(w["gate"], json!({"passed": 1, "failed": 1, "not_run": 0}));
    let prs = w["prs_opened"].as_array().unwrap();
    assert_eq!(prs.len(), 2);
    // Nothing looked them up: hostd never recorded a merge, so it does not say one.
    assert!(
        prs.iter()
            .all(|p| p["state"] == "unknown" && p.get("checked_at").is_none()),
        "{prs:?}"
    );
    assert!(
        v["not_measured"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n == "pr_merged_without_lookup")
    );
}

// ── approvals and the cut of their file ──────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn approvals_say_when_the_file_was_cut() {
    let r = Rig::new().await;
    let cut = r.crewmate("Cut").await;
    let whole = r.crewmate("Whole").await;
    let line = |event: &str, id: &str, by: &str, created: u64, decided: u64| {
        json!({"event": event, "id": id, "task": "t", "tool": "Bash", "action_hash": "h",
               "created_at": created, "expires_at": created + 1800, "decided_at": decided,
               "decided_by": {"kind": by, "id": "owner"}, "decision": "allow"})
        .to_string()
    };
    let write = |id: &str, lines: Vec<String>| {
        let path = r.hub.crew.store.crewmate_dir(id).join("approvals.jsonl");
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    };
    // The file of `Cut` starts with the mark the writer leaves when it cuts: what came before is gone.
    write(
        &cut,
        vec![
            json!({"event": "cut", "at": T0 + 5 * HOUR}).to_string(),
            line("decided", "a", "person", T0 + 4 * HOUR, T0 + 4 * HOUR + 40),
            line("decided", "b", "policy", T0 + 6 * HOUR, T0 + 6 * HOUR),
        ],
    );
    write(
        &whole,
        vec![line("decided", "c", "person", T0 + HOUR, T0 + HOUR + 20)],
    );

    let v = r.value(SINCE, UNTIL).await;
    let d = &v["needs_you"]["decided"];
    assert_eq!(
        (
            d["person"].as_u64(),
            d["policy"].as_u64(),
            d["median_wait_s"].as_u64()
        ),
        (Some(2), Some(1), Some(40)),
        "{v}"
    );
    let b = &v["basis"]["approvals"];
    assert_eq!(b["partial"], true, "{b}");
    assert_eq!(b["covered_from"], T0 + 4 * HOUR);
    // The crewmate whose file never lost a line is whole.
    let only = r
        .client
        .call(
            "crew_value",
            json!({"since": SINCE, "until": UNTIL, "scope": "crewmate", "id": whole, "lookup": false}),
        )
        .await
        .unwrap();
    assert!(
        only["basis"]["approvals"].get("partial").is_none(),
        "{only}"
    );
    // A window that starts after the cut is whole for the cut file too.
    let late = r.value(T0 + 5 * HOUR, UNTIL).await;
    assert!(
        late["basis"]["approvals"].get("partial").is_none(),
        "{late}"
    );
}

// ── scopes ───────────────────────────────────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_group_scope_counts_only_its_members_and_a_missing_scope_is_refused() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    let bia = r.crewmate("Bia").await;
    r.put(&ana, ended(TaskState::Done, Some(T0), T0 + 10, "desktop"));
    r.put(&bia, ended(TaskState::Done, Some(T0), T0 + 10, "desktop"));
    r.put(&bia, ended(TaskState::Done, Some(T0), T0 + 11, "desktop"));
    let g = r
        .client
        .call("group_create", json!({"name": "Core", "projects": []}))
        .await
        .unwrap();
    let gid = g["id"].as_str().unwrap().to_string();
    r.client
        .call("crewmate_set_group", json!({"id": bia, "group": gid}))
        .await
        .unwrap();
    let call = |scope: &str, id: Option<&str>| {
        r.client.call(
            "crew_value",
            json!({"since": SINCE, "until": UNTIL, "scope": scope, "id": id, "lookup": false}),
        )
    };
    assert_eq!(call("group", Some(&gid)).await.unwrap()["tasks"]["done"], 2);
    assert_eq!(
        call("crewmate", Some(&ana)).await.unwrap()["tasks"]["done"],
        1
    );
    assert_eq!(call("crew", None).await.unwrap()["tasks"]["done"], 3);
    // Teams do not exist yet; a group or crewmate that is gone is not an empty success.
    let team = format!("{:#}", call("team", Some("t1")).await.unwrap_err());
    assert!(team.contains("no teams"), "{team}");
    let gone = format!(
        "{:#}",
        call("group", Some("0000000000000000000000000000000000"))
            .await
            .unwrap_err()
    );
    assert!(gone.contains("no such group"), "{gone}");
    let bad = format!("{:#}", call("group", None).await.unwrap_err());
    assert!(bad.contains("needs an id"), "{bad}");
}

// ── the digest: cadence, delivery ────────────────────────────────────────────────────────────────────────────

fn daily() -> Value {
    json!([{"id": "daily", "name": "Daily", "cron": "0 8 * * *", "tz": "UTC", "scope": {"kind": "crew"}}])
}

/// 08:00 UTC on the day after `T0`'s, plus half a minute.
const NEXT_MORNING: u64 = T0 + 20 * HOUR + 30;

#[tokio::test(flavor = "multi_thread")]
async fn a_digest_is_made_once_per_period_and_a_restart_does_not_repeat_it() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    r.digests(daily()).await;
    r.put(&ana, ended(TaskState::Done, Some(T0), T0 + HOUR, "desktop"));
    let mut failed = ended(TaskState::Failed, Some(T0), T0 + 2 * HOUR, "trigger");
    failed.error = Some("it broke".into());
    r.put(&ana, failed);

    // Before 08:00 nothing is due.
    r.set_clock(T0 + 10 * HOUR);
    digest::job::tick(&r.hub, T0 + 10 * HOUR);
    assert!(r.history().await.is_empty());

    r.set_clock(NEXT_MORNING);
    digest::job::tick(&r.hub, NEXT_MORNING);
    let sent = r.sent.clone();
    let text = wait_for("the digest", move || {
        sent.lock()
            .iter()
            .find(|m| m.contains("Digest Daily"))
            .cloned()
    })
    .await;
    assert!(
        text.contains("Done 1 · Quiet 0 · Failed 1 · Waiting for you now 0"),
        "{text}"
    );
    assert!(text.contains("Ana (it broke)"), "{text}");
    assert!(
        !text.contains("PROMPT-TEXT"),
        "a digest never carries a prompt: {text}"
    );
    let h = r.history().await;
    assert_eq!(h.len(), 1, "{h:?}");
    assert_eq!(h[0]["sent"], true);
    // The period is the one the schedule ended: from when it was enabled to 08:00.
    assert_eq!(h[0]["report"]["window"]["from"], T0);
    assert_eq!(h[0]["report"]["window"]["until"], T0 + 20 * HOUR);

    // The same tick again, and a hostd that forgot its clock (state.json back where it was): the claim holds.
    digest::job::tick(&r.hub, NEXT_MORNING);
    Files::at(&r.dir)
        .write_state(&[("daily".to_string(), T0)].into())
        .unwrap();
    digest::job::tick(&r.hub, NEXT_MORNING);
    r.told().await;
    assert_eq!(r.history().await.len(), 1);
    let digests = r
        .sent
        .lock()
        .iter()
        .filter(|m| m.contains("Digest Daily"))
        .count();
    assert_eq!(digests, 1, "one message per period");
    // The next morning is the next period, tiled to the first.
    let next = NEXT_MORNING + DAY;
    r.set_clock(next);
    r.put(
        &ana,
        ended(TaskState::Done, Some(T0 + DAY), T0 + DAY + HOUR, "desktop"),
    );
    digest::job::tick(&r.hub, next);
    let end = r.hub.dir.clone();
    wait_for("the second digest", move || {
        (Files::at(&end).history(10, None).len() == 2).then_some(())
    })
    .await;
    let h = r.history().await;
    assert_eq!(h[0]["report"]["window"]["from"], T0 + 20 * HOUR, "{h:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_long_downtime_one_digest_covers_at_most_seven_days() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    r.digests(daily()).await;
    r.put(
        &ana,
        ended(TaskState::Done, Some(T0), T0 + DAY * 9, "desktop"),
    );
    let boot = T0 + 10 * DAY + 9 * HOUR;
    r.set_clock(boot);
    digest::job::tick(&r.hub, boot);
    let dir = r.hub.dir.clone();
    wait_for("the digest", move || {
        (!Files::at(&dir).history(10, None).is_empty()).then_some(())
    })
    .await;
    let h = r.history().await;
    assert_eq!(h.len(), 1, "one digest, not one per missed day: {h:?}");
    let until = h[0]["report"]["window"]["until"].as_u64().unwrap();
    assert_eq!(until, T0 + 10 * DAY - 4 * HOUR);
    assert_eq!(h[0]["report"]["window"]["from"], until - 7 * DAY);
    assert_eq!(h[0]["report"]["window"]["capped"], true);
    let sent = r.sent.clone();
    let text = wait_for("the digest text", move || {
        sent.lock()
            .iter()
            .find(|m| m.contains("Digest Daily"))
            .cloned()
    })
    .await;
    assert!(text.contains("Window shortened to 7 days."), "{text}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_window_with_nothing_in_it_is_recorded_and_not_sent() {
    let r = Rig::new().await;
    r.crewmate("Ana").await;
    r.digests(daily()).await;
    r.set_clock(NEXT_MORNING);
    digest::job::tick(&r.hub, NEXT_MORNING);
    let dir = r.hub.dir.clone();
    wait_for("the history line", move || {
        (!Files::at(&dir).history(10, None).is_empty()).then_some(())
    })
    .await;
    let h = r.history().await;
    assert_eq!(
        (h[0]["sent"].as_bool(), h[0]["reason"].as_str()),
        (Some(false), Some("nothing"))
    );
    let told = r.told().await;
    assert!(!told.iter().any(|m| m.contains("Digest Daily")), "{told:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn quiet_hours_hold_a_digest_until_they_end() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    r.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "notify": {"quiet_hours": {"from": "22:00", "to": "07:00", "tz": "UTC"}}}),
        )
        .await
        .unwrap();
    r.digests(
        json!([{"id": "early", "cron": "0 6 * * *", "tz": "UTC", "scope": {"kind": "crew"}}]),
    )
    .await;
    r.put(&ana, ended(TaskState::Done, Some(T0), T0 + HOUR, "desktop"));
    // 06:00 UTC next day, inside the quiet hours.
    let six = T0 + 18 * HOUR + 30;
    r.set_clock(six);
    digest::job::tick(&r.hub, six);
    let dir = r.hub.dir.clone();
    wait_for("the history line", move || {
        (!Files::at(&dir).history(10, None).is_empty()).then_some(())
    })
    .await;
    let told = r.told().await;
    assert!(
        !told.iter().any(|m| m.contains("Digest early")),
        "held: {told:?}"
    );
    // When the hours end it arrives, once.
    r.set_clock(T0 + 19 * HOUR + 60);
    notify::sweep(&r.hub);
    let sent = r.sent.clone();
    wait_for("the held digest", move || {
        sent.lock()
            .iter()
            .find(|m| m.contains("Digest early"))
            .cloned()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_text_never_carries_a_prompt_a_result_or_a_secret() {
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    r.client
        .call(
            "crewmate_secret_set",
            json!({"id": ana, "key": "TOKEN", "value": "s3cr3t-value-42"}),
        )
        .await
        .unwrap();
    r.digests(daily()).await;
    let mut done = ended(TaskState::Done, Some(T0), T0 + 10, "desktop");
    done.result = Some("RESULT-TEXT".into());
    done.reply = Some("REPLY-TEXT".into());
    r.put(&ana, done);
    let mut failed = ended(TaskState::Failed, Some(T0), T0 + 20, "desktop");
    failed.error = Some("it used s3cr3t-value-42\nand broke".into());
    r.put(&ana, failed);
    r.set_clock(NEXT_MORNING);
    digest::job::tick(&r.hub, NEXT_MORNING);
    let sent = r.sent.clone();
    let text = wait_for("the digest", move || {
        sent.lock()
            .iter()
            .find(|m| m.contains("Digest Daily"))
            .cloned()
    })
    .await;
    for secret in [
        "PROMPT-TEXT",
        "RESULT-TEXT",
        "REPLY-TEXT",
        "s3cr3t-value-42",
    ] {
        assert!(
            !text.contains(secret),
            "{secret} reached the message: {text}"
        );
    }
    let h = serde_json::to_string(&r.history().await).unwrap();
    assert!(!h.contains("s3cr3t-value-42"), "nor the history");
    assert!(
        text.contains("[secret:TOKEN]"),
        "the secret is taken out, not just dropped: {text}"
    );
}

// ── who may read and change it; where it lives ───────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_reads_or_changes_digests_and_a_phone_only_reads() {
    let r = Rig::new().await;
    for err in [
        digest::handlers::get(&r.hub, "crewmate:abc").unwrap_err(),
        digest::handlers::set(&r.hub, None, Some(false), "crewmate:abc").unwrap_err(),
        digest::handlers::list(&r.hub, None, None, "crewmate:abc").unwrap_err(),
    ] {
        assert!(format!("{err:?}").contains("only the owner"), "{err:?}");
    }
    let refused =
        digest::handlers::value(&r.hub, 0, Some(10), None, None, Some(false), "crewmate:abc")
            .await
            .unwrap_err();
    assert!(format!("{refused:?}").contains("only the owner"));
    use crate::mobile::{Scope, required_scope};
    use crate::protocol::HostCmd;
    assert!(matches!(
        required_scope(&HostCmd::CrewValue {
            since: 0,
            until: None,
            scope: None,
            id: None,
            lookup: None
        }),
        Ok(Scope::Read)
    ));
    assert!(matches!(
        required_scope(&HostCmd::CrewDigestGet {}),
        Ok(Scope::Read)
    ));
    assert!(matches!(
        required_scope(&HostCmd::CrewDigestList {
            limit: None,
            before: None
        }),
        Ok(Scope::Read)
    ));
    assert!(
        required_scope(&HostCmd::CrewDigestSet {
            digests: None,
            lookup: None
        })
        .is_err()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn digest_settings_live_in_their_own_files_and_a_bad_one_changes_nothing() {
    let r = Rig::new().await;
    // Off by default: with no file there is nothing to send.
    assert_eq!(
        r.client.call("crew_digest_get", json!({})).await.unwrap()["digests"],
        json!([])
    );
    let ana = r.crewmate("Ana").await;
    let read = |p: PathBuf| std::fs::read(p).ok();
    let crew_json = r.dir.join("crew.json");
    let crewmate_json = r.hub.crew.store.crewmate_dir(&ana).join("crewmate.json");
    let policy = r.dir.join("crew").join("policy").join("crew.json");
    let before = (
        read(crew_json.clone()),
        read(crewmate_json.clone()),
        read(policy.clone()),
    );
    let set = r.digests(daily()).await;
    assert_eq!(set["digests"][0]["id"], "daily");
    assert!(set["digests"][0]["next_fire"].as_u64().is_some(), "{set}");
    assert_eq!(before, (read(crew_json), read(crewmate_json), read(policy)));
    assert!(r.dir.join("digests").join("config.json").exists());
    let saved = std::fs::read(r.dir.join("digests").join("config.json")).unwrap();
    for bad in [
        json!([{"id": "x", "cron": "not a cron", "scope": {"kind": "crew"}}]),
        json!([{"id": "x", "cron": "0 8 * * *", "tz": "Mars/Base", "scope": {"kind": "crew"}}]),
        json!([{"id": "X!", "cron": "0 8 * * *", "scope": {"kind": "crew"}}]),
        json!([{"id": "a", "cron": "0 8 * * *", "scope": {"kind": "crew"}},
               {"id": "a", "cron": "0 9 * * *", "scope": {"kind": "crew"}}]),
    ] {
        let e = r
            .client
            .call("crew_digest_set", json!({"digests": bad}))
            .await;
        assert!(e.is_err(), "{bad}");
    }
    assert_eq!(
        saved,
        std::fs::read(r.dir.join("digests").join("config.json")).unwrap()
    );
}

// ── pull request state ───────────────────────────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn pull_request_state_is_looked_up_through_the_app_and_bounded() {
    use super::github_fake::FakeGithub;
    let _bin = lock_agent_bin().await;
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    let api = Arc::new(FakeGithub::new("bot"));
    {
        let mut app = api.app.lock();
        app.insert(
            "o/r/pulls/1".into(),
            Ok(json!({"state": "closed", "merged_at": "2026-03-01T00:00:00Z"})),
        );
        app.insert(
            "o/r/pulls/2".into(),
            Ok(json!({"state": "closed", "merged_at": null})),
        );
        app.insert("o/r/pulls/3".into(), Err("GitHub answered 500".into()));
    }
    let dyn_api: Arc<dyn GithubApi> = api.clone();
    *TEST_GITHUB_API.lock() = Some(dyn_api);
    for n in 1..=30u64 {
        let mut t = ended(TaskState::Done, Some(T0), T0 + n, "desktop");
        t.review = Some(Review {
            pr_url: Some(format!("https://github.com/o/r/pull/{n}")),
            ..Default::default()
        });
        r.put(&ana, t);
    }
    let v = r
        .client
        .call(
            "crew_value",
            json!({"since": SINCE, "until": UNTIL, "lookup": true}),
        )
        .await
        .unwrap();
    *TEST_GITHUB_API.lock() = None;
    let prs = v["work"]["prs_opened"].as_array().unwrap();
    let state = |n: u64| {
        prs.iter()
            .find(|p| p["url"] == format!("https://github.com/o/r/pull/{n}"))
            .unwrap()
            .clone()
    };
    assert_eq!(state(1)["state"], "merged");
    assert!(state(1)["checked_at"].as_u64().is_some());
    assert_eq!(state(2)["state"], "closed");
    // A failed call, a repository the app does not cover and a pull request past the cap stay unknown.
    assert_eq!(
        (
            state(3)["state"].as_str(),
            state(3).get("checked_at").is_none()
        ),
        (Some("unknown"), true)
    );
    assert_eq!(state(30)["state"], "unknown");
    assert_eq!(
        api.app_reads.lock().len(),
        crate::crew::digest::pr::MAX_LOOKUPS
    );
    assert!(
        !v["not_measured"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n == "pr_merged_without_lookup")
    );
}

// ── what the engine path records ─────────────────────────────────────────────────────────────────────────────

const TURN: &str = r#"{"type":"result","session_id":"s","is_error":false,"result":"RESULT","usage":{"input_tokens":10,"output_tokens":5},"total_cost_usd":0.01,"duration_ms":100}"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_tasks_usage_is_every_turn_each_record_names_its_task_and_a_wait_on_a_card_is_counted() {
    let _bin = lock_agent_bin().await;
    let r = Rig::new().await;
    let tmp = r.dir.parent().unwrap().to_path_buf();
    let flag = tmp.join("asked");
    // The first run asks which one (a card the task parks on), the second answers.
    let ask = TURN.replace(
        "RESULT",
        r#"Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"a\",\"b\"]}"#,
    );
    let script = format!(
        "if [ -e \"{f}\" ]; then\ncat <<'EOF'\n{TURN}\nEOF\nexit 0\nfi\ntouch \"{f}\"\ncat <<'EOF'\n{ask}\nEOF",
        f = flag.display()
    );
    let bin = fake_agent(&tmp, "claude-two-turns", &script);
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
        "claude".to_string(),
        bin.to_string_lossy().into_owned(),
    )));
    let id = r
        .client
        .call(
            "crewmate_create",
            json!({"name": "Ana", "role": "r", "agent": "claude", "approval": "auto", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = r
        .client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(
        &r.client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    // The owner takes ten minutes to answer.
    r.set_clock(T0 + 600);
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "a"}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&r.client, &id, &task, "done", atlas_core::scaling::HANG).await;

    // Two turns of 10 + 5 tokens and 0.01 dollars: the task says so, not "the last turn".
    assert_eq!(done["usage"]["input_tokens"], 20, "{done}");
    assert_eq!(done["usage"]["output_tokens"], 10);
    assert!((done["usage"]["cost_usd"].as_f64().unwrap() - 0.02).abs() < 1e-9);
    assert_eq!(done["waited_s"], 600, "{done}");
    assert!(done.get("waiting_since").is_none(), "{done}");
    // Every usage record names the task whose turn it was.
    let usage = r
        .client
        .call("crewmate_usage", json!({"id": id}))
        .await
        .unwrap();
    let records = usage["records"].as_array().unwrap();
    assert_eq!(records.len(), 2, "{usage}");
    assert!(
        records.iter().all(|u| u["task_id"] == task.as_str()),
        "{usage}"
    );
}

// ── the payloads the clients read, made by the real builder ──────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn digest_fixtures_are_real_payloads() {
    use super::contract::check as fixture;
    use super::github_fake::FakeGithub;
    let _bin = lock_agent_bin().await;
    let r = Rig::new().await;
    let ana = r.crewmate("Ana").await;
    let bia = r.crewmate("Bia").await;
    // Ana: an engine that reports usage; a merged pull request; a failed task that answered an issue.
    let mut done = ended(TaskState::Done, Some(T0 + 100), T0 + 700, "trigger");
    done.id = "task-done".into();
    done.waited_s = Some(120);
    done.review = Some(Review {
        pr_url: Some("https://github.com/acme/web/pull/812".into()),
        files_total: 4,
        additions: 120,
        deletions: 30,
        gate: Some(ReviewGate::run(
            "bun run check".into(),
            Some(0),
            T0 + 600,
            false,
        )),
        ..Default::default()
    });
    r.put(&ana, done);
    let mut failed = ended(TaskState::Failed, Some(T0 + 800), T0 + 900, "trigger");
    failed.id = "task-failed".into();
    failed.error = Some("agent exited (code 1)".into());
    failed.origin = Some(
        serde_json::from_value::<GithubOrigin>(
            json!({"repo": "acme/web", "kind": "mention", "number": 7}),
        )
        .unwrap(),
    );
    r.put(&ana, failed);
    let mut quiet = ended(TaskState::Done, Some(T0 + 1000), T0 + 1010, "trigger");
    quiet.id = "task-quiet".into();
    quiet.outcome = Some(Outcome::Quiet);
    r.put(&ana, quiet);
    r.hub
        .crew
        .store
        .append_usage_of_task(
            &ana,
            "claude",
            T0 + 650,
            "task-done",
            &usage_record(1200, 340, Some(0.0123)),
        )
        .unwrap();
    // Bia runs her agent in a terminal (no usage) and her approval file lost its oldest lines.
    let mut b = ended(TaskState::Done, Some(T0 + 50), T0 + 300, "desktop");
    b.id = "task-bia".into();
    r.put(&bia, b);
    let approvals = r.hub.crew.store.crewmate_dir(&bia).join("approvals.jsonl");
    std::fs::write(
        approvals,
        [
            json!({"event": "cut", "at": T0 + 4 * HOUR}).to_string(),
            json!({"event": "decided", "id": "q1", "task": "task-bia", "tool": "Bash", "action_hash": "h",
                   "created_at": T0 + 5 * HOUR, "expires_at": T0 + 6 * HOUR, "decided_at": T0 + 5 * HOUR + 30,
                   "decided_by": {"kind": "person", "id": "owner", "device": "desktop"}, "decision": "allow"})
            .to_string(),
        ]
        .join("\n")
            + "\n",
    )
    .unwrap();

    let api = Arc::new(FakeGithub::new("bot"));
    api.app.lock().insert(
        "acme/web/pulls/812".into(),
        Ok(json!({"state": "closed", "merged_at": "2026-03-02T15:00:00Z"})),
    );
    let dyn_api: Arc<dyn GithubApi> = api.clone();
    *TEST_GITHUB_API.lock() = Some(dyn_api);
    let norm = |v: Value| -> Value {
        let s = v
            .to_string()
            .replace(&ana, "crewmate-fixture-a")
            .replace(&bia, "crewmate-fixture-b");
        serde_json::from_str(&s).unwrap()
    };
    let full = r
        .client
        .call(
            "crew_value",
            json!({"since": SINCE, "until": UNTIL, "lookup": true}),
        )
        .await
        .unwrap();
    let bia_only = r
        .client
        .call(
            "crew_value",
            json!({"since": SINCE, "until": UNTIL, "scope": "crewmate", "id": bia, "lookup": true}),
        )
        .await
        .unwrap();
    *TEST_GITHUB_API.lock() = None;
    assert_eq!(full["work"]["prs_opened"][0]["state"], "merged", "{full}");
    assert_eq!(full["basis"]["approvals"]["partial"], true);
    assert!(bia_only.get("spend").is_none());
    fixture("crew_value.json", &norm(full));
    fixture("crew_value_terminal.json", &norm(bia_only));

    // The configuration and one digest that was made.
    r.digests(daily()).await;
    fixture(
        "crew_digest_get.json",
        &norm(r.client.call("crew_digest_get", json!({})).await.unwrap()),
    );
    r.set_clock(NEXT_MORNING);
    digest::job::tick(&r.hub, NEXT_MORNING);
    let dir = r.hub.dir.clone();
    wait_for("the digest", move || {
        (!Files::at(&dir).history(1, None).is_empty()).then_some(())
    })
    .await;
    let list = r.client.call("crew_digest_list", json!({})).await.unwrap();
    assert_eq!(list["entries"][0]["sent"], true, "{list}");
    fixture("crew_digest_list.json", &norm(list));
}
