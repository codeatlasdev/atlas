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
case "$SID" in
  sess-a) who=a;;
  "") case "$last" in *TASK-A*) who=a;; *) who=b;; esac;;
  *) who=b;;
esac
echo "$who|$$|$SID|$(pwd)" >> "$LOG/runs"
echo "$last" > "$LOG/prompt-$who-$(ls "$LOG" | wc -l | tr -d ' ')"
echo '{"type":"system","subtype":"init","session_id":"sess-'$who'"}'
result() { printf '{"type":"result","subtype":"success","is_error":false,"session_id":"sess-%s","result":"%s"}\n' "$who" "$1"; }
if [ "$who" = a ]; then
  cmd="echo r15 >> README.md"
  [ -f "$LOG/change" ] && [ -n "$SID" ] && cmd="echo changed >> README.md"
  # Work the owner would see in the tree when the call is held: a tracked file already modified before the call.
  [ -f "$LOG/huge" ] || grep -q '^work$' README.md || echo work >> README.md
  # The call names a script the agent just wrote, in a tree whose `.gitignore` hides every untracked file.
  [ -f "$LOG/script" ] && { echo '*' > .gitignore; echo 'echo ok' > run.sh; cmd="sh run.sh"; }
  # A tracked file git is told not to look at.
  # A tree with more files than a state may cost, or whose files are too many bytes to read, or with one huge changed file.
  [ -f "$LOG/many" ] && seq 1 5001 | sed 's/^/m/' | xargs touch
  [ -f "$LOG/big" ] && for i in $(seq 1 40); do head -c 8000000 /dev/zero > big$i; done
  [ -f "$LOG/huge" ] && [ -z "$SID" ] && head -c 70000000 /dev/zero > README.md
  [ -f "$LOG/skip" ] && { git update-index --skip-worktree README.md; cmd="echo r15"; }
  # The turn of A stays alive until B has posted.
  case "$last" in *HOLD-A*) while [ ! -f "$LOG/b-done" ]; do sleep 0.05; done;; esac
  # Something changes the tree between the owner's answer and the resumed turn's call.
  [ -f "$LOG/dirty-on-resume" ] && [ -n "$SID" ] && echo hack >> README.md
  r=$(curl -s -X POST -H "x-atlas-hook-token: $ATLAS_HOOK_TOKEN" \
    -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"turn\":\"$ATLAS_TURN_SECRET\",\"payload\":{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"$cmd\"}}}" \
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
  # A task that ends once `a-saved` exists: it outlives the suspension of A, to save its own session after A's.
  case "$last" in *HOLD-B*) while [ ! -f "$LOG/a-saved" ]; do sleep 0.05; done;; esac
  # A command of this task puts a call under the pane of another task, with the crewmate's own token (`Rig::inject`): the
  # decision route's own rules, which a token that is not bound to a task reaches.
  if [ -f "$LOG/inject" ]; then
    while read -r pane; do
      r=$(curl -s --max-time 10 -X POST -H "x-atlas-hook-token: $(cat "$LOG/inject-token")" \
        -d "{\"pane_key\":\"$pane\",\"turn\":\"$ATLAS_TURN_SECRET\",\"payload\":{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"echo injected\"}}}" \
        "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/claude/decision")
      echo "$pane $r" >> "$LOG/injected"
    done < "$LOG/inject"
    touch "$LOG/b-done"
  fi
  result "b done"
fi
"#;

/// The fake as claude's program for the test, and nothing else running.
pub(super) struct Rig {
    _lock: tokio::sync::MutexGuard<'static, ()>,
    pub(super) log: std::path::PathBuf,
    pub(super) dir: std::path::PathBuf,
    pub(super) client: HostClient,
    pub(super) crewmate: String,
    _tmp: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        *crate::crew::runner::TEST_MAX_AGENTS.lock() = None;
        *crate::crew::runner::TEST_AFTER_SESSION_SAVED.lock() = None;
    }
}

/// A hostd with a crewmate of a git project (so a second task has a tree of its own) on the fake claude, the crew's
/// policy making a held call suspend at once (`approvals`).
async fn rig(approvals: Value) -> Rig {
    rig_with(approvals, 1, None).await
}

/// [`rig`] with `concurrency` tasks of the crewmate at once and `max_agents` agents on the whole server.
async fn rig_with(approvals: Value, concurrency: usize, max_agents: Option<usize>) -> Rig {
    rig_setup(
        approvals,
        Setup {
            concurrency,
            max_agents,
            ..Setup::default()
        },
    )
    .await
}

/// What a rig differs in: tasks at once, agents on the server, the crewmate's approval mode and the repository's profile
/// (`.atlas/crew.yaml`, committed to the project's `main`).
pub(super) struct Setup {
    pub(super) concurrency: usize,
    pub(super) max_agents: Option<usize>,
    pub(super) mode: &'static str,
    pub(super) profile: Option<&'static str>,
    /// The engine of the crewmate and the script that stands in for its CLI (`LOGDIR` is where it writes what it did).
    pub(super) engine: &'static str,
    pub(super) script: std::borrow::Cow<'static, str>,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            concurrency: 1,
            max_agents: None,
            mode: "ask",
            profile: None,
            engine: "claude",
            script: std::borrow::Cow::Borrowed(FAKE),
        }
    }
}

