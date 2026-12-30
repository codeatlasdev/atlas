//! #1574: the turn of a project chat goes on while hostd is killed, stopped or updated. The real hostd binary, fake
//! engines that speak recorded claude frames, and `kill -9` at each moment. Every test has its own dir and ends what
//! it started, by pid.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use atlas_host::{HostClient, paths};
use serde_json::{Value, json};

use crate::common::*;

mod frames;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Engine {
    Claude,
    Omp,
    Codex,
    Opencode,
}

impl Engine {
    fn name(self) -> &'static str {
        match self {
            Engine::Claude => "claude",
            Engine::Omp => "omp",
            Engine::Codex => "codex",
            Engine::Opencode => "opencode",
        }
    }
}

const REPLAY: &str = include_str!("../../../atlas-host/src/chat/testdata/replay.mjs");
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
        let node = String::from_utf8(node).unwrap();
        for agent in ["claude", "omp", "codex", "opencode"] {
            let run = format!(
                "#!/bin/sh\nexec {} {at}/replay.mjs {at}/{agent}.jsonl {at} \"$@\"\n",
                node.trim()
            );
            let program = root.join("bin").join(agent);
            std::fs::write(&program, run).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Before anything is started: no engine of the machine's owner can be.
        fake_home(&root);
        Self { tmp, daemon: None }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn hostd(&self) -> PathBuf {
        self.path("hostd")
    }

    fn script(&self, recording: &str) {
        for agent in ["claude", "omp", "codex", "opencode"] {
            std::fs::write(self.path(&format!("{agent}.jsonl")), recording).unwrap();
        }
    }

    fn open_gate(&self, name: &str) {
        std::fs::write(self.path(name), "").unwrap();
    }

    /// A hostd that kills itself at a write to an engine (`ATLAS_TEST_CHAT_DIE`).
    async fn start_dying(&mut self, at: &str) -> HostClient {
        self.daemon = Some(self.spawn_with_env(&[("ATLAS_TEST_CHAT_DIE", at)]));
        connect_when_up_as(&self.hostd(), "desktop").await
    }

    fn spawn(&self) -> Daemon {
        match std::env::var("ATLAS_TEST_CHAT_NO_KEEPER") {
            Ok(v) => self.spawn_with_env(&[("ATLAS_TEST_CHAT_NO_KEEPER", &v)]),
            Err(_) => self.spawn_with_env(&[]),
        }
    }

    fn spawn_with_env(&self, more: &[(&str, &str)]) -> Daemon {
        let hostd = self.hostd();
        let mut env = write_home(self.tmp.path());
        env.push((paths::DIR_ENV, hostd.to_string_lossy().into_owned()));
        env.push(("ATLAS_MOBILE_RELAY", "0".into()));
        env.push(("ATLAS_MOBILE_LOOPBACK", "1".into()));
        let mut env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        env.extend_from_slice(more);
        spawn_with(&hostd, &env)
    }

    async fn start(&mut self) -> HostClient {
        self.daemon = Some(self.spawn());
        connect_when_up_as(&self.hostd(), "desktop").await
    }

    /// `kill -9` of hostd.
    fn kill(&mut self) {
        self.daemon = None;
    }

    /// The supervisor, and the hostd it starts.
    fn supervised(&self, env: &[(&str, &str)]) -> Daemon {
        let hostd = self.hostd();
        let child = std::process::Command::new(BIN)
            .args(["hostd", "--supervise", "--dir"])
            .arg(&hostd)
            .envs(write_home(self.tmp.path()))
            .env(paths::DIR_ENV, &hostd)
            .env("ATLAS_MOBILE_RELAY", "0")
            .env("ATLAS_MOBILE_LOOPBACK", "1")
            .envs(env.iter().copied())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        Daemon(child)
    }

    fn engines(&self) -> Vec<u32> {
        std::fs::read_to_string(self.path("pid.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.parse().ok())
            .collect()
    }

    /// The frames the engines were sent.
    fn frames(&self) -> Vec<Value> {
        std::fs::read_to_string(self.path("in.log"))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("a torn frame: {e}: {l}")))
            .collect()
    }

    /// How often a person's message reached an engine.
    fn prompts(&self, e: Engine) -> usize {
        match e {
            Engine::Claude => self.frames().iter().filter(|v| v["type"] == "user").count(),
            Engine::Omp => self
                .frames()
                .iter()
                .filter(|v| v["type"] == "prompt")
                .count(),
            Engine::Codex => self
                .frames()
                .iter()
                .filter(|v| v["method"] == "turn/start")
                .count(),
            // The message is in the arguments of the turn's own process.
            Engine::Opencode => std::fs::read_to_string(self.path("argv.log"))
                .unwrap_or_default()
                .lines()
                .filter(|l| l.starts_with(r#"["run""#))
                .count(),
        }
    }

    /// How often an answer to a card reached an engine.
    fn answers(&self, e: Engine) -> usize {
        self.frames()
            .iter()
            .filter(|v| match e {
                Engine::Claude => v["type"] == "control_response",
                Engine::Omp => v["type"] == "extension_ui_response",
                Engine::Codex => v["id"] == 100 && v["result"].is_object(),
                Engine::Opencode => false,
            })
            .count()
    }
}

async fn call(c: &HostClient, cmd: &str, args: Value) -> Value {
    c.call(cmd, args)
        .await
        .unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

async fn open(rig: &Rig, c: &HostClient, e: Engine) -> String {
    let v = call(
        c,
        "chat_open",
        json!({"agent": e.name(), "cwd": rig.path("work")}),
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

/// A turn that streams `words` pieces, with `lead` before them and `middle` after the first half.
fn stream(e: Engine, words: usize, lead: &[String], middle: &[&str]) -> (String, String) {
    let mut script = e.hello();
    script.extend_from_slice(lead);
    let mut text = String::new();
    for i in 0..words {
        if i == words / 2 {
            script.extend(middle.iter().map(|l| l.to_string()));
        }
        let word = format!("word{i} ");
        script.push(e.piece(i, &word));
        text.push_str(&word);
    }
    script.extend(e.end(&text));
    (script.join("\n") + "\n", text)
}

fn said(t: &[Value]) -> String {
    t.iter()
        .filter(|l| l["event"]["type"] == "message")
        .filter_map(|l| l["event"]["text"].as_str())
        .collect()
}

fn assert_once(t: &[Value], text: &str) {
    assert_eq!(said(t), text);
    let prompts = t.iter().filter(|l| l["prompt"]["client_id"] == "m1");
    assert_eq!(prompts.count(), 1, "{t:#?}");
    let phases = t
        .iter()
        .filter(|l| l["event"]["phase"] == "done" || l["event"]["phase"] == "failed")
        .count();
    assert_eq!(phases, 1, "{t:#?}");
    let seqs: Vec<u64> = t.iter().filter_map(|l| l["seq"].as_u64()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");
}

const ALL: [Engine; 4] = [Engine::Omp, Engine::Codex, Engine::Opencode, Engine::Claude];

async fn text_streams(e: Engine) {
    let mut rig = Rig::new();
    let (script, text) = stream(e, 400, &[], &["!wait half", "!wait rest"]);
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c, e).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "text", |l| {
        l["ev"] == "chat_text" || l["event"]["type"] == "message"
    })
    .await;
    let engine = rig.engines();
    rig.kill();
    // The engine writes on with nobody there.
    rig.open_gate("half");
    let c = rig.start().await;
    // What it wrote meanwhile is pushed once: the pieces make the first half and no more.
    if matches!(e, Engine::Claude | Engine::Omp | Engine::Codex) {
        let id = if e == Engine::Claude { "m1" } else { "msg-1" };
        let half: String = (0..200).map(|i| format!("word{i} ")).collect();
        for _ in 0..200 {
            if streamed(&thread(&c, &chat).await, id) == half {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(streamed(&thread(&c, &chat).await, id), half, "{e:?}");
    }
    rig.open_gate("rest");
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(
        rig.engines(),
        engine,
        "{e:?}: the same process, and no other"
    );
    assert_eq!(rig.prompts(e), 1, "{e:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_while_text_streams_keeps_every_engine_and_every_word_once() {
    for e in ALL {
        text_streams(e).await;
    }
}

async fn command_runs(e: Engine) {
    let mut rig = Rig::new();
    let (script, text) = stream(e, 4, &e.command(), &[]);
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c, e).await;
    send(&c, &chat, "m1", "go").await;
    if e == Engine::Opencode {
        wait_for("the turn's process", || rig.prompts(e) == 1).await;
    } else {
        until(&c, &chat, "call", |l| l["event"]["call_id"] == "b1").await;
    }
    rig.kill();
    rig.open_gate("go");
    let c = rig.start().await;
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    let calls = if e == Engine::Claude { 2 } else { 1 };
    assert_eq!(count(&t, "tool_started"), calls, "{e:?}: {t:#?}");
    // A call started under the dead hostd ends with what it was.
    assert_eq!(count(&t, "tool_ended"), calls, "{e:?}: {t:#?}");
    let helper: Vec<&str> = t
        .iter()
        .filter(|l| l["event"]["type"] == "child")
        .filter_map(|l| l["event"]["state"].as_str())
        .collect();
    if matches!(e, Engine::Claude | Engine::Omp) {
        assert_eq!(helper, ["running", "done"], "{e:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_while_a_command_and_a_helper_work_loses_neither() {
    for e in ALL {
        command_runs(e).await;
    }
}

async fn card_stays_open(e: Engine, question: bool) {
    let mut rig = Rig::new();
    let (card, answer) = e.card(question);
    let (script, text) = stream(e, 4, &card, &[]);
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c, e).await;
    send(&c, &chat, "m1", "go").await;
    let is = |l: &Value| l["event"]["type"] == "approval_held";
    let t = until(&c, &chat, "a card", is).await;
    let id = t.iter().find(|l| is(l)).unwrap()["ask"]["id"].clone();
    rig.kill();
    let c = rig.start().await;
    let v = call(&c, "chat_open", json!({"conversation": chat})).await;
    assert_eq!(v["asks"][0]["id"], id, "{e:?} still open: {v:#}");
    let args = json!({"conversation": chat, "ask": id, "answer": answer});
    call(&c, "chat_answer", args.clone()).await;
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(rig.answers(e), 1, "{e:?}");
    assert_eq!(count(&t, "approval_held"), 1, "{e:?}");
    assert_eq!(count(&t, "approval_resolved"), 1, "{e:?}");
    assert_eq!(rig.engines().len(), 1, "{e:?}");
    assert!(c.call("chat_answer", args).await.is_err(), "answered once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_open_at_kill_9_is_still_open_and_its_answer_arrives_once() {
    for e in [Engine::Omp, Engine::Codex, Engine::Claude] {
        card_stays_open(e, false).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_open_at_kill_9_is_still_open_and_its_answer_arrives_once() {
    for e in [Engine::Omp, Engine::Codex, Engine::Claude] {
        card_stays_open(e, true).await;
    }
}

/// A hostd up to 1.5.0-alpha.33 showed cards in Bypass: one that waits when the new hostd takes the engine back is answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_permission_that_waited_through_an_update_is_not_asked_again_in_bypass() {
    let e = Engine::Claude;
    let mut rig = Rig::new();
    let (card, _) = e.card(false);
    let (script, text) = stream(e, 4, &card, &[]);
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c, e).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "a card", |l| {
        l["event"]["type"] == "approval_held"
    })
    .await;
    rig.kill();
    let file = rig.hostd().join("chat").join(&chat).join("record.json");
    let mut record: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    record["mode"] = json!("bypassPermissions");
    std::fs::write(&file, record.to_string()).unwrap();
    let c = rig.start().await;
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(rig.answers(e), 1);
    assert_eq!(count(&t, "approval_resolved"), 1);
}

async fn update_mid_turn(e: Engine) {
    let mut rig = Rig::new();
    let (script, text) = stream(e, 40, &[], &["!wait go"]);
    rig.script(&script);
    let c = rig.start().await;
    let chat = open(&rig, &c, e).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "text", |l| {
        l["ev"] == "chat_text" || l["event"]["type"] == "message"
    })
    .await;
    let old = call(&c, "info", json!({})).await["pid"].as_u64().unwrap();
    call(&c, "upgrade", json!({"exe": BIN})).await;
    let c = connect_retry(&rig.hostd(), old).await;
    let new = call(&c, "info", json!({})).await["pid"].as_u64().unwrap();
    let _successor = Pid::of(new, &rig.hostd());
    rig.open_gate("go");
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(rig.engines().len(), 1, "{e:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_update_of_hostd_in_the_middle_of_a_turn_cuts_nothing() {
    for e in ALL {
        update_mid_turn(e).await;
    }
}

/// How many bytes of the engines' output hostd had on record: where in the stream it was killed.
fn journaled(hostd: &std::path::Path) -> usize {
    let chats = std::fs::read_dir(hostd.join("chat")).into_iter().flatten();
    chats
        .flatten()
        .flat_map(|c| std::fs::read_dir(c.path()).into_iter().flatten().flatten())
        .filter(|f| f.path().extension().is_some_and(|x| x == "out"))
        .map(|f| {
            let held = std::fs::read(f.path()).unwrap_or_default();
            held.iter().position(|b| *b == 0).unwrap_or(held.len())
        })
        .sum()
}

/// `kill -9` at whatever byte the engine is writing, over and over, at times of a fixed seed. Every round that fails is
/// counted and named. `ATLAS_TEST_KILL_ROUNDS` asks for that many.
async fn random_kills(e: Engine) {
    let (script, text) = stream(e, 60, &["!trickle".to_string()], &[]);
    let asked: Option<u32> = std::env::var("ATLAS_TEST_KILL_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok());
    let mut seed: u64 = 0x1574;
    let began = std::time::Instant::now();
    let (mut round, mut unknown, mut failed) = (0, 0, Vec::new());
    while match asked {
        Some(n) => round < n,
        None => round < 40 && (round < 8 || began.elapsed() < Duration::from_secs(45)),
    } {
        round += 1;
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let delay = seed % 700;
        let mut rig = Rig::new();
        rig.script(&script);
        let c = rig.start().await;
        let chat = open(&rig, &c, e).await;
        send(&c, &chat, "m1", "go").await;
        tokio::time::sleep(Duration::from_millis(delay)).await;
        rig.kill();
        let case = format!(
            "{e:?} seed 0x1574 round {round}: killed {delay} ms after the send, {} bytes on record",
            journaled(&rig.hostd())
        );
        let c = rig.start().await;
        let ended = |l: &Value| l["event"]["phase"] == "done" || l["event"]["phase"] == "failed";
        let mut t = Vec::new();
        for _ in 0..800 {
            t = thread(&c, &chat).await;
            if t.iter().any(ended) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let sent = rig.prompts(e);
        let gave_up = t.iter().any(|l| l["event"]["phase"] == "failed");
        // Only a message nobody knows was written may end so, and the person is told.
        if gave_up && sent <= 1 && t.iter().any(|l| l["event"]["params"]["state"] == "unknown") {
            unknown += 1;
            println!("{case}: ended as unknown, sent {sent}");
            continue;
        }
        let shown = t
            .iter()
            .filter(|l| l["prompt"]["client_id"] == "m1")
            .count();
        let engines = rig.engines().len();
        let done = !gave_up && t.iter().any(ended);
        if !done || said(&t) != text || sent != 1 || shown != 1 || engines != 1 {
            failed.push(format!(
                "{case}: done {done}, sent {sent}, shown {shown}, engines {engines}, said {:?}",
                said(&t)
            ));
        }
    }
    println!(
        "kill-loop {e:?}: {round} rounds, {} failed, {unknown} unknown",
        failed.len()
    );
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_at_random_bytes_of_omp_loses_and_doubles_nothing() {
    random_kills(Engine::Omp).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_at_random_bytes_of_codex_loses_and_doubles_nothing() {
    random_kills(Engine::Codex).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_at_random_bytes_of_opencode_loses_and_doubles_nothing() {
    random_kills(Engine::Opencode).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn kill_9_at_random_bytes_of_claude_loses_and_doubles_nothing() {
    random_kills(Engine::Claude).await;
}

/// The two sides of the moment between a write to an engine and its record. The word is in no other frame
/// (omp's "negotiate_protocol" holds a "go").
async fn die_at_the_write(e: Engine, when: &str) {
    const WORD: &str = "quokka";
    let mut rig = Rig::new();
    let (script, text) = stream(e, 4, &[], &[]);
    rig.script(&script);
    let c = rig.start_dying(&format!("{when}:{WORD}")).await;
    let chat = open(&rig, &c, e).await;
    // hostd dies while it takes the message: the reply may or may not arrive.
    let _ = c
        .call(
            "chat_send",
            json!({"conversation": chat, "client_id": "m1", "text": WORD}),
        )
        .await;
    wait_for("hostd to die", || {
        atlas_host::client::live_hostd_pid(&rig.hostd()).is_none()
    })
    .await;
    rig.kill();
    let c = rig.start().await;
    if when == "after" {
        let t = done(&c, &chat).await;
        assert_once(&t, &text);
        assert_eq!(rig.prompts(e), 1, "{e:?}: written once, not again");
    } else {
        let what = format!("{e:?}: the turn given up");
        let t = until(&c, &chat, &what, |l| l["event"]["phase"] == "failed").await;
        assert!(
            t.iter().any(|l| l["event"]["params"]["state"] == "unknown"),
            "{e:?}: {t:#?}"
        );
        assert_eq!(
            rig.prompts(e),
            0,
            "{e:?}: nobody knows, so nothing is written"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_written_and_not_recorded_is_not_written_again() {
    for e in [Engine::Omp, Engine::Codex, Engine::Claude] {
        die_at_the_write(e, "after").await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_nobody_knows_was_written_is_given_back_as_unknown() {
    for e in [Engine::Omp, Engine::Codex, Engine::Claude] {
        die_at_the_write(e, "before").await;
    }
}

fn hello() -> String {
    Engine::Claude.hello().join("\n")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_keeper_takes_the_engine_and_a_later_kill_9_cuts_nothing() {
    for e in [Engine::Omp, Engine::Claude, Engine::Opencode] {
        let mut rig = Rig::new();
        let (script, text) = stream(e, 4, &[], &["!wait go"]);
        rig.script(&script);
        let c = rig.start().await;
        let chat = open(&rig, &c, e).await;
        send(&c, &chat, "m1", "go").await;
        // The fake logs its arguments before its pid.
        wait_for("the message to arrive", || {
            rig.prompts(e) == 1 && !rig.engines().is_empty()
        })
        .await;
        let engine = rig.engines();
        let dir = rig.hostd();
        let old = atlas_host::keeper::pid(&dir).unwrap();
        kill9(old);
        wait_for("a new keeper that holds the engine", || {
            atlas_host::keeper::pid(&dir).is_some_and(|k| k != old)
                && atlas_host::keeper::Keeper::at(&dir)
                    .list()
                    .is_ok_and(|l| l.iter().any(|t| t.id.starts_with("chat-")))
        })
        .await;
        rig.kill();
        rig.open_gate("go");
        let c = rig.start().await;
        // Nobody learns the exit code of a program whose keeper died: a run that is its own turn (opencode) is then
        // told as failed, never guessed as done. Every word of it is there all the same.
        let ends = if e == Engine::Opencode {
            "failed"
        } else {
            "done"
        };
        let what = format!("{e:?}: {ends}");
        let t = until(&c, &chat, &what, |l| l["event"]["phase"] == ends).await;
        assert_eq!(said(&t), text, "{e:?}");
        assert_eq!(
            rig.engines(),
            engine,
            "{e:?}: the same process, and no other"
        );
        assert_eq!(rig.prompts(e), 1, "{e:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_half_written_when_hostd_dies_reaches_the_engine_whole_and_once() {
    let mut rig = Rig::new();
    let (script, text) = stream(Engine::Claude, 4, &[], &[]);
    // The engine reads nothing yet, so a long message fills its input and stops part of the way.
    rig.script(&format!("!wait read\n{script}"));
    let c = rig.start().await;
    let chat = open(&rig, &c, Engine::Claude).await;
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
    rig.script(&format!("{}\n!wait go\n!exit 7\n", hello()));
    let c = rig.start().await;
    let chat = open(&rig, &c, Engine::Claude).await;
    send(&c, &chat, "m1", "go").await;
    wait_for("the message to arrive", || rig.prompts(Engine::Claude) == 1).await;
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
    let (mut script, _) = stream(Engine::Claude, 4, &[], &["!wait go"]);
    let (second, _) = stream(Engine::Claude, 4, &[], &[]);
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
    let chat = open(&rig, &c, Engine::Claude).await;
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
    assert_eq!(rig.prompts(Engine::Claude), 2);
    assert_eq!(rig.engines().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_hostd_on_purpose_ends_the_engine_and_check_says_chats_survive() {
    let mut rig = Rig::new();
    rig.script(&format!("{}\n!hang\n", hello()));
    let c = rig.start().await;
    let chat = open(&rig, &c, Engine::Claude).await;
    send(&c, &chat, "m1", "go").await;
    wait_for("the message to arrive", || rig.prompts(Engine::Claude) == 1).await;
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
    rig.script(&format!("{}\n!hang\n", hello()));
    let c = rig.start().await;
    let chat = open(&rig, &c, Engine::Claude).await;
    send(&c, &chat, "m1", "go").await;
    wait_for("the message to arrive", || rig.prompts(Engine::Claude) == 1).await;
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

/// Send to the first text a client is pushed, and to the end of the turn: the numbers to compare with a hostd
/// without a keeper.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, not a check"]
async fn measure_the_time_to_the_first_word() {
    let (script, _) = stream(Engine::Claude, 400, &[], &[]);
    let (mut first, mut whole) = (Vec::new(), Vec::new());
    for _ in 0..15 {
        let mut rig = Rig::new();
        rig.script(&script);
        let c = rig.start().await;
        c.want(&["chat_run"]).await.unwrap();
        let chat = open(&rig, &c, Engine::Claude).await;
        let mut pushed = c.events();
        let sent = std::time::Instant::now();
        send(&c, &chat, "m1", "go").await;
        let mut said = None;
        while let Ok(e) = pushed.recv().await {
            let e = format!("{e:?}");
            if said.is_none() && e.contains("chat_text") {
                said = Some(sent.elapsed().as_millis());
            }
            if e.contains(r#""done""#) {
                break;
            }
        }
        first.push(said.expect("no text was pushed"));
        whole.push(sent.elapsed().as_millis());
    }
    first.sort_unstable();
    whole.sort_unstable();
    println!(
        "first-word median {} ms, worst {} ms; turn median {} ms",
        first[7], first[14], whole[7]
    );
}

/// What hostd takes with 20 chats whose engines wait for the next message.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, not a check"]
async fn measure_twenty_chats_at_rest_first_word() {
    let (script, _) = stream(Engine::Claude, 40, &[], &[]);
    let mut rig = Rig::new();
    rig.script(&script);
    let c = rig.start().await;
    for _ in 0..20 {
        let chat = open(&rig, &c, Engine::Claude).await;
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

/// From `kill -9` to the thread of a running chat answered again, as the desktop does it: the connection closes, the
/// app waits its 300 ms (`reconnect_pause` of a session that was stable), starts hostd and asks.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, not a check"]
async fn measure_the_time_to_the_first_word_after_kill_9() {
    let (script, _) = stream(Engine::Claude, 40, &[], &["!wait go"]);
    let mut took = Vec::new();
    for _ in 0..7 {
        let mut rig = Rig::new();
        rig.script(&script);
        let c = rig.start().await;
        let chat = open(&rig, &c, Engine::Claude).await;
        send(&c, &chat, "m1", "go").await;
        until(&c, &chat, "text", |l| l["ev"] == "chat_text").await;
        let killed = std::time::Instant::now();
        rig.kill();
        c.closed().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let c = rig.start().await;
        call(&c, "chat_open", json!({"conversation": chat, "peek": true})).await;
        assert!(!thread(&c, &chat).await.is_empty());
        took.push(killed.elapsed().as_millis());
    }
    took.sort_unstable();
    println!(
        "first-word-after-kill: desktop median {} ms, worst {} ms",
        took[3], took[6]
    );
}

/// #1570 with #1574: a hostd that is stuck ends itself under the supervisor, and the turn goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_hostd_that_restarts_itself_keeps_the_turn() {
    let mut rig = Rig::new();
    let (script, text) = stream(Engine::Omp, 40, &[], &["!wait go"]);
    rig.script(&script);
    rig.daemon = Some(rig.supervised(&[
        ("ATLAS_HOSTD_BREAK", "stall_file"),
        ("ATLAS_HOSTD_STALL_MS", "500"),
    ]));
    let c = connect_when_up_as(&rig.hostd(), "desktop").await;
    let chat = open(&rig, &c, Engine::Omp).await;
    send(&c, &chat, "m1", "go").await;
    until(&c, &chat, "text", |l| l["ev"] == "chat_text").await;
    let engine = rig.engines();
    let first = atlas_host::client::live_hostd_pid(&rig.hostd()).unwrap();
    std::fs::write(rig.hostd().join("stall-now"), "").unwrap();
    wait_for("another hostd", || {
        atlas_host::client::live_hostd_pid(&rig.hostd()).is_some_and(|p| p != first)
    })
    .await;
    // The next one must not find it and stall too.
    let _ = std::fs::remove_file(rig.hostd().join("stall-now"));
    let c = connect_when_up_as(&rig.hostd(), "desktop").await;
    rig.open_gate("go");
    let t = done(&c, &chat).await;
    assert_once(&t, &text);
    assert_eq!(rig.engines(), engine, "the same process, and no other");
}

/// The rule for an engine whose hostd never comes back: the keeper's, a day without a hostd (shortened here).
#[tokio::test(flavor = "multi_thread")]
async fn an_engine_no_hostd_comes_back_for_is_ended() {
    let mut rig = Rig::new();
    rig.script(&format!("{}\n!hang\n", hello()));
    rig.daemon = Some(rig.spawn_with_env(&[("ATLAS_TEST_KEEPER_ORPHAN_SECS", "2")]));
    let c = connect_when_up_as(&rig.hostd(), "desktop").await;
    let chat = open(&rig, &c, Engine::Claude).await;
    send(&c, &chat, "m1", "go").await;
    wait_for("the message to arrive", || {
        rig.prompts(Engine::Claude) == 1 && !rig.engines().is_empty()
    })
    .await;
    let engine = rig.engines()[0];
    rig.kill();
    wait_for("the keeper to end it", || !alive(engine)).await;
}

/// What an engine started and left behind (omp's worker daemon) holds its pipes: the turn does not wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_process_an_engine_leaves_behind_is_not_waited_for() {
    let mut rig = Rig::new();
    rig.script(&format!("{}\n!orphan\n", hello()));
    let c = rig.start().await;
    let chat = open(&rig, &c, Engine::Claude).await;
    send(&c, &chat, "m1", "go").await;
    // `until` gives up after 15 s; what was left behind holds the error pipe for 30.
    until(&c, &chat, "the end of the turn", |l| {
        l["event"]["phase"] == "failed"
    })
    .await;
}
