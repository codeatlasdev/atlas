//! The tool-call journal and the recovery turn (#689, D2): a crew that opens pull requests must not open two
//! because hostd stopped between a `gh pr create` that started and the agent's report that it ended. Every test
//! runs a real hostd, stops it right after the agent's pre-tool report (the call already ran, as it may have in a
//! real crash), starts another on the same directory and reads what the agent that resumes is told and does.
//! The agents are fake CLIs; so is `gh` (it records every call to a file and keeps the PR it created).

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{
    Hooks, create_crewmate, daemon, fake_agent, hub_of, lock_agent_bin, use_agent_bin,
    wait_task_state,
};
use crate::HostClient;
use crate::crew::store::{CrewStore, TaskState};

const CREATE: &str = "gh pr create --head crew/x --title T";
const POST: &str = "gh api -X POST repos/o/r/issues -f title=Bug";

/// A fake `gh` in `<tmp>/bin`: logs each call to `<tmp>/gh.log`; `pr create` makes the PR, `pr list` shows it.
fn fake_gh(tmp: &Path) {
    let (log, pr) = (tmp.join("gh.log"), tmp.join("pr_exists"));
    fake_agent(
        tmp,
        "gh",
        &format!(
            "echo \"$@\" >> '{log}'\ncase \"$1 $2\" in\n\
             \"pr create\") touch '{pr}'; echo https://github.com/o/r/pull/7 ;;\n\
             \"pr list\") [ -f '{pr}' ] && printf '7\\tT\\tcrew/x\\n' ;;\n\
             esac\nexit 0",
            log = log.display(),
            pr = pr.display()
        ),
    );
}

