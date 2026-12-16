//! The hook server's limits are shared fairly (#1174): a caller that fills one budget does not refuse the calls of
//! another. R2: the unauthenticated `/github/webhook` path has a body budget of its own, apart from the one authenticated
//! hook bodies draw on. R3: a crewmate's calls in flight are also counted by task, so one task cannot take every place and
//! starve its siblings. (R1, the pool of connections by the uid that opened them, is in `agents::hook_server`.)

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::task::JoinSet;

use super::fixture::{create_crewmate, daemon, hub_of, log_live_task};

/// `(port, token)` of the hook server of the hostd in `dir`.
fn endpoint(dir: &Path) -> (String, String) {
    let env = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    (get("ATLAS_HOOK_PORT"), get("ATLAS_HOOK_TOKEN"))
}

/// Send `head` (and `body`) on a new connection; the reply as text.
async fn exchange(port: &str, head: String, body: &[u8]) -> String {
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    s.write_all(head.as_bytes()).await.unwrap();
    // A server that refuses before it reads the body closes with the body unread, which the client sees as a reset: what
    // it was answered is lost, and the reset is said instead.
    let mut reply = String::new();
    let answered = async {
        s.write_all(body).await?;
        s.read_to_string(&mut reply).await
    };
    match tokio::time::timeout(atlas_core::scaling::HANG, answered).await {
        Ok(Ok(_)) => reply,
        Ok(Err(e)) => format!("no answer ({e}): the call was refused before its body was read"),
        Err(_) => panic!("no answer"),
    }
}

/// Connections that announce `announced` bytes of body to `path`, send `sent` of them and stop, until the server has refused
/// one (`503`: its budget for them is used up). They are returned still open: they hold the budget until they are dropped.
async fn exhaust(
    port: &str,
    path: &str,
    token: Option<&str>,
    announced: usize,
    sent: usize,
    connections: usize,
) -> Vec<tokio::net::TcpStream> {
    let mut held = Vec::new();
    let mut refusals = JoinSet::new();
    // More than any budget of these tests can hold, so that at least one is refused whatever its size.
    for _ in 0..connections {
        let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
            .await
            .unwrap();
        let auth = token.map_or(String::new(), |t| format!("X-Atlas-Hook-Token: {t}\r\n"));
        let head = format!("POST {path} HTTP/1.1\r\n{auth}Content-Length: {announced}\r\n\r\n");
        s.write_all(head.as_bytes()).await.unwrap();
        // A refusal may already have closed the connection: what is written to it then is of no interest.
        s.write_all(&vec![b'x'; sent]).await.ok();
        held.push(s);
    }
    for mut s in held.drain(..) {
        refusals.spawn(async move {
            let mut buf = [0u8; 32];
            // A connection that holds permits gets no answer; one that was refused gets its `503` at once.
            match tokio::time::timeout(Duration::from_millis(1500), s.read(&mut buf)).await {
                Ok(Ok(n)) if n > 0 => (None, String::from_utf8_lossy(&buf[..n]).to_string()),
                _ => (Some(s), String::new()),
            }
        });
    }
    let mut refused = 0;
    while let Some(r) = refusals.join_next().await {
        match r.unwrap() {
            (Some(s), _) => held.push(s),
            // Cut for arriving too slowly (`408`): it held its place until then, and is no refusal for room.
            (None, reply) if reply.contains("408") => {}
            (None, reply) => {
                assert!(reply.contains("503"), "{reply}");
                refused += 1;
            }
        }
    }
    assert!(refused > 0, "the budget was never used up");
    held
}

// R2: connections that hold the whole of the webhook's body budget (nobody has been authenticated on them) do not make the
// authenticated hook call that follows wait for a place: its body, over what takes nothing from the budget, is read and the
// call is served.
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_webhook_bodies_does_not_refuse_an_authenticated_hook_body() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (port, token) = endpoint(&dir);
    // 80 deliveries announce 2 MiB and send 1 MiB each: more than the webhook's budget holds, whatever it is charged for.
    let held = exhaust(
        &port,
        "/github/webhook",
        None,
        2 * 1024 * 1024,
        1024 * 1024,
        80,
    )
    .await;
    let pad = "x".repeat(100 * 1024);
    let body =
        json!({"pane_key": "p1", "payload": {"event": "agent_start", "pad": pad}}).to_string();
    let reply = exchange(
        &port,
        format!(
            "POST /hook/omp HTTP/1.1\r\nX-Atlas-Hook-Token: {token}\r\nContent-Length: {}\r\n\r\n",
            body.len()
        ),
        body.as_bytes(),
    )
    .await;
    assert!(
        reply.starts_with("HTTP/1.1 204"),
        "an authenticated body was refused while the webhook's budget was in use: {reply}"
    );
    drop(held);
    client.call("shutdown", json!({})).await.ok();
}

