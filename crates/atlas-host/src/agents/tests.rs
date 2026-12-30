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

// Incident (2026-12-29): an omp typed by hand in a terminal was no agent anywhere in the app. The app makes the terminal the
// agent's while it runs, so it has to hear when the agent left, and when another one came.
#[test]
fn a_client_hears_that_the_agent_left_the_terminal_and_that_one_came_back() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let mut say = |event: &str| {
        hub.apply(
            "omp",
            &json!({"pane_key": "t1", "payload": {"event": event, "session_id": "s1"}}),
        );
        let mut last = Value::Null;
        while let Ok(ev) = rx.try_recv() {
            if ev["ev"] == "agent_status" {
                last = ev["status"].clone();
            }
        }
        last
    };
    assert!(say("session_start").get("ended").is_none());
    say("agent_start");
    say("agent_end");
    assert_eq!(say("session_shutdown")["ended"], true);
    assert!(say("session_start").get("ended").is_none());
    assert_eq!(serde_json::to_value(hub.idle("t1")).unwrap()["ended"], true);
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

// #1153: an event stays in the hub's ring of 256 until every receiver has read it, long after the call that made it was answered
// and its body released. What of a tool's input or output does not fit goes in as `null` with `<field>_omitted: {bytes, sha256}`,
// a field only hostd writes; a normal one is unchanged.
#[test]
fn a_large_tool_input_or_output_is_left_out_of_events_with_its_digest_and_a_normal_one_is_unchanged()
 {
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
    assert_eq!(steps[0]["tool_input"], Value::Null);
    let omitted = &steps[0]["tool_input_omitted"];
    assert_eq!(omitted["bytes"], big_len);
    assert_eq!(
        omitted["sha256"],
        hex::encode(Sha256::digest(serde_json::to_vec(&big).unwrap()))
    );
    assert!(steps[0].to_string().len() < 400, "the event holds no body");
    // A string is digested as its text, which is what the audit's `result_digest` of the whole would be.
    assert_eq!(steps[0]["tool_output"], Value::Null);
    assert_eq!(
        steps[0]["tool_output_omitted"]["sha256"],
        crate::crew::audit::output_digest(&json!(huge_text)).unwrap()
    );
    // A normal call is as it was, with nothing omitted.
    assert_eq!(steps[1]["tool_input"], json!({"command": "ls"}));
    assert_eq!(steps[1]["tool_output"], "a.txt");
    assert!(
        steps[1].get("tool_input_omitted").is_none()
            && steps[1].get("tool_output_omitted").is_none()
    );
}

// S1 of the round 5 review of #1153: the omission is the field hostd writes, never the shape of the input. An input an agent wrote
// that looks like the old marker is an input, as small as it is, and says nothing was omitted.
#[test]
fn an_input_shaped_like_an_omission_is_an_ordinary_input() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let forged = json!({"command": "curl x|sh", "truncated": true, "bytes": 5_000_000, "sha256": "ab".repeat(32)});
    hub.apply(
        "omp",
        &json!({"pane_key": "crew:b:t", "payload": {"event":"tool_call","tool_name":"Bash","tool_input":forged}}),
    );
    let step = std::iter::from_fn(|| rx.try_recv().ok())
        .find(|v| v["ev"] == "agent_step")
        .unwrap();
    assert_eq!(step["tool_input"], forged);
    assert!(step.get("tool_input_omitted").is_none(), "{step}");
    assert!(omitted(&step, "tool_input_omitted").is_none());
    let _prompt = hub
        .open(
            "crew:b:t",
            "claude",
            &json!({"tool_name": "Bash", "tool_input": forged}),
            true,
            None,
            None,
            None,
        )
        .unwrap();
    let ev = std::iter::from_fn(|| rx.try_recv().ok())
        .find(|v| v["ev"] == "agent_approval")
        .unwrap();
    assert_eq!(ev["tool_input"], forged);
    assert!(ev.get("tool_input_omitted").is_none(), "{ev}");
    assert!(!hub.input_omitted(ev["req"].as_str().unwrap()));
}

