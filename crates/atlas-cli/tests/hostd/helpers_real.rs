//! One agent's helpers of another engine with the REAL engines over a real hostd, each in a home of the test's own
//! against the fake model API (`fake_anthropic.mjs`): no sign-in, no paid call. Runs with `ATLAS_TEST_REAL_ENGINES=1`
//! and skips, saying so, otherwise or where an engine is absent.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use atlas_host::HostClient;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::common::*;

const FAKE_API: &str =
    include_str!("../../../atlas-host/src/crew/engine/testdata/fake_anthropic.mjs");
/// A terminal agent: it runs the file a line starting with `!` names, and keeps every line typed into it.
const TERMINAL_AGENT: &str = "echo ready\nwhile IFS= read -r l; do printf '%s\\n' \"$l\" >> \"$1\"; case \"$l\" in '!'*) . \"${l#!}\" ;; esac; done";

fn real_path(bin: &str) -> Option<PathBuf> {
    let out = Command::new("sh")
        .args(["-c", &format!("command -v {bin}")])
        .output()
        .ok()?;
    let path = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!path.is_empty()).then(|| path.into())
}

/// Whether the real engines are run here, and these can be.
fn real(engines: &[&str]) -> bool {
    if std::env::var_os("ATLAS_TEST_REAL_ENGINES").is_none() {
        eprintln!("SKIP: set ATLAS_TEST_REAL_ENGINES=1 to run the real {engines:?}");
        return false;
    }
    for bin in engines.iter().chain(&["node"]) {
        if real_path(bin).is_none() {
            eprintln!("SKIP: {bin} is not installed");
            return false;
        }
    }
    true
}

struct Rig {
    tmp: tempfile::TempDir,
    api: Child,
    hostd: Daemon,
    c: HostClient,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = self.hostd.0.kill();
        let _ = self.hostd.0.wait();
        atlas_host::keeper::end(&self.path("hostd"));
        let _ = self.api.kill();
        let _ = self.api.wait();
    }
}

