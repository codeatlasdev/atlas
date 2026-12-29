//! Faults and limits of `agent_sessions` through a real hostd: a read that blocks (a FIFO stands for a slow disk),
//! clients that leave or stop reading, and time the test moves by hand.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use atlas_core::clock::ManualClock;
use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;
use tokio::task::JoinSet;

use super::{append, said};
use crate::agents::reader::{Budget, Readers, Stat};
use crate::agents::serve::REPLY_BYTES;
use crate::client::{HostClient, HostEvent};
use crate::mobile::tests::{daemon, daemon_clocked, post_hook};

const HANG: Duration = atlas_core::scaling::HANG;
/// Long enough for anything that could come without the clock moving to have come.
const QUIET: Duration = Duration::from_millis(400);

/// Pane `pane` on a session file of its own holding `text`.
fn pane(dir: &Path, pane: &str, text: &str) -> PathBuf {
    let file = dir.join(format!("{pane}.jsonl"));
    std::fs::write(&file, text).unwrap();
    post_hook(
        dir,
        "/hook/omp",
        json!({"pane_key": pane, "payload": {"event": "agent_start", "session_file": file.to_string_lossy()}}),
    );
    file
}

/// From now on a read of `file` waits, until [`reached`]'s handle is dropped.
fn stall(file: &Path) {
    mkfifo(&file.with_extension("stall"));
}

/// Dropping it lets the read go on: also when an assertion fails, so a red test ends.
struct Stalled {
    _writer: std::fs::File,
    gate: PathBuf,
}

impl Drop for Stalled {
    fn drop(&mut self) {
        // Before the writer closes: later reads of the file do not wait.
        let _ = std::fs::remove_file(&self.gate);
    }
}

/// Returns once hostd is inside the read.
fn reached(file: &Path) -> Stalled {
    let gate = file.with_extension("stall");
    Stalled {
        _writer: std::fs::File::options().write(true).open(&gate).unwrap(),
        gate,
    }
}

async fn ask(c: &HostClient, cmd: &str, args: Value) -> Result<Value, String> {
    tokio::time::timeout(HANG, c.call(cmd, args))
        .await
        .expect("no reply")
        .map_err(|e| {
            e.downcast_ref::<atlas_core::progress::Coded>()
                .map_or_else(|| e.to_string(), |c| c.code.to_string())
        })
}

fn history(
    c: &Arc<HostClient>,
    pane: &'static str,
) -> tokio::task::JoinHandle<Result<Value, String>> {
    let c = c.clone();
    tokio::spawn(async move { ask(&c, "agent_history", json!({"pane": pane})).await })
}

