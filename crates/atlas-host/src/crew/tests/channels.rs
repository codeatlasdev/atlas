//! Results and cards per person (#1315), through a real hostd: a fake Telegram Bot API that keeps every message it was sent
//! and every edit, members who link their own chat with the code the owner gives them, a fake agent, and a clock each test moves
//! by hand. A tap is delivered as Telegram would deliver it (`handle_update`), so the role, the audit and the edit of the
//! other chats are the real ones. A negative check ("nobody else was told") waits for a later message that proves the earlier one
//! would have arrived.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::attachments::wait_for;
use super::fixture::{
    Hooks, daemon, fake_agent, hub_of, lock_agent_bin, log_task, use_agent_bin, wait_task_state,
};
use super::members::{code, connection_of, member, run};
use super::prove_ui::post_hook;
use crate::HostClient;
use crate::crew::actor::{Actor, Kind};
use crate::crew::notify;
use crate::crew::store::{CrewStore, Task};
use crate::server::Hub;

/// 2026-03-02T12:00:00Z.
const NOON: u64 = 1_772_452_800;
pub(super) const OWNER_CHAT: i64 = 1;
/// What the fake Bot API serves as a photo.
pub(super) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01";

/// One call the fake Bot API got: the method, its JSON body and the id of the message it made (a send).
#[derive(Clone, Debug)]
pub(super) struct Call {
    pub(super) method: String,
    pub(super) body: Value,
    pub(super) message_id: i64,
}

pub(super) type Calls = Arc<Mutex<Vec<Call>>>;

/// A Bot API on loopback that keeps every call and answers a send with a fresh `message_id`. `getUpdates` waits: nothing arrives
/// by polling, a test hands its updates to the bridge itself.
pub(super) async fn fake_bot() -> (String, Calls) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let calls: Calls = Arc::new(Mutex::new(vec![]));
    let next = Arc::new(AtomicU64::new(100));
    let kept = calls.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = l.accept().await else {
                return;
            };
            let (kept, next) = (kept.clone(), next.clone());
            tokio::spawn(async move {
                let mut buf = vec![];
                let mut chunk = [0u8; 8192];
                let (head, mut body) = loop {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break (
                            String::from_utf8_lossy(&buf[..i]).to_string(),
                            buf[i + 4..].to_vec(),
                        );
                    }
                    if n == 0 {
                        return;
                    }
                };
                let want: usize = head
                    .to_lowercase()
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:").map(str::to_string))
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                while body.len() < want {
                    let n = s.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    body.extend_from_slice(&chunk[..n]);
                }
                let path = head
                    .lines()
                    .next()
                    .unwrap_or("")
                    .split(' ')
                    .nth(1)
                    .unwrap_or("");
                let method = path
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .split('?')
                    .next()
                    .unwrap_or("");
                // Telegram's file endpoint: what `getFile` named, one tiny png.
                if path.contains("/file/bot") {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        PNG.len()
                    );
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(PNG).await;
                    return;
                }
                if method == "getUpdates" {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    let none = br#"{"ok":true,"result":[]}"#;
                    let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", none.len());
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(none).await;
                    return;
                }
                let message_id = if method == "sendMessage" {
                    next.fetch_add(1, Ordering::SeqCst) as i64
                } else {
                    0
                };
                kept.lock().push(Call {
                    method: method.to_string(),
                    body: serde_json::from_slice(&body).unwrap_or(Value::Null),
                    message_id,
                });
                let reply = if method == "getFile" {
                    json!({"ok": true, "result": {"file_path": "photos/p.png", "file_size": PNG.len()}})
                } else {
                    json!({"ok": true, "result": {"message_id": message_id}})
                }
                .to_string();
                let _ = s
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                            reply.len()
                        )
                        .as_bytes(),
                    )
                    .await;
            });
        }
    });
    (base, calls)
}

/// A hostd in `dir` whose Telegram bridge talks to the fake Bot API at `api` (`dir/telegram.json` is already written).
pub(super) async fn telegram_daemon(dir: &std::path::Path, api: &str) -> HostClient {
    static ENV: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ENV.lock().await;
    // SAFETY: serialised by ENV; nothing else reads it between set and the daemon's start.
    unsafe { std::env::set_var("ATLAS_TELEGRAM_API", api) };
    let c = daemon(dir).await;
    unsafe { std::env::remove_var("ATLAS_TELEGRAM_API") };
    c
}

pub(super) struct Rig {
    pub(super) _bin: tokio::sync::MutexGuard<'static, ()>,
    pub(super) _tmp: tempfile::TempDir,
    pub(super) dir: PathBuf,
    pub(super) client: HostClient,
    pub(super) hub: Arc<Hub>,
    pub(super) calls: Calls,
    /// The crewmate (Pat) every test works with.
    pub(super) id: String,
    pub(super) clock: Arc<AtomicU64>,
}

