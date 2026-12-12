//! An external MCP server that needs a secret (#991), on the REAL `claude` and `omp`, the real `atlas` binary and a real hostd
//! (#1101). `capabilities_secrets` runs the wrapper (`atlas crew secret exec ... -- atlas crew mcp-exec --keep NAME -- <server>`)
//! in-process with a stand-in for the binary; here the engine starts it, as it does in a crewmate's task:
//!
//! * the engine's own environment is the hook endpoint of the turn and nothing else, so the wrapper reaches hostd from it;
//! * the server is started with the value, the definition's own variables and none of hostd's;
//! * the value is in no file the engine, hostd or the work tree holds, and in no process above the server (the wrappers and the
//!   engine: read from `/proc` by the server itself, on Linux).
//!
//! No sign-in is needed: both engines talk to `engine/testdata/fake_anthropic.mjs` (`ANTHROPIC_BASE_URL`, a dummy key).
//! Each test skips, saying so, where its engine, `node` or the atlas binary (`ATLAS_REAL_BIN`, `cargo build -p atlas-cli`) is
//! absent; `.github/workflows/engines-real.yml` installs pinned engines, builds the binary and treats a skip as a failure.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::capabilities_secrets::files_with;
use super::permissions::{Rig, rig};
use super::secrets::{set, task};
use crate::crew::capability::{CapabilityStore, render};
use crate::crew::engine::tests::claude_settings_tests::{FakeApi, STUB, installed};
use crate::crew::engine::{Exec, TurnCancel, TurnCtx, run_turn};
use crate::crew::store::{CrewStore, CrewmateSession, EngineConfig};

const VALUE: &str = "lin_api_Zq8841LmKd2207";
const KEY: &str = "LINEAR_API_KEY";
const DUMP: &str = include_str!("../engine/testdata/env_dump_mcp.mjs");

/// The atlas binary the wrapper runs as: `ATLAS_REAL_BIN`.
fn real_atlas() -> Option<PathBuf> {
    let Some(bin) = std::env::var_os("ATLAS_REAL_BIN") else {
        eprintln!("SKIP: ATLAS_REAL_BIN names no atlas binary (cargo build -p atlas-cli)");
        return None;
    };
    let bin = PathBuf::from(bin);
    assert!(bin.is_file(), "ATLAS_REAL_BIN is not a file: {bin:?}");
    Some(bin)
}

fn have(program: &str) -> bool {
    let ok = installed(program);
    if !ok {
        eprintln!("SKIP: {program} is not installed");
    }
    ok
}

/// What the test runs for one engine: a hostd with a crewmate of that engine, who may lease the secret, and a granted server
/// that needs it. `dump` is where the server writes what it was started with.
struct Setup {
    rig: Rig,
    tmp: tempfile::TempDir,
    dump: PathBuf,
    pane: String,
    atlas: PathBuf,
}