/// One worker: a read on the runtime itself would answer nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn a_blocked_read_holds_neither_the_runtime_nor_the_overview() {
    let tmp = tempfile::tempdir().unwrap();
    let c = Arc::new(daemon(tmp.path()).await);
    let file = pane(tmp.path(), "p1", &said("one"));
    let other = HostClient::connect_dir(tmp.path(), "other").await.unwrap();
    stall(&file);
    let reading = history(&c, "p1");
    let writer = reached(&file);
    let (tx, rx) = std::sync::mpsc::channel();
    tokio::spawn(async move {
        let info = ask(&other, "info", json!({})).await;
        let all = ask(&other, "agents_overview", json!({})).await;
        let _ = tx.send((info, all));
    });
    // A clock of its own: a held runtime runs no timer of tokio's.
    let (info, all) = rx
        .recv_timeout(Duration::from_secs(20))
        .expect("the runtime or the overview waits for the read");
    assert!(info.is_ok());
    assert_eq!(all.unwrap()["agents"][0]["reading"], true);
    drop(writer);
    reading.await.unwrap().unwrap();
    c.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn past_two_reads_and_thirty_two_waiting_a_call_is_told_busy() {
    let tmp = tempfile::tempdir().unwrap();
    let c = Arc::new(daemon(tmp.path()).await);
    let file = pane(tmp.path(), "p1", &said("one"));
    stall(&file);
    let mut calls = JoinSet::new();
    for _ in 0..35 {
        let c = c.clone();
        calls.spawn(async move { ask(&c, "agent_history", json!({"pane": "p1"})).await });
    }
    let writer = reached(&file);
    let first = tokio::time::timeout(HANG, calls.join_next()).await.unwrap();
    assert_eq!(first.unwrap().unwrap(), Err("agent.busy".to_string()));
    drop(writer);
    while let Some(rest) = calls.join_next().await {
        rest.unwrap()
            .expect("the ones that had a turn or waited for one are served");
    }
    c.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_goes_away_while_it_is_read_is_missing_not_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let c = Arc::new(daemon(tmp.path()).await);
    for (n, cmd) in [("p1", "agent_history"), ("p2", "agent_tree")] {
        let file = pane(tmp.path(), n, &said("one"));
        stall(&file);
        let client = c.clone();
        let call = tokio::spawn(async move { ask(&client, cmd, json!({"pane": n})).await });
        let writer = reached(&file);
        std::fs::remove_file(&file).unwrap();
        drop(writer);
        assert_eq!(
            call.await.unwrap(),
            Err("agent.session_missing".to_string()),
            "{cmd}"
        );
    }
    c.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_read_says_so_and_is_not_an_empty_list() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let file = pane(tmp.path(), "p1", &said("one"));
    let mode = |m| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m)).unwrap();
    let unreadable = Err("agent.session_unreadable".to_string());
    mode(0o000);
    assert_eq!(
        ask(&c, "agent_history", json!({"pane": "p1"})).await,
        unreadable
    );
    assert_eq!(
        ask(&c, "agent_tree", json!({"pane": "p1"})).await,
        unreadable
    );
    mode(0o600);
    ask(&c, "agent_history", json!({"pane": "p1"}))
        .await
        .unwrap();
    // Also once it was read: what is new cannot be.
    append(&file, &said("two"));
    mode(0o000);
    assert_eq!(
        ask(&c, "agent_history", json!({"pane": "p1"})).await,
        unreadable
    );
    mode(0o600);
    c.call("shutdown", json!({})).await.ok();
}

/// A connection by hand: hello, requests, and whatever is read only when the test reads it.
fn raw(dir: &Path, client: &str) -> (UnixStream, BufReader<UnixStream>) {
    let mut s = UnixStream::connect(crate::paths::socket(dir)).unwrap();
    s.set_read_timeout(Some(HANG)).unwrap();
    let token = crate::paths::read_token(dir).unwrap();
    writeln!(
        s,
        "{}",
        json!({"hello": {"token": token, "client": client}})
    )
    .unwrap();
    let mut lines = BufReader::new(s.try_clone().unwrap());
    let mut hello = String::new();
    lines.read_line(&mut hello).unwrap();
    (s, lines)
}

