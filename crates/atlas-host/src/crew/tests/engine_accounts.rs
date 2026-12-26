//! Several engine accounts on one crew server (#1266), through a real hostd and a fake `claude` that answers what the real one
//! printed: a reply, or the usage-limit error of a plan that is used up. The fake reads which account it runs on from the
//! environment hostd gives it (`CLAUDE_CONFIG_DIR`, the folder of an added account; none for the default sign-in), and a
//! file per account in its test directory says what that account answers.
//!
//! The usage-limit stream is hand-made from the recorded billing one (`claude-error-billing.jsonl`): the installed claude
//! was not over its plan when this was written. The words are what `crew::engine::classify_failure` reads ("session limit").

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use atlas_core::progress::Coded;
use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::budget::{self, Day};
use crate::server::Hub;

const HANG: Duration = atlas_core::scaling::HANG;

/// What claude prints when the plan is used up: the assistant's own line and the failed result.
const LIMIT: &str = concat!(
    r#"{"type":"system","subtype":"init","session_id":"s-limit","mcp_servers":[],"model":"claude-opus-5-5"}"#,
    "\n",
    r#"{"type":"assistant","message":{"id":"m1","role":"assistant","type":"message","content":[{"type":"text","text":"You've hit your session limit · resets 2pm (UTC)"}]},"session_id":"s-limit","error":"rate_limit","is_api_error_message":true,"api_error_status":429}"#,
    "\n",
    r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"terminal_reason":"api_error","result":"You've hit your session limit · resets 2pm (UTC)","session_id":"s-limit"}"#,
    "\n",
);

/// A call of the engine that ends with a tool call before the limit.
const TOOL_CALL: &str = r#"{"type":"assistant","message":{"id":"m0","role":"assistant","type":"message","content":[{"type":"tool_use","id":"toolu_1","name":"Bash","input":{"command":"echo once"}}]},"session_id":"s-limit"}"#;

/// The fake `claude`: logs which account it runs on, then does what the files of that account in `tmp` say.
fn claude(tmp: &Path) -> PathBuf {
    let t = tmp.display();
    fake_agent(
        tmp,
        "claude",
        &format!(
            r#"T="{t}"
cfg="${{CLAUDE_CONFIG_DIR:-}}"
if [ -n "$cfg" ]; then id=$(basename "$(dirname "$cfg")"); else id=default; fi
# The status check hostd runs for a sign-in: every account is signed in unless its `signedout-<id>` file is there.
if [ "$1 $2" = "auth status" ]; then
  if [ -f "$T/signedout-$id" ]; then echo "Not logged in" >&2; exit 1; fi
  echo '{{"loggedIn":true}}'; exit 0
fi
# The usage request (`crew::plan_usage`), answered from `usage-<id>`: no model turn, so it is not one of `calls`.
if [ "$1 $2 $3" = "-p --input-format stream-json" ]; then
  read -r line
  case "$line" in *get_usage*) echo "$id" >> "$T/usage-calls"; cat "$T/usage-$id" 2>/dev/null; exit 0;; esac
fi
echo "$id" >> "$T/calls"
# `ANTHROPIC_API_KEY` is what an API key account is given: a task that echoes it must never show it.
if [ -f "$T/echo-key" ]; then key="${{ANTHROPIC_API_KEY:-none}}"; else key=""; fi
touch "$T/up-$id"
if [ -f "$T/together" ]; then
  n=0
  while [ "$(ls "$T"/up-* 2>/dev/null | wc -l)" -lt 2 ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done
fi
if [ -f "$T/limit-$id" ]; then
  if [ -f "$T/tool-$id" ]; then
    printf '%s\n' '{TOOL_CALL}'
    echo x >> "$T/tool-ran"
  fi
  cat "$T/limit.jsonl"
  exit 1
fi
if [ -f "$T/wait-$id" ]; then
  printf '%s\n' "$(cat "$T/retry.jsonl")"
  sleep 600
fi
printf '%s\n' '{{"type":"system","subtype":"init","session_id":"s-ok","mcp_servers":[],"model":"m"}}'
printf '%s\n' "{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"session_id\":\"s-ok\",\"result\":\"served-by:$id${{key:+ $key}}\"}}"
"#
        ),
    )
}

struct Rig {
    _bin: tokio::sync::MutexGuard<'static, ()>,
    /// The fake `claude` is also the one the status check runs.
    _path: crate::crew::engine_login::TestPath,
    tmp: tempfile::TempDir,
    dir: PathBuf,
    client: HostClient,
    hub: Arc<Hub>,
    clock: Arc<AtomicU64>,
}

