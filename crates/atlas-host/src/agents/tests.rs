use super::*;
use serde_json::json;

fn ev(e: &str) -> Value {
    json!({"event": e})
}

#[test]
fn transitions() {
    use State::*;
    assert_eq!(normalize(Some(Idle), &ev("agent_start")), Some(Working));
    assert_eq!(
        normalize(
            Some(Working),
            &json!({"event":"tool_call","tool_name":"ask"})
        ),
        Some(Waiting)
    );
    assert_eq!(
        normalize(
            Some(Working),
            &json!({"event":"tool_call","tool_name":"bash"})
        ),
        None
    );
    assert_eq!(
        normalize(Some(Working), &ev("tool_approval_requested")),
        Some(Blocked)
    );
    assert_eq!(normalize(Some(Blocked), &ev("tool_execution_end")), None);
    assert_eq!(
        normalize(Some(Blocked), &ev("tool_approval_resolved")),
        Some(Working)
    );
    assert_eq!(
        normalize(
            Some(Working),
            &json!({"event":"agent_end","will_continue":true})
        ),
        None
    );
    assert_eq!(
        normalize(
            Some(Working),
            &json!({"event":"agent_end","will_continue":false})
        ),
        Some(Done)
    );
    assert_eq!(normalize(Some(Done), &ev("session_shutdown")), Some(Idle));
}

#[test]
fn apply_keeps_session_fields_across_events() {
    let hub = AgentHub::default();
    let body = |p: Value| json!({"pane_key": "t1", "worktree_id": "w", "payload": p});
    hub.apply(
        "omp",
        &body(json!({"event":"session_start","session_id":"s1","session_file":"/f"})),
    );
    let (_, st) = hub
        .apply("omp", &body(json!({"event":"agent_start","prompt":"hi"})))
        .unwrap();
    assert_eq!(st.state, State::Working);
    assert_eq!(st.session_file.as_deref(), Some("/f"));
    assert_eq!(st.prompt.as_deref(), Some("hi"));
    assert!(hub.apply("omp", &json!({"payload":{}})).is_none());
}

// Incident: an omp crewmate showed only "Working" / "Planning", never "Reading app.ts": omp's extension reports a tool
// as `tool_call`, and hostd only turned Claude's `pre_tool_use`/`post_tool_use` into steps, so no crewmate task ever had one.
#[test]
fn an_omp_tool_call_becomes_a_step_once() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let body = |p: Value| json!({"pane_key": "crew:b:t", "payload": p});
    hub.apply(
        "omp",
        &body(json!({"event":"tool_call","tool_name":"read","tool_input":{"path":"src/app.ts"}})),
    );
    // Its start/end events for the same call must not add two more.
    hub.apply(
        "omp",
        &body(json!({"event":"tool_execution_start","tool_name":"read"})),
    );
    hub.apply(
        "omp",
        &body(json!({"event":"tool_execution_end","tool_name":"read"})),
    );
    let steps: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|v| v["ev"] == "agent_step")
        .collect();
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert_eq!(steps[0]["tool_name"], "read");
    assert_eq!(steps[0]["tool_input"]["path"], "src/app.ts");
}

// omp reports what a tool printed when the call ends, apart from the call itself: that is the crew's evidence that a
// test run passed, and it must not become a second step.
#[test]
fn an_omp_tool_execution_end_carries_its_output_and_is_not_a_step() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let body = |p: Value| json!({"pane_key": "crew:b:t", "payload": p});
    hub.apply(
        "omp",
        &body(json!({"event":"tool_execution_end","tool_name":"bash",
                     "tool_output":"test result: ok. 3 passed; 0 failed","is_error":false})),
    );
    let evs: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    assert!(evs.iter().all(|v| v["ev"] != "agent_step"), "{evs:?}");
    let out = evs.iter().find(|v| v["ev"] == "agent_tool_output").unwrap();
    assert_eq!(out["pane_key"], "crew:b:t");
    assert_eq!(out["tool_name"], "bash");
    assert_eq!(out["tool_output"], "test result: ok. 3 passed; 0 failed");
    assert_eq!(out["is_error"], false);
}