pub(super) async fn rig_setup(approvals: Value, setup: Setup) -> Rig {
    let Setup {
        concurrency,
        max_agents,
        mode,
        profile,
        engine,
        script,
    } = setup;
    let lock = lock_agent_bin().await;
    *crate::crew::runner::TEST_MAX_AGENTS.lock() = max_agents;
    let tmp = tempfile::tempdir().unwrap();
    let log = tmp.path().join("log");
    let bin = fake_agent(
        tmp.path(),
        engine,
        &script.replace("LOGDIR", &log.to_string_lossy()),
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some((engine.into(), bin.to_string_lossy().into_owned())));
    let url = remote(tmp.path());
    if let Some(profile) = profile {
        let src = tmp.path().join("src");
        std::fs::create_dir_all(src.join(".atlas")).unwrap();
        std::fs::write(src.join(".atlas/crew.yaml"), profile).unwrap();
        for args in [&["add", "-A"][..], &["commit", "-q", "-m", "profile"]] {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&src)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@t")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@t")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}");
        }
    }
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
            json!({"name": "Cleo", "role": "r", "agent": engine, "approval": mode,
                   "engine": {"kind": engine},
                   "project": {"kind": "git", "url": url, "branch": "main"}}),
        )
        .await
        .unwrap();
    let crewmate = v["id"].as_str().unwrap().to_string();
    client
        .call(
            "crewmate_limits_set",
            json!({"id": crewmate, "concurrency": concurrency}),
        )
        .await
        .unwrap();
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
    /// The panes (one per line) the next task's command puts a call under, with the crewmate's own hook token. A task of a
    /// crewmate that is not its own Linux user holds a token of its own, which is refused for another task's pane before
    /// the route sees it (`task_hooks`); the crewmate's token is what an isolated crewmate's task holds when the helper cannot
    /// bind (served as before), so these tests keep the route's own rules covered.
    fn inject(&self, panes: &str) {
        std::fs::create_dir_all(&self.log).unwrap();
        let token = crate::crew::store::CrewStore::new(&self.dir)
            .ensure_hook_token(&self.crewmate)
            .unwrap();
        std::fs::write(self.log.join("inject-token"), token).unwrap();
        std::fs::write(self.log.join("inject"), panes).unwrap();
    }

    pub(super) async fn send(&self, prompt: &str) -> String {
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

    pub(super) async fn task(&self, task: &str) -> Value {
        task_of(&self.client, &self.crewmate, task).await
    }

    /// The task as hostd stores it (`tasks.jsonl`), which is what resuming reads: the card with its session pin and tree.
    pub(super) fn stored(&self, task: &str) -> Value {
        stored_task(&self.dir, &self.crewmate, task)
    }

    /// The task, once it waits on a card of a suspended call that is not `not_req` (the one answered before).
    pub(super) async fn suspended(&self, task: &str, not_req: Option<&str>) -> Value {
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
                matches!(
                    t["state"].as_str(),
                    Some("queued" | "running" | "waiting_action")
                ),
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
    pub(super) async fn pending(&self) -> Value {
        let st = self
            .client
            .call("agent_status_all", json!({}))
            .await
            .unwrap();
        st["pending_approvals"][0].clone()
    }

    pub(super) async fn answer(&self, allow: bool) {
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
    pub(super) fn runs(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.log.join("runs"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.split('|').map(str::to_string).collect())
            .collect()
    }

    pub(super) async fn audit(&self, kind: &str) -> Vec<Value> {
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

    pub(super) async fn finish(self) {
        self.client.call("shutdown", json!({})).await.ok();
    }
}

fn stored_task(dir: &Path, crewmate: &str, task: &str) -> Value {
    let t = crate::crew::store::CrewStore::new(dir)
        .task(crewmate, task)
        .expect("the task is stored");
    serde_json::to_value(t).unwrap()
}

pub(super) fn alive(pid: &str) -> bool {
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
    assert_eq!(
        rig.stored(&a)["action"]["session"]["id"],
        "sess-a",
        "hostd keeps the pin it resumes with"
    );
    let stored = crate::crew::store::CrewStore::new(&rig.dir)
        .task(&rig.crewmate, &a)
        .unwrap();
    assert_eq!(
        stored.run.waiting_on,
        Some(crate::crew::store::WaitingOn::approval(
            card["action"]["req"].as_str().unwrap()
        )),
        "the task says what it waits on"
    );
    let p = rig.pending().await;
    assert_eq!(p["suspended"], true, "clients are told nothing runs: {p}");
    assert_eq!(p["req"], card["action"]["req"], "{p}");

    // The crewmate is not blocked: another task of it runs, in a work tree of its own, and finishes.
    let b = rig.send("TASK-B").await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &b,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    let runs = rig.runs();
    let b_run = runs.iter().find(|r| r[0] == "b").expect("task b ran");
    assert!(
        b_run[3].contains("/tasks/"),
        "the second task takes a tree of its own, the suspended one keeps the crewmate's: {b_run:?}"
    );
    assert_eq!(
        b_run[2], "",
        "and its own session, not the suspended one's: {b_run:?}"
    );
    assert_eq!(
        rig.task(&a).await["state"],
        "waiting_action",
        "the suspended task waits for its answer"
    );

    // A day later the owner allows it: the task continues the pinned session and the call runs.
    hub_of(&rig.dir).await.crew.approvals.skew_clock(24 * 3600);
    rig.answer(true).await;
    let done = wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(
        done["restarts"],
        Value::Null,
        "a resume is not a restart: {done}"
    );
    let runs = rig.runs();
    let resumed = runs
        .iter()
        .filter(|r| r[0] == "a")
        .nth(1)
        .expect("task a ran again");
    assert_eq!(
        resumed[2], "sess-a",
        "the pinned session continues: {runs:?}"
    );
    let out = std::fs::read_to_string(Path::new(&resumed[3]).join("README.md")).unwrap();
    assert!(out.contains("r15"), "the allowed call ran: {out}");
    let prompt = std::fs::read_to_string(
        std::fs::read_dir(&rig.log)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("prompt-a-")
            })
            .max()
            .unwrap(),
    )
    .unwrap();
    assert!(prompt.contains("the owner allowed it"), "{prompt}");

    let suspended = rig.audit("approval_suspended").await;
    assert_eq!(suspended.len(), 1, "{suspended:?}");
    let decided = rig.audit("approval_decision").await;
    let d = decided
        .iter()
        .find(|e| e["suspended"] == true)
        .expect("the answer is audited");
    assert_eq!(d["decision"], "allow", "{d}");
    assert_eq!(d["source"], "person", "{d}");
    assert!(
        d["wait_ms"].as_u64().unwrap() >= 24 * 3600 * 1000,
        "the wait is the whole day: {d}"
    );
    assert_eq!(rig.audit("approval_resumed").await.len(), 1);
    assert_eq!(rig.audit("approval_ticket_used").await.len(), 1);
    rig.finish().await;
}

// R15: the card is hostd-private where it resumes the engine. Every way a task reaches a client (`crewmate_tasks`, the
// `crewmate_task` push, `crew_sync`, `crewmate_list`'s waiting task) omits the session pin and the tree state; what the owner
// reads and answers with stays; `tasks.jsonl` keeps both, and the resume reads them from there. The card is the contract
// fixture the clients read (`testdata/crew/crew_approval_suspended.json`).
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_card_reaches_clients_without_the_engine_session_and_the_tree() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let mut events = rig.client.events();
    let first = rig.client.call("crew_sync", json!({})).await.unwrap();
    let cursor = first["cursor"].as_str().unwrap().to_string();
    let a = rig.send("TASK-A").await;
    let listed = rig.suspended(&a, None).await;

    let stored = rig.stored(&a);
    assert_eq!(stored["action"]["session"]["id"], "sess-a", "{stored}");
    assert!(stored["action"]["tree"].is_string(), "{stored}");

    let private = |action: &Value, via: &str| {
        for key in ["session", "tree"] {
            assert!(action.get(key).is_none(), "{via} carries {key}: {action}");
        }
        assert_eq!(action["tool"], "Bash", "{via}: {action}");
        assert_eq!(action["tool_input"]["command"], "echo r15 >> README.md");
        assert!(action["action_hash"].is_string(), "{via}: {action}");
        assert!(action["expires_at"].is_u64(), "{via}: {action}");
    };
    private(&listed["action"], "crewmate_tasks");

    let crewmates = rig.client.call("crewmate_list", json!({})).await.unwrap();
    let row = crewmates["crewmates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == rig.crewmate)
        .expect("the crewmate is listed");
    private(&row["waiting_task"]["action"], "crewmate_list");

    // The change after the cursor is read as the whole task, in the page of a client that watches the crewmate.
    let delta = rig
        .client
        .call(
            "crew_sync",
            json!({"since": cursor, "watch": [rig.crewmate]}),
        )
        .await
        .unwrap();
    let whole = delta["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["task"]["action"]["kind"] == "approval")
        .unwrap_or_else(|| panic!("crew_sync has the task: {delta}"));
    private(&whole["task"]["action"], "crew_sync");

    let mut pushed = None;
    while let Ok(ev) = events.try_recv() {
        if ev["ev"] == "crewmate_task" && ev["task"]["action"]["kind"] == "approval" {
            pushed = Some(ev["task"]["action"].clone());
        }
    }
    private(
        &pushed.expect("the task was pushed with its card"),
        "crewmate_task",
    );

    // The fixture: the card a client reads, with what a run makes up pinned.
    let mut card = listed["action"].clone();
    card["req"] = json!("req-1");
    card["action_hash"] = json!("0123456789abcdef0123456789abcdef");
    card["created_at"] = json!(1761213000u64);
    card["suspended_at"] = json!(1761213001u64);
    card["expires_at"] = json!(1761472201u64);
    super::contract::check("crew_approval_suspended.json", &card);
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
    assert_eq!(
        second["action"]["tool_input"]["command"], "echo changed >> README.md",
        "{second}"
    );
    let runs = rig.runs();
    let readme = std::fs::read_to_string(Path::new(&runs[0][3]).join("README.md")).unwrap();
    assert!(
        !readme.contains("r15") && !readme.contains("changed"),
        "nothing ran on the old answer: {readme}"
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
    let t = wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "failed",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(t["error_code"], "crew.approval.expired", "{t}");
    let d = rig.audit("approval_decision").await;
    assert!(
        d.iter()
            .any(|e| e["source"] == "timeout" && e["decision"] == "deny"),
        "{d:?}"
    );
    assert_eq!(
        rig.pending().await,
        Value::Null,
        "nothing is left to answer"
    );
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
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    let runs = rig.runs();
    let readme = std::fs::read_to_string(Path::new(&runs[0][3]).join("README.md")).unwrap();
    assert!(
        !readme.contains("r15"),
        "the denied call did not run: {readme}"
    );
    let d = rig.audit("approval_decision").await;
    let e = d.iter().find(|e| e["suspended"] == true).expect("audited");
    assert_eq!(
        (
            e["decision"].as_str(),
            e["source"].as_str(),
            e["rule"].as_str()
        ),
        (Some("deny"), Some("policy"), Some("no-echo")),
        "{e}"
    );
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
    assert_eq!(
        p["req"], card["action"]["req"],
        "the same request id: old buttons still answer"
    );
    assert_eq!(p["suspended"], true, "{p}");
    assert_eq!(
        p["expires_at"], card["action"]["expires_at"],
        "the expiry is not renewed: {p}"
    );
    let t = rig.task(&a).await;
    assert_eq!(t["state"], "waiting_action", "{t}");
    assert!(t["restarts"].is_null(), "nothing was interrupted: {t}");
    assert_eq!(rig.runs().len(), 1, "nothing ran again by itself");

    rig.answer(true).await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    let runs = rig.runs();
    assert_eq!(runs[1][2], "sess-a", "{runs:?}");
    rig.finish().await;
}

// Rollback: an older hostd reads the task log with a `TaskAction` that lacks the `approval` kind. A line it cannot parse is
// skipped (and kept), so the task reads as its last record it can parse: running, which that hostd resumes and asks again.
// The line below is the real producer's, with the kind renamed as an older reader sees an unknown one.
#[test]
fn a_task_line_an_older_hostd_cannot_read_leaves_the_record_before_it() {
    // The pin names the engine as an opaque string, so a codex or opencode card folds back the same way a claude one does.
    for engine in ["claude", "codex", "opencode"] {
        an_older_reader_skips_the_card_of(engine);
    }
}

fn an_older_reader_skips_the_card_of(engine: &str) {
    use crate::crew::store::{CrewStore, SessionPin, Task, TaskAction, TaskState};
    let tmp = tempfile::tempdir().unwrap();
    let store = CrewStore::new(tmp.path());
    let id = "00000000-0000-4000-8000-000000000001";
    let mut t = Task::new("test", "TASK-A");
    t.state = TaskState::Running;
    store.append_task(id, &t).unwrap();
    t.state = TaskState::WaitingAction;
    t.action = Some(TaskAction::Approval(Box::new(
        crate::crew::store::ApprovalCard {
            req: "r1".into(),
            tool: "Bash".into(),
            tool_input: json!({"command": "x"}),
            action_hash: "h".into(),
            rail: None,
            rule: None,
            created_at: 1,
            suspended_at: 2,
            expires_at: 3,
            session: SessionPin {
                engine: engine.into(),
                id: Some("s".into()),
                file: None,
            },
            tree: None,
            holds_queue: false,
            decision: None,
            code: "crew.approval.suspended".into(),
            reason: "r".into(),
        },
    )));
    let line = serde_json::to_string(&t).unwrap().replace(
        r#""kind":"approval""#,
        r#""kind":"approval_from_the_future""#,
    );
    assert!(line.contains("approval_from_the_future"), "{line}");
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(store.tasks_path(id))
        .unwrap();
    writeln!(f, "{line}").unwrap();
    let read = store.read_tasks(id, 10);
    assert_eq!(read.len(), 1, "{read:?}");
    assert_eq!(read[0].state, TaskState::Running);
    assert!(read[0].action.is_none());
    assert!(
        std::fs::read_to_string(store.tasks_path(id))
            .unwrap()
            .contains("approval_from_the_future"),
        "the line stays in the file for the hostd that knows it"
    );
}

// omp ends its run at a held call through the REAL generated approval extension (the fake omp loads it as omp does): the
// extension blocks the call with hostd's reason, the run ends, and the resume continues the session omp named
// (`--resume <session file>`) with the owner's decision in the prompt.
#[tokio::test(flavor = "multi_thread")]
async fn an_omp_run_ends_at_a_held_call_and_continues_its_session_after_the_answer() {
    if std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("SKIP: node is not installed, the fake omp cannot run the real extension");
        return;
    }
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let mjs = tmp.path().join("fake_omp.mjs");
    std::fs::write(&mjs, include_str!("fake_omp.mjs")).unwrap();
    let prompt_file = tmp.path().join("prompt");
    let bin = fake_agent(
        tmp.path(),
        "omp",
        &format!(
            "echo \"$@\" >> '{}'\nFAKE_OMP_PROMPT_FILE='{}' exec node '{}' \"$@\"",
            tmp.path().join("args").display(),
            prompt_file.display(),
            mjs.display()
        ),
    );
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("omp".into(), bin.to_string_lossy().into_owned())));
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "approvals": {"suspend_after_s": 0}}),
        )
        .await
        .unwrap();
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Omi", "role": "r", "agent": "omp", "approval": "ask", "engine": {"kind": "omp"}}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let v = client
        .call(
            "crewmate_task",
            json!({"id": id, "prompt": "go", "source": "test"}),
        )
        .await
        .unwrap();
    let task = v["task"]["id"].as_str().unwrap().to_string();

    let start = std::time::Instant::now();
    let card = loop {
        let t = task_of(&client, &id, &task).await;
        if t["state"] == "waiting_action" && t["action"]["kind"] == "approval" {
            break t;
        }
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "never suspended: {t}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(
        stored_task(&dir, &id, &task)["action"]["session"]["file"],
        "/s.jsonl"
    );
    assert_eq!(card["action"]["tool_input"]["command"], "echo hi", "{card}");

    let st = client.call("agent_status_all", json!({})).await.unwrap();
    let p = st["pending_approvals"][0].clone();
    client
        .call(
            "agent_approve",
            json!({"pane": p["pane_key"], "req": p["req"], "allow": true, "action_hash": p["action_hash"]}),
        )
        .await
        .unwrap();
    let done = wait_task_state(&client, &id, &task, "done", atlas_core::scaling::HANG).await;
    assert!(
        done["result"].as_str().unwrap().contains("ran: echo hi"),
        "{done}"
    );
    let args = std::fs::read_to_string(tmp.path().join("args")).unwrap();
    let runs: Vec<&str> = args.lines().collect();
    assert_eq!(runs.len(), 2, "{args}");
    assert!(!runs[0].contains("--resume"), "{args}");
    assert!(
        runs[1].contains("--resume /s.jsonl"),
        "the pinned session continues: {args}"
    );
    assert!(
        std::fs::read_to_string(&prompt_file)
            .unwrap()
            .contains("the owner allowed it"),
        "the agent is told what the owner decided"
    );
    client.call("shutdown", json!({})).await.ok();
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
}

