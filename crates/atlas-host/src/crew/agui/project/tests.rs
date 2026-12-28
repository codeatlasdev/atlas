use super::*;
use crate::crew::agui::consume::{End, Stream};

struct Fixed(Settled);
impl Source for Fixed {
    fn parent_run(&self) -> Option<String> {
        None
    }
    fn settled(&self) -> Settled {
        self.0.clone()
    }
    fn scrub(&self, text: &str) -> String {
        text.replace("SECRET", "[redacted]")
    }
}

fn project(events: &[Value], settled: Settled) -> Vec<Event> {
    let mut p = Projector::new("c1", "t1");
    let src = Fixed(settled);
    events
        .iter()
        .enumerate()
        .flat_map(|(i, e)| p.push(i as u64 + 1, e, &src))
        .collect()
}

/// The projection read back by the consumer that verifies hostd's own inbound streams: it must pass.
fn verified(events: &[Event]) -> Stream {
    let mut s = Stream::new();
    for e in events {
        s.feed(serde_json::to_value(e).unwrap())
            .unwrap_or_else(|v| panic!("{v}: {}", serde_json::to_string(e).unwrap()));
    }
    s.finish().unwrap();
    s
}

#[test]
fn a_done_task_is_a_verified_run_with_its_tools_text_and_usage() {
    let ev = [
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "cargo test"}),
        json!({"type": "tool_ended", "call_id": "c1", "tool": "Bash", "ok": true, "duration_ms": 1200}),
        json!({"type": "text", "text": "All green."}),
        json!({"type": "phase", "phase": "done"}),
    ];
    let settled = Settled {
        usage: Some(UsageRecord {
            model: Some("m".into()),
            input_tokens: Some(100),
            output_tokens: Some(30),
            cache_read: Some(20),
            ..Default::default()
        }),
        ..Default::default()
    };
    let out = project(&ev, settled);
    let s = verified(&out);
    assert_eq!(s.assistant_text(), "All green.");
    assert_eq!(s.calls[0].name, "Bash");
    assert_eq!(s.calls[0].args, "{\"summary\":\"cargo test\"}");
    assert_eq!(s.calls[0].result.as_deref(), Some("ok"));
    assert_eq!(s.runs[0].run_id, "t1");
    assert_eq!(s.runs[0].end, End::Success { pending: vec![] });
    // AG-UI's inputTokens include the cache: 100 + 20.
    assert_eq!(s.runs[0].usage[0].input_tokens, Some(120));
    assert_eq!(s.runs[0].usage[0].cached_input_tokens, Some(20));
    assert_eq!(s.runs[0].usage[0].cache_write_input_tokens, None);
}

fn task_states(out: &[Event]) -> Vec<String> {
    out.iter()
        .filter_map(|e| match &e.body {
            Body::ActivitySnapshot {
                activity_type,
                content,
                ..
            } if activity_type == "dev.atlas.task" => content["state"].as_str().map(str::to_string),
            _ => None,
        })
        .collect()
}

#[test]
fn a_hold_that_ends_says_running_in_the_activity_that_said_waiting() {
    let ev = [
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "phase", "phase": "waiting", "on": "call"}),
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "phase", "phase": "waiting", "on": "question"}),
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "phase", "phase": "done"}),
    ];
    let out = project(&ev, Settled::default());
    assert_eq!(
        task_states(&out),
        ["waiting", "running", "waiting", "running"],
        "each hold is closed once; a running that follows a running says nothing"
    );
    verified(&out);
    // A run that never waited has no task activity at all.
    let plain = project(&[ev[0].clone(), ev[6].clone()], Settled::default());
    assert!(task_states(&plain).is_empty());
}

fn chunk(message: &str, offset: usize, text: &str, end: bool) -> Chunk {
    Chunk {
        task_id: "t1".into(),
        message_id: message.into(),
        offset,
        text: text.into(),
        after_seq: 0,
        end,
    }
}

