//! One crewmate's status (#685): `crewmate_pause`, `crewmate_resume` and `crewmate_archive`. A paused crewmate
//! has its running task cancelled (error `paused`) and its queue held, nothing starts work for it, the others
//! keep running; an archived one also refuses tasks (`crew.crewmate.archived`) and keeps every file. The status
//! is a file of its own and survives a restart. Every path that starts work asks `CrewHub::may_start`: one
//! test per path below (`start_path_*`), each against a crewmate that is held and one that is not.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::crew::hub::Hold;
use crate::crew::store::{Status, TaskState};
use crate::server::Hub;
use atlas_core::progress::Coded;

async fn tasks_of(client: &HostClient, id: &str) -> Vec<Value> {
    client
        .call("crewmate_tasks", json!({"id": id, "limit": 50}))
        .await
        .unwrap()["tasks"]
        .as_array()
        .unwrap()
        .clone()
}

async fn task(client: &HostClient, id: &str, prompt: &str) -> String {
    client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": prompt, "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn task_state(client: &HostClient, id: &str, task: &str) -> String {
    tasks_of(client, id)
        .await
        .iter()
        .find(|t| t["id"] == task)
        .unwrap()["state"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn listed(client: &HostClient, id: &str) -> Value {
    client.call("crewmate_list", json!({})).await.unwrap()["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

async fn status_of(client: &HostClient, id: &str) -> String {
    listed(client, id).await["status"]
        .as_str()
        .expect("crewmate_list has `status`")
        .to_string()
}

async fn set_status(client: &HostClient, cmd: &str, id: &str) -> Value {
    client.call(cmd, json!({"id": id})).await.unwrap()
}

fn coded(e: &anyhow::Error) -> &Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"))
}

async fn set_triggers(client: &HostClient, id: &str, triggers: Value) {
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": triggers}),
        )
        .await
        .unwrap();
}

async fn until<T>(what: &str, mut f: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// How long a start path gets to show it started something it must not.
const QUIET: Duration = Duration::from_millis(800);

/// A hostd, two crewmates (`held`, which the test pauses, and `free`) and a fake agent that finishes at once, or
/// hangs while the file `hang` exists. Nothing here is about the server's kill switch.
struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    _tmp: tempfile::TempDir,
    dir: std::path::PathBuf,
    client: HostClient,
    hub: Arc<Hub>,
    hang: std::path::PathBuf,
    held: String,
    free: String,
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
        let held = create_crewmate(&client, "Held").await;
        let free = create_crewmate(&client, "Free").await;
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _tmp: tmp,
            dir,
            client,
            hub,
            hang,
            held,
            free,
        }
    }

    async fn pause_held(&self) {
        assert_eq!(
            set_status(&self.client, "crewmate_pause", &self.held).await,
            json!({"id": self.held, "status": "paused"})
        );
    }

    /// The free crewmate got `n` tasks from a start path, and the held one none, however long we look.
    async fn only_free_started(&self, n: usize) {
        let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
        while tasks_of(&self.client, &self.free).await.len() != n {
            assert!(
                std::time::Instant::now() < deadline,
                "the free crewmate should have {n} tasks: {:?}",
                tasks_of(&self.client, &self.free).await
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(QUIET).await;
        assert!(
            tasks_of(&self.client, &self.held).await.is_empty(),
            "a paused crewmate got a task"
        );
        assert_eq!(tasks_of(&self.client, &self.free).await.len(), n);
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::runner::set_test_agent_bin(None);
    }
}

// ── what the commands do ─────────────────────────────────────────────────────

// #685: pausing one crewmate cancels its running task, holds its queue (a new task still queues), and the others
// keep running; resuming runs the queue.
#[tokio::test(flavor = "multi_thread")]
async fn pausing_one_crewmate_cancels_its_task_holds_its_queue_and_leaves_the_others_running() {
    let r = Rig::new().await;
    std::fs::write(&r.hang, "").unwrap();
    let running = task(&r.client, &r.held, "first").await;
    let queued = task(&r.client, &r.held, "second").await;
    wait_task_state(
        &r.client,
        &r.held,
        &running,
        "running",
        atlas_core::scaling::HANG,
    )
    .await;

    r.pause_held().await;
    let cancelled = wait_task_state(
        &r.client,
        &r.held,
        &running,
        "cancelled",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(cancelled["error"], "paused", "{cancelled}");

    // The other crewmate runs a task to its end while this one is held.
    std::fs::remove_file(&r.hang).unwrap();
    let other = task(&r.client, &r.free, "unaffected").await;
    wait_task_state(
        &r.client,
        &r.free,
        &other,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;

    // A new task for the held crewmate queues behind the held one; nothing starts.
    let later = task(&r.client, &r.held, "third").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    for t in [&queued, &later] {
        assert_eq!(task_state(&r.client, &r.held, t).await, "queued");
    }
    let me = listed(&r.client, &r.held).await;
    assert_eq!(me["status"], "paused", "{me}");
    assert_eq!(me["state"], "idle", "{me}");
    assert_eq!(me["queued"], 2, "{me}");
    assert_eq!(status_of(&r.client, &r.free).await, "active");
    // The server's own switch is not what holds it.
    let list = r.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["paused"], false);

    assert_eq!(
        set_status(&r.client, "crewmate_resume", &r.held).await,
        json!({"id": r.held, "status": "active"})
    );
    wait_task_state(
        &r.client,
        &r.held,
        &queued,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    wait_task_state(
        &r.client,
        &r.held,
        &later,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    r.client.call("shutdown", json!({})).await.ok();
}

// Tapping a button twice, or resuming a crewmate that is not held, changes nothing and audits once.
#[tokio::test(flavor = "multi_thread")]
async fn pause_resume_and_archive_are_idempotent_and_audited_with_who_asked() {
    let r = Rig::new().await;
    let id = &r.held;
    assert_eq!(status_of(&r.client, id).await, "active");
    set_status(&r.client, "crewmate_resume", id).await;
    set_status(&r.client, "crewmate_pause", id).await;
    set_status(&r.client, "crewmate_pause", id).await;
    assert_eq!(status_of(&r.client, id).await, "paused");
    set_status(&r.client, "crewmate_archive", id).await;
    set_status(&r.client, "crewmate_archive", id).await;
    // Pausing an archived crewmate does not lift the archive.
    assert_eq!(
        set_status(&r.client, "crewmate_pause", id).await["status"],
        "archived"
    );
    // Resume works from a held state, once.
    assert_eq!(
        set_status(&r.client, "crewmate_resume", id).await["status"],
        "active"
    );
    set_status(&r.client, "crewmate_resume", id).await;
    assert_eq!(status_of(&r.client, id).await, "active");

    let audit = r
        .client
        .call("crewmate_audit", json!({"id": id, "limit": 50}))
        .await
        .unwrap();
    let entries: Vec<&Value> = audit["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"].as_str().unwrap().starts_with("crewmate_"))
        .collect();
    let kinds: Vec<(&str, &str)> = entries
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["from"].as_str().unwrap()))
        .collect();
    // One entry per change, with the status it left (newest first, as the audit reads).
    let mut want = vec![
        ("crewmate_paused", "active"),
        ("crewmate_archived", "paused"),
        ("crewmate_resumed", "archived"),
    ];
    let mut got = kinds.clone();
    got.sort();
    want.sort();
    assert_eq!(got, want, "{audit}");
    assert!(entries.iter().all(|e| e["device"] == "desktop"), "{audit}");
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_owner_changes_a_status_and_an_unknown_crewmate_is_refused() {
    let r = Rig::new().await;
    // An atlas process inside the crewmate's agent names itself `crewmate:<id>` (HostClient, from its env).
    let own = HostClient::connect_dir(&r.dir, &format!("crewmate:{}", r.free))
        .await
        .unwrap();
    for cmd in ["crewmate_pause", "crewmate_resume", "crewmate_archive"] {
        let e = own.call(cmd, json!({"id": r.held})).await.unwrap_err();
        assert!(format!("{e:#}").contains("only the owner"), "{cmd}: {e:#}");
    }
    assert_eq!(status_of(&r.client, &r.held).await, "active");
    let e = r
        .client
        .call("crewmate_pause", json!({"id": "nobody"}))
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("not found"), "{e:#}");
    assert!(!r.dir.join("crew").join("nobody").exists());
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_status_change_is_pushed_to_every_client_and_info_names_the_capability() {
    let r = Rig::new().await;
    let info = r.client.call("info", json!({})).await.unwrap();
    assert!(
        info["caps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == "crewmate_status"),
        "{info}"
    );
    let second = HostClient::connect_dir(&r.dir, "second").await.unwrap();
    let mut events = second.events();
    r.pause_held().await;
    let ev = tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let e = events.recv().await.unwrap();
            if e["ev"] == "crewmate_updated" {
                return (*e).clone();
            }
        }
    })
    .await
    .expect("no crewmate_updated reached the second client");
    assert_eq!(ev["crewmate_id"], r.held.as_str());
    r.client.call("shutdown", json!({})).await.ok();
}

// ── archived ─────────────────────────────────────────────────────────────────

// #685 acceptance: an archived crewmate refuses `crewmate_task` with a code, keeps every file, still lists its
// triggers as the owner set them (they start nothing), and `crewmate_resume` brings it back.
#[tokio::test(flavor = "multi_thread")]
async fn an_archived_crewmate_refuses_tasks_with_its_code_keeps_every_file_and_resume_restores_it()
{
    let r = Rig::new().await;
    let id = &r.held;
    r.client
        .call("crewmate_memory_set", json!({"id": id, "text": "remember"}))
        .await
        .unwrap();
    set_triggers(
        &r.client,
        id,
        json!([{"id": "wh", "kind": {"type": "webhook", "token": "tok-arch"},
                "enabled": true, "prompt": "hook: {{event}}"}]),
    )
    .await;
    let done = task(&r.client, id, "before").await;
    wait_task_state(&r.client, id, &done, "done", atlas_core::scaling::HANG).await;
    let files = |p: &Path| {
        let mut v: Vec<_> = std::fs::read_dir(p)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let before = files(&r.dir.join("crew").join(id));

    assert_eq!(
        set_status(&r.client, "crewmate_archive", id).await,
        json!({"id": id, "status": "archived"})
    );
    let e = r
        .client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "after", "source": "test"}),
        )
        .await
        .unwrap_err();
    let c = coded(&e);
    assert_eq!(c.code, "crew.crewmate.archived", "{e:#}");
    assert_eq!(serde_json::Value::Object(c.args.clone()), json!({"id": id}));
    assert_eq!(c.message, format!("crewmate {id} is archived"));
    assert_eq!(
        tasks_of(&r.client, id).await.len(),
        1,
        "the refused task was not stored"
    );

    // Nothing was removed: the definition, the task log, the memory, and the triggers as the owner set them.
    let after = files(&r.dir.join("crew").join(id));
    for f in &before {
        assert!(after.contains(f), "{f} is gone: {after:?}");
    }
    assert_eq!(
        r.client
            .call("crewmate_memory", json!({"id": id}))
            .await
            .unwrap()["text"],
        "remember"
    );
    let me = listed(&r.client, id).await;
    assert_eq!(me["status"], "archived", "{me}");
    assert_eq!(me["triggers"][0]["enabled"], true, "{me}");
    // Its webhook starts nothing while archived.
    let resp = super::untrusted::post_webhook(&r.dir, id, "tok-arch", "x").await;
    assert!(resp.contains("503"), "{resp}");
    assert_eq!(tasks_of(&r.client, id).await.len(), 1);

    set_status(&r.client, "crewmate_resume", id).await;
    let again = task(&r.client, id, "restored").await;
    wait_task_state(&r.client, id, &again, "done", atlas_core::scaling::HANG).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// A paused crewmate, unlike an archived one, still takes a task: it waits for the resume.
#[tokio::test(flavor = "multi_thread")]
async fn a_paused_crewmate_still_takes_a_task_and_it_waits() {
    let r = Rig::new().await;
    r.pause_held().await;
    let t = task(&r.client, &r.held, "wait for me").await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(task_state(&r.client, &r.held, &t).await, "queued");
    set_status(&r.client, "crewmate_resume", &r.held).await;
    wait_task_state(&r.client, &r.held, &t, "done", atlas_core::scaling::HANG).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// ── the file ─────────────────────────────────────────────────────────────────

// #685: the status is `status.json` beside the crewmate, never a field of `crewmate.json` (a rolled-back hostd
// rewrites that file and drops what it does not know), and it survives a restart: a queued task stays queued.
#[tokio::test(flavor = "multi_thread")]
async fn the_status_is_its_own_file_and_survives_a_restart_of_hostd() {
    let r = Rig::new().await;
    let dir = r.dir.clone();
    r.pause_held().await;
    set_status(&r.client, "crewmate_archive", &r.free).await;
    let queued = task(&r.client, &r.held, "held across the restart").await;

    let held_dir = dir.join("crew").join(&r.held);
    let stored: Value =
        serde_json::from_slice(&std::fs::read(held_dir.join("status.json")).unwrap()).unwrap();
    assert_eq!(stored["status"], "paused", "{stored}");
    let definition: Value =
        serde_json::from_slice(&std::fs::read(held_dir.join("crewmate.json")).unwrap()).unwrap();
    assert!(definition.get("status").is_none(), "{definition}");

    r.client.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let client = daemon(&dir).await;
    assert_eq!(status_of(&client, &r.held).await, "paused");
    assert_eq!(status_of(&client, &r.free).await, "archived");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        task_state(&client, &r.held, &queued).await,
        "queued",
        "recovery started a held queue"
    );
    set_status(&client, "crewmate_resume", &r.held).await;
    wait_task_state(&client, &r.held, &queued, "done", atlas_core::scaling::HANG).await;
    client.call("shutdown", json!({})).await.ok();
}

// A status file this hostd cannot read, or one that names a status it does not know (a newer hostd wrote it), does
// not mean `active`: the crewmate stays held until the owner resumes it, and the old bytes are kept aside.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_or_unknown_status_holds_the_crewmate_until_it_is_resumed() {
    let r = Rig::new().await;
    let held_dir = r.dir.join("crew").join(&r.held);
    for bytes in [&b"{\"sta"[..], &b"{\"status\":\"sleeping\"}"[..]] {
        std::fs::write(held_dir.join("status.json"), bytes).unwrap();
        assert_eq!(status_of(&r.client, &r.held).await, "paused");
        assert_eq!(r.hub.crew.may_start(&r.held), Err(Hold::Paused));
        // A task still queues, and does not run.
        let t = task(&r.client, &r.held, "held").await;
        tokio::time::sleep(QUIET).await;
        assert_eq!(task_state(&r.client, &r.held, &t).await, "queued");
        // The owner's resume is the way out: the bytes are kept, the crewmate runs again.
        set_status(&r.client, "crewmate_resume", &r.held).await;
        wait_task_state(&r.client, &r.held, &t, "done", atlas_core::scaling::HANG).await;
        assert_eq!(status_of(&r.client, &r.held).await, "active");
        let kept: Vec<_> = std::fs::read_dir(&held_dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("status.json.corrupt-")
            })
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read(kept[0].path()).unwrap(), bytes);
        std::fs::remove_file(kept[0].path()).unwrap();
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// ── may_start ────────────────────────────────────────────────────────────────

