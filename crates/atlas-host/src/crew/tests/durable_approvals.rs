//! Durable approvals (#712, R15): a held call ends the run, nothing runs while it waits, and the engine session continues
//! after the answer, a day later or after a restart. A real hostd, a real git repository, and a claude-shaped fake engine
//! that crosses the real hook route the way claude's permission tool does and ends its turn the way claude does on
//! `interrupt` (`terminal_reason: aborted_streaming`, measured on claude 2.1.332).

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::clean_tree::remote;
use super::fixture::{daemon, fake_agent, hub_of, lock_agent_bin, wait_task_state};
use super::slot_limits::task_of;
use crate::HostClient;

/// The fake claude. `TASK-A` asks to run a command and is suspended; any other task answers at once. It records, per run:
/// the task (`a` or `b`), its pid, the session it was resumed with and where it works.
const FAKE: &str = r#"LOG=LOGDIR
mkdir -p "$LOG"
for a in "$@"; do last="$a"; done
SID=""; prev=""
for a in "$@"; do [ "$prev" = "--resume" ] && SID="$a"; prev="$a"; done
case "$last" in *TASK-A*) who=a;; *) who=b;; esac
echo "$who|$$|$SID|$(pwd)" >> "$LOG/runs"
echo "$last" > "$LOG/prompt-$who-$(ls "$LOG" | wc -l | tr -d ' ')"
echo '{"type":"system","subtype":"init","session_id":"sess-'$who'"}'
result() { printf '{"type":"result","subtype":"success","is_error":false,"session_id":"sess-%s","result":"%s"}\n' "$who" "$1"; }
if [ "$who" = a ]; then
  cmd="echo r15 > out-a.txt"
  [ -f "$LOG/change" ] && [ -n "$SID" ] && cmd="echo changed > out-a.txt"
  r=$(curl -s -X POST -H "x-atlas-hook-token: $ATLAS_HOOK_TOKEN" \
    -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"payload\":{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"$cmd\"}}}" \
    "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/claude/decision")
  case "$r" in
    *'"suspended":true'*)
      printf '{"type":"result","subtype":"error_during_execution","is_error":true,"terminal_reason":"aborted_streaming","session_id":"sess-a","result":"","total_cost_usd":0.001,"usage":{"input_tokens":3,"output_tokens":1}}\n'
      exit 1;;
    *'"decision":"allow"'*) eval "$cmd"; result "a done";;
    *'"decision":"deny"'*) result "a denied";;
    *) result "unexpected: $r";;
  esac
else
  result "b done"
fi
"#;

/// The fake as claude's program for the test, and nothing else running.
struct Rig {
    _lock: tokio::sync::MutexGuard<'static, ()>,
    log: std::path::PathBuf,
    dir: std::path::PathBuf,
    client: HostClient,
    crewmate: String,
    _tmp: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    }
}

/// A hostd with a crewmate of a git project (so a second task has a tree of its own) on the fake claude, the crew's
/// policy making a held call suspend at once (`approvals`).
async fn rig(approvals: Value) -> Rig {
    let lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("log");
    let bin = fake_agent(
        tmp.path(),
        "claude",
        &FAKE.replace("LOGDIR", &log.to_string_lossy()),
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    let url = remote(tmp.path());
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "approvals": approvals}),
        )
        .await
        .unwrap();
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Cleo", "role": "r", "agent": "claude", "approval": "ask",
                   "engine": {"kind": "claude"},
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    let crewmate = v["id"].as_str().unwrap().to_string();
    Rig {
        _lock: lock,
        log,
        dir,
        client,
        crewmate,
        _tmp: tmp,
    }
}

impl Rig {
    async fn send(&self, prompt: &str) -> String {
        let v = self
            .client
            .call(
                "crewmate_task",
                json!({"id": self.crewmate, "prompt": prompt, "source": "test"}),
            )
            .await
            .unwrap();
        v["task"]["id"].as_str().unwrap().to_string()
    }

    async fn task(&self, task: &str) -> Value {
        task_of(&self.client, &self.crewmate, task).await
    }

