//! `chat_commands` over what claude 2.1.358, omp 19.9.0 and codex 0.179.0 really said of themselves (`testdata/menu.json`,
//! recorded 2026-12-30: a few of each kind, paths and long descriptions cut).

use super::driver::Out;
use super::*;
use crate::chat::menu;

fn said(engine: &str) -> Value {
    let all: Value = serde_json::from_str(include_str!("testdata/menu.json")).unwrap();
    all[engine].clone()
}

fn driver_of(agent: &str) -> Box<dyn driver::Driver> {
    let adapter = adapter::of(std::path::Path::new("/nobody"), agent).unwrap();
    adapter.driver(PathBuf::from("/work"), None)
}

fn written(out: &driver::Outs) -> Vec<Value> {
    out.iter()
        .filter_map(|o| match o {
            Out::Write(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

/// The rows of `d`, as a client gets them: `name kind from run hint`.
fn rows(d: &dyn driver::Driver) -> Vec<String> {
    let list = json!(d.options().commands);
    let word = |v: &Value| v.as_str().unwrap_or("-").to_string();
    list.as_array()
        .unwrap()
        .iter()
        .map(|c| {
            ["name", "kind", "from", "run", "hint"]
                .map(|k| word(&c[k]))
                .join(" | ")
        })
        .collect()
}

/// codex up to its thread, with its skills told.
fn codex() -> Box<dyn driver::Driver> {
    let mut d = driver_of("codex");
    let mut out = driver::Outs::new();
    d.hello(&mut out);
    d.line(&json!({"id": 1, "result": {}}), &mut out);
    d.line(
        &json!({"id": 2, "result": {"thread": {"id": "th1"}}}),
        &mut out,
    );
    let asked = written(&out);
    let skills = asked.iter().find(|f| f["method"] == "skills/list").unwrap();
    assert_eq!(skills["params"]["cwds"], json!(["/work"]));
    d.line(
        &json!({"id": skills["id"], "result": said("codex")}),
        &mut out,
    );
    d
}

fn message(text: &str) -> driver::Message {
    driver::Message {
        client_id: "m1".into(),
        text: text.into(),
        images: Vec::new(),
        about: None,
        shown: None,
    }
}

// One shape for all: a skill has the same name in every engine, and what each wants to be sent is in `run`.
#[test]
fn every_engine_says_its_whole_menu_in_one_shape() {
    let mut claude = driver_of("claude");
    let mut out = driver::Outs::new();
    claude.line(
        &json!({"type": "system", "subtype": "commands_changed", "commands": said("claude")}),
        &mut out,
    );
    assert!(out.contains(&Out::Options));
    assert_eq!(
        rows(claude.as_ref()),
        [
            "compact | command | - | - | <optional custom summarization instructions>",
            "clear | command | - | - | [name]",
            "code-review | command | - | - | [low|medium|high|xhigh|max] [--fix] [--comment] [<pr#>|<branch>|<path>] [--include-nits] [--include-pre-existing] [--stack] [--max-findings <n>|all]",
            "doctor | command | - | - | [prompt-audit [<path>]]",
            "atlas | skill | yours | - | -",
            "real-tests | skill | project | - | -",
            "figma:figma-use | skill | figma | - | -",
            "atlas:diagnose | prompt | atlas | /mcp__atlas__diagnose | -",
        ]
    );
    let review = json!(claude.options().commands[2]);
    assert_eq!(
        review["description"],
        "Review the current diff or a PR for bugs"
    );
    assert_eq!(review["aliases"], json!(["review"]));

    let mut omp = driver_of("omp");
    omp.line(
        &json!({"type": "available_commands_update", "commands": said("omp")}),
        &mut out,
    );
    assert_eq!(
        rows(omp.as_ref()),
        [
            "compact | command | - | - | [remote|snapcompact|handoff|shake|smolscan|soft] [focus]",
            "model | command | - | - | [model]",
            "mcp | command | - | - | <subcommand>",
            "bun | skill | - | /skill:bun | -",
            "green | command | yours | - | -",
            "init | command | yours | - | -",
            "atlas:diagnose | prompt | atlas | - | -",
        ]
    );
    let mcp = json!(omp.options().commands[2]);
    let add = &mcp["subs"][0];
    assert_eq!(add["name"], "add");
    assert!(add["hint"].as_str().unwrap().starts_with("<name>"), "{add}");
    assert_eq!(json!(omp.options().commands[3])["midway"], true);

    assert_eq!(
        rows(codex().as_ref()),
        [
            "compact | command | - | - | -",
            "review | command | - | - | [instructions]",
            "real-tests | skill | project | $real-tests | -",
            "bun | skill | yours | $bun | -",
            "documents:documents | skill | documents | $documents:documents | -",
            "skill-creator | skill | - | $skill-creator | -",
        ]
    );
}

// As text codex's model would read "/compact" as words. A skill named in a message goes with its file, as codex's own
// client sends it.
#[test]
fn codex_gets_its_commands_as_requests_and_its_skills_with_their_file() {
    let sent = |text: &str| {
        let mut out = driver::Outs::new();
        codex().prompt(&message(text), &mut out);
        let frame = written(&out).pop().unwrap();
        (
            frame["method"].as_str().unwrap().to_string(),
            frame["params"].clone(),
        )
    };
    let thread = |more: Value| {
        let mut all = json!({"threadId": "th1"});
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    assert_eq!(
        sent("/compact"),
        ("thread/compact/start".into(), thread(json!({})))
    );
    let (method, params) = sent("/review");
    assert_eq!(method, "review/start");
    assert_eq!(
        params,
        thread(json!({"target": {"type": "uncommittedChanges"}}))
    );
    let (_, params) = sent("/review only the cart");
    assert_eq!(
        params["target"],
        json!({"type": "custom", "instructions": "only the cart"})
    );
    let (method, params) = sent("use /bun, then /nothing and /bun");
    assert_eq!(
        params["input"][0]["text"],
        "use $bun, then /nothing and $bun"
    );
    assert_eq!(method, "turn/start");
    let skills: Vec<_> = params["input"].as_array().unwrap().iter().skip(1).collect();
    assert_eq!(
        skills,
        [&json!({"type": "skill", "name": "bun", "path": "/home/ana/skills/bun/SKILL.md"})]
    );
}

// The same words in every engine: each gets its own, and what is no command of the engine stays as it was written.
#[test]
fn what_a_person_writes_is_what_each_engine_takes() {
    let omp = menu::of_omp(&said("omp"));
    let claude = menu::of_claude(&said("claude"));
    for (list, wrote, takes) in [
        (&omp, "/bun lock it", "/skill:bun lock it"),
        (
            &omp,
            "first (see /etc/hosts) then /bun.",
            "first (see /etc/hosts) then /skill:bun.",
        ),
        (&omp, "/compact now", "/compact now"),
        (&omp, "about /green and /bunny", "about /green and /bunny"),
        (&claude, "/atlas:diagnose web", "/mcp__atlas__diagnose web"),
        (&claude, "why /atlas:diagnose", "why /atlas:diagnose"),
    ] {
        assert_eq!(menu::spoken(wrote, list), takes);
    }
}

// A compaction names its turn only when it starts: Stop has to reach it, and its end ends the turn of the message.
#[test]
fn a_compaction_of_codex_is_a_turn_that_can_be_stopped() {
    let mut d = codex();
    let mut out = driver::Outs::new();
    d.prompt(&message("/compact"), &mut out);
    let id = written(&out)[0]["id"].clone();
    let mut out = driver::Outs::new();
    d.line(&json!({"id": id, "result": {}}), &mut out);
    assert_eq!(out.pop_front(), Some(Out::Read("m1".into())));
    d.line(
        &json!({"method": "turn/started", "params": {"threadId": "th1", "turn": {"id": "t9"}}}),
        &mut out,
    );
    d.interrupt(&mut out);
    assert_eq!(written(&out)[0]["params"]["turnId"], "t9");
    d.line(
        &json!({"method": "turn/completed", "params": {"turn": {"id": "t9", "status": "interrupted"}}}),
        &mut out,
    );
    assert_eq!(out.pop_back(), Some(Out::Turn(driver::Outcome::Stopped)));
}

// The list is in no line of the thread, only its mark: with a hundred commands every change of a pill wrote 60 KB.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_says_its_menu_when_asked_and_only_marks_it_in_its_options() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    let ask = json!({"conversation": chat});
    let before = rig.ok("chat_commands", ask.clone()).await;
    assert_eq!(
        (&before["agent"], &before["here"]),
        (&json!("claude"), &json!(false))
    );
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    let after = rig.ok("chat_commands", ask).await;
    assert_eq!(after["here"], true);
    assert_eq!(after["commands"][0]["name"], "compact");
    let view = rig
        .ok("chat_open", json!({"conversation": chat, "peek": true}))
        .await;
    assert!(view["options"]["menu"].is_string(), "{}", view["options"]);
    for line in rig.thread(&chat).await {
        assert!(!line.to_string().contains("\"commands\""), "{line}");
    }
}

/// `chat_commands` as the app reads it, for its own tests and pictures: `UPDATE_FIXTURES=1` writes it again.
#[test]
fn the_apps_fixture_is_what_hostd_answers() {
    let of = |agent: &str, commands: Vec<menu::CommandInfo>| json!({"agent": agent, "here": true, "commands": commands});
    let real = json!({
        "claude": of("claude", menu::of_claude(&said("claude"))),
        "omp": of("omp", menu::of_omp(&said("omp"))),
        "codex": of("codex", menu::of_codex(&said("codex"))),
    });
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/desktop/src/lib/__fixtures__/chat-commands.json");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(&real).unwrap() + "\n").unwrap();
    }
    let kept: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(kept, real, "stale fixture: run with UPDATE_FIXTURES=1");
}

// `/usage` ran and the chat showed nothing: what omp 19.9.0 and claude 2.1.358 really print for a command of their own
// (`testdata/printed.json`, recorded 2026-12-30) is shown, before the turn ends and as nobody's words.
#[test]
fn what_a_command_of_the_engine_prints_is_shown_and_is_not_a_message() {
    let all: Value = serde_json::from_str(include_str!("testdata/printed.json")).unwrap();
    for (agent, first) in [("claude", "Estimated cost:"), ("omp", "ai-memory | http")] {
        let mut d = driver_of(agent);
        let mut out = driver::Outs::new();
        d.line(&json!({"type": "ready"}), &mut out);
        d.prompt(&message("/usage"), &mut out);
        out.clear();
        for line in all[agent].as_array().unwrap() {
            d.line(line, &mut out);
        }
        let events = json!(
            out.iter()
                .filter_map(|o| match o {
                    Out::Event(e) => Some(json!(e)),
                    Out::Turn(end) => Some(json!(format!("{end:?}"))),
                    _ => None,
                })
                .collect::<Vec<_>>()
        );
        assert_eq!(events[0]["code"], "command_output", "{agent}: {events}");
        let text = events[0]["params"]["text"].as_str().unwrap();
        assert!(text.starts_with(first), "{agent}: {text}");
        assert_eq!(events[1], "Done", "{agent}: {events}");
        assert!(!events.to_string().contains("\"message\""), "{events}");
    }
}

// The same frame is how claude says why a turn failed: that is said once, as the failure.
#[test]
fn what_claude_writes_of_a_failure_is_not_shown_as_a_commands_output() {
    let mut claude = driver_of("claude");
    let mut out = driver::Outs::new();
    let words = "API Error: 500";
    let said = json!({"type": "assistant", "parent_tool_use_id": null, "message":
        {"model": "<synthetic>", "content": [{"type": "text", "text": words}]}});
    claude.line(&said, &mut out);
    claude.line(
        &json!({"type": "result", "is_error": true, "result": words}),
        &mut out,
    );
    assert!(out.contains(&Out::Turn(driver::Outcome::Failed(words.into()))));
    assert!(!out.iter().any(|o| matches!(o, Out::Event(_))), "{out:?}");
}
