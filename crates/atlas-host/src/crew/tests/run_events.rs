//! Typed run events, the attention list and the review gate (N2, #696), through a real hostd: a task of a headless
//! engine and a task of a terminal agent both push `crew_run` events with a sequence number, a call's start and end
//! pair by the engine's own call id, a client that did not ask for them (`push_wants`) is pushed exactly what it was
//! before, a phone sees them within its scopes and never the content of a held call, and `crew_attention` lists what
//! needs a person across every crewmate, oldest first, until it is answered.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::broadcast::Receiver;

use super::engine_steps::{CLAUDE, engine_bin, new_crewmate};
use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, log_task, stop_daemon,
    use_agent_bin, wait_task_state,
};
use super::permissions::rig;
use crate::HostClient;
use crate::client::HostEvent;
use crate::crew::run_events::RunEvent;

const CAP: &str = "crew_run_events";
const HANG: Duration = atlas_core::scaling::HANG;

/// What this client asks hostd to push besides what every client gets.
async fn want(client: &HostClient) {
    client
        .call("push_wants", json!({"caps": [CAP]}))
        .await
        .expect("push_wants");
}

/// The `crew_run` pushes of `task`, in the order they arrived, up to the first one `last` accepts.
async fn run_events(
    events: &mut Receiver<HostEvent>,
    task: &str,
    mut last: impl FnMut(&Value) -> bool,
) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let got = tokio::time::timeout(HANG, async {
        loop {
            let ev = events.recv().await.expect("events");
            if ev["ev"] == "crew_run" && ev["task_id"] == task {
                out.push((*ev).clone());
                if last(&ev) {
                    return;
                }
            }
        }
    })
    .await;
    assert!(got.is_ok(), "the run events stopped short: {out:#?}");
    out
}

fn kind(ev: &Value) -> &str {
    ev["event"]["type"].as_str().unwrap_or_default()
}

fn is_tool(ev: &Value) -> bool {
    kind(ev).starts_with("tool_")
}

fn phase(ev: &Value) -> Option<&str> {
    (kind(ev) == "phase")
        .then(|| ev["event"]["phase"].as_str())
        .flatten()
}

/// `(type, call_id)` of the tool events.
fn rows(evs: &[Value]) -> Vec<(String, String)> {
    evs.iter()
        .filter(|e| is_tool(e))
        .map(|e| {
            (
                kind(e).to_string(),
                e["event"]["call_id"].as_str().unwrap_or_default().into(),
            )
        })
        .collect()
}

fn seqs(evs: &[Value]) -> Vec<u64> {
    evs.iter().map(|e| e["seq"].as_u64().unwrap()).collect()
}

/// `live` as the clients' fixture holds it: what changes from run to run (ids, the clock, how long a call took) is
/// pinned, the shape is what the producer wrote (`contract::check` writes it with `UPDATE_FIXTURES=1`).
pub(super) fn fixture(name: &str, live: &Value, ids: &[(&str, &str)]) {
    let mut text = live.to_string();
    for (real, pinned) in ids {
        text = text.replace(real, pinned);
    }
    let mut live: Value = serde_json::from_str(&text).unwrap();
    pin_numbers(&mut live);
    super::contract::check(name, &live);
}