#[test]
fn events_without_pane_key_resolve_by_agent_and_cwd() {
    let hub = AgentHub::default();
    hub.bind("tab-1", "codex", "/tmp/wt");
    let ev = |agent: &str, cwd: &str| {
        json!({"payload": {"event": "user_prompt_submit", "cwd": cwd}})
            .pipe(|b| hub.apply(agent, &b))
    };
    assert_eq!(
        ev("codex", "/private/tmp/wt/").map(|x| x.0).as_deref(),
        Some("tab-1")
    );
    assert!(ev("codex", "/tmp/other").is_none());
    assert!(ev("claude", "/tmp/wt").is_none());
}

trait Pipe: Sized {
    fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
        f(self)
    }
}
impl Pipe for Value {}

/// A stale tap on the phone (prompt already answered, or another pane's) must never
/// answer a newer prompt.
#[tokio::test]
async fn approvals_resolve_only_their_own_pending_request() {
    let hub = std::sync::Arc::new(AgentHub::default());
    let mut ev = hub.subscribe();
    // No phone connected: no wait, no prompt pushed.
    assert_eq!(
        hub.ask("p1", "claude", &json!({}), Duration::from_secs(5), false)
            .await,
        None
    );
    let h = hub.clone();
    let asked = tokio::spawn(async move {
        h.ask(
            "p1",
            "claude",
            &json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
            Duration::from_secs(5),
            true,
        )
        .await
    });
    let pushed = ev.recv().await.unwrap();
    assert_eq!(pushed["ev"], "agent_approval");
    assert_eq!(pushed["tool_name"], "Bash");
    let req = pushed["req"].as_str().unwrap().to_string();
    assert!(hub.approve("p2", &req, true).is_err(), "other pane");
    assert!(hub.approve("p1", "nope", true).is_err(), "unknown req");
    hub.approve("p1", &req, false).unwrap();
    assert_eq!(asked.await.unwrap(), Some(false));
    assert_eq!(ev.recv().await.unwrap()["ev"], "agent_approval_done");
    assert!(hub.approve("p1", &req, true).is_err(), "already answered");
}

/// #201: the audit needs to know how a prompt ended and who answered. The `agent_approval_done` push
/// carries `decision` (allow|deny|timeout) and `by` (who: whatever `approve_as` was given, `none` when
/// nobody did).
#[tokio::test]
async fn approval_done_says_how_it_ended_and_who_answered() {
    let hub = std::sync::Arc::new(AgentHub::default());
    let mut ev = hub.subscribe();
    let ask = |h: std::sync::Arc<AgentHub>, wait: u64| {
        tokio::spawn(async move {
            h.ask(
                "p1",
                "claude",
                &json!({"tool_name": "Bash", "tool_input": {}}),
                Duration::from_millis(wait),
                true,
            )
            .await
        })
    };

    let t = ask(hub.clone(), 5000);
    let req = ev.recv().await.unwrap()["req"]
        .as_str()
        .unwrap()
        .to_string();
    hub.approve_as("p1", &req, true, "phone:node-abc").unwrap();
    assert_eq!(t.await.unwrap(), Some(true));
    let done = ev.recv().await.unwrap();
    assert_eq!(done["ev"], "agent_approval_done");
    assert_eq!(done["decision"], "allow");
    assert_eq!(done["by"], "phone:node-abc");

    let t = ask(hub.clone(), 5000);
    let req = ev.recv().await.unwrap()["req"]
        .as_str()
        .unwrap()
        .to_string();
    hub.approve("p1", &req, false).unwrap();
    t.await.unwrap();
    let done = ev.recv().await.unwrap();
    assert_eq!(
        (done["decision"].clone(), done["by"].clone()),
        (json!("deny"), json!("desktop"))
    );

    let t = ask(hub.clone(), 50);
    ev.recv().await.unwrap();
    assert_eq!(t.await.unwrap(), None);
    let done = ev.recv().await.unwrap();
    assert_eq!(
        (done["decision"].clone(), done["by"].clone()),
        (json!("timeout"), json!("none"))
    );
}

