//! An external MCP server that needs a secret (#991), on the REAL `claude` and `omp`, the real `atlas` binary and a real hostd
//! (#1101). `capabilities_secrets` runs the wrapper (`atlas crew secret exec ... -- atlas crew mcp-exec --keep NAME -- <server>`)
//! in-process with a stand-in for the binary; here the engine starts it, as it does in a crewmate's task:
//!
//! * the engine's own environment is the hook endpoint of the turn and nothing else, so the wrapper reaches hostd from it;
//! * the server is started with the value, the definition's own variables and none of hostd's;
//! * the value is in no file the engine, hostd or the work tree holds, and in no process above the server (the wrappers and the
//!   engine: read by the server itself, from `/proc` on Linux and with `ps -E` (`KERN_PROCARGS2`) on macOS).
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

/// One start of the server, as the server logged it: what the engine sent it, in order. The server only starts behind
/// `atlas crew mcp-gate`, which starts it (and so leases the value for it) once the engine sent `initialize`.
struct Start {
    pid: u64,
    /// The secret was in the server's environment when it started.
    has_secret: bool,
    requests: Vec<String>,
    /// The server answered a `tools/call` (`response`).
    served_call: bool,
}

impl Start {
    fn initialized(&self) -> bool {
        self.requests.iter().any(|m| m == "initialize")
    }
}

/// Everything the server and hostd recorded so far in the test: a turn is the difference of two of these.
struct Tally {
    starts: Vec<Start>,
    leases: usize,
    /// How many requests of the agent the fake model has answered.
    model_requests: usize,
}

/// No file of any folder of the turn holds the secret's value.
fn assert_no_value_in(folders: &[PathBuf]) {
    let mut found = vec![];
    for dir in folders {
        files_with(dir, VALUE, &mut found);
    }
    assert!(found.is_empty(), "the value is in {found:?}");
}

/// What one turn did: the starts that sent `initialize` and the leases hostd made.
struct Turn {
    initialized: usize,
    leases: usize,
}

/// What became of the tool call the fake model made in a turn (`get_issue` of the server).
#[derive(Debug)]
enum Call {
    /// The model was handed `text` for its call (the last of them: a model that keeps at it calls again while the engine answers
    /// that the tool is not there).
    Returned { text: String, is_error: bool },
    /// The model made no call, or its call got no result back.
    Lost,
}

/// The tool of the server as `kind` names it to its model: claude `mcp__<server>__<tool>`, omp `mcp__<server>_<tool>`.
fn tool_of(kind: &str) -> &'static str {
    if kind == "omp" {
        "mcp__linear_get_issue"
    } else {
        "mcp__linear__get_issue"
    }
}

/// How many starts of the server one turn may make. claude starts it once. omp 19.5.1 negotiates the protocol of a server it does
/// not know (`probeStdio`, one era verdict per server, kept for 7 days in its own state): a start sends `initialize` and then
/// `server/discover`, which the server refuses; a second start sends `server/discover` alone (the gate answers it and never starts
/// the server: no start here, no lease); the third, the one that serves the turn, sends `initialize` and `tools/list`. omp waits at
/// most `MCP_DISCOVERY_TURN_WAIT_MS` (1.5 s) for a server on the first turn, then the turn runs without it and ends: omp stops
/// before the third start is made (#1147: one start, run 48973618551) or while it is made (`initialize` sent, then killed: a
/// start with a lease and no more requests, or a lease and no server line at all). So the first turn of a server makes 1 or 2 starts that sent `initialize`; a later
/// turn, with the verdict and the tool list kept, negotiates nothing and refreshes the list with one start, if it lasts that long.
fn starts_of(kind: &str) -> std::ops::RangeInclusive<usize> {
    if kind == "omp" { 1..=2 } else { 1..=1 }
}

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
    /// What the fake model logs of the requests of the agent (`fake_anthropic.mjs`).
    model_log: PathBuf,
}

async fn setup(kind: &str, atlas: PathBuf) -> Setup {
    let rig = rig(kind, "bypass").await;
    set(&rig.client, &rig.id, KEY, VALUE, None).await;
    let pane = task(&rig, "t1", |_| {}).await;
    let tmp = tempfile::tempdir().unwrap();
    let tmp_path = tmp.path().to_path_buf();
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
        model_log: tmp_path.join("model.jsonl"),
    }
}

