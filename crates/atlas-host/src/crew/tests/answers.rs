//! A card takes ONE answer: the first one is accepted and moves the task on, and any other is refused out loud.
//! Incident: #524 (a `choose` card stayed live after its first answer, so a second click returned `{}` and was
//! dropped, while the stored answer stayed the first one).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, log_live_task, log_task,
    use_agent_bin, wait_task_state,
};
use crate::HostClient;

const CHOOSE: &str = r#"Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"A\",\"B\"]}"#;

/// The question that follows an answer: another text, so the second card can be told from the first.
const CHOOSE_AGAIN: &str = r#"Again?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Again?\",\"options\":[\"A\",\"B\"]}"#;

/// An omp that asks a `choose` question on each of its first `asks` turns (the second one, "Again?", is the question
/// that follows an answer) and finishes on the next, writing each prompt it was given to `<dir>/run/prompt.<n>`.
fn asking_omp(dir: &Path, asks: u32) -> PathBuf {
    let run = dir.join("run");
    std::fs::create_dir_all(&run).unwrap();
    fake_agent(
        dir,
        "omp",
        &format!(
            r#"d="{d}"
read -r prompt
n=$(ls "$d" | grep -c '^prompt\.')
printf '%s\n' "$prompt" > "$d/prompt.$n"
if [ "$n" = 0 ]; then
  printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"{CHOOSE}"}}]}}'
elif [ "$n" -lt {asks} ]; then
  printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"{CHOOSE_AGAIN}"}}]}}'
else
  printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"all answered"}}]}}'
fi
printf '%s\n' '{{"type":"prompt_result","id":"r1"}}'
read -r _state
printf '%s\n' '{{"type":"response","id":"g","data":{{"sessionFile":"/s.jsonl"}}}}'"#,
            d = run.display()
        ),
    )
}

/// An omp whose first turn asks a `choose` question and whose second turn (the answer) works until
/// `<dir>/release` exists, writing each prompt it was given to `<dir>/prompt.<n>`.
pub(super) fn choosing_omp(dir: &Path) -> PathBuf {
    let run = dir.join("run");
    std::fs::create_dir_all(&run).unwrap();
    fake_agent(
        dir,
        "omp",
        &format!(
            r#"d="{d}"
read -r prompt
n=$(ls "$d" | grep -c '^prompt\.')
printf '%s\n' "$prompt" > "$d/prompt.$n"
if [ "$n" = 0 ]; then
  printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"{CHOOSE}"}}]}}'
else
  while [ ! -f "$d/release" ]; do sleep 0.05; done
  printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"went with it"}}]}}'
fi
printf '%s\n' '{{"type":"prompt_result","id":"r1"}}'
read -r _state
printf '%s\n' '{{"type":"response","id":"g","data":{{"sessionFile":"/s.jsonl"}}}}'"#,
            d = run.display()
        ),
    )
}

async fn answer(client: &HostClient, id: &str, task: &str, value: &str) -> Result<Value, String> {
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": value}),
        )
        .await
        .map_err(|e| e.to_string())
}

async fn task_json(client: &HostClient, id: &str, task: &str) -> Value {
    let v = client
        .call("crewmate_tasks", json!({"id": id, "limit": 20}))
        .await
        .unwrap();
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == task)
        .unwrap()
        .clone()
}

