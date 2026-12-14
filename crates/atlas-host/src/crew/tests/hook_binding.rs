//! A hook call is the task that makes it (issue #951), over a real hook server, a real spawn helper and real processes
//! (`spawn::testing`): the calls of an isolated crewmate's token are served only for the live task that holds the
//! connection. The kernel's table is Linux's, so the tests that need it are `cfg(target_os = "linux")`; the ones about a
//! helper that cannot say run everywhere.

use std::path::Path;
use std::time::Duration;
#[cfg(target_os = "linux")]
use std::time::Instant;

use serde_json::{Value, json};

use super::fixture::daemon_with;
use super::isolation::{create, post};
#[cfg(target_os = "linux")]
use super::isolation::{slug_dir, user_of};
#[cfg(target_os = "linux")]
use crate::crew::spawn::protocol::{Mode, SpawnReq};
use crate::crew::spawn::testing::Rig;

/// What an agent's tool does: POST `$BODY` to `$URL` of the hook server on `$PORT` with `$TOKEN`, and say the status.
#[cfg(target_os = "linux")]
pub(super) const POST: &str = r#"import os,socket
b=os.environ["BODY"].encode()
s=socket.create_connection(("127.0.0.1",int(os.environ["PORT"])))
s.sendall(("POST %s HTTP/1.1\r\nX-Atlas-Hook-Token: %s\r\nContent-Length: %d\r\n\r\n"%(os.environ["URL"],os.environ["TOKEN"],len(b))).encode()+b)
r=b""
while True:
    c=s.recv(4096)
    if not c: break
    r+=c
"#;

#[cfg(target_os = "linux")]
pub(super) fn spawn_req(r: &Rig, id: &str, task: &str, env: &[(&str, &str)]) -> SpawnReq {
    SpawnReq {
        user: user_of(id),
        argv: vec!["claude".into()],
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        cwd: slug_dir(r, id).join("work").to_string_lossy().into_owned(),
        mode: Mode::Pipe,
        cols: 80,
        rows: 24,
        task: Some(task.into()),
    }
}

#[cfg(target_os = "linux")]
pub(super) fn call_env<'a>(
    port: &'a str,
    token: &'a str,
    path: &'a str,
    body: &'a str,
) -> [(&'static str, &'a str); 4] {
    [
        ("PORT", port),
        ("TOKEN", token),
        ("URL", path),
        ("BODY", body),
    ]
}

/// POST as a process of task `task` of crewmate `id`, started through the helper with that label as an agent of the
/// task is; the status line's code.
#[cfg(target_os = "linux")]
pub(super) async fn post_as_task(
    r: &Rig,
    id: &str,
    task: &str,
    (port, token): (&str, &str),
    path: &str,
    body: &Value,
) -> u16 {
    let py = python3().expect("these tests start their agents with python3");
    r.engine(
        "claude",
        &format!("exec {py} -c '{POST}print(r.split()[1].decode())'"),
    );
    let body = body.to_string();
    let q = spawn_req(r, id, task, &call_env(port, token, path, &body));
    let c = r.client.clone();
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let (sp, fd) = c.spawn(&q).unwrap();
        let mut out = String::new();
        std::fs::File::from(fd).read_to_string(&mut out).ok();
        c.wait_exit(sp.session);
        out.trim()
            .parse()
            .unwrap_or_else(|_| panic!("no status: {out:?}"))
    })
    .await
    .unwrap()
}

/// A call the crewmate's own token is accepted for, made as its agent makes it: from a live task of the crewmate. On
/// Linux the process is started through the helper with the task's label; elsewhere the helper cannot bind and a call
/// from anywhere is the same.
pub(super) async fn post_from_task(
    r: &Rig,
    id: &str,
    task: &str,
    (port, token): (&str, &str),
    path: &str,
    body: &Value,
) -> u16 {
    #[cfg(target_os = "linux")]
    {
        post_as_task(r, id, task, (port, token), path, body).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (r, id, task);
        post(port, token, path, body).await
    }
}

#[cfg(target_os = "linux")]
pub(super) fn python3() -> Option<String> {
    crate::crew::spawn::testing::tool("python3")
}

pub(super) async fn hook_of(hostd: &Path, id: &str) -> (String, String) {
    let store = crate::crew::store::CrewStore::new(hostd);
    let token = store.ensure_hook_token(id).unwrap();
    let endpoint = std::fs::read_to_string(hostd.join("desktop/hook-endpoint.env")).unwrap();
    let port = endpoint
        .lines()
        .find_map(|l| l.strip_prefix("ATLAS_HOOK_PORT="))
        .unwrap()
        .to_string();
    (port, token)
}

