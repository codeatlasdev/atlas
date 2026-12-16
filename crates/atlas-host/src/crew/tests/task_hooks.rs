//! A hook call of a crewmate that is not its own Linux user is bound to its task by a token of that task (issue #1091):
//! hostd forgets the token when the task ends, so what the task left running is refused, and a task's token does not
//! speak for a sibling's pane. Through a real hostd and a real terminal agent (a fake `claude` that posts as the real one
//! does, with what hostd put in its environment).

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, lock_agent_bin, log_live_task, use_agent_bin,
    wait_task_state,
};

/// POST `body` to `path` of the hostd in `dir` with `token`; the status code.
pub(super) async fn post_with(dir: &std::path::Path, token: &str, path: &str, body: Value) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let port = endpoint
        .lines()
        .find_map(|l| l.strip_prefix("ATLAS_HOOK_PORT="))
        .unwrap();
    let body = body.to_string();
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let req = format!(
        "POST {path} HTTP/1.1\r\nContent-Length: {}\r\nX-Atlas-Hook-Token: {token}\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut r = String::new();
    s.read_to_string(&mut r).await.unwrap();
    r.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// A hostd with a crewmate that is not its own Linux user and a live sibling task, and a terminal agent that keeps the
/// token it was given and posts `my_tasks` with it: once for its own pane, once for the sibling's. Returns once its task is done.
struct Run {
    dir: std::path::PathBuf,
    client: crate::HostClient,
    id: String,
    task: String,
    sibling: String,
    run: std::path::PathBuf,
    _tmp: tempfile::TempDir,
}

impl Run {
    fn read(&self, f: &str) -> String {
        std::fs::read_to_string(self.run.join(f)).unwrap_or_default()
    }
}

async fn run_agent() -> Run {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let run = tmp.path().join("run");
    std::fs::create_dir_all(&run).unwrap();
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "NoIso").await;
    let sibling = log_live_task(&dir, &id, "sibling-task");
    let call = |pane: &str, out: &str| {
        format!(
            "curl -s -o /dev/null -w '%{{http_code}}' -X POST \"http://127.0.0.1:$ATLAS_HOOK_PORT/crew/{id}/my_tasks\" \
             -H \"X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN\" -d \"{{\\\"pane_key\\\":\\\"{pane}\\\"}}\" > {run}/{out}",
            run = run.display()
        )
    };
    let script = Hooks::new()
        .shell(&format!(
            "printf %s \"$ATLAS_HOOK_TOKEN\" > {}/token",
            run.display()
        ))
        .shell(&call("$ATLAS_PANE_KEY", "own"))
        .shell(&call(&format!("crew:{id}:{sibling}"), "forged"))
        .done("finished")
        .script();
    use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
    let task = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    crate::crew::runner::set_test_agent_bin(None);
    Run {
        dir,
        client,
        id,
        task,
        sibling,
        run,
        _tmp: tmp,
    }
}

