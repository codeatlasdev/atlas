//! The outbound AG-UI endpoint (R10, #707) through a real hostd: its own listener, its tokens, the stream of a
//! crewmate's run. The client here is a raw TCP client that reads what the SSE binding puts on the wire, and every
//! stream it reads goes through the consumer's lifecycle verifier (`agui::consume`), the oracle the inbound engine uses
//! on a remote agent. The official `@ag-ui/client` is driven against the same endpoint by `agui_http_agent`.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use super::fixture::{daemon, fake_agent, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::agui::consume::{End, Stream};

/// What one request got: the status line's code, and the SSE frames of the body (id, event) when it was a stream.
pub(super) struct Reply {
    pub(super) status: u16,
    pub(super) headers: String,
    pub(super) body: String,
    #[allow(dead_code)]
    pub(super) frames: Vec<(Option<u64>, Value)>,
}

/// Send a POST and read the whole answer (the producer closes after the run's end), or until `stop_after` frames.
pub(super) async fn post(
    addr: &str,
    path: &str,
    token: Option<&str>,
    body: &Value,
    extra: &[(&str, &str)],
    stop_after: Option<usize>,
) -> Reply {
    post_with(addr, path, token, body, extra, stop_after, || {}).await
}

/// [`post`] that calls `first` once the first frame has been read: the client is subscribed by then.
async fn post_with(
    addr: &str,
    path: &str,
    token: Option<&str>,
    body: &Value,
    extra: &[(&str, &str)],
    stop_after: Option<usize>,
    first: impl FnOnce(),
) -> Reply {
    let mut first = Some(first);
    let mut s = TcpStream::connect(addr).await.unwrap();
    let body = body.to_string();
    let mut req = format!(
        "POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nAccept: text/event-stream\r\nContent-Length: {}\r\n",
        body.len()
    );
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    for (k, v) in extra {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(&body);
    s.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    let mut tmp = [0u8; 4096];
    let read = async {
        loop {
            let n = s.read(&mut tmp).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&tmp[..n]);
            if first.is_some()
                && !frames_of(&String::from_utf8_lossy(&raw)).is_empty()
                && let Some(f) = first.take()
            {
                f();
            }
            if let Some(k) = stop_after
                && frames_of(&String::from_utf8_lossy(&raw)).len() >= k
            {
                break;
            }
        }
    };
    let _ = tokio::time::timeout(atlas_core::scaling::HANG, read).await;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, rest) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    Reply {
        status,
        headers: head.to_string(),
        body: rest.to_string(),
        frames: frames_of(&text),
    }
}

pub(super) fn frames_of(text: &str) -> Vec<(Option<u64>, Value)> {
    let body = text.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    body.split("\n\n")
        .filter_map(|block| {
            let mut id = None;
            let mut data = String::new();
            for l in block.lines() {
                if let Some(v) = l.strip_prefix("id: ") {
                    id = v.parse().ok();
                } else if let Some(v) = l.strip_prefix("data: ") {
                    data.push_str(v);
                }
            }
            (!data.is_empty()).then(|| (id, serde_json::from_str(&data).unwrap()))
        })
        .collect()
}

/// The frames, read the way a consumer does: through the verifier. A stream hostd emits must pass.
fn verified(frames: &[(Option<u64>, Value)]) -> Stream {
    let mut s = Stream::new();
    for (_, e) in frames {
        s.feed(e.clone()).unwrap_or_else(|v| panic!("{v}: {e}"));
    }
    s.finish().unwrap();
    assert!(
        s.warnings.is_empty(),
        "hostd emitted something a consumer would strip: {:?}",
        s.warnings
    );
    s
}

fn types(frames: &[(Option<u64>, Value)]) -> Vec<String> {
    frames
        .iter()
        .map(|(_, e)| e["type"].as_str().unwrap().to_string())
        .collect()
}

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    tmp: tempfile::TempDir,
    client: HostClient,
    hub: std::sync::Arc<crate::server::Hub>,
    addr: String,
    id: String,
}

const CARD: &str = r#"{"type":"result","session_id":"s","result":"Which one?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which one?\",\"options\":[\"A\",\"B\"]}","is_error":false}"#;
const DONE: &str = r#"{"type":"result","session_id":"s","result":"Sent it. The key is hunter2-secret.","is_error":false,"usage":{"input_tokens":100,"output_tokens":30,"cache_read":20}}"#;

impl Rig {
    /// A hostd whose engine answers with a card the first time and `DONE` after, with the endpoint on.
    async fn new() -> Self {
        Self::with(|dir| {
            format!(
                "if [ -f '{seen}' ]; then printf '%s\\n' '{DONE}'; else touch '{seen}'; printf '%s\\n' '{CARD}'; fi",
                seen = dir.join("seen").display()
            )
        })
        .await
    }

    /// [`Self::new`] with an engine that is the claude module over a fake CLI: it reads partial messages, as the real
    /// one prints them, and says the reply as it is written.
    async fn with_claude_stream(script: impl FnOnce(&Path) -> String) -> Self {
        let rig = Self::with(script).await;
        let fake = rig.tmp.path().join("bin").join("engine");
        crate::crew::engine::set_test_engine_bin(None);
        crate::crew::engine::TEST_ENGINE_PROGRAM
            .set(Some(("claude".into(), fake.to_string_lossy().into())));
        rig
    }

    /// A hostd whose engine is the shell `script(dir)` makes, with the endpoint on.
    async fn with(script: impl FnOnce(&Path) -> String) -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let script = script(tmp.path());
        let fake = fake_agent(tmp.path(), "engine", &script);
        crate::crew::engine::set_test_engine_bin(Some(&fake.to_string_lossy()));
        let dir = tmp.path().join("hostd");
        let client = daemon(&dir).await;
        let hub = hub_of(&dir).await;
        let v = client
            .call(
                "crewmate_create",
                json!({"name": "Dash", "role": "r", "agent": "claude", "approval": "auto", "engine": {"kind": "claude"}}),
            )
            .await
            .unwrap();
        let id = v["id"].as_str().unwrap().to_string();
        client
            .call(
                "crewmate_secret_set",
                json!({"id": id, "key": "TOKEN", "value": "hunter2-secret"}),
            )
            .await
            .unwrap();
        let on = client
            .call("crew_agui_set", json!({"enabled": true, "port": 0}))
            .await
            .unwrap();
        let addr = on["listener"]["addr"]
            .as_str()
            .unwrap_or_else(|| panic!("{on}"))
            .to_string();
        Self {
            _bin: bin,
            tmp,
            client,
            hub,
            addr,
            id,
        }
    }

    async fn token(&self, scopes: &[&str], crewmates: &[&str], trusted: bool) -> (Value, String) {
        let v = self
            .client
            .call(
                "crew_agui_token_create",
                json!({"name": "dash", "scopes": scopes, "crewmates": crewmates, "trusted": trusted}),
            )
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

    fn input(&self, text: &str) -> Value {
        json!({"threadId": format!("crewmate:{}", self.id), "runId": "client-minted", "messages": [
            {"id": "u1", "role": "user", "content": text}], "tools": [{"name": "x", "description": "d"}],
            "state": {"a": 1}, "context": [], "forwardedProps": {}})
    }

    async fn finish(self) {
        crate::crew::engine::set_test_engine_bin(None);
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        self.client.call("shutdown", json!({})).await.ok();
        drop(self.tmp);
    }
}

