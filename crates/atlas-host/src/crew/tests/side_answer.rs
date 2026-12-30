//! A message to a crewmate that cannot start it now is answered at once beside the work (`runner::side`): a real hostd, a
//! fake engine whose turn holds until the test lets it go, and a fake one-shot for the side conversation.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::fixture::{create_crewmate, daemon, fake_agent, hub_of, stop_daemon, wait_task_state};
use super::slot_limits::{Guard, task_of};
use crate::HostClient;
use crate::crew::members::Role;

const HANG: Duration = atlas_core::scaling::HANG;

/// The fake engine and side conversation of one test. Files under `log`: `turns/` one per engine turn (its prompt),
/// `asked/` one per side question (its arguments), `go` lets held turns end, `say` is what the side answers, `block`
/// holds the side answer until `unblock`.
struct Fakes {
    _g: Guard,
    tmp: tempfile::TempDir,
    log: PathBuf,
}

impl Drop for Fakes {
    fn drop(&mut self) {
        crate::crew::runner::set_test_summarizer_bin(None);
    }
}

impl Fakes {
    async fn new() -> Self {
        let g = Guard::new().await;
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("log");
        std::fs::create_dir_all(log.join("turns")).unwrap();
        std::fs::create_dir_all(log.join("asked")).unwrap();
        let l = log.display();
        // A turn writes its transcript as a real engine does, holds on `HOLD`, and ends on a question card on `ASKME`.
        let engine = fake_agent(
            tmp.path(),
            "engine",
            &format!(
                r#"for a; do p="$a"; done
echo "transcript of turn $$" >> {l}/transcript
printf '%s' "$p" > {l}/turn-$$
mv {l}/turn-$$ {l}/turns/$$
case "$p" in *HOLD*) while [ ! -f {l}/go ]; do sleep 0.02; done;; esac
case "$p" in
*ASKME*) echo '{{"result":"ATLAS_ACTION: {{\"kind\":\"input\",\"label\":\"Which value?\"}}","session_id":"s1"}}';;
*) echo '{{"result":"worked","session_id":"s1"}}';;
esac"#
            ),
        );
        let side = fake_agent(
            tmp.path(),
            "side",
            &format!(
                r#"env | grep -E '^(ANTHROPIC_API_KEY|DEPLOY_PASSWORD)=' | sort > {l}/env
printf '%s\n' "$@" > {l}/asked/$$
while [ -f {l}/block ] && [ ! -f {l}/unblock ]; do sleep 0.02; done
[ -f {l}/broken ] && exit 1
cat {l}/say"#
            ),
        );
        crate::crew::engine::set_test_engine_bin(Some(&engine.to_string_lossy()));
        crate::crew::runner::set_test_summarizer_bin(Some(&side.to_string_lossy()));
        Self { _g: g, tmp, log }
    }

    fn dir(&self) -> PathBuf {
        self.tmp.path().join("hostd")
    }

    /// The side conversation answers `(route, answer)` for message 1, 2, …
    fn says(&self, replies: &[(&str, &str)]) {
        let messages: Vec<Value> = replies
            .iter()
            .enumerate()
            .map(|(i, (route, answer))| json!({"n": i + 1, "route": route, "answer": answer}))
            .collect();
        let result = json!({"messages": messages}).to_string();
        let out = json!({"result": result, "usage": {"input_tokens": 40, "output_tokens": 7}});
        std::fs::write(self.log.join("say"), out.to_string()).unwrap();
    }

    fn touch(&self, name: &str) {
        std::fs::write(self.log.join(name), "").unwrap();
    }

    fn read_all(&self, sub: &str) -> Vec<String> {
        let mut files: Vec<_> = std::fs::read_dir(self.log.join(sub))
            .unwrap()
            .map(|e| std::fs::read_to_string(e.unwrap().path()).unwrap())
            .collect();
        files.sort();
        files
    }

    async fn crewmate(&self, client: &HostClient, name: &str, engine: &str) -> String {
        let work = self.tmp.path().join(format!("work-{name}"));
        std::fs::create_dir_all(&work).unwrap();
        client
            .call(
                "crewmate_create",
                json!({"name": name, "role": "shop developer", "agent": engine, "approval": "auto",
                       "engine": {"kind": engine}, "workdir": work}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }
}

async fn say(client: &HostClient, id: &str, prompt: &str, route: Option<&str>) -> Value {
    let mut args = json!({"id": id, "prompt": prompt, "source": "desktop"});
    if let Some(route) = route {
        args["route"] = json!(route);
    }
    client.call("crewmate_task", args).await.unwrap()["task"].clone()
}

fn id_of(task: &Value) -> String {
    task["id"].as_str().unwrap().to_string()
}

async fn until(client: &HostClient, id: &str, task: &str, ok: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let t = task_of(client, id, task).await;
        if ok(&t) {
            return t;
        }
        assert!(start.elapsed() < HANG, "never got there: {t}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn settled(client: &HostClient, id: &str, task: &str) -> Value {
    until(client, id, task, |t| {
        t["side"]["state"] == "answered" || t["side"]["state"] == "unanswered"
    })
    .await
}

/// A crewmate with a turn that does not end until `go`.
async fn busy_crewmate(f: &Fakes, client: &HostClient) -> (String, String) {
    let id = f.crewmate(client, "Rui", "claude").await;
    let running = id_of(&say(client, &id, "HOLD fix the coupon", None).await);
    let start = Instant::now();
    while f.read_all("turns").is_empty() {
        assert!(start.elapsed() < HANG, "the turn never started");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    (id, running)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_to_a_busy_crewmate_is_answered_without_running_and_the_work_is_untouched() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let (id, running) = busy_crewmate(&f, &client).await;
    let transcript = std::fs::read(f.log.join("transcript")).unwrap();
    let sessions = f.dir().join("crew").join(&id).join("sessions");
    let listed = |dir: &Path| -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().path())
            .map(|p| (p.display().to_string(), std::fs::read(&p).unwrap()))
            .collect();
        v.sort();
        v
    };
    let before = listed(&sessions);

    f.says(&[("now", "Still on the coupon.")]);
    let sent = say(&client, &id, "are you still on the coupon?", Some("auto")).await;
    // The receipt is in the reply to the send itself.
    assert_eq!(sent["side"]["state"], "answering", "{sent}");
    assert_eq!(sent["side"]["why"], "working", "{sent}");
    assert_eq!(sent["side"]["doing"], "HOLD fix the coupon", "{sent}");

    let answered = until(&client, &id, &id_of(&sent), |t| t["state"] == "done").await;
    assert_eq!(answered["reply"], "Still on the coupon.", "{answered}");
    assert_eq!(answered["side"]["route"], "now", "{answered}");
    assert_eq!(task_of(&client, &id, &running).await["state"], "running");

    assert_eq!(f.read_all("turns").len(), 1, "the message ran as a task");
    assert_eq!(std::fs::read(f.log.join("transcript")).unwrap(), transcript);
    assert_eq!(listed(&sessions), before);
    let asked = f.read_all("asked").remove(0);
    let args: Vec<&str> = asked.lines().collect();
    assert!(args.contains(&"--no-session-persistence"), "{asked}");
    assert!(!args.contains(&"--resume"), "{asked}");
    // What it was told: the running request, and the question.
    assert!(asked.contains("HOLD fix the coupon"), "{asked}");
    assert!(asked.contains("are you still on the coupon?"), "{asked}");
    let usage = client
        .call("crewmate_usage", json!({"id": id}))
        .await
        .unwrap();
    assert!(usage.to_string().contains("40"), "{usage}");
    f.touch("go");
}

#[tokio::test(flavor = "multi_thread")]
async fn work_sent_to_a_busy_crewmate_gets_a_word_now_and_runs_after_with_the_persons_own_words() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let (id, running) = busy_crewmate(&f, &client).await;
    // "only answer it" from the model is overruled by what the sender asked.
    f.says(&[("now", "I will write it after the coupon.")]);
    let sent = say(
        &client,
        &id,
        "write the release note for 2.4",
        Some("after"),
    )
    .await;
    let t = settled(&client, &id, &id_of(&sent)).await;
    assert_eq!(t["state"], "queued", "{t}");
    assert_eq!(t["side"]["route"], "after", "{t}");
    assert_eq!(
        t["side"]["answer"], "I will write it after the coupon.",
        "{t}"
    );

    f.touch("go");
    wait_task_state(&client, &id, &running, "done", HANG).await;
    wait_task_state(&client, &id, &id_of(&sent), "done", HANG).await;
    let turns = f.read_all("turns");
    assert_eq!(turns.len(), 2);
    assert!(
        turns
            .iter()
            .any(|p| p.contains("write the release note for 2.4")),
        "{turns:?}"
    );
    assert_eq!(
        task_of(&client, &id, &id_of(&sent)).await["reply"],
        "worked"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_sent_together_are_answered_by_one_conversation_each_with_its_own_route() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let (id, _) = busy_crewmate(&f, &client).await;
    f.says(&[("now", "Yes."), ("after", "After the coupon.")]);
    let (a, b) = tokio::join!(
        say(&client, &id, "first: all good?", Some("auto")),
        say(&client, &id, "second: rename the cart", Some("auto")),
    );
    let a = settled(&client, &id, &id_of(&a)).await;
    let b = settled(&client, &id, &id_of(&b)).await;
    assert_eq!(f.read_all("asked").len(), 1);
    // Whichever arrived first is message 1.
    let mut answers = [
        (a["side"]["answer"].clone(), a["state"].clone()),
        (b["side"]["answer"].clone(), b["state"].clone()),
    ];
    answers.sort_by_key(|x| x.0.to_string());
    assert_eq!(
        answers,
        [
            (json!("After the coupon."), json!("queued")),
            (json!("Yes."), json!("done"))
        ]
    );
    f.touch("go");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_waiting_for_a_slot_of_the_server_still_answers() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    client
        .call("crew_settings_set", json!({"max_agents": 1}))
        .await
        .unwrap();
    let _ = busy_crewmate(&f, &client).await;
    let other = f.crewmate(&client, "Edu", "claude").await;
    f.says(&[("now", "I am free, the server is not.")]);
    let sent = say(&client, &other, "can you hear me?", Some("auto")).await;
    assert_eq!(sent["side"]["why"], "server_busy", "{sent}");
    let t = until(&client, &other, &id_of(&sent), |t| t["state"] == "done").await;
    assert_eq!(t["reply"], "I am free, the server is not.", "{t}");
    f.touch("go");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_parked_on_a_question_still_answers() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let id = f.crewmate(&client, "Bia", "claude").await;
    let asking = id_of(&say(&client, &id, "ASKME about shipping", None).await);
    wait_task_state(&client, &id, &asking, "waiting_action", HANG).await;
    f.says(&[("now", "I am waiting for the value from you.")]);
    let sent = say(&client, &id, "why did you stop?", Some("auto")).await;
    assert_eq!(sent["side"]["why"], "card", "{sent}");
    let t = until(&client, &id, &id_of(&sent), |t| t["state"] == "done").await;
    assert_eq!(t["reply"], "I am waiting for the value from you.", "{t}");
    assert!(f.read_all("asked")[0].contains("Which value?"));
    assert_eq!(
        task_of(&client, &id, &asking).await["state"],
        "waiting_action"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_with_no_answer_keeps_its_receipt_and_runs_after() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let (id, _) = busy_crewmate(&f, &client).await;
    f.touch("broken");
    let failed = say(&client, &id, "are you there?", Some("now")).await;
    let failed = settled(&client, &id, &id_of(&failed)).await;
    assert_eq!(failed["state"], "queued", "{failed}");
    assert_eq!(failed["side"]["reason"], "failed", "{failed}");

    // An engine with no tool-free one-shot is never asked.
    let codex = f.crewmate(&client, "Noa", "codex").await;
    let running = id_of(&say(&client, &codex, "HOLD review", None).await);
    wait_task_state(&client, &codex, &running, "running", HANG).await;
    let asked = f.read_all("asked").len();
    let sent = say(&client, &codex, "how far are you?", Some("auto")).await;
    assert_eq!(sent["side"]["why"], "working", "{sent}");
    let t = settled(&client, &codex, &id_of(&sent)).await;
    assert_eq!(t["side"]["reason"], "no_engine", "{t}");
    assert_eq!(t["state"], "queued", "{t}");
    assert_eq!(f.read_all("asked").len(), asked);

    f.touch("go");
    wait_task_state(&client, &id, &id_of(&failed), "done", HANG).await;
    wait_task_state(&client, &codex, &id_of(&t), "done", HANG).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_between_the_receipt_and_the_answer_asks_again_and_loses_nothing() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let (id, running) = busy_crewmate(&f, &client).await;
    f.touch("block");
    f.says(&[("now", "Back again.")]);
    let sent = say(&client, &id, "still there?", Some("auto")).await;
    let start = Instant::now();
    while f.read_all("asked").is_empty() {
        assert!(start.elapsed() < HANG, "never asked");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    stop_daemon(client, &f.dir()).await;
    f.touch("unblock");
    let client = daemon(&f.dir()).await;
    let t = until(&client, &id, &id_of(&sent), |t| t["state"] == "done").await;
    assert_eq!(t["reply"], "Back again.", "{t}");
    f.touch("go");
    wait_task_state(&client, &id, &running, "done", HANG).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_cancelled_while_it_is_being_answered_stays_cancelled_and_never_runs() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let (id, running) = busy_crewmate(&f, &client).await;
    f.touch("block");
    f.says(&[("after", "Later.")]);
    let sent = id_of(&say(&client, &id, "never mind this", Some("auto")).await);
    client
        .call("crewmate_cancel", json!({"id": id, "task": sent}))
        .await
        .unwrap();
    f.touch("unblock");
    f.touch("go");
    wait_task_state(&client, &id, &running, "done", HANG).await;
    // A later message is answered or run after it: the cancelled one must have had its chance to run by then.
    let next = id_of(&say(&client, &id, "after all that", None).await);
    wait_task_state(&client, &id, &next, "done", HANG).await;
    let t = task_of(&client, &id, &sent).await;
    assert_eq!(t["state"], "cancelled", "{t}");
    assert!(
        !f.read_all("turns")
            .iter()
            .any(|p| p.contains("never mind this"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_crewmate_and_a_client_that_asks_for_nothing_are_as_they_were() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let id = f.crewmate(&client, "Lia", "claude").await;
    let idle = say(&client, &id, "add a test", Some("auto")).await;
    assert!(idle.get("side").is_none(), "{idle}");
    wait_task_state(&client, &id, &id_of(&idle), "done", HANG).await;

    let held = id_of(&say(&client, &id, "HOLD more", None).await);
    wait_task_state(&client, &id, &held, "running", HANG).await;
    let old = say(&client, &id, "and then?", None).await;
    assert!(old.get("side").is_none(), "{old}");
    assert_eq!(old["state"], "queued", "{old}");
    assert!(f.read_all("asked").is_empty());
    f.touch("go");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_viewer_cannot_send_and_the_card_of_a_viewer_holds_no_memory_commands_or_results() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let hub = hub_of(&f.dir()).await;
    let id = create_crewmate(&client, "Sol").await;
    client
        .call(
            "crewmate_memory_set",
            json!({"id": id, "text": "the coupon rule is secret"}),
        )
        .await
        .unwrap();
    super::members::member(&client, &hub, "Vi", "viewer", None, "node-v").await;
    let viewer = super::members::connection_of(&hub, "node-v");
    let refused = super::members::run(
        &hub,
        viewer,
        "crewmate_task",
        json!({"id": id, "prompt": "hi", "source": "phone", "route": "auto"}),
    )
    .await;
    assert!(refused.is_err(), "{refused:?}");
    let tasks = client
        .call("crewmate_tasks", json!({"id": id}))
        .await
        .unwrap();
    assert_eq!(tasks["tasks"], json!([]), "{tasks}");

    let crewmate = hub.crew.store.load_crewmate(&id).unwrap();
    let card = |role| crate::crew::runner::side::now_card(&hub, &crewmate, None, role).to_string();
    assert!(card(Role::Operator).contains("the coupon rule is secret"));
    assert!(!card(Role::Viewer).contains("the coupon rule is secret"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_side_conversation_gets_the_engines_sign_in_and_no_other_secret() {
    let f = Fakes::new().await;
    let client = daemon(&f.dir()).await;
    let id = f.crewmate(&client, "Rui", "claude").await;
    for (key, value) in [
        ("ANTHROPIC_API_KEY", "sk-side-test"),
        ("DEPLOY_PASSWORD", "hunter2-deploy"),
    ] {
        client
            .call(
                "crewmate_secret_set",
                json!({"id": id, "key": key, "value": value, "mode": "env"}),
            )
            .await
            .unwrap();
    }
    f.says(&[("now", "Here.")]);
    let sent = say(&client, &id, "there?", Some("now")).await;
    until(&client, &id, &id_of(&sent), |t| t["state"] == "done").await;
    assert_eq!(
        std::fs::read_to_string(f.log.join("env")).unwrap(),
        "ANTHROPIC_API_KEY=sk-side-test\n"
    );
    let read = client
        .call("crewmate_audit", json!({"id": id, "kind": "secret_read"}))
        .await
        .unwrap();
    assert_eq!(read["entries"].as_array().unwrap().len(), 1, "{read}");
    assert_eq!(read["entries"][0]["name"], "ANTHROPIC_API_KEY", "{read}");
}
