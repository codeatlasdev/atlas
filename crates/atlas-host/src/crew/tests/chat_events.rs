//! The events the chat reads, from each engine through a real hostd: a fake CLI prints what the real one prints (the
//! recorded streams of `engine/testdata`, plus lines in the shapes of each engine's published schema), and the
//! `crew_run` events the task pushed are read back with `crew_run_since`. The claude run is also the clients' fixture
//! (`testdata/crew/chat_run_events.json`).

use std::path::Path;

use serde_json::{Value, json};

use super::engine_steps::new_crewmate;
use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use crate::HostClient;

const CODEX: &str = include_str!("../engine/testdata/codex-from-schema.jsonl");
const OPENCODE: &str = include_str!("../engine/testdata/opencode.jsonl");

/// Recorded from the real claude 2.1.358 against a fake API: a refused first call, a thought, words, a sub-agent that
/// runs a command, a compaction (`/compact`, its two lines moved before the turn's `result`) and the answer.
const CLAUDE: &str = include_str!("../engine/testdata/claude-chat.jsonl");
/// Recorded from the real omp 19.8.15 the same way: a thought, words, a detached sub-agent and the answer.
const OMP: &str = include_str!("../engine/testdata/omp-chat.jsonl");
/// The project chat's recordings of a picture coming back from a tool.
const CLAUDE_PICTURE: &str =
    include_str!("../../chat/conformance/frames/claude-picture-read.jsonl");
const OMP_PICTURE: &str = include_str!("../../chat/conformance/frames/omp-picture-mcp.jsonl");

