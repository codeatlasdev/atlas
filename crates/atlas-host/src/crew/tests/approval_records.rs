//! An approval is bound to the exact action (A5, #688), through a real hostd: the call that waits has an
//! `action_hash`, an answer that names another is refused (`crew.approval.stale`) and the call keeps waiting, the
//! wait leaves a record in the crewmate's `approvals.jsonl`, a task grant lasts a limited time, and a call a restart
//! interrupted is linked to its earlier record when it is asked again.

use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{daemon, hub_of};
use super::permissions::{code_of, rig};
use crate::HostClient;

const WRONG: &str = "00000000000000000000000000000000";

fn bash(command: &str) -> Value {
    json!({ "command": command })
}

/// The lines of the crewmate's `approvals.jsonl`.
fn records(dir: &std::path::Path, id: &str) -> Vec<Value> {
    crate::crew::store::jsonl::read_lines(&dir.join("crew").join(id).join("approvals.jsonl"))
        .iter()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// `agent_approve` as a client sends it: the call it showed, by hash.
async fn approve_showing(
    client: &HostClient,
    ev: &Value,
    allow: bool,
    hash: &str,
) -> anyhow::Result<Value> {
    client
        .call(
            "agent_approve",
            json!({"pane": ev["pane_key"], "req": ev["req"], "allow": allow, "action_hash": hash}),
        )
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_for_another_call_is_refused_and_the_same_answer_with_the_right_hash_is_accepted()
{
    let rig = rig("claude", "ask").await;
    let (call, ev) = rig.held("t1", "Bash", bash("cargo test")).await;
    let hash = ev["action_hash"]
        .as_str()
        .expect("the event carries the hash");
    assert_eq!(hash.len(), 32, "{ev}");
    assert!(ev["expires_at"].as_u64().unwrap() > 0, "{ev}");

    // The client showed another call (an older prompt, a lost update): refused, and nothing was decided.
    let refused = approve_showing(&rig.client, &ev, true, WRONG)
        .await
        .unwrap_err();
    assert_eq!(code_of(&refused), "crew.approval.stale", "{refused:#}");
    // Nothing was resolved: the refusal came back before any answer could have been sent, and hostd still lists
    // the call as waiting.
    let waiting = rig.pending().await;
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0]["req"], ev["req"]);
    assert!(!call.is_finished(), "the call still waits for a person");

    // What was shown is what is answered.
    let first_req = ev["req"].clone();
    approve_showing(&rig.client, &ev, true, hash).await.unwrap();
    assert_eq!(call.await.unwrap(), json!({"behavior": "allow"}));

    // A client from before the hash sends none: still answered, as it always was.
    let (call, ev) = rig.held("t1", "Bash", bash("cargo build")).await;
    rig.answer(&ev, false, None, None).await;
    assert_eq!(call.await.unwrap()["behavior"], "deny");

    // The audit and the record say which answers carried the hash (an unbound one is visible).
    let decisions = rig.audit("approval_decision").await;
    let bound = |req: &Value| {
        decisions
            .iter()
            .find(|d| d["req"] == *req)
            .map(|d| d["hash_bound"].clone())
            .unwrap_or_else(|| panic!("no decision of {req}: {decisions:?}"))
    };
    assert_eq!(bound(&first_req), true, "{decisions:?}");
    assert_eq!(bound(&ev["req"]), false, "{decisions:?}");
    let lines = records(&rig.dir, &rig.id);
    let decided_bound = |req: &Value| {
        lines
            .iter()
            .find(|l| l["id"] == *req && l["event"] == "decided")
            .map(|l| l["hash_bound"].clone())
            .unwrap()
    };
    assert_eq!(decided_bound(&first_req), true, "{lines:?}");
    assert_eq!(decided_bound(&ev["req"]), false, "{lines:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_wait_leaves_asked_and_decided_with_the_person_the_hash_and_the_rule_that_held_it() {
    let rig = rig("claude", "bypass").await;
    rig.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [{
                "id": "ask-migrate", "label": "ask first",
                "match": {"argv_prefix": ["make", "migrate"]},
                "effect": "hold", "reason": "migrations need a person"}]}),
        )
        .await
        .unwrap();
    let (call, ev) = rig.held("t1", "Bash", bash("make migrate")).await;
    rig.answer(&ev, true, None, None).await;
    call.await.unwrap();

    let lines = records(&rig.dir, &rig.id);
    let events: Vec<&str> = lines.iter().map(|l| l["event"].as_str().unwrap()).collect();
    assert_eq!(events, ["asked", "decided"], "{lines:?}");
    for l in &lines {
        assert_eq!(l["id"], ev["req"], "{l}");
        assert_eq!(l["task"], "t1");
        assert_eq!(l["tool"], "Bash");
        assert_eq!(l["action_hash"], ev["action_hash"]);
        assert_eq!(l["rule"], "ask-migrate");
        assert_eq!(
            l["expires_at"].as_u64().unwrap() - l["created_at"].as_u64().unwrap(),
            1800
        );
    }
    assert_eq!(lines[1]["decision"], "allow");
    assert_eq!(
        lines[1]["decided_by"],
        json!({"kind": "person", "id": "owner", "device": "desktop"})
    );
    // The audit line of the ask names what the answer is bound to and the rule.
    let asked = &rig.audit("approval_asked").await[0];
    assert_eq!(asked["action_hash"], ev["action_hash"], "{asked}");
    assert_eq!(asked["rule"], "ask-migrate", "{asked}");
}

