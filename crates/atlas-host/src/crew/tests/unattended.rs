//! Tasks that are not the owner's only start on an engine that can ask, unless the crew allowed it (#687, A3):
//! `legacy-engine` cannot ask, so a schedule, a delegation or a stranger's text parks on a card that names the engine, and
//! runs once the crew policy says `allow_unattended_engines` (audited). Everything goes through a real hostd and
//! the trigger paths; the engine is a fake binary that leaves a marker when it is started.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::attachments::{daemon_with_telegram, fake_telegram, wait_for};
use super::fixture::{daemon, fake_agent, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::policy::Origin;
use crate::crew::store::Task;
use crate::server::Hub;

/// A hostd whose engines are a fake that writes `marker` when it runs, and a crewmate of `kind` (codex cannot ask,
/// claude can).
struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    marker: PathBuf,
    client: HostClient,
    hub: std::sync::Arc<Hub>,
}

impl Rig {
    async fn new() -> Self {
        Self::boot(None).await
    }

    /// [`new`](Self::new) with a Telegram bridge talking to the fake Bot API at `telegram`.
    async fn boot(telegram: Option<&str>) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let marker = tmp.path().join("ran");
        let script = format!(
            "echo ran >> '{}'\nprintf '{{\"type\":\"result\",\"session_id\":\"s\",\"result\":\"ok\",\"is_error\":false}}\\n'",
            marker.display()
        );
        let fake = fake_agent(tmp.path(), "engine", &script);
        crate::crew::engine::set_test_engine_bin(Some(&fake.to_string_lossy()));
        let client = match telegram {
            Some(base) => daemon_with_telegram(&dir, base).await,
            None => daemon(&dir).await,
        };
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _tmp: tmp,
            dir,
            marker,
            client,
            hub,
        }
    }

    async fn crewmate(&self, kind: &str) -> String {
        let v = self
            .client
            .call(
                "crewmate_create",
                json!({"name": format!("{kind}Mate"), "role": "r", "agent": if atlas_core::agents::get(kind).is_some() { kind } else { "codex" }, "approval": "auto",
                       "engine": {"kind": kind}}),
            )
            .await
            .unwrap();
        v["id"].as_str().unwrap().to_string()
    }

    fn ran(&self) -> bool {
        self.marker.exists()
    }

    /// The crewmate's schedule trigger comes due.
    async fn schedule(&self, id: &str) -> String {
        self.client
            .call(
                "crewmate_triggers_set",
                json!({"id": id, "triggers": [
                    {"id": "nightly", "kind": {"type": "schedule", "cron": "* * * * *"},
                     "enabled": true, "prompt": "nightly"}]}),
            )
            .await
            .unwrap();
        crate::crew::triggers::tick_schedule(&self.hub, crate::crew::now_s() + 7200);
        self.only_task(id).await
    }

    /// A task with `origin`, started the way each origin's path does: stored with its origin, then queued.
    async fn start(&self, id: &str, origin: Origin) -> String {
        let mut task = Task::new("test", "do it");
        task.started_by = Some(origin);
        self.queue(id, task)
    }

    fn queue(&self, id: &str, task: Task) -> String {
        self.hub.crew.store.append_task(id, &task).unwrap();
        let crewmate = self.hub.crew.store.load_crewmate(id).unwrap();
        crate::crew::runner::enqueue(&self.hub, &self.hub.crew.store, &crewmate, task.clone());
        task.id
    }

    async fn only_task(&self, id: &str) -> String {
        let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
        loop {
            let v = self
                .client
                .call("crewmate_tasks", json!({"id": id, "limit": 5}))
                .await
                .unwrap();
            if let Some(t) = v["tasks"].get(0) {
                return t["id"].as_str().unwrap().to_string();
            }
            assert!(std::time::Instant::now() < deadline, "no task was made");
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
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

    async fn audit(&self, id: &str, kind: &str) -> Vec<Value> {
        let v = self
            .client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": kind, "limit": 50}),
            )
            .await
            .unwrap();
        v["entries"].as_array().unwrap().clone()
    }

    async fn listed(&self, id: &str) -> Value {
        let v = self.client.call("crewmate_list", json!({})).await.unwrap();
        v["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .cloned()
            .unwrap()
    }

    async fn allow(&self, on: bool) -> anyhow::Result<Value> {
        self.client
            .call(
                "crew_policy_set",
                json!({"scope": "crew", "rules": [], "allow_unattended_engines": on}),
            )
            .await
    }

    async fn finish(self) {
        crate::crew::engine::set_test_engine_bin(None);
        self.client.call("shutdown", json!({})).await.ok();
    }
}

fn crew_policy_path(dir: &Path) -> PathBuf {
    dir.join("crew").join("policy").join("crew.json")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_on_codex_parks_on_a_card_that_names_the_engine_and_runs_after_the_opt_in() {
    let r = Rig::new().await;
    let id = r.crewmate("legacy-engine").await;
    let task = r.schedule(&id).await;

    let parked = r.parked(&id, &task).await;
    let action = &parked["action"];
    assert_eq!(action["kind"], "unattended_engine", "{parked}");
    assert_eq!(action["engine"], "legacy-engine");
    assert_eq!(action["origin"], "automatic");
    assert_eq!(action["code"], "crew.unattended_engine.refused");
    let reason = action["reason"].as_str().unwrap();
    assert!(
        reason.contains("legacy-engine") && reason.contains("allow_unattended_engines"),
        "the card says which engine and how to opt in: {reason}"
    );
    assert!(!r.ran(), "the engine was not started");
    let refused = r.audit(&id, "unattended_engine_refused").await;
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        r.audit(&id, "unattended_engine").await.is_empty(),
        "nothing ran unattended"
    );
    assert!(
        r.listed(&id).await.get("unattended_engine").is_none(),
        "no warning while the crew did not allow it"
    );

    // The card takes only `retry`.
    let wrong = r
        .client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "override"}),
        )
        .await;
    assert!(wrong.is_err(), "{wrong:?}");

    // The owner opts in, then answers the card.
    let set = r.allow(true).await.unwrap();
    assert_eq!(set["allow_unattended_engines"], true, "{set}");
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "retry"}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&r.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(done["action"].is_null(), "the card is gone: {done}");
    assert!(r.ran(), "the engine ran once the crew allowed it");

    let audit = r.audit(&id, "unattended_engine").await;
    assert_eq!(audit.len(), 1, "{audit:?}");
    assert_eq!(
        (
            audit[0]["task_id"].as_str(),
            audit[0]["engine"].as_str(),
            audit[0]["origin"].as_str()
        ),
        (
            Some(task.as_str()),
            Some("legacy-engine"),
            Some("automatic")
        ),
        "{audit:?}"
    );
    assert_eq!(
        r.listed(&id).await["unattended_engine"],
        true,
        "the crewmate shows the warning"
    );
    r.finish().await;
}

