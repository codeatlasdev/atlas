//! The chat over the REAL claude, omp, codex and opencode, each in a home of its own against the fake model API the
//! crew's tests use (`crew/engine/testdata/fake_anthropic.mjs`: Anthropic's and OpenAI's Responses): no sign-in, no paid
//! call, nothing of the developer's account. Runs with `ATLAS_TEST_REAL_ENGINES=1` and skips, saying so, otherwise or
//! where the engine or `node` is absent.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::crew::engine::tests::claude_settings_tests::{FakeApi, installed};
use crate::server::Hub;

async fn call(hub: &Arc<Hub>, cmd: &str, args: Value) -> Value {
    let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
    handle_coded(hub, cmd, "desktop").await.unwrap()
}

async fn until(hub: &Arc<Hub>, chat: &str, what: &str, is: impl Fn(&Value) -> bool) -> Vec<Value> {
    let mut thread = Vec::new();
    for _ in 0..1200 {
        let v = call(hub, "chat_since", json!({"conversation": chat})).await;
        thread = v["events"].as_array().unwrap().clone();
        if thread.iter().any(&is) {
            return thread;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let debug = call(hub, "chat_debug", json!({"conversation": chat})).await;
    panic!(
        "no {what} in {thread:#?}\n{}",
        debug["frames"].as_str().unwrap()
    );
}

/// What an engine can do and what its calls are named.
struct Spec {
    agent: &'static str,
    /// The model to choose, where the engine's default is not the fake API's.
    model: Option<&'static str>,
    /// A message can be added to the running turn; else it waits in the queue.
    steer: bool,
    /// The engine asks before it writes.
    asks: bool,
    /// Its list of models can be asked in a home of the test's own.
    lists: bool,
    /// A call that only reads `note.txt`, and one that makes `made.txt`, both in the project folder.
    read: fn(&Path) -> (&'static str, Value),
    write: (&'static str, fn() -> Value),
}

const CLAUDE: Spec = Spec {
    agent: "claude",
    model: None,
    steer: true,
    asks: true,
    lists: true,
    read: |work| ("Read", json!({"file_path": work.join("note.txt")})),
    write: (
        "Bash",
        || json!({"command": "touch made.txt", "description": "make a file"}),
    ),
};
const OMP: Spec = Spec {
    agent: "omp",
    model: Some("anthropic/claude-sonnet-4-5"),
    steer: true,
    asks: true,
    lists: true,
    read: |_| ("read", json!({"path": "note.txt"})),
    write: ("bash", || json!({"command": "touch made.txt"})),
};
const CODEX: Spec = Spec {
    agent: "codex",
    model: None,
    steer: true,
    asks: true,
    lists: true,
    read: |_| ("exec_command", json!({"cmd": "cat note.txt"})),
    write: ("exec_command", || {
        json!({"cmd": "touch made.txt", "sandbox_permissions": "require_escalated",
               "justification": "make a file"})
    }),
};
/// `opencode run` takes no message while a turn runs, and asks nothing over its stream.
const OPENCODE: Spec = Spec {
    agent: "opencode",
    model: None,
    steer: false,
    asks: false,
    // `opencode models` asks its background service, which this home has none of: it would start one and leave it.
    lists: false,
    // Relative: the folder's own path has a symlink in it, which opencode takes for another folder.
    read: |_| ("read", json!({"path": "note.txt"})),
    write: ("shell", || json!({"command": "touch made.txt"})),
};

/// Whether the real engines are run here, and this one can be.
fn real(agent: &str) -> bool {
    if std::env::var_os("ATLAS_TEST_REAL_ENGINES").is_none() {
        // i18n-ignore: test output
        eprintln!("SKIP: set ATLAS_TEST_REAL_ENGINES=1 to run the real {agent}");
        return false;
    }
    for bin in [agent, "node"] {
        if !installed(bin) {
            // i18n-ignore: test output
            eprintln!("SKIP: {bin} is not installed");
            return false;
        }
    }
    true
}

/// The settings of the person whose `home` it is, pointed at the fake API.
fn own_settings(home: &Path, url: &str) {
    let codex = format!(
        "model = \"gpt-5\"\nmodel_provider = \"fake\"\napproval_policy = \"on-request\"\n\
         sandbox_mode = \"read-only\"\n[model_providers.fake]\nname = \"fake\"\n\
         base_url = \"{url}/v1\"\nwire_api = \"responses\"\n[features]\nplugins = false\n"
    );
    let opencode = json!({"model": "fake/m", "providers": {"fake": {
        "package": "@opencode/ai/providers/openai",
        "settings": {"apiKey": "x", "baseURL": format!("{url}/v1")},
        "models": {"m": {"modelID": "m", "name": "m",
            "capabilities": {"tools": true, "input": ["text"], "output": ["text"]},
            "limit": {"context": 100000, "output": 4000}}},
    }}});
    for (file, body) in [
        (".codex/config.toml", codex),
        (".config/opencode/opencode.json", opencode.to_string()),
    ] {
        let file = home.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, body).unwrap();
    }
}

/// A hub whose one engine is the real one, in a home of its own against the fake API.
struct Real {
    _dir: tempfile::TempDir,
    _api: FakeApi,
    hub: Arc<Hub>,
    work: PathBuf,
    agent: &'static str,
}

impl Real {
    fn new(agent: &'static str, calls: &Value) -> Self {
        Self::within(tempfile::tempdir().unwrap(), agent, calls)
    }

    /// In `dir`, where the fake API writes each request to `requests.jsonl`.
    fn within(dir: tempfile::TempDir, agent: &'static str, calls: &Value) -> Self {
        let (home, work) = (dir.path().join("home"), dir.path().join("work"));
        std::fs::create_dir_all(home.join(".omp/agent")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        // The person's own settings, which the chat does not override.
        std::fs::write(
            home.join(".omp/agent/config.yml"),
            "tools:\n  approvalMode: always-ask\n",
        )
        .unwrap();
        let api = FakeApi::start_logged(
            dir.path(),
            calls,
            Some(&dir.path().join("requests.jsonl")),
            0,
        );
        own_settings(&home, &api.url);
        let real = atlas_core::login_env::which(agent).unwrap();
        let wrapper = dir.path().join(agent);
        let path = std::env::var("PATH").unwrap();
        std::fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nexec env -i PATH='{path}' HOME='{home}' CODEX_HOME='{home}/.codex' \
                 ANTHROPIC_API_KEY=sk-ant-not-a-real-key ANTHROPIC_BASE_URL='{}' \
                 CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1 '{}' \"$@\"\n",
                api.url,
                real.display(),
                home = home.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
        let hub = Hub::scratch(&dir.path().join("hostd")).unwrap();
        *hub.chat.bins.lock() = Some(Arc::new(move |_| Ok(wrapper.clone())));
        *hub.chat.home.lock() = Some(home);
        Self {
            _dir: dir,
            _api: api,
            hub,
            work,
            agent,
        }
    }

    /// Every request the model of the chat got, oldest first.
    fn requests(&self) -> Vec<Value> {
        let log = std::fs::read_to_string(self._dir.path().join("requests.jsonl"));
        let lines = log.unwrap_or_default();
        lines.lines().flat_map(serde_json::from_str).collect()
    }

    /// Wait until the model was asked `n` times.
    async fn asked(&self, n: usize) {
        for _ in 0..1200 {
            if self.requests().len() >= n {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let debug = call(
            &self.hub,
            "chat_debug",
            json!({"conversation": self.only().await}),
        )
        .await;
        panic!("the model was not asked {n} times\n{}", debug["frames"]);
    }

    async fn only(&self) -> String {
        let all = call(&self.hub, "chat_list", json!({})).await;
        all["chats"][0]["conversation"]
            .as_str()
            .unwrap_or_default()
            .into()
    }

    async fn open(&self) -> String {
        let open = json!({"agent": self.agent, "cwd": self.work});
        let v = call(&self.hub, "chat_open", open).await;
        v["conversation"].as_str().unwrap().into()
    }
}

/// With a card open: a side question and one that goes on with it are answered, and the card still waits.
async fn beside(hub: &Arc<Hub>, chat: &str) {
    for (id, after) in [("q1", None), ("q2", Some("q1"))] {
        let question =
            json!({"conversation": chat, "id": id, "question": "BESIDE: why?", "after": after});
        call(hub, "chat_aside", question).await;
        let mut view = Value::Null;
        for _ in 0..600 {
            view = call(
                hub,
                "chat_open",
                json!({"conversation": chat, "peek": true}),
            )
            .await;
            let all = view["asides"].as_array().unwrap();
            let asked = all.iter().find(|a| a["id"] == id).unwrap();
            if !["waiting", "running"].contains(&asked["state"].as_str().unwrap()) {
                assert_eq!(asked["state"], "done", "{asked}");
                assert_eq!(asked["answer"], "answered beside");
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(
            view["asides"].as_array().unwrap().last().unwrap()["state"],
            "done"
        );
        assert_eq!(view["asks"].as_array().unwrap().len(), 1);
        assert_eq!(view["running"], true);
    }
}

/// One turn that writes a file (with its card, where the engine asks), then the process is ended and the next message
/// goes on with the same session.
async fn drive(spec: &Spec) {
    let agent = spec.agent;
    if !real(agent) {
        return;
    }
    let (tool, input) = (spec.write.0, (spec.write.1)());
    let rig = Real::new(agent, &json!([{"name": tool, "input": input}]));
    let (hub, work) = (rig.hub.clone(), rig.work.clone());
    let chat = rig.open().await;
    if let Some(model) = spec.model {
        call(
            &hub,
            "chat_options",
            json!({"conversation": chat, "model": model}),
        )
        .await;
    }
    let send = |id: &str, text: &str| json!({"conversation": chat, "client_id": id, "text": text});
    call(&hub, "chat_send", send("m1", "go FIRSTWORDS")).await;
    if spec.asks {
        let thread = until(&hub, &chat, "card", |l| {
            l["event"]["type"] == "approval_held"
        })
        .await;
        let ask = thread.iter().find(|l| l["ask"].is_object()).unwrap()["ask"].clone();
        assert_eq!(ask["kind"], "approval", "{ask}");
        assert!(!work.join("made.txt").exists(), "ran before the yes");
        beside(&hub, &chat).await;
        let allow = json!({"conversation": chat, "ask": ask["id"], "answer": {"allow": true}});
        call(&hub, "chat_answer", allow).await;
    }
    let thread = until(&hub, &chat, "end", |l| {
        l["event"]["phase"] == "done" || l["event"]["phase"] == "failed"
    })
    .await;
    assert!(
        work.join("made.txt").is_file(),
        "the call did not run in the project folder: {thread:#?}\n{:#?}",
        rig.requests()
    );
    assert!(
        !json!(thread).to_string().contains("BESIDE:"),
        "{thread:#?}"
    );
    assert!(
        thread
            .iter()
            .any(|l| l["event"]["type"] == "message" && l["event"]["last"] == true),
        "{thread:#?}"
    );

    // The same session, in another process. An engine of one process per turn has nothing to release.
    let opened = call(&hub, "chat_open", json!({"conversation": chat})).await;
    let session = opened["session_id"].clone();
    if opened["capabilities"]["terminal"] == true {
        let left = call(&hub, "chat_release", json!({"conversation": chat})).await;
        assert_eq!(left["session_id"], session);
        let back = call(&hub, "chat_open", json!({"conversation": chat})).await;
        assert_eq!(back["session_id"], session);
    }
    call(&hub, "chat_send", send("m2", "and again")).await;
    until(&hub, &chat, "second end", |l| {
        l["turn"] == "m2" && l["event"]["phase"] == "done"
    })
    .await;
    let resumed = call(&hub, "chat_open", json!({"conversation": chat})).await;
    assert_eq!(resumed["session_id"], session, "resumed, not started over");
    let last = rig.requests().pop().unwrap();
    assert!(
        last["history"].as_str().unwrap().contains("FIRSTWORDS"),
        "the resumed session forgot the first turn: {last:#}"
    );

    if !spec.lists {
        call(&hub, "chat_close", json!({"conversation": chat})).await;
        return;
    }
    // Subscribed before asking: the answer is pushed when the engine gives it.
    let (tx, mut pushed) = crate::pty::out_with_cap(1 << 20);
    let conn = hub.add_subscriber(tx);
    hub.want(conn, &[crate::protocol::PUSH_CHAT.to_string()]);
    let asked = call(&hub, "chat_models", json!({"refresh": true})).await;
    assert_eq!(asked["engines"][agent]["refreshing"], true);
    let engine = tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            let line: Value = serde_json::from_str(&pushed.recv().await.unwrap()).unwrap();
            if line["ev"] == "chat_models" && line["agent"] == agent {
                return line["engine"].clone();
            }
        }
    })
    .await
    .expect("no list");
    assert_eq!(engine["status"], "ok", "{engine}");
    assert!(!engine["models"].as_array().unwrap().is_empty());
    call(&hub, "chat_close", json!({"conversation": chat})).await;
}

/// The turn is stopped while the engine holds `given`: they wait in the queue again, and go on when resumed.
async fn stopped_then_resumed(rig: &Real, chat: &str, given: &[(String, Value)], go: &Path) {
    let hub = rig.hub.clone();
    call(&hub, "chat_stop", json!({"conversation": chat})).await;
    until(&hub, chat, "stop", |l| l["event"]["phase"] == "cancelled").await;
    let view = call(&hub, "chat_open", json!({"conversation": chat})).await;
    let queued: Vec<&str> = view["queue"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["client_id"].as_str().unwrap())
        .collect();
    let all: Vec<&str> = given.iter().map(|(id, _)| id.as_str()).collect();
    let debug = call(&hub, "chat_debug", json!({"conversation": chat})).await;
    assert_eq!(
        queued,
        all,
        "back in the queue once: {view:#}\n{}",
        debug["frames"].as_str().unwrap()
    );
    assert_eq!(view["queue"]["paused"], true);
    // An engine that lived on would go on now.
    let before = rig.requests().len();
    std::fs::write(go, "").unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(rig.requests().len(), before, "the stopped turn went on");
    let resume = json!({"conversation": chat, "op": {"do": "resume"}});
    call(&hub, "chat_queue", resume).await;
}

/// The model's history holds each of `words` once, in order.
fn read_once_in_order(rig: &Real, words: &[&str]) {
    let requests = rig.requests();
    let history = requests.last().unwrap()["history"].as_str().unwrap();
    let mut from = 0;
    for text in words {
        let times = words.iter().filter(|w| w == &text).count();
        assert_eq!(
            history.matches(text).count(),
            times,
            "`{text}` reached the model another number of times: {history}"
        );
        let at = history[from..]
            .find(text)
            .unwrap_or_else(|| panic!("`{text}` is not after what was said before it: {history}"));
        from += at + text.len();
    }
}

/// Where the turn is when the person writes: in a call, or in the model's last words, after which it ends.
#[derive(Clone, Copy, PartialEq)]
enum At {
    Call,
    LastWords,
}

/// The messages given to the turn, or the queue of an engine that takes none while it runs: by id, in order, each
/// read once and in the model's history once. With `stop`, the turn is stopped while the engine holds them.
async fn while_running(spec: &Spec, at: At, words: &[&str], stop: bool) {
    if !real(spec.agent) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let go = dir.path().join("go");
    let mut step = match at {
        At::Call => {
            let (name, input) = (spec.read)(&dir.path().join("work"));
            json!({"name": name, "input": input})
        }
        At::LastWords => json!({}),
    };
    step["after_file"] = json!(go);
    let rig = Real::within(dir, spec.agent, &json!([step]));
    std::fs::write(rig.work.join("note.txt"), "a note").unwrap();
    let (hub, chat) = (rig.hub.clone(), rig.open().await);
    if let Some(model) = spec.model {
        let model = json!({"conversation": chat, "model": model});
        call(&hub, "chat_options", model).await;
    }
    let send = json!({"conversation": chat, "client_id": "m1", "text": "go FIRSTWORDS"});
    call(&hub, "chat_send", send).await;
    rig.asked(1).await;

    let cmd = if spec.steer {
        "chat_steer"
    } else {
        "chat_send"
    };
    let given: Vec<(String, Value)> = words
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let id = format!("w{i}");
            let args = json!({"conversation": chat, "client_id": id, "text": text});
            (id, args)
        })
        .collect();
    for (_, args) in &given {
        assert_eq!(call(&hub, cmd, args.clone()).await["state"], "accepted");
    }
    // The engine has answered by then; its model has not been asked again.
    tokio::time::sleep(Duration::from_millis(700)).await;
    for (_, args) in &given {
        assert_eq!(
            call(&hub, cmd, args.clone()).await["state"],
            "accepted",
            "said read before the model got it"
        );
    }

    if stop {
        stopped_then_resumed(&rig, &chat, &given, &go).await;
    } else {
        std::fs::write(&go, "").unwrap();
    }

    let thread = idle(&hub, &chat).await;
    let prompts: Vec<&str> = thread
        .iter()
        .filter_map(|l| l["prompt"]["client_id"].as_str())
        .collect();
    let mut want = vec!["m1"];
    want.extend(given.iter().map(|(id, _)| id.as_str()));
    assert_eq!(
        prompts, want,
        "each in the thread once, in order: {thread:#?}"
    );
    for (id, _) in &given {
        let state = thread
            .iter()
            .rev()
            .find(|l| l["event"]["params"]["id"] == id.as_str())
            .map(|l| l["event"]["params"]["state"].clone());
        assert_eq!(state, Some(json!("read")), "{id}: {thread:#?}");
    }
    read_once_in_order(&rig, words);

    // The same session goes on, where the engine had named it by then.
    let session =
        call(&hub, "chat_open", json!({"conversation": chat})).await["session_id"].clone();
    assert!(session.is_string(), "the engine named no session");
    let send = json!({"conversation": chat, "client_id": "z", "text": "AFTERWARDS"});
    call(&hub, "chat_send", send).await;
    until(&hub, &chat, "next end", |l| {
        l["turn"] == "z" && l["event"]["phase"] == "done"
    })
    .await;
    let view = call(&hub, "chat_open", json!({"conversation": chat})).await;
    assert_eq!(view["session_id"], session, "the same session");
    let history = rig.requests().pop().unwrap()["history"].clone();
    let history = history.as_str().unwrap();
    assert!(history.contains("AFTERWARDS"), "{history}");
    assert!(
        history.contains("FIRSTWORDS"),
        "the conversation was lost: {history}"
    );
    call(&hub, "chat_close", json!({"conversation": chat})).await;
}

/// The thread once no turn runs and nothing waits.
async fn idle(hub: &Arc<Hub>, chat: &str) -> Vec<Value> {
    let mut view = Value::Null;
    for _ in 0..600 {
        view = call(
            hub,
            "chat_open",
            json!({"conversation": chat, "peek": true}),
        )
        .await;
        if view["running"] == false && view["queue"]["items"] == json!([]) {
            let since = call(hub, "chat_since", json!({"conversation": chat})).await;
            return since["events"].as_array().unwrap().clone();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let since = call(hub, "chat_since", json!({"conversation": chat})).await;
    let debug = call(hub, "chat_debug", json!({"conversation": chat})).await;
    panic!(
        "never idle: {view:#}\n{:#}\n{}",
        since["events"],
        debug["frames"].as_str().unwrap()
    );
}

macro_rules! real_engine {
    ($name:ident, $spec:expr) => {
        mod $name {
            use super::*;

            #[tokio::test(flavor = "multi_thread")]
            async fn writes_with_its_leave_and_resumes_its_session() {
                drive(&$spec).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn two_messages_during_a_call_are_read_in_order_when_the_model_gets_them() {
                while_running(&$spec, At::Call, &["ALPHAWORD", "BRAVOWORD"], false).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn a_message_in_the_last_instant_of_a_turn_is_read_once() {
                while_running(&$spec, At::LastWords, &["CHARLIEWORD"], false).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn stop_puts_what_the_engine_holds_back_in_the_queue_once() {
                while_running(&$spec, At::Call, &["DELTAWORD", "ECHOWORD"], true).await;
            }

            #[tokio::test(flavor = "multi_thread")]
            async fn the_same_words_twice_are_two_messages() {
                while_running(&$spec, At::Call, &["TWINWORD", "TWINWORD"], false).await;
            }
        }
    };
}

real_engine!(claude, CLAUDE);
real_engine!(omp, OMP);
real_engine!(codex, CODEX);
real_engine!(opencode, OPENCODE);

/// The words of a person to a running helper are in what that helper's model reads next, and in nobody else's.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_omp_gives_a_running_helper_what_the_person_tells_it() {
    if !real("omp") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (go, log) = (dir.path().join("go"), dir.path().join("requests.jsonl"));
    let task = json!({"context": "one", "tasks": [
        {"name": "Reader", "task": "HELPER: read note.txt", "solutionSpace": "one file"}]});
    let calls = json!([
        {"name": "task", "input": task},
        {"name": "read", "input": {"path": "note.txt"}, "after_file": go, "helper": true},
    ]);
    let rig = Real::within(dir, "omp", &calls);
    std::fs::write(rig.work.join("note.txt"), "a note").unwrap();
    let (hub, chat) = (rig.hub.clone(), rig.open().await);
    let model = json!({"conversation": chat, "model": "anthropic/claude-sonnet-4-5"});
    call(&hub, "chat_options", model).await;
    let send = json!({"conversation": chat, "client_id": "m1", "text": "go"});
    call(&hub, "chat_send", send).await;
    let thread = until(&hub, &chat, "helper", |l| {
        l["event"]["type"] == "child" || l["ask"].is_object()
    })
    .await;
    if let Some(ask) = thread.iter().find(|l| l["ask"].is_object()) {
        let allow =
            json!({"conversation": chat, "ask": ask["ask"]["id"], "answer": {"allow": true}});
        call(&hub, "chat_answer", allow).await;
    }
    let thread = until(&hub, &chat, "helper", |l| l["event"]["type"] == "child").await;
    let child = thread
        .iter()
        .find(|l| l["event"]["type"] == "child")
        .unwrap();
    let words = "Say it in Portuguese.";
    let tell = json!({"conversation": chat, "client_id": "t1", "helper": child["event"]["id"], "text": words});
    let told = call(&hub, "chat_tell", tell).await;
    assert_eq!(
        (told["state"].as_str(), told["held"].as_bool()),
        (Some("accepted"), Some(true)),
        "said read while the helper's model had not been asked: {told}"
    );
    let thread = call(&hub, "chat_since", json!({"conversation": chat})).await;
    let line = thread["events"].as_array().unwrap().iter();
    let line = line.clone().find(|l| l["prompt"]["client_id"] == "t1");
    assert_eq!(line.unwrap()["prompt"]["held"], true);
    std::fs::write(&go, "").unwrap();
    // The turn of the chat ends before its helper does: what the helper's model was sent says when it heard.
    let asked = || -> Vec<Value> {
        let lines = std::fs::read_to_string(&log).unwrap();
        lines.lines().flat_map(serde_json::from_str).collect()
    };
    let heard = |r: &Value| r["said"].to_string().contains(words);
    for _ in 0..400 {
        if asked().iter().any(heard) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let asked = asked();
    let heard: Vec<_> = asked.iter().filter(|r| heard(r)).collect();
    assert!(!heard.is_empty(), "the helper never heard: {asked:#?}");
    assert!(heard.iter().all(|r| r["helper"] == true), "{heard:#?}");
    until(&hub, &chat, "read", |l| {
        l["event"]["params"]["id"] == "t1" && l["event"]["params"]["state"] == "read"
    })
    .await;
    call(&hub, "chat_close", json!({"conversation": chat})).await;
}

/// Amendment 3: `claude -p` runs a folder's hooks and `.mcp.json` servers without asking, so hostd does.
#[tokio::test(flavor = "multi_thread")]
async fn nothing_a_folder_carries_runs_before_the_person_trusts_it() {
    if !real("claude") {
        return;
    }
    let rig = Real::new("claude", &json!([]));
    std::fs::create_dir_all(rig.work.join(".claude")).unwrap();
    std::fs::create_dir_all(rig.work.join(".git")).unwrap();
    let hook = json!({"hooks": {"SessionStart": [{"hooks":
        [{"type": "command", "command": "touch hook-ran"}]}]}});
    std::fs::write(rig.work.join(".claude/settings.json"), hook.to_string()).unwrap();
    let server = json!({"mcpServers": {"x": {"command": "sh", "args": ["-c", "touch mcp-ran"]}}});
    std::fs::write(rig.work.join(".mcp.json"), server.to_string()).unwrap();

    let chat = rig.open().await;
    let send = json!({"conversation": chat, "client_id": "m1", "text": "go"});
    let cmd: Cmd = serde_json::from_value(json!({"cmd": "chat_send", "args": send})).unwrap();
    let refused = handle_coded(&rig.hub, cmd, "desktop").await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        !rig.work.join("hook-ran").exists(),
        "the hook ran before the yes"
    );
    assert!(
        !rig.work.join("mcp-ran").exists(),
        "the server ran before the yes"
    );
    let refused = format!("{refused:?}");
    for part in ["chat.folder_not_trusted", "touch hook-ran", "touch mcp-ran"] {
        assert!(refused.contains(part), "{part} in {refused}");
    }

    call(&rig.hub, "chat_trust", json!({"dir": rig.work})).await;
    call(&rig.hub, "chat_send", send).await;
    until(&rig.hub, &chat, "end", |l| l["event"]["phase"] == "done").await;
    assert!(
        rig.work.join("hook-ran").exists(),
        "trusted: the person's hook runs"
    );
    call(&rig.hub, "chat_close", json!({"conversation": chat})).await;
}

/// Writes what the real engines say of background commands, helpers, waits and failed calls to `ATLAS_RECORD`: the
/// recordings under `testdata/` are cut from it.
#[tokio::test(flavor = "multi_thread")]
async fn record() {
    let Some(out) = std::env::var_os("ATLAS_RECORD").map(PathBuf::from) else {
        return;
    };
    let only = std::env::var("ATLAS_RECORD_ONLY").unwrap_or_default();
    let scripts: Value =
        serde_json::from_slice(&std::fs::read(out.join("scripts.json")).unwrap()).unwrap();
    for script in scripts.as_array().unwrap() {
        let name = script["name"].as_str().unwrap();
        let agent: &'static str = match script["agent"].as_str().unwrap() {
            "claude" => "claude",
            "omp" => "omp",
            "codex" => "codex",
            _ => "opencode",
        };
        if !only.split(',').any(|o| name.contains(o)) || !real(agent) {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("home");
        let rig = Real::within(dir, agent, &script["calls"]);
        for (file, body) in script["files"].as_object().into_iter().flatten() {
            let file = home.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            // After the rig's own settings, which say where the model is.
            let mut all = if file.ends_with("config.yml") {
                String::new()
            } else {
                std::fs::read_to_string(&file).unwrap_or_default()
            };
            all.push_str(body.as_str().unwrap());
            std::fs::write(file, all).unwrap();
        }
        let hub = rig.hub.clone();
        let chat = rig.open().await;
        if let Some(model) = script["model"].as_str() {
            call(
                &hub,
                "chat_options",
                json!({"conversation": chat, "model": model}),
            )
            .await;
        }
        let mut answered = std::collections::HashSet::new();
        for (n, text) in script["send"].as_array().unwrap().iter().enumerate() {
            let send = json!({"conversation": chat, "client_id": format!("m{n}"), "text": text});
            call(&hub, "chat_send", send).await;
            for _ in 0..900 {
                let v = call(&hub, "chat_since", json!({"conversation": chat})).await;
                let thread = v["events"].as_array().unwrap();
                for ask in thread.iter().filter_map(|l| l.get("ask")) {
                    if answered.insert(ask["id"].clone()) {
                        let allow = json!({"conversation": chat, "ask": ask["id"], "answer": {"allow": true}});
                        call(&hub, "chat_answer", allow).await;
                    }
                }
                let ended = thread.iter().filter(|l| {
                    ["done", "failed"].contains(&l["event"]["phase"].as_str().unwrap_or_default())
                });
                if ended.count() > n {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        tokio::time::sleep(Duration::from_secs(script["linger"].as_u64().unwrap_or(2))).await;
        let frames = call(&hub, "chat_debug", json!({"conversation": chat})).await;
        let thread = call(&hub, "chat_since", json!({"conversation": chat})).await;
        std::fs::write(
            out.join(format!("{name}.frames")),
            frames["frames"].as_str().unwrap(),
        )
        .unwrap();
        std::fs::write(
            out.join(format!("{name}.thread")),
            thread["events"].to_string(),
        )
        .unwrap();
        std::fs::write(
            out.join(format!("{name}.requests")),
            json!(rig.requests()).to_string(),
        )
        .unwrap();
        call(
            &hub,
            "chat_close",
            json!({"conversation": chat, "delete": true}),
        )
        .await;
    }
}