async fn setup(kind: &str, atlas: PathBuf) -> Setup {
    let rig = rig(kind, "bypass").await;
    set(&rig.client, &rig.id, KEY, VALUE, None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("server.mjs");
    std::fs::write(&script, DUMP).unwrap();
    let dump = tmp.path().join("dump").join("server.json");
    std::fs::create_dir_all(dump.parent().unwrap()).unwrap();
    // The server writes what it saw of the names its definition lists: the value, its own variable, hostd's variables.
    let def = json!({
        "version": 1, "name": "linear", "label": "Linear", "transport": "stdio",
        "command": atlas_core::login_env::which("node").unwrap(),
        "args": [script, dump, KEY, "LINEAR_TEAM", "ATLAS_HOOK_TOKEN", "ATLAS_PANE_KEY", "ATLAS_CREWMATE_ID"],
        "env": {"LINEAR_TEAM": "ATL"}, "secrets": [KEY],
        "tools": {"get_issue": {"class": "read"}}, "trusted_output": true,
    });
    rig.client
        .call("capability_server_set", json!({"definition": def}))
        .await
        .unwrap();
    rig.client
        .call(
            "crewmate_capability_set",
            json!({"id": rig.id, "set": [{"id": "allow:linear", "effect": "allow", "server": "linear"}]}),
        )
        .await
        .unwrap();
    Setup {
        rig,
        tmp,
        dump,
        pane,
        atlas,
    }
}

impl Setup {
    /// One real turn of `kind` whose "model" makes no call: the engine starts its MCP servers, and the secret's one starts through
    /// the wrapper. Returns the folders of the turn that hold what the engine wrote.
    async fn turn(&self, kind: &str) -> Vec<PathBuf> {
        let rig = &self.rig;
        let store = CrewStore::new(&rig.dir);
        let crewmate = store.load_crewmate(&rig.id).unwrap();
        let rendered = render(
            &CapabilityStore::new(&rig.dir),
            &store,
            &crewmate,
            &self.atlas.to_string_lossy(),
            true,
        );
        assert!(
            rendered.unavailable.is_empty(),
            "{:?}",
            rendered.unavailable
        );
        assert_eq!(rendered.servers.len(), 1, "{:?}", rendered.servers);

        // The atlas MCP server of the turn is a stub (`engine::launch::TEST_MCP_SERVER`): the test binary is not `atlas`.
        let stub = self.tmp.path().join("stub_mcp.mjs");
        std::fs::write(&stub, STUB).unwrap();
        crate::crew::engine::launch::TEST_MCP_SERVER.set(Some((
            "node".into(),
            vec![
                stub.to_string_lossy().into_owned(),
                self.tmp
                    .path()
                    .join("stub-calls.jsonl")
                    .to_string_lossy()
                    .into_owned(),
            ],
        )));
        let api = FakeApi::start(self.tmp.path(), &json!([]));
        let (home, crewmate_dir) = (
            self.tmp.path().join("home"),
            self.tmp.path().join("crewmate"),
        );
        std::fs::create_dir_all(&home).unwrap();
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
        let env = BTreeMap::from([
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("ANTHROPIC_API_KEY".into(), "sk-ant-not-a-real-key".into()),
            ("ANTHROPIC_BASE_URL".into(), api.url.clone()),
        ]);
        let exec = Exec::local();
        let out = run_turn(TurnCtx {
            engine: &EngineConfig {
                kind: kind.into(),
                provider: None,
                base_url: None,
                model: None,
            },
            session: CrewmateSession::default(),
            prompt: "go",
            crewmate_dir: &crewmate_dir,
            crewmate_id: &rig.id,
            hook_port: port,
            hook_token: &token,
            pane_key: &self.pane,
            gate_nonce: "",
            extra_env: &env,
            work_dir: rig.work.to_str().unwrap(),
            tools: None,
            mcp: &rendered.servers,
            health: None,
            cancel: &TurnCancel::new(),
            exec: &exec,
            text: None,
            agui_dir: None,
        })
        .await;
        crate::crew::engine::launch::TEST_MCP_SERVER.set(None);
        out.unwrap_or_else(|e| panic!("the real {kind} turn failed: {e}"));
        vec![crewmate_dir, home, rig.work.clone(), rig.dir.clone()]
    }

    /// Every start of the server in the turn, as the server wrote them (`<dump>.starts`), printed for the log. Nothing the server
    /// started may be alive once the turn is over: it holds the value in its own environment.
    fn events(&self) -> Vec<Value> {
        let text =
            std::fs::read_to_string(format!("{}.starts", self.dump.display())).unwrap_or_default();
        let lines: Vec<Value> = text
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect();
        eprintln!(
            "server events:\n{}",
            lines
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        );
        // What the engine itself says of its MCP servers (omp logs under `$HOME/.omp/logs`), for the log of a run.
        if let Ok(logs) = std::fs::read_dir(self.tmp.path().join("home/.omp/logs")) {
            for log in logs.flatten() {
                for line in std::fs::read_to_string(log.path())
                    .unwrap_or_default()
                    .lines()
                {
                    if line.to_lowercase().contains("mcp") {
                        eprintln!("omp log: {}", line.chars().take(400).collect::<String>());
                    }
                }
            }
        }
        lines
    }

    async fn starts_end_with_the_turn(&self) {
        let lines = self.events();
        let pids: Vec<u32> = lines
            .iter()
            .filter(|l| l["event"] == "start")
            .filter_map(|l| l["pid"].as_u64().map(|p| p as u32))
            .collect();
        assert_eq!(
            pids.len(),
            1,
            "the engine started the server more than once"
        );
        let alive = |pid: u32| {
            // A zombie (not yet reaped) holds no environment: only a running process counts.
            std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &pid.to_string()])
                .output()
                .is_ok_and(|o| {
                    let s = String::from_utf8_lossy(&o.stdout);
                    !s.trim().is_empty() && !s.trim().starts_with('Z')
                })
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while pids.iter().any(|p| alive(*p)) && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let left: Vec<u32> = pids.into_iter().filter(|p| alive(*p)).collect();
        assert!(
            left.is_empty(),
            "the server outlived the turn, holding the value: {left:?}"
        );
    }

    /// What the server was started with, and everything the secret's absence from the engine's side comes to.
    async fn check(&self, folders: &[PathBuf]) {
        // The trace first: a failing assertion below is read next to it.
        let events = self.events();
        let starts = events.iter().filter(|e| e["event"] == "start").count();
        let seen: Value = serde_json::from_slice(
            &std::fs::read(&self.dump)
                .unwrap_or_else(|e| panic!("the server never started (no {:?}): {e}", self.dump)),
        )
        .unwrap();

        // The server has the value and its own variable, and none of hostd's.
        assert_eq!(seen[KEY], VALUE, "{seen}");
        assert_eq!(seen["LINEAR_TEAM"], "ATL", "{seen}");
        for hostd in ["ATLAS_HOOK_TOKEN", "ATLAS_PANE_KEY", "ATLAS_CREWMATE_ID"] {
            assert!(seen[hostd].is_null(), "{hostd} reached the server: {seen}");
        }

        // The lease is the broker's: audited with the task, as `exec`, once for each start of the server.
        let reads = self.rig.audit("secret_read").await;
        // omp 19.5.1 starts a server up to three times: it probes the MCP protocol versions (`initialize` then `server/discover`,
        // `server/discover` alone, then the classic `initialize` and `tools/list`), closing a probe's stdin when the server answers
        // an error. Each start is its own lease; claude starts it once.
        assert_eq!(reads.len(), starts, "one lease for each start: {reads:?}");
        for read in &reads {
            assert_eq!(
                (
                    read["task_id"].as_str(),
                    read["name"].as_str(),
                    read["declared_via"].as_str()
                ),
                (Some("t1"), Some(KEY), Some("exec")),
                "{reads:?}"
            );
        }

        // What the engine wrote names the secret and holds no value, in any folder of the turn (its config, its home, its sessions,
        // the work tree, hostd's store but the secret's own files).
        // The config is a file the engine reads and may delete when the turn ends (claude): the server read it while it ran.
        let mut config = vec![];
        files_with(&folders[0], KEY, &mut config);
        let live = seen["__mcp_config"].as_str().unwrap_or_default();
        assert!(
            !config.is_empty() || live.contains(KEY),
            "the engine's config does not name the secret: nothing to check ({seen})"
        );
        assert!(!live.contains(VALUE), "{live}");
        let mut found = vec![];
        for dir in folders {
            files_with(dir, VALUE, &mut found);
        }
        assert!(found.is_empty(), "the value is in {found:?}");

        // No process above the server holds it: the wrappers hold their own part, the engine is the one the endpoint was
        // handed to. Linux only (`/proc`): the server walks up from its parent.
        if let Some(ancestors) = seen["__ancestors"].as_array() {
            let environ = |a: &Value| a["environ"].as_str().unwrap_or_default().to_string();
            assert!(
                ancestors
                    .iter()
                    .any(|a| environ(a).contains("ATLAS_HOOK_TOKEN=")),
                "the walk never reached the engine: {ancestors:?}"
            );
            for a in ancestors {
                assert!(
                    !environ(a).contains(VALUE),
                    "the value is in the environment of {} ({})",
                    a["comm"],
                    a["pid"]
                );
            }
        } else {
            eprintln!("note: no /proc here, the engine's environment was not read");
        }
    }
}

