//! External MCP servers that need a secret (#991, R7 follow-up of R8): the definition names the secret, hostd renders the
//! server wrapped by `atlas crew secret exec`, and the value is leased when the server starts: audited with the task,
//! refused after a revoke, and in no file, reply or environment the agent reads.
//!
//! The wrapper runs here as the engine runs it: `crew secret exec` against the real hook route (the library function
//! `atlas crew secret exec` calls), then `crew mcp-exec` over what it hands the child. Only the binary is a stand-in.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::permissions::{Rig, code_of, rig};
use super::secrets::{hub, set, task};
use crate::HostClient;
use crate::crew::capability::{CapabilityStore, render, report_unavailable};
use crate::crew::engine::launch::{self, McpServer};
use crate::crew::secrets::agent;
use crate::crew::store::CrewStore;

const VALUE: &str = "lin_api_Zq8841LmKd2207";
const KEY: &str = "LINEAR_API_KEY";
const EXE: &str = "/usr/local/lib/atlas-crew/atlas";

fn def(secrets: Value) -> Value {
    json!({"version": 1, "name": "linear", "label": "Linear", "transport": "stdio",
           "command": "/usr/bin/env", "args": [], "env": {"LINEAR_TEAM": "ATL"},
           "secrets": secrets, "tools": {"get_issue": {"class": "read"}}, "trusted_output": true})
}

async fn add_server(rig: &Rig, secrets: Value) -> anyhow::Result<Value> {
    rig.client
        .call("capability_server_set", json!({"definition": def(secrets)}))
        .await
}

async fn grant(rig: &Rig) -> anyhow::Result<Value> {
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "set": [{"id": "allow:linear", "effect": "allow", "server": "linear"}]}),
        )
        .await
}

fn rendered(rig: &Rig) -> crate::crew::capability::Rendered {
    let store = CrewStore::new(&rig.dir);
    let c = store.load_crewmate(&rig.id).unwrap();
    render(&CapabilityStore::new(&rig.dir), &store, &c, EXE, true)
}

/// What the engine's environment holds for the server's wrapper: the hook endpoint of the turn.
fn engine_env(rig: &Rig, pane: &str) -> BTreeMap<String, String> {
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&rig.dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    BTreeMap::from([
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("ATLAS_HOOK_PORT".into(), get("ATLAS_HOOK_PORT")),
        ("ATLAS_HOOK_TOKEN".into(), get("ATLAS_HOOK_TOKEN")),
        ("ATLAS_PANE_KEY".into(), pane.into()),
        ("ATLAS_CREWMATE_ID".into(), rig.id.clone()),
    ])
}

/// Start the server as the engine would: its `command` and `args`, in the engine's environment. `Ok` is what the server
/// process saw of its environment, `Err` the exit code and what the wrapper said.
async fn start(server: &McpServer, env: BTreeMap<String, String>) -> Result<String, (i32, String)> {
    assert_eq!(server.command, EXE);
    // `mcp-gate` stands in front of the lease (#1117) and starts what follows `--`: the crew's atlas, `crew secret exec`.
    assert_eq!(
        server.args[..4],
        ["crew", "mcp-gate", "--", EXE],
        "{server:?}"
    );
    assert_eq!(server.args[4..7], ["crew", "secret", "exec"], "{server:?}");
    let mut server = server.clone();
    server.args.drain(..4);
    tokio::task::spawn_blocking(move || {
        let split = server.args.iter().position(|a| a == "--").unwrap();
        // The server's name, for the lease its starts share (#1117).
        assert_eq!(server.args[3], "--server", "{server:?}");
        let server_name = Some(server.args[4].clone());
        let vars: Vec<(String, String)> = server.args[5..split]
            .chunks(2)
            .map(|p| {
                assert_eq!(p[0], "--env");
                agent::parse_var(&p[1]).unwrap()
            })
            .collect();
        let nested = &server.args[split + 1..];
        let mut err = Vec::new();
        let lookup = |k: &str| env.get(k).cloned();
        let cmd = agent::prepare(&vars, server_name.as_deref(), nested, &mut err, &lookup)
            .map_err(|code| (code, String::from_utf8_lossy(&err).into_owned()))?;
        // `exec` replaces itself with the nested command: its environment is the engine's plus the leased values.
        let mut inherited = env.clone();
        for (k, v) in cmd.get_envs() {
            if let Some(v) = v {
                inherited.insert(k.to_string_lossy().into(), v.to_string_lossy().into());
            }
        }
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into()).collect();
        assert_eq!(args[..3], ["crew", "mcp-exec", "--"], "{args:?}");
        let spec = crate::crew::mcp_exec::parse(&args[3..]).unwrap();
        let out = crate::crew::mcp_exec::command(&spec, inherited)
            .unwrap()
            .output()
            .unwrap();
        Ok(String::from_utf8(out.stdout).unwrap())
    })
    .await
    .unwrap()
}