// ── grants ───────────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_task_grant_stops_matching_after_its_time_to_live() {
    let rig = rig("claude", "ask").await;
    let hub = hub_of(&rig.dir).await;
    let (call, ev) = rig.held("t1", "Bash", bash("make test")).await;
    rig.answer(&ev, true, Some("task"), None).await;
    call.await.unwrap();
    assert_eq!(
        rig.decided("t1", "Bash", bash("make test")).await,
        json!({"behavior": "allow"}),
        "the grant covers the same call"
    );

    // 29 minutes on: still covered. 2 more: the 30 minutes are over and a person is asked again.
    hub.crew.approvals.skew_clock(29 * 60);
    assert_eq!(
        rig.decided("t1", "Bash", bash("make test")).await,
        json!({"behavior": "allow"})
    );
    hub.crew.approvals.skew_clock(2 * 60);
    let (call, ev) = rig.held("t1", "Bash", bash("make test")).await;
    rig.answer(&ev, false, None, None).await;
    assert_eq!(call.await.unwrap()["behavior"], "deny");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_time_to_live_is_set_in_the_crew_policy_file_and_a_rules_write_keeps_it() {
    let rig = rig("claude", "ask").await;
    let hub = hub_of(&rig.dir).await;
    let set = |args: Value| async { rig.client.call("crew_policy_set", args).await };
    let reply = set(json!({"scope": "crew", "rules": [], "grant_ttl_minutes": 5}))
        .await
        .unwrap();
    assert_eq!(reply["grant_ttl_minutes"], 5, "{reply}");
    // Writing rules alone does not forget it.
    let reply = set(json!({"scope": "crew", "rules": []})).await.unwrap();
    assert_eq!(reply["grant_ttl_minutes"], 5, "{reply}");

    let (call, ev) = rig.held("t1", "Bash", bash("make test")).await;
    rig.answer(&ev, true, Some("task"), None).await;
    call.await.unwrap();
    hub.crew.approvals.skew_clock(4 * 60);
    assert_eq!(
        rig.decided("t1", "Bash", bash("make test")).await,
        json!({"behavior": "allow"})
    );
    hub.crew.approvals.skew_clock(2 * 60);
    let (call, ev) = rig.held("t1", "Bash", bash("make test")).await;
    rig.answer(&ev, false, None, None).await;
    call.await.unwrap();

    // Out of range, and not the crew's file: refused, coded, nothing written.
    for args in [
        json!({"scope": "crew", "rules": [], "grant_ttl_minutes": 0}),
        json!({"scope": "crew", "rules": [], "grant_ttl_minutes": 100000}),
        json!({"scope": "crewmate", "id": rig.id, "rules": [], "grant_ttl_minutes": 10}),
    ] {
        let e = set(args.clone()).await.unwrap_err();
        assert_eq!(code_of(&e), "hostd.invalid_argument", "{args}: {e:#}");
    }
    let got = rig.client.call("crew_policy_get", json!({})).await.unwrap();
    assert_eq!(got["grant_ttl_minutes"], 5, "{got}");
}

