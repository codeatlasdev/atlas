//! #1574: a crewmate's headless turn goes on while hostd is killed, stopped or updated. The real hostd binary and a fake
//! `claude` that speaks `stream-json`, held at gates the test opens. Every test has its own dir and ends what it started,
//! by pid.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use atlas_host::HostClient;
use serde_json::{Value, json};

use crate::common::*;

const SECRET: &str = "sk-test-0123456789abcdef";

fn alive(pid: u32) -> bool {
    atlas_core::sys::pid_alive(pid)
}

fn kill9(pid: u32) {
    atlas_core::sys::signal_pid(pid, atlas_core::sys::SIGKILL);
}

struct Rig {
    tmp: tempfile::TempDir,
    daemon: Option<Daemon>,
    env: Vec<(&'static str, String)>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.daemon = None;
        let hostd = self.path("hostd");
        if let Some(pid) = atlas_host::client::live_hostd_pid(&hostd) {
            drop(Pid::of(pid.into(), &hostd));
        }
        if let Some(keeper) = atlas_host::keeper::pid(&hostd) {
            kill9(keeper);
        }
        for pid in self.engines() {
            if alive(pid) {
                atlas_core::sys::kill_tree(pid);
            }
        }
        if std::thread::panicking() {
            let log = std::fs::read_to_string(atlas_host::paths::log(&hostd)).unwrap_or_default();
            eprintln!("hostd.log:\n{log}");
        }
    }
}

/// A turn: the session, one finished tool call, then it waits at the gate `go` and answers `words`. It notes its pid, and
/// every earlier one that still runs. One that was killed and is not collected yet has a number and runs nothing.
const TURN: &str = r#"if [ "$1" = auth ]; then echo '{"loggedIn": true}'; exit 0; fi
for p in $(cat $R/pids 2>/dev/null); do case "$(ps -o stat= -p $p)" in ""|Z*) ;; *) echo $p >> $R/overlap ;; esac; done
echo $$ >> $R/pids
echo '{"type":"system","subtype":"init","session_id":"s1","mcp_servers":[]}'
echo '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}'
echo '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"a '"$ANTHROPIC_API_KEY"'"}]}}'
while [ ! -f $R/go ]; do sleep 0.05; done
echo '{"type":"result","session_id":"s1","result":"words","is_error":false,"usage":{"input_tokens":7,"output_tokens":3}}'"#;

impl Rig {
    async fn new(turn: &str) -> (Self, HostClient) {
        Self::with("claude", turn).await
    }