#[tokio::test]
async fn unanswered_prompt_times_out_to_no_decision() {
    let hub = AgentHub::default();
    assert_eq!(
        hub.ask("p1", "codex", &json!({}), Duration::from_millis(50), true)
            .await,
        None
    );
}

/// A phone that opens an agent after its prompt was pushed (home → conversation) must
/// still get the prompt: the push happened once, so pending prompts are listed too.
#[tokio::test]
async fn pending_prompts_can_be_listed_after_their_push() {
    let hub = std::sync::Arc::new(AgentHub::default());
    assert!(hub.pending_approvals().is_empty());
    let h = hub.clone();
    let asked = tokio::spawn(async move {
        h.ask(
            "p1",
            "claude",
            &json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
            Duration::from_secs(5),
            true,
        )
        .await
    });
    let listed = loop {
        let l = hub.pending_approvals();
        if !l.is_empty() {
            break l;
        }
        tokio::task::yield_now().await;
    };
    // Same shape as the `agent_approval` push, so the phone handles both alike.
    let p = &listed[0];
    assert_eq!(p["ev"], "agent_approval");
    assert_eq!(p["pane_key"], "p1");
    assert_eq!(p["tool_input"]["command"], "ls");
    hub.approve("p1", p["req"].as_str().unwrap(), true).unwrap();
    assert_eq!(asked.await.unwrap(), Some(true));
    assert!(
        hub.pending_approvals().is_empty(),
        "answered prompts are not listed"
    );
}

/// Regression (2026-10-25, phone screenshots): omp loads the status extension in its subagents
/// too, in the same terminal, so their hooks arrive with the parent's pane key. Each subagent's
/// `before_agent_start` replaced the pane's prompt ("Complete assignment thoroughly: …" became
/// the agent's name on the phone), its `session_file` pointed the chat at the subagent's
/// transcript, and its `agent_end` marked the parent done while it was still working.
#[test]
fn subagent_hooks_never_take_over_the_parent_pane() {
    let hub = AgentHub::default();
    let send = |p: Value| hub.apply("omp", &json!({"pane_key": "t1", "payload": p}));
    let parent = "/s/2026-10-25_abc.jsonl";
    send(json!({"event": "session_start", "session_file": parent, "model": "opus"}));
    send(json!({"event": "before_agent_start", "prompt": "fix the sheet", "session_file": parent}));
    let sub = "/s/2026-10-25_abc/HostScout.jsonl";
    send(
        json!({"event": "before_agent_start", "prompt": "Complete assignment thoroughly: x", "session_file": sub, "model": "haiku"}),
    );
    send(json!({"event": "message_end", "text": "scout notes", "session_file": sub}));
    let (_, st) = send(json!({"event": "agent_end", "session_file": sub})).unwrap();
    assert_eq!(st.prompt.as_deref(), Some("fix the sheet"));
    assert_eq!(st.session_file.as_deref(), Some(parent));
    assert_eq!(st.model.as_deref(), Some("opus"));
    assert_eq!(st.last_message, None);
    assert_eq!(st.state, State::Working);
    // A nested subagent (a subagent's own task) is still not the parent.
    let nested = "/s/2026-10-25_abc/HostScout/Deep.jsonl";
    let (_, st) = send(json!({"event": "agent_end", "session_file": nested})).unwrap();
    assert_eq!(st.state, State::Working);
    // The parent's own events still land.
    let (_, st) = send(json!({"event": "agent_end", "session_file": parent})).unwrap();
    assert_eq!(st.state, State::Done);
}