pub(super) async fn audit(client: &crate::HostClient, id: Option<&str>, kind: &str) -> Vec<Value> {
    let (method, params) = match id {
        Some(id) => (
            "crewmate_audit",
            json!({"id": id, "kind": kind, "limit": 100}),
        ),
        None => ("crew_audit", json!({"kind": kind, "limit": 100})),
    };
    let v = client.call(method, params).await.unwrap();
    v["entries"].as_array().unwrap().clone()
}

pub(super) fn reasons(entries: &[Value]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|e| e["reason"].as_str().map(str::to_string))
        .collect()
}

// The sibling case. Two live tasks of one crewmate share its user and its token; a request that names the other's
// pane is refused, the same process naming its own is served, and a process that is no task's is refused.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_task_cannot_act_as_its_sibling_and_its_own_calls_are_served() {
    if python3().is_none() {
        return;
    }
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let (a, b) = (create(&client, "A").await, create(&client, "B").await);
    // Live tasks of the store: the binding serves a task the store says is running.
    super::fixture::log_live_task(&hostd, &a, "t1");
    super::fixture::log_live_task(&hostd, &a, "t2");
    let (port, ta) = hook_of(&hostd, &a).await;
    let tok = (port.as_str(), ta.as_str());
    let ev = |t: &str| json!({"pane_key": format!("crew:{a}:{t}"), "payload": {"event": "agent_end", "text": "x"}});

    // Legit: each task as itself, on the hook route and on a route with no pane.
    assert_eq!(
        post_as_task(&r, &a, "t1", tok, "/hook/claude", &ev("t1")).await,
        204
    );
    assert_eq!(
        post_as_task(&r, &a, "t2", tok, "/hook/claude", &ev("t2")).await,
        204
    );
    assert_eq!(
        post_as_task(
            &r,
            &a,
            "t1",
            tok,
            &format!("/crew/{a}/set_profile"),
            &json!({"name": "Ana"})
        )
        .await,
        204
    );
    // The sibling: t2 names t1's pane, on the event route and on the approval route.
    assert_eq!(
        post_as_task(&r, &a, "t2", tok, "/hook/claude", &ev("t1")).await,
        403
    );
    assert_eq!(
        post_as_task(&r, &a, "t2", tok, "/hook/omp/decision", &ev("t1")).await,
        403
    );
    // A pane that names no plain task is refused too, even from a live task.
    let odd = json!({"pane_key": format!("crew:{a}:../x"), "payload": {}});
    assert_eq!(
        post_as_task(&r, &a, "t1", tok, "/hook/claude", &odd).await,
        403
    );
    // A process that is no task's: this test's own, holding a connection to the hook port.
    assert_eq!(post(&port, &ta, "/hook/claude", &ev("t1")).await, 403);
    // Another crewmate's process holding A's token is not A's task (the helper reads only A's agents: it descends from none).
    assert_eq!(
        post_as_task(&r, &b, "t1", tok, "/hook/claude", &ev("t1")).await,
        403
    );

    let refused = reasons(&audit(&client, Some(&a), "hook_refused").await);
    for code in ["other_task", "malformed_claim", "no_live_task"] {
        assert!(
            refused.iter().any(|c| c == code),
            "{code} not in {refused:?}"
        );
    }
    client.call("shutdown", json!({})).await.ok();
}