/// What the fake `gh` was asked, one call per line.
fn gh_calls(tmp: &Path) -> Vec<String> {
    std::fs::read_to_string(tmp.join("gh.log"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

fn count(calls: &[String], prefix: &str) -> usize {
    calls.iter().filter(|c| c.starts_with(prefix)).count()
}

/// The shell a fake agent starts with: the fake `gh` first on its PATH.
fn with_gh(tmp: &Path, more: &str) -> String {
    format!(
        "export PATH='{}':\"$PATH\"\n{more}",
        tmp.join("bin").display()
    )
}

/// The agent of the first run: reports `command` as about to run, runs it, then hangs (the daemon is stopped while
/// it does): its report that the call ended never comes.
fn dying_agent(tmp: &Path, command: &str) -> PathBuf {
    let started = tmp.join("started");
    fake_agent(
        tmp,
        "claude",
        &Hooks::new()
            .post(
                json!({"event": "pre_tool_use", "tool_name": "Bash", "tool_use_id": "toolu_1",
                         "tool_input": {"command": command}}),
            )
            .shell(&format!(
                "{command} > /dev/null\ntouch '{}'\nsleep 600",
                started.display()
            ))
            .script_after(&with_gh(tmp, "")),
    )
}

/// The agent of the run after the restart: saves the prompt it was given, then does `act` (shell) and ends.
fn resumed_agent(tmp: &Path, act: &str) -> PathBuf {
    fake_agent(
        tmp,
        "claude",
        &Hooks::new().shell(act).done("ok").script_after(&with_gh(
            tmp,
            &format!(
                "printf '%s' \"$*\" > '{}'",
                tmp.join("prompt.txt").display()
            ),
        )),
    )
}

fn prompt_of(tmp: &Path) -> String {
    std::fs::read_to_string(tmp.join("prompt.txt")).unwrap_or_default()
}

async fn wait_for_file(path: &Path) {
    for _ in 0..400 {
        if path.exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{} never appeared", path.display());
}

async fn stop(client: HostClient) {
    client.call("shutdown", json!({})).await.ok();
    drop(client);
    tokio::time::sleep(Duration::from_millis(600)).await;
}

/// Leave the task on disk as a daemon killed in the middle of it would have.
fn strand(dir: &Path, crewmate: &str, task: &str) {
    let store = CrewStore::new(dir);
    let mut t = store
        .read_tasks(crewmate, 100)
        .into_iter()
        .find(|t| t.id == task)
        .expect("task in the store");
    t.state = TaskState::Running;
    t.started_at = Some(1_700_000_000);
    t.pane = Some(format!("crew:x:{}", t.id));
    store.append_task(crewmate, &t).unwrap();
}

async fn send(client: &HostClient, crewmate: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": crewmate, "prompt": "open a PR for the fix", "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

// Incident (scenario E of the crew RFC): nothing recorded that `gh pr create` had started, so a task resumed after a
// crash made the pull request again. The resumed agent is told which call is unsure and how to check it, and a
// fake agent that follows the instruction finds the PR: one `create` in all.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_after_gh_pr_create_started_makes_the_agent_look_for_the_pr_instead_of_opening_another()
 {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    fake_gh(tmp.path());
    use_agent_bin(&dying_agent(tmp.path(), CREATE));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Phoenix").await;
    let task = send(&client, &id).await;
    wait_for_file(&tmp.path().join("started")).await;
    stop(client).await;
    strand(&dir, &id, &task);
    assert_eq!(
        count(&gh_calls(tmp.path()), "pr create"),
        1,
        "the first run made the PR"
    );

    use_agent_bin(&resumed_agent(
        tmp.path(),
        &format!(
            "if grep -q 'Outcome unknown' '{p}'; then gh pr list --head crew/x > /dev/null; else {CREATE} > /dev/null; fi",
            p = tmp.path().join("prompt.txt").display()
        ),
    ));
    let client = daemon(&dir).await;
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    let prompt = prompt_of(tmp.path());
    assert!(
        prompt.contains("open a PR for the fix"),
        "the task is still the prompt: {prompt}"
    );
    assert!(prompt.contains("Outcome unknown"), "{prompt}");
    assert!(
        prompt.contains(&format!("`{CREATE}`")),
        "the unsure call is listed: {prompt}"
    );
    assert!(
        prompt.contains("gh pr list --head"),
        "and how to check it: {prompt}"
    );
    let calls = gh_calls(tmp.path());
    assert_eq!(
        count(&calls, "pr create"),
        1,
        "no second pull request: {calls:?}"
    );
    assert_eq!(
        count(&calls, "pr list"),
        1,
        "the resumed agent looked for it: {calls:?}"
    );
    assert_eq!(done["restarts"], 1, "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The journal is a file of its own, written when the agent's hook is answered: the call's start is on disk before
// the agent ran it, and the report of its end completes the same line of the journal (folded on read).
#[tokio::test(flavor = "multi_thread")]
async fn the_hooks_of_a_terminal_agent_write_the_journal_of_its_task() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    fake_gh(tmp.path());
    let ran = tmp.path().join("ran");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &Hooks::new()
            .post(
                json!({"event": "pre_tool_use", "tool_name": "Bash", "tool_use_id": "t_ls",
                         "tool_input": {"command": "ls -1"}}),
            )
            .post(
                json!({"event": "post_tool_use", "tool_name": "Bash", "tool_use_id": "t_ls",
                         "tool_input": {"command": "ls -1"}}),
            )
            .post(
                json!({"event": "pre_tool_use", "tool_name": "Bash", "tool_use_id": "t_pr",
                         "tool_input": {"command": CREATE}}),
            )
            .post(
                json!({"event": "post_tool_use", "tool_name": "Bash", "tool_use_id": "t_pr",
                         "tool_input": {"command": CREATE}}),
            )
            // A tool whose start was never reported (Claude registers `pre_tool_use` for Bash only).
            .post(
                json!({"event": "post_tool_use", "tool_name": "Edit", "tool_use_id": "t_ed",
                         "tool_input": {"file_path": "a.md", "new_string": "x"}}),
            )
            .post(
                json!({"event": "pre_tool_use", "tool_name": "Bash", "tool_use_id": "t_open",
                         "tool_input": {"command": "git push origin crew/x"}}),
            )
            .shell(&format!("touch '{}'", ran.display()))
            .sleep(600)
            .script(),
    ));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Scribe").await;
    let task = send(&client, &id).await;
    wait_for_file(&ran).await;

    let calls = crate::crew::journal::read(&CrewStore::new(&dir), &id, &task);
    let seen: Vec<(&str, &str, bool)> = calls
        .iter()
        .map(|c| {
            (
                c.call_id.as_str(),
                match c.class {
                    crate::crew::journal::Class::Read => "read",
                    crate::crew::journal::Class::Write => "write",
                    crate::crew::journal::Class::External => "external",
                },
                c.ended_at.is_some(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("t_ls", "read", true),
            ("t_pr", "external", true),
            ("t_ed", "write", true),
            ("t_open", "external", false),
        ]
    );
    let path = CrewStore::new(&dir).journal_path(&id, &task).unwrap();
    assert!(
        path.starts_with(dir.join("crew").join(&id).join("runs")),
        "{}",
        path.display()
    );
    assert!(
        !std::fs::read_to_string(CrewStore::new(&dir).tasks_path(&id))
            .unwrap()
            .contains("t_open")
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// First run: posts to GitHub through `gh api`, then the daemon stops. The run after the restart is `act` (shell).
/// Returns the daemon of the second run and the parked task.
async fn restart_after_an_api_post(tmp: &Path, act: &str) -> (HostClient, String, String) {
    let dir = tmp.join("hostd");
    fake_gh(tmp);
    // `gh api` writes are logged by the fake like every call.
    use_agent_bin(&dying_agent(tmp, POST));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Poster").await;
    let task = send(&client, &id).await;
    wait_for_file(&tmp.join("started")).await;
    stop(client).await;
    strand(&dir, &id, &task);
    use_agent_bin(&resumed_agent(tmp, act));
    (daemon(&dir).await, id, task)
}

fn act_unless_told(tmp: &Path, told: &str) -> String {
    format!(
        "if grep -q '{told}' '{p}'; then :; else {POST} > /dev/null; fi",
        p = tmp.join("prompt.txt").display()
    )
}

// A POST that nothing can look up (no `gh` command lists what `gh api` posted) is not left to the agent to guess
// about: the task parks on a card with a machine reason and the command, the owner answers, and nothing runs
// before they do.
#[tokio::test(flavor = "multi_thread")]
async fn a_post_that_cannot_be_checked_parks_the_task_and_the_owners_answer_decides() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (client, id, task) =
        restart_after_an_api_post(tmp.path(), &act_unless_told(tmp.path(), "did happen")).await;
    let parked = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;

    let action = &parked["action"];
    assert_eq!(action["kind"], "uncertain_call", "{parked}");
    assert_eq!(action["reason"], "outcome_unknown");
    assert_eq!(action["calls"].as_array().unwrap().len(), 1);
    assert_eq!(action["calls"][0]["summary"], POST);
    assert_eq!(action["calls"][0]["tool"], "Bash");
    assert!(
        prompt_of(tmp.path()).is_empty(),
        "no agent ran before the answer"
    );
    // The card takes its two answers and nothing else.
    let bad = client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "yes"}),
        )
        .await;
    assert!(bad.is_err(), "{bad:?}");

    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "happened"}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(
        done["action"].is_null() || done["action"]["kind"] == "uncertain_call",
        "{done}"
    );
    let prompt = prompt_of(tmp.path());
    assert!(
        prompt.contains("did happen") && prompt.contains(POST),
        "{prompt}"
    );
    assert_eq!(
        count(&gh_calls(tmp.path()), "api"),
        1,
        "the post was not repeated"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The card is shown the moment it is stored, and an owner who answers at once (a phone that was already looking at
// the task, a script) must be heard: the task registers for the answer before the card can be seen, not after.
// A pause after the card is stored stands for the scheduling gap a loaded machine opens there.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_arrives_with_the_first_look_at_the_card_is_taken() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    crate::crew::runner::TEST_PARK_DELAY.set(Some(Duration::from_millis(600)));
    let (client, id, task) =
        restart_after_an_api_post(tmp.path(), &act_unless_told(tmp.path(), "did happen")).await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "happened"}),
        )
        .await
        .expect("the answer to a card that was just shown is taken");
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    crate::crew::runner::TEST_PARK_DELAY.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The other answer is heard too: "it did not happen" tells the agent it may do it again.
#[tokio::test(flavor = "multi_thread")]
async fn an_owner_who_says_the_post_did_not_happen_lets_the_agent_post_again() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (client, id, task) =
        restart_after_an_api_post(tmp.path(), &act_unless_told(tmp.path(), "did happen")).await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "not_happened"}),
        )
        .await
        .unwrap();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    let prompt = prompt_of(tmp.path());
    assert!(prompt.contains("did not happen"), "{prompt}");
    assert_eq!(
        count(&gh_calls(tmp.path()), "api"),
        2,
        "posted again, as the owner said it may"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A restart while the card is open keeps the card: the answer after it still settles the call, and it is asked once.
#[tokio::test(flavor = "multi_thread")]
async fn the_card_survives_a_second_restart_and_is_not_asked_again_once_answered() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (client, id, task) =
        restart_after_an_api_post(tmp.path(), &act_unless_told(tmp.path(), "did happen")).await;
    wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    stop(client).await;

    let client = daemon(&dir).await;
    let parked = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(parked["action"]["kind"], "uncertain_call", "{parked}");
    // The card is on disk from the first run, so it shows as soon as hostd reads the log; the task takes up the wait
    // for its answer a moment later, when hostd has resumed it. An answer is only read from then on.
    let hub = hub_of(&dir).await;
    for _ in 0..400 {
        if hub.crew.action_waiting(&task) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": task, "value": "happened"}),
        )
        .await
        .unwrap();
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(count(&gh_calls(tmp.path()), "api"), 1);
    let calls = crate::crew::journal::read(&CrewStore::new(&dir), &id, &task);
    assert_eq!(
        calls[0].state(),
        crate::crew::journal::State::Settled("happened".into())
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// item 4: a second restart while the UncertainCall card is open must NOT go through answer_action_turn.
// Before this fix, conversation.rs took `waiting = recovered_wait(&task)` without excluding UncertainCall,
// so the second restart ran answer_action_turn with no task prompt at all and skipped before_run.
// The fix: `waiting = recovered_wait && !matches!(action, UncertainCall{..})` so before_run runs and
// the agent is told about the uncertain calls on the second restart too.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_restart_while_the_uncertain_card_is_open_still_asks_about_the_call() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    fake_gh(tmp.path());

    // First run: starts a gh api POST (external, parks), then hangs
    use_agent_bin(&dying_agent(tmp.path(), POST));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "PersistentGhost").await;
    let task = send(&client, &id).await;
    wait_for_file(&tmp.path().join("started")).await;
    stop(client).await;
    strand(&dir, &id, &task);

    // Second run: restart → parks on UncertainCall card (the POST has no known check)
    // A quick "do nothing" agent so the second run never answers the card; we stop it right away
    use_agent_bin(&fake_agent(tmp.path(), "claude", "sleep 600"));
    let client = daemon(&dir).await;
    let parked = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(
        parked["action"]["kind"], "uncertain_call",
        "first card after restart: {parked}"
    );
    stop(client).await;
    // Leave the task as running (waiting_action → running so it is recovered, not re-parked by the old bug)
    strand(&dir, &id, &task);

    // Third run: the fix means before_run runs again → the card is re-presented, the POST is still uncertain
    use_agent_bin(&resumed_agent(
        tmp.path(),
        // The resumed agent says "done" but only if it got the prompt; if it ran answer_action_turn
        // it would have received "The owner confirmed…" with no task prompt.
        "echo done",
    ));
    let client = daemon(&dir).await;
    // Should park again on the card (before_run sees the open journal entry)
    let parked2 = wait_task_state(
        &client,
        &id,
        &task,
        "waiting_action",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(
        parked2["action"]["kind"], "uncertain_call",
        "second restart must re-park on uncertain_call, not finish without asking: {parked2}"
    );
    // Answer the card
    client
        .call(
            "crewmate_action_answer",
            json!({
                "id": id, "task": task, "value": "happened"
            }),
        )
        .await
        .unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["state"], "done", "{done}");
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A headless engine feeds the same journal: the `tool_use` of its stream is the start, and the task it resumes is
// told the same thing. The engine is a fake `claude` printing what the real one printed.
#[tokio::test(flavor = "multi_thread")]
async fn a_headless_engine_task_resumes_with_the_same_check() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    fake_gh(tmp.path());
    let started = tmp.path().join("started");
    let tool_use = json!({"type": "assistant", "message": {"content": [
        {"type": "tool_use", "id": "toolu_pr", "name": "Bash", "input": {"command": CREATE}}]}});
    let first = fake_agent(
        tmp.path(),
        "claude",
        &format!(
            "export PATH='{bin}':\"$PATH\"\nprintf '%s\\n' '{tool_use}'\n{CREATE} > /dev/null\ntouch '{started}'\nsleep 600",
            bin = tmp.path().join("bin").display(),
            started = started.display()
        ),
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
        "claude".into(),
        first.to_string_lossy().into_owned(),
    )));
    let client = daemon(&dir).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Engine", "role": "r", "agent": "claude", "approval": "auto",
                   "engine": {"kind": "claude"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let task = send(&client, &id).await;
    wait_for_file(&started).await;
    stop(client).await;
    strand(&dir, &id, &task);

    let result = json!({"type": "result", "session_id": "s1", "result": "ok", "is_error": false});
    let second = fake_agent(
        tmp.path(),
        "claude",
        &format!(
            "export PATH='{bin}':\"$PATH\"\nprintf '%s' \"$*\" > '{p}'\n\
             if grep -q 'Outcome unknown' '{p}'; then gh pr list --head crew/x > /dev/null; else {CREATE} > /dev/null; fi\n\
             printf '%s\\n' '{result}'",
            bin = tmp.path().join("bin").display(),
            p = tmp.path().join("prompt.txt").display()
        ),
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
        "claude".into(),
        second.to_string_lossy().into_owned(),
    )));
    let client = daemon(&dir).await;
    wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;

    let prompt = prompt_of(tmp.path());
    assert!(
        prompt.contains("Outcome unknown") && prompt.contains(&format!("`{CREATE}`")),
        "{prompt}"
    );
    let calls = gh_calls(tmp.path());
    assert_eq!(count(&calls, "pr create"), 1, "{calls:?}");
    assert_eq!(count(&calls, "pr list"), 1, "{calls:?}");
    let journal = crate::crew::journal::read(&CrewStore::new(&dir), &id, &task);
    assert_eq!(
        journal[0].call_id, "toolu_pr",
        "the engine's own id is the call's"
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    client.call("shutdown", json!({})).await.ok();
}