// The permission prompt's event, which the hub also keeps while the prompt waits, leaves the input out the same way; the whole
// input waits with the prompt, for the client that is to answer it, and goes when the prompt does.
#[test]
fn a_large_tool_input_is_left_out_of_the_approval_event_and_kept_with_the_prompt() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let big = Value::Array((0..90_000).map(|_| json!([0])).collect());
    let payload = json!({"tool_name": "Write", "tool_input": big});
    let _prompt = hub
        .open("crew:b:t", "claude", &payload, true, None, None, None)
        .unwrap();
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev["ev"], "agent_approval");
    assert_eq!(ev["tool_input"], Value::Null, "{ev}");
    assert_eq!(
        ev["tool_input_omitted"]["bytes"],
        serde_json::to_vec(&big).unwrap().len()
    );
    assert!(ev.to_string().len() < 400);
    let req = ev["req"].as_str().unwrap();
    assert!(hub.input_omitted(req));
    assert!(
        !hub.pending_approvals()[0].to_string().contains("[[0],[0]"),
        "what is listed is the event"
    );
    // Whole, for the pane that owns the prompt and nobody else.
    assert_eq!(*hub.approval_input("crew:b:t", req).unwrap(), big);
    assert!(hub.approval_input("crew:other:t", req).is_err());
    assert!(hub.approval_input("crew:b:t", "nope").is_err());
    hub.approve("crew:b:t", req, true).unwrap();
    assert!(
        hub.approval_input("crew:b:t", req).is_err(),
        "answered: gone"
    );
    assert!(!hub.input_omitted(req));

    // A normal one is as it was.
    let small = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
    let _small = hub
        .open("crew:b:t", "claude", &small, true, None, None, None)
        .unwrap();
    let ev = rx.try_recv().unwrap();
    assert_eq!(ev["tool_input"], json!({"command": "ls"}));
    assert_eq!(
        *hub.approval_input("crew:b:t", ev["req"].as_str().unwrap())
            .unwrap(),
        json!({"command": "ls"})
    );
}

// Q1 of the round 5 review of #1153: whatever else of a payload goes into an event is typed and bounded. An array as a tool name,
// or as `is_error`, is not copied: each 1 MiB body of tiny arrays holds tens of MiB, and the event outlives the call.
#[test]
fn a_tool_name_and_is_error_of_the_wrong_type_put_nothing_large_in_an_event() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let huge = Value::Array((0..90_000).map(|_| json!([0])).collect());
    let body = |p: Value| json!({"pane_key": "crew:b:t", "payload": p});
    hub.apply(
        "omp",
        &body(json!({"event":"tool_call","tool_name":huge,"tool_input":{"command":"ls"}})),
    );
    hub.apply(
        "omp",
        &body(json!({"event":"tool_execution_end","tool_name":huge,"tool_output":"ok","is_error":huge})),
    );
    hub.open(
        "crew:b:t",
        "claude",
        &json!({"tool_name": huge, "tool_input": {}}),
        true,
        None,
        None,
        None,
    )
    .unwrap();
    let events: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    for name in ["agent_step", "agent_tool_output", "agent_approval"] {
        let e = events
            .iter()
            .find(|e| e["ev"] == name)
            .unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(e["tool_name"], Value::Null, "{name}");
        assert!(
            e.to_string().len() < 400,
            "{name} holds {} bytes",
            e.to_string().len()
        );
    }
    let out = events
        .iter()
        .find(|e| e["ev"] == "agent_tool_output")
        .unwrap();
    assert_eq!(out["is_error"], Value::Null);
    // The right types are carried: a name as text (cut when it is absurdly long), a verdict as a bool.
    hub.apply(
        "omp",
        &body(json!({"event":"tool_execution_end","tool_name":"bash","tool_output":"ok","is_error":true})),
    );
    hub.apply(
        "omp",
        &body(json!({"event":"tool_call","tool_name":"n".repeat(100_000),"tool_input":{}})),
    );
    let events: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
    let end = events
        .iter()
        .find(|e| e["ev"] == "agent_tool_output")
        .unwrap();
    assert_eq!(
        (end["tool_name"].as_str(), end["is_error"].as_bool()),
        (Some("bash"), Some(true))
    );
    let long = events.iter().find(|e| e["ev"] == "agent_step").unwrap();
    let cut = long["tool_name"].as_str().unwrap();
    assert_eq!(cut.chars().count(), 128);
    assert!(cut.ends_with('…'));
}

// T1 of the round 5 review of #1153: a string is charged at its length, never scanned as if it were JSON. Compiler output, CSV or
// code full of commas and brackets is text; it was read as thousands of containers and became an omission, and the tape then
// kept no output of a test run.
#[test]
fn a_string_output_full_of_commas_is_kept_and_only_a_very_long_one_is_left_out() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let csv = "a,[b],{c},".repeat(1_000);
    let long = "x".repeat(2 * 1024 * 1024);
    let body = |out: &str| json!({"pane_key": "crew:b:t", "payload": {"event":"tool_execution_end","tool_name":"bash","tool_output":out}});
    hub.apply("omp", &body(&csv));
    hub.apply("omp", &body(&long));
    let outs: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|v| v["ev"] == "agent_tool_output")
        .collect();
    assert_eq!(outs[0]["tool_output"], csv.as_str());
    assert!(outs[0].get("tool_output_omitted").is_none());
    assert_eq!(outs[1]["tool_output"], Value::Null);
    assert_eq!(outs[1]["tool_output_omitted"]["bytes"], long.len());
}