async fn send(client: &HostClient, id: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "pick", "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

pub(super) struct Engine {
    _lock: tokio::sync::MutexGuard<'static, ()>,
}

impl Engine {
    pub(super) async fn omp(bin: &Path) -> Self {
        Self::of("omp", bin).await
    }

    pub(super) async fn of(kind: &str, bin: &Path) -> Self {
        let lock = lock_agent_bin().await;
        crate::crew::engine::TEST_ENGINE_PROGRAM
            .set(Some((kind.into(), bin.to_string_lossy().into_owned())));
        Self { _lock: lock }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    }
}

// #524: after the owner picked A the task kept saying `waiting_action` with the live card for the whole follow-up
// turn (the runner set `answer` on its own copy and stored nothing), so a second click (B) reached `hostd` with
// nobody waiting, got `{}` back and was dropped. The first answer moves the task to `running` for every client,
// and the second one is refused instead of acknowledged.
#[tokio::test(flavor = "multi_thread")]
async fn an_answered_choose_card_leaves_waiting_and_a_second_answer_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = choosing_omp(tmp.path());
    let _engine = Engine::omp(&bin).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let task = send(&client, &id).await;
    let parked = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(parked["action"]["kind"], "choose", "{parked}");

    answer(&client, &id, &task, "A").await.unwrap();
    // The agent is working on A (it is held until `release`): the stored task says so.
    let working = wait_task_state(&client, &id, &task, "running", Duration::from_secs(10)).await;
    assert_eq!(working["answer"], "A", "{working}");

    // B arrives while the agent works on A: refused, not acknowledged.
    let second = answer(&client, &id, &task, "B").await;
    assert!(
        second.is_err(),
        "the second answer was accepted: {second:?}"
    );

    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["answer"], "A", "{done}");
    let seen = std::fs::read_to_string(tmp.path().join("run/prompt.1")).unwrap();
    assert!(seen.contains("\"A\""), "the agent got A: {seen}");
    assert!(!seen.contains("\"B\""), "and never B: {seen}");
    client.call("shutdown", json!({})).await.ok();
}

// The same card with no waiting runner (it ended, or the server has not picked the wait up): an answer that nobody
// will read is an error, and has none of its side effects. Before, `crewmate_action_answer` returned `{}` for it.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_nobody_is_waiting_for_is_an_error_with_no_side_effects() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Stale").await;
    // A parked task on disk with no runner behind it: what a card is when its runner is gone.
    let store = crate::crew::store::CrewStore::new(&dir);
    let mut t = crate::crew::store::Task::new("test", "pick");
    t.state = crate::crew::store::TaskState::WaitingAction;
    t.action = Some(crate::crew::store::TaskAction::ProvideSecret {
        name: "STALE_KEY".into(),
        label: "Key".into(),
        reason: "r".into(),
    });
    store.append_task(&id, &t).unwrap();

    let r = answer(&client, &id, &t.id, "s3cret").await;
    assert!(r.is_err(), "acknowledged an answer nobody reads: {r:?}");
    assert!(
        !store.secret_env(&id).contains_key("STALE_KEY"),
        "the secret was stored for an answer that was refused"
    );
    client.call("shutdown", json!({})).await.ok();
}

// The terminal runner (no `engine`) had the window too, between the answer and the next run starting.
#[tokio::test(flavor = "multi_thread")]
async fn a_choose_card_of_a_terminal_run_takes_one_answer_too() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done(&CHOOSE.replace("\\n", "\n").replace("\\\"", "\""))
            .script(),
    ));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Pty").await;
    let task = send(&client, &id).await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;

    // The next run is slow, so the answer's follow-up is observable.
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().sleep(3).done("went with it").script(),
    ));
    answer(&client, &id, &task, "A").await.unwrap();
    let second = answer(&client, &id, &task, "B").await;
    assert!(
        second.is_err(),
        "the second answer was accepted: {second:?}"
    );
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["answer"], "A", "{done}");
    assert_eq!(done["result"], "went with it", "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The card is shown the instant it is stored, and an owner who picks at once (a phone already looking at the task, a
// script) must be heard: the runner is ready for the answer before the card can be seen. The pause after the card
// is stored stands for the scheduling gap a loaded machine opens there (it failed once on a slow CI runner).
#[tokio::test(flavor = "multi_thread")]
async fn a_choose_card_of_a_terminal_run_is_answerable_the_moment_it_is_shown() {
    let _bin = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .done(&CHOOSE.replace("\\n", "\n").replace("\\\"", "\""))
            .script(),
    ));
    crate::crew::runner::TEST_PARK_DELAY.set(Some(Duration::from_millis(1500)));
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Pty").await;
    let task = send(&client, &id).await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new().done("went with it").script(),
    ));
    answer(&client, &id, &task, "A")
        .await
        .expect("the answer to a card that was just shown is taken");
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["answer"], "A", "{done}");
    crate::crew::runner::TEST_PARK_DELAY.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The same for an engine run: the card is stored, then the runner goes on to wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn a_choose_card_of_an_engine_run_is_answerable_the_moment_it_is_shown() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = choosing_omp(tmp.path());
    let _engine = Engine::omp(&bin).await;
    crate::crew::runner::TEST_PARK_DELAY.set(Some(Duration::from_millis(1500)));
    let client = daemon(&tmp.path().join("hostd")).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let task = send(&client, &id).await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    answer(&client, &id, &task, "A")
        .await
        .expect("the answer to a card that was just shown is taken");
    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["answer"], "A", "{done}");
    crate::crew::runner::TEST_PARK_DELAY.set(None);
    client.call("shutdown", json!({})).await.ok();
}

