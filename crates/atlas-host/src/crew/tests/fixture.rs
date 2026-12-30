//! What every crew test shares: a real hostd, fake agent binaries, and a builder for the shell a
//! fake agent runs to talk back to hostd through the hook endpoint (what `claude` does for real).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::HostClient;
use crate::server::ServeOpts;

/// A crew-server hostd on `dir`, ready to take commands. The daemon dies with the test runtime.
pub(super) async fn daemon(dir: &Path) -> HostClient {
    daemon_with(dir, None).await
}

/// [`daemon`] on a server that has isolation installed and no helper (`ServeOpts::isolation_fault`).
pub(super) async fn daemon_with_fault(dir: &Path, fault: &str) -> HostClient {
    start(
        dir,
        ServeOpts {
            crew_host: true,
            mobile_loopback: true,
            isolation_fault: Some(fault.to_string()),
            ..Default::default()
        },
    )
    .await
}

/// [`daemon`] whose crewmates run as their own users through the helper `isolation` names.
pub(super) async fn daemon_with(
    dir: &Path,
    isolation: Option<crate::crew::spawn::layout::Setup>,
) -> HostClient {
    start(
        dir,
        ServeOpts {
            crew_host: true,
            mobile_loopback: true,
            isolation,
            ..Default::default()
        },
    )
    .await
}

/// Serve `opts` on `dir` and connect, once the daemon this directory had (a restart is `shutdown` and the next
/// `daemon`) has let go of its socket and its pid file: a daemon started before that finds the lock held, ends with
/// "another atlas hostd is running" and nobody ever connects. A server that ends before a client got in is a failed start and says why,
/// instead of leaving the connect loop to run out its minute with the error thrown away.
pub(super) async fn start(dir: &Path, opts: ServeOpts) -> HostClient {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    while !ended(dir) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let d = dir.to_path_buf();
    let serving = tokio::spawn(async move { crate::server::serve_with(&d, opts).await });
    for _ in 0..1200 {
        if let Ok(c) = HostClient::connect_dir(dir, "test").await {
            return c;
        }
        if serving.is_finished() {
            panic!("hostd did not start: {:?}", serving.await);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("hostd did not start");
}

/// Write `script` as an executable `<dir>/bin/<name>` (a `#!/bin/sh` is prepended) and return its path.
pub(super) fn fake_agent(dir: &Path, name: &str, script: &str) -> PathBuf {
    let bin_dir = dir.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let path = bin_dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Hold for a whole test that overrides the agent binary (`runner::set_test_agent_bin`): the
/// override is process-wide, so tests that set it must not overlap.
pub(super) async fn lock_agent_bin() -> tokio::sync::MutexGuard<'static, ()> {
    crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await
}

/// Make the next tasks run `bin` instead of the real agent. Pair with [`lock_agent_bin`] and clear
/// with `set_test_agent_bin(None)` at the end.
pub(super) fn use_agent_bin(bin: &Path) {
    crate::crew::runner::set_test_agent_bin(Some(&bin.to_string_lossy()));
}

/// Create a crewmate that runs `claude` without approvals and return its id.
pub(super) async fn create_crewmate(client: &HostClient, name: &str) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "claude", "approval": "auto"}),
        )
        .await
        .expect("crewmate_create failed");
    v["id"].as_str().expect("no id").to_string()
}

