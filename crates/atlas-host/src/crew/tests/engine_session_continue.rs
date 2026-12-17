//! `session: fresh | continue` (#1063), through a real hostd and the real claude module with a fake `claude` that records its argv.
//!
//! Every task has an engine session file of its own (#1292). `continue` decides what a task's file starts as: a copy of the session
//! of the crewmate's most recent task that has one (of the same automation, when the automation says `continue`). The tasks of
//! a crewmate with `concurrency` above 1 never write one file, and the engine is told to fork a conversation another running
//! task still holds.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::clean_tree::remote;
use super::fixture::{daemon, fake_agent, hub_of, lock_agent_bin, wait_task_state};
use crate::HostClient;
use crate::crew::store::CrewStore;
use crate::crew::triggers::tick_schedule;

const HANG: Duration = atlas_core::scaling::HANG;
const BAD_RESUME: &str = include_str!("../engine/testdata/claude-error-bad-resume.jsonl");

/// A claude that answers each task as session `sess-<task>` and records, per task, its argv (`args-<task>`), the session it
/// resumed (`resume-<task>`, empty for none) and `fork-<task>` when it was told to fork. `<d>/hold` makes it wait while the file
/// exists (after it said it started: `started-<task>`), `<d>/dead` makes a `--resume` fail like a conversation that is gone, and
/// a prompt with `PARKME` ends on a card.
fn fake_claude(dir: &Path) -> PathBuf {
    std::fs::write(dir.join("bad_resume"), BAD_RESUME).unwrap();
    let script = r#"d='@D@'
id="${ATLAS_PANE_KEY##*:}"
n=$(cat "$d/n-$id" 2>/dev/null || echo 0); n=$((n+1)); echo $n > "$d/n-$id"
for a in "$@"; do printf '%s\n---ARG---\n' "$a"; done > "$d/args-$id-$n"
resume=""; prev=""; for a in "$@"; do [ "$prev" = --resume ] && resume="$a"; prev="$a"; done
printf %s "$resume" > "$d/resume-$id-$n"
case " $* " in *" --fork-session "*) echo yes > "$d/fork-$id-$n";; esac
for last in "$@"; do :; done
touch "$d/started-$id"
if [ -n "$resume" ] && [ -f "$d/dead" ]; then cat "$d/bad_resume"; exit 1; fi
while [ -f "$d/hold" ]; do sleep 0.05; done
case "$last" in
  *PARKME*) printf '%s\n' '{"type":"result","session_id":"sess-ID-N","result":"Which?\nATLAS_ACTION: {\"kind\":\"choose\",\"question\":\"Which?\",\"options\":[\"A\",\"B\"]}","is_error":false}' | sed "s/sess-ID-N/sess-$id-$n/" ;;
  *) printf '{"type":"result","session_id":"sess-%s-%s","result":"done","is_error":false}\n' "$id" "$n" ;;
esac"#
        .replace("@D@", &dir.to_string_lossy());
    fake_agent(dir, "claude", &script)
}

struct Rig {
    tmp: tempfile::TempDir,
    _lock: tokio::sync::MutexGuard<'static, ()>,
    fake: PathBuf,
    dir: PathBuf,
    client: HostClient,
    id: String,
}

impl Drop for Rig {
    fn drop(&mut self) {
        crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
    }
}