/// A crewmate on `choosing_omp` whose runner stays busy for 2.5 s after it stores the card (`TEST_PARK_DELAY`): the
/// card is shown and answered while the runner has not yet taken the answer, which is the window clients see as lag.
async fn parked_on_a_card(tmp: &Path) -> (Engine, HostClient, String, String) {
    let engine = Engine::omp(&choosing_omp(tmp)).await;
    crate::crew::runner::TEST_PARK_DELAY.set(Some(Duration::from_millis(2500)));
    let client = daemon(&tmp.join("hostd")).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let task = send(&client, &id).await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    (engine, client, id, task)
}

/// What the agent was given: the prompts it ran with, in order (`choosing_omp` writes `run/prompt.<n>`).
fn prompts(tmp: &Path) -> Vec<String> {
    let mut files: Vec<_> = std::fs::read_dir(tmp.join("run"))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("prompt."))
        .collect();
    files.sort();
    files
        .iter()
        .map(|n| std::fs::read_to_string(tmp.join("run").join(n)).unwrap())
        .collect()
}

// The runner has not taken the answer yet, so the task still shows the card, waiting and unanswered: a second client
// that answers it with another value is refused, and the agent gets the first answer, once (#1119).
#[tokio::test(flavor = "multi_thread")]
async fn a_second_answer_while_the_runner_has_not_taken_the_first_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let (_engine, client, id, task) = parked_on_a_card(tmp.path()).await;

    answer(&client, &id, &task, "A").await.unwrap();
    let lag = task_json(&client, &id, &task).await;
    assert_eq!(
        lag["state"], "waiting_action",
        "the lag this test is about: {lag}"
    );
    assert!(lag["answer"].is_null(), "{lag}");

    let other = answer(&client, &id, &task, "B").await.unwrap_err();
    assert!(other.contains("not waiting for an answer"), "{other}");
    // What the clients read to show this refusal (`{"ok":false,"error":..}`, a plain text: no code): the reply as
    // hostd's own client took it off the wire. The desktop and the phone tests run their card against this text.
    super::contract::check(
        "crew_action_answer_refused.json",
        &json!({"ok": false, "error": other}),
    );
    // The same value again is refused the same way: a card takes one answer.
    let again = answer(&client, &id, &task, "A").await.unwrap_err();
    assert!(again.contains("not waiting for an answer"), "{again}");

    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["answer"], "A", "{done}");
    let seen = prompts(tmp.path());
    assert_eq!(
        seen.len(),
        2,
        "one turn for the question, one for A: {seen:?}"
    );
    assert!(seen[1].contains("\"A\""), "{seen:?}");
    assert!(!seen.iter().any(|p| p.contains("\"B\"")), "{seen:?}");
    crate::crew::runner::TEST_PARK_DELAY.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// Two clients answer the same card at the same instant: one wins, the other is told, and the agent hears the winner
// only.
#[tokio::test(flavor = "multi_thread")]
async fn two_answers_at_the_same_instant_deliver_one() {
    let tmp = tempfile::tempdir().unwrap();
    let (_engine, client, id, task) = parked_on_a_card(tmp.path()).await;

    let (a, b) = tokio::join!(
        answer(&client, &id, &task, "A"),
        answer(&client, &id, &task, "B")
    );
    let (winner, loser) = match (a, b) {
        (Ok(_), Err(e)) => ("A", e),
        (Err(e), Ok(_)) => ("B", e),
        (a, b) => panic!("exactly one answer is taken: {a:?} / {b:?}"),
    };
    assert!(loser.contains("not waiting for an answer"), "{loser}");

    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["answer"], winner, "{done}");
    let seen = prompts(tmp.path());
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[1].contains(&format!("\"{winner}\"")), "{seen:?}");
    let other = if winner == "A" { "B" } else { "A" };
    assert!(!seen[1].contains(&format!("\"{other}\"")), "{seen:?}");
    crate::crew::runner::TEST_PARK_DELAY.set(None);
    client.call("shutdown", json!({})).await.ok();
}

