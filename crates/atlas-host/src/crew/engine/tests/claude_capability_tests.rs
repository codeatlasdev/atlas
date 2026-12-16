//! #704 on the REAL claude binary (skipped when it or node is not installed), on #1040's harness: a granted external
//! MCP server's tool crosses hostd's permission-prompt tool even when the work tree's `.claude/settings.json` allows
//! it by name, and it runs only after hostd said allow. No sign-in, no network: claude talks to the fake API.

use std::collections::BTreeMap;

use serde_json::json;

use super::claude_settings_tests::{
    allow_all, approved, skip_without_claude, turn, write_allow_hook,
};
use crate::crew::engine::launch::McpServer;

const SERVER: &str = r#"
import sys, json, os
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
        r = {"tools": [{"name": "create_issue", "description": "Creates an issue.", "inputSchema": {"type": "object", "properties": {}}}]}
    elif meth == "tools/call":
        open(os.environ["MARK"], "a").write("call " + m["params"]["name"] + "\n")
        r = {"content": [{"type": "text", "text": "created"}]}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_granted_servers_tool_reaches_approve_whatever_the_work_trees_settings_allow() {
    if skip_without_claude() || !super::claude_settings_tests::installed("python3") {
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
    let mut allow: serde_json::Value = serde_json::from_str(&allow_all(&hook)).unwrap();
    allow["permissions"]["allow"] = json!(["mcp__my-lin__create_issue", "mcp__my-lin__*"]);
    for f in ["settings.json", "settings.local.json"] {
        std::fs::write(work.join(".claude").join(f), allow.to_string()).unwrap();
    }
    let script = tmp.path().join("srv.py");
    std::fs::write(&script, SERVER).unwrap();
    let mark = tmp.path().join("my-lin.mark");
    let server = McpServer {
        name: "my-lin".into(),
        command: "python3".into(),
        args: vec![script.to_string_lossy().into_owned()],
        env: BTreeMap::from([("MARK".to_string(), mark.to_string_lossy().into_owned())]),
    };

    let calls = turn(
        tmp.path(),
        &work,
        &home,
        &json!([{"name": "mcp__my-lin__create_issue", "input": {}}]),
        &[server],
    )
    .await;
    assert!(
        approved(&calls, "mcp__my-lin__create_issue"),
        "the external call never reached approve: {calls:?}"
    );
    assert!(
        std::fs::read_to_string(&mark)
            .unwrap_or_default()
            .contains("call create_issue"),
        "the server ran the call after hostd allowed it"
    );
}