/// The clock and the durations of a run: the numbers a fixture cannot keep.
fn pin_numbers(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match (k.as_str(), &*x) {
                    ("ts" | "since" | "started_at" | "finished_at", Value::Number(_)) => {
                        *x = json!(1_700_000_000u64)
                    }
                    ("rev", Value::Number(_)) => *x = json!(7),
                    ("gen", Value::Number(_)) => *x = json!(1_700_000_000_000u64),
                    ("duration_ms", Value::Number(_)) => *x = json!(1250),
                    ("age_s", Value::Number(_)) => *x = json!(42),
                    // How long a `stalled` run had been silent: the tests shorten the watchdog.
                    ("secs", Value::Number(_)) => *x = json!(130),
                    ("expires_at", Value::Number(_)) => *x = json!(1_700_001_800u64),
                    _ => pin_numbers(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(pin_numbers),
        _ => {}
    }
}

// Incident #696: a client was told of a tool call only through `steps` of `crewmate_task`: the whole task again for
// every step, 80 characters, no id, no status, nothing for a call that failed. A headless claude task now pushes a
// `tool_started` and a `tool_ended` per call, paired by claude's own id, while it works.
#[tokio::test(flavor = "multi_thread")]
async fn a_headless_claude_task_pushes_a_typed_event_per_tool_call_while_it_works() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let bin = engine_bin(tmp.path(), "claude", CLAUDE);
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = new_crewmate(&client, "claude").await;
    want(&client).await;
    let mut events = client.events();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "list the files", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();

    // While the engine still holds its reply back: the two calls, each started and ended.
    let mut seen = 0;
    let working = run_events(&mut events, &task, |e| {
        seen += usize::from(kind(e) == "tool_ended");
        seen == 2
    })
    .await;
    std::fs::write(tmp.path().join("release"), "").unwrap();
    let rest = run_events(&mut events, &task, |e| phase(e) == Some("done")).await;
    let all: Vec<Value> = working.iter().chain(&rest).cloned().collect();

    assert_eq!(
        rows(&all),
        [
            ("tool_started", "toolu_015XxziyuBCXkka8QToWCA9m"),
            ("tool_ended", "toolu_015XxziyuBCXkka8QToWCA9m"),
            ("tool_started", "toolu_01KZwecLS2W3ZcDgGxgXkJzE"),
            ("tool_ended", "toolu_01KZwecLS2W3ZcDgGxgXkJzE"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string())),
        "{all:#?}"
    );
    let at = |i: usize| all.iter().filter(|e| is_tool(e)).nth(i).unwrap()["event"].clone();
    assert_eq!(at(0)["tool"], "Bash");
    assert_eq!(at(0)["summary"], "ls missing-dir");
    // The first call failed (`is_error` in claude's own stream), the second did not; both took a measurable time.
    assert_eq!(at(1)["ok"], false, "{}", at(1));
    assert_eq!(at(3)["ok"], true, "{}", at(3));
    assert!(at(1)["duration_ms"].is_u64(), "{}", at(1));
    assert_eq!(at(3)["summary"], "ls -1");

    // One sequence per task, with no gap, starting at 1; it is running before its first call, and settles last.
    assert_eq!(
        seqs(&all),
        (1..=all.len() as u64).collect::<Vec<_>>(),
        "{all:#?}"
    );
    let first_tool = all.iter().position(is_tool).unwrap();
    assert!(
        all[..first_tool]
            .iter()
            .any(|e| phase(e) == Some("running")),
        "{all:#?}"
    );
    let reply = wait_task_state(&client, &id, &task, "done", HANG).await["reply"].clone();
    let texts: Vec<&Value> = all.iter().filter(|e| kind(e) == "text").collect();
    assert_eq!(texts.len(), 1, "one final reply: {all:#?}");
    assert_eq!(texts[0]["event"]["text"], reply);
    assert_eq!(phase(all.last().unwrap()), Some("done"), "{all:#?}");

    // Never the raw input of a call: claude's own `description` of the first one is in its input, not in the event.
    let wire = serde_json::to_string(&all).unwrap();
    assert!(!wire.contains("List a nonexistent directory"), "{wire}");
    assert!(!wire.contains("tool_input"), "{wire}");
    fixture(
        "crew_run_headless.json",
        &json!(all),
        &[(&id, "crewmate-1"), (&task, "task-1")],
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
}

/// A terminal claude that reports two calls through its hooks (the second fails) and ends.
fn terminal_agent(dir: &Path) -> PathBuf {
    let script = Hooks::new()
        .post(json!({"event": "pre_tool_use", "tool_name": "Bash", "tool_use_id": "toolu_t1",
                     "tool_input": {"command": "cargo test -p atlas-host", "description": "Run the tests"}}))
        .post(json!({"event": "post_tool_use", "tool_name": "Bash", "tool_use_id": "toolu_t1",
                     "tool_input": {"command": "cargo test -p atlas-host"}}))
        .post(json!({"event": "tool_call", "tool_name": "Edit", "tool_use_id": "toolu_t2",
                     "tool_input": {"file_path": "src/lib.rs", "new_string": "SECRET-BODY-OF-THE-EDIT"}}))
        .post(json!({"event": "tool_execution_end", "tool_name": "Edit", "tool_use_id": "toolu_t2",
                     "is_error": true}))
        .done("all green")
        .script();
    fake_agent(dir, "claude", &script)
}

/// A terminal task that ran to its end, and every `crew_run` push it made.
struct Ran {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    client: HostClient,
    id: String,
    task: String,
    pushed: Vec<Value>,
}

async fn terminal_run() -> Ran {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&terminal_agent(tmp.path()));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Pat").await;
    want(&client).await;
    let mut events = client.events();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "run the tests", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    let pushed = run_events(&mut events, &task, |e| phase(e) == Some("done")).await;
    crate::crew::runner::set_test_agent_bin(None);
    Ran {
        _tmp: tmp,
        dir,
        client,
        id,
        task,
        pushed,
    }
}

// A terminal agent's hooks and a headless engine's stream reach clients through the same events: the rows read the
// same, and a call whose hook says nothing of its result has `ok: null` (a client does not guess a failure).
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_task_pushes_the_same_events_from_its_hooks() {
    let ran = terminal_run().await;
    let evs = &ran.pushed;
    assert_eq!(
        rows(evs),
        [
            ("tool_started", "toolu_t1"),
            ("tool_ended", "toolu_t1"),
            ("tool_started", "toolu_t2"),
            ("tool_ended", "toolu_t2"),
        ]
        .map(|(a, b)| (a.to_string(), b.to_string())),
        "{evs:#?}"
    );
    let tools: Vec<&Value> = evs.iter().filter(|e| is_tool(e)).collect();
    assert_eq!(tools[0]["event"]["summary"], "cargo test -p atlas-host");
    assert!(tools[1]["event"]["ok"].is_null(), "{}", tools[1]);
    assert_eq!(tools[2]["event"]["tool"], "Edit");
    assert_eq!(tools[2]["event"]["summary"], "src/lib.rs");
    assert_eq!(tools[3]["event"]["ok"], false, "{}", tools[3]);
    assert_eq!(seqs(evs), (1..=evs.len() as u64).collect::<Vec<_>>());
    assert!(
        !serde_json::to_string(evs)
            .unwrap()
            .contains("SECRET-BODY-OF-THE-EDIT")
    );
    let texts: Vec<&Value> = evs.iter().filter(|e| kind(e) == "text").collect();
    assert_eq!(texts[0]["event"]["text"], "all green");
    fixture(
        "crew_run_terminal.json",
        &json!(evs),
        &[(&ran.id, "crewmate-1"), (&ran.task, "task-1")],
    );
    ran.client.call("shutdown", json!({})).await.ok();
}

