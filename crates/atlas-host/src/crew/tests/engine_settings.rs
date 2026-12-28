//! Per-crewmate engine settings (#1064): the thinking level and model of a crewmate reach the session every turn runs in,
//! the resumed one included, and `crewmate_list` says what a crewmate runs at.
//!
//! The dogfood (#923 request 9) found that an omp session keeps the level it was created with: neither a config overlay nor
//! `--thinking` changed the level of a crewmate that resumes. So hostd tells the live session (`set_thinking_level` before the
//! prompt) every turn. These tests run the real engine modules against fakes that record their argv and the RPC they were
//! spoken to in, and against the real omp (`engines-real.yml`) that must answer a request at the level that was set.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use super::permissions::{Rig, rig};
use super::secrets::task;
use crate::crew::engine::tests::claude_settings_tests::{FakeApi, STUB, installed};
use crate::crew::engine::{Exec, ToolEvent, TurnCancel, TurnCtx, TurnResult, run_turn};
use crate::crew::store::{CrewmateSession, EngineConfig, EngineSettings};

const FAKE_OMP: &str = include_str!("fake_omp_settings.mjs");

fn omp(f: impl FnOnce(&mut EngineConfig)) -> EngineConfig {
    let mut e = EngineConfig {
        kind: "omp".into(),
        provider: None,
        base_url: None,
        model: None,
        settings: EngineSettings::default(),
    };
    f(&mut e);
    e
}

/// One turn of `engine` in `session`, as the runner starts it (`runner::conversation`): the real module, through hostd's own
/// endpoint. `notes` collects what the engine told the task.
async fn turn(
    rig: &Rig,
    dir: &Path,
    engine: &EngineConfig,
    session: CrewmateSession,
    env: &BTreeMap<String, String>,
    notes: &Mutex<Vec<String>>,
) -> Result<TurnResult, String> {
    let crewmate_dir = dir.join("crewmate");
    std::fs::create_dir_all(&crewmate_dir).unwrap();
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&rig.dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .trim()
            .to_string()
    };
    let (port, token) = (
        get("ATLAS_HOOK_PORT").parse::<u16>().unwrap(),
        get("ATLAS_HOOK_TOKEN"),
    );
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = format!("t{}", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let pane = task(rig, &id, |_| {}).await;
    let sink = |ev: ToolEvent<'_>| {
        if let ToolEvent::Note(n) = ev {
            notes.lock().unwrap().push(n.to_string());
        }
    };
    run_turn(TurnCtx {
        engine,
        session,
        prompt: "go",
        crewmate_dir: &crewmate_dir,
        crewmate_id: &rig.id,
        hook_port: port,
        hook_token: &token,
        pane_key: &pane,
        gate_nonce: "",
        extra_env: env,
        work_dir: rig.work.to_str().unwrap(),
        tools: Some(&sink),
        mcp: &[],
        health: None,
        cancel: &TurnCancel::new(),
        exec: &Exec::local(),
        text: None,
        agui_dir: None,
        standing: "",
    })
    .await
}

/// What a fake engine recorded, one JSON per line.
fn recorded(log: &Path) -> Vec<Value> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// The commands omp was sent in the turn that started with the `n`th argv line, by type.
fn commands_of_turn(log: &[Value], n: usize) -> Vec<String> {
    let mut seen = 0;
    let mut out = vec![];
    for l in log {
        if l.get("argv").is_some() {
            seen += 1;
        } else if seen == n + 1 {
            out.push(l["cmd"]["type"].as_str().unwrap().to_string());
        }
    }
    out
}

fn have_node() -> bool {
    installed("node") || {
        eprintln!("SKIP: node is not installed, the fake omp cannot run");
        false
    }
}

