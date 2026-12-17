//! Cards of tasks nobody is watching (#1065): an automation's `actions: false` drops the instruction and the card, and a
//! card of any task that is not the owner's expires instead of parking its crewmate for hours. Incident: a Monitor on a
//! 15-minute interval raised 6 cards in two hours, each parked its crewmate 19 to 37 minutes until someone cancelled it,
//! and the rounds behind it waited. Real hostd, a fake omp that asks a `choose` question whenever its prompt says PARK.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::answers::Engine;
use super::fixture::{create_crewmate, daemon, fake_agent, hub_of, wait_task_state};
use crate::HostClient;
use crate::crew::runner::cards::TEST_CARD_TIMEOUT;
use crate::crew::triggers::tick_schedule;

const CHOOSE: &str = r#"Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"A\",\"B\"]}"#;

/// An omp that asks a `choose` question when its prompt names PARK and finishes with "fine" otherwise, writing each
/// prompt it was given to `<dir>/run/prompt.<n>`.
fn parking_omp(dir: &Path) -> PathBuf {
    let run = dir.join("run");
    std::fs::create_dir_all(&run).unwrap();
    fake_agent(
        dir,
        "omp",
        &format!(
            r#"d="{d}"
read -r prompt
n=$(ls "$d" | grep -c '^prompt\.')
printf '%s\0' "$@" > "$d/argv.$n"
printf '%s\n' "$prompt" > "$d/prompt.$n"
case "$prompt" in
  *PARK*) printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"{CHOOSE}"}}]}}' ;;
  *) printf '%s\n' '{{"type":"agent_end","messages":[{{"role":"assistant","content":"fine"}}]}}' ;;
esac
printf '%s\n' '{{"type":"prompt_result","id":"r1"}}'
read -r _state
printf '%s\n' '{{"type":"response","id":"g","data":{{"sessionFile":"/s.jsonl"}}}}'"#,
            d = run.display()
        ),
    )
}

async fn omp_crewmate(client: &HostClient, name: &str) -> String {
    client
        .call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "omp", "approval": "auto",
                   "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn interval(id: &str, prompt: &str, gate: Value) -> Value {
    let mut t = json!({"id": id, "kind": {"type": "interval", "every_secs": 60},
                       "enabled": true, "prompt": prompt});
    t.as_object_mut()
        .unwrap()
        .extend(gate.as_object().unwrap().clone());
    t
}

async fn set_triggers(client: &HostClient, id: &str, triggers: Value) {
    client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": triggers}),
        )
        .await
        .expect("crewmate_triggers_set");
}

