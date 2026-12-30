//! #1558: an agent's `atlas term send` reaches another agent at work and nothing else. It could type
//! `atlas chat answer … --allow` into the person's shell, where it ran as theirs and answered its own prompt.
//! Every terminal, program and hostd here is the test's own.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use atlas_host::{HostClient, paths};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::common::*;

struct Rig {
    tmp: tempfile::TempDir,
    home: Vec<(&'static str, String)>,
    c: HostClient,
    _d: Daemon,
    n: std::cell::Cell<u32>,
}

impl Rig {
    /// `home`: the hostd's `HOME`, relative to the test's folder.
    async fn new(home: &str) -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("snd")
            .tempdir_in("/tmp")
            .unwrap();
        let root = tmp.path().to_path_buf();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // The agent: it keeps every line typed into it.
        script(
            &bin.join("claude"),
            "echo ready\nwhile IFS= read -r l; do printf '%s\\n' \"$l\" >> \"$1\"; case \"$l\" in '!'*) . \"${l#!}\" ;; esac; done",
        );
        let mut env = fake_home(&root);
        let at = root.join(home).to_string_lossy().into_owned();
        std::fs::create_dir_all(&at).unwrap();
        env.retain(|(k, _)| *k != "HOME");
        env.push(("HOME", at));
        let strs: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let d = spawn_with(&root, &strs);
        // The app: what it writes for an agent says whose it is (`from_agent`).
        let c = connect_when_up_as(&root, "desktop").await;
        Self {
            tmp,
            home: env,
            c,
            _d: d,
            n: Default::default(),
        }
    }

    fn dir(&self) -> &Path {
        self.tmp.path()
    }

    async fn create(&self, pane: &str, argv: Value) -> String {
        let args = json!({"cwd": self.dir(), "argv": argv, "scope": {"pane_key": pane}});
        let v = self.c.call("pty_create", args).await.unwrap();
        v["pty"].as_str().unwrap().to_string()
    }

    /// A terminal with the fake agent in front; `log` is what it was told.
    async fn agent(&self, pane: &str) -> (String, PathBuf) {
        let log = self.dir().join(format!("{pane}.log"));
        let bin = self.dir().join("bin/claude");
        let pty = self.create(pane, json!([bin, log])).await;
        until(async || {
            let v = self.c.call("pty_read", json!({"pty": pty})).await.unwrap();
            v["text"].as_str().unwrap().contains("ready")
        })
        .await;
        (pty, log)
    }

    fn says(&self, pane: &str, payload: Value) {
        let body = json!({"pane_key": pane, "payload": payload});
        let r = post_hook(self.dir(), "claude", &body, None);
        assert!(r.starts_with("HTTP/1.1 2"), "{r}");
    }

    /// `atlas term send`, as a person or (`Some(own terminal)`) run by the agent of that terminal, which is how
    /// hostd knows it: its exit code and what it printed.
    async fn send(&self, caller: Option<&str>, pty: &str, text: &str) -> (i32, String) {
        let Some(own) = caller else {
            let mut c = Command::new(BIN);
            c.args(["term", "send", pty, text, "--enter", "--json"]);
            for k in atlas_core::agents::agent_markers().chain(["ATLAS_PTY_ID"]) {
                c.env_remove(k);
            }
            c.envs(self.home.iter().map(|(k, v)| (*k, v)))
                .env(paths::DIR_ENV, self.dir())
                .stdin(Stdio::null());
            let o = c.output().unwrap();
            return (
                o.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&o.stdout).into_owned(),
            );
        };
        let n = self.n.get();
        self.n.set(n + 1);
        let [file, out, rc] = ["cmd", "out", "rc"].map(|k| self.dir().join(format!("{k}{n}")));
        let env: String = self
            .home
            .iter()
            .map(|(k, v)| format!("{k}='{v}' "))
            .collect();
        let text = text.replace('\'', r"'\''");
        std::fs::write(
            &file,
            format!(
                "( env OMPCODE=1 {env}{}='{}' '{BIN}' term send '{pty}' '{text}' --enter --json ) > '{}' 2>/dev/null < /dev/null; echo $? > '{}'\n",
                paths::DIR_ENV,
                self.dir().display(),
                out.display(),
                rc.display()
            ),
        )
        .unwrap();
        let line = B64.encode(format!("!{}\r", file.display()));
        self.c
            .call("pty_write", json!({"pty": own, "data": line}))
            .await
            .unwrap();
        until(async || std::fs::read_to_string(&rc).is_ok_and(|c| c.ends_with('\n'))).await;
        let code = std::fs::read_to_string(&rc)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        (code, std::fs::read_to_string(out).unwrap())
    }

    /// The write the desktop app makes for an agent.
    async fn write_as(
        &self,
        caller: &str,
        pty: &str,
        data: &str,
    ) -> Result<Value, atlas_host::client::CallError> {
        let args = json!({"pty": pty, "data": B64.encode(data), "from_agent": caller});
        self.c.call("pty_write", args).await
    }

    async fn refused(&self, caller: &str, pty: &str, reason: &str) {
        self.refused_typing(caller, pty, "typed-by-the-agent", reason)
            .await;
    }

    async fn refused_typing(&self, caller: &str, pty: &str, text: &str, reason: &str) {
        let (code, said) = self.send(Some(caller), pty, text).await;
        assert_eq!(code, 3, "{reason}: {said}");
        let v: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(v["code"], "term.agent_refused");
        assert_eq!(v["args"], json!({"pty": pty, "reason": reason}), "{said}");
        let chat = matches!(reason, "no_agent" | "unknown").then_some("atlas chat send");
        assert_eq!(v["next"], json!(chat), "{said}");
    }

    async fn sent(&self, caller: Option<&str>, pty: &str, text: &str) {
        let (code, said) = self.send(caller, pty, text).await;
        assert_eq!(code, 0, "{said}");
    }
}

