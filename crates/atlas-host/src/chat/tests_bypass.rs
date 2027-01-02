//! The Bypass of a chat: no action waits for the person, in every engine, and what asks for their opinion still does.

use super::*;

async fn options(rig: &Rig, chat: &str, set: Value) -> Value {
    let mut args = json!({"conversation": chat});
    args.as_object_mut()
        .unwrap()
        .extend(set.as_object().unwrap().clone());
    rig.ok("chat_options", args).await["options"].clone()
}

async fn bypassing(rig: &Rig, agent: &str) -> String {
    let chat = rig.open(agent).await;
    let shown = options(rig, &chat, json!({"mode": "bypassPermissions"})).await;
    assert_eq!(shown["mode"], "bypassPermissions", "{shown}");
    chat
}

fn yes_sent(rig: &Rig) -> bool {
    rig.log("in.log").iter().any(|v| {
        v["type"] == "control_response" && v["response"]["response"]["behavior"] == "allow"
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn in_bypass_a_command_runs_and_no_card_is_ever_shown() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = bypassing(&rig, "claude").await;
    rig.send(&chat, "m1", "go").await;
    let thread = rig.settled(&chat, "done").await;
    assert_eq!(of(&thread, "approval_held"), Vec::<&Value>::new());
    assert_eq!(of(&thread, "tool_ended")[0]["event"]["ok"], true);
    assert!(yes_sent(&rig));
    // claude refuses its own bypass unless it was started for it: it is never told of it.
    let told = rig.log("in.log");
    let modes: Vec<&Value> = told
        .iter()
        .filter(|v| v["request"]["subtype"] == "set_permission_mode")
        .map(|v| &v["request"]["mode"])
        .collect();
    assert_eq!(modes, ["manual"]);
    let view = rig
        .ok("chat_open", json!({"conversation": chat, "peek": true}))
        .await;
    assert_eq!(view["options"]["mode"], "bypassPermissions", "{view}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_that_waits_is_allowed_when_the_person_chooses_bypass() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    options(&rig, &chat, json!({"mode": "bypassPermissions"})).await;
    let thread = rig.settled(&chat, "done").await;
    let resolved = &of(&thread, "approval_resolved")[0]["event"];
    assert_eq!(
        (&resolved["decision"], &resolved["source"]),
        (&json!("allow"), &json!("mode")),
        "{resolved}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn in_bypass_a_question_of_opinion_still_waits_for_the_person() {
    let rig = Rig::new();
    rig.script("claude", QUESTION);
    let chat = bypassing(&rig, "claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(ask["kind"], "question", "{ask}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_waits_for_the_person_in_bypass_and_the_calls_after_it_do_not() {
    let rig = Rig::new();
    let plan = APPROVAL.replace("\"tool_name\":\"Bash\"", "\"tool_name\":\"ExitPlanMode\"");
    assert_ne!(plan, APPROVAL);
    rig.script("claude", &plan);
    let chat = bypassing(&rig, "claude").await;
    rig.send(&chat, "m1", "plan it").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(ask["tool"], "ExitPlanMode", "{ask}");
}

#[tokio::test(flavor = "multi_thread")]
async fn in_bypass_the_hooks_of_a_folder_are_not_asked_about() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let servers = json!({"mcpServers": {"x": {"command": "x"}}});
    std::fs::write(rig.path("work/.mcp.json"), servers.to_string()).unwrap();
    let asks = rig.open("claude").await;
    let send = json!({"conversation": asks, "client_id": "m0", "text": "go"});
    let refused = rig.call("chat_send", send).await.unwrap_err();
    assert!(refused.contains("chat.folder_not_trusted"), "{refused}");
    let chat = bypassing(&rig, "claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.settled(&chat, "done").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_keeps_the_permission_mode_and_leaves_the_model_to_the_engines_settings() {
    let rig = Rig::new();
    let first = bypassing(&rig, "claude").await;
    options(&rig, &first, json!({"model": "opus", "effort": "high"})).await;
    let view = async |v: Value| rig.ok("chat_open", v).await["options"].clone();
    let new = |agent: &str| json!({"agent": agent, "cwd": rig.path("home")});
    let next = view(new("claude")).await;
    assert_eq!(
        (&next["model"], &next["effort"], &next["mode"]),
        (&Value::Null, &Value::Null, &json!("bypassPermissions")),
        "{next}"
    );
    assert_eq!(view(new("codex")).await["mode"], Value::Null, "its own");
    // An agent that opens one does not get the trust the person gave theirs.
    let open = json!({"cmd": "chat_open", "args": new("claude")});
    let open = serde_json::from_value(open).unwrap();
    let theirs = handle_coded(&rig.hub, open, "agent:7").await.unwrap();
    assert_eq!(theirs["options"]["mode"], Value::Null, "{theirs}");
    // And theirs, which nobody set, is not what the person's next one starts from.
    let after = view(new("claude")).await;
    assert_eq!(after["mode"], "bypassPermissions", "{after}");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_engine_offers_bypass() {
    let rig = Rig::new();
    for agent in ["claude", "omp", "codex", "opencode"] {
        let chat = rig.open(agent).await;
        let view = rig
            .ok("chat_open", json!({"conversation": chat, "peek": true}))
            .await;
        let modes = view["options"]["modes"].as_array().unwrap();
        assert!(modes.contains(&json!("manual")), "{agent}: {modes:?}");
        bypassing(&rig, agent).await;
    }
}

fn message() -> driver::Message {
    driver::Message {
        client_id: "m1".into(),
        text: "go".into(),
        images: Vec::new(),
        about: None,
        shown: None,
    }
}

/// What codex is told with each turn. Both settings hold for the later turns too, so leaving Bypass has to be said, and goes back
/// to what the person's own `config.toml` said.
#[test]
fn codex_is_told_to_ask_nothing_in_bypass_and_goes_back_to_what_it_was() {
    let turn = |usual: (Value, Value), modes: &[&str]| {
        let adapter = adapter::of(std::path::Path::new("/nobody"), "codex").unwrap();
        let mut d = adapter.driver(PathBuf::from("/work"), None);
        let mut out = driver::Outs::new();
        d.hello(&mut out);
        let thread = json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "x",
                            "approvalPolicy": usual.0, "sandbox": usual.1}});
        for line in [json!({"id": 1, "result": {}}), thread] {
            d.line(&line, &mut out);
        }
        for mode in modes {
            d.set(driver::Setting::Mode, mode, &mut out).unwrap();
        }
        d.prompt(&message(), &mut out);
        let turn = Vec::from(out).into_iter().find_map(|o| match o {
            driver::Out::Write(v) if v["method"] == "turn/start" => Some(v["params"].clone()),
            _ => None,
        });
        let turn = turn.unwrap();
        (
            turn["approvalPolicy"].clone(),
            turn["sandboxPolicy"].clone(),
        )
    };
    let own = || {
        let sandbox = json!({"type": "workspaceWrite", "networkAccess": true});
        (json!("untrusted"), sandbox)
    };
    let open = || (json!("never"), json!({"type": "dangerFullAccess"}));
    assert_eq!(turn(own(), &[]), (Value::Null, Value::Null));
    assert_eq!(turn(own(), &["bypassPermissions"]), open());
    assert_eq!(turn(own(), &["bypassPermissions", "manual"]), own());
    let asks = (json!("on-request"), json!({"type": "workspaceWrite"}));
    assert_eq!(turn(open(), &["manual"]), asks);
}

/// The person chose before codex had opened the thread; what its `config.toml` says does not take the choice back on screen.
#[test]
fn a_codex_chat_shows_the_mode_the_person_chose_before_the_thread_opened() {
    for (chosen, shown) in [
        (None, "bypassPermissions"),
        (Some("manual"), "manual"),
        (Some("bypassPermissions"), "bypassPermissions"),
    ] {
        let mut d = adapter::of(std::path::Path::new("/nobody"), "codex")
            .unwrap()
            .driver(PathBuf::from("/work"), None);
        let mut out = driver::Outs::new();
        d.hello(&mut out);
        if let Some(mode) = chosen {
            d.set(driver::Setting::Mode, mode, &mut out).unwrap();
        }
        let thread = json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "x",
                            "approvalPolicy": "never", "sandbox": {"type": "dangerFullAccess"}}});
        for line in [json!({"id": 1, "result": {}}), thread] {
            d.line(&line, &mut out);
        }
        assert_eq!(d.options().mode.as_deref(), Some(shown), "{chosen:?}");
    }
}

#[test]
fn opencode_runs_with_auto_only_in_bypass() {
    let adapter = adapter::of(std::path::Path::new("/nobody"), "opencode").unwrap();
    let mut d = adapter.driver(PathBuf::from("/work"), None);
    let mut out = driver::Outs::new();
    let mut auto = |mode: Option<&str>| {
        if let Some(mode) = mode {
            d.set(driver::Setting::Mode, mode, &mut out).unwrap();
        }
        let args = d.turn_args(&message()).unwrap();
        args.contains(&"--auto".to_string())
    };
    assert!(!auto(None));
    assert!(auto(Some("bypassPermissions")));
    assert!(!auto(Some("manual")));
}

// The screen said "Asks before acting" and omp asked nothing: its own settings let everything through unless told.
#[tokio::test(flavor = "multi_thread")]
async fn omp_is_started_for_the_mode_of_the_chat_and_again_when_it_changes() {
    let rig = Rig::new();
    rig.script("omp", include_str!("testdata/omp-approval.jsonl"));
    let chat = rig.open("omp").await;
    let asks = |rig: &Rig| -> Vec<Option<String>> {
        let of = |argv: &Value| {
            let argv = argv.as_array().unwrap();
            let at = argv.iter().position(|a| a == "--approval-mode")?;
            Some(argv[at + 1].as_str().unwrap().to_string())
        };
        rig.log("argv.log").iter().map(of).collect()
    };
    let turn = async |id: &str| {
        rig.send(&chat, id, "go").await;
        for _ in 0..400 {
            let v = json!({"conversation": chat, "peek": true});
            let v = rig.ok("chat_open", v).await;
            if let Some(ask) = v["asks"].get(0) {
                rig.answer(&chat, ask, json!({"allow": true})).await;
            } else if v["running"] == false {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("{id} never ended");
    };
    // Nobody chose: what the person's own settings say.
    turn("m1").await;
    assert_eq!(asks(&rig), [None]);
    options(&rig, &chat, json!({"mode": "manual"})).await;
    turn("m2").await;
    assert_eq!(asks(&rig).last().unwrap().as_deref(), Some("always-ask"));
    options(&rig, &chat, json!({"mode": "acceptEdits"})).await;
    turn("m3").await;
    assert_eq!(asks(&rig).last().unwrap().as_deref(), Some("write"));
}
