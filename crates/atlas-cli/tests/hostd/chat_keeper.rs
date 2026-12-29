//! #1574: the turn of a project chat goes on while hostd is killed, stopped or updated. The real hostd binary, fake
//! engines that speak recorded claude frames, and `kill -9` at each moment. Every test has its own dir and ends what
//! it started, by pid.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use atlas_host::{HostClient, paths};
use serde_json::{Value, json};

use crate::common::*;

const REPLAY: &str = include_str!("../../../atlas-host/src/chat/testdata/replay.mjs");
const APPROVAL: &str = include_str!("../../../atlas-host/src/chat/testdata/claude-approval.jsonl");
const QUESTION: &str = include_str!("../../../atlas-host/src/chat/testdata/claude-question.jsonl");

fn alive(pid: u32) -> bool {
    atlas_core::sys::pid_alive(pid)
}

struct Rig {
    tmp: tempfile::TempDir,
    daemon: Option<Daemon>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        self.daemon = None;
        let hostd = self.hostd();
        if let Some(pid) = atlas_host::client::live_hostd_pid(&hostd) {
            drop(Pid::of(pid.into(), &hostd));
        }
        if let Some(keeper) = atlas_host::keeper::pid(&hostd) {
            kill9(keeper);
        }
        for pid in self.engines() {
            if alive(pid) {
                kill9(pid);
            }
        }
        if std::thread::panicking() {
            let log = std::fs::read_to_string(paths::log(&hostd)).unwrap_or_default();
            eprintln!("hostd.log:\n{log}");
        }
    }
}

fn kill9(pid: u32) {
    atlas_core::sys::signal_pid(pid, atlas_core::sys::SIGKILL);
}

