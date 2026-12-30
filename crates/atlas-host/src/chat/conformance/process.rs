//! What hostd owes every engine, seen through the `chat_*` commands with the engine as a process (`replay.mjs` on a
//! recording): a message is given once, a torn line changes nothing, death at any line ends the turn once and the next
//! message resumes, a stop with a card open approves nothing.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::task::JoinSet;

use super::PICTURE;
use crate::chat::{Cmd, handle_coded};
use crate::server::Hub;

/// How many fake engines run at once.
const AT_ONCE: usize = 4;
const PROMPT: &str = "go-conformance";

struct Engine {
    agent: &'static str,
    script: &'static str,
    /// What an approval of this engine holds on its stdin.
    allowed: &'static str,
    /// What a start that carries on the session holds, in its arguments or its stdin.
    resumes: &'static str,
}

const ENGINES: &[Engine] = &[
    Engine {
        agent: "claude",
        script: include_str!("../testdata/claude-approval.jsonl"),
        allowed: r#""behavior":"allow""#,
        resumes: "--resume",
    },
    Engine {
        agent: "omp",
        script: include_str!("../testdata/omp-approval.jsonl"),
        allowed: r#""value":"Approve""#,
        resumes: "--resume",
    },
    Engine {
        agent: "codex",
        script: include_str!("frames/codex-approval.jsonl"),
        allowed: r#""decision":"accept"#,
        resumes: "thread/resume",
    },
    Engine {
        agent: "gemini",
        script: include_str!("frames/acp-turn.jsonl"),
        allowed: r#""optionId":"allow-once""#,
        resumes: "session/load",
    },
    Engine {
        agent: "opencode",
        script: include_str!("../../crew/engine/testdata/opencode.jsonl"),
        allowed: r#""behavior":"allow""#,
        resumes: "--session",
    },
];

struct Rig {
    dir: tempfile::TempDir,
    hub: Arc<Hub>,
    chat: String,
    agent: &'static str,
}

impl Rig {
    async fn open(agent: &'static str, script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root: PathBuf = dir.path().to_path_buf();
        let hub = Hub::scratch(&root.join("hostd")).unwrap();
        std::fs::write(
            root.join("replay.mjs"),
            include_str!("../testdata/replay.mjs"),
        )
        .unwrap();
        for folder in ["work", "home"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let bin = root.join(agent);
        let at = root.display();
        let run = format!("#!/bin/sh\nexec node {at}/replay.mjs {at}/script.jsonl {at} \"$@\"\n");
        std::fs::write(&bin, run).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(root.join("script.jsonl"), script).unwrap();
        *hub.chat.bins.lock() = Some(Arc::new(move |_: &str| Ok(bin.clone())));
        *hub.chat.home.lock() = Some(root.join("home"));
        let mut rig = Rig {
            dir,
            hub,
            chat: String::new(),
            agent,
        };
        let opened = rig
            .call(
                "chat_open",
                json!({"agent": agent, "cwd": root.join("work")}),
            )
            .await;
        rig.chat = opened["conversation"].as_str().unwrap().into();
        rig
    }

    async fn call(&self, cmd: &str, args: Value) -> Value {
        let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
        handle_coded(&self.hub, cmd, "desktop")
            .await
            .unwrap_or_else(|f| panic!("{}: {f:?}", self.agent))
    }

    async fn send(&self, id: &str) {
        self.call(
            "chat_send",
            json!({"conversation": self.chat, "client_id": id, "text": PROMPT}),
        )
        .await;
    }

    async fn thread(&self) -> Vec<Value> {
        let v = self
            .call("chat_since", json!({"conversation": self.chat}))
            .await;
        v["events"].as_array().unwrap().clone()
    }

    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }

