//! Per-crewmate egress (#693) through a real hostd, a real spawn helper and a real provisioning service (`spawn::testing`):
//! only `nft`, `useradd` and the resolver are replaced (the rig's provisioning host keeps what each user's egress came to and
//! resolves names from a table the test edits). The rules those requests become, and what the real `nft` does with them,
//! are `spawn::provision`'s tests and the root end-to-end test (`scripts/crew-e2e.sh`).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::fixture::{Hooks, daemon_with, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::egress::{REFRESH_EVERY, tick};
use crate::crew::spawn::testing::{Rig, rig};

struct World {
    rig: Rig,
    _tmp: tempfile::TempDir,
    hostd: std::path::PathBuf,
    client: HostClient,
    id: String,
    user: String,
}

async fn world() -> World {
    let rig = rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(rig.setup())).await;
    let id = client
        .call(
            "crewmate_create",
            json!({"name": "Ana", "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let user = crate::crew::spawn::validate::user_for(&id).unwrap();
    World {
        rig,
        _tmp: tmp,
        hostd,
        client,
        id,
        user,
    }
}

impl World {
    async fn set(&self, rules: Value, egress: Option<Value>) -> anyhow::Result<Value> {
        let mut args = json!({"scope": "crewmate", "id": self.id, "rules": rules});
        if let Some(e) = egress {
            args["egress"] = e;
        }
        self.client.call("crew_policy_set", args).await
    }

    async fn get(&self) -> Value {
        self.client
            .call(
                "crew_policy_get",
                json!({"scope": "crewmate", "id": self.id}),
            )
            .await
            .unwrap()
    }

    async fn audit(&self, kind: &str) -> Vec<Value> {
        let v = self
            .client
            .call(
                "crewmate_audit",
                json!({"id": self.id, "kind": kind, "limit": 100}),
            )
            .await
            .unwrap();
        v["entries"].as_array().unwrap().clone()
    }

    /// What the provisioning service last applied for the crewmate.
    fn applied(
        &self,
    ) -> Option<(
        crate::crew::spawn::egress::Spec,
        crate::crew::spawn::egress::Applied,
    )> {
        self.rig.egress.lock().get(&self.user).cloned()
    }

    async fn set_triggers(&self, triggers: Value) {
        self.client
            .call(
                "crewmate_triggers_set",
                json!({"id": self.id, "triggers": triggers}),
            )
            .await
            .unwrap();
    }

    async fn run_task(&self) {
        let v = self
            .client
            .call(
                "crewmate_task",
                json!({"id": self.id, "prompt": "hi", "source": "test"}),
            )
            .await
            .unwrap();
        let task = v["task"]["id"].as_str().unwrap().to_string();
        wait_task_state(
            &self.client,
            &self.id,
            &task,
            "done",
            atlas_core::scaling::HANG,
        )
        .await;
    }
}

/// An automatic trigger that does not fire while a test runs (29 February).
const INTERVAL: fn() -> Value = || json!([{"id": "t1", "kind": {"type": "schedule", "cron": "0 0 29 2 *"}, "enabled": true, "prompt": "p"}]);

// The owner's `egress` section is applied at once, shown back with the default filled in, and recorded: what the service
// resolved (`hosts`), the ports, ssh, and why.
#[tokio::test(flavor = "multi_thread")]
async fn an_egress_section_is_applied_when_the_policy_is_set_and_the_applied_set_is_audited() {
    let w = world().await;
    w.rig
        .resolver
        .set("prod.example.com", &["203.0.113.7", "203.0.113.9"]);
    let reply = w
        .set(
            json!([]),
            Some(json!({"ssh": "deny", "deny_hosts": ["prod.example.com", "198.51.100.0/24"], "allow_ports": [8080]})),
        )
        .await
        .unwrap();
    assert_eq!(
        reply["egress"],
        json!({"ssh": "deny", "deny_hosts": ["prod.example.com", "198.51.100.0/24"], "allow_ports": [8080]})
    );
    assert_eq!(reply["egress_effective"]["ssh"], "deny", "{reply}");
    assert_eq!(
        reply["egress_applied"]["hosts"],
        json!({"198.51.100.0/24": ["198.51.100.0/24"], "prod.example.com": ["203.0.113.7", "203.0.113.9"]})
    );
    assert_eq!(reply["egress_applied"]["ports"], json!([80, 443, 8080]));
    assert!(reply.get("egress_error").is_none(), "{reply}");

    // The service got exactly what the policy says.
    let (spec, applied) = w.applied().expect("the service applied nothing");
    assert!(!spec.ssh && spec.allow_ports == [8080], "{spec:?}");
    assert_eq!(
        applied.hosts["prod.example.com"],
        ["203.0.113.7", "203.0.113.9"]
    );

    let audit = w.audit("egress_applied").await;
    assert_eq!(audit.len(), 1, "{audit:?}");
    let e = &audit[0];
    assert_eq!(e["crewmate_id"], w.id.as_str());
    assert_eq!(e["ssh"], false);
    assert_eq!(
        e["hosts"]["prod.example.com"],
        json!(["203.0.113.7", "203.0.113.9"])
    );
    assert_eq!(e["ports"], json!([80, 443, 8080]));
    assert_eq!(e["why"], "policy");
    // The change itself is in the audit as the owner's, section included.
    let changed = w.audit("config_changed").await;
    assert!(
        changed
            .iter()
            .any(|c| c["field"] == "policy" && c["egress"]["ssh"] == "deny"),
        "{changed:?}"
    );

    // `crew_policy_get` says the same.
    let got = w.get().await;
    assert_eq!(got["egress"]["deny_hosts"][0], "prod.example.com");
    assert_eq!(got["egress_effective"]["allow_ports"], json!([8080]));
}

// What cannot be applied is refused when it is written and nothing is saved or sent; a rules-only call keeps the section,
// `null` removes it; only a crewmate's own file carries it.
#[tokio::test(flavor = "multi_thread")]
async fn an_egress_section_that_cannot_be_applied_is_refused_and_one_left_out_is_kept() {
    let w = world().await;
    for (what, egress) in [
        (
            "a scheme and a port",
            json!({"deny_hosts": ["https://prod.example.com:443"]}),
        ),
        (
            "this machine's own address",
            json!({"deny_hosts": ["127.0.0.1"]}),
        ),
        ("port 22 beside ssh", json!({"allow_ports": [22]})),
        ("an unknown key", json!({"deny": []})),
        ("a word that is no ssh", json!({"ssh": "maybe"})),
    ] {
        let e = w.set(json!([]), Some(egress)).await.unwrap_err();
        assert!(!format!("{e:#}").is_empty(), "{what}");
        assert!(w.applied().is_none(), "{what}: the service heard of it");
        assert!(
            !w.hostd
                .join("crew/policy/crewmates")
                .join(format!("{}.json", w.id))
                .exists(),
            "{what}: a file was written"
        );
    }
    // Not for the crew's or a project's file.
    let e = w
        .client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [], "egress": {"ssh": "deny"}}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("egress"), "{e:#}");

    w.set(json!([]), Some(json!({"ssh": "deny"})))
        .await
        .unwrap();
    // The owner edits its rules and says nothing of egress: the network rules stay.
    let kept = w.set(json!([]), None).await.unwrap();
    assert_eq!(kept["egress"], json!({"ssh": "deny"}), "{kept}");
    assert!(w.get().await["egress"]["ssh"] == "deny");
    // `null` removes it; the default (this crewmate has no trigger: ssh allowed) applies again.
    let cleared = w.set(json!([]), Some(Value::Null)).await.unwrap();
    assert!(cleared["egress"].is_null(), "{cleared}");
    assert_eq!(cleared["egress_effective"]["ssh"], "allow", "{cleared}");
    assert!(w.applied().unwrap().0.ssh);
}