// Rollback safety, measured against the build before this change: a hostd that does not know `approvals` refused a crew policy
// file that carried the key ("unknown field", every call then waited for the owner, bypass included) and lost the file's own
// rules. So `crew_policy_set {approvals}` writes `approvals.json` and leaves `crew.json` byte for byte what an older hostd reads.
#[tokio::test(flavor = "multi_thread")]
async fn setting_approvals_leaves_the_crew_policy_file_an_older_hostd_can_read() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("hostd");
    let client = daemon(&dir).await;
    let rule = json!({"id": "no-echo", "label": "no echo", "match": {"argv_prefix": ["echo"]},
                      "effect": "deny", "reason": "no"});
    client
        .call("crew_policy_set", json!({"scope": "crew", "rules": [rule]}))
        .await
        .unwrap();
    let before = std::fs::read(dir.join("crew/policy/crew.json")).unwrap();
    client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "approvals": {"suspend_after_s": 30, "expires_hours": 5}}),
        )
        .await
        .unwrap();
    assert_eq!(
        std::fs::read(dir.join("crew/policy/crew.json")).unwrap(),
        before
    );
    let own: Value =
        serde_json::from_slice(&std::fs::read(dir.join("crew/policy/approvals.json")).unwrap())
            .unwrap();
    assert_eq!(own, json!({"suspend_after_s": 30, "expires_hours": 5}));
    let got = client
        .call("crew_policy_get", json!({"scope": "crew"}))
        .await
        .unwrap();
    assert_eq!(got["approvals"], own, "{got}");
    assert_eq!(got["rules"][0]["id"], "no-echo", "{got}");
    // `{}` goes back to the defaults and takes the file away.
    client
        .call("crew_policy_set", json!({"scope": "crew", "approvals": {}}))
        .await
        .unwrap();
    assert!(!dir.join("crew/policy/approvals.json").exists());
    let bad = client
        .call(
            "crew_policy_set",
            json!({"scope": "crew", "approvals": {"expires_hours": 0}}),
        )
        .await;
    assert!(bad.is_err(), "an expiry of 0 hours is refused");
    client.call("shutdown", json!({})).await.ok();
}

