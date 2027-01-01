//! One agent on every surface, through a real hostd: the overview with chats, a phone on the chats, helpers of another
//! engine, profiles and files. Engines are the fakes of `testdata/replay.mjs`.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::client::HostClient;
use crate::mobile::tests::{Phone, pair_start, project_with_worktree};
use crate::server::ServeOpts;

const APPROVAL: &str = include_str!("testdata/claude-approval.jsonl");
const OMP_APPROVAL: &str = include_str!("testdata/omp-approval.jsonl");

/// claude answering one message with "done": the recorded turn without its tool call.
fn answers() -> String {
    let lines: Vec<&str> = APPROVAL.lines().collect();
    let text = lines
        .iter()
        .position(|l| l.contains(r#""content_block":{"type":"text""#))
        .unwrap();
    [&lines[..7], &lines[text - 1..]].concat().join("\n")
}

/// [`answers`] for `turns` messages of one engine.
fn answers_each(turns: usize) -> String {
    let one = answers();
    let next: Vec<&str> = one
        .lines()
        .enumerate()
        .filter(|(i, _)| *i != 0 && *i != 2)
        .map(|(_, l)| l)
        .collect();
    let mut all = one.clone();
    for _ in 1..turns {
        all = format!("{all}\n{}", next.join("\n"));
    }
    all
}

/// The same turn ending in an error.
fn fails() -> String {
    let all = answers();
    let (head, _) = all.rsplit_once('\n').unwrap();
    let result = json!({"type": "result", "subtype": "error_during_execution", "is_error": true,
        "result": "the usage limit was reached", "terminal_reason": "error"});
    format!("{head}\n{result}")
}

/// A turn that starts and never ends.
fn hangs() -> String {
    let all = answers();
    let head: Vec<&str> = all.lines().take(7).collect();
    format!("{}\n!hang", head.join("\n"))
}

/// The phone notifications hostd would send.
static PUSHED: parking_lot::Mutex<Vec<(String, String)>> = parking_lot::Mutex::new(Vec::new());

struct Host {
    dir: tempfile::TempDir,
    c: HostClient,
}

/// An engine that ignores a closed stdin (`!hang`) would outlive the suite (`crate::testbed` fails it).
impl Drop for Host {
    fn drop(&mut self) {
        let chats = self.dir.path().join("hostd/chat");
        for chat in std::fs::read_dir(chats).into_iter().flatten().flatten() {
            super::handoff::end_orphan(&chat.path());
        }
    }
}

impl Host {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let fakes = dir.path().join("fakes");
        for folder in ["fakes/home", "work", "hostd"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        std::fs::write(
            fakes.join("replay.mjs"),
            include_str!("testdata/replay.mjs"),
        )
        .unwrap();
        for agent in atlas_core::agents::all()
            .iter()
            .filter(|a| a.chat)
            .map(|a| &a.bin)
        {
            let at = fakes.display();
            let run =
                format!("#!/bin/sh\nexec node {at}/replay.mjs {at}/{agent}.jsonl {at} \"$@\"\n");
            let script = fakes.join(agent);
            std::fs::write(&script, run).unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let c = Self::serve(dir.path()).await;
        let host = Self { dir, c };
        host.script("claude", &answers());
        host
    }

    async fn serve(root: &Path) -> HostClient {
        let dir = root.join("hostd");
        let socket = root.join("no-desktop.sock");
        let opts = ServeOpts {
            no_mobile_relay: true,
            mobile_loopback: true,
            crew_host: true,
            chat_fakes: Some(root.join("fakes")),
            agent_push: Some(crate::agents::push::Sender(std::sync::Arc::new(
                |_, msg| {
                    PUSHED.lock().push((msg.kind.into(), msg.pane));
                },
            ))),
            desktop: Some(atlas_core::desktop_ctl::Endpoint {
                token: socket.with_extension("token"),
                socket,
            }),
            ..Default::default()
        };
        let d = dir.clone();
        tokio::spawn(async move { crate::server::serve_with(&d, opts).await });
        for _ in 0..600 {
            if let Ok(c) = HostClient::connect_dir(&dir, "test").await {
                return c;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("hostd did not start");
    }

    async fn restart(&mut self) {
        self.c.call("shutdown", json!({})).await.ok();
        for _ in 0..600 {
            if HostClient::connect_dir(&self.dir.path().join("hostd"), "probe")
                .await
                .is_err()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.c = Self::serve(self.dir.path()).await;
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn script(&self, agent: &str, recording: &str) {
        std::fs::write(self.path(&format!("fakes/{agent}.jsonl")), recording).unwrap();
    }

    fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(&format!("fakes/{name}"))).unwrap_or_default()
    }

    async fn ok(&self, cmd: &str, args: Value) -> Value {
        self.c
            .call(cmd, args)
            .await
            .unwrap_or_else(|e| panic!("{cmd}: {e}"))
    }

    async fn open(&self, agent: &str) -> String {
        let v = self
            .ok(
                "chat_open",
                json!({"agent": agent, "cwd": self.path("work")}),
            )
            .await;
        v["conversation"].as_str().unwrap().into()
    }

    async fn send(&self, chat: &str, id: &str, text: &str) -> Value {
        self.ok(
            "chat_send",
            json!({"conversation": chat, "client_id": id, "text": text}),
        )
        .await
    }

    async fn thread(&self, chat: &str) -> Vec<Value> {
        self.ok("chat_since", json!({"conversation": chat})).await["events"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn until(&self, chat: &str, is: impl Fn(&Value) -> bool) -> Vec<Value> {
        for _ in 0..600 {
            let thread = self.thread(chat).await;
            if thread.iter().any(&is) {
                return thread;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("not in {:#?}", self.thread(chat).await);
    }

    async fn done(&self, chat: &str) -> Vec<Value> {
        self.until(chat, |l| l["event"]["phase"] == "done").await
    }

    async fn card(&self, chat: &str) -> String {
        let thread = self
            .until(chat, |l| l["event"]["type"] == "approval_held")
            .await;
        let held = thread
            .iter()
            .rfind(|l| l["event"]["type"] == "approval_held")
            .unwrap();
        held["ask"]["id"].as_str().unwrap().into()
    }

    async fn delegate(&self, parent: &str, agent: &str, id: &str) -> Value {
        self.ok(
            "chat_delegate",
            json!({"conversation": parent, "agent": agent, "task": "go", "client_id": id}),
        )
        .await
    }

    /// The states the parent's thread gave the helper, without the repeats.
    async fn helper_until(&self, parent: &str, state: &str) -> Value {
        let is = |l: &Value| l["event"]["type"] == "child" && l["event"]["state"] == state;
        let thread = self.until(parent, is).await;
        thread.iter().rfind(|l| is(l)).unwrap().clone()
    }

    /// The prompts of the parent that are a helper's report.
    async fn reports(&self, parent: &str) -> Vec<String> {
        // Delivery ticks twice a second: a second report would have come by now.
        tokio::time::sleep(Duration::from_millis(1600)).await;
        self.thread(parent)
            .await
            .iter()
            .filter_map(|l| l["prompt"]["text"].as_str())
            .filter(|t| t.contains("Your helper"))
            .map(Into::into)
            .collect()
    }

    async fn overview(&self) -> Vec<Value> {
        self.ok("agents_overview", json!({"chats": true})).await["agents"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn phone(&self, scopes: &[&str]) -> Phone {
        let info = pair_start(&self.c).await;
        let mut phone = Phone::dial(&info).await;
        let r = phone
            .call("pair", json!({"code": info["code"], "name": "iPhone"}))
            .await
            .unwrap();
        assert_eq!(r["ok"], true, "{r}");
        let devices = self.ok("mobile_devices", json!({})).await;
        let node = devices["devices"].as_array().unwrap().last().unwrap()["node_id"].clone();
        self.ok(
            "mobile_set_scopes",
            json!({"node_id": node, "scopes": scopes}),
        )
        .await;
        phone
    }
}

async fn phone_ok(phone: &mut Phone, cmd: &str, args: Value) -> Value {
    let r = phone.call(cmd, args).await.unwrap();
    assert_eq!(r["ok"], true, "{cmd}: {r}");
    r["data"].clone()
}

async fn phone_code(phone: &mut Phone, cmd: &str, args: Value) -> String {
    let r = phone.call(cmd, args).await.unwrap();
    assert_eq!(r["ok"], false, "{cmd} was taken: {r}");
    r["code"]
        .as_str()
        .unwrap_or_else(|| panic!("no code: {r}"))
        .into()
}

// The reported bug: a phone saw no agent while two chats ran.
#[tokio::test(flavor = "multi_thread")]
async fn the_overview_lists_chats_only_for_a_client_that_asks() {
    let h = Host::new().await;
    h.script("claude", APPROVAL);
    let chat = h.open("claude").await;
    let empty = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    h.card(&chat).await;

    let old = h.ok("agents_overview", json!({})).await;
    assert_eq!(old["agents"], json!([]));
    let mut phone = h.phone(&["read"]).await;
    let seen = phone_ok(&mut phone, "agents_overview", json!({"chats": true})).await;
    let rows = seen["agents"].as_array().unwrap();
    assert_eq!(
        rows.len(),
        1,
        "a chat nobody wrote in is left out ({empty}): {seen}"
    );
    let row = &rows[0];
    assert_eq!(row["id"], format!("chat:{chat}"));
    assert_eq!(row["kind"], "chat");
    assert_eq!(row["state"], "blocked");
    assert_eq!(row["needs"], "approval");
    assert!(
        row["name"].as_str().unwrap().starts_with("work/claude"),
        "{row}"
    );
    let same = phone_ok(
        &mut phone,
        "agents_overview",
        json!({"chats": true, "rev": seen["rev"]}),
    )
    .await;
    assert_eq!(same["unchanged"], true, "{same}");
}

async fn refuses<const N: usize>(phone: &mut Phone, code: &str, cases: [(&str, Value); N]) {
    for (cmd, args) in cases {
        assert_eq!(phone_code(phone, cmd, args).await, code, "{cmd}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_reads_and_writes_chats_as_its_scopes_say() {
    let h = Host::new().await;
    h.script("claude", APPROVAL);
    let chat = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    let card = h.card(&chat).await;

    let mut viewer = h.phone(&["read"]).await;
    let info = phone_ok(&mut viewer, "info", json!({})).await;
    assert_eq!(info["scopes"], json!(["read"]));
    let open = phone_ok(
        &mut viewer,
        "chat_open",
        json!({"conversation": chat, "peek": true}),
    )
    .await;
    assert_eq!(open["asks"][0]["tool"], "Bash");
    let thread = phone_ok(&mut viewer, "chat_since", json!({"conversation": chat})).await;
    let shown = format!(
        "{open}{}",
        thread["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["ask"].is_object())
            .map(Value::to_string)
            .collect::<String>()
    );
    assert!(
        !shown.contains("touch made.txt"),
        "the input of the card: {shown}"
    );
    let answer = json!({"conversation": chat, "ask": card, "answer": {"allow": true}});
    let cases = [
        (
            "chat_send",
            json!({"conversation": chat, "client_id": "p1", "text": "hi"}),
        ),
        ("chat_open", json!({"conversation": chat})),
        ("chat_answer", answer.clone()),
    ];
    refuses(&mut viewer, "device.forbidden", cases).await;

    let mut writer = h.phone(&["read", "act"]).await;
    assert_eq!(
        phone_code(&mut writer, "chat_answer", answer.clone()).await,
        "device.forbidden"
    );
    assert_eq!(
        phone_code(
            &mut writer,
            "chat_options",
            json!({"conversation": chat, "mode": "bypassPermissions"})
        )
        .await,
        "device.forbidden"
    );
    let cases = [
        (
            "chat_open",
            json!({"agent": "claude", "cwd": h.path("work")}),
        ),
        ("chat_close", json!({"conversation": chat, "delete": true})),
        ("chat_release", json!({"conversation": chat})),
        ("chat_trust", json!({"dir": h.path("work")})),
        ("chat_debug", json!({"conversation": chat})),
        (
            "chat_delegate",
            json!({"conversation": chat, "agent": "omp", "task": "x", "client_id": "c"}),
        ),
    ];
    refuses(&mut writer, "chat.forbidden", cases).await;
    let queued = phone_ok(
        &mut writer,
        "chat_send",
        json!({"conversation": chat, "client_id": "p2", "text": "and then?"}),
    )
    .await;
    assert_eq!(queued["queued"], true);

    let mut owner = h.phone(&["read", "act", "approve"]).await;
    let open = phone_ok(
        &mut owner,
        "chat_open",
        json!({"conversation": chat, "peek": true}),
    )
    .await;
    assert!(open.to_string().contains("touch made.txt"), "{open}");
    phone_ok(&mut owner, "chat_answer", answer).await;
    h.done(&chat).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_is_pushed_the_thread_and_the_change_of_the_row() {
    let h = Host::new().await;
    let chat = h.open("claude").await;
    let mut phone = h.phone(&["read"]).await;
    phone_ok(&mut phone, "push_wants", json!({"caps": ["chat_run"]})).await;
    h.send(&chat, "m1", "go").await;
    h.done(&chat).await;
    let pushes = phone.pushes(800).await;
    let of = |ev: &str| {
        pushes
            .iter()
            .any(|p| p["ev"] == ev && p["conversation"] == chat.as_str())
    };
    assert!(
        of("chat_run") && of("chat_text") && of("agent_session"),
        "{pushes:#?}"
    );
}

// A long chat must open on a phone, which drops a line over 1 MiB.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_is_read_in_pages() {
    let h = Host::new().await;
    let chat = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    let all = h.done(&chat).await;
    let last = h
        .ok("chat_since", json!({"conversation": chat, "limit": 2}))
        .await;
    assert_eq!(last["events"].as_array().unwrap().len(), 2, "{last}");
    assert_eq!(last["more"], true);
    let first = last["first_seq"].as_u64().unwrap();
    let older = h
        .ok(
            "chat_since",
            json!({"conversation": chat, "before": first, "limit": 1000}),
        )
        .await;
    assert_eq!(older["more"], false);
    let older = older["events"].as_array().unwrap();
    assert!(
        older.iter().all(|e| e["seq"].as_u64().unwrap() < first),
        "{older:#?}"
    );
    let seqs = |v: &[Value]| {
        v.iter()
            .filter_map(|e| e["seq"].as_u64())
            .collect::<Vec<_>>()
    };
    let both = [seqs(older), seqs(last["events"].as_array().unwrap())].concat();
    assert_eq!(both, seqs(&all));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_sent_to_a_chat_stays_in_its_folder_and_overwrites_nothing() {
    let h = Host::new().await;
    let chat = h.open("claude").await;
    let mut phone = h.phone(&["read", "act"]).await;
    let mut put = async |upload: &str, name: &str, body: &str| {
        let half = body.len() / 2;
        for (seq, part, last) in [(0, &body[..half], false), (1, &body[half..], true)] {
            let v = phone_ok(
                &mut phone,
                "chat_file_put",
                json!({"conversation": chat, "upload": upload, "seq": seq, "last": last, "name": name,
                    "data": STANDARD.encode(part)}),
            )
            .await;
            if last {
                return PathBuf::from(v["path"].as_str().unwrap());
            }
        }
        unreachable!()
    };
    let files = h.path("hostd/chat").join(&chat).join("files");
    let first = put("u1", "../../../record.json", "one one").await;
    assert_eq!(first, files.join("record.json"));
    let second = put("u2", "record.json", "two two").await;
    assert_eq!(second, files.join("record (2).json"));
    assert_eq!(std::fs::read_to_string(&first).unwrap(), "one one");
    assert_eq!(std::fs::read_to_string(&second).unwrap(), "two two");
    assert_eq!(put("u3", "..", "x y").await, files.join("file"));
    h.ok("chat_close", json!({"conversation": chat, "delete": true}))
        .await;
    assert!(!files.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_helper_of_another_engine_waits_finishes_and_tells_its_parent_once() {
    let h = Host::new().await;
    h.script("omp", OMP_APPROVAL);
    let parent = h.open("claude").await;
    let made = h.delegate(&parent, "omp", "d1").await;
    let child = made["conversation"].as_str().unwrap().to_string();
    assert_eq!(made["id"], format!("chat:{child}"));
    assert_eq!(h.delegate(&parent, "omp", "d1").await, made, "asked twice");
    // The parent asks before it acts, so its helper does too, whatever omp's settings say.
    assert!(
        h.log("argv.log")
            .contains(r#""--approval-mode","always-ask""#),
        "{}",
        h.log("argv.log")
    );

    let waiting = h.helper_until(&parent, "waiting").await;
    assert_eq!(waiting["event"]["kind"], "delegation");
    assert_eq!(waiting["event"]["agent"], "omp");
    assert_eq!(waiting["chat"], child.as_str());
    let rows = h.overview().await;
    let row = |id: &str| {
        rows.iter()
            .find(|r| r["conversation"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(row(&child)["parent"], format!("chat:{parent}"));
    let open = h
        .ok("chat_open", json!({"conversation": parent, "peek": true}))
        .await;
    assert_eq!(open["children"], json!([format!("chat:{child}")]));

    let card = h.card(&child).await;
    h.ok(
        "chat_answer",
        json!({"conversation": child, "ask": card, "answer": {"allow": true}}),
    )
    .await;
    h.helper_until(&parent, "done").await;
    let reports = h.reports(&parent).await;
    assert_eq!(reports.len(), 1, "{reports:#?}");
    assert!(reports[0].contains("finished"), "{}", reports[0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_helper_that_fails_tells_its_parent_why() {
    let h = Host::new().await;
    h.script("claude", &fails());
    let parent = h.open("claude").await;
    let child = h.delegate(&parent, "claude", "d1").await["conversation"]
        .as_str()
        .unwrap()
        .to_string();
    h.until(&child, |l| l["event"]["phase"] == "failed").await;
    h.script("claude", &answers());
    let failed = h.helper_until(&parent, "failed").await;
    assert!(
        failed["event"]["result"]
            .as_str()
            .unwrap()
            .contains("usage limit"),
        "{failed}"
    );
    let reports = h.reports(&parent).await;
    assert_eq!(reports.len(), 1, "{reports:#?}");
    assert!(reports[0].contains("usage limit"), "{}", reports[0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_reports_a_cut_helper_once() {
    let mut h = Host::new().await;
    h.script(
        "omp",
        &OMP_APPROVAL
            .lines()
            .take_while(|l| !l.contains("extension_ui_request"))
            .chain(["!hang"])
            .collect::<Vec<_>>()
            .join("\n"),
    );
    let parent = h.open("claude").await;
    let child = h.delegate(&parent, "omp", "d1").await["conversation"]
        .as_str()
        .unwrap()
        .to_string();
    h.helper_until(&parent, "running").await;
    h.restart().await;
    h.helper_until(&parent, "failed").await;
    let first = h.reports(&parent).await;
    assert_eq!(first.len(), 1, "{child}: {first:#?}");
    h.restart().await;
    assert_eq!(h.reports(&parent).await.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_the_parent_stops_its_helpers_and_nothing_comes_back() {
    let h = Host::new().await;
    h.script("claude", &hangs());
    let parent = h.open("claude").await;
    h.delegate(&parent, "claude", "d1").await;
    h.helper_until(&parent, "running").await;
    h.ok("chat_stop", json!({"conversation": parent})).await;
    h.helper_until(&parent, "cancelled").await;
    assert_eq!(h.reports(&parent).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn helpers_are_limited_in_number_and_in_depth() {
    let h = Host::new().await;
    h.script("claude", &hangs());
    let root = h.open("claude").await;
    let mut deep = root.clone();
    for i in 0..3 {
        deep = h.delegate(&deep, "claude", &format!("deep{i}")).await["conversation"]
            .as_str()
            .unwrap()
            .into();
    }
    let args = json!({"conversation": deep, "agent": "claude", "task": "go", "client_id": "x"});
    let refused =
        h.c.call("chat_delegate", args)
            .await
            .unwrap_err()
            .to_string();
    assert!(refused.contains("starts no more"), "{refused}");
    for i in 0..7 {
        h.delegate(&root, "claude", &format!("wide{i}")).await;
    }
    let args = json!({"conversation": root, "agent": "claude", "task": "go", "client_id": "ninth"});
    let refused =
        h.c.call("chat_delegate", args)
            .await
            .unwrap_err()
            .to_string();
    assert!(refused.contains("as many helpers"), "{refused}");
}

#[tokio::test(flavor = "multi_thread")]
async fn instructions_are_told_once_for_each_change_and_again_to_another_engine() {
    let h = Host::new().await;
    h.script("claude", &answers_each(4));
    let chat = h.open("claude").await;
    let v = h
        .ok(
            "chat_profile",
            json!({"conversation": chat, "name": "Marina", "instructions": "Answer in verse."}),
        )
        .await;
    assert_eq!(v["profile"]["name"], "Marina");
    let said = |h: &Host, words: &str| h.log("in.log").matches(words).count();
    let mut turn = 0;
    let mut go = async |h: &Host| {
        turn += 1;
        let id = format!("m{turn}");
        h.send(&chat, &id, "go").await;
        h.until(&chat, |l| {
            l["turn"] == id.as_str() && l["event"]["phase"] == "done"
        })
        .await;
    };
    go(&h).await;
    go(&h).await;
    assert_eq!(said(&h, "Answer in verse."), 1);
    h.ok(
        "chat_profile",
        json!({"conversation": chat, "instructions": "Be brief."}),
    )
    .await;
    go(&h).await;
    go(&h).await;
    assert_eq!(said(&h, "Be brief."), 1);
    h.script("omp", OMP_APPROVAL);
    h.ok("chat_switch", json!({"conversation": chat, "agent": "omp"}))
        .await;
    h.send(&chat, "after", "go").await;
    h.card(&chat).await;
    assert_eq!(said(&h, "Be brief."), 2);
    let rows = h.overview().await;
    assert_eq!(rows[0]["name"], "Marina");
    assert_eq!(rows[0]["profile"]["instructions"], "Be brief.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_becomes_a_crewmate_that_asks_as_the_chat_did() {
    let h = Host::new().await;
    let chat = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    h.done(&chat).await;
    h.ok(
        "chat_profile",
        json!({"conversation": chat, "instructions": "Keep the shop."}),
    )
    .await;
    let made = h
        .ok(
            "chat_to_crewmate",
            json!({"conversation": chat, "name": "Nami"}),
        )
        .await;
    assert_eq!(made["crewmate"]["mode"], "ask", "{made}");
    assert_eq!(made["crewmate"]["role"], "Keep the shop.");
    let id = made["crewmate"]["id"].as_str().unwrap();
    let memory = std::fs::read_to_string(h.path("hostd/crew").join(id).join("memory.md"));
    let all = h.ok("crewmate_memory", json!({"id": id})).await;
    assert!(all.to_string().contains("done"), "{all} {memory:?}");
    let thread = h.thread(&chat).await;
    assert!(
        thread
            .iter()
            .any(|l| l["event"]["code"] == "became_crewmate" && l["crewmate"] == id),
        "{thread:#?}"
    );
}

/// Every path of `v` with the type found there.
fn shape(v: &Value, at: &str, out: &mut std::collections::BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, v) in m {
                shape(v, &format!("{at}.{k}"), out);
            }
        }
        Value::Array(a) => a.iter().for_each(|v| shape(v, &format!("{at}[]"), out)),
        Value::Null => {}
        Value::Bool(_) => drop(out.insert(format!("{at}:bool"))),
        Value::Number(_) => drop(out.insert(format!("{at}:number"))),
        Value::String(_) => drop(out.insert(format!("{at}:string"))),
    }
}

/// Real payloads for the phone and the desktop: `UPDATE_FIXTURES=1` writes them again; else every field they hold must
/// still be said.
fn fixture(names: &[&str], real: &Value) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in names {
        let path = root.join(name);
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            std::fs::write(&path, serde_json::to_string_pretty(real).unwrap() + "\n").unwrap();
            continue;
        }
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let (mut was, mut is) = Default::default();
        shape(&kept, "", &mut was);
        shape(real, "", &mut is);
        let gone: Vec<_> = was.difference(&is).collect();
        assert!(
            gone.is_empty(),
            "{name}: no longer said, run with UPDATE_FIXTURES=1: {gone:#?}"
        );
    }
}

/// One refusal of each kind, as the phone gets it.
async fn refusals(phone: &mut Phone, parent: &str) -> Vec<Value> {
    let mut refusals = Vec::new();
    for (cmd, args) in [
        ("chat_release", json!({"conversation": parent})),
        ("chat_since", json!({"conversation": "0000"})),
        ("chat_open", json!({"agent": "claude", "project": "none"})),
        (
            "chat_file_put",
            json!({"conversation": parent, "upload": "f2", "seq": 3, "data": "", "name": "a"}),
        ),
    ] {
        let r = phone.call(cmd, args).await.unwrap();
        assert_eq!(r["ok"], false, "{cmd}: {r}");
        refusals.push(json!({"cmd": cmd, "reply": r}));
    }
    refusals
}

#[tokio::test(flavor = "multi_thread")]
async fn the_payloads_of_one_agent_are_the_ones_the_apps_read() {
    let h = Host::new().await;
    h.script("omp", OMP_APPROVAL);
    h.script("claude", APPROVAL);
    let parent = h.open("claude").await;
    let mut phone = h.phone(&["read", "act", "approve"]).await;
    // A second phone only listens: a call skips the pushes that come before its reply.
    let mut listener = h.phone(&["read", "act", "approve"]).await;
    phone_ok(&mut listener, "push_wants", json!({"caps": ["chat_run"]})).await;
    let png = STANDARD.encode(include_bytes!("testdata/dot.png"));
    let picture = phone_ok(
        &mut phone,
        "chat_picture_put",
        json!({"conversation": parent, "upload": "p1", "seq": 0, "last": true, "data": png}),
    )
    .await;
    let file = phone_ok(
        &mut phone,
        "chat_file_put",
        json!({"conversation": parent, "upload": "f1", "seq": 0, "last": true, "name": "notes of today.txt",
            "data": STANDARD.encode("notes")}),
    )
    .await;
    phone_ok(
        &mut phone,
        "chat_profile",
        json!({"conversation": parent, "name": "Marina", "instructions": "Be brief.",
            "look": {"color": "blue", "eyes": "round", "hat": "none"}}),
    )
    .await;
    let text = format!("go\n@\"{}\"", file["path"].as_str().unwrap());
    phone_ok(
        &mut phone,
        "chat_send",
        json!({"conversation": parent, "client_id": "m1", "text": text,
            "images": [{"mime": "image/png", "data": "", "hash": picture["hash"]}]}),
    )
    .await;
    let card = h.card(&parent).await;
    h.delegate(&parent, "omp", "d1").await;
    h.helper_until(&parent, "waiting").await;
    h.send(&parent, "m2", "and then?").await;
    let open = phone_ok(
        &mut phone,
        "chat_open",
        json!({"conversation": parent, "peek": true}),
    )
    .await;
    let overview = phone_ok(&mut phone, "agents_overview", json!({"chats": true})).await;
    h.ok(
        "chat_answer",
        json!({"conversation": parent, "ask": card, "answer": {"allow": true}}),
    )
    .await;
    h.done(&parent).await;

    h.script("claude", include_str!("testdata/claude-question.jsonl"));
    let asking = h.open("claude").await;
    h.send(&asking, "q1", "go").await;
    h.card(&asking).await;
    let mut since = phone_ok(&mut phone, "chat_since", json!({"conversation": parent})).await;
    let question = phone_ok(&mut phone, "chat_since", json!({"conversation": asking})).await;
    since["events"]
        .as_array_mut()
        .unwrap()
        .extend(question["events"].as_array().unwrap().iter().cloned());
    let pushes = listener.pushes(500).await;
    let mut seen = std::collections::BTreeSet::new();
    let pushes: Vec<Value> = pushes
        .into_iter()
        .filter(|p| seen.insert(format!("{} {}", p["ev"], p["event"]["type"])))
        .collect();
    let refusals = refusals(&mut phone, &parent).await;

    let phone_dir = "apps/mobile/test/fixtures";
    let desktop_dir = "apps/desktop/src/lib/__fixtures__";
    let both = |name: &str| {
        [
            format!("{phone_dir}/{}.json", name.replace('-', "_")),
            format!("{desktop_dir}/{name}.json"),
        ]
    };
    for (name, real) in [
        ("agents-overview-chats", &overview),
        ("chat-open", &open),
        ("chat-since", &since),
        ("chat-pushes", &json!(pushes)),
        ("chat-file-put", &file),
        ("chat-refusals", &json!(refusals)),
    ] {
        let [a, b] = both(name);
        fixture(&[&a, &b], real);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_that_is_away_is_told_a_chat_needs_it_and_finished() {
    let h = Host::new().await;
    h.script("claude", APPROVAL);
    h.ok(
        "push_register",
        json!({"token": "t", "platform": "fcm", "grant": "g"}),
    )
    .await;
    let chat = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    let card = h.card(&chat).await;
    h.ok(
        "chat_answer",
        json!({"conversation": chat, "ask": card, "answer": {"allow": true}}),
    )
    .await;
    h.done(&chat).await;
    let pane = format!("chat:{chat}");
    let mine: Vec<String> = PUSHED
        .lock()
        .iter()
        .filter(|(_, p)| *p == pane)
        .map(|(k, _)| k.clone())
        .collect();
    assert_eq!(mine, ["agent_needs_you", "agent_done"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_opens_a_chat_by_ids_and_a_helper_gets_a_worktree_of_its_own() {
    let h = Host::new().await;
    let (project, worktree, path) = project_with_worktree(&h.path("hostd"), &h.path("repo")).await;
    let mut phone = h.phone(&["read", "act"]).await;
    for (worktree, folder) in [(None, h.path("repo")), (Some(&worktree), path)] {
        let v = phone_ok(
            &mut phone,
            "chat_open",
            json!({"agent": "claude", "project": project, "worktree": worktree}),
        )
        .await;
        let cwd = Path::new(v["cwd"].as_str().unwrap())
            .canonicalize()
            .unwrap();
        assert_eq!(cwd, folder.canonicalize().unwrap());
    }
    let args = json!({"agent": "claude", "project": project, "worktree": "../.."});
    assert_eq!(
        phone_code(&mut phone, "chat_open", args).await,
        "chat.bad_folder"
    );

    h.script("claude", &hangs());
    let parent = h
        .ok("chat_open", json!({"agent": "claude", "project": project}))
        .await["conversation"]
        .clone();
    h.ok("chat_trust", json!({"dir": h.path("repo")})).await;
    let made = h
        .ok(
            "chat_delegate",
            json!({"conversation": parent, "agent": "claude", "task": "go", "client_id": "w1", "worktree": true}),
        )
        .await;
    let view = h
        .ok(
            "chat_open",
            json!({"conversation": made["conversation"], "peek": true}),
        )
        .await;
    let cwd = view["cwd"].as_str().unwrap();
    assert!(cwd.contains("wts") && !cwd.ends_with("task"), "{cwd}");
}

// A chat whose session a terminal holds is one row.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_a_terminal_holds_is_one_row() {
    let h = Host::new().await;
    let chat = h.open("claude").await;
    h.send(&chat, "m1", "go").await;
    h.done(&chat).await;
    let view = h
        .ok("chat_open", json!({"conversation": chat, "peek": true}))
        .await;
    let pty = h.ok(
        "pty_create",
        json!({"cwd": h.path("work"), "argv": ["sh", "-c", "sleep 60"], "scope": {"pane_key": "p-one"}}),
    )
    .await["pty"]
    .clone();
    let dir = h.path("hostd");
    let body = json!({"agent": "claude", "pane_key": "p-one",
        "payload": {"event": "session_start", "session_id": view["session_id"], "cwd": h.path("work")}});
    tokio::task::spawn_blocking(move || {
        crate::mobile::tests::post_hook(&dir, "/hook/claude", body)
    })
    .await
    .unwrap();
    for _ in 0..200 {
        let rows = h.overview().await;
        if rows.iter().any(|r| r["kind"] == "terminal") {
            assert_eq!(rows.len(), 1, "{rows:#?}");
            assert_eq!(rows[0]["conversation"], chat.as_str());
            assert_eq!(rows[0]["id"], "p-one");
            h.ok("pty_kill", json!({"pty": pty})).await;
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no terminal row: {:#?}", h.overview().await);
}
