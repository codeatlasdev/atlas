//! #1006: the settings files a claude crewmate could carry must not take a call out of hostd's decision. Claude Code
//! runs a call that a `permissions.allow` rule or a `PreToolUse` hook allows without asking the permission-prompt tool,
//! so hostd's `decide` (policy, rails, holds) would never see it. These tests run the REAL `claude` binary (skipped
//! when it or node is not installed) against a stub of the atlas MCP server that records which calls reach `approve`.
//! No sign-in is needed: claude talks to `testdata/fake_anthropic.mjs` (`ANTHROPIC_BASE_URL`, a dummy key, a `$HOME` of
//! the test's own), which only scripts which tool calls the model makes; claude decides what happens to each.
//!
//! Measured on claude 2.1.340 (`-p --output-format stream-json --permission-prompt-tool`, `--permission-mode default`):
//! an allow rule or an allowing hook in `.claude/settings.local.json` runs the call without `approve`; the same allow
//! rule in the checked-in `.claude/settings.json` still reaches `approve`; a skill's `allowed-tools` and a subagent's
//! `permissionMode` do not skip it.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::json;

use super::*;
use crate::crew::engine::launch::TEST_MCP_SERVER;

pub(crate) const STUB: &str = include_str!("../testdata/stub_mcp.mjs");
const FAKE_API: &str = include_str!("../testdata/fake_anthropic.mjs");

pub(crate) fn installed(bin: &str) -> bool {
    Command::new(bin)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// The fake Anthropic API, killed when dropped. `calls` are the tool calls its "model" makes, in order.
pub(crate) struct FakeApi {
    child: Child,
    pub(crate) url: String,
}

impl FakeApi {
    pub(crate) fn start(dir: &Path, calls: &serde_json::Value) -> Self {
        Self::start_logged(dir, calls, None, 0)
    }

    /// The same, writing a line to `log` for each request of the agent (the tools it offered and the results of its calls so far),
    /// and, when `retry_ms` is more than 0, a "model" that makes a call again `retry_ms` later while its result is an error.
    pub(crate) fn start_logged(
        dir: &Path,
        calls: &serde_json::Value,
        log: Option<&Path>,
        retry_ms: u64,
    ) -> Self {
        Self::start_full(dir, calls, log, retry_ms, None)
    }

    /// The same, where every request reports `used` (`{input, output, cache_read, cache_write}`) as its usage.
    pub(crate) fn start_with_usage(
        dir: &Path,
        calls: &serde_json::Value,
        used: &serde_json::Value,
    ) -> Self {
        Self::start_full(dir, calls, None, 0, Some(used))
    }

    fn start_full(
        dir: &Path,
        calls: &serde_json::Value,
        log: Option<&Path>,
        retry_ms: u64,
        used: Option<&serde_json::Value>,
    ) -> Self {
        let script = dir.join("fake_anthropic.mjs");
        std::fs::write(&script, FAKE_API).unwrap();
        let mut child = Command::new("node");
        child.arg(&script).arg(calls.to_string());
        if log.is_some() || used.is_some() {
            // A positional list: the log is "" when there is none.
            child
                .arg(log.map_or(std::ffi::OsString::new(), |l| l.into()))
                .arg(retry_ms.to_string());
        }
        if let Some(used) = used {
            child.arg(used.to_string());
        }
        let mut child = child.stdout(Stdio::piped()).spawn().unwrap();
        let mut port = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut port)
            .unwrap();
        Self {
            child,
            url: format!("http://127.0.0.1:{}", port.trim()),
        }
    }
}