// How long a read of `/proc` takes is the load of the machine: a lookup that runs out of its time by a little is the helper being
// slow, not a verdict on the call. A task whose `agent_end` was refused for it ended as "agent exited (code 0)" with its work done
// (CI, `a_task_the_owner_did_not_start_runs_with_ssh_denied…`). The call is asked again, and what the retry says is the
// same binding as any other: a sibling's pane is still refused. A helper that stays slow, or one that ran far past its budget (a
// flood), is still a refusal, each with a reason of its own.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_lookup_that_runs_out_of_time_by_a_little_is_asked_again_and_the_binding_still_holds() {
    use crate::crew::spawn::server::Fault;
    if python3().is_none() {
        return;
    }
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let a = create(&client, "A").await;
    // Live tasks of the store: the binding serves a task the store says is running.
    super::fixture::log_live_task(&hostd, &a, "t1");
    super::fixture::log_live_task(&hostd, &a, "t2");
    let (port, ta) = hook_of(&hostd, &a).await;
    let tok = (port.as_str(), ta.as_str());
    let ev = |t: &str| json!({"pane_key": format!("crew:{a}:{t}"), "payload": {"event": "agent_end", "text": "x"}});
    let late = Duration::from_millis(1);

    r.server.fault_lookups(2, Fault::LateBy(late));
    assert_eq!(
        post_as_task(&r, &a, "t1", tok, "/hook/claude", &ev("t1")).await,
        204,
        "two slow lookups, then one that answers"
    );
    // After the retries the answer is still the kernel's: a sibling that names t1's pane is refused, as without them.
    r.server.fault_lookups(2, Fault::LateBy(late));
    assert_eq!(
        post_as_task(&r, &a, "t2", tok, "/hook/claude", &ev("t1")).await,
        403,
        "a retried call is bound like any other"
    );
    // Far past the budget is a flood, not load: refused at once, not asked again (a second lookup would have answered).
    r.server.fault_lookups(
        1,
        Fault::LateBy(crate::crew::spawn::peer_task::LOOKUP_TIME * 4),
    );
    assert_eq!(
        post_as_task(&r, &a, "t1", tok, "/hook/claude", &ev("t1")).await,
        403
    );
    // The descriptor budget is an error too, not a slow answer.
    r.server.fault_lookups(1, Fault::NoDescriptors);
    assert_eq!(
        post_as_task(&r, &a, "t1", tok, "/hook/claude", &ev("t1")).await,
        403
    );
    // A helper that stays slow is refused after a few tries.
    r.server.fault_lookups(usize::MAX, Fault::LateBy(late));
    assert_eq!(
        post_as_task(&r, &a, "t1", tok, "/hook/claude", &ev("t1")).await,
        403,
        "a helper that never answers in time is refused after a few tries"
    );
    let seen = reasons(&audit(&client, Some(&a), "hook_refused").await);
    assert!(
        seen.iter().any(|c| c == "helper_slow"),
        "a slow machine has its own reason: {seen:?}"
    );
    assert!(
        seen.iter()
            .any(|c| c.starts_with("helper_error") && c.contains("(time)")),
        "a lookup far past its budget stays an error: {seen:?}"
    );
    assert!(
        seen.iter()
            .any(|c| c.starts_with("helper_error") && c.contains("descriptors")),
        "the descriptor budget stays an error: {seen:?}"
    );
    assert!(
        !seen.iter().any(|c| c == "helper_busy"),
        "a slow lookup is not a full helper: {seen:?}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// The retry has a total time as well as a count: a helper whose every answer takes long and says `Slow` is asked until `RETRY_FOR`
// has passed, not `BUSY_TRIES` times (8 answers of 700 ms would hold the call and its places for 5.6 s).
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_answers_slow_late_every_time_is_asked_for_a_bounded_time() {
    use crate::crew::hook_binding::{BUSY_TRIES, RETRY_FOR};
    use crate::crew::spawn::protocol::Response;
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let mut setup = r.setup();
    setup.socket = tmp.path().join("slow-helper.sock");
    let answer = Duration::from_millis(700);
    let asked = helper_that_answers(&setup.socket, usize::MAX, Response::Slow, answer);
    let client = daemon_with(&hostd, Some(setup)).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    let ev =
        json!({"pane_key": format!("crew:{a}:t1"), "payload": {"event": "agent_end", "text": "x"}});
    let start = std::time::Instant::now();
    let status = tokio::time::timeout(
        Duration::from_secs(20),
        post(&port, &ta, "/hook/claude", &ev),
    )
    .await
    .expect("a slow helper must end the call");
    let took = start.elapsed();
    assert_eq!(status, 403);
    let asks = asked.load(std::sync::atomic::Ordering::SeqCst);
    assert!(
        (2..BUSY_TRIES).contains(&asks),
        "stopped by the time, not the count: {asks} asks"
    );
    assert!(
        took < RETRY_FOR + answer * 2 + Duration::from_secs(3),
        "{took:?}"
    );
    let start = std::time::Instant::now();
    loop {
        let seen = reasons(&audit(&client, Some(&a), "hook_refused").await);
        if seen.iter().any(|c| c == "helper_slow") {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "helper_slow not audited: {seen:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client.call("shutdown", json!({})).await.ok();
}

// R16's `gate_ready` route is bound like every other: the report that a turn's hooks run is only taken from the live task
// whose pane it names, so a sibling or another crewmate's process holding the token cannot mark (or probe) another task's turn.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn gate_ready_is_served_only_to_the_task_it_names() {
    if python3().is_none() {
        return;
    }
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let (a, b) = (create(&client, "A").await, create(&client, "B").await);
    let (t1, t2) = (
        super::fixture::log_live_task(&hostd, &a, "t1"),
        super::fixture::log_live_task(&hostd, &a, "t2"),
    );
    let (port, ta) = hook_of(&hostd, &a).await;
    let tok = (port.as_str(), ta.as_str());
    let path = format!("/crew/{a}/gate_ready");
    let body = |t: &str| json!({"pane_key": crate::crew::pane::key(&a, t), "nonce": "n"});

    assert_eq!(post_as_task(&r, &a, &t1, tok, &path, &body(&t1)).await, 204);
    assert_eq!(post_as_task(&r, &a, &t2, tok, &path, &body(&t1)).await, 403);
    // Another crewmate's process holding A's token is not A's task.
    assert_eq!(
        post_as_task(&r, &b, "t1", tok, &path, &body(&t1)).await,
        403
    );
    // A process that is no task's at all.
    assert_eq!(post(&port, &ta, &path, &body(&t1)).await, 403);
    client.call("shutdown", json!({})).await.ok();
}

// The leftover case. A job a task started in a session of its own survives the end of the task and still holds the
// crewmate's token: once the task's agent is gone it is refused, with the task's own pane key.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn what_an_ended_task_left_behind_is_refused_with_its_own_pane_key() {
    let (Some(py), Some(setsid)) = (python3(), crate::crew::spawn::testing::tool("setsid")) else {
        return;
    };
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    let (ready, go, out) = (
        tmp.path().join("ready"),
        tmp.path().join("go"),
        tmp.path().join("out"),
    );
    // The leftover waits for `go`, then posts as task t1 and writes the status.
    let wait_then_post = format!(
        "import os,time\nopen(os.environ[\"READY\"],\"w\").write(\"1\")\nwhile not os.path.exists(os.environ[\"GO\"]): time.sleep(0.05)\n{POST}open(os.environ[\"OUT\"],\"w\").write(r.split()[1].decode())"
    );
    r.engine(
        "claude",
        &format!("{setsid} {py} -c '{wait_then_post}' &\nwait"),
    );
    let body =
        json!({"pane_key": format!("crew:{a}:t1"), "payload": {"event": "agent_end", "text": "x"}})
            .to_string();
    let (ready_s, go_s, out_s) = (
        ready.to_string_lossy().into_owned(),
        go.to_string_lossy().into_owned(),
        out.to_string_lossy().into_owned(),
    );
    let mut env = call_env(&port, &ta, "/hook/claude", &body).to_vec();
    env.extend([
        ("READY", ready_s.as_str()),
        ("GO", go_s.as_str()),
        ("OUT", out_s.as_str()),
    ]);
    let (sp, _fd) = r.client.spawn(&spawn_req(&r, &a, "t1", &env)).unwrap();
    let start = Instant::now();
    while !ready.exists() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the job never started"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The task ends: its process group is killed, the detached job is not in it.
    r.client
        .signal(sp.session, atlas_core::sys::SIGKILL)
        .unwrap();
    let c = r.client.clone();
    tokio::task::spawn_blocking(move || c.wait_exit(sp.session))
        .await
        .unwrap();
    std::fs::write(&go, "go").unwrap();
    let start = Instant::now();
    let status = loop {
        // The job creates the file, then writes the status into it: wait for the status.
        if let Ok(s) = std::fs::read_to_string(&out)
            && !s.is_empty()
        {
            break s;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the leftover never answered"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(status, "403");
    assert_eq!(
        reasons(&audit(&client, Some(&a), "hook_refused").await),
        ["no_live_task"]
    );
    client.call("shutdown", json!({})).await.ok();
}

// F2 of the review of #1197: a task of an isolated crewmate that opens as many connections as the crewmate may have calls in
// flight and sends only their heads does not take the places of its siblings: what it holds is counted for the task the kernel
// says holds the connection (not for the crewmate alone, and not by what the pane key claims), so a sibling's call is served.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_task_holding_every_place_with_bare_heads_does_not_refuse_a_sibling() {
    let Some(py) = python3() else {
        return;
    };
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let a = create(&client, "A").await;
    super::fixture::log_live_task(&hostd, &a, "t1");
    super::fixture::log_live_task(&hostd, &a, "t2");
    let (port, ta) = hook_of(&hostd, &a).await;
    let flood = r#"import os,socket,time
socks=[]
for i in range(64):
    s=socket.create_connection(("127.0.0.1",int(os.environ["PORT"])))
    s.sendall(("POST /hook/claude HTTP/1.1\r\nX-Atlas-Hook-Token: %s\r\nContent-Length: 1000\r\n\r\n"%os.environ["TOKEN"]).encode())
    socks.append(s)
time.sleep(8)"#;
    r.engine("claude", &format!("exec {py} -c '{flood}'"));
    let env = [("PORT", port.as_str()), ("TOKEN", ta.as_str())];
    let (sp, _fd) = r.client.spawn(&spawn_req(&r, &a, "t1", &env)).unwrap();
    // The flood is in when the server holds as many as it will take (64 without a share per task), and has settled.
    let start = Instant::now();
    while crate::agents::hook_server::calls_in_flight(&a) < 16 {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the flood never arrived"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let ev =
        json!({"pane_key": format!("crew:{a}:t2"), "payload": {"event": "agent_end", "text": "x"}});
    let tok = (port.as_str(), ta.as_str());
    assert_eq!(
        post_as_task(&r, &a, "t2", tok, "/hook/claude", &ev).await,
        204,
        "a sibling's call was refused while another task held the crewmate's places"
    );
    // And a call with no pane (`set_profile`), which names no task at all: the kernel's word binds it too.
    assert_eq!(
        post_as_task(
            &r,
            &a,
            "t2",
            tok,
            &format!("/crew/{a}/set_profile"),
            &json!({"name": "Ana"})
        )
        .await,
        204
    );
    r.client
        .signal(sp.session, atlas_core::sys::SIGKILL)
        .unwrap();
    client.call("shutdown", json!({})).await.ok();
}

// F4 of the review of #1197: the lookup is made as the call is admitted, and the call may wait for its body for seconds: what
// decides is that the task is live when the verdict is made. A process the helper still counts as task `t1`'s, of a task the
// store says has ended, is refused (`no_live_task`) and cannot act as it; a live sibling is served.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn a_process_of_a_task_the_store_says_has_ended_is_refused() {
    if python3().is_none() {
        return;
    }
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    let tok = (port.as_str(), ta.as_str());
    super::fixture::log_task(&hostd, &a, "ended");
    super::fixture::log_live_task(&hostd, &a, "live");
    let ev = |t: &str| json!({"pane_key": format!("crew:{a}:{t}"), "payload": {"event": "agent_end", "text": "x"}});
    assert_eq!(
        post_as_task(&r, &a, "ended", tok, "/hook/claude", &ev("ended")).await,
        403
    );
    assert_eq!(
        post_as_task(&r, &a, "live", tok, "/hook/claude", &ev("live")).await,
        204
    );
    assert_eq!(
        reasons(&audit(&client, Some(&a), "hook_refused").await),
        ["no_live_task"]
    );
    client.call("shutdown", json!({})).await.ok();
}

/// A spawn helper on `socket` that answers `Version` with no capabilities and counts every other request.
fn helper_without_peer_task(socket: &Path) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    use crate::crew::spawn::protocol::{Request, Response};
    use crate::crew::spawn::wire;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let others = std::sync::Arc::new(AtomicUsize::new(0));
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let n = others.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let n = n.clone();
            std::thread::spawn(move || {
                while let Ok(Some(f)) = wire::recv::<Request>(&conn) {
                    match f.msg {
                        Request::Version => {
                            let v = Response::Version {
                                version: "1.5.0-alpha.28".into(),
                                caps: vec![],
                                warnings: vec!["ignoring the session file".into()],
                            };
                            if wire::send(&conn, &v, &[]).is_err() {
                                return;
                            }
                        }
                        // An older helper closes the connection on a request it does not know.
                        _ => {
                            n.fetch_add(1, Ordering::SeqCst);
                            return;
                        }
                    }
                }
            });
        }
    });
    others
}