    /// The task, once it waits on a card of a suspended call that is not `not_req` (the one answered before).
    async fn suspended(&self, task: &str, not_req: Option<&str>) -> Value {
        let start = std::time::Instant::now();
        loop {
            let t = self.task(task).await;
            if t["state"] == "waiting_action"
                && t["action"]["kind"] == "approval"
                && Some(t["action"]["req"].as_str().unwrap_or_default()) != not_req
            {
                return t;
            }
            assert!(
                matches!(t["state"].as_str(), Some("queued" | "running" | "waiting_action")),
                "the task ended instead of suspending: {t}"
            );
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the task never suspended: {t}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The prompt that waits for the owner, as a client lists it.
    async fn pending(&self) -> Value {
        let st = self
            .client
            .call("agent_status_all", json!({}))
            .await
            .unwrap();
        st["pending_approvals"][0].clone()
    }

    async fn answer(&self, allow: bool) {
        let p = self.pending().await;
        self.client
            .call(
                "agent_approve",
                json!({"pane": p["pane_key"], "req": p["req"], "allow": allow,
                       "action_hash": p["action_hash"]}),
            )
            .await
            .unwrap();
    }

    /// One line per run of the fake: `who|pid|resumed session|work dir`.
    fn runs(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.log.join("runs"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.split('|').map(str::to_string).collect())
            .collect()
    }

    async fn audit(&self, kind: &str) -> Vec<Value> {
        let v = self
            .client
            .call(
                "crewmate_audit",
                json!({"id": self.crewmate, "kind": kind, "limit": 50}),
            )
            .await
            .unwrap();
        v["entries"].as_array().unwrap().clone()
    }

    async fn finish(self) {
        self.client.call("shutdown", json!({})).await.ok();
    }
}

fn alive(pid: &str) -> bool {
    atlas_core::sys::pid_alive(pid.parse().unwrap())
}

// Acceptance of the issue: an approval answered after a day resumes the task, and no live process waits during the hold.
// The same test is the decision of Q30: a second task of the crewmate runs and finishes while the first is suspended.
#[tokio::test(flavor = "multi_thread")]
async fn an_approval_answered_a_day_later_resumes_the_task_and_nothing_runs_meanwhile() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let card = rig.suspended(&a, None).await;

    // Nothing waits: the engine process is gone, and the card is what the task is.
    let runs = rig.runs();
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert!(!alive(&runs[0][1]), "the engine is still running");
    assert_eq!(card["action"]["tool"], "Bash", "{card}");
    assert_eq!(card["action"]["session"]["id"], "sess-a", "{card}");
    assert_eq!(card["run"]["waiting_on"]["kind"], "approval", "{card}");
    let p = rig.pending().await;
    assert_eq!(p["suspended"], true, "clients are told nothing runs: {p}");
    assert_eq!(p["req"], card["action"]["req"], "{p}");

    // The crewmate is not blocked: another task of it runs, in a work tree of its own, and finishes.
    let b = rig.send("TASK-B").await;
    wait_task_state(&rig.client, &rig.crewmate, &b, "done", atlas_core::scaling::HANG).await;
    let runs = rig.runs();
    let b_run = runs.iter().find(|r| r[0] == "b").expect("task b ran");
    assert!(
        b_run[3].contains("/tasks/"),
        "the second task takes a tree of its own, the suspended one keeps the crewmate's: {b_run:?}"
    );
    assert_eq!(b_run[2], "", "and its own session, not the suspended one's: {b_run:?}");
    assert_eq!(
        rig.task(&a).await["state"],
        "waiting_action",
        "the suspended task waits for its answer"
    );

    // A day later the owner allows it: the task continues the pinned session and the call runs.
    hub_of(&rig.dir).await.crew.approvals.skew_clock(24 * 3600);
    rig.answer(true).await;
    let done = wait_task_state(&rig.client, &rig.crewmate, &a, "done", atlas_core::scaling::HANG).await;
    assert_eq!(done["restarts"], Value::Null, "a resume is not a restart: {done}");
    let runs = rig.runs();
    let resumed = runs.iter().filter(|r| r[0] == "a").nth(1).expect("task a ran again");
    assert_eq!(resumed[2], "sess-a", "the pinned session continues: {runs:?}");
    let out = std::fs::read_to_string(Path::new(&resumed[3]).join("out-a.txt")).unwrap();
    assert_eq!(out.trim(), "r15", "the allowed call ran");
    let prompt = std::fs::read_to_string(
        std::fs::read_dir(&rig.log)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("prompt-a-"))
            .max()
            .unwrap(),
    )
    .unwrap();
    assert!(prompt.contains("the owner allowed it"), "{prompt}");

    let suspended = rig.audit("approval_suspended").await;
    assert_eq!(suspended.len(), 1, "{suspended:?}");
    let decided = rig.audit("approval_decision").await;
    let d = decided.iter().find(|e| e["suspended"] == true).expect("the answer is audited");
    assert_eq!(d["decision"], "allow", "{d}");
    assert_eq!(d["source"], "person", "{d}");
    assert!(d["wait_ms"].as_u64().unwrap() >= 24 * 3600 * 1000, "the wait is the whole day: {d}");
    assert_eq!(rig.audit("approval_resumed").await.len(), 1);
    assert_eq!(rig.audit("approval_ticket_used").await.len(), 1);
    rig.finish().await;
}

