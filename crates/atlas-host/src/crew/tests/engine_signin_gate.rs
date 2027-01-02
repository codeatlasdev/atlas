//! A task never waits on an engine that is not signed in (incident: a crewmate on a fresh crew server showed "Thinking"
//! for ever because omp sat in its first-run wizard inside the task's terminal).
//!
//! * before the start: the engine's own status command decides, and a task on an engine that is not signed in (or not
//!   installed) ends at once with `crew.engine.needs_signin` / `crew.engine.not_installed`, the agent never spawned;
//! * during the run: a terminal that went quiet and shows the engine's sign-in screen ends the task the same way, one
//!   that is just quiet gets a `stalled` run event and goes on.
//!
//! Fake engines are `/bin/sh` scripts; the wizard is the text omp 19.6 prints on a first run.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, use_agent_bin, wait_task_state};
use crate::crew::engine_login;

const HANG: Duration = atlas_core::scaling::HANG;

/// omp's first-run screen, as `omp` prints it in a terminal with no provider signed in.
const OMP_WIZARD: &str =
    "Setup step 1 of 6\\nSign in to your providers\\nSelect provider to login\\n";

async fn omp_crewmate(client: &crate::HostClient) -> String {
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Juninho", "role": "r", "agent": "omp", "approval": "auto"}),
        )
        .await
        .expect("crewmate_create");
    v["id"].as_str().unwrap().to_string()
}

async fn send(client: &crate::HostClient, id: &str) -> String {
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "do it", "source": "test"}),
        )
        .await
        .unwrap();
    v["task"]["id"].as_str().unwrap().to_string()
}

/// `<tmp>/bin/omp`: `models --json` lists a model of a real provider once `<tmp>/signed-in` exists (the Apple one is always there).
fn status_omp(tmp: &Path) {
    let flag = tmp.join("signed-in");
    fake_agent(
        tmp,
        "omp",
        &format!(
            r#"if [ "$1 $2" = "models --json" ]; then
  if [ -f "{}" ]; then echo '{{"models":[{{"provider":"apple"}},{{"provider":"anthropic"}}]}}'; else echo '{{"models":[{{"provider":"apple"}}]}}'; fi
  exit 0
fi
exit 0"#,
            flag.display()
        ),
    );
}