/// Wait up to `timeout` for a task on `crewmate_id` to reach `state`. Polls every 250 ms.
/// A task that ends in another final state, or never gets there, fails with the task as hostd
/// last reported it (state, result, error): a timeout alone said nothing about the one CI
/// failure of `crewmate_list_last_and_queued` (PR #106, macOS runner).
pub(super) async fn wait_task_state(
    client: &HostClient,
    crewmate_id: &str,
    task_id: &str,
    state: &str,
    timeout: Duration,
) -> Value {
    let start = std::time::Instant::now();
    let mut last = Value::Null;
    loop {
        let v = client
            .call("crewmate_tasks", json!({"id": crewmate_id, "limit": 20}))
            .await
            .expect("crewmate_tasks failed");
        if let Some(t) = v["tasks"]
            .as_array()
            .and_then(|tasks| tasks.iter().find(|t| t["id"] == task_id))
        {
            let now = t["state"].as_str().unwrap_or("");
            if now == state {
                return t.clone();
            }
            if matches!(now, "done" | "failed" | "cancelled") {
                panic!("task {task_id} ended '{now}', expected '{state}': {t}");
            }
            last = t.clone();
        }
        if start.elapsed() > timeout {
            panic!(
                "task {task_id} did not reach state '{state}' within {timeout:?}; last seen: {last}"
            );
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Wait up to `timeout` for `crewmate_list` to return the crewmate with at least one trigger.
pub(super) async fn wait_crewmate_triggers(
    client: &HostClient,
    crewmate_id: &str,
    timeout: Duration,
) -> Value {
    let start = std::time::Instant::now();
    loop {
        let v = client.call("crewmate_list", json!({})).await.unwrap();
        if let Some(c) = v["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == crewmate_id)
            && c["triggers"].as_array().is_some_and(|t| !t.is_empty())
        {
            return c.clone();
        }
        if start.elapsed() > timeout {
            panic!("crewmate triggers never appeared");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The shell of a fake `claude`: a sequence of hook posts to hostd, then exit. Replaces the curl
/// scripts every test used to copy. Payloads are built with serde, so no quoting by hand.
///
/// ```ignore
/// let bin = fake_agent(tmp.path(), "claude", &Hooks::new().tool("bash", json!({"command": "ls"})).done("ok").script());
/// ```
#[derive(Default)]
pub(super) struct Hooks {
    sh: String,
}

impl Hooks {
    pub(super) fn new() -> Self {
        Self::default()
    }

    /// Wait `secs` before the next step.
    pub(super) fn sleep(mut self, secs: u32) -> Self {
        self.sh.push_str(&format!("sleep {secs}\n"));
        self
    }

    /// Raw shell between the hooks: what the fake agent itself runs (a call it makes, a marker it leaves).
    pub(super) fn shell(mut self, sh: &str) -> Self {
        self.sh.push_str(sh);
        self.sh.push('\n');
        self
    }

    /// A `pre_tool_use` hook: the agent is about to run `tool`.
    pub(super) fn tool(self, tool: &str, input: Value) -> Self {
        self.post(json!({"event": "pre_tool_use", "tool_name": tool, "tool_input": input}))
    }

    /// The agent's last message: the task ends `done` with `text` as its result.
    pub(super) fn done(self, text: &str) -> Self {
        self.post(json!({"event": "agent_end", "will_continue": false, "text": text}))
    }

    /// One hook post with `payload` for this task's pane.
    pub(super) fn post(mut self, payload: Value) -> Self {
        // Single-quoted in the shell (`'` closed, escaped and reopened): the payload is never expanded.
        let quoted = payload.to_string().replace('\'', "'\\''");
        self.sh.push_str(&format!(
            "PAYLOAD='{quoted}'\n\
             ${{CURL:-curl}} -s -X POST \"http://127.0.0.1:${{ATLAS_HOOK_PORT}}/hook/claude\" \\\n  \
             -H \"X-Atlas-Hook-Token: ${{ATLAS_HOOK_TOKEN}}\" -H \"Content-Type: application/json\" \\\n  \
             -d \"{{\\\"pane_key\\\":\\\"${{ATLAS_PANE_KEY}}\\\",\\\"payload\\\":$PAYLOAD}}\" || true\n"
        ));
        self
    }

    /// The whole script: waits for the hook endpoint file, runs the steps, exits 0.
    pub(super) fn script(&self) -> String {
        self.script_after("")
    }

    /// [`script`](Self::script) with `before` (shell) run first, whether or not the hook endpoint exists: how a fake
    /// agent leaves a marker or counts itself before it reports.
    pub(super) fn script_after(&self, before: &str) -> String {
        format!(
            "{before}\nif [ -f \"$ATLAS_HOOK_ENDPOINT\" ]; then\n. \"$ATLAS_HOOK_ENDPOINT\"\n{}fi\nexit 0",
            self.sh
        )
    }
}

/// No daemon holds `dir`: its socket is gone and its pid file goes after the lock on it is released.
fn ended(dir: &Path) -> bool {
    !crate::paths::socket(dir).exists() && !crate::paths::pid(dir).exists()
}

/// Stop the daemon of `client` (in `dir`) and wait until a new one can take its place and the old one has written its
/// last line. Its socket and its pid file are gone (the pid file goes after the lock on it is released: a daemon started
/// before that fails to bind and `daemon` never connects), and none of its runners is still ending a task. The old hub
/// lives on in this process, unlike a daemon that exited, so a runner that was starting or ending its task when the stop
/// came writes its state a moment later, over what the test put on disk meanwhile. A task parked on a card or in an
/// engine turn has none left to wait for: from here the old hub writes nothing more, as a process that is gone (the next
/// daemon ends the engine of that turn, and its runner would call the task failed).
pub(super) async fn stop_daemon(client: impl std::borrow::Borrow<HostClient>, dir: &Path) {
    let old = crate::crew::hub::TEST_HUBS
        .lock()
        .iter()
        .rev()
        .find(|(d, _)| d == dir)
        .map(|(_, h)| h.clone());
    client.borrow().call("shutdown", json!({})).await.ok();
    drop(client);
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    loop {
        let gone = ended(dir);
        let quiet = old
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .is_none_or(|hub| {
                let store = &hub.crew.store;
                store.list_crewmates().iter().all(|c| {
                    hub.crew.runners.running_tasks(&c.id).iter().all(|t| {
                        // Nothing more to write: parked on a card, or in an engine turn (`kill_all` ends terminals
                        // only; a stopped daemon's process takes its engines with it).
                        hub.crew.turn_cancels.lock().contains_key(t)
                            || store.task(&c.id, t).is_some_and(|t| {
                                t.state == crate::crew::store::TaskState::WaitingAction
                            })
                    })
                })
            });
        if gone && quiet {
            if let Some(hub) = old.as_ref().and_then(std::sync::Weak::upgrade) {
                hub.crew.store.freeze();
            }
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the daemon in {} did not stop (socket and pid file gone: {gone}, runners quiet: {quiet})",
            dir.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Put a bare task `task_id` on the crewmate's log (a capture attaches to a task that exists) and
/// return its id.
pub(super) fn log_task(dir: &Path, crewmate_id: &str, task_id: &str) -> String {
    let store = crate::crew::store::CrewStore::new(dir);
    let mut t = crate::crew::store::Task::new("test", "look");
    t.id = task_id.to_string();
    store.append_task(crewmate_id, &t).unwrap();
    task_id.to_string()
}

/// [`log_task`] for a task that is `running`: the tools an agent calls through the hook server need a live task (#951), and a
/// bare one has no agent to end it.
pub(super) fn log_live_task(dir: &Path, crewmate_id: &str, task_id: &str) -> String {
    let store = crate::crew::store::CrewStore::new(dir);
    let mut t = crate::crew::store::Task::new("test", "look");
    t.id = task_id.to_string();
    t.state = crate::crew::store::TaskState::Running;
    store.append_task(crewmate_id, &t).unwrap();
    task_id.to_string()
}

/// The running hub of the hostd in `dir`, to call a start path (a tick, a trigger, a task finishing) in process.
/// The turn of `task` is running while it makes a call (no agent is behind the tasks of these tests: a stored task is
/// registered by hand), which is what the decision route asks of an engine crewmate's call.
pub(super) fn register_turn(dir: &Path, task: &str) {
    if let Some(hub) = crate::crew::hub::TEST_HUBS
        .lock()
        .iter()
        .rev()
        .find(|(d, _)| d == dir)
        .and_then(|(_, h)| h.upgrade())
    {
        hub.crew
            .turn_cancels
            .lock()
            .entry(task.to_string())
            .or_insert_with(crate::crew::engine::TurnCancel::new);
    }
}

pub(crate) async fn hub_of(dir: &Path) -> std::sync::Arc<crate::server::Hub> {
    for _ in 0..200 {
        let found = crate::crew::hub::TEST_HUBS
            .lock()
            .iter()
            .rev()
            .find(|(d, _)| d == dir)
            .and_then(|(_, h)| h.upgrade());
        if let Some(h) = found {
            return h;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no hub for {}", dir.display());
}