// The one question: the server's switch first, then the crewmate's own status, and it says which holds it.
#[tokio::test(flavor = "multi_thread")]
async fn may_start_names_what_holds_a_crewmate_in_order() {
    let r = Rig::new().await;
    let (hub, id) = (&r.hub, r.held.as_str());
    assert_eq!(hub.crew.may_start(id), Ok(()));

    r.pause_held().await;
    assert_eq!(hub.crew.may_start(id), Err(Hold::Paused));
    assert_eq!(hub.crew.may_start(&r.free), Ok(()), "the other is not held");

    set_status(&r.client, "crewmate_archive", id).await;
    assert_eq!(hub.crew.may_start(id), Err(Hold::Archived));

    // The server's own switch comes first, whatever the crewmate's status is.
    r.client.call("crew_pause", json!({})).await.unwrap();
    assert_eq!(hub.crew.may_start(id), Err(Hold::Server));
    assert_eq!(hub.crew.may_start(&r.free), Err(Hold::Server));
    r.client.call("crew_resume", json!({})).await.unwrap();
    assert_eq!(hub.crew.may_start(id), Err(Hold::Archived));

    set_status(&r.client, "crewmate_resume", id).await;
    assert_eq!(hub.crew.may_start(id), Ok(()));
    assert_eq!(hub.crew.store.crewmate_status(id), Status::Active);
    r.client.call("shutdown", json!({})).await.ok();
}