impl Rig {
    /// `calls`: what the fake model does (`fake_anthropic.mjs`).
    async fn new(calls: &Value, more: &[(&str, &str)]) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("help")
            .tempdir_in("/tmp")
            .unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for d in ["work", "hostd", "term"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let env = fake_home(&root);
        let script_file = root.join("fake_anthropic.mjs");
        std::fs::write(&script_file, FAKE_API).unwrap();
        let mut api = Command::new("node")
            .arg(&script_file)
            .arg(calls.to_string())
            .arg(root.join("requests.jsonl"))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut port = String::new();
        std::io::BufReader::new(api.stdout.take().unwrap())
            .read_line(&mut port)
            .unwrap();
        let url = format!("http://127.0.0.1:{}", port.trim());
        for engine in ENGINES {
            let Some(real) = real_path(engine) else {
                continue;
            };
            script(
                &root.join("bin").join(engine),
                &format!(
                    "export ANTHROPIC_API_KEY=sk-ant-not-a-real-key ANTHROPIC_BASE_URL='{url}' \
                     CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1\nexec '{}' \"$@\"",
                    real.display()
                ),
            );
        }
        settings(&root, &url);
        let mut cmd = Command::new(BIN);
        cmd.args(["hostd", "--dir"])
            .arg(root.join("hostd"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(root.join("hostd.err")).unwrap())
            // Nothing of the person's: no key, no token, no agent marker of whoever runs the tests.
            .env_clear()
            .envs(env.iter().map(|(k, v)| (*k, v)))
            .env("TMPDIR", "/tmp")
            .env("ATLAS_HOSTD_DIR", root.join("hostd"))
            .env("ATLAS_MOBILE_RELAY", "0")
            .env("ATLAS_MOBILE_LOOPBACK", "1")
            .envs(more.iter().copied());
        let hostd = Daemon(cmd.spawn().unwrap());
        let c = connect_when_up_as(&root.join("hostd"), "desktop").await;
        Self { tmp, api, hostd, c }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().canonicalize().unwrap().join(name)
    }

    async fn ok(&self, cmd: &str, args: Value) -> Value {
        self.c
            .call_within(cmd, args, Duration::from_secs(60))
            .await
            .unwrap_or_else(|e| panic!("{cmd}: {e}"))
    }

    /// Every request the model got, oldest first.
    fn requests(&self) -> Vec<Value> {
        let log = std::fs::read_to_string(self.path("requests.jsonl")).unwrap_or_default();
        log.lines().flat_map(serde_json::from_str).collect()
    }

    /// A chat of `agent` that asks nothing.
    async fn chat(&self, agent: &str) -> String {
        let v = self
            .ok(
                "chat_open",
                json!({"agent": agent, "cwd": self.path("work")}),
            )
            .await;
        let chat = v["conversation"].as_str().unwrap().to_string();
        let mut options = json!({"conversation": chat, "mode": "bypassPermissions"});
        if agent == "omp" {
            options["model"] = "anthropic/claude-sonnet-4-5".into();
        }
        self.ok("chat_options", options).await;
        chat
    }

    async fn thread(&self, chat: &str) -> Vec<Value> {
        self.ok("chat_since", json!({"conversation": chat})).await["events"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn until(&self, what: &str, chat: &str, is: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..1800 {
            if let Some(line) = self.thread(chat).await.into_iter().find(|l| is(l)) {
                return line;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let debug = self.ok("chat_debug", json!({"conversation": chat})).await;
        panic!(
            "no {what}: {:#?}\n{}\nrequests: {:#?}\n{}",
            self.thread(chat).await,
            debug["frames"].as_str().unwrap_or_default(),
            self.requests()
                .iter()
                .map(|r| json!([r["said"], r["offered"], r["results"]]))
                .collect::<Vec<_>>(),
            std::fs::read_to_string(self.path("hostd.err")).unwrap_or_default()
        );
    }
}

/// The person's own settings of each engine, pointed at the fake API, and atlas as omp's MCP server.
fn settings(root: &Path, url: &str) {
    let home = root.join("home");
    let codex = format!(
        "model = \"gpt-5\"\nmodel_provider = \"fake\"\napproval_policy = \"on-request\"\n\
         sandbox_mode = \"read-only\"\n[model_providers.fake]\nname = \"fake\"\n\
         base_url = \"{url}/v1\"\nwire_api = \"responses\"\n[features]\nplugins = false\n"
    );
    let opencode = json!({"model": "fake/m", "providers": {"fake": {
        "package": "@opencode/ai/providers/openai",
        "settings": {"apiKey": "x", "baseURL": format!("{url}/v1")},
        "models": {"m": {"modelID": "m", "name": "m",
            "capabilities": {"tools": true, "input": ["text"], "output": ["text"]},
            "limit": {"context": 100000, "output": 4000}}},
    }}});
    let mcp = json!({"mcpServers": {"atlas": {"type": "stdio", "command": BIN, "args": ["mcp"],
        "env": {"ATLAS_HOSTD_DIR": root.join("hostd")}}}});
    for (file, body) in [
        (".codex/config.toml", codex),
        (".config/opencode/opencode.json", opencode.to_string()),
        (
            ".omp/agent/config.yml",
            "tools:\n  approvalMode: yolo\n".to_string(),
        ),
        (".omp/agent/mcp.json", mcp.to_string()),
    ] {
        let file = home.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, body).unwrap();
    }
}

fn occurrences(v: &Value, word: &str) -> usize {
    v["history"]
        .as_str()
        .unwrap_or_default()
        .matches(word)
        .count()
}

/// An omp chat's model calls `atlas_agent_start`; hostd proves who called by its process, and the helper's answer
/// reaches the parent's model once.
async fn an_omp_starts_a_helper_of(engine: &str) {
    if !real(&["omp", engine]) {
        return;
    }
    let word = format!("CHILDRESULT{engine}");
    let rig = Rig::new(
        &json!([
            {"name": "mcp__atlas_agent_start", "input": {"engine": engine, "task": "HELPER: say the word"}},
            {"helper": true, "text": word},
        ]),
        &[],
    )
    .await;
    let parent = rig.chat("omp").await;
    rig.ok(
        "chat_send",
        json!({"conversation": parent, "client_id": "m1", "text": "start a helper"}),
    )
    .await;
    let done = rig
        .until("helper done", &parent, |l| {
            l["event"]["type"] == "child" && l["event"]["state"] == "done"
        })
        .await;
    assert_eq!(done["event"]["agent"], engine, "{done}");
    assert_eq!(done["event"]["result"], word.as_str(), "{done}");
    rig.until("report", &parent, |l| {
        l["prompt"]["text"]
            .as_str()
            .is_some_and(|t| t.contains(&word))
            || l["event"]["code"] == "message"
                && l["event"]["params"]["state"] == "read"
                && l["event"]["params"]["id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("mail-"))
    })
    .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let of_parent = rig
        .requests()
        .into_iter()
        .filter(|r| r["helper"] == false)
        .collect::<Vec<_>>();
    let most = of_parent.iter().map(|r| occurrences(r, &word)).max();
    assert_eq!(most, Some(1), "{of_parent:#?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_omp_starts_a_real_claude_and_hears_it_once() {
    an_omp_starts_a_helper_of("claude").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_omp_starts_a_real_codex_and_hears_it_once() {
    an_omp_starts_a_helper_of("codex").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_real_omp_starts_a_real_opencode_and_hears_it_once() {
    an_omp_starts_a_helper_of("opencode").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_agent_starts_a_real_helper_and_finds_its_answer_in_its_inbox_once() {
    if !real(&["claude"]) {
        return;
    }
    let rig = Rig::new(&json!([{"helper": true, "text": "CHILDRESULTpane"}]), &[]).await;
    let agent = rig.path("term/claude");
    script(&agent, TERMINAL_AGENT);
    let env = json!({"ATLAS_HOSTD_DIR": rig.path("hostd"), "ATLAS_LANG": "en"});
    let pty = rig
        .ok(
            "pty_create",
            json!({"cwd": rig.path("work"), "argv": [agent, rig.path("typed.log")],
                "scope": {"pane_key": "p1"}, "env": env}),
        )
        .await["pty"]
        .clone();
    let hooks = rig.path("hostd");
    let says = |payload: Value| {
        let body = json!({"pane_key": "p1", "payload": payload});
        let r = post_hook(&hooks, "claude", &body, None);
        assert!(r.starts_with("HTTP/1.1 2"), "{r}");
    };
    says(json!({"event": "session_start", "session_id": "s1", "cwd": rig.path("work")}));
    // As a command of the terminal's agent: hostd proves the caller by its processes.
    let run = async |name: &str, command: String| {
        let (file, out, rc) = (
            rig.path(name),
            rig.path(&format!("{name}.out")),
            rig.path(&format!("{name}.rc")),
        );
        let body = format!(
            "( {command} ) > {} 2>&1 < /dev/null; echo $? > {}\n",
            out.display(),
            rc.display()
        );
        std::fs::write(&file, body).unwrap();
        let data = B64.encode(format!("!{}\r", file.display()));
        rig.ok("pty_write", json!({"pty": pty, "data": data})).await;
        for _ in 0..1200 {
            if std::fs::read_to_string(&rc).is_ok_and(|c| c.ends_with('\n')) {
                return std::fs::read_to_string(&out).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{command} never ended");
    };
    let started = run(
        "start",
        format!("{BIN} agent start claude 'HELPER: say the word' --json"),
    )
    .await;
    let started: Value =
        serde_json::from_str(started.trim()).unwrap_or_else(|_| panic!("{started}"));
    assert_eq!(started["ok"], true, "{started}");
    let child = started["conversation"].as_str().unwrap();
    rig.until("the helper's end", child, |l| l["event"]["phase"] == "done")
        .await;
    let mut inbox = String::new();
    for i in 0..40 {
        inbox = run(&format!("inbox{i}"), format!("{BIN} agent inbox")).await;
        if inbox.contains("CHILDRESULTpane") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert_eq!(inbox.matches("CHILDRESULTpane").count(), 1, "{inbox}");
    // Its next tool call proves it read what it was handed.
    says(json!({"event": "pre_tool_use", "session_id": "s1"}));
    tokio::time::sleep(Duration::from_secs(2)).await;
    let again = run("again", format!("{BIN} agent inbox")).await;
    assert!(
        !again.contains("CHILDRESULTpane"),
        "handed over twice: {again}"
    );
    rig.ok("pty_kill", json!({"pty": pty})).await;
}

// The first run of a crewmate made from a chat gets the conversation and the instructions.
#[tokio::test(flavor = "multi_thread")]
async fn the_first_run_of_a_crewmate_made_from_a_chat_knows_it() {
    if !real(&["claude"]) {
        return;
    }
    let rig = Rig::new(&json!([]), &[("ATLAS_CREW_HOST", "1")]).await;
    let chat = rig.chat("claude").await;
    rig.ok(
        "chat_send",
        json!({"conversation": chat, "client_id": "m1", "text": "remember REMEMBERWORD"}),
    )
    .await;
    rig.until("end", &chat, |l| l["event"]["phase"] == "done")
        .await;
    rig.ok(
        "chat_profile",
        json!({"conversation": chat, "instructions": "Always say OBEYWORD."}),
    )
    .await;
    let made = rig
        .ok(
            "chat_to_crewmate",
            json!({"conversation": chat, "name": "Nami"}),
        )
        .await;
    let id = made["crewmate"]["id"].clone();
    rig.ok(
        "crewmate_task",
        json!({"id": id, "prompt": "NEWTASKWORD", "source": "manual"}),
    )
    .await;
    let first = async {
        for _ in 0..1800 {
            let all = rig.requests();
            let run = all
                .into_iter()
                .find(|r| r["said"].to_string().contains("NEWTASKWORD"));
            if let Some(run) = run {
                return run;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let tasks = rig
            .ok("crewmate_tasks", json!({"id": id, "limit": 5}))
            .await;
        panic!("the crewmate never asked its model: {tasks:#}");
    }
    .await;
    let got = format!("{}{}", first["history"], first["system"]);
    assert!(got.contains("OBEYWORD"), "no instructions: {got}");
    // A crewmate's memory is a file its prompt names and tells it to read first.
    let said = first["said"].to_string();
    let path = said
        .split("Your memory file is ")
        .nth(1)
        .and_then(|rest| rest.split(". Read it first").next())
        .unwrap_or_else(|| panic!("no memory file named: {said}"));
    let memory = std::fs::read_to_string(path).unwrap();
    assert!(
        memory.contains("REMEMBERWORD"),
        "no memory of the chat: {memory}"
    );
}