// What a task left running (a background job, a detached shell) still holds the token it was started with. It is not hostd's
// global token, and it is refused once the task has ended, on every route and for every pane.
#[tokio::test(flavor = "multi_thread")]
async fn what_an_ended_task_left_behind_is_refused() {
    let _bin = lock_agent_bin().await;
    let r = run_agent().await;
    assert_eq!(
        r.read("own"),
        "200",
        "a live task is served for its own pane"
    );

    let token = r.read("token");
    assert!(token.len() >= 16, "the agent got a token: {token:?}");
    let (id, own, sibling) = (
        &r.id,
        crate::crew::pane::key(&r.id, &r.task),
        crate::crew::pane::key(&r.id, &r.sibling),
    );
    for (path, body) in [
        (format!("/crew/{id}/set_ui"), json!({"pane_key": own})),
        (format!("/crew/{id}/my_tasks"), json!({})),
        (format!("/crew/{id}/set_ui"), json!({"pane_key": sibling})),
        (
            "/hook/claude".to_string(),
            json!({"pane_key": own, "payload": {"event": "pre_tool_use"}}),
        ),
    ] {
        let status = post_with(&r.dir, &token, &path, body).await;
        assert_eq!(status, 401, "a leftover of an ended task posting to {path}");
    }
    let global = std::fs::read_to_string(crate::paths::hook_endpoint(&r.dir)).unwrap();
    assert!(
        !global.contains(&token),
        "a task is not handed hostd's global token"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// While two tasks of one crewmate run, a task's token does not speak for the other's pane.
#[tokio::test(flavor = "multi_thread")]
async fn a_live_task_cannot_speak_for_a_sibling_with_its_token() {
    let _bin = lock_agent_bin().await;
    let r = run_agent().await;
    assert_eq!(
        r.read("own"),
        "200",
        "a live task is served for its own pane"
    );
    assert_eq!(
        r.read("forged"),
        "403",
        "its token does not speak for a sibling's pane"
    );
    // The crewmate list says why: a crewmate that is not its own user is not bound by the kernel (desktop and phone settings).
    let list = r.client.call("crewmate_list", json!({})).await.unwrap();
    let listed = list["crewmates"]
        .as_array()
        .and_then(|l| l.iter().find(|c| c["id"] == r.id.as_str()))
        .unwrap_or_else(|| panic!("{list}"));
    assert_eq!(listed["hook_task_unbound"], json!(true), "{listed}");
    r.client.call("shutdown", json!({})).await.ok();
}

// A crash leaves the endpoint file of a task that was running (its token died with hostd). Starting hostd deletes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_deletes_the_endpoint_files_a_crash_left() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Crashed").await;
    let store = crate::crew::store::CrewStore::new(&dir);
    let stale =
        crate::crew::task_hooks::write_endpoint(&store, &id, "gone", 1, "dead-token-dead-token")
            .unwrap();
    assert!(stale.exists());
    crate::crew::runner::recover(&*super::fixture::hub_of(&dir).await);
    assert!(!stale.exists(), "the file of a task whose token is gone");
    client.call("shutdown", json!({})).await.ok();
}

// A live upgrade hands the terminals to the new hostd with their agents untouched. The agent of a task the old hostd was running is
// then an orphan of the run recovery replaces: its token died with the old hostd, and the resumed run starts an agent of its own with a
// token and endpoint file of its own. Recovery ends the old one, so two agents never act on one task.
#[tokio::test(flavor = "multi_thread")]
async fn recovery_ends_an_agent_the_old_hostd_left_running_and_the_resumed_run_has_a_working_token()
{
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Upgraded").await;
    let task = log_live_task(&dir, &id, "t-upgrade");
    // The old agent: a process of the old run in the task's pane, as the takeover leaves it in `hub.sessions`.
    let pane = crate::crew::pane::key(&id, &task);
    let old = client
        .call(
            "pty_create",
            json!({"cwd": tmp.path(), "argv": ["sleep", "600"], "scope": {"pane_key": pane}}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    // The owner's own terminal (no task's pane), adopted by the same upgrade: recovery leaves it alone.
    let terminal = client
        .call(
            "pty_create",
            json!({"cwd": tmp.path(), "argv": ["sleep", "600"], "scope": {"pane_key": "owner-terminal"}}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    let hub = super::fixture::hub_of(&dir).await;
    let session = hub.sessions.lock().get(&old).cloned().unwrap();
    let owners = hub.sessions.lock().get(&terminal).cloned().unwrap();
    assert!(session.exited().is_none(), "the old agent is alive");

    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("resumed").script(),
    ));
    crate::crew::runner::recover(&hub);

    // The resumed run reports with its own token and endpoint file, and finishes.
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "resumed", "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    let start = std::time::Instant::now();
    while session.exited().is_none() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the agent of the replaced run is still running"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // Why the agent went, in the crewmate's audit; and the owner's terminal is still running.
    let ended = super::hook_binding::audit(&client, Some(&id), "agent_ended").await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["task_id"], json!(task), "{ended:?}");
    assert_eq!(ended[0]["reason"], "recovered", "{ended:?}");
    assert!(
        owners.exited().is_none(),
        "recovery ended a terminal that is no task's pane"
    );
    owners.kill().await;
    client.call("shutdown", json!({})).await.ok();
}

// A live upgrade that handed the agent's token over with its terminal leaves the agent running: the task stays `running` (not
// queued again, not counted as a restart), nothing is audited as ended, and the agent finishes the task with the token it has.
#[tokio::test(flavor = "multi_thread")]
async fn recovery_keeps_an_agent_whose_token_came_with_it_and_the_task_it_finishes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Upgraded").await;
    let task = log_live_task(&dir, &id, "t-kept");
    let pane = crate::crew::pane::key(&id, &task);
    let pty = client
        .call(
            "pty_create",
            json!({"cwd": tmp.path(), "argv": ["sleep", "600"], "scope": {"pane_key": pane}}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    let hub = super::fixture::hub_of(&dir).await;
    let session = hub.sessions.lock().get(&pty).cloned().unwrap();
    // What the successor's `restore` makes of the handed tokens.
    let handed = json!([{"crewmate": id, "task": task, "token": "handed-token-handed-token"}]);
    hub.crew.task_hooks.restore(
        &hub.crew.store,
        &handed,
        1,
        &[crate::crew::pane::key(&id, &task)].into(),
    );
    crate::crew::runner::recover(&hub);

    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(session.exited().is_none(), "recovery ended the agent");
    let t = hub.crew.store.task(&id, &task).unwrap();
    assert_eq!(t.state, crate::crew::store::TaskState::Running, "{t:?}");
    assert_eq!((t.restarts, t.resumed), (0, false), "{t:?}");
    assert!(
        super::hook_binding::audit(&client, Some(&id), "agent_ended")
            .await
            .is_empty()
    );
    assert!(
        crate::crew::task_hooks::endpoint_file(&hub.crew.store, &id, &task).exists(),
        "the endpoint file stays"
    );

    // Its next hook call is served with the token it had, and its `done` ends the task and the agent.
    let status = post_with(
        &dir,
        "handed-token-handed-token",
        "/hook/claude",
        json!({"pane_key": pane, "payload": {"event": "agent_end", "will_continue": false, "text": "kept"}}),
    )
    .await;
    assert!(status < 300, "{status}");
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["result"], "kept", "{done}");
    assert_eq!(done["restarts"].as_u64().unwrap_or(0), 0, "{done}");
    assert!(
        !crate::crew::task_hooks::endpoint_file(&hub.crew.store, &id, &task).exists(),
        "its endpoint file goes with the task"
    );
    let start = std::time::Instant::now();
    while session.exited().is_none() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the agent runs on"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    client.call("shutdown", json!({})).await.ok();
}