// R2, the other way: bodies that hold the budget of authenticated hook calls do not make a GitHub delivery over 64 KiB
// answer `503` (GitHub does not send it again): it is read and handed to the webhook, which answers `404` here (the crew has
// no public URL).
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_authenticated_bodies_does_not_refuse_a_github_delivery() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (port, token) = endpoint(&dir);
    let held = exhaust(&port, "/hook/omp", Some(&token), 1024 * 1024, 0, 80).await;
    let body = vec![b'x'; 100 * 1024];
    let reply = exchange(
        &port,
        format!(
            "POST /github/webhook HTTP/1.1\r\nX-GitHub-Event: push\r\nContent-Length: {}\r\n\r\n",
            body.len()
        ),
        &body,
    )
    .await;
    assert!(
        reply.starts_with("HTTP/1.1 404"),
        "a delivery was refused while the hook bodies' budget was in use: {reply}"
    );
    drop(held);
    client.call("shutdown", json!({})).await.ok();
}

// A call refused before its body is read (here `401`, as `429 task_calls` is) gets its answer even when the body arrives
// after the refusal was written: the server drains it before closing. A close with the body unread is a reset on the client,
// which loses the answer it had (seen as a CI flake of `one_task_holding_its_share_does_not_refuse_a_sibling_task` on macOS).
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_written_before_the_body_arrives_still_reaches_the_client() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (port, _) = endpoint(&dir);
    let body = vec![b'x'; 64 * 1024];
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
        .await
        .unwrap();
    let head = format!(
        "POST /hook/omp HTTP/1.1\r\nX-Atlas-Hook-Token: wrong\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    // The server answers from the head alone; the body comes after it has.
    tokio::time::sleep(Duration::from_millis(300)).await;
    s.write_all(&body).await.ok();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let mut reply = String::new();
    let read = tokio::time::timeout(atlas_core::scaling::HANG, s.read_to_string(&mut reply))
        .await
        .expect("no answer");
    assert!(
        read.is_ok() && reply.starts_with("HTTP/1.1 401"),
        "the refusal was lost ({read:?}): {reply:?}"
    );
    client.call("shutdown", json!({})).await.ok();
}

/// An `ask` call of task `task`, made with the task's own token: held until it is answered.
fn ask_as(
    dir: &Path,
    crewmate: &str,
    task: &str,
    token: &str,
    ask_id: &str,
) -> tokio::task::JoinHandle<String> {
    let (port, _) = endpoint(dir);
    let body = json!({"ask_id": ask_id, "question": "Which?", "allow_text": true,
                      "pane_key": format!("crew:{crewmate}:{task}"), "options": []})
    .to_string();
    let head = format!(
        "POST /crew/{crewmate}/ask HTTP/1.1\r\nX-Atlas-Hook-Token: {token}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    tokio::spawn(async move {
        exchange(&port, head, body.as_bytes())
            .await
            .split("\r\n\r\n")
            .nth(1)
            .unwrap_or_default()
            .to_string()
    })
}