impl Rig {
    fn new() -> Self {
        // Short: a unix socket path has about 100 bytes.
        let tmp = tempfile::Builder::new()
            .prefix("chk")
            .tempdir_in("/tmp")
            .unwrap();
        let root = tmp.path().to_path_buf();
        for d in ["home", "bin", "work", "hostd"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(root.join("replay.mjs"), REPLAY).unwrap();
        let node = std::process::Command::new("sh")
            .args(["-c", "command -v node"])
            .output()
            .unwrap()
            .stdout;
        let at = root.display();
        let run = format!(
            "#!/bin/sh\nexec {} {at}/replay.mjs {at}/claude.jsonl {at} \"$@\"\n",
            String::from_utf8(node).unwrap().trim()
        );
        let claude = root.join("bin/claude");
        std::fs::write(&claude, run).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        for rc in [".profile", ".zshrc", ".zprofile"] {
            std::fs::write(
                root.join("home").join(rc),
                format!("export PATH=\"{at}/bin:$PATH\"\n"),
            )
            .unwrap();
        }
        Self { tmp, daemon: None }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn hostd(&self) -> PathBuf {
        self.path("hostd")
    }

    fn script(&self, recording: &str) {
        std::fs::write(self.path("claude.jsonl"), recording).unwrap();
    }

    fn open_gate(&self, name: &str) {
        std::fs::write(self.path(name), "").unwrap();
    }

    fn spawn(&self) -> Daemon {
        let home = self.path("home");
        let path = format!(
            "{}:{}",
            self.path("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let hostd = self.hostd();
        spawn_with(
            &hostd,
            &[
                ("HOME", home.to_str().unwrap()),
                (paths::DIR_ENV, hostd.to_str().unwrap()),
                ("PATH", &path),
                ("SHELL", "/bin/sh"),
                ("ATLAS_MOBILE_RELAY", "0"),
                ("ATLAS_MOBILE_LOOPBACK", "1"),
            ],
        )
    }

    async fn start(&mut self) -> HostClient {
        self.daemon = Some(self.spawn());
        connect_when_up(&self.hostd()).await
    }

    /// `kill -9` of hostd.
    fn kill(&mut self) {
        self.daemon = None;
    }

    fn engines(&self) -> Vec<u32> {
        std::fs::read_to_string(self.path("pid.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.parse().ok())
            .collect()
    }

    /// What the engines were sent, of `kind`.
    fn sent(&self, kind: &str) -> usize {
        std::fs::read_to_string(self.path("in.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["type"] == kind))
            .count()
    }
}

async fn call(c: &HostClient, cmd: &str, args: Value) -> Value {
    c.call(cmd, args)
        .await
        .unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

async fn open(rig: &Rig, c: &HostClient) -> String {
    let v = call(
        c,
        "chat_open",
        json!({"agent": "claude", "cwd": rig.path("work")}),
    )
    .await;
    v["conversation"].as_str().unwrap().to_string()
}

async fn send(c: &HostClient, chat: &str, id: &str, text: &str) {
    call(
        c,
        "chat_send",
        json!({"conversation": chat, "client_id": id, "text": text}),
    )
    .await;
}

async fn thread(c: &HostClient, chat: &str) -> Vec<Value> {
    // A successor answers no chat command until the old hostd let go.
    c.call("chat_since", json!({"conversation": chat}))
        .await
        .ok()
        .and_then(|v| v["events"].as_array().cloned())
        .unwrap_or_default()
}

async fn until(c: &HostClient, chat: &str, what: &str, is: impl Fn(&Value) -> bool) -> Vec<Value> {
    for _ in 0..600 {
        let t = thread(c, chat).await;
        if t.iter().any(&is) {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no {what} in {:#?}", thread(c, chat).await);
}

async fn done(c: &HostClient, chat: &str) -> Vec<Value> {
    until(c, chat, "done", |l| l["event"]["phase"] == "done").await
}

fn count(t: &[Value], kind: &str) -> usize {
    t.iter().filter(|l| l["event"]["type"] == kind).count()
}

/// The text of the message `id` as its pushed pieces make it, each character once.
fn streamed(t: &[Value], id: &str) -> String {
    let mut text = Vec::<char>::new();
    for l in t.iter().filter(|l| l["message_id"] == id) {
        let at = l["offset"].as_u64().unwrap() as usize;
        assert!(at <= text.len(), "a hole before {at}: {t:#?}");
        text.truncate(at);
        text.extend(l["text"].as_str().unwrap().chars());
    }
    text.into_iter().collect()
}

const HELLO: &str = concat!(
    r#">{"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}"#,
    "\n",
    r#">{"type":"user","uuid":"00000000-0000-4000-8000-000000000001"}"#,
    "\n",
    r#"{"type":"command_lifecycle","command_uuid":"00000000-0000-4000-8000-000000000001","state":"started"}"#,
    "\n",
);
const RESULT: &str = r#"{"type":"result","subtype":"success","is_error":false,"result":"done"}"#;

fn delta(text: &str) -> String {
    format!(
        r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{text}"}}}}}}"#
    )
}

/// A turn that streams `words` pieces, with `middle` after the first half.
fn stream(words: usize, lead: &str, middle: &str) -> (String, String) {
    let mut script = format!("{HELLO}{lead}");
    script.push_str(r#"{"type":"stream_event","event":{"type":"message_start"}}"#);
    script.push('\n');
    let mut text = String::new();
    for i in 0..words {
        if i == words / 2 {
            script.push_str(middle);
        }
        let word = format!("word{i} ");
        script.push_str(&delta(&word));
        script.push('\n');
        text.push_str(&word);
    }
    for kind in [
        r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
        r#"{"type":"message_stop"}"#,
    ] {
        script.push_str(&format!(r#"{{"type":"stream_event","event":{kind}}}"#));
        script.push('\n');
    }
    script.push_str(RESULT);
    script.push('\n');
    (script, text)
}

fn said(t: &[Value]) -> Vec<&str> {
    t.iter()
        .filter(|l| l["event"]["type"] == "message")
        .filter_map(|l| l["event"]["text"].as_str())
        .collect()
}

fn assert_once(t: &[Value], text: &str) {
    assert_eq!(said(t), [text]);
    assert_eq!(
        t.iter()
            .filter(|l| l["prompt"]["client_id"] == "m1")
            .count(),
        1
    );
    let phases = t
        .iter()
        .filter(|l| l["event"]["phase"] == "done" || l["event"]["phase"] == "failed")
        .count();
    assert_eq!(phases, 1, "{t:#?}");
    let seqs: Vec<u64> = t.iter().filter_map(|l| l["seq"].as_u64()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_while_text_streams_keeps_the_engine_and_every_word_once() {
    let mut rig = Rig::new();
    let (script, text) = stream(400, "", "!wait half\n!wait rest\n");
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "text", |l| l["ev"] == "chat_text").await;
    let engine = rig.engines()[0];
    rig.kill();
    // The engine writes on with nobody there.
    rig.open_gate("half");
    let c = rig.start().await;
    // What it wrote with nobody there, pushed once: the pieces make the first half and no more.
    let half: String = (0..200).map(|i| format!("word{i} ")).collect();
    for _ in 0..200 {
        if streamed(&thread(&c, &chat).await, "m1") == half {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(streamed(&thread(&c, &chat).await, "m1"), half);
    rig.open_gate("rest");
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(rig.engines(), [engine], "the same process, and no other");
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_while_a_command_and_a_helper_work_loses_neither() {
    let mut rig = Rig::new();
    let calls = concat!(
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"Task","input":{"description":"look","subagent_type":"explore"}},{"type":"tool_use","id":"b1","name":"Bash","input":{"command":"make"}}]}}"#,
        "\n!wait go\n",
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b1","content":"made"},{"type":"tool_result","tool_use_id":"t1","content":"seen"}]}}"#,
        "\n",
    );
    let (script, text) = stream(4, calls, "");
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "call", |l| l["event"]["call_id"] == "b1").await;
    rig.kill();
    rig.open_gate("go");
    let c = rig.start().await;
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(count(&t, "tool_started"), 2, "{t:#?}");
    // The calls started by the dead hostd end with what they were.
    assert_eq!(count(&t, "tool_ended"), 2, "{t:#?}");
    let helper: Vec<&str> = t
        .iter()
        .filter(|l| l["event"]["type"] == "child")
        .filter_map(|l| l["event"]["state"].as_str())
        .collect();
    assert_eq!(helper, ["running", "done"]);
}

async fn open_card_survives(recording: &str, tool: &str, answer: Value) {
    let mut rig = Rig::new();
    rig.script(recording);
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    let is = |l: &Value| l["event"]["type"] == "approval_held" && l["event"]["tool"] == tool;
    let t = until(&c, &chat, tool, is).await;
    let card = t.iter().find(|l| is(l)).unwrap()["ask"]["id"].clone();
    rig.kill();
    let c = rig.start().await;
    let v = call(&c, "chat_open", json!({"conversation": chat})).await;
    assert_eq!(v["asks"][0]["id"], card, "still open: {v:#}");
    let args = json!({"conversation": chat, "ask": card, "answer": answer});
    call(&c, "chat_answer", args.clone()).await;
    let t = done(&c, &chat).await;
    assert_eq!(rig.sent("control_response"), 1);
    assert_eq!(count(&t, "approval_held"), 1);
    assert_eq!(count(&t, "approval_resolved"), 1);
    assert_eq!(rig.engines().len(), 1);
    assert!(c.call("chat_answer", args).await.is_err(), "answered once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_open_at_kill_9_is_still_open_and_its_answer_arrives_once() {
    open_card_survives(APPROVAL, "Bash", json!({"allow": true})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_open_at_kill_9_is_still_open_and_its_answer_arrives_once() {
    let answer = json!({"allow": true});
    open_card_survives(QUESTION, "AskUserQuestion", answer).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_half_written_when_hostd_dies_reaches_the_engine_whole_and_once() {
    let mut rig = Rig::new();
    let (script, text) = stream(4, "", "");
    // The engine reads nothing yet, so a long message fills its input and stops part of the way.
    rig.script(&format!("!wait read\n{script}"));
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    let long = "a long message. ".repeat(40_000);
    send(&c, &chat, "m1", &long).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.kill();
    let c = rig.start().await;
    rig.open_gate("read");
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    let got = std::fs::read_to_string(rig.path("in.log")).unwrap();
    let users: Vec<Value> = got
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("a torn frame: {e}")))
        .filter(|v: &Value| v["type"] == "user")
        .collect();
    assert_eq!(users.len(), 1);
    assert_eq!(users[0]["message"]["content"][0]["text"], long);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_ends_while_hostd_is_away_is_told_with_its_code_and_last_words() {
    let mut rig = Rig::new();
    rig.script(&format!("{HELLO}!wait go\n!exit 7\n"));
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    wait_for("the message to arrive", || rig.sent("user") == 1).await;
    let engine = rig.engines()[0];
    rig.kill();
    rig.open_gate("go");
    wait_for("the engine to end", || !alive(engine)).await;
    let c = rig.start().await;
    let t = until(&c, &chat, "failed", |l| l["event"]["phase"] == "failed").await;
    let exit = t
        .iter()
        .find(|l| l["event"]["code"] == "engine_exited")
        .unwrap_or_else(|| panic!("{t:#?}"));
    assert_eq!(exit["event"]["params"]["code"], "7");
    assert_eq!(exit["event"]["params"]["why"], "last words");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_is_still_queued_and_runs_after_the_turn() {
    let mut rig = Rig::new();
    let (mut script, _) = stream(4, "", "!wait go\n");
    let (second, _) = stream(4, "", "");
    // The same process takes the second message.
    let second = second
        .lines()
        .skip(1)
        .collect::<Vec<_>>()
        .join("\n")
        .replace("000000000001", "000000000002");
    script.push_str(&second);
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    send(&c, &chat, "m2", "then").await;
    until(&c, &chat, "text", |l| l["ev"] == "chat_text").await;
    rig.kill();
    rig.open_gate("go");
    let c = rig.start().await;
    until(&c, &chat, "m2 done", |l| {
        l["event"]["phase"] == "done" && l["turn"] == "m2"
    })
    .await;
    assert_eq!(rig.sent("user"), 2);
    assert_eq!(rig.engines().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_of_hostd_in_the_middle_of_a_turn_cuts_nothing() {
    let mut rig = Rig::new();
    let (script, text) = stream(40, "", "!wait go\n");
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "text", |l| l["ev"] == "chat_text").await;
    let old = call(&c, "info", json!({})).await["pid"].as_u64().unwrap();
    call(&c, "upgrade", json!({"exe": BIN})).await;
    let c = connect_retry(&rig.hostd(), old).await;
    let new = call(&c, "info", json!({})).await["pid"].as_u64().unwrap();
    let _successor = Pid::of(new, &rig.hostd());
    rig.open_gate("go");
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(rig.engines().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_hostd_on_purpose_ends_the_engine_and_check_says_chats_survive() {
    let mut rig = Rig::new();
    rig.script(&format!("{HELLO}!hang\n"));
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    wait_for("the message to arrive", || rig.sent("user") == 1).await;
    let engine = rig.engines()[0];
    let check = hostd_cmd(&rig.hostd(), &["--check", "--json"]).stdout;
    let check: Value = serde_json::from_slice(&check).unwrap();
    assert_eq!(check["keeper"]["chats_survive"], true, "{check}");
    assert!(hostd_cmd(&rig.hostd(), &["--stop"]).status.success());
    wait_for("an engine that ignores its input to end", || !alive(engine)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_ignores_its_input_keeps_no_life_without_a_chat() {
    let mut rig = Rig::new();
    rig.script(&format!("{HELLO}!hang\n"));
    let c = rig.start().await;
    let chat = open(&rig, &c).await;
    send(&c, &chat, "m1", "go").await;
    wait_for("the message to arrive", || rig.sent("user") == 1).await;
    let engine = rig.engines()[0];
    rig.kill();
    assert!(alive(engine));
    let c = rig.start().await;
    call(
        &c,
        "chat_close",
        json!({"conversation": chat, "delete": true}),
    )
    .await;
    wait_for("the engine to end", || !alive(engine)).await;
}

/// `kill -9` at whatever byte the engine is writing, over and over: a fixed seed, so a failure repeats.
#[tokio::test(flavor = "multi_thread")]
async fn kill_9_at_random_bytes_of_the_stream_loses_and_doubles_nothing() {
    let (script, text) = stream(60, "!trickle\n", "");
    let mut seed: u64 = 0x1574;
    let began = std::time::Instant::now();
    let mut round = 0;
    while round < 40 && (round < 8 || began.elapsed() < Duration::from_secs(45)) {
        round += 1;
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let mut rig = Rig::new();
        rig.script(&script);
        let c = rig.start().await;
        let chat = open(&rig, &c).await;
        send(&c, &chat, "m1", "go").await;
        tokio::time::sleep(Duration::from_millis(seed % 700)).await;
        rig.kill();
        let c = rig.start().await;
        let t = done(&c, &chat).await;
        assert_eq!(said(&t), [text.as_str()], "round {round}");
        assert_once(&t, &text);
        assert_eq!(rig.engines().len(), 1, "round {round}");
    }
}

/// Send to first pushed text, engine started by the message: the number to compare with a hostd without a keeper.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, not a check"]
async fn measure_the_time_to_the_first_word() {
    let (script, _) = stream(400, "", "");
    let mut took = Vec::new();
    for _ in 0..15 {
        let mut rig = Rig::new();
        rig.script(&script);
        let c = rig.start().await;
        let chat = open(&rig, &c).await;
        let sent = std::time::Instant::now();
        send(&c, &chat, "m1", "go").await;
        while !thread(&c, &chat)
            .await
            .iter()
            .any(|l| l["ev"] == "chat_text" || l["event"]["type"] == "message")
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        took.push(sent.elapsed().as_millis());
    }
    took.sort_unstable();
    println!("first-word median {} ms, worst {} ms", took[7], took[14]);
}

/// What hostd takes with 20 chats whose engines wait for the next message.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, not a check"]
async fn measure_twenty_chats_at_rest_first_word() {
    let (script, _) = stream(40, "", "");
    let mut rig = Rig::new();
    rig.script(&script);
    let c = rig.start().await;
    for _ in 0..20 {
        let chat = open(&rig, &c).await;
        send(&c, &chat, "m1", "go").await;
        done(&c, &chat).await;
    }
    let hostd = rig.daemon.as_ref().unwrap().0.id().to_string();
    let look = || {
        let out = std::process::Command::new("ps")
            .args(["-o", "time=,rss=", "-p", &hostd])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    let before = look();
    tokio::time::sleep(Duration::from_secs(10)).await;
    println!(
        "first-word rest cpu+rss(KB) before [{before}] 10 s later [{}]",
        look()
    );
}
