//! An omp that cannot be told to load only hostd's MCP server (A3's rule for the project tools, #695). hostd starts omp
//! with `--only-mcp atlas`; an omp older than 19.4.3 has no such flag. It is asked once per binary, and then:
//! a task the owner started runs without it (audited once, the crewmate listed with a warning), a task that is not the
//! owner's parks on a card that names the omp version and the fix, and nothing fails over the flag. Two fake omp
//! binaries, one with the flag and one without, through a real hostd; the engine of the turn itself is a fake that
//! leaves a marker (the argv of a real omp turn is in `engine::tests`).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::engine::TEST_ENGINE_PROGRAM;
use crate::crew::engine::omp_mcp::TEST_PROBE;
use crate::crew::policy::Origin;
use crate::crew::store::Task;
use crate::server::Hub;

const HANG: std::time::Duration = atlas_core::scaling::HANG;

/// An `omp` that prints `help` for `--help` and `omp/<version>` for `--version`.
fn omp(dir: &Path, name: &str, version: &str, help: &str) -> PathBuf {
    fake_agent(
        dir,
        name,
        &format!(
            "case \"$1\" in --help) echo '{help}'; exit 0;; --version) echo omp/{version}; exit 0;; esac\nexit 0"
        ),
    )
}

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    tmp: tempfile::TempDir,
    marker: PathBuf,
    client: HostClient,
    hub: std::sync::Arc<Hub>,
    id: String,
}

