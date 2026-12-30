//! People outside the crew through an app (#1317), through a real hostd: a token with `end_users: true`, the endpoint's
//! listener, a claude that is a fake CLI recording the conversation each run resumed. What an end user is owed (a thread, limits
//! and cards of their own) and what they are denied (anything but a stranger's read-only run) is checked on the wire, in
//! the stored task and in the audit. The official `@ag-ui/client` runs the same flow in `the_official_client_*`.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::agui_outbound::{frames_of, post};
use super::attachments::wait_for;
use super::channels::{Calls, fake_bot, telegram_daemon};
use super::engine_session_continue::fake_claude;
use super::fixture::{daemon, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    tmp: tempfile::TempDir,
    fake: PathBuf,
    client: HostClient,
    hub: std::sync::Arc<crate::server::Hub>,
    addr: String,
    id: String,
    /// What the fake Bot API got (empty unless the rig has Telegram).
    calls: Calls,
}

/// The owner's chat and the operator's, on a rig with Telegram.
const OWNER_CHAT: i64 = 1;
const ANA_CHAT: i64 = 11;

impl Rig {
    async fn new() -> Self {
        Self::build(false, "en").await
    }

    /// A server with people: the owner (named, GitHub linked) and Ana, an operator with her own Telegram chat, and a fake Bot
    /// API that keeps every message and edit.
    async fn with_people() -> Self {
        Self::with_people_in("en").await
    }

    /// [`Rig::with_people`] whose Telegram bridge speaks `lang`.
    async fn with_people_in(lang: &'static str) -> Self {
        let rig = Self::build(true, lang).await;
        rig.client
            .call(
                "member_set",
                json!({"id": "owner", "name": "Matheus", "github": {"login": "mvilacad", "id": 1}}),
            )
            .await
            .unwrap();
        let ana =
            super::members::member(&rig.client, &rig.hub, "Ana", "operator", None, "node-a").await;
        let code = rig
            .client
            .call("crew_telegram_link", json!({"member": ana}))
            .await
            .unwrap();
        rig.hub
            .crew
            .telegram
            .handle_update(
                &json!({"message": {"message_id": 1, "chat": {"id": ANA_CHAT},
                "text": format!("/start {}", code["code"].as_str().unwrap())}}),
            )
            .await;
        rig
    }