// Review F1: the crewmate's hook token opens the decision route for every pane of it, so a command of one task could put a call
// under the pane of another (one parked on a card) and have it suspended, answered or paid for with that
// task's ticket. A pane whose task has no running turn is refused, and the suspended task's card is untouched.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_under_the_pane_of_a_task_with_no_running_turn_is_refused() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let card = rig.suspended(&a, None).await;
    rig.inject(&format!("crew:{}:{a}\n", rig.crewmate));
    let b = rig.send("TASK-B").await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &b,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;

    let replies = std::fs::read_to_string(rig.log.join("injected")).unwrap();
    assert_eq!(replies.lines().count(), 1, "{replies}");
    for l in replies.lines() {
        assert!(l.contains(r#""decision":"deny""#), "{l}");
        assert!(l.contains("no running turn"), "{l}");
    }
    let still = rig.task(&a).await;
    assert_eq!(still["action"]["req"], card["action"]["req"], "{still}");
    assert_eq!(rig.pending().await["req"], card["action"]["req"]);
    assert_eq!(rig.audit("approval_suspended").await.len(), 1);
    rig.finish().await;
}

// Review F2: the pin is the session the suspended turn itself returned, not what the crewmate's one `session.json` says. With
// that file unwritable it used to be empty and the task ended as `session_gone`; now the task suspends on its own session.
#[tokio::test(flavor = "multi_thread")]
async fn the_pin_is_the_turns_own_session_not_the_crewmates_file() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let file = crate::crew::store::CrewStore::new(&rig.dir).session_path(&rig.crewmate);
    let _ = std::fs::remove_file(&file);
    std::fs::create_dir_all(&file).unwrap();
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    assert_eq!(rig.stored(&a)["action"]["session"]["id"], "sess-a");
    rig.finish().await;
}

// Review F2: a suspension empties `session.json` only while it still names the suspended task's session; another task's session
// saved meanwhile is not ours to wipe.
#[test]
fn a_suspension_does_not_wipe_the_session_another_task_saved() {
    use crate::crew::store::{CrewStore, CrewmateSession, SessionPin};
    let tmp = tempfile::tempdir().unwrap();
    let store = CrewStore::new(tmp.path());
    let id = "00000000-0000-4000-8000-000000000002";
    std::fs::create_dir_all(store.crewmate_dir(id)).unwrap();
    let session = |s: &str| CrewmateSession {
        session_id: Some(s.into()),
        session_file: None,
        created_at: 1,
    };
    let pin = SessionPin {
        engine: "claude".into(),
        id: Some("sess-a".into()),
        file: None,
    };
    store.save_session(id, &session("sess-b")).unwrap();
    crate::crew::runner::suspend::release_session(&store, id, &pin);
    assert_eq!(store.load_session(id).session_id.as_deref(), Some("sess-b"));
    store.save_session(id, &session("sess-a")).unwrap();
    crate::crew::runner::suspend::release_session(&store, id, &pin);
    assert_eq!(store.load_session(id).session_id, None);
}

