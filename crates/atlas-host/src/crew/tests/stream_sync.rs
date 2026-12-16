//! A reply that streams and a cursor that catches a client up (R12, #709), through a real hostd: a headless claude that
//! prints partial messages (a recorded stream) is heard chunk by chunk by the clients that asked for `crew_stream`, in
//! order, scrubbed of the crewmate's secret however the engine split it, and `crew_text_since` returns what a client
//! missed; `crew_sync` answers `unchanged`, a delta or a snapshot, and a connection that stopped reading is told to
//! read again once it has room. A client that asked for none of it is pushed what it always was.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin,
    wait_task_state,
};
use super::run_events::fixture;
use crate::HostClient;
use crate::client::HostEvent;

const HANG: Duration = atlas_core::scaling::HANG;
const PARTIAL: &str = include_str!("../engine/testdata/claude-partial.jsonl");

async fn want(client: &HostClient, caps: &[&str]) {
    client
        .call("push_wants", json!({"caps": caps}))
        .await
        .expect("push_wants");
}

/// A delta the engine writes after the head of the stream, that no secret can start with: `Holdback` keeps the tail of
/// the text back while it could be the start of one (the hook token of the run is random hex, so a reply that ends in
/// `2` is cut there one run in sixteen). A test that reads what hostd holds while the engine waits waits for this
/// to be heard, because the text up to it is then all released.
const SETTLE: &str = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"\n"}}}"#;

/// A headless claude that prints the first `head` lines of the recorded partial-message stream, then `then` (a shell
/// command, `:` for none), waits for `<dir>/release`, and prints the rest.
fn partial_claude(dir: &Path, head: usize, then: &str) -> std::path::PathBuf {
    let file = dir.join("partial.jsonl");
    std::fs::write(&file, PARTIAL).unwrap();
    let release = dir.join("release");
    fake_agent(
        dir,
        "claude",
        &format!(
            "head -n {head} \"{f}\"\n{then}\nwhile [ ! -f \"{r}\" ]; do sleep 0.05; done\ntail -n +{next} \"{f}\"",
            f = file.display(),
            r = release.display(),
            next = head + 1,
        ),
    )
}

async fn headless_claude(dir: &Path, head: usize, then: &str) -> (HostClient, String) {
    let bin = partial_claude(dir, head, then);
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into())));
    let client = daemon(&dir.join("hostd")).await;
    let id = super::engine_steps::new_crewmate(&client, "claude").await;
    (client, id)
}

/// Every `crew_text` of `task` that arrives, until one ends its message.
async fn chunks_until_end(events: &mut Receiver<HostEvent>, task: &str) -> Vec<Value> {
    let mut out = vec![];
    let got = tokio::time::timeout(HANG, async {
        loop {
            let ev = events.recv().await.expect("events");
            if ev["ev"] == "crew_text" && ev["task_id"] == task {
                out.push((*ev).clone());
                if ev["end"] == true {
                    return;
                }
            }
        }
    })
    .await;
    assert!(got.is_ok(), "the reply stopped short: {out:#?}");
    out
}

fn spoken(chunks: &[Value]) -> String {
    chunks.iter().map(|c| c["text"].as_str().unwrap()).collect()
}