impl Setup {
    /// One real turn of `kind` whose "model" calls the server's tool once: the engine starts its MCP servers, and the secret's one starts through
    /// the wrapper. Returns the folders of the turn that hold what the engine wrote.
    async fn turn(&self, kind: &str, calling: bool) -> Vec<PathBuf> {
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
        // The "model" calls the server's tool once: what the engine does with it is the engine's.
        let calls = if calling {
            json!([{"name": tool_of(kind), "input": {"id": "ATL-1"}}])
        } else {
            json!([])
        };
        let api = FakeApi::start_logged(self.tmp.path(), &calls, Some(&self.model_log), 500);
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
                settings: Default::default(),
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
            standing: "",
        })
        .await;
        crate::crew::engine::launch::TEST_MCP_SERVER.set(None);
        out.unwrap_or_else(|e| panic!("the real {kind} turn failed: {e}"));
        vec![crewmate_dir, home, rig.work.clone(), rig.dir.clone()]
    }

    /// The turn of `kind` while a person answers every held card with yes, as the owner would: `(folders, how many cards asked)`.
    async fn turn_answering(&self, kind: &str, calling: bool) -> (Vec<PathBuf>, usize) {
        let turn = self.turn(kind, calling);
        tokio::pin!(turn);
        let mut asked: Vec<Value> = vec![];
        let folders = loop {
            tokio::select! {
                folders = &mut turn => break folders,
                _ = tokio::time::sleep(std::time::Duration::from_millis(20)) => {
                    for card in self.rig.pending().await {
                        if !asked.contains(&card) {
                            asked.push(card.clone());
                            self.rig.answer(&card, true, None, None).await;
                        }
                    }
                }
            }
        };
        (folders, asked.len())
    }

    /// Every start of the server in the test, as the server wrote them (`<dump>.starts`), printed for the log.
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

    /// What the server, the fake model and hostd recorded so far.
    async fn tally(&self) -> Tally {
        let mut starts: Vec<Start> = vec![];
        for e in self.events() {
            let (Some(pid), Some(event)) = (e["pid"].as_u64(), e["event"].as_str()) else {
                continue;
            };
            if event == "start" {
                starts.push(Start {
                    pid,
                    has_secret: e["has_first"] == true,
                    requests: vec![],
                    served_call: false,
                });
                continue;
            }
            let Some(start) = starts.iter_mut().find(|s| s.pid == pid) else {
                continue;
            };
            match event {
                "request" => start
                    .requests
                    .push(e["method"].as_str().unwrap_or_default().to_string()),
                "response" => start.served_call = true,
                _ => {}
            }
        }
        Tally {
            starts,
            leases: self.rig.audit("secret_read").await.len(),
            model_requests: self.model_requests().len(),
        }
    }

    /// The requests the agent made to the fake model, as it logged them.
    fn model_requests(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.model_log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    /// What became of the model's call in the turn that began at `before`.
    fn call_of(&self, before: &Tally) -> Call {
        let requests = self.model_requests();
        let turn = &requests[before.model_requests.min(requests.len())..];
        eprintln!("model requests of the turn: {turn:?}");
        turn.iter()
            .filter_map(|r| r["results"].as_array())
            .flatten()
            .next_back()
            .map_or(Call::Lost, |r| Call::Returned {
                text: r["text"].as_str().unwrap_or_default().to_string(),
                is_error: r["is_error"] == true,
            })
    }

    /// What a turn that began at `before` did to the server, and the invariant of it: every start of the server holds the value
    /// from a lease of its own and has the value in its environment; a start never holds the value without the engine having sent
    /// `initialize` to the gate (the gate keeps `server/discover` alone from the server: such a start is a lease the engine did not
    /// ask for); and the starts that sent `initialize` are within `allowed`. A turn whose model called the tool (`calling`) lasts
    /// until the call returned, so no start of it was cut short and leases and starts are the same number. In a turn that may end
    /// at any moment the engine can stop a start after the wrapper leased and before the server printed its first line: that lease
    /// has no start of the server to show for it (and no process left: `nothing_outlives_the_turn`), so leases are at least the
    /// starts seen, and no more than the starts `allowed`.
    async fn account(
        &self,
        before: &Tally,
        allowed: std::ops::RangeInclusive<usize>,
        calling: bool,
    ) -> Turn {
        let after = self.tally().await;
        let starts = &after.starts[before.starts.len()..];
        let leases = after.leases - before.leases;
        let initialized = starts.iter().filter(|s| s.initialized()).count();
        let log: Vec<(&u64, &Vec<String>)> = starts.iter().map(|s| (&s.pid, &s.requests)).collect();
        for s in starts {
            // A start ended before the server read its first line has logged nothing; any other start was initialized.
            assert!(
                s.initialized() || s.requests.is_empty(),
                "a start that never sent `initialize` was given the value: {log:?}"
            );
            assert!(
                s.has_secret,
                "a start of the server has no secret in its environment: {log:?}"
            );
        }
        if calling {
            assert_eq!(
                leases,
                starts.len(),
                "one lease for each start of the server: {log:?}"
            );
        } else {
            assert!(
                starts.len() <= leases && leases <= *allowed.end(),
                "{leases} leases for the starts {log:?}, at most {allowed:?}"
            );
        }
        // A turn that calls nothing may also end before the server of its first start read a line (seen on a loaded
        // machine), so only what it may not exceed holds then.
        assert!(
            initialized <= *allowed.end() && (!calling || initialized >= *allowed.start()),
            "starts that sent `initialize`: {initialized}, allowed {allowed:?}: {log:?}"
        );
        Turn {
            initialized,
            leases,
        }
    }

    /// The model's call returned the server's result, served by a start of the turn that began at `before`, which held the value
    /// and answered it.
    async fn assert_served(&self, before: &Tally) {
        let call = self.call_of(before);
        let Call::Returned { text, is_error } = &call else {
            panic!("the tool call of the model did not come back: {call:?}");
        };
        assert!(!is_error, "the tool call failed: {text}");
        let pid = text
            .strip_prefix("issue ATL-1 served by ")
            .and_then(|p| p.trim().parse::<u64>().ok())
            .unwrap_or_else(|| panic!("the result is not the server's: {text:?}"));
        let after = self.tally().await;
        let start = after.starts[before.starts.len()..]
            .iter()
            .find(|s| s.pid == pid)
            .unwrap_or_else(|| panic!("served by {pid}, which is not a start of this turn"));
        assert!(
            start.has_secret,
            "the start that served the call had no secret"
        );
        assert!(
            start.initialized(),
            "the start that served the call never initialized"
        );
        assert!(
            start.served_call,
            "the start that served the call did not log it"
        );
    }

    /// Nothing the turn started may be alive once it is over, the server or a wrapper above it: the server holds the value in its
    /// own environment. Every one of them has the server's script in its command line.
    async fn nothing_outlives_the_turn(&self) {
        let script = self.tmp.path().join("server.mjs");
        let script = script.to_string_lossy();
        let alive = || -> Vec<String> {
            let out = std::process::Command::new("ps")
                .args(["-axww", "-o", "pid=,stat=,args="])
                .output()
                .expect("ps");
            String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::trim)
                .filter(|l| l.contains(&*script))
                // A zombie (not yet reaped) holds no environment: only a running process counts.
                .filter(|l| {
                    !l.split_whitespace()
                        .nth(1)
                        .is_some_and(|s| s.starts_with('Z'))
                })
                .map(|l| l.chars().take(200).collect())
                .collect()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !alive().is_empty() && std::time::Instant::now() < deadline {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let left = alive();
        assert!(
            left.is_empty(),
            "a process of the server outlived the turn, holding the value: {left:?}"
        );
    }

    /// What the server was started with, and everything the secret's absence from the engine's side comes to.
    async fn check(&self, folders: &[PathBuf]) {
        // The trace first: a failing assertion below is read next to it.
        self.events();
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

        // The lease is the broker's: audited with the task, as `exec` (how many there are is `account`'s).
        let reads = self.rig.audit("secret_read").await;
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
        assert_no_value_in(folders);

        // No process above the server holds it: the wrappers hold their own part, the engine is the one the endpoint was
        // handed to. The server walks up from its parent (Linux and macOS: `env_dump_mcp.mjs`).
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
            panic!(
                "the server did not read the environment of the processes above it (`__ancestors`)"
            );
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
    let before = s.tally().await;
    let folders = s.turn("claude", true).await;
    s.account(&before, starts_of("claude"), true).await;
    s.assert_served(&before).await;
    s.check(&folders).await;
    s.nothing_outlives_the_turn().await;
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
    let before = s.tally().await;
    let folders = s.turn("omp", true).await;
    s.account(&before, starts_of("omp"), true).await;
    s.assert_served(&before).await;
    s.check(&folders).await;
    s.nothing_outlives_the_turn().await;
}

// #1117: under a rule that holds secret reads the owner is asked once for each start that initializes the server: omp 19.5.1 starts
// it up to three times and the gate keeps the bare `server/discover` probe from asking, so at most two cards (was three; one
// when the turn ends before omp's third start, #1147); claude starts it once, one card. The owner is asked exactly as often as
// the broker leases, and the served start still has the value.
async fn one_card_for_the_turn(kind: &str, calling: bool) {
    let Some(atlas) = real_atlas() else { return };
    if !have("node") || !have(kind) {
        return;
    }
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    let s = setup(kind, atlas).await;
    s.rig
        .client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [
                {"id": "ask-linear", "label": "ask for the Linear key", "match": {"tool": ["secret.read"], "paths": [KEY]},
                 "effect": "hold", "reason": "the owner decides who reads it"},
            ]}),
        )
        .await
        .unwrap();
    let before = s.tally().await;
    let (folders, asked) = s.turn_answering(kind, calling).await;
    let turn = s.account(&before, starts_of(kind), calling).await;
    if calling {
        s.assert_served(&before).await;
        assert_eq!(
            asked, turn.leases,
            "the owner was asked {asked} times for {} leases of one {kind} turn",
            turn.leases
        );
    } else {
        // The turn may end between the owner's answer and the lease: hostd then refuses the read of an ended task, and
        // that start's card has no lease (seen under load). One card a start, never a second for one.
        assert!(
            turn.leases <= asked && asked <= *starts_of(kind).end(),
            "the owner was asked {asked} times for {} leases of one {kind} turn",
            turn.leases
        );
    }
    // What the owner approved is what the served start got. A turn that calls nothing may end with no server started.
    if calling || s.dump.exists() {
        s.check(&folders).await;
    } else {
        assert_no_value_in(&folders);
    }
    s.nothing_outlives_the_turn().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_rule_on_secret_reads_asks_the_owner_twice_for_an_omp_turn() {
    one_card_for_the_turn("omp", true).await;
}

