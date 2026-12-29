//! A live hostd upgrade and the crew's agents (issues #1124, #1125): two real daemons, a fake `claude` first on `PATH`.
//!
//! - A terminal agent keeps running: its token and endpoint file move with its pty, and its task is not resumed.
//! - A headless engine turn does not outlive the old hostd, and its task is resumed once by the successor.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use atlas_host::HostClient;
use serde_json::{Value, json};

use crate::common::*;

/// A crew-server hostd in `dir` whose `claude` is the script `script` (a `#!/bin/sh` is added).
fn crew_hostd(dir: &Path, bin: &Path, script: &str) -> Daemon {
    std::fs::create_dir_all(bin).unwrap();
    let claude = bin.join("claude");
    // hostd asks the engine whether it is signed in before a task starts (`claude auth status`, exit 0 when it is): the
    // fake answers like the real one, so that check is not taken for a turn.
    std::fs::write(
        &claude,
        format!(
            "#!/bin/sh\nif [ \"$1\" = auth ]; then echo '{{\"loggedIn\": true}}'; exit 0; fi\n{script}\n"
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // A terminal agent starts with the login shell's `PATH`, not hostd's: the per-agent env file is what overrides it.
    std::fs::create_dir_all(dir.join("agent-env")).unwrap();
    std::fs::write(dir.join("agent-env/claude.env"), format!("PATH={path}\n")).unwrap();
    spawn_with(
        dir,
        &[
            ("ATLAS_CREW_HOST", "1"),
            ("PATH", &path),
            ("ATLAS_TEST_KEEPER_STALE", "1"),
        ],
    )
}

async fn new_task(c: &HostClient, engine: Option<Value>) -> (String, String) {
    let mut p = json!({"name": "Up", "role": "r", "agent": "claude", "approval": "auto"});
    if let Some(e) = engine {
        p["engine"] = e;
    }
    let id = c.call("crewmate_create", p).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task = c
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    (id, task)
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

async fn wait_state(c: &HostClient, id: &str, task: &str, state: &str) -> Value {
    for _ in 0..400 {
        let t = task_of(c, id, task).await;
        if t["state"] == state {
            return t;
        }
        if matches!(t["state"].as_str(), Some("failed" | "cancelled" | "done")) {
            panic!("the task ended {}, expected {state}: {t}", t["state"]);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!(
        "the task never reached {state}: {}",
        task_of(c, id, task).await
    );
}

fn alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success()
}

fn lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

async fn audit(c: &HostClient, id: &str, kind: &str) -> Vec<Value> {
    c.call(
        "crewmate_audit",
        json!({"id": id, "kind": kind, "limit": 100}),
    )
    .await
    .unwrap()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

// #1124. The old hostd runs a crewmate's terminal agent; a live upgrade hands the pty to the successor. The agent goes on
// (the same process), its next hook call is served with the token it was started with (read from the endpoint file, which
// now names the successor's port), no second agent starts and the task is not queued again: the agent finishes it.
#[tokio::test]
async fn an_upgrade_leaves_a_running_terminal_agent_running_with_its_token() {
    let tmp = tempfile::tempdir().unwrap();
    let (dir, run, bin) = (
        tmp.path().join("hostd"),
        tmp.path().join("run"),
        tmp.path().join("bin"),
    );
    std::fs::create_dir_all(&run).unwrap();
    let r = run.display();
    // The agent reads its endpoint file for every call, as `atlas hook` and the status extensions do.
    let script = format!(
        r#"echo $$ >> {r}/started
call() {{
  . "$ATLAS_HOOK_ENDPOINT"
  echo "$ATLAS_HOOK_PORT $ATLAS_HOOK_TOKEN" > {r}/endpoint.$1
  curl -s -o /dev/null -w '%{{http_code}}' -X POST "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/claude" \
    -H "X-Atlas-Hook-Token: $ATLAS_HOOK_TOKEN" -H 'Content-Type: application/json' \
    -d "{{\"pane_key\":\"$ATLAS_PANE_KEY\",\"payload\":$2}}" > {r}/code.$1
}}
call before '{{"event":"pre_tool_use","tool_name":"Bash","tool_input":{{"command":"ls"}}}}'
touch {r}/ready
n=0; while [ ! -e {r}/go ] && [ $n -lt 600 ]; do sleep 0.1; n=$((n+1)); done
call after '{{"event":"agent_end","will_continue":false,"text":"finished after the upgrade"}}'
exit 0"#
    );
    let _old = crew_hostd(&dir, &bin, &script);
    let c = connect_when_up(&dir).await;
    let old_pid = c.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    let (id, task) = new_task(&c, None).await;
    wait_for("the agent's first call", || run.join("ready").exists()).await;
    let agent: u32 = lines(&run.join("started"))[0].parse().unwrap();

    let r = c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    assert!(r["handed_off"].as_u64().unwrap() >= 1, "{r}");
    let c2 = connect_retry(&dir, old_pid).await;
    let _kill_new = Pid::of(
        c2.call("info", json!({})).await.unwrap()["pid"]
            .as_u64()
            .unwrap(),
        &dir,
    );

    // Past the successor's recovery: nothing ended the agent and the task was not put back in the queue.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(alive(agent), "the upgrade ended the agent");
    let t = task_of(&c2, &id, &task).await;
    assert_eq!(t["state"], "running", "{t}");
    assert_eq!(t["restarts"].as_u64().unwrap_or(0), 0, "{t}");
    assert_ne!(t["resumed"], true, "{t}");
    assert!(
        audit(&c2, &id, "agent_ended").await.is_empty(),
        "nothing was ended"
    );

    std::fs::write(run.join("go"), "").unwrap();
    let t = wait_state(&c2, &id, &task, "done").await;
    assert_eq!(t["result"], "finished after the upgrade", "{t}");
    assert_eq!(
        lines(&run.join("started")).len(),
        1,
        "a second agent started"
    );
    let endpoint = |n: &str| lines(&run.join(format!("endpoint.{n}")))[0].clone();
    let (before, after) = (endpoint("before"), endpoint("after"));
    let (port_before, token_before) = before.split_once(' ').unwrap();
    let (port_after, token_after) = after.split_once(' ').unwrap();
    assert_eq!(token_before, token_after, "the agent's token changed");
    assert_ne!(
        port_before, port_after,
        "the endpoint file names the successor's port"
    );
    // The call before the upgrade was served by the old hostd. The one after it was served by the successor: the task is done
    // with the text only that call carried (the agent is ended by the `done`, so its own record of the status is not reliable).
    let code = lines(&run.join("code.before"));
    assert!(
        code.len() == 1 && code[0].starts_with('2'),
        "the call before the upgrade was not served: {code:?}"
    );
    // The token went with the task: what the agent left behind is refused now.
    let late = post_hook(
        &dir,
        "claude",
        &json!({"pane_key": format!("crew:{id}:{task}"), "payload": {"event": "pre_tool_use"}}),
        Some(token_after),
    );
    assert!(late.starts_with("HTTP/1.1 401"), "{late}");
}

// #1125. A headless engine turn is the old hostd's child, and the exit that ends a handoff skips `kill_on_drop`: the turn
// ran on, orphaned, while the successor resumed the task in a turn of its own. The old hostd ends the turn's process group
// first, says so in the audit, and does not write the task failed: the successor resumes it once.
#[tokio::test]
async fn an_upgrade_ends_a_headless_turn_and_the_task_is_resumed_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (dir, run, bin) = (
        tmp.path().join("hostd"),
        tmp.path().join("run"),
        tmp.path().join("bin"),
    );
    std::fs::create_dir_all(&run).unwrap();
    let r = run.display();
    let script = format!(
        r#"n=0; [ -f {r}/count ] && n=$(cat {r}/count)
n=$((n+1)); echo $n > {r}/count
echo $$ >> {r}/turns
if [ "$n" = 1 ]; then
  sleep 600 &
  echo $! > {r}/tool
  touch {r}/ready
  wait
  exit 0
fi
printf '{{"type":"result","session_id":"s2","result":"resumed once","is_error":false}}\n'
exit 0"#
    );
    let _old = crew_hostd(&dir, &bin, &script);
    let c = connect_when_up(&dir).await;
    let old_pid = c.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    let (id, task) = new_task(&c, Some(json!({"kind": "claude"}))).await;
    wait_for("the turn to run", || run.join("ready").exists()).await;
    let pid = |f: &str| -> u32 { lines(&run.join(f))[0].trim().parse().unwrap() };
    let (turn, tool) = (pid("turns"), pid("tool"));
    assert!(alive(turn) && alive(tool));

    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    // The reply comes after the turn is ended: nothing of it is left, whatever the successor does next.
    assert!(!alive(turn), "the engine turn outlived the old hostd");
    assert!(
        !alive(tool),
        "a tool the turn started outlived the old hostd"
    );
    let c2 = connect_retry(&dir, old_pid).await;
    let _kill_new = Pid::of(
        c2.call("info", json!({})).await.unwrap()["pid"]
            .as_u64()
            .unwrap(),
        &dir,
    );

    let t = wait_state(&c2, &id, &task, "done").await;
    assert_eq!(t["result"], "resumed once", "{t}");
    assert_eq!(t["restarts"], 1, "{t}");
    assert_eq!(t["resumed"], true, "{t}");
    assert_eq!(
        lines(&run.join("turns")).len(),
        2,
        "the task ran twice, once more"
    );
    let ended = audit(&c2, &id, "agent_ended").await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["task_id"], json!(task), "{ended:?}");
    assert_eq!(ended[0]["reason"], "upgrade", "{ended:?}");
}

// #1143. On a crew server with isolation the hook port is the one the firewall names, and an isolated crewmate reaches no other.
// The successor binds before the old hostd has gone, so it starts on a random port; once the old hostd has exited it moves to
// the fixed one, publishes it, and a client that knows only the fixed port is served. (The helper's socket stands in for the
// root helper: no crewmate is made here, and the port is a free one the test picked instead of 47631.)
#[tokio::test]
async fn after_an_upgrade_the_successor_serves_the_fixed_hook_port_an_isolated_crewmate_uses() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let sock = tmp.path().join("spawn.sock");
    let _helper = std::os::unix::net::UnixListener::bind(&sock).unwrap();
    let fixed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let _old = spawn_with(
        &dir,
        &[
            ("ATLAS_CREW_HOST", "1"),
            ("ATLAS_CREW_SPAWN_SOCK", sock.to_str().unwrap()),
            (
                "ATLAS_CREW_PROVISION_SOCK",
                tmp.path().join("p.sock").to_str().unwrap(),
            ),
            ("ATLAS_CREW_HOOK_PORT", &fixed.to_string()),
        ],
    );
    let c = connect_when_up(&dir).await;
    let old_pid = c.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap();
    let endpoint_port = || {
        std::fs::read_to_string(atlas_host::paths::hook_endpoint(&dir))
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("ATLAS_HOOK_PORT="))
            .and_then(|v| v.parse::<u16>().ok())
    };
    assert_eq!(
        endpoint_port(),
        Some(fixed),
        "the first hostd is on the fixed port"
    );

    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let c2 = connect_retry(&dir, old_pid).await;
    let new_pid = c2.call("info", json!({})).await.unwrap()["pid"]
        .as_u64()
        .unwrap() as u32;
    let _kill_new = Pid::of(u64::from(new_pid), &dir);

    // The old hostd is gone a moment after the handoff; the successor takes the port over within a few seconds.
    wait_for("the successor to serve the fixed port", || {
        endpoint_port() == Some(fixed)
    })
    .await;
    let all = c2.call("agent_status_all", json!({})).await.unwrap();
    assert_eq!(all["hook_port"], fixed, "{all}");
    let r = post_hook(
        &dir,
        "claude",
        &json!({"pane_key": "nobody", "payload": {"event": "pre_tool_use"}}),
        None,
    );
    assert!(
        r.starts_with("HTTP/1.1 2"),
        "the fixed port is not served: {r}"
    );
}

/// Every process a test's fake engine noted in `file`, ended when the test is over, whatever it found.
struct Noted(std::path::PathBuf);

impl Drop for Noted {
    fn drop(&mut self) {
        for pid in lines(&self.0).iter().filter_map(|l| l.parse().ok()) {
            atlas_core::sys::signal_pid(pid, atlas_core::sys::SIGKILL);
        }
    }
}

/// A crew hostd killed while a headless turn works without a word, a child of its own with it.
struct Killed {
    _tmp: tempfile::TempDir,
    _noted: Noted,
    dir: std::path::PathBuf,
    run: std::path::PathBuf,
    env: Vec<(&'static str, String)>,
    id: String,
    task: String,
}

impl Killed {
    async fn mid_turn() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let (dir, bin, run) = (root.join("hostd"), root.join("bin"), root.join("run"));
        std::fs::create_dir_all(&run).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        let r = run.display();
        // A turn notes what of the earlier ones still runs, then works 30 s without a word.
        script(
            &bin.join("claude"),
            &format!(
                r#"if [ "$1" = auth ]; then echo '{{"loggedIn": true}}'; exit 0; fi
for p in $(cat {r}/pids 2>/dev/null); do kill -0 $p 2>/dev/null && echo $p >> {r}/overlap; done
echo $$ >> {r}/pids
sleep 30 & echo $! >> {r}/pids
echo started >> {r}/turns
wait"#
            ),
        );
        let noted = Noted(run.join("pids"));
        let mut env = fake_home(root);
        env.push(("ATLAS_CREW_HOST", "1".into()));
        // The fallback when the keeper cannot hold the turn (a keeper left from before an app update starts nothing).
        env.push(("ATLAS_TEST_KEEPER_STALE", "1".into()));

        let old = spawn_with(&dir, &borrowed(&env));
        let c = connect_when_up(&dir).await;
        let (id, task) = new_task(&c, Some(json!({"kind": "claude"}))).await;
        wait_for("the turn", || lines(&run.join("turns")).len() == 1).await;
        // The engine may speak before hostd has noted its number: killed in between, the task is held back on purpose
        // (`a_turn_killed_before_its_engine_was_noted_is_not_run_beside_it`).
        let engine = lines(&run.join("pids"))[0].clone();
        let turns = dir.join("crew").join(&id).join("turns");
        wait_for("the engine's note", || {
            turns.join(format!("{task}.{engine}")).exists()
                && !turns.join(format!("{task}.starting")).exists()
        })
        .await;
        drop(old); // SIGKILL
        Self {
            _tmp: tmp,
            _noted: noted,
            dir,
            run,
            env,
            id,
            task,
        }
    }

    fn engine(&self) -> u32 {
        lines(&self.run.join("pids"))[0].parse().unwrap()
    }

    async fn restart(&self) -> (Daemon, HostClient) {
        let new = spawn_with(&self.dir, &borrowed(&self.env));
        let c = connect_when_up(&self.dir).await;
        (new, c)
    }
}

fn borrowed<'a>(env: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    env.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

// #1574. `kill -9` of hostd in the middle of a headless turn that is printing nothing: the engine and what it started
// would go on until its next write to the dead pipe, while the new hostd starts the task again in the same work tree.
// The new hostd ends what is left of the old turn before it starts the next.
#[tokio::test]
async fn after_a_kill_the_old_turn_is_over_before_the_task_runs_again() {
    let k = Killed::mid_turn().await;
    assert!(
        alive(k.engine()),
        "the engine goes on without a word to write"
    );

    let (_new, c) = k.restart().await;
    wait_for("the task again", || lines(&k.run.join("turns")).len() == 2).await;
    assert_eq!(
        lines(&k.run.join("overlap")),
        Vec::<String>::new(),
        "the old turn still ran when the task started again: {}",
        task_of(&c, &k.id, &k.task).await
    );
}

// #1574. A hostd killed between starting an engine and writing its number down leaves only the intent: a process that
// works in the turn's tree since then holds the task back, and no second engine is started beside it.
#[tokio::test]
async fn a_turn_killed_before_its_engine_was_noted_is_not_run_beside_it() {
    let k = Killed::mid_turn().await;
    let turns = k.dir.join("crew").join(&k.id).join("turns");
    let note = turns.join(format!("{}.{}", k.task, k.engine()));
    std::fs::rename(&note, turns.join(format!("{}.starting", k.task))).unwrap();

    let (_new, c) = k.restart().await;
    let t = wait_state(&c, &k.id, &k.task, "failed").await;
    let error = t["error"].as_str().unwrap();
    assert!(error.contains(&k.engine().to_string()), "{error}");
    assert_eq!(lines(&k.run.join("turns")).len(), 1, "a second engine");
    assert!(
        alive(k.engine()),
        "a process that was only guessed is left alone"
    );
}
