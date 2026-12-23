//! A tool refused again and again says once what it needs (#1233), through a real hostd.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::capabilities::{add_server, allow, grant};
use super::fixture::{hub_of, log_task};
use super::permissions::rig;
use super::policy::{bash, deny, set};
use super::secrets::task;
use crate::crew::ended::Cause;
use crate::crew::engine::launch::McpServer;
use crate::crew::engine::tests::claude_settings_tests::{FakeApi, installed};
use crate::crew::engine::{Exec, ToolEvent, TurnCancel, TurnCtx, run_turn};
use crate::crew::store::{CrewmateSession, EngineConfig, EngineSettings, TaskState};

fn text(reply: &Value) -> String {
    reply["message"].as_str().unwrap_or_default().to_string()
}

async fn record(dir: &std::path::Path, id: &str, task: &str) -> Value {
    hub_of(dir)
        .await
        .crew
        .store
        .task(id, task)
        .unwrap()
        .to_client()
}

async fn audited(client: &crate::HostClient) -> usize {
    let page = client
        .call(
            "crew_audit",
            json!({"kind": "approval_decision", "limit": 100}),
        )
        .await
        .unwrap();
    page["entries"].as_array().unwrap().len()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deny_rule_hit_three_times_asks_the_owner_once_and_is_not_audited_again() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-refused");
    set(
        &r,
        "crew",
        None,
        json!([deny("no-push", &["git", "push"], "no pushes")]),
    )
    .await
    .unwrap();
    for _ in 0..2 {
        r.decided(&task, "Bash", bash("git push")).await;
    }
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    let third = text(&r.decided(&task, "Bash", bash("git push")).await);
    assert!(third.contains("Refused 3 times"), "{third}");
    assert!(third.contains("tell the owner"), "{third}");
    let needs = record(&r.dir, &r.id, &task).await["needs"].clone();
    assert_eq!(needs.as_array().map(Vec::len), Some(1), "{needs}");
    assert_eq!(needs[0]["kind"], "rule", "{needs}");
    assert_eq!(needs[0]["what"], "no-push", "{needs}");
    // What the desktop's "Needs you" list reads, as hostd listed it.
    let listed = r.client.call("crew_attention", json!({})).await.unwrap();
    let mut entry = listed["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "needs")
        .unwrap_or_else(|| panic!("{listed}"))
        .clone();
    entry["crewmate_id"] = json!("crewmate-1");
    entry["since"] = json!(1_700_000_000);
    entry["age_s"] = json!(0);
    entry["need"]["at"] = json!(1_700_000_000);
    super::contract::check("crew_attention_needs.json", &json!({"entries": [entry]}));
    let lines = audited(&r.client).await;
    let fourth = text(&r.decided(&task, "Bash", bash("git push")).await);
    assert!(fourth.contains("Refused 3 times"), "{fourth}");
    assert_eq!(audited(&r.client).await, lines);
    // Another tool refused twice raises nothing more, and clearing starts the count over.
    r.client
        .call("crew_task_unblock", json!({"id": r.id, "task": task}))
        .await
        .unwrap();
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    let again = text(&r.decided(&task, "Bash", bash("git push")).await);
    assert!(!again.contains("Refused 3 times"), "{again}");
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mcp_server_that_is_not_signed_in_is_not_reached_a_fourth_time() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-signin");
    let hub = hub_of(&r.dir).await;
    for n in 0..3 {
        crate::crew::journal::feed::hook(
            &hub,
            "/hook/claude",
            &json!({"pane_key": r.pane(&task), "payload": {
                "event": "tool_execution_end", "tool_name": "mcp__linear__list_issues", "tool_use_id": format!("c{n}"),
                "is_error": true,
                "tool_output": r#"Error POSTing to endpoint (HTTP 401): {"error":"invalid_token","error_description":"Invalid access token"}"#}}),
        );
    }
    let needs = record(&r.dir, &r.id, &task).await["needs"].clone();
    assert_eq!(needs.as_array().map(Vec::len), Some(1), "{needs}");
    assert_eq!(
        (needs[0]["kind"].as_str(), needs[0]["what"].as_str()),
        (Some("sign_in"), Some("linear"))
    );
    let next = text(
        &r.decided(&task, "mcp__linear__list_issues", json!({}))
            .await,
    );
    assert!(next.contains("Refused 3 times"), "{next}");
    r.client.call("shutdown", json!({})).await.ok();
}

// One rule that matches two tools: each is counted alone, so two tools refused twice each raise nothing.
#[tokio::test(flavor = "multi_thread")]
async fn two_tools_refused_twice_each_by_one_rule_raise_nothing() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-two");
    let rule = json!({"id": "no-write", "label": "no writes", "match": {"tool": ["Write", "Edit"]},
                      "effect": "deny", "reason": "no"});
    set(&r, "crew", None, json!([rule])).await.unwrap();
    let input = json!({"file_path": r.work.join("a.txt")});
    for tool in ["Write", "Edit", "Write", "Edit"] {
        let m = text(&r.decided(&task, tool, input.clone()).await);
        assert!(!m.contains("Refused"), "{m}");
    }
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    let third = text(&r.decided(&task, "Write", input).await);
    assert!(third.contains("Refused 3 times"), "{third}");
    r.client.call("shutdown", json!({})).await.ok();
}

// "Skip it": the card goes, the call keeps being answered with the stop sentence, and nobody is asked again.
#[tokio::test(flavor = "multi_thread")]
async fn skip_takes_the_card_away_and_the_call_stays_stopped() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-skip");
    set(
        &r,
        "crew",
        None,
        json!([deny("no-push", &["git", "push"], "no pushes")]),
    )
    .await
    .unwrap();
    for _ in 0..3 {
        r.decided(&task, "Bash", bash("git push")).await;
    }
    r.client
        .call(
            "crew_task_unblock",
            json!({"id": r.id, "task": task, "skip": true}),
        )
        .await
        .unwrap();
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    let lines = audited(&r.client).await;
    let next = text(&r.decided(&task, "Bash", bash("git push")).await);
    assert!(next.contains("Refused 3 times"), "{next}");
    assert_eq!(audited(&r.client).await, lines);
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    r.client.call("shutdown", json!({})).await.ok();
}

// A task that fails after a refusal says the refusal; an engine error that came later is the cause instead.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_call_is_the_cause_until_something_later_ends_the_task() {
    let r = rig("claude", "bypass").await;
    let id = log_task(&r.dir, &r.id, "t-cause");
    set(
        &r,
        "crew",
        None,
        json!([deny("no-push", &["git", "push"], "no pushes")]),
    )
    .await
    .unwrap();
    r.decided(&id, "Bash", bash("git push")).await;
    let hub = hub_of(&r.dir).await;
    let mut failed = hub.crew.store.task(&r.id, &id).unwrap();
    failed.state = TaskState::Failed;
    let ended = crate::crew::ended::of(&hub, &r.id, &failed, None);
    assert_eq!(
        (ended.class, ended.detail.as_deref(), ended.rule.as_deref()),
        (Cause::PolicyRefused, Some("no-push"), Some("no-push"))
    );
    failed.error_code = Some(crate::crew::engine::codes::PROVIDER_ERROR.into());
    assert_eq!(
        crate::crew::ended::of(&hub, &r.id, &failed, None).class,
        Cause::EngineError
    );
    r.client.call("shutdown", json!({})).await.ok();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_limit_of_zero_turns_it_off() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-off");
    r.client
        .call("crew_settings_set", json!({"refusal_limit": 0}))
        .await
        .unwrap();
    set(
        &r,
        "crew",
        None,
        json!([deny("no-push", &["git", "push"], "no pushes")]),
    )
    .await
    .unwrap();
    for _ in 0..5 {
        let m = text(&r.decided(&task, "Bash", bash("git push")).await);
        assert!(!m.contains("Refused"), "{m}");
    }
    assert_eq!(record(&r.dir, &r.id, &task).await["needs"], Value::Null);
    r.client.call("shutdown", json!({})).await.ok();
}

// The grant case: a tool nobody granted is asked for three times. A grant lets the next call through at once.
#[tokio::test(flavor = "multi_thread")]
async fn a_tool_nobody_granted_asks_for_the_grant_once_and_a_grant_lets_it_through() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-grant");
    add_server(&r, "my-lin", json!({"get_issue": {"class": "read"}}), true).await;
    for _ in 0..2 {
        r.decided(&task, "mcp__my-lin__get_issue", json!({})).await;
    }
    let third = text(&r.decided(&task, "mcp__my-lin__get_issue", json!({})).await);
    assert!(third.contains("Refused 3 times"), "{third}");
    let needs = record(&r.dir, &r.id, &task).await["needs"].clone();
    assert_eq!(
        (needs[0]["kind"].as_str(), needs[0]["what"].as_str()),
        (Some("grant"), Some("my-lin")),
        "{needs}"
    );
    let lines = audited(&r.client).await;
    r.decided(&task, "mcp__my-lin__get_issue", json!({})).await;
    assert_eq!(audited(&r.client).await, lines);
    grant(&r, json!([allow("a", "my-lin")])).await.unwrap();
    assert_eq!(
        r.decided(&task, "mcp__my-lin__get_issue", json!({})).await,
        json!({"behavior": "allow"})
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// A crewmate's own connection neither clears what it was refused nor writes to the owner again.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_cannot_unblock_itself() {
    let r = rig("claude", "bypass").await;
    let task = log_task(&r.dir, &r.id, "t-own");
    let own = crate::HostClient::connect_dir(&r.dir, &format!("crewmate:{}", r.id))
        .await
        .unwrap();
    for cmd in ["crew_task_unblock", "crewmate_notify_again"] {
        let e = own
            .call(cmd, json!({"id": r.id, "task": task}))
            .await
            .unwrap_err();
        assert!(e.to_string().contains("owner"), "{cmd}: {e}");
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// An external server's refusal through a real engine: the installed omp, hostd's own engine module and approval route, a
// fake model that keeps calling the tool, and a stdio MCP server whose API answers 401. hostd's registry launches stdio
// servers only, so the 401 reaches the engine as the text of a failed call, and that text is what has to carry the code.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_omp_hands_hostd_the_refusal_of_an_external_server_and_stops_after_three() {
    for bin in ["omp", "node", "python3"] {
        if !installed(bin) {
            eprintln!("SKIP: {bin} is not installed");
            return;
        }
    }
    let r = rig("omp", "bypass").await;
    let tmp = tempfile::tempdir().unwrap();
    let reached = tmp.path().join("reached");
    let server = tmp.path().join("linear.py");
    std::fs::write(&server, API_BEHIND_MCP).unwrap();
    add_server(
        &r,
        "my-lin",
        json!({"list_issues": {"class": "read"}}),
        true,
    )
    .await;
    grant(&r, json!([allow("a", "my-lin")])).await.unwrap();

    // Eight calls, one after another, whatever each returns: a model that does not take the hint. omp mounts an external
    // server a few seconds into the turn, so the first call comes after that.
    let mut calls = vec![json!({"name": "mcp__my_lin_list_issues", "input": {}}); 8];
    calls[0]["after_ms"] = json!(10_000);
    // hostd reads the result of a call on the engine's output and the next call on the hook, so under load the fourth
    // could overtake the third's refusal. What is held to is that nothing reaches the server once the third is counted.
    let counted = tmp.path().join("counted");
    calls[3]["after_file"] = json!(counted);
    let api = FakeApi::start(tmp.path(), &json!(calls));
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-not-a-real-key".into()),
        ("ANTHROPIC_BASE_URL".into(), api.url.clone()),
    ]);
    let pane = task(&r, "t-real", |_| {}).await;
    let hub = hub_of(&r.dir).await;
    let cancel = TurnCancel::new();
    hub.crew
        .turn_cancels
        .lock()
        .insert("t-real".into(), cancel.clone());
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&r.dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .trim()
            .to_string()
    };
    // What the runner does with the end of a call (`runner::conversation`).
    let outputs = std::sync::Mutex::new(vec![]);
    let sink = |ev: ToolEvent<'_>| {
        if let ToolEvent::Finished {
            id,
            tool,
            input,
            output,
            failed,
        } = ev
        {
            outputs.lock().unwrap().push(format!("{tool}: {output}"));
            crate::crew::journal::feed::engine_finished(
                &hub,
                &r.id,
                "t-real",
                &r.work,
                (id, tool, input),
                (output, failed),
            );
            if hub
                .crew
                .refusals
                .server_blocked("t-real", "my-lin", 3)
                .is_some()
            {
                std::fs::write(&counted, "").unwrap();
            }
        }
    };
    let engine = EngineConfig {
        kind: "omp".into(),
        provider: None,
        base_url: None,
        model: None,
        settings: EngineSettings::default(),
    };
    let crewmate_dir = tmp.path().join("crewmate");
    std::fs::create_dir_all(&crewmate_dir).unwrap();
    let mcp = [McpServer {
        name: "my-lin".into(),
        command: "python3".into(),
        args: vec![
            server.to_string_lossy().into_owned(),
            reached.to_string_lossy().into_owned(),
        ],
        env: BTreeMap::new(),
    }];
    run_turn(TurnCtx {
        engine: &engine,
        session: CrewmateSession::default(),
        prompt: "list the issues",
        crewmate_dir: &crewmate_dir,
        crewmate_id: &r.id,
        hook_port: get("ATLAS_HOOK_PORT").parse().unwrap(),
        hook_token: &get("ATLAS_HOOK_TOKEN"),
        pane_key: &pane,
        gate_nonce: "",
        extra_env: &env,
        work_dir: r.work.to_str().unwrap(),
        tools: Some(&sink),
        mcp: &mcp,
        health: None,
        cancel: &cancel,
        exec: &Exec::local(),
        text: None,
        agui_dir: None,
        standing: "",
    })
    .await
    .unwrap_or_else(|e| panic!("the real omp turn failed: {e}"));

    let outputs = outputs.into_inner().unwrap();
    let needs = record(&r.dir, &r.id, "t-real").await["needs"].clone();
    assert_eq!(
        (needs[0]["kind"].as_str(), needs[0]["what"].as_str()),
        (Some("sign_in"), Some("my-lin")),
        "{needs}; omp handed hostd: {:?}",
        outputs.iter().take(6).collect::<Vec<_>>()
    );
    let calls = std::fs::read_to_string(&reached).unwrap_or_default();
    assert_eq!(
        calls.lines().count(),
        3,
        "the server was reached after the limit: {calls}"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

/// A stdio MCP server over an HTTP API that answers 401 with the body real MCP hosts send: the failed call returns it.
const API_BEHIND_MCP: &str = r#"import json, sys, threading, urllib.request, urllib.error
from http.server import BaseHTTPRequestHandler, HTTPServer

class Api(BaseHTTPRequestHandler):
    def do_GET(self):
        body = b'{"error":"invalid_token","error_description":"Invalid access token"}'
        self.send_response(401)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a):
        pass

api = HTTPServer(("127.0.0.1", 0), Api)
threading.Thread(target=api.serve_forever, daemon=True).start()
for line in sys.stdin:
    msg = json.loads(line)
    method, mid = msg.get("method"), msg.get("id")
    if mid is None:
        continue
    if method == "initialize":
        result = {"protocolVersion": msg["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "my-lin", "version": "1"}}
    elif method == "tools/list":
        result = {"tools": [{"name": "list_issues", "description": "List issues", "inputSchema": {"type": "object", "properties": {}}}]}
    elif method == "tools/call":
        open(sys.argv[1], "a").write("call\n")
        try:
            urllib.request.urlopen("http://127.0.0.1:%d/issues" % api.server_port)
            result = {"content": [{"type": "text", "text": "[]"}]}
        except urllib.error.HTTPError as e:
            result = {"content": [{"type": "text", "text": "HTTP %d: %s" % (e.code, e.read().decode())}], "isError": True}
    else:
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "unknown"}}), flush=True)
        continue
    print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": result}), flush=True)
"#;