// The endpoint is the owner's: off until turned on, and then it needs a token.
#[tokio::test(flavor = "multi_thread")]
async fn the_endpoint_is_off_by_default_and_every_request_needs_a_live_token_that_reaches_the_crewmate()
 {
    let bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let g = client.call("crew_agui_get", json!({})).await.unwrap();
    assert_eq!(g["listener"]["enabled"], false, "{g}");
    assert_eq!(g["listener"]["running"], false);
    assert_eq!(
        g["listener"]["bind"], "127.0.0.1",
        "loopback unless the owner says otherwise"
    );
    drop(bin);
    client.call("shutdown", json!({})).await.ok();

    let rig = Rig::new().await;
    let body = rig.input("hi");
    // No token, a made-up one, and the hook token's shape: 401 and no stream.
    for t in [None, Some("atlas_agui_nope"), Some("nope")] {
        let r = post(&rig.addr, &rig.path(), t, &body, &[], None).await;
        assert_eq!(r.status, 401, "{t:?}: {}", r.body);
        assert!(r.frames.is_empty());
    }
    // A token cannot be made for a crewmate that does not exist.
    assert!(
        rig.client
            .call(
                "crew_agui_token_create",
                json!({"name": "x", "scopes": ["act"], "crewmates": ["nope"]})
            )
            .await
            .is_err()
    );
    let (tok, secret) = rig.token(&["act"], &[&rig.id], true).await;
    // An app's token for end users (#1317) is in the same reply.
    rig.client
        .call(
            "crew_agui_token_create",
            json!({"name": "Koatla", "scopes": ["act"], "crewmates": [rig.id], "end_users": true}),
        )
        .await
        .unwrap();
    // The phone reads this reply (`apps/mobile/test/crew_agui_contract_test.dart`, `apps/desktop/src/lib/crew/agui.test.ts`): ids, instants and the port are
    // random, so the fixture blanks them and pins the shape.
    let mut live = rig.client.call("crew_agui_get", json!({})).await.unwrap();
    live["listener"]["addr"] = json!("127.0.0.1:4780");
    live["listener"]["port"] = json!(4780);
    for (n, t) in live["tokens"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        t["id"] = json!(["token-fixture", "token-fixture-end-users"][n]);
        t["prefix"] = json!("atlas_agui_ab12cd");
        t["created_at"] = json!(1_700_000_000);
        t["crewmates"] = json!(["crewmate-fixture"]);
    }
    super::contract::check("crew_agui_get.json", &live);
    let r = post(
        &rig.addr,
        "/agui/crewmates/not-mine",
        Some(&secret),
        &body,
        &[],
        None,
    )
    .await;
    assert_eq!(r.status, 404);
    // Revoked: refused at once.
    assert_eq!(
        rig.client
            .call("crew_agui_token_revoke", json!({"id": tok["id"]}))
            .await
            .unwrap()["revoked"],
        true
    );
    let r = post(&rig.addr, &rig.path(), Some(&secret), &body, &[], None).await;
    assert_eq!(r.status, 401);
    // Refusals are on the audit with the reason and never the token: the first of a window as it is, the others
    // counted into one line when the window ends (a flood does not rotate the real entries out).
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let audit = rig
        .client
        .call(
            "crew_audit",
            json!({"kind": "agui_request_refused", "limit": 20}),
        )
        .await
        .unwrap();
    let entries = audit["entries"].as_array().unwrap();
    assert!(entries.iter().any(|e| e["reason"] == "token"), "{audit}");
    let counted: u64 = entries
        .iter()
        .map(|e| 1 + e["suppressed"].as_u64().unwrap_or(0))
        .sum();
    assert!(
        counted >= 4,
        "three refused tokens and a revoked one: {counted}"
    );
    assert!(!audit.to_string().contains(&secret));
    rig.finish().await;
}

