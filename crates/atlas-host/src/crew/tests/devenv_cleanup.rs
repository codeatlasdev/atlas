//! What a crewmate's next message says while the task before it is being cleaned up, and when the queue moves on (#1543).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::devenv::{HANG, ZELVO, audit_of, git, repo_with_profile, start_redis};
use super::fixture::{
    Hooks, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin, wait_task_state,
};
use super::guards::{crewmate_on, send, task_of};
use crate::HostClient;
use crate::crew::devenv::{self, TEST_ATLAS};

// ── what the next message says while a task that ended is being cleaned up (#1543) ────────────

/// An `atlas` whose `down` is `down`, a shell body: the services of a task that is over take that long to stop.
fn atlas_that_stops(root: &Path, down: &str) {
    let script = format!(
        "case \"$1\" in\n  down) {down} ;;\n  run) while [ \"$1\" != \"--\" ]; do shift; done; shift; exec \"$@\" ;;\nesac\nexit 0"
    );
    let bin = fake_agent(root, "atlas", &script);
    TEST_ATLAS.set(Some(bin.to_string_lossy().into_owned()));
}

/// The task once it says `code` in `stage`.
async fn at_stage(client: &HostClient, id: &str, task: &str, code: &str) -> Value {
    let start = std::time::Instant::now();
    loop {
        let t = task_of(client, id, task).await;
        if t["stage"]["code"] == code {
            return t;
        }
        assert!(start.elapsed() < HANG, "never said {code}: {t}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn crewmate_state_of(client: &HostClient, id: &str) -> Value {
    client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()["state"]
        .clone()
}

// The owner sent "oi" and the thread showed only "x Edit" under it, the header said Working: the task before it had
// ended and hostd was still stopping what it started.
#[tokio::test(flavor = "multi_thread")]
async fn the_next_message_says_the_previous_task_is_being_cleaned_up_and_nobody_reads_working() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let go = tmp.path().join("go");
    atlas_that_stops(
        tmp.path(),
        &format!("while [ ! -f {} ]; do sleep 0.05; done", go.display()),
    );
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&start_redis()).done("Done.").script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let first = send(&client, &id, "work").await;
    wait_task_state(&client, &id, &first, "done", HANG).await;

    let next = send(&client, &id, "oi").await;
    let waiting = at_stage(&client, &id, &next, "cleaning_previous").await;
    assert_eq!(waiting["state"], "queued");
    assert_eq!(waiting["stage"]["after"], json!(first));
    assert!(waiting["stage"]["since"].as_u64().unwrap() > 0, "{waiting}");
    assert_eq!(crewmate_state_of(&client, &id).await, "idle");

    std::fs::write(&go, "").unwrap();
    let done = wait_task_state(&client, &id, &next, "done", HANG).await;
    assert!(done.get("stage").is_none(), "{done}");
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
}

// One tree for the crewmate: services that will not stop hold the next task out of it, and both tasks say so. A time
// limit alone would start it beside them.
#[tokio::test(flavor = "multi_thread")]
async fn services_that_will_not_stop_hold_the_next_task_out_of_the_tree_and_say_so() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let go = tmp.path().join("go");
    atlas_that_stops(tmp.path(), &format!("[ -f {} ] || sleep 600", go.display()));
    devenv::TEST_DOWN_LIMIT.set(Some(Duration::from_millis(300)));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&start_redis()).done("Done.").script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = crewmate_on(&client, &proj).await;
    let first = send(&client, &id, "work").await;
    wait_task_state(&client, &id, &first, "done", HANG).await;
    let next = send(&client, &id, "oi").await;

    let held = at_stage(&client, &id, &next, "cleanup_stuck").await;
    assert_eq!(held["state"], "queued");
    assert_eq!(held["stage"]["after"], json!(first));
    let ended = task_of(&client, &id, &first).await;
    assert_eq!(
        ended["steps"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| { s["text"].as_str().unwrap().contains("did not stop") })
            .count(),
        1,
        "the first task says it once: {ended}"
    );
    assert!(
        !audit_of(&client, &id, "devenv_stop_failed")
            .await
            .is_empty()
    );
    // A late cancel of the ended task does not rewrite how it ended.
    client
        .call("crewmate_cancel", json!({"id": id, "task": first}))
        .await
        .unwrap();
    assert_eq!(task_of(&client, &id, &first).await["state"], "done");
    // Past several limits it is still out of the tree.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let still = task_of(&client, &id, &next).await;
    assert_eq!(still["state"], "queued", "{still}");
    assert!(still.get("started_at").is_none(), "{still}");

    // They stop: the next try of hostd's lets it in.
    std::fs::write(&go, "").unwrap();
    wait_task_state(&client, &id, &next, "done", HANG).await;
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
    devenv::TEST_DOWN_LIMIT.set(None);
}

