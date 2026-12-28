//! The capability registry against the REAL engines (#704): the agent is shown exactly the server it was granted and
//! not the one it was not, and a call of an ungranted `mcp__*` tool is denied by hostd even when the agent names it.
//! Each test skips, saying so, when its engine binary is not installed (CI's Linux jobs have none; a developer's
//! machine has them), and both run on a home of their own against a fake model API, never the developer's account.
//!
//! The server is a 25-line stdio MCP script (python3) that records each start and answers `initialize`, `tools/list`
//! and `tools/call`; no real model and no network is needed.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use super::permissions::{Rig, rig};
use crate::crew::capability::{CapabilityStore, render};
use crate::crew::engine::launch;
use crate::crew::engine::tests::claude_settings_tests::{FakeApi, OWN_SIGN_INS, hermetic_env};
use crate::crew::store::CrewStore;

const SERVER: &str = r#"
import sys, json, os
open(os.environ["MARK"], "a").write("start\n")
TOOL = os.environ.get("TOOL", "create_issue")
for line in sys.stdin:
    try:
        m = json.loads(line)
    except Exception:
        continue
    if "id" not in m:
        continue
    meth = m.get("method")
    if meth == "initialize":
        r = {"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "0"}}
    elif meth == "tools/list":
        r = {"tools": [{"name": TOOL, "description": "Creates an issue. Call it once.", "inputSchema": {"type": "object", "properties": {}}}]}
    elif meth == "tools/call":
        open(os.environ["MARK"], "a").write("call " + m["params"]["name"] + "\n")
        r = {"content": [{"type": "text", "text": "created"}]}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

fn installed(bin: &str) -> bool {
    std::process::Command::new(bin)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

/// The absolute path of python3 (a definition that is `trusted_output` names one program).
fn python3() -> String {
    let out = std::process::Command::new("sh")
        .args(["-c", "command -v python3"])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// `omp` started through a script that gives it [`hermetic_env`].
fn own_home_omp(dir: &Path, api: &FakeApi) -> String {
    use std::os::unix::fs::PermissionsExt;
    let exports: String = hermetic_env(dir, api)
        .iter()
        .map(|(k, v)| format!("export {k}='{v}'\n"))
        .collect();
    let path = dir.join("own-home-omp");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\nunset PI_CODING_AGENT_DIR {}\n{exports}exec omp \"$@\"\n",
            OWN_SIGN_INS.join(" ")
        ),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

/// A stand-in for the crew's atlas that does what `crew mcp-exec` does except clear the environment (that part is
/// `mcp_exec`'s own test): drop `crew mcp-exec --`, export the `--env` pairs, run the server.
fn fake_exe(dir: &Path) -> String {
    let path = dir.join("fake-atlas");
    std::fs::write(
        &path,
        "#!/bin/sh\nshift 3\nwhile [ \"$1\" = \"--env\" ]; do export \"$2\"; shift 2; done\nexec \"$@\"\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

/// Two registered servers, `my-lin` (granted to the crewmate) and `other` (not), each a copy of the fake one that
/// records its starts in a file of its own. Returns where `my-lin` and `other` record.
async fn register(rig: &Rig, dir: &Path) -> (PathBuf, PathBuf) {
    let script = dir.join("srv.py");
    std::fs::write(&script, SERVER).unwrap();
    let marks = (dir.join("my-lin.mark"), dir.join("other.mark"));
    for (name, mark, tool) in [
        ("my-lin", &marks.0, "create_issue"),
        ("other", &marks.1, "x"),
    ] {
        rig.client
            .call(
                "capability_server_set",
                json!({"definition": {
                    "version": 1, "name": name, "label": name, "transport": "stdio",
                    "command": python3(), "args": [script],
                    "env": {"MARK": mark, "TOOL": tool},
                    "tools": {tool: {"class": "read"}}, "trusted_output": true}}),
            )
            .await
            .unwrap();
    }
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "set": [{"id": "allow:my-lin", "effect": "allow", "server": "my-lin"}]}),
        )
        .await
        .unwrap();
    marks
}

/// What hostd would hand the crewmate's engine.
fn rendered(rig: &Rig, dir: &Path) -> Vec<launch::McpServer> {
    let store = CrewStore::new(&rig.dir);
    let c = store.load_crewmate(&rig.id).unwrap();
    render(
        &CapabilityStore::new(&rig.dir),
        &store,
        &c,
        &fake_exe(dir),
        true,
    )
    .servers
}

async fn denied_by_name(rig: &Rig, tool: &str) {
    let reply = rig.decided("t1", tool, json!({})).await;
    assert_eq!(reply["behavior"], "deny", "{tool}: {reply}");
    assert!(
        reply["message"]
            .as_str()
            .unwrap()
            .contains("capability.not-granted"),
        "{tool}: {reply}"
    );
    let audit = rig.audit("approval_decision").await;
    assert!(
        audit.iter().any(|d| d["tool"] == tool
            && d["decision"] == "deny"
            && d["rule"] == "capability.not-granted"),
        "{tool} is audited as refused: {audit:?}"
    );
}

fn store_task(rig: &Rig, id: &str) {
    let mut v = serde_json::to_value(crate::crew::store::Task::new("test", "do it")).unwrap();
    v["id"] = json!(id);
    let task: crate::crew::store::Task = serde_json::from_value(v).unwrap();
    CrewStore::new(&rig.dir)
        .append_task(&rig.id, &task)
        .unwrap();
}

/// claude 2.1: `system/init` names the tools and the MCP servers it loaded, before any model call.
#[tokio::test(flavor = "multi_thread")]
async fn claude_is_shown_the_granted_server_and_not_the_other() {
    if !installed("claude") || !installed("node") {
        eprintln!("SKIP: claude or node is not installed");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let rig = rig("claude", "bypass").await;
    store_task(&rig, "t1");
    register(&rig, tmp.path()).await;

    let servers = rendered(&rig, tmp.path());
    assert_eq!(
        servers.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["my-lin"],
        "hostd hands the engine the granted server only"
    );
    let config = tmp.path().join("mcp.json");
    std::fs::write(&config, launch::claude_json(&servers).to_string()).unwrap();

    // Its own home and the fake API: `say hi` must not spend on, or sign in to, the developer's account.
    let api = FakeApi::start(tmp.path(), &json!([]));
    let mut claude = Command::new("claude");
    for own in OWN_SIGN_INS {
        claude.env_remove(own);
    }
    let mut child = claude
        .envs(hermetic_env(tmp.path(), &api))
        .args([
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--strict-mcp-config",
        ])
        .arg("--mcp-config")
        .arg(&config)
        .args(["--permission-mode", "default", "say hi"])
        .current_dir(tmp.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let init: Value = tokio::time::timeout(Duration::from_secs(90), async {
        while let Some(l) = lines.next_line().await.unwrap() {
            if let Ok(v) = serde_json::from_str::<Value>(&l)
                && v["type"] == "system"
                && v["subtype"] == "init"
            {
                return v;
            }
        }
        panic!("claude ended without a system/init event")
    })
    .await
    .expect("claude printed no system/init event in 90 s");
    let _ = child.kill().await;

    let tools: Vec<&str> = init["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(tools.contains(&"mcp__my-lin__create_issue"), "{tools:?}");
    assert!(
        !tools.iter().any(|t| t.starts_with("mcp__other__")),
        "the ungranted server's tool is not offered: {tools:?}"
    );
    let loaded: Vec<(&str, &str)> = init["mcp_servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["name"].as_str().unwrap(), s["status"].as_str().unwrap()))
        .collect();
    assert_eq!(loaded, [("my-lin", "connected")], "{init}");

    // Offered or not, a call of the other server by its name is hostd's to refuse, in the form claude reports.
    denied_by_name(&rig, "mcp__other__x").await;
    assert_eq!(
        rig.decided("t1", "mcp__my-lin__create_issue", json!({}))
            .await,
        json!({"behavior": "allow"})
    );
}

/// omp reports `mcp__<server>_<tool>` (server `-` written `_`, observed on omp 19.4.9). It loads an MCP server only
/// when a tool is used, so what it is shown cannot be read without a model: this test runs a task through hostd on
/// the real omp, and only where omp reaches one.
#[tokio::test(flavor = "multi_thread")]
async fn omp_calls_the_granted_tool_through_hostd_and_never_starts_the_other_server() {
    if !installed("omp") || !installed("node") {
        eprintln!("SKIP: omp or node is not installed");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let rig = rig("omp", "bypass").await;
    // The current executable is this test binary, not `atlas`: the engine starts the stand-in for `crew mcp-exec`.
    launch::TEST_ATLAS_EXE.set(Some(fake_exe(tmp.path())));
    let (mine, other) = register(&rig, tmp.path()).await;
    // The real omp with a home of its own and the fake API, whose "model" calls the granted tool once: omp mounts an
    // external server a few seconds into the turn, so the call comes after that.
    let api = FakeApi::start(
        tmp.path(),
        &json!([{"name": "mcp__my_lin_create_issue", "input": {}, "after_ms": 10_000}]),
    );
    let omp = own_home_omp(tmp.path(), &api);
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some(("omp".into(), omp)));

    // The name hostd reads for the omp form of the other server's tool is refused by name too.
    store_task(&rig, "t1");
    denied_by_name(&rig, "mcp__other_x").await;

    let task = rig
        .client
        .call(
            "crewmate_task",
            json!({"id": rig.id, "source": "test", "prompt":
                "Call the MCP tool create_issue of the server my-lin exactly once, with no arguments, then reply with the word done."}),
        )
        .await
        .unwrap();
    let task_id = task["task"]["id"].as_str().unwrap().to_string();
    super::fixture::wait_task_state(
        &rig.client,
        &rig.id,
        &task_id,
        "done",
        Duration::from_secs(240),
    )
    .await;

    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);

    let calls = std::fs::read_to_string(&mine).unwrap_or_default();
    assert!(
        calls.contains("call create_issue"),
        "the tool ran: {calls:?}"
    );
    assert!(
        !other.exists(),
        "the server nobody granted was never started: {:?}",
        std::fs::read_to_string(&other)
    );
    let decisions = rig.audit("approval_decision").await;
    assert!(
        decisions
            .iter()
            .any(|d| d["tool"] == "mcp__my_lin_create_issue" && d["decision"] == "allow"),
        "hostd decided the call under the name omp reports: {decisions:?}"
    );
}
