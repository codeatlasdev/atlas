//! What a new chat of each engine would run, as the engine itself says it for the folder: its own settings, global and
//! of the project, and never a model typed or remembered here.

use serde_json::{Value, json};

use super::tests::Rig;

const FAKE: &str = r#"#!/usr/bin/env node
const fs = require("node:fs");
const has = (f) => fs.existsSync(f);
const project = has(".own");
const say = (v) => console.log(JSON.stringify(v));
const [agent, ...argv] = process.argv.slice(2);
fs.appendFileSync(process.env.PROBES, `${JSON.stringify({ agent, argv, cwd: process.cwd() })}\n`);
if (agent === "opencode") {
  // Its service still loads a folder it has not seen, and lists nothing: seen with 2.0.16.
  const seen = has(".seen");
  fs.writeFileSync(".seen", "");
  if (argv[0] === "models") console.log(seen ? "p/big\np/small" : "");
  else say([{ type: "document", path: "global", info: { model: { providerID: "p", model: "big" }, apiKey: "s" } },
    { type: "directory", path: "x" },
    ...(project ? [{ type: "document", path: "own", info: { model: "p/small" } }] : [])]);
  process.exit(0);
}
if (agent === "omp") say({ type: "ready", protocolVersion: 2 });
require("node:readline").createInterface({ input: process.stdin }).on("line", (l) => {
  const v = JSON.parse(l);
  const ok = (data) => say({ id: v.id, type: "response", command: v.type, success: true, data });
  const row = (id, roles) => ({ provider: "p", id, name: id, roles: roles.map((role) => ({ role, label: role })),
    thinking: ["auto", "off", "low", "high"] });
  if (v.type === "get_state")
    ok({ sessionId: "s", model: { provider: "p", id: project ? "small" : "big" }, thinkingLevel: project ? "low" : "high", thinkingLevels: ["auto", "low", "high"] });
  if (v.type === "get_model_picker") ok({ rows: [row("small", ["smol"]), row("big", ["default", "slow"])], recent: 0, total: 2 });
  if (v.type === "get_available_models")
    ok({ models: ["big", "other", "small"].map((id) => ({ provider: "p", id, name: id, thinking: { efforts: ["low", "high"] } })) });
  const control = (response) => say({ type: "control_response", response: { subtype: "success", request_id: v.request_id, response } });
  if (v.request?.subtype === "initialize")
    control({ commands: [], account: { email: "a@b.c", tokenSource: "x" }, current_permission_mode: "default",
      models: [{ value: "default", resolvedModel: "claude-big", displayName: "Default" }, { value: "small", resolvedModel: "claude-small", displayName: "Small" }] });
  if (v.request?.subtype === "get_settings") control({ applied: { model: project ? "claude-small" : "claude-big", effort: project ? "low" : null } });
  const result = (r) => say({ id: v.id, result: r });
  if (v.method === "initialize") result({});
  if (v.method === "config/read") result({ config: { model: project ? "gpt-small" : null, model_reasoning_effort: project ? "low" : null } });
  if (v.method === "model/list")
    result({ data: [{ model: "gpt-big", displayName: "Big", isDefault: true, defaultReasoningEffort: "medium", supportedReasoningEfforts: [] },
      { model: "gpt-small", displayName: "Small", isDefault: false, defaultReasoningEffort: "high", supportedReasoningEfforts: [] }] });
});
"#;

/// The engines with a chat of their own, in the adapters' order: claude, omp, codex, opencode.
fn agents() -> Vec<&'static str> {
    super::super::adapter::ALL
        .iter()
        .map(|a| a.agent())
        .collect()
}

fn rig() -> Rig {
    let rig = Rig::new();
    let root = rig.path("");
    std::fs::write(root.join("fake.cjs"), FAKE).unwrap();
    for agent in agents() {
        let at = root.display();
        let run =
            format!("#!/bin/sh\nPROBES={at}/probes.log exec node {at}/fake.cjs {agent} \"$@\"\n");
        std::fs::write(root.join(agent), run).unwrap();
    }
    std::fs::write(rig.path("work/.own"), "").unwrap();
    rig
}