// #1101: claude hands its own environment to its stdio MCP server, and the wrapper reaches hostd from it: the server starts with
// the value, and neither claude's config files nor its environment (nor any process above the server) ever hold it.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_needs_a_secret_starts_with_the_value_under_the_real_claude_and_the_agent_never_holds_it()
 {
    let Some(atlas) = real_atlas() else { return };
    if !have("node") || !have("claude") {
        return;
    }
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let s = setup("claude", atlas).await;
    let folders = s.turn("claude").await;
    s.check(&folders).await;
    s.starts_end_with_the_turn().await;
}

// #1101: the same on omp. omp passes the engine's environment (the hook endpoint of the turn) to a stdio MCP server it hosts, so
// the wrapper works under an omp crewmate too; the value reaches the server only.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_needs_a_secret_starts_with_the_value_under_the_real_omp_and_the_agent_never_holds_it()
 {
    let Some(atlas) = real_atlas() else { return };
    if !have("node") || !have("omp") {
        return;
    }
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let s = setup("omp", atlas).await;
    let folders = s.turn("omp").await;
    s.check(&folders).await;
    s.starts_end_with_the_turn().await;
}

/// Run the real wrapper as an engine would, from `env`, around `env` (prints the variable the server would see).
fn wrapper(atlas: &Path, env: &BTreeMap<String, String>) -> std::process::Output {
    std::process::Command::new(atlas)
        .args([
            "crew",
            "secret",
            "exec",
            "--env",
            &format!("{KEY}={KEY}"),
            "--",
        ])
        .arg(atlas)
        .args(["crew", "mcp-exec", "--", "--keep", KEY, "/usr/bin/env"])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .envs(env)
        .output()
        .unwrap()
}

