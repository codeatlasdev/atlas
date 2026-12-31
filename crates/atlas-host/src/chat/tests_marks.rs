//! What a message marks with `@`: another conversation, what is not committed, an MCP server. The servers are what claude
//! 2.1.358 and codex 0.179.0 really answered (`testdata/servers.json`, recorded 2026-12-30, tools cut to three).

use super::driver::Out;
use super::tests::tests_sessions::engine_file;
use super::tests::{APPROVAL, QUESTION, Rig};
use super::*;
use serde_json::json;

const TALK: &str = ".codex/sessions/2026/12/30/rollout-01a2c9b5-aa55-7e51-b256-86eede6f7650.jsonl";
const TALK_ID: &str = "01a2c9b5-aa55-7e51-b256-86eede6f7650";

/// What claude was given for the message `text`: its text blocks.
async fn given(rig: &Rig, text: &str) -> Vec<String> {
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", text).await;
    rig.ask(&chat).await;
    let thread = rig.thread(&chat).await;
    let shown = thread.iter().find(|l| l["prompt"].is_object()).unwrap();
    assert_eq!(
        shown["prompt"]["text"], text,
        "the thread has the person's words"
    );
    let sent = rig.log("in.log");
    let frame = sent.iter().rfind(|f| f["type"] == "user").unwrap();
    let blocks = frame["message"]["content"].as_array().unwrap();
    blocks
        .iter()
        .map(|b| b["text"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn another_conversation_is_pointed_at_by_the_mark_its_list_gives_and_the_engine_gets_its_words()
 {
    let rig = Rig::new();
    let said = ["Corrigir o total do carrinho (já!)", "use /bun and $5"];
    engine_file(&rig, "codex", TALK, TALK_ID, &rig.path("work"), &said);
    let list = rig.ok("chat_sessions", json!({})).await;
    let mark = list["sessions"][0]["mark"].as_str().unwrap().to_string();
    assert_eq!(mark, "@session:corrigir-o-total-do-carrinho-já-de6f7650");

    let text = format!("Go on from ({mark}), then look at @changes.");
    let blocks = given(&rig, &text).await;
    assert_eq!(blocks[0], text);
    let about = &blocks[1];
    assert!(about.contains(&format!(
        "{mark}: another conversation of the user, with codex in "
    )));
    // As it was said: nothing in it is a command or a skill of this engine.
    assert!(
        about.contains("User: use /bun and $5\n</conversation>"),
        "{about}"
    );
    assert!(about.contains("@changes: what is not committed in this folder."));
    assert_eq!(blocks.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_is_pointed_at_too_and_one_that_is_gone_is_said_to_be_gone() {
    let rig = Rig::new();
    rig.script("claude", QUESTION);
    let other = rig.open("claude").await;
    rig.send(&other, "o1", "Which currency?").await;
    rig.ask(&other).await;
    let list = rig.ok("chat_sessions", json!({})).await;
    let mark = list["sessions"][0]["mark"].as_str().unwrap().to_string();
    assert!(mark.ends_with(&other[other.len() - 8..]), "{mark}");
    // Its turn still runs: it is read without waiting for it.
    let blocks = given(&rig, &format!("see {mark} and @session:gone-12345678")).await;
    assert!(blocks[1].contains("User: Which currency?"), "{}", blocks[1]);
    assert!(
        blocks[1].contains("@session:gone-12345678: a conversation that is not on this computer")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_conversation_gives_its_newest_words_and_says_that_the_rest_is_left_out() {
    let rig = Rig::new();
    let long: Vec<String> = (0..40)
        .map(|i| format!("step {i} {}", "x".repeat(1000)))
        .collect();
    let said: Vec<&str> = long.iter().map(String::as_str).collect();
    engine_file(&rig, "codex", TALK, TALK_ID, &rig.path("work"), &said);
    let blocks = given(&rig, "go on from @session:de6f7650").await;
    let about = &blocks[1];
    assert!(about.len() < 25_000, "{}", about.len());
    assert!(about.contains("step 39 ") && !about.contains("step 0 "));
    assert!(about.contains("Its beginning is left out."));
}

#[tokio::test(flavor = "multi_thread")]
async fn words_with_no_mark_are_given_alone() {
    let rig = Rig::new();
    let blocks = given(&rig, "mail me@changes.dev about @src/cart.ts and @mcp:").await;
    assert_eq!(blocks.len(), 1);
}

fn driver_of(agent: &str) -> Box<dyn driver::Driver> {
    let adapter = adapter::of(std::path::Path::new("/nobody"), agent).unwrap();
    adapter.driver(PathBuf::from("/work"), None)
}

fn servers(d: &dyn driver::Driver) -> Vec<String> {
    let all = json!(d.options().servers);
    let all = all.as_array().unwrap();
    all.iter()
        .map(|s| {
            let (name, state) = (s["name"].as_str().unwrap(), s["state"].as_str().unwrap());
            let why = s["why"].as_str().map(|w| &w[..18.min(w.len())]);
            format!("{name} {state} {} {}", s["tools"], why.unwrap_or("-"))
        })
        .collect()
}

fn written(out: &driver::Outs, is: impl Fn(&Value) -> bool) -> Option<Value> {
    out.iter().rev().find_map(|o| match o {
        Out::Write(v) if is(v) => Some(v.clone()),
        _ => None,
    })
}

#[test]
fn an_engine_says_its_servers_and_how_each_stands() {
    let said: Value = serde_json::from_str(include_str!("testdata/servers.json")).unwrap();
    let mut out = driver::Outs::new();
    let mut claude = driver_of("claude");
    claude.hello(&mut out);
    let asks = |f: &Value| f["request"]["subtype"] == "mcp_status";
    let asked = written(&out, asks).unwrap();
    claude.line(
        &json!({"type": "control_response", "response": {"subtype": "success",
                "request_id": asked["request_id"], "response": {"mcpServers": said["claude"]}}}),
        &mut out,
    );
    assert_eq!(
        servers(claude.as_ref()),
        [
            "plugin:figma:figma starting null -",
            "plugin:codeatlas-ui:codeatlas-ui starting null -",
            "atlas on 3 -",
            "ai-memory failed null Connection closed",
        ]
    );
    // Somebody looks while two are starting: it is asked again, and a turn's own shorter list takes nothing away.
    out.clear();
    claude.look_again(&mut out);
    assert!(written(&out, asks).is_some());
    claude.line(
        &json!({"type": "system", "subtype": "init", "session_id": "s", "mcp_servers": said["claude_init"]}),
        &mut out,
    );
    assert_eq!(
        servers(claude.as_ref())[..3],
        [
            "plugin:figma:figma sign_in null -",
            "plugin:codeatlas-ui:codeatlas-ui starting null -",
            "atlas on 3 -",
        ]
    );

    let mut codex = driver_of("codex");
    out.clear();
    codex.hello(&mut out);
    codex.line(&json!({"id": 1, "result": {}}), &mut out);
    codex.line(
        &json!({"id": 2, "result": {"thread": {"id": "th1"}}}),
        &mut out,
    );
    let asked = written(&out, |f| f["method"] == "mcpServerStatus/list").unwrap();
    codex.line(
        &json!({"id": asked["id"], "result": said["codex"]}),
        &mut out,
    );
    let listed = servers(codex.as_ref());
    assert_eq!(listed[0], "ac failed null MCP startup failed");
    assert_eq!(listed[1..3], ["ai-memory on 3 -", "atlas on 3 -"]);
    let told = json!({"name": "ai-memory", "status": "failed", "error": null,
                      "failureReason": "reauthenticationRequired"});
    for p in said["codex_told"].as_array().unwrap().iter().chain([&told]) {
        codex.line(
            &json!({"method": "mcpServer/startupStatus/updated", "params": p}),
            &mut out,
        );
    }
    assert_eq!(
        servers(codex.as_ref())[1..3],
        ["ai-memory sign_in null -", "atlas on 3 -"]
    );
}

// omp says none over its protocol: the files it is configured by have the names, and no state is made up.
#[tokio::test]
async fn an_engine_that_says_no_servers_is_read_from_its_files() {
    let rig = Rig::new();
    let write = |path: &str, text: &str| {
        let file = rig.path(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    write(
        "home/.omp/agent/mcp.json",
        r#"{"mcpServers": {"memory": {"url": "x"}, "old": {"enabled": false}}}"#,
    );
    write(
        "work/.mcp.json",
        r#"{"mcpServers": {"shop": {"command": "x"}}}"#,
    );
    let chat = rig.open("omp").await;
    let v = rig.ok("chat_commands", json!({"conversation": chat})).await;
    assert_eq!(v["servers"], json!([{"name": "memory"}, {"name": "shop"}]));
}
