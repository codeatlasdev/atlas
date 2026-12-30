//! `atlas chat` with an agent that speaks ACP, the person's own entry, over a real hostd of the test's own: the
//! scripted agent of `atlas-host` runs under node, HOME and the hostd dir are the test's, and nothing of the person's
//! is started.

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use crate::common::*;

const AGENT: &str = include_str!("../../../atlas-host/src/chat/testdata/acp-agent.mjs");

struct Rig {
    dir: tempfile::TempDir,
    env: Vec<(&'static str, String)>,
    hostd: Option<Daemon>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.stop();
        atlas_host::keeper::end(&self.path("hostd"));
    }
}

impl Rig {
    /// A hostd whose person has the agents `mine` and `newer` (it answers ACP version 2).
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let env = fake_home(root);
        std::fs::create_dir_all(root.join("work")).unwrap();
        std::fs::write(root.join("work/a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(root.join("acp-agent.mjs"), AGENT).unwrap();
        let node = Command::new("sh")
            .args(["-c", "command -v node"])
            .output()
            .unwrap();
        let node = String::from_utf8(node.stdout).unwrap();
        let args = json!([root.join("acp-agent.mjs"), root]);
        let newer = json!([root.join("acp-agent.mjs"), root, "--v2"]);
        let settings = json!({"acpAgents": [
            {"id": "mine", "command": node.trim(), "args": args},
            {"id": "newer", "command": node.trim(), "args": newer},
        ]});
        std::fs::create_dir_all(root.join("home/.atlas/desktop")).unwrap();
        std::fs::write(
            root.join("home/.atlas/desktop/settings.json"),
            settings.to_string(),
        )
        .unwrap();
        let mut rig = Rig {
            dir,
            env,
            hostd: None,
        };
        rig.spawn().await;
        rig
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    async fn spawn(&mut self) {
        let mut env: Vec<(&str, &str)> = self.env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        env.push(("ATLAS_MOBILE_RELAY", "0"));
        env.push(("ATLAS_MOBILE_LOOPBACK", "1"));
        let hostd = self.path("hostd");
        self.hostd = Some(spawn_with(&hostd, &env));
        connect_when_up(&hostd).await;
    }

    fn stop(&mut self) {
        if let Some(mut hostd) = self.hostd.take() {
            let _ = hostd.0.kill();
            let _ = hostd.0.wait();
        }
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let mut cmd = Command::new(BIN);
        cmd.arg("chat")
            .args(args)
            .env("ATLAS_HOSTD_DIR", self.path("hostd"))
            .env("HOME", self.path("home"))
            .env("ATLAS_LANG", "en")
            .stdin(Stdio::null());
        for marker in atlas_core::agents::agent_markers() {
            cmd.env_remove(marker);
        }
        let out = cmd.output().unwrap();
        let printed = String::from_utf8_lossy(&out.stdout).into_owned();
        (out.status.code().unwrap(), printed)
    }

    fn json(&self, args: &[&str]) -> Value {
        let (code, printed) = self.run(&[args, &["--json"]].concat());
        assert_eq!(code, 0, "{args:?}: {printed}");
        serde_json::from_str(&printed).unwrap()
    }

    fn open(&self, agent: &str) -> String {
        let work = self.path("work");
        let v = self.json(&["open", "--agent", agent, "--cwd", work.to_str().unwrap()]);
        v["conversation"].as_str().unwrap().to_string()
    }

    fn events(&self, chat: &str) -> Vec<Value> {
        self.json(&["export", chat])["events"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn until(&self, chat: &str, what: &str, is: impl Fn(&Value) -> bool) -> Vec<Value> {
        for _ in 0..200 {
            let events = self.events(chat);
            if events.iter().any(&is) {
                return events;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("no {what} in {:#?}", self.events(chat));
    }

    async fn ended(&self, chat: &str, turn: &str, phase: &str) -> Vec<Value> {
        let events = self.until(chat, phase, |l| {
            l["turn"] == turn && l["event"]["phase"] == phase
        });
        events.await
    }

    async fn card(&self, chat: &str, turn: &str) -> String {
        let held = |l: &Value| l["turn"] == turn && l["event"]["type"] == "approval_held";
        let events = self.until(chat, "card", held).await;
        let line = events.iter().find(|l| held(l)).unwrap();
        line["ask"]["id"].as_str().unwrap().to_string()
    }

    fn file(&self) -> String {
        std::fs::read_to_string(self.path("work/a.txt")).unwrap()
    }
}

fn says(events: &[Value], text: &str) -> usize {
    events
        .iter()
        .filter(|l| l["event"]["type"] == "message" && l["event"]["text"] == text)
        .count()
}

#[tokio::test]
async fn an_acp_agent_answers_edits_on_a_yes_stops_dies_and_outlives_a_restart_of_hostd() {
    let mut rig = Rig::start().await;
    let chat = rig.open("mine");
    let send = |id: &str, text: &str| rig.json(&["send", &chat, text, "--client-id", id]);

    send("m1", "hello");
    assert_eq!(
        says(&rig.ended(&chat, "m1", "done").await, "heard: hello"),
        1
    );

    send("m2", "edit");
    let card = rig.card(&chat, "m2").await;
    assert_eq!(rig.file(), "one\ntwo\n", "nothing before the answer");
    rig.json(&["answer", &chat, &card, "--deny"]);
    let events = rig.ended(&chat, "m2", "done").await;
    assert_eq!(
        (rig.file().as_str(), says(&events, "not edited")),
        ("one\ntwo\n", 1)
    );

    send("m3", "edit");
    let card = rig.card(&chat, "m3").await;
    rig.json(&["answer", &chat, &card, "--allow"]);
    let events = rig.ended(&chat, "m3", "done").await;
    assert_eq!(rig.file(), "one\nTWO\n");
    let call = events
        .iter()
        .find(|l| l["turn"] == "m3" && l["event"]["type"] == "tool_ended")
        .unwrap();
    assert_eq!(call["event"]["files"][0]["path"], "a.txt", "{call}");

    send("m4", "wait");
    rig.until(&chat, "call", |l| {
        l["turn"] == "m4" && l["event"]["type"] == "tool_started"
    })
    .await;
    rig.json(&["stop", &chat]);
    rig.ended(&chat, "m4", "cancelled").await;

    send("m5", "die");
    rig.ended(&chat, "m5", "failed").await;
    send("m6", "again");
    assert_eq!(
        says(&rig.ended(&chat, "m6", "done").await, "heard: again"),
        1
    );

    rig.stop();
    rig.spawn().await;
    rig.json(&["send", &chat, "after", "--client-id", "m7"]);
    let events = rig.ended(&chat, "m7", "done").await;
    assert_eq!(says(&events, "heard: after"), 1);
    assert_eq!(
        says(&events, "heard: hello"),
        1,
        "the thread is not doubled"
    );
    assert_eq!(says(&events, "REPLAYED"), 0);
}

#[tokio::test]
async fn an_agent_of_a_newer_protocol_is_refused_in_words() {
    let rig = Rig::start().await;
    let chat = rig.open("newer");
    rig.run(&["send", &chat, "hello", "--client-id", "m1"]);
    rig.ended(&chat, "m1", "failed").await;
    let (code, printed) = rig.run(&["follow", &chat, "--turn", "m1"]);
    assert_ne!(code, 0);
    assert!(printed.contains("speaks ACP version 2"), "{printed}");
}