// The crew-wide resume does not lift one crewmate's own pause.
#[tokio::test(flavor = "multi_thread")]
async fn resuming_the_crew_does_not_resume_a_paused_crewmate() {
    let r = Rig::new().await;
    r.pause_held().await;
    r.client.call("crew_pause", json!({})).await.unwrap();
    let t = task(&r.client, &r.held, "still held").await;
    r.client.call("crew_resume", json!({})).await.unwrap();
    let other = task(&r.client, &r.free, "runs").await;
    wait_task_state(
        &r.client,
        &r.free,
        &other,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    tokio::time::sleep(QUIET).await;
    assert_eq!(task_state(&r.client, &r.held, &t).await, "queued");
    r.client.call("shutdown", json!({})).await.ok();
}

// ── one test per path that starts work ───────────────────────────────────────

// A queued task (`runner::enqueue`, which `crewmate_task`, Telegram and a restart's recovery end in) is
// `pausing_one_crewmate_…` and `the_status_is_its_own_file_…` above.

// A routine (a schedule trigger since #690, `triggers::tick_schedule`): a due routine of a held crewmate is skipped, not queued for later.
#[tokio::test(flavor = "multi_thread")]
async fn start_path_routine() {
    let r = Rig::new().await;
    // hostd's own ticker runs beside the test, and its first tick (retried while hostd recovers) falls inside this setup:
    // a routine it found due fired before the pause, or a second time beside the tick below. A yearly one that just ran
    // is due only for the clock the test chooses.
    let now = crate::crew::now_s();
    for id in [&r.held, &r.free] {
        r.client
            .call(
                "crewmate_routine_set",
                json!({"id": id, "routines": [
                    {"id": "r1", "cron": "0 0 1 1 *", "prompt": "routine", "enabled": true,
                     "last_run": now}]}),
            )
            .await
            .unwrap();
    }
    r.pause_held().await;
    crate::crew::triggers::tick_schedule(&r.hub, now + 366 * 86_400);
    r.only_free_started(1).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// A schedule trigger and an interval trigger (`triggers::tick_schedule`).
#[tokio::test(flavor = "multi_thread")]
async fn start_path_schedule_and_interval() {
    let r = Rig::new().await;
    for id in [&r.held, &r.free] {
        set_triggers(
            &r.client,
            id,
            json!([
                {"id": "cron", "kind": {"type": "schedule", "cron": "* * * * *"},
                 "enabled": true, "prompt": "cron"},
                {"id": "every", "kind": {"type": "interval", "every_secs": 3600},
                 "enabled": true, "prompt": "every"}
            ]),
        )
        .await;
    }
    r.pause_held().await;
    // A new interval trigger starts counting when it is saved: two hours on, both are due.
    crate::crew::triggers::tick_schedule(&r.hub, crate::crew::now_s() + 7200);
    r.only_free_started(2).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// A webhook (`triggers::webhook::handle`): the caller is told it was not taken (503), nothing is stored.
#[tokio::test(flavor = "multi_thread")]
async fn start_path_webhook() {
    let r = Rig::new().await;
    for (id, tok) in [(&r.held, "tok-held"), (&r.free, "tok-free")] {
        set_triggers(
            &r.client,
            id,
            json!([{"id": "wh", "kind": {"type": "webhook", "token": tok},
                    "enabled": true, "prompt": "hook: {{event}}"}]),
        )
        .await;
    }
    r.pause_held().await;
    let held = super::untrusted::post_webhook(&r.dir, &r.held, "tok-held", "x").await;
    assert!(held.contains("503"), "{held}");
    let free = super::untrusted::post_webhook(&r.dir, &r.free, "tok-free", "x").await;
    assert!(free.contains("204"), "{free}");
    r.only_free_started(1).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// A crewmate chain (`triggers::on_task_finished`): a finished crewmate does not start a held one.
#[tokio::test(flavor = "multi_thread")]
async fn start_path_chain() {
    let r = Rig::new().await;
    let from = create_crewmate(&r.client, "Source").await;
    for id in [&r.held, &r.free] {
        set_triggers(
            &r.client,
            id,
            json!([{"id": "chain", "kind": {"type": "crewmate", "from_crewmate": from, "on": "done"},
                    "enabled": true, "prompt": "{{event}}"}]),
        )
        .await;
    }
    r.pause_held().await;
    crate::crew::triggers::on_task_finished(&r.hub, &from, "t-source", TaskState::Done);
    r.only_free_started(1).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// A service trigger (`triggers::service::check`, every 30 s) fires through the same gate.
#[tokio::test(flavor = "multi_thread")]
async fn start_path_service() {
    use crate::crew::triggers::service::{State, check};
    let r = Rig::new().await;
    let project = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(project.path().join(".logs")).unwrap();
    std::fs::write(
        project.path().join(".logs").join("web.log"),
        "crash: boom\n",
    )
    .unwrap();
    for id in [&r.held, &r.free] {
        set_triggers(
            &r.client,
            id,
            json!([{"id": "svc", "kind": {"type": "service", "project_dir": project.path(),
                                          "service": "web", "on": "failed"},
                    "enabled": true, "prompt": "{{event}}"}]),
        )
        .await;
    }
    r.pause_held().await;
    for id in [&r.held, &r.free] {
        let crewmate = r.hub.crew.store.load_crewmate(id).unwrap();
        let mut states = std::collections::HashMap::from([("svc".to_string(), State::Running)]);
        check(
            &r.hub,
            id,
            &crewmate.triggers[0],
            &project.path().to_string_lossy(),
            "web",
            "failed",
            &mut states,
        );
    }
    r.only_free_started(1).await;
    r.client.call("shutdown", json!({})).await.ok();
}

// A watched file (`triggers::file_watch`): its watchers start with hostd, so the triggers are in place across a
// restart; a change, then the watcher's 5 s debounce.
#[tokio::test(flavor = "multi_thread")]
async fn start_path_file() {
    let r = Rig::new().await;
    let watched = tempfile::tempdir().unwrap();
    for id in [&r.held, &r.free] {
        set_triggers(
            &r.client,
            id,
            json!([{"id": "file", "kind": {"type": "file", "path": watched.path()},
                    "enabled": true, "prompt": "changed: {{event}}"}]),
        )
        .await;
    }
    r.pause_held().await;
    r.client.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let before = crate::crew::triggers::test_watching(&format!("{}:file", r.free)).0;
    let client = daemon(&r.dir).await;
    // The watcher starts on hostd's first rescan and never sees a change made before it watches:
    // write only once it runs (the hook counts the watchers started in this process).
    until("the free crewmate's watcher", async || {
        (crate::crew::triggers::test_watching(&format!("{}:file", r.free)).0 > before).then_some(())
    })
    .await;
    std::fs::write(watched.path().join("a.txt"), "x").unwrap();
    until("the free crewmate's task from the file", async || {
        (!tasks_of(&client, &r.free).await.is_empty()).then_some(())
    })
    .await;
    assert!(
        tasks_of(&client, &r.held).await.is_empty(),
        "a paused crewmate got a file task"
    );
    client.call("shutdown", json!({})).await.ok();
}

// A task sent on Telegram (`/task <name> <text>`) goes through the same rule as `crewmate_task`: an archived crewmate
// refuses it and says so, a paused one queues it and it waits.
#[tokio::test(flavor = "multi_thread")]
async fn start_path_telegram() {
    use super::attachments::{daemon_with_telegram_speaking, fake_telegram, wait_for};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let first = daemon(&dir).await;
    let archived = create_crewmate(&first, "Gone").await;
    let paused = create_crewmate(&first, "Held").await;
    set_status(&first, "crewmate_archive", &archived).await;
    set_status(&first, "crewmate_pause", &paused).await;
    first.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let msg = |id: i64, text: &str| json!({"update_id": id, "message": {"message_id": id, "chat": {"id": 42}, "text": text}});
    let updates = json!([msg(1, "/task Gone hello"), msg(2, "/task Held hello")]);
    let (base, _paths, sent) = fake_telegram(updates, vec![], 0).await;
    let client = daemon_with_telegram_speaking(&dir, &base, "en").await;
    wait_for("the replies", || (sent.lock().len() >= 2).then_some(())).await;
    let sent = sent.lock().clone();
    assert_eq!(
        sent[0],
        format!("Not queued: crewmate {archived} is archived")
    );
    assert!(
        sent[1].starts_with("Held has it. Task ") && sent[1].ends_with(" queued."),
        "{sent:?}"
    );
    assert!(tasks_of(&client, &archived).await.is_empty());
    let held = tasks_of(&client, &paused).await;
    assert_eq!(held.len(), 1);
    assert_eq!(held[0]["state"], "queued", "{held:?}");
    client.call("shutdown", json!({})).await.ok();
}