// Review low: a crewmate's own process never answers a call (its other tasks run while one is suspended, and a command of one
// task could otherwise answer the card of another).
#[tokio::test(flavor = "multi_thread")]
async fn a_crewmates_own_process_cannot_answer_a_suspended_call() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let card = rig.suspended(&a, None).await;
    let p = rig.pending().await;
    let inside = HostClient::connect_dir(&rig.dir, &format!("crewmate:{}", rig.crewmate))
        .await
        .unwrap();
    let e = inside
        .call(
            "agent_approve",
            json!({"pane": p["pane_key"], "req": p["req"], "allow": true}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        super::permissions::code_of(&e),
        "crew.approval.forbidden",
        "{e:#}"
    );
    assert_eq!(rig.task(&a).await["action"]["req"], card["action"]["req"]);
    rig.finish().await;
}

// Review low: an allow whose run ends before its turn starts (cancelled while it waits for a slot, a failed start) never paid for
// a call, and the audit says so; one the turn took is not reported.
#[tokio::test(flavor = "multi_thread")]
async fn a_ticket_that_never_reached_a_turn_is_audited_as_unused() {
    use crate::crew::approval::Ticket;
    use crate::crew::runner::suspend::TicketGuard;
    let rig = rig(json!({})).await;
    let hub = hub_of(&rig.dir).await;
    let ticket = |req: &str| Ticket {
        req: req.into(),
        tool: "Bash".into(),
        action_hash: "h".into(),
        rail: None,
        rule: None,
        by: "owner".into(),
        tree: None,
    };
    drop(TicketGuard::new(
        &hub,
        &rig.crewmate,
        "t1",
        Some(ticket("lost")),
    ));
    let used = TicketGuard::new(&hub, &rig.crewmate, "t2", Some(ticket("used")));
    used.hand_over();
    drop(used);
    let unused = rig.audit("approval_ticket_unused").await;
    assert_eq!(unused.len(), 1, "{unused:?}");
    assert_eq!(unused[0]["req"], "lost", "{unused:?}");
    assert_eq!(
        hub.crew
            .approvals
            .drop_tickets(&format!("crew:{}:t2", rig.crewmate))
            .len(),
        1
    );
    rig.finish().await;
}

// Review info: the card records the task's HEAD and a hash of its status. A work tree that changed while the call waited voids the
// owner's allow: the agent is told, makes the call again and it is asked again; the audit says why.
#[tokio::test(flavor = "multi_thread")]
async fn an_allow_does_not_stand_when_the_work_tree_changed_while_it_waited() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let first = rig.suspended(&a, None).await;
    let stored = rig.stored(&a);
    let tree = stored["action"]["tree"].as_str().unwrap_or_default();
    assert!(tree.contains(':'), "the card names the tree: {stored}");
    let req = first["action"]["req"].as_str().unwrap().to_string();
    let dir = rig.runs()[0][3].clone();
    std::fs::write(Path::new(&dir).join("stray.txt"), "changed meanwhile").unwrap();
    rig.answer(true).await;

    let second = rig.suspended(&a, Some(&req)).await;
    assert_eq!(
        second["action"]["tool_input"]["command"],
        "echo r15 >> README.md"
    );
    let void = rig.audit("approval_ticket_void").await;
    assert_eq!(void.len(), 1, "{void:?}");
    assert_eq!(void[0]["why"], "tree_changed", "{void:?}");
    assert!(rig.audit("approval_ticket_used").await.is_empty());
    let readme = std::fs::read_to_string(Path::new(&dir).join("README.md")).unwrap();
    assert!(!readme.contains("r15"), "nothing ran: {readme}");
    rig.finish().await;
}

// Review F2, through the runner with two tasks at once: B saves its own session over the crewmate's `session.json` after A's
// turn saved its and before the runner parks A. A's card pins A's own session, and the release of A's session does not wipe B's.
#[tokio::test(flavor = "multi_thread")]
async fn another_tasks_session_saved_meanwhile_neither_becomes_the_pin_nor_is_wiped() {
    let rig = rig_with(json!({"suspend_after_s": 0}), 2, Some(4)).await;
    let store = crate::crew::store::CrewStore::new(&rig.dir);
    let (id, log) = (rig.crewmate.clone(), rig.log.clone());
    // A's session was just saved: let B (waiting for it) end and save its own, and go on only once the file holds B's.
    *crate::crew::runner::TEST_AFTER_SESSION_SAVED.lock() = Some(std::sync::Arc::new(move |s| {
        if s.session_id.as_deref() != Some("sess-a") {
            return;
        }
        std::fs::write(log.join("a-saved"), "").unwrap();
        // Blocks this worker for as long as B takes: its queue moves to another one (`block_in_place`), or B could starve.
        tokio::task::block_in_place(|| {
            let end = std::time::Instant::now() + atlas_core::scaling::HANG;
            while store.load_session(&id).session_id.as_deref() != Some("sess-b") {
                assert!(
                    std::time::Instant::now() < end,
                    "B never saved its session; the tasks: {:?}",
                    store
                        .read_tasks(&id, 10)
                        .iter()
                        .map(|t| (t.prompt.clone(), t.state, t.error.clone()))
                        .collect::<Vec<_>>()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        });
    }));
    // B runs (and waits) before A starts: two worktrees are never made at the same moment.
    let b = rig.send("HOLD-B").await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &b,
        "running",
        atlas_core::scaling::HANG,
    )
    .await;
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &b,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(rig.stored(&a)["action"]["session"]["id"], "sess-a");
    let kept = crate::crew::store::CrewStore::new(&rig.dir).load_session(&rig.crewmate);
    assert_eq!(
        kept.session_id.as_deref(),
        Some("sess-b"),
        "B's session survives A's suspension"
    );
    rig.finish().await;
}

// Review low, through the real path: the owner allowed a call and the resumed run waits for an agent slot; the task is cancelled
// there, before its turn starts. The allow paid for nothing, and the audit says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_task_cancelled_before_its_turn_audits_its_ticket_as_unused() {
    let rig = rig_with(json!({"suspend_after_s": 0}), 2, Some(1)).await;
    let a = rig.send("TASK-A").await;
    let card = rig.suspended(&a, None).await;
    // B takes the only slot A's turn gave back, and keeps it until `a-saved` exists.
    let b = rig.send("HOLD-B").await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &b,
        "running",
        atlas_core::scaling::HANG,
    )
    .await;
    rig.answer(true).await;
    // The resumed run has the ticket and waits for a slot.
    let start = std::time::Instant::now();
    while rig.task(&a).await["waiting_for"].is_null() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "{}",
            rig.task(&a).await
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    rig.client
        .call("crewmate_cancel", json!({"id": rig.crewmate, "task": a}))
        .await
        .unwrap();
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "cancelled",
        atlas_core::scaling::HANG,
    )
    .await;
    // The runner leaves its wait for a slot (and so drops the ticket) a moment after the store has the cancel.
    let start = std::time::Instant::now();
    let unused = loop {
        let u = rig.audit("approval_ticket_unused").await;
        if !u.is_empty() || start.elapsed() > atlas_core::scaling::HANG {
            break u;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(unused.len(), 1, "{unused:?}");
    assert_eq!(unused[0]["req"], card["action"]["req"], "{unused:?}");
    assert!(rig.audit("approval_ticket_used").await.is_empty());
    assert_eq!(
        rig.runs().iter().filter(|r| r[0] == "a").count(),
        1,
        "the resumed turn never started"
    );
    std::fs::write(rig.log.join("a-saved"), "").unwrap();
    rig.finish().await;
}

/// A repository's rule that holds the fake's command (`echo …`): it lives in memory while the task runs.
const HOLD_ECHO: &str = "hold:\n  - id: repo.no-echo\n    match: { argv_prefix: [echo] }\n";

// Re-review, High: a rule of the repository that held the call is in force while the call is suspended. It was forgotten when
// the run parked, so a change of policy (any save, an allow for another task, a mode switch) decided the call again without it:
// in Bypass it came out allowed with nobody asked. Now the change decides nothing, and the owner's answer is what resolves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_policy_change_while_suspended_does_not_drop_the_repositorys_hold_in_bypass() {
    let rig = rig_setup(
        json!({"suspend_after_s": 0}),
        Setup {
            mode: "bypass",
            profile: Some(HOLD_ECHO),
            ..Setup::default()
        },
    )
    .await;
    let a = rig.send("TASK-A").await;
    let card = rig.suspended(&a, None).await;
    assert_eq!(card["action"]["rule"]["id"], "repo.no-echo", "{card}");
    rig.client
        .call("crew_policy_set", json!({"scope": "crew", "rules": []}))
        .await
        .unwrap();
    // A change is looked at as it comes (`reclassify`): give it time to decide, which it must not.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let t = rig.task(&a).await;
    assert_eq!(t["state"], "waiting_action", "{t}");
    assert!(t["action"]["decision"].is_null(), "nothing decided it: {t}");
    assert!(
        rig.audit("approval_decision")
            .await
            .iter()
            .all(|d| d["suspended"] != true)
    );
    // The owner's answer is the only way through.
    rig.answer(true).await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    let runs = rig.runs();
    let readme = std::fs::read_to_string(Path::new(&runs[0][3]).join("README.md")).unwrap();
    assert!(readme.contains("r15"), "{readme}");
    rig.finish().await;
}

