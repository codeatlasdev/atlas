//! An agent starts the stack (`atlas_up`) and reloads it (`atlas_reload`) with no terminal, and
//! the developer's `atlas dev` finds the runner it left. Real binary: the runner is the detached
//! `atlas dev --detach` process, the services are `sh` loops with a per-project token in their
//! command line so a pid lookup never sees another test's processes.

use super::*;

/// A project with `api`, `web` and `gone` (plain loops), and a guard that stops its runner on drop.
struct Stack {
    p: Project,
    token: String,
}

impl Drop for Stack {
    fn drop(&mut self) {
        let _ = Command::new(BIN)
            .env("ATLAS_LANG", "en")
            .args(["down", "--dir", self.p.root().to_str().unwrap()])
            .output();
        if let Some(pid) = self.runner_pid()
            && unsafe { libc_kill(pid as i32, 0) } == 0
        {
            unsafe { libc_kill(pid as i32, 9) };
        }
    }
}

fn loop_service(token: &str, name: &str, extra: &str) -> String {
    format!(
        "  {name}:\n    command: \"sh -c 'while true; do sleep 1; done # {token}-{name}{extra}'\"\n"
    )
}

impl Stack {
    fn new(agents: &str) -> Self {
        let dir = tempfile::TempDir::new().unwrap();
        let token = format!(
            "lc{}",
            dir.path()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .replace(['.', '_'], "")
        );
        let p = Project {
            dir,
            web_port: 0,
            never_port: 0,
        };
        let s = Self { p, token };
        s.write(&["api", "web", "gone"], "", agents);
        s
    }

    /// Write atlas.yaml with these services; `api_extra` changes api's command line.
    fn write(&self, services: &[&str], api_extra: &str, agents: &str) {
        let mut yaml = String::from("name: lifecycle\nservices:\n");
        for s in services {
            let extra = if *s == "api" { api_extra } else { "" };
            yaml += &loop_service(&self.token, s, extra);
        }
        if !agents.is_empty() {
            yaml += "agents:\n";
            for l in agents.lines() {
                yaml += &format!("  {l}\n");
            }
        }
        std::fs::write(self.p.root().join("atlas.yaml"), yaml).unwrap();
    }