// The check before the start: an engine that is not signed in ends the task at once, coded, with the agent never
// started; once it is signed in the next task runs (a negative answer is not kept).
#[tokio::test(flavor = "multi_thread")]
async fn a_task_on_an_engine_that_is_not_signed_in_ends_at_once_and_never_starts_it() {
    let _g = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    status_omp(tmp.path());
    let started = tmp.path().join("started");
    let agent = fake_agent(
        tmp.path(),
        "agent",
        &format!("touch \"{}\"; sleep 600", started.display()),
    );
    use_agent_bin(&agent);
    let _path = engine_login::TestPath::set(tmp.path().join("bin"));
    let client = daemon(&tmp.path().join("hostd")).await;
    engine_login::TEST_GATE.set(Some(true));
    let id = omp_crewmate(&client).await;

    let t = send(&client, &id).await;
    let failed = wait_task_state(&client, &id, &t, "failed", HANG).await;
    assert_eq!(failed["error_code"], "crew.engine.needs_signin", "{failed}");
    assert!(
        failed["error"].as_str().unwrap().contains("omp"),
        "the text names the engine: {failed}"
    );
    assert!(!started.exists(), "the agent was started anyway");
    // The same answer the settings row reads.
    let status = client.call("crew_engine_status", json!({})).await.unwrap();
    let omp = status["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["engine"] == "omp")
        .unwrap();
    assert_eq!(omp["state"], "needs_signin", "{status}");

    // Signed in now: the next task is not held back by the earlier answer.
    std::fs::write(tmp.path().join("signed-in"), "x").unwrap();
    let t2 = send(&client, &id).await;
    let running = wait_task_state(&client, &id, &t2, "running", HANG).await;
    assert_eq!(running["error_code"], Value::Null, "{running}");
    // `running` is stored before the process exists: wait for the start the engine itself makes.
    super::github_e2e::until("the signed-in engine to start", async || {
        started.exists().then_some(())
    })
    .await;
    client
        .call("crewmate_cancel", json!({"id": id, "task": t2}))
        .await
        .ok();

    engine_login::TEST_GATE.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// What `crew_engine_status` says would stop the next task of `id`.
async fn blocked(client: &crate::HostClient, id: &str) -> Value {
    client
        .call("crew_engine_status", json!({"ready_for": id}))
        .await
        .unwrap()["blocked"]
        .clone()
}

// A person is told before a message is sent (#1543), by the check the task itself meets: a crewmate with a key of its
// own is not stopped there, so nothing is said of it.
#[tokio::test(flavor = "multi_thread")]
async fn what_would_stop_the_next_task_is_known_before_it_is_sent() {
    let _g = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    status_omp(tmp.path());
    let _path = engine_login::TestPath::set(tmp.path().join("bin"));
    let client = daemon(&tmp.path().join("hostd")).await;
    engine_login::TEST_GATE.set(Some(true));
    let id = omp_crewmate(&client).await;
    assert_eq!(blocked(&client, &id).await, "needs_signin");

    client
        .call(
            "crewmate_secret_set",
            json!({"id": id, "key": "OPENROUTER_API_KEY", "value": "sk-own", "mode": "env"}),
        )
        .await
        .unwrap();
    assert_eq!(blocked(&client, &id).await, Value::Null);

    std::fs::write(tmp.path().join("signed-in"), "x").unwrap();
    let other = omp_crewmate(&client).await;
    assert_eq!(blocked(&client, &other).await, Value::Null);

    engine_login::TEST_GATE.set(None);
    client.call("shutdown", json!({})).await.ok();
}

// An engine that is not on the server at all is its own code, with the same promise.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_on_an_engine_that_is_not_installed_ends_at_once_with_its_own_code() {
    let _g = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    // An empty PATH directory: no `omp` anywhere.
    std::fs::create_dir_all(tmp.path().join("bin")).unwrap();
    let started = tmp.path().join("started");
    let agent = fake_agent(
        tmp.path(),
        "agent",
        &format!("touch \"{}\"; sleep 600", started.display()),
    );
    use_agent_bin(&agent);
    let _path = engine_login::TestPath::set(tmp.path().join("bin"));
    // `fake_agent` put `agent` in bin/, which is fine: only `omp` is looked for.
    let client = daemon(&tmp.path().join("hostd")).await;
    engine_login::TEST_GATE.set(Some(true));
    let id = omp_crewmate(&client).await;
    let t = send(&client, &id).await;
    let failed = wait_task_state(&client, &id, &t, "failed", HANG).await;
    assert_eq!(
        failed["error_code"], "crew.engine.not_installed",
        "{failed}"
    );
    assert!(!started.exists());
    engine_login::TEST_GATE.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A crewmate that brings its own key never depends on the engine's stored sign-in: no check, the task starts.
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmate_with_its_own_api_key_is_not_held_on_the_stored_sign_in() {
    let _g = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    status_omp(tmp.path()); // never signed in
    let agent = fake_agent(tmp.path(), "agent", "sleep 600");
    use_agent_bin(&agent);
    let _path = engine_login::TestPath::set(tmp.path().join("bin"));
    let client = daemon(&tmp.path().join("hostd")).await;
    engine_login::TEST_GATE.set(Some(true));
    let id = omp_crewmate(&client).await;
    client
        .call(
            "crewmate_secret_set",
            json!({"id": id, "key": "ANTHROPIC_API_KEY", "value": "sk-test", "mode": "env"}),
        )
        .await
        .expect("secret");
    let t = send(&client, &id).await;
    wait_task_state(&client, &id, &t, "running", HANG).await;
    client
        .call("crewmate_cancel", json!({"id": id, "task": t}))
        .await
        .ok();
    engine_login::TEST_GATE.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

/// Shorten the watchdog for the hostd of this test: look after 300 ms, stall after 900 ms.
fn quick_watchdog() {
    use crate::crew::runner::watchdog::TEST_TIMING;
    TEST_TIMING.set(Some((
        Duration::from_millis(300),
        Duration::from_millis(900),
        Duration::from_millis(100),
    )));
}

// The watchdog: a terminal that went quiet on omp's first-run wizard (what a server with no sign-in showed for good)
// ends the task as `needs_signin`, and the agent's process is ended.
#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_terminal_on_the_engines_sign_in_screen_fails_the_task_as_needs_signin() {
    let _g = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let agent = fake_agent(
        tmp.path(),
        "agent",
        &format!("printf '{OMP_WIZARD}'; sleep 600"),
    );
    use_agent_bin(&agent);
    let client = daemon(&tmp.path().join("hostd")).await;
    quick_watchdog();
    let id = omp_crewmate(&client).await;
    let t = send(&client, &id).await;
    let failed = wait_task_state(&client, &id, &t, "failed", HANG).await;
    assert_eq!(failed["error_code"], "crew.engine.needs_signin", "{failed}");
    // Its sign-in row flipped as for a failed turn: the settings row offers Sign in.
    let status = client.call("crew_engine_status", json!({})).await.unwrap();
    let omp = status["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["engine"] == "omp")
        .unwrap();
    assert_eq!(omp["state"], "needs_signin", "{status}");
    crate::crew::runner::watchdog::TEST_TIMING.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// A terminal that is only quiet (no sign-in screen) is not failed: the run says `stalled` once, and goes on.
#[tokio::test(flavor = "multi_thread")]
async fn a_quiet_terminal_that_is_not_on_a_sign_in_screen_is_told_as_stalled_not_failed() {
    let _g = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let agent = fake_agent(tmp.path(), "agent", "echo thinking hard; sleep 600");
    use_agent_bin(&agent);
    let client = daemon(&tmp.path().join("hostd")).await;
    quick_watchdog();
    client
        .call("push_wants", json!({"caps": ["crew_run_events"]}))
        .await
        .unwrap();
    let mut events = client.events();
    let id = omp_crewmate(&client).await;
    let t = send(&client, &id).await;
    let stalled = tokio::time::timeout(HANG, async {
        loop {
            let ev = events.recv().await.expect("events");
            if ev["ev"] == "crew_run" && ev["task_id"] == t && ev["event"]["type"] == "stalled" {
                return (*ev).clone();
            }
        }
    })
    .await
    .expect("a stalled event");
    // The line the desktop's parser reads (`testdata/crew/crew_run_stalled.json`).
    // Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host a_quiet_terminal_that_is_not_on_a_sign_in_screen
    super::run_events::fixture(
        "crew_run_stalled.json",
        &json!([stalled]),
        &[(&id, "crewmate-1"), (&t, "task-1")],
    );
    let task = wait_task_state(&client, &id, &t, "running", HANG).await;
    assert_eq!(task["error_code"], Value::Null, "{task}");
    client
        .call("crewmate_cancel", json!({"id": id, "task": t}))
        .await
        .ok();
    crate::crew::runner::watchdog::TEST_TIMING.set(None);
    crate::crew::runner::set_test_agent_bin(None);
    client.call("shutdown", json!({})).await.ok();
}

// The screen test itself: only the engine's own screens count, and one engine's text says nothing of another's.
#[test]
fn only_the_engines_own_sign_in_screen_counts() {
    assert!(engine_login::on_login_screen(
        "omp",
        "Setup step 1 of 6\nSign in to your providers\nSelect provider to login"
    ));
    assert!(!engine_login::on_login_screen(
        "omp",
        "Reading src/main.rs\nrunning cargo test"
    ));
    assert!(!engine_login::on_login_screen(
        "claude",
        "Sign in to your providers"
    ));
    assert!(!engine_login::on_login_screen(
        "not-an-engine",
        "Sign in to your providers"
    ));
}

// Claude's first-run screen and omp's wizard are drawn by a TUI that moves the cursor between words (`ESC[1C`) instead of
// printing spaces: the text hostd reads off the pty (`strip_ansi`) is "Choosethetextstyle…", and a phrase with spaces never
// matched, so a task sat on that screen until the stall notice instead of failing with the Connect card (dogfood round 3).
#[test]
fn a_sign_in_screen_drawn_with_cursor_moves_is_still_recognised() {
    let drawn = |words: &[&str]| crate::strip_ansi(&words.join("\x1b[1C"));
    let claude = drawn(&["Choose", "the", "text", "style", "that", "looks", "best"]);
    assert_eq!(
        claude, "Choosethetextstylethatlooksbest",
        "what hostd reads"
    );
    assert!(engine_login::on_login_screen("claude", &claude));
    let omp = format!(
        "{}\n{}",
        drawn(&["Sign", "in", "to", "your", "providers"]),
        drawn(&["Select", "provider", "to", "login"])
    );
    assert!(engine_login::on_login_screen("omp", &omp));
    // Still only the engine's own screens, and an ordinary run's text is not one.
    assert!(!engine_login::on_login_screen("claude", &omp));
    assert!(!engine_login::on_login_screen(
        "omp",
        &drawn(&["Reading", "src/main.rs"])
    ));
}

// A client that cares about one engine (the sign-in card) asks for that row alone: it never waits for the slowest of the
// four probes, and a name that is no engine is refused, not answered with nothing.
#[tokio::test(flavor = "multi_thread")]
async fn engine_status_can_be_asked_for_one_engine_only() {
    let _g = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    status_omp(tmp.path());
    let _path = engine_login::TestPath::set(tmp.path().join("bin"));
    let client = daemon(&tmp.path().join("hostd")).await;
    let one = client
        .call(
            "crew_engine_status",
            json!({"refresh": true, "engine": "omp"}),
        )
        .await
        .unwrap();
    let rows = one["engines"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{one}");
    assert_eq!(rows[0]["engine"], "omp");
    assert_eq!(rows[0]["state"], "needs_signin", "{one}");
    let err = client
        .call("crew_engine_status", json!({"engine": "bash"}))
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("not an engine"), "{err:#}");
    client.call("shutdown", json!({})).await.ok();
}