// Re-review, High, Ask mode: the same change leaves one open question, and one answer resolves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_policy_change_while_suspended_leaves_one_question_in_ask_mode() {
    let rig = rig_setup(
        json!({"suspend_after_s": 0}),
        Setup {
            profile: Some(HOLD_ECHO),
            ..Setup::default()
        },
    )
    .await;
    let a = rig.send("TASK-A").await;
    let card = rig.suspended(&a, None).await;
    rig.client
        .call("crew_policy_set", json!({"scope": "crew", "rules": []}))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let t = rig.task(&a).await;
    assert_eq!(
        t["action"]["req"], card["action"]["req"],
        "no new question: {t}"
    );
    rig.answer(true).await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert_eq!(rig.audit("approval_suspended").await.len(), 1);
    rig.finish().await;
}

// Re-review, Med: a task with a worktree of its own (tasks at once above 1) keeps it while it is suspended, and the resumed run
// continues there: the owner's allow was about those files, and no other task's tree is taken.
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_task_keeps_its_own_worktree_and_resumes_in_it() {
    let rig = rig_with(json!({"suspend_after_s": 0}), 2, Some(4)).await;
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    let tree = rig.runs()[0][3].clone();
    assert!(
        tree.contains(&format!("/tasks/{a}")),
        "its own worktree: {tree}"
    );
    assert!(
        std::fs::read_to_string(Path::new(&tree).join("README.md"))
            .unwrap()
            .contains("work"),
        "kept while it waits"
    );
    rig.answer(true).await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    let runs = rig.runs();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert_eq!(runs[1][3], tree, "the resumed run works in the same tree");
    assert!(rig.audit("approval_ticket_void").await.is_empty());
    assert_eq!(rig.audit("approval_ticket_used").await.len(), 1);
    // The run's end releases it, as any task's does.
    let start = std::time::Instant::now();
    while Path::new(&tree).exists() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "never released: {tree}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    rig.finish().await;
}

// Re-review, Med: the worktree and the rules go with the card when it ends with no resumed run (cancelled here).
#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_task_that_is_cancelled_releases_its_worktree() {
    let rig = rig_with(json!({"suspend_after_s": 0}), 2, Some(4)).await;
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    let tree = rig.runs()[0][3].clone();
    assert!(Path::new(&tree).exists());
    rig.client
        .call("crewmate_cancel", json!({"id": rig.crewmate, "task": a}))
        .await
        .unwrap();
    let start = std::time::Instant::now();
    while Path::new(&tree).exists() {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "never released: {tree}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    rig.finish().await;
}

// Re-review, Low: the tree check is over contents. A file that was already modified when the call was held and is
// written again leaves `git status` as it was; the allow is void all the same.
#[tokio::test(flavor = "multi_thread")]
async fn rewriting_a_file_that_was_already_modified_voids_the_allow() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let first = rig.suspended(&a, None).await;
    let req = first["action"]["req"].as_str().unwrap().to_string();
    let tree = rig.runs()[0][3].clone();
    std::fs::write(Path::new(&tree).join("README.md"), "base\ntampered\n").unwrap();
    rig.answer(true).await;
    let second = rig.suspended(&a, Some(&req)).await;
    assert_eq!(
        second["action"]["tool_input"]["command"],
        "echo r15 >> README.md"
    );
    let void = rig.audit("approval_ticket_void").await;
    assert_eq!(void.len(), 1, "{void:?}");
    assert_eq!(void[0]["why"], "tree_changed", "{void:?}");
    rig.finish().await;
}

// Re-review, Low: and again when the ticket is used. The tree was as it was at the resume; the agent (or a sibling) changes a
// file before making the call, so the call is held again instead of passing on the old answer.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_between_the_resume_and_the_call_voids_the_ticket() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    let a = rig.send("TASK-A").await;
    let first = rig.suspended(&a, None).await;
    let req = first["action"]["req"].as_str().unwrap().to_string();
    std::fs::write(rig.log.join("dirty-on-resume"), "").unwrap();
    rig.answer(true).await;
    rig.suspended(&a, Some(&req)).await;
    let void = rig.audit("approval_ticket_void").await;
    assert_eq!(void.len(), 1, "{void:?}");
    assert_eq!(void[0]["why"], "tree_changed_before_call", "{void:?}");
    assert!(rig.audit("approval_ticket_used").await.is_empty());
    rig.finish().await;
}