#[test]
fn the_reply_streams_as_its_chunks_and_the_settled_reply_only_ends_it() {
    let src = Fixed(Settled::default());
    let mut p = Projector::new("c1", "t1");
    let mut out = p.push(1, &json!({"type": "phase", "phase": "running"}), &src);
    // Nothing before the run opens, and a repeated chunk (a watcher caught up from what hostd holds) is sent once.
    out.extend(p.chunk(&chunk("a", 0, "Hello ", false)));
    out.extend(p.chunk(&chunk("a", 0, "Hello ", false)));
    out.extend(p.chunk(&chunk("a", 3, "lo wor", false)));
    out.extend(p.chunk(&chunk("a", 9, "ld", true)));
    out.extend(p.chunk(&chunk("b", 0, "Second.", true)));
    out.extend(p.push(
        2,
        &json!({"type": "text", "text": "Hello world\n\nSecond."}),
        &src,
    ));
    out.extend(p.push(3, &json!({"type": "phase", "phase": "done"}), &src));
    let s = verified(&out);
    let said: Vec<String> = s
        .messages
        .iter()
        .filter(|m| m.role == "assistant")
        .filter_map(|m| match &m.content {
            crate::crew::agui::types::Content::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        said,
        ["Hello world", "Second."],
        "the settled reply is not a third message"
    );
}

#[test]
fn a_reply_that_never_streamed_is_sent_whole_and_a_late_chunk_is_not_added_to_it() {
    let src = Fixed(Settled::default());
    let mut p = Projector::new("c1", "t1");
    assert!(p.chunk(&chunk("a", 0, "too early", false)).is_empty());
    let mut out = p.push(1, &json!({"type": "phase", "phase": "running"}), &src);
    out.extend(p.push(2, &json!({"type": "text", "text": "All green."}), &src));
    out.extend(p.chunk(&chunk("a", 0, "All green.", true)));
    out.extend(p.push(3, &json!({"type": "phase", "phase": "done"}), &src));
    assert_eq!(verified(&out).assistant_text(), "All green.");
}

#[test]
fn a_run_that_ends_with_a_message_open_closes_it() {
    let src = Fixed(Settled::default());
    let mut p = Projector::new("c1", "t1");
    let mut out = p.push(1, &json!({"type": "phase", "phase": "running"}), &src);
    out.extend(p.chunk(&chunk("a", 0, "half a sent", false)));
    out.extend(p.push(2, &json!({"type": "phase", "phase": "cancelled"}), &src));
    let s = verified(&out);
    assert_eq!(s.assistant_text(), "half a sent");
    assert_eq!(s.runs[0].end, End::Cancelled);
}

#[test]
fn a_secret_in_a_summary_a_reply_or_an_error_never_leaves() {
    let ev = [
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "curl -H SECRET x"}),
        json!({"type": "text", "text": "the key is SECRET"}),
        json!({"type": "phase", "phase": "failed"}),
    ];
    let out = project(
        &ev,
        Settled {
            error: Some("exit 1: SECRET".into()),
            error_code: Some("budget.stopped".into()),
            ..Default::default()
        },
    );
    let wire = serde_json::to_string(&out).unwrap();
    assert!(!wire.contains("SECRET"), "{wire}");
    let last = serde_json::to_value(out.last().unwrap()).unwrap();
    assert_eq!(last["type"], "RUN_ERROR");
    assert_eq!(last["code"], "budget.stopped");
    assert_eq!(last["message"], "exit 1: [redacted]");
    verified(&out);
}

#[test]
fn a_held_call_is_a_state_and_nothing_of_the_call() {
    let ev = [
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "approval_held", "req": "REQ-9", "tool": "Bash", "expires_at": 1}),
        json!({"type": "approval_resolved", "req": "REQ-9", "decision": "deny", "source": "policy"}),
        json!({"type": "phase", "phase": "cancelled"}),
    ];
    let out = project(&ev, Settled::default());
    let wire = serde_json::to_string(&out).unwrap();
    for leak in ["REQ-9", "Bash", "policy", "expires"] {
        assert!(!wire.contains(leak), "{leak} leaked: {wire}");
    }
    assert!(wire.contains("\"state\":\"held\"") && wire.contains("\"state\":\"denied\""));
    let s = verified(&out);
    assert_eq!(s.runs[0].end, End::Cancelled);
}

#[test]
fn a_parked_card_ends_the_run_as_an_interrupt_and_the_answer_starts_the_next_run() {
    let ev = [
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "ls"}),
        json!({"type": "phase", "phase": "waiting", "on": "card"}),
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "text", "text": "Sent."}),
        json!({"type": "phase", "phase": "done"}),
    ];
    let card = Settled {
        card: Some(Card::Choose {
            question: "Which?".into(),
            options: vec!["A".into(), "B".into()],
        }),
        ..Default::default()
    };
    let mut p = Projector::new("c1", "t1");
    let mut all = vec![];
    for (i, e) in ev.iter().enumerate() {
        let src = Fixed(if i == 2 {
            card.clone()
        } else {
            Settled::default()
        });
        all.extend(p.push(i as u64 + 1, e, &src));
    }
    let s = verified(&all);
    assert_eq!(s.runs.len(), 2);
    assert_eq!(s.runs[0].run_id, "t1");
    assert_eq!(s.runs[1].run_id, "t1.2", "a parked task is two runs");
    let End::Interrupt(i) = &s.runs[0].end else {
        panic!("{:?}", s.runs[0].end)
    };
    assert_eq!(i[0].id, "card:t1");
    assert_eq!(i[0].reason, "choose");
    assert_eq!(
        i[0].response_schema.as_ref().unwrap()["enum"],
        json!(["A", "B"])
    );
    // The call that never got a result is answered "unfinished" before the run closes.
    assert_eq!(s.calls[0].result.as_deref(), Some("unfinished"));
}