async fn until(mut done: impl AsyncFnMut() -> bool) {
    for _ in 0..200 {
        if done().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("never happened");
}

async fn lines(log: &Path, last: &str) -> String {
    until(async || std::fs::read_to_string(log).is_ok_and(|t| t.ends_with(&format!("{last}\n"))))
        .await;
    std::fs::read_to_string(log).unwrap()
}

#[tokio::test]
async fn an_agent_prompts_another_agent_at_work_and_never_one_that_asks_a_person() {
    let rig = Rig::new("home").await;
    let (me, _) = rig.agent("me").await;
    let (other, log) = rig.agent("other").await;

    // Nothing reported yet: what it is showing cannot be told.
    rig.refused(&me, &other, "unknown").await;

    rig.says("other", json!({"event": "user_prompt_submit"}));
    rig.sent(Some(&me), &other, "working-prompt").await;
    rig.says("other", json!({"event": "stop"}));
    rig.sent(Some(&me), &other, "idle-prompt").await;

    rig.says("other", json!({"event": "permission_request"}));
    rig.refused(&me, &other, "needs_person").await;
    rig.says("other", json!({"event": "user_prompt_submit"}));
    rig.says(
        "other",
        json!({"event": "pre_tool_use", "tool_name": "AskUserQuestion"}),
    );
    rig.refused(&me, &other, "needs_person").await;

    // The person still answers it.
    rig.sent(None, &other, "the-person-answers").await;
    assert_eq!(
        lines(&log, "the-person-answers").await,
        "working-prompt\nidle-prompt\nthe-person-answers\n"
    );

    rig.says("me", json!({"event": "user_prompt_submit"}));
    rig.refused(&me, &me, "own").await;
}

#[tokio::test]
async fn an_agent_never_types_into_the_persons_shell() {
    let rig = Rig::new("home").await;
    let (me, _) = rig.agent("me").await;
    let shell = rig.create("shell", json!(["/bin/sh", "-i"])).await;
    rig.refused(&me, &shell, "no_agent").await;
    // Also when an agent that once ran there is still on record.
    rig.says("shell", json!({"event": "user_prompt_submit"}));
    rig.refused(&me, &shell, "no_agent").await;

    let log = rig.dir().join("shell.log");
    rig.sent(None, &shell, &format!("echo person >> '{}'", log.display()))
        .await;
    assert_eq!(lines(&log, "person").await, "person\n");
}

#[tokio::test]
async fn an_instance_an_agent_started_for_its_tests_takes_what_that_agent_types() {
    // `atlas desktop --agent` gives its hostd this HOME.
    let rig = Rig::new("atlas-agent-t/home").await;
    let shell = rig.create("shell", json!(["/bin/sh", "-i"])).await;
    let log = rig.dir().join("shell.log");
    let (me, _) = rig.agent("me").await;
    rig.sent(
        Some(&me),
        &shell,
        &format!("echo agent >> '{}'", log.display()),
    )
    .await;
    assert_eq!(lines(&log, "agent").await, "agent\n");
}

#[tokio::test]
async fn an_agent_types_text_into_another_agent_and_never_keys() {
    let rig = Rig::new("home").await;
    let (me, _) = rig.agent("me").await;
    let (other, log) = rig.agent("other").await;
    rig.says("other", json!({"event": "user_prompt_submit"}));

    // Shift+Tab, Ctrl-C, and a paste end that would turn the rest into keys.
    for keys in ["\x1b[Z", "\x03", "a\x1b[201~b"] {
        rig.refused_typing(&me, &other, keys, "control_keys").await;
        for data in [keys.to_string(), format!("\x1b[200~{keys}\x1b[201~")] {
            let e = rig.write_as(&me, &other, &data).await.unwrap_err();
            assert!(e.to_string().contains("only type text"), "{data:?}: {e}");
        }
    }

    // A prompt of several lines: as the CLI writes it, and as the app does (paste, then Enter).
    rig.sent(Some(&me), &other, "one\n\ttwo ✓").await;
    rig.write_as(&me, &other, "\x1b[200~three\nfour\x1b[201~")
        .await
        .unwrap();
    rig.write_as(&me, &other, "\r").await.unwrap();
    assert_eq!(
        lines(&log, "four\x1b[201~").await,
        "one\n\ttwo ✓\n\x1b[200~three\nfour\x1b[201~\n"
    );
}