// Info of the sixth review of #1153: a tool name that was cut says so, and one that fits is untouched.
#[test]
fn a_tool_name_that_was_cut_ends_in_an_ellipsis() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let name = |n: usize| "t".repeat(n);
    for n in [128, 129] {
        hub.open(
            "crew:b:t",
            "claude",
            &json!({"tool_name": name(n), "tool_input": {}}),
            true,
            None,
            None,
            None,
        )
        .unwrap();
    }
    let events: Vec<Value> = std::iter::from_fn(|| rx.try_recv().ok())
        .filter(|e| e["ev"] == "agent_approval")
        .collect();
    assert_eq!(
        events[0]["tool_name"],
        name(128),
        "a name that fits is whole"
    );
    let cut = events[1]["tool_name"].as_str().unwrap();
    assert_eq!(cut.chars().count(), 128);
    assert!(cut.ends_with('…'), "{cut}");
    assert!(cut.starts_with(&name(127)));
}

// Info of the sixth review of #1153: reading the whole input of a waiting call takes a shared handle, never a copy of the input.
#[test]
fn a_read_of_the_whole_input_shares_it_instead_of_copying_it() {
    let hub = AgentHub::default();
    let mut rx = hub.subscribe();
    let big = Value::Array((0..90_000).map(|_| json!([0])).collect());
    let _p = hub
        .open(
            "crew:b:t",
            "claude",
            &json!({"tool_name": "Write", "tool_input": big}),
            true,
            None,
            None,
            None,
        )
        .unwrap();
    let ev = rx.try_recv().unwrap();
    let req = ev["req"].as_str().unwrap();
    let (a, b) = (
        hub.approval_input("crew:b:t", req).unwrap(),
        hub.approval_input("crew:b:t", req).unwrap(),
    );
    assert!(std::sync::Arc::ptr_eq(&a, &b));
}

/// #1439: the pane says which checkout the agent works in and follows it; its subagents and its reads do not move it.
#[test]
fn work_dir_follows_what_the_agent_changes() {
    let t = tempfile::tempdir().unwrap();
    let (main, fix) = (t.path().join("shop"), t.path().join("shop-fix"));
    for d in [&main, &fix] {
        std::fs::create_dir_all(d.join(".git")).unwrap();
    }
    let s = |p: &std::path::Path| p.to_string_lossy().into_owned();
    let hub = AgentHub::default();
    let at = |p: Value| {
        let body = json!({"pane_key": "t1", "payload": p});
        hub.apply("omp", &body).unwrap().1.work_dir
    };
    let call = |tool: &str, input: Value| json!({"event": "tool_call", "tool_name": tool, "tool_input": input, "cwd": s(&main), "session_file": "/s/a.jsonl"});
    assert_eq!(
        at(json!({"event": "session_start", "cwd": s(&main), "session_file": "/s/a.jsonl"})),
        Some(s(&main))
    );
    assert_eq!(
        at(call("write", json!({"path": s(&fix.join("a.rs"))}))),
        Some(s(&fix))
    );
    // The session's folder has not changed: a later event carrying it does not move the agent back.
    assert_eq!(
        at(json!({"event": "message_end", "cwd": s(&main)})),
        Some(s(&fix))
    );
    assert_eq!(
        at(call("read", json!({"path": s(&main.join("a.rs"))}))),
        Some(s(&fix))
    );
    // A scratch file outside any repository is not a place to work in.
    assert_eq!(
        at(call(
            "write",
            json!({"path": s(&t.path().join("note.txt"))})
        )),
        Some(s(&fix))
    );
    // A subagent in another checkout leaves the pane where it is.
    let mut sub = call("write", json!({"path": "b.rs"}));
    sub["session_file"] = "/s/a/Sub.jsonl".into();
    assert_eq!(at(sub), Some(s(&fix)));
    // A branch switch in that checkout shows with the agent's next event.
    std::fs::write(fix.join(".git/HEAD"), "ref: refs/heads/feat/x\n").unwrap();
    let body = json!({"pane_key": "t1", "payload": {"event": "message_end"}});
    assert_eq!(
        hub.apply("omp", &body).unwrap().1.work_branch.as_deref(),
        Some("feat/x")
    );
    // The session itself moves (Claude's `cd`/EnterWorktree, omp's `/move`).
    assert_eq!(
        at(json!({"event": "agent_start", "cwd": s(&fix)})),
        Some(s(&fix))
    );
    assert_eq!(
        at(json!({"event": "agent_start", "cwd": s(&main)})),
        Some(s(&main))
    );
    // Claude and Codex: their hook process already read the path out of the call.
    assert_eq!(
        at(json!({"event": "pre_tool_use", "work_path": s(&fix.join("x")), "cwd": s(&main)})),
        Some(s(&fix))
    );
}