// ── restart ──────────────────────────────────────────────────────────────────

/// POST a permission prompt for `pane` with `command` to the hook server of the hostd in `dir`, as the resumed agent
/// would; the reply body once somebody answers.
async fn ask_hook(dir: &std::path::Path, pane: &str, command: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    // The call is made by a running turn (no agent is behind this task).
    super::fixture::register_turn(dir, pane.rsplit(':').next().unwrap());
    let env = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    let body = json!({"pane_key": pane, "payload": {"tool_name": "Bash", "tool_input": {"command": command}}})
        .to_string();
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", get("ATLAS_HOOK_PORT")))
        .await
        .unwrap();
    let req = format!(
        "POST /hook/claude/decision HTTP/1.1\r\nX-Atlas-Hook-Token: {}\r\nContent-Length: {}\r\n\r\n{body}",
        get("ATLAS_HOOK_TOKEN"),
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut r = String::new();
    s.read_to_string(&mut r).await.unwrap();
    r.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

/// Wait until the old hostd of `dir` has let go of its lock (it is gone, and a new one can start): polled on the
/// lock itself, never a guessed pause.
async fn gone(dir: &std::path::Path) {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    // Taking the lock and dropping it at once leaves it free for the next hostd.
    while crate::server::lock_pid(dir).is_err() {
        assert!(
            std::time::Instant::now() < deadline,
            "the old hostd is still there"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn pending_req(client: &HostClient) -> Value {
    for _ in 0..400 {
        let st = client.call("agent_status_all", json!({})).await.unwrap();
        if let Some(p) = st["pending_approvals"][0].as_object() {
            return Value::Object(p.clone());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("nothing asked for an approval");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_mid_approval_yields_one_ask_marked_as_asked_again_and_only_for_the_same_call() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = super::fixture::create_crewmate(&client, "Pat").await;
    client
        .call("crewmate_update", json!({"id": id, "approval": "ask"}))
        .await
        .unwrap();
    let pane = format!("crew:{id}:t-restart");

    // The first process holds the call, then dies with the wait open.
    let d = dir.clone();
    let p = pane.clone();
    let first = tokio::spawn(async move { ask_hook(&d, &p, "cargo test").await });
    let old = pending_req(&client).await;
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    first.abort();
    gone(&dir).await;

    // The resumed task makes a different call first: it is a new question, not the interrupted one.
    let client = daemon(&dir).await;
    let (d, p) = (dir.clone(), pane.clone());
    let other = tokio::spawn(async move { ask_hook(&d, &p, "cargo build").await });
    let other_ev = pending_req(&client).await;
    assert!(
        other_ev.get("reasked_after_restart").is_none(),
        "{other_ev}"
    );
    client
        .call(
            "agent_approve",
            json!({"pane": pane, "req": other_ev["req"], "allow": false}),
        )
        .await
        .unwrap();
    other.await.unwrap();

    // The same call again: one ask, linked to the first.
    let (d, p) = (dir.clone(), pane.clone());
    let again = tokio::spawn(async move { ask_hook(&d, &p, "cargo test").await });
    let ev = pending_req(&client).await;
    assert_eq!(ev["reasked_after_restart"], true, "{ev}");
    assert_eq!(ev["reasked_of"], old["req"], "{ev}");
    assert_eq!(
        ev["action_hash"], old["action_hash"],
        "same call, same hash"
    );
    client
        .call(
            "agent_approve",
            json!({"pane": pane, "req": ev["req"], "allow": true, "action_hash": ev["action_hash"]}),
        )
        .await
        .unwrap();
    assert!(again.await.unwrap().contains("allow"));

    // The audit says it once; the record chains the two waits.
    let mut asked = vec![];
    for _ in 0..200 {
        let v = client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": "approval_asked", "limit": 50}),
            )
            .await
            .unwrap();
        asked = v["entries"].as_array().unwrap().clone();
        if asked.len() >= 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let reasked: Vec<&Value> = asked
        .iter()
        .filter(|a| a["reasked_after_restart"] == true)
        .collect();
    assert_eq!(reasked.len(), 1, "{asked:?}");
    assert_eq!(reasked[0]["reasked_of"], old["req"], "{reasked:?}");

    let lines = records(&dir, &id);
    let of = |req: &Value, event: &str| {
        lines
            .iter()
            .find(|l| l["id"] == *req && l["event"] == event)
            .cloned()
            .unwrap_or_else(|| panic!("no {event} of {req}: {lines:?}"))
    };
    assert_eq!(of(&old["req"], "expired")["reason"], "restart");
    assert_eq!(
        of(&old["req"], "expired")["decided_by"],
        json!({"kind": "system", "id": "restart"})
    );
    assert_eq!(of(&ev["req"], "asked")["reasked_of"], old["req"]);
    assert_eq!(of(&ev["req"], "decided")["decision"], "allow");
    client.call("shutdown", json!({})).await.ok();
}

// ── Telegram ─────────────────────────────────────────────────────────────────

fn tap(data: &str) -> Value {
    json!({"callback_query": {"message": {"chat": {"id": 42}, "message_id": 7}, "data": data}})
}

// The buttons of a message sent before this hostd carry no hash (`a:<req>:1`), the ones sent now do
// (`a:<req>:1:<hash>`): both answer, and a tap for another call than the one that waits is refused and leaves the
// call waiting. Through the bridge's own update handler, as a tap arrives.
#[tokio::test(flavor = "multi_thread")]
async fn a_telegram_tap_answers_with_an_old_button_or_the_right_hash_and_is_refused_with_another() {
    let rig = rig("claude", "ask").await;
    let hub = hub_of(&rig.dir).await;
    let telegram = &hub.crew.telegram;

    // An old button (no hash): answered, as before.
    let (call, ev) = rig.held("t1", "Bash", bash("make a")).await;
    telegram
        .handle_update(&tap(&format!("a:{}:0", ev["req"].as_str().unwrap())))
        .await;
    assert_eq!(call.await.unwrap()["behavior"], "deny");

    // A new button with the hash of the call: answered.
    let (call, ev) = rig.held("t1", "Bash", bash("make b")).await;
    let (req, hash) = (
        ev["req"].as_str().unwrap(),
        ev["action_hash"].as_str().unwrap(),
    );
    telegram
        .handle_update(&tap(&format!("a:{req}:1:{hash}")))
        .await;
    assert_eq!(call.await.unwrap(), json!({"behavior": "allow"}));

    // A new button whose hash is another call's: refused, and the call still waits for the right answer.
    let (call, ev) = rig.held("t1", "Bash", bash("make c")).await;
    let req = ev["req"].as_str().unwrap();
    telegram
        .handle_update(&tap(&format!("a:{req}:1:{WRONG}")))
        .await;
    let waiting = rig.pending().await;
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(!call.is_finished());
    let hash = ev["action_hash"].as_str().unwrap();
    telegram
        .handle_update(&tap(&format!("a:{req}:0:{hash}")))
        .await;
    assert_eq!(call.await.unwrap()["behavior"], "deny");

    // Who answered is the chat, and whether the hash came with it is on record (oldest first).
    let decisions = rig.audit("approval_decision").await;
    assert_eq!(decisions.len(), 3, "{decisions:?}");
    assert!(
        decisions.iter().all(|d| d["device"] == "telegram:42"),
        "{decisions:?}"
    );
    let bound: Vec<&Value> = decisions.iter().rev().map(|d| &d["hash_bound"]).collect();
    assert_eq!(
        bound,
        [&json!(false), &json!(true), &json!(true)],
        "{decisions:?}"
    );
}