// R3: a task that asks more than its share is refused past it (`task_calls`), and its sibling's call is served: the places of
// the crewmate are not all the first task's to take.
#[tokio::test(flavor = "multi_thread")]
async fn one_task_holding_its_share_does_not_refuse_a_sibling_task() {
    crate::agents::hook_server::TEST_LIMITS.set(Some((4, usize::MAX)));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let a = create_crewmate(&client, "Asker").await;
    let (x, y) = (
        log_live_task(&dir, &a, "task-x"),
        log_live_task(&dir, &a, "task-y"),
    );
    let (tok_x, tok_y) = (
        hub.crew.task_hooks.issue(&a, &x).unwrap(),
        hub.crew.task_hooks.issue(&a, &y).unwrap(),
    );
    // Task x asks as often as it can: what it holds stays held, what is refused is answered at once.
    let mut held = Vec::new();
    let mut refused = Vec::new();
    for i in 0..4 {
        let call = ask_as(&dir, &a, &x, &tok_x, &format!("x{i}"));
        tokio::time::sleep(Duration::from_millis(400)).await;
        if call.is_finished() {
            refused.push(serde_json::from_str::<Value>(&call.await.unwrap()).unwrap());
        } else {
            held.push(call);
        }
    }
    let sibling = ask_as(&dir, &a, &y, &tok_y, "y0");
    tokio::time::sleep(Duration::from_millis(400)).await;
    if sibling.is_finished() {
        panic!(
            "task y was refused ({}) while task x held {} of the crewmate's places",
            sibling.await.unwrap(),
            held.len()
        );
    }
    assert!(
        refused.iter().all(|r| r["reason"] == "task_calls"),
        "{refused:?}"
    );
    assert!(
        held.len() < 4,
        "task x held every place of its crewmate: {}",
        held.len()
    );
    sibling.abort();
    held.iter().for_each(|h| h.abort());
    crate::agents::hook_server::TEST_LIMITS.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// F1 of the review of #1197: the sender of a delivery is the operator's front end (Caddy, cloudflared, Funnel), whoever the
// sender behind it is: connections that announce the 2 MiB a delivery may be and send nothing must not hold what real
// deliveries need. The budget is charged for the bytes that arrive, and a body that is not arriving at a minimum rate is cut
// within seconds, not at the 10 s of the whole read.
#[tokio::test(flavor = "multi_thread")]
async fn stalled_webhook_bodies_hold_nothing_and_are_cut_fast_and_a_delivery_gets_through() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (port, _) = endpoint(&dir);
    let mut stalled = Vec::new();
    for _ in 0..80 {
        let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}"))
            .await
            .unwrap();
        let head = "POST /github/webhook HTTP/1.1\r\nContent-Length: 2097152\r\n\r\n";
        s.write_all(head.as_bytes()).await.unwrap();
        stalled.push(s);
    }
    let started = std::time::Instant::now();
    // A real delivery over 64 KiB, while they stall: read and handed to the webhook (`404`: the crew has no public URL).
    let body = vec![b'x'; 100 * 1024];
    let reply = exchange(
        &port,
        format!(
            "POST /github/webhook HTTP/1.1\r\nX-GitHub-Event: push\r\nContent-Length: {}\r\n\r\n",
            body.len()
        ),
        &body,
    )
    .await;
    assert!(
        reply.starts_with("HTTP/1.1 404"),
        "a delivery was refused while announced bodies stalled: {reply}"
    );
    // Every stalled connection is let go at the minimum-rate deadline (a second of grace, none of the body having come).
    let mut closed = JoinSet::new();
    for mut s in stalled {
        closed.spawn(async move {
            let mut sink = Vec::new();
            tokio::time::timeout(Duration::from_secs(4), s.read_to_end(&mut sink))
                .await
                .is_ok()
        });
    }
    while let Some(c) = closed.join_next().await {
        assert!(c.unwrap(), "a stalled body was still held after 4 s");
    }
    assert!(started.elapsed() < Duration::from_secs(5));
    client.call("shutdown", json!({})).await.ok();
}

// F3 of the review of #1197: what one owner of the connections may hold of the hook calls' body budget is the 32 MiB the
// docs say, not the whole 64 MiB of the address, through the server `start` builds (every connection of this test is one uid).
#[tokio::test(flavor = "multi_thread")]
async fn one_owner_cannot_hold_all_of_the_hook_body_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (port, token) = endpoint(&dir);
    let held = exhaust(&port, "/hook/omp", Some(&token), 1024 * 1024, 0, 80).await;
    assert!(
        held.len() <= 32,
        "one owner holds {} MiB of the budget",
        held.len()
    );
    drop(held);
    client.call("shutdown", json!({})).await.ok();
}

// M1 of the re-review of #1197: a body of 64 KiB or less took nothing from any budget, so the loopback's 4096 connections could
// hold 256 MiB of them. They are charged for what arrives, from the first byte, against a budget of their own for hook calls
// (64 MiB for the address, half of it for one owner) and against the webhook's for deliveries: connections that send 60 KB of
// the 60 KiB they announce, and stop, are refused (`503`) once the owner's share is used up.
#[tokio::test(flavor = "multi_thread")]
async fn small_hook_bodies_that_stall_are_charged_for_what_arrived() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (port, token) = endpoint(&dir);
    let held = exhaust(&port, "/hook/omp", Some(&token), 60 * 1024, 60_000, 700).await;
    drop(held);
    client.call("shutdown", json!({})).await.ok();
}

// M1, for deliveries: the same on `/github/webhook` (700 deliveries of 60 KB, announced 60 KiB, are more than its 16 MiB for one
// owner).
#[tokio::test(flavor = "multi_thread")]
async fn small_webhook_bodies_that_stall_are_charged_for_what_arrived() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let (port, _) = endpoint(&dir);
    let held = exhaust(&port, "/github/webhook", None, 60 * 1024, 60_000, 700).await;
    drop(held);
    client.call("shutdown", json!({})).await.ok();
}