// #1101, fail closed: an engine that did not hand the wrapper the hook endpoint (the case the omp experiment looked for), and a
// secret hostd refuses, both end the server before it starts: the value is printed nowhere and the exit code is not 0.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_wrapper_fails_closed_without_the_endpoint_and_after_a_revoke() {
    let Some(atlas) = real_atlas() else { return };
    let rig = rig("claude", "bypass").await;
    set(&rig.client, &rig.id, KEY, VALUE, None).await;
    let pane = task(&rig, "t1", |_| {}).await;

    // No endpoint in the environment: nothing is asked of hostd and nothing runs.
    let a = atlas.clone();
    let out = tokio::task::spawn_blocking(move || wrapper(&a, &BTreeMap::new()))
        .await
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("not running inside a crewmate task"),
        "{out:?}"
    );

    // With the endpoint: the server runs with the value (the wrapper's own proof, over the real hook route).
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&rig.dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .trim()
            .to_string()
    };
    let env = BTreeMap::from([
        ("ATLAS_HOOK_PORT".to_string(), get("ATLAS_HOOK_PORT")),
        ("ATLAS_HOOK_TOKEN".into(), get("ATLAS_HOOK_TOKEN")),
        ("ATLAS_PANE_KEY".into(), pane),
        ("ATLAS_CREWMATE_ID".into(), rig.id.clone()),
    ]);
    let (a, e) = (atlas.clone(), env.clone());
    let out = tokio::task::spawn_blocking(move || wrapper(&a, &e))
        .await
        .unwrap();
    let seen = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{out:?}");
    assert!(seen.contains(&format!("{KEY}={VALUE}")), "{seen}");
    assert!(!seen.contains("ATLAS_"), "{seen}");

    // Revoked: the lease is refused and the server never runs.
    rig.client
        .call(
            "crew_secret_revoke",
            json!({"crewmate": rig.id, "name": KEY}),
        )
        .await
        .unwrap();
    let out = tokio::task::spawn_blocking(move || wrapper(&atlas, &env))
        .await
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let (stdout, stderr) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(stdout.is_empty(), "{out:?}");
    assert!(
        stderr.contains("revoked") && !stderr.contains(VALUE),
        "{stderr}"
    );
}