impl Rig {
    async fn new() -> Self {
        let bin = lock_agent_bin().await;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        std::fs::write(tmp.path().join("limit.jsonl"), LIMIT).unwrap();
        let prog = claude(tmp.path());
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
            "claude".to_string(),
            prog.to_string_lossy().into_owned(),
        )));
        // Noon UTC of today, as the budget tests do: a clock the test moves by hand.
        let clock = Arc::new(AtomicU64::new(
            Day::of(budget::now(), None).start + 12 * 3600,
        ));
        budget::TEST_CLOCK.set(Some(clock.clone()));
        crate::crew::runner::accounts::TEST_POLL.set(Some(Duration::from_millis(50)));
        let client = daemon(&dir).await;
        let hub = hub_of(&dir).await;
        Self {
            _bin: bin,
            _path: crate::crew::engine_login::TestPath::set(prog.parent().unwrap().to_path_buf()),
            tmp,
            dir,
            client,
            hub,
            clock,
        }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn set(&self, name: &str, on: bool) {
        if on {
            std::fs::write(self.file(name), "x").unwrap();
        } else {
            let _ = std::fs::remove_file(self.file(name));
        }
    }

    /// The accounts the fake engine ran on, in the order it did.
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.file("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// A subscription account of claude called `label`: its id.
    async fn add(&self, label: &str) -> String {
        let v = self
            .client
            .call(
                "crew_engine_account_add",
                json!({"engine": "claude", "label": label}),
            )
            .await
            .unwrap();
        v["account"]["id"].as_str().unwrap().to_string()
    }

    /// A crewmate on claude that may use `accounts` (in that order), or every account when `None`.
    async fn crewmate(&self, name: &str, accounts: Option<&[&str]>) -> String {
        let mut engine = json!({"kind": "claude"});
        if let Some(a) = accounts {
            engine["accounts"] = json!(a);
        }
        self.client
            .call(
                "crewmate_create",
                json!({"name": name, "role": "r", "agent": "claude", "approval": "auto", "engine": engine}),
            )
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    async fn send(&self, id: &str) -> String {
        self.client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "do it", "source": "test"}),
            )
            .await
            .unwrap()["task"]["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Send a task and wait for it to end `done`.
    async fn run(&self, id: &str) -> Value {
        let t = self.send(id).await;
        wait_task_state(&self.client, id, &t, "done", HANG).await
    }

    /// The crewmate's audit entries of `kind`, as `crewmate_audit` reads them.
    async fn audit(&self, crewmate: &str, kind: &str) -> Vec<Value> {
        self.client
            .call(
                "crewmate_audit",
                json!({"id": crewmate, "kind": kind, "limit": 500}),
            )
            .await
            .unwrap()["entries"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn stop(self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        crate::crew::runner::accounts::TEST_POLL.set(None);
        budget::TEST_CLOCK.set(None);
        self.client.call("shutdown", json!({})).await.ok();
    }
}

fn code_of(e: &anyhow::Error) -> &Coded {
    e.chain()
        .find_map(|c| c.downcast_ref::<Coded>())
        .unwrap_or_else(|| panic!("not coded: {e:#}"))
}

fn account_of(task: &Value) -> String {
    task["run"]["account"]["id"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

// Acceptance 1: two Claude accounts, two crewmates on one each at the same time, and the task record names the account.
#[tokio::test(flavor = "multi_thread")]
async fn two_accounts_carry_two_crewmates_at_the_same_time_and_the_task_names_its_account() {
    let r = Rig::new().await;
    let (work, home) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let (ana, bia) = (
        r.crewmate("Ana", Some(&[&work])).await,
        r.crewmate("Bia", Some(&[&home])).await,
    );
    // Each run waits until the other one is up: sequential runs would never both be there.
    r.set("together", true);
    let (ta, tb) = (r.send(&ana).await, r.send(&bia).await);
    let a = wait_task_state(&r.client, &ana, &ta, "done", HANG).await;
    let b = wait_task_state(&r.client, &bia, &tb, "done", HANG).await;
    assert_eq!(a["result"], format!("served-by:{work}"), "{a}");
    assert_eq!(b["result"], format!("served-by:{home}"), "{b}");
    assert_eq!(account_of(&a), work);
    assert_eq!(a["run"]["account"]["label"], "Work Claude");
    assert_eq!(account_of(&b), home);
    r.stop().await;
}

// Acceptance 5: a server with one account behaves as it did, and a client that knows no `account` still works.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_with_one_account_runs_on_the_default_sign_in_and_names_no_account() {
    let r = Rig::new().await;
    let id = r.crewmate("Ana", None).await;
    let t = r.run(&id).await;
    assert_eq!(t["result"], "served-by:default", "{t}");
    assert!(t["run"].get("account").is_none(), "{t}");
    assert!(r.audit(&id, "engine_account_failed").await.is_empty());
    // The status an older client reads is unchanged: one row per engine with the default sign-in's state.
    let s = r
        .client
        .call("crew_engine_status", json!({}))
        .await
        .unwrap();
    let claude = s["engines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["engine"] == "claude")
        .unwrap();
    assert!(claude["state"].is_string(), "{claude}");
    assert_eq!(claude["accounts"].as_array().unwrap().len(), 1, "{claude}");
    assert_eq!(claude["accounts"][0]["id"], "default");
    r.stop().await;
}

// Acceptance 2: a task on an account at its plan limit moves to the second without repeating anything, the first one is
// not asked again while it is held, and it returns when the hold ends.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_moves_on_when_the_plan_is_used_up_and_the_first_account_returns_when_the_hold_ends()
{
    let r = Rig::new().await;
    let (first, second) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&first, &second])).await;
    r.set(&format!("limit-{first}"), true);

    let t = r.run(&id).await;
    assert_eq!(t["result"], format!("served-by:{second}"), "{t}");
    assert_eq!(
        account_of(&t),
        second,
        "the task names the account that carried it: {t}"
    );
    assert_eq!(
        r.calls(),
        [first.clone(), second.clone()],
        "first asked once, then second"
    );
    // The moves are audited and said in the task.
    let failed = r.audit(&id, "engine_account_failed").await;
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["account"], first.as_str());
    assert_eq!(failed[0]["code"], "crew.engine.usage_limit");
    assert_eq!(failed[0]["moves_on"], true);
    assert_eq!(failed[0]["repeated"], false);
    let moved = r.audit(&id, "engine_account_moved").await;
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(
        (moved[0]["from"].as_str(), moved[0]["to"].as_str()),
        (Some(first.as_str()), Some(second.as_str()))
    );
    let steps: Vec<&str> = t["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["text"].as_str())
        .collect();
    assert!(
        steps
            .iter()
            .any(|s| s.contains("Work Claude") && s.contains("Personal Claude")),
        "{steps:?}"
    );
    // The status says the first is held, and until when (the engine did not say: the default hold).
    let s = r
        .client
        .call("crew_engine_status", json!({"engine": "claude"}))
        .await
        .unwrap();
    let row = s["engines"][0]["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == first.as_str())
        .unwrap()
        .clone();
    assert_eq!(row["hold"]["code"], "crew.engine.usage_limit", "{row}");
    assert_eq!(row["hold"]["known"], false);
    assert_eq!(
        row["hold"]["until"],
        budget::now() + crate::crew::engine_accounts::DEFAULT_HOLD
    );

    // A new task does not ask the account that is held.
    let t2 = r.run(&id).await;
    assert_eq!(account_of(&t2), second);
    assert_eq!(
        r.calls().iter().filter(|c| **c == first).count(),
        1,
        "{:?}",
        r.calls()
    );

    // The plan is back and the hold is over: the first account carries the next task.
    r.set(&format!("limit-{first}"), false);
    r.clock.fetch_add(
        crate::crew::engine_accounts::DEFAULT_HOLD + 1,
        Ordering::SeqCst,
    );
    let t3 = r.run(&id).await;
    assert_eq!(t3["result"], format!("served-by:{first}"), "{t3}");
    assert_eq!(account_of(&t3), first);
    r.stop().await;
}

// A turn that has run a tool call is never repeated on another account: the task ends as it always did, and the next
// task is the one that runs on the next account.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_ran_a_tool_call_is_not_repeated_on_the_next_account() {
    let r = Rig::new().await;
    let (first, second) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&first, &second])).await;
    r.set(&format!("limit-{first}"), true);
    r.set(&format!("tool-{first}"), true);

    let t = r.send(&id).await;
    let failed = wait_task_state(&r.client, &id, &t, "failed", HANG).await;
    assert_eq!(failed["error_code"], "crew.engine.usage_limit", "{failed}");
    assert_eq!(account_of(&failed), first, "it never moved: {failed}");
    // The call ran once, and the second account was not asked to do the turn again.
    assert_eq!(
        std::fs::read_to_string(r.file("tool-ran"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    assert_eq!(
        r.calls(),
        std::slice::from_ref(&first),
        "the second account never saw the turn"
    );
    let audit = r.audit(&id, "engine_account_failed").await;
    assert_eq!(audit[0]["moves_on"], false, "{audit:?}");
    assert_eq!(audit[0]["repeated"], false);

    // The account is held, so the next task runs on the second.
    let t2 = r.run(&id).await;
    assert_eq!(account_of(&t2), second, "{t2}");
    r.stop().await;
}

// A claude that waits out its plan limit (it says so and sleeps until the reset) is not waited for when another account
// can carry the turn.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_waits_out_a_plan_limit_moves_on_without_waiting_for_the_reset() {
    let r = Rig::new().await;
    let (first, second) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&first, &second])).await;
    // A fixed time: the reply is also the fixture the desktop and the phone read.
    r.clock.store(1_797_990_000, Ordering::SeqCst);
    let resets = budget::now() + 7200;
    std::fs::write(
        r.file("retry.jsonl"),
        format!(
            r#"{{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"retry_delay_ms":60000,"error_status":429,"error":"rate_limit","usage_limit":{{"resets_at":{resets},"rate_limit_type":"five_hour"}},"session_id":"s"}}"#
        ),
    )
    .unwrap();
    r.set(&format!("wait-{first}"), true);
    let t = r.run(&id).await;
    assert_eq!(account_of(&t), second, "{t}");
    // The reset the engine named is the hold: known, and exactly when it said.
    let s = r
        .client
        .call("crew_engine_status", json!({"engine": "claude"}))
        .await
        .unwrap();
    let row = s["engines"][0]["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == first.as_str())
        .unwrap()
        .clone();
    assert_eq!(row["hold"]["known"], true, "{row}");
    assert_eq!(row["hold"]["until"], resets);
    r.stop().await;
}