/// A subagent asking for approval still blocks the pane: the human must answer it.
#[test]
fn a_subagent_approval_still_blocks_the_pane() {
    let hub = AgentHub::default();
    let send = |p: Value| hub.apply("omp", &json!({"pane_key": "t1", "payload": p}));
    send(json!({"event": "agent_start", "session_file": "/s/a.jsonl"}));
    let (_, st) =
        send(json!({"event": "tool_approval_requested", "session_file": "/s/a/Sub.jsonl"}))
            .unwrap();
    assert_eq!(st.state, State::Blocked);
}

/// A new session in the same pane (`/new`) is not a subagent: it replaces the file.
#[test]
fn a_new_session_in_the_pane_replaces_the_file() {
    let hub = AgentHub::default();
    let send = |p: Value| hub.apply("omp", &json!({"pane_key": "t1", "payload": p}));
    send(json!({"event": "session_start", "session_file": "/s/a.jsonl"}));
    let (_, st) = send(json!({"event": "session_start", "session_file": "/s/b.jsonl"})).unwrap();
    assert_eq!(st.session_file.as_deref(), Some("/s/b.jsonl"));
}

/// Typing while the agent works is only for omp and only as steering: omp queues it for the
/// running turn. Claude Code and Codex, and any send without `steer`, keep the old refusal.
#[test]
fn steering_is_allowed_only_for_a_working_omp() {
    use State::*;
    for st in [Idle, Done] {
        for agent in ["omp", "claude", "codex"] {
            assert_eq!(send_allowed(st, agent, false), Ok(()));
            assert_eq!(send_allowed(st, agent, true), Ok(()));
        }
    }
    for st in [Working, Blocked, Waiting] {
        assert_eq!(send_allowed(st, "omp", true), Ok(()));
        assert_eq!(send_allowed(st, "omp", false), Err("agent is working"));
        for agent in ["claude", "codex", ""] {
            assert_eq!(send_allowed(st, agent, true), Err("agent is working"));
            assert_eq!(send_allowed(st, agent, false), Err("agent is working"));
        }
    }
}

/// Pushes of `agent_status` for `pane` the hub made so far (drained from `rx`).
fn pushes(rx: &mut broadcast::Receiver<Value>, pane: &str) -> usize {
    let mut n = 0;
    while let Ok(ev) = rx.try_recv() {
        n += (ev["ev"] == "agent_status" && ev["pane_key"] == pane) as usize;
    }
    n
}

// Incident (#110, "terminal freezes with 7+ agents"): omp posts every tool event, and each hook became an
// `agent_status` push to the desktop (a Tauri event, a store write, tray/sidebar/feed recomputation) and to every
// phone, whether or not anything a client shows had changed. 7 agents x a few tool events a second is a steady
// stream of identical statuses on the UI thread.
#[test]
fn a_hook_that_changes_nothing_is_not_pushed_every_time() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let send = |t: u64, p: Value| hub.apply_at("omp", &json!({"pane_key": "t1", "payload": p}), t);
    send(
        1_000,
        json!({"event": "agent_start", "session_file": "/s/a.jsonl", "model": "m"}),
    );
    assert_eq!(pushes(&mut rx, "t1"), 1, "the first status is news");
    for i in 1..=20 {
        send(
            1_000 + i * 10,
            json!({"event": "tool_execution_start", "session_file": "/s/a.jsonl", "model": "m"}),
        );
    }
    assert_eq!(
        pushes(&mut rx, "t1"),
        0,
        "20 identical events in 200 ms: nothing to say"
    );
}