/// A rig whose `omp` is the fake of this file; its log is in the returned directory.
async fn fake_omp_rig(
    max_level: Option<&str>,
) -> (
    Rig,
    tempfile::TempDir,
    PathBuf,
    BTreeMap<String, String>,
    tokio::sync::MutexGuard<'static, ()>,
) {
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("fake_omp_settings.mjs");
    std::fs::write(&script, FAKE_OMP).unwrap();
    let bin = fake_agent(
        tmp.path(),
        "omp",
        &format!("exec node '{}' \"$@\"", script.display()),
    );
    let lock = lock_agent_bin().await;
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("omp".into(), bin.to_string_lossy().into_owned())));
    let rig = rig("omp", "bypass").await;
    let log = tmp.path().join("omp.log");
    let mut env = BTreeMap::from([(
        "FAKE_OMP_LOG".to_string(),
        log.to_string_lossy().into_owned(),
    )]);
    if let Some(m) = max_level {
        env.insert("FAKE_OMP_MAX".into(), m.into());
    }
    (rig, tmp, log, env, lock)
}

// The dogfood case: a session that was created at one level, resumed with another level set. The fake keeps the level in the
// session as omp does and lets it beat the flag; only the RPC command changes it. The reply says the level the prompt ran at.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_omp_session_runs_at_the_level_set_now_and_an_unset_level_leaves_it_alone() {
    if !have_node() {
        return;
    }
    let (rig, tmp, log, env, _lock) = fake_omp_rig(None).await;
    let notes = Mutex::new(vec![]);

    // A new session: created at the level of the setting.
    let low = omp(|e| e.settings.thinking = Some("low".into()));
    let first = turn(
        &rig,
        tmp.path(),
        &low,
        CrewmateSession::default(),
        &env,
        &notes,
    )
    .await
    .unwrap();
    assert_eq!(first.reply, "ran at low on anthropic/claude-sonnet-4-5");
    assert!(first.session.session_file.is_some(), "the session is kept");

    // The owner raises it; the next turn resumes that session.
    let high = omp(|e| e.settings.thinking = Some("high".into()));
    let second = turn(&rig, tmp.path(), &high, first.session, &env, &notes)
        .await
        .unwrap();
    assert_eq!(second.reply, "ran at high on anthropic/claude-sonnet-4-5");

    // Set to nothing: the session keeps what it has (no command is sent).
    let none = omp(|_| {});
    let third = turn(&rig, tmp.path(), &none, second.session, &env, &notes)
        .await
        .unwrap();
    assert_eq!(third.reply, "ran at high on anthropic/claude-sonnet-4-5");

    let log = recorded(&log);
    let argv = |n: usize| -> Vec<String> {
        log.iter()
            .filter_map(|l| l["argv"].as_array())
            .nth(n)
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        argv(0).contains(&"--thinking=low".to_string()),
        "{:?}",
        argv(0)
    );
    assert!(!argv(0).iter().any(|a| a == "--resume"));
    assert!(argv(1).contains(&"--thinking=high".to_string()));
    assert!(argv(1).iter().any(|a| a == "--resume"), "{:?}", argv(1));
    assert!(!argv(2).iter().any(|a| a.starts_with("--thinking")));
    // The level is sent before the prompt on a resumed session, and not at all when nothing is set.
    assert_eq!(
        commands_of_turn(&log, 1),
        [
            "set_thinking_level",
            "prompt",
            "set_subagent_subscription",
            "get_state"
        ]
    );
    assert_eq!(
        commands_of_turn(&log, 2),
        ["prompt", "set_subagent_subscription", "get_state"]
    );
    // What omp reports it ran at comes back with the turn (`crewmate_list`'s `observed`).
    assert_eq!(second.observed.unwrap().thinking.as_deref(), Some("high"));
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_level_the_model_does_not_take_is_said_in_the_task_and_the_observed_level_is_the_clamped_one()
 {
    if !have_node() {
        return;
    }
    let (rig, tmp, _log, env, _lock) = fake_omp_rig(Some("high")).await;
    let notes = Mutex::new(vec![]);
    let engine = omp(|e| e.settings.thinking = Some("xhigh".into()));
    let out = turn(
        &rig,
        tmp.path(),
        &engine,
        CrewmateSession::default(),
        &env,
        &notes,
    )
    .await
    .unwrap();
    assert!(out.reply.starts_with("ran at high"), "{}", out.reply);
    assert_eq!(out.observed.unwrap().thinking.as_deref(), Some("high"));
    let notes = notes.into_inner().unwrap();
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].contains("'high'") && notes[0].contains("'xhigh'"),
        "{notes:?}"
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_and_the_model_roles_of_a_crewmate_reach_a_resumed_omp_too() {
    if !have_node() {
        return;
    }
    let (rig, tmp, log, env, _lock) = fake_omp_rig(None).await;
    let notes = Mutex::new(vec![]);
    let first = turn(
        &rig,
        tmp.path(),
        &omp(|_| {}),
        CrewmateSession::default(),
        &env,
        &notes,
    )
    .await
    .unwrap();
    let engine = omp(|e| {
        e.model = Some("openrouter/anthropic/claude-haiku-4-5".into());
        e.settings
            .model_roles
            .insert("smol".into(), "openrouter/qwen".into());
        e.settings.compaction_threshold_tokens = Some(70_000);
    });
    let second = turn(&rig, tmp.path(), &engine, first.session, &env, &notes)
        .await
        .unwrap();
    assert_eq!(
        second.reply,
        "ran at medium on openrouter/anthropic/claude-haiku-4-5"
    );
    let log = recorded(&log);
    let argv: Vec<String> = log
        .iter()
        .filter_map(|l| l["argv"].as_array())
        .nth(1)
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_string())
        .collect();
    for want in [
        "--model=openrouter/anthropic/claude-haiku-4-5",
        "--smol=openrouter/qwen",
    ] {
        assert!(argv.iter().any(|a| a == want), "{want} in {argv:?}");
    }
    // The threshold is a `--config` overlay of its own, beside hostd's.
    let overlay = argv
        .iter()
        .find(|a| a.ends_with("omp-compaction.yml"))
        .unwrap_or_else(|| panic!("no compaction overlay in {argv:?}"));
    assert_eq!(
        std::fs::read_to_string(overlay).unwrap(),
        "compaction:\n  thresholdTokens: 70000\n"
    );
    assert_eq!(
        commands_of_turn(&log, 1),
        [
            "set_model",
            "prompt",
            "set_subagent_subscription",
            "get_state"
        ]
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
}

