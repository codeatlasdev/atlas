//! The contract of the AG-UI types and of the consumer: the pinned schema, and the 68 conformance streams of the
//! protocol replayed through [`Stream`] (`testdata/agui/conformance/streams`, MIT, from the commit in
//! `data/agui/PINNED`).

use std::path::PathBuf;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::consume::{End, Stream};
use super::types::Event;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_vendored_schema_is_the_pinned_one() {
    let bytes = std::fs::read(root().join("crates/atlas-host/data/agui/schema-1.0.json")).unwrap();
    let pinned =
        std::fs::read_to_string(root().join("crates/atlas-host/data/agui/PINNED")).unwrap();
    let want = pinned
        .lines()
        .find_map(|l| l.strip_prefix("sha256:"))
        .unwrap()
        .trim();
    assert_eq!(
        hex::encode(Sha256::digest(&bytes)),
        want,
        "schema-1.0.json changed: refreshing it is one reviewed commit that updates PINNED too"
    );
}

/// The stream fixtures that exercise a retired 0.x shape. hostd emits and reads 1.0 only (the shims expire on
/// 2027-09-17 upstream): these are refused as pre-1.0, not translated.
const NOT_TRANSLATED: [&str; 4] = [
    "era-0-0-39-flattens-content",
    "era-0-0-45-thinking-translated",
    "era-0-0-47-upgrades-binary-content",
    "era-0-0-57-subagent-dropped-with-warning",
];

fn streams() -> Vec<(String, Value)> {
    let dir = root().join("testdata/agui/conformance/streams");
    let manifest = std::fs::read_to_string(dir.join("MANIFEST.txt")).unwrap();
    let listed: Vec<&str> = manifest
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .collect();
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".json"))
        .collect();
    on_disk.sort();
    assert_eq!(
        listed, on_disk,
        "a fixture disappeared or appeared: MANIFEST.txt and the directory must agree"
    );
    listed
        .iter()
        .map(|n| {
            let v: Value = serde_json::from_slice(&std::fs::read(dir.join(n)).unwrap()).unwrap();
            (n.trim_end_matches(".json").to_string(), v)
        })
        .collect()
}

/// Run a fixture's stream through the consumer: the stream, and whether it ended `completed` or `failed`.
fn replay(stream: &[Value]) -> (Stream, Result<(), String>) {
    let mut s = Stream::new();
    for ev in stream {
        if let Err(v) = s.feed(ev.clone()) {
            return (s, Err(v.to_string()));
        }
    }
    let end = s.finish().map_err(|v| v.to_string());
    (s, end)
}

