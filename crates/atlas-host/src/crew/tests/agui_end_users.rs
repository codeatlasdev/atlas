//! People outside the crew through an app (#1317), through a real hostd: a token with `end_users: true`, the endpoint's
//! listener, a claude that is a fake CLI recording the conversation each run resumed. What an end user is owed (a thread, limits
//! and cards of their own) and what they are denied (anything but a stranger's read-only run) is checked on the wire, in
//! the stored task and in the audit. The official `@ag-ui/client` runs the same flow in `the_official_client_*`.

use std::path::PathBuf;

use serde_json::{Value, json};

use super::agui_outbound::{frames_of, post};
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
}

impl Rig {
    async fn new() -> Self {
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
        let client = daemon(&dir).await;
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