// The desktop falls back to the terminal title once `updated_at` is `HOOK_GRACE_MS` (5 s) old, so a working agent
// whose hooks are all no-ops must still be heard from: at most once per `HEARTBEAT_MS`, always below the grace.
#[test]
fn an_unchanged_agent_still_heartbeats_inside_the_desktops_grace_period() {
    use super::HEARTBEAT_MS;
    const { assert!(HEARTBEAT_MS < 5_000, "the desktop trusts hooks for 5 s") };
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let send = |t: u64| {
        hub.apply_at(
            "omp",
            &json!({"pane_key": "t1", "payload": {"event": "tool_execution_start"}}),
            t,
        )
    };
    send(10_000);
    assert_eq!(pushes(&mut rx, "t1"), 1);
    send(10_000 + HEARTBEAT_MS - 1);
    assert_eq!(pushes(&mut rx, "t1"), 0, "just inside the interval");
    send(10_000 + HEARTBEAT_MS);
    assert_eq!(
        pushes(&mut rx, "t1"),
        1,
        "a full interval later: the heartbeat"
    );
    send(10_000 + HEARTBEAT_MS + 1);
    assert_eq!(
        pushes(&mut rx, "t1"),
        0,
        "the interval restarts at each push"
    );
}

// Class of the incident above: every field a client shows must still push at once. A throttle keyed on the state
// alone would swallow a new prompt, a model switch, the assistant's message or a session change.
#[test]
fn every_visible_change_is_pushed_at_once_not_held_for_the_heartbeat() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let send = |t: u64, p: Value| hub.apply_at("omp", &json!({"pane_key": "t1", "payload": p}), t);
    send(
        1_000,
        json!({"event": "agent_start", "session_file": "/s/a.jsonl", "model": "m1"}),
    );
    pushes(&mut rx, "t1");
    let cases = [
        ("state", json!({"event": "tool_call", "tool_name": "ask"})),
        (
            "model",
            json!({"event": "tool_call", "tool_name": "ask", "model": "m2"}),
        ),
        (
            "prompt",
            json!({"event": "before_agent_start", "prompt": "do it"}),
        ),
        (
            "message",
            json!({"event": "message_end", "text": "done with step one"}),
        ),
        (
            "session",
            json!({"event": "session_start", "session_file": "/s/b.jsonl"}),
        ),
    ];
    for (i, (what, p)) in cases.into_iter().enumerate() {
        send(1_001 + i as u64, p);
        assert_eq!(
            pushes(&mut rx, "t1"),
            1,
            "a changed {what} must push at once"
        );
    }
}

// A pane is throttled on its own: one agent's chatter must not swallow another's first status or heartbeat.
#[test]
fn the_heartbeat_interval_is_per_pane() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let ev = |pane: &str| json!({"pane_key": pane, "payload": {"event": "agent_start"}});
    let drain = |rx: &mut broadcast::Receiver<Value>| {
        let mut panes = Vec::new();
        while let Ok(e) = rx.try_recv() {
            if e["ev"] == "agent_status" {
                panes.push(e["pane_key"].as_str().unwrap().to_string());
            }
        }
        panes
    };
    hub.apply_at("omp", &ev("a"), 1_000);
    hub.apply_at("omp", &ev("b"), 1_001);
    assert_eq!(
        drain(&mut rx),
        ["a", "b"],
        "each pane's first status is pushed"
    );
    hub.apply_at("omp", &ev("a"), 1_002);
    hub.apply_at("omp", &ev("b"), 1_003);
    assert!(
        drain(&mut rx).is_empty(),
        "both are inside their own interval"
    );
    hub.apply_at("omp", &ev("b"), 1_001 + super::HEARTBEAT_MS);
    assert_eq!(drain(&mut rx), ["b"], "b is due, a is on its own clock");
}

