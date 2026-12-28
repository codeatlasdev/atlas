//! One engine session per TASK, and how a turn that fails ends, through a real hostd and the real claude module with a fake
//! `claude` that prints what the real one printed (`engine/testdata/claude-error-*.jsonl`).
//!
//! Before: a crewmate had one `session.json`, read at every turn of every task and overwritten after it, so unrelated
//! tasks piled into one conversation and a task that parked on a card could resume another task's session when its
//! answer came (the tasks of a crewmate with `concurrency > 1` ran at once on the same file). A resume that failed
//! failed the task, and every later task resumed the same dead id again.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::fixture::{daemon, fake_agent, lock_agent_bin, wait_task_state};
use crate::HostClient;

const HANG: Duration = atlas_core::scaling::HANG;

const BAD_RESUME: &str = include_str!("../engine/testdata/claude-error-bad-resume.jsonl");
const BILLING: &str = include_str!("../engine/testdata/claude-error-billing.jsonl");
const RATE_LIMIT: &str = include_str!("../engine/testdata/claude-error-ratelimit.jsonl");

/// A claude that numbers its invocations (`<d>/count`) and writes each one's argv to `<d>/args<n>.txt`, answers `done <n>` as
/// session `sess-<n>`, parks the task on a card when its prompt says `PARKME`, and fails like the real one when told to:
/// `<d>/dead` makes a `--resume` fail the way a session that is gone does, `<d>/dead_all` makes every call fail so, and
/// `<d>/stream` is printed verbatim (exit 1) when it exists. While `<d>/hold` exists a call that got past those prints its
/// `system/init` event (the session it runs in) and waits.
fn fake_claude(dir: &Path) -> PathBuf {
    std::fs::write(dir.join("bad_resume"), BAD_RESUME).unwrap();
    let script = r#"d='@D@'
n=$(cat "$d/count" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$d/count"
for a in "$@"; do printf '%s\n---ARG---\n' "$a"; done > "$d/args$n.txt"
resume=""; prev=""; for a in "$@"; do [ "$prev" = --resume ] && resume="$a"; prev="$a"; done
for last in "$@"; do :; done
if [ -f "$d/stream" ]; then cat "$d/stream"; exit 1; fi
if [ -f "$d/dead_all" ] || { [ -n "$resume" ] && [ -f "$d/dead" ]; }; then cat "$d/bad_resume"; exit 1; fi
if [ -f "$d/hold" ]; then
  printf '{"type":"system","subtype":"init","session_id":"sess-%s"}\n' "$n"
  while [ -f "$d/hold" ]; do sleep 0.05; done
fi
case "$last" in
  *PARKME*) printf '%s\n' '{"type":"result","session_id":"sess-N","result":"Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"A\",\"B\"]}","is_error":false}' | sed "s/sess-N/sess-$n/" ;;
  *) printf '{"type":"result","session_id":"sess-%s","result":"done %s","is_error":false}\n' "$n" "$n" ;;
esac"#
        .replace("@D@", &dir.to_string_lossy());
    fake_agent(dir, "claude", &script)
}

fn args_of(dir: &Path, n: u32) -> Vec<String> {
    std::fs::read_to_string(dir.join(format!("args{n}.txt")))
        .unwrap()
        .split("\n---ARG---\n")
        .filter(|a| !a.is_empty())
        .map(str::to_string)
        .collect()
}

fn resumed(dir: &Path, n: u32) -> Option<String> {
    let args = args_of(dir, n);
    let at = args.iter().position(|a| a == "--resume")?;
    args.get(at + 1).cloned()
}

fn calls(dir: &Path) -> u32 {
    std::fs::read_to_string(dir.join("count"))
        .map(|c| c.trim().parse().unwrap())
        .unwrap_or(0)
}