// Acceptance 3: with every account at its limit the task parks on a card with the earliest return, is not failed, goes on by
// itself when the first account is back, and ends only when the owner cancels.
#[tokio::test(flavor = "multi_thread")]
async fn with_every_account_at_its_limit_the_task_parks_until_the_earliest_return_and_goes_on_by_itself()
 {
    let r = Rig::new().await;
    let (first, second) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&first, &second])).await;
    r.set(&format!("limit-{first}"), true);
    r.set(&format!("limit-{second}"), true);

    let t = r.send(&id).await;
    let parked = wait_task_state(&r.client, &id, &t, "waiting_action", HANG).await;
    let card = &parked["action"];
    assert_eq!(card["kind"], "engine_limit", "{parked}");
    let until = budget::now() + crate::crew::engine_accounts::DEFAULT_HOLD;
    assert_eq!(card["until"], until, "{card}");
    assert_eq!(card["accounts"].as_array().unwrap().len(), 2, "{card}");
    assert_eq!(card["code"], "crew.engine.accounts_at_limit");
    // Parking is no failure, and it holds no agent: another crewmate of the server is not made to wait.
    assert!(parked["error"].is_null(), "{parked}");
    assert!(r.hub.crew.agent_slots.limit() > 0);

    // The plan came back and the time passed: it goes on by itself, on the first account, and is `done`, never `failed`.
    r.set(&format!("limit-{first}"), false);
    r.clock.fetch_add(
        crate::crew::engine_accounts::DEFAULT_HOLD + 1,
        Ordering::SeqCst,
    );
    let done = wait_task_state(&r.client, &id, &t, "done", HANG).await;
    assert_eq!(done["result"], format!("served-by:{first}"), "{done}");
    r.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_parked_task_ends_cancelled_and_never_failed_when_the_owner_cancels() {
    let r = Rig::new().await;
    let (first, second) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&first, &second])).await;
    r.set(&format!("limit-{first}"), true);
    r.set(&format!("limit-{second}"), true);
    let t = r.send(&id).await;
    wait_task_state(&r.client, &id, &t, "waiting_action", HANG).await;
    // #667: a message sent while the card waits is queued, and cancelling the card is what lets it run.
    let next = r.send(&id).await;
    r.client
        .call("crewmate_cancel", json!({"id": id, "task": t}))
        .await
        .unwrap();
    let ended = wait_task_state(&r.client, &id, &t, "cancelled", HANG).await;
    assert_ne!(ended["state"], "failed", "{ended}");
    wait_task_state(&r.client, &id, &next, "waiting_action", HANG).await;
    r.stop().await;
}