/// The chunks of one message follow each other: each starts where the last one stopped.
fn assert_contiguous(chunks: &[Value]) {
    let mut at = 0;
    for c in chunks {
        assert_eq!(c["offset"], at, "a hole or an overlap: {chunks:#?}");
        at += c["text"].as_str().unwrap().chars().count();
    }
    let ids: std::collections::HashSet<&str> = chunks
        .iter()
        .map(|c| c["message_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 1, "one message: {chunks:#?}");
}

// A claude that prints partial messages: the client that asked for `crew_stream` hears the reply as it is written, in
// order, and what it heard is the reply; the client that did not is pushed no `crew_text`, and the task is what it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_reply_streams_chunk_by_chunk_to_the_clients_that_asked() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("release"), "").unwrap();
    let (client, id) = headless_claude(tmp.path(), 1 << 20, ":").await;
    let old = HostClient::connect_dir(&tmp.path().join("hostd"), "test")
        .await
        .unwrap();
    want(&client, &["crew_run_events", "crew_stream"]).await;
    let (mut events, mut old_events) = (client.events(), old.events());
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "count", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    let chunks = chunks_until_end(&mut events, &task).await;
    let reply = wait_task_state(&client, &id, &task, "done", HANG).await["reply"]
        .as_str()
        .unwrap()
        .to_string();

    assert_contiguous(&chunks);
    assert_eq!(spoken(&chunks), reply, "what it heard is the reply");
    assert_eq!(chunks.last().unwrap()["end"], true);
    assert!(
        chunks[..chunks.len() - 1]
            .iter()
            .all(|c| c.get("end").is_none())
    );
    assert!(
        chunks.len() <= 4,
        "40 deltas are coalesced, not one push each: {}",
        chunks.len()
    );
    assert!(
        chunks
            .iter()
            .all(|c| c["text"].as_str().unwrap().len() <= 2048)
    );
    // Ordered against the numbered events: the task was running before its first word.
    assert!(
        chunks[0]["after_seq"].as_u64().unwrap() >= 1,
        "{}",
        chunks[0]
    );

    new_client_sees_the_end_in_order(&mut events, &task).await;
    // The client that never asked: no `crew_text`, ever.
    old.call("info", json!({})).await.unwrap();
    let mut seen = vec![];
    while let Ok(ev) = old_events.try_recv() {
        seen.push((*ev).clone());
    }
    assert!(seen.iter().all(|e| e["ev"] != "crew_text"), "{seen:#?}");
    assert!(!seen.is_empty(), "it is pushed what it always was");
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
}

/// The settled reply still arrives as the `text` event of N2 after the chunks, and `done` closes the run.
async fn new_client_sees_the_end_in_order(events: &mut Receiver<HostEvent>, task: &str) {
    let got = tokio::time::timeout(HANG, async {
        loop {
            let ev = events.recv().await.expect("events");
            if ev["ev"] == "crew_run" && ev["task_id"] == task && ev["event"]["phase"] == "done" {
                return;
            }
        }
    })
    .await;
    assert!(got.is_ok(), "the run never said done");
}

// A secret of the crewmate that the engine writes (the recorded stream splits `120\n121\n122` across deltas) never
// leaves hostd: not in a chunk, not in what `crew_text_since` holds.
#[tokio::test(flavor = "multi_thread")]
async fn a_secret_the_engine_writes_never_reaches_a_chunk_however_its_deltas_split_it() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (client, id) = headless_claude(tmp.path(), 20, ":").await;
    const SECRET: &str = "120\n121\n122";
    client
        .call(
            "crewmate_secret_set",
            json!({"id": id, "key": "COUNT_KEY", "value": SECRET}),
        )
        .await
        .unwrap();
    want(&client, &["crew_stream"]).await;
    let mut events = client.events();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "count", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    std::fs::write(tmp.path().join("release"), "").unwrap();
    let chunks = chunks_until_end(&mut events, &task).await;
    let heard = spoken(&chunks);
    assert!(!heard.contains(SECRET), "{heard}");
    assert!(!heard.contains("120\n121"), "half of it: {heard}");
    assert!(heard.contains("[secret:COUNT_KEY]"), "{heard}");
    assert!(heard.contains("119\n[secret:COUNT_KEY]\n123"), "{heard}");
    assert_contiguous(&chunks);
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// A client that connects while the reply is half written reads what hostd holds, from where it says: the whole of it,
// or the rest of a message from a character offset; a task that is over says `settled`.
#[tokio::test(flavor = "multi_thread")]
async fn crew_text_since_returns_what_a_late_client_missed_and_settled_when_the_task_is_over() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    // The first 20 lines: init, message_start, block start and about 16 deltas, then `SETTLE`, then the engine waits.
    let (client, id) = headless_claude(tmp.path(), 20, &format!("printf '%s\\n' '{SETTLE}'")).await;
    want(&client, &["crew_stream"]).await;
    let mut events = client.events();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "count", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    // What the engine wrote is heard once the timer has flushed all of it, never before: the chunk that carries the
    // `SETTLE` is the last one, whichever delta the first flush met.
    let mut chunks = vec![];
    tokio::time::timeout(HANG, async {
        loop {
            let ev = events.recv().await.unwrap();
            if ev["ev"] == "crew_text" && ev["task_id"] == task.as_str() {
                chunks.push((*ev).clone());
                if spoken(&chunks).ends_with("62\n") {
                    return;
                }
            }
        }
    })
    .await
    .expect("the head of the reply before the engine ends");
    let first = &chunks[0];
    assert_eq!(first["offset"], 0);
    assert_contiguous(&chunks);

    let held = client
        .call("crew_text_since", json!({"id": id, "task": task}))
        .await
        .unwrap();
    assert_eq!(held["settled"], false);
    assert_eq!(held["more"], false);
    let m = &held["messages"][0];
    assert_eq!(m["message_id"], first["message_id"]);
    assert_eq!(m["start"], 0);
    assert_eq!(m["ended"], false);
    let text = m["text"].as_str().unwrap().to_string();
    assert_eq!(text, spoken(&chunks), "what it holds is what it pushed");
    let message = first["message_id"].as_str().unwrap();
    fixture(
        "crew_text_since.json",
        &held,
        &[
            (message, "message-1"),
            (&id, "crewmate-1"),
            (&task, "task-1"),
        ],
    );

    // From the middle of the message: the rest, from that character.
    let rest = client
        .call(
            "crew_text_since",
            json!({"id": id, "task": task, "message": first["message_id"], "offset": 3}),
        )
        .await
        .unwrap();
    assert_eq!(rest["messages"][0]["start"], 3);
    assert_eq!(
        rest["messages"][0]["text"],
        json!(text.chars().skip(3).collect::<String>())
    );
    // A message hostd does not hold: everything it holds.
    let all = client
        .call(
            "crew_text_since",
            json!({"id": id, "task": task, "message": "gone", "offset": 99}),
        )
        .await
        .unwrap();
    assert_eq!(all["messages"][0]["text"], json!(text));
    // A task the crewmate does not have is an error, never an empty history.
    assert!(
        client
            .call("crew_text_since", json!({"id": id, "task": "nope"}))
            .await
            .is_err()
    );

    std::fs::write(tmp.path().join("release"), "").unwrap();
    let reply = wait_task_state(&client, &id, &task, "done", HANG).await["reply"]
        .as_str()
        .unwrap()
        .to_string();
    let over = client
        .call("crew_text_since", json!({"id": id, "task": task}))
        .await
        .unwrap();
    assert_eq!(over["settled"], true, "{over}");
    assert_eq!(
        over["messages"],
        json!([]),
        "the task holds the reply: {reply}"
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
}

/// A terminal task that ends at once.
fn quick_agent(dir: &Path) -> std::path::PathBuf {
    fake_agent(dir, "claude", &Hooks::new().done("ok").script())
}

fn drain(rx: &mut Receiver<HostEvent>) -> Vec<Value> {
    let mut out = vec![];
    while let Ok(ev) = rx.try_recv() {
        out.push((*ev).clone());
    }
    out
}

// `crew_sync`: no cursor is a snapshot that hands one out, a cursor with nothing after it is `unchanged`, and what
// changed after it comes back as the changed rows and tasks, not as everything.
#[tokio::test(flavor = "multi_thread")]
async fn crew_sync_answers_snapshot_unchanged_or_only_what_changed() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&quick_agent(tmp.path()));
    let client = daemon(&dir).await;
    let busy = create_crewmate(&client, "Busy").await;
    let idle = create_crewmate(&client, "Idle").await;

    let first = client.call("crew_sync", json!({})).await.unwrap();
    assert_eq!(first["state"], "snapshot");
    assert_eq!(first["reason"], "first");
    let cursor = first["cursor"].as_str().unwrap().to_string();
    let same = client
        .call("crew_sync", json!({"since": cursor}))
        .await
        .unwrap();
    assert_eq!(same["state"], "unchanged");
    assert_eq!(same["cursor"], cursor);

    // One task of one crewmate, an hour of changes later.
    let v = client
        .call(
            "crewmate_task",
            json!({"id": busy, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &busy, &task, "done", HANG).await;

    let delta = client
        .call("crew_sync", json!({"since": cursor, "watch": [busy]}))
        .await
        .unwrap();
    assert_eq!(delta["state"], "delta", "{delta}");
    let rows: Vec<&str> = delta["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        rows,
        [busy.as_str()],
        "only the crewmate that changed, not {idle}: {delta}"
    );
    assert_eq!(delta["crewmates"][0]["last"]["state"], "done");
    // The task that was queued (a push that named none) and the one that ended are one task, whole.
    assert_eq!(delta["tasks"].as_array().unwrap().len(), 1, "{delta}");
    assert_eq!(delta["tasks"][0]["task"]["id"], task);
    assert_eq!(delta["tasks"][0]["task"]["state"], "done");
    assert_eq!(delta["tasks_changed"], json!([]));
    assert_eq!(delta["more"], false);
    // The epoch is made when hostd starts: the fixture keeps the shape of the cursor, not the clock.
    let epoch = cursor.split('.').next().unwrap().to_string();
    let ids = [
        (epoch.as_str(), "e1"),
        (&busy, "crewmate-1"),
        (&idle, "crewmate-2"),
        (&task, "task-1"),
    ];
    fixture("crew_sync_snapshot.json", &first, &ids);
    fixture("crew_sync_unchanged.json", &same, &ids);
    fixture("crew_sync_delta.json", &delta, &ids);
    // The same changes for a client that is not watching the crewmate: the row, and to read the tasks again.
    let unwatched = client
        .call("crew_sync", json!({"since": cursor}))
        .await
        .unwrap();
    assert_eq!(unwatched["tasks"], json!([]));
    assert_eq!(unwatched["tasks_changed"], json!([busy]));
    // Applying the page's cursor leaves nothing.
    let next = delta["cursor"].as_str().unwrap();
    let done = client
        .call("crew_sync", json!({"since": next}))
        .await
        .unwrap();
    assert_eq!(done["state"], "unchanged", "{done}");

    // A page that is cut says so, and goes on from its cursor.
    let page = client
        .call(
            "crew_sync",
            json!({"since": cursor, "watch": [busy], "limit": 1}),
        )
        .await
        .unwrap();
    assert_eq!(page["more"], true, "{page}");
    let rest = client
        .call(
            "crew_sync",
            json!({"since": page["cursor"], "watch": [busy]}),
        )
        .await
        .unwrap();
    assert_ne!(rest["state"], "snapshot", "{rest}");

    // A cursor that is not this run's: read everything again.
    let other = client
        .call("crew_sync", json!({"since": "0.1"}))
        .await
        .unwrap();
    assert_eq!(other["state"], "snapshot");
    assert_eq!(other["reason"], "epoch");
    // A crewmate that was deleted is told as removed.
    client
        .call("crewmate_delete", json!({"id": idle}))
        .await
        .unwrap();
    let gone = client
        .call("crew_sync", json!({"since": next}))
        .await
        .unwrap();
    assert_eq!(gone["removed"], json!([idle]), "{gone}");

    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A restart of hostd is another epoch: the phone's cursor from before it is answered with a snapshot, never with a
// delta of a log that no longer has what it missed.
#[tokio::test(flavor = "multi_thread")]
async fn a_cursor_from_before_a_restart_is_a_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    create_crewmate(&client, "One").await;
    let cursor = client.call("crew_sync", json!({})).await.unwrap()["cursor"]
        .as_str()
        .unwrap()
        .to_string();
    client.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(600)).await;
    let again = daemon(&dir).await;
    let answer = again
        .call("crew_sync", json!({"since": cursor}))
        .await
        .unwrap();
    assert_eq!(answer["state"], "snapshot", "{answer}");
    assert_eq!(answer["reason"], "epoch");
    again.call("shutdown", json!({})).await.ok();
}

// What a client that asked for `crew_sync` is pushed: the numbered, slim `crewmate_task`; and what one that did not
// ask is pushed: the whole task, with no number, exactly as before.
#[tokio::test(flavor = "multi_thread")]
async fn a_synced_client_is_pushed_a_numbered_slim_task_and_the_others_the_whole_task() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&quick_agent(tmp.path()));
    let synced = daemon(&dir).await;
    let plain = HostClient::connect_dir(&dir, "test").await.unwrap();
    let id = create_crewmate(&synced, "Pat").await;
    want(&synced, &["crew_sync"]).await;
    let (mut synced_events, mut plain_events) = (synced.events(), plain.events());
    let v = synced
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&synced, &id, &task, "done", HANG).await;
    synced.call("info", json!({})).await.unwrap();
    plain.call("info", json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let pushes = |all: &[Value]| -> Vec<Value> {
        all.iter()
            .filter(|e| e["ev"] == "crewmate_task" && e["task"]["id"] == task.as_str())
            .cloned()
            .collect()
    };
    let (s, p) = (
        pushes(&drain(&mut synced_events)),
        pushes(&drain(&mut plain_events)),
    );
    assert!(!s.is_empty() && s.len() == p.len(), "{s:#?} / {p:#?}");
    let revs: Vec<u64> = s
        .iter()
        .map(|e| e["rev"].as_u64().expect("numbered"))
        .collect();
    assert!(revs.windows(2).all(|w| w[0] < w[1]), "growing: {revs:?}");
    assert!(
        s.iter()
            .all(|e| e["slim"] == true && e["task"].get("prompt").is_none())
    );
    assert_eq!(s.last().unwrap()["task"]["state"], "done");
    fixture(
        "crewmate_task_slim_event.json",
        s.last().unwrap(),
        &[(&id, "crewmate-1"), (&task, "task-1")],
    );
    for e in &p {
        assert!(e.get("rev").is_none() && e.get("slim").is_none(), "{e}");
        assert_eq!(e["task"]["prompt"], "go", "the whole task: {e}");
    }
    crate::crew::runner::set_test_agent_bin(None);
    synced.call("shutdown", json!({})).await.ok();
}