// Default for a crewmate something starts by itself: SSH denied (its git goes over HTTPS with the GitHub App's credential);
// the owner's word wins either way. It is in force when the task starts, not only when the policy was last written.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_with_an_automatic_trigger_starts_its_tasks_with_ssh_denied_unless_the_owner_says_otherwise()
 {
    let _bin_lock = lock_agent_bin().await;
    let w = world().await;
    // The helper pins the agent's PATH to the engine folders: `curl` is named by path.
    w.rig.engine(
        "claude",
        &format!("CURL=/usr/bin/curl; {}", Hooks::new().done("ok").script()),
    );

    // No trigger: a person drives it, ssh is what it always was.
    w.run_task().await;
    assert!(w.applied().unwrap().0.ssh, "no trigger, no change");
    assert_eq!(w.get().await["egress_effective"]["ssh"], "allow");

    // A trigger: SSH is denied at once, with nothing written in the policy and no task needed.
    w.set_triggers(INTERVAL()).await;
    assert_eq!(w.get().await["egress_effective"]["ssh"], "deny");
    assert!(
        !w.applied().unwrap().0.ssh,
        "the trigger change applies at once"
    );
    w.run_task().await;
    let (spec, applied) = w.applied().unwrap();
    assert!(
        !spec.ssh && !applied.ssh && applied.ports == [80, 443],
        "{spec:?} {applied:?}"
    );
    let audit = w.audit("egress_applied").await;
    assert_eq!(audit[0]["ssh"], false, "{audit:?}");
    assert_eq!(audit[0]["why"], "triggers");

    // The owner allows it on purpose.
    w.set(json!([]), Some(json!({"ssh": "allow"})))
        .await
        .unwrap();
    assert!(w.applied().unwrap().0.ssh);
    w.run_task().await;
    assert!(
        w.applied().unwrap().0.ssh,
        "the owner's word wins over the default"
    );

    // A trigger that is switched off is not automatic.
    w.set(json!([]), Some(Value::Null)).await.unwrap();
    w.set_triggers(json!([{"id": "t1", "kind": {"type": "schedule", "cron": "0 0 29 2 *"}, "enabled": false, "prompt": "p"}])).await;
    assert_eq!(w.get().await["egress_effective"]["ssh"], "allow");
}