// The owner's own answers to the card: `retry` tries the accounts again at once, `stop` ends the task.
#[tokio::test(flavor = "multi_thread")]
async fn the_owner_can_stop_a_parked_task_and_a_card_answer_other_than_retry_or_stop_is_refused() {
    let r = Rig::new().await;
    let (first, second) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&first, &second])).await;
    r.set(&format!("limit-{first}"), true);
    r.set(&format!("limit-{second}"), true);
    let t = r.send(&id).await;
    wait_task_state(&r.client, &id, &t, "waiting_action", HANG).await;
    let refused = r
        .client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": t, "value": "raise"}),
        )
        .await
        .unwrap_err();
    assert!(format!("{refused:#}").contains("retry"), "{refused:#}");
    r.client
        .call(
            "crewmate_action_answer",
            json!({"id": id, "task": t, "value": "stop"}),
        )
        .await
        .unwrap();
    let ended = wait_task_state(&r.client, &id, &t, "cancelled", HANG).await;
    assert_eq!(
        ended["error_code"], "crew.engine.accounts_at_limit",
        "{ended}"
    );
    r.stop().await;
}

// An older client sends the engine without `accounts` when it edits the model: the list stays. One that knows it clears it
// with an empty list.
#[tokio::test(flavor = "multi_thread")]
async fn an_update_that_does_not_name_the_accounts_keeps_them_and_an_empty_list_clears_them() {
    let r = Rig::new().await;
    let a = r.add("Work Claude").await;
    let id = r.crewmate("Ana", Some(&[&a])).await;
    let list = |v: &Value| {
        v["crewmates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id.as_str())
            .unwrap()
            .clone()
    };
    r.client
        .call(
            "crewmate_update",
            json!({"id": id, "engine": {"kind": "claude", "model": "opus"}}),
        )
        .await
        .unwrap();
    let c = list(&r.client.call("crewmate_list", json!({})).await.unwrap());
    assert_eq!(c["engine"]["accounts"], json!([a]), "{c}");
    assert_eq!(c["engine"]["model"], "opus");
    r.client
        .call(
            "crewmate_update",
            json!({"id": id, "engine": {"kind": "claude", "accounts": []}}),
        )
        .await
        .unwrap();
    let c = list(&r.client.call("crewmate_list", json!({})).await.unwrap());
    assert!(c["engine"].get("accounts").is_none(), "{c}");
    // An account that does not exist, or one of another engine, is refused with what to do.
    let e = r
        .client
        .call(
            "crewmate_update",
            json!({"id": id, "engine": {"kind": "claude", "accounts": ["acc-nope"]}}),
        )
        .await
        .unwrap_err();
    assert!(format!("{e:#}").contains("crew_engine_status"), "{e:#}");
    r.stop().await;
}

// Removing an account takes it out of every crewmate's list and deletes what it held.
#[tokio::test(flavor = "multi_thread")]
async fn removing_an_account_signs_it_out_and_drops_it_from_the_crewmates_that_had_it() {
    let r = Rig::new().await;
    let (a, b) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&a, &b])).await;
    assert!(r.dir.join("engine-accounts").join(&a).is_dir());
    r.client
        .call("crew_engine_account_remove", json!({"account": a}))
        .await
        .unwrap();
    assert!(
        !r.dir.join("engine-accounts").join(&a).exists(),
        "its folder is gone"
    );
    let list = r.client.call("crewmate_list", json!({})).await.unwrap();
    let c = list["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!(c["engine"]["accounts"], json!([b]), "{c}");
    let status = r
        .client
        .call("crew_engine_status", json!({"engine": "claude"}))
        .await
        .unwrap();
    let ids: Vec<&str> = status["engines"][0]["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|a| a["id"].as_str())
        .collect();
    assert_eq!(ids, ["default", b.as_str()]);
    // Two accounts of an engine cannot share a label, whatever its case.
    let e = r
        .client
        .call(
            "crew_engine_account_add",
            json!({"engine": "claude", "label": "personal claude"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e).code, "hostd.invalid_argument");
    // An engine that takes one sign-in only has no accounts to add.
    let e = r
        .client
        .call(
            "crew_engine_account_add",
            json!({"engine": "omp", "label": "x"}),
        )
        .await
        .unwrap_err();
    assert_eq!(code_of(&e).code, "crew.engine_account.unsupported");
    r.stop().await;
}

/// A provider that accepts the key `sk-good-…` and refuses every other: a list of models answered 200 or 401.
async fn fake_provider() -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = s.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_lowercase();
                let ok = req.starts_with("get /v1/models") && req.contains("x-api-key: sk-good");
                let status = if ok { "200 OK" } else { "401 Unauthorized" };
                let _ = s
                    .write_all(format!("HTTP/1.1 {status}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}").as_bytes())
                    .await;
            });
        }
    });
    base
}