#[test]
fn a_card_only_the_owner_may_answer_says_nothing_of_itself() {
    let ev = [
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "phase", "phase": "waiting", "on": "card"}),
    ];
    let out = project(
        &ev,
        Settled {
            card: Some(Card::Owner),
            ..Default::default()
        },
    );
    let s = verified(&out);
    let End::Interrupt(i) = &s.runs[0].end else {
        panic!()
    };
    assert_eq!(i[0].reason, OWNER_REASON);
    assert_eq!(i[0].message.as_deref(), Some(OWNER_MESSAGE));
    assert!(i[0].response_schema.is_none());
}

#[test]
fn a_repeated_running_and_a_late_start_do_not_open_two_runs_or_a_run_without_a_start() {
    // After a restart hostd pushes `running` again; an event of a run whose `running` was never seen opens it.
    let ev = [
        json!({"type": "tool_started", "call_id": "c1", "tool": "Read", "summary": "a"}),
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "tool_ended", "call_id": "c1", "tool": "Read", "ok": null}),
        json!({"type": "tool_ended", "call_id": "c9", "tool": "Bash", "ok": false}),
        json!({"type": "phase", "phase": "done"}),
    ];
    let out = project(&ev, Settled::default());
    let s = verified(&out);
    assert_eq!(s.runs.len(), 1);
    assert_eq!(
        s.calls
            .iter()
            .find(|c| c.id == "c1")
            .unwrap()
            .result
            .as_deref(),
        Some("ended")
    );
    assert_eq!(
        s.calls
            .iter()
            .find(|c| c.id == "c9")
            .unwrap()
            .result
            .as_deref(),
        Some("failed")
    );
}

#[test]
fn the_same_events_give_the_same_stream_and_no_optional_is_null() {
    let ev = [
        json!({"type": "phase", "phase": "running"}),
        json!({"type": "text", "text": "x"}),
        json!({"type": "phase", "phase": "done"}),
    ];
    let a = serde_json::to_string(&project(&ev, Settled::default())).unwrap();
    let b = serde_json::to_string(&project(&ev, Settled::default())).unwrap();
    assert_eq!(a, b);
    assert!(!a.contains("null"), "{a}");
}

#[test]
fn usage_without_counts_is_left_out_and_cache_adds_to_the_input() {
    assert!(usage_of(&UsageRecord::default()).is_none());
    let u = usage_of(&UsageRecord {
        input_tokens: Some(5),
        cache_read: Some(10),
        cache_write: Some(1),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(u[0].input_tokens, Some(16));
    assert_eq!(u[0].output_tokens, None, "absent is not zero");
}

/// Golden streams (`testdata/agui/streams`): what the projection emits for the scenarios that matter, written by the
/// real code (`UPDATE_FIXTURES=1`) and read by `scripts/agui/validate.test.ts`, which validates each against the
/// pinned schema and feeds it to the official `@ag-ui/client`.
fn golden(name: &str, events: &[Event]) {
    let v = serde_json::to_value(events).unwrap();
    let rendered = serde_json::to_string_pretty(&v).unwrap() + "\n";
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/agui/streams")
        .join(format!("{name}.json"));
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &rendered).unwrap();
    }
    let stored = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("{name} is missing: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::agui::project")
    });
    // Compared as JSON: whether a build keeps the order of an object's keys (a feature another crate may switch on)
    // is not what the file pins.
    let stored: serde_json::Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        stored, v,
        "{name}: the projection changed; regenerate with UPDATE_FIXTURES=1"
    );
}