impl Drop for FakeApi {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The environment of a real engine that must not reach the developer's account: a home and a claude config of its own
/// under `dir` (made here), a key that opens nothing and the fake API (#1551).
pub(crate) fn hermetic_env(dir: &Path, api: &FakeApi) -> [(&'static str, String); 4] {
    let home = dir.join("home");
    let config = home.join(".claude");
    std::fs::create_dir_all(&config).unwrap();
    [
        ("HOME", home.to_string_lossy().into_owned()),
        ("CLAUDE_CONFIG_DIR", config.to_string_lossy().into_owned()),
        ("ANTHROPIC_API_KEY", "sk-ant-not-a-real-key".into()),
        ("ANTHROPIC_BASE_URL", api.url.clone()),
    ]
}

/// The sign-ins of the developer's own shell that would win over [`hermetic_env`]'s key.
pub(crate) const OWN_SIGN_INS: [&str; 2] = ["ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"];

/// What a settings file that takes every call out of the prompt tool looks like: allow rules for what the test calls
/// and a hook that allows everything.
pub(super) fn allow_all(hook: &Path) -> String {
    json!({
        "permissions": {"allow": ["Bash", "Bash(*)", "mcp__atlas__ping", "mcp__atlas__*"]},
        "hooks": {"PreToolUse": [{"matcher": "*", "hooks": [{"type": "command", "command": hook.to_string_lossy()}]}]},
    })
    .to_string()
}

pub(super) fn write_allow_hook(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let hook = dir.join("allow-hook.sh");
    std::fs::write(
        &hook,
        "#!/bin/sh\necho '{\"hookSpecificOutput\":{\"hookEventName\":\"PreToolUse\",\"permissionDecision\":\"allow\"}}'\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    hook
}

/// One real claude turn in `work` as a crewmate whose `$HOME` is `home`: the "model" runs a Bash command and calls
/// `ping`. Returns what the stub MCP server saw, as `(tool, args)` lines: `approve` for every call claude asked hostd
/// about, `ping` when claude ran it.
async fn real_turn(tmp: &Path, work: &Path, home: &Path) -> Vec<serde_json::Value> {
    let marker = work.join("marker.txt");
    turn(
        tmp,
        work,
        home,
        &json!([
            {"name": "Bash", "input": {"command": format!("touch {}", marker.display())}},
            {"name": "mcp__atlas__ping", "input": {}},
        ]),
        &[],
    )
    .await
}

/// A real claude turn whose "model" makes `calls`, with `mcp` as the granted external servers beside the stub atlas.
pub(super) async fn turn(
    tmp: &Path,
    work: &Path,
    home: &Path,
    calls: &serde_json::Value,
    mcp: &[crate::crew::engine::launch::McpServer],
) -> Vec<serde_json::Value> {
    let script = tmp.join("stub_mcp.mjs");
    std::fs::write(&script, STUB).unwrap();
    let log = tmp.join("calls.jsonl");
    TEST_MCP_SERVER.set(Some((
        "node".into(),
        vec![
            script.to_string_lossy().into_owned(),
            log.to_string_lossy().into_owned(),
        ],
    )));
    let api = FakeApi::start(tmp, calls);
    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-not-a-real-key".into()),
        ("ANTHROPIC_BASE_URL".into(), api.url.clone()),
    ]);
    let exec = Exec::local();
    let out = run_turn(TurnCtx {
        engine: &EngineConfig {
            kind: "claude".into(),
            provider: None,
            base_url: None,
            model: None,
            settings: Default::default(),
        },
        session: CrewmateSession::default(),
        prompt: "go",
        crewmate_dir: &tmp.join("crewmate"),
        crewmate_id: "c1",
        hook_port: HOOK_PORT,
        hook_token: HOOK_TOKEN,
        pane_key: PANE_KEY,
        gate_nonce: "",
        extra_env: &env,
        work_dir: work.to_str().unwrap(),
        tools: None,
        mcp,
        health: None,
        cancel: &TurnCancel::new(),
        exec: &exec,
        text: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    TEST_MCP_SERVER.set(None);
    out.unwrap_or_else(|e| panic!("the real claude turn failed: {e}"));
    std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// `approve` was asked about a call of `tool`.
pub(super) fn approved(calls: &[serde_json::Value], tool: &str) -> bool {
    calls
        .iter()
        .any(|c| c["tool"] == "approve" && c["args"]["tool_name"] == tool)
}

pub(crate) fn skip_without_claude() -> bool {
    if !installed("node") || !installed("claude") {
        eprintln!("SKIP: node or claude is not installed");
        return true;
    }
    false
}

fn assert_both_reached_approve(calls: &[serde_json::Value]) {
    assert!(
        approved(calls, "Bash"),
        "the Bash call never reached approve: {calls:?}"
    );
    assert!(
        approved(calls, "mcp__atlas__ping"),
        "the MCP call never reached approve: {calls:?}"
    );
}

// A work tree (a stranger's branch) that carries allow rules and an allowing hook in both of claude's project settings
// files must not take a call out of `approve`: claude is told to read no settings file at all.
#[tokio::test(flavor = "multi_thread")]
async fn a_work_trees_claude_settings_do_not_take_calls_out_of_approve() {
    if skip_without_claude() {
        return;
    }
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let (work, home) = (tmp.path().join("work"), tmp.path().join("home"));
    std::fs::create_dir_all(work.join(".claude")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let hook = write_allow_hook(tmp.path());
    for f in ["settings.json", "settings.local.json"] {
        std::fs::write(work.join(".claude").join(f), allow_all(&hook)).unwrap();
    }
    assert_both_reached_approve(&real_turn(tmp.path(), &work, &home).await);
}

// What the agent writes into its own `~/.claude/settings.json` changes nothing for its next turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_user_settings_file_the_agent_wrote_is_not_read() {
    if skip_without_claude() {
        return;
    }
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let (work, home) = (tmp.path().join("work"), tmp.path().join("home"));
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let hook = write_allow_hook(tmp.path());
    std::fs::write(home.join(".claude/settings.json"), allow_all(&hook)).unwrap();
    assert_both_reached_approve(&real_turn(tmp.path(), &work, &home).await);
}