// The upgrade path: a hostd newer than its helper (the helper was not restarted after the update) serves hook calls as
// before, never sends it a request it does not know, and says so once in the crew audit.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_does_not_advertise_peer_task_is_served_as_before_and_audited_once() {
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let mut setup = r.setup();
    setup.socket = tmp.path().join("old-helper.sock");
    let others = helper_without_peer_task(&setup.socket);
    let client = daemon_with(&hostd, Some(setup)).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    for _ in 0..2 {
        // From this test's own process, which is no task's: served, as before the binding existed.
        assert_eq!(
            post(
                &port,
                &ta,
                &format!("/crew/{a}/set_profile"),
                &json!({"name": "Ana"})
            )
            .await,
            204
        );
    }
    assert_eq!(
        others.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "PeerTask was sent to a helper that lacks it"
    );
    let off = audit(&client, None, "hook_binding_off").await;
    assert_eq!(off.len(), 1, "{off:?}");
    assert_eq!(off[0]["code"], "crew.hook_binding.off");
    assert_eq!(off[0]["helper_version"], "1.5.0-alpha.28");
    // What the helper asked hostd to say about itself is on record too.
    assert!(
        !audit(&client, None, "hook_binding_warning")
            .await
            .is_empty()
    );
    assert!(audit(&client, Some(&a), "hook_refused").await.is_empty());
    client.call("shutdown", json!({})).await.ok();
}