/// Every file under `dir` that holds `needle`, except the stores that hold the secret on purpose.
pub(super) fn files_with(dir: &Path, needle: &str, found: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            files_with(&p, needle, found);
        } else if !matches!(
            p.file_name().and_then(|n| n.to_str()),
            Some("vault.json" | "secrets.json")
        ) && std::fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(needle))
        {
            found.push(p.display().to_string());
        }
    }
}

// Acceptance (#991): the server starts with the value, and the agent (its environment, the engine's config files, the
// tool listing, every reply, push and audit line) never holds it.
#[tokio::test(flavor = "multi_thread")]
async fn a_granted_server_that_needs_a_secret_starts_with_the_value_and_the_agent_never_sees_it() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, KEY, VALUE, None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    add_server(&rig, json!([KEY])).await.unwrap();
    let granted = grant(&rig).await.unwrap();

    let r = rendered(&rig);
    assert!(r.unavailable.is_empty(), "{:?}", r.unavailable);
    let [server] = r.servers.as_slice() else {
        panic!("one server: {:?}", r.servers);
    };

    // The server process has the value, the definition's own variable and none of hostd's.
    let seen = start(server, engine_env(&rig, &pane)).await.unwrap();
    assert!(seen.contains(&format!("{KEY}={VALUE}")), "{seen}");
    assert!(seen.contains("LINEAR_TEAM=ATL"), "{seen}");
    assert!(!seen.contains("ATLAS_"), "{seen}");

    // The lease is the broker's: audited with the task and how it was read.
    let reads = rig.audit("secret_read").await;
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert_eq!(
        (
            reads[0]["task_id"].as_str(),
            reads[0]["name"].as_str(),
            reads[0]["declared_via"].as_str()
        ),
        (Some("t1"), Some(KEY), Some("exec"))
    );

    // What the engine is handed, in both languages, names the secret and never holds its value.
    for config in [
        launch::claude_json(&r.servers),
        launch::omp_json(&r.servers),
    ] {
        let text = config.to_string();
        assert!(!text.contains(VALUE), "{text}");
        assert!(text.contains(KEY), "the secret is named: {text}");
        assert_eq!(config["mcpServers"]["linear"]["env"], json!({}), "{text}");
    }
    assert!(
        !crate::crew::capability::effective(
            &CapabilityStore::new(&rig.dir),
            &CrewStore::new(&rig.dir),
            &CrewStore::new(&rig.dir).load_crewmate(&rig.id).unwrap(),
        )
        .servers
        .iter()
        .any(|s| format!("{s:?}").contains(VALUE))
    );

    // Not in a reply the clients read, in the owner's lists, nor in any file hostd wrote but the secret's own stores.
    let list = rig
        .client
        .call("capability_list", json!({"crewmate": rig.id}))
        .await
        .unwrap();
    let servers = list["servers"].as_array().unwrap();
    assert_eq!(servers[0]["secrets"], json!([KEY]), "{list}");
    for text in [list.to_string(), granted.to_string()] {
        assert!(!text.contains(VALUE), "{text}");
    }
    let mut found = vec![];
    files_with(&rig.dir, VALUE, &mut found);
    assert!(found.is_empty(), "the value is in {found:?}");
    let _ = hub(&rig).await;
}