// #1147: the same for an omp turn whose model makes no call, which is free to end before omp's third start: one or two cards,
// as many as leases.
#[tokio::test(flavor = "multi_thread")]
async fn a_hold_rule_on_secret_reads_asks_the_owner_as_often_as_it_leases_for_an_omp_turn_that_calls_nothing()
 {
    one_card_for_the_turn("omp", false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_rule_on_secret_reads_asks_the_owner_once_for_a_claude_turn() {
    one_card_for_the_turn("claude", true).await;
}

// #1147: omp keeps what it learned of a server in its own state: the protocol (`eras`, 7 days, stored before its third start) and
// the `tools/list` the serving start answered (`results`). A later turn of the same omp home that finds both negotiates nothing (no
// `server/discover`) and answers its tool list from the store (`MCP_STALE_OK`), refreshing it in the background: that refresh starts
// the server, so such a turn makes one start, or none when the turn ends first (run 48977134224). Starts, leases and cards still go
// together, and a turn with none leases nothing. When the first turn ended before omp stored the protocol, the second may still
// negotiate: one or two starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_omp_turn_on_the_same_home_does_not_negotiate_again_when_omp_kept_what_it_learned()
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
    s.rig
        .client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [
                {"id": "ask-linear", "label": "ask for the Linear key", "match": {"tool": ["secret.read"], "paths": [KEY]},
                 "effect": "hold", "reason": "the owner decides who reads it"},
            ]}),
        )
        .await
        .unwrap();
    let first = s.tally().await;
    let (_, asked) = s.turn_answering("omp", true).await;
    let negotiated = s.account(&first, starts_of("omp"), true).await;
    s.assert_served(&first).await;
    assert_eq!(asked, negotiated.leases, "first turn: cards and leases");
    s.nothing_outlives_the_turn().await;

    let second = s.tally().await;
    let (folders, asked) = s.turn_answering("omp", true).await;
    let kept = negotiated.initialized == 2;
    // The call is served by the server whatever the cache did to the tool list: one start, the one the refresh and the call share.
    let turn = s
        .account(&second, if kept { 1..=1 } else { 1..=2 }, true)
        .await;
    s.assert_served(&second).await;
    assert_eq!(asked, turn.leases, "second turn: cards and leases");
    if kept {
        let after = s.tally().await;
        let discovers: Vec<_> = after.starts[second.starts.len()..]
            .iter()
            .filter(|st| st.requests.iter().any(|m| m == "server/discover"))
            .collect();
        assert!(
            discovers.is_empty(),
            "omp negotiated again with the verdict kept"
        );
    }
    s.check(&folders).await;
    s.nothing_outlives_the_turn().await;
}