struct Rig {
    _tmp: tempfile::TempDir,
    _lock: tokio::sync::MutexGuard<'static, ()>,
    /// The fake claude's own folder (argv files, switches).
    fake: PathBuf,
    /// The crewmate's folder in hostd's store.
    crewmate_dir: PathBuf,
    client: HostClient,
    id: String,
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    }
}

async fn rig() -> Rig {
    let lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (dir, work, fake) = (
        tmp.path().join("hostd"),
        tmp.path().join("work"),
        tmp.path().join("fake"),
    );
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&fake).unwrap();
    let bin = fake_claude(&fake);
    crate::crew::engine::TEST_ENGINE_PROGRAM
        .set(Some(("claude".into(), bin.to_string_lossy().into_owned())));
    let client = daemon(&dir).await;
    let v = client
        .call(
            "crewmate_create",
            json!({"name": "Pat", "role": "r", "agent": "claude", "mode": "ask",
                   "engine": {"kind": "claude"}, "workdir": work}),
        )
        .await
        .unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    Rig {
        crewmate_dir: dir.join("crew").join(&id),
        _tmp: tmp,
        _lock: lock,
        fake,
        client,
        id,
    }
}

impl Rig {
    async fn send(&self, prompt: &str) -> String {
        let v = self
            .client
            .call(
                "crewmate_task",
                json!({"id": self.id, "prompt": prompt, "source": "test"}),
            )
            .await
            .unwrap();
        v["task"]["id"].as_str().unwrap().to_string()
    }

    async fn wait(&self, task: &str, state: &str) -> Value {
        wait_task_state(&self.client, &self.id, task, state, HANG).await
    }

    async fn answer(&self, task: &str, value: &str) {
        self.client
            .call(
                "crewmate_action_answer",
                json!({"id": self.id, "task": task, "value": value}),
            )
            .await
            .unwrap();
    }