// Fail closed: any other failure to ask (the helper is down) refuses the request, with the reason on record. Nothing is
// served on the strength of a pane key alone.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_cannot_be_asked_refuses_the_call_and_says_why() {
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let mut setup = r.setup();
    setup.socket = tmp.path().join("nobody-listens.sock");
    let client = daemon_with(&hostd, Some(setup)).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    assert_eq!(
        post(
            &port,
            &ta,
            &format!("/crew/{a}/set_profile"),
            &json!({"name": "Ana"})
        )
        .await,
        403
    );
    let refused = reasons(&audit(&client, Some(&a), "hook_refused").await);
    assert!(
        refused.iter().all(|c| c.starts_with("helper_error")) && !refused.is_empty(),
        "{refused:?}"
    );
    // The global token is never bound: hostd's own agents and the desktop's keep working.
    let endpoint = std::fs::read_to_string(hostd.join("desktop/hook-endpoint.env")).unwrap();
    let global = endpoint
        .lines()
        .find_map(|l| l.strip_prefix("ATLAS_HOOK_TOKEN="))
        .unwrap();
    let ev = json!({"pane_key": "p1", "payload": {"event": "agent_end", "text": "x"}});
    assert_eq!(post(&port, global, "/hook/claude", &ev).await, 204);
    client.call("shutdown", json!({})).await.ok();
}