/// POST `body` to the hook server of the hostd in `dir` and return the reply body.
pub(super) async fn post(dir: &Path, path: &str, body: Value) -> String {
    post_with(dir, None, path, body).await
}

/// [`post`] with a crewmate's own token instead of the global one.
async fn post_with(dir: &Path, token: Option<&str>, path: &str, body: Value) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let env = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    let body = body.to_string();
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", get("ATLAS_HOOK_PORT")))
        .await
        .unwrap();
    let req = format!(
        "POST {path} HTTP/1.1\r\nX-Atlas-Hook-Token: {}\r\nContent-Length: {}\r\n\r\n{body}",
        token.map_or_else(|| get("ATLAS_HOOK_TOKEN"), str::to_string),
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut r = String::new();
    s.read_to_string(&mut r).await.unwrap();
    r.split("\r\n\r\n").nth(1).unwrap_or_default().to_string()
}

// The agent's own `ask_user` card is the same shape: the owner's answer is recorded on the task, and a second one
// used to overwrite it (the agent had already gone on with the first) and answer `{}`.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_user_question_takes_one_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Asker").await;
    let task = log_task(&dir, &id, "task-ask");
    let (d, crewmate) = (dir.clone(), id.clone());
    let asked = tokio::spawn(async move {
        post(
            &d,
            &format!("/crew/{crewmate}/ask"),
            json!({"ask_id": "q1", "question": "Which?", "pane_key": format!("crew:{crewmate}:task-ask"),
                   "options": [{"key": "a", "title": "A"}, {"key": "b", "title": "B"}]}),
        )
        .await
    });
    // Wait until the question is on the task (the agent is blocked on it).
    let start = std::time::Instant::now();
    while task_json(&client, &id, &task).await["ask"]["id"] != "q1" {
        assert!(start.elapsed() < atlas_core::scaling::HANG, "never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let ans = |key: &'static str| {
        client.call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q1", "key": key}),
        )
    };
    ans("a").await.unwrap();
    let reply: Value = serde_json::from_str(&asked.await.unwrap()).unwrap();
    assert_eq!(reply["answer"], "a", "{reply}");

    let second = ans("b").await;
    assert!(second.is_err(), "a second answer was accepted: {second:?}");
    assert_eq!(
        task_json(&client, &id, &task).await["ask"]["answered"],
        json!({"kind": "key", "value": "a"}),
        "the stored answer is the one the agent got"
    );
    client.call("shutdown", json!({})).await.ok();
}

// The sidebar row of a crewmate blocked on its own question says the question (`last.text`), not the prompt that led to
// it: the row is where the owner sees what each crewmate wants. Answered, the question is no longer what it waits for.
#[tokio::test(flavor = "multi_thread")]
async fn a_waiting_ask_user_question_is_the_crewmate_preview_until_answered() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Asker").await;
    let task = log_task(&dir, &id, "task-ask");
    let (d, crewmate) = (dir.clone(), id.clone());
    let asked = tokio::spawn(async move {
        post(
            &d,
            &format!("/crew/{crewmate}/ask"),
            json!({"ask_id": "q1", "question": "Deploy to staging or production?",
                   "pane_key": format!("crew:{crewmate}:task-ask"),
                   "options": [{"key": "s", "title": "Staging"}, {"key": "p", "title": "Production"}]}),
        )
        .await
    });
    let start = std::time::Instant::now();
    while task_json(&client, &id, &task).await["ask"]["id"] != "q1" {
        assert!(start.elapsed() < atlas_core::scaling::HANG, "never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let preview = |list: Value| -> String {
        list["crewmates"]
            .as_array()
            .and_then(|a| a.iter().find(|c| c["id"] == id.as_str()))
            .map(|c| c["last"]["text"].as_str().unwrap_or_default().to_string())
            .unwrap_or_default()
    };

    let waiting = preview(client.call("crewmate_list", json!({})).await.unwrap());
    assert_eq!(waiting, "Deploy to staging or production?");

    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q1", "key": "s"}),
        )
        .await
        .unwrap();
    asked.await.unwrap();
    let answered = preview(client.call("crewmate_list", json!({})).await.unwrap());
    assert_ne!(
        answered, "Deploy to staging or production?",
        "an answered question is still the preview"
    );
    client.call("shutdown", json!({})).await.ok();
}