// nftables matches addresses, so a denied name is refreshed: every `REFRESH_EVERY` the crewmate's rules are written again
// and the audit records the set when it changed, and only then. The clock is the test's.
#[tokio::test(flavor = "multi_thread")]
async fn a_denied_name_is_resolved_again_on_a_timer_and_a_change_of_address_is_audited_once() {
    let w = world().await;
    w.rig.resolver.set("prod.example.com", &["203.0.113.7"]);
    w.set(json!([]), Some(json!({"deny_hosts": ["prod.example.com"]})))
        .await
        .unwrap();
    assert_eq!(w.audit("egress_applied").await.len(), 1);
    let hub = hub_of(&w.hostd).await;
    let t0 = Instant::now();
    let at = |secs: u64| t0 + Duration::from_secs(secs);
    let run_tick = |now: Instant| {
        let hub = hub.clone();
        async move {
            tokio::task::spawn_blocking(move || tick(&hub, now))
                .await
                .unwrap()
        }
    };

    // Not due yet: nothing is asked of the service.
    w.rig.resolver.set("prod.example.com", &["203.0.113.8"]);
    run_tick(at(10)).await;
    assert_eq!(
        w.applied().unwrap().1.hosts["prod.example.com"],
        ["203.0.113.7"],
        "not due: the old addresses stand"
    );

    // Due: the name is resolved again, the new address replaces the old and the audit says so.
    run_tick(at(REFRESH_EVERY.as_secs() + 1)).await;
    assert_eq!(
        w.applied().unwrap().1.hosts["prod.example.com"],
        ["203.0.113.8"]
    );
    let audit = w.audit("egress_applied").await;
    assert_eq!(audit.len(), 2, "{audit:?}");
    assert_eq!(
        audit[0]["hosts"]["prod.example.com"],
        json!(["203.0.113.8"])
    );
    assert_eq!(audit[0]["why"], "refresh");

    // Due again with the same answer: applied, not news.
    run_tick(at(2 * REFRESH_EVERY.as_secs() + 5)).await;
    assert_eq!(w.audit("egress_applied").await.len(), 2);
    // The resolver is gone for a while: the last addresses stay denied, and the audit names what did not resolve.
    w.rig.resolver.forget("prod.example.com");
    run_tick(at(3 * REFRESH_EVERY.as_secs() + 10)).await;
    assert_eq!(
        w.applied().unwrap().1.hosts["prod.example.com"],
        ["203.0.113.8"]
    );
    let audit = w.audit("egress_applied").await;
    assert_eq!(
        audit[0]["unresolved"],
        json!(["prod.example.com"]),
        "{audit:?}"
    );
}