    /// A hostd whose `engine` is the script `turn` (`$R`: the test's dir).
    async fn with(engine: &str, turn: &str) -> (Self, HostClient) {
        // Short: a unix socket path has about 100 bytes.
        let tmp = tempfile::Builder::new()
            .prefix("crk")
            .tempdir_in("/tmp")
            .unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (bin, hostd) = (root.join("bin"), root.join("hostd"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(hostd.join("agent-env")).unwrap();
        let program = bin.join(engine);
        std::fs::write(
            &program,
            format!("#!/bin/sh\nR={}\n{turn}\n", root.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
            hostd.join(format!("agent-env/{engine}.env")),
            format!("ANTHROPIC_API_KEY={SECRET}\n"),
        )
        .unwrap();
        let mut env = fake_home(&root);
        env.push(("ATLAS_CREW_HOST", "1".into()));
        let mut rig = Self {
            tmp,
            daemon: None,
            env,
        };
        let c = rig.start().await;
        (rig, c)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().canonicalize().unwrap().join(name)
    }

    async fn start(&mut self) -> HostClient {
        let env: Vec<(&str, &str)> = self.env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.daemon = Some(spawn_with(&self.path("hostd"), &env));
        connect_when_up(&self.path("hostd")).await
    }

    /// `kill -9`.
    fn kill(&mut self) {
        self.daemon = None;
    }

    fn open_gate(&self) {
        std::fs::write(self.path("go"), "").unwrap();
    }

    fn lines(&self, name: &str) -> Vec<String> {
        std::fs::read_to_string(self.path(name))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn engines(&self) -> Vec<u32> {
        self.lines("pids")
            .iter()
            .filter_map(|l| l.parse().ok())
            .collect()
    }

    fn turns(&self, id: &str) -> PathBuf {
        self.path("hostd").join("crew").join(id).join("turns")
    }

    /// The first turn has run its tool call and hostd has read it.
    async fn mid_turn(&self, c: &HostClient) -> (String, String) {
        let (id, task) = new_task(c, "auto").await;
        for _ in 0..400 {
            if audit(c, &id, "tool_call").await == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let turns = self.turns(&id);
        wait_for("the turn's output to be applied", || {
            std::fs::read(turns.join(format!("{task}.applied")))
                .ok()
                .and_then(|b| b.try_into().ok())
                .map(u64::from_le_bytes)
                .is_some_and(|applied| applied > 250)
        })
        .await;
        (id, task)
    }
}

async fn new_task(c: &HostClient, approval: &str) -> (String, String) {
    new_task_of(c, "claude", approval).await
}

async fn new_task_of(c: &HostClient, engine: &str, approval: &str) -> (String, String) {
    let p = json!({"name": "Keep", "role": "r", "agent": engine, "approval": approval,
                   "engine": {"kind": engine}});
    let id = c.call("crewmate_create", p).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let made = c
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    (id, made["task"]["id"].as_str().unwrap().to_string())
}

async fn task_of(c: &HostClient, id: &str, task: &str) -> Value {
    let v = c
        .call("crewmate_tasks", json!({"id": id, "limit": 20}))
        .await
        .unwrap();
    v["tasks"]
        .as_array()
        .and_then(|t| t.iter().find(|t| t["id"] == task))
        .cloned()
        .unwrap_or(Value::Null)
}

async fn ended(c: &HostClient, id: &str, task: &str) -> Value {
    for _ in 0..600 {
        let t = task_of(c, id, task).await;
        if matches!(t["state"].as_str(), Some("failed" | "cancelled" | "done")) {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the task never ended: {}", task_of(c, id, task).await);
}

async fn audit(c: &HostClient, id: &str, kind: &str) -> usize {
    c.call(
        "crewmate_audit",
        json!({"id": id, "kind": kind, "limit": 100}),
    )
    .await
    .unwrap()["entries"]
        .as_array()
        .unwrap()
        .len()
}

async fn assert_chain(c: &HostClient, id: &str) {
    let v = c
        .call("crew_audit_verify", json!({"id": id}))
        .await
        .unwrap();
    for log in v["logs"].as_array().unwrap() {
        assert_eq!(log["report"]["status"], "ok", "{v}");
    }
}

/// The one engine went on to the end: once, counted once, told once.
async fn assert_went_on(rig: &Rig, c: &HostClient, id: &str, task: &str) {
    assert_went_on_after(rig, c, id, task, 1).await;
}

async fn assert_went_on_after(rig: &Rig, c: &HostClient, id: &str, task: &str, calls: usize) {
    rig.open_gate();
    let t = ended(c, id, task).await;
    assert_eq!(t["state"], "done", "{t}");
    assert_eq!(t["result"], "words", "{t}");
    assert_eq!(t["restarts"].as_u64().unwrap_or(0), 0, "{t}");
    assert_eq!(t["usage"]["input_tokens"], 7, "{t}");
    assert_eq!(rig.engines().len(), 1, "a second engine");
    assert_eq!(audit(c, id, "task_started").await, 1);
    assert_eq!(audit(c, id, "task_finished").await, 1);
    assert_eq!(
        audit(c, id, "tool_call").await,
        calls,
        "the replay said it again"
    );
    assert_chain(c, id).await;
    let turns = rig.turns(id);
    wait_for("the journal to go with the turn", || {
        ["held", "out", "applied", "gate"]
            .iter()
            .all(|w| !turns.join(format!("{task}.{w}")).exists())
    })
    .await;
}

// The box of #1574: `kill -9` in the middle of a turn. The next hostd takes the engine up: same process, one result, one
// tool call on record, its usage once. While it runs its journal is private and holds no secret.
#[tokio::test]
async fn a_killed_hostd_takes_the_turn_up_again() {
    let (mut rig, c) = Rig::new(TURN).await;
    let (id, task) = rig.mid_turn(&c).await;
    rig.kill();
    let engine = rig.engines()[0];
    assert!(alive(engine));
    for what in ["held", "out", "applied"] {
        let path = rig.turns(&id).join(format!("{task}.{what}"));
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "{what}");
    }
    let out = std::fs::read(rig.turns(&id).join(format!("{task}.out"))).unwrap();
    assert!(!String::from_utf8_lossy(&out).contains(SECRET));
    let c = rig.start().await;
    assert_eq!(audit(&c, &id, "adopted").await, 1);
    assert!(alive(engine), "the engine was ended");
    assert_went_on(&rig, &c, &id, &task).await;
}

// The engine ends while no hostd is there: its output and exit are still read.
#[tokio::test]
async fn a_turn_that_ended_while_hostd_was_away_is_finished() {
    let (mut rig, c) = Rig::new(TURN).await;
    let (id, task) = rig.mid_turn(&c).await;
    rig.kill();
    rig.open_gate();
    let engine = rig.engines()[0];
    // The keeper reaps it: the number stops being a process.
    wait_for("the engine to end", || !alive(engine)).await;
    let c = rig.start().await;
    assert_went_on(&rig, &c, &id, &task).await;
}

// An update leaves the turn running: the old hostd lets go of it instead of ending it.
#[tokio::test]
async fn an_update_leaves_the_turn_running() {
    let (rig, c) = Rig::new(TURN).await;
    let (id, task) = rig.mid_turn(&c).await;
    let old = c.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c = connect_retry(&rig.path("hostd"), old).await;
    assert!(alive(rig.engines()[0]), "the update ended the engine");
    assert_eq!(audit(&c, &id, "agent_ended").await, 0);
    assert_went_on(&rig, &c, &id, &task).await;
}

/// Kill hostd mid turn, `change` what is on disk, start it again: the engine of the old turn is ended, and only then does
/// anything else happen.
async fn ended_first(change: impl FnOnce(&Rig, &str, &str)) -> (Rig, HostClient, String, String) {
    let (mut rig, c) = Rig::new(TURN).await;
    let (id, task) = rig.mid_turn(&c).await;
    rig.kill();
    let engine = rig.engines()[0];
    change(&rig, &id, &task);
    let c = rig.start().await;
    wait_for("the old engine to be ended", || !alive(engine)).await;
    assert_eq!(audit(&c, &id, "adopted").await, 0);
    assert_eq!(rig.lines("overlap"), Vec::<String>::new());
    (rig, c, id, task)
}

fn edit_json(path: &std::path::Path, f: impl FnOnce(&mut Value)) {
    let mut v: Value =
        serde_json::from_slice(&std::fs::read(path).unwrap_or(b"{}".to_vec())).unwrap();
    f(&mut v);
    std::fs::write(path, v.to_string()).unwrap();
}

// Condition b: the role changed while hostd was away. The task runs again, as after any restart.
#[tokio::test]
async fn a_changed_role_ends_the_old_turn_before_the_task_runs_again() {
    let (rig, c, id, task) = ended_first(|rig, id, _| {
        let file = rig
            .path("hostd")
            .join("crew")
            .join(id)
            .join("crewmate.json");
        edit_json(&file, |v| v["role"] = "another".into());
    })
    .await;
    rig.open_gate();
    let t = ended(&c, &id, &task).await;
    assert_eq!(
        (t["state"].as_str(), t["restarts"].as_u64()),
        (Some("done"), Some(1)),
        "{t}"
    );
    assert_eq!(rig.engines().len(), 2);
}

// Condition b: a paused crew takes up nothing and starts nothing.
#[tokio::test]
async fn a_paused_crew_ends_the_turn_and_holds_the_task() {
    let (rig, c, id, task) = ended_first(|rig, _, _| {
        let file = rig.path("hostd").join("crew.json");
        edit_json(&file, |v| v["paused"] = true.into());
    })
    .await;
    assert_eq!(task_of(&c, &id, &task).await["state"], "queued");
    assert_eq!(rig.engines().len(), 1);
}

// Condition a: a journal that does not fit its mark is in doubt.
#[tokio::test]
async fn a_torn_journal_ends_the_old_turn_first() {
    let (rig, c, id, task) = ended_first(|rig, id, task| {
        let mark = rig.turns(id).join(format!("{task}.applied"));
        std::fs::write(mark, 999_999u64.to_le_bytes()).unwrap();
    })
    .await;
    rig.open_gate();
    assert_eq!(ended(&c, &id, &task).await["restarts"], 1);
}

// Condition a: a record written in a format this hostd does not know.
#[tokio::test]
async fn a_record_of_another_format_ends_the_old_turn_first() {
    let (rig, c, id, task) = ended_first(|rig, id, task| {
        let record = rig.turns(id).join(format!("{task}.held"));
        edit_json(&record, |v| v["v"] = 999.into());
    })
    .await;
    rig.open_gate();
    assert_eq!(ended(&c, &id, &task).await["restarts"], 1);
}

// Condition a: no keeper to answer. The turn's process note ends the engine before the task runs again.
#[tokio::test]
async fn a_keeper_that_died_too_leaves_no_second_engine() {
    let (rig, c, id, task) = ended_first(|rig, _, _| {
        kill9(atlas_host::keeper::pid(&rig.path("hostd")).unwrap());
    })
    .await;
    rig.open_gate();
    assert_eq!(ended(&c, &id, &task).await["restarts"], 1);
}

// Conditions d and e: a hostd that died while the result was being counted and sent leaves it unknown. Nothing is run,
// charged or sent again.
#[tokio::test]
async fn a_turn_killed_while_it_was_settled_is_not_run_again() {
    let (rig, c, id, task) = ended_first(|rig, id, task| {
        let record = rig.turns(id).join(format!("{task}.held"));
        edit_json(&record, |v| {
            v["settling"] = true.into();
            v["words"] = "words".into();
        });
    })
    .await;
    let t = ended(&c, &id, &task).await;
    assert_eq!(t["state"], "failed", "{t}");
    assert!(t["error"].as_str().unwrap().contains("unknown"), "{t}");
    assert_eq!(t["reply"], "words", "the answer was thrown away: {t}");
    assert_eq!(rig.engines().len(), 1);
    assert!(t["usage"].is_null(), "{t}");
}

// The summary of a long reply takes a model call: nothing has left hostd yet, so a kill there loses nothing. The whole
// answer is in the journal, it is delivered once and its usage counted once.
#[tokio::test]
async fn a_hostd_killed_while_it_summarized_delivers_the_answer() {
    let long = "w".repeat(900);
    let turn = format!(
        r#"case "$*" in *"Same language as the reply"*) touch $R/summarizing; while [ ! -f $R/summary ]; do sleep 0.05; done; exit 1;; esac
{}"#,
        TURN.replace(r#""result":"words""#, &format!(r#""result":"{long}""#))
    );
    let (mut rig, c) = Rig::new(&turn).await;
    let (id, task) = rig.mid_turn(&c).await;
    rig.open_gate();
    wait_for("the summary", || rig.path("summarizing").exists()).await;
    rig.kill();
    let c = rig.start().await;
    std::fs::write(rig.path("summary"), "").unwrap();
    let t = ended(&c, &id, &task).await;
    assert_eq!(t["state"], "done", "{t}");
    assert_eq!(t["result"], long, "{t}");
    assert_eq!(t["usage"]["input_tokens"], 7, "{t}");
    let spent = c.call("crewmate_usage", json!({"id": id})).await.unwrap();
    let records = spent["records"].as_array().unwrap();
    assert_eq!(records.len(), 1, "charged twice: {spent}");
    assert_eq!(records[0]["input_tokens"], 7, "{spent}");
    assert_eq!(rig.engines().len(), 1, "a second engine");
    assert_eq!(audit(&c, &id, "task_finished").await, 1);
}

// A tool the engine left running does not outlive the turn, also when the engine ended while no hostd was there.
#[tokio::test]
async fn a_tool_left_by_an_engine_that_ended_while_hostd_was_away_is_ended() {
    let turn = TURN.replace(
        "echo $$ >> $R/pids",
        "echo $$ >> $R/pids\nsleep 600 </dev/null >/dev/null 2>&1 & echo $! > $R/tool",
    );
    let (mut rig, c) = Rig::new(&turn).await;
    let (id, task) = rig.mid_turn(&c).await;
    rig.kill();
    rig.open_gate();
    let engine = rig.engines()[0];
    wait_for("the engine to end", || !alive(engine)).await;
    let tool: u32 = rig.lines("tool")[0].trim().parse().unwrap();
    assert!(alive(tool));
    let c = rig.start().await;
    let t = ended(&c, &id, &task).await;
    assert_eq!(t["state"], "done", "{t}");
    wait_for("the tool to be ended", || !alive(tool)).await;
}

/// [`TURN`], leaving a tool that has moved out of the work tree.
fn leaves_a_tool_outside_the_tree() -> String {
    TURN.replace(
        "echo $$ >> $R/pids",
        "echo $$ >> $R/pids\n(cd / && exec sleep 600) </dev/null >/dev/null 2>&1 & echo $! > $R/tool",
    )
}

// The engine ends while hostd holds its turn: its whole group goes, as for a turn that is a child of hostd. On macOS
// nothing else says that a tool which left the tree was the turn's.
#[tokio::test]
async fn a_tool_that_left_the_tree_ends_with_the_turn_hostd_watched() {
    let (rig, c) = Rig::new(&leaves_a_tool_outside_the_tree()).await;
    let (id, task) = rig.mid_turn(&c).await;
    let tool: u32 = rig.lines("tool")[0].trim().parse().unwrap();
    assert!(alive(tool));
    rig.open_gate();
    assert_eq!(ended(&c, &id, &task).await["state"], "done");
    wait_for("the tool to be ended", || !alive(tool)).await;
}

// The engine ended while no hostd was there: by now its number may be anyone's, so only what is proven to be of the turn
// is signalled, and what is left alone is said. The proof is the environment, which names the task's pane, where the system
// shows it: Linux, and a macOS without SIP (GitHub's runners). A Mac with SIP leaves only the folder the process works in,
// which this one left.
#[tokio::test]
async fn a_tool_that_left_the_tree_of_an_engine_that_ended_unwatched_is_left_and_said() {
    let (mut rig, c) = Rig::new(&leaves_a_tool_outside_the_tree()).await;
    let (id, task) = rig.mid_turn(&c).await;
    rig.kill();
    rig.open_gate();
    let engine = rig.engines()[0];
    wait_for("the engine to end", || !alive(engine)).await;
    let tool: u32 = rig.lines("tool")[0].trim().parse().unwrap();
    let pane = format!("crew:{id}:{task}");
    let shown = atlas_core::procs::env_var(tool, "ATLAS_PANE_KEY");
    let hidden = shown.is_none() && !atlas_core::procs::ENV_READABLE;
    assert!(hidden || shown.as_ref() == Some(&pane), "{shown:?}");
    let log = rig.path("hostd.err");
    let out = std::fs::File::create(&log).unwrap();
    let hostd = rig.path("hostd");
    let child = std::process::Command::new(BIN)
        .args(["hostd", "--dir"])
        .arg(&hostd)
        .envs(rig.env.iter().map(|(k, v)| (*k, v.as_str())))
        .env("HOME", hostd.join("home"))
        .env("CLAUDE_CONFIG_DIR", hostd.join("home").join(".claude"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(out)
        .spawn()
        .unwrap();
    rig.daemon = Some(Daemon(child));
    let c = connect_when_up(&hostd).await;
    let t = ended(&c, &id, &task).await;
    assert_eq!(t["state"], "done", "{t}");
    if shown.is_some() {
        wait_for("the proven tool to be ended", || !alive(tool)).await;
        return;
    }
    let still = alive(tool);
    atlas_core::sys::signal_pid(tool, atlas_core::sys::SIGKILL);
    assert!(
        still,
        "a process that was only guessed was signalled (its environment is not shown here)"
    );
    let said = std::fs::read_to_string(&log).unwrap();
    assert!(
        said.contains(&format!("process {tool} of the old turn's group {engine}")),
        "{said}"
    );
}

// Cancel reaches an engine this hostd did not start.
#[tokio::test]
async fn a_cancel_ends_a_turn_that_was_taken_up() {
    let (mut rig, c) = Rig::new(TURN).await;
    let (id, task) = rig.mid_turn(&c).await;
    rig.kill();
    let c = rig.start().await;
    c.call("crewmate_cancel", json!({"id": id, "task": task}))
        .await
        .unwrap();
    let engine = rig.engines()[0];
    wait_for("the engine to be ended", || !alive(engine)).await;
    assert_eq!(ended(&c, &id, &task).await["state"], "cancelled");
}

/// The request id of the card `task` waits on.
async fn card(c: &HostClient, id: &str, task: &str) -> String {
    for _ in 0..400 {
        let t = task_of(c, id, task).await;
        if let Some(req) = t["run"]["waiting_on"]["ref"]
            .as_str()
            .or_else(|| t["waiting_on"]["ref"].as_str())
        {
            return req.to_string();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no card: {}", task_of(c, id, task).await);
}

/// A turn that asks to run a command, over the real MCP server, and says what it was told.
const ASKS: &str = r#"if [ "$1" = auth ]; then echo '{"loggedIn": true}'; exit 0; fi
echo $$ >> $R/pids
echo '{"type":"system","subtype":"init","session_id":"s1","mcp_servers":[]}'
( echo '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"approve","arguments":{"tool_name":"Bash","input":{"command":"git push --force"},"tool_use_id":"t9"}}}'; while [ ! -f $R/answer ]; do sleep 0.1; done ) | $ATLAS mcp --crewmate $ATLAS_CREWMATE_ID 2>$R/mcp.err | while read -r line; do echo "$line" > $R/answer; done
case "$(cat $R/answer)" in *'allow'*) said=allowed;; *) said=refused;; esac
echo '{"type":"result","session_id":"s1","result":"'$said'","is_error":false}'"#;

// The permission the engine waits for survives the restart: the same request is made again, and it is one card under
// one id.
#[tokio::test]
async fn a_pending_permission_is_the_same_card_after_a_restart() {
    let (mut rig, c) = Rig::new(&format!("ATLAS={BIN}\n{ASKS}")).await;
    let (id, task) = new_task(&c, "ask").await;
    let before = card(&c, &id, &task).await;
    rig.kill();
    let c = rig.start().await;
    // The card is up again once the engine has asked again.
    tokio::time::sleep(Duration::from_secs(1)).await;
    let after = card(&c, &id, &task).await;
    assert_eq!(before, after);
    c.call(
        "agent_approve",
        json!({"pane": format!("crew:{id}:{task}"), "req": after, "allow": true}),
    )
    .await
    .unwrap();
    let t = ended(&c, &id, &task).await;
    assert_eq!(t["result"], "allowed", "{t}");
    assert_eq!(rig.engines().len(), 1);
}

// ─── omp: one process that is written to (RPC) ────────────────────────────────

/// What a fake omp answers before the RPC: the probes and the sign-in. Whatever else hostd asks of it (`usage`, on its own
/// time) is refused: only the RPC is an engine at work.
const OMP_PROBES: &str = r#"case "$1" in --help) echo "  --only-mcp"; exit 0;; --version) echo 16.0.0; exit 0;; models) echo '{"models":[{"provider":"anthropic","id":"m"}]}'; exit 0;; esac
case "$*" in *"--mode rpc"*) ;; *) exit 1;; esac
for p in $(cat $R/pids 2>/dev/null); do case "$(ps -o stat= -p $p)" in ""|Z*) ;; *) echo $p >> $R/overlap ;; esac; done
echo $$ >> $R/pids
line() { IFS= read -r l && printf '%s\n' "$l" >> $R/input; }
echo '{"type":"ready"}'
line
line"#;

/// The end of a fake omp turn: the reply, then the session when asked, then it waits to be ended.
const OMP_ENDS: &str = r#"echo '{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"words"}],"usage":{"input":7,"output":3},"stopReason":"stop"}}'
echo '{"type":"agent_end","messages":[{"role":"assistant","content":[{"type":"text","text":"words"}]}]}'
echo '{"type":"prompt_result","id":"r1","status":"ok"}'
line
echo '{"type":"response","id":"g","success":true,"data":{"sessionFile":"/tmp/s.jsonl"}}'
while line; do :; done
sleep 600"#;

fn omp_turn() -> String {
    format!(
        r#"{OMP_PROBES}
echo '{{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{{"command":"ls"}}}}'
echo '{{"type":"tool_execution_end","toolCallId":"c1","toolName":"bash","result":"a","isError":false}}'
while [ ! -f $R/go ]; do sleep 0.05; done
{OMP_ENDS}"#
    )
}

impl Rig {
    /// The first omp turn has run its tool call and hostd has recorded it.
    async fn omp_mid_turn(&self, c: &HostClient) -> (String, String) {
        let (id, task) = new_task_of(c, "omp", "auto").await;
        for _ in 0..400 {
            if audit(c, &id, "tool_call").await == 1 {
                return (id, task);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("no tool call: {}", task_of(c, &id, &task).await);
    }

    /// Lines the engine was sent that hold `what`.
    fn sent(&self, what: &str) -> usize {
        self.lines("input")
            .iter()
            .filter(|l| l.contains(what))
            .count()
    }
}

#[tokio::test]
async fn a_killed_hostd_takes_an_omp_turn_up_again() {
    let (mut rig, c) = Rig::with("omp", &omp_turn()).await;
    let (id, task) = rig.omp_mid_turn(&c).await;
    rig.kill();
    let engine = rig.engines()[0];
    assert!(alive(engine));
    let c = rig.start().await;
    assert_eq!(audit(&c, &id, "adopted").await, 1);
    assert_went_on(&rig, &c, &id, &task).await;
    // What the old hostd wrote is not written again.
    assert_eq!(
        rig.sent("\"type\":\"prompt\""),
        1,
        "{:?}",
        rig.lines("input")
    );
    assert_eq!(rig.sent("get_state"), 1);
    wait_for("the engine to be ended with its turn", || !alive(engine)).await;
}

#[tokio::test]
async fn an_update_leaves_an_omp_turn_running() {
    let (rig, c) = Rig::with("omp", &omp_turn()).await;
    let (id, task) = rig.omp_mid_turn(&c).await;
    let old = c.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c = connect_retry(&rig.path("hostd"), old).await;
    assert!(alive(rig.engines()[0]), "the update ended the engine");
    assert_went_on(&rig, &c, &id, &task).await;
}

// Condition a: a line that was on its way to the engine when hostd died. Nobody knows whether it has it.
#[tokio::test]
async fn an_omp_line_that_was_on_its_way_ends_the_old_turn_first() {
    let (mut rig, c) = Rig::with("omp", &omp_turn()).await;
    let (id, task) = rig.omp_mid_turn(&c).await;
    rig.kill();
    let engine = rig.engines()[0];
    let sent = rig.turns(&id).join(format!("{task}.sent"));
    let mut torn = 3u64.to_le_bytes().to_vec();
    torn.extend(2u64.to_le_bytes());
    std::fs::write(sent, torn).unwrap();
    let c = rig.start().await;
    wait_for("the old engine to be ended", || !alive(engine)).await;
    assert_eq!(audit(&c, &id, "adopted").await, 0);
    rig.open_gate();
    assert_eq!(ended(&c, &id, &task).await["restarts"], 1);
    assert_eq!(rig.lines("overlap"), Vec::<String>::new());
}

// Condition a: a call held for a person ends the run after a while (omp is asked to stop), and hostd died before the turn
// ended. That line has no fixed place among the others, so the turn is not taken up: it would pass over the wrong one and
// wait for an answer it never asked for.
#[tokio::test]
async fn an_omp_turn_that_was_asked_to_stop_is_ended_and_not_taken_up() {
    let turn = format!(
        r#"{OMP_PROBES}
if [ ! -f $R/go ]; then
echo '{{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{{"command":"git push --force"}}}}'
echo '{{"type":"extension_ui_request","id":"q1","method":"select","title":"Allow tool: bash","options":["Approve","Deny"],"approval":true}}'
while line; do :; done
fi
{OMP_ENDS}"#
    );
    let (mut rig, c) = Rig::with("omp", &turn).await;
    let policy = rig.path("hostd").join("crew/policy");
    std::fs::create_dir_all(&policy).unwrap();
    std::fs::write(policy.join("approvals.json"), r#"{"suspend_after_s":0}"#).unwrap();
    let (id, task) = new_task_of(&c, "omp", "ask").await;
    wait_for("omp to be asked to stop", || rig.sent("\"abort\"") == 1).await;
    rig.kill();
    let engine = rig.engines()[0];
    assert!(alive(engine));
    rig.open_gate();
    let c = rig.start().await;
    wait_for("the old engine to be ended", || !alive(engine)).await;
    assert_eq!(audit(&c, &id, "adopted").await, 0);
    let t = ended(&c, &id, &task).await;
    assert_eq!((&t["result"], &t["restarts"]), (&json!("words"), &json!(1)));
    assert_eq!(rig.lines("overlap"), Vec::<String>::new());
}

// The question omp itself asks over the RPC: still open after a restart, the same card, answered once.
#[tokio::test]
async fn an_omp_approval_is_the_same_card_after_a_restart() {
    let turn = format!(
        r#"{OMP_PROBES}
echo '{{"type":"tool_execution_start","toolCallId":"c1","toolName":"bash","args":{{"command":"git push --force"}}}}'
echo '{{"type":"extension_ui_request","id":"q1","method":"select","title":"Allow tool: bash","options":["Approve","Deny"],"approval":true}}'
line
{OMP_ENDS}"#
    );
    let (mut rig, c) = Rig::with("omp", &turn).await;
    let (id, task) = new_task_of(&c, "omp", "ask").await;
    let before = card(&c, &id, &task).await;
    rig.kill();
    let c = rig.start().await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(card(&c, &id, &task).await, before);
    c.call(
        "agent_approve",
        json!({"pane": format!("crew:{id}:{task}"), "req": before, "allow": true}),
    )
    .await
    .unwrap();
    let t = ended(&c, &id, &task).await;
    assert_eq!(t["result"], "words", "{t}");
    assert_eq!(
        rig.sent("extension_ui_response"),
        1,
        "{:?}",
        rig.lines("input")
    );
    assert_eq!(rig.sent("Approve"), 1);
    assert_eq!(
        rig.sent("\"type\":\"prompt\""),
        1,
        "{:?}",
        rig.lines("input")
    );
    assert_eq!(rig.engines().len(), 1);
}

#[tokio::test]
async fn kill_loop_of_omp_turns() {
    let turn = omp_turn().replace("while [ ! -f $R/go ]; do sleep 0.05; done", "sleep 0.15");
    kill_loop("omp", &turn).await;
}

// The acceptance loop: `kill -9` at moments spread over the turn. Every task ends once, one engine at a time, words once.
async fn kill_loop(engine: &str, turn: &str) {
    const ROUNDS: u64 = 60;
    let (mut rig, mut c) = Rig::with(engine, turn).await;
    let mut unknown = 0;
    for round in 0..ROUNDS {
        let (id, task) = new_task_of(&c, engine, "auto").await;
        // Spread over start, output, exit and the end of the task.
        tokio::time::sleep(Duration::from_millis(round * 7 % 400)).await;
        rig.kill();
        // Sixty kills in a row are a crash loop to hostd, which then turns the crew off: each round is a crash of its own.
        for file in ["care.json", "care.json.good"] {
            let _ = std::fs::remove_file(rig.path("hostd").join("hostd").join(file));
        }
        c = rig.start().await;
        let t = ended(&c, &id, &task).await;
        match t["state"].as_str() {
            Some("done") => assert_eq!(t["result"], "words", "round {round}: {t}"),
            _ => {
                assert!(
                    t["error"].as_str().is_some_and(|e| e.contains("unknown")),
                    "round {round}: {t}"
                );
                unknown += 1;
            }
        }
        assert_eq!(audit(&c, &id, "task_finished").await, 1, "round {round}");
        assert!(audit(&c, &id, "tool_call").await <= 1, "round {round}");
        assert_eq!(
            rig.lines("overlap"),
            Vec::<String>::new(),
            "round {round}: engines {:?}",
            rig.engines()
        );
        assert_chain(&c, &id).await;
        c.call("crewmate_delete", json!({"id": id})).await.unwrap();
        // The next round's engine is another crewmate's: this one's end is not in its way.
        wait_for("the round's engines to be ended", || {
            !rig.engines().into_iter().any(alive)
        })
        .await;
        // Their numbers are free again: on a busy computer another program gets one within a minute, and would pass for an
        // engine that is still there.
        std::fs::remove_file(rig.path("pids")).unwrap();
    }
    eprintln!("kill loop ({engine}): {ROUNDS} rounds, {unknown} ended as unknown");
    // Only a kill inside the few writes that end a task leaves its delivery unknown.
    assert!(
        unknown <= ROUNDS / 8,
        "{unknown} of {ROUNDS} ended as unknown"
    );
}

#[tokio::test]
async fn kill_loop_every_task_ends_once_with_its_words_once() {
    let turn = TURN.replace("while [ ! -f $R/go ]; do sleep 0.05; done", "sleep 0.15");
    kill_loop("claude", &turn).await;
}

// ─── codex and opencode: hostd's gate stands in front of their calls ──────────

/// A fake codex that runs hostd's hooks as codex does: it reports in, asks before each command, and the stream shows a
/// command after it was allowed. The second one is allowed before the gate `go` and shown after it.
const CODEX: &str = r#"case "$1" in exec) ;; *) echo 'Logged in using ChatGPT'; exit 0;; esac
for p in $(cat $R/pids 2>/dev/null); do case "$(ps -o stat= -p $p)" in ""|Z*) ;; *) echo $p >> $R/overlap ;; esac; done
echo $$ >> $R/pids
gate() { echo "$1" | $ATLAS crew gate codex >/dev/null 2>>$R/gate.err || exit 1; }
pre() { gate '{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"'"$1"'"}}'; }
ran() {
echo '{"type":"item.started","item":{"id":"'$1'","type":"command_execution","command":"'"$2"'","aggregated_output":"","exit_code":null,"status":"in_progress"}}'
echo '{"type":"item.completed","item":{"id":"'$1'","type":"command_execution","command":"'"$2"'","aggregated_output":"a","exit_code":0,"status":"completed"}}'
}
gate '{"hook_event_name":"UserPromptSubmit"}'
echo '{"type":"thread.started","thread_id":"th1"}'
pre ls
ran item_0 ls
pre pwd
touch $R/allowed
while [ ! -f $R/go ]; do sleep 0.05; done
ran item_1 pwd
echo '{"type":"item.completed","item":{"id":"item_2","type":"agent_message","text":"words"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":7,"output_tokens":3}}'"#;

const OPENCODE: &str = r#"case "$1" in run) ;; *) exit 0;; esac
for p in $(cat $R/pids 2>/dev/null); do case "$(ps -o stat= -p $p)" in ""|Z*) ;; *) echo $p >> $R/overlap ;; esac; done
echo $$ >> $R/pids
echo '{"type":"step_start","sessionID":"ses_a","part":{"type":"step-start"}}'
echo '{"type":"tool_use","sessionID":"ses_a","part":{"id":"p1","tool":"bash","state":{"status":"completed","input":{"command":"ls"},"output":"a"}}}'
while [ ! -f $R/go ]; do sleep 0.05; done
echo '{"type":"text","sessionID":"ses_a","part":{"type":"text","text":"words"}}'
echo '{"type":"step_finish","sessionID":"ses_a","part":{"tokens":{"input":7,"output":3}}}'"#;

/// A turn of `engine` whose hostd is killed mid turn, or updated: the same engine goes on to the end.
async fn goes_on(engine: &str, script: &str, calls: usize, update: bool) {
    let (mut rig, mut c) = Rig::with(engine, &format!("ATLAS={BIN}\n{script}")).await;
    let (id, task) = new_task_of(&c, engine, "auto").await;
    wait_for("the turn's first call", || {
        std::fs::read(rig.turns(&id).join(format!("{task}.applied")))
            .ok()
            .and_then(|b| b.try_into().ok())
            .map(u64::from_le_bytes)
            .is_some_and(|applied| applied > 200)
            && (engine != "codex" || rig.path("allowed").exists())
    })
    .await;
    // A line is marked applied before what it does, so that nothing is done twice: a kill in between would lose the call.
    for _ in 0..600 {
        if audit(&c, &id, "tool_call").await > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let pid = rig.engines()[0];
    if update {
        let old = c.call("info", json!({})).await.unwrap()["pid"]
            .as_u64()
            .unwrap();
        c.call("upgrade", json!({"exe": BIN})).await.unwrap();
        c = connect_retry(&rig.path("hostd"), old).await;
    } else {
        rig.kill();
        assert!(alive(pid));
        c = rig.start().await;
        assert_eq!(audit(&c, &id, "adopted").await, 1);
    }
    assert!(alive(pid), "the engine was ended");
    assert_went_on_after(&rig, &c, &id, &task, calls).await;
    assert_eq!(audit(&c, &id, "gate_bypassed").await, 0);
}

#[tokio::test]
async fn a_killed_hostd_takes_a_codex_turn_up_again() {
    goes_on("codex", CODEX, 2, false).await;
}

#[tokio::test]
async fn an_update_leaves_a_codex_turn_running() {
    goes_on("codex", CODEX, 2, true).await;
}

#[tokio::test]
async fn a_killed_hostd_takes_an_opencode_turn_up_again() {
    goes_on("opencode", OPENCODE, 1, false).await;
}

#[tokio::test]
async fn an_update_leaves_an_opencode_turn_running() {
    goes_on("opencode", OPENCODE, 1, true).await;
}