#[test]
fn the_golden_streams_are_what_the_projection_emits() {
    let usage = Settled {
        usage: Some(UsageRecord {
            model: Some("claude-x".into()),
            input_tokens: Some(100),
            output_tokens: Some(30),
            cache_read: Some(20),
            ..Default::default()
        }),
        ..Default::default()
    };
    let running = json!({"type": "phase", "phase": "running"});
    let done = [
        running.clone(),
        json!({"type": "tool_started", "call_id": "c1", "tool": "Bash", "summary": "cargo test -p atlas-host"}),
        json!({"type": "tool_ended", "call_id": "c1", "tool": "Bash", "ok": true, "duration_ms": 1200}),
        json!({"type": "text", "text": "All green."}),
        json!({"type": "phase", "phase": "done"}),
    ];
    golden("done", &project(&done, usage));
    golden(
        "failed",
        &project(
            &[running.clone(), json!({"type": "phase", "phase": "failed"})],
            Settled {
                error: Some("agent exited 1".into()),
                error_code: Some("crew.budget.stopped".into()),
                ..Default::default()
            },
        ),
    );
    golden(
        "cancelled",
        &project(
            &[
                running.clone(),
                json!({"type": "tool_started", "call_id": "c2", "tool": "Read", "summary": "src/lib.rs"}),
                json!({"type": "phase", "phase": "cancelled"}),
            ],
            Settled::default(),
        ),
    );
    golden(
        "held_call",
        &project(
            &[
                running.clone(),
                json!({"type": "approval_held", "req": "r1", "tool": "Bash", "expires_at": 1}),
                json!({"type": "phase", "phase": "waiting", "on": "call"}),
                json!({"type": "approval_resolved", "req": "r1", "decision": "allow", "source": "person"}),
                json!({"type": "phase", "phase": "done"}),
            ],
            Settled::default(),
        ),
    );
    let parked = |card: Card| {
        let ev = [
            running.clone(),
            json!({"type": "text", "text": "I need an answer."}),
            json!({"type": "phase", "phase": "waiting", "on": "card"}),
            json!({"type": "phase", "phase": "running"}),
            json!({"type": "text", "text": "Thanks."}),
            json!({"type": "phase", "phase": "done"}),
        ];
        let mut p = Projector::new("c1", "t1");
        let mut all = vec![];
        for (i, e) in ev.iter().enumerate() {
            let settled = if i == 2 {
                Settled {
                    card: Some(card.clone()),
                    ..Default::default()
                }
            } else {
                Settled::default()
            };
            all.extend(p.push(i as u64 + 1, e, &Fixed(settled)));
        }
        all
    };
    golden(
        "choose",
        &parked(Card::Choose {
            question: "Which format?".into(),
            options: vec!["DANFE".into(), "Pix".into()],
        }),
    );
    golden(
        "input",
        &parked(Card::Input {
            label: "What is the invoice number?".into(),
        }),
    );
    golden("owner_action", &parked(Card::Owner));
}

#[test]
fn the_events_of_the_chat_reach_ag_ui_from_the_producers_own_fixture() {
    // Read at run time: `crew::tests::chat_events` writes it.
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/crew/chat_run_events.json");
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut events: Vec<Value> = fixture["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["event"].clone())
        .collect();
    // What the claude run does not do, in the producer's shapes, before its end.
    let end = events.len() - 1;
    events.splice(
        end..end,
        [
            json!({"type": "tool_ended", "call_id": "c9", "tool": "Edit", "ok": true,
                   "files": [{"path": "src/flag.rs", "op": "edited"}]}),
            json!({"type": "plan", "items": [{"text": "Rename SECRET", "status": "done"}]}),
            json!({"type": "retrying", "why": "overloaded", "attempt": 1, "max": 3, "delay_ms": 2000}),
            json!({"type": "stalled", "secs": 130}),
        ],
    );
    let mut out = project(&events, Settled::default());
    // A child that ends after its run did opens no run.
    let mut p = Projector::new("c1", "t1");
    let src = Fixed(Settled::default());
    assert!(
        p.push(
            1,
            &json!({"type": "child", "id": "x", "state": "done"}),
            &src
        )
        .is_empty()
    );
    let stream = verified(&out);
    assert_eq!(
        stream.assistant_text(),
        "I will ask a helper.\n\ndone",
        "each message once: the settled reply is not a third"
    );
    let wire = serde_json::to_string(&out).unwrap();
    // The sub-agent's report and task are not in the activity (the delegating call's own summary is, as any call's).
    for leak in ["SECRET", "The file says alpha"] {
        assert!(!wire.contains(leak), "{leak} leaked: {wire}");
    }
    for said in [
        "REASONING_START",
        "REASONING_END",
        "dev.atlas.child",
        "dev.atlas.plan",
        "\"code\":\"compaction\"",
        "\"code\":\"retrying\"",
        "\"code\":\"stalled\"",
        "dev.atlas.context",
        "src/flag.rs",
    ] {
        assert!(wire.contains(said), "{said} missing: {wire}");
    }
    out.retain(|e| e.env.timestamp.is_none());
    golden("chat", &out);
}