/// Every file under `dir` whose bytes hold `needle`, except the key file itself (the one place a key lives).
fn files_holding(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut hits = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().is_some_and(|n| n != "key")
                && std::fs::read(&p).is_ok_and(|b| String::from_utf8_lossy(&b).contains(needle))
            {
                hits.push(p);
            }
        }
    }
    hits
}

// Acceptance 4 and "key refused (not added, reason shown)": a key the provider refuses adds nothing; one it accepts is kept
// where only hostd reads it, and appears in no reply, no audit line, no log and no task text.
#[tokio::test(flavor = "multi_thread")]
async fn an_api_key_is_checked_first_and_then_never_appears_in_a_reply_a_log_the_audit_or_a_task() {
    let r = Rig::new().await;
    crate::crew::engine_accounts::check::TEST_BASE.set(Some(fake_provider().await));
    let bad = "sk-bad-0123456789abcdef";
    let e = r
        .client
        .call(
            "crew_engine_account_add",
            json!({"engine": "claude", "label": "API key 1", "api_key": bad}),
        )
        .await
        .unwrap_err();
    let c = code_of(&e);
    assert_eq!(c.code, "crew.engine_account.key_refused");
    assert_eq!(c.args["reason"], "rejected");
    assert_eq!(c.args["status"], 401);
    assert!(
        !format!("{e:#}").contains(bad),
        "the refusal does not echo the key: {e:#}"
    );
    let s = r
        .client
        .call("crew_engine_status", json!({"engine": "claude"}))
        .await
        .unwrap();
    assert_eq!(
        s["engines"][0]["accounts"].as_array().unwrap().len(),
        1,
        "nothing was added: {s}"
    );
    assert!(
        files_holding(&r.dir, bad).is_empty(),
        "a refused key is not kept anywhere"
    );

    let key = "sk-good-0123456789abcdefghij";
    let v = r
        .client
        .call(
            "crew_engine_account_add",
            json!({"engine": "claude", "label": "API key 1", "api_key": key}),
        )
        .await
        .unwrap();
    assert!(
        !v.to_string().contains(key),
        "the reply never carries the key: {v}"
    );
    assert_eq!(v["account"]["kind"], "api_key");
    assert_eq!(v["account"]["state"], "signed_in");
    let id = v["account"]["id"].as_str().unwrap().to_string();

    // It is on disk once, readable by hostd's user alone.
    let key_file = r.dir.join("engine-accounts").join(&id).join("key");
    assert_eq!(std::fs::read_to_string(&key_file).unwrap().trim(), key);
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o077,
            0,
            "a key file only its owner reads"
        );
        let folder = r.dir.join("engine-accounts").join(&id);
        assert_eq!(
            std::fs::metadata(&folder).unwrap().permissions().mode() & 0o077,
            0,
            "an account folder only its owner enters"
        );
    }

    // A task that runs on it gets the key in its environment, and a reply that echoes it says `[secret:..]`.
    r.set("echo-key", true);
    let crew = r.crewmate("Ana", Some(&[&id])).await;
    let t = r.run(&crew).await;
    let result = t["result"].as_str().unwrap();
    assert!(result.contains("served-by:"), "{t}");
    assert!(!result.contains(key), "the key reached the task text: {t}");
    assert!(result.contains("[secret:"), "{t}");
    let status = r
        .client
        .call("crew_engine_status", json!({"refresh": true}))
        .await
        .unwrap();
    assert!(!status.to_string().contains(key), "{status}");
    let list = r.client.call("crewmate_list", json!({})).await.unwrap();
    assert!(!list.to_string().contains(key));
    let leaked = files_holding(&r.dir, key);
    assert!(leaked.is_empty(), "the key is in {leaked:?}");
    r.stop().await;
    crate::crew::engine_accounts::check::TEST_BASE.set(None);
}