impl Rig {
    async fn new(omp_bin: &Path) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("ran");
        let engine = fake_agent(
            tmp.path(),
            "engine",
            &format!(
                "echo ran >> '{}'\nprintf '{{\"type\":\"result\",\"session_id\":\"s\",\"result\":\"ok\",\"is_error\":false}}\\n'",
                marker.display()
            ),
        );
        crate::crew::engine::set_test_engine_bin(Some(&engine.to_string_lossy()));
        TEST_ENGINE_PROGRAM.set(Some(("omp".into(), omp_bin.to_string_lossy().into_owned())));
        TEST_PROBE.set(Some(()));
        let dir = tmp.path().join("hostd");
        let client = daemon(&dir).await;
        let hub = hub_of(&dir).await;
        let id = client
            .call(
                "crewmate_create",
                json!({"name": "OmpMate", "role": "r", "agent": "omp", "approval": "auto",
                       "engine": {"kind": "omp"}}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        Self {
            _bin: bin,
            tmp,
            marker,
            client,
            hub,
            id,
        }
    }

    fn ran(&self) -> usize {
        std::fs::read_to_string(&self.marker).map_or(0, |t| t.lines().count())
    }

    /// A task with `origin`, stored with it and queued, as each origin's path does.
    fn start(&self, origin: Origin) -> String {
        let mut task = Task::new("test", "do it");
        task.started_by = Some(origin);
        self.hub.crew.store.append_task(&self.id, &task).unwrap();
        let crewmate = self.hub.crew.store.load_crewmate(&self.id).unwrap();
        crate::crew::runner::enqueue(&self.hub, &self.hub.crew.store, &crewmate, task.clone());
        task.id
    }

    async fn audit(&self, kind: &str) -> Vec<Value> {
        self.client
            .call(
                "crewmate_audit",
                json!({"id": self.id, "kind": kind, "limit": 50}),
            )
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn listed(&self) -> Value {
        self.client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == self.id)
            .cloned()
            .unwrap()
    }

    async fn finish(self) {
        crate::crew::engine::set_test_engine_bin(None);
        TEST_ENGINE_PROGRAM.set(None);
        TEST_PROBE.set(None);
        self.client.call("shutdown", json!({})).await.ok();
        let _ = &self.tmp;
    }
}

const WITH_FLAG: &str = "  --only-mcp <names>  load only these MCP servers";
const WITHOUT_FLAG: &str = "  --no-extensions  disable extension discovery";

#[tokio::test(flavor = "multi_thread")]
async fn both_kinds_of_task_run_on_an_omp_that_has_the_flag_and_nothing_is_reported() {
    let tmp = tempfile::tempdir().unwrap();
    let r = Rig::new(&omp(tmp.path(), "omp", "19.4.9", WITH_FLAG)).await;
    for origin in [Origin::Owner, Origin::Automatic] {
        let task = r.start(origin);
        wait_task_state(&r.client, &r.id, &task, "done", HANG).await;
    }
    assert_eq!(r.ran(), 2);
    assert!(r.audit("engine_mcp_not_exclusive").await.is_empty());
    assert!(r.listed().await.get("engine_mcp_not_exclusive").is_none());
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_owner_task_runs_on_an_omp_without_the_flag_and_it_is_audited_once_and_warned() {
    let tmp = tempfile::tempdir().unwrap();
    let r = Rig::new(&omp(tmp.path(), "omp", "19.4.2", WITHOUT_FLAG)).await;
    for _ in 0..2 {
        let task = r.start(Origin::Owner);
        wait_task_state(&r.client, &r.id, &task, "done", HANG).await;
    }
    assert_eq!(r.ran(), 2, "never failed over the flag");
    let lines = r.audit("engine_mcp_not_exclusive").await;
    assert_eq!(
        lines.len(),
        1,
        "one line per binary, not per task: {lines:?}"
    );
    assert_eq!(lines[0]["engine"], "omp");
    assert_eq!(lines[0]["version"], "19.4.2");
    assert_eq!(lines[0]["minimum"], "19.4.3");
    assert!(lines[0]["reason"].as_str().unwrap().contains("--only-mcp"));
    assert_eq!(r.listed().await["engine_mcp_not_exclusive"], true);
    r.finish().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_is_not_the_owners_parks_on_an_omp_without_the_flag_and_names_the_version_and_the_fix()
 {
    let tmp = tempfile::tempdir().unwrap();
    let r = Rig::new(&omp(tmp.path(), "omp", "19.4.2", WITHOUT_FLAG)).await;
    let task = r.start(Origin::Automatic);
    let parked = wait_task_state(&r.client, &r.id, &task, "waiting_action", HANG).await;
    assert_eq!(parked["action"]["kind"], "refused", "{parked}");
    let reason = parked["action"]["reasons"][0].as_str().unwrap();
    assert!(
        reason.contains("omp 19.4.2") && reason.contains("19.4.3") && reason.contains("Update omp"),
        "the card names the version found and the fix: {reason}"
    );
    assert_eq!(r.ran(), 0, "the engine was not started");
    assert_eq!(r.audit("engine_mcp_refused").await.len(), 1);

    // Retry asks the binary again: still old, so it parks again and nothing ran.
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": r.id, "task": task, "value": "retry"}),
        )
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert_eq!(r.ran(), 0);
    assert_eq!(r.audit("engine_mcp_refused").await.len(), 2);

    // The owner's word: Override runs it anyway, audited.
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": r.id, "task": task, "value": "override"}),
        )
        .await
        .unwrap();
    wait_task_state(&r.client, &r.id, &task, "done", HANG).await;
    assert_eq!(r.ran(), 1);
    assert_eq!(r.audit("engine_mcp_overridden").await.len(), 1);
    r.finish().await;
}

// The owner updated omp (the binary changed: its modification time is part of what is remembered): Retry asks again
// and the task runs, with no warning left.
#[tokio::test(flavor = "multi_thread")]
async fn updating_omp_and_answering_retry_runs_the_parked_task() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = omp(tmp.path(), "omp", "19.4.2", WITHOUT_FLAG);
    let r = Rig::new(&bin).await;
    let task = r.start(Origin::Delegated);
    wait_task_state(&r.client, &r.id, &task, "waiting_action", HANG).await;
    // A newer omp in the same place (a later modification time).
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    omp(tmp.path(), "omp", "19.4.9", WITH_FLAG);
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": r.id, "task": task, "value": "retry"}),
        )
        .await
        .unwrap();
    wait_task_state(&r.client, &r.id, &task, "done", HANG).await;
    assert_eq!(r.ran(), 1);
    assert!(r.listed().await.get("engine_mcp_not_exclusive").is_none());
    r.finish().await;
}
