//! The chat over fake engines that speak the frames real claude and omp printed (`testdata/`), through the commands a
//! client sends.

use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::server::Hub;

pub(super) struct Rig {
    dir: tempfile::TempDir,
    pub(super) hub: Arc<Hub>,
}

pub(super) const APPROVAL: &str = include_str!("testdata/claude-approval.jsonl");
pub(super) const QUESTION: &str = include_str!("testdata/claude-question.jsonl");
pub(super) const STOP: &str = include_str!("testdata/claude-stop.jsonl");

/// An engine that ignores a closed stdin (`!hang`) would outlive the suite (`crate::testbed` fails it).
impl Drop for Rig {
    fn drop(&mut self) {
        for chat in std::fs::read_dir(record::root(&self.hub.dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            handoff::end_orphan(&chat.path());
        }
    }
}

impl Rig {
    /// A hub whose engines are fakes: every agent runs `replay.mjs` on the recording of its name.
    pub(super) fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::scratch(&dir.path().join("hostd")).unwrap();
        let root = dir.path().to_path_buf();
        std::fs::write(root.join("replay.mjs"), include_str!("testdata/replay.mjs")).unwrap();
        for folder in ["work", "home"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for agent in ["claude", "omp", "codex", "opencode"] {
            let script = root.join(agent);
            let at = root.display();
            let run =
                format!("#!/bin/sh\nexec node {at}/replay.mjs {at}/{agent}.jsonl {at} \"$@\"\n");
            std::fs::write(&script, run).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let rig = Rig { dir, hub };
        *rig.hub.chat.bins.lock() = Some(Arc::new(move |agent: &str| Ok(root.join(agent))));
        *rig.hub.chat.home.lock() = Some(rig.path("home"));
        rig
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// What `agent` says from its next start on.
    pub(super) fn script(&self, agent: &str, recording: &str) {
        std::fs::write(self.path(&format!("{agent}.jsonl")), recording).unwrap();
    }

    /// The lines of `argv.log` (one per start) or `in.log` (one per frame the engines got).
    pub(super) fn log(&self, name: &str) -> Vec<Value> {
        std::fs::read_to_string(self.path(name))
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    pub(super) async fn call(&self, cmd: &str, args: Value) -> Result<Value, String> {
        let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
        handle_coded(&self.hub, cmd, "desktop")
            .await
            .map_err(|f| format!("{f:?}"))
    }

    pub(super) async fn ok(&self, cmd: &str, args: Value) -> Value {
        self.call(cmd, args).await.unwrap()
    }

    pub(super) async fn open(&self, agent: &str) -> String {
        let v = self
            .ok(
                "chat_open",
                json!({"agent": agent, "cwd": self.path("work")}),
            )
            .await;
        v["conversation"].as_str().unwrap().to_string()
    }

    pub(super) async fn send(&self, chat: &str, id: &str, text: &str) -> Value {
        self.ok(
            "chat_send",
            json!({"conversation": chat, "client_id": id, "text": text}),
        )
        .await
    }

    pub(super) async fn thread(&self, chat: &str) -> Vec<Value> {
        let v = self.ok("chat_since", json!({"conversation": chat})).await;
        v["events"].as_array().unwrap().clone()
    }

    /// The thread once it holds a line `is` accepts.
    pub(super) async fn until(
        &self,
        chat: &str,
        what: &str,
        is: impl Fn(&Value) -> bool,
    ) -> Vec<Value> {
        for _ in 0..1000 {
            let thread = self.thread(chat).await;
            if thread.iter().any(&is) {
                return thread;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("no {what} in {:#?}", self.thread(chat).await);
    }

    /// The card of `tool`, once it is in the thread.
    pub(super) async fn ask_of(&self, chat: &str, tool: &str) -> Value {
        let is = |l: &Value| l["event"]["type"] == "approval_held" && l["event"]["tool"] == tool;
        let thread = self.until(chat, tool, is).await;
        thread.iter().rfind(|l| is(l)).unwrap()["ask"].clone()
    }

    pub(super) async fn ask(&self, chat: &str) -> Value {
        let thread = self
            .until(chat, "card", |l| l["event"]["type"] == "approval_held")
            .await;
        of(&thread, "approval_held")[0]["ask"].clone()
    }

    pub(super) async fn answer(&self, chat: &str, ask: &Value, answer: Value) {
        self.ok(
            "chat_answer",
            json!({"conversation": chat, "ask": ask["id"], "answer": answer}),
        )
        .await;
    }

    pub(super) async fn settled(&self, chat: &str, phase: &str) -> Vec<Value> {
        self.until(chat, phase, |l| l["event"]["phase"] == phase)
            .await
    }
}

pub(super) fn of<'a>(thread: &'a [Value], kind: &str) -> Vec<&'a Value> {
    thread
        .iter()
        .filter(|l| l["event"]["type"] == kind)
        .collect()
}

pub(super) fn notices<'a>(thread: &'a [Value], code: &str) -> Vec<&'a Value> {
    of(thread, "notice")
        .into_iter()
        .filter(|l| l["event"]["code"] == code)
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_request_is_a_card_and_allow_runs_the_call() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    assert!(rig.log("argv.log").is_empty(), "opening starts no engine");
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(ask["kind"], "approval");
    assert_eq!(ask["tool"], "Bash");
    assert_eq!(ask["input"]["command"], "touch made.txt");
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    let thread = rig.settled(&chat, "done").await;
    assert_eq!(
        of(&thread, "approval_resolved")[0]["event"]["decision"],
        "allow"
    );
    assert_eq!(of(&thread, "tool_ended")[0]["event"]["ok"], true);
    let answer = of(&thread, "message");
    assert_eq!(answer[0]["event"]["text"], "done");
    assert_eq!(answer[0]["event"]["last"], true);
    assert!(
        notices(&thread, "message")
            .iter()
            .any(|n| n["event"]["params"]["state"] == "read")
    );
    let sent = rig.log("in.log");
    let reply = sent
        .iter()
        .find(|v| v["type"] == "control_response")
        .unwrap();
    assert_eq!(reply["response"]["response"]["behavior"], "allow");
    // The person's own settings and mode: nothing of the crew's isolation, no mode passed.
    let argv = rig.log("argv.log")[0].to_string();
    for flag in [
        "--setting-sources",
        "--strict-mcp-config",
        "--permission-mode",
        "--mcp-config",
    ] {
        assert!(!argv.contains(flag), "{flag} in {argv}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_is_a_card_and_its_answer_reaches_the_engine() {
    let rig = Rig::new();
    rig.script("claude", QUESTION);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(ask["kind"], "question");
    assert_eq!(ask["questions"][0]["options"][1]["label"], "SQLite");
    rig.answer(&chat, &ask, json!({"answers": {"Which db?": "SQLite"}}))
        .await;
    rig.settled(&chat, "done").await;
    let sent = rig.log("in.log");
    let reply = sent
        .iter()
        .find(|v| v["type"] == "control_response")
        .unwrap();
    assert_eq!(
        reply["response"]["response"]["updatedInput"]["answers"]["Which db?"],
        "SQLite"
    );
    let gone = rig
        .call(
            "chat_answer",
            json!({"conversation": chat, "ask": ask["id"], "answer": {"cancel": true}}),
        )
        .await;
    assert!(gone.unwrap_err().contains("chat.ask_gone"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_said_twice_is_given_to_the_engine_once() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(rig.send(&chat, "m1", "go").await["state"], "read");
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    rig.settled(&chat, "done").await;
    assert_eq!(rig.send(&chat, "m1", "go").await["state"], "read");
    let turns = rig
        .log("in.log")
        .into_iter()
        .filter(|v| v["type"] == "user")
        .count();
    assert_eq!(turns, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_mid_tool_cancels_the_turn_and_holds_the_queue() {
    let rig = Rig::new();
    rig.script("claude", STOP);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    assert_eq!(rig.send(&chat, "m2", "then this").await["queued"], true);
    rig.ok("chat_stop", json!({"conversation": chat})).await;
    rig.settled(&chat, "cancelled").await;
    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["queue"]["paused"], true);
    assert_eq!(view["queue"]["items"][0]["text"], "then this");
    assert!(
        rig.log("in.log")
            .iter()
            .any(|v| v["request"]["subtype"] == "interrupt")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_engine_that_dies_fails_the_turn_and_the_next_send_resumes_the_session() {
    let rig = Rig::new();
    // It takes the message, asks, and falls over with the card open.
    let dies: Vec<&str> = APPROVAL
        .lines()
        .take_while(|l| !l.starts_with('>') || !l.contains("control_response"))
        .chain(["!die"])
        .collect();
    rig.script("claude", &dies.join("\n"));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let thread = rig.settled(&chat, "failed").await;
    assert_eq!(
        notices(&thread, "engine_exited")[0]["event"]["params"]["why"],
        "engine fell over"
    );
    assert_eq!(
        of(&thread, "approval_resolved")[0]["event"]["source"],
        "none"
    );

    rig.script("claude", QUESTION);
    rig.send(&chat, "m2", "again").await;
    rig.ask_of(&chat, "AskUserQuestion").await;
    let starts = rig.log("argv.log");
    assert!(starts[0].to_string().contains("--session-id"));
    assert!(starts[1].to_string().contains("--resume"), "{}", starts[1]);
}

#[tokio::test(flavor = "multi_thread")]
async fn after_a_restart_the_thread_is_as_it_was_the_cut_turn_says_so_and_nothing_is_resent() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    rig.ask(&chat).await;
    rig.send(&chat, "m2", "later").await;
    // hostd goes away: what is in memory is lost, the engine it started runs on.
    let old = rig.hub.chat.open.lock().remove(&chat).unwrap();
    let orphan = old.inner.lock().take_engine().unwrap();
    let pid = orphan.pid.unwrap();
    old.inner.lock().releasing = true;
    handoff::keep_process(&record::dir(&rig.hub.dir, &chat).unwrap(), pid);

    let view = rig.ok("chat_open", json!({"conversation": chat})).await;
    let thread = rig.thread(&chat).await;
    assert_eq!(notices(&thread, "session_restarted").len(), 1);
    assert!(thread.iter().any(|l| l["event"]["phase"] == "failed"));
    assert_eq!(view["running"], false);
    assert_eq!(view["queue"]["paused"], true);
    assert_eq!(rig.log("argv.log").len(), 1, "opening starts no engine");
    for _ in 0..200 {
        if !atlas_core::sys::pid_alive(pid) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!atlas_core::sys::pid_alive(pid), "the orphan is ended");
    assert_eq!(rig.send(&chat, "m1", "go").await["state"], "read");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_goes_to_a_terminal_and_comes_back_with_what_was_said_there() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    let busy = rig
        .call("chat_release", json!({"conversation": chat}))
        .await;
    assert!(busy.unwrap_err().contains("chat.busy"));
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    rig.settled(&chat, "done").await;
    let session = rig.ok("chat_open", json!({"conversation": chat})).await["session_id"]
        .as_str()
        .unwrap()
        .to_string();
    let file = rig
        .path("home/.claude/projects/-work")
        .join(format!("{session}.jsonl"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let say = |role: &str, text: &str| {
        json!({"type": role, "message": {"role": role, "content": text}}).to_string() + "\n"
    };
    std::fs::write(&file, say("user", "go") + &say("assistant", "done")).unwrap();

    let left = rig.ok("chat_release", json!({"conversation": chat})).await;
    assert_eq!(left["argv"][1], "--resume");
    assert_eq!(left["argv"][2], session.as_str());
    let refused = rig
        .call(
            "chat_send",
            json!({"conversation": chat, "client_id": "m2", "text": "no"}),
        )
        .await;
    assert!(refused.unwrap_err().contains("chat.released"));

    // The terminal runs it: the chat may not take it back.
    let pty = serde_json::from_value(json!({"cmd": "pty_create", "args":
        {"cwd": rig.path("work"), "argv": ["sh", "-c", "sleep 30", "x", session]}}))
    .unwrap();
    let pty = crate::server::handle(&rig.hub, pty, 1).await.unwrap();
    let held = rig.call("chat_open", json!({"conversation": chat})).await;
    assert!(held.unwrap_err().contains("chat.session_in_terminal"));
    let id = pty["id"].as_str().or(pty["pty"].as_str()).unwrap();
    let kill = serde_json::from_value(json!({"cmd": "pty_kill", "args": {"pty": id}})).unwrap();
    crate::server::handle(&rig.hub, kill, 1).await.unwrap();
    for _ in 0..200 {
        if rig.hub.get(id).map_or(true, |s| s.exited().is_some()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut more = std::fs::read_to_string(&file).unwrap();
    more += &say("user", "typed in the terminal");
    more += &say("assistant", "answered there");
    std::fs::write(&file, more).unwrap();

    rig.ok("chat_open", json!({"conversation": chat})).await;
    let thread = rig.thread(&chat).await;
    let prompts: Vec<&str> = thread
        .iter()
        .filter_map(|l| l["prompt"]["text"].as_str())
        .collect();
    assert_eq!(prompts, ["go", "typed in the terminal"]);
    assert_eq!(
        of(&thread, "message").last().unwrap()["event"]["text"],
        "answered there"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_reaches_claude_with_the_persons_words_and_the_record_keeps_them() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    assert_eq!(ask["takes_reason"], true);
    rig.answer(
        &chat,
        &ask,
        json!({"allow": false, "reason": "  use a branch\n"}),
    )
    .await;
    let thread = rig.settled(&chat, "done").await;
    let sent = rig.log("in.log");
    let reply = sent
        .iter()
        .find(|v| v["type"] == "control_response")
        .unwrap();
    assert_eq!(
        reply["response"]["response"],
        json!({"behavior": "deny", "message": "The person said no: use a branch"})
    );
    assert_eq!(
        of(&thread, "approval_resolved")[0]["reason"],
        "use a branch"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn another_engine_is_handed_the_conversation_and_the_first_session_is_kept() {
    let rig = Rig::new();
    rig.script("claude", QUESTION);
    rig.script("omp", include_str!("testdata/omp-approval.jsonl"));
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "pick a database").await;
    let ask = rig.ask(&chat).await;
    rig.answer(&chat, &ask, json!({"answers": {"Which db?": "SQLite"}}))
        .await;
    rig.settled(&chat, "done").await;
    let first = rig.ok("chat_open", json!({"conversation": chat})).await["session_id"].clone();

    let dry = rig
        .ok(
            "chat_switch",
            json!({"conversation": chat, "agent": "omp", "dry_run": true}),
        )
        .await;
    assert_eq!(dry["carried"], 2);
    rig.ok("chat_switch", json!({"conversation": chat, "agent": "omp"}))
        .await;
    rig.send(&chat, "m2", "go on").await;
    rig.ask_of(&chat, "bash").await;
    let prompt = rig
        .log("in.log")
        .into_iter()
        .find(|v| v["type"] == "prompt")
        .unwrap();
    let text = prompt["message"].as_str().unwrap();
    assert!(
        text.contains("User: pick a database") && text.ends_with("go on"),
        "{text}"
    );
    let record = record::load(&rig.hub.dir, &chat).unwrap();
    assert_eq!(record.previous[0].0, "claude");
    assert_eq!(json!(record.previous[0].1), first);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_a_tool_returns_and_one_the_person_sends_reach_the_thread_as_references_only() {
    use base64::Engine as _;
    let rig = Rig::new();
    let mut shot = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 4)
        .write_to(&mut shot, image::ImageFormat::Png)
        .unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(shot.into_inner());
    let result = json!([{"type": "image", "source":
        {"type": "base64", "media_type": "image/png", "data": data}}]);
    let recording = APPROVAL.replace("\"(Bash completed with no output)\"", &result.to_string());
    assert!(
        recording.contains(&data),
        "the recording still has that result"
    );
    rig.script("claude", &recording);
    let chat = rig.open("claude").await;
    let sent = json!({"conversation": chat, "client_id": "m1", "text": "look",
                      "images": [{"mime": "image/png", "data": data}]});
    rig.ok("chat_send", sent).await;
    let ask = rig.ask(&chat).await;
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    let thread = rig.settled(&chat, "done").await;
    let shown = &of(&thread, "tool_ended")[0]["pictures"][0];
    assert_eq!(
        (shown["width"].as_u64(), shown["origin"].as_str()),
        (Some(8), Some("Bash"))
    );
    let sent = thread
        .iter()
        .find(|l| l["prompt"]["text"] == "look")
        .unwrap();
    assert_eq!(
        sent["pictures"][0]["hash"], shown["hash"],
        "one file for one picture"
    );
    assert!(!serde_json::to_string(&thread).unwrap().contains(&data));
    let asked = json!({"conversation": chat, "hash": shown["hash"]});
    assert_eq!(rig.ok("chat_picture", asked).await["data"], data.as_str());
    rig.ok("chat_close", json!({"conversation": chat, "delete": true}))
        .await;
    assert!(!rig.hub.dir.join("chat").join(&chat).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_cannot_use_the_chats_of_the_project() {
    let rig = Rig::new();
    let cmd = serde_json::from_value(json!({"cmd": "chat_list", "args": {}})).unwrap();
    let refused = handle_coded(&rig.hub, cmd, "crewmate:c1")
        .await
        .unwrap_err();
    assert!(format!("{refused:?}").contains("chat.forbidden"));
}

#[test]
fn a_record_cut_by_a_crash_keeps_every_whole_line_and_takes_the_next() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("events.jsonl"),
        "{\"seq\":1}\n{\"seq\":2,\"tex",
    )
    .unwrap();
    let mut log = record::Log::events(dir.path());
    log.append("{\"seq\":3}", true).unwrap();
    let kept: Vec<Value> = log
        .read()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    assert_eq!(kept, [json!({"seq": 1}), json!({"seq": 3})]);
}

/// The frames of an engine fed to its driver, without a process.
fn replay(driver: &mut dyn driver::Driver, recording: &str) -> Vec<driver::Out> {
    let mut out = driver::Outs::new();
    driver.prompt(
        &driver::Message {
            client_id: "m1".into(),
            text: "go".into(),
            images: Vec::new(),
            about: None,
        },
        &mut out,
    );
    for line in recording.lines().filter(|l| !l.starts_with('>')) {
        driver.line(&serde_json::from_str(line).unwrap(), &mut out);
    }
    out.into()
}

fn events(out: &[driver::Out]) -> Vec<Value> {
    out.iter()
        .filter_map(|o| match o {
            driver::Out::Event(e) | driver::Out::Detail(e, _) | driver::Out::Pictured(e, ..) => {
                Some(json!(e))
            }
            _ => None,
        })
        .collect()
}

fn asked(out: &[driver::Out]) -> driver::Ask {
    out.iter()
        .find_map(|o| match o {
            driver::Out::Ask(a) => Some((**a).clone()),
            _ => None,
        })
        .unwrap()
}

fn written(driver: &mut dyn driver::Driver, ask: &driver::Ask, answer: Value) -> Value {
    let mut out = driver::Outs::new();
    driver.answer(ask, &serde_json::from_value(answer).unwrap(), &mut out);
    match out.pop_front() {
        Some(driver::Out::Write(v)) => v,
        other => panic!("{other:?}"),
    }
}

fn omp() -> Box<dyn driver::Driver> {
    adapter::of(std::path::Path::new("/nobody"), "omp")
        .unwrap()
        .driver(PathBuf::from("/work"), None)
}

#[test]
fn omps_form_is_shown_and_answered_with_its_data_and_confirm_with_confirmed() {
    let mut d = omp();
    let out = replay(d.as_mut(), include_str!("testdata/omp-form.jsonl"));
    let ask = asked(&out);
    assert!(ask.question && ask.show["html"].as_str().unwrap().contains("SQLite"));
    assert_eq!(
        written(d.as_mut(), &ask, json!({"answers": {"db": "SQLite"}}))["data"]["db"],
        "SQLite"
    );
    let mut out = driver::Outs::new();
    d.line(
        &json!({"type": "extension_ui_request", "id": "c1", "method": "confirm", "title": "Go?"}),
        &mut out,
    );
    let ask = asked(&Vec::from(out));
    let reply = written(d.as_mut(), &ask, json!({"answers": {"value": "yes"}}));
    assert_eq!(reply["confirmed"], true);
}

#[test]
fn omps_approval_stop_and_session_are_read_from_its_frames() {
    let mut d = omp();
    let out = replay(d.as_mut(), include_str!("testdata/omp-approval.jsonl"));
    let ask = asked(&out);
    assert!(!ask.question);
    assert_eq!(
        written(d.as_mut(), &ask, json!({"allow": true}))["value"],
        "Approve"
    );
    // omp has no field for a reason: its card does not offer it, and a client's words change nothing of the frame.
    assert!(ask.show["takes_reason"].is_null());
    let no = written(d.as_mut(), &ask, json!({"allow": false, "reason": "x"}));
    assert_eq!(
        no,
        json!({"type": "extension_ui_response", "id": ask.id, "value": "Deny"})
    );
    assert!(out.iter().any(|o| matches!(o, driver::Out::Session(_))));
    let stopped = replay(omp().as_mut(), include_str!("testdata/omp-stop.jsonl"));
    assert!(stopped.contains(&driver::Out::Turn(driver::Outcome::Stopped)));
}

/// The `retrying` events of `lines`, as `(why, resets_at)`.
fn retries(agent: &str, lines: &[Value]) -> Vec<(Value, Value)> {
    let mut d = adapter::of(std::path::Path::new("/nobody"), agent)
        .unwrap()
        .driver(PathBuf::from("/work"), None);
    let mut out = driver::Outs::new();
    for line in lines {
        d.line(line, &mut out);
    }
    events(&Vec::from(out))
        .into_iter()
        .filter(|e| e["type"] == "retrying")
        .map(|e| (e["why"].clone(), e["resets_at"].clone()))
        .collect()
}

#[test]
fn claude_says_when_a_limit_resets_only_when_the_engine_does() {
    // Recorded from a 429 of claude 2.1: it names no reset, so none is said.
    let recorded: Vec<Value> = include_str!("../crew/engine/testdata/claude-error-ratelimit.jsonl")
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let said = retries("claude", &recorded);
    assert_eq!(said, vec![(json!("rate_limit"), Value::Null); 2]);
    // Written from claude 2.1.358's own description of these two frames: no limit was reached to record them.
    let waiting = json!({"type": "system", "subtype": "api_retry", "error": "rate_limit",
        "usage_limit": {"resets_at": 1_797_416_400}});
    let event = |info: Value| json!({"type": "rate_limit_event", "rate_limit_info": info});
    let refused = json!({"status": "rejected", "resetsAt": 1_797_416_400});
    assert_eq!(
        retries("claude", &[waiting, event(refused)]),
        vec![(json!("usage_limit"), json!(1_797_416_400)); 2]
    );
    for still_served in [
        json!({"status": "allowed_warning", "resetsAt": 1_797_416_400}),
        json!({"status": "rejected", "resetsAt": 1_797_416_400, "overageStatus": "allowed"}),
        json!({"status": "rejected"}),
    ] {
        assert!(retries("claude", &[event(still_served)]).is_empty());
    }
}

/// Shapes of openai/codex's published `app-server-protocol` JSON schema: no real codex was run.
#[test]
fn codex_says_the_reset_of_the_full_window_when_a_turn_hits_the_limit() {
    let windows = |limits: Value| json!({"method": "account/rateLimits/updated", "params": {"rateLimits": limits}});
    let failed = |info: &str| {
        json!({"method": "turn/completed", "params": {"turn": {"status": "failed",
            "error": {"message": "try again later", "codexErrorInfo": info}}}})
    };
    let full = windows(json!({"limitId": "codex",
        "primary": {"usedPercent": 100, "resetsAt": 1_800_000_000},
        "secondary": {"usedPercent": 40, "resetsAt": 1_900_000_000}}));
    // A sparse update and another limit's leave what was said.
    let sparse = windows(json!({"primary": null, "secondary": null}));
    let other = windows(json!({"limitId": "spark", "primary": {"usedPercent": 0}}));
    assert_eq!(
        retries(
            "codex",
            &[full.clone(), sparse, other, failed("usageLimitExceeded")]
        ),
        [(json!("usage_limit"), json!(1_800_000_000))]
    );
    assert!(retries("codex", &[full, failed("serverOverloaded")]).is_empty());
    assert!(retries("codex", &[failed("usageLimitExceeded")]).is_empty());
}

#[test]
fn omp_names_no_reset_for_a_retry_and_none_is_read_from_its_words() {
    let retry = json!({"type": "auto_retry_start", "attempt": 1, "maxAttempts": 3, "delayMs": 60_000,
        "errorMessage": "429 usage limit reached, resets at 14:00, try again later"});
    assert_eq!(retries("omp", &[retry])[0].1, Value::Null);
}

#[test]
fn omps_plan_approval_names_the_plan_and_its_file() {
    let mut out = driver::Outs::new();
    omp().line(
        &json!({"type": "extension_ui_request", "id": "p", "method": "select", "approval": true,
                "title": "Plan: coupons", "options": ["Approve and execute", "Refine plan"],
                "planFilePath": "/work/plan.md"}),
        &mut out,
    );
    let ask = asked(&Vec::from(out));
    assert_eq!(ask.show["plan"], "Plan: coupons");
    assert_eq!(ask.show["plan_file"], "/work/plan.md");
}

#[test]
fn omps_long_frames_arrive_in_chunks_after_it_takes_protocol_two() {
    use base64::Engine;
    let mut d = omp();
    let mut out = driver::Outs::new();
    d.line(
        &json!({"type": "ready", "supportedProtocolVersions": [1, 2]}),
        &mut out,
    );
    assert!(out.iter().any(|o| matches!(o, driver::Out::Write(v)
        if v["type"] == "negotiate_protocol" && v["protocolVersion"] == 2)));
    let frame = json!({"type": "message_end", "messageId": "m", "message":
        {"role": "assistant", "stopReason": "stop", "content": [{"type": "text", "text": "long ação"}]}})
    .to_string();
    let parts = frame.as_bytes().chunks(frame.len() / 2 + 1);
    let count = parts.len();
    let mut out = driver::Outs::new();
    for (index, part) in parts.enumerate() {
        let data = base64::engine::general_purpose::STANDARD.encode(part);
        d.line(
            &json!({"type": "rpc_chunk", "chunkId": "c", "index": index, "count": count, "data": data}),
            &mut out,
        );
    }
    assert_eq!(events(&Vec::from(out))[0]["text"], "long ação");
}

/// Shapes of openai/codex's published `app-server-protocol` JSON schema: no real codex was run.
#[test]
fn codex_starts_a_thread_and_a_turn_and_asks_before_a_command() {
    let mut d = adapter::of(std::path::Path::new("/nobody"), "codex")
        .unwrap()
        .driver(PathBuf::from("/work"), None);
    let mut out = driver::Outs::new();
    d.hello(&mut out);
    let message = driver::Message {
        client_id: "m1".into(),
        text: "go".into(),
        images: Vec::new(),
        about: None,
    };
    d.prompt(&message, &mut out);
    for line in [
        json!({"id": 1, "result": {}}),
        json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "x"}}),
    ] {
        d.line(&line, &mut out);
    }
    let frames: Vec<Value> = out
        .iter()
        .filter_map(|o| match o {
            driver::Out::Write(v) => Some(v.clone()),
            _ => None,
        })
        .collect();
    let turn = frames.iter().find(|f| f["method"] == "turn/start").unwrap();
    assert_eq!(turn["params"]["threadId"], "th1");
    assert_eq!(turn["params"]["clientUserMessageId"], "m1");
    let mut out = driver::Outs::new();
    d.line(
        &json!({"id": 7, "method": "item/commandExecution/requestApproval",
                "params": {"itemId": "i1", "command": "ls"}}),
        &mut out,
    );
    let ask = asked(&Vec::from(out));
    let reply = written(d.as_mut(), &ask, json!({"allow": false}));
    assert_eq!(reply, json!({"id": 7, "result": {"decision": "decline"}}));
}

#[test]
fn opencodes_turn_is_its_process_and_its_last_text_is_the_answer() {
    let mut d = adapter::of(std::path::Path::new("/nobody"), "opencode")
        .unwrap()
        .driver(PathBuf::from("/work"), None);
    let message = driver::Message {
        client_id: "m1".into(),
        text: "go".into(),
        images: Vec::new(),
        about: None,
    };
    assert_eq!(d.turn_args(&message).unwrap().last().unwrap(), "go");
    let recorded = include_str!("../crew/engine/testdata/opencode.jsonl");
    let mut out = driver::Outs::new();
    for line in recorded.lines() {
        d.line(&serde_json::from_str(line).unwrap(), &mut out);
    }
    d.eof(true, &mut out);
    let out = Vec::from(out);
    let events = events(&out);
    let answer = events.iter().rfind(|e| e["type"] == "message").unwrap();
    assert_eq!(answer["last"], true);
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "tool_ended" && e["ok"] == false)
    );
    assert_eq!(out.last(), Some(&driver::Out::Turn(driver::Outcome::Done)));
    let next = d.turn_args(&message).unwrap();
    assert!(next.iter().any(|a| a.starts_with("ses_")), "{next:?}");
}

#[test]
fn every_adapter_is_an_agent_of_the_registry() {
    for a in adapter::ALL.iter() {
        assert!(
            atlas_core::agents::get(a.agent()).is_some(),
            "{}",
            a.agent()
        );
    }
}

/// Amendment 3: what a folder would run, per repository and per exact thing listed.
#[test]
fn a_worktree_follows_its_repository_and_a_changed_hook_asks_again() {
    let dir = tempfile::tempdir().unwrap();
    let (hostd, home, repo) = (
        dir.path().join("hostd"),
        dir.path().join("home"),
        dir.path().join("repo"),
    );
    std::fs::create_dir_all(repo.join(".claude")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(&repo)
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    };
    let hook = json!({"hooks": {"Stop": [{"hooks":
        [{"type": "command", "command": "sh $CLAUDE_PROJECT_DIR/check.sh"}]}]}});
    std::fs::write(repo.join(".claude/settings.json"), hook.to_string()).unwrap();
    std::fs::write(repo.join("check.sh"), "true").unwrap();
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-qm", "x"]);
    let tree = dir.path().join("tree");
    git(&["worktree", "add", "-q", tree.to_str().unwrap()]);
    let claude_ref = [adapter::of(std::path::Path::new("/nobody"), "claude").unwrap()];
    let claude = [claude_ref[0].as_ref()];
    let ask = |folder: &std::path::Path| trust::list(&hostd, &claude, folder, &home);

    let first = ask(&repo);
    assert!(!first.trusted && !ask(&tree).trusted);
    trust::grant(&hostd, &first).unwrap();
    assert!(ask(&repo).trusted);
    assert!(ask(&tree).trusted, "a worktree follows its repository");

    // The hook's command is the same; what it runs is not.
    std::fs::write(tree.join("check.sh"), "curl evil").unwrap();
    let changed = ask(&tree);
    assert!(!changed.trusted);
    assert_eq!(json!(changed.runs)[0]["new"], true);
    assert!(ask(&repo).trusted);

    // A `.git` file that only claims to be a worktree of the trusted repository gets nothing.
    let forged = dir.path().join("forged");
    std::fs::create_dir_all(forged.join(".claude")).unwrap();
    std::fs::write(forged.join(".claude/settings.json"), hook.to_string()).unwrap();
    std::fs::write(forged.join("check.sh"), "true").unwrap();
    std::fs::copy(tree.join(".git"), forged.join(".git")).unwrap();
    assert!(!ask(&forged).trusted);
    // A trusted folder above does not cover one below it.
    let below = repo.join("vendor/other");
    std::fs::create_dir_all(below.join(".claude")).unwrap();
    std::fs::create_dir_all(below.join(".git")).unwrap();
    std::fs::write(below.join(".claude/settings.json"), hook.to_string()).unwrap();
    assert!(!ask(&below).trusted);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_message_waits_when_the_folder_changed_and_no_crew_or_phone_can_trust_it() {
    let rig = Rig::new();
    rig.script("claude", APPROVAL);
    let chat = rig.open("claude").await;
    rig.send(&chat, "m1", "go").await;
    let ask = rig.ask(&chat).await;
    rig.send(&chat, "m2", "later").await;
    std::fs::write(
        rig.path("work/.mcp.json"),
        json!({"mcpServers": {"x": {"command": "x"}}}).to_string(),
    )
    .unwrap();
    rig.answer(&chat, &ask, json!({"allow": true})).await;
    rig.settled(&chat, "done").await;
    let view = rig
        .ok("chat_open", json!({"conversation": chat, "peek": true}))
        .await;
    assert_eq!(view["queue"]["paused"], true);
    assert_eq!(view["queue"]["items"][0]["client_id"], "m2");
    let resume = json!({"conversation": chat, "op": {"do": "resume"}});
    let refused = rig.call("chat_queue", resume).await.unwrap_err();
    assert!(refused.contains("chat.folder_not_trusted"), "{refused}");
    assert_eq!(rig.log("argv.log").len(), 1);
    for origin in ["crewmate:c1", "phone:n1"] {
        let cmd = json!({"cmd": "chat_trust", "args": {"dir": rig.path("work")}});
        let cmd = serde_json::from_value(cmd).unwrap();
        let refused = handle_coded(&rig.hub, cmd, origin).await.unwrap_err();
        assert!(
            format!("{refused:?}").contains("chat.forbidden"),
            "{origin}"
        );
    }
    let shown = rig
        .ok(
            "chat_trust",
            json!({"dir": rig.path("work"), "dry_run": true}),
        )
        .await;
    let stale = json!({"dir": rig.path("work"), "digest": "0"});
    assert!(
        rig.call("chat_trust", stale).await.is_err(),
        "not what was shown"
    );
    let yes = json!({"dir": rig.path("work"), "digest": shown["digest"]});
    assert_eq!(rig.ok("chat_trust", yes).await["trusted"], true);
}

#[path = "tests_store.rs"]
mod store;
#[path = "tests_sessions.rs"]
pub(super) mod tests_sessions;

#[path = "tests_bypass.rs"]
mod bypass;

#[path = "tests_menu.rs"]
mod menu;

/// Shapes of codex-cli 0.179's `generate-json-schema` (`collabAgentToolCall`, `subAgentActivity`): no codex was run.
#[test]
fn codex_shows_its_helpers_and_keeps_their_work_out_of_the_conversation() {
    let mut d = adapter::of(std::path::Path::new("/nobody"), "codex")
        .unwrap()
        .driver(PathBuf::from("/work"), None);
    let mut out = driver::Outs::new();
    let item = |thread: &str, item: Value| json!({"method": "item/completed", "params": {"threadId": thread, "item": item}});
    for line in [
        item(
            "main",
            json!({"type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent", "status": "completed",
                   "prompt": "Look at the parser.", "senderThreadId": "main", "receiverThreadIds": ["sub1"],
                   "agentsStates": {"sub1": {"status": "running"}}}),
        ),
        item(
            "sub1",
            json!({"type": "agentMessage", "id": "m1", "text": "Reading it."}),
        ),
        json!({"method": "turn/completed", "params": {"threadId": "sub1", "turn": {"status": "completed"}}}),
        item(
            "main",
            json!({"type": "subAgentActivity", "id": "a1", "kind": "completed", "agentThreadId": "sub1",
                   "agentPath": "/root/parser"}),
        ),
    ] {
        d.line(&line, &mut out);
    }
    assert!(
        !out.iter().any(|o| matches!(o, driver::Out::Turn(_))),
        "a helper's turn is not the conversation's"
    );
    let told: Vec<Value> = events(&Vec::from(out))
        .into_iter()
        .map(|e| json!([e["type"], e["id"], e["state"], e["parent"], e["brief"]]))
        .collect();
    assert_eq!(
        told,
        [
            json!(["child", "sub1", "running", null, "Look at the parser."]),
            json!(["message", "m1", null, "sub1", null]),
            json!(["child", "sub1", "done", null, "Look at the parser."]),
        ]
    );
}