/// `v` with every real account id replaced by a stable name, so a fixture does not change from one run to the next.
fn named(v: &Value, ids: &[(&str, &str)]) -> Value {
    let mut text = v.to_string();
    for (id, name) in ids {
        text = text.replace(id, name);
    }
    serde_json::from_str(&text).unwrap()
}

// Contract with the clients (`testdata/crew/crew_engine_accounts.json`, read by the desktop's accounts tests and the phone's
// `crew_engine_accounts_contract_test.dart`): the replies and the card as a real hostd serializes them, from a server with
// a subscription account held at its plan limit, an API key and a crewmate that waits for every account to come back.
// Regenerate: `UPDATE_FIXTURES=1 cargo test -p atlas-host --lib -- crew::tests::engine_accounts`.
#[tokio::test(flavor = "multi_thread")]
async fn engine_account_fixtures_are_real_payloads() {
    let r = Rig::new().await;
    // A day-free clock: every `until` of the fixture is the same on every run.
    r.clock.store(1_760_000_000, Ordering::SeqCst);
    crate::crew::engine_accounts::check::TEST_BASE.set(Some(fake_provider().await));

    let added = r
        .client
        .call(
            "crew_engine_account_add",
            json!({"engine": "claude", "label": "Work Claude"}),
        )
        .await
        .unwrap();
    let work = added["account"]["id"].as_str().unwrap().to_string();
    let keyed = r
        .client
        .call(
            "crew_engine_account_add",
            json!({"engine": "claude", "label": "API key 1", "api_key": "sk-good-0123456789abcdefghij"}),
        )
        .await
        .unwrap();
    let key = keyed["account"]["id"].as_str().unwrap().to_string();
    let refused = r
        .client
        .call(
            "crew_engine_account_add",
            json!({"engine": "claude", "label": "Bad key", "api_key": "sk-bad-0123456789abcdef"}),
        )
        .await
        .unwrap_err();
    let refused = code_of(&refused);

    // The crewmate may use the subscription and the key; both are at their limit, so its task parks.
    let id = r.crewmate("Ana", Some(&[&work, &key])).await;
    r.set(&format!("limit-{work}"), true);
    r.set(&format!("limit-{key}"), true);
    let t = r.send(&id).await;
    let parked = wait_task_state(&r.client, &id, &t, "waiting_action", HANG).await;
    let status = r
        .client
        .call("crew_engine_status", json!({"engine": "claude"}))
        .await
        .unwrap();

    // It goes on by itself on the first account when the plan is back; the task then names it.
    r.set(&format!("limit-{work}"), false);
    r.clock.fetch_add(
        crate::crew::engine_accounts::DEFAULT_HOLD + 1,
        Ordering::SeqCst,
    );
    let done = wait_task_state(&r.client, &id, &t, "done", HANG).await;
    assert_eq!(done["run"]["account"]["id"], work.as_str(), "{done}");

    let ids = [(work.as_str(), "acc-work"), (key.as_str(), "acc-key")];
    let fixture = named(
        &json!({
            "add": added,
            "add_key": keyed,
            "key_refused": {"code": refused.code, "args": refused.args, "message": refused.message},
            "status": status,
            "card": parked["action"],
            "waiting_on": parked["run"]["waiting_on"],
            "ran_on": done["run"]["account"],
        }),
        &ids,
    );
    assert_eq!(fixture["card"]["kind"], "engine_limit", "{fixture}");
    assert!(
        !fixture.to_string().contains("sk-"),
        "a key is in the fixture: {fixture}"
    );
    super::contract::check("crew_engine_accounts.json", &fixture);
    r.stop().await;
    crate::crew::engine_accounts::check::TEST_BASE.set(None);
}