// A project cloned over SSH, for a crewmate whose network has no SSH: the task says so, with what to do, before git waits
// on a refused connection. (A GitHub `git@github.com:` URL is cloned over HTTPS, so it is never in the way.)
#[tokio::test(flavor = "multi_thread")]
async fn a_task_on_an_ssh_project_of_a_crewmate_without_ssh_fails_with_the_fix_not_with_a_git_error()
 {
    let w = world().await;
    w.set_triggers(INTERVAL()).await;
    w.client
        .call(
            "crewmate_update",
            json!({"id": w.id, "project": {"kind": "git", "url": "git@gitlab.example.com:o/r.git"}}),
        )
        .await
        .unwrap();
    let v = w
        .client
        .call(
            "crewmate_task",
            json!({"id": w.id, "prompt": "hi", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&w.client, &w.id, &task, "failed", atlas_core::scaling::HANG).await;
    let tasks = w
        .client
        .call("crewmate_tasks", json!({"id": w.id, "limit": 5}))
        .await
        .unwrap();
    let error = tasks["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task.as_str())
        .unwrap()["error"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        error.contains("cloned over SSH")
            && error.contains("https://")
            && error.contains("crew_policy_set"),
        "{error}"
    );
}

// A task never starts under the old rule: the apply before every task reads the triggers as they are on disk now, whatever
// path changed them (an `add_trigger` card the owner accepted, an import) and whether or not the apply on the change worked.
#[tokio::test(flavor = "multi_thread")]
async fn the_apply_before_a_task_reads_the_triggers_as_they_are_now() {
    let _bin_lock = lock_agent_bin().await;
    let w = world().await;
    w.rig.engine(
        "claude",
        &format!("CURL=/usr/bin/curl; {}", Hooks::new().done("ok").script()),
    );
    w.run_task().await;
    assert!(w.applied().unwrap().0.ssh);
    // The trigger arrives behind the handler's back: the service still holds the old rule.
    let store = crate::crew::store::CrewStore::new(&w.hostd);
    let mut c = store.load_crewmate(&w.id).unwrap();
    c.triggers = serde_json::from_value(INTERVAL()).unwrap();
    store.save_crewmate(&c).unwrap();
    assert!(
        w.applied().unwrap().0.ssh,
        "control: nothing has applied it yet"
    );
    w.run_task().await;
    assert!(
        !w.applied().unwrap().0.ssh,
        "the task started with SSH still allowed"
    );
}

// F8: SSH is denied for a task the owner did not start, whatever triggers the crewmate has. A crewmate with no trigger runs
// a task another crewmate delegated to it: its chain denies SSH while that task runs, and the owner's next task has it back.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_the_owner_did_not_start_runs_with_ssh_denied_on_a_crewmate_with_no_trigger() {
    let _bin_lock = lock_agent_bin().await;
    let w = world().await;
    w.rig.engine(
        "claude",
        &format!("CURL=/usr/bin/curl; {}", Hooks::new().done("ok").script()),
    );
    // The owner's task: ssh stays what it was.
    w.run_task().await;
    assert!(
        w.applied().unwrap().0.ssh,
        "control: an owner's task on a crewmate with no trigger keeps ssh"
    );
    // Another crewmate delegating (`delegate`, `crew::delegation`): the task is `delegated`.
    let parent = w
        .client
        .call(
            "crewmate_create",
            json!({"name": "Planner", "role": "r", "agent": "claude", "mode": "bypass", "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    w.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "delegation": {"rules": [
                {"id": "planner-to-ana", "from": &parent, "to": &w.id, "effect": "allow"}]}}),
        )
        .await
        .unwrap();
    let mut running = crate::crew::store::Task::new("test", "plan");
    running.state = crate::crew::store::TaskState::Running;
    running.started_at = Some(crate::crew::now_s());
    crate::crew::store::CrewStore::new(&w.hostd)
        .append_task(&parent, &running)
        .unwrap();
    let told = crate::crew::mcp::call_for_test(
        &w.hostd,
        &parent,
        &format!("crew:{parent}:{}", running.id),
        "delegate",
        json!({"to": &w.id, "objective": "hi"}),
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_str(told["content"][0]["text"].as_str().unwrap()).unwrap();
    let task = v["task"].as_str().unwrap().to_string();
    wait_task_state(&w.client, &w.id, &task, "done", atlas_core::scaling::HANG).await;
    // `done` is stored before the runner lets the task go: wait for that, seen as ssh being back.
    super::github_e2e::until("ssh back once nothing runs", async || {
        (w.get().await["egress_effective"]["ssh"] == "allow").then_some(())
    })
    .await;
    let audit = w.audit("egress_applied").await;
    assert!(
        audit
            .iter()
            .any(|e| e["why"] == "task" && e["ssh"] == false),
        "the delegated task started with ssh still allowed: {audit:?}"
    );
    // The owner's next task has ssh back.
    w.run_task().await;
    assert!(w.applied().unwrap().0.ssh, "the owner's next task");
}

// Before: two applies of one crewmate ran at once. A refresh read the rules while nothing unattended ran (ssh allowed) and
// was slow in the service; the unattended task that started meanwhile applied ssh denied and went on; the refresh then
// finished last and left ssh allowed, in the chain and in the record a capture reads, for as long as the task ran.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_refresh_cannot_finish_after_a_task_that_started_and_reopen_ssh() {
    let w = world().await;
    // The crewmate exists for the service (the first apply creates what is missing).
    w.set(json!([]), None).await.unwrap();
    let hub = hub_of(&w.hostd).await;
    let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    *w.rig.hold_set_egress.lock() = Some((arrived_tx, release_rx));
    let (h, id) = (hub.clone(), w.id.clone());
    let refresh = tokio::task::spawn_blocking(move || {
        crate::crew::egress::sync_at(&h, &id, "refresh", false, Instant::now())
    });
    tokio::task::spawn_blocking(move || arrived_rx.recv().unwrap())
        .await
        .unwrap();
    // The refresh holds the old (ssh allowed) spec inside the service. The task starts now, unattended.
    let (h, id) = (hub.clone(), w.id.clone());
    let task = tokio::task::spawn_blocking(move || {
        crate::crew::egress::sync_at(&h, &id, "task", true, Instant::now())
    });
    // Without the per-crewmate lock the task's apply is done long before this; with it, it waits for the refresh.
    tokio::time::sleep(Duration::from_millis(500)).await;
    release_tx.send(()).unwrap();
    refresh.await.unwrap().unwrap();
    task.await.unwrap().unwrap();
    assert!(
        !w.applied().unwrap().0.ssh,
        "the chain ended with ssh allowed under an unattended task"
    );
    let recorded = crate::crew::egress::read_applied(&hub.crew.store, &w.id).unwrap();
    assert!(
        !recorded.ssh,
        "the record a capture judges by ended with ssh allowed"
    );
}