/// A crewmate on the fake claude. `git`: it works in a clone of a repository, which is what `concurrency` above 1 needs.
async fn rig(session: Option<&str>, git: bool, concurrency: Option<u64>) -> Rig {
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
    let mut args = json!({"name": "Pat", "role": "r", "agent": "claude", "mode": "ask",
                          "engine": {"kind": "claude"}});
    if git {
        args["project"] = json!({"kind": "git", "url": remote(tmp.path()), "branch": "main"});
    } else {
        args["workdir"] = json!(work);
    }
    let id = client.call("crewmate_create", args).await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    if let Some(mode) = session {
        client
            .call("crewmate_update", json!({"id": id, "session": mode}))
            .await
            .unwrap();
    }
    if let Some(n) = concurrency {
        client
            .call("crewmate_limits_set", json!({"id": id, "concurrency": n}))
            .await
            .unwrap();
    }
    Rig {
        tmp,
        _lock: lock,
        fake,
        dir,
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

    /// The session file of `task` (`crew/<id>/sessions/<task>.json`), if it has one.
    fn session_of(&self, task: &str) -> Option<Value> {
        let p = self
            .dir
            .join("crew")
            .join(&self.id)
            .join("sessions")
            .join(format!("{task}.json"));
        serde_json::from_slice(&std::fs::read(p).ok()?).ok()
    }

    /// The session `task`'s `turn`th claude run resumed (`None`: a new conversation).
    fn resumed(&self, task: &str, turn: u32) -> Option<String> {
        let s = std::fs::read_to_string(self.fake.join(format!("resume-{task}-{turn}"))).ok()?;
        (!s.is_empty()).then_some(s)
    }

    fn forked(&self, task: &str, turn: u32) -> bool {
        self.fake.join(format!("fork-{task}-{turn}")).exists()
    }

    fn switch(&self, name: &str, on: bool) {
        let p = self.fake.join(name);
        if on {
            std::fs::write(p, "1").unwrap();
        } else {
            let _ = std::fs::remove_file(p);
        }
    }

    async fn started(&self, task: &str) {
        let p = self.fake.join(format!("started-{task}"));
        for _ in 0..400 {
            if p.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{task} never started");
    }

    async fn automations(&self, list: Value) {
        self.client
            .call(
                "crewmate_triggers_set",
                json!({"id": self.id, "triggers": list}),
            )
            .await
            .unwrap();
    }

    /// Fire the schedule automations now (`n` hours on) and return the new task of `trigger`.
    async fn fire(&self, trigger: &str, hours: u64) -> String {
        let hub = hub_of(&self.dir).await;
        let before = self.tasks_of(trigger);
        tick_schedule(&hub, crate::crew::now_s() + hours * 3600);
        for _ in 0..400 {
            if let Some(t) = self
                .tasks_of(trigger)
                .into_iter()
                .find(|t| !before.contains(t))
            {
                return t;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("{trigger} started no task");
    }

    fn tasks_of(&self, trigger: &str) -> Vec<String> {
        CrewStore::new(&self.dir)
            .read_tasks(&self.id, usize::MAX)
            .into_iter()
            .filter(|t| t.trigger_id.as_deref() == Some(trigger))
            .map(|t| t.id)
            .collect()
    }
}

fn nightly(id: &str, session: Option<&str>) -> Value {
    let mut t = json!({"id": id, "kind": {"type": "schedule", "cron": "* * * * *"},
                       "enabled": true, "prompt": id});
    if let Some(s) = session {
        t["session"] = json!(s);
    }
    t
}

// What the issue asks of a crewmate that keeps one conversation: each new task resumes the last one's, in a file of its own.
#[tokio::test(flavor = "multi_thread")]
async fn a_continue_crewmate_resumes_the_last_tasks_conversation_in_a_session_file_of_its_own() {
    let rig = rig(Some("continue"), false, None).await;
    let first = rig.send("first").await;
    rig.wait(&first, "done").await;
    let second = rig.send("second").await;
    rig.wait(&second, "done").await;
    let third = rig.send("third").await;
    rig.wait(&third, "done").await;

    assert_eq!(rig.resumed(&first, 1), None, "nothing to continue yet");
    assert_eq!(rig.resumed(&second, 1), Some(format!("sess-{first}-1")));
    assert_eq!(rig.resumed(&third, 1), Some(format!("sess-{second}-1")));
    // Three files, each its own task's: the copy a task started from was replaced by what its turn printed.
    for t in [&first, &second, &third] {
        assert_eq!(
            rig.session_of(t).unwrap()["session_id"],
            format!("sess-{t}-1")
        );
    }
    // The crewmate's list says what it does.
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"][0]["session"], "continue");
}

// The default: every task a new conversation (#1292), and a crewmate that says `fresh` again after `continue` goes back to it.
#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_crewmate_resumes_nothing_and_going_back_to_fresh_stops_continuing() {
    let rig = rig(None, false, None).await;
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"][0]["session"], "fresh");
    let a = rig.send("a").await;
    rig.wait(&a, "done").await;
    let b = rig.send("b").await;
    rig.wait(&b, "done").await;
    assert_eq!((rig.resumed(&a, 1), rig.resumed(&b, 1)), (None, None));

    for (mode, resumes) in [("continue", true), ("fresh", false)] {
        rig.client
            .call("crewmate_update", json!({"id": rig.id, "session": mode}))
            .await
            .unwrap();
        let t = rig.send(mode).await;
        rig.wait(&t, "done").await;
        assert_eq!(rig.resumed(&t, 1).is_some(), resumes, "{mode}");
    }
}

// An answered card, and a restart's retry, keep the task's own conversation: the copy it started from is not resumed again.
#[tokio::test(flavor = "multi_thread")]
async fn the_answer_to_a_card_resumes_the_task_s_own_session_not_the_one_it_continued() {
    let rig = rig(Some("continue"), false, None).await;
    let base = rig.send("base").await;
    rig.wait(&base, "done").await;
    let parked = rig.send("PARKME").await;
    rig.wait(&parked, "waiting_action").await;
    assert_eq!(rig.resumed(&parked, 1), Some(format!("sess-{base}-1")));
    // Another task's conversation is written meanwhile (a parked task holds the crewmate's runner, so it cannot run here): the
    // answer must not pick it up as the newest one.
    let intruder = r#"{"session_id":"intruder","created_at":1}"#;
    std::fs::write(
        rig.dir
            .join("crew")
            .join(&rig.id)
            .join("sessions")
            .join("other-task.json"),
        intruder,
    )
    .unwrap();

    rig.client
        .call(
            "crewmate_action_answer",
            json!({"id": rig.id, "task": parked, "value": "A"}),
        )
        .await
        .unwrap();
    rig.wait(&parked, "done").await;
    assert_eq!(
        rig.resumed(&parked, 2),
        Some(format!("sess-{parked}-1")),
        "the card's answer continues its own task"
    );
    assert!(!rig.forked(&parked, 2));
}

// A conversation the engine cannot resume starts a new one once and says so, as for any task (#1292): it is no reason for a
// `continue` task to fail.
#[tokio::test(flavor = "multi_thread")]
async fn a_continue_task_whose_conversation_is_gone_starts_a_new_one_once() {
    let rig = rig(Some("continue"), false, None).await;
    let base = rig.send("base").await;
    rig.wait(&base, "done").await;
    rig.switch("dead", true);
    let t = rig.send("next").await;
    let done = rig.wait(&t, "done").await;
    assert_eq!(rig.resumed(&t, 1), Some(format!("sess-{base}-1")));
    assert_eq!(rig.resumed(&t, 2), None, "the retry is a new conversation");
    assert_eq!(
        rig.session_of(&t).unwrap()["session_id"],
        format!("sess-{t}-2")
    );
    assert!(
        done["steps"].as_array().unwrap().iter().any(|s| s["text"]
            .as_str()
            .unwrap_or("")
            .contains("started a new one")),
        "{done}"
    );
}

// The automation's own setting: `fresh` starts each of its tasks with no resume even on a crewmate that continues; `continue`
// resumes the last task of that automation and no other, whatever else the crewmate ran in between.
#[tokio::test(flavor = "multi_thread")]
async fn an_automation_decides_for_its_tasks_and_a_continue_one_follows_only_its_own() {
    let rig = rig(None, false, None).await;
    rig.automations(json!([
        nightly("fresh-one", Some("fresh")),
        nightly("keeps", Some("continue"))
    ]))
    .await;

    // `continue`: the second round resumes the first's conversation, not the manual task's that ran between them.
    let k1 = rig.fire("keeps", 2).await;
    rig.wait(&k1, "done").await;
    let manual = rig.send("manual").await;
    rig.wait(&manual, "done").await;
    let k2 = rig.fire("keeps", 4).await;
    rig.wait(&k2, "done").await;
    assert_eq!(rig.resumed(&k1, 1), None);
    assert_eq!(
        rig.resumed(&manual, 1),
        None,
        "the crewmate itself is fresh"
    );
    assert_eq!(rig.resumed(&k2, 1), Some(format!("sess-{k1}-1")));

    // `fresh` on a crewmate that continues: still nothing resumed, each round.
    rig.client
        .call(
            "crewmate_update",
            json!({"id": rig.id, "session": "continue"}),
        )
        .await
        .unwrap();
    let f1 = rig.fire("fresh-one", 6).await;
    rig.wait(&f1, "done").await;
    let f2 = rig.fire("fresh-one", 8).await;
    rig.wait(&f2, "done").await;
    assert_eq!((rig.resumed(&f1, 1), rig.resumed(&f2, 1)), (None, None));

    // An automation that names nothing follows its crewmate (which continues now): the crewmate's last task.
    rig.automations(json!([
        nightly("fresh-one", Some("fresh")),
        nightly("keeps", Some("continue")),
        nightly("plain", None)
    ]))
    .await;
    let p = rig.fire("plain", 10).await;
    rig.wait(&p, "done").await;
    assert!(
        rig.resumed(&p, 1).is_some(),
        "it follows the crewmate that continues"
    );
}

// An editor from before the setting sends triggers without it: what is stored stays; `null` takes it away.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_that_does_not_mention_the_session_keeps_it_and_null_clears_it() {
    let rig = rig(None, false, None).await;
    let stored = |c: &Value| c["crewmates"][0]["triggers"][0]["session"].clone();
    rig.automations(json!([nightly("a", Some("continue"))]))
        .await;
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(stored(&list), "continue");
    rig.automations(json!([nightly("a", None)])).await;
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(stored(&list), "continue", "not mentioned: kept");
    let mut cleared = nightly("a", None);
    cleared["session"] = Value::Null;
    rig.automations(json!([cleared])).await;
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(
        stored(&list),
        Value::Null,
        "null: follows the crewmate again"
    );
}

// `continue` needs an engine that keeps a conversation: a crewmate that runs in a terminal has none.
#[tokio::test(flavor = "multi_thread")]
async fn continue_is_refused_where_there_is_no_conversation_to_continue() {
    let rig = rig(None, false, None).await;
    let terminal = rig
        .client
        .call(
            "crewmate_create",
            json!({"name": "Term", "role": "r", "agent": "claude", "mode": "ask",
                   "workdir": rig.tmp.path().join("work")}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let e = rig
        .client
        .call(
            "crewmate_update",
            json!({"id": terminal, "session": "continue"}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("headless"), "{e}");
    let e = rig
        .client
        .call(
            "crewmate_triggers_set",
            json!({"id": terminal, "triggers": [nightly("a", Some("continue"))]}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("headless"), "{e}");
    // `fresh` is always possible, and an unknown word is refused by the wire.
    rig.client
        .call(
            "crewmate_update",
            json!({"id": terminal, "session": "fresh"}),
        )
        .await
        .unwrap();
    assert!(
        rig.client
            .call(
                "crewmate_update",
                json!({"id": rig.id, "session": "forever"})
            )
            .await
            .is_err()
    );
}

// Acceptance: two `continue` tasks running at once, on one conversation, never share a session file, and the engine is told to
// fork the second so the two turns do not write one transcript either.
#[tokio::test(flavor = "multi_thread")]
async fn two_continue_tasks_running_at_once_never_share_a_session_file_and_the_second_forks_the_conversation()
 {
    let rig = rig(Some("continue"), true, Some(2)).await;
    let base = rig.send("base").await;
    rig.wait(&base, "done").await;

    rig.switch("hold", true);
    let (a, b) = (rig.send("a").await, rig.send("b").await);
    rig.started(&a).await;
    rig.started(&b).await;
    // Both are running on the conversation of `base`; each has a file of its own that starts as its copy.
    let (fa, fb) = (rig.session_of(&a).unwrap(), rig.session_of(&b).unwrap());
    assert_eq!(fa["session_id"], format!("sess-{base}-1"));
    assert_eq!(fb["session_id"], format!("sess-{base}-1"));
    assert_ne!(
        rig.dir
            .join("crew")
            .join(&rig.id)
            .join("sessions")
            .join(format!("{a}.json")),
        rig.dir
            .join("crew")
            .join(&rig.id)
            .join("sessions")
            .join(format!("{b}.json"))
    );
    rig.switch("hold", false);
    rig.wait(&a, "done").await;
    rig.wait(&b, "done").await;

    assert_eq!(rig.resumed(&a, 1), Some(format!("sess-{base}-1")));
    assert_eq!(rig.resumed(&b, 1), Some(format!("sess-{base}-1")));
    // Exactly one of them (whichever started second) resumed it as a fork.
    assert_eq!(
        [rig.forked(&a, 1), rig.forked(&b, 1)]
            .iter()
            .filter(|f| **f)
            .count(),
        1,
        "one fork of two"
    );
    // Each task's file ends as its own conversation: two different sessions.
    let (ea, eb) = (rig.session_of(&a).unwrap(), rig.session_of(&b).unwrap());
    assert_eq!(ea["session_id"], format!("sess-{a}-1"));
    assert_eq!(eb["session_id"], format!("sess-{b}-1"));
    assert!(
        ea.get("fork").is_none() && eb.get("fork").is_none(),
        "the fork marker is gone with the turn"
    );
}