/// A claude stream whose agent keeps a checklist: `TodoWrite` three times (the third repeats the second), each with
/// its result, then the reply. `secret` is in the text of one item.
fn todo_stream(secret: &str) -> String {
    let todo = |id: &str, todos: Value| {
        json!({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": id, "name": "TodoWrite", "input": {"todos": todos}}]}})
    };
    let result = |id: &str| {
        json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": id, "is_error": false,
             "content": "Todos have been modified successfully"}]}})
    };
    let item = |content: &str, status: &str| json!({"content": content, "status": status, "activeForm": format!("Doing {content}")});
    let second = json!([
        item("Read the code", "completed"),
        item(&format!("Fix it with {secret}"), "in_progress"),
        item("Run the tests", "pending"),
    ]);
    [
        json!({"type": "system", "subtype": "init", "session_id": "s1", "tools": ["TodoWrite"]}),
        todo(
            "toolu_t1",
            json!([
                item("Read the code", "in_progress"),
                item(&format!("Fix it with {secret}"), "pending"),
                item("Run the tests", "pending"),
            ]),
        ),
        result("toolu_t1"),
        todo("toolu_t2", second.clone()),
        result("toolu_t2"),
        todo("toolu_t3", second),
        result("toolu_t3"),
        json!({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "text", "text": "Done."}]}}),
        json!({"type": "result", "subtype": "success", "is_error": false, "result": "Done."}),
    ]
    .iter()
    .map(Value::to_string)
    .collect::<Vec<_>>()
    .join("\n")
        + "\n"
}