// The issue's acceptance, on the wire: a run of a crewmate streams as AG-UI 1.0, its card is an interrupt, the answer is
// `resume`, the continuation is a second run; hostd owns the thread and the run ids, and a secret never leaves.
#[tokio::test(flavor = "multi_thread")]
async fn a_run_streams_as_a_verified_ag_ui_run_with_its_interrupt_and_its_continuation() {
    let rig = Rig::new().await;
    let (tok, secret) = rig.token(&["act"], &[&rig.id], true).await;

    let first = post(
        &rig.addr,
        &rig.path(),
        Some(&secret),
        &rig.input("send it"),
        &[],
        None,
    )
    .await;
    assert_eq!(first.status, 200, "{}", first.body);
    assert!(
        first
            .headers
            .to_lowercase()
            .contains("content-type: text/event-stream")
    );
    assert!(
        first
            .headers
            .to_lowercase()
            .contains("x-accel-buffering: no")
    );
    let s = verified(&first.frames);
    let task = s.runs[0].run_id.clone();
    let End::Interrupt(i) = &s.runs[0].end else {
        panic!("{:?}", s.runs[0].end)
    };
    assert_eq!(i[0].id, format!("card:{task}"));
    assert_eq!(i[0].reason, "choose");
    assert_eq!(i[0].message.as_deref(), Some("Which one?"));
    assert_eq!(
        i[0].response_schema.as_ref().unwrap()["enum"],
        json!(["A", "B"])
    );
    // Every frame has its crew_run number, and the client's runId and history were not used.
    assert!(first.frames.iter().all(|(id, _)| id.is_some()));
    let stored = rig.hub.crew.store.task(&rig.id, &task).unwrap();
    assert_eq!(
        stored.prompt, "send it",
        "only the newest user message is the task"
    );
    assert_eq!(
        stored.source,
        format!("agui:{}", tok["id"].as_str().unwrap())
    );
    assert_eq!(
        stored.origin(),
        crate::crew::policy::Origin::Automatic,
        "a trusted token is the owner's own automation"
    );

    // Answer the card: `resume` names the interrupt; the next stream is the continuation run.
    let answer = json!({"threadId": format!("crewmate:{}", rig.id), "runId": "x", "messages": [],
        "resume": [{"interruptId": format!("card:{task}"), "status": "resolved", "payload": "B"}]});
    let second = post(&rig.addr, &rig.path(), Some(&secret), &answer, &[], None).await;
    assert_eq!(second.status, 200, "{}", second.body);
    let s2 = verified(&second.frames);
    assert_eq!(s2.runs.len(), 1, "only the run the answer started");
    assert_eq!(s2.runs[0].run_id, format!("{task}.2"));
    assert_eq!(s2.runs[0].end, End::Success { pending: vec![] });
    assert!(s2.assistant_text().contains("Sent it."));
    // AG-UI's inputTokens include the cache.
    assert_eq!(s2.runs[0].usage[0].input_tokens, Some(120));
    assert_eq!(s2.runs[0].usage[0].cached_input_tokens, Some(20));
    // The secret in the reply never left; neither the token on the audit.
    let wire = format!("{}{}", first.body, second.body);
    assert!(
        !wire.contains("hunter2-secret"),
        "a crewmate secret reached an AG-UI client"
    );
    assert!(wire.contains("[secret:TOKEN]"), "{wire}");
    for e in rig
        .client
        .call(
            "crew_audit",
            json!({"kind": "agui_run_started", "limit": 20}),
        )
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
    {
        assert_eq!(e["token"], tok["prefix"]);
    }
    let _ = wait_task_state(
        &rig.client,
        &rig.id,
        &task,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    rig.finish().await;
}

// A token that is not trusted starts work that is not the owner's: every call held, the origin a stranger's. A read
// token starts nothing. What only the owner may answer is not answerable through AG-UI.
#[tokio::test(flavor = "multi_thread")]
async fn scopes_bound_what_a_token_does_and_an_untrusted_run_is_a_strangers() {
    let rig = Rig::new().await;
    let (_, read) = rig.token(&["read"], &[&rig.id], false).await;
    let r = post(
        &rig.addr,
        &rig.path(),
        Some(&read),
        &rig.input("x"),
        &[],
        None,
    )
    .await;
    assert_eq!(r.status, 403, "{}", r.body);
    assert!(
        rig.hub.crew.store.read_tasks(&rig.id, 5).is_empty(),
        "a read token made no task"
    );

    let (_, act) = rig.token(&["act"], &[&rig.id], false).await;
    let r = post(
        &rig.addr,
        &rig.path(),
        Some(&act),
        &rig.input("hello"),
        &[],
        None,
    )
    .await;
    assert_eq!(r.status, 200);
    let task = rig.hub.crew.store.read_tasks(&rig.id, 5)[0].clone();
    assert!(task.no_auto, "text from outside is held");
    assert_eq!(task.origin(), crate::crew::policy::Origin::Stranger);

    // A resume that does not apply is refused before any stream, and the card stays.
    for resume in [
        json!([{"interruptId": "card:nope", "status": "resolved", "payload": "A"}]),
        json!([{"interruptId": format!("card:{}", task.id), "status": "cancelled"}]),
        json!([{"interruptId": format!("card:{}", task.id), "status": "resolved", "payload": "Z"}]),
    ] {
        let r = post(
            &rig.addr,
            &rig.path(),
            Some(&act),
            &json!({"threadId": "t", "runId": "r", "messages": [], "resume": resume}),
            &[],
            None,
        )
        .await;
        assert_eq!(r.status, 422, "{}", r.body);
        assert!(r.body.contains("resume_not_applicable"));
    }
    let still = rig.hub.crew.store.task(&rig.id, &task.id).unwrap();
    assert_eq!(still.state, crate::crew::store::TaskState::WaitingAction);
    rig.finish().await;
}

// A card only the owner may answer is an interrupt that says nothing of itself; and a held call is a state, not a call.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_the_owner_alone_may_answer_is_opaque_and_unanswerable() {
    let rig = Rig::new().await;
    let (_, act) = rig.token(&["act"], &[&rig.id], true).await;
    let mut task = crate::crew::store::Task::new("test", "needs a secret");
    task.state = crate::crew::store::TaskState::WaitingAction;
    task.action = Some(crate::crew::store::TaskAction::ProvideSecret {
        name: "STRIPE_KEY".into(),
        label: "Stripe key".into(),
        reason: "to bill".into(),
    });
    rig.hub.crew.store.append_task(&rig.id, &task).unwrap();
    let crewmate = rig.hub.crew.store.load_crewmate(&rig.id).unwrap();
    rig.hub.broadcast_task(&crewmate.id, &task);
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": task.id}}});
    let r = post(&rig.addr, &rig.path(), Some(&act), &watch, &[], None).await;
    assert_eq!(r.status, 200);
    let s = verified(&r.frames);
    let End::Interrupt(i) = &s.runs[0].end else {
        panic!("{:?}", s.runs[0].end)
    };
    assert_eq!(i[0].reason, "dev.atlas.owner_action");
    assert!(i[0].response_schema.is_none());
    for leak in ["STRIPE_KEY", "Stripe key", "to bill", "secret"] {
        assert!(
            !r.body.contains(leak),
            "{leak} reached an AG-UI client: {}",
            r.body
        );
    }
    let answer = json!({"threadId": "t", "runId": "r", "messages": [], "resume": [
        {"interruptId": format!("card:{}", task.id), "status": "resolved", "payload": "sk_live_x"}]});
    let r = post(&rig.addr, &rig.path(), Some(&act), &answer, &[], None).await;
    assert_eq!(r.status, 422);
    assert_eq!(
        rig.hub.crew.store.task(&rig.id, &task.id).unwrap().state,
        crate::crew::store::TaskState::WaitingAction
    );
    rig.finish().await;
}

// A token answers the cards of the tasks it started, and nothing else: a task the owner, Telegram or a schedule started
// runs with a trust the token never had, and a free-text answer is a prompt. A remote agent's Approve or Reject is an
// approval, and tokens never approve.
#[tokio::test(flavor = "multi_thread")]
async fn a_token_answers_only_the_cards_of_tasks_it_started_and_never_an_approval() {
    use crate::crew::store::{Task, TaskAction, TaskState};
    let rig = Rig::new().await;
    let (tok, act) = rig.token(&["act"], &[&rig.id], false).await;
    let (_, other) = rig.token(&["act"], &[&rig.id], false).await;
    let tid = tok["id"].as_str().unwrap().to_string();
    let parked = |source: String, action: TaskAction| {
        let mut t = Task::new(source, "p");
        t.state = TaskState::WaitingAction;
        t.action = Some(action);
        rig.hub.crew.store.append_task(&rig.id, &t).unwrap();
        rig.hub.broadcast_task(&rig.id, &t);
        t
    };
    let input = || TaskAction::Input {
        label: "Which invoice?".into(),
        reason: "r".into(),
        placeholder: None,
    };
    let answer = |t: &Task, v: &str| {
        json!({"threadId": "t", "runId": "r", "messages": [], "resume": [
            {"interruptId": format!("card:{}", t.id), "status": "resolved", "payload": v}]})
    };
    let owners = parked("desktop".into(), input());
    let mine = parked(format!("agui:{tid}"), input());
    let approval = parked(
        format!("agui:{tid}"),
        TaskAction::Choose {
            question: "Delete the production database?".into(),
            options: vec!["Approve".into(), "Reject".into()],
        },
    );
    for (who, t, why) in [
        (&act, &owners, "a task the owner started"),
        (&other, &mine, "a task another token started"),
        (&act, &approval, "an approval"),
    ] {
        let r = post(
            &rig.addr,
            &rig.path(),
            Some(who),
            &answer(t, "INV-1"),
            &[],
            None,
        )
        .await;
        assert_eq!(r.status, 422, "{why}: {}", r.body);
        assert_eq!(
            rig.hub.crew.store.task(&rig.id, &t.id).unwrap().state,
            TaskState::WaitingAction,
            "{why}: the card stayed"
        );
    }
    // And it does not even learn what the approval is about: an opaque owner action, like a secret.
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": approval.id}}});
    let (_, read) = rig.token(&["read"], &[&rig.id], false).await;
    let r = post(&rig.addr, &rig.path(), Some(&read), &watch, &[], None).await;
    assert_eq!(r.status, 200);
    assert!(!r.body.contains("production database"), "{}", r.body);
    assert!(r.body.contains("dev.atlas.owner_action"), "{}", r.body);
    rig.finish().await;
}