/// POST the raw `body` bytes to `path` with `token`; the status line's code.
async fn post_raw(port: &str, token: &str, path: &str, body: &[u8]) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nX-Atlas-Hook-Token: {token}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    req.extend_from_slice(body);
    s.write_all(&req).await.unwrap();
    let mut r = String::new();
    s.read_to_string(&mut r).await.ok();
    r.split_whitespace().nth(1).unwrap().parse().unwrap()
}

// F1 of the security review of #972: the binding read the body with `serde_json::from_slice` and the routes re-read it
// with `from_utf8_lossy`. One raw 0xff byte made the first fail (no claim, so any live task passed) and the second succeed
// (the forged pane key was served). A crewmate's request is parsed once, and a body that is not a JSON object is refused,
// whatever the helper can say, so no byte sequence turns the claim off.
#[tokio::test(flavor = "multi_thread")]
async fn a_body_that_is_not_one_json_object_is_refused_for_a_crewmates_token_on_every_route() {
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let client = daemon_with(&hostd, Some(r.setup())).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    let pane = format!("crew:{a}:t1");
    let mut bad: Vec<Vec<u8>> = vec![
        // The bypass: a raw invalid UTF-8 byte inside a string, with a sibling's pane key.
        format!("{{\"pane_key\":\"{pane}\",\"x\":\"").into_bytes(),
        b"{".to_vec(),
        b"".to_vec(),
        b"null".to_vec(),
        b"[]".to_vec(),
        b"\"text\"".to_vec(),
        b"7".to_vec(),
    ];
    bad[0].extend_from_slice(&[0xff, b'"', b'}']);
    // The same byte in the pane key itself, and in another field far from it.
    bad.push(
        [
            format!("{{\"pane_key\":\"crew:{a}:").as_bytes(),
            &[0xff],
            b"\"}",
        ]
        .concat(),
    );
    bad.push(
        [
            b"{\"a\":\"".as_slice(),
            &[0xc3],
            format!("\",\"pane_key\":\"{pane}\"}}").as_bytes(),
        ]
        .concat(),
    );
    let routes: Vec<String> = crate::agents::hook_auth::AGENT_ROUTES
        .iter()
        .filter(|r| **r != "ask")
        .map(|r| format!("/crew/{a}/{r}"))
        .chain(["/hook/claude".to_string(), "/hook/omp/decision".to_string()])
        .collect();
    for path in &routes {
        for body in &bad {
            assert_eq!(
                post_raw(&port, &ta, path, body).await,
                403,
                "{path} {:?}",
                String::from_utf8_lossy(body)
            );
        }
    }
    client.call("shutdown", json!({})).await.ok();
}