/// The newest task of `crewmate` that `trigger` started.
async fn fired(client: &HostClient, id: &str, trigger: &str) -> String {
    for _ in 0..200 {
        let v = client
            .call("crewmate_tasks", json!({"id": id, "limit": 50}))
            .await
            .unwrap();
        if let Some(t) = v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["trigger_id"] == trigger)
        {
            return t["id"].as_str().unwrap().to_string();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{trigger} never started a task");
}

async fn audit(client: &HostClient, id: &str, kind: &str) -> Vec<Value> {
    client
        .call(
            "crewmate_audit",
            json!({"id": id, "limit": 500, "kind": kind}),
        )
        .await
        .unwrap()["entries"]
        .as_array()
        .unwrap()
        .clone()
}

/// The first automation of `id` as `crewmate_list` shows it.
async fn first_trigger(client: &HostClient, id: &str) -> Value {
    let v = client.call("crewmate_list", json!({})).await.unwrap();
    v["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap()["triggers"][0]
        .clone()
}

/// What run `n` of [`parking_omp`] was told: the system prompt of a session it started (`--append-system-prompt`), then
/// the prompt.
fn prompt_of(dir: &Path, n: usize) -> String {
    let argv = std::fs::read(dir.join(format!("run/argv.{n}"))).unwrap();
    let argv: Vec<String> = argv
        .split(|b| *b == 0)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    let system = argv
        .iter()
        .position(|a| a == "--append-system-prompt")
        .map(|i| argv[i + 1].clone())
        .unwrap_or_default();
    let prompt = std::fs::read_to_string(dir.join(format!("run/prompt.{n}"))).unwrap();
    format!("{system}\n{prompt}")
}

// `actions: false`: the interval round that ends with a card does not park the crewmate. It is told nobody answers
// (and given no card instruction), the card it raises anyway is dropped and audited, and the task is `done`. The same
// crewmate's other automation, with actions on, still parks on its card: the rule is the automation's, not the crewmate's.
#[tokio::test(flavor = "multi_thread")]
async fn a_round_of_an_automation_with_actions_off_does_not_park_on_its_card() {
    let tmp = tempfile::tempdir().unwrap();
    let _engine = Engine::omp(&parking_omp(tmp.path())).await;
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = omp_crewmate(&client, "Monitor").await;
    set_triggers(
        &client,
        &id,
        json!([interval("quiet", "PARK round", json!({"actions": false}))]),
    )
    .await;
    let t0 = crate::crew::now_s();
    tick_schedule(&hub, t0 + 60);
    let task = fired(&client, &id, "quiet").await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(done["action"].is_null(), "{done}");
    assert!(
        !done["result"]
            .as_str()
            .unwrap_or_default()
            .contains("ATLAS_ACTION"),
        "{done}"
    );

    let told = prompt_of(tmp.path(), 0);
    assert!(told.contains("Nobody will answer"), "{told}");
    assert!(
        !told.contains("end your turn with exactly one line"),
        "the card instruction is still in the prompt: {told}"
    );
    let ignored = audit(&client, &id, "card_ignored").await;
    assert_eq!(ignored.len(), 1, "{ignored:?} {done}");
    assert_eq!(
        (
            ignored[0]["card"].as_str(),
            ignored[0]["trigger_id"].as_str()
        ),
        (Some("choose"), Some("quiet"))
    );

    // Another automation of the same crewmate, actions on: the instruction is there and the card parks the task.
    set_triggers(
        &client,
        &id,
        json!([
            interval("quiet", "PARK round", json!({"actions": false})),
            interval("asks", "PARK again", json!({"card_timeout_minutes": 0}))
        ]),
    )
    .await;
    tick_schedule(&hub, crate::crew::now_s() + 120);
    let asks = fired(&client, &id, "asks").await;
    let parked = wait_task_state(
        &client,
        &id,
        &asks,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(parked["action"]["kind"], "choose", "{parked}");
    let told = (0..)
        .map(|n| prompt_of(tmp.path(), n))
        .find(|p| p.contains("PARK again"))
        .unwrap();
    assert!(
        told.contains("end your turn with exactly one line"),
        "{told}"
    );
    assert!(!told.contains("Nobody will answer"), "{told}");
    client
        .call("crewmate_cancel", json!({"id": id, "task": asks}))
        .await
        .ok();
    client.call("shutdown", json!({})).await.ok();
}

// A card of a task an automation started that nobody answers expires: the task ends `failed` with the card's own code
// and what it asked, the audit says so, the attention list keeps it (the owner's history), and the task queued behind
// it runs instead of waiting for the card.
#[tokio::test(flavor = "multi_thread")]
async fn an_unanswered_card_of_an_automation_expires_and_the_queue_moves_on() {
    let tmp = tempfile::tempdir().unwrap();
    let _engine = Engine::omp(&parking_omp(tmp.path())).await;
    TEST_CARD_TIMEOUT.set(Some(Duration::from_secs(2)));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = omp_crewmate(&client, "Monitor").await;
    set_triggers(
        &client,
        &id,
        json!([interval("iv", "PARK round", json!({}))]),
    )
    .await;
    tick_schedule(&hub, crate::crew::now_s() + 60);
    let round = fired(&client, &id, "iv").await;
    wait_task_state(
        &client,
        &id,
        &round,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    // The prompt told the agent how long a card waits.
    assert!(
        prompt_of(tmp.path(), 0).contains("ends the task"),
        "{}",
        prompt_of(tmp.path(), 0)
    );

    // The owner's task queues behind the parked round: the crewmate is held while the card waits.
    let behind = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "after", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(&client, &id, &behind, "queued", Duration::from_secs(1)).await;

    let failed = wait_task_state(&client, &id, &round, "failed", atlas_core::scaling::HANG).await;
    assert_eq!(failed["error_code"], "crew.card.expired", "{failed}");
    assert!(
        failed["error"].as_str().unwrap().contains("Which?"),
        "the error names what the card asked: {failed}"
    );
    wait_task_state(&client, &id, &behind, "done", atlas_core::scaling::HANG).await;

    let expired = audit(&client, &id, "card_expired").await;
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(
        (
            expired[0]["card"].as_str(),
            expired[0]["trigger_id"].as_str()
        ),
        (Some("choose"), Some("iv"))
    );
    TEST_CARD_TIMEOUT.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// The owner finds the expired card in the attention list, as a failure they can re-run (`crew_attention`).
#[tokio::test(flavor = "multi_thread")]
async fn an_expired_card_is_in_the_attention_list_of_the_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let _engine = Engine::omp(&parking_omp(tmp.path())).await;
    TEST_CARD_TIMEOUT.set(Some(Duration::from_millis(500)));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = omp_crewmate(&client, "Monitor").await;
    set_triggers(
        &client,
        &id,
        json!([interval("iv", "PARK round", json!({}))]),
    )
    .await;
    tick_schedule(&hub, crate::crew::now_s() + 60);
    let round = fired(&client, &id, "iv").await;
    wait_task_state(&client, &id, &round, "failed", atlas_core::scaling::HANG).await;
    // The owner finds it in the attention list, as a failure they can re-run.
    let attention = client.call("crew_attention", json!({})).await.unwrap();
    let entry = attention["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["task_id"] == round.as_str())
        .unwrap_or_else(|| panic!("not in the attention list: {attention}"));
    assert_eq!(
        (entry["kind"].as_str(), entry["error_code"].as_str()),
        (Some("failed"), Some("crew.card.expired"))
    );
    TEST_CARD_TIMEOUT.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// What the owner starts keeps the waits it had: the same card on a task the owner sent is still there long after an
// automation's would have expired. And `card_timeout_minutes: 0` on an automation asks for exactly that.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_of_the_owners_task_or_of_an_automation_with_no_limit_keeps_waiting() {
    let tmp = tempfile::tempdir().unwrap();
    let _engine = Engine::omp(&parking_omp(tmp.path())).await;
    TEST_CARD_TIMEOUT.set(Some(Duration::from_millis(300)));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = omp_crewmate(&client, "Both").await;
    set_triggers(
        &client,
        &id,
        json!([interval(
            "forever",
            "PARK round",
            json!({"card_timeout_minutes": 0})
        )]),
    )
    .await;
    let own = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "PARK mine", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(
        &client,
        &id,
        &own,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    // Past ten times the automation limit the test shortened: still parked.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let still = wait_task_state(&client, &id, &own, "waiting_action", Duration::from_secs(1)).await;
    assert_eq!(still["action"]["kind"], "choose", "{still}");
    client
        .call("crewmate_cancel", json!({"id": id, "task": own}))
        .await
        .unwrap();
    wait_task_state(&client, &id, &own, "cancelled", atlas_core::scaling::HANG).await;

    tick_schedule(&hub, crate::crew::now_s() + 60);
    let round = fired(&client, &id, "forever").await;
    wait_task_state(
        &client,
        &id,
        &round,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    wait_task_state(
        &client,
        &id,
        &round,
        "waiting_action",
        Duration::from_secs(1),
    )
    .await;
    TEST_CARD_TIMEOUT.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// The limits are fields of the automation, kept like the others: an editor that never heard of them leaves them
// alone, an explicit null clears them, `actions: true` is the same as not saying it, and a limit past a week is refused.
#[tokio::test(flavor = "multi_thread")]
async fn the_card_limits_of_an_automation_round_trip_and_are_kept_by_older_editors() {
    let tmp = tempfile::tempdir().unwrap();
    let client = daemon(&tmp.path().join("hostd")).await;
    let id = create_crewmate(&client, "Editor").await;
    set_triggers(
        &client,
        &id,
        json!([interval(
            "iv",
            "p",
            json!({"actions": false, "card_timeout_minutes": 10})
        )]),
    )
    .await;
    let t = first_trigger(&client, &id).await;
    assert_eq!(
        (t["actions"].as_bool(), t["card_timeout_minutes"].as_u64()),
        (Some(false), Some(10))
    );

    // An editor from before them sends the first four every time and none of these two.
    set_triggers(
        &client,
        &id,
        json!([interval(
            "iv",
            "edited",
            json!({"cooldown_s": 600, "max_per_hour": null, "missed": null, "quiet_ok": false})
        )]),
    )
    .await;
    let t = first_trigger(&client, &id).await;
    assert_eq!(t["prompt"], "edited");
    assert_eq!(
        (t["actions"].as_bool(), t["card_timeout_minutes"].as_u64()),
        (Some(false), Some(10)),
        "{t}"
    );

    // Null clears one, `true` is the default and is stored as nothing.
    set_triggers(
        &client,
        &id,
        json!([interval(
            "iv",
            "edited",
            json!({"actions": true, "card_timeout_minutes": null})
        )]),
    )
    .await;
    let t = first_trigger(&client, &id).await;
    assert!(
        t.get("actions").is_none() && t.get("card_timeout_minutes").is_none(),
        "{t}"
    );

    let refused = client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [interval("iv", "p", json!({"card_timeout_minutes": 10081}))]}),
        )
        .await;
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("card_timeout_minutes")
    );
    client.call("shutdown", json!({})).await.ok();
}

// `ask_user` is the other way an agent waits for a person: an automation with actions off gets the refusal at once,
// in the words of the prompt, instead of a question nobody will see. A question of a task the owner sent is still asked.
#[tokio::test(flavor = "multi_thread")]
async fn ask_user_of_an_automation_with_actions_off_is_refused_at_once() {
    use crate::crew::policy::Origin;
    use crate::crew::store::{CrewStore, Task, TaskState};
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Asker").await;
    set_triggers(
        &client,
        &id,
        json!([interval("iv", "run", json!({"actions": false}))]),
    )
    .await;
    let store = CrewStore::new(&dir);
    let mut round = Task::new("trigger", "run");
    round.id = "task-round".into();
    round.state = TaskState::Running;
    round.trigger_id = Some("iv".into());
    round.started_by = Some(Origin::Automatic);
    store.append_task(&id, &round).unwrap();

    let reply = super::answers::post(
        &dir,
        &format!("/crew/{id}/ask"),
        json!({"ask_id": "q1", "question": "which one?", "pane_key": format!("crew:{id}:task-round")}),
    )
    .await;
    assert!(reply.contains("Nobody will answer"), "{reply}");
    let t = client
        .call("crewmate_tasks", json!({"id": id, "limit": 5}))
        .await
        .unwrap();
    assert!(
        t["tasks"][0]["ask"].is_null(),
        "a question nobody can answer was put on the task: {t}"
    );
    client.call("shutdown", json!({})).await.ok();
}

/// A claude that records every argument of each run (NUL separated) to `<dir>/run/argv.<n>` and answers "fine".
fn recording_claude(dir: &Path) -> PathBuf {
    let run = dir.join("run");
    std::fs::create_dir_all(&run).unwrap();
    fake_agent(
        dir,
        "claude",
        &format!(
            r#"d="{d}"
n=$(ls "$d" | grep -c '^argv\.')
printf '%s\0' "$@" > "$d/argv.$n"
for last in "$@"; do :; done
echo '{{"type":"system","subtype":"init","session_id":"s1"}}'
case "$last" in
  *PARKME*) printf '%s\n' '{{"type":"result","subtype":"success","is_error":false,"session_id":"s1","result":"Which?\nATLAS_ACTION: {{\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"A\",\"B\"]}}"}}' ;;
  *) echo '{{"type":"result","subtype":"success","is_error":false,"session_id":"s1","result":"fine"}}' ;;
esac"#,
            d = run.display()
        ),
    )
}

/// The arguments of run `n` of [`recording_claude`].
fn argv_of(dir: &Path, n: usize) -> Vec<String> {
    let raw = std::fs::read(dir.join(format!("run/argv.{n}"))).unwrap();
    raw.split(|b| *b == 0)
        .filter(|a| !a.is_empty())
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
}

/// The value of `--append-system-prompt` in `argv` and the prompt (the last argument).
fn standing_and_prompt(argv: &[String]) -> (String, String) {
    let at = argv.iter().position(|a| a == "--append-system-prompt");
    let standing = at.map(|i| argv[i + 1].clone()).unwrap_or_default();
    (standing, argv.last().cloned().unwrap_or_default())
}

async fn claude_crewmate(client: &HostClient, name: &str) -> String {
    client
        .call(
            "crewmate_create",
            json!({"name": name, "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}

// #1065: a compaction summary restated "if the user needs to act, end with an ATLAS_ACTION line" as a constraint of the
// user's, because the instruction was a line of every task prompt. claude takes it as an appended system prompt instead,
// at every run (`--resume` included): the conversation holds the request only, and an automation with `actions: false`
// has the instruction nowhere, in the system prompt or the request.
#[tokio::test(flavor = "multi_thread")]
async fn claude_gets_the_standing_rules_as_a_system_prompt_and_the_request_alone_as_the_conversation()
 {
    let tmp = tempfile::tempdir().unwrap();
    let _engine = Engine::of("claude", &recording_claude(tmp.path())).await;
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let hub = hub_of(&dir).await;
    let id = claude_crewmate(&client, "Monitor").await;
    set_triggers(
        &client,
        &id,
        json!([interval(
            "quiet",
            "watch the deploy",
            json!({"actions": false})
        )]),
    )
    .await;
    // An owner task that asks (a card), then the turn that answers it: that one runs on the task's own session (`--resume`).
    let owner = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "owner PARKME", "source": "test"}),
        )
        .await
        .unwrap()["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_task_state(
        &client,
        &id,
        &owner,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": owner, "value": "A"}),
        )
        .await
        .unwrap();
    wait_task_state(&client, &id, &owner, "done", atlas_core::scaling::HANG).await;
    tick_schedule(&hub, crate::crew::now_s() + 60);
    let quiet = fired(&client, &id, "quiet").await;
    wait_task_state(&client, &id, &quiet, "done", atlas_core::scaling::HANG).await;

    const INSTRUCTION: &str = "end your turn with exactly one line";
    // The owner task's first turn and the turn on its own session that answers its card (`--resume`): the rules are in the
    // system prompt both times, never a line of the conversation.
    for n in [0, 1] {
        let argv = argv_of(tmp.path(), n);
        let (standing, request) = standing_and_prompt(&argv);
        assert!(standing.contains(INSTRUCTION), "run {n}: {argv:?}");
        assert!(standing.contains("Never use emojis"), "run {n}: {standing}");
        assert!(
            !request.contains(INSTRUCTION) && !request.contains("Never use emojis"),
            "the rules are still a line of the conversation: {request}"
        );
    }
    assert!(
        standing_and_prompt(&argv_of(tmp.path(), 0))
            .1
            .contains("Task: owner PARKME")
    );
    assert!(argv_of(tmp.path(), 1).contains(&"--resume".to_string()));

    // The automation that said nobody answers: no card instruction in any argument.
    let argv = argv_of(tmp.path(), 2);
    for a in &argv {
        assert!(
            !a.contains(INSTRUCTION) && !a.contains("ATLAS_ACTION: {"),
            "{a}"
        );
    }
    let (standing, request) = standing_and_prompt(&argv);
    assert!(standing.contains("Nobody will answer"), "{standing}");
    assert!(request.contains("Task: watch the deploy"), "{request}");
    client.call("shutdown", json!({})).await.ok();
}