/// An answer that names the call it was shown (`action_hash`) is checked against the call that waits.
#[tokio::test]
async fn an_answer_naming_another_call_is_stale_and_the_prompt_keeps_waiting() {
    let hub = std::sync::Arc::new(AgentHub::default());
    let mut ev = hub.subscribe();
    let h = hub.clone();
    let asked = tokio::spawn(async move {
        let prompt = h
            .open(
                "p1",
                "claude",
                &json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
                true,
                None,
                None,
                Some(json!({"action_hash": "aaaa"})),
            )
            .unwrap();
        h.wait(prompt, Duration::from_secs(5))
            .await
            .map(|a| a.allow)
    });
    let pushed = ev.recv().await.unwrap();
    assert_eq!(
        pushed["action_hash"], "aaaa",
        "the event carries what the answer is bound to"
    );
    let req = pushed["req"].as_str().unwrap().to_string();

    let stale = hub.check_action_hash(&req, Some("bbbb")).unwrap_err();
    assert_eq!(stale.code, "crew.approval.stale");
    assert!(hub.check_action_hash(&req, Some("aaaa")).is_ok());
    // Not naming one (an older client), or naming one for a request that is not waiting: the answer decides.
    assert!(hub.check_action_hash(&req, None).is_ok());
    assert!(hub.check_action_hash("gone", Some("bbbb")).is_ok());

    hub.approve("p1", &req, true).unwrap();
    assert_eq!(asked.await.unwrap(), Some(true));
}

// Q1 of the review of #1153: an event stays in the hub's ring of 256 until every receiver has read it, long after the call
// that made it was answered and its body released. A large input or output goes into it as a marker with the digest of what it
// stands for; a normal one is unchanged.
#[test]
fn a_large_tool_input_or_output_goes_into_events_as_a_marker_and_a_normal_one_is_unchanged() {
    use sha2::{Digest, Sha256};
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let body = |p: Value| json!({"pane_key": "crew:b:t", "payload": p});
    // Tiny arrays: a few hundred KiB of text that holds hundreds of MiB parsed.
    let big = Value::Array((0..90_000).map(|_| json!([0])).collect());
    let big_len = serde_json::to_vec(&big).unwrap().len();
    let huge_text = "x".repeat(3 * 1024 * 1024);
    hub.apply(
        "omp",
        &body(json!({"event":"tool_call","tool_name":"Write","tool_input":big,"tool_response":huge_text})),
    );
    hub.apply(
        "omp",
        &body(json!({"event":"tool_call","tool_name":"Bash","tool_input":{"command":"ls"},"tool_response":"a.txt"})),
    );
    let steps: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|v| v["ev"] == "agent_step")
        .collect();
    assert_eq!(steps.len(), 2);
    let marker = &steps[0]["tool_input"];
    assert_eq!(marker["truncated"], true, "{marker}");
    assert_eq!(marker["bytes"], big_len);
    assert_eq!(
        marker["sha256"],
        hex::encode(Sha256::digest(serde_json::to_vec(&big).unwrap()))
    );
    assert!(marker.to_string().len() < 200, "the event holds no body");
    // A string is digested as its text, which is what the audit's `result_digest` of the whole would be.
    let out = &steps[0]["tool_output"];
    assert_eq!(out["truncated"], true, "{out}");
    assert_eq!(
        crate::crew::audit::output_digest(out),
        crate::crew::audit::output_digest(&json!(huge_text))
    );
    // A normal call is as it was.
    assert_eq!(steps[1]["tool_input"], json!({"command": "ls"}));
    assert_eq!(steps[1]["tool_output"], "a.txt");
}

// The same bound on the permission prompt's event, which the hub also keeps while the prompt waits.
#[test]
fn a_large_tool_input_goes_into_the_approval_event_as_a_marker() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let big = Value::Array((0..90_000).map(|_| json!([0])).collect());
    let payload = json!({"tool_name": "Write", "tool_input": big});
    hub.open("crew:b:t", "claude", &payload, true, None, None, None)
        .unwrap();
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev["ev"], "agent_approval");
    assert_eq!(ev["tool_input"]["truncated"], true, "{ev}");
    let small = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    hub.open("crew:b:t", "claude", &small, true, None, None, None)
        .unwrap();
    assert_eq!(
        rx.try_recv().unwrap()["tool_input"],
        json!({"command": "ls"})
    );
}