// The watch: a run started elsewhere is replayed from its start; with Last-Event-ID the replay is RUN_STARTED and what
// came after that id, and it is still a stream a consumer accepts.
#[tokio::test(flavor = "multi_thread")]
async fn a_watch_replays_the_run_and_last_event_id_resumes_it_after_the_id() {
    let rig = Rig::new().await;
    let (_, act) = rig.token(&["act"], &[&rig.id], true).await;
    let first = post(
        &rig.addr,
        &rig.path(),
        Some(&act),
        &rig.input("go"),
        &[],
        None,
    )
    .await;
    let task = verified(&first.frames).runs[0].run_id.clone();
    let (_, read) = rig.token(&["read"], &[&rig.id], false).await;
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": task}}});

    let full = post(&rig.addr, &rig.path(), Some(&read), &watch, &[], None).await;
    assert_eq!(full.status, 200);
    verified(&full.frames);
    assert_eq!(
        types(&full.frames),
        types(&first.frames),
        "the same run, replayed whole"
    );

    // The id of the first frame after RUN_STARTED: a client that saw up to there.
    let ids: Vec<u64> = full.frames.iter().filter_map(|(i, _)| *i).collect();
    let cut = ids[0];
    let resumed = post(
        &rig.addr,
        &rig.path(),
        Some(&read),
        &watch,
        &[("Last-Event-ID", &cut.to_string())],
        None,
    )
    .await;
    assert_eq!(resumed.status, 200);
    let t = types(&resumed.frames);
    assert_eq!(t[0], "RUN_STARTED");
    assert!(
        resumed
            .frames
            .iter()
            .skip(1)
            .all(|(id, _)| id.unwrap() > cut),
        "only what came after the id"
    );
    verified(&resumed.frames);
    assert!(t.len() < types(&full.frames).len() || types(&full.frames).len() == 2);

    // "latest" names the crewmate's newest task.
    let latest = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": "latest"}}});
    let r = post(&rig.addr, &rig.path(), Some(&read), &latest, &[], None).await;
    assert_eq!(verified(&r.frames).runs[0].run_id, task);
    rig.finish().await;
}

// A phase that waits says what it waits on: the projection needs to tell a parked card from a held call.
#[tokio::test(flavor = "multi_thread")]
async fn the_waiting_phase_of_a_run_event_says_what_it_waits_on() {
    let rig = Rig::new().await;
    let (_, act) = rig.token(&["act"], &[&rig.id], true).await;
    let first = post(
        &rig.addr,
        &rig.path(),
        Some(&act),
        &rig.input("go"),
        &[],
        None,
    )
    .await;
    let task = verified(&first.frames).runs[0].run_id.clone();
    let since = rig
        .client
        .call(
            "crew_run_since",
            json!({"id": rig.id, "task": task, "seq": 0}),
        )
        .await
        .unwrap();
    let phases: Vec<&Value> = since["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| &e["event"])
        .filter(|e| e["type"] == "phase")
        .collect();
    let waiting = phases
        .iter()
        .find(|p| p["phase"] == "waiting")
        .expect("a waiting phase");
    assert_eq!(waiting["on"], "card");
    for p in phases.iter().filter(|p| p["phase"] != "waiting") {
        assert!(p.get("on").is_none(), "{p}");
    }
    rig.finish().await;
}

// O2: a watcher is sent the reply as the crewmate writes it, whole: the settled reply the run events carry is cut at
// 2 000 characters, and a reply that streamed is not sent a second time when it settles.
#[tokio::test(flavor = "multi_thread")]
async fn a_watcher_is_sent_the_reply_as_it_is_written_not_only_its_first_2000_characters() {
    let piece = "abcdefghij".repeat(10);
    let reply = piece.repeat(30);
    let rig = Rig::with_claude_stream(|dir| {
        let delta = format!(
            r#"{{"type":"stream_event","event":{{"type":"content_block_delta","index":0,"delta":{{"type":"text_delta","text":"{piece}"}}}}}}"#
        );
        let result = format!(
            r#"{{"type":"result","session_id":"s","result":"{reply}","is_error":false}}"#
        );
        format!(
            "while [ ! -f '{release}' ]; do sleep 0.05; done\n\
             i=0; while [ $i -lt 30 ]; do printf '%s\\n' '{delta}'; i=$((i+1)); done\n\
             printf '%s\\n' '{{\"type\":\"stream_event\",\"event\":{{\"type\":\"message_stop\"}}}}'\n\
             printf '%s\\n' '{result}'",
            release = dir.join("release").display()
        )
    })
    .await;
    let release_file = rig.tmp.path().join("release");
    let (_, read) = rig.token(&["read"], &[&rig.id], false).await;
    let task = rig
        .client
        .call(
            "crewmate_task",
            json!({"id": rig.id, "prompt": "write it all", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": task}}});
    let seen = post_with(
        &rig.addr,
        &rig.path(),
        Some(&read),
        &watch,
        &[],
        None,
        || std::fs::write(&release_file, "").unwrap(),
    )
    .await;
    assert_eq!(seen.status, 200, "{}", seen.body);
    let s = verified(&seen.frames);
    assert_eq!(s.runs[0].end, End::Success { pending: vec![] });
    let t = types(&seen.frames);
    let streamed = t.iter().filter(|t| *t == "TEXT_MESSAGE_CONTENT").count();
    assert!(streamed >= 2, "the reply came in pieces: {t:?}");
    assert_eq!(
        t.iter().filter(|t| *t == "TEXT_MESSAGE_START").count(),
        1,
        "the settled reply is not a second message: {t:?}"
    );
    assert_eq!(
        s.assistant_text(),
        reply,
        "the whole reply, not 2000 characters of it"
    );
    rig.finish().await;
}

// A reader that holds streams open is limited, and a revoked token's streams end.
#[tokio::test(flavor = "multi_thread")]
async fn a_token_has_four_open_streams_and_revoking_ends_them() {
    let rig = Rig::new().await;
    let (tok, act) = rig.token(&["act"], &[&rig.id], true).await;
    // A task that stays queued: pause the crewmate so it never runs and the watch stays open.
    rig.client
        .call("crewmate_pause", json!({"id": rig.id}))
        .await
        .unwrap();
    let mut task = crate::crew::store::Task::new("test", "held");
    task.state = crate::crew::store::TaskState::Running;
    rig.hub.crew.store.append_task(&rig.id, &task).unwrap();
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": task.id}}});
    // Four streams, each known to be open (its head came back 200) before the next is made: raw sockets we keep.
    let mut open = vec![];
    for _ in 0..4 {
        let mut s = TcpStream::connect(&rig.addr).await.unwrap();
        let body = watch.to_string();
        let req = format!(
            "POST {} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {act}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            rig.path(),
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut head = vec![0u8; 256];
        let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut head))
            .await
            .expect("the stream never opened")
            .unwrap();
        assert!(
            String::from_utf8_lossy(&head[..n]).contains("200 OK"),
            "{}",
            String::from_utf8_lossy(&head[..n])
        );
        open.push(s);
    }
    // A fifth is refused with a retry hint.
    let fifth = post(&rig.addr, &rig.path(), Some(&act), &watch, &[], None).await;
    assert_eq!(fifth.status, 429, "{}", fifth.body);
    assert!(fifth.headers.to_lowercase().contains("retry-after"));
    // They are open: nothing closes them while the token is live.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for s in &mut open {
        let mut b = [0u8; 64];
        assert!(
            tokio::time::timeout(Duration::from_millis(100), s.read(&mut b))
                .await
                .is_err(),
            "a stream closed or spoke with nothing to say"
        );
    }
    // Revoking cuts the token's open streams within a second or two, not at the next keep-alive (15 s), and with no
    // terminal event: a truncation, not an invented finish.
    rig.client
        .call("crew_agui_token_revoke", json!({"id": tok["id"]}))
        .await
        .unwrap();
    for mut s in open {
        let mut all = vec![];
        let mut b = [0u8; 1024];
        let closed = tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                match s.read(&mut b).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => all.extend_from_slice(&b[..n]),
                }
            }
        })
        .await;
        assert!(closed.is_ok(), "a revoked token's stream stayed open");
        assert!(!String::from_utf8_lossy(&all).contains("RUN_FINISHED"));
    }
    rig.finish().await;
}