// A crewmate's checklist used to reach a client only as one more tool row (`TodoWrite`, with a path-less summary): the
// most trusted signal of how far a run is went unread. A headless claude task that keeps a todo list now pushes a `plan`
// event with the whole list each time it changes, in the shape every engine shares, with the crewmate's secrets scrubbed;
// a list it writes again unchanged is no event; and `crew_run_since` returns the same events.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_keeps_a_todo_list_pushes_the_plan_as_a_snapshot_a_client_reads_back() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let secret = "ghp_plan_secret_value_42";
    let bin = engine_bin(tmp.path(), "claude", &todo_stream(secret));
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = new_crewmate(&client, "claude").await;
    client
        .call(
            "crewmate_secret_set",
            json!({"mode": "env", "id": id, "key": "GITHUB_TOKEN", "value": secret}),
        )
        .await
        .unwrap();
    want(&client).await;
    let mut events = client.events();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "fix it", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    let working = run_events(&mut events, &task, |e| {
        kind(e) == "tool_ended" && e["event"]["call_id"] == "toolu_t3"
    })
    .await;
    std::fs::write(tmp.path().join("release"), "").unwrap();
    let rest = run_events(&mut events, &task, |e| phase(e) == Some("done")).await;
    let all: Vec<Value> = working.iter().chain(&rest).cloned().collect();

    let plans: Vec<&Value> = all.iter().filter(|e| kind(e) == "plan").collect();
    assert_eq!(
        plans.len(),
        2,
        "the repeated list is not an event: {all:#?}"
    );
    let items = |e: &Value| -> Vec<(String, String)> {
        e["event"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["text"].as_str().unwrap().to_string(),
                    i["status"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    let status = |e: &Value| items(e).into_iter().map(|(_, s)| s).collect::<Vec<_>>();
    let text = |e: &Value, i: usize| items(e)[i].0.clone();
    assert_eq!(
        status(plans[0]),
        ["active", "pending", "pending"],
        "{plans:#?}"
    );
    assert_eq!(
        status(plans[1]),
        ["done", "active", "pending"],
        "{plans:#?}"
    );
    assert_eq!(text(plans[1], 0), "Read the code");
    assert_eq!(text(plans[1], 2), "Run the tests");
    // The secret is replaced in the text of the item that carried it, not the item dropped.
    assert!(text(plans[1], 1).starts_with("Fix it with "), "{plans:#?}");
    assert_ne!(text(plans[1], 1), format!("Fix it with {secret}"));
    // The plan comes right after the call that wrote it, and the sequence has no gap.
    assert_eq!(
        seqs(&all),
        (1..=all.len() as u64).collect::<Vec<_>>(),
        "{all:#?}"
    );
    let wire = serde_json::to_string(&all).unwrap();
    assert!(!wire.contains(secret), "the secret is on the wire: {wire}");

    // What a client that missed the pushes reads: the same events.
    wait_task_state(&client, &id, &task, "done", HANG).await;
    let since = client
        .call("crew_run_since", json!({"id": id, "task": task, "seq": 0}))
        .await
        .unwrap();
    assert_eq!(since["events"], json!(all), "{since:#}");
    fixture(
        "crew_run_plan.json",
        &json!(all),
        &[(&id, "crewmate-1"), (&task, "task-1")],
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// What a client that missed a push reads back: `crew_run_since {id, task, seq}` answers with the events after `seq`
// exactly as they were pushed (one code path in the client), at most `limit` of them (`more` says there are others),
// and from the files, so a restart of hostd loses none.
#[tokio::test(flavor = "multi_thread")]
async fn crew_run_since_returns_what_a_client_missed_bounded_and_across_a_restart() {
    let ran = terminal_run().await;
    let (id, task, all) = (&ran.id, &ran.task, &ran.pushed);
    let since = |seq: u64, limit: Option<u64>| {
        let mut args = json!({"id": id, "task": task, "seq": seq});
        if let Some(l) = limit {
            args["limit"] = json!(l);
        }
        ran.client.call("crew_run_since", args)
    };

    let whole = since(0, None).await.unwrap();
    assert_eq!(whole["events"], json!(all), "{whole}");
    assert_eq!(whole["last_seq"], all.len());
    assert_eq!(whole["more"], false);

    let missed = since(3, None).await.unwrap();
    assert_eq!(missed["events"], json!(&all[3..]), "{missed}");

    let page = since(0, Some(2)).await.unwrap();
    assert_eq!(page["events"], json!(&all[..2]));
    assert_eq!(page["more"], true);
    assert_eq!(page["last_seq"], all.len(), "the newest, not the page's");

    fixture(
        "crew_run_since.json",
        &page,
        &[(id, "crewmate-1"), (task, "task-1")],
    );
    let nothing = since(all.len() as u64, None).await.unwrap();
    assert_eq!(nothing["events"], json!([]));
    assert_eq!(nothing["last_seq"], all.len());

    // A task this crewmate does not have is an error, never an empty history.
    let err = ran
        .client
        .call(
            "crew_run_since",
            json!({"id": id, "task": "nope", "seq": 0}),
        )
        .await;
    assert!(err.is_err(), "{err:?}");

    // The daemon restarts: the files have it.
    stop_daemon(&ran.client, &ran.dir).await;
    let again = daemon(&ran.dir).await;
    let after = again
        .call("crew_run_since", json!({"id": id, "task": task, "seq": 0}))
        .await
        .unwrap();
    assert_eq!(after["events"], json!(all), "{after}");
    again.call("shutdown", json!({})).await.ok();
}

// The events file stops at 512 KiB and the numbers do not: pushes go on past what is stored. A restart of hostd then
// numbers on from the last stored line, below what clients already hold, and a client ignores a number it has passed
// (#984). The run after the restart says so with a `gen` no earlier run had; before it, no event carries one.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_that_finds_the_events_file_full_starts_a_new_generation() {
    let ran = terminal_run().await;
    let (id, task) = (&ran.id, &ran.task);
    assert!(
        ran.pushed.iter().all(|e| e.get("gen").is_none()),
        "a run that never restarted has no gen: {:#?}",
        ran.pushed
    );
    let hub = hub_of(&ran.dir).await;
    let mut events = ran.client.events();
    // Push until the file is full and past it: the clients hold what was pushed, the file what fit. Long names keep the
    // pushes that fill it far under what the client's channel holds, which this test reads only afterwards.
    let req = "r".repeat(1024);
    while !hub.crew.store.read_run_events(id, task).1 {
        hub.crew.runs.emit_for_task(
            &hub,
            id,
            task,
            RunEvent::ApprovalHeld {
                req: req.clone(),
                tool: "Bash".into(),
                expires_at: 1,
            },
        );
    }
    for _ in 0..5 {
        hub.crew.runs.emit_for_task(
            &hub,
            id,
            task,
            RunEvent::Phase {
                phase: "running",
                on: None,
            },
        );
    }
    let (stored, _) = hub.crew.store.read_run_events(id, task);
    let last_stored = serde_json::from_str::<Value>(stored.last().unwrap()).unwrap()["seq"]
        .as_u64()
        .unwrap();
    // The pushes cross a socket: wait for the newest one to arrive.
    let held = hub.crew.runs.newest(&hub, id, task);
    assert!(held >= last_stored + 5, "pushes went past the file");
    let pushed = run_events(&mut events, task, |e| e["seq"] == held).await;
    assert!(pushed.iter().all(|e| e.get("gen").is_none()));

    stop_daemon(&ran.client, &ran.dir).await;
    let again = daemon(&ran.dir).await;
    want(&again).await;
    let mut events = again.events();
    let hub = hub_of(&ran.dir).await;
    for _ in 0..3 {
        hub.crew.runs.emit_for_task(
            &hub,
            id,
            task,
            RunEvent::Phase {
                phase: "running",
                on: None,
            },
        );
    }
    let after = run_events(&mut events, task, |e| e["seq"] == last_stored + 3).await;
    assert_eq!(
        seqs(&after),
        [last_stored + 1, last_stored + 2, last_stored + 3]
    );
    assert!(
        last_stored < held,
        "the numbers went back: that is what a client ignores"
    );
    let generation = after[0]["gen"].as_u64().expect("a new generation says so");
    assert!(generation > 0);
    assert!(
        after.iter().all(|e| e["gen"] == generation),
        "one generation for the run: {after:#?}"
    );
    // What the clients read: the numbers a client holds before the restart are above these (their tests start from 300).
    let mut lines = json!(after);
    for (n, line) in lines.as_array_mut().unwrap().iter_mut().enumerate() {
        line["seq"] = json!(101 + n);
    }
    fixture(
        "crew_run_generation.json",
        &lines,
        &[(id, "crewmate-1"), (task, "task-1")],
    );
    again.call("shutdown", json!({})).await.ok();
}

// An old desktop build (it never says `push_wants`) is pushed exactly what it was before: the same `crewmate_task`
// lines a new client gets, and neither `crew_run` nor `crew_attention`.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_did_not_ask_gets_the_pushes_it_always_got() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&terminal_agent(tmp.path()));
    let new = daemon(&dir).await;
    let old = HostClient::connect_dir(&dir, "test").await.unwrap();
    let id = create_crewmate(&new, "Pat").await;
    want(&new).await;
    let (mut new_events, mut old_events) = (new.events(), old.events());
    let v = new
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "run the tests", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&new, &id, &task, "done", HANG).await;
    // The settle is the last thing a task pushes; whatever is still on its way came before the client saw `done`.
    new.call("info", json!({})).await.unwrap();
    old.call("info", json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;

    let drain = |rx: &mut Receiver<HostEvent>| {
        let mut out = vec![];
        while let Ok(ev) = rx.try_recv() {
            out.push((*ev).clone());
        }
        out
    };
    let (new_all, old_all) = (drain(&mut new_events), drain(&mut old_events));
    assert!(
        new_all.iter().any(|e| e["ev"] == "crew_run"),
        "the client that asked is pushed them: {new_all:#?}"
    );
    assert!(
        old_all
            .iter()
            .all(|e| e["ev"] != "crew_run" && e["ev"] != "crew_attention"),
        "{old_all:#?}"
    );
    let tasks = |all: &[Value]| -> Vec<Value> {
        all.iter()
            .filter(|e| e["ev"] == "crewmate_task")
            .cloned()
            .collect()
    };
    assert!(!tasks(&old_all).is_empty(), "{old_all:#?}");
    assert_eq!(tasks(&old_all), tasks(&new_all), "the same task pushes");
    for e in tasks(&old_all) {
        // The task itself, or none when the client is to read `crewmate_tasks`: never a key of this change.
        let extra: Vec<&str> = e
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .filter(|k| !["crewmate_id", "ev", "task"].contains(k))
            .collect();
        assert!(extra.is_empty(), "{e}");
    }
    crate::crew::runner::set_test_agent_bin(None);
    new.call("shutdown", json!({})).await.ok();
}

fn bash(command: &str) -> Value {
    json!({ "command": command })
}

// A held call is announced and resolved by request id, and the event says nothing of what the call is for (the
// command, the paths): that content is `agent_approval`'s, which needs the `approve` scope.
#[tokio::test(flavor = "multi_thread")]
async fn a_held_call_pushes_approval_held_and_resolved_with_no_content() {
    let rig = rig("claude", "ask").await;
    log_task(&rig.dir, &rig.id, "t1");
    want(&rig.client).await;
    let mut events = rig.client.events();
    let (call, ev) = rig
        .held("t1", "Bash", bash("cargo test --no-fail-fast SECRET-ARG"))
        .await;
    let req1 = ev["req"].as_str().unwrap().to_string();
    let first = run_events(&mut events, "t1", |e| kind(e) == "approval_held").await;
    let held = first.last().unwrap();
    assert_eq!(held["crewmate_id"], rig.id.as_str());
    assert_eq!(held["event"]["req"], ev["req"], "{held}");
    assert_eq!(held["event"]["tool"], "Bash");
    assert!(held["event"]["expires_at"].as_u64().unwrap() > 0, "{held}");

    rig.answer(&ev, true, None, None).await;
    call.await.unwrap();
    let second = run_events(&mut events, "t1", |e| kind(e) == "approval_resolved").await;
    let resolved = second.last().unwrap();
    assert_eq!(resolved["event"]["req"], ev["req"], "{resolved}");
    assert_eq!(resolved["event"]["decision"], "allow");
    assert_eq!(resolved["event"]["source"], "person");
    assert_eq!(
        resolved["seq"].as_u64().unwrap(),
        held["seq"].as_u64().unwrap() + 1
    );
    for e in [held, resolved] {
        let wire = e.to_string();
        assert!(
            !wire.contains("SECRET-ARG") && !wire.contains("cargo test"),
            "{wire}"
        );
    }

    // The same call denied.
    let (call, ev) = rig.held("t1", "Bash", bash("rm -rf target")).await;
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();
    let done = run_events(&mut events, "t1", |e| {
        kind(e) == "approval_resolved" && e["event"]["req"] == ev["req"]
    })
    .await;
    assert_eq!(done.last().unwrap()["event"]["decision"], "deny");
    let req2 = ev["req"].as_str().unwrap().to_string();
    // Every event of the task, in the order it arrived: its phase too (a held call is a task waiting).
    let all: Vec<Value> = first.iter().chain(&second).chain(&done).cloned().collect();
    fixture(
        "crew_run_approval.json",
        &json!(all),
        &[
            (&rig.id, "crewmate-1"),
            ("\"t1\"", "\"task-1\""),
            (&req1, "req-1"),
            (&req2, "req-2"),
        ],
    );
}

/// A phone paired with `client`'s daemon, limited to `scopes`.
async fn phone_with(client: &HostClient, scopes: &[&str]) -> crate::mobile::tests::Phone {
    use crate::mobile::tests::{Phone, pair_start};
    let info = pair_start(client).await;
    let mut phone = Phone::dial(&info).await;
    let r = phone
        .call("pair", json!({"code": info["code"], "name": "iPhone"}))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let devices = client.call("mobile_devices", json!({})).await.unwrap();
    client
        .call(
            "mobile_set_scopes",
            json!({"node_id": devices["devices"][0]["node_id"], "scopes": scopes}),
        )
        .await
        .unwrap();
    phone
}

// The phone follows its scopes (#926): `read` is enough for the run events, and only once it asked for them; a
// phone that may not approve never receives the held call itself (`agent_approval`), and its `approval_held` has
// none of its content.
#[tokio::test(flavor = "multi_thread")]
async fn a_read_phone_gets_run_events_once_it_asks_and_never_the_held_call() {
    let rig = rig("claude", "ask").await;
    log_task(&rig.dir, &rig.id, "t1");
    let mut phone = phone_with(&rig.client, &["read"]).await;

    // Not asked: a held call pushes it nothing of the new events.
    let (call, ev) = rig.held("t1", "Bash", bash("cargo test SECRET-ARG")).await;
    let before = phone.pushes(500).await;
    assert!(
        before.iter().all(|p| p["ev"] != "crew_run"),
        "not asked for: {before:#?}"
    );
    rig.answer(&ev, true, None, None).await;
    call.await.unwrap();

    let r = phone
        .call("push_wants", json!({"caps": [CAP]}))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let (call, ev) = rig.held("t1", "Bash", bash("cargo build SECRET-ARG")).await;
    let pushed = phone
        .pushes_until(10_000, |p| {
            p["ev"] == "crew_run" && kind(p) == "approval_held"
        })
        .await;
    let held = pushed.last().unwrap();
    assert_eq!(held["ev"], "crew_run", "{pushed:#?}");
    assert_eq!(held["event"]["req"], ev["req"]);
    assert!(
        pushed.iter().all(|p| p["ev"] != "agent_approval"),
        "a phone that may not approve is never pushed the call: {pushed:#?}"
    );
    assert!(
        !serde_json::to_string(&pushed)
            .unwrap()
            .contains("SECRET-ARG"),
        "{pushed:#?}"
    );
    rig.answer(&ev, true, None, None).await;
    call.await.unwrap();

    // `crew_attention` is a read, too, and says only which call waits, never what it is.
    let r = phone.call("crew_attention", json!({})).await.unwrap();
    assert_eq!(r["ok"], true, "{r}");

    // The reply as it is written and the cursor (R12, #709) are reads: a phone that may only read asks for both pushes
    // and for both commands.
    let r = phone
        .call(
            "push_wants",
            json!({"caps": [CAP, "crew_stream", "crew_sync", "unknown_cap"]}),
        )
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(
        r["data"]["caps"],
        json!(["crew_run_events", "crew_stream", "crew_sync"]),
        "the ones hostd knows, and no other: {r}"
    );
    let r = phone.call("crew_sync", json!({})).await.unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["data"]["state"], "snapshot", "{r}");
    let r = phone
        .call("crew_text_since", json!({"id": rig.id, "task": "t1"}))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["data"]["settled"], false, "{r}");
}

