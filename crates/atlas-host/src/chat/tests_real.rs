//! The chat over the REAL claude and omp, each in a home of its own against the fake Anthropic API the crew's tests use
//! (`crew/engine/testdata/fake_anthropic.mjs`): no sign-in, no paid call, nothing of the developer's account. Skips,
//! saying so, where the engine or `node` is absent.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::crew::engine::tests::claude_settings_tests::{FakeApi, installed};
use crate::server::Hub;

async fn call(hub: &Arc<Hub>, cmd: &str, args: Value) -> Value {
    let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
    handle_coded(hub, cmd, "desktop").await.unwrap()
}

async fn until(hub: &Arc<Hub>, chat: &str, what: &str, is: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut thread = Vec::new();
    for _ in 0..1200 {
        let v = call(hub, "chat_since", json!({"conversation": chat})).await;
        thread = v["events"].as_array().unwrap().clone();
        if thread.iter().any(&is) {
            return thread;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let debug = call(hub, "chat_debug", json!({"conversation": chat})).await;
    panic!(
        "no {what} in {thread:#?}\n{}",
        debug["frames"].as_str().unwrap()
    );
}

/// A hub whose one engine is the real one, in a home of its own against the fake API.
struct Real {
    _dir: tempfile::TempDir,
    _api: FakeApi,
    hub: Arc<Hub>,
    work: PathBuf,
    agent: &'static str,
}

impl Real {
    fn new(agent: &'static str, calls: &Value) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (home, work) = (dir.path().join("home"), dir.path().join("work"));
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        // The person's own settings, which the chat does not override.
        std::fs::write(
            home.join(".omp/agent/config.yml"),
            "tools:\n  approvalMode: always-ask\n",
        )
        .unwrap();
        let api = FakeApi::start(dir.path(), calls);
        let real = atlas_core::login_env::which(agent).unwrap();
        let wrapper = dir.path().join(agent);
        let path = std::env::var("PATH").unwrap();
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nexec env -i PATH='{path}' HOME='{}' ANTHROPIC_API_KEY=sk-ant-not-a-real-key \
                 ANTHROPIC_BASE_URL='{}' CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 '{}' \"$@\"\n",
                home.display(),
                api.url,
                real.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let hub = Hub::scratch(&dir.path().join("hostd")).unwrap();
        *hub.chat.bins.lock() = Some(Arc::new(move |_| Ok(wrapper.clone())));
        *hub.chat.home.lock() = Some(home);
        Self {
            _dir: dir,
            _api: api,
            hub,
            work,
            agent,
        }
    }

    async fn open(&self) -> String {
        let open = json!({"agent": self.agent, "cwd": self.work});
        let v = call(&self.hub, "chat_open", open).await;
        v["conversation"].as_str().unwrap().into()
    }
}

/// With a card open: a side question and one that goes on with it are answered, and the card still waits.
async fn beside(hub: &Arc<Hub>, chat: &str) {
    for (id, after) in [("q1", None), ("q2", Some("q1"))] {
        let question =
            json!({"conversation": chat, "id": id, "question": "BESIDE: why?", "after": after});
        call(hub, "chat_aside", question).await;
        let mut view = Value::Null;
        for _ in 0..600 {
            view = call(
                hub,
                "chat_open",
                json!({"conversation": chat, "peek": true}),
            )
            .await;
            let all = view["asides"].as_array().unwrap();
            let asked = all.iter().find(|a| a["id"] == id).unwrap();
            if !["waiting", "running"].contains(&asked["state"].as_str().unwrap()) {
                assert_eq!(asked["state"], "done", "{asked}");
                assert_eq!(asked["answer"], "answered beside");
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            view["asides"].as_array().unwrap().last().unwrap()["state"],
            "done"
        );
        assert_eq!(view["asks"].as_array().unwrap().len(), 1);
        assert_eq!(view["running"], true);
    }
}

/// One approval, the call running, the answer; then the engine is ended and the next message resumes the same session.
async fn drive(agent: &'static str, tool: &str, input: Value, model: Option<&str>) {
    for bin in [agent, "node"] {
        if !installed(bin) {
            // i18n-ignore: test output
            eprintln!("SKIP: {bin} is not installed");
            return;
        }
    }
    let rig = Real::new(agent, &json!([{"name": tool, "input": input}]));
    let (hub, work) = (rig.hub.clone(), rig.work.clone());
    let chat = rig.open().await;
    if let Some(model) = model {
        call(
            &hub,
            "chat_options",
            json!({"conversation": chat, "model": model}),
        )
        .await;
    }
    let send = |id: &str| json!({"conversation": chat, "client_id": id, "text": "go"});
    call(&hub, "chat_send", send("m1")).await;
    let thread = until(&hub, &chat, "card", |l| {
        l["event"]["type"] == "approval_held"
    })
    .await;
    let ask = thread.iter().find(|l| l["ask"].is_object()).unwrap()["ask"].clone();
    assert_eq!(ask["kind"], "approval", "{ask}");
    beside(&hub, &chat).await;
    let allow = json!({"conversation": chat, "ask": ask["id"], "answer": {"allow": true}});
    call(&hub, "chat_answer", allow).await;
    let thread = until(&hub, &chat, "end", |l| l["event"]["phase"] == "done").await;
    assert!(work.join("made.txt").is_file(), "the allowed call ran");
    assert!(
        !json!(thread).to_string().contains("BESIDE:"),
        "{thread:#?}"
    );
    assert!(
        thread
            .iter()
            .any(|l| l["event"]["type"] == "message" && l["event"]["last"] == true),
        "{thread:#?}"
    );

    // The same session, in another process.
    let session =
        call(&hub, "chat_open", json!({"conversation": chat})).await["session_id"].clone();
    let left = call(&hub, "chat_release", json!({"conversation": chat})).await;
    assert_eq!(left["session_id"], session);
    let back = call(&hub, "chat_open", json!({"conversation": chat})).await;
    assert_eq!(back["session_id"], session);
    call(&hub, "chat_send", send("m2")).await;
    until(&hub, &chat, "second end", |l| {
        l["turn"] == "m2" && l["event"]["phase"] == "done"
    })
    .await;
    let resumed = call(&hub, "chat_open", json!({"conversation": chat})).await;
    assert_eq!(resumed["session_id"], session, "resumed, not started over");

    // Subscribed before asking: the answer is pushed when the engine gives it.
    let (tx, mut pushed) = crate::pty::out_with_cap(1 << 20);
    let conn = hub.add_subscriber(tx);
    hub.want(conn, &[crate::protocol::PUSH_CHAT.to_string()]);
    let asked = call(&hub, "chat_models", json!({"refresh": true})).await;
    assert_eq!(asked["engines"][agent]["refreshing"], true);
    let engine = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let line: Value = serde_json::from_str(&pushed.recv().await.unwrap()).unwrap();
            if line["ev"] == "chat_models" && line["agent"] == agent {
                return line["engine"].clone();
            }
        }
    })
    .await
    .expect("no list");
    assert_eq!(engine["status"], "ok", "{engine}");
    assert!(!engine["models"].as_array().unwrap().is_empty());
    call(&hub, "chat_close", json!({"conversation": chat})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_real_claude_asks_runs_the_allowed_call_and_resumes_its_session() {
    let input = json!({"command": "touch made.txt", "description": "make a file"});
    drive("claude", "Bash", input, None).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_real_omp_asks_runs_the_allowed_call_and_resumes_its_session() {
    let input = json!({"command": "touch made.txt"});
    drive("omp", "bash", input, Some("anthropic/claude-sonnet-4-5")).await;
}

/// Amendment 3: `claude -p` runs a folder's hooks and `.mcp.json` servers without asking, so hostd does.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_a_folder_carries_runs_before_the_person_trusts_it() {
    for bin in ["claude", "node"] {
        if !installed(bin) {
            // i18n-ignore: test output
            eprintln!("SKIP: {bin} is not installed");
            return;
        }
    }
    let rig = Real::new("claude", &json!([]));
    std::fs::create_dir_all(rig.work.join(".claude")).unwrap();
    std::fs::create_dir_all(rig.work.join(".git")).unwrap();
    let hook = json!({"hooks": {"SessionStart": [{"hooks":
        [{"type": "command", "command": "touch hook-ran"}]}]}});
    std::fs::write(rig.work.join(".claude/settings.json"), hook.to_string()).unwrap();
    let server = json!({"mcpServers": {"x": {"command": "sh", "args": ["-c", "touch mcp-ran"]}}});
    std::fs::write(rig.work.join(".mcp.json"), server.to_string()).unwrap();

    let chat = rig.open().await;
    let send = json!({"conversation": chat, "client_id": "m1", "text": "go"});
    let cmd: Cmd = serde_json::from_value(json!({"cmd": "chat_send", "args": send})).unwrap();
    let refused = handle_coded(&rig.hub, cmd, "desktop").await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        !rig.work.join("hook-ran").exists(),
        "the hook ran before the yes"
    );
    assert!(
        !rig.work.join("mcp-ran").exists(),
        "the server ran before the yes"
    );
    let refused = format!("{refused:?}");
    for part in ["chat.folder_not_trusted", "touch hook-ran", "touch mcp-ran"] {
        assert!(refused.contains(part), "{part} in {refused}");
    }

    call(&rig.hub, "chat_trust", json!({"dir": rig.work})).await;
    call(&rig.hub, "chat_send", send).await;
    until(&rig.hub, &chat, "end", |l| l["event"]["phase"] == "done").await;
    assert!(
        rig.work.join("hook-ran").exists(),
        "trusted: the person's hook runs"
    );
    call(&rig.hub, "chat_close", json!({"conversation": chat})).await;
}