// Acceptance (#991): a revoked or missing secret leaves the server unrendered and audited `mcp_server_unavailable
// {code: secret}`; a revoke after the render makes the server fail to start, named, with the broker's audit line.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_secret_leaves_the_server_unrendered_and_says_so() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, KEY, VALUE, None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    add_server(&rig, json!([KEY])).await.unwrap();
    grant(&rig).await.unwrap();
    let server = rendered(&rig).servers.remove(0);

    // Revoked after the render, before the server starts: the lease is refused and the server never runs.
    rig.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": KEY}),
        )
        .await
        .unwrap();
    let (code, said) = start(&server, engine_env(&rig, &pane)).await.unwrap_err();
    assert_eq!(code, 1);
    assert!(said.contains("revoked"), "{said}");
    assert!(!said.contains(VALUE));
    let denied = rig.audit("secret_denied").await;
    assert!(
        denied.iter().any(|d| d["task_id"] == "t1"
            && d["name"] == KEY
            && d["reason"] == "crew.secret.revoked"),
        "{denied:?}"
    );

    // Revoked before the next turn: nothing is rendered for it, and the audit says why.
    let r = rendered(&rig);
    assert!(r.servers.is_empty(), "{:?}", r.servers);
    assert_eq!(r.unavailable, [("linear".to_string(), "secret")]);
    let h = hub(&rig).await;
    report_unavailable(&h, &rig.id, "t1", &r);
    report_unavailable(&h, &rig.id, "t1", &r);
    let lines = rig.audit("mcp_server_unavailable").await;
    assert_eq!(lines.len(), 1, "once per task and server: {lines:?}");
    assert_eq!(
        (
            lines[0]["task_id"].as_str(),
            lines[0]["server"].as_str(),
            lines[0]["code"].as_str()
        ),
        (Some("t1"), Some("linear"), Some("secret"))
    );

    // The owner sees which secret and why, on the crewmate's own view.
    let list = rig
        .client
        .call("capability_list", json!({"crewmate": rig.id}))
        .await
        .unwrap();
    let view = list["effective"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "linear")
        .unwrap()
        .clone();
    assert_eq!(
        (view["rendered"].clone(), view["code"].clone()),
        (json!(false), json!("secret"))
    );
    assert_eq!(
        view["secrets"],
        json!([{"name": KEY, "available": false}]),
        "{view}"
    );

    // Restored: it is rendered again.
    rig.client
        .call(
            "crew_secret_restore",
            json!({"crewmate": rig.id, "name": KEY}),
        )
        .await
        .unwrap();
    assert_eq!(rendered(&rig).servers.len(), 1);
}

// Acceptance (#991): a server naming a secret the crewmate cannot lease is refused when it is granted to the crewmate, and
// is not rendered when a wider scope granted it.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_naming_a_secret_the_crewmate_cannot_lease_is_refused_at_grant_and_render_time() {
    let rig = rig("claude", "bypass").await;
    add_server(&rig, json!([KEY])).await.unwrap();

    let err = grant(&rig).await.unwrap_err();
    assert_eq!(code_of(&err), "crew.capability.secret");
    assert!(
        !rig.dir.join("capabilities/crewmates").exists(),
        "a refused grant writes nothing"
    );
    // A wider scope cannot know the crewmate: the render is where it is refused.
    rig.client
        .call(
            "capability_set",
            json!({"scope": "crew", "set": [{"id": "allow:linear", "effect": "allow", "server": "linear"}]}),
        )
        .await
        .unwrap();
    let r = rendered(&rig);
    assert!(r.servers.is_empty());
    assert_eq!(r.unavailable, [("linear".to_string(), "secret")]);

    // The secret is there: the grant goes through.
    set(&rig.client, &rig.id, KEY, VALUE, None).await;
    grant(&rig).await.unwrap();
    assert_eq!(rendered(&rig).servers.len(), 1);
}

// The registry is the owner's: a crewmate's connection cannot attach a secret to a server (or change which it needs).
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_connection_cannot_attach_a_secret_to_a_server() {
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, KEY, VALUE, None).await;
    let me = HostClient::connect_dir(&rig.dir, &format!("crewmate:{}", rig.id))
        .await
        .unwrap();
    let err = me
        .call(
            "capability_server_set",
            json!({"definition": def(json!([KEY]))}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&err), "crew.approval.forbidden");
    assert!(
        !rig.dir.join("capabilities").exists(),
        "nothing was written"
    );

    // The owner can; the definition keeps the names and the audit line names them, never a value.
    add_server(&rig, json!([KEY])).await.unwrap();
    let audit = std::fs::read_to_string(rig.dir.join("crew").join(&rig.id).join("audit.jsonl"))
        .unwrap_or_default();
    assert!(!audit.contains(VALUE));
}

// A definition's secret names are checked like any of its fields.
#[tokio::test(flavor = "multi_thread")]
async fn a_definition_with_a_bad_secret_name_is_refused() {
    let rig = rig("claude", "bypass").await;
    for secrets in [
        json!(["lower-case"]),
        json!(["1ABC"]),
        json!(["ATLAS_HOOK_TOKEN"]),
        json!(["PATH"]),
        json!([KEY, KEY]),
        json!(["LINEAR_TEAM"]),
        json!((0..17).map(|i| format!("S{i}")).collect::<Vec<_>>()),
    ] {
        let err = add_server(&rig, secrets.clone()).await.unwrap_err();
        assert_eq!(code_of(&err), "crew.capability.invalid", "{secrets}");
    }
    assert!(!rig.dir.join("capabilities/servers").exists());
    // The same fields with a good name are accepted: it was the name, not the key, that was refused.
    add_server(&rig, json!([KEY])).await.unwrap();
}