/// `POST /hook/claude` with `body` to the hook server of the hostd in `dir`, as an agent's hook does.
async fn post_agent_hook(dir: &Path, body: Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let env = std::fs::read_to_string(crate::paths::hook_endpoint(dir)).unwrap();
    let get = |k: &str| {
        env.lines()
            .find_map(|l| l.strip_prefix(&format!("{k}=")))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let body = body.to_string();
    let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", get("ATLAS_HOOK_PORT")))
        .await
        .unwrap();
    let req = format!(
        "POST /hook/claude HTTP/1.1\r\nContent-Length: {}\r\nX-Atlas-Hook-Token: {}\r\n\r\n{body}",
        body.len(),
        get("ATLAS_HOOK_TOKEN")
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut r = String::new();
    s.read_to_string(&mut r).await.unwrap();
}

// The pane key is the agent's own word: a hook that names a task this crewmate does not have, or a path, writes no
// journal and makes no folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_hook_that_names_no_task_of_the_crewmate_writes_no_journal() {
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    use_agent_bin(&fake_agent(tmp.path(), "claude", "sleep 600"));
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Ghost").await;
    let pre = |pane: String| {
        json!({"pane_key": pane, "payload": {"event": "pre_tool_use", "tool_name": "Bash",
               "tool_use_id": "x", "tool_input": {"command": "gh pr create"}}})
    };
    post_agent_hook(&dir, pre(format!("crew:{id}:nosuchtask"))).await;
    post_agent_hook(&dir, pre(format!("crew:{id}:../../escape"))).await;
    post_agent_hook(&dir, pre("crew:nosuchcrewmate:t1".into())).await;
    post_agent_hook(&dir, pre("crew:../../escape:t1".into())).await;
    // The writers of a hook (the journal, the audit observer) run behind the hook's answer: one hook of a real task
    // of this crewmate, after the others, shows in the journal and the audit once every earlier one has been handled.
    let task = send(&client, &id).await;
    post_agent_hook(&dir, pre(format!("crew:{id}:{task}"))).await;
    let store = CrewStore::new(&dir);
    let audit = store.crewmate_dir(&id).join("audit.jsonl");
    for _ in 0..400 {
        let audited = std::fs::read_to_string(&audit).is_ok_and(|a| a.contains("\"tool_call\""));
        if audited && !crate::crew::journal::read(&store, &id, &task).is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!crate::crew::journal::read(&store, &id, &task).is_empty());
    assert!(std::fs::read_to_string(&audit).is_ok_and(|a| a.contains("\"tool_call\"")));
    assert!(
        !dir.join("crew")
            .join(&id)
            .join("runs")
            .join("nosuchtask.jsonl")
            .exists()
    );
    assert!(
        !dir.join("crew")
            .join(&id)
            .join("runs")
            .join("escape.jsonl")
            .exists()
    );
    assert!(!dir.join("escape").exists() && !dir.join("crew").join("escape").exists());
    assert!(!dir.join("crew").join("nosuchcrewmate").exists());
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// omp's status extension reports each `tool_call` to hostd, and omp runs the tool as soon as the handler returns: the
// extension must hand omp the pending POST, or the call is on disk only after it ran, and a stop in between leaves
// a gh/API call nothing recorded (#936, item 2). The fake omp loads the real `atlas_status.ts` and, when it "runs the
// tool", writes down what the task's journal holds.
#[tokio::test(flavor = "multi_thread")]
async fn omp_runs_a_tool_only_after_its_call_is_in_the_journal() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("SKIP: node is not installed, the fake omp cannot run the real extension");
        return;
    }
    let _bin_lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let (ext, harness, seen) = (
        tmp.path().join("atlas_status.ts"),
        tmp.path().join("status_ext.mjs"),
        tmp.path().join("seen.jsonl"),
    );
    std::fs::write(
        &ext,
        include_str!("../../../../atlas-cli/src/commands/setup/atlas_status.ts"),
    )
    .unwrap();
    std::fs::write(&harness, include_str!("status_ext.mjs")).unwrap();
    let client = daemon(&dir).await;
    let id = create_crewmate(&client, "Scribe").await;
    // the harness reads `<RUNS>/<task>.jsonl`: the journal of this crewmate's task
    let runs = dir.join("crew").join(&id).join("runs");
    use_agent_bin(&fake_agent(
        tmp.path(),
        "claude",
        &format!(
            "export STATUS_EXT='{}' CALL='{CREATE}' SEEN='{}' RUNS='{}'\n\
             exec node --experimental-strip-types '{}'",
            ext.display(),
            seen.display(),
            runs.display(),
            harness.display()
        ),
    ));
    let task = send(&client, &id).await;
    wait_for_file(&seen).await;

    let at_tool_start = std::fs::read_to_string(&seen).unwrap();
    assert!(
        at_tool_start.contains("\"c1\"") && at_tool_start.contains("external"),
        "omp ran the tool before hostd had its call in the journal of {task}: {at_tool_start:?}"
    );
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}