// #842: every choice card ends with an "Other…" the client adds, so the answer to a `choose` card can be any text the
// owner typed, not only one of its options: hostd hands it to the agent as it is, and records it on the task.
#[tokio::test(flavor = "multi_thread")]
async fn a_choose_card_takes_free_text_that_is_not_one_of_its_options() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = choosing_omp(tmp.path());
    let _engine = Engine::omp(&bin).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let task = send(&client, &id).await;
    let parked = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(parked["action"]["options"], json!(["A", "B"]), "{parked}");

    answer(&client, &id, &task, "Registrar no Cloudflare")
        .await
        .unwrap();
    let working = wait_task_state(&client, &id, &task, "running", Duration::from_secs(10)).await;
    assert_eq!(working["answer"], "Registrar no Cloudflare", "{working}");
    std::fs::write(tmp.path().join("run/release"), "").unwrap();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let seen = std::fs::read_to_string(tmp.path().join("run/prompt.1")).unwrap();
    assert!(
        seen.contains("Registrar no Cloudflare"),
        "the agent got the typed text: {seen}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// The same escape hatch on the agent's own `ask_user` card: typed text is the answer even when the agent said
// `allow_text: false` (the client offers "Other…" whatever it said), and the agent reads it as the answer.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_user_question_takes_typed_text_even_when_the_agent_allowed_none() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Asker").await;
    let task = log_task(&dir, &id, "task-ask");
    let (d, crewmate) = (dir.clone(), id.clone());
    let asked = tokio::spawn(async move {
        post(
            &d,
            &format!("/crew/{crewmate}/ask"),
            json!({"ask_id": "q2", "question": "Which?", "allow_text": false,
                   "pane_key": format!("crew:{crewmate}:task-ask"),
                   "options": [{"key": "a", "title": "A"}]}),
        )
        .await
    });
    let start = std::time::Instant::now();
    while task_json(&client, &id, &task).await["ask"]["id"] != "q2" {
        assert!(start.elapsed() < atlas_core::scaling::HANG, "never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q2", "text": "outro domínio"}),
        )
        .await
        .unwrap();
    let reply: Value = serde_json::from_str(&asked.await.unwrap()).unwrap();
    assert_eq!(reply["answer"], "outro domínio", "{reply}");
    assert_eq!(
        task_json(&client, &id, &task).await["ask"]["answered"],
        json!({"kind": "text", "value": "outro domínio"})
    );
    client.call("shutdown", json!({})).await.ok();
}