    /// The thread once `done` accepts it.
    async fn until(&self, what: &str, done: impl Fn(&[Value]) -> bool) -> Vec<Value> {
        for _ in 0..1500 {
            let thread = self.thread().await;
            if done(&thread) {
                return thread;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("{}: no {what} in {:#?}", self.agent, self.thread().await);
    }

    /// Say yes to every card until `turns` turns have ended.
    async fn run_turns(&self, turns: usize) -> Vec<Value> {
        let mut answered = Vec::new();
        for _ in 0..1500 {
            let thread = self.thread().await;
            if ends(&thread).len() >= turns {
                return thread;
            }
            // An engine may name a card as an earlier one was: only what came after it closes it.
            for (at, ask) in thread.iter().enumerate() {
                if ask["event"]["type"] != "approval_held" {
                    continue;
                }
                let (id, seq) = (ask["ask"]["id"].clone(), ask["seq"].as_u64());
                let resolved = thread[at..]
                    .iter()
                    .any(|l| l["event"]["type"] == "approval_resolved" && l["event"]["req"] == id);
                if !resolved && !answered.contains(&seq) {
                    answered.push(seq);
                    self.call(
                        "chat_answer",
                        json!({"conversation": self.chat, "ask": id, "answer": {"allow": true}}),
                    )
                    .await;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "{}: the turn did not end in {:#?}",
            self.agent,
            self.thread().await
        );
    }
}

/// The phases that ended a turn.
fn ends(thread: &[Value]) -> Vec<&str> {
    thread
        .iter()
        .filter_map(|l| l["event"]["phase"].as_str())
        .filter(|p| matches!(*p, "done" | "failed" | "cancelled"))
        .collect()
}

/// What a client is shown, by kind: the clocks and ids of two runs differ.
fn shape(thread: &[Value]) -> Vec<String> {
    thread
        .iter()
        .filter(|l| l["event"]["type"].is_string())
        .map(|l| {
            let e = &l["event"];
            format!("{} {} {}", e["type"], e["phase"], e["code"])
        })
        .filter(|s| !s.contains("options") && !s.contains("context"))
        .collect()
}

/// Every card held was resolved.
fn cards_closed(thread: &[Value]) -> bool {
    let of = |kind: &str| thread.iter().filter(|l| l["event"]["type"] == kind).count();
    of("approval_held") == of("approval_resolved")
}

async fn clean(engine: &Engine, script: &str) -> Vec<String> {
    let rig = Rig::open(engine.agent, script).await;
    rig.send("m1").await;
    rig.send("m1").await;
    let thread = rig.run_turns(1).await;
    rig.send("m1").await;
    assert_eq!(ends(&thread), ["done"], "{}", engine.agent);
    let seqs: Vec<u64> = thread.iter().filter_map(|l| l["seq"].as_u64()).collect();
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "{}: {seqs:?}",
        engine.agent
    );
    let given =
        rig.log("in.log").matches(PROMPT).count() + rig.log("argv.log").matches(PROMPT).count();
    assert_eq!(
        given, 1,
        "{}: the message was given {given} times",
        engine.agent
    );
    assert!(
        thread.iter().all(|l| !l.to_string().contains(PICTURE)),
        "{}: picture bytes in the thread",
        engine.agent
    );
    shape(&thread)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_said_three_times_is_given_once_and_torn_lines_change_nothing() {
    for engine in ENGINES {
        let whole = clean(engine, engine.script).await;
        // Half of every line before the line itself, as a line of its own.
        let torn: String = engine
            .script
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                if l.starts_with('>') {
                    format!("{l}\n")
                } else {
                    let mut half = l.len() / 2;
                    while !l.is_char_boundary(half) {
                        half -= 1;
                    }
                    format!("{}\n{l}\n", &l[..half])
                }
            })
            .collect();
        assert_eq!(clean(engine, &torn).await, whole, "{}", engine.agent);
    }
}

/// The engine dies after the first `keep` lines of its recording, the last of them cut short; then it is sent again.
async fn death(engine: &'static Engine, keep: usize) {
    let at = format!("{} dying after {keep} lines", engine.agent);
    let lines: Vec<&str> = engine.script.lines().filter(|l| !l.is_empty()).collect();
    // An engine that dies does not sit waiting for what it was to be sent next.
    let end = lines[..keep]
        .iter()
        .rposition(|l| !l.starts_with('>'))
        .map_or(0, |at| at + 1);
    let mut cut: String = lines[..end].iter().map(|l| format!("{l}\n")).collect();
    // It only got past a card that was answered.
    let answered = cut
        .lines()
        .any(|l| l.starts_with('>') && l.contains(engine.allowed));
    if let Some(next) = lines.get(keep).filter(|l| !l.starts_with('>')) {
        cut.push_str(next.get(..next.len() / 3).unwrap_or_default());
        cut.push('\n');
    }
    cut.push_str("!die\n");
    let rig = Rig::open(engine.agent, &cut).await;
    rig.send("m1").await;
    let thread = if answered {
        rig.run_turns(1).await
    } else {
        rig.until(&format!("end ({at})"), |t| !ends(t).is_empty())
            .await
    };
    // Whatever the engine's end brings has come.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let thread_after = rig.thread().await;
    assert_eq!(
        ends(&thread_after).len(),
        1,
        "{at}: {:?}",
        ends(&thread_after)
    );
    assert!(cards_closed(&thread_after), "{at}: a card is left open");
    assert!(
        answered || !rig.log("in.log").contains(engine.allowed),
        "{at}: approved by itself"
    );
    let read = thread
        .iter()
        .any(|l| l["event"]["params"]["state"] == "read");

    std::fs::write(rig.dir.path().join("script.jsonl"), engine.script).unwrap();
    let before = (rig.log("argv.log").len(), rig.log("in.log").len());
    rig.send("m2").await;
    let thread = rig.run_turns(2).await;
    assert_eq!(ends(&thread)[1], "done", "{at}: the next message");
    if read {
        let again = format!(
            "{}{}",
            &rig.log("argv.log")[before.0..],
            &rig.log("in.log")[before.1..]
        );
        assert!(again.contains(engine.resumes), "{at}: not resumed: {again}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn death_at_any_line_ends_the_turn_once_and_the_next_message_resumes() {
    for engine in ENGINES {
        let lines = engine.script.lines().filter(|l| !l.is_empty()).count();
        let mut running = JoinSet::new();
        for keep in 0..lines {
            if running.len() == AT_ONCE
                && let Some(done) = running.join_next().await
            {
                done.unwrap();
            }
            running.spawn(death(engine, keep));
        }
        while let Some(done) = running.join_next().await {
            done.unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_with_a_card_open_approves_nothing_and_ends_the_turn() {
    for engine in ENGINES.iter().filter(|e| e.agent != "opencode") {
        let rig = Rig::open(engine.agent, engine.script).await;
        rig.send("m1").await;
        rig.until("card", |t| {
            t.iter().any(|l| l["event"]["type"] == "approval_held")
        })
        .await;
        rig.call("chat_stop", json!({"conversation": rig.chat}))
            .await;
        let thread = rig.until("end", |t| !ends(t).is_empty()).await;
        assert!(
            cards_closed(&thread),
            "{}: a card is left open",
            engine.agent
        );
        assert!(
            !rig.log("in.log").contains(engine.allowed),
            "{}: approved by a stop",
            engine.agent
        );
    }
}