// The new commands: scopes on a phone, and an agent cannot manage the endpoint.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_reads_and_revokes_but_never_mints_or_aims_the_endpoint() {
    use crate::mobile::{Scope, required_scope};
    use crate::protocol::HostCmd;
    let get: HostCmd = serde_json::from_value(json!({"cmd": "crew_agui_get", "args": {}})).unwrap();
    assert_eq!(required_scope(&get), Ok(Scope::Read));
    let revoke: HostCmd =
        serde_json::from_value(json!({"cmd": "crew_agui_token_revoke", "args": {"id": "x"}}))
            .unwrap();
    assert_eq!(required_scope(&revoke), Ok(Scope::Act));
    for (cmd, args) in [
        (
            "crew_agui_token_create",
            json!({"name": "n", "scopes": ["read"], "crewmates": ["*"]}),
        ),
        ("crew_agui_set", json!({"enabled": true})),
        (
            "crew_agui_engine_set",
            json!({"id": "c", "url": "https://x.example.com/a"}),
        ),
    ] {
        let c: HostCmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
        assert!(required_scope(&c).is_err(), "{cmd} is not for a phone");
    }
    let c: HostCmd =
        serde_json::from_value(json!({"cmd": "crew_agui_engine_get", "args": {"id": "c"}}))
            .unwrap();
    assert_eq!(required_scope(&c), Ok(Scope::Read));
    let _ = Path::new("");
}

// The official TS client against the real endpoint: the acceptance of #707. Needs bun and the pinned client
// (`bun run agui:install`); the Rust (Linux) job of CI installs both and runs it with `--ignored`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs bun and `bun run agui:install`: CI's Rust (Linux) job runs it with --ignored"]
async fn the_official_ag_ui_client_runs_a_crewmate_end_to_end() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(
        root.join("scripts/agui/node_modules/@ag-ui/client")
            .exists(),
        "run `bun run agui:install` first"
    );
    let rig = Rig::new().await;
    let (_, secret) = rig.token(&["act"], &[&rig.id], true).await;
    let out = tokio::process::Command::new("bun")
        .arg(root.join("scripts/agui/client.ts"))
        .arg(format!("http://{}{}", rig.addr, rig.path()))
        .arg(&secret)
        .arg("send it")
        .arg("B")
        .output()
        .await
        .expect("bun runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen: Value = serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stdout)));
    for k in ["first", "second", "watch", "reconnect"] {
        assert!(seen[k].get("error").is_none(), "{k}: {}", seen[k]);
    }
    assert_eq!(seen["first"]["outcome"]["type"], "interrupt", "{seen}");
    let task = seen["first"]["runIds"][0].as_str().unwrap().to_string();
    assert_ne!(task, "client-minted", "hostd mints the run id");
    assert_eq!(seen["second"]["runIds"][0], format!("{task}.2"));
    assert!(
        seen["second"]["text"]
            .as_str()
            .unwrap()
            .contains("Sent it."),
        "{seen}"
    );
    assert_eq!(seen["second"]["outcome"]["type"], "success");
    assert_eq!(seen["watch"]["types"][0], "RUN_STARTED");
    assert_eq!(seen["reconnect"]["types"][0], "RUN_STARTED");
    rig.finish().await;
}

// The listener answers who the caller is before it reads what the caller sends: a bad token with a promised body that
// never comes is refused at once, and holds nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_token_is_refused_before_its_body_is_read() {
    let rig = Rig::new().await;
    let mut s = TcpStream::connect(&rig.addr).await.unwrap();
    let head = format!(
        "POST {} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer atlas_agui_nope\r\nContent-Length: 200000\r\n\r\n",
        rig.path()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    let mut buf = vec![0u8; 512];
    let n = tokio::time::timeout(Duration::from_secs(2), s.read(&mut buf))
        .await
        .expect("the listener waited for a body it had no use for")
        .unwrap();
    assert!(
        String::from_utf8_lossy(&buf[..n]).contains("401"),
        "{}",
        String::from_utf8_lossy(&buf[..n])
    );
    rig.finish().await;
}

