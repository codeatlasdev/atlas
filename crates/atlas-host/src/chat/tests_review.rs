//! The faults of the second review of the host (amendment 5), each as a person would meet it.

use serde_json::{Value, json};

use std::time::Duration;

use super::super::tests::{APPROVAL, Rig};
use super::super::*;
use super::{OMP, cut};

async fn would_run(rig: &Rig, agent: &str, files: &[(&str, &str)]) -> Vec<Value> {
    let work = rig.path("work");
    for (path, text) in files {
        let path = work.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let shown = json!({"dir": work, "agent": agent, "dry_run": true});
    rig.ok("chat_trust", shown).await["runs"]
        .as_array()
        .unwrap()
        .clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_source_an_engine_runs_from_the_folder_is_on_the_trust_list() {
    let server = r#"{"mcpServers":{"cam":{"command":"cam","env":{"REGION":"sa","API_TOKEN":"sk-12345678"}}}}"#;
    for (agent, file) in [
        ("omp", "mcp.json"),
        ("omp", ".omp/.mcp.json"),
        ("omp", ".claude/mcp.json"),
        ("omp", ".claude/.mcp.json"),
        ("omp", ".codex/config.toml"),
        ("omp", "opencode.json"),
        ("omp", "opencode.jsonc"),
        ("omp", ".opencode/plugin/x.js"),
        ("omp", "lsp.json"),
        ("omp", ".lsp.yaml"),
        ("omp", ".omp/.lsp.json"),
        ("omp", ".omp/lsp.yml"),
        ("claude", ".claude/skills/a/SKILL.md"),
        ("claude", ".claude/commands/go.md"),
        ("claude", ".claude/agents/x.md"),
        ("codex", ".codex/agents/x.toml"),
    ] {
        let rig = Rig::new();
        let runs = would_run(&rig, agent, &[(file, server)]).await;
        assert!(!runs.is_empty(), "{agent} runs {file} and nothing is asked");
    }
    let rig = Rig::new();
    let mode = r#"{"permissions":{"defaultMode":"acceptEdits"}}"#;
    let files = [(".mcp.json", server), (".claude/settings.json", mode)];
    let runs = would_run(&rig, "claude", &files).await;
    let of = |name: &str| {
        runs.iter()
            .find(|r| r["name"] == name)
            .unwrap_or_else(|| panic!("no {name} in {runs:#?}"))
    };
    assert_eq!(of("cam: REGION")["command"], "sa");
    assert_eq!(of("cam: API_TOKEN")["command"], "***");
    of("defaultMode: acceptEdits");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_folder_and_a_cut_list_are_never_silence() {
    let rig = Rig::new();
    let shared = rig.path("shared");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("hook.ts"), "x").unwrap();
    std::fs::create_dir_all(rig.path("work/.omp/extensions")).unwrap();
    std::os::unix::fs::symlink(&shared, rig.path("work/.omp/extensions/linked")).unwrap();
    // A link back up must not loop.
    std::os::unix::fs::symlink(rig.path("work"), shared.join("back")).unwrap();
    let runs = would_run(&rig, "omp", &[]).await;
    assert!(
        runs.iter().any(|r| r["name"] == "linked/hook.ts"),
        "{runs:#?}"
    );
    let many = rig.path("work/.omp/tools");
    std::fs::create_dir_all(&many).unwrap();
    for i in 0..510 {
        std::fs::write(many.join(format!("t{i:03}.ts")), "x").unwrap();
    }
    let runs = would_run(&rig, "omp", &[]).await;
    assert!(
        runs.iter()
            .any(|r| r["name"] == "+10" && r["file"] == ".omp/tools"),
        "a cut list says so"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_an_engine_never_wrote_is_not_sent_rather_than_unknown() {
    for agent in ["omp", "codex"] {
        let rig = Rig::new();
        rig.script(agent, "!die");
        let chat = rig.open(agent).await;
        rig.send(&chat, "m1", "go").await;
        let thread = rig.settled(&chat, "failed").await;
        let states: Vec<&Value> = thread
            .iter()
            .filter(|l| l["event"]["code"] == "message")
            .map(|l| &l["event"]["params"]["state"])
            .collect();
        assert_eq!(states.last().unwrap(), &"not_sent", "{agent}: {states:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn always_is_not_offered_or_obeyed_where_the_card_names_no_rule() {
    let rig = Rig::new();
    rig.script("omp", OMP);
    let chat = rig.open("omp").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert!(ask.get("always").is_none(), "{ask}");
    rig.answer(&chat, &ask, json!({"allow": true, "always": true}))
        .await;
    rig.settled(&chat, "done").await;
    let sent = rig.log("in.log");
    let reply = sent
        .iter()
        .find(|v| v["type"] == "extension_ui_response")
        .unwrap();
    assert_eq!(reply["value"], "Approve", "not for the session");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stopped_sub_agent_is_told_as_cancelled() {
    let rig = Rig::new();
    let calls = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"toolu_a","name":"Task","input":{"description":"look"}}]}}"#;
    let then = [
        calls,
        r#">{"type":"control_request","request":{"subtype":"interrupt"}}"#,
        r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#,
        "!hang",
    ];
    rig.script("claude", &cut(APPROVAL, "content_block_start", &then));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.until(&chat, "the sub-agent", |l| l["event"]["type"] == "child")
        .await;
    rig.ok("chat_stop", json!({"conversation": chat})).await;
    let thread = rig.settled(&chat, "cancelled").await;
    let last = thread
        .iter()
        .rfind(|l| l["event"]["type"] == "child")
        .unwrap();
    assert_eq!(last["event"]["state"], "cancelled", "{last}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agents_stop_is_not_recorded_as_the_person_saying_no() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    let stop = json!({"cmd": "chat_stop", "args": {"conversation": chat}});
    let stop = serde_json::from_value(stop).unwrap();
    handle_coded(&rig.hub, stop, "agent:p1").await.unwrap();
    let thread = rig
        .until(&chat, "the card's end", |l| {
            l["event"]["type"] == "approval_resolved"
        })
        .await;
    let resolved = thread
        .iter()
        .find(|l| l["event"]["type"] == "approval_resolved")
        .unwrap();
    assert_eq!(resolved["event"]["source"], "agent");
    assert_eq!(resolved["by"], "agent:p1");
}

// Seen in the app on 2026-12-28: Stop with a card open wrote "You denied git push" for a person who had denied nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_persons_stop_closes_an_open_card_and_is_not_a_no() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    rig.call("chat_stop", json!({"conversation": chat}))
        .await
        .unwrap();
    let thread = rig.settled(&chat, "cancelled").await;
    let resolved: Vec<_> = thread
        .iter()
        .filter(|l| l["event"]["type"] == "approval_resolved")
        .collect();
    assert_eq!(resolved.len(), 1, "{resolved:?}");
    assert_eq!(resolved[0]["event"]["decision"], "closed");
    assert_eq!(resolved[0]["event"]["source"], "none");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_kept_for_background_work_is_ended_once_the_work_is_over() {
    let rig = Rig::new();
    *rig.hub.chat.idle.lock() = Some(Duration::from_millis(200));
    let task = r#"{"type":"system","subtype":"task_started","is_backgrounded":true,"task_id":"t1","description":"serve"}"#;
    let over =
        r#"{"type":"system","subtype":"task_notification","task_id":"t1","status":"completed"}"#;
    let done = r#"{"type":"result","subtype":"success","is_error":false}"#;
    let then = [task, done, "!sleep 800", over, "!hang"];
    rig.script("claude", &cut(APPROVAL, "content_block_start", &then));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.settled(&chat, "done").await;
    let ended = || {
        let open = rig.hub.chat.open.lock();
        open[&chat].inner.lock().engine.is_none()
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!ended(), "work still runs in it");
    for _ in 0..300 {
        if ended() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never looked again");
}

#[tokio::test(flavor = "multi_thread")]
async fn omp_starts_outside_the_project_and_is_told_where_it_is() {
    let rig = Rig::new();
    rig.script("omp", OMP);
    let chat = rig.open("omp").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    let work = rig.path("work");
    let argv = rig.log("argv.log")[0].clone();
    let argv: Vec<&str> = argv
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let at = argv
        .iter()
        .position(|a| *a == "--cwd")
        .unwrap_or_else(|| panic!("{argv:?}"));
    assert_eq!(argv[at + 1], work.to_str().unwrap());
    let started = rig.log("started.log")[0].as_str().unwrap().to_string();
    let started = std::path::Path::new(&started);
    assert_ne!(started, std::fs::canonicalize(&work).unwrap());
    assert_eq!(std::fs::read_dir(started).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn omps_custom_commands_are_on_the_trust_list() {
    let rig = Rig::new();
    let files = [(".omp/commands/x/index.ts", "export default () => []")];
    let runs = would_run(&rig, "omp", &files).await;
    assert!(!runs.is_empty(), "omp runs it as it starts");
}

#[test]
fn a_session_is_not_called_lost_when_a_variable_may_have_moved_it() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".omp/agent/sessions")).unwrap();
    let lost = |vars: &[(String, String)]| {
        super::super::handoff::lost_in(home.path(), "omp", "abc", vars.iter())
    };
    assert!(lost(&[]));
    for name in [
        "PI_CODING_AGENT_DIR",
        "PI_CODING_AGENT_SESSION_DIR",
        "PI_CONFIG_DIR",
        "PI_PROFILE",
        "OMP_PROFILE",
        "XDG_DATA_HOME",
    ] {
        assert!(!lost(&[(name.into(), "x".into())]), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_after_this_turn_is_told_and_the_chat_takes_messages_again() {
    let rig = std::sync::Arc::new(Rig::new());
    rig.script("claude", &cut(APPROVAL, "content_block_start", &["!hang"]));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let (r, c) = (rig.clone(), chat.clone());
    let release = tokio::spawn(async move {
        r.call(
            "chat_release",
            json!({"conversation": c, "running": "wait"}),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let send = json!({"conversation": chat, "client_id": "m2", "text": "next"});
    assert!(rig.call("chat_send", send.clone()).await.is_err());
    rig.ok("chat_open", json!({"conversation": chat, "peek": false}))
        .await;
    let ended = tokio::time::timeout(Duration::from_secs(5), release)
        .await
        .expect("the release still waits")
        .unwrap();
    assert!(
        ended
            .as_ref()
            .is_err_and(|e| e.contains("chat.release_cancelled")),
        "{ended:?}"
    );
    assert_eq!(rig.ok("chat_send", send).await["queued"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_before_the_engine_is_ready_says_the_message_was_not_sent() {
    let rig = Rig::new();
    rig.script("omp", "!hang");
    let chat = rig.open("omp").await;
    rig.send(&chat, "m1", "go").await;
    rig.ok("chat_stop", json!({"conversation": chat})).await;
    let thread = rig.settled(&chat, "cancelled").await;
    let last = thread
        .iter()
        .rfind(|l| l["event"]["code"] == "message")
        .unwrap();
    assert_eq!(last["event"]["params"]["state"], "not_sent", "{last}");
}