// Re-review, Med: another task of the crewmate that runs at the same time holds the same hook token. Its call under A's pane while
// A's turn is running is not A's call: it is refused (it has not A's turn secret), and A's own call is the one that is held.
#[tokio::test(flavor = "multi_thread")]
async fn a_sibling_task_cannot_speak_for_a_running_turn() {
    let rig = rig_with(json!({"suspend_after_s": 0}), 2, Some(4)).await;
    std::fs::create_dir_all(&rig.log).unwrap();
    let a = rig.send("HOLD-A TASK-A").await;
    rig.inject(&format!("crew:{}:{a}\n", rig.crewmate));
    // A's engine has started (and took the session it starts from) before B ends and saves a session of its own: the
    // crewmate's tasks share `session.json`, so a turn that started after B's save would resume B's session.
    let start = std::time::Instant::now();
    while !rig.runs().iter().any(|r| r[0] == "a") {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "A never started"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let b = rig.send("INJECT").await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &b,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    let replies = std::fs::read_to_string(rig.log.join("injected")).unwrap();
    assert_eq!(replies.lines().count(), 1, "{replies}");
    assert!(replies.contains(r#""decision":"deny""#), "{replies}");
    assert!(replies.contains("no running turn"), "{replies}");
    // A's turn goes on and asks for its own call.
    let card = rig.suspended(&a, None).await;
    assert_eq!(
        card["action"]["tool_input"]["command"], "echo r15 >> README.md",
        "{card}"
    );
    assert_eq!(rig.audit("approval_suspended").await.len(), 1);
    rig.finish().await;
}

// Re-review, Info: a call under the pane of a task that does not exist is refused, not shown to the owner.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_under_the_pane_of_no_task_is_refused() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    std::fs::create_dir_all(&rig.log).unwrap();
    rig.inject(&format!("crew:{}:no-such-task\n", rig.crewmate));
    let b = rig.send("INJECT").await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &b,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    let replies = std::fs::read_to_string(rig.log.join("injected")).unwrap();
    assert!(
        replies.contains(r#""decision":"deny""#) && replies.contains("no running turn"),
        "{replies}"
    );
    assert!(rig.pending().await.is_null(), "nobody is asked");
    rig.finish().await;
}

// Re-review 3, Low: a `.gitignore` of `*` hides every untracked file from the list of the tree, but not the script the call runs: the
// files the call names are hashed whatever git says of them. Rewriting `run.sh` while the call waits voids the allow.
#[tokio::test(flavor = "multi_thread")]
async fn rewriting_the_script_a_call_runs_voids_the_allow_even_in_an_ignored_tree() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    std::fs::create_dir_all(&rig.log).unwrap();
    std::fs::write(rig.log.join("script"), "").unwrap();
    let a = rig.send("TASK-A").await;
    let first = rig.suspended(&a, None).await;
    assert_eq!(first["action"]["tool_input"]["command"], "sh run.sh");
    let req = first["action"]["req"].as_str().unwrap().to_string();
    let tree = rig.runs()[0][3].clone();
    std::fs::write(Path::new(&tree).join("run.sh"), "echo rewritten\n").unwrap();
    rig.answer(true).await;
    rig.suspended(&a, Some(&req)).await;
    let void = rig.audit("approval_ticket_void").await;
    assert_eq!(void.len(), 1, "{void:?}");
    assert_eq!(void[0]["why"], "tree_changed", "{void:?}");
    rig.finish().await;
}

// Re-review 3, Low: a tracked file marked `skip-worktree` is one `git diff` never shows; it counts by its own contents.
#[tokio::test(flavor = "multi_thread")]
async fn editing_a_file_git_was_told_not_to_look_at_voids_the_allow() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    std::fs::create_dir_all(&rig.log).unwrap();
    std::fs::write(rig.log.join("skip"), "").unwrap();
    let a = rig.send("TASK-A").await;
    let first = rig.suspended(&a, None).await;
    let req = first["action"]["req"].as_str().unwrap().to_string();
    let tree = rig.runs()[0][3].clone();
    std::fs::write(Path::new(&tree).join("README.md"), "base\ntampered\n").unwrap();
    rig.answer(true).await;
    rig.suspended(&a, Some(&req)).await;
    let void = rig.audit("approval_ticket_void").await;
    assert_eq!(void.len(), 1, "{void:?}");
    rig.finish().await;
}

// Re-review 3, Low: a task the owner answered but that waits in the queue to resume is cancelled: no run will end it, so the
// worktree and the repository's rules its parked run kept are released by the cancel.
#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_decided_task_before_it_resumes_releases_what_it_kept() {
    let rig = rig_setup(
        json!({"suspend_after_s": 0}),
        Setup {
            concurrency: 2,
            max_agents: Some(4),
            profile: Some(HOLD_ECHO),
            ..Setup::default()
        },
    )
    .await;
    let hub = hub_of(&rig.dir).await;
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    let tree = rig.runs()[0][3].clone();
    assert!(Path::new(&tree).exists() && hub.crew.policy.has_repo_rules(&a));
    // Two tasks run (the crewmate's limit), so the answered one waits in the queue.
    let b1 = rig.send("HOLD-B 1").await;
    let b2 = rig.send("HOLD-B 2").await;
    for b in [&b1, &b2] {
        wait_task_state(
            &rig.client,
            &rig.crewmate,
            b,
            "running",
            atlas_core::scaling::HANG,
        )
        .await;
    }
    rig.answer(true).await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "queued",
        atlas_core::scaling::HANG,
    )
    .await;
    rig.client
        .call("crewmate_cancel", json!({"id": rig.crewmate, "task": a}))
        .await
        .unwrap();
    let start = std::time::Instant::now();
    while Path::new(&tree).exists() || hub.crew.policy.has_repo_rules(&a) {
        assert!(
            start.elapsed() < atlas_core::scaling::HANG,
            "never released: tree {} rules {}",
            Path::new(&tree).exists(),
            hub.crew.policy.has_repo_rules(&a)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!hub.crew.approvals.take_kept(&a), "nothing is left marked");
    std::fs::write(rig.log.join("a-saved"), "").unwrap();
    rig.finish().await;
}

// ── what the tree check reads (round 4) ──────────────────────────────────────────────────────────────────────

use crate::crew::runner::suspend::{
    MAX_FILES, MAX_HASHED, MAX_TOTAL, digest_all, file_digest, is_plain, named_files,
};

#[test]
fn only_plain_paths_under_the_tree_are_read() {
    for bad in [
        "../../hostd.token",
        "/etc/passwd",
        "a/../../b",
        "",
        "./x/../..",
    ] {
        assert!(!is_plain(bad), "{bad:?}");
    }
    for good in ["run.sh", "src/main.rs", "a b/c.txt"] {
        assert!(is_plain(good), "{good:?}");
    }
    // A call that names such paths names no file of the tree.
    let tmp = tempfile::tempdir().unwrap();
    let names = named_files(
        tmp.path(),
        &json!({"command": "cat ../../hostd.token /etc/passwd ok.txt", "file_path": "../x"}),
    );
    assert!(names.contains(&"ok.txt".to_string()), "{names:?}");
    assert!(names.iter().all(|n| is_plain(n)), "{names:?}");
}