/// The recorded `get_usage` answer of claude 2.1.340 with these percentages and resets (five hours, week).
fn usage(five: u32, week: u32, resets: u64) -> String {
    let at = jiff::Timestamp::from_second(resets as i64)
        .unwrap()
        .to_string();
    include_str!("../plan_usage/testdata/claude-2.1.340.jsonl")
        .replace("\"utilization\":56", &format!("\"utilization\":{five}"))
        .replace("\"utilization\":85", &format!("\"utilization\":{week}"))
        .replace("2026-12-23T04:00:00+00:00", &at)
        .replace("2026-12-27T01:00:00+00:00", &at)
}

// #1267: the windows the engine reports, per account; an account whose source stops answering shows no number.
#[tokio::test(flavor = "multi_thread")]
async fn crew_plan_usage_reads_each_account_and_never_makes_a_number_up() {
    let r = Rig::new().await;
    let work = r.add("Work Claude").await;
    let id = r.crewmate("Ana", Some(&[&work])).await;
    // A fixed time: the reply is also the fixture the desktop and the phone read.
    r.clock.store(1_797_990_000, Ordering::SeqCst);
    let resets = budget::now() + 7200;
    std::fs::write(r.file(&format!("usage-{work}")), usage(56, 85, resets)).unwrap();

    let v = r.client.call("crew_plan_usage", json!({})).await.unwrap();
    let rows = v["readings"].as_array().unwrap();
    let mine = rows.iter().find(|x| x["account"] == work.as_str()).unwrap();
    assert_eq!(mine["state"], "ok", "{mine}");
    assert_eq!(mine["label"], "Work Claude");
    assert_eq!(mine["crewmates"], json!([id]));
    assert_eq!(mine["windows"][0]["name"], "5h");
    assert_eq!(mine["windows"][0]["used_pct"], 56);
    assert_eq!(mine["windows"][1]["used_pct"], 85);
    assert_eq!(mine["windows"][1]["resets_at"], resets);
    assert!(
        r.calls().is_empty(),
        "reading runs no turn: {:?}",
        r.calls()
    );
    let text = v
        .to_string()
        .replace(&work, "acc-000000000000")
        .replace(&id, "cm-ana");
    super::contract::check(
        "crew_plan_usage.json",
        &serde_json::from_str(&text).unwrap(),
    );

    // Asked again within the minute: the cache answers. Past it, a source that is gone leaves the last value, stale.
    std::fs::remove_file(r.file(&format!("usage-{work}"))).unwrap();
    r.clock.fetch_add(61, Ordering::SeqCst);
    let v = r
        .client
        .call("crew_plan_usage", json!({"refresh": true}))
        .await
        .unwrap();
    let mine = v["readings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["account"] == work.as_str())
        .unwrap()
        .clone();
    assert_eq!(
        (mine["state"].as_str(), mine["reason"].as_str()),
        (Some("stale"), Some("failed")),
        "{mine}"
    );
    assert_eq!(mine["windows"][1]["used_pct"], 85);
    r.stop().await;
}

// #1267 and #1380: the engine refuses without saying until when; the account is held until the reset of the used-up window.
#[tokio::test(flavor = "multi_thread")]
async fn a_limit_hold_ends_at_the_reset_the_engine_reports() {
    let r = Rig::new().await;
    let (first, second) = (r.add("Work Claude").await, r.add("Personal Claude").await);
    let id = r.crewmate("Ana", Some(&[&first, &second])).await;
    let resets = budget::now() + 3 * 86_400;
    r.set(&format!("limit-{first}"), true);
    std::fs::write(r.file(&format!("usage-{first}")), usage(40, 100, resets)).unwrap();

    r.run(&id).await;
    let s = r
        .client
        .call("crew_engine_status", json!({"engine": "claude"}))
        .await
        .unwrap();
    let held = s["engines"][0]["accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == first.as_str())
        .unwrap()
        .clone();
    assert_eq!(held["hold"]["until"], resets, "{held}");
    assert_eq!(held["hold"]["known"], true, "{held}");

    // Past the 30 minutes a hold of unknown end lasts, the account is still held: the next task stays on the second.
    r.set(&format!("limit-{first}"), false);
    r.clock.fetch_add(
        crate::crew::engine_accounts::DEFAULT_HOLD + 60,
        Ordering::SeqCst,
    );
    assert_eq!(r.run(&id).await["result"], format!("served-by:{second}"));
    // At the reset the engine reported, the first is back.
    r.clock.store(resets + 1, Ordering::SeqCst);
    assert_eq!(r.run(&id).await["result"], format!("served-by:{first}"));
    r.stop().await;
}

// #1267: above the owner's share automations do not start, what the owner asks does.
#[tokio::test(flavor = "multi_thread")]
async fn the_hold_rule_skips_an_automation_and_never_the_owners_task() {
    use crate::crew::triggers::gate::{Event, Kind, Reason, Verdict, gate};
    let r = Rig::new().await;
    let id = r.crewmate("Ana", None).await;
    r.client
        .call(
            "crewmate_triggers_set",
            json!({"id": id, "triggers": [{"id": "iv", "kind": {"type": "interval", "every_secs": 86400},
                   "enabled": true, "prompt": "look"}]}),
        )
        .await
        .unwrap();
    std::fs::write(
        r.file("usage-default"),
        usage(10, 85, budget::now() + 86_400),
    )
    .unwrap();
    r.client
        .call("crew_settings_set", json!({"plan_hold_pct": 80}))
        .await
        .unwrap();
    r.client.call("crew_plan_usage", json!({})).await.unwrap();

    let fired = gate(
        &r.hub,
        &id,
        "iv",
        budget::now(),
        Event::own(Kind::Interval, "look"),
    );
    assert_eq!(fired, Verdict::Skipped(Reason::Plan));
    let skipped = r.audit(&id, "trigger_skipped").await;
    assert_eq!(skipped[0]["reason"], "plan", "{skipped:?}");
    assert_eq!(r.run(&id).await["state"], "done");
    // The window reset: the automation runs again.
    let later = budget::now() + 90_000;
    assert!(matches!(
        gate(&r.hub, &id, "iv", later, Event::own(Kind::Interval, "look")),
        Verdict::Fired(_)
    ));
    r.stop().await;
}

// #1267: the timer reads only the accounts of a crewmate that is working, and at most every five minutes.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_timer_reads_an_account_while_its_crewmate_works() {
    let r = Rig::new().await;
    let id = r.crewmate("Ana", None).await;
    std::fs::write(r.file("usage-default"), usage(10, 20, budget::now() + 7200)).unwrap();
    let asked = || {
        std::fs::read_to_string(r.file("usage-calls"))
            .unwrap_or_default()
            .lines()
            .count()
    };
    crate::crew::plan_usage::tick(&r.hub).await;
    assert_eq!(asked(), 0, "nobody works, nothing is asked");
    r.hub.crew.runners.test_set_running(&id, "t", true);
    crate::crew::plan_usage::tick(&r.hub).await;
    r.clock.fetch_add(60, Ordering::SeqCst);
    crate::crew::plan_usage::tick(&r.hub).await;
    assert_eq!(asked(), 1);
    r.clock.fetch_add(241, Ordering::SeqCst);
    crate::crew::plan_usage::tick(&r.hub).await;
    assert_eq!(asked(), 2);
    r.hub.crew.runners.test_set_running(&id, "t", false);
    r.stop().await;
}

// #1267: the agent's `my_limits` says how much of the plan it runs on is used, as last read.
#[tokio::test(flavor = "multi_thread")]
async fn my_limits_tells_the_agent_how_much_of_its_plan_is_used() {
    let r = Rig::new().await;
    let id = r.crewmate("Ana", None).await;
    std::fs::write(r.file("usage-default"), usage(56, 85, budget::now() + 7200)).unwrap();
    let task = r.run(&id).await;
    r.client.call("crew_plan_usage", json!({})).await.unwrap();
    let pane = format!("crew:{id}:{}", task["id"].as_str().unwrap());
    let (status, body) =
        super::prove_ui::post_hook(&r.dir, &id, "my_limits", json!({"pane_key": pane})).await;
    assert!(status.contains("200"), "{status} {body}");
    assert_eq!(body["plan"]["windows"][1]["used_pct"], 85, "{body}");
    r.stop().await;
}