// Callers with no token cannot take the places a real client needs: a hundred connections that each send a byte and
// stop do not keep an authenticated request out (the oldest unauthenticated ones are let go for the newest).
#[tokio::test(flavor = "multi_thread")]
async fn connections_that_drip_do_not_lock_out_an_authenticated_request() {
    let rig = Rig::new().await;
    let (_, act) = rig.token(&["act"], &[&rig.id], true).await;
    let mut drips = vec![];
    for _ in 0..100 {
        let mut s = TcpStream::connect(&rig.addr).await.unwrap();
        s.write_all(b"P").await.unwrap();
        drips.push(s);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    let r = post(
        &rig.addr,
        &rig.path(),
        Some(&act),
        &rig.input("hello"),
        &[],
        Some(2),
    )
    .await;
    assert_eq!(
        r.status, 200,
        "an authenticated request was kept out: {}",
        r.body
    );
    drop(drips);
    rig.finish().await;
}

// After authentication a connection counts against a cap of its own (48), so a client without a token never uses it.
#[tokio::test(flavor = "multi_thread")]
async fn open_streams_are_capped_across_tokens() {
    let rig = Rig::new().await;
    rig.client
        .call("crewmate_pause", json!({"id": rig.id}))
        .await
        .unwrap();
    let mut task = crate::crew::store::Task::new("test", "held");
    task.state = crate::crew::store::TaskState::Running;
    rig.hub.crew.store.append_task(&rig.id, &task).unwrap();
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": task.id}}});
    let mut open = vec![];
    for _ in 0..12 {
        let (_, tok) = rig.token(&["read"], &[&rig.id], false).await;
        for _ in 0..4 {
            let mut s = TcpStream::connect(&rig.addr).await.unwrap();
            let body = watch.to_string();
            let req = format!(
                "POST {} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {tok}\r\nContent-Length: {}\r\n\r\n{body}",
                rig.path(),
                body.len()
            );
            s.write_all(req.as_bytes()).await.unwrap();
            let mut head = vec![0u8; 64];
            let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut head))
                .await
                .expect("a stream never opened")
                .unwrap();
            assert!(String::from_utf8_lossy(&head[..n]).contains("200 OK"));
            open.push(s);
        }
    }
    let (_, one_more) = rig.token(&["read"], &[&rig.id], false).await;
    let r = post(&rig.addr, &rig.path(), Some(&one_more), &watch, &[], None).await;
    assert_eq!(r.status, 503, "the 49th stream was served: {}", r.body);
    drop(open);
    rig.finish().await;
}

// A flood of refusals does not rotate the real entries out of the audit: they are counted, and written at a rate.
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_of_refusals_is_counted_not_written_each() {
    let rig = Rig::new().await;
    for _ in 0..40 {
        let r = post(
            &rig.addr,
            &rig.path(),
            Some("atlas_agui_nope"),
            &rig.input("x"),
            &[],
            None,
        )
        .await;
        assert_eq!(r.status, 401);
    }
    // The count of the window is written when it ends.
    tokio::time::sleep(Duration::from_millis(3500)).await;
    let audit = rig
        .client
        .call(
            "crew_audit",
            json!({"kind": "agui_request_refused", "limit": 100}),
        )
        .await
        .unwrap();
    let entries = audit["entries"].as_array().unwrap();
    assert!(
        entries.len() <= 3,
        "{} lines for 40 refusals",
        entries.len()
    );
    let counted: u64 = entries
        .iter()
        .map(|e| 1 + e["suppressed"].as_u64().unwrap_or(0))
        .sum();
    assert!(
        counted >= 30,
        "the refusals were not all accounted for: {counted}"
    );
    rig.finish().await;
}

// The endpoint speaks plain HTTP, so a bind that is not this computer is something the owner says twice.
#[tokio::test(flavor = "multi_thread")]
async fn a_bind_that_is_not_loopback_needs_allow_remote() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    for bind in ["0.0.0.0", "192.168.1.20", "::"] {
        let r = client
            .call(
                "crew_agui_set",
                json!({"enabled": true, "bind": bind, "port": 0}),
            )
            .await;
        assert!(r.is_err(), "{bind} was accepted without allow_remote");
    }
    let g = client.call("crew_agui_get", json!({})).await.unwrap();
    assert_eq!(g["listener"]["enabled"], false, "{g}");
    assert_eq!(g["listener"]["allow_remote"], false);
    let ok = client
        .call(
            "crew_agui_set",
            json!({"enabled": true, "bind": "127.0.0.1", "port": 0, "allow_remote": false}),
        )
        .await
        .unwrap();
    assert_eq!(ok["listener"]["running"], true, "{ok}");
    let remote = client
        .call(
            "crew_agui_set",
            json!({"bind": "0.0.0.0", "port": 0, "allow_remote": true}),
        )
        .await
        .unwrap();
    assert_eq!(remote["listener"]["bind"], "0.0.0.0");
    // And taking allow_remote back while it is bound there is refused: the bind would no longer be allowed.
    assert!(
        client
            .call("crew_agui_set", json!({"allow_remote": false}))
            .await
            .is_err()
    );
    client.call("shutdown", json!({})).await.ok();
}

// The endpoint's own files are not a crewmate's: nothing of it lives among the crewmates of the store.
#[tokio::test(flavor = "multi_thread")]
async fn the_endpoints_files_are_not_in_the_crewmate_store() {
    let rig = Rig::new().await;
    rig.token(&["read"], &[&rig.id], false).await;
    let hostd = rig.tmp.path().join("hostd");
    assert!(hostd.join("agui/tokens.json").is_file(), "tokens.json");
    assert!(
        !hostd.join("crew/agui").exists(),
        "agui/ among the crewmates"
    );
    rig.finish().await;
}

// The parent of a chained task is named only when the token reaches the parent's crewmate: a run id of a crewmate it
// cannot see is not its to learn.
#[tokio::test(flavor = "multi_thread")]
async fn the_parent_run_of_an_unreachable_crewmate_is_not_named() {
    use crate::crew::store::{Task, TaskState};
    let rig = Rig::new().await;
    let (_, read) = rig.token(&["read"], &[&rig.id], false).await;
    let mut t = Task::new("chain", "child");
    t.state = TaskState::Done;
    t.run.parent = Some(crate::crew::store::run::RunParent {
        crewmate: "someone-else".into(),
        task: "secret-parent-task-id".into(),
    });
    rig.hub.crew.store.append_task(&rig.id, &t).unwrap();
    rig.hub.broadcast_task(&rig.id, &t);
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": t.id}}});
    let r = post(&rig.addr, &rig.path(), Some(&read), &watch, &[], None).await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(!r.body.contains("secret-parent-task-id"), "{}", r.body);
    rig.finish().await;
}