impl Rig {
    /// A hostd with Telegram (the owner's chat is [`OWNER_CHAT`]) and one crewmate, in `ask` mode, whose fake `claude` runs `script`.
    pub(super) async fn new(script: String) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        use_agent_bin(&fake_agent(tmp.path(), "claude", &script));
        let (api, calls) = fake_bot().await;
        let clock = Arc::new(AtomicU64::new(NOON));
        notify::TEST_CLOCK.set(Some(clock.clone()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("telegram.json"),
            json!({"token": "123:abc", "chats": [OWNER_CHAT]}).to_string(),
        )
        .unwrap();
        crate::crew::telegram::speak_in(&dir, "en");
        let client = telegram_daemon(&dir, &api).await;
        let id = client
            .call(
                "crewmate_create",
                json!({"name": "Pat", "role": "r", "agent": "claude", "approval": "ask", "workdir": work}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _tmp: tmp,
            dir,
            client,
            hub,
            calls,
            id,
            clock,
        }
    }

    pub(super) fn set_clock(&self, unix_s: u64) {
        self.clock.store(unix_s, Ordering::SeqCst);
    }

    /// A member with a paired phone `node` and a Telegram chat `chat` linked with the code the owner asked for.
    pub(super) async fn person(&self, name: &str, role: &str, node: &str, chat: i64) -> String {
        let id = member(&self.client, &self.hub, name, role, None, node).await;
        self.link(&id, chat).await;
        id
    }

    /// The owner asks for a code for `member`, and `chat` sends it to the bot.
    pub(super) async fn link(&self, member: &str, chat: i64) {
        let code = self
            .client
            .call("crew_telegram_link", json!({"member": member}))
            .await
            .unwrap();
        assert_eq!(code["member"], member, "{code}");
        self.say(chat, &format!("/start {}", code["code"].as_str().unwrap()))
            .await;
        assert_eq!(
            self.hub.crew.telegram.member_of(chat).as_deref(),
            Some(member)
        );
    }

    pub(super) async fn say(&self, chat: i64, text: &str) {
        self.say_as(chat, 1, text).await;
    }

    /// `say` as Telegram message `message_id` (a repeat of one id is one task: the id is the command id).
    pub(super) async fn say_as(&self, chat: i64, message_id: i64, text: &str) {
        self.hub
            .crew
            .telegram
            .handle_update(
                &json!({"message": {"message_id": message_id, "chat": {"id": chat}, "text": text}}),
            )
            .await;
    }

    /// A photo (every size of it, as Telegram sends them) with an optional caption.
    pub(super) async fn photo(&self, chat: i64, message_id: i64, caption: Option<&str>) {
        let mut msg = json!({
            "message_id": message_id, "chat": {"id": chat},
            "photo": [
                {"file_id": "small", "width": 90, "height": 90},
                {"file_id": "large", "width": 1280, "height": 960},
            ],
        });
        if let Some(c) = caption {
            msg["caption"] = json!(c);
        }
        self.hub
            .crew
            .telegram
            .handle_update(&json!({ "message": msg }))
            .await;
    }

    pub(super) async fn tap(&self, chat: i64, message_id: i64, data: &str) {
        self.hub
            .crew
            .telegram
            .handle_update(&json!({"callback_query": {
                "message": {"chat": {"id": chat}, "message_id": message_id}, "data": data}}))
            .await;
    }

    /// The messages sent to `chat`, in order, but the confirmation of a link.
    pub(super) fn sent_to(&self, chat: i64) -> Vec<Call> {
        self.calls
            .lock()
            .iter()
            .filter(|c| c.method == "sendMessage" && c.body["chat_id"] == chat)
            .filter(|c| {
                !c.body["text"]
                    .as_str()
                    .unwrap_or("")
                    .starts_with("Linked to")
            })
            .cloned()
            .collect()
    }

    /// The text of every edit of message `message_id` of `chat`.
    pub(super) fn edits_of(&self, chat: i64, message_id: i64) -> Vec<String> {
        self.calls
            .lock()
            .iter()
            .filter(|c| {
                c.method == "editMessageText"
                    && c.body["chat_id"] == chat
                    && c.body["message_id"] == message_id
            })
            .map(|c| c.body["text"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// Wait for a message to `chat` with `needle` in it: the message.
    pub(super) async fn told(&self, chat: i64, needle: &str) -> Call {
        let calls = self.calls.clone();
        wait_for(
            &format!("a message to chat {chat} with {needle:?}"),
            move || {
                calls
                    .lock()
                    .iter()
                    .find(|c| {
                        c.method == "sendMessage"
                            && c.body["chat_id"] == chat
                            && c.body["text"].as_str().is_some_and(|t| t.contains(needle))
                    })
                    .cloned()
            },
        )
        .await
    }

    /// Wait for an edit of `message_id` of `chat` that contains `needle`: its text.
    pub(super) async fn edited(&self, chat: i64, message_id: i64, needle: &str) -> String {
        let calls = self.calls.clone();
        wait_for(
            &format!("an edit of {chat}/{message_id} with {needle:?}"),
            move || {
                calls
                    .lock()
                    .iter()
                    .filter(|c| {
                        c.method == "editMessageText"
                            && c.body["chat_id"] == chat
                            && c.body["message_id"] == message_id
                    })
                    .filter_map(|c| c.body["text"].as_str())
                    .find(|t| t.contains(needle))
                    .map(str::to_string)
            },
        )
        .await
    }

    /// A task of the crewmate made by whoever sits at connection `conn` (a member's phone), or the owner's when `None`.
    pub(super) async fn task(&self, conn: Option<u64>, prompt: &str) -> String {
        let args = json!({"id": self.id, "prompt": prompt, "source": "test"});
        match conn {
            Some(conn) => run(&self.hub, conn, "crewmate_task", args).await.unwrap()["task"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
            None => self.client.call("crewmate_task", args).await.unwrap()["task"]["id"]
                .as_str()
                .unwrap()
                .to_string(),
        }
    }

    pub(super) async fn done(&self, task: &str) {
        wait_task_state(
            &self.client,
            &self.id,
            task,
            "done",
            atlas_core::scaling::HANG,
        )
        .await;
    }

    /// A task of the crewmate that Ana (`creator`) made, in the log, so a call held for it is hers to answer first.
    pub(super) fn made_by(&self, task_id: &str, creator: &str) {
        let mut t = Task::new("test", "do it");
        t.id = task_id.into();
        t.creator = Some(Actor {
            kind: Kind::Person,
            id: creator.into(),
            device: None,
            name: None,
            via: None,
        });
        CrewStore::new(&self.dir).append_task(&self.id, &t).unwrap();
    }

    /// A call of `task` that waits for a person; its request id and hash, and the agent's eventual answer.
    pub(super) async fn held(
        &self,
        task: &str,
    ) -> (String, String, tokio::task::JoinHandle<Value>) {
        let (dir, id) = (self.dir.clone(), self.id.clone());
        let pane = format!("crew:{id}:{task}");
        let args = json!({"tool_name": "Bash", "tool_input": {"command": "ls"}});
        let p = pane.clone();
        let call = tokio::spawn(async move {
            let r = crate::crew::mcp::call_for_test(&dir, &id, &p, "approve", args)
                .await
                .unwrap();
            serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
        });
        let hub = self.hub.clone();
        let ev = wait_for("a held call", move || {
            hub.agents
                .pending_approvals()
                .into_iter()
                .find(|e| e["pane_key"] == pane.as_str())
        })
        .await;
        (
            ev["req"].as_str().unwrap().to_string(),
            ev["action_hash"].as_str().unwrap().to_string(),
            call,
        )
    }

    /// `kind` lines of the crewmate's audit, oldest first.
    pub(super) async fn audit(&self, kind: &str) -> Vec<Value> {
        let mut v = self
            .client
            .call(
                "crewmate_audit",
                json!({"id": self.id, "kind": kind, "limit": 100}),
            )
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .clone();
        v.reverse();
        v
    }

    pub(super) async fn policy(&self, notify: Value) {
        self.client
            .call(
                "crew_policy_set",
                json!({"scope": "crew", "rules": [], "notify": notify}),
            )
            .await
            .expect("crew_policy_set");
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        notify::TEST_CLOCK.set(None);
        crate::crew::runner::set_test_agent_bin(None);
    }
}

fn allow(req: &str, hash: &str) -> String {
    format!("a:{req}:1:{hash}")
}

fn deny(req: &str, hash: &str) -> String {
    format!("a:{req}:0:{hash}")
}

/// What an agent's reply says when it parks a task on a card.
fn choose_reply() -> String {
    "Which target?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which target?\",\"options\":[\"staging\",\"production\"]}".into()
}

// A chat is a channel of one person: the code the owner makes for Ana links the chat that sends it to Ana, the chats linked before
// there were members stay the owner's, and removing Ana unlinks hers.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_linked_with_a_members_code_is_theirs_and_the_owners_stay_the_owners() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = r.person("Ana", "operator", "node-a", 11).await;
    let owner_file: Value =
        serde_json::from_str(&std::fs::read_to_string(r.dir.join("telegram.json")).unwrap())
            .unwrap();
    assert_eq!(
        owner_file["chats"],
        json!([OWNER_CHAT]),
        "the owner's file is the owner's"
    );
    assert_eq!(r.hub.crew.telegram.chats_of("owner"), [OWNER_CHAT]);
    assert_eq!(r.hub.crew.telegram.chats_of(&ana), [11]);
    r.told(11, "as Ana").await;
    let status = r
        .client
        .call("crew_telegram_status", json!({}))
        .await
        .unwrap();
    assert_eq!(status["chats"], 2, "{status}");
    assert_eq!(
        status["by_member"],
        json!({"owner": 1, &ana: 1}),
        "{status}"
    );
    // People shows who has no channel: a member with a phone and no chat.
    let bia = member(&r.client, &r.hub, "Bia", "viewer", None, "node-b").await;
    let list = r.client.call("member_list", json!({})).await.unwrap();
    let channels = |id: &str| {
        list["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap()["channels"]
            .clone()
    };
    assert_eq!(channels(&ana), json!({"telegram": 1, "push": 0}), "{list}");
    assert_eq!(channels(&bia), json!({"telegram": 0, "push": 0}), "{list}");
    // A code for nobody is refused, and the chat of a removed member is not written to.
    let e = r
        .client
        .call("crew_telegram_link", json!({"member": "m-00000000"}))
        .await
        .unwrap_err();
    assert_eq!(super::permissions::code_of(&e), "crew.member.not_found");
    r.client
        .call("member_remove", json!({"id": ana}))
        .await
        .unwrap();
    assert!(r.hub.crew.telegram.chats_of(&ana).is_empty());
    assert!(!r.hub.crew.telegram.is_linked(11));
    r.client.call("shutdown", json!({})).await.ok();
}

// With two members and two linked chats, a task Bia made tells its result to Bia's chat and nobody else's; Cy, who follows the
// crewmate, hears it too; the owner's own task is told to the owner only.
#[tokio::test(flavor = "multi_thread")]
async fn a_result_goes_to_who_asked_and_to_who_follows_and_to_nobody_else() {
    let r = Rig::new(Hooks::new().done("shipped").script()).await;
    let _ana = r.person("Ana", "operator", "node-a", 11).await;
    let _bia = r.person("Bia", "operator", "node-b", 12).await;
    let cy = r.person("Cy", "viewer", "node-c", 13).await;
    // Cy follows the crewmate (a viewer may: it changes only who is told).
    let cy_conn = connection_of(&r.hub, "node-c");
    run(
        &r.hub,
        cy_conn,
        "member_prefs_set",
        json!({"follows": [format!("crewmate:{}", r.id)]}),
    )
    .await
    .unwrap();
    let prefs = run(&r.hub, cy_conn, "member_prefs", json!({}))
        .await
        .unwrap();
    assert_eq!(prefs["member"], cy, "{prefs}");
    assert_eq!(
        prefs["follows"],
        json!([format!("crewmate:{}", r.id)]),
        "{prefs}"
    );

    let bia_task = r
        .task(Some(connection_of(&r.hub, "node-b")), "ship it")
        .await;
    r.done(&bia_task).await;
    r.told(12, "shipped").await;
    r.told(13, "shipped").await;
    // The owner's own task: after it is told to the owner, anything wrongly sent for Bia's would have arrived already.
    let own = r.task(None, "ship it too").await;
    r.done(&own).await;
    let mine = r.told(OWNER_CHAT, "shipped").await;
    assert!(
        mine.body["text"].as_str().unwrap().contains("Pat"),
        "{mine:?}"
    );
    assert_eq!(
        r.sent_to(OWNER_CHAT).len(),
        1,
        "the owner heard only their own task"
    );
    assert!(
        r.sent_to(11)
            .iter()
            .all(|c| !c.body["text"].as_str().unwrap().contains("shipped")),
        "Ana heard Bia's result"
    );
    assert_eq!(
        r.sent_to(12)
            .iter()
            .filter(|c| c.body["text"].as_str().unwrap().contains("shipped"))
            .count(),
        1
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// An approval reaches the members whose role can answer it (not a viewer's chat), the first answer resolves it, and the chat that
// did not answer reads "Answered by Ana · 14:02" in the place of a stale card; a tap that comes second is told who was first and
// the audit has one decision.
#[tokio::test(flavor = "multi_thread")]
async fn an_approval_reaches_everyone_who_can_answer_and_the_first_answer_wins() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = r.person("Ana", "operator", "node-a", 11).await;
    let _vic = r.person("Vic", "viewer", "node-v", 13).await;
    r.made_by("t1", &ana);
    let mut events = r.client.events();
    let (req, hash, call) = r.held("t1").await;
    let owners = r.told(OWNER_CHAT, "Bash").await;
    let anas = r.told(11, "Bash").await;
    assert!(owners.body["reply_markup"].is_object(), "{owners:?}");

    r.tap(11, anas.message_id, &allow(&req, &hash)).await;
    assert_eq!(call.await.unwrap()["behavior"], "allow");
    // Every client is told who answered, so a card that stays on a desktop or a phone reads "Answered by Ana".
    let done = loop {
        let ev = tokio::time::timeout(std::time::Duration::from_secs(10), events.recv())
            .await
            .expect("an agent_approval_done event")
            .unwrap();
        if ev["ev"] == "agent_approval_done" && ev["req"] == req.as_str() {
            break ev;
        }
    };
    assert_eq!(done["decision"], "allow");
    assert_eq!(done["answered_by"]["member"], ana.as_str(), "{done}");
    assert_eq!(done["answered_by"]["name"], "Ana", "{done}");
    // From where: the tap came from Ana's Telegram chat (#1316).
    assert_eq!(done["answered_by"]["device"], "telegram", "{done}");
    assert!(
        done["answered_by"]["at"].as_u64().is_some_and(|at| at > 0),
        "{done}"
    );
    // What the desktop and the phone read (`testdata/crew/approval_done_answered_by.json`): the event as hostd sent it, with the
    // ids and the clock of this run pinned.
    let mut fixture: Value = (*done).clone();
    fixture["req"] = json!("req-1");
    fixture["pane_key"] = json!("crew:crewmate-1:task-1");
    fixture["answered_by"]["member"] = json!("m-ana");
    fixture["answered_by"]["at"] = json!(NOON);
    super::contract::check("approval_done_answered_by.json", &fixture);
    let said = r
        .edited(OWNER_CHAT, owners.message_id, "Answered by Ana · ")
        .await;
    assert_eq!(
        said,
        format!("Answered by Ana · {}", crate::crew::routing::clock(NOON))
    );
    assert!(
        r.edits_of(11, anas.message_id)
            .iter()
            .all(|t| !t.contains("Answered by")),
        "the chat that answered is told what it decided, not who answered"
    );
    // The owner's late tap changes nothing and says who was first.
    r.tap(OWNER_CHAT, owners.message_id, &deny(&req, &hash))
        .await;
    r.edited(OWNER_CHAT, owners.message_id, "Already answered by Ana · ")
        .await;
    let decided = r.audit("approval_decision").await;
    assert_eq!(decided.len(), 1, "{decided:?}");
    assert_eq!(decided[0]["decision"], "allow");
    assert_eq!(decided[0]["actor"]["id"], ana);
    assert!(
        r.sent_to(13)
            .iter()
            .all(|c| !c.body["text"].as_str().unwrap().contains("Bash")),
        "a viewer cannot answer, so is not offered the card"
    );
    r.client.call("shutdown", json!({})).await.ok();
}

// Two members tap at the same moment: one wins, the other reads who, and the audit keeps only the winner.
#[tokio::test(flavor = "multi_thread")]
async fn two_taps_at_once_leave_one_decision_and_name_the_winner_to_the_other() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = r.person("Ana", "operator", "node-a", 11).await;
    r.made_by("t1", &ana);
    let (req, hash, call) = r.held("t1").await;
    let owners = r.told(OWNER_CHAT, "Bash").await;
    let anas = r.told(11, "Bash").await;
    let (yes, no) = (allow(&req, &hash), deny(&req, &hash));
    tokio::join!(
        r.tap(11, anas.message_id, &yes),
        r.tap(OWNER_CHAT, owners.message_id, &no),
    );
    let behavior = call.await.unwrap()["behavior"]
        .as_str()
        .unwrap()
        .to_string();
    let (winner_chat, winner, loser_chat, loser_msg) = if behavior == "allow" {
        (11, ana.as_str(), OWNER_CHAT, owners.message_id)
    } else {
        (OWNER_CHAT, "owner", 11, anas.message_id)
    };
    let name = if winner == "owner" { "Owner" } else { "Ana" };
    r.edited(
        loser_chat,
        loser_msg,
        &format!("Already answered by {name} · "),
    )
    .await;
    let decided = r.audit("approval_decision").await;
    assert_eq!(
        decided.len(),
        1,
        "the audit records only the winner: {decided:?}"
    );
    assert_eq!(decided[0]["actor"]["id"], winner);
    let _ = winner_chat;
    r.client.call("shutdown", json!({})).await.ok();
}

// A card is offered to whoever can answer it, the first answer wins, the other chat reads who answered, and the owner's own later
// answer is refused with the code a client words "Answered by Ana".
#[tokio::test(flavor = "multi_thread")]
async fn a_card_is_answered_once_and_the_second_answer_is_told_who_was_first() {
    let r = Rig::new(Hooks::new().done(&choose_reply()).script()).await;
    let _ana = r.person("Ana", "operator", "node-a", 11).await;
    let task = r.task(None, "pick").await;
    wait_task_state(
        &r.client,
        &r.id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    let owners = r.told(OWNER_CHAT, "Which target?").await;
    r.told(11, "Which target?").await;

    let ana_conn = connection_of(&r.hub, "node-a");
    run(
        &r.hub,
        ana_conn,
        "crewmate_action_answer",
        json!({"id": r.id, "task": task, "value": "staging"}),
    )
    .await
    .unwrap();
    let said = r
        .edited(OWNER_CHAT, owners.message_id, "Answered by Ana · ")
        .await;
    assert!(said.starts_with("Answered by Ana"), "{said}");
    let again = r
        .client
        .call(
            "crewmate_action_answer",
            json!({"id": r.id, "task": task, "value": "production"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        super::permissions::code_of(&again),
        crate::crew::routing::ANSWERED
    );
    let c = again
        .chain()
        .find_map(|c| c.downcast_ref::<atlas_core::progress::Coded>())
        .unwrap();
    assert_eq!(c.args["name"], "Ana", "{c:?}");
    r.client.call("shutdown", json!({})).await.ok();
}

// With an escalation (1 minute, then Bia), a call goes to the person who asked for the work; a minute without an answer moves it
// to Bia, another to the owner. The audit names who was asked and who answered, and the answer edits every earlier message.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_nobody_answers_goes_to_the_next_person_and_then_the_owner() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = r.person("Ana", "operator", "node-a", 11).await;
    let bia = r.person("Bia", "operator", "node-b", 12).await;
    r.policy(json!({"escalation": {"after_min": 1, "order": [bia]}}))
        .await;
    r.made_by("t1", &ana);
    let (req, hash, call) = r.held("t1").await;
    let anas = r.told(11, "Bash").await;
    notify::sweep(&r.hub);
    assert!(
        r.sent_to(12).is_empty() && r.sent_to(OWNER_CHAT).is_empty(),
        "one person at a time"
    );

    r.set_clock(NOON + 60);
    notify::sweep(&r.hub);
    let bias = r.told(12, "Bash").await;
    assert!(r.sent_to(OWNER_CHAT).is_empty(), "the owner is last");
    r.set_clock(NOON + 120);
    notify::sweep(&r.hub);
    let owners = r.told(OWNER_CHAT, "Bash").await;

    r.tap(OWNER_CHAT, owners.message_id, &deny(&req, &hash))
        .await;
    assert_eq!(call.await.unwrap()["behavior"], "deny");
    r.edited(11, anas.message_id, "Answered by Owner · ").await;
    r.edited(12, bias.message_id, "Answered by Owner · ").await;
    let offered = r.audit("card_offered").await;
    assert_eq!(offered.len(), 1, "{offered:?}");
    assert_eq!(offered[0]["asked"], json!([ana]), "{offered:?}");
    let escalated: Vec<Value> = r.audit("card_escalated").await;
    let to: Vec<&str> = escalated
        .iter()
        .map(|e| e["to"].as_str().unwrap())
        .collect();
    assert_eq!(to, [bia.as_str(), "owner"], "{escalated:?}");
    let decided = r.audit("approval_decision").await;
    assert_eq!(decided.len(), 1);
    assert_eq!(decided[0]["actor"]["id"], "owner");
    r.client.call("shutdown", json!({})).await.ok();
}

// A member removed while a card waits for them: it moves to the next person at once, without waiting out the minutes.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_waiting_for_a_removed_member_moves_to_the_next_person() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = r.person("Ana", "operator", "node-a", 11).await;
    let bia = r.person("Bia", "operator", "node-b", 12).await;
    r.policy(json!({"escalation": {"after_min": 30, "order": [bia]}}))
        .await;
    r.made_by("t1", &ana);
    let (_req, _hash, _call) = r.held("t1").await;
    r.told(11, "Bash").await;
    assert!(r.sent_to(12).is_empty());
    r.client
        .call("member_remove", json!({"id": ana}))
        .await
        .unwrap();
    r.told(12, "Bash").await;
    let escalated = r.audit("card_escalated").await;
    assert_eq!(escalated.len(), 1, "{escalated:?}");
    assert_eq!(escalated[0]["to"], bia);
    r.client.call("shutdown", json!({})).await.ok();
}

// A server with no members is the server it was: the owner's chat gets the call and the result, nothing is offered or recorded,
// and the status says nothing about people.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_no_members_tells_the_owner_everything_as_before() {
    let r = Rig::new(Hooks::new().done("shipped").script()).await;
    r.made_by("t1", "owner");
    let (req, hash, call) = r.held("t1").await;
    let owners = r.told(OWNER_CHAT, "Bash").await;
    r.tap(OWNER_CHAT, owners.message_id, &allow(&req, &hash))
        .await;
    assert_eq!(call.await.unwrap()["behavior"], "allow");
    let task = r.task(None, "ship").await;
    r.done(&task).await;
    r.told(OWNER_CHAT, "shipped").await;
    assert!(r.audit("card_offered").await.is_empty());
    assert!(r.audit("card_escalated").await.is_empty());
    let status = r
        .client
        .call("crew_telegram_status", json!({}))
        .await
        .unwrap();
    assert_eq!(status, json!({"configured": true, "chats": 1}));
    r.client.call("shutdown", json!({})).await.ok();
}

// `ask_user {member}` asks that person (and not the others); a name nobody has is the agent's to correct, naming the people; a
// reply that mentions `@Bia` tells Bia too.
#[tokio::test(flavor = "multi_thread")]
async fn a_question_goes_to_the_person_it_names_and_a_mention_tells_that_person() {
    let r = Rig::new(Hooks::new().done("Thanks @Bia, it is merged").script()).await;
    let _ana = r.person("Ana", "operator", "node-a", 11).await;
    let bia = r.person("Bia", "operator", "node-b", 12).await;
    let task = log_task(&r.dir, &r.id, "t-ask");
    let pane = format!("crew:{}:{task}", r.id);

    let (status, body) = post_hook(
        &r.dir,
        &r.id,
        "ask",
        json!({"ask_id": "q0", "question": "Who?", "pane_key": pane, "member": "Nobody"}),
    )
    .await;
    assert!(status.contains("422"), "{status}");
    let err = body["error"].as_str().unwrap();
    assert!(
        err.contains("Ana") && err.contains("Bia"),
        "the refusal names the people: {err}"
    );

    let (dir, id, p) = (r.dir.clone(), r.id.clone(), pane.clone());
    let asked = tokio::spawn(async move {
        post_hook(
            &dir,
            &id,
            "ask",
            json!({"ask_id": "q1", "question": "Which domain?", "pane_key": p, "member": "bia"}),
        )
        .await
    });
    r.told(12, "Which domain?").await;
    // The owner is told too only when the person asked cannot be reached: Bia has a chat, so nobody else is asked.
    assert!(r.sent_to(11).is_empty() && r.sent_to(OWNER_CHAT).is_empty());
    r.client
        .call(
            "crewmate_answer",
            json!({"id": r.id, "ask_id": "q1", "text": "example.com"}),
        )
        .await
        .unwrap();
    asked.await.unwrap();

    // A reply that mentions Bia: Ana made the task, so she and Bia are told, the owner is not.
    let ana_task = r.task(Some(connection_of(&r.hub, "node-a")), "ship").await;
    r.done(&ana_task).await;
    r.told(11, "Thanks @Bia").await;
    r.told(12, "Thanks @Bia").await;
    assert!(
        r.sent_to(OWNER_CHAT).is_empty(),
        "{:?}",
        r.sent_to(OWNER_CHAT).len()
    );
    let _ = bia;
    r.client.call("shutdown", json!({})).await.ok();
}

// A member's own quiet hours hold their results while the owner's are not held; what is held arrives when the hours end. An owner
// has no personal settings (theirs are the server's), and what a member may set is checked.
#[tokio::test(flavor = "multi_thread")]
async fn a_members_quiet_hours_are_theirs_alone() {
    let r = Rig::new(Hooks::new().done("shipped").script()).await;
    let _ana = r.person("Ana", "operator", "node-a", 11).await;
    let ana_conn = connection_of(&r.hub, "node-a");
    run(
        &r.hub,
        ana_conn,
        "member_prefs_set",
        json!({"notify": {"quiet_hours": {"from": "11:00", "to": "13:00", "tz": "UTC"}}}),
    )
    .await
    .unwrap();
    let ana_task = r.task(Some(ana_conn), "ship").await;
    r.done(&ana_task).await;
    let own = r.task(None, "ship too").await;
    r.done(&own).await;
    r.told(OWNER_CHAT, "shipped").await;
    assert!(r.sent_to(11).is_empty(), "it is 12:00 for Ana: held");
    r.set_clock(NOON + 3 * 3600 / 2);
    notify::sweep(&r.hub);
    r.told(11, "shipped").await;

    // The owner's are the server's; a member sets only channels and quiet hours; a follow names a crewmate or a task.
    let owner = r
        .client
        .call("member_prefs_set", json!({"notify": null}))
        .await
        .unwrap_err();
    assert!(
        format!("{owner:#}").contains("crew_policy_set"),
        "{owner:#}"
    );
    for bad in [
        json!({"notify": {"escalation": {"after_min": 5, "order": []}}}),
        json!({"notify": {"channels": {"needs_you": []}}}),
        json!({"follows": ["everything"]}),
    ] {
        let r = run(&r.hub, ana_conn, "member_prefs_set", bad.clone()).await;
        assert_eq!(code(&r), "hostd.invalid_argument", "{bad}: {r:?}");
    }
    r.client.call("shutdown", json!({})).await.ok();
}

// A member's chat is held to their role: a viewer's chat cannot queue a task, an operator's cannot switch a crewmate to bypass,
// and both are told so.
#[tokio::test(flavor = "multi_thread")]
async fn a_members_chat_is_held_to_their_role() {
    let r = Rig::new(Hooks::new().script()).await;
    let _vic = r.person("Vic", "viewer", "node-v", 13).await;
    let _ana = r.person("Ana", "operator", "node-a", 11).await;
    r.say(13, "/task Pat do it").await;
    r.told(13, "viewer").await;
    assert!(
        r.client
            .call("crewmate_tasks", json!({"id": r.id, "limit": 5}))
            .await
            .unwrap()["tasks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    r.say(11, "/mode Pat bypass").await;
    r.told(11, "operator").await;
    r.say(11, "/mode Pat edits").await;
    r.told(11, "Accept edits mode").await;
    r.client.call("shutdown", json!({})).await.ok();
}

// Plain text to the only crewmate is a task like `/task`: a viewer's chat is refused with the role named and queues nothing, an
// operator's starts one (and the task names them).
#[tokio::test(flavor = "multi_thread")]
async fn plain_text_from_a_members_chat_is_held_to_their_role_like_task() {
    let r = Rig::new(Hooks::new().done("ok").script()).await;
    let _vic = r.person("Vic", "viewer", "node-v", 13).await;
    let ana = r.person("Ana", "operator", "node-a", 11).await;
    let tasks = || async {
        r.client
            .call("crewmate_tasks", json!({"id": r.id, "limit": 5}))
            .await
            .unwrap()["tasks"]
            .as_array()
            .unwrap()
            .clone()
    };
    r.say(13, "please look at the build").await;
    let refused = r.told(13, "viewer").await;
    assert!(
        refused.body["text"]
            .as_str()
            .unwrap()
            .contains("Ask the owner"),
        "{refused:?}"
    );
    assert!(
        tasks().await.is_empty(),
        "a viewer's plain text queued a task"
    );

    r.say(11, "please look at the build").await;
    r.told(11, "queued").await;
    let made = tasks().await;
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0]["creator"]["id"], ana, "{made:?}");
    r.client.call("shutdown", json!({})).await.ok();
}

// What the phone reads for channels per person (`crew_policy_get`, `member_list`, `member_prefs`), as hostd answers it, and the
// fixture the phone's tests read (`testdata/crew/member_channels.json`,
// `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::channels`).
#[tokio::test(flavor = "multi_thread")]
async fn the_replies_a_phone_reads_for_escalation_quiet_hours_and_follows() {
    let r = Rig::new(Hooks::new().script()).await;
    let ana = r.person("Ana", "operator", "node-a", 11).await;
    // Vic has a phone but no chat and no push token: no channel.
    let vic = member(&r.client, &r.hub, "Vic", "operator", None, "node-v").await;
    r.policy(json!({"escalation": {"after_min": 15, "order": [ana, vic]}}))
        .await;
    let conn = connection_of(&r.hub, "node-a");
    run(
        &r.hub,
        conn,
        "member_prefs_set",
        json!({"notify": {"quiet_hours": {"from": "22:00", "to": "07:00", "tz": "America/Sao_Paulo"}}, "follows": ["crewmate:c1", "task:t1"]}),
    )
    .await
    .unwrap();
    let stable = |v: Value| -> Value {
        let text = v.to_string().replace(&ana, "m-ana").replace(&vic, "m-vic");
        serde_json::from_str(&text).unwrap()
    };
    let policy = run(&r.hub, conn, "crew_policy_get", json!({"scope": "crew"}))
        .await
        .unwrap();
    // Every member may read who is on the server (#1357): a member's phone names the people of an order, and the reply is the same
    // list the owner reads, so the fixture is what the member's own call returned.
    let list = run(&r.hub, conn, "member_list", json!({})).await.unwrap();
    assert_eq!(
        list["members"].as_array().unwrap().len(),
        r.client.call("member_list", json!({})).await.unwrap()["members"]
            .as_array()
            .unwrap()
            .len()
    );
    // The ids and names are what the phone matches an order against; the times a member was added at are the machine's.
    let people: Vec<Value> = list["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| json!({"id": m["id"], "name": m["name"], "role": m["role"], "channels": m["channels"]}))
        .collect();
    let value = stable(json!({
        "escalation_policy": {"notify": policy["notify"]},
        "member_list": {"members": people},
        "member_prefs": run(&r.hub, conn, "member_prefs", json!({})).await.unwrap(),
        "owner_prefs": r.client.call("member_prefs", json!({})).await.unwrap(),
    }));
    super::contract::check("member_channels.json", &value);
    r.client.call("shutdown", json!({})).await.ok();
}