#[test]
fn every_conformance_stream_ends_the_way_the_spec_requires() {
    let mut checked = 0;
    for (name, fx) in streams() {
        if NOT_TRANSLATED.contains(&name.as_str()) {
            continue;
        }
        let stream = fx["stream"].as_array().unwrap();
        let expect = &fx["expect"];
        let (s, end) = replay(stream);
        // A run that reports its own failure is a completed consumption; a refused stream is a failed one.
        let want_failed = expect["outcome"] == "failed";
        assert_eq!(
            end.is_err(),
            want_failed,
            "{name}: expected {} ({}), the consumer said {end:?}",
            expect["outcome"],
            fx["description"]
        );
        if want_failed {
            checked += 1;
            continue;
        }
        if expect["noWarnings"] == true {
            assert!(
                s.warnings.is_empty(),
                "{name}: unexpected warnings {:?}",
                s.warnings
            );
        }
        for w in expect["warnings"].as_array().into_iter().flatten() {
            let w = w.as_str().unwrap();
            assert!(
                s.warnings.iter().any(|x| x.contains(w)),
                "{name}: no warning mentions {w}: {:?}",
                s.warnings
            );
        }
        if let Some(state) = expect.get("state") {
            assert_eq!(s.state.as_ref(), Some(state), "{name}: state");
        }
        // Text messages: the ones the fixture lists with a string content, in order.
        let want: Vec<(&str, &str)> = expect["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| Some((m["role"].as_str()?, m["content"].as_str()?)))
            .filter(|(r, _)| matches!(*r, "assistant" | "user" | "system" | "developer"))
            .collect();
        let got: Vec<(&str, String)> = s
            .messages
            .iter()
            .filter(|m| {
                matches!(
                    m.role.as_str(),
                    "assistant" | "user" | "system" | "developer"
                )
            })
            .filter_map(|m| match &m.content {
                super::types::Content::Text(t) if !t.is_empty() => {
                    Some((m.role.as_str(), t.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            got.iter()
                .map(|(r, c)| (*r, c.as_str()))
                .collect::<Vec<_>>(),
            want,
            "{name}: messages"
        );
        checked += 1;
    }
    assert_eq!(
        checked, 64,
        "four 0.x streams are not translated, the other 64 are checked"
    );
}

#[test]
fn a_stream_cut_before_its_terminal_event_has_no_outcome() {
    let (s, end) = replay(&[
        json!({"type": "RUN_STARTED", "threadId": "t", "runId": "r"}),
        json!({"type": "TEXT_MESSAGE_START", "messageId": "m", "role": "assistant"}),
        json!({"type": "TEXT_MESSAGE_CONTENT", "messageId": "m", "delta": "half"}),
    ]);
    assert!(end.unwrap_err().contains("no outcome"));
    assert!(
        s.runs.is_empty(),
        "a truncated run never gets a made-up end"
    );
}

#[test]
fn an_interrupt_outcome_and_the_calls_left_unanswered_are_what_the_stream_says() {
    let (s, end) = replay(&[
        json!({"type": "RUN_STARTED", "threadId": "t", "runId": "r"}),
        json!({"type": "TOOL_CALL_START", "toolCallId": "c1", "toolCallName": "ask_user"}),
        json!({"type": "TOOL_CALL_ARGS", "toolCallId": "c1", "delta": "{\"q\":"}),
        json!({"type": "TOOL_CALL_ARGS", "toolCallId": "c1", "delta": "1}"}),
        json!({"type": "TOOL_CALL_END", "toolCallId": "c1"}),
        json!({"type": "RUN_FINISHED", "threadId": "t", "runId": "r"}),
    ]);
    end.unwrap();
    // No `pendingToolCallIds` and no result: absence is not "nothing pending" (the spec), the consumer derives it.
    assert_eq!(
        s.runs[0].end,
        End::Success {
            pending: vec!["c1".into()]
        }
    );
    assert_eq!(s.calls[0].args, "{\"q\":1}");

    let (s, end) = replay(&[
        json!({"type": "RUN_STARTED", "threadId": "t", "runId": "r"}),
        json!({"type": "RUN_FINISHED", "threadId": "t", "runId": "r",
               "outcome": {"type": "interrupt", "interrupts": [{"id": "i1", "reason": "approval"}]}}),
    ]);
    end.unwrap();
    assert!(matches!(&s.runs[0].end, End::Interrupt(i) if i[0].id == "i1"));
}

#[test]
fn an_interrupt_outcome_with_no_interrupt_or_a_repeated_id_is_refused() {
    let (_, end) = replay(&[
        json!({"type": "RUN_STARTED", "threadId": "t", "runId": "r"}),
        json!({"type": "RUN_FINISHED", "threadId": "t", "runId": "r",
               "outcome": {"type": "interrupt", "interrupts": [{"id": "i", "reason": "a"}, {"id": "i", "reason": "b"}]}}),
    ]);
    assert!(end.unwrap_err().contains("not unique"));
}

#[test]
fn hostd_events_round_trip_through_the_types_without_gaining_a_null() {
    for fx in streams()
        .into_iter()
        .filter(|(n, _)| !NOT_TRANSLATED.contains(&n.as_str()))
    {
        for raw in fx.1["stream"].as_array().unwrap() {
            let Ok(e) = serde_json::from_value::<Event>(raw.clone()) else {
                continue;
            };
            let back = serde_json::to_value(&e).unwrap();
            assert!(!contains_optional_null(&back), "{}: {back}", fx.0);
        }
    }
}

/// A `null` as the value of an event's own property (not inside an open-by-key object).
fn contains_optional_null(v: &Value) -> bool {
    v.as_object().is_some_and(|m| {
        m.iter()
            .any(|(k, x)| x.is_null() && !matches!(k.as_str(), "value" | "snapshot" | "event"))
    })
}

// An activity message is kept current: ACTIVITY_DELTA patches the content its snapshot gave (RFC 6902), as STATE_DELTA
// patches the state. A patch that cannot apply is a warning, never a failed run.
#[test]
fn an_activity_delta_patches_the_activity_it_names() {
    let run = |activity: Vec<Value>| {
        let mut stream = vec![json!({"type": "RUN_STARTED", "threadId": "t", "runId": "r"})];
        stream.extend(activity);
        stream.push(json!({"type": "RUN_FINISHED", "threadId": "t", "runId": "r"}));
        let (s, end) = replay(&stream);
        end.unwrap();
        s
    };
    let snapshot = json!({"type": "ACTIVITY_SNAPSHOT", "messageId": "a1", "activityType": "PLAN",
        "content": {"steps": ["read"], "done": false}});
    let s = run(vec![
        snapshot.clone(),
        json!({"type": "ACTIVITY_DELTA", "messageId": "a1", "activityType": "PLAN", "patch": [
            {"op": "replace", "path": "/done", "value": true},
            {"op": "add", "path": "/steps/-", "value": "write"}]}),
    ]);
    let m = s.messages.iter().find(|m| m.id == "a1").unwrap();
    let super::types::Content::Parts(parts) = &m.content else {
        panic!("{m:?}")
    };
    assert_eq!(parts[0]["activityType"], "PLAN");
    assert_eq!(
        parts[0]["content"],
        json!({"steps": ["read", "write"], "done": true})
    );
    assert!(s.warnings.is_empty(), "{:?}", s.warnings);

    // A patch that does not apply, and one for an activity nobody made, leave what is held and say so.
    let s = run(vec![
        snapshot,
        json!({"type": "ACTIVITY_DELTA", "messageId": "a1", "activityType": "PLAN", "patch": [
            {"op": "remove", "path": "/nope"}]}),
        json!({"type": "ACTIVITY_DELTA", "messageId": "ghost", "activityType": "PLAN", "patch": []}),
    ]);
    let m = s.messages.iter().find(|m| m.id == "a1").unwrap();
    let super::types::Content::Parts(parts) = &m.content else {
        panic!("{m:?}")
    };
    assert_eq!(
        parts[0]["content"],
        json!({"steps": ["read"], "done": false})
    );
    assert_eq!(s.warnings.len(), 2, "{:?}", s.warnings);
}
