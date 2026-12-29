//! `atlas chat` over a real hostd of the test's own, with fake engines that speak the frames a real claude printed. HOME,
//! the login shell's PATH and the hostd dir are the test's: no engine of the person's runs and nothing is paid.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use base64::Engine;
use serde_json::Value;

use crate::common::*;

const REPLAY: &str = include_str!("../../../atlas-host/src/chat/testdata/replay.mjs");
const APPROVAL: &str = include_str!("../../../atlas-host/src/chat/testdata/claude-approval.jsonl");
const STOP: &str = include_str!("../../../atlas-host/src/chat/testdata/claude-stop.jsonl");

/// What marks a shell as an agent's: none of the test runner's may reach a command that stands for a person's.
struct Rig {
    dir: tempfile::TempDir,
    _hostd: Daemon,
}

// Stopped, not only killed: a hostd that is killed leaves its engines in the keeper for the next one.
impl Drop for Rig {
    fn drop(&mut self) {
        let hostd = self.path("hostd");
        hostd_cmd(&hostd, &["--stop"]);
        if let Some(keeper) = atlas_host::keeper::pid(&hostd) {
            atlas_core::sys::signal_pid(keeper, atlas_core::sys::SIGKILL);
        }
    }
}

fn script(path: PathBuf, body: &str) {
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

impl Rig {
    async fn start() -> Self {
        Self::start_with(&[]).await
    }

    /// A rig whose hostd is started with `env` too.
    async fn start_with(env: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (home, bin) = (root.join("home"), root.join("bin"));
        for d in [&home, &bin, &root.join("work"), &home.join(".config/fish")] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(root.join("replay.mjs"), REPLAY).unwrap();
        let node = String::from_utf8(
            Command::new("sh")
                .args(["-c", "command -v node"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let at = root.display();
        script(
            bin.join("claude"),
            &format!(
                "exec {} {at}/replay.mjs {at}/claude.jsonl {at} \"$@\"",
                node.trim()
            ),
        );
        for other in ["omp", "codex", "opencode"] {
            script(bin.join(other), "exit 1");
        }
        // hostd asks the account's login shell for the PATH: whichever it is, the fakes come first.
        let posix = format!("export PATH=\"{at}/bin:$PATH\"\n");
        for rc in [
            ".zshrc",
            ".zprofile",
            ".profile",
            ".bash_profile",
            ".bashrc",
        ] {
            std::fs::write(home.join(rc), &posix).unwrap();
        }
        std::fs::write(
            home.join(".config/fish/config.fish"),
            format!("set -gx PATH {at}/bin $PATH\n"),
        )
        .unwrap();
        let path = format!("{at}/bin:{}", std::env::var("PATH").unwrap_or_default());
        let hostd = root.join("hostd");
        let (config, claude) = (home.join(".config"), home.join(".claude"));
        let mut all = vec![
            ("HOME", home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", config.to_str().unwrap()),
            ("CLAUDE_CONFIG_DIR", claude.to_str().unwrap()),
            ("PATH", &path),
            ("SHELL", "/bin/sh"),
            ("ATLAS_MOBILE_RELAY", "0"),
            ("ATLAS_MOBILE_LOOPBACK", "1"),
        ];
        all.extend_from_slice(env);
        let daemon = spawn_with(&hostd, &all);
        connect_when_up(&hostd).await;
        Rig {
            dir,
            _hostd: daemon,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// What claude says from its next start on.
    fn engine(&self, recording: &str) {
        std::fs::write(self.path("claude.jsonl"), recording).unwrap();
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(BIN);
        cmd.arg("chat")
            .args(args)
            .env("ATLAS_HOSTD_DIR", self.path("hostd"))
            .env("HOME", self.path("home"))
            .env("ATLAS_LANG", "en")
            .stdin(Stdio::null());
        for agent in atlas_core::agents::agent_markers() {
            cmd.env_remove(agent);
        }
        cmd
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.run(&[args, &["--json"]].concat());
        assert!(out.status.success(), "{args:?}: {out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// A command that must fail: its exit code and its error object.
    fn fails(&self, mut cmd: Command) -> (i32, Value) {
        let out = cmd.arg("--json").output().unwrap();
        let v: Value =
            serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"));
        (out.status.code().unwrap(), v["error"].clone())
    }

    fn open(&self) -> String {
        let work = self.path("work");
        let v = self.json(&["open", "--agent", "claude", "--cwd", work.to_str().unwrap()]);
        v["conversation"].as_str().unwrap().to_string()
    }

    /// The messages claude was given.
    fn given(&self) -> usize {
        std::fs::read_to_string(self.path("in.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| serde_json::from_str::<Value>(l).unwrap()["type"] == "user")
            .count()
    }

    /// The card that waits.
    async fn ask(&self, chat: &str) -> String {
        for _ in 0..200 {
            let v = self.json(&["export", chat]);
            let held = v["events"]
                .as_array()
                .unwrap()
                .iter()
                .find(|l| l["event"]["type"] == "approval_held");
            if let Some(line) = held {
                return line["ask"]["id"].as_str().unwrap().to_string();
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("no card");
    }
}

/// The models of the recording: the answer to `initialize` alone.
fn models() -> String {
    let mut lines = APPROVAL.lines();
    let init = lines.next().unwrap();
    let answer = lines.find(|l| l.contains("\"control_response\"")).unwrap();
    format!("{init}\n{answer}\n")
}

#[tokio::test]
async fn send_follow_answer_and_export_a_turn() {
    let rig = Rig::start().await;
    // First, and with no turn: what runs as `claude` is the test's fake, or nothing is sent.
    rig.engine(&models());
    let v = rig.json(&["models"]);
    assert!(rig.path("argv.log").exists(), "not the fake claude: {v}");
    assert_eq!(v["engines"]["claude"]["status"], "ok", "{v}");
    assert_eq!(v["unanswered"], serde_json::json!([]), "{v}");
    assert!(
        !v["engines"]["claude"]["models"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    rig.engine(APPROVAL);
    let chat = rig.open();
    let list = rig.json(&["list"]);
    assert_eq!(list["chats"][0]["conversation"], chat.as_str());

    let sent = rig.json(&["send", &chat, "go", "--client-id", "m1"]);
    assert_eq!(sent["client_id"], "m1");
    let again = rig.json(&["send", &chat, "go", "--client-id", "m1"]);
    assert_eq!(again["client_id"], "m1");
    let ask = rig.ask(&chat).await;
    assert_eq!(rig.given(), 1, "one id is one message");

    // Inside an agent's session no one answers, whosever the chat is.
    for marker in ["CLAUDECODE", "OMPCODE", "CODEX_SANDBOX"] {
        let mut cmd = rig.cmd(&["answer", &chat, &ask, "--allow"]);
        cmd.env(marker, "1");
        let (code, error) = rig.fails(cmd);
        assert_eq!(
            (code, error["code"].as_str()),
            (5, Some("chat.agent_refused"))
        );
    }
    let mut cmd = rig.cmd(&["switch", &chat, "--mode", "bypassPermissions"]);
    cmd.env("CLAUDECODE", "1");
    assert_eq!(rig.fails(cmd).0, 5);
    for args in [
        &["trust", "."][..],
        &["open", &chat, "--terminal"],
        &["export", &chat, "--debug"],
        &["delete", &chat],
    ] {
        let mut cmd = rig.cmd(args);
        cmd.env("ATLAS_CHAT_ID", "other");
        assert_eq!(rig.fails(cmd).0, 5, "{args:?}");
    }

    let follow = rig
        .cmd(&["follow", &chat, "--turn", "m1", "--json"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    rig.json(&["answer", &chat, &ask, "--allow"]);
    let out = follow.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let lines: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.last().unwrap()["event"]["phase"], "done");
    assert!(
        lines
            .iter()
            .any(|l| l["event"]["type"] == "message" && l["event"]["text"] == "done")
    );
    let seqs: Vec<u64> = lines.iter().filter_map(|l| l["seq"].as_u64()).collect();
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "an event twice: {seqs:?}"
    );

    let md = rig.run(&["export", &chat]);
    let md = String::from_utf8(md.stdout).unwrap();
    assert!(md.contains("## You\n\ngo") && md.contains("`Bash`"), "{md}");
    assert!(rig.json(&["export", &chat])["frames"].is_null());
    assert!(
        !rig.json(&["export", &chat, "--debug"])["frames"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    let dry = rig.json(&["switch", &chat, "--agent", "omp", "--dry-run"]);
    assert_eq!(dry["switch"]["to"], "omp");
    assert!(dry["switch"]["carried"].as_u64().unwrap() >= 2, "{dry}");
    assert_eq!(rig.json(&["list"])["chats"][0]["agent"], "claude");
    let dry = rig.json(&["open", &chat, "--terminal", "--dry-run"]);
    assert_eq!(dry["released"], false);
    assert_eq!(rig.json(&["list"])["chats"][0]["released"], false);
    assert_eq!(rig.json(&["delete", &chat, "--dry-run"])["deleted"], false);
    assert_eq!(rig.json(&["delete", &chat])["deleted"], true);
    assert!(rig.json(&["list"])["chats"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn queue_and_stop_a_running_turn() {
    let rig = Rig::start().await;
    rig.engine(&models());
    rig.json(&["models"]);
    assert!(rig.path("argv.log").exists(), "not the fake claude");
    rig.engine(STOP);
    let chat = rig.open();
    rig.json(&["send", &chat, "go", "--client-id", "m1"]);
    // A screenshot's size: past what one request line of hostd holds.
    let shot = rig.path("shot.png");
    let mut png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC")
        .unwrap();
    png.resize(2 * 1024 * 1024, 0);
    std::fs::write(&shot, png).unwrap();
    let shot = shot.to_str().unwrap();
    let waiting = rig.json(&["send", &chat, "later", "--client-id", "m2", "--image", shot]);
    assert_eq!(waiting["queued"], true);
    let queued = rig.json(&["queue", &chat]);
    assert_eq!(queued["items"][0]["client_id"], "m2");
    assert!(
        queued["items"][0]["images"][0]["hash"].is_string(),
        "{queued}"
    );
    let edited = rig.json(&["queue", &chat, "--edit", "m2", "- later still"]);
    assert_eq!(edited["items"][0]["text"], "- later still");
    let dry = rig.json(&["stop", &chat, "--dry-run"]);
    assert_eq!(
        (dry["stopping"].as_bool(), dry["queued"].as_u64()),
        (Some(true), Some(1))
    );
    assert_eq!(rig.json(&["stop", &chat])["stopping"], true);
    let out = rig.run(&["follow", &chat, "--turn", "m1", "--json"]);
    assert_eq!(out.status.code(), Some(9), "{out:?}");
    assert_eq!(rig.json(&["queue", &chat])["paused"], true);
    let (code, error) = rig.fails(rig.cmd(&["follow", &chat, "--turn", "nobody"]));
    assert_eq!(
        (code, error["code"].as_str()),
        (3, Some("chat.unknown_turn"))
    );
    let (code, error) = rig.fails(rig.cmd(&["queue", &chat, "--remove", "nobody"]));
    assert_eq!((code, error["code"].as_str()), (3, Some("chat.not_queued")));
}

#[tokio::test]
async fn an_unknown_chat_and_a_stopped_hostd_say_what_to_run_next() {
    let rig = Rig::start().await;
    let (code, error) = rig.fails(rig.cmd(&["send", "abc", "hi"]));
    assert_eq!(
        (code, error["code"].as_str()),
        (3, Some("chat.unknown_conversation"))
    );
    assert_eq!(error["next"], "atlas chat list");

    let mut cmd = rig.cmd(&["list"]);
    cmd.env("ATLAS_HOSTD_DIR", rig.path("nobody"));
    let (code, error) = rig.fails(cmd);
    assert_eq!((code, error["code"].as_str()), (4, Some("chat.hostd_down")));
    assert_eq!(error["next"], "atlas hostd");
}

fn hook(claude: &std::path::Path) {
    hooks(claude, "touch ran");
}

fn hooks(folder: &std::path::Path, command: &str) {
    let claude = folder.join(".claude");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::write(
        claude.join("settings.json"),
        format!(r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{command}"}}]}}]}}}}"#),
    )
    .unwrap();
}

/// The words of a `next` command, after `atlas chat`.
fn words(next: &str) -> Vec<&str> {
    next.strip_prefix("atlas chat ")
        .unwrap()
        .split(' ')
        .collect()
}

#[tokio::test]
async fn an_untrusted_folder_says_what_it_would_run_until_a_person_trusts_it() {
    let rig = Rig::start().await;
    rig.engine(&models());
    rig.json(&["models"]);
    assert!(rig.path("argv.log").exists(), "not the fake claude");
    rig.engine(APPROVAL);
    // A folder under a repository's root, with hooks of its own: trusting the root would not do.
    let root = rig.path("work").canonicalize().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    let sub = root.join("app");
    hook(&sub);
    let v = rig.json(&["open", "--agent", "claude", "--cwd", sub.to_str().unwrap()]);
    let chat = v["conversation"].as_str().unwrap().to_string();
    let started = std::fs::read_to_string(rig.path("argv.log")).unwrap();

    let (code, error) = rig.fails(rig.cmd(&["send", &chat, "go", "--client-id", "m1"]));
    assert_eq!(
        (code, error["code"].as_str()),
        (6, Some("chat.folder_not_trusted"))
    );
    assert_eq!(error["args"]["runs"][0]["command"], "touch ran");
    assert_eq!(error["args"]["client_id"], "m1");
    assert_eq!(
        std::fs::read_to_string(rig.path("argv.log")).unwrap(),
        started,
        "an engine started"
    );
    let told = String::from_utf8(rig.run(&["send", &chat, "go"]).stderr).unwrap();
    assert!(
        told.contains("touch ran") && told.contains("atlas chat trust "),
        "{told}"
    );

    // Trust is the person's, the listing too; listing grants nothing.
    let mut cmd = rig.cmd(&["trust", sub.to_str().unwrap()]);
    cmd.env("CLAUDECODE", "1");
    assert_eq!(rig.fails(cmd).0, 5);
    let (code, listed) = rig.fails(rig.cmd(&["trust", sub.to_str().unwrap()]));
    assert_eq!(
        (code, listed["code"].as_str()),
        (6, Some("chat.folder_not_trusted"))
    );
    assert_eq!(rig.fails(rig.cmd(&["send", &chat, "go"])).0, 6);

    // What was shown is what is granted: a hook changed since is refused.
    let next = error["next"].as_str().unwrap().to_string();
    assert!(
        next.contains(sub.to_str().unwrap()) && next.contains("--digest "),
        "{next}"
    );
    hooks(&sub, "touch worse");
    assert_eq!(rig.fails(rig.cmd(&words(&next))).0, 6);
    hook(&sub);
    let mut cmd = rig.cmd(&words(&next));
    cmd.env("CLAUDECODE", "1");
    assert_eq!(rig.fails(cmd).0, 5);
    assert_eq!(rig.json(&words(&next))["trusted"], true);
    assert_eq!(
        rig.json(&["send", &chat, "go", "--client-id", "m1"])["client_id"],
        "m1"
    );
}

#[tokio::test]
async fn a_hostd_started_by_an_agent_does_not_make_the_persons_terminals_an_agents() {
    let rig = Rig::start_with(&[
        ("CLAUDECODE", "1"),
        ("OMPCODE", "1"),
        ("CODEX_THREAD_ID", "t"),
    ])
    .await;
    let c = connect_when_up(&rig.path("hostd")).await;
    let seen = rig.path("seen");
    let script = format!(
        "echo \"[$CLAUDECODE$OMPCODE$CODEX_THREAD_ID]\" > {}",
        seen.display()
    );
    let pty = c
        .call(
            "pty_create",
            serde_json::json!({"cwd": rig.path("work"), "argv": ["sh", "-c", script]}),
        )
        .await
        .unwrap();
    wait_exited(&c, pty["pty"].as_str().unwrap()).await;
    assert_eq!(std::fs::read_to_string(seen).unwrap().trim(), "[]");
}

#[tokio::test]
async fn a_shell_holds_a_session_only_while_its_agent_runs_and_is_never_told_to_be_killed() {
    let rig = Rig::start().await;
    rig.engine(APPROVAL);
    let work = rig.path("work");
    let v = rig.json(&[
        "open",
        "--agent",
        "claude",
        "--cwd",
        work.to_str().unwrap(),
        "--session",
        "abc123",
    ]);
    let chat = v["conversation"].as_str().unwrap().to_string();
    let c = connect_when_up(&rig.path("hostd")).await;
    c.call(
        "pty_create",
        serde_json::json!({"cwd": work, "argv": ["sh", "-c", "read x"], "scope": {"pane_key": "p1"}}),
    )
    .await
    .unwrap();
    let said = |event: &str| {
        let body = serde_json::json!({"pane_key": "p1", "payload": {"event": event, "session_id": "abc123"}});
        post_hook(&rig.path("hostd"), "claude", &body, None)
    };
    said("session_start");
    let (code, error) = rig.fails(rig.cmd(&["send", &chat, "go"]));
    assert_eq!(
        (code, error["code"].as_str()),
        (7, Some("chat.session_in_terminal"))
    );
    assert_eq!(error["next"], format!("atlas chat open {chat}"), "{error}");
    said("session_end");
    rig.json(&["send", &chat, "go"]);
}

#[tokio::test]
async fn always_needs_a_rule_the_card_names() {
    let rig = Rig::start().await;
    rig.engine(&APPROVAL.replace("\"permission_suggestions\"", "\"no_suggestions\""));
    let chat = rig.open();
    rig.json(&["send", &chat, "go"]);
    let ask = rig.ask(&chat).await;
    let (code, error) = rig.fails(rig.cmd(&["answer", &chat, &ask, "--allow", "--always"]));
    assert_eq!((code, error["code"].as_str()), (7, Some("chat.no_rule")));
    rig.json(&["answer", &chat, &ask, "--allow"]);
}

#[tokio::test]
async fn following_a_waiting_message_ends_when_it_is_removed() {
    let rig = Rig::start().await;
    rig.engine(STOP);
    let chat = rig.open();
    rig.json(&["send", &chat, "go", "--client-id", "m1"]);
    rig.json(&["send", &chat, "later", "--client-id", "m2"]);
    let mut follow = rig
        .cmd(&["follow", &chat, "--turn", "m2", "--json"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    rig.json(&["queue", &chat, "--remove", "m2"]);
    for _ in 0..200 {
        if follow.try_wait().unwrap().is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let ended = follow.try_wait().unwrap();
    let _ = follow.kill();
    assert_eq!(ended.and_then(|s| s.code()), Some(9), "follow did not end");
    rig.json(&["stop", &chat]);
}

/// The agent crashed, or one with no end hook: nothing says it ended, and the shell is back at its prompt.
#[cfg(unix)]
#[tokio::test]
async fn a_shell_at_its_prompt_holds_no_session() {
    let rig = Rig::start().await;
    rig.engine(APPROVAL);
    let work = rig.path("work");
    let v = rig.json(&[
        "open",
        "--agent",
        "claude",
        "--cwd",
        work.to_str().unwrap(),
        "--session",
        "abc123",
    ]);
    let chat = v["conversation"].as_str().unwrap().to_string();
    let c = connect_when_up(&rig.path("hostd")).await;
    c.call(
        "pty_create",
        serde_json::json!({"cwd": work, "argv": ["/bin/sh"], "scope": {"pane_key": "p1"}}),
    )
    .await
    .unwrap();
    let body = serde_json::json!({"pane_key": "p1", "payload": {"event": "session_start", "session_id": "abc123"}});
    post_hook(&rig.path("hostd"), "claude", &body, None);
    rig.json(&["send", &chat, "go"]);
}