/// The hook endpoint of the turn as the engine hands it to a wrapper.
fn endpoint_env(rig: &Rig, pane: &str) -> BTreeMap<String, String> {
    let endpoint = std::fs::read_to_string(crate::paths::hook_endpoint(&rig.dir)).unwrap();
    let get = |k: &str| {
        endpoint
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .trim()
            .to_string()
    };
    BTreeMap::from([
        ("ATLAS_HOOK_PORT".to_string(), get("ATLAS_HOOK_PORT")),
        ("ATLAS_HOOK_TOKEN".into(), get("ATLAS_HOOK_TOKEN")),
        ("ATLAS_PANE_KEY".into(), pane.into()),
        ("ATLAS_CREWMATE_ID".into(), rig.id.clone()),
    ])
}

/// What the real `atlas crew mcp-gate` does with one start: it is run as the engine runs it (the arguments `render` gives), `input`
/// is written to its stdin, `pause` apart, and stdin is closed. Returns `(stdout, exit code)`.
fn gate_start(
    s: &Setup,
    env: &BTreeMap<String, String>,
    input: &[&str],
    pause: std::time::Duration,
) -> (String, Option<i32>) {
    use std::io::Write;
    let store = CrewStore::new(&s.rig.dir);
    let crewmate = store.load_crewmate(&s.rig.id).unwrap();
    let rendered = render(
        &CapabilityStore::new(&s.rig.dir),
        &store,
        &crewmate,
        &s.atlas.to_string_lossy(),
        true,
    );
    let server = &rendered.servers[0];
    assert_eq!(server.args[..2], ["crew", "mcp-gate"], "{server:?}");
    let mut child = std::process::Command::new(&server.command)
        .args(&server.args)
        .env_clear()
        .env("PATH", std::env::var("PATH").unwrap())
        .envs(env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for (i, line) in input.iter().enumerate() {
        if i > 0 {
            std::thread::sleep(pause);
        }
        stdin.write_all(line.as_bytes()).unwrap();
        stdin.write_all(b"\n").unwrap();
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.code(),
    )
}

// #1117: what starts the server, and so leases the value, is a start that sends `initialize`. `server/discover` alone, a start that
// never initializes and one that sends nothing lease nothing: the value is in no process of theirs. The starts that do initialize
// (omp's first and third), `server/discover` before or after, each lease for themselves and are sent what they said, in the order they
// said it.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_gate_leases_only_for_the_start_that_initializes_the_server() {
    let Some(atlas) = real_atlas() else { return };
    if !have("node") {
        return;
    }
    let s = setup("claude", atlas).await;
    let env = endpoint_env(&s.rig, &s.pane);
    let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
    let initialized = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    let discover = r#"{"jsonrpc":"2.0","id":2,"method":"server/discover"}"#;
    let tools = r#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#;
    let no_pause = std::time::Duration::ZERO;
    let run = |input: Vec<&'static str>, pause| {
        let (s, env) = (&s, env.clone());
        tokio::task::block_in_place(|| gate_start(s, &env, &input, pause))
    };
    let leases = || async { s.rig.audit("secret_read").await.len() };

    // omp's second start (`server/discover` alone), a start that asks for work with no `initialize`, one that sends nothing: no
    // lease, no server; the discover is answered all the same.
    for input in [vec![discover], vec![tools], vec![]] {
        let (out, code) = run(input.clone(), no_pause);
        assert_eq!(code, Some(0), "{input:?}: {out}");
        assert!(!s.dump.exists(), "{input:?}: the server started");
        assert_eq!(leases().await, 0, "{input:?}: a lease was made");
        if input.contains(&discover) {
            assert!(out.contains("-32601") && out.contains("\"id\":2"), "{out}");
        }
    }

    // omp's first start: `initialize`, then (once answered) `initialized` and `server/discover`, which the server answers.
    let (out, code) = run(vec![init, initialized, discover], no_pause);
    assert_eq!(code, Some(0), "{out}");
    let answers: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let ids: Vec<&Value> = answers.iter().map(|a| &a["id"]).collect();
    assert_eq!(ids, [&json!(1), &json!(2)], "{out}");
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "atlas", "{out}");
    let seen: Value = serde_json::from_slice(&std::fs::read(&s.dump).unwrap()).unwrap();
    assert_eq!(seen[KEY], VALUE, "{seen}");
    assert_eq!(leases().await, 1);

    // The classic start, `server/discover` before `initialize` (claude's order), a beat apart: served, with a lease of its own, and
    // the server never sees the discover the gate answered.
    let (out, code) = run(
        vec![discover, init, initialized, tools],
        std::time::Duration::from_millis(100),
    );
    assert_eq!(code, Some(0), "{out}");
    let answers: Vec<Value> = out
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let ids: Vec<&Value> = answers.iter().map(|a| &a["id"]).collect();
    assert_eq!(ids, [&json!(2), &json!(1), &json!(3)], "{out}");
    assert_eq!(answers[0]["error"]["code"], -32601, "{out}");
    assert_eq!(
        leases().await,
        2,
        "each start that initializes the server is a lease"
    );
    let methods: Vec<String> = s
        .events()
        .iter()
        .filter(|e| e["event"] == "request")
        .map(|e| e["method"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "notifications/initialized",
            "server/discover",
            "initialize",
            "notifications/initialized",
            "tools/list"
        ]
    );
}