/// What the engine printed in a recording: not what was written to it (`>`) nor the player's orders (`!`).
fn printed(recording: &str) -> String {
    recording
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// `stream` with a real picture where a recording holds a stand-in for its bytes (`QVRM…`).
fn with_pictures(stream: &str) -> String {
    use base64::Engine as _;
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(3, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    let mut parts = stream.split(r#""data":""#);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (held, rest) = part.split_once('"').unwrap();
        let held = if held.starts_with("QVRM") {
            &data
        } else {
            held
        };
        out.push_str(&format!(r#""data":"{held}"{rest}"#));
    }
    out
}

/// The chat's recordings answer the chat's own request ids; the crew asks under `r1` and `g`.
fn as_the_crew_asks(stream: &str) -> String {
    let mut out = stream.replace(r#""id":"p""#, r#""id":"r1""#);
    if out.contains(r#""type":"ready""#) {
        out.push_str(r#"{"type":"response","id":"g","success":true,"data":{}}"#);
        out.push('\n');
    }
    out
}

/// Run one task on a `kind` engine that prints `stream`: its run events, and its ids.
async fn events_of(dir: &Path, kind: &str, stream: &str) -> (Vec<Value>, String, String) {
    let file = dir.join("stream.jsonl");
    std::fs::write(&file, stream).unwrap();
    let codex = "while [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && echo 'Files: a.txt, b.rs' > \"$2\"; shift; done\n";
    let pre = match kind {
        "omp" => "read -r _prompt\n",
        "codex" => codex,
        _ => "",
    };
    let bin = fake_agent(dir, kind, &format!("{pre}cat \"{}\"", file.display()));
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some((kind.into(), bin.to_string_lossy().into_owned())));
    let client = daemon(&dir.join("hostd")).await;
    let id = new_crewmate(&client, kind).await;
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let events = since(&client, &id, &task).await;
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
    (events, id, task)
}

async fn since(client: &HostClient, id: &str, task: &str) -> Vec<Value> {
    let v = client
        .call("crew_run_since", json!({"id": id, "task": task, "seq": 0}))
        .await
        .unwrap();
    v["events"].as_array().unwrap().clone()
}

/// The `event` of each of one type.
fn of<'a>(events: &'a [Value], ty: &str) -> Vec<&'a Value> {
    events
        .iter()
        .map(|e| &e["event"])
        .filter(|e| e["type"] == ty)
        .collect()
}

fn notices(events: &[Value]) -> Vec<(String, Value)> {
    of(events, "notice")
        .iter()
        .map(|n| (n["code"].as_str().unwrap().into(), n["params"].clone()))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_claude_task_says_its_thought_sub_agent_compaction_context_and_answer() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (events, id, task) = events_of(tmp.path(), "claude", CLAUDE).await;

    let thought = of(&events, "reasoning");
    assert_eq!(thought.len(), 2, "{events:#?}");
    assert_eq!(thought[0]["id"], thought[1]["id"]);
    assert!(thought[1]["ms"].is_u64());
    assert_eq!(of(&events, "retrying")[0]["why"], "overloaded");
    let said = of(&events, "message");
    let words: Vec<(&str, bool)> = said
        .iter()
        .map(|m| (m["text"].as_str().unwrap(), m["last"].as_bool().unwrap()))
        .collect();
    assert_eq!(words, [("I will ask a helper.", false), ("done", true)]);
    let child = of(&events, "child");
    assert_eq!(child[0]["id"], "toolu_main_0");
    assert_eq!(child[0]["kind"], "subagent");
    assert_eq!(child[0]["name"], "general-purpose");
    assert_eq!(child[0]["title"], "Read the file");
    assert_eq!(child[0]["state"], "running");
    assert_eq!(child[1]["state"], "done", "{events:#?}");
    // What the live row says of each call, without knowing an engine's tool names.
    let calls: Vec<(&str, &str)> = of(&events, "tool_started")
        .iter()
        .map(|e| (e["verb"].as_str().unwrap(), e["summary"].as_str().unwrap()))
        .collect();
    assert_eq!(calls, [("delegate", "Read the file"), ("run", "cat a.txt")]);
    let inner = of(&events, "tool_started")[1];
    assert_eq!(inner["parent"], "toolu_main_0", "{events:#?}");
    assert_eq!(
        notices(&events),
        [
            ("compaction".to_string(), json!({"state": "start"})),
            ("compaction".to_string(), json!({"state": "end"})),
        ]
    );
    let context = of(&events, "context");
    assert_eq!(context[0]["used"], 67, "{events:#?}");
    assert!(context[0]["max"].as_u64().unwrap() >= 200_000);
    let wire = serde_json::to_string(&events).unwrap();
    assert!(!wire.contains("private thought"), "{wire}");

    // Ids of one run are pinned so the fixture only changes when the shape does.
    let ids: Vec<String> = [&thought[0]["id"], &said[0]["id"], &said[1]["id"]]
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    let pinned = [
        (id.as_str(), "c1"),
        (task.as_str(), "t1"),
        (ids[0].as_str(), "r1"),
        (ids[1].as_str(), "m1"),
        (ids[2].as_str(), "m2"),
    ];
    let mut live = json!({ "events": events });
    for e in live["events"].as_array_mut().unwrap() {
        if e["event"]["ms"].is_u64() {
            e["event"]["ms"] = json!(1250);
        }
    }
    super::run_events::fixture("chat_run_events.json", &live, &pinned);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_omp_task_says_its_thought_detached_sub_agent_and_context() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (events, ..) = events_of(tmp.path(), "omp", OMP).await;

    assert_eq!(of(&events, "reasoning").len(), 2, "{events:#?}");
    let child = of(&events, "child");
    assert_eq!(child[0]["id"], "Helper");
    assert_eq!(child[0]["kind"], "background");
    assert_eq!(child[0]["state"], "running");
    assert_eq!(child[1]["state"], "done");
    assert!(of(&events, "context")[0]["used"].as_u64().unwrap() > 0);
    assert_eq!(of(&events, "message").last().unwrap()["last"], true);
}

/// What no recording holds, in the shapes of `omp://rpc.md`: a retry, the fallback model, a compaction, a dialog nobody
/// can show, and a sub-agent the turn ends without.
#[tokio::test(flavor = "multi_thread")]
async fn an_omp_task_says_its_retry_fallback_compaction_cancelled_dialog_and_lost_sub_agent() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let stream = r#"{"type":"ready"}
{"type":"auto_retry_start","attempt":1,"maxAttempts":3,"delayMs":2000,"errorMessage":"529 overloaded_error"}
{"type":"retry_fallback_applied","from":"anthropic/claude-sonnet-4-5","to":"openai/gpt-4o-mini","role":"default"}
{"type":"auto_compaction_start","reason":"threshold","action":"context-full"}
{"type":"auto_compaction_end","action":"context-full","aborted":false,"willRetry":false}
{"type":"subagent_lifecycle","payload":{"id":"Left","agent":"task","status":"started","index":0}}
{"type":"extension_ui_request","id":"d1","method":"confirm","title":"Sure?"}
{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"Done."}]}}
{"type":"agent_end","messages":[{"role":"assistant","content":[{"type":"text","text":"Done."}]}]}
{"type":"prompt_result","id":"r1","status":"completed"}
{"type":"response","id":"g","success":true,"data":{"sessionFile":"/tmp/s.jsonl"}}
"#;
    let (events, ..) = events_of(tmp.path(), "omp", stream).await;

    let retry = of(&events, "retrying");
    assert_eq!(retry[0]["why"], "overloaded");
    assert_eq!(
        (retry[0]["attempt"].as_u64(), retry[0]["delay_ms"].as_u64()),
        (Some(1), Some(2000))
    );
    assert_eq!(
        notices(&events),
        [
            (
                "retry_fallback".to_string(),
                json!({"from": "anthropic/claude-sonnet-4-5", "to": "openai/gpt-4o-mini"})
            ),
            ("compaction".to_string(), json!({"state": "start"})),
            ("compaction".to_string(), json!({"state": "end"})),
            ("dialog_cancelled".to_string(), json!({"dialog": "confirm"})),
        ]
    );
    let states: Vec<&str> = of(&events, "child")
        .iter()
        .filter_map(|c| c["state"].as_str())
        .collect();
    assert_eq!(states, ["running", "unknown"], "{events:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_an_engines_tool_returns_is_kept_and_said_by_reference_and_can_be_fetched() {
    let _bin_lock = lock_agent_bin().await;
    for (kind, recording, origin) in [
        ("claude", CLAUDE_PICTURE, "read"),
        ("omp", OMP_PICTURE, "tool"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let (events, id, task) = events_of(
            tmp.path(),
            kind,
            &as_the_crew_asks(&with_pictures(&printed(recording))),
        )
        .await;
        let pictures = of(&events, "picture");
        assert_eq!(pictures.len(), 1, "{kind}: {events:#?}");
        let p = pictures[0];
        assert_eq!(p["origin"], origin, "{kind}");
        assert!(p["width"].as_u64().unwrap() > 0 && p["height"].as_u64().unwrap() > 0);
        assert_eq!(p["hash"], p["name"]);
        assert_eq!(p["call_id"], of(&events, "tool_started")[0]["call_id"]);
        if kind == "claude" {
            assert!(p["target"].as_str().unwrap().ends_with(".png"), "{p}");
        }
        assert!(
            serde_json::to_string(&events).unwrap().len() < 20_000,
            "{kind}: no bytes in the feed"
        );
        // Read back as a capture is, thumbnail too, after hostd is started again.
        let client = daemon(&tmp.path().join("hostd")).await;
        let name = p["name"].as_str().unwrap();
        for file in [name.to_string(), format!("{name}.thumb")] {
            let got = client
                .call(
                    "crewmate_attachment",
                    json!({"id": id, "task": task, "name": file}),
                )
                .await
                .unwrap();
            assert!(
                got["bytes_len"].as_u64().is_some_and(|n| n > 0),
                "{kind}: {got}"
            );
        }
        client.call("shutdown", json!({})).await.ok();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_and_opencode_tasks_say_their_files_sub_agents_and_answer() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (events, ..) = events_of(tmp.path(), "codex", CODEX).await;
    let patched = of(&events, "tool_ended")
        .into_iter()
        .find(|e| e["tool"] == "apply_patch")
        .unwrap();
    assert_eq!(
        patched["files"],
        json!([{"path": "/tmp/w/c.txt", "op": "added"}])
    );
    let said = of(&events, "message");
    assert_eq!(said.last().unwrap()["last"], true, "{events:#?}");
    assert_eq!(of(&events, "reasoning").len(), 2, "{events:#?}");

    // A sub-agent, in the shape of codex's published exec events.
    let tmp = tempfile::tempdir().unwrap();
    let collab = r#"{"type":"item.started","item":{"id":"item_9","type":"collab_tool_call","tool":"spawn_agent","sender_thread_id":"a","receiver_thread_ids":["b"],"prompt":"Look around","agents_states":{"b":{"status":"running","message":null}},"status":"in_progress"}}
{"type":"item.completed","item":{"id":"item_10","type":"collab_tool_call","tool":"wait","sender_thread_id":"a","receiver_thread_ids":["b"],"prompt":null,"agents_states":{"b":{"status":"completed","message":"Nothing."}},"status":"completed"}}"#;
    let (events, ..) = events_of(tmp.path(), "codex", &format!("{collab}\n{CODEX}")).await;
    let child = of(&events, "child");
    assert_eq!(child[1]["state"], "done", "{events:#?}");
    assert_eq!(child[1]["title"], "Look around");
    assert_eq!(child[1]["result"], "Nothing.");

    let tmp = tempfile::tempdir().unwrap();
    let task = r#"{"type":"tool_use","sessionID":"ses_1","part":{"id":"prt_task","tool":"task","state":{"status":"completed","input":{"description":"Look around","subagent_type":"explore","prompt":"look"},"output":"Nothing there."}}}"#;
    let stream = format!("{task}\n{OPENCODE}");
    let (events, ..) = events_of(tmp.path(), "opencode", &stream).await;
    let child = of(&events, "child");
    assert_eq!(child[0]["id"], "prt_task", "{events:#?}");
    assert_eq!(child[0]["name"], "explore");
    assert_eq!(child[0]["state"], "done");
    assert_eq!(child[0]["result"], "Nothing there.");
    let said = of(&events, "message");
    assert_eq!(said.last().unwrap()["last"], true, "{events:#?}");
}

#[tokio::test]
async fn a_delegated_task_is_a_child_row_in_the_feed_of_the_task_that_asked() {
    use crate::crew::store::{Run, Task, TaskState};

    let tmp = tempfile::tempdir().unwrap();
    let hub = crate::server::Hub::scratch(tmp.path()).unwrap();
    for (id, name) in [("lead", "Lia"), ("helper", "Rui")] {
        let c = serde_json::from_value(json!({
            "id": id, "name": name, "role": "r", "agent": "claude", "approval": "auto", "created_at": 1,
        }))
        .unwrap();
        hub.crew.store.save_crewmate(&c).unwrap();
    }
    let parent = Task::new("test", "p");
    hub.crew.store.append_task("lead", &parent).unwrap();
    let mut child = Task::new(
        crate::crew::delegation::SOURCE,
        "[preamble]\n> Count the files\n> and report",
    );
    child.run = Run::derived_from("lead", &parent);
    hub.crew.store.append_task("helper", &child).unwrap();

    for state in [TaskState::Queued, TaskState::Running, TaskState::Done] {
        child.state = state;
        child.reply = (state == TaskState::Done).then(|| "Seven.".to_string());
        hub.crew.runs.observe(&hub, "helper", &child);
        // The same state told twice is one event.
        crate::crew::run_events::delegated(&hub, "helper", &child);
    }

    let v = crate::crew::run_events::since(&hub, "lead", &parent.id, 0, None).unwrap();
    let rows = of(v["events"].as_array().unwrap(), "child");
    let states: Vec<&str> = rows.iter().filter_map(|r| r["state"].as_str()).collect();
    assert_eq!(states, ["waiting", "running", "done"], "{v:#}");
    assert_eq!(rows[2]["kind"], "delegation");
    assert_eq!(rows[2]["name"], "Rui");
    assert_eq!(rows[2]["title"], "Count the files");
    assert_eq!(rows[2]["result"], "Seven.");
    assert_eq!(
        rows[2]["task"],
        json!({"crewmate_id": "helper", "task_id": child.id})
    );
}

#[tokio::test]
async fn a_picture_of_a_running_task_is_said_once_by_reference_never_by_its_bytes() {
    use crate::crew::engine::ToolEvent;
    use crate::crew::store::{Task, TaskState};
    use base64::Engine as _;

    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(3, 2)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let tmp = tempfile::tempdir().unwrap();
    let hub = crate::server::Hub::scratch(tmp.path()).unwrap();
    let c = serde_json::from_value(json!({
        "id": "lead", "name": "Lia", "role": "r", "agent": "claude", "approval": "auto", "created_at": 1,
    }))
    .unwrap();
    hub.crew.store.save_crewmate(&c).unwrap();
    let mut task = Task::new("test", "p");
    task.state = TaskState::Running;
    hub.crew.store.append_task("lead", &task).unwrap();
    let shot = tmp.path().join("cart-desktop.png");
    std::fs::write(&shot, &png).unwrap();
    crate::crew::attachments::store_agent(&hub.crew.store, "lead", &task.id, &[shot]).unwrap();

    let task = hub.crew.store.task("lead", &task.id).unwrap();
    hub.crew.runs.observe(&hub, "lead", &task);
    hub.crew.runs.observe(&hub, "lead", &task);

    // A hostd started again reads what was said.
    drop(hub);
    let hub = crate::server::Hub::scratch(tmp.path()).unwrap();
    hub.crew.runs.observe(&hub, "lead", &task);

    let v = crate::crew::run_events::since(&hub, "lead", &task.id, 0, None).unwrap();
    let pictures = of(v["events"].as_array().unwrap(), "picture");
    assert_eq!(pictures.len(), 1, "{v:#}");
    let a = &task.attachments[0];
    assert_eq!(
        *pictures[0],
        json!({"type": "picture", "hash": a.sha256, "name": "cart-desktop.png", "mime": "image/png",
               "width": 3, "height": 2, "bytes": png.len(), "origin": "browser", "alt": "cart-desktop.png"})
    );

    // The clients' fixture: that capture (no thumbnail) and a picture an engine's tool returned (kept, with a thumbnail
    // and a target), by reference only.
    let mut read = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(4, 3)
        .write_to(&mut read, image::ImageFormat::Png)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(read.into_inner());
    hub.crew.runs.engine(
        &hub,
        "lead",
        &task.id,
        &ToolEvent::Pictures {
            call: "toolu_read",
            tool: "Read",
            input: &json!({"file_path": "docs/cart.png"}),
            sources: &[json!({"data": data})],
        },
    );
    let v = crate::crew::run_events::since(&hub, "lead", &task.id, 0, None).unwrap();
    super::run_events::fixture(
        "chat_run_pictures.json",
        &json!({"events": v["events"]}),
        &[(task.id.as_str(), "t1"), ("lead", "c1")],
    );
}