#[cfg(unix)]
#[test]
fn a_link_on_the_way_is_not_walked_and_what_it_points_at_counts_for_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("tree");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(dir.join("real")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
    let digest = |rel: &str| file_digest(&dir, rel, &mut (1u64 << 60)).unwrap();
    // The directory `link` points at: its file's size and time never enter the hash.
    std::fs::write(outside.join("secret"), "one").unwrap();
    let before = digest("link/secret");
    std::fs::write(outside.join("secret"), "a longer second text").unwrap();
    assert_eq!(digest("link/secret"), before);
    // A link as the last part is what it says: retargeting it (`run.sh -> other.sh`) changes the state.
    std::os::unix::fs::symlink("a.sh", dir.join("run.sh")).unwrap();
    let before = digest("run.sh");
    std::fs::remove_file(dir.join("run.sh")).unwrap();
    std::os::unix::fs::symlink("b.sh", dir.join("run.sh")).unwrap();
    assert_ne!(digest("run.sh"), before);
    // And a file that is read is read by its contents.
    std::fs::write(dir.join("real/f"), "x").unwrap();
    let before = digest("real/f");
    std::fs::write(dir.join("real/f"), "y").unwrap();
    assert_ne!(digest("real/f"), before);
}

// Round 5, Low: a regular file hostd cannot read (a crewmate's `chmod 600` when hostd is another user) is not a state: its contents
// are unknown, so it is no state and the allow is void. (As root every file reads: nothing to test.)
#[cfg(unix)]
#[test]
fn a_file_hostd_cannot_read_is_no_state() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("run.sh");
    std::fs::write(&f, "echo ok\n").unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&f).is_ok() {
        return;
    }
    assert!(file_digest(tmp.path(), "run.sh", &mut (1u64 << 60)).is_none());
    assert!(digest_all(tmp.path(), vec!["run.sh".into()], &json!({})).is_none());
}

// Round 5, Low: a file over what is read counts by size and time, and its own inode and change time: `touch -d` puts the time
// back but the change time (ctime) cannot be set by hand, so an edit that keeps the size and the time still changes the state.
#[cfg(unix)]
#[test]
fn a_big_file_edited_keeping_its_size_and_time_is_a_new_state() {
    use std::io::{Seek, SeekFrom, Write};
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("big.bin");
    let mut f = std::fs::File::create(&path).unwrap();
    f.set_len(MAX_HASHED + 1024).unwrap();
    f.write_all(b"one").unwrap();
    drop(f);
    let digest = || file_digest(tmp.path(), "big.bin", &mut (1u64 << 60)).unwrap();
    let before = digest();
    let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
    // The change time has a granularity: let it tick.
    std::thread::sleep(Duration::from_millis(50));
    let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    f.seek(SeekFrom::Start(0)).unwrap();
    f.write_all(b"two").unwrap();
    f.set_modified(mtime).unwrap();
    drop(f);
    let meta = std::fs::metadata(&path).unwrap();
    assert_eq!(meta.len(), MAX_HASHED + 1024);
    assert_eq!(meta.modified().unwrap(), mtime, "the time was put back");
    assert_ne!(digest(), before);
}

#[test]
fn a_state_past_the_budget_is_no_state() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let names = |n: usize| -> Vec<String> {
        (0..n)
            .map(|i| {
                std::fs::write(dir.join(format!("f{i}")), "").unwrap();
                format!("f{i}")
            })
            .collect()
    };
    assert!(digest_all(dir, names(MAX_FILES), &json!({})).is_some());
    assert!(digest_all(dir, names(MAX_FILES + 1), &json!({})).is_none());
    // Bytes: sparse files of the largest size that is read, one past what the budget allows.
    let big = tmp.path().join("big");
    std::fs::create_dir_all(&big).unwrap();
    let per = MAX_HASHED;
    let fit = (MAX_TOTAL / per) as usize;
    let make = |n: usize| -> Vec<String> {
        (0..n)
            .map(|i| {
                let f = std::fs::File::create(big.join(format!("b{i}"))).unwrap();
                f.set_len(per).unwrap();
                format!("big/b{i}")
            })
            .collect()
    };
    assert!(digest_all(dir, make(fit), &json!({})).is_some());
    assert!(digest_all(dir, make(fit + 1), &json!({})).is_none());
}

// Round 4, Med: a tree that costs more than the budget is no state: nothing changed in it, and the allow is void all the same
// (fails closed), through the real runner and a real git tree.
#[tokio::test(flavor = "multi_thread")]
async fn a_tree_over_the_budget_voids_the_allow() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    std::fs::create_dir_all(&rig.log).unwrap();
    std::fs::write(rig.log.join("many"), "").unwrap();
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    let first = rig.stored(&a);
    assert!(
        first["action"]["tree"]
            .as_str()
            .unwrap()
            .contains("unverified:"),
        "{first}"
    );
    let req = first["action"]["req"].as_str().unwrap().to_string();
    rig.answer(true).await;
    rig.suspended(&a, Some(&req)).await;
    assert!(!rig.audit("approval_ticket_void").await.is_empty());
    assert!(rig.audit("approval_ticket_used").await.is_empty());
    rig.finish().await;
}

// Round 4, Med: reading a big tree is blocking work and runs on the blocking pool: with a single worker for the whole hostd, a
// task that ticks every few milliseconds is not held up while a tree of several hundred megabytes is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn hashing_a_big_tree_does_not_hold_up_the_runtime() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    std::fs::create_dir_all(&rig.log).unwrap();
    std::fs::write(rig.log.join("big"), "").unwrap();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let probe = {
        let stop = stop.clone();
        tokio::spawn(async move {
            let (mut last, mut worst) = (std::time::Instant::now(), Duration::ZERO);
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(5)).await;
                worst = worst.max(last.elapsed());
                last = std::time::Instant::now();
            }
            worst
        })
    };
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let worst = probe.await.unwrap();
    assert!(
        worst < Duration::from_millis(300),
        "the runtime was held for {worst:?} while the tree was read"
    );
    rig.finish().await;
}

// Round 4, Low (liveness): a changed file is hashed by hostd whatever its size, so the tree of a task that changed a huge file
// can be verified (a whole binary diff is cut at 64 MiB by the helper, and the state was then never the same twice).
#[tokio::test(flavor = "multi_thread")]
async fn a_huge_changed_file_does_not_make_the_tree_unverifiable() {
    let rig = rig(json!({"suspend_after_s": 0})).await;
    std::fs::create_dir_all(&rig.log).unwrap();
    std::fs::write(rig.log.join("huge"), "").unwrap();
    let a = rig.send("TASK-A").await;
    rig.suspended(&a, None).await;
    let first = rig.stored(&a);
    assert!(
        !first["action"]["tree"]
            .as_str()
            .unwrap()
            .contains("unverified:"),
        "{first}"
    );
    rig.answer(true).await;
    wait_task_state(
        &rig.client,
        &rig.crewmate,
        &a,
        "done",
        atlas_core::scaling::HANG,
    )
    .await;
    assert!(rig.audit("approval_ticket_void").await.is_empty());
    assert_eq!(rig.audit("approval_ticket_used").await.len(), 1);
    rig.finish().await;
}