// A count of refusals not yet written is not lost with the listener or with hostd: turning the endpoint off writes it,
// and so does hostd's own shutdown.
#[tokio::test(flavor = "multi_thread")]
async fn the_pending_refusal_count_is_written_when_the_listener_stops_and_when_hostd_does() {
    let flood = |rig: &Rig| {
        let (addr, path, body) = (rig.addr.clone(), rig.path(), rig.input("x"));
        async move {
            for _ in 0..20 {
                let r = post(&addr, &path, Some("atlas_agui_nope"), &body, &[], None).await;
                assert_eq!(r.status, 401);
            }
        }
    };
    let counted = |hub: &std::sync::Arc<crate::server::Hub>| -> u64 {
        hub.crew
            .audit
            .read(
                None,
                &crate::crew::audit::Query {
                    since: None,
                    limit: 100,
                    kind: Some("agui_request_refused".into()),
                },
            )
            .iter()
            .map(|e| 1 + e["suppressed"].as_u64().unwrap_or(0))
            .sum()
    };
    let rig = Rig::new().await;
    flood(&rig).await;
    // The window (3 s in tests) has not ended: only the first refusal is written so far.
    assert!(counted(&rig.hub) < 20);
    rig.client
        .call("crew_agui_set", json!({"enabled": false}))
        .await
        .unwrap();
    assert!(
        counted(&rig.hub) >= 20,
        "the count was lost when the listener stopped: {}",
        counted(&rig.hub)
    );
    // And at hostd's shutdown.
    rig.client
        .call("crew_agui_set", json!({"enabled": true, "port": 0}))
        .await
        .unwrap();
    let on = rig.client.call("crew_agui_get", json!({})).await.unwrap();
    let addr = on["listener"]["addr"].as_str().unwrap().to_string();
    let before = counted(&rig.hub);
    for _ in 0..20 {
        let r = post(
            &addr,
            &rig.path(),
            Some("atlas_agui_nope"),
            &rig.input("x"),
            &[],
            None,
        )
        .await;
        assert_eq!(r.status, 401);
    }
    rig.client.call("shutdown", json!({})).await.ok();
    // Well inside the 3 s window: only the flush at shutdown can have written it.
    let mut after = 0;
    for _ in 0..30 {
        after = counted(&rig.hub);
        if after >= before + 20 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        after >= before + 20,
        "the count was lost at shutdown: {before} -> {after}"
    );
    crate::crew::engine::set_test_engine_bin(None);
    drop(rig.tmp);
}

// What the client sent that hostd does not use is named in the audit, not silently dropped.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_start_sent_and_hostd_does_not_use_is_named_in_the_audit() {
    let rig = Rig::new().await;
    let (_, act) = rig.token(&["act"], &[&rig.id], true).await;
    let mut body = rig.input("go");
    body["messages"] = json!([
        {"id": "u0", "role": "user", "content": "old"},
        {"id": "u1", "role": "user", "content": "go"}
    ]);
    body["context"] = json!([{"description": "d", "value": "v"}]);
    body["forwardedProps"] = json!({"custom": 1, "dev.atlas": {}});
    let r = post(&rig.addr, &rig.path(), Some(&act), &body, &[], Some(1)).await;
    assert_eq!(r.status, 200, "{}", r.body);
    let audit = rig
        .client
        .call(
            "crewmate_audit",
            json!({"id": rig.id, "kind": "agui_input_ignored", "limit": 5}),
        )
        .await
        .unwrap();
    let e = &audit["entries"][0];
    let mut fields: Vec<_> = e["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("{audit}"))
        .iter()
        .filter_map(|f| f.as_str())
        .collect();
    fields.sort();
    assert_eq!(
        fields,
        ["context", "forwardedProps", "history", "state", "tools"]
    );
    rig.finish().await;
}