/// A spawn helper on `socket` that has `peer_task` and answers `Busy` to the first `busy` lookups, then says the process on
/// the other end is task `t1` of the user the lookup names. Counts the lookups.
fn helper_that_is_busy(
    socket: &Path,
    busy: usize,
) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    use crate::crew::spawn::protocol::Response;
    helper_that_answers(socket, busy, Response::Busy, std::time::Duration::ZERO)
}

/// [`helper_that_is_busy`] with the answer it gives instead (`Slow`, say) and the time each takes to come.
fn helper_that_answers(
    socket: &Path,
    busy: usize,
    answer: crate::crew::spawn::protocol::Response,
    delay: std::time::Duration,
) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    use crate::crew::spawn::protocol::{CAP_PEER_TASK, Request, Response, TaskRef};
    use crate::crew::spawn::wire;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let asked = std::sync::Arc::new(AtomicUsize::new(0));
    let listener = std::os::unix::net::UnixListener::bind(socket).unwrap();
    let n = asked.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (n, answer) = (n.clone(), answer.clone());
            std::thread::spawn(move || {
                while let Ok(Some(f)) = wire::recv::<Request>(&conn) {
                    let reply = match f.msg {
                        Request::Version => Response::Version {
                            version: "1.5.0-alpha.29".into(),
                            caps: vec![CAP_PEER_TASK.into()],
                            warnings: vec![],
                        },
                        Request::PeerTask { .. } if n.fetch_add(1, Ordering::SeqCst) < busy => {
                            std::thread::sleep(delay);
                            answer.clone()
                        }
                        Request::PeerTask { user, .. } => Response::PeerTask {
                            user: Some(user.clone()),
                            holders: 1,
                            tasks: vec![TaskRef {
                                user,
                                task: "t1".into(),
                            }],
                        },
                        _ => return,
                    };
                    if wire::send(&conn, &reply, &[]).is_err() {
                        return;
                    }
                }
            });
        }
    });
    asked
}