    fn session_of(&self, task: &str) -> Value {
        let p = self
            .crewmate_dir
            .join("sessions")
            .join(format!("{task}.json"));
        serde_json::from_slice(
            &std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())),
        )
        .unwrap()
    }

    fn switch(&self, name: &str, content: &str) {
        std::fs::write(self.fake.join(name), content).unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_task_starts_its_own_session_and_leaves_the_crewmates_old_one_alone() {
    let rig = rig().await;
    // A `session.json` from before sessions were per task.
    std::fs::create_dir_all(&rig.crewmate_dir).unwrap();
    let legacy = r#"{"session_id":"legacy-1","created_at":1}"#;
    std::fs::write(rig.crewmate_dir.join("session.json"), legacy).unwrap();

    let t1 = rig.send("first").await;
    rig.wait(&t1, "done").await;
    let t2 = rig.send("second").await;
    rig.wait(&t2, "done").await;

    assert_eq!(resumed(&rig.fake, 1), None, "a new task resumes nothing");
    assert_eq!(
        resumed(&rig.fake, 2),
        None,
        "not the first task's conversation either"
    );
    assert_eq!(rig.session_of(&t1)["session_id"], "sess-1");
    assert_eq!(rig.session_of(&t2)["session_id"], "sess-2");
    assert_eq!(
        std::fs::read_to_string(rig.crewmate_dir.join("session.json")).unwrap(),
        legacy,
        "the old file is no longer written"
    );
}

// The follow-up turn of a task (the answer to its card) continues THAT task's conversation, whatever another task of the
// crewmate saved meanwhile (a crewmate with `concurrency` above 1 runs tasks at once; here the other task's session is
// written into the crewmate's old shared file and into a file of its own, as its turn would). Before: the answer resumed
// the crewmate's one session, which the other task had just replaced.
#[tokio::test(flavor = "multi_thread")]
async fn the_answer_to_a_card_resumes_the_session_of_its_own_task_not_the_last_one_that_ran() {
    let rig = rig().await;
    let a = rig.send("PARKME").await;
    rig.wait(&a, "waiting_action").await;
    let other = |id: &str| format!(r#"{{"session_id":"{id}","created_at":1}}"#);
    std::fs::write(rig.crewmate_dir.join("session.json"), other("intruder")).unwrap();
    std::fs::write(
        rig.crewmate_dir.join("sessions").join("other-task.json"),
        other("intruder"),
    )
    .unwrap();

    rig.answer(&a, "A").await;
    let done = rig.wait(&a, "done").await;

    assert_eq!(
        resumed(&rig.fake, 2).as_deref(),
        Some("sess-1"),
        "{:?}",
        args_of(&rig.fake, 2)
    );
    assert_eq!(done["result"], "done 2");
    assert_eq!(rig.session_of(&a)["session_id"], "sess-2");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resume_that_fails_starts_one_new_session_says_so_and_tells_the_agent() {
    let rig = rig().await;
    let a = rig.send("PARKME").await;
    rig.wait(&a, "waiting_action").await;
    rig.switch("dead", "");
    rig.answer(&a, "A").await;
    let done = rig.wait(&a, "done").await;

    assert_eq!(
        calls(&rig.fake),
        3,
        "the first turn, the failed resume, one new session"
    );
    assert_eq!(resumed(&rig.fake, 2).as_deref(), Some("sess-1"));
    assert_eq!(
        resumed(&rig.fake, 3),
        None,
        "the retry is a new conversation"
    );
    let told = args_of(&rig.fake, 3).last().cloned().unwrap();
    assert!(
        told.starts_with("Your earlier conversation for this task could not be continued"),
        "{told}"
    );
    assert!(told.contains('A'), "the answer still reaches it: {told}");
    let steps: Vec<&str> = done["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["text"].as_str())
        .collect();
    // Worded for the person who reads the chat: not the engine's own text, which names the engine and the dead id.
    let said: Vec<&&str> = steps
        .iter()
        .filter(|s| s.contains("could not be continued"))
        .collect();
    assert_eq!(
        said,
        [&"The earlier conversation of this task could not be continued, so I started a new one"],
        "{steps:?}"
    );
    assert!(
        !steps
            .iter()
            .any(|s| s.contains("claude") || s.contains("sess-1")),
        "{steps:?}"
    );
    assert_eq!(rig.session_of(&a)["session_id"], "sess-3");
    // And in the run's feed, where the chat reads it.
    let feed = rig.crewmate_dir.join(format!("runs/{a}.events.jsonl"));
    let run = std::fs::read_to_string(feed).unwrap();
    assert!(run.contains(r#""code":"session_restarted""#), "{run}");
}

// The task's file holds the new conversation as soon as the engine names it, not only when the turn ends: a hostd that goes
// down meanwhile resumes the new one. Before: the dead id stayed in `sessions/<task>.json` for the whole run.
#[tokio::test(flavor = "multi_thread")]
async fn the_new_session_of_a_restarted_task_is_stored_while_it_still_runs() {
    let rig = rig().await;
    let a = rig.send("PARKME").await;
    rig.wait(&a, "waiting_action").await;
    assert_eq!(rig.session_of(&a)["session_id"], "sess-1");
    rig.switch("dead", "");
    rig.switch("hold", "");
    rig.answer(&a, "A").await;

    let start = std::time::Instant::now();
    loop {
        let stored = rig.session_of(&a);
        if stored["session_id"] == "sess-3" {
            break;
        }
        assert!(start.elapsed() < HANG, "the file still says {stored}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let listed = rig
        .client
        .call("crewmate_tasks", json!({"id": rig.id, "limit": 20}))
        .await
        .unwrap();
    let state = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == a.as_str())
        .map(|t| t["state"].clone());
    assert_eq!(state, Some(json!("running")), "{listed}");

    std::fs::remove_file(rig.fake.join("hold")).unwrap();
    rig.wait(&a, "done").await;
    assert_eq!(rig.session_of(&a)["session_id"], "sess-3");
}

// The first turn of a task keeps its session as soon as the engine names it too: a hostd restarted in the middle of that
// turn (an update, a crash) continues the conversation with "was interrupted" instead of running the task again from
// scratch with no word that a run already started (the crew e2e "restarting hostd in the middle of a task" hung on it).
#[tokio::test(flavor = "multi_thread")]
async fn the_session_of_a_first_turn_is_stored_while_it_still_runs() {
    let rig = rig().await;
    rig.switch("hold", "");
    let a = rig.send("first").await;

    let path = rig.crewmate_dir.join("sessions").join(format!("{a}.json"));
    let start = std::time::Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < HANG,
            "no session file while the first turn runs"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(rig.session_of(&a)["session_id"], "sess-1");

    std::fs::remove_file(rig.fake.join("hold")).unwrap();
    rig.wait(&a, "done").await;
    assert_eq!(rig.session_of(&a)["session_id"], "sess-1");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_whose_new_session_also_fails_ends_failed_after_one_retry() {
    let rig = rig().await;
    let a = rig.send("PARKME").await;
    rig.wait(&a, "waiting_action").await;
    rig.switch("dead_all", "");
    rig.answer(&a, "A").await;
    let failed = rig.wait(&a, "failed").await;

    assert_eq!(calls(&rig.fake), 3, "one resume, one retry, no third");
    assert_eq!(failed["error_code"], "crew.engine.session_lost", "{failed}");
    assert!(
        failed["error"].as_str().unwrap().starts_with("claude: "),
        "{failed}"
    );
}

// The engine's own words and a stable code on the task: not "claude: agent error: …" with no way to tell a billing problem
// from anything else.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_turn_puts_the_engines_code_on_the_task_and_keeps_its_words() {
    let rig = rig().await;
    rig.switch("stream", BILLING);
    let t = rig.send("go").await;
    let failed = rig.wait(&t, "failed").await;
    assert_eq!(failed["error_code"], "crew.engine.billing", "{failed}");
    let e = failed["error"].as_str().unwrap();
    assert!(
        e.starts_with("claude: ") && e.contains("Credit balance is too low"),
        "{e}"
    );
}

// The provider's retries reach the task's run events, so a client says "rate limited" instead of a spinner.
#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limited_turn_pushes_retrying_run_events() {
    let rig = rig().await;
    rig.switch("stream", RATE_LIMIT);
    let t = rig.send("go").await;
    let failed = rig.wait(&t, "failed").await;
    assert_eq!(failed["error_code"], "crew.engine.rate_limited", "{failed}");
    let log = std::fs::read_to_string(
        rig.crewmate_dir
            .join("runs")
            .join(format!("{t}.events.jsonl")),
    )
    .unwrap_or_default();
    let lines: Vec<Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l["event"]["type"] == "retrying")
        .collect();
    let retrying: Vec<Value> = lines.iter().map(|l| l["event"].clone()).collect();
    assert_eq!(retrying.len(), 2, "{log}");
    assert_eq!(retrying[0]["why"], "rate_limit");
    assert_eq!(
        (retrying[0]["attempt"].as_u64(), retrying[0]["max"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(retrying[0]["delay_ms"], 1135);
    // The lines the desktop's parser reads (`testdata/crew/crew_run_retrying.json`), as a client is pushed them.
    // Regenerate: UPDATE_FIXTURES=1 cargo test -p atlas-host a_rate_limited_turn_pushes_retrying_run_events
    let pushed: Vec<Value> = lines
        .iter()
        .map(|l| json!({"ev": "crew_run", "crewmate_id": rig.id, "task_id": t, "seq": l["seq"], "ts": l["ts"], "event": l["event"]}))
        .collect();
    super::run_events::fixture(
        "crew_run_retrying.json",
        &json!(pushed),
        &[(&rig.id, "crewmate-1"), (&t, "task-1")],
    );
}