/// A fake omp that parks its task on a `choose` card when the prompt says "pick one", and, given an answer,
/// works until `<dir>/release` exists.
fn choosing_agent(dir: &Path) -> PathBuf {
    let run = dir.join("run");
    std::fs::create_dir_all(&run).unwrap();
    let choose = r#"Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"A\",\"B\"]}"#;
    fake_agent(
        dir,
        "omp",
        &format!(
            r#"read -r prompt
case "$prompt" in
  *"pick one"*) printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"{choose}"}}]}}' ;;
  *) while [ ! -f "{release}" ]; do sleep 0.05; done
     printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"went with it"}}]}}' ;;
esac
printf '%s\n' '{{"type":"prompt_result","id":"r1"}}'
read -r _state
printf '%s\n' '{{"type":"response","id":"g","data":{{"sessionFile":"/s.jsonl"}}}}'"#,
            release = run.join("release").display()
        ),
    )
}

async fn attention(client: &HostClient) -> Vec<Value> {
    client.call("crew_attention", json!({})).await.unwrap()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

/// The entries once there are `n` of them.
async fn attention_of(client: &HostClient, n: usize) -> Vec<Value> {
    let t0 = std::time::Instant::now();
    loop {
        let list = attention(client).await;
        if list.len() == n {
            return list;
        }
        assert!(t0.elapsed() < HANG, "{n} entries never listed: {list:#?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The `count` of the next `crew_attention` push that says `n`.
async fn attention_push(events: &mut Receiver<HostEvent>, n: u64) {
    let got = tokio::time::timeout(HANG, async {
        loop {
            let ev = events.recv().await.expect("events");
            if ev["ev"] == "crew_attention" && ev["count"] == n {
                return;
            }
        }
    })
    .await;
    assert!(got.is_ok(), "no crew_attention push with count {n}");
}

// Scenario H: the owner of a crew must see what waits for a person without opening each crewmate. A held call and a
// parked card of two crewmates are listed oldest first with their age and what answering them means; an entry
// clears the moment it is answered, and every change is pushed.
#[tokio::test(flavor = "multi_thread")]
async fn the_attention_list_is_oldest_first_across_crewmates_and_clears_when_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let omp = choosing_agent(tmp.path());
    let rig = rig("claude", "ask").await;
    let _engine = super::answers::Engine::omp(&omp).await;
    log_task(&rig.dir, &rig.id, "t1");
    want(&rig.client).await;
    let mut events = rig.client.events();
    assert_eq!(attention(&rig.client).await, Vec::<Value>::new());

    // The older: a call of the first crewmate is held.
    let (call, ev) = rig.held("t1", "Bash", bash("cargo test SECRET-ARG")).await;
    let list = attention_of(&rig.client, 1).await;
    assert_eq!(list[0]["kind"], "approval", "{list:#?}");
    assert_eq!(list[0]["crewmate_id"], rig.id.as_str());
    assert_eq!(list[0]["task_id"], "t1");
    assert_eq!(list[0]["tool"], "Bash");
    assert_eq!(
        list[0]["answer"],
        json!({"via": "agent_approve", "req": ev["req"], "values": ["allow", "deny"]})
    );
    assert!(list[0]["age_s"].is_u64(), "{}", list[0]);
    assert!(
        !serde_json::to_string(&list).unwrap().contains("SECRET-ARG"),
        "an entry never carries the call: {list:#?}"
    );
    attention_push(&mut events, 1).await;

    // The newer: another crewmate's task parks on a choice.
    let v = rig
        .client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let other = v["id"].as_str().unwrap().to_string();
    let v = rig
        .client
        .call(
            "crewmate_task",
            json!({"id": other, "prompt": "pick one", "source": "test"}),
        )
        .await
        .unwrap();
    let card_task = v["task"]["id"].as_str().unwrap().to_string();
    let list = attention_of(&rig.client, 2).await;
    assert_eq!(
        list.iter()
            .map(|e| e["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["approval", "card"],
        "the call has waited longer: {list:#?}"
    );
    assert!(list[0]["age_s"].as_u64() >= list[1]["age_s"].as_u64());
    assert!(list[0]["since"].as_u64() <= list[1]["since"].as_u64());
    assert_eq!(list[1]["crewmate_id"], other.as_str());
    assert_eq!(list[1]["crewmate_name"], "Gerente");
    assert_eq!(list[1]["task_id"], card_task.as_str());
    assert_eq!(list[1]["action_kind"], "choose");
    assert_eq!(
        list[1]["answer"],
        json!({"via": "crewmate_action_answer", "values": ["A", "B"]})
    );
    attention_push(&mut events, 2).await;
    fixture(
        "crew_attention_mixed.json",
        &json!({"entries": list}),
        &[
            (&rig.id, "crewmate-1"),
            (&other, "crewmate-2"),
            (&card_task, "task-2"),
            ("\"t1\"", "\"task-1\""),
            (ev["req"].as_str().unwrap(), "req-1"),
        ],
    );

    // Answered: it is gone, and the push says how many are left.
    rig.answer(&ev, true, None, None).await;
    call.await.unwrap();
    attention_push(&mut events, 1).await;
    let list = attention_of(&rig.client, 1).await;
    assert_eq!(list[0]["kind"], "card", "{list:#?}");

    rig.client
        .call(
            "crewmate_action_answer",
            json!({"id": other, "task": card_task, "value": "A"}),
        )
        .await
        .unwrap();
    attention_push(&mut events, 0).await;
    assert_eq!(attention(&rig.client).await, Vec::<Value>::new());

    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    wait_task_state(&rig.client, &other, &card_task, "done", HANG).await;
    rig.client.call("shutdown", json!({})).await.ok();
}

// A task parked on any card of the product is listed, with the values its answer takes: the list must not leave a
// kind out because a client has not got a screen for it yet.
#[tokio::test(flavor = "multi_thread")]
async fn every_card_kind_is_listed_with_what_answering_it_means() {
    use crate::crew::store::{Task, TaskAction, TaskState};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Pat").await;
    let hub = hub_of(&dir).await;
    let cards: Vec<TaskAction> = vec![
        TaskAction::ConnectGithub {
            reason: "to clone o/r".into(),
        },
        TaskAction::ProvideSecret {
            name: "API_KEY".into(),
            label: "API key".into(),
            reason: "r".into(),
        },
        TaskAction::Input {
            label: "L".into(),
            reason: "r".into(),
            placeholder: None,
        },
        TaskAction::Choose {
            question: "Q?".into(),
            options: vec!["staging".into(), "production".into()],
        },
        TaskAction::SignInEngine {
            engine: "omp".into(),
        },
        TaskAction::AddTrigger {
            trigger: crate::crew::store::TriggerKind::Schedule {
                cron: "0 9 * * *".into(),
            },
            prompt: "p".into(),
            reason: "r".into(),
        },
        TaskAction::Refused {
            reasons: vec!["r".into()],
        },
        TaskAction::ProveUi { reason: "r".into() },
        TaskAction::UncertainCall {
            reason: crate::crew::store::UNCERTAIN_REASON.into(),
            calls: vec![],
        },
        TaskAction::UnattendedEngine {
            engine: "codex".into(),
            origin: crate::crew::policy::Origin::Automatic,
            code: "c".into(),
            reason: "r".into(),
        },
        TaskAction::Dropped {
            trigger_id: "t".into(),
            cap: 20,
            dropped: 3,
        },
        TaskAction::Delegation {
            from_crewmate: "c9".into(),
            from_name: "Boss".into(),
            from_task: "t9".into(),
            objective: "fix the build".into(),
            context: String::new(),
            context_chars: 0,
            paths: vec![],
            code: "held".into(),
            reason: "r".into(),
        },
        crate::crew::budget::Stop {
            limit: crate::crew::budget::Limit::TokensPerDay,
            used: 2.0,
            max: 1.0,
            day: "2026-03-02".into(),
        }
        .card(),
    ];
    for action in cards {
        let mut t = Task::new("test", "work");
        t.state = TaskState::WaitingAction;
        t.action = Some(action);
        hub.crew.store.append_task(&id, &t).unwrap();
    }
    let list = attention_of(&client, 13).await;
    let by = |k: &str| {
        list.iter()
            .find(|e| e["action_kind"] == k)
            .unwrap_or_else(|| panic!("no {k}: {list:#?}"))
            .clone()
    };
    let act = |values: Value| json!({"via": "crewmate_action_answer", "values": values});
    let input = |i: &str| json!({"via": "crewmate_action_answer", "input": i});
    assert_eq!(
        by("connect_github")["answer"],
        json!({"via": "crew_github_connect_resume"})
    );
    assert_eq!(by("provide_secret")["answer"], input("secret"));
    assert_eq!(by("input")["answer"], input("text"));
    assert_eq!(
        by("choose")["answer"],
        act(json!(["staging", "production"]))
    );
    assert_eq!(by("sign_in_engine")["answer"], act(json!(["done"])));
    assert_eq!(by("add_trigger")["answer"], act(json!(["add", "skip"])));
    assert_eq!(by("refused")["answer"], act(json!(["retry", "override"])));
    assert_eq!(by("prove_ui")["answer"], act(json!(["retry", "override"])));
    assert_eq!(
        by("uncertain_call")["answer"],
        act(json!(["happened", "not_happened"]))
    );
    assert_eq!(by("unattended_engine")["answer"], act(json!(["retry"])));
    assert_eq!(by("dropped")["answer"], act(json!(["dismiss"])));
    // A delegation another crewmate asked for is held for the owner: allow queues it, deny cancels it.
    assert_eq!(by("delegation")["answer"], act(json!(["allow", "deny"])));
    // A budget stop is its own kind: the owner raises the limit or ends the task.
    assert_eq!(by("budget")["kind"], "budget");
    assert_eq!(by("budget")["answer"], act(json!(["raise", "stop"])));
    for e in list.iter().filter(|e| e["action_kind"] != "budget") {
        assert_eq!(e["kind"], "card", "{e}");
        assert_eq!(e["crewmate_name"], "Pat");
    }
    // Task ids are random and the cards began in the same moment: the fixture is in the order of the kinds, its ids
    // pinned in that order.
    let mut list = list;
    list.sort_by(|a, b| a["action_kind"].as_str().cmp(&b["action_kind"].as_str()));
    let tasks: Vec<String> = list
        .iter()
        .map(|e| e["task_id"].as_str().unwrap().to_string())
        .collect();
    let mut ids: Vec<(String, String)> = vec![(id.clone(), "crewmate-1".into())];
    ids.extend(
        tasks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.clone(), format!("task-{}", i + 1))),
    );
    let ids: Vec<(&str, &str)> = ids.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    fixture("crew_attention_cards.json", &json!({"entries": list}), &ids);
    client.call("shutdown", json!({})).await.ok();
}

// A failed task needs its owner until the owner moves on: the next task of that crewmate (a retry, a new ask) clears
// it. Without that the list would only ever grow.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_task_is_listed_until_the_crewmate_gets_a_newer_one() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 3"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Pat").await;
    want(&client).await;
    let mut events = client.events();
    let send = |prompt: &'static str| {
        let (client, id) = (client.clone(), id.clone());
        async move {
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
    };
    let failed = send("go").await;
    wait_task_state(&client, &id, &failed, "failed", HANG).await;
    let list = attention_of(&client, 1).await;
    assert_eq!(list[0]["kind"], "failed", "{list:#?}");
    assert_eq!(list[0]["task_id"], failed.as_str());
    assert_eq!(list[0]["answer"], json!({"via": "crewmate_task"}));
    attention_push(&mut events, 1).await;
    fixture(
        "crew_attention_failed.json",
        &json!({"entries": list}),
        &[(&id, "crewmate-1"), (&failed, "task-1")],
    );

    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("ok").script(),
    ));
    let next = send("again").await;
    wait_task_state(&client, &id, &next, "done", HANG).await;
    attention_push(&mut events, 0).await;
    assert_eq!(attention(&client).await, Vec::<Value>::new());
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A failed task the owner has seen is dismissed from the list without sending the crewmate another task: it goes
// away for good (the task stays in the chat), a push says so, and a task that did not fail cannot be dismissed.
#[tokio::test(flavor = "multi_thread")]
async fn a_dismissed_failed_task_leaves_the_attention_list() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(tmp.path(), "claude", "exit 3"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Pat").await;
    want(&client).await;
    let mut events = client.events();
    let failed = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &failed, "failed", HANG).await;
    attention_of(&client, 1).await;
    attention_push(&mut events, 1).await;

    let wrong = client
        .call("crew_attention_dismiss", json!({"id": id, "task": "nope"}))
        .await;
    assert!(wrong.is_err(), "a task that does not exist is refused");

    client
        .call("crew_attention_dismiss", json!({"id": id, "task": failed}))
        .await
        .unwrap();
    attention_push(&mut events, 0).await;
    assert_eq!(attention(&client).await, Vec::<Value>::new());
    // It is still the crewmate's task, only no longer news.
    wait_task_state(&client, &id, &failed, "failed", HANG).await;
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The push that says the list changed is one line the clients read: `{"ev":"crew_attention","count":n}`.
#[test]
fn the_attention_push_is_the_line_the_clients_read() {
    let line: Value = serde_json::from_str(&crate::crew::events::attention(3)).unwrap();
    assert_eq!(line, json!({"ev": "crew_attention", "count": 3}));
    fixture("crew_attention_event.json", &line, &[]);
}