// L3 of the review: the helper's own cap counts every crewmate, so a call that meets it must try again a few times (a lookup
// takes milliseconds) before it is refused, and only after that, with its own reason.
#[tokio::test(flavor = "multi_thread")]
async fn a_busy_helper_is_asked_again_a_few_times_before_the_call_is_refused() {
    let r = crate::crew::spawn::testing::rig();
    for (busy, want, reason) in [(3, 204, None), (usize::MAX, 403, Some("helper_busy"))] {
        let tmp = tempfile::tempdir().unwrap();
        let hostd = tmp.path().join("hostd");
        let mut setup = r.setup();
        setup.socket = tmp.path().join("busy-helper.sock");
        // One daemon: the crewmate's user is made by the rig's provisioning service, the spawn socket is the fake helper. (Two
        // daemons on one directory race on the endpoint file when the first is slow to stop.)
        let asked = helper_that_is_busy(&setup.socket, busy);
        let client = daemon_with(&hostd, Some(setup)).await;
        let a = create(&client, "A").await;
        super::fixture::log_live_task(&hostd, &a, "t1");
        let (port, ta) = hook_of(&hostd, &a).await;
        let ev = json!({"pane_key": format!("crew:{a}:t1"), "payload": {"event": "agent_end", "text": "x"}});
        assert_eq!(
            post(&port, &ta, "/hook/claude", &ev).await,
            want,
            "busy={busy}"
        );
        let asks = asked.load(std::sync::atomic::Ordering::SeqCst);
        match reason {
            None => assert_eq!(asks, 4, "three busy answers, then the lookup"),
            Some(why) => {
                assert!(asks >= 2, "asked again before refusing: {asks}");
                // The audit line is written a moment after the answer.
                let start = std::time::Instant::now();
                loop {
                    let seen = reasons(&audit(&client, Some(&a), "hook_refused").await);
                    if seen.iter().any(|r| r == why) {
                        break;
                    }
                    assert!(
                        start.elapsed() < std::time::Duration::from_secs(10),
                        "{why} not audited: {seen:?}"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
            }
        }
        client.call("shutdown", json!({})).await.ok();
    }
}

// A helper that is busy for ever (a flood, a machine that never catches up) never lets a call through and never keeps it waiting:
// the call is asked `BUSY_TRIES` times, `BUSY_PAUSE` apart, and then refused with `helper_busy` (403, the route never runs). Without
// the bound the call would wait for ever, so it is run under a timeout of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_is_always_busy_ends_the_call_refused_after_the_retry_bound() {
    use crate::crew::hook_binding::{BUSY_PAUSE, BUSY_TRIES};
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let mut setup = r.setup();
    setup.socket = tmp.path().join("busy-helper.sock");
    let asked = helper_that_is_busy(&setup.socket, usize::MAX);
    let client = daemon_with(&hostd, Some(setup)).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    let ev =
        json!({"pane_key": format!("crew:{a}:t1"), "payload": {"event": "agent_end", "text": "x"}});
    let start = std::time::Instant::now();
    let status = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        post(&port, &ta, "/hook/claude", &ev),
    )
    .await
    .expect("a helper that is busy for ever must end the call, not hold it");
    let took = start.elapsed();
    assert_eq!(status, 403, "busy is a refusal, never a pass");
    assert_eq!(
        asked.load(std::sync::atomic::Ordering::SeqCst),
        BUSY_TRIES,
        "asked exactly the bound"
    );
    // The pauses between the asks, plus room for a loaded machine: far under what an unbounded retry would take.
    assert!(
        took < BUSY_PAUSE * BUSY_TRIES as u32 + std::time::Duration::from_secs(3),
        "{took:?}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// L1 of the review: an ended task cannot mark itself a UI task through its pane key (the claim of the docs, on every platform).
#[tokio::test(flavor = "multi_thread")]
async fn an_ended_tasks_pane_cannot_set_ui_and_a_running_ones_can() {
    use super::prove_ui::post_hook;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon_with(&dir, None).await;
    let id = create(&client, "Ui").await;
    let task = super::fixture::log_live_task(&dir, &id, "task7");
    let pane = crate::crew::pane::key(&id, &task);
    let store = crate::crew::store::CrewStore::new(&dir);
    store
        .update_task(&id, &task, |t| {
            t.state = crate::crew::store::TaskState::Done;
            Ok(())
        })
        .unwrap();
    let (status, _) = post_hook(&dir, &id, "set_ui", json!({"pane_key": pane})).await;
    assert!(status.contains("422"), "{status}");
    assert!(
        !store.task(&id, &task).unwrap().ui,
        "an ended task was marked"
    );
    store
        .update_task(&id, &task, |t| {
            t.state = crate::crew::store::TaskState::Running;
            Ok(())
        })
        .unwrap();
    let (status, _) = post_hook(&dir, &id, "set_ui", json!({"pane_key": pane})).await;
    assert!(status.contains("200"), "{status}");
    assert!(store.task(&id, &task).unwrap().ui);
    client.call("shutdown", json!({})).await.ok();
}

// N1 of the third review: a helper that never answers is a read timeout (`WouldBlock` too), not `Busy`. It is refused after one
// try with its own reason, not retried eight times as if it were busy.
#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_never_answers_is_refused_after_one_try_with_its_own_reason() {
    use crate::crew::spawn::protocol::{CAP_PEER_TASK, Request, Response};
    use crate::crew::spawn::wire;
    let r = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let hostd = tmp.path().join("hostd");
    let mut setup = r.setup();
    setup.socket = tmp.path().join("hung-helper.sock");
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let listener = std::os::unix::net::UnixListener::bind(&setup.socket).unwrap();
    let n = asked.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let n = n.clone();
            std::thread::spawn(move || {
                while let Ok(Some(f)) = wire::recv::<Request>(&conn) {
                    match f.msg {
                        Request::Version => {
                            let v = Response::Version {
                                version: "1.5.0-alpha.29".into(),
                                caps: vec![CAP_PEER_TASK.into()],
                                warnings: vec![],
                            };
                            if wire::send(&conn, &v, &[]).is_err() {
                                return;
                            }
                        }
                        // Hung: read the request and never answer.
                        Request::PeerTask { .. } => {
                            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_secs(60));
                            return;
                        }
                        _ => return,
                    }
                }
            });
        }
    });
    let client = daemon_with(&hostd, Some(setup)).await;
    let a = create(&client, "A").await;
    let (port, ta) = hook_of(&hostd, &a).await;
    let ev =
        json!({"pane_key": format!("crew:{a}:t1"), "payload": {"event": "agent_end", "text": "x"}});
    assert_eq!(post(&port, &ta, "/hook/claude", &ev).await, 403);
    assert_eq!(
        asked.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a timeout is not retried"
    );
    let start = std::time::Instant::now();
    loop {
        let seen = reasons(&audit(&client, Some(&a), "hook_refused").await);
        if !seen.is_empty() {
            assert!(
                seen.iter().all(|r| r.starts_with("helper_error"))
                    && !seen.iter().any(|r| r == "helper_busy"),
                "{seen:?}"
            );
            break;
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "no refusal audited"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    client.call("shutdown", json!({})).await.ok();
}