// N1: the real `atlas crew mcp-gate` whose command ends while the engine is still sending reports the command's exit code; it is not
// killed by SIGPIPE on the pipe it was writing to (the default disposition of a short-lived command).
#[test]
fn the_real_gate_reports_its_commands_exit_code_when_the_command_ends_while_it_writes() {
    use std::io::Write;
    let Some(atlas) = real_atlas() else { return };
    // The command reads nothing, so the gate's writes fill the pipe and block; it ends after a moment, and the blocked write fails.
    for _ in 0..5 {
        let mut child = std::process::Command::new(&atlas)
            .args(["crew", "mcp-gate", "--", "sh", "-c", "sleep 0.3; exit 3"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n");
            let line = vec![b'z'; 60 * 1024];
            for _ in 0..64 {
                if stdin.write_all(&line).is_err() {
                    break;
                }
            }
        });
        let code = child.wait().unwrap().code();
        let _ = writer.join();
        assert_eq!(
            code,
            Some(3),
            "killed by a signal instead of reporting the command's exit code"
        );
    }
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

/// What one real claude turn did when its model asked to run `touch <marker>` with hostd's hook token in `state`.
struct Approval {
    /// The command ran.
    ran: bool,
    /// What the model was handed for its call: `(text, is_error)`.
    result: Option<(String, bool)>,
    /// How the turn itself ended.
    turn: Result<(), String>,
}

#[derive(Clone, Copy, Debug)]
enum Hook {
    /// The task's token is good: the owner's mode (`bypass`) allows the call.
    Live,
    /// The task ended (`TaskHooks::revoke`, what `finish_task` does) while its claude still runs: hostd answers 401.
    Revoked,
    /// Nothing listens where the hook server was (hostd went away, or its hook server stopped).
    Gone,
}

/// The real claude with the real `atlas mcp --crewmate` as its permission-prompt server (`mcp__atlas__approve`), a real hostd and
/// the fake model, which asks to run a command once.
async fn approval_turn(atlas: PathBuf, hook: Hook) -> Approval {
    let rig = rig("claude", "bypass").await;
    let pane = task(&rig, "t1", |_| {}).await;
    let hub = super::secrets::hub(&rig).await;
    let token = hub.crew.task_hooks.issue(&rig.id, "t1").unwrap();
    let endpoint = endpoint_env(&rig, &pane);
    let mut port: u16 = endpoint["ATLAS_HOOK_PORT"].parse().unwrap();
    match hook {
        Hook::Live => {}
        Hook::Revoked => hub.crew.task_hooks.revoke(&hub.crew.store, &rig.id, "t1"),
        Hook::Gone => {
            port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
        }
    }
    // What the runner registers for a running turn: the decision route takes the pane's calls only with its secret.
    let cancel = TurnCancel::for_turn();
    hub.crew
        .turn_cancels
        .lock()
        .insert("t1".into(), cancel.clone());

    let tmp = tempfile::tempdir().unwrap();
    let (home, crewmate_dir) = (tmp.path().join("home"), tmp.path().join("crewmate"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&crewmate_dir).unwrap();
    let marker = rig.work.join("ran.txt");
    let log = tmp.path().join("model.jsonl");
    let api = FakeApi::start_logged(
        tmp.path(),
        &json!([{"name": "Bash", "input": {"command": format!("touch {}", marker.display())}}]),
        Some(&log),
        0,
    );
    let env = BTreeMap::from([
        ("HOME".to_string(), home.to_string_lossy().into_owned()),
        ("ANTHROPIC_API_KEY".into(), "sk-ant-not-a-real-key".into()),
        ("ANTHROPIC_BASE_URL".into(), api.url.clone()),
    ]);
    // The atlas MCP server of the turn is the real binary: `atlas mcp --crewmate <id>`.
    crate::crew::engine::launch::TEST_ATLAS_EXE.set(Some(atlas.to_string_lossy().into_owned()));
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
        crewmate_dir: &crewmate_dir,
        crewmate_id: &rig.id,
        hook_port: port,
        hook_token: &token,
        pane_key: &pane,
        gate_nonce: "",
        extra_env: &env,
        work_dir: rig.work.to_str().unwrap(),
        tools: None,
        mcp: &[],
        health: None,
        cancel: &cancel,
        exec: &exec,
        text: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    crate::crew::engine::launch::TEST_ATLAS_EXE.set(None);
    let requests: Vec<Value> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let turn = out.map(|_| ());
    eprintln!("{hook:?}: model requests {requests:?}, turn {turn:?}");
    Approval {
        ran: marker.exists(),
        result: requests
            .iter()
            .filter_map(|r| r["results"].as_array())
            .flatten()
            .next_back()
            .map(|r| {
                (
                    r["text"].as_str().unwrap_or_default().to_string(),
                    r["is_error"] == true,
                )
            }),
        turn,
    }
}

// #1114 (#1091): a claude that outlives its task's hook token (the task ended, or hostd's hook server is gone) asks the permission-prompt tool
// `mcp__atlas__approve`, and hostd cannot answer. The call is DENIED and nothing runs. The same claude with a live token is allowed
// by the owner's mode, so the command is one the harness would run. Before #1114 `tool_approve` returned an MCP error for a
// refused token or a hostd that did not answer, which left the call to claude's own handling of a permission-prompt tool that fails.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_claude_does_not_run_a_call_whose_approval_hostd_cannot_answer() {
    let Some(atlas) = real_atlas() else { return };
    if !have("claude") {
        return;
    }
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;

    let live = approval_turn(atlas.clone(), Hook::Live).await;
    assert!(
        live.turn.is_ok() && live.ran,
        "with a live token the owner's mode runs the call: {:?} ran={}",
        live.turn,
        live.ran
    );

    for hook in [Hook::Revoked, Hook::Gone] {
        let dead = approval_turn(atlas.clone(), hook).await;
        assert!(
            !dead.ran,
            "{hook:?}: claude ran a call hostd never approved"
        );
        let (text, is_error) = dead.result.unwrap_or_else(|| {
            panic!(
                "{hook:?}: the model got no result for its call: {:?}",
                dead.turn
            )
        });
        assert!(is_error, "{hook:?}: {text}");
        assert!(
            text.contains("Permission denied: the approval request failed"),
            "{hook:?}: the call was denied by the permission-prompt tool, not failed by claude: {text}"
        );
        assert!(dead.turn.is_ok(), "{hook:?}: {:?}", dead.turn);
    }
}