// A listener.json written before `allow_remote` existed (or by hand) is not honoured: the same rule as for a new
// setting, with the reason in the status.
#[tokio::test(flavor = "multi_thread")]
async fn a_stored_remote_bind_without_allow_remote_is_not_bound() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    std::fs::create_dir_all(dir.join("agui")).unwrap();
    std::fs::write(
        dir.join("agui/listener.json"),
        r#"{"enabled": true, "bind": "0.0.0.0", "port": 0}"#,
    )
    .unwrap();
    let client = daemon(&dir).await;
    let g = client.call("crew_agui_get", json!({})).await.unwrap();
    assert_eq!(g["listener"]["running"], false, "{g}");
    assert!(
        g["listener"]["error"]
            .as_str()
            .is_some_and(|e| e.contains("allow_remote")),
        "{g}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// A remote agent's approval, however it is shaped and whatever kind of card it became, is the owner's alone: an
// interrupt that names a tool, or says approval, or offers only a yes and a no. A plain question stays answerable.
#[tokio::test(flavor = "multi_thread")]
async fn a_token_never_answers_an_approval_whatever_card_it_became() {
    use crate::crew::agui::config::{Open, Thread};
    use crate::crew::store::{Task, TaskAction, TaskState};
    let rig = Rig::new().await;
    let made = rig
        .client
        .call(
            "crewmate_create",
            json!({"name": "Remote", "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "agui"}, "agui": {"url": "http://127.0.0.1:9/agent"}}),
        )
        .await
        .unwrap();
    let id = made["id"].as_str().unwrap().to_string();
    let (tok, act) = rig.token(&["act"], &[&id], false).await;
    let tid = tok["id"].as_str().unwrap().to_string();
    let path = format!("/agui/crewmates/{id}");
    // (reason, tool call it names, options, whether a token may answer it)
    let cases: [(&str, Option<&str>, &[&str], bool); 8] = [
        ("delete the file?", Some("call-1"), &[], false),
        ("custom:thing", Some("call-1"), &["A", "B"], false),
        ("langgraph:tool_approval", None, &[], false),
        ("langgraph:interrupt", None, &["yes", "no"], false),
        ("custom:thing", None, &["accept", "ignore"], false),
        ("mastra:tool_approval", None, &["Approve", "Reject"], false),
        ("choose", None, &["blue", "green"], true),
        ("question", None, &[], true),
    ];
    for (i, (reason, tool, options, may)) in cases.into_iter().enumerate() {
        let options: Vec<String> = options.iter().map(|o| o.to_string()).collect();
        let question = format!("Question {i}?");
        let mut t = Task::new(format!("agui:{tid}"), "p");
        t.state = TaskState::WaitingAction;
        t.action = Some(if options.is_empty() {
            TaskAction::Input {
                label: question.clone(),
                reason: "127.0.0.1".into(),
                placeholder: None,
            }
        } else {
            TaskAction::Choose {
                question: question.clone(),
                options: options.clone(),
            }
        });
        rig.hub.crew.store.append_task(&id, &t).unwrap();
        rig.hub.broadcast_task(&id, &t);
        Thread {
            thread_id: format!("crewmate:{id}"),
            task: Some(t.id.clone()),
            open: vec![Open {
                id: format!("i{i}"),
                reason: reason.into(),
                question: question.clone(),
                options: options.clone(),
                schema: None,
                answer: None,
                tool: tool.map(str::to_string),
            }],
            ..Default::default()
        }
        .save(&rig.hub.crew.store.crewmate_dir(&id))
        .unwrap();
        let payload = options.first().cloned().unwrap_or("INV-1".into());
        let answer = json!({"threadId": "t", "runId": "r", "messages": [], "resume": [
            {"interruptId": format!("card:{}", t.id), "status": "resolved", "payload": payload}]});
        let r = post(&rig.addr, &path, Some(&act), &answer, &[], None).await;
        let refused = r.status == 422 && r.body.contains("approves");
        assert_eq!(
            !refused, may,
            "case {i} ({reason}, {options:?}): {} {}",
            r.status, r.body
        );
        // And a client that watches is not told what it asks.
        let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": t.id}}});
        let w = post(&rig.addr, &path, Some(&act), &watch, &[], None).await;
        assert_eq!(
            w.body.contains(&question),
            may,
            "case {i}: the question {} reach the client: {}",
            if may { "did not" } else { "did" },
            w.body
        );
    }
    rig.finish().await;
}

// One token cannot take every place: its own connections are capped right after it is known, before the body is read
// and before a place of the global cap is taken, so another token still gets in.
#[tokio::test(flavor = "multi_thread")]
async fn one_token_cannot_hold_every_place() {
    let rig = Rig::new().await;
    let (_, hog) = rig.token(&["read"], &[&rig.id], false).await;
    let (_, other) = rig.token(&["act"], &[&rig.id], true).await;
    let mut held = vec![];
    let mut refused = 0;
    for _ in 0..60 {
        let mut s = TcpStream::connect(&rig.addr).await.unwrap();
        // A valid head and no body.
        let req = format!(
            "POST {} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {hog}\r\nContent-Length: 1000\r\n\r\n",
            rig.path()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        held.push(s);
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    for s in &mut held {
        let mut b = [0u8; 256];
        if let Ok(Ok(n)) = tokio::time::timeout(Duration::from_millis(50), s.read(&mut b)).await
            && String::from_utf8_lossy(&b[..n]).contains("429")
        {
            refused += 1;
        }
    }
    assert!(
        refused >= 50,
        "the token's own cap did not hold: {refused} refused of 60"
    );
    let r = post(
        &rig.addr,
        &rig.path(),
        Some(&other),
        &rig.input("hello"),
        &[],
        Some(2),
    )
    .await;
    assert_eq!(r.status, 200, "another token was kept out: {}", r.body);
    drop(held);
    rig.finish().await;
}

/// A paused crewmate with a task that stays running, and the body that watches it: a stream that stays open.
async fn held_watch(rig: &Rig) -> (crate::crew::store::Task, Value) {
    rig.client
        .call("crewmate_pause", json!({"id": rig.id}))
        .await
        .unwrap();
    let mut task = crate::crew::store::Task::new("test", "held");
    task.state = crate::crew::store::TaskState::Running;
    rig.hub.crew.store.append_task(&rig.id, &task).unwrap();
    let watch = json!({"threadId": "t", "runId": "r", "messages": [], "forwardedProps": {"dev.atlas": {"attach": task.id}}});
    (task, watch)
}

async fn dropped(rig: &Rig, why: &str, within: Duration) -> bool {
    let until = std::time::Instant::now() + within;
    while std::time::Instant::now() < until {
        let audit = rig
            .client
            .call(
                "crewmate_audit",
                json!({"id": rig.id, "kind": "agui_stream_dropped", "limit": 10}),
            )
            .await
            .unwrap();
        if audit["entries"]
            .as_array()
            .is_some_and(|e| e.iter().any(|x| x["reason"] == why))
        {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// The task uses `n` tools.
async fn did(rig: &Rig, task: &str, n: usize) {
    for i in 0..n {
        rig.hub.crew.runs.emit(
            &rig.hub,
            &rig.id,
            task,
            crate::engine_events::RunEvent::ToolStarted {
                parent: None,
                verb: None,
                object: None,
                call_id: format!("c{i}"),
                tool: "Bash".into(),
                summary: Some("cargo test -p atlas-host".into()),
            },
        );
        // At the pace the stream can follow: it is the write that must block, not the feed that must lag.
        if i % 10 == 0 {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
}

// A client that stops reading holds a stream for no longer than a write may take: the write gives up, the stream is
// dropped and audited, and the place is free. (The limits are 200 ms here, 30 s in production, and the connection's send
// buffer is small so the write blocks at once.)
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_stops_reading_is_dropped_when_a_write_takes_too_long() {
    stops_reading(false).await;
}

// The same while the stream still repeats what happened before the client came: also dropped for the write, and audited.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_stops_reading_the_replay_is_dropped_and_audited() {
    stops_reading(true).await;
}

async fn stops_reading(the_replay: bool) {
    use crate::crew::agui::serve::TEST_LIMITS;
    TEST_LIMITS.set(Some((
        Duration::from_millis(200),
        Duration::from_secs(3600),
        4096,
    )));
    let rig = Rig::new().await;
    let (_, act) = rig.token(&["act"], &[&rig.id], true).await;
    let (task, watch) = held_watch(&rig).await;
    if the_replay {
        did(&rig, &task.id, 4000).await;
    }
    let sock = tokio::net::TcpSocket::new_v4().unwrap();
    sock.set_recv_buffer_size(1024).unwrap();
    let mut s = sock.connect(rig.addr.parse().unwrap()).await.unwrap();
    let body = watch.to_string();
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {act}\r\nContent-Length: {}\r\n\r\n{body}",
        rig.path(),
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    // The stream is open; the client reads nothing from here on, and the task does a great deal.
    if !the_replay {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    // How much the system keeps for a client that reads nothing is its own affair (390 KB on one Mac, more on another):
    // the task goes on until the write blocks. In batches the stream can follow: it is the write that must block, not the
    // feed that must lag.
    let until = std::time::Instant::now() + atlas_core::scaling::HANG;
    let mut ok = false;
    while !ok && std::time::Instant::now() < until {
        did(&rig, &task.id, 500).await;
        ok = dropped(&rig, "write", Duration::from_millis(400)).await;
    }
    let all = rig
        .client
        .call("crewmate_audit", json!({"id": rig.id, "limit": 20}))
        .await
        .unwrap();
    assert!(ok, "a client that stopped reading kept its stream: {all}");
    TEST_LIMITS.set(None);
    drop(s);
    rig.finish().await;
}

// A stream does not outlive the longest turn a task may take: it is closed and audited, whatever the client does.
#[tokio::test(flavor = "multi_thread")]
async fn a_stream_ends_at_the_longest_turn() {
    use crate::crew::agui::serve::TEST_LIMITS;
    TEST_LIMITS.set(Some((
        Duration::from_secs(30),
        Duration::from_millis(300),
        64 * 1024,
    )));
    let rig = Rig::new().await;
    let (_, act) = rig.token(&["act"], &[&rig.id], true).await;
    let (_, watch) = held_watch(&rig).await;
    let mut s = TcpStream::connect(&rig.addr).await.unwrap();
    let body = watch.to_string();
    let req = format!(
        "POST {} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {act}\r\nContent-Length: {}\r\n\r\n{body}",
        rig.path(),
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut all = vec![];
    let mut b = [0u8; 1024];
    let closed = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match s.read(&mut b).await {
                Ok(0) | Err(_) => break,
                Ok(n) => all.extend_from_slice(&b[..n]),
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the stream outlived the longest turn");
    assert!(String::from_utf8_lossy(&all).contains("200 OK"));
    assert!(dropped(&rig, "lifetime", Duration::from_secs(2)).await);
    TEST_LIMITS.set(None);
    rig.finish().await;
}