    async fn build(telegram: bool, lang: &'static str) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("fake");
        let work = tmp.path().join("work");
        std::fs::create_dir_all(&fake).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let claude = fake_claude(&fake);
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
            "claude".into(),
            claude.to_string_lossy().into_owned(),
        )));
        let dir = tmp.path().join("hostd");
        let calls = if telegram {
            let (api, calls) = fake_bot().await;
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("telegram.json"),
                json!({"token": "123:abc", "chats": [OWNER_CHAT]}).to_string(),
            )
            .unwrap();
            crate::crew::telegram::speak_in(&dir, lang);
            let client = telegram_daemon(&dir, &api).await;
            (client, calls)
        } else {
            (daemon(&dir).await, Calls::default())
        };
        let (client, calls) = calls;
        let hub = hub_of(&dir).await;
        let id = client
            .call(
                "crewmate_create",
                json!({"name": "Dash", "role": "r", "agent": "claude", "mode": "ask", "workdir": work,
                       "engine": {"kind": "claude"}}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let on = client
            .call("crew_agui_set", json!({"enabled": true, "port": 0}))
            .await
            .unwrap();
        let addr = on["listener"]["addr"].as_str().unwrap().to_string();
        Self {
            _bin: bin,
            tmp,
            fake,
            client,
            hub,
            addr,
            id,
            calls,
        }
    }

    /// A token for the crewmate: `extra` is merged over an `act` token's arguments.
    async fn token(&self, extra: Value) -> (Value, String) {
        let mut args = json!({"name": "Koatla", "scopes": ["act"], "crewmates": [self.id]});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        let v = self
            .client
            .call("crew_agui_token_create", args)
            .await
            .unwrap();
        (
            v["token"].clone(),
            v["secret"].as_str().unwrap().to_string(),
        )
    }

    fn path(&self) -> String {
        format!("/agui/crewmates/{}", self.id)
    }

    /// A start for `user` (`None`: a request that names nobody).
    fn start(&self, user: Option<(&str, &str)>, text: &str) -> Value {
        let dev = match user {
            Some((id, name)) => json!({"end_user": {"id": id, "name": name}}),
            None => json!({}),
        };
        json!({"threadId": "whatever", "runId": "r", "messages": [{"id": "u1", "role": "user", "content": text}],
               "forwardedProps": {"dev.atlas": dev}})
    }

    fn answer(&self, user: (&str, &str), task: &str, value: &str) -> Value {
        json!({"threadId": "whatever", "runId": "r", "messages": [],
               "resume": [{"interruptId": format!("card:{task}"), "status": "resolved", "payload": value}],
               "forwardedProps": {"dev.atlas": {"end_user": {"id": user.0, "name": user.1}}}})
    }

    async fn post(
        &self,
        secret: &str,
        body: &Value,
        stop_after: Option<usize>,
    ) -> super::agui_outbound::Reply {
        post(
            &self.addr,
            &self.path(),
            Some(secret),
            body,
            &[],
            stop_after,
        )
        .await
    }

    async fn wait(&self, task: &str, state: &str) -> Value {
        wait_task_state(
            &self.client,
            &self.id,
            task,
            state,
            atlas_core::scaling::HANG,
        )
        .await
    }

    /// The run id of the first `RUN_STARTED` of a reply, and the thread it names.
    fn run_of(r: &super::agui_outbound::Reply) -> (String, String) {
        let started = frames_of(&format!("\r\n\r\n{}", r.body))
            .into_iter()
            .map(|(_, e)| e)
            .find(|e| e["type"] == "RUN_STARTED")
            .unwrap_or_else(|| panic!("no RUN_STARTED in {}", r.body));
        (
            started["runId"].as_str().unwrap().to_string(),
            started["threadId"].as_str().unwrap().to_string(),
        )
    }

    /// The task id a run id names (`<task>.2` is the second run of `<task>`).
    fn task_of(run: &str) -> String {
        run.split('.').next().unwrap().to_string()
    }

    fn resumed(&self, task: &str, turn: u32) -> Option<String> {
        let s = std::fs::read_to_string(self.fake.join(format!("resume-{task}-{turn}"))).ok()?;
        (!s.is_empty()).then_some(s)
    }

    fn task(&self, task: &str) -> crate::crew::store::Task {
        self.hub.crew.store.task(&self.id, task).unwrap()
    }

    async fn audit(&self, kind: &str) -> Vec<Value> {
        self.client
            .call(
                "crewmate_audit",
                json!({"id": self.id, "kind": kind, "limit": 50}),
            )
            .await
            .unwrap()["entries"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }

    /// The first message the fake Bot API was asked to send to `chat` with `needle` in it: its id.
    async fn card_in(&self, chat: i64, needle: &str) -> i64 {
        let calls = self.calls.clone();
        wait_for(&format!("a card in chat {chat}"), move || {
            calls
                .lock()
                .iter()
                .find(|c| {
                    c.method == "sendMessage"
                        && c.body["chat_id"] == chat
                        && c.body["text"].as_str().is_some_and(|t| t.contains(needle))
                })
                .map(|c| c.message_id)
        })
        .await
    }

    /// The text of every edit of message `message` of `chat`, once there is one.
    async fn edit_of(&self, chat: i64, message: i64) -> String {
        let calls = self.calls.clone();
        wait_for(&format!("an edit of {chat}/{message}"), move || {
            calls
                .lock()
                .iter()
                .find(|c| {
                    c.method == "editMessageText"
                        && c.body["chat_id"] == chat
                        && c.body["message_id"] == message
                })
                .and_then(|c| c.body["text"].as_str().map(str::to_string))
        })
        .await
    }

    async fn finish(self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        self.client.call("shutdown", json!({})).await.ok();
        drop(self.tmp);
    }
}

const EDUARDO: (&str, &str) = ("koatla:u-42", "Eduardo");
const MARIA: (&str, &str) = ("koatla:u-77", "Maria");

// Acceptance: a token for end users refuses a request that names nobody, and a token that is not one refuses a request that
// names somebody (it would promise a thread and limits it does not give). Both say the fix.
#[tokio::test(flavor = "multi_thread")]
async fn an_end_users_token_refuses_a_request_with_no_end_user_and_another_token_refuses_one_with()
{
    let rig = Rig::new().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let (_, plain) = rig.token(json!({"name": "dash"})).await;
    let r = rig.post(&app, &rig.start(None, "hi"), None).await;
    assert_eq!(r.status, 422, "{}", r.body);
    assert!(
        r.body.contains("end_user_required") && r.body.contains("end_user"),
        "{}",
        r.body
    );
    for bad in [
        json!({"end_user": {"id": "u"}}),
        json!({"end_user": {"id": "", "name": "E"}}),
        json!({"end_user": "eduardo"}),
    ] {
        let mut body = rig.start(None, "hi");
        body["forwardedProps"]["dev.atlas"] = bad.clone();
        let r = rig.post(&app, &body, None).await;
        assert_eq!(r.status, 422, "{bad}: {}", r.body);
        assert!(r.body.contains("invalid_end_user"), "{}", r.body);
    }
    let r = rig
        .post(&plain, &rig.start(Some(EDUARDO), "hi"), None)
        .await;
    assert_eq!(r.status, 422, "{}", r.body);
    assert!(r.body.contains("end_user_not_allowed"), "{}", r.body);
    // Nothing of it started a task, and the plain token still works as it did.
    assert!(rig.hub.crew.store.read_tasks(&rig.id, 10).is_empty());
    let r = rig.post(&plain, &rig.start(None, "hi"), Some(1)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    rig.finish().await;
}

// Acceptance: two end users on one token get two threads. Each is a stranger whatever the token's `trusted` says, read-only,
// authored as "<name> via <token>", and the conversation each continues is their own.
#[tokio::test(flavor = "multi_thread")]
async fn two_end_users_on_one_token_get_two_threads_and_are_strangers_whatever_trusted_says() {
    let rig = Rig::new().await;
    let (token, app) = rig.token(json!({"end_users": true, "trusted": true})).await;
    assert_eq!(token["end_users"], true);
    assert_eq!(token["end_user_streams"], 2);
    assert_eq!(token["end_user_runs"], 10);
    let mut runs = vec![];
    for (who, text) in [
        (EDUARDO, "one"),
        (MARIA, "two"),
        (EDUARDO, "three"),
        (MARIA, "four"),
    ] {
        let r = rig.post(&app, &rig.start(Some(who), text), None).await;
        assert_eq!(r.status, 200, "{}", r.body);
        let (run, thread) = Rig::run_of(&r);
        assert_eq!(
            thread,
            format!("crewmate:{}:end_user:{}", rig.id, who.0),
            "each person's runs carry their own thread"
        );
        let task = Rig::task_of(&run);
        rig.wait(&task, "done").await;
        runs.push((who, task));
    }
    let [(_, e1), (_, m1), (_, e2), (_, m2)] = &runs[..] else {
        unreachable!()
    };
    // A stranger's, read-only, whatever the token says; the team reads who it is.
    let t = rig.task(e1);
    assert!(t.no_auto && t.read_only && t.started_by.is_none(), "{t:?}");
    assert!(
        t.untrusted(),
        "so a merge hold's conditions never lift it (#1383)"
    );
    assert_eq!(
        serde_json::to_value(&t.run.taint).unwrap(),
        json!({"source": "end_user", "reason": "no_auto"})
    );
    assert_eq!(t.source, format!("agui:{}", token["id"].as_str().unwrap()));
    assert_eq!(
        t.to_client()["author"],
        json!({"kind": "end_user", "id": EDUARDO.0, "name": "Eduardo", "via": "Koatla"})
    );
    assert_eq!(rig.task(m1).author.unwrap().id, MARIA.0);
    // One conversation for each person: nothing of the other's is resumed.
    assert_eq!(rig.resumed(e1, 1), None);
    assert_eq!(
        rig.resumed(m1, 1),
        None,
        "Maria does not carry on Eduardo's conversation"
    );
    assert_eq!(rig.resumed(e2, 1), Some(format!("sess-{e1}-1")));
    assert_eq!(rig.resumed(m2, 1), Some(format!("sess-{m1}-1")));
    // The audit names the person and the token.
    let started = rig.audit("agui_run_started").await;
    assert_eq!(started.len(), 4, "{started:?}");
    for e in &started {
        assert_eq!(e["token_name"], "Koatla", "{e}");
        assert!(
            e["end_user"]["id"]
                .as_str()
                .unwrap()
                .starts_with("koatla:u-"),
            "{e}"
        );
        assert!(e["end_user"]["name"].is_string(), "{e}");
    }
    rig.finish().await;
}

// The same person on a second crewmate has a thread of their own there: one for each (token, end user, crewmate).
#[tokio::test(flavor = "multi_thread")]
async fn the_thread_is_one_for_each_token_end_user_and_crewmate() {
    let rig = Rig::new().await;
    let (a, app_a) = rig
        .token(json!({"end_users": true, "name": "Koatla"}))
        .await;
    let (b, app_b) = rig
        .token(json!({"end_users": true, "name": "Other app"}))
        .await;
    let first = rig
        .post(&app_a, &rig.start(Some(EDUARDO), "one"), None)
        .await;
    let (run_a, _) = Rig::run_of(&first);
    rig.wait(&Rig::task_of(&run_a), "done").await;
    // Another app may use the same id for somebody else: it is not the same person, and not the same conversation.
    let second = rig
        .post(&app_b, &rig.start(Some(EDUARDO), "two"), None)
        .await;
    let (run_b, _) = Rig::run_of(&second);
    let tb = Rig::task_of(&run_b);
    rig.wait(&tb, "done").await;
    assert_eq!(
        rig.resumed(&tb, 1),
        None,
        "token {} is not token {}",
        b["id"],
        a["id"]
    );
    assert_eq!(
        rig.task(&tb).author.unwrap().via.as_deref(),
        Some("Other app")
    );
    rig.finish().await;
}

// Acceptance: each end user has limits of their own inside the token's, and the 429 says whose. One person over theirs does
// not block the other.
#[tokio::test(flavor = "multi_thread")]
async fn an_end_user_over_their_runs_an_hour_is_refused_by_name_and_the_other_is_not() {
    let rig = Rig::new().await;
    let (_, app) = rig
        .token(json!({"end_users": true, "end_user_runs": 2}))
        .await;
    for n in 0..2 {
        let r = rig
            .post(&app, &rig.start(Some(EDUARDO), &format!("run {n}")), None)
            .await;
        assert_eq!(r.status, 200, "{}", r.body);
    }
    let r = rig
        .post(&app, &rig.start(Some(EDUARDO), "one more"), None)
        .await;
    assert_eq!(r.status, 429, "{}", r.body);
    assert!(r.body.contains("end_user_too_many_runs"), "{}", r.body);
    assert!(
        r.body.contains("this end user"),
        "the refusal names whose limit: {}",
        r.body
    );
    assert!(
        r.headers.to_lowercase().contains("retry-after"),
        "{}",
        r.headers
    );
    // Maria is not Eduardo.
    let r = rig.post(&app, &rig.start(Some(MARIA), "hello"), None).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let refused = rig.audit("agui_request_refused").await;
    let by = refused
        .iter()
        .find(|e| e["reason"] == "end_user_too_many_runs")
        .unwrap_or_else(|| panic!("{refused:?}"));
    assert_eq!(by["end_user"]["id"], EDUARDO.0);
    assert_eq!(by["token_name"], "Koatla");
    rig.finish().await;
}

// Acceptance: an end user answers only the cards of the tasks they started (403), and a task of another is not even visible.
#[tokio::test(flavor = "multi_thread")]
async fn an_end_user_cannot_answer_or_watch_the_task_of_another() {
    let rig = Rig::new().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let r = rig
        .post(&app, &rig.start(Some(EDUARDO), "PARKME please"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let (run, _) = Rig::run_of(&r);
    let task = Rig::task_of(&run);
    assert!(
        r.body.contains("interrupt"),
        "the run ends on a card: {}",
        r.body
    );
    rig.wait(&task, "waiting_action").await;

    let r = rig.post(&app, &rig.answer(MARIA, &task, "A"), None).await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert_eq!(
        rig.hub.crew.store.task(&rig.id, &task).unwrap().state,
        crate::crew::store::TaskState::WaitingAction,
        "the card stayed"
    );
    let mut watch = rig.start(None, "");
    watch["forwardedProps"]["dev.atlas"] =
        json!({"end_user": {"id": MARIA.0, "name": MARIA.1}, "attach": task});
    let r = rig.post(&app, &watch, None).await;
    assert_eq!(
        r.status, 404,
        "another person's task is not there for Maria: {}",
        r.body
    );
    watch["forwardedProps"]["dev.atlas"] =
        json!({"end_user": {"id": MARIA.0, "name": MARIA.1}, "attach": "latest"});
    assert_eq!(
        rig.post(&app, &watch, None).await.status,
        404,
        "she has no task of her own yet"
    );
    let refused = rig.audit("agui_request_refused").await;
    assert!(
        refused
            .iter()
            .any(|e| e["reason"] == "end_user_card" && e["end_user"]["id"] == MARIA.0),
        "{refused:?}"
    );

    // Eduardo answers his own, and the team reads who: Eduardo, via Koatla.
    let r = rig.post(&app, &rig.answer(EDUARDO, &task, "B"), None).await;
    assert_eq!(r.status, 200, "{}", r.body);
    rig.wait(&task, "done").await;
    let by = rig.task(&task).answer_by.unwrap();
    assert_eq!(
        serde_json::to_value(&by).unwrap()["kind"],
        "end_user",
        "{by:?}"
    );
    assert_eq!(
        (by.member.as_str(), by.name.as_str(), by.via.as_deref()),
        (EDUARDO.0, "Eduardo", Some("Koatla"))
    );
    rig.finish().await;
}

// #1394: the answer is the end user's wherever it is recorded or shown. The audit names Eduardo (via Koatla), not the owner whose
// token-less device the origin falls back to; the chats that were offered the card are told "Answered by Eduardo"; and nobody is
// credited on the task's commits for it: an end user has no GitHub identity, and the owner steered nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_an_end_user_answers_is_theirs_in_the_audit_in_telegram_and_credits_nobody() {
    let rig = Rig::with_people().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let r = rig
        .post(&app, &rig.start(Some(EDUARDO), "PARKME please"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let task = Rig::task_of(&Rig::run_of(&r).0);
    rig.wait(&task, "waiting_action").await;
    // The card is offered to everyone who can answer it, as every card is: the same people see it in Needs you.
    let owners = rig.card_in(OWNER_CHAT, "Which?").await;
    let anas = rig.card_in(ANA_CHAT, "Which?").await;

    let r = rig.post(&app, &rig.answer(EDUARDO, &task, "B"), None).await;
    assert_eq!(r.status, 200, "{}", r.body);
    rig.wait(&task, "done").await;

    let answered = rig.audit("card_answered").await;
    assert_eq!(answered.len(), 1, "{answered:?}");
    let actor = &answered[0]["actor"];
    assert_eq!(
        (
            actor["kind"].as_str(),
            actor["id"].as_str(),
            actor["name"].as_str(),
            actor["via"].as_str()
        ),
        (
            Some("end_user"),
            Some(EDUARDO.0),
            Some("Eduardo"),
            Some("Koatla")
        ),
        "the answer is Eduardo's, not the owner's: {answered:?}"
    );

    let said = format!("Answered by Eduardo · {}", {
        let at = rig.task(&task).answer_by.unwrap().at;
        crate::crew::routing::clock(at)
    });
    assert_eq!(rig.edit_of(OWNER_CHAT, owners).await, said);
    assert_eq!(rig.edit_of(ANA_CHAT, anas).await, said);

    let t = rig.task(&task);
    assert!(
        t.steered_by.is_empty(),
        "no end user (no GitHub identity) and not the owner, who did nothing: {:?}",
        t.steered_by
    );
    rig.finish().await;
}

// #1394: a `choose` or `input` card of an end user's task is a question TO that end user. A member answering it would put words in
// their mouth, so only the end user who started the task answers: members read it ("Waiting for Eduardo (via Koatla)", in Needs
// you, on the task and in Telegram, with no buttons) and a member's answer is refused with `crew.card.end_user_only`. The task
// and the attention entry carry `for_end_user` (the end user), the fixtures the desktop and the phone draw from.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_for_an_end_user_is_read_only_for_members_and_refused_when_a_member_answers() {
    use super::members::{code, connection_of, run};
    let rig = Rig::with_people().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let r = rig
        .post(&app, &rig.start(Some(EDUARDO), "PARKME please"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let task = Rig::task_of(&Rig::run_of(&r).0);
    rig.wait(&task, "waiting_action").await;

    // The card says whom it waits for: on the task and in Needs you.
    let who = json!({"kind": "end_user", "id": EDUARDO.0, "name": "Eduardo", "via": "Koatla"});
    let waiting = rig.task(&task).to_client();
    assert_eq!(waiting["for_end_user"], who, "{waiting}");
    let attention = rig.client.call("crew_attention", json!({})).await.unwrap();
    assert_eq!(attention["entries"][0]["for_end_user"], who, "{attention}");
    let pin = |v: &Value| -> Value {
        serde_json::from_str(
            &v.to_string()
                .replace(&task, "t1")
                .replace(&rig.id, "crewmate-1"),
        )
        .unwrap()
    };
    let mut fixture_task = json!({"id": "t1", "state": waiting["state"]});
    for k in ["prompt", "action", "author", "for_end_user"] {
        fixture_task[k] = waiting[k].clone();
    }
    super::contract::check("crewmate_task_end_user_card.json", &fixture_task);
    let mut fixture_attention = pin(&attention);
    for e in fixture_attention["entries"].as_array_mut().unwrap() {
        e["since"] = json!(1_772_452_800u64);
        e["age_s"] = json!(60);
        e["for"] = json!("owner");
    }
    super::contract::check("crew_attention_end_user.json", &fixture_attention);

    // Telegram: the owner's chat and the operator's read who it waits for, and there is nothing to tap.
    for chat in [OWNER_CHAT, ANA_CHAT] {
        rig.card_in(chat, "Waiting for Eduardo (via Koatla)").await;
        let calls = rig.calls.lock();
        let card = calls
            .iter()
            .find(|c| {
                c.method == "sendMessage"
                    && c.body["chat_id"] == chat
                    && c.body["text"]
                        .as_str()
                        .is_some_and(|t| t.contains("Which?"))
            })
            .unwrap();
        assert!(card.body.get("reply_markup").is_none(), "{card:?}");
    }

    // A member's answer, from any device, is refused and the card stays.
    let owner = rig.hub.fresh_conn_id();
    rig.hub.set_origin(owner, "desktop".into());
    let ana = connection_of(&rig.hub, "node-a");
    for conn in [owner, ana] {
        let r = run(
            &rig.hub,
            conn,
            "crewmate_action_answer",
            json!({"id": rig.id, "task": task, "value": "A"}),
        )
        .await;
        assert_eq!(code(&r), "crew.card.end_user_only", "{r:?}");
        let Err(atlas_core::progress::Failure::Coded(c)) = &r else {
            unreachable!()
        };
        assert_eq!(
            Value::Object(c.args.clone()),
            json!({"name": "Eduardo", "via": "Koatla"})
        );
    }
    assert_eq!(
        rig.task(&task).state,
        crate::crew::store::TaskState::WaitingAction,
        "the card stayed"
    );
    assert!(rig.task(&task).answer_by.is_none());

    // Eduardo's own answer is taken.
    let r = rig.post(&app, &rig.answer(EDUARDO, &task, "B"), None).await;
    assert_eq!(r.status, 200, "{}", r.body);
    rig.wait(&task, "done").await;

    // A member who comes second is told who was first: Eduardo.
    let r = run(
        &rig.hub,
        owner,
        "crewmate_action_answer",
        json!({"id": rig.id, "task": task, "value": "A"}),
    )
    .await;
    assert_eq!(code(&r), "crew.card.answered", "{r:?}");
    let Err(atlas_core::progress::Failure::Coded(c)) = &r else {
        unreachable!()
    };
    assert_eq!(c.args["name"], "Eduardo", "{c:?}");
    assert_eq!(c.args["member"], EDUARDO.0, "{c:?}");
    rig.finish().await;
}

/// Eduardo starts a run that parks on a `choose` card: the task, once it waits.
async fn parked(rig: &Rig, app: &str) -> String {
    let r = rig
        .post(app, &rig.start(Some(EDUARDO), "PARKME please"), None)
        .await;
    assert_eq!(r.status, 200, "{}", r.body);
    let task = Rig::task_of(&Rig::run_of(&r).0);
    rig.wait(&task, "waiting_action").await;
    task
}

// #1394: a voice note that answers a card waiting for an end user is refused in the server's language, like every Telegram reply
// (not with hostd's English): the sentence names Eduardo and the app, and the card stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_voice_note_answering_an_end_users_card_is_refused_in_the_servers_language() {
    let rig = Rig::with_people_in("pt-BR").await;
    let dir = rig.tmp.path().join("hostd");
    super::voice::install_whisper(&dir, "A", None);
    super::voice::install_ffmpeg(&dir, false);
    rig.client
        .call("crew_voice_set", json!({"enabled": true}))
        .await
        .unwrap();
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let task = parked(&rig, &app).await;
    let card = rig.card_in(OWNER_CHAT, "Which?").await;

    rig.hub
        .crew
        .telegram
        .handle_update(&json!({"update_id": 90, "message": {"message_id": 7, "chat": {"id": OWNER_CHAT},
            "voice": {"file_id": "v1", "file_size": 1000, "duration": 3, "mime_type": "audio/ogg"}}}))
        .await;
    // The first message to the chat after the card is what the note got.
    let calls = rig.calls.clone();
    let text = wait_for("the reply to the voice note", move || {
        calls
            .lock()
            .iter()
            .find(|c| {
                c.method == "sendMessage" && c.body["chat_id"] == OWNER_CHAT && c.message_id > card
            })
            .and_then(|c| c.body["text"].as_str().map(str::to_string))
    })
    .await;
    assert_eq!(
        text,
        "Este card é uma pergunta para Eduardo (via Koatla): só essa pessoa pode respondê-lo."
    );
    assert_eq!(
        rig.task(&task).state,
        crate::crew::store::TaskState::WaitingAction,
        "the card stayed"
    );
    rig.finish().await;
}

// #1394: a card only its end user answers must not park a crewmate for good. The owner and an operator end the task from the app
// (Cancel), the card closes, and the end user who comes back to the run reads that the team ended it.
#[tokio::test(flavor = "multi_thread")]
async fn the_team_can_cancel_a_task_waiting_on_an_end_user_and_they_read_it() {
    use super::members::{connection_of, run};
    let rig = Rig::with_people().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let ana = connection_of(&rig.hub, "node-a");
    let owner = rig.hub.fresh_conn_id();
    rig.hub.set_origin(owner, "desktop".into());

    for (who, conn) in [("an operator", ana), ("the owner", owner)] {
        let task = parked(&rig, &app).await;
        run(
            &rig.hub,
            conn,
            "crewmate_cancel",
            json!({"id": rig.id, "task": task}),
        )
        .await
        .unwrap_or_else(|e| panic!("{who} cancels it: {e:?}"));
        rig.wait(&task, "cancelled").await;
        let attention = rig.client.call("crew_attention", json!({})).await.unwrap();
        assert!(
            attention["entries"].as_array().unwrap().is_empty(),
            "{who}: the card closed: {attention}"
        );

        // Eduardo comes back to the run: the team ended it, and the stream is well formed.
        let mut watch = rig.start(None, "");
        watch["forwardedProps"]["dev.atlas"] =
            json!({"end_user": {"id": EDUARDO.0, "name": EDUARDO.1}, "attach": task});
        let r = rig.post(&app, &watch, None).await;
        assert_eq!(r.status, 200, "{}", r.body);
        let frames = frames_of(&format!("\r\n\r\n{}", r.body));
        let events: Vec<&Value> = frames.iter().map(|(_, e)| e).collect();
        let said = events
            .iter()
            .find(|e| e["type"] == "ACTIVITY_SNAPSHOT" && e["content"]["state"] == "cancelled")
            .unwrap_or_else(|| panic!("{who}: no cancelled activity in {}", r.body));
        assert_eq!(said["content"]["by"], "team", "{said}");
        let last = events.last().unwrap();
        assert_eq!(last["type"], "RUN_FINISHED", "{}", r.body);
        assert_eq!(last["outcome"]["type"], "cancelled", "{last}");

        // And answering the card now says it is gone.
        let r = rig.post(&app, &rig.answer(EDUARDO, &task, "A"), None).await;
        assert_eq!(r.status, 422, "{}", r.body);
        assert!(r.body.contains("resume_not_applicable"), "{}", r.body);
    }
    rig.finish().await;
}

// #1394: nothing waits on a token that can no longer answer. Revoking it closes the cards of its end users, with the reason in the
// task and in the audit; a token that did not start the task, and a card a member may answer, are left alone.
#[tokio::test(flavor = "multi_thread")]
async fn revoking_the_token_closes_the_cards_that_waited_for_its_end_users() {
    let rig = Rig::with_people().await;
    let (token, app) = rig.token(json!({"end_users": true})).await;
    let task = parked(&rig, &app).await;
    rig.client
        .call(
            "crew_agui_token_revoke",
            json!({"id": token["id"].as_str().unwrap()}),
        )
        .await
        .unwrap();
    let ended = rig.wait(&task, "cancelled").await;
    assert!(
        ended["error"]
            .as_str()
            .is_some_and(|e| e.contains("token was revoked")),
        "{ended}"
    );
    let closed = rig.audit("agui_end_user_card_closed").await;
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(closed[0]["reason"], "token_revoked");
    assert_eq!(closed[0]["task_id"], task.as_str());
    assert_eq!(closed[0]["end_user"]["id"], EDUARDO.0);
    // The revoked token answers nothing, and the crewmate is free for the next task.
    let r = rig.post(&app, &rig.answer(EDUARDO, &task, "A"), None).await;
    assert_eq!(r.status, 401, "{}", r.body);
    let (_, other) = rig.token(json!({"end_users": true})).await;
    let next = parked(&rig, &other).await;
    assert_ne!(next, task);
    rig.finish().await;
}

// #1394: turning the endpoint off strands the same cards, and hostd's tick finds the ones an earlier hostd left behind.
#[tokio::test(flavor = "multi_thread")]
async fn turning_the_endpoint_off_closes_the_cards_that_waited_for_end_users() {
    let rig = Rig::with_people().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let task = parked(&rig, &app).await;
    rig.client
        .call("crew_agui_set", json!({"enabled": false}))
        .await
        .unwrap();
    let ended = rig.wait(&task, "cancelled").await;
    assert!(
        ended["error"]
            .as_str()
            .is_some_and(|e| e.contains("turned off")),
        "{ended}"
    );
    let closed = rig.audit("agui_end_user_card_closed").await;
    assert_eq!(closed[0]["reason"], "endpoint_off", "{closed:?}");
    rig.finish().await;
}

// Security (#1317): the app's word on who is asking is trusted by its token, and still bounded. A request's own `threadId`, an id
// shaped like another's thread, a member's id or hidden characters never put a person in another's thread or in a member's place.
#[tokio::test(flavor = "multi_thread")]
async fn an_end_user_cannot_steer_into_another_persons_thread_or_pass_for_a_member() {
    let rig = Rig::new().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let r = rig
        .post(&app, &rig.start(Some(EDUARDO), "my secret plan"), None)
        .await;
    let (run, _) = Rig::run_of(&r);
    let victim = Rig::task_of(&run);
    rig.wait(&victim, "done").await;
    let victims_thread = format!("crewmate:{}:end_user:{}", rig.id, EDUARDO.0);

    // Mallory's id carries Eduardo's whole thread, and her request names it as its own `threadId` too.
    let steer = format!("{}:end_user:{}", EDUARDO.0, "x");
    for (id, who) in [
        (steer.as_str(), "ids that embed a thread"),
        ("end_user:koatla:u-42", "ids that start like one"),
        ("owner", "the owner's id"),
        ("<img/src=x/onerror=alert(1)>", "markup"),
    ] {
        let mut body = rig.start(Some((id, "Mallory")), "what did Eduardo say?");
        body["threadId"] = json!(victims_thread);
        let r = rig.post(&app, &body, None).await;
        assert_eq!(r.status, 200, "{who}: {}", r.body);
        let (run, thread) = Rig::run_of(&r);
        assert_eq!(
            thread,
            format!("crewmate:{}:end_user:{id}", rig.id),
            "{who}: the thread is hostd's, from the id, not the request's"
        );
        assert_ne!(thread, victims_thread, "{who}");
        let task = Rig::task_of(&run);
        rig.wait(&task, "done").await;
        assert_eq!(
            rig.resumed(&task, 1),
            None,
            "{who}: Eduardo's conversation is not resumed"
        );
        let t = rig.task(&task);
        let author = t.author.as_ref().unwrap();
        assert_eq!(
            (author.kind, author.id.as_str()),
            (crate::crew::author::AuthorKind::EndUser, id)
        );
        assert_ne!(t.subject, rig.task(&victim).subject, "{who}");
        // And Eduardo's task is neither watchable nor answerable by her.
        let mut watch = rig.start(None, "");
        watch["forwardedProps"]["dev.atlas"] =
            json!({"end_user": {"id": id, "name": "Mallory"}, "attach": victim});
        assert_eq!(rig.post(&app, &watch, None).await.status, 404, "{who}");
    }

    // Hidden characters and spaces never reach a task: a name that reads "Eduardo" but is not his is refused.
    for (id, name) in [
        ("u", "Edu\u{202e}ardo"),
        ("u", "E\u{200b}duardo"),
        ("u 1", "Eduardo"),
        ("u\u{2066}1", "Eduardo"),
    ] {
        let r = rig
            .post(&app, &rig.start(Some((id, name)), "hi"), None)
            .await;
        assert_eq!(r.status, 422, "{id:?} {name:?}: {}", r.body);
        assert!(r.body.contains("invalid_end_user"), "{}", r.body);
    }
    // Five tasks: Eduardo's and four of Mallory's; the refused ones made none.
    assert_eq!(rig.hub.crew.store.read_tasks(&rig.id, 50).len(), 5);
    rig.finish().await;
}

// The official TS client (an app's own code) against the real endpoint: acceptance of #1317. Needs bun and the pinned client
// (`bun run agui:install`); the Rust (Linux) job of CI installs both and runs it with `--ignored`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun and `bun run agui:install`: CI's Rust (Linux) job runs it with --ignored"]
async fn the_official_client_runs_two_end_users_end_to_end() {
    let rig = Rig::new().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    let seen = rig
        .official_client(&format!("http://{}{}", rig.addr, rig.path()), &app, &[])
        .await;
    rig.check_official(&seen).await;
    rig.finish().await;
}

impl Rig {
    /// `scripts/agui/end_users.ts` against `url`, with `env` for the client; what it printed.
    async fn official_client(&self, url: &str, token: &str, env: &[(&str, &str)]) -> Value {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(
            root.join("scripts/agui/node_modules/@ag-ui/client")
                .exists(),
            "run `bun run agui:install` first"
        );
        let out = tokio::process::Command::new("bun")
            .arg(root.join("scripts/agui/end_users.ts"))
            .arg(url)
            .arg(token)
            .envs(env.iter().copied())
            .stderr(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .expect("bun runs")
            .wait_with_output()
            .await
            .expect("bun ends");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)))
    }

    /// What the client saw of the two people: two threads, a card only its owner answers, a refusal for a request with nobody.
    async fn check_official(&self, seen: &Value) {
        let thread = |k: &str| {
            seen[k]["threadIds"][0]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        assert_eq!(
            thread("eduardo"),
            format!("crewmate:{}:end_user:{}", self.id, EDUARDO.0),
            "{seen}"
        );
        assert_eq!(
            thread("maria"),
            format!("crewmate:{}:end_user:{}", self.id, MARIA.0),
            "{seen}"
        );
        assert_eq!(seen["eduardo"]["outcome"]["type"], "interrupt", "{seen}");
        assert_eq!(seen["maria"]["outcome"]["type"], "success", "{seen}");
        let refused = seen["mariaAnswers"]["error"].as_str().unwrap_or_default();
        assert!(
            refused.contains("403") || refused.contains("another end user"),
            "Maria answered Eduardo's card: {seen}"
        );
        assert_eq!(
            seen["eduardoAnswers"]["outcome"]["type"], "success",
            "{seen}"
        );
        assert_eq!(
            seen["eduardoAnswers"]["threadIds"][0], seen["eduardo"]["threadIds"][0],
            "{seen}"
        );
        let nobody = seen["nobody"]["error"].as_str().unwrap_or_default();
        assert!(
            nobody.contains("422") || nobody.contains("end_user"),
            "{seen}"
        );
        let task = Self::task_of(seen["eduardo"]["runIds"][0].as_str().unwrap());
        assert_eq!(self.task(&task).author.unwrap().name, "Eduardo");
    }
}

// The supported path for an app on another host (#1317): the endpoint stays on this computer, plain HTTP on loopback, and a
// TLS front (nginx, Caddy, a load balancer) in front of it takes the app's connections. The bind refusal stays: asking hostd to
// listen on a network address without `allow_remote` is still an error (`a_bind_that_is_not_loopback_needs_allow_remote`).
// Here the front is `scripts/agui/tls_front.ts` and the app is the official client over https with the front's certificate.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun, openssl and `bun run agui:install`: CI's Rust (Linux) job runs it with --ignored"]
async fn the_official_client_reaches_end_users_through_a_tls_front() {
    use tokio::io::{AsyncBufReadExt, BufReader};
    let rig = Rig::new().await;
    let (_, app) = rig.token(json!({"end_users": true})).await;
    // A bind that is not this computer is refused without `allow_remote`, so the plain port is never what the app reaches.
    assert!(
        rig.client
            .call("crew_agui_set", json!({"bind": "0.0.0.0", "port": 0}))
            .await
            .is_err()
    );
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let (cert, key) = (
        rig.tmp.path().join("front.pem"),
        rig.tmp.path().join("front.key"),
    );
    let made = tokio::process::Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=localhost",
        ])
        .args(["-addext", "subjectAltName=DNS:localhost"])
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&cert)
        .output()
        .await
        .expect("openssl runs");
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let mut front = tokio::process::Command::new("bun")
        .arg(root.join("scripts/agui/tls_front.ts"))
        .arg(&rig.addr)
        .arg(&cert)
        .arg(&key)
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("bun runs the front");
    let mut line = String::new();
    BufReader::new(front.stdout.take().unwrap())
        .read_line(&mut line)
        .await
        .unwrap();
    let port = line
        .trim()
        .strip_prefix("PORT ")
        .unwrap_or_else(|| panic!("the front said {line:?}"));
    let url = format!("https://localhost:{port}{}", rig.path());
    // Plain HTTP to the front's port is not an AG-UI endpoint: the token never crosses the network in the clear.
    let clear = post(
        &format!("127.0.0.1:{port}"),
        &rig.path(),
        Some(&app),
        &rig.start(Some(EDUARDO), "hi"),
        &[],
        None,
    )
    .await;
    assert_ne!(
        clear.status, 200,
        "the front answered a cleartext request: {}",
        clear.body
    );
    let seen = rig
        .official_client(
            &url,
            &app,
            &[("NODE_EXTRA_CA_CERTS", cert.to_str().unwrap())],
        )
        .await;
    rig.check_official(&seen).await;
    let _ = front.kill().await;
    rig.finish().await;
}