// A connection that stops reading past its cap misses pushes, and is told to read again once it has room: never
// before, and only a connection that asked for `crew_sync`. One that did not ask has nothing to read it with.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_that_stopped_reading_is_told_to_read_again_once_it_has_room() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let (tx, mut rx) = crate::pty::out_with_cap(400);
    let (tx_plain, mut rx_plain) = crate::pty::out_with_cap(400);
    let synced = hub.add_subscriber(tx.clone());
    let plain = hub.add_subscriber(tx_plain.clone());
    hub.want(synced, &["crew_sync".to_string()]);
    let line = crate::crew::events::crew_paused(true);
    // Nobody reads: the queue fills and the pushes are refused.
    for _ in 0..40 {
        hub.broadcast(line.clone());
    }
    assert!(
        tx.pending() < 400 + line.len() * 2,
        "never past its cap: {}",
        tx.pending()
    );
    // Still full: nothing is forced yet, whatever is pushed.
    hub.broadcast(line.clone());
    let mut got = vec![];
    while let Some(l) = rx.try_recv() {
        got.push(l);
    }
    assert!(got.iter().all(|l| !l.contains("crew_resync")), "{got:?}");
    assert!(
        got.iter().all(|l| l.starts_with(r#"{"rev":"#)),
        "numbered: {got:?}"
    );
    // It has room now: the next push is preceded by the order to read again.
    hub.broadcast(line.clone());
    let mut after = vec![];
    while let Some(l) = rx.try_recv() {
        after.push(l);
    }
    assert_eq!(after.len(), 2, "{after:?}");
    assert!(
        after[0].contains(r#""ev":"crew_resync""#) && after[0].contains("slow_client"),
        "{after:?}"
    );
    assert!(after[1].contains("crew_paused"));
    // Told once, not on every push.
    hub.broadcast(line.clone());
    assert_eq!(
        rx.try_recv().map(|l| l.contains("crew_resync")),
        Some(false)
    );

    // The one that did not ask: its pushes are the originals and no `crew_resync` ever.
    let mut plain_lines = vec![];
    while let Some(l) = rx_plain.try_recv() {
        plain_lines.push(l);
    }
    assert!(plain_lines.iter().all(|l| l == &line), "{plain_lines:?}");
    hub.remove_subscriber(synced);
    hub.remove_subscriber(plain);
    client.call("shutdown", json!({})).await.ok();
}

// The `crew_text` push as the clients read it: the real serializer's line for a message in three chunks and its end.
#[test]
fn the_text_push_the_clients_read() {
    use crate::crew::events::text;
    let lines = json!([
        text(
            "crewmate-1",
            "task-1",
            "message-1",
            0,
            "Looking at the",
            3,
            false,
            false
        ),
        text(
            "crewmate-1",
            "task-1",
            "message-1",
            14,
            " failing tests, ",
            3,
            false,
            false
        ),
        text(
            "crewmate-1",
            "task-1",
            "message-1",
            30,
            "ol\u{e1} \u{2713}",
            4,
            false,
            false
        ),
        text("crewmate-1", "task-1", "message-1", 35, "", 4, true, true),
    ]);
    // Offsets count characters, not bytes: the third chunk holds a two-byte and a three-byte character.
    assert_eq!("ol\u{e1} \u{2713}".chars().count(), 5);
    assert!(lines[3]["end"] == true && lines[0].get("end").is_none());
    fixture("crew_text_chunks.json", &lines, &[]);
}

// The point of R12 in bytes, on the real wire: what each kind of client receives for one run of 50 tool calls on a
// crewmate that has 60 finished tasks of its own (30 steps and a long reply each). The clients before this change read
// the whole task in every push and, on every push, `crewmate_tasks` and `crewmate_list` again (the phone asks for 50
// tasks, the desktop for 100); a client that asked for `crew_sync` is pushed a slim task and asks what changed. Sizes are
// the JSON of what arrived (events) and of the `data` of each reply, which is what the NDJSON wire carries. The numbers
// are printed (`--nocapture`) and go in the pull request.
#[tokio::test(flavor = "multi_thread")]
async fn a_fifty_call_run_moves_a_fraction_of_the_bytes_to_a_client_that_asked_for_crew_sync() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let script = r#"i=1
while [ $i -le 50 ]; do
  printf '{"type":"assistant","message":{"id":"msg_%s","role":"assistant","content":[{"type":"tool_use","id":"toolu_%s","name":"Bash","input":{"command":"cargo test -p atlas-host --lib crew::runner step %s"}}]}}\n' $i $i $i
  printf '{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_%s","content":"ok","is_error":false}]}}\n' $i
  sleep 0.03
  i=$((i+1))
done
printf '{"type":"result","subtype":"success","is_error":false,"result":"all fifty passed","session_id":"s1"}\n'"#;
    let bin = fake_agent(tmp.path(), "claude", script);
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into())));
    let client = daemon(&dir).await;
    let id = super::engine_steps::new_crewmate(&client, "claude").await;
    let hub = hub_of(&dir).await;
    // The crewmate's history: 60 finished tasks, 30 steps each, a summarized reply.
    for n in 0..60u64 {
        let mut t = crate::crew::Task::new(
            "desktop",
            format!("task number {n}: review the change and report"),
        );
        t.ts = 1_700_000_000 + n;
        t.state = crate::crew::store::TaskState::Done;
        t.started_at = Some(t.ts + 1);
        t.finished_at = Some(t.ts + 90);
        t.steps = (0..30)
            .map(|i| crate::crew::store::Step {
                ts: t.ts + i,
                text: format!("Bash cargo test -p atlas-host --lib crew::runner step {i}"),
                group: None,
            })
            .collect();
        t.result = Some("r".repeat(600));
        t.reply = t.result.clone();
        t.reply_full = Some("R".repeat(6000));
        t.summarized = true;
        hub.crew.store.append_task(&id, &t).unwrap();
    }
    let size = |v: &Value| v.to_string().len();

    // Three clients on the same server: a phone and a desktop as they are today, and one that asked for the cursor.
    let phone = HostClient::connect_dir(&dir, "test").await.unwrap();
    let desktop = HostClient::connect_dir(&dir, "test").await.unwrap();
    let synced = HostClient::connect_dir(&dir, "test").await.unwrap();
    want(&synced, &["crew_sync"]).await;
    let first = synced.call("crew_sync", json!({})).await.unwrap();
    let mut cursor = first["cursor"].as_str().unwrap().to_string();

    let (phone_ev, desktop_ev, mut synced_ev) = (phone.events(), desktop.events(), synced.events());
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "run the tests", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();

    // The old client: for every push of the task, the whole push, then the two lists again.
    let old = |client: HostClient,
               mut ev: Receiver<HostEvent>,
               limit: u64,
               id: String,
               task: String| async move {
        let (mut bytes, mut pushes) = (0usize, 0usize);
        let end = tokio::time::timeout(HANG, async {
            loop {
                let e = ev.recv().await.expect("events");
                if e["ev"] != "crewmate_task" || e["crewmate_id"] != id.as_str() {
                    continue;
                }
                pushes += 1;
                bytes += e.to_string().len();
                let tasks = client
                    .call("crewmate_tasks", json!({"id": id, "limit": limit}))
                    .await
                    .unwrap();
                let list = client.call("crewmate_list", json!({})).await.unwrap();
                bytes += tasks.to_string().len() + list.to_string().len();
                if e["task"]["id"] == task.as_str() && e["task"]["state"] == "done" {
                    return;
                }
            }
        })
        .await;
        assert!(end.is_ok(), "the run never ended for a client");
        (bytes, pushes)
    };
    let phone_run = tokio::spawn(old(phone.clone(), phone_ev, 50, id.clone(), task.clone()));
    let desktop_run = tokio::spawn(old(
        desktop.clone(),
        desktop_ev,
        100,
        id.clone(),
        task.clone(),
    ));

    // The new client: a slim push, then what changed after its cursor, the open crewmate's tasks whole.
    let (mut new_bytes, mut new_pushes) = (size(&first), 0usize);
    let end = tokio::time::timeout(HANG, async {
        loop {
            let e = synced_ev.recv().await.expect("events");
            if e["ev"] != "crewmate_task" || e["crewmate_id"] != id.as_str() {
                continue;
            }
            new_pushes += 1;
            new_bytes += e.to_string().len();
            let d = synced
                .call("crew_sync", json!({"since": cursor, "watch": [id]}))
                .await
                .unwrap();
            new_bytes += size(&d);
            cursor = d["cursor"].as_str().unwrap().to_string();
            if e["task"]["id"] == task.as_str() && e["task"]["state"] == "done" {
                return;
            }
        }
    })
    .await;
    assert!(end.is_ok(), "the run never ended for the synced client");
    let ((phone_bytes, phone_pushes), (desktop_bytes, desktop_pushes)) =
        (phone_run.await.unwrap(), desktop_run.await.unwrap());

    // One more `crew_sync` brings the synced client to the end state: nothing is missing.
    let tail = synced
        .call("crew_sync", json!({"since": cursor, "watch": [id]}))
        .await
        .unwrap();
    assert_ne!(tail["state"], "snapshot", "{tail}");

    println!(
        "R12 bench, 50 tool calls, 60 finished tasks of 30 steps:\n  phone before   {phone_bytes:>10} bytes over {phone_pushes} pushes\n  desktop before {desktop_bytes:>10} bytes over {desktop_pushes} pushes\n  crew_sync      {new_bytes:>10} bytes over {new_pushes} pushes"
    );
    assert!(
        new_bytes * 20 < phone_bytes && new_bytes * 20 < desktop_bytes,
        "the cursor must move at least twenty times fewer bytes: phone {phone_bytes}, desktop {desktop_bytes}, sync {new_bytes}"
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
}
