//! What an engine's agent process is actually started with: its environment and argv, observed from
//! a fake CLI that dumps both. Each test runs the real engine module through `run_turn`.

use std::collections::BTreeMap;
use std::path::Path;

use super::{Exec, TEST_ENGINE_PROGRAM, ToolEvent, TurnCancel, TurnCtx, run_turn};
use crate::crew::store::{CrewmateSession, EngineConfig};

mod claude_capability_tests;
pub(crate) mod claude_settings_tests;
mod failure_tests;

/// The hook endpoint the turn is given, and the values a hostile crewmate secret tries to put there.
const HOOK_PORT: u16 = 4711;
const HOOK_TOKEN: &str = "real-hook-token";
const PANE_KEY: &str = "crew:c1:t1";

/// Names hostd owns: a crewmate secret with one of these must never reach the agent.
const OWNED: [&str; 5] = [
    "ATLAS_HOOK_PORT",
    "ATLAS_HOOK_TOKEN",
    "ATLAS_PANE_KEY",
    "ATLAS_CREWMATE_ID",
    "ATLAS_HOOK_DECISION_SECS",
];

/// A fake CLI for `kind`: dumps `env` to `<dir>/env.txt` and its argv (one per line) to
/// `<dir>/argv.txt`, then answers the way `kind`'s module expects so the turn finishes.
fn fake_cli(dir: &Path, kind: &str) -> std::path::PathBuf {
    let reply = match kind {
        // omp: RPC on stdin/stdout. Read the prompt, finish it, answer get_state.
        "omp" => concat!(
            // The probe hostd makes once per binary (`engine::omp_mcp`): this omp has `--only-mcp`.
            "case \"$1\" in --help) echo '  --only-mcp <names>'; exit 0;; --version) echo omp/19.4.9; exit 0;; esac\n",
            "read -r _prompt\n",
            r#"printf '{"type":"agent_end","messages":[{"role":"assistant","content":"ok"}]}\n'"#,
            "\n",
            r#"printf '{"type":"prompt_result","id":"r1"}\n'"#,
            "\n",
            "read -r _state\n",
            r#"printf '{"type":"response","id":"g","data":{"sessionFile":"/s.jsonl"}}\n'"#,
            "\n",
        )
        .to_string(),
        "claude" => {
            r#"printf '{"type":"result","result":"ok","session_id":"s1","is_error":false}\n'"#
                .to_string()
        }
        "codex" => {
            // The reply travels through `--output-last-message <file>`.
            "while [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && echo ok > \"$2\"; shift; done\n\
             printf '{\"type\":\"thread.started\",\"thread_id\":\"th1\"}\\n'"
                .to_string()
        }
        // opencode: `--format json` events, the reply in a `text` part.
        _ => concat!(
            r#"printf '{"type":"step_start","sessionID":"s1","part":{"type":"step-start"}}\n'"#,
            "\n",
            r#"printf '{"type":"text","sessionID":"s1","part":{"type":"text","text":"ok"}}\n'"#,
            "\n",
            r#"printf '{"type":"step_finish","sessionID":"s1","part":{"type":"step-finish","cost":0,"tokens":{"input":1,"output":1,"reasoning":0,"cache":{"read":0,"write":0}}}}\n'"#,
        )
        .to_string(),
    };
    let path = dir.join(format!("fake-{kind}"));
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n/usr/bin/env > \"{d}/env.txt\"\nfor a in \"$@\"; do printf '%s\\n' \"$a\"; done > \"{d}/argv.txt\"\n{reply}\n",
            d = dir.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// What the fake CLI saw: its environment as a map, and its argv.
struct Seen {
    env: BTreeMap<String, String>,
    argv: Vec<String>,
    /// The MCP config the engine was pointed at, when the script copied it (`copy_mcp_config`).
    mcp_config: Option<String>,
    /// This turn's own secret (`TurnCancel::for_turn`).
    turn_secret: String,
}

/// A fake CLI script that copies the file after `--mcp-config` next to itself before it answers.
fn copy_mcp_config(script: String) -> String {
    script.replacen(
        "/usr/bin/env >",
        "p=\"\"; for a in \"$@\"; do [ \"$p\" = --mcp-config ] && cp \"$a\" \"$(dirname \"$0\")/mcp.json\"; p=\"$a\"; done\n/usr/bin/env >",
        1,
    )
}

/// Run one turn of `kind` with `secrets` as the crewmate's env and return what its process was started with.
async fn run_kind(kind: &str, secrets: &[(&str, &str)]) -> Seen {
    run_kind_on(kind, secrets, Where::Local).await
}

/// Where a test runs its turn: as a child of this process, or as the crewmate's user through a real
/// spawn helper on a socket (the rig runs it as the current user; everything between hostd's client and
/// the child is the real code).
#[derive(Clone, Copy)]
enum Where {
    Local,
    Helper,
}

async fn run_kind_on(kind: &str, secrets: &[(&str, &str)], at: Where) -> Seen {
    run_kind_edited(kind, secrets, at, &|script| script).await
}

/// [`run_kind_on`] with the fake CLI's script changed by `edit` first (an omp that lacks a flag).
async fn run_kind_edited(
    kind: &str,
    secrets: &[(&str, &str)],
    at: Where,
    edit: &dyn Fn(String) -> String,
) -> Seen {
    let tmp = tempfile::tempdir().unwrap();
    // The fake omp answers `--help`: hostd asks it (`engine::omp_mcp`).
    super::omp_mcp::TEST_PROBE.set(Some(()));
    let bin = fake_cli(tmp.path(), kind);
    std::fs::write(&bin, edit(std::fs::read_to_string(&bin).unwrap())).unwrap();
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    // Through the helper the program is the bare engine name found in the rig's engine directory (the
    // helper never takes a path from the request); locally it is the fake's path.
    let rig = matches!(at, Where::Helper).then(crate::crew::spawn::testing::rig);
    let exec = match &rig {
        Some(r) => {
            std::fs::copy(&bin, r.engines.join(kind)).unwrap();
            Exec::isolated(r.client.clone(), crate::crew::spawn::testing::USER.into())
        }
        None => {
            TEST_ENGINE_PROGRAM.set(Some((kind.into(), bin.to_string_lossy().into_owned())));
            Exec::local()
        }
    };
    let extra_env: BTreeMap<String, String> = secrets
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let work = match &rig {
        Some(r) => r.work(),
        None => tmp.path().join("work"),
    };
    std::fs::create_dir_all(&work).unwrap();
    let engine = EngineConfig {
        kind: kind.into(),
        provider: None,
        base_url: None,
        model: None,
        settings: Default::default(),
    };
    let crewmate_dir = tmp.path().join("crewmate");
    let cancel = TurnCancel::for_turn();
    if matches!(at, Where::Helper) && kind == "codex" {
        provisioned_runtime(&crewmate_dir);
    }
    let out = run_turn(TurnCtx {
        engine: &engine,
        session: CrewmateSession::default(),
        prompt: "do it",
        crewmate_dir: &crewmate_dir,
        crewmate_id: "c1",
        hook_port: HOOK_PORT,
        hook_token: HOOK_TOKEN,
        pane_key: PANE_KEY,
        gate_nonce: "",
        extra_env: &extra_env,
        work_dir: work.to_str().unwrap(),
        tools: None,
        text: None,
        cancel: &cancel,
        exec: &exec,
        mcp: &[],
        health: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    TEST_ENGINE_PROGRAM.set(None);
    super::omp_mcp::TEST_PROBE.set(None);
    out.unwrap_or_else(|e| panic!("{kind}: the turn failed: {e}"));
    let env = std::fs::read_to_string(tmp.path().join("env.txt"))
        .unwrap()
        .lines()
        .filter_map(|l| {
            l.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect();
    let argv = std::fs::read_to_string(tmp.path().join("argv.txt"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    let mcp_config = std::fs::read_to_string(tmp.path().join("mcp.json")).ok();
    Seen {
        env,
        argv,
        mcp_config,
        turn_secret: cancel.secret().unwrap().to_string(),
    }
}

// Re-review: the turn's secret is in the env of the engine's process and never in the MCP config file, which a sibling task of
// the crewmate (same user) can read for as long as the turn runs. Claude passes its own env to its stdio MCP servers (measured
// on claude 2.1.340 with a stub server that dumps its env), so the server has it from there.
#[tokio::test]
async fn claude_gets_the_turn_secret_from_its_env_and_never_from_the_config_file() {
    let seen = run_kind_edited("claude", &[], Where::Local, &copy_mcp_config).await;
    assert_eq!(
        seen.env.get("ATLAS_TURN_SECRET"),
        Some(&seen.turn_secret),
        "the engine's env has it"
    );
    let config = seen.mcp_config.expect("the config was copied");
    assert!(
        !config.contains(&seen.turn_secret) && !config.contains("ATLAS_TURN_SECRET"),
        "{config}"
    );
    // What the server still reads from the file: its coordinates.
    assert!(config.contains("ATLAS_HOOK_TOKEN"), "{config}");
}

// Regression: omp set ATLAS_HOOK_PORT/TOKEN/PANE_KEY BEFORE the crewmate's secrets, so a secret with
// one of those names pointed the approval extension at an endpoint of the crewmate's choosing (claude
// already set them after: "ATLAS_* always win"). Every engine must give hostd's values.
async fn hostd_env_beats_crewmate_secrets(kind: &str) {
    let secrets: Vec<(&str, &str)> = OWNED.iter().map(|k| (*k, "from-a-secret")).collect();
    let seen = run_kind(kind, &secrets).await;
    let at = |k: &str| seen.env.get(k).map(String::as_str);
    assert_eq!(
        at("ATLAS_HOOK_PORT"),
        Some(HOOK_PORT.to_string().as_str()),
        "{kind}"
    );
    assert_eq!(at("ATLAS_HOOK_TOKEN"), Some(HOOK_TOKEN), "{kind}");
    assert_eq!(at("ATLAS_PANE_KEY"), Some(PANE_KEY), "{kind}");
    assert_eq!(at("ATLAS_CREWMATE_ID"), Some("c1"), "{kind}");
    assert_eq!(at("ATLAS_HOOK_DECISION_SECS"), Some("1800"), "{kind}");
}

#[tokio::test]
async fn omp_hostd_env_beats_crewmate_secrets() {
    hostd_env_beats_crewmate_secrets("omp").await;
}

#[tokio::test]
async fn claude_hostd_env_beats_crewmate_secrets() {
    hostd_env_beats_crewmate_secrets("claude").await;
}

#[tokio::test]
async fn codex_hostd_env_beats_crewmate_secrets() {
    hostd_env_beats_crewmate_secrets("codex").await;
}

#[tokio::test]
async fn opencode_hostd_env_beats_crewmate_secrets() {
    hostd_env_beats_crewmate_secrets("opencode").await;
}

// ── The atlas MCP server reaches every engine ───────────────────────────────────────────────────────
// Gap: codex and opencode got no ATLAS_* env and no MCP config, so a headless codex/opencode crewmate
// had none of the crew tools (ask_user, set_ui, capture, locate), and a UI task there could never
// attach captures: the UI gate parked it forever.

/// The env the atlas MCP server must be started with (what `crew/mcp.rs` reads).
fn expected_mcp_env() -> BTreeMap<String, String> {
    [
        // Never a file: the MCP server reads the file first, and this turn's values are the environment's.
        ("ATLAS_HOOK_ENDPOINT", String::new()),
        ("ATLAS_HOOK_PORT", HOOK_PORT.to_string()),
        ("ATLAS_HOOK_TOKEN", HOOK_TOKEN.to_string()),
        ("ATLAS_CREWMATE_ID", "c1".to_string()),
        ("ATLAS_PANE_KEY", PANE_KEY.to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

#[tokio::test]
async fn codex_gets_the_atlas_mcp_server_with_its_env_and_auto_approval() {
    let seen = run_kind("codex", &[]).await;
    // The overrides as codex parses them: `-c key=value`, value TOML.
    let overrides: BTreeMap<&str, &str> = seen
        .argv
        .windows(2)
        .filter(|w| w[0] == "-c")
        .filter_map(|w| w[1].split_once('='))
        .collect();
    let get = |k: &str| {
        *overrides
            .get(format!("mcp_servers.atlas.{k}").as_str())
            .unwrap_or_else(|| panic!("no -c mcp_servers.atlas.{k} in {:?}", seen.argv))
    };
    let exe = std::env::current_exe().unwrap();
    assert_eq!(get("command"), format!("{:?}", exe.to_string_lossy()));
    assert_eq!(get("args"), r#"["mcp","--crewmate","c1"]"#);
    // codex exec has nobody to ask: without this every MCP call is "user cancelled MCP tool call".
    assert_eq!(get("default_tools_approval_mode"), r#""approve""#);
    // The env, parsed back as TOML, is exactly what the MCP server reads.
    let env: BTreeMap<String, String> = get("env")
        .trim_matches(|c| c == '{' || c == '}')
        .split(',')
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap();
            (
                k.trim_matches('"').to_string(),
                v.trim_matches('"').to_string(),
            )
        })
        .collect();
    assert_eq!(env, expected_mcp_env());
    // The prompt is still the last argument, after every override.
    assert_eq!(seen.argv.last().map(String::as_str), Some("do it"));
}

#[tokio::test]
async fn opencode_gets_the_atlas_mcp_server_in_its_inline_config() {
    let seen = run_kind("opencode", &[]).await;
    let config: serde_json::Value = serde_json::from_str(
        seen.env
            .get("OPENCODE_CONFIG_CONTENT")
            .unwrap_or_else(|| panic!("no OPENCODE_CONFIG_CONTENT in {:?}", seen.env.keys())),
    )
    .unwrap();
    // The shape both opencode majors load: V2 reads `mcp.<name>` natively (opencode.ai/docs/migrate-v1),
    // V1 cannot read `mcp.servers` (it would take "servers" for a server and run without the crew
    // tools, silently). `type: local`, `command` is one array, `environment` is a string map.
    assert!(
        config["mcp"].get("servers").is_none(),
        "V1 would read `servers` as a server name and start without the crew tools: {config}"
    );
    let server = &config["mcp"]["atlas"];
    assert_eq!(server["type"], "local", "{config}");
    let exe = std::env::current_exe().unwrap();
    assert_eq!(
        server["command"],
        serde_json::json!([exe.to_string_lossy(), "mcp", "--crewmate", "c1"]),
        "{config}"
    );
    let env: BTreeMap<String, String> =
        serde_json::from_value(server["environment"].clone()).unwrap();
    assert_eq!(env, expected_mcp_env());
}

// A crewmate secret named OPENCODE_CONFIG_CONTENT must not replace the config that carries the tools.
#[tokio::test]
async fn a_crewmate_secret_cannot_replace_opencodes_inline_config() {
    let seen = run_kind("opencode", &[("OPENCODE_CONFIG_CONTENT", "{}")]).await;
    assert!(
        seen.env["OPENCODE_CONFIG_CONTENT"].contains("atlas"),
        "the secret replaced the atlas MCP config: {}",
        seen.env["OPENCODE_CONFIG_CONTENT"]
    );
}

// ── An isolated crewmate's turn is the same turn, started as its own user ────────────────────────────
// Issue #200: the helper is an executor behind `launch`, not a second launcher. Everything below runs the
// real engine module through `run_turn` with `Exec::isolated` against a real helper on a socket, so the
// env precedence, the MCP config and the cancel handling are the ones of the local path by construction.

async fn hostd_env_beats_secrets_through_the_helper(kind: &str) {
    let secrets: Vec<(&str, &str)> = OWNED.iter().map(|k| (*k, "from-a-secret")).collect();
    let seen = run_kind_on(kind, &secrets, Where::Helper).await;
    let at = |k: &str| seen.env.get(k).map(String::as_str);
    assert_eq!(
        at("ATLAS_HOOK_PORT"),
        Some(HOOK_PORT.to_string().as_str()),
        "{kind}"
    );
    assert_eq!(at("ATLAS_HOOK_TOKEN"), Some(HOOK_TOKEN), "{kind}");
    assert_eq!(at("ATLAS_PANE_KEY"), Some(PANE_KEY), "{kind}");
    assert_eq!(at("ATLAS_CREWMATE_ID"), Some("c1"), "{kind}");
    assert_eq!(at("ATLAS_HOOK_DECISION_SECS"), Some("1800"), "{kind}");
}

// Regression guard for the duplicated launcher: #223 had its own env code in `proc.rs`, where a secret
// named ATLAS_HOOK_PORT could win. One `TurnCtx::command` now serves both executors.
#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_claude_turn_still_gets_hostds_env_over_a_secret_of_the_same_name() {
    hostd_env_beats_secrets_through_the_helper("claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_omp_turn_still_gets_hostds_env_over_a_secret_of_the_same_name() {
    hostd_env_beats_secrets_through_the_helper("omp").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_codex_turn_still_gets_hostds_env_over_a_secret_of_the_same_name() {
    hostd_env_beats_secrets_through_the_helper("codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_opencode_turn_still_gets_hostds_env_over_a_secret_of_the_same_name() {
    hostd_env_beats_secrets_through_the_helper("opencode").await;
}

// #223 predates the MCP server for codex and opencode: an isolated codex/opencode crewmate had none of
// the crew tools (ask_user, set_ui, capture, locate), so a UI task could never attach captures.
#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_codex_turn_gets_the_atlas_mcp_server_with_auto_approval() {
    let seen = run_kind_on("codex", &[], Where::Helper).await;
    let overrides: BTreeMap<&str, &str> = seen
        .argv
        .windows(2)
        .filter(|w| w[0] == "-c")
        .filter_map(|w| w[1].split_once('='))
        .collect();
    let get = |k: &str| {
        *overrides
            .get(format!("mcp_servers.atlas.{k}").as_str())
            .unwrap_or_else(|| panic!("no -c mcp_servers.atlas.{k} in {:?}", seen.argv))
    };
    assert_eq!(get("args"), r#"["mcp","--crewmate","c1"]"#);
    assert_eq!(get("default_tools_approval_mode"), r#""approve""#);
    assert!(get("env").contains(HOOK_TOKEN), "{}", get("env"));
    assert_eq!(seen.argv.last().map(String::as_str), Some("do it"));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_opencode_turn_gets_the_atlas_mcp_server_and_a_secret_cannot_replace_it() {
    let seen = run_kind_on(
        "opencode",
        &[("OPENCODE_CONFIG_CONTENT", "{}")],
        Where::Helper,
    )
    .await;
    let config: serde_json::Value =
        serde_json::from_str(&seen.env["OPENCODE_CONFIG_CONTENT"]).unwrap();
    assert_eq!(config["mcp"]["atlas"]["type"], "local", "{config}");
    assert_eq!(
        config["mcp"]["atlas"]["environment"]["ATLAS_HOOK_TOKEN"], HOOK_TOKEN,
        "{config}"
    );
}

/// Whether `pid` is gone (a zombie counts: its process is dead and only waits for a reaper).
fn gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|r| r.trim_start().starts_with('Z')),
        Err(_) => !atlas_core::sys::pid_alive(pid),
    }
}

/// An isolated `claude` turn whose fake starts a long-running grandchild (a tool), writes the
/// grandchild's pid to a file and waits. Returns the running turn, its cancel and the pid.
struct Hanging {
    turn: tokio::task::JoinHandle<Result<super::TurnResult, String>>,
    cancel: TurnCancel,
    pid: u32,
    _rig: crate::crew::spawn::testing::Rig,
    _tmp: tempfile::TempDir,
    // `program()` reads the process-wide fake: no other test may have one set while this runs.
    _lock: tokio::sync::MutexGuard<'static, ()>,
}

/// `None` when `timeout` (a test's short turn timeout) passed before the engine got to start its tool.
async fn try_start_hanging_isolated_turn(timeout: Option<std::time::Duration>) -> Option<Hanging> {
    let lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    // The turn reads its timeout when it starts waiting; the lock keeps other engine tests out meanwhile.
    *super::TEST_TURN_TIMEOUT.lock() = timeout;
    let rig = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("tool.pid");
    rig.engine(
        "claude",
        &format!(
            "(/bin/sleep 600 & echo $! > \"{}\"; wait) &\nwait",
            pidfile.display()
        ),
    );
    let exec = Exec::isolated(rig.client.clone(), crate::crew::spawn::testing::USER.into());
    let cancel = TurnCancel::new();
    let work = rig.work().to_string_lossy().into_owned();
    let dir = tmp.path().to_path_buf();
    let turn = {
        let cancel = cancel.clone();
        tokio::spawn(async move {
            let engine = EngineConfig {
                kind: "claude".into(),
                provider: None,
                base_url: None,
                model: None,
                settings: Default::default(),
            };
            let env = BTreeMap::new();
            run_turn(TurnCtx {
                engine: &engine,
                session: CrewmateSession::default(),
                prompt: "go",
                crewmate_dir: &dir,
                crewmate_id: "c1",
                hook_port: HOOK_PORT,
                hook_token: HOOK_TOKEN,
                pane_key: PANE_KEY,
                gate_nonce: "",
                extra_env: &env,
                work_dir: &work,
                tools: None,
                text: None,
                cancel: &cancel,
                exec: &exec,
                mcp: &[],
                health: None,
                agui_dir: None,
                standing: "",
            })
            .await
        })
    };
    let start = std::time::Instant::now();
    let pid = loop {
        if let Ok(s) = std::fs::read_to_string(&pidfile)
            && let Ok(pid) = s.trim().parse::<u32>()
        {
            break pid;
        }
        if turn.is_finished() {
            return None;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the isolated engine never started its tool"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    // With a short turn timeout the turn may already be over: that is what the test then waits for.
    assert!(
        timeout.is_some() || !gone(pid),
        "the tool must be running before the cancel"
    );
    Some(Hanging {
        turn,
        cancel,
        pid,
        _rig: rig,
        _tmp: tmp,
        _lock: lock,
    })
}

/// [`try_start_hanging_isolated_turn`], again for as long as a short `timeout` beats a starved machine to the
/// start of the tool (the 3 s are for the turn, not a budget for the engine to start in).
async fn start_hanging_isolated_turn(timeout: Option<std::time::Duration>) -> Hanging {
    for _ in 0..20 {
        if let Some(h) = try_start_hanging_isolated_turn(timeout).await {
            return h;
        }
        assert!(
            timeout.is_some(),
            "the isolated turn ended before it started its tool"
        );
    }
    panic!("the isolated engine never started its tool within the {timeout:?} turn timeout");
}

async fn wait_gone(pid: u32, what: &str) {
    let start = std::time::Instant::now();
    while !gone(pid) {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "{what}: the tool process {pid} outlived the turn"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

// #290 for the helper path: a cancel must end the whole tree of an isolated turn, not only the engine.
// The process tree lives in another uid on a real server, so hostd can only reach it through the helper.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_an_isolated_turn_kills_the_tool_process_the_engine_started() {
    let h = start_hanging_isolated_turn(None).await;
    h.cancel.fire();
    let err = h.turn.await.unwrap().err().expect("a cancelled turn fails");
    assert!(err.contains("cancelled"), "{err}");
    wait_gone(h.pid, "cancel").await;
}

// A turn future dropped by the task timeout must not leave an isolated agent running (and spending) either.
#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_turn_that_times_out_kills_its_tree() {
    let h = start_hanging_isolated_turn(Some(std::time::Duration::from_secs(3))).await;
    let err = h.turn.await.unwrap().err().expect("a timed out turn fails");
    *super::TEST_TURN_TIMEOUT.lock() = None;
    assert!(err.contains("timed out"), "{err}");
    wait_gone(h.pid, "timeout").await;
}

// A turn future that is dropped (the whole task aborted) ends the tree through the session guard.
#[tokio::test(flavor = "multi_thread")]
async fn dropping_an_isolated_turn_kills_its_tree() {
    let h = start_hanging_isolated_turn(None).await;
    h.turn.abort();
    let _ = h.turn.await;
    wait_gone(h.pid, "abort").await;
}

// A turn dropped while the helper's answer to its spawn is still on its way (the runtime was busy: a loaded machine) must
// not leave the engine it started running: the process exists for the helper as soon as it answers, whoever polls next.
// The only runtime thread is blocked until the engine's tool is up, so the turn never sees the answer before it is dropped.
#[tokio::test]
async fn dropping_an_isolated_turn_before_it_saw_the_spawn_answer_kills_its_tree() {
    let rig = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let pidfile = tmp.path().join("tool.pid");
    rig.engine(
        "claude",
        &format!(
            "(/bin/sleep 600 & echo $! > \"{}\"; wait) &\nwait",
            pidfile.display()
        ),
    );
    let exec = Exec::isolated(rig.client.clone(), crate::crew::spawn::testing::USER.into());
    let cmd = super::launch::Cmd::new("claude", &rig.work().to_string_lossy());
    let cancel = TurnCancel::new();
    let mut turn = Box::pin(super::launch::output_lines(
        &exec, cmd, &cancel, "claude", None,
    ));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(turn.as_mut().poll(&mut cx).is_pending());
    let start = std::time::Instant::now();
    let pid = loop {
        if let Ok(s) = std::fs::read_to_string(&pidfile)
            && let Ok(pid) = s.trim().parse::<u32>()
        {
            break pid;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the isolated engine never started its tool"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    drop(turn);
    wait_gone(pid, "drop before the spawn answer").await;
}

// An isolated codex crewmate cannot write into `crew-runtime` (hostd's, read-only for the agent), so the reply file
// `--output-last-message` names must be where the crewmate can write: its work tree. The reply still reaches hostd,
// which reads it beneath the tree, and the file is gone afterwards.
#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_codex_turn_writes_its_reply_file_where_the_crewmate_can_and_hostd_reads_it() {
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let rig = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let seen = tmp.path().join("out-path");
    rig.engine(
        "codex",
        &format!(
            "while [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && out=$2; shift; done\n\
             printf %s \"$out\" > \"{}\"\nprintf 'the codex reply' > \"$out\"",
            seen.display()
        ),
    );
    let exec = Exec::isolated(rig.client.clone(), crate::crew::spawn::testing::USER.into());
    let runtime = tmp.path().join("crew-runtime");
    provisioned_runtime(&runtime);
    let work = rig.work();
    let engine = EngineConfig {
        kind: "codex".into(),
        provider: None,
        base_url: None,
        model: None,
        settings: Default::default(),
    };
    let env = BTreeMap::new();
    let out = run_turn(TurnCtx {
        engine: &engine,
        session: CrewmateSession::default(),
        prompt: "go",
        crewmate_dir: &runtime,
        crewmate_id: "c1",
        hook_port: HOOK_PORT,
        hook_token: HOOK_TOKEN,
        pane_key: PANE_KEY,
        gate_nonce: "",
        extra_env: &env,
        work_dir: &work.to_string_lossy(),
        tools: None,
        text: None,
        cancel: &TurnCancel::new(),
        exec: &exec,
        mcp: &[],
        health: None,
        agui_dir: None,
        standing: "",
    })
    .await
    .unwrap();
    assert_eq!(out.reply, "the codex reply");
    let path = std::path::PathBuf::from(std::fs::read_to_string(&seen).unwrap());
    assert!(
        path.starts_with(&work) && path.parent() == Some(work.as_path()),
        "the reply file is {path:?}, not directly in the crewmate's work tree {work:?}"
    );
    assert!(!path.exists(), "the reply file is left behind");
}

/// `crew-runtime/` with the `codex-home` provisioning makes in it (`crew:crewmate 0750` and `1770`): what an isolated codex turn
/// renders hostd's files into.
fn provisioned_runtime(runtime: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let home = runtime.join("codex-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(runtime, std::fs::Permissions::from_mode(0o750)).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o1770)).unwrap();
}

// M2 of the security review of #962: when hostd cannot make the sealed codex home (the root helper is older than the directory,
// or the crewmate filled the disk), the turn does not run in the crewmate's own `~/.codex`: it fails and says why, and the
// engine never starts.
#[tokio::test]
async fn an_isolated_codex_turn_does_not_fall_back_to_the_crewmates_own_home() {
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let rig = crate::crew::spawn::testing::rig();
    let tmp = tempfile::tempdir().unwrap();
    let started = tmp.path().join("started");
    rig.engine(
        "codex",
        &format!("echo started > \"{}\"", started.display()),
    );
    let exec = Exec::isolated(rig.client.clone(), crate::crew::spawn::testing::USER.into());
    // No codex-home in it: nothing for hostd to render into.
    let runtime = tmp.path().join("crew-runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    let engine = EngineConfig {
        kind: "codex".into(),
        provider: None,
        base_url: None,
        model: None,
        settings: Default::default(),
    };
    let env = BTreeMap::new();
    let work = rig.work();
    let err = run_turn(TurnCtx {
        engine: &engine,
        session: CrewmateSession::default(),
        prompt: "go",
        crewmate_dir: &runtime,
        crewmate_id: "c1",
        hook_port: HOOK_PORT,
        hook_token: HOOK_TOKEN,
        pane_key: PANE_KEY,
        gate_nonce: "",
        extra_env: &env,
        work_dir: &work.to_string_lossy(),
        tools: None,
        cancel: &TurnCancel::new(),
        exec: &exec,
        mcp: &[],
        health: None,
        text: None,
        agui_dir: None,
        standing: "",
    })
    .await
    .err()
    .expect("the turn must fail");
    assert!(err.contains("sealed codex home"), "{err}");
    assert!(
        !started.exists(),
        "codex started in the crewmate's own home"
    );
}

// ─── Tool calls from each engine's own output ────────────────────────────────────────────────────────────
//
// What each engine prints for a small task that makes tool calls, replayed by a fake CLI through the real
// engine module. `testdata/{claude,opencode,omp}.jsonl` are RECORDED output of the real CLIs (claude 2.x
// `-p --output-format stream-json --verbose`, opencode 2.0.16 `run --format json`, omp `--mode rpc`; paths and
// account data removed, omp's bulky `message_update` and `trace` events dropped). `codex-from-schema.jsonl` is
// NOT recorded: the installed codex was over its usage limit when this was written, so it is built from the
// documented `codex exec --json` event schema (openai/codex `codex-rs/exec/src/exec_events.rs`, 0.172).

const CLAUDE_STREAM: &str = include_str!("testdata/claude.jsonl");
const CODEX_STREAM: &str = include_str!("testdata/codex-from-schema.jsonl");
const OPENCODE_STREAM: &str = include_str!("testdata/opencode.jsonl");
const OMP_STREAM: &str = include_str!("testdata/omp.jsonl");
/// A real omp 19.5.1 `--mode rpc` turn (a `bash` call, then the answer) against `testdata/fake_anthropic.mjs`, which reported
/// 11 input, 7 output, 5 cache-read and 3 cache-write tokens for each of the two model calls: the numbers differ, so a
/// field read from the wrong key shows. Recorded as printed; recorded again by running the real omp the same way.
pub(crate) const OMP_USAGE_STREAM: &str = include_str!("testdata/omp-usage.jsonl");

/// A fake CLI that prints `stream` the way `kind`'s real CLI does for a finished turn.
fn replay_cli(dir: &Path, kind: &str, stream: &str) -> std::path::PathBuf {
    let file = dir.join("stream.jsonl");
    std::fs::write(&file, stream).unwrap();
    let cat = format!("cat \"{}\"", file.display());
    let script = match kind {
        // omp reads its prompt on stdin first.
        "omp" => format!("read -r _prompt\n{cat}"),
        // The real `claude -p` refuses stream-json without --verbose.
        "claude" => format!(
            "case \"$*\" in *\"--output-format stream-json\"*--verbose*|*--verbose*\"--output-format stream-json\"*) ;; \
             *) echo 'Error: When using --print, --output-format=stream-json requires --verbose' >&2; exit 1;; esac\n{cat}"
        ),
        // The reply travels through `--output-last-message <file>`.
        "codex" => format!(
            "while [ $# -gt 0 ]; do [ \"$1\" = --output-last-message ] && echo 'Files: a.txt, b.rs' > \"$2\"; shift; done\n{cat}"
        ),
        _ => cat,
    };
    let path = dir.join(format!("replay-{kind}"));
    std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// One tool call as the sink was told of it: `(tool, input, output, failed)`.
type Call = (String, serde_json::Value, String, bool);

async fn replay(kind: &str, stream: &str) -> (super::TurnResult, Vec<Call>) {
    replay_with(kind, stream, None).await
}

async fn replay_with(
    kind: &str,
    stream: &str,
    text: Option<&super::TextSink<'_>>,
) -> (super::TurnResult, Vec<Call>) {
    let tmp = tempfile::tempdir().unwrap();
    let bin = replay_cli(tmp.path(), kind, stream);
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    TEST_ENGINE_PROGRAM.set(Some((kind.into(), bin.to_string_lossy().into_owned())));
    let calls = parking_lot::Mutex::new(Vec::<Call>::new());
    let sink = |ev: ToolEvent<'_>| {
        if let ToolEvent::Finished {
            tool,
            input,
            output,
            failed,
            ..
        } = ev
        {
            calls
                .lock()
                .push((tool.into(), input.clone(), output.into(), failed));
        }
    };
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let engine = EngineConfig {
        kind: kind.into(),
        provider: None,
        base_url: None,
        model: None,
        settings: Default::default(),
    };
    let out = run_turn(TurnCtx {
        engine: &engine,
        session: CrewmateSession::default(),
        prompt: "list the files",
        crewmate_dir: &tmp.path().join("crewmate"),
        crewmate_id: "c1",
        hook_port: HOOK_PORT,
        hook_token: HOOK_TOKEN,
        pane_key: PANE_KEY,
        gate_nonce: "",
        extra_env: &BTreeMap::new(),
        work_dir: work.to_str().unwrap(),
        tools: Some(&sink),
        text,
        cancel: &TurnCancel::new(),
        exec: &Exec::local(),
        mcp: &[],
        health: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    TEST_ENGINE_PROGRAM.set(None);
    let out = out.unwrap_or_else(|e| panic!("{kind}: the turn failed: {e}"));
    (out, calls.into_inner())
}

/// A call's command (or other first input string) and its verdict.
fn summary(calls: &[Call]) -> Vec<(&str, &str, bool)> {
    calls
        .iter()
        .map(|(tool, input, _, failed)| {
            let target = input.as_object().unwrap().values().find_map(|v| v.as_str());
            (tool.as_str(), target.unwrap(), *failed)
        })
        .collect()
}

// Incident #677: a headless claude printed one JSON result, so its task had no steps and no tool_call audit.
// With stream-json the tool_use/tool_result pairs are the calls (a failed one marked as such), and the reply,
// usage and session id still come from the result event.
#[tokio::test]
async fn claude_reports_each_tool_call_with_its_output_and_still_returns_the_reply() {
    let (out, calls) = replay("claude", CLAUDE_STREAM).await;
    assert_eq!(
        summary(&calls),
        [("Bash", "ls missing-dir", true), ("Bash", "ls -1", false)]
    );
    assert!(calls[0].2.contains("No such file"), "{:?}", calls[0]);
    assert_eq!(calls[1].2, "a.txt\nb.rs");
    assert!(!out.reply.is_empty());
    assert!(out.session.session_id.is_some_and(|s| s.len() > 8));
    let u = out.usage.expect("usage from the result event");
    assert!(u.input_tokens.is_some() && u.output_tokens.is_some_and(|n| n > 0));
    assert!(u.cost_usd.is_some_and(|c| c > 0.0), "{u:?}");
}

#[tokio::test]
async fn opencode_reports_each_tool_call_and_a_failed_command_is_failed() {
    let (out, calls) = replay("opencode", OPENCODE_STREAM).await;
    assert_eq!(
        summary(&calls),
        [("shell", "ls missing-dir", true), ("shell", "ls -1", false)]
    );
    assert_eq!(calls[1].2, "a.txt\nb.rs\n");
    // The reply is the last step's text (the stream ends with it, with no step_finish after it).
    assert!(out.reply.contains("a.txt"), "{:?}", out.reply);
    assert!(
        out.session
            .session_id
            .is_some_and(|s| s.starts_with("ses_"))
    );
    // The tokens of the steps that finished.
    let u = out.usage.expect("usage from step_finish");
    assert_eq!(u.input_tokens, Some(4577 + 4595));
}

#[tokio::test]
async fn omp_reports_each_tool_call_from_the_rpc_stream() {
    let (out, calls) = replay("omp", OMP_STREAM).await;
    assert_eq!(summary(&calls), [("bash", "ls -1", false)]);
    assert!(calls[0].2.starts_with("a.txt\nb.rs"), "{:?}", calls[0].2);
    assert!(!out.reply.is_empty());
}

// Incident (#692): omp's turns recorded no usage. It is on the assistant message of each model call (`message.usage`
// of a `message_end`), not on the event: the recorded turn made two calls (a tool call, then the answer), and the
// turn's usage is the two added up, cost included (omp reports `cost.total` in US dollars).
#[tokio::test]
async fn omp_records_the_tokens_and_cost_of_every_model_call_of_the_turn() {
    let (out, _) = replay("omp", OMP_STREAM).await;
    let u = out.usage.expect("usage from the assistant messages");
    assert_eq!(
        (u.input_tokens, u.output_tokens, u.cache_read, u.cache_write),
        (
            Some(4 + 2),
            Some(83 + 17),
            Some(17_826 + 27_865),
            Some(10_039 + 100)
        )
    );
    let cost = u.cost_usd.expect("omp reports the cost");
    assert!((cost - (0.0855532 + 0.006721)).abs() < 1e-9, "{cost}");
    assert_eq!(u.model.as_deref(), Some("cc/claude-opus-5-5"));
}

// #1059: the usage of a real omp turn is on the assistant message of each `message_end` (`input`, `output`, `cacheRead`,
// `cacheWrite`, `cost.total`), not at the top of the event. All four counts of both model calls reach the record, each on its
// own field.
#[tokio::test]
async fn a_recorded_real_omp_turn_gives_a_usage_record_with_all_four_counts() {
    let (out, _) = replay("omp", OMP_USAGE_STREAM).await;
    let u = out.usage.expect("usage from the assistant messages");
    assert_eq!(
        (u.input_tokens, u.output_tokens, u.cache_read, u.cache_write),
        (Some(22), Some(14), Some(10), Some(6))
    );
    let cost = u.cost_usd.expect("omp reports the cost");
    assert!((cost - 2.0 * 0.0002).abs() < 1e-9, "{cost}");
}

#[tokio::test]
async fn codex_reports_commands_patches_and_mcp_calls_and_not_messages() {
    let (out, calls) = replay("codex", CODEX_STREAM).await;
    // The `-lc` wrapper is taken off the command; reasoning and the agent's message are no calls.
    assert_eq!(
        summary(&calls),
        [
            ("Bash", "ls missing-dir", true),
            ("Bash", "ls -1", false),
            ("apply_patch", "/tmp/w/c.txt", false),
            ("mcp__atlas__atlas_status", "api", false),
        ]
    );
    assert_eq!(calls[0].2, "ls: missing-dir: No such file or directory\n");
    assert_eq!(calls[3].2, "api: running");
    assert_eq!(out.reply, "Files: a.txt, b.rs");
    assert_eq!(
        out.session.session_id.as_deref(),
        Some("0199a213-81c0-7800-8aa1-bbab2a035a53")
    );
    let u = out.usage.expect("usage from turn.completed");
    assert_eq!(
        (u.input_tokens, u.output_tokens, u.cache_read),
        (Some(24763), Some(122), Some(24448))
    );
}

// What a crewmate's engine loads. A user-level config (`~/.claude.json`, omp's `mcp.json`) can carry `atlas mcp` with no
// profile deciding what it starts (`atlas setup` writes it), so claude and omp are told to load the one server hostd
// rendered for the run; codex and opencode take that server under the name `atlas`, which replaces any entry of the
// same name in their own config (the `-c mcp_servers.atlas.*` overrides, the inline `mcp.atlas`).
#[tokio::test]
async fn claude_loads_only_the_server_hostd_rendered() {
    let seen = run_kind("claude", &[]).await;
    let at = |flag: &str| seen.argv.iter().position(|a| a == flag);
    let config = at("--mcp-config").expect("--mcp-config");
    assert_eq!(
        seen.argv.get(config + 2).map(String::as_str),
        Some("--strict-mcp-config"),
        "right after the config it names: {:?}",
        seen.argv
    );
    // The resource tools read a server's resources with no `mcp__` name and no prompt; the prompt (last) is not eaten.
    assert!(
        seen.argv
            .contains(&"--disallowedTools=ListMcpResourcesTool,ReadMcpResourceTool".to_string()),
        "{:?}",
        seen.argv
    );
}

// #1006: claude reads `.claude/settings.json`, `.claude/settings.local.json` and `~/.claude/settings.json` unless told
// otherwise, and a `permissions.allow` rule or hook in one of them runs a call without asking the permission-prompt
// tool, so hostd's decision never sees it. `--setting-sources ""` loads none of the three; the same flag goes through
// the spawn helper unchanged (an empty value is a real argument).
#[tokio::test]
async fn claude_is_told_to_read_no_settings_file_locally_and_through_the_helper() {
    for at in [Where::Local, Where::Helper] {
        let seen = run_kind_on("claude", &[], at).await;
        let flag = seen
            .argv
            .iter()
            .position(|a| a == "--setting-sources")
            .unwrap_or_else(|| panic!("no --setting-sources: {:?}", seen.argv));
        assert_eq!(
            seen.argv.get(flag + 1).map(String::as_str),
            Some(""),
            "{:?}",
            seen.argv
        );
        assert!(
            !seen.argv.iter().any(|a| a == "--settings"),
            "no settings file of hostd's to widen anything: {:?}",
            seen.argv
        );
    }
}

#[tokio::test]
async fn omp_loads_only_the_atlas_server_of_its_package() {
    let seen = run_kind("omp", &[]).await;
    let only = seen
        .argv
        .iter()
        .position(|a| a == "--only-mcp")
        .expect("--only-mcp");
    assert_eq!(
        seen.argv.get(only + 1).map(String::as_str),
        Some("atlas"),
        "{:?}",
        seen.argv
    );
    assert!(
        seen.argv.iter().any(|a| a == "--extension"),
        "{:?}",
        seen.argv
    );
}

// Measured on claude 2.1.340 against a stub MCP server named `atlas` with an `approve` tool: `--permission-prompt-tool mcp__atlas__approve`
// reaches the tool (it was asked about the `Bash` call), while the short form `atlas:approve` exits 1 with "MCP tool atlas:approve
// (passed via --permission-prompt-tool) not found. Available MCP tools: mcp__atlas__approve, mcp__atlas__ping". The full name is pinned.
#[tokio::test]
async fn claude_names_its_permission_prompt_tool_with_the_full_mcp_name() {
    let seen = run_kind("claude", &[]).await;
    let at = seen
        .argv
        .iter()
        .position(|a| a == "--permission-prompt-tool")
        .expect("--permission-prompt-tool");
    assert_eq!(seen.argv[at + 1], "mcp__atlas__approve", "{:?}", seen.argv);
}

// An omp discovers extensions (the user's `~/.omp/agent/extensions`, a repository's `.omp/extensions`) and one of them can open a
// dialog nobody answers; hostd's own package comes with `--extension`, which loads under `--no-extensions` too. Checked with
// omp 19.6.1 and a stub atlas MCP server: with `--no-extensions` the package's `.mcp.json` server still mounts and its tool runs.
#[tokio::test]
async fn omp_loads_hostds_package_and_discovers_no_other_extension() {
    let seen = run_kind("omp", &[]).await;
    assert!(
        seen.argv.iter().any(|a| a == "--no-extensions"),
        "{:?}",
        seen.argv
    );
    let ext = seen
        .argv
        .iter()
        .position(|a| a == "--extension")
        .expect("--extension");
    assert!(
        seen.argv[ext + 1].ends_with("omp-atlas"),
        "hostd's package is still loaded: {:?}",
        seen.argv
    );
}

// An omp older than `--only-mcp` (19.4.3) must not fail its turn over the flag it does not have: it is asked once
// (`engine::omp_mcp`) and, when its help does not name the flag, started without it. Two binaries, one of each.
#[tokio::test]
async fn an_omp_that_has_the_flag_gets_it_and_one_that_has_not_runs_without_it() {
    let new = run_kind("omp", &[]).await;
    assert!(new.argv.iter().any(|a| a == "--only-mcp"), "{:?}", new.argv);
    let old = run_kind_edited("omp", &[], Where::Local, &|s| {
        s.replace("--only-mcp <names>", "--no-extensions")
            .replace("19.4.9", "19.4.2")
    })
    .await;
    assert!(
        !old.argv.iter().any(|a| a == "--only-mcp"),
        "{:?}",
        old.argv
    );
    assert!(
        old.argv.iter().any(|a| a == "--extension"),
        "the turn still ran with its package: {:?}",
        old.argv
    );
}

// #946: the tokens of a turn RECORDED from the real codex, one recording per pinned release of `engines-real.yml`
// (`testdata/codex-0.172.0.jsonl`, `codex-0.177.1.jsonl`: `codex exec --json` against the scripted fake OpenAI model, the first line
// says the version and the date). The model reported 1200 + 1300 input tokens (1024 + 1152 of them cached) and 31 + 11 output
// tokens over two requests; the recorded `turn.completed` is codex's own sum, so the parser is checked against what the shipped
// codex prints: cached input is counted inside `input_tokens`, and `cache_write_input_tokens` is there (0) or absent by release.
// `crew::tests::engine_gate_real::the_real_codex_prints_the_tokens_of_a_turn_that_calls_a_tool` re-records them.
#[tokio::test]
async fn codex_records_the_tokens_of_a_turn_recorded_from_each_pinned_release() {
    for (version, stream) in [
        ("0.172.0", include_str!("testdata/codex-0.172.0.jsonl")),
        ("0.177.1", include_str!("testdata/codex-0.177.1.jsonl")),
    ] {
        let header: serde_json::Value =
            serde_json::from_str(stream.lines().next().unwrap()).unwrap();
        assert_eq!(
            header["version"], version,
            "the recording is of another release"
        );
        let (out, calls) = replay("codex", stream).await;
        let u = out
            .usage
            .unwrap_or_else(|| panic!("{version}: usage from turn.completed"));
        assert_eq!(
            (u.input_tokens, u.output_tokens, u.cache_read, u.cost_usd),
            (Some(2500), Some(42), Some(2176), None),
            "{version}"
        );
        assert!(
            out.session.session_id.is_some_and(|id| !id.is_empty()),
            "{version}"
        );
        assert_eq!(summary(&calls), [("Bash", "ls -1", false)], "{version}");
    }
}

// #1135: an omp turn whose cancel fired before its RPC started (a live upgrade ended the turns while this one was still preparing
// its package) starts no omp. The program is one that cannot start: a turn that tried to spawn it says "spawn failed", one that
// refused first says "cancelled".
#[tokio::test]
async fn an_omp_turn_cancelled_before_its_rpc_starts_runs_no_omp() {
    let tmp = tempfile::tempdir().unwrap();
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    TEST_ENGINE_PROGRAM.set(Some(("omp".into(), "/no/such/omp".into())));
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let cancel = TurnCancel::for_turn();
    cancel.fire();
    let out = run_turn(TurnCtx {
        engine: &EngineConfig {
            kind: "omp".into(),
            provider: None,
            base_url: None,
            model: None,
            settings: Default::default(),
        },
        session: CrewmateSession::default(),
        prompt: "do it",
        crewmate_dir: &tmp.path().join("crewmate"),
        crewmate_id: "c1",
        hook_port: HOOK_PORT,
        hook_token: HOOK_TOKEN,
        pane_key: PANE_KEY,
        gate_nonce: "",
        extra_env: &BTreeMap::new(),
        work_dir: work.to_str().unwrap(),
        tools: None,
        text: None,
        cancel: &cancel,
        exec: &Exec::local(),
        mcp: &[],
        health: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    TEST_ENGINE_PROGRAM.set(None);
    assert_eq!(out.err().as_deref(), Some("omp: cancelled"));
}

// The sample stream of OpenAI's own documentation of `codex exec --json` (https://developers.openai.com/codex/noninteractive,
// "Sample JSON stream"), kept verbatim in `testdata/codex-docs-sample.jsonl`: the vendor's published output. Its
// `turn.completed` has no `cache_write_input_tokens`: the tokens still count, and the missing field stays absent.
#[tokio::test]
async fn codex_records_the_tokens_of_the_vendors_published_sample() {
    let (out, _) = replay("codex", include_str!("testdata/codex-docs-sample.jsonl")).await;
    let u = out.usage.expect("usage from turn.completed");
    assert_eq!(
        (
            u.input_tokens,
            u.output_tokens,
            u.cache_read,
            u.cache_write,
            u.cost_usd
        ),
        (Some(24763), Some(122), Some(24448), None, None)
    );
    assert_eq!(
        out.session.session_id.as_deref(),
        Some("0199a213-81c0-7800-8aa1-bbab2a035a53")
    );
}

// The measurement behind that, kept as a test: the real `claude` starts its stdio MCP server with its own environment on top of
// the config's `env`. A fake Anthropic API (`testdata/fake_anthropic.mjs`) lets it run with no sign-in; the server
// (`testdata/env_dump_mcp.mjs`) writes what it was started with. Skipped where `claude` or `node` is not installed.
#[test]
fn the_real_claude_hands_its_own_env_to_its_mcp_server() {
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    let have = |p: &str| {
        Command::new(p)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if !have("claude") || !have("node") {
        eprintln!("skipped: needs claude and node on PATH");
        return;
    }
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/crew/engine/testdata");
    let tmp = tempfile::tempdir().unwrap();
    let mut api = Command::new("node")
        .arg(data.join("fake_anthropic.mjs"))
        .arg("[]")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut port = String::new();
    BufReader::new(api.stdout.take().unwrap())
        .read_line(&mut port)
        .unwrap();
    let dump = tmp.path().join("dump.json");
    let config = serde_json::json!({"mcpServers": {"atlas": {
        "command": "node",
        "args": [data.join("env_dump_mcp.mjs"), dump, "ATLAS_TURN_SECRET", "FROM_CONFIG"],
        "env": {"FROM_CONFIG": "the-config"},
    }}});
    std::fs::write(tmp.path().join("mcp.json"), config.to_string()).unwrap();
    let out = Command::new("claude")
        .current_dir(tmp.path())
        .args(["-p", "--output-format", "stream-json", "--verbose"])
        .arg("--mcp-config")
        .arg(tmp.path().join("mcp.json"))
        .args(["--strict-mcp-config", "--permission-mode", "default", "hi"])
        .env(
            "ANTHROPIC_BASE_URL",
            format!("http://127.0.0.1:{}", port.trim()),
        )
        .env("ANTHROPIC_API_KEY", "dummy")
        .env("ATLAS_TURN_SECRET", "from-the-engines-env")
        .output()
        .unwrap();
    let _ = api.kill();
    let _ = api.wait();
    let seen: serde_json::Value = serde_json::from_slice(
        &std::fs::read(&dump).unwrap_or_else(|e| panic!("the server never started: {e}\n{out:?}")),
    )
    .unwrap();
    assert_eq!(seen["FROM_CONFIG"], "the-config", "{seen}");
    assert_eq!(seen["ATLAS_TURN_SECRET"], "from-the-engines-env", "{seen}");
}

// ─── The reply as it is written (R12, #709) ──────────────────────────────────────────────────────────────
//
// `testdata/claude-partial.jsonl` is RECORDED: `claude -p --output-format stream-json --verbose
// --include-partial-messages` 2.1.332 for a reply of 491 characters (40 `text_delta` lines of about 12 characters, each
// in a 290-byte envelope; the init and hook lines trimmed). `testdata/omp-stream.jsonl` is RECORDED: `omp --mode rpc`
// message events of a 40-line reply (24 `text_delta`), the user's injected context removed.

const CLAUDE_PARTIAL: &str = include_str!("testdata/claude-partial.jsonl");
const OMP_STREAM_TEXT: &str = include_str!("testdata/omp-stream.jsonl");

/// What a sink was told of the text, in order: a delta is its text, the end of a message is `None`.
type Said = parking_lot::Mutex<Vec<Option<String>>>;

fn said_by(said: &Said) -> impl Fn(super::TextEvent<'_>) + Send + Sync + '_ {
    move |ev| {
        said.lock().push(match ev {
            super::TextEvent::Delta(t) => Some(t.to_string()),
            super::TextEvent::End => None,
        })
    }
}

#[tokio::test]
async fn claude_says_its_reply_as_the_partial_messages_arrive_and_the_turn_is_unchanged() {
    let said = Said::default();
    let sink = said_by(&said);
    let (out, _) = replay_with("claude", CLAUDE_PARTIAL, Some(&sink)).await;
    let said = said.lock().clone();
    let deltas: Vec<&String> = said.iter().flatten().collect();
    assert_eq!(deltas.len(), 40, "one per `text_delta` line");
    assert_eq!(
        deltas.iter().map(|d| d.as_str()).collect::<String>(),
        out.reply,
        "the pieces spell the reply"
    );
    assert_eq!(
        said.iter().filter(|s| s.is_none()).count(),
        1,
        "one message, ended once"
    );
    assert!(said.last().unwrap().is_none());

    // Nobody listening: the same reply, session and usage, from the same stream.
    let (plain, _) = replay("claude", CLAUDE_PARTIAL).await;
    assert_eq!(plain.reply, out.reply);
    assert_eq!(plain.session.session_id, out.session.session_id);
    assert!(plain.usage.is_some_and(|u| u.output_tokens.is_some()));
}

#[test]
fn only_the_crewmates_own_words_are_said_never_thinking_a_calls_input_or_a_sub_agent() {
    let delta = |ty: &str, key: &str, value: &str, parent: &str| {
        format!(
            r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"{ty}","{key}":"{value}"}}}},"session_id":"s","parent_tool_use_id":{parent},"uuid":"u"}}"#
        )
    };
    let said = super::claude::partial_text_for_test;
    // The one that is said.
    assert_eq!(
        said(&delta("text_delta", "text", "hello", "null")),
        Some(Some("hello".to_string()))
    );
    // Dropped from the output the turn parses, and never said.
    for line in [
        delta("thinking_delta", "thinking", "the user wants", "null"),
        delta("input_json_delta", "partial_json", "xyz", "null"),
        delta("signature_delta", "signature", "abc", "null"),
        delta("text_delta", "text", "a sub-agent speaking", "\"toolu_01\""),
    ] {
        assert_eq!(said(&line), Some(None), "{line}");
    }
    // Not a partial message: left in the output.
    assert_eq!(said(r#"{"type":"assistant","message":{}}"#), None);
    assert_eq!(said(r#"{"type":"result","result":"x"}"#), None);
}

#[tokio::test]
async fn omp_says_its_reply_from_the_assistant_messages_text_deltas() {
    let said = Said::default();
    let sink = said_by(&said);
    let mut stdin = tokio::io::sink();
    super::omp::drive_rpc_for_test(&mut stdin, OMP_STREAM_TEXT.as_bytes(), &sink)
        .await
        .unwrap();
    let said = said.lock().clone();
    let spoken: String = said.iter().flatten().map(String::as_str).collect();
    let lines: Vec<&str> = spoken.lines().collect();
    assert_eq!(lines.len(), 40, "{spoken}");
    assert_eq!(lines[0], "one");
    assert!(
        said.iter().flatten().count() >= 24,
        "a piece per text_delta"
    );
    assert_eq!(
        said.iter().filter(|s| s.is_none()).count(),
        1,
        "the user's and the custom message end are not the reply's"
    );
}

#[tokio::test]
async fn codex_and_opencode_say_a_message_whole_when_it_is_complete() {
    for (kind, stream, expect) in [
        ("codex", CODEX_STREAM, "Files: a.txt, b.rs"),
        ("opencode", OPENCODE_STREAM, ""),
    ] {
        let said = Said::default();
        let sink = said_by(&said);
        let _ = replay_with(kind, stream, Some(&sink)).await;
        let said = said.lock().clone();
        let pieces: Vec<&String> = said.iter().flatten().collect();
        assert!(!pieces.is_empty(), "{kind} said nothing");
        assert!(pieces.iter().all(|p| !p.is_empty()), "{kind}: {said:?}");
        assert_eq!(
            said.iter().filter(|s| s.is_none()).count(),
            pieces.len(),
            "{kind}: every message is ended"
        );
        if !expect.is_empty() {
            assert!(
                pieces.iter().any(|p| p.contains(expect)),
                "{kind}: {said:?}"
            );
        }
    }
}

// An engine that reads its stdin to the end before it starts (`opencode run` does, when stdin is not a terminal) must not wait
// for ever through the helper: the child's stdin is a socket, and hostd closes its end of it.
#[tokio::test]
async fn an_isolated_engine_that_reads_its_stdin_to_the_end_gets_the_end() {
    let rig = crate::crew::spawn::testing::rig();
    rig.engine("codex", "cat > /dev/null\necho got-eof");
    let exec = Exec::isolated(rig.client.clone(), crate::crew::spawn::testing::USER.into());
    let cmd = super::launch::Cmd::new("codex", rig.work().to_str().unwrap());
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        super::launch::output(&exec, cmd, &TurnCancel::new(), "codex"),
    )
    .await
    .expect("the engine waited for an EOF that never came")
    .unwrap();
    assert!(out.stdout.contains("got-eof"), "{}", out.stdout);
}

// An isolated opencode crewmate whose owner named an `OPENCODE_CONFIG` file needs the root helper to read it as the crewmate
// (`Request::ReadFile`). A helper that predates the request either closes the connection (a frame it cannot decode) or answers with
// an error; both fail the turn with the fix named, and nothing is started: running without the owner's provider would send the
// task to a model the owner never chose.
#[cfg(unix)]
#[tokio::test]
async fn an_owner_config_a_root_helper_cannot_read_fails_the_turn_and_names_the_fix() {
    use crate::crew::spawn::protocol::Response;
    use crate::crew::spawn::wire;
    use std::os::unix::net::UnixListener;

    for answers in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let sock = tmp.path().join("old-helper.sock");
        let listener = UnixListener::bind(&sock).unwrap();
        let seen = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = seen.clone();
        std::thread::spawn(move || {
            while let Ok((conn, _)) = listener.accept() {
                if let Ok(Some(_)) = wire::recv::<serde_json::Value>(&conn) {
                    counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if answers {
                        let reason = "unknown variant `ReadFile`".to_string();
                        let _ = wire::send(&conn, &Response::Error { reason }, &[]);
                    }
                }
                // Not answering: the connection closes, as it does for a request an older helper cannot decode.
            }
        });
        let exec = Exec::isolated(
            crate::crew::spawn::client::Client::at(&sock),
            crate::crew::spawn::testing::USER.into(),
        );
        let engine = EngineConfig {
            kind: "opencode".into(),
            provider: None,
            base_url: None,
            model: None,
            settings: Default::default(),
        };
        let env = BTreeMap::from([(
            "OPENCODE_CONFIG".to_string(),
            "/home/cm/oc.json".to_string(),
        )]);
        let dir = tmp.path().join("crewmate");
        std::fs::create_dir_all(&dir).unwrap();
        let cancel = TurnCancel::new();
        let out = run_turn(TurnCtx {
            engine: &engine,
            session: CrewmateSession::default(),
            prompt: "go",
            crewmate_dir: &dir,
            crewmate_id: "c1",
            hook_port: HOOK_PORT,
            hook_token: HOOK_TOKEN,
            pane_key: PANE_KEY,
            gate_nonce: "",
            extra_env: &env,
            work_dir: "/work",
            tools: None,
            cancel: &cancel,
            exec: &exec,
            mcp: &[],
            health: None,
            text: None,
            agui_dir: None,
            standing: "",
        })
        .await;
        let Err(e) = out else {
            panic!("a turn that could not read the owner's provider must not run");
        };
        assert!(
            e.contains("OPENCODE_CONFIG")
                && e.contains("atlas crew update")
                && e.contains("did not start"),
            "answers={answers}: {e}"
        );
        // The only thing the helper was ever asked is the read: no process was spawned.
        assert_eq!(
            seen.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "answers={answers}"
        );
    }
}

// An opencode session id says when the session was made (the gate-named session of a cut turn is only taken when it was made during
// the turn). The id is a real one of opencode 2.0.16, whose `session list` dates the session 1790346560204 ms.
#[test]
fn an_opencode_session_id_says_when_the_session_was_created() {
    use super::opencode::{session_created_ms36, session_created_within};
    let id = "ses_f27077d65ffeN77TcxWA48LGcf";
    let created: u64 = 1_790_346_560_204;
    let from_id = session_created_ms36(id).unwrap();
    // Its id was made a few milliseconds before the record (44 here), and it holds the time modulo 2^36.
    assert!(
        (created % (1 << 36)).abs_diff(from_id) < 1000,
        "{from_id} vs {}",
        created % (1 << 36)
    );
    assert!(session_created_within(id, created - 1000, created + 1000));
    assert!(!session_created_within(id, created + 1000, created + 5000));
    assert!(!session_created_within(id, created - 5000, created - 1000));
    // Not an id of opencode's: refused, never guessed at.
    for bad in [
        "",
        "ses-1",
        "ses_f27077d65ffeN77TcxWA48LG",
        "ses_zz7077d65ffeN77TcxWA48LGcf",
        "th_f27077d65ffeN77TcxWA48LGcf",
    ] {
        assert_eq!(session_created_ms36(bad), None, "{bad}");
        assert!(!session_created_within(bad, 0, u64::MAX / 2), "{bad}");
    }
}

// A turn that resumes a session and is cut at a held call before it printed anything still continues that session; a first turn
// that printed nothing has none (its gate may name one, `runner::suspend`).
#[test]
fn a_resumed_turn_cut_before_its_first_event_keeps_the_session_it_resumed() {
    let cancel = TurnCancel::new();
    cancel.stop();
    let resumed = CrewmateSession {
        session_id: Some("ses_old".into()),
        session_file: None,
        created_at: 1,
        fork: false,
    };
    let cut = super::cut_at_hold(&cancel, None, &resumed).unwrap();
    assert_eq!(cut.session.session_id.as_deref(), Some("ses_old"));
    let printed = super::cut_at_hold(&cancel, Some("ses_new".into()), &resumed).unwrap();
    assert_eq!(printed.session.session_id.as_deref(), Some("ses_new"));
    assert!(super::cut_at_hold(&cancel, None, &CrewmateSession::default()).is_none());
    assert!(super::cut_at_hold(&TurnCancel::new(), Some("ses_new".into()), &resumed).is_none());
}