// hostd restarted while the services of an ended task would not stop: the new one holds the tree from its first moment,
// not only once a stop of its own has failed.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_during_a_stop_that_fails_still_holds_the_next_task_out_of_the_tree() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let proj = repo_with_profile(tmp.path(), ZELVO);
    let go = tmp.path().join("go");
    atlas_that_stops(tmp.path(), &format!("[ -f {} ] || sleep 600", go.display()));
    devenv::TEST_DOWN_LIMIT.set(Some(Duration::from_millis(300)));
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().shell(&start_redis()).done("Done.").script(),
    ));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = crewmate_on(&client, &proj).await;
    let first = send(&client, &id, "work").await;
    wait_task_state(&client, &id, &first, "done", HANG).await;
    super::fixture::stop_daemon(client, &dir).await;

    let client = daemon(&dir).await;
    // Sent before the new hostd's first stop can have failed.
    let next = send(&client, &id, "oi").await;
    let held = at_stage(&client, &id, &next, "cleanup_stuck").await;
    assert_eq!(held["stage"]["after"], json!(first));
    assert!(held.get("started_at").is_none(), "{held}");
    assert_eq!(crewmate_state_of(&client, &id).await, "idle");

    std::fs::write(&go, "").unwrap();
    wait_task_state(&client, &id, &next, "done", HANG).await;
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
    devenv::TEST_DOWN_LIMIT.set(None);
}

/// A first task done whose services will not stop (until `go` exists), and a second one held behind it.
struct Held {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    tmp: tempfile::TempDir,
    client: HostClient,
    id: String,
    first: String,
    next: String,
}

impl Held {
    async fn new() -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let proj = repo_with_profile(tmp.path(), ZELVO);
        let go = tmp.path().join("go");
        atlas_that_stops(tmp.path(), &format!("[ -f {} ] || sleep 600", go.display()));
        devenv::TEST_DOWN_LIMIT.set(Some(Duration::from_millis(300)));
        devenv::TEST_HYGIENE.set(Some(tmp.path().join("registry")));
        use_agent_bin(&fake_agent(
            tmp.path(),
            "claude",
            &Hooks::new()
                .shell(&start_redis())
                .shell(&format!(
                    "echo \"$ATLAS_PORT_OFFSET\" >> '{}'",
                    tmp.path().join("ports").display()
                ))
                .done("Done.")
                .script(),
        ));
        let client = daemon(&tmp.path().join("hostd")).await;
        let id = crewmate_on(&client, &proj).await;
        let first = send(&client, &id, "work").await;
        wait_task_state(&client, &id, &first, "done", HANG).await;
        let next = send(&client, &id, "oi").await;
        Self {
            _bin: bin,
            tmp,
            client,
            id,
            first,
            next,
        }
    }

    /// The work folder of the first task, as its record names it.
    async fn work(&self) -> PathBuf {
        let hub = hub_of(&self.tmp.path().join("hostd")).await;
        let record = hub
            .crew
            .store
            .crewmate_dir(&self.id)
            .join("devenv")
            .join(format!("{}.json", self.first));
        let v: Value = serde_json::from_str(&std::fs::read_to_string(record).unwrap()).unwrap();
        PathBuf::from(v["work"].as_str().unwrap())
    }

    async fn end(self) {
        std::fs::write(self.tmp.path().join("go"), "").unwrap();
        self.client.call("shutdown", json!({})).await.ok();
        crate::crew::runner::set_test_agent_bin(None);
        TEST_ATLAS.set(None);
        devenv::TEST_DOWN_LIMIT.set(None);
        devenv::TEST_GIVE_UP.set(None);
        devenv::TEST_HYGIENE.set(None);
    }
}

// The task deleted its own folder: `atlas down` cannot even start there, and the queue was stuck behind it for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_work_folder_that_is_gone_with_nothing_of_it_alive_counts_as_stopped() {
    let r = Held::new().await;
    at_stage(&r.client, &r.id, &r.next, "cleanup_stuck").await;
    std::fs::remove_dir_all(r.work().await).unwrap();
    // The folder was the project itself: the next task leaves the queue and says the project is gone.
    let next = wait_task_state(&r.client, &r.id, &r.next, "failed", HANG).await;
    assert!(
        next["error"].as_str().unwrap().contains("project"),
        "{next}"
    );
    r.end().await;
}