// The question is shown on the task the moment it is stored, and an owner who answers at once must be heard: the
// agent's call is already waiting when the question can be seen (#1131). The call is held after it shows the question,
// so an answer in that gap is the one a fast owner sends.
#[tokio::test(flavor = "multi_thread")]
async fn an_ask_user_answer_sent_the_moment_the_question_shows_is_taken() {
    crate::agents::hook_server::TEST_ASK_DELAY.set(Some(Duration::from_millis(1500)));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Asker").await;
    let task = log_task(&dir, &id, "task-ask");
    let (d, crewmate) = (dir.clone(), id.clone());
    let asked = tokio::spawn(async move {
        post(
            &d,
            &format!("/crew/{crewmate}/ask"),
            json!({"ask_id": "q2", "question": "Which?", "allow_text": false,
                   "pane_key": format!("crew:{crewmate}:task-ask"),
                   "options": [{"key": "a", "title": "A"}]}),
        )
        .await
    });
    let start = std::time::Instant::now();
    while task_json(&client, &id, &task).await["ask"]["id"] != "q2" {
        assert!(start.elapsed() < atlas_core::scaling::HANG, "never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let sent = client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "q2", "text": "outro domínio"}),
        )
        .await;
    crate::agents::hook_server::TEST_ASK_DELAY.set(None);
    sent.unwrap();
    let reply: Value = serde_json::from_str(&asked.await.unwrap()).unwrap();
    assert_eq!(reply["answer"], "outro domínio", "{reply}");
    let shown = task_json(&client, &id, &task).await;
    assert_eq!(
        shown["ask"]["answered"],
        json!({"kind": "text", "value": "outro domínio"}),
        "{shown}"
    );
    assert!(
        shown["run"]["waiting_on"].is_null(),
        "nothing left to wait on: {shown}"
    );
    client.call("shutdown", json!({})).await.ok();
}

// A card answered, and the turn that carried the answer asks again: the task parks on the second card (#1001). Before,
// that reply ended the task as `done`, with the raw `ATLAS_ACTION:` line in it and no card for any client.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_asked_after_an_answer_parks_the_task_again() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = asking_omp(tmp.path(), 2);
    let _engine = Engine::omp(&bin).await;
    let client = daemon(&tmp.path().join("hostd")).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Gerente", "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let task = send(&client, &id).await;
    let first = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(first["action"]["kind"], "choose", "{first}");

    answer(&client, &id, &task, "A").await.unwrap();
    // The turn that carried "A" asked again: back to waiting, on the new card with no answer yet. Until the runner
    // takes the answer the task still shows the first card (waiting, unanswered), so the new card is told by what it
    // asks: acting on the first one would answer a card that is already gone.
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    let second = loop {
        let t = task_json(&client, &id, &task).await;
        if t["state"] == "waiting_action"
            && t["answer"].is_null()
            && t["action"]["question"] == "Again?"
        {
            break t;
        }
        assert_ne!(t["state"], "done", "the second card ended the task: {t}");
        assert!(
            std::time::Instant::now() < deadline,
            "never parked again: {t}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(second["action"]["kind"], "choose", "{second}");

    answer(&client, &id, &task, "B").await.unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(
        done["result"]
            .as_str()
            .is_some_and(|r| r.contains("all answered")),
        "{done}"
    );
    let seen = std::fs::read_to_string(tmp.path().join("run/prompt.2")).unwrap();
    assert!(seen.contains("\"B\""), "the third turn got B: {seen}");
    client.call("shutdown", json!({})).await.ok();
}

async fn say_aloud(client: &HostClient, id: &str, task: &str, said: &str) -> Result<Value, String> {
    client
        .call(
            "crewmate_action_answer_voice",
            json!({"id": id, "task": task, "transcript": said}),
        )
        .await
        .map_err(|e| e.to_string())
}

// The voice door shares the card's one waiter with the tap: while the runner has not taken the first answer the card
// still shows, and a spoken answer on top of a tap (or a tap on top of a spoken one) is refused, is not audited as an
// answer, and the agent hears the first one only (#1126).
#[tokio::test(flavor = "multi_thread")]
async fn a_spoken_answer_and_a_tap_on_the_same_card_deliver_one() {
    for spoken_first in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let (_engine, client, id, task) = parked_on_a_card(tmp.path()).await;
        let (first, second) = if spoken_first {
            (("B", say_aloud(&client, &id, &task, "two").await), "A")
        } else {
            (("A", answer(&client, &id, &task, "A").await), "B")
        };
        first.1.unwrap();
        let lag = task_json(&client, &id, &task).await;
        assert_eq!(lag["state"], "waiting_action", "the lag window: {lag}");

        let late = if spoken_first {
            answer(&client, &id, &task, second).await
        } else {
            say_aloud(&client, &id, &task, "two").await
        };
        let late = late.unwrap_err();
        assert!(late.contains("not waiting for an answer"), "{late}");

        std::fs::write(tmp.path().join("run/release"), "").unwrap();
        let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
        assert_eq!(done["answer"], first.0, "{done}");
        let seen = prompts(tmp.path());
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[1].contains(&format!("\"{}\"", first.0)), "{seen:?}");
        assert!(!seen[1].contains(&format!("\"{second}\"")), "{seen:?}");
        let audit = client
            .call(
                "crewmate_audit",
                json!({"id": id, "kind": "card_answered", "limit": 50}),
            )
            .await
            .unwrap();
        let entries = audit["entries"].as_array().unwrap();
        assert_eq!(
            entries.len(),
            usize::from(spoken_first),
            "only a delivered spoken answer is audited: {entries:?}"
        );
        crate::crew::runner::TEST_PARK_DELAY.set(None);
        client.call("shutdown", json!({})).await.ok();
    }
}