// The ticket covers exactly the call the owner saw: a model that changes it is held again, and the unused ticket is audited.
#[tokio::test(flavor = "multi_thread")]
async fn the_answer_covers_only_the_call_that_was_shown() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let first = rig.suspended(&a, None).await;
    let req = first["action"]["req"].as_str().unwrap().to_string();
    std::fs::write(rig.log.join("change"), "").unwrap();
    rig.answer(true).await;

    // The resumed turn asks to run another command: it is a new question, suspended again.
    let second = rig.suspended(&a, Some(&req)).await;
    assert_eq!(second["action"]["tool_input"]["command"], "echo changed > out-a.txt", "{second}");
    let runs = rig.runs();
    assert!(
        !Path::new(&runs[0][3]).join("out-a.txt").exists(),
        "nothing ran on the old answer"
    );
    assert_eq!(rig.audit("approval_ticket_used").await.len(), 0);
    let unused = rig.audit("approval_ticket_unused").await;
    assert_eq!(unused.len(), 1, "{unused:?}");
    assert_eq!(unused[0]["req"], req, "{unused:?}");
    rig.finish().await;
}

// An approval nobody answers ends the task by name, as every unanswered card does, and the expiry is the clock's, not a timer.
#[tokio::test(flavor = "multi_thread")]
async fn an_unanswered_approval_ends_the_task_with_a_named_error() {
    let rig = rig(json!({"suspend_after_s": 0, "expires_hours": 1})).await;
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    let hub = hub_of(&rig.dir).await;
    hub.crew.approvals.skew_clock(2 * 3600);
    hub.crew.approvals.skew_wake();
    let t = wait_task_state(&rig.client, &rig.crewmate, &a, "failed", atlas_core::scaling::HANG).await;
    assert_eq!(t["error_code"], "crew.approval.expired", "{t}");
    let d = rig.audit("approval_decision").await;
    assert!(d.iter().any(|e| e["source"] == "timeout" && e["decision"] == "deny"), "{d:?}");
    assert_eq!(rig.pending().await, Value::Null, "nothing is left to answer");
    rig.finish().await;
}

// A deny rule written while the call waits wins over the allow a person gives a day later, and names the rule.
#[tokio::test(flavor = "multi_thread")]
async fn a_deny_rule_written_while_suspended_denies_the_call_and_names_the_rule() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    rig.client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "rules": [{"id": "no-echo", "label": "no echo", "match": {"argv_prefix": ["echo"]},
                                               "effect": "deny", "reason": "no"}]}),
        )
        .await
        .unwrap();
    wait_task_state(&rig.client, &rig.crewmate, &a, "done", atlas_core::scaling::HANG).await;
    let runs = rig.runs();
    assert!(
        !Path::new(&runs[0][3]).join("out-a.txt").exists(),
        "the denied call did not run"
    );
    let d = rig.audit("approval_decision").await;
    let e = d.iter().find(|e| e["suspended"] == true).expect("audited");
    assert_eq!((e["decision"].as_str(), e["source"].as_str(), e["rule"].as_str()), (Some("deny"), Some("policy"), Some("no-echo")), "{e}");
    assert!(rig.audit("approval_ticket_used").await.is_empty());
    rig.finish().await;
}

// The card is the record: a restart while suspended keeps the call, its request id and its expiry, and the answer resumes.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_while_suspended_keeps_the_call_and_the_answer_still_resumes() {
    let mut rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let card = rig.suspended(&a, None).await;
    rig.client.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(600)).await;
    rig.client = daemon(&rig.dir).await;

    let p = rig.pending().await;
    assert_eq!(p["req"], card["action"]["req"], "the same request id: old buttons still answer");
    assert_eq!(p["suspended"], true, "{p}");
    assert_eq!(p["expires_at"], card["action"]["expires_at"], "the expiry is not renewed: {p}");
    let t = rig.task(&a).await;
    assert_eq!(t["state"], "waiting_action", "{t}");
    assert!(t["restarts"].is_null(), "nothing was interrupted: {t}");
    assert_eq!(rig.runs().len(), 1, "nothing ran again by itself");

    rig.answer(true).await;
    wait_task_state(&rig.client, &rig.crewmate, &a, "done", atlas_core::scaling::HANG).await;
    let runs = rig.runs();
    assert_eq!(runs[1][2], "sess-a", "{runs:?}");
    rig.finish().await;
}