// An owner who lives in Telegram learns why the scheduled task stopped, and the message has Retry only.
#[tokio::test(flavor = "multi_thread")]
async fn telegram_is_told_why_a_scheduled_task_stopped() {
    let (base, _paths, sent) = fake_telegram(json!([]), vec![], 0).await;
    let r = Rig::boot(Some(&base)).await;
    let id = r.crewmate("legacy-engine").await;
    let task = r.schedule(&id).await;
    r.parked(&id, &task).await;
    let text = wait_for("the card on Telegram", || {
        sent.lock()
            .iter()
            .find(|t| t.contains("allow_unattended_engines"))
            .cloned()
    })
    .await;
    assert!(
        text.contains("legacy-engine") && text.contains("crew_policy_set"),
        "{text}"
    );
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_opt_in_already_set_a_schedule_runs_at_once_and_is_audited() {
    let r = Rig::new().await;
    r.allow(true).await.unwrap();
    let id = r.crewmate("legacy-engine").await;
    let task = r.schedule(&id).await;
    wait_task_state(&r.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(r.ran());
    assert_eq!(r.audit(&id, "unattended_engine").await.len(), 1);
    assert!(r.audit(&id, "unattended_engine_refused").await.is_empty());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_task_on_codex_runs_as_before_with_no_opt_in_and_no_warning() {
    let r = Rig::new().await;
    let id = r.crewmate("legacy-engine").await;
    let v = r
        .client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&r.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(r.ran());
    assert!(r.audit(&id, "unattended_engine").await.is_empty());
    assert!(r.audit(&id, "unattended_engine_refused").await.is_empty());
    assert!(r.listed(&id).await.get("unattended_engine").is_none());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_can_ask_runs_automatic_tasks_without_the_opt_in() {
    let r = Rig::new().await;
    let id = r.crewmate("claude").await;
    let task = r.schedule(&id).await;
    wait_task_state(&r.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(r.ran());
    assert!(r.audit(&id, "unattended_engine").await.is_empty());
    r.allow(true).await.unwrap();
    assert!(
        r.listed(&id).await.get("unattended_engine").is_none(),
        "the warning is for engines that cannot ask"
    );
    r.finish().await;
}

// R16 (#713): opencode has hostd's gate in front of it and the agent cannot take the gate away (its plugin decides last and a
// repository's own are not loaded), so automatic, delegated and stranger tasks run with no opt-in and no card, and the crewmate
// carries no "unattended" warning (every call of it is decided).
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_behind_an_unremovable_gate_runs_automatic_and_delegated_tasks_without_the_opt_in()
 {
    let r = Rig::new().await;
    let id = r.crewmate("opencode").await;
    let task = r.schedule(&id).await;
    wait_task_state(&r.client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(r.ran());
    let delegated = r.start(&id, Origin::Delegated).await;
    wait_task_state(
        &r.client,
        &id,
        &delegated,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert!(r.audit(&id, "unattended_engine").await.is_empty());
    assert!(r.audit(&id, "unattended_engine_refused").await.is_empty());
    r.allow(true).await.unwrap();
    assert!(r.listed(&id).await.get("unattended_engine").is_none());
    r.finish().await;
}

// codex's gate is the agent's to remove unless hostd owns its CODEX_HOME, which only an isolated crewmate has: without that
// (every crewmate here, no helper) the A3 card stays, as it did before the gate.
#[tokio::test(flavor = "multi_thread")]
async fn codex_that_is_not_isolated_keeps_meeting_the_opt_in_for_tasks_that_are_not_the_owners() {
    let r = Rig::new().await;
    let id = r.crewmate("codex").await;
    let task = r.schedule(&id).await;
    let parked = r.parked(&id, &task).await;
    assert_eq!(parked["action"]["engine"], "codex", "{parked}");
    assert!(!r.ran());
    // The owner's own task is the owner's to risk, gate or not (on a crewmate of its own: the card holds this one's queue).
    let other = r.crewmate("codex").await;
    let owner = r.start(&other, Origin::Owner).await;
    wait_task_state(&r.client, &other, &owner, "done", atlas_core::scaling::HANG).await;
    assert!(r.ran());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn delegated_and_stranger_tasks_park_like_automatic_ones() {
    let r = Rig::new().await;
    for origin in [Origin::Delegated, Origin::Stranger] {
        let id = r.crewmate("legacy-engine").await;
        let task = r.start(&id, origin).await;
        let parked = r.parked(&id, &task).await;
        assert_eq!(
            parked["action"]["origin"],
            json!(origin),
            "{origin:?}: {parked}"
        );
    }
    assert!(!r.ran());
    r.finish().await;
}

// A webhook or GitHub automation without `allow_auto` (`no_auto`) is refused by name on an engine that cannot ask, as
// it always was: the crew-wide opt-in does not widen what one trigger did not allow.
#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_task_without_allow_auto_still_fails_by_name_with_the_opt_in() {
    let r = Rig::new().await;
    r.allow(true).await.unwrap();
    let id = r.crewmate("legacy-engine").await;
    let mut task = Task::new("trigger", "from a webhook");
    task.started_by = Some(Origin::Stranger);
    task.no_auto = true;
    let task = r.queue(&id, task);
    let failed = wait_task_state(&r.client, &id, &task, "failed", atlas_core::scaling::HANG).await;
    assert!(
        failed["error"].as_str().unwrap().contains("allow_auto"),
        "{failed}"
    );
    assert!(!r.ran());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_policy_file_that_cannot_be_read_does_not_allow_it() {
    let r = Rig::new().await;
    r.allow(true).await.unwrap();
    std::fs::write(crew_policy_path(&r.dir), "{ not json").unwrap();
    let id = r.crewmate("legacy-engine").await;
    let task = r.schedule(&id).await;
    let parked = r.parked(&id, &task).await;
    assert_eq!(parked["action"]["kind"], "unattended_engine");
    assert!(!r.ran());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_flag_belongs_to_the_crew_file_and_editing_rules_does_not_switch_it_off() {
    let r = Rig::new().await;
    let got = r
        .client
        .call("crew_policy_get", json!({"scope": "crew"}))
        .await
        .unwrap();
    assert_eq!(got["allow_unattended_engines"], false, "{got}");

    r.allow(true).await.unwrap();
    // A client that only edits rules leaves the flag out.
    let kept = r
        .client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [
                {"id": "no-deploy", "match": {"argv_prefix": ["deploy"]}, "effect": "deny"}]}),
        )
        .await
        .unwrap();
    assert_eq!(kept["allow_unattended_engines"], true, "{kept}");
    let got = r
        .client
        .call("crew_policy_get", json!({"scope": "crew"}))
        .await
        .unwrap();
    assert_eq!(got["allow_unattended_engines"], true);
    assert_eq!(got["rules"][0]["id"], "no-deploy");

    // Only the crew's file carries it, and the change is audited.
    let id = r.crewmate("legacy-engine").await;
    let project = r
        .client
        .call(
            "crew_policy_set",
            json!({"scope": "crewmate", "id": id, "rules": [], "allow_unattended_engines": true}),
        )
        .await;
    assert!(project.is_err(), "{project:?}");
    let audit = r
        .client
        .call("crew_audit", json!({"kind": "config_changed", "limit": 20}))
        .await
        .unwrap();
    assert!(
        audit["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["field"] == "policy" && e["allow_unattended_engines"] == true),
        "{audit}"
    );

    // Only the flag: the file keeps its rules.
    let only = r
        .client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "allow_unattended_engines": false}),
        )
        .await
        .unwrap();
    assert_eq!(only["rules"][0]["id"], "no-deploy", "{only}");
    assert_eq!(only["allow_unattended_engines"], false);
    let neither = r
        .client
        .call("crew_policy_set", json!({"scope": "crew"}))
        .await;
    assert!(neither.is_err(), "{neither:?}");

    let off = r.allow(false).await.unwrap();
    assert_eq!(off["allow_unattended_engines"], false);
    r.finish().await;
}