/// Every engine's answer to `chat_models` for `cwd`, once all have come.
async fn answers(rig: &Rig, cwd: Option<&str>) -> Value {
    let args = json!({"cwd": cwd.map(|c| rig.path(c))});
    for _ in 0..400 {
        let v = rig.ok("chat_models", args.clone()).await;
        let mut engines = agents().into_iter().map(|a| &v["engines"][a]);
        if engines.all(|e| e["status"] == "ok" && e.get("refreshing").is_none()) {
            return v["engines"].clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no answer: {:#}", rig.ok("chat_models", args).await);
}

fn defaults(v: &Value) -> Vec<(Value, Value)> {
    let of = |a: &str, key: &str| v[a]["default"][key].clone();
    let all = agents().into_iter();
    all.map(|a| (of(a, "model"), of(a, "effort"))).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn each_engine_says_the_model_it_would_run_here_from_its_own_settings() {
    let rig = rig();
    let anywhere = defaults(&answers(&rig, None).await);
    assert_eq!(
        json!(anywhere),
        json!([
            ["claude-big", null],
            ["p/big", "high"],
            ["gpt-big", "medium"],
            ["p/big", null]
        ])
    );
    // The project's settings are over the person's.
    let here = answers(&rig, Some("work")).await;
    assert_eq!(
        json!(defaults(&here)),
        json!([
            ["claude-small", "low"],
            ["p/small", "low"],
            ["gpt-small", "low"],
            ["p/small", null]
        ])
    );
    // And do not become everybody's.
    assert_eq!(defaults(&answers(&rig, None).await), anywhere);
    let other = answers(&rig, Some("home")).await;
    assert_eq!(defaults(&other), anywhere);
    assert!(!here.to_string().contains("apiKey"));
}

#[tokio::test(flavor = "multi_thread")]
async fn omps_models_come_in_its_pickers_order_with_their_roles_and_efforts() {
    let rig = rig();
    let omp = answers(&rig, None).await["omp"].clone();
    let models: Vec<Value> = omp["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| json!([m["id"], m["roles"], m["efforts"]]))
        .collect();
    assert_eq!(
        json!(models),
        json!([
            ["p/small", ["smol"], ["auto", "off", "low", "high"]],
            ["p/big", ["default", "slow"], ["auto", "off", "low", "high"]],
            ["p/other", null, ["low", "high"]]
        ])
    );
}

// A probe is nobody's wish: it must not run what a folder carries, nor the person's hooks, nor start a conversation.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_is_not_trusted_is_not_asked_in_and_a_probe_runs_no_hook() {
    let rig = rig();
    let servers = json!({"mcpServers": {"x": {"command": "x"}}});
    std::fs::write(rig.path("work/.mcp.json"), servers.to_string()).unwrap();
    let here = answers(&rig, Some("work")).await;
    assert_eq!(here["claude"]["default"]["model"], "claude-big", "{here}");
    assert_eq!(here["claude"]["untrusted"], true, "{here}");
    let work = std::fs::canonicalize(rig.path("work")).unwrap();
    for probe in rig.log("probes.log") {
        if probe["agent"] == "claude" {
            assert_ne!(probe["cwd"], json!(work), "{probe}");
            assert!(
                probe["argv"].to_string().contains("disableAllHooks"),
                "{probe}"
            );
        }
    }
}

// The phone asks for no list of its own: the chat it opens says what it runs before the engine does.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_chat_opens_saying_what_it_runs_and_what_else_it_could() {
    let rig = rig();
    answers(&rig, Some("work")).await;
    let open = json!({"agent": "omp", "cwd": rig.path("work")});
    let options = rig.ok("chat_open", open).await["options"].clone();
    assert_eq!(
        json!([options["model"], options["effort"]]),
        json!(["p/small", "low"]),
        "{options}"
    );
    assert_eq!(options["models"].as_array().unwrap().len(), 3);
}

// omp and opencode name a model by its id: "Claude Opus 5 6", "anthropic/claude-opus-5-6".
#[test]
fn a_model_named_by_its_id_gets_the_name_people_use() {
    let named = |id: &str, said: &str| super::super::driver::model_label(id, said);
    assert_eq!(
        named("r/cc/claude-opus-5-6", "Claude Opus 5 6"),
        "Claude Opus 5.6"
    );
    assert_eq!(
        named("anthropic/claude-haiku-4-5-20251001", "x"),
        "Claude Haiku 4.5"
    );
    assert_eq!(named("kr/claude-sonnet-4.6", "x"), "Claude Sonnet 4.6");
    assert_eq!(named("a/claude-fable-5", "x"), "Claude Fable 5");
    for other in [
        "a/claude-fable-5-2-fast",
        "a/gpt-6",
        "a/claude",
        "a/claude-opus",
    ] {
        assert_eq!(named(other, "as said"), "as said", "{other}");
    }
}

// A claude from before `get_settings` said nothing to it: its models came after the whole wait for an answer.
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_does_not_know_the_last_question_still_says_its_models_soon() {
    let rig = rig();
    let old = FAKE.replace(r#"v.request?.subtype === "get_settings""#, "false");
    assert_ne!(old, FAKE);
    std::fs::write(rig.path("fake.cjs"), old).unwrap();
    let asked = std::time::Instant::now();
    let claude = answers(&rig, None).await["claude"].clone();
    assert!(asked.elapsed() < std::time::Duration::from_secs(8));
    assert_eq!(claude["default"]["model"], Value::Null, "{claude}");
    assert_eq!(claude["models"].as_array().unwrap().len(), 2);
}