// Before: a port that could not be taken at start (a socket bound and never listening is in no table) was tried again only
// when a capture asked for a port, so a stray socket that was long gone kept a port out of the pool until then. The egress
// tick takes it back.
#[tokio::test(flavor = "multi_thread")]
async fn the_egress_tick_takes_back_a_proxy_port_whose_holder_is_gone() {
    use crate::crew::capture::guard::tests::Held;
    use crate::crew::capture::guard::{PortPool, TEST_POOL};
    let w = world().await;
    let hub = hub_of(&w.hostd).await;
    // Held by a socket no table lists; it goes away before the tick.
    let held = std::sync::Arc::new(Held::new(1005, Some("atlas-cm-3f2a9c1e5b7d")).hidden());
    let pool = PortPool::bind([held.port], held.clone(), None);
    assert!(pool.slots_bound() == 0, "control: the port is held");
    TEST_POOL.set(Some(pool.clone()));
    held.socket.lock().take();
    let t0 = Instant::now();
    // Not due yet (first retry after a second): nothing changes.
    let h = hub.clone();
    tokio::task::spawn_blocking(move || tick(&h, t0))
        .await
        .unwrap();
    assert_eq!(pool.slots_bound(), 0, "not due");
    // Due, and the holder is gone: the tick binds it, with no capture asking.
    let h = hub.clone();
    tokio::task::spawn_blocking(move || tick(&h, t0 + Duration::from_secs(40)))
        .await
        .unwrap();
    assert_eq!(pool.slots_bound(), 1, "the tick did not take the port back");
    TEST_POOL.set(None);
}