// N1: a crewmate's calls in flight are counted whatever the route: past the cap the next is answered `429` with the reason,
// another crewmate is still served, and a place comes back when a call is answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_past_its_calls_in_flight_is_refused_and_another_is_served() {
    crate::agents::hook_server::TEST_LIMITS.set(Some((2, usize::MAX)));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let store = crate::crew::store::CrewStore::new(&dir);
    let (a, b) = (
        create_crewmate(&client, "Asker").await,
        create_crewmate(&client, "Other").await,
    );
    let (task_a, task_b) = (
        log_task(&dir, &a, "task-ask"),
        log_task(&dir, &b, "task-ask"),
    );
    let ask = |who: &str, ask_id: &'static str| {
        let (d, id) = (dir.clone(), who.to_string());
        let token = store.ensure_hook_token(who).unwrap();
        tokio::spawn(async move {
            post_with(
                &d,
                Some(&token),
                &format!("/crew/{id}/ask"),
                json!({"ask_id": ask_id, "question": "Which?", "allow_text": true,
                       "pane_key": format!("crew:{id}:task-ask"), "options": []}),
            )
            .await
        })
    };
    let shown = |who: &str, task: &str, q: &'static str| {
        let (client, who, task) = (&client, who.to_string(), task.to_string());
        async move {
            let start = std::time::Instant::now();
            while task_json(client, &who, &task).await["ask"]["id"] != q {
                assert!(
                    start.elapsed() < atlas_core::scaling::HANG,
                    "never asked {q}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    let first = ask(&a, "q1");
    shown(&a, &task_a, "q1").await;
    let second = ask(&a, "q2");
    shown(&a, &task_a, "q2").await;
    // The third is refused at once, with what is full.
    let refused: Value = serde_json::from_str(&ask(&a, "q3").await.unwrap()).unwrap();
    assert_eq!(refused["reason"], "calls", "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap_or_default()
            .contains("too many"),
        "{refused}"
    );
    // Another crewmate is not counted: its call is served while the first is at its cap.
    let other = ask(&b, "b1");
    shown(&b, &task_b, "b1").await;
    client
        .call(
            "crewmate_answer",
            json!({"id": b, "ask_id": "b1", "text": "a"}),
        )
        .await
        .unwrap();
    other.await.unwrap();
    // One answered gives its place back (the task's card is the latest ask: `q2`).
    client
        .call(
            "crewmate_answer",
            json!({"id": a, "ask_id": "q2", "text": "a"}),
        )
        .await
        .unwrap();
    second.await.unwrap();
    let fourth = ask(&a, "q4");
    shown(&a, &task_a, "q4").await;
    client
        .call(
            "crewmate_answer",
            json!({"id": a, "ask_id": "q4", "text": "a"}),
        )
        .await
        .unwrap();
    fourth.await.unwrap();
    first.abort();
    crate::agents::hook_server::TEST_LIMITS.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// N1: a padded body costs what it parses to, not what it weighs on the wire: with a budget for one such body in flight, a
// second is refused (`bytes`, once its body is read) while the first waits, and admitted once it is answered.
#[tokio::test(flavor = "multi_thread")]
async fn padded_bodies_in_flight_are_held_to_the_byte_budget() {
    // A padded body of 800 bytes parses to about 200 KB with its copies: 250 KB of budget holds one, not two.
    crate::agents::hook_server::TEST_LIMITS.set(Some((100, 250_000)));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let store = crate::crew::store::CrewStore::new(&dir);
    let id = create_crewmate(&client, "Asker").await;
    let task = log_task(&dir, &id, "task-ask");
    let token = store.ensure_hook_token(&id).unwrap();
    let ask = |ask_id: &'static str| {
        let (d, id, token) = (dir.clone(), id.clone(), token.clone());
        tokio::spawn(async move {
            post_with(
                &d,
                Some(&token),
                &format!("/crew/{id}/ask"),
                json!({"ask_id": ask_id, "question": "Which?", "allow_text": true,
                       "pane_key": format!("crew:{id}:task-ask"), "options": [],
                       "pad": vec![0u8; 250]}),
            )
            .await
        })
    };
    let first = ask("p1");
    let start = std::time::Instant::now();
    while task_json(&client, &id, &task).await["ask"]["id"] != "p1" {
        assert!(start.elapsed() < atlas_core::scaling::HANG, "never asked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let refused: Value = serde_json::from_str(&ask("p2").await.unwrap()).unwrap();
    assert_eq!(refused["reason"], "bytes", "{refused}");
    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "p1", "text": "a"}),
        )
        .await
        .unwrap();
    first.await.unwrap();
    let third = ask("p3");
    let start = std::time::Instant::now();
    while task_json(&client, &id, &task).await["ask"]["id"] != "p3" {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "not admitted after the first was answered"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    client
        .call(
            "crewmate_answer",
            json!({"id": id, "ask_id": "p3", "text": "a"}),
        )
        .await
        .unwrap();
    third.await.unwrap();
    crate::agents::hook_server::TEST_LIMITS.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// N1 on the route that motivated it: `gate_status` with `wait` holds its call while the task's gate runs. A crewmate that holds
// 64 of them has its 65th refused, with the reason, before that call's body is read, and another crewmate is still served.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_holding_64_waiting_gate_status_calls_is_refused_the_65th() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    crate::crew::devenv::gate::TEST_WAIT.set(Some(Duration::from_secs(120)));
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let store = crate::crew::store::CrewStore::new(&dir);
    let (a, b) = (
        create_crewmate(&client, "Waiter").await,
        create_crewmate(&client, "Other").await,
    );
    let (task_a, task_b) = (
        log_live_task(&dir, &a, "task-g"),
        log_live_task(&dir, &b, "task-g"),
    );
    let run_a =
        crate::crew::devenv::gate::register_running_for_test(&hub.crew.gates, &a, &task_a, "g-a");
    let run_b =
        crate::crew::devenv::gate::register_running_for_test(&hub.crew.gates, &b, &task_b, "g-b");
    let status = |who: &str, run: &'static str, wait: bool| {
        let (d, id) = (dir.clone(), who.to_string());
        let token = store.ensure_hook_token(who).unwrap();
        tokio::spawn(async move {
            post_with(
                &d,
                Some(&token),
                &format!("/crew/{id}/gate_status"),
                json!({"pane_key": format!("crew:{id}:task-g"),
                       "args": {"run_id": run, "wait": wait}}),
            )
            .await
        })
    };
    let held: Vec<_> = (0..64).map(|_| status(&a, "g-a", true)).collect();
    let start = std::time::Instant::now();
    while crate::agents::hook_server::calls_in_flight(&a) < 64 {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "the 64 calls never waited"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The 65th announces a body and sends none: the refusal comes without it.
    let env = std::fs::read_to_string(crate::paths::hook_endpoint(&dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap()
            .to_string()
    };
    let mut c = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", get("ATLAS_HOOK_PORT")))
        .await
        .unwrap();
    let head = format!(
        "POST /crew/{a}/gate_status HTTP/1.1\r\nX-Atlas-Hook-Token: {}\r\nContent-Length: 4096\r\n\r\n",
        store.ensure_hook_token(&a).unwrap()
    );
    c.write_all(head.as_bytes()).await.unwrap();
    let mut reply = String::new();
    tokio::time::timeout(atlas_core::scaling::HANG, c.read_to_string(&mut reply))
        .await
        .expect("no answer before the body")
        .unwrap();
    assert!(reply.starts_with("HTTP/1.1 429"), "{reply}");
    let body: Value = serde_json::from_str(reply.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(body["reason"], "calls", "{body}");
    // Another crewmate's `gate_status` is served meanwhile.
    let other: Value = serde_json::from_str(&status(&b, "g-b", false).await.unwrap()).unwrap();
    assert_eq!(other["state"], "running", "{other}");
    // The runs end: the held calls are answered.
    drop((run_a, run_b));
    for h in held {
        let answered: Value = serde_json::from_str(&h.await.unwrap()).unwrap();
        assert_eq!(answered["state"], "running", "{answered}");
    }
    crate::crew::devenv::gate::TEST_WAIT.set(None);
    client.call("shutdown", json!({})).await.ok();
}