/// A local turn of a fake `kind` engine whose script is `body`.
async fn fake_turn(
    kind: &str,
    body: &str,
    engine: &EngineConfig,
    session: CrewmateSession,
) -> Result<TurnResult, String> {
    let tmp = tempfile::tempdir().unwrap();
    let bin = fake_agent(tmp.path(), kind, body);
    let _lock = lock_agent_bin().await;
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some((kind.into(), bin.to_string_lossy().into_owned())));
    let crewmate_dir = tmp.path().join("crewmate");
    std::fs::create_dir_all(&crewmate_dir).unwrap();
    let env = BTreeMap::new();
    let out = run_turn(TurnCtx {
        engine,
        session,
        prompt: "go",
        crewmate_dir: &crewmate_dir,
        crewmate_id: "c1",
        hook_port: 1,
        hook_token: "t",
        pane_key: "crew:c1:t1",
        gate_nonce: "",
        extra_env: &env,
        work_dir: tmp.path().to_str().unwrap(),
        tools: None,
        mcp: &[],
        health: None,
        cancel: &TurnCancel::new(),
        exec: &Exec::local(),
        text: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    out
}

fn args_after(argv: &[String], flag: &str) -> Option<String> {
    argv.iter()
        .position(|a| a == flag)
        .and_then(|i| argv.get(i + 1).cloned())
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_gets_the_model_and_effort_of_the_crewmate_on_every_turn_a_resumed_one_too() {
    let out = tempfile::tempdir().unwrap();
    let argv_file = out.path().join("argv");
    let body = format!(
        "printf '%s\\n' \"$@\" > '{}'\nprintf '{{\"type\":\"result\",\"session_id\":\"s2\",\"result\":\"ok\",\"is_error\":false}}\\n'",
        argv_file.display()
    );
    let engine = EngineConfig {
        kind: "claude".into(),
        provider: None,
        base_url: None,
        model: Some("opus".into()),
        settings: EngineSettings {
            thinking: Some("high".into()),
            ..Default::default()
        },
    };
    let resumed = CrewmateSession {
        session_id: Some("s1".into()),
        session_file: None,
        created_at: 1,
        fork: false,
    };
    fake_turn("claude", &body, &engine, resumed).await.unwrap();
    let argv: Vec<String> = std::fs::read_to_string(&argv_file)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert!(argv.contains(&"--effort=high".into()), "{argv:?}");
    assert!(argv.contains(&"--model=opus".into()), "{argv:?}");
    assert_eq!(args_after(&argv, "--resume").as_deref(), Some("s1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_gets_the_reasoning_effort_of_the_crewmate_when_it_resumes_a_thread() {
    let out = tempfile::tempdir().unwrap();
    let argv_file = out.path().join("argv");
    let body = format!(
        "printf '%s\\n' \"$@\" > '{}'\nwhile [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && f=$2; shift; done\nprintf ok > \"$f\"\nprintf '{{\"type\":\"thread.started\",\"thread_id\":\"th1\"}}\\n'",
        argv_file.display()
    );
    let engine = EngineConfig {
        kind: "codex".into(),
        provider: None,
        base_url: None,
        model: None,
        settings: EngineSettings {
            thinking: Some("minimal".into()),
            ..Default::default()
        },
    };
    let resumed = CrewmateSession {
        session_id: Some("th1".into()),
        session_file: None,
        created_at: 1,
        fork: false,
    };
    fake_turn("codex", &body, &engine, resumed).await.unwrap();
    let argv: Vec<String> = std::fs::read_to_string(&argv_file)
        .unwrap()
        .lines()
        .map(String::from)
        .collect();
    assert_eq!(&argv[..3], ["exec", "resume", "th1"], "{argv:?}");
    // Among hostd's own `-c` overrides (the gate, the MCP server) is the effort.
    assert!(
        argv.windows(2)
            .any(|w| w[0] == "-c" && w[1] == "model_reasoning_effort=\"minimal\""),
        "{argv:?}"
    );
}

// What the owner reads and sets, through the commands every client sends.
#[tokio::test(flavor = "multi_thread")]
async fn crewmate_list_shows_what_a_crewmate_runs_at_and_only_the_engines_words_are_accepted() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let made = client
        .call(
            "crewmate_create",
            json!({"name": "Beto", "role": "r", "agent": "omp", "approval": "ask", "workdir": work,
                   "engine": {"kind": "omp", "thinking": "low", "model_roles": {"smol": "p/m"},
                              "compaction_threshold_tokens": 70000}}),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap();
    let listed = |client: crate::HostClient| async move {
        let all = client.call("crewmate_list", json!({})).await.unwrap();
        all["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()["engine"]
            .clone()
    };
    let engine = listed(client.clone()).await;
    assert_eq!(engine["kind"], "omp");
    assert_eq!(engine["thinking"], "low");
    assert_eq!(engine["effective"], json!({"thinking": "low"}));
    assert_eq!(engine["model_roles"], json!({"smol": "p/m"}));
    assert_eq!(engine["compaction_threshold_tokens"], 70000);
    assert!(
        engine["thinking_levels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l == "xhigh")
    );

    // A turn that reported what omp ran at (`save_engine_observed`): the list says it, next to the setting.
    crate::crew::store::CrewStore::new(&tmp.path().join("hostd"))
        .save_engine_observed(
            id,
            &crate::crew::store::Observed {
                thinking: Some("low".into()),
                model: Some("anthropic/claude-sonnet-4-5".into()),
            },
        )
        .unwrap();
    let engine = listed(client.clone()).await;
    assert_eq!(engine["observed"]["model"], "anthropic/claude-sonnet-4-5");
    assert_eq!(engine["effective"]["model"], "anthropic/claude-sonnet-4-5");

    // Changing it is `crewmate_update` with the engine; a word the engine does not have is refused and changes nothing.
    client
        .call(
            "crewmate_update",
            json!({"id": id, "engine": {"kind": "omp", "thinking": "high"}}),
        )
        .await
        .unwrap();
    assert_eq!(listed(client.clone()).await["thinking"], "high");
    for (engine, why) in [
        (
            json!({"kind": "omp", "thinking": "ludicrous"}),
            "thinking level",
        ),
        (json!({"kind": "claude", "thinking": "off"}), "low, medium"),
        (
            json!({"kind": "omp", "model_roles": {"genius": "x"}}),
            "model role",
        ),
        (
            json!({"kind": "omp", "compaction_threshold_tokens": 5}),
            "between",
        ),
        (json!({"kind": "omp", "model": "--auto-approve"}), "model"),
    ] {
        let e = client
            .call("crewmate_update", json!({"id": id, "engine": engine}))
            .await
            .unwrap_err();
        assert!(e.to_string().contains(why), "{engine}: {e}");
    }
    assert_eq!(listed(client.clone()).await["thinking"], "high");
    client.call("shutdown", json!({})).await.ok();
}

// A crewmate created in a group that has an engine default takes its settings, like its model.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_member_takes_the_engine_settings_of_its_groups_default() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = client
        .call("group_create", json!({"name": "Dev"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let bad = client
        .call(
            "group_defaults_set",
            json!({"id": g, "defaults": {"engine": {"kind": "omp", "thinking": "ludicrous"}}}),
        )
        .await
        .unwrap_err();
    assert!(bad.to_string().contains("thinking level"), "{bad}");
    client
        .call(
            "group_defaults_set",
            json!({"id": g, "defaults": {"engine": {"kind": "omp", "thinking": "low"}}}),
        )
        .await
        .unwrap();
    let made = client
        .call(
            "crewmate_create",
            json!({"name": "Ana", "role": "r", "agent": "omp", "approval": "ask", "group": g,
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    assert_eq!(made["engine"]["thinking"], "low", "{made}");
    // One that names its own keeps them.
    let own = client
        .call(
            "crewmate_create",
            json!({"name": "Bia", "role": "r", "agent": "omp", "approval": "ask", "group": g,
                   "engine": {"kind": "omp", "thinking": "high"}}),
        )
        .await
        .unwrap();
    assert_eq!(own["engine"]["thinking"], "high");
    client.call("shutdown", json!({})).await.ok();
}

// The acceptance of #1064, on the real omp (the version `engines-real.yml` pins) against a fake API: a session created at one
// level, resumed with another set for the crewmate, makes its request at the level that was set. The fake API logs what each
// request asked for; omp sends the level as `output_config.effort`, and a `thinking.display` only when it reasons at all.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_omp_runs_a_resumed_session_at_the_level_set_for_the_crewmate() {
    for bin in ["omp", "node"] {
        if !installed(bin) {
            eprintln!("SKIP: {bin} is not installed");
            return;
        }
    }
    let rig = rig("omp", "bypass").await;
    let tmp = tempfile::tempdir().unwrap();
    let stub = tmp.path().join("stub_mcp.mjs");
    std::fs::write(&stub, STUB).unwrap();
    crate::crew::engine::launch::TEST_MCP_SERVER.set(Some((
        "node".into(),
        vec![
            stub.to_string_lossy().into_owned(),
            tmp.path()
                .join("stub-calls.jsonl")
                .to_string_lossy()
                .into_owned(),
        ],
    )));
    let requests = tmp.path().join("requests.jsonl");
    let api = FakeApi::start_logged(tmp.path(), &json!([]), Some(&requests), 0);
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-not-a-real-key".into()),
        ("ANTHROPIC_BASE_URL".into(), api.url.clone()),
    ]);
    let notes = Mutex::new(vec![]);
    let asked = |n: usize| -> (Value, Value) {
        let all = recorded(&requests);
        (
            all[n]["effort"].clone(),
            all[n]["thinking"]["display"].clone(),
        )
    };

    // Named: omp's default changes with its version, and not every model takes `off` (19.8.11 runs opus-5-6 at `low`, #1443).
    let at = |level: &str| {
        omp(|e| {
            e.model = Some("anthropic/claude-opus-5-5".into());
            e.settings.thinking = Some(level.into());
        })
    };
    let high = at("high");
    let first = turn(
        &rig,
        tmp.path(),
        &high,
        CrewmateSession::default(),
        &env,
        &notes,
    )
    .await
    .unwrap_or_else(|e| panic!("the real omp turn failed: {e}"));
    assert_eq!(
        first.observed.as_ref().unwrap().thinking.as_deref(),
        Some("high")
    );
    assert_eq!(asked(0), (json!("high"), json!("summarized")));

    // Resumed, now set to off: no reasoning is asked for, and the engine says it ran at off.
    let off = at("off");
    let second = turn(&rig, tmp.path(), &off, first.session, &env, &notes)
        .await
        .unwrap_or_else(|e| panic!("the resumed real omp turn failed: {e}"));
    crate::crew::engine::launch::TEST_MCP_SERVER.set(None);
    assert_eq!(
        second.observed.as_ref().unwrap().thinking.as_deref(),
        Some("off")
    );
    assert_eq!(
        asked(1).1,
        Value::Null,
        "a request that asks to reason: {:?}",
        recorded(&requests)
    );
    assert!(notes.lock().unwrap().is_empty());
}

// #1065 for omp: omp honours `--append-system-prompt` in a session it starts and keeps that system prompt for good, ignoring a
// new one on `--resume` (`engine/testdata/omp_append_system_prompt.json`). So a task whose first turn opens a session takes its
// standing rules there and only the request as the conversation, where a compaction summary cannot restate them; a task that
// starts on an earlier task's conversation (`session: continue`) gets them in its prompt, since that session's system prompt
// is the earlier task's.
#[tokio::test(flavor = "multi_thread")]
async fn omp_takes_the_rules_as_a_system_prompt_only_in_a_session_its_task_starts() {
    if !have_node() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("fake_omp_settings.mjs");
    std::fs::write(&script, FAKE_OMP).unwrap();
    let log = tmp.path().join("omp.log");
    let bin = fake_agent(
        tmp.path(),
        "omp",
        &format!(
            "FAKE_OMP_LOG='{}' exec node '{}' \"$@\"",
            log.display(),
            script.display()
        ),
    );
    let _lock = lock_agent_bin().await;
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("omp".into(), bin.to_string_lossy().into_owned())));
    let rig = rig("omp", "bypass").await;
    let send = |prompt: &'static str| {
        let (client, id) = (&rig.client, &rig.id);
        async move {
            let v = client
                .call(
                    "crewmate_task",
                    json!({"id": id, "prompt": prompt, "source": "desktop"}),
                )
                .await
                .unwrap();
            let t = v["task"]["id"].as_str().unwrap().to_string();
            wait_task_state(client, id, &t, "done", atlas_core::scaling::HANG).await;
        }
    };
    send("first").await;
    rig.client
        .call(
            "crewmate_update",
            json!({"id": rig.id, "session": "continue"}),
        )
        .await
        .unwrap();
    send("second").await;

    const RULE: &str = "Never use emojis";
    let log = recorded(&log);
    let argvs: Vec<Vec<String>> = log
        .iter()
        .filter_map(|l| l["argv"].as_array())
        .map(|a| a.iter().map(|s| s.as_str().unwrap().to_string()).collect())
        .collect();
    let prompts: Vec<&str> = log
        .iter()
        .filter(|l| l["cmd"]["type"] == "prompt")
        .map(|l| l["cmd"]["message"].as_str().unwrap())
        .collect();
    assert_eq!((argvs.len(), prompts.len()), (2, 2), "{log:?}");
    let appended = |argv: &[String]| {
        argv.iter()
            .position(|a| a == "--append-system-prompt")
            .map(|i| argv[i + 1].clone())
    };

    // The first task opens a session: the rules go into its system prompt, the conversation is the request alone.
    let system = appended(&argvs[0]).unwrap_or_else(|| panic!("{:?}", argvs[0]));
    assert!(system.contains(RULE), "{system}");
    assert!(!argvs[0].iter().any(|a| a == "--resume"));
    assert!(
        prompts[0].contains("first") && !prompts[0].contains(RULE),
        "{}",
        prompts[0]
    );

    // The second carries the first one's conversation on: its system prompt is the first task's, so the rules are in the prompt.
    assert!(argvs[1].iter().any(|a| a == "--resume"), "{:?}", argvs[1]);
    assert_eq!(
        appended(&argvs[1]),
        None,
        "omp ignores it on --resume: {:?}",
        argvs[1]
    );
    assert!(
        prompts[1].contains("second") && prompts[1].contains(RULE),
        "{}",
        prompts[1]
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
}