// Before: `write_applied` made `crew/<id>/` again (it creates the parent of what it writes), and a sync that was in flight
// when the crewmate was deleted wrote after the delete removed the folder. The deleted crewmate came back as a folder with one
// file in it: `atlas crew uninstall` counted it ("3 crewmates" with two listed by the export) and nothing ever removed it.
// An apply must also never bring the crewmate's Linux user back (`provision` is for a crewmate that exists).
#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_crewmate_while_its_egress_is_being_applied_leaves_no_folder_no_state_and_no_user()
 {
    let w = world().await;
    w.set(json!([]), Some(json!({"deny_hosts": ["203.0.113.9"]})))
        .await
        .unwrap();
    let hub = hub_of(&w.hostd).await;
    let dir = hub.crew.store.crewmate_dir(&w.id);
    assert!(
        dir.join("egress-applied.json").exists(),
        "control: the apply wrote its record"
    );
    // A refresh is inside the service (held at a barrier) when the delete comes.
    let made_users = |w: &World| {
        w.rig
            .prov_log
            .lock()
            .iter()
            .filter(|l| l.starts_with("useradd") && l.ends_with(&w.user))
            .count()
    };
    let users_before = made_users(&w);
    let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let (arrived_tx, release_rx) = (
        parking_lot::Mutex::new(Some(arrived_tx)),
        parking_lot::Mutex::new(release_rx),
    );
    crate::crew::egress::TEST_BEFORE_APPLY.set(Some(std::sync::Arc::new(move || {
        if let Some(tx) = arrived_tx.lock().take() {
            let _ = tx.send(());
            let _ = release_rx.lock().recv();
        }
    })));
    let (h, id) = (hub.clone(), w.id.clone());
    let sync = tokio::task::spawn_blocking(move || {
        crate::crew::egress::sync_at(&h, &id, "refresh", false, Instant::now())
    });
    tokio::task::spawn_blocking(move || arrived_rx.recv().unwrap())
        .await
        .unwrap();
    let (client, id) = (w.client.clone(), w.id.clone());
    let delete =
        tokio::spawn(async move { client.call("crewmate_delete", json!({"id": id})).await });
    tokio::time::sleep(Duration::from_millis(400)).await;
    release_tx.send(()).unwrap();
    let _ = sync.await.unwrap();
    delete.await.unwrap().unwrap();
    crate::crew::egress::TEST_BEFORE_APPLY.set(None);
    assert!(
        !dir.exists(),
        "the deleted crewmate's folder is back: {:?}",
        std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>())
    );
    // Later ticks and applies find nothing to do for it and make nothing.
    let h = hub.clone();
    tokio::task::spawn_blocking(move || tick(&h, Instant::now() + REFRESH_EVERY * 2))
        .await
        .unwrap();
    assert!(
        !dir.exists(),
        "a tick made the folder again: {:?}",
        std::fs::read_dir(&dir).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>())
    );
    let h = hub.clone();
    let id = w.id.clone();
    let again = tokio::task::spawn_blocking(move || {
        crate::crew::egress::sync_at(&h, &id, "policy", false, Instant::now())
    })
    .await
    .unwrap();
    assert!(
        matches!(again, Ok(None)),
        "an apply for a deleted crewmate: {again:?}"
    );
    assert!(!dir.exists(), "a tick or an apply made the folder again");
    assert_eq!(
        made_users(&w),
        users_before,
        "the Linux user of a deleted crewmate was created again"
    );
    assert!(
        !hub.crew.egress.knows(&w.id),
        "hostd still keeps egress state for it"
    );
}