    /// Live processes of service `name` of this project: the pids the runner recorded in
    /// `.logs/.pids` that are alive and run this service's command. Never a process-table scan,
    /// which also sees a shell caught between fork and exec, or any other process that merely
    /// mentions the token.
    fn pids(&self, name: &str) -> Vec<i64> {
        let mark = format!("{}-{name}", self.token);
        std::fs::read_to_string(self.p.logs().join(".pids"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.trim().parse::<u32>().ok())
            .filter(|&p| {
                atlas_core::sys::pid_alive(p)
                    && atlas_core::sys::command_line(p).is_some_and(|c| c.contains(&mark))
            })
            .map(i64::from)
            .collect()
    }

    fn runner_pid(&self) -> Option<i64> {
        let text = std::fs::read_to_string(self.p.logs().join(".tui-status.json")).ok()?;
        serde_json::from_str::<Value>(&text).ok()?["pid"].as_i64()
    }

    fn client(&self) -> McpClient {
        let mut c = McpClient::spawn(self.p.root());
        c.handshake_as("lifecycle-test", "1.0");
        c
    }

    fn atlas(&self, args: &[&str]) -> std::process::Output {
        Command::new(BIN)
            .env("ATLAS_LANG", "en")
            .env("ATLAS_PROXY", "0")
            .args(args)
            .args(["--dir", self.p.root().to_str().unwrap()])
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"))
}

fn audit(s: &Stack) -> Vec<Value> {
    std::fs::read_to_string(s.p.logs().join("atlas-audit.log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Every service of `names` is `running` in the status the agent reads.
fn all_running(c: &mut McpClient, names: &[&str]) -> bool {
    let st = status(c);
    st["running"] == true
        && names
            .iter()
            .all(|n| service_state(&st, n).as_deref() == Some("running"))
}

/// `atlas_up` on a project nothing runs for starts the runner and the services, returns once the
/// runner has written its heartbeat, and a second call (and the developer's own `--detach`) start
/// nothing: same runner, same service processes, one lock owner.
#[test]
fn atlas_up_starts_the_stack_once_and_the_developer_attaches_to_that_runner() {
    let s = Stack::new("");
    let mut c = s.client();
    assert_eq!(status(&mut c)["running"], false);
    assert!(s.pids("api").is_empty());

    let (err, text) = c.call("atlas_up", json!({"wait_ready": true}));
    assert!(!err, "{text}");
    let up = json_of(&text);
    assert_eq!(up["started"], true, "{text}");
    assert_eq!(up["running"], true, "{text}");
    assert!(
        up["ready"].as_str().unwrap().starts_with("ready after"),
        "{text}"
    );
    for n in ["api", "web", "gone"] {
        assert_eq!(service_state(&up, n).as_deref(), Some("running"), "{text}");
    }
    let runner = s.runner_pid().expect("the runner wrote its status file");
    assert_eq!(up["pid"].as_i64(), Some(runner));
    let before: Vec<Vec<i64>> = ["api", "web", "gone"].iter().map(|n| s.pids(n)).collect();
    assert!(before.iter().all(|p| !p.is_empty()), "{before:?}");

    // Idempotent: nothing restarts, the answer is the current status.
    let (err, text) = c.call("atlas_up", json!({}));
    assert!(!err, "{text}");
    let again = json_of(&text);
    assert_eq!(again["started"], false, "{text}");
    assert_eq!(again["pid"].as_i64(), Some(runner));
    let after: Vec<Vec<i64>> = ["api", "web", "gone"].iter().map(|n| s.pids(n)).collect();
    assert_eq!(
        before, after,
        "a second atlas_up must not touch the services"
    );

    // What the developer's `atlas dev` does first: look at the lock and ask the socket who owns it.
    // It is a runner, so the TUI attaches (tui::run → attach) instead of fighting for `.tui.lock`.
    let out = s.atlas(&["dev", "--status"]);
    let status_text = String::from_utf8_lossy(&out.stdout);
    assert!(status_text.contains("mode: runner"), "{status_text}");
    let det = s.atlas(&["dev", "--detach"]);
    assert!(det.status.success());
    assert!(
        String::from_utf8_lossy(&det.stdout).contains("already running"),
        "{}",
        String::from_utf8_lossy(&det.stdout)
    );
    let lock = std::fs::read_to_string(s.p.logs().join(".tui.lock")).unwrap();
    assert_eq!(lock.trim().parse::<i64>().ok(), Some(runner), "{lock}");

    // Both calls are in the audit trail of the run, with who asked.
    let log = audit(&s);
    let ups: Vec<&Value> = log.iter().filter(|l| l["tool"] == "up").collect();
    assert_eq!(ups.len(), 2, "{log:?}");
    for l in ups {
        assert_eq!(l["caller"], "agent", "{l}");
        assert_eq!(l["client"], "lifecycle-test/1.0", "{l}");
        assert_eq!(l["result"], "allowed", "{l}");
    }
}

/// A process that is not the service but carries its token in its command line (a forked shell
/// caught between fork and exec, a `grep`, an editor) is not one of the service's processes:
/// `Stack::pids` answers from the pids atlas recorded for the run.
#[test]
fn a_foreign_process_with_the_service_token_is_not_a_service_process() {
    let s = Stack::new("");
    let mut c = s.client();
    let (err, text) = c.call("atlas_up", json!({"wait_ready": true}));
    assert!(!err, "{text}");
    let before = s.pids("api");
    assert_eq!(before.len(), 1, "{before:?}");

    let mut decoy = Command::new("sh")
        .args(["-c", "sleep 30; :", &format!("{}-api", s.token)])
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let seen = s.pids("api");
    let _ = decoy.kill();
    let _ = decoy.wait();
    assert_eq!(seen, before, "the decoy is not atlas's api process");
}

/// `agents: { up: deny }` (or `control: deny`) refuses atlas_up with the documented error and
/// starts nothing, whether or not a stack runs; every refusal is audited.
#[test]
fn atlas_up_denied_by_the_agents_policy_starts_nothing_and_is_audited() {
    let s = Stack::new("up: deny");
    let mut c = s.client();
    let (err, text) = c.call("atlas_up", json!({}));
    assert!(err, "{text}");
    assert!(
        text.contains("atlas.yaml denies agents up:") && text.contains("ask the developer"),
        "{text}"
    );
    assert!(!s.p.logs().join("atlas.sock").exists(), "nothing started");
    assert!(s.pids("api").is_empty());
    let log = audit(&s);
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0]["tool"], "up");
    assert_eq!(log[0]["result"], "denied");
    assert_eq!(log[0]["client"], "lifecycle-test/1.0");

    // The developer starts it; the agent is still refused, now by the run's own gate.
    let det = s.atlas(&["dev", "--detach"]);
    assert!(det.status.success());
    let (err, text) = c.call("atlas_up", json!({}));
    assert!(err && text.contains("denies agents up:"), "{text}");
    let denied = audit(&s)
        .into_iter()
        .filter(|l| l["tool"] == "up" && l["result"] == "denied")
        .count();
    assert_eq!(denied, 1, "the running stack audits the refusal itself");

    // `control: deny` covers atlas_up too, unless it has its own entry.
    let s2 = Stack::new("control: deny");
    let mut c2 = s2.client();
    let (err, text) = c2.call("atlas_up", json!({}));
    assert!(err && text.contains("denies agents up:"), "{text}");
    let s3 = Stack::new("control: deny\nup: allow");
    let mut c3 = s3.client();
    let (err, text) = c3.call("atlas_up", json!({}));
    assert!(!err, "{text}");
}

/// An invalid atlas.yaml is the tool error (the same text `atlas config check` prints), and
/// nothing is started.
#[test]
fn atlas_up_with_an_invalid_atlas_yaml_returns_the_error_and_starts_nothing() {
    let s = Stack::new("");
    std::fs::write(
        s.p.root().join("atlas.yaml"),
        "name: x\nservices:\n  api: {commmand: x}\n",
    )
    .unwrap();
    let mut c = s.client();
    let (err, text) = c.call("atlas_up", json!({}));
    assert!(err && text.contains("commmand"), "{text}");
    assert!(!s.p.logs().join("atlas.sock").exists());
}

/// `atlas_reload` applies a changed block to that service only (new process), starts an added
/// service, stops a removed one and leaves every other service on the same pid.
#[test]
fn atlas_reload_restarts_only_the_changed_service_and_adds_and_removes_the_rest() {
    let s = Stack::new("");
    let mut c = s.client();
    let (err, text) = c.call("atlas_up", json!({"wait_ready": true}));
    assert!(!err, "{text}");
    let api0 = s.pids("api");
    let web0 = s.pids("web");
    assert!(!api0.is_empty() && !web0.is_empty() && !s.pids("gone").is_empty());

    // api's command changes, gone is deleted, extra is new, web is untouched.
    let yaml = std::fs::read_to_string(s.p.root().join("atlas.yaml")).unwrap();
    s.write(&["api", "web", "extra"], "-v2", "");
    assert_ne!(
        yaml,
        std::fs::read_to_string(s.p.root().join("atlas.yaml")).unwrap()
    );
    let (err, text) = c.call("atlas_reload", json!({}));
    assert!(!err, "{text}");
    let r = json_of(&text);
    assert_eq!(r["reloaded"], true, "{text}");
    assert_eq!(r["restarted"], json!(["api"]), "{text}");
    assert_eq!(r["added"], json!(["extra"]), "{text}");
    assert_eq!(r["removed"], json!(["gone"]), "{text}");
    assert_eq!(r["unchanged"], json!(["web"]), "{text}");
    assert_eq!(r["needs_restart"], json!([]), "{text}");

    wait_for("new set running", HANG, || {
        all_running(&mut c, &["api", "web", "extra"]).then_some(())
    });
    assert_eq!(
        s.pids("web"),
        web0,
        "an unchanged service keeps its process"
    );
    let api1 = s.pids("api");
    assert!(!api1.is_empty(), "api runs again");
    assert!(
        api1.iter().all(|p| !api0.contains(p)),
        "a changed service is a new process: {api0:?} -> {api1:?}"
    );
    assert!(!s.pids("extra").is_empty(), "the added service runs");
    wait_for("removed service stopped", HANG, || {
        s.pids("gone").is_empty().then_some(())
    });
    let st = status(&mut c);
    assert!(service_state(&st, "gone").is_none(), "{st}");
    assert_eq!(
        s.runner_pid().map(|p| p as i32),
        Some(st["pid"].as_i64().unwrap() as i32)
    );

    // The next call sees the new file as the baseline: nothing to do.
    let (err, text) = c.call("atlas_reload", json!({}));
    assert!(!err, "{text}");
    let r = json_of(&text);
    assert_eq!(r["restarted"], json!([]), "{text}");
    assert_eq!(r["added"], json!([]), "{text}");
    assert_eq!(s.pids("api"), api1);

    let log = audit(&s);
    let reloads: Vec<&Value> = log.iter().filter(|l| l["tool"] == "reload").collect();
    assert_eq!(reloads.len(), 2, "{log:?}");
    assert!(
        reloads
            .iter()
            .all(|l| l["result"] == "allowed" && l["caller"] == "agent")
    );
}

/// An invalid file never replaces the running config: the error comes back, no process is
/// touched, and a later valid file applies.
#[test]
fn atlas_reload_with_an_invalid_file_keeps_the_running_config() {
    let s = Stack::new("");
    let mut c = s.client();
    let (err, text) = c.call("atlas_up", json!({"wait_ready": true}));
    assert!(!err, "{text}");
    let before: Vec<Vec<i64>> = ["api", "web", "gone"].iter().map(|n| s.pids(n)).collect();

    for bad in [
        "name: lifecycle\nservices:\n  api: {commmand: x}\n",
        "name: lifecycle\nservices: [unclosed\n",
        "name: lifecycle\nservices:\n  api: {command: x, depends_on: [ghost]}\n",
    ] {
        std::fs::write(s.p.root().join("atlas.yaml"), bad).unwrap();
        let (err, text) = c.call("atlas_reload", json!({}));
        assert!(err, "{bad}: {text}");
        assert!(text.contains("running config is unchanged"), "{text}");
        let after: Vec<Vec<i64>> = ["api", "web", "gone"].iter().map(|n| s.pids(n)).collect();
        assert_eq!(before, after, "an invalid file must not restart anything");
        assert!(all_running(&mut c, &["api", "web", "gone"]));
    }
    let log = audit(&s);
    let last = log.iter().rev().find(|l| l["tool"] == "reload").unwrap();
    assert_eq!(last["result"], "error", "{last}");

    // Valid again: applies against the config that was running, not against the broken one.
    s.write(&["api", "web", "gone"], "-v3", "");
    let (err, text) = c.call("atlas_reload", json!({}));
    assert!(!err, "{text}");
    assert_eq!(json_of(&text)["restarted"], json!(["api"]), "{text}");
}

/// The policy is read when the run starts: an agent that edits `agents:` and reloads gets
/// the other changes, is told the policy needs a restart, and stays as restricted as before.
#[test]
fn atlas_reload_is_gated_and_never_loosens_the_agents_policy() {
    let s = Stack::new("reload: deny");
    let mut c = s.client();
    let det = s.atlas(&["dev", "--detach"]);
    assert!(det.status.success());
    wait_for("running", HANG, || {
        all_running(&mut c, &["api"]).then_some(())
    });
    let (err, text) = c.call("atlas_reload", json!({}));
    assert!(err && text.contains("denies agents reload:"), "{text}");
    assert_eq!(audit(&s).last().unwrap()["result"], "denied");

    // Loosening the file is not applied by a reload (`needs_restart` names it)...
    let s2 = Stack::new("control: deny\nreload: allow");
    let mut c2 = s2.client();
    let (err, text) = c2.call("atlas_up", json!({}));
    assert!(err, "control: deny without `up: allow` refuses: {text}");
    let det = s2.atlas(&["dev", "--detach"]);
    assert!(det.status.success());
    wait_for("running", HANG, || {
        all_running(&mut c2, &["api"]).then_some(())
    });
    s2.write(&["api", "web", "gone"], "", "control: allow\nreload: allow");
    let (err, text) = c2.call("atlas_reload", json!({}));
    assert!(!err, "{text}");
    assert_eq!(json_of(&text)["needs_restart"], json!(["agents"]), "{text}");
    let (err, text) = c2.call("atlas_restart_service", json!({"service": "api"}));
    assert!(
        err && text.contains("denies agents restart_service"),
        "{text}"
    );
}

/// `atlas_restart_service { wait: true }` returns after the service is ready again; without
/// `wait` the answer says where to wait.
#[test]
fn restart_with_wait_returns_after_the_service_is_ready_again() {
    let s = Stack::new("");
    let yaml = format!(
        "name: lifecycle\nservices:\n  slow:\n    command: \"sh -c 'sleep 1; echo listening; while true; do sleep 1; done # {}-slow'\"\n    ready_log: listening\n",
        s.token
    );
    std::fs::write(s.p.root().join("atlas.yaml"), yaml).unwrap();
    let mut c = s.client();
    let (err, text) = c.call("atlas_up", json!({"wait_ready": true}));
    assert!(!err, "{text}");
    let pid0 = s.pids("slow");

    let t = Instant::now();
    let (err, text) = c.call(
        "atlas_restart_service",
        json!({"service": "slow", "wait": true}),
    );
    assert!(!err, "{text}");
    let r = json_of(&text);
    assert!(
        r["ready"].as_str().unwrap().starts_with("ready after"),
        "{text}"
    );
    assert!(
        t.elapsed() >= Duration::from_secs(1),
        "waited for the 1s startup"
    );
    assert_eq!(
        service_state(&status(&mut c), "slow").as_deref(),
        Some("running")
    );
    assert!(
        s.pids("slow").iter().all(|p| !pid0.contains(p)),
        "it really restarted"
    );

    let (err, text) = c.call("atlas_restart_service", json!({"service": "slow"}));
    assert!(!err, "{text}");
    let r = json_of(&text);
    assert_eq!(r["queued"], true);
    assert!(
        r["next"].as_str().unwrap().contains("atlas_wait_ready"),
        "{text}"
    );
}

/// Nothing an agent can call stops the whole stack: no such tool, and the control socket
/// refuses `shutdown` from a caller that says it is an agent.
#[test]
fn no_tool_stops_the_whole_stack() {
    let s = Stack::new("");
    let mut c = s.client();
    let (err, text) = c.call("atlas_up", json!({"wait_ready": true}));
    assert!(!err, "{text}");
    let r = c.request("tools/list", json!({"wait_ready": true}));
    for t in r["result"]["tools"].as_array().unwrap() {
        let n = t["name"].as_str().unwrap();
        assert!(
            !n.contains("down") && !n.contains("shutdown") && n != "atlas_stop",
            "{n} could stop the whole stack"
        );
    }
    let mut sock = std::os::unix::net::UnixStream::connect(s.p.logs().join("atlas.sock")).unwrap();
    sock.set_read_timeout(Some(HANG)).unwrap();
    sock.write_all(br#"{"cmd":"shutdown","args":{},"caller":{"kind":"agent","name":"x"}}"#)
        .unwrap();
    sock.write_all(b"\n").unwrap();
    let mut line = String::new();
    BufReader::new(&sock).read_line(&mut line).unwrap();
    let reply = json_of(&line);
    assert_eq!(reply["ok"], false, "{reply}");
    assert!(
        reply["error"].as_str().unwrap().contains("agents may not"),
        "{reply}"
    );
    assert!(
        all_running(&mut c, &["api", "web", "gone"]),
        "still running"
    );
}