async fn connections(c: &HostClient) -> Vec<u64> {
    let info = ask(c, "info", json!({})).await.unwrap();
    info["queued"]["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["bytes"].as_u64().unwrap())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_leaves_gives_its_turn_back_and_its_waiting_call_is_not_worked_on() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let files: Vec<PathBuf> = ["p1", "p2", "p3"]
        .iter()
        .map(|p| pane(tmp.path(), p, &said("one")))
        .collect();
    files.iter().for_each(|f| stall(f));
    let (mut left, _lines) = raw(tmp.path(), "leaver");
    let request = |s: &mut UnixStream, id, p| {
        writeln!(
            s,
            "{}",
            json!({"id": id, "cmd": "agent_history", "args": {"pane": p}})
        )
        .unwrap();
    };
    // Two that run, one that waits its turn.
    request(&mut left, 1, "p1");
    request(&mut left, 2, "p3");
    let running = (reached(&files[0]), reached(&files[2]));
    request(&mut left, 3, "p2");
    let with = connections(&c).await.len();
    left.shutdown(std::net::Shutdown::Both).unwrap();
    tokio::time::timeout(HANG, async {
        while connections(&c).await.len() == with {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the connection stays");
    drop(running);
    // Turns are taken in order: this one comes after the one that was waiting.
    ask(&c, "agent_history", json!({"pane": "p1"}))
        .await
        .unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let second = files[1].clone();
    std::thread::spawn(move || {
        let writer = reached(&second);
        let _ = tx.send(writer);
    });
    assert!(
        rx.recv_timeout(QUIET).is_err(),
        "the call of a client that left was read"
    );
    // Lets that thread go.
    drop(std::fs::File::open(files[1].with_extension("stall")).unwrap());
    c.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_nobody_asked_about_for_ten_minutes_is_released() {
    let tmp = tempfile::tempdir().unwrap();
    let time = ManualClock::new();
    let c = daemon_clocked(tmp.path(), time.clock()).await;
    pane(tmp.path(), "p1", &said("one"));
    let first = ask(&c, "agent_history", json!({"pane": "p1", "rev": ""}))
        .await
        .unwrap();
    let again = json!({"pane": "p1", "rev": first["rev"]});
    time.advance(Duration::from_secs(9 * 60));
    assert_eq!(
        ask(&c, "agent_history", again.clone()).await.unwrap()["unchanged"],
        true
    );
    time.advance(Duration::from_secs(11 * 60));
    let read_again = ask(&c, "agent_history", again).await.unwrap();
    assert_eq!(read_again["total"], 1, "{read_again}");
    assert_ne!(read_again["rev"], first["rev"]);
    c.call("shutdown", json!({})).await.ok();
}

/// Memory goes back also when no request ever comes again.
#[tokio::test]
async fn the_release_needs_no_further_request() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("s.jsonl");
    std::fs::write(&file, said("one")).unwrap();
    let time = ManualClock::new();
    let readers = Readers::with_clock(time.clock());
    let stat = Stat::of(&std::fs::metadata(&file).unwrap());
    readers
        .refresh(&file, stat, true, &mut Budget::all(), true)
        .unwrap();
    let release = tokio::spawn(readers.release_idle().expect("something is held"));
    // It looks once a minute and arms the next look: nine of them keep what is not ten minutes old.
    for minute in 1..10 {
        time.tick(Duration::from_secs(60)).await;
        assert_eq!(readers.held(), 1, "released after {minute} minutes");
    }
    time.advance(Duration::from_secs(60));
    tokio::time::timeout(HANG, release).await.unwrap().unwrap();
    assert_eq!(readers.held(), 0);
}

/// The next `agent_session` of `events`, within `wait`.
async fn pushed(events: &mut Receiver<HostEvent>, wait: Duration) -> Option<HostEvent> {
    tokio::time::timeout(wait, async {
        loop {
            let ev = events.recv().await.unwrap();
            if ev["ev"] == "agent_session" {
                return ev;
            }
        }
    })
    .await
    .ok()
}

/// Move the clock by ticks until a push comes.
async fn tick_until_pushed(time: &ManualClock, events: &mut Receiver<HostEvent>) -> HostEvent {
    for _ in 0..100 {
        time.advance(Duration::from_millis(500));
        if let Some(ev) = pushed(events, Duration::from_millis(100)).await {
            return ev;
        }
    }
    panic!("no push");
}

#[tokio::test(flavor = "multi_thread")]
async fn one_push_a_tick_however_much_changed_and_every_client_learns_of_the_last_change() {
    let tmp = tempfile::tempdir().unwrap();
    let time = ManualClock::new();
    let a = daemon_clocked(tmp.path(), time.clock()).await;
    let b = HostClient::connect_dir(tmp.path(), "b").await.unwrap();
    let file = pane(tmp.path(), "p1", &said("one"));
    let (mut of_a, mut of_b) = (a.events(), b.events());
    let watch = json!({"pane": "p1", "rev": ""});
    ask(&a, "agent_history", watch.clone()).await.unwrap();
    ask(&b, "agent_history", watch.clone()).await.unwrap();

    for i in 0..5 {
        append(&file, &said(&format!("n{i}")));
    }
    assert!(pushed(&mut of_a, QUIET).await.is_none(), "before the tick");
    tick_until_pushed(&time, &mut of_a).await;
    assert!(pushed(&mut of_b, HANG).await.is_some());
    assert!(
        pushed(&mut of_a, QUIET).await.is_none(),
        "one for five changes"
    );

    // `a` reads the change before the tick: `b` has still to be told.
    append(&file, &said("last"));
    ask(&a, "agent_history", watch).await.unwrap();
    tick_until_pushed(&time, &mut of_b).await;
    assert!(pushed(&mut of_a, QUIET).await.is_none(), "`a` has seen it");
    a.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_too_full_for_a_push_gets_it_once_it_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let time = ManualClock::new();
    let c = daemon_clocked(tmp.path(), time.clock()).await;
    let text: String = (0..800)
        .map(|i| said(&format!("{i} {}", "x".repeat(1400))))
        .collect();
    let file = pane(tmp.path(), "p1", &text);
    let one = ask(&c, "agent_history", json!({"pane": "p1", "limit": 1000}))
        .await
        .unwrap();
    let reply = one.to_string().len() as u64;
    let (mut slow, mut lines) = raw(tmp.path(), "slow");
    // 30 replies of half a MiB that nobody takes: past the 8 MiB a connection may have waiting.
    for id in 0..30 {
        writeln!(slow, "{}", json!({"id": id, "cmd": "agent_history", "args": {"pane": "p1", "rev": "", "limit": 1000}})).unwrap();
    }
    tokio::time::timeout(HANG, async {
        // All of them answered: one answered after the change would carry it, and need no push.
        while !connections(&c).await.iter().any(|b| *b > 29 * reply) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the queue never filled");
    append(&file, &said("news"));
    for _ in 0..5 {
        time.advance(Duration::from_millis(500));
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        while lines.read_line(&mut line).is_ok_and(|n| n > 0) {
            if line.contains(r#""ev":"agent_session""#) {
                let _ = tx.send(());
                return;
            }
            line.clear();
        }
    });
    let told = tokio::time::timeout(HANG, async {
        while rx.try_recv().is_err() {
            time.advance(Duration::from_millis(500));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    told.await.expect("the change was lost for the slow client");
    c.call("shutdown", json!({})).await.ok();
}

/// A tree too large for one reply loses what finished agents said, never the agents or how they ended
/// (`ATLAS_TREE_OUT` keeps the reply, to hand it to an older phone's parser).
#[tokio::test(flavor = "multi_thread")]
async fn a_very_large_tree_keeps_every_agent_and_how_it_ended() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let failed = json!({"type": "custom_message", "customType": "async-result",
        "content": "<task-result id=\"Sub7\" agent=\"task\" status=\"failed\" duration=\"1s\">"});
    pane(tmp.path(), "p1", &(said("go") + &failed.to_string() + "\n"));
    let dir = tmp.path().join("p1");
    std::fs::create_dir(&dir).unwrap();
    for i in 0..2500 {
        std::fs::write(dir.join(format!("Sub{i}.jsonl")), said("done")).unwrap();
        std::fs::write(dir.join(format!("Sub{i}.md")), "report ".repeat(100)).unwrap();
    }
    let v = loop {
        let v = ask(&c, "agent_tree", json!({"pane": "p1"})).await.unwrap();
        if v["reading"] != true {
            break v;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(
        v.to_string().len() <= REPLY_BYTES,
        "{}",
        v.to_string().len()
    );
    let nodes = v["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2501, "no agent is missing");
    let ended = |s: &str| nodes.iter().filter(|n| n["status"] == s).count();
    assert_eq!((ended("completed"), ended("failed")), (2499, 1));
    if let Some(out) = std::env::var_os("ATLAS_TREE_OUT") {
        std::fs::write(out, v.to_string()).unwrap();
    }
    c.call("shutdown", json!({})).await.ok();
}

/// #1564: Resume and Restart need the session of an agent whose program is gone.
#[tokio::test(flavor = "multi_thread")]
async fn after_the_program_ends_its_session_is_still_there_to_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let file = tmp.path().join("s.jsonl");
    std::fs::write(&file, said("one")).unwrap();
    post_hook(
        tmp.path(),
        "/hook/omp",
        json!({"pane_key": "p1", "payload": {"event": "agent_start", "session_id": "abc",
               "session_file": file.to_string_lossy()}}),
    );
    ask(&c, "agent_pane_exited", json!({"pane": "p1"}))
        .await
        .unwrap();
    let status = ask(&c, "agent_status_all", json!({})).await.unwrap();
    let p = &status["panes"]["p1"];
    assert_eq!(
        (p["session_id"].as_str(), p["state"].as_str()),
        (Some("abc"), Some("idle"))
    );
    assert_eq!(p["session_file"], file.to_string_lossy().as_ref());
    let read = ask(&c, "agent_history", json!({"pane": "p1"}))
        .await
        .unwrap();
    assert_eq!(read["items"][0]["text"], "one");
    let all = ask(&c, "agents_overview", json!({})).await.unwrap();
    assert_eq!(all["agents"], json!([]), "not a live agent");
    // It starts again in the same terminal.
    post_hook(
        tmp.path(),
        "/hook/omp",
        json!({"pane_key": "p1", "payload": {"event": "agent_start"}}),
    );
    let all = ask(&c, "agents_overview", json!({})).await.unwrap();
    assert_eq!(all["agents"][0]["pane"], "p1");
    c.call("shutdown", json!({})).await.ok();
}

fn mkfifo(path: &Path) {
    let made = std::process::Command::new("mkfifo")
        .arg(path)
        .status()
        .unwrap();
    assert!(made.success());
}

/// The reply, within a time limit: a read that never ends would hold one of the two turns for good.
async fn prompt(c: &HostClient, cmd: &str, args: Value) -> Result<Value, String> {
    tokio::time::timeout(Duration::from_secs(10), ask(c, cmd, args))
        .await
        .unwrap_or_else(|_| panic!("{cmd} holds its turn"))
}

/// A session path swapped for `what` answers that it cannot be read, and the turns stay free.
async fn refused(what: fn(&Path)) {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let file = pane(tmp.path(), "p1", &said("one"));
    std::fs::remove_file(&file).unwrap();
    what(&file);
    // More calls than there are turns.
    for cmd in ["agent_history", "agent_tree", "agent_history"] {
        let got = prompt(&c, cmd, json!({"pane": "p1"})).await;
        assert_eq!(got, Err("agent.session_unreadable".to_string()), "{cmd}");
    }
    c.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pipe_in_place_of_a_session_is_unreadable_and_holds_no_turn() {
    refused(mkfifo).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_behind_a_link_is_unreadable_and_holds_no_turn() {
    refused(|p| std::os::unix::fs::symlink("/dev/zero", p).unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pipes_beside_a_session_hold_nothing_and_links_are_still_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    pane(tmp.path(), "p1", &said("go"));
    let dir = tmp.path().join("p1");
    std::fs::create_dir(&dir).unwrap();
    mkfifo(&dir.join("Pipe.jsonl"));
    std::fs::write(dir.join("Report.jsonl"), said("x")).unwrap();
    mkfifo(&dir.join("Report.md"));
    let elsewhere = tmp.path().join("elsewhere.jsonl");
    std::fs::write(&elsewhere, said("linked")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, dir.join("Linked.jsonl")).unwrap();
    let tree = prompt(&c, "agent_tree", json!({"pane": "p1"}))
        .await
        .unwrap();
    assert_eq!(tree["nodes"].as_array().unwrap().len(), 4, "{tree}");
    let linked = prompt(&c, "agent_history", json!({"pane": "p1", "sub": "Linked"}))
        .await
        .unwrap();
    assert_eq!(linked["items"][0]["text"], "linked");
    let node = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == "Linked")
        .unwrap();
    assert!(node["requests"] == 1, "{node}");
    // Claude's `.meta.json` too.
    let claude = tmp.path().join("cl");
    std::fs::create_dir_all(claude.join("subagents")).unwrap();
    std::fs::write(claude.with_extension("jsonl"), said("go")).unwrap();
    std::fs::write(claude.join("subagents/agent-1.jsonl"), said("x")).unwrap();
    mkfifo(&claude.join("subagents/agent-1.meta.json"));
    post_hook(
        tmp.path(),
        "/hook/claude",
        json!({"pane_key": "p2", "payload": {"event": "user_prompt_submit",
               "session_file": claude.with_extension("jsonl").to_string_lossy()}}),
    );
    let tree = prompt(&c, "agent_tree", json!({"pane": "p2"}))
        .await
        .unwrap();
    assert_eq!(tree["nodes"].as_array().unwrap().len(), 2, "{tree}");
    c.call("shutdown", json!({})).await.ok();
}