// Gone folder, but the machine's process registry still knows a live service of it: it is not said to have stopped.
#[tokio::test(flavor = "multi_thread")]
async fn a_work_folder_that_is_gone_with_a_service_still_alive_does_not_count_as_stopped() {
    use atlas_core::hygiene::{Kind, Owner, Registry, Root};
    let r = Held::new().await;
    at_stage(&r.client, &r.id, &r.next, "cleanup_stuck").await;
    let work = r.work().await;
    let me = Owner::current();
    Registry::at(&r.tmp.path().join("registry"))
        .add_root(Root {
            session: "s".into(),
            owner: me,
            pid: me.pid,
            start: me.start,
            kind: Kind::Service,
            label: "redis".into(),
            project: Some(work.to_string_lossy().into_owned()),
            started_at: 0,
        })
        .unwrap();
    std::fs::remove_dir_all(&work).unwrap();
    // Several stop attempts later it is still held.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let t = task_of(&r.client, &r.id, &r.next).await;
    assert_eq!(t["state"], "queued", "{t}");
    r.end().await;
}

// Services that never stop do not hold the person's queue for ever: after the bound the next task runs on other ports.
#[tokio::test(flavor = "multi_thread")]
async fn services_that_never_stop_stop_holding_the_next_task_after_a_while() {
    devenv::TEST_GIVE_UP.set(Some(Duration::from_secs(1)));
    let r = Held::new().await;
    wait_task_state(&r.client, &r.id, &r.next, "done", HANG).await;
    let ended = task_of(&r.client, &r.id, &r.first).await;
    assert!(
        ended["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["text"].as_str().unwrap().contains("on other ports")),
        "{ended}"
    );
    assert!(
        !audit_of(&r.client, &r.id, "devenv_stop_gave_up")
            .await
            .is_empty()
    );
    let ports = std::fs::read_to_string(r.tmp.path().join("ports")).unwrap();
    let ports: Vec<&str> = ports.lines().collect();
    assert_eq!(ports.len(), 2, "{ports:?}");
    assert_ne!(ports[0], ports[1], "the ended task keeps its ports");
    // The retries go on, and end once the services stop.
    std::fs::write(r.tmp.path().join("go"), "").unwrap();
    let hub = hub_of(&r.tmp.path().join("hostd")).await;
    let record = hub
        .crew
        .store
        .crewmate_dir(&r.id)
        .join("devenv")
        .join(format!("{}.json", r.first));
    let start = std::time::Instant::now();
    while record.exists() {
        assert!(start.elapsed() < HANG, "the retries stopped");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    r.end().await;
}

// A tree of its own for each task (`concurrency`): the next one has nothing to wait for, and takes other ports while
// the first one's services are still stopping.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_with_a_tree_per_task_starts_the_next_one_during_cleanup_on_other_ports() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let url = super::clean_tree::remote(tmp.path());
    let src = tmp.path().join("src");
    std::fs::create_dir_all(src.join(".atlas")).unwrap();
    std::fs::write(src.join(".atlas/crew.yaml"), ZELVO).unwrap();
    git(&src, &["add", "-A"]);
    git(&src, &["commit", "-q", "-m", "profile"]);
    let go = tmp.path().join("go");
    atlas_that_stops(
        tmp.path(),
        &format!("while [ ! -f {} ]; do sleep 0.05; done", go.display()),
    );
    let ports = tmp.path().join("ports");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .shell(&start_redis())
            .shell(&format!(
                "echo \"$ATLAS_PORT_OFFSET\" >> '{}'",
                ports.display()
            ))
            .done("Done.")
            .script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Many", "role": "r", "agent": "claude", "approval": "auto",
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    client
        .call("crewmate_limits_set", json!({"id": id, "concurrency": 2}))
        .await
        .unwrap();
    for prompt in ["one", "two", "three"] {
        let task = send(&client, &id, prompt).await;
        // Each ends while every earlier one still stops its services.
        wait_task_state(&client, &id, &task, "done", HANG).await;
    }
    let seen: Vec<String> = std::fs::read_to_string(&ports)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let distinct: std::collections::BTreeSet<_> = seen.iter().collect();
    assert_eq!(distinct.len(), 3, "{seen:?}");
    std::fs::write(&go, "").unwrap();
    client.call("shutdown", json!({})).await.ok();
    crate::crew::runner::set_test_agent_bin(None);
    TEST_ATLAS.set(None);
}
