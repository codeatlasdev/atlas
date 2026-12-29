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
pub(super) fn fake_claude(dir: &Path) -> PathBuf {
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

// ---- `session: per_subject` (#1323) ----

fn github_automation(id: &str, allow_auto: bool, session: Option<&str>) -> Value {
    let mut t = json!({"id": id, "kind": {"type": "github", "repo": "o/r", "events": ["mention"],
                                          "handle": "nami", "authors": ["anyone"], "allow_auto": allow_auto},
                       "enabled": true, "prompt": "{{event}}"});
    if let Some(s) = session {
        t["session"] = json!(s);
    }
    t
}

impl Rig {
    /// A GitHub mention on `o/r#number` that starts a task of automation `trigger` (through the real start gate).
    async fn mention(&self, trigger: &str, number: u64) -> String {
        use crate::crew::store::{GithubOrigin, GithubOriginKind};
        use crate::crew::triggers::gate::{Event, Verdict, gate};
        let hub = hub_of(&self.dir).await;
        let origin = GithubOrigin {
            repo: "o/r".into(),
            kind: GithubOriginKind::Mention,
            number: Some(number),
            comment_id: None,
            branch: None,
            base: None,
            reply_comment_id: None,
            requester: None,
        };
        match gate(
            &hub,
            &self.id,
            trigger,
            crate::crew::now_s(),
            Event::github(&format!("o/r#{number}"), "o/r", Some(origin)),
        ) {
            Verdict::Fired(id) => id,
            other => panic!("the mention on #{number} started no task: {other:?}"),
        }
    }
}

// Acceptance: two issues handled in alternation keep two conversations; the engine's session ids prove which was resumed. Both
// kinds of GitHub automation: one a stranger's text can reach (no `allow_auto`, every task of it untrusted) and one the owner
// opted in.
#[tokio::test(flavor = "multi_thread")]
async fn two_issues_in_alternation_each_resume_their_own_conversation() {
    for allow_auto in [false, true] {
        let rig = rig(Some("per_subject"), false, None).await;
        rig.automations(json!([github_automation("gh", allow_auto, None)]))
            .await;
        let mut order = Vec::new();
        for n in [54, 58, 54, 58, 54] {
            let t = rig.mention("gh", n).await;
            rig.wait(&t, "done").await;
            order.push((n, t));
        }
        let [(_, a1), (_, b1), (_, a2), (_, b2), (_, a3)] = &order[..] else {
            unreachable!()
        };
        assert_eq!(rig.resumed(a1, 1), None, "#54 has no earlier task");
        assert_eq!(
            rig.resumed(b1, 1),
            None,
            "#58 has none either: #54's conversation is not its"
        );
        assert_eq!(
            rig.resumed(a2, 1),
            Some(format!("sess-{a1}-1")),
            "allow_auto={allow_auto}"
        );
        assert_eq!(
            rig.resumed(b2, 1),
            Some(format!("sess-{b1}-1")),
            "allow_auto={allow_auto}"
        );
        assert_eq!(
            rig.resumed(a3, 1),
            Some(format!("sess-{a2}-1")),
            "allow_auto={allow_auto}"
        );
        // Each task still writes a session file of its own.
        for t in [a1, b1, a2, b2, a3] {
            assert_eq!(
                rig.session_of(t).unwrap()["session_id"],
                format!("sess-{t}-1")
            );
        }
    }
}

// A task with no subject (a manual task, a schedule) has no conversation to carry on and is nobody's base.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_with_no_subject_starts_fresh_and_is_not_a_base_for_one_with_a_subject() {
    let rig = rig(Some("per_subject"), false, None).await;
    rig.automations(json!([github_automation("gh", true, None)]))
        .await;
    let manual = rig.send("manual").await;
    rig.wait(&manual, "done").await;
    let manual2 = rig.send("again").await;
    rig.wait(&manual2, "done").await;
    let first = rig.mention("gh", 7).await;
    rig.wait(&first, "done").await;
    assert_eq!(
        rig.resumed(&manual2, 1),
        None,
        "no subject: nothing to carry on"
    );
    assert_eq!(
        rig.resumed(&first, 1),
        None,
        "the manual tasks are not #7's"
    );
}

// An automation says it for itself, and `fresh` beats a crewmate that follows its subjects.
#[tokio::test(flavor = "multi_thread")]
async fn an_automation_chooses_per_subject_or_fresh_over_its_crewmate() {
    let rig = rig(None, false, None).await;
    rig.automations(json!([
        github_automation("subject", true, Some("per_subject")),
        github_automation("plain", true, None),
    ]))
    .await;
    let a = rig.mention("subject", 9).await;
    rig.wait(&a, "done").await;
    let b = rig.mention("subject", 9).await;
    rig.wait(&b, "done").await;
    assert_eq!(rig.resumed(&b, 1), Some(format!("sess-{a}-1")));
    // The automation that names nothing follows its crewmate, which is `fresh`.
    let c = rig.mention("plain", 9).await;
    rig.wait(&c, "done").await;
    assert_eq!(rig.resumed(&c, 1), None);

    rig.client
        .call(
            "crewmate_update",
            json!({"id": rig.id, "session": "per_subject"}),
        )
        .await
        .unwrap();
    rig.automations(json!([
        github_automation("subject", true, Some("fresh")),
        github_automation("plain", true, None),
    ]))
    .await;
    let d = rig.mention("subject", 9).await;
    rig.wait(&d, "done").await;
    assert_eq!(rig.resumed(&d, 1), None, "`fresh` on the automation wins");
    // The subject is the crewmate's, whichever automation handled it: `plain` carries on the last task on #9.
    let e = rig.mention("plain", 9).await;
    rig.wait(&e, "done").await;
    assert_eq!(rig.resumed(&e, 1), Some(format!("sess-{d}-1")));
}

// The conversation a stranger's text went into is never carried into a task the owner opted in: it would run with the bypass
// flags on a context a stranger wrote.
#[tokio::test(flavor = "multi_thread")]
async fn a_trusted_task_never_continues_a_conversation_an_untrusted_one_had() {
    let rig = rig(Some("per_subject"), false, None).await;
    rig.automations(json!([
        github_automation("strangers", false, None),
        github_automation("opted-in", true, None),
    ]))
    .await;
    let s = rig.mention("strangers", 3).await;
    rig.wait(&s, "done").await;
    let t = rig.mention("opted-in", 3).await;
    rig.wait(&t, "done").await;
    assert_eq!(rig.resumed(&t, 1), None);
    // The other way round is fine: the task is untrusted whatever it continues from.
    let u = rig.mention("strangers", 3).await;
    rig.wait(&u, "done").await;
    assert_eq!(rig.resumed(&u, 1), Some(format!("sess-{t}-1")));
}

// The setting is on the wire as `per_subject`, listed with the crewmate and its automations; it needs a conversation to carry on.
#[tokio::test(flavor = "multi_thread")]
async fn per_subject_is_listed_and_refused_where_there_is_no_conversation() {
    let rig = rig(Some("per_subject"), false, None).await;
    rig.automations(json!([github_automation("gh", true, Some("per_subject"))]))
        .await;
    let list = rig.client.call("crewmate_list", json!({})).await.unwrap();
    assert_eq!(list["crewmates"][0]["session"], "per_subject");
    assert_eq!(
        list["crewmates"][0]["triggers"][0]["session"],
        "per_subject"
    );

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
            json!({"id": terminal, "session": "per_subject"}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("headless"), "{e}");
    let e = rig
        .client
        .call(
            "crewmate_triggers_set",
            json!({"id": terminal, "triggers": [github_automation("gh", true, Some("per_subject"))]}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("headless"), "{e}");
    // An unknown word is refused and the refusal names the ones there are.
    let e = rig
        .client
        .call(
            "crewmate_update",
            json!({"id": rig.id, "session": "per_issue"}),
        )
        .await
        .unwrap_err();
    assert!(e.to_string().contains("per_subject"), "{e}");
}

// An automation that is not about an issue or pull request has no subject: `per_subject` on it is refused with what to use instead
// (the crewmate-wide setting is fine: it applies to the tasks that have one).
#[tokio::test(flavor = "multi_thread")]
async fn per_subject_on_an_automation_with_no_subject_is_refused_and_says_what_to_use() {
    let rig = rig(None, false, None).await;
    let e = rig
        .client
        .call(
            "crewmate_triggers_set",
            json!({"id": rig.id, "triggers": [nightly("n", Some("per_subject"))]}),
        )
        .await
        .unwrap_err();
    let e = e.to_string();
    assert!(
        e.contains("GitHub") && e.contains("fresh or continue"),
        "{e}"
    );
    rig.client
        .call(
            "crewmate_update",
            json!({"id": rig.id, "session": "per_subject"}),
        )
        .await
        .unwrap();
    rig.automations(json!([nightly("n", None)])).await;
}

// A Telegram chat is a subject too: two chats talking to one crewmate keep two conversations, and a task made in no chat is
// nobody's. The tasks are made by the real bridge from the messages a (fake) Telegram delivers.
#[tokio::test(flavor = "multi_thread")]
async fn each_telegram_chat_carries_on_its_own_conversation() {
    use super::attachments::{daemon_with_telegram_chats, fake_telegram, wait_for};
    let _lock = lock_agent_bin().await;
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
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
        }
    }
    let _reset = Reset;

    let first = daemon(&dir).await;
    let id = first
        .call(
            "crewmate_create",
            json!({"name": "Pat", "role": "r", "agent": "claude", "mode": "ask",
                   "engine": {"kind": "claude"}, "workdir": work}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    first
        .call(
            "crewmate_update",
            json!({"id": id, "session": "per_subject"}),
        )
        .await
        .unwrap();
    first.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let msg = |n: i64, chat: i64, text: &str| json!({"update_id": n, "message": {"message_id": n, "chat": {"id": chat}, "text": text}});
    let (base, _paths, _sent) = fake_telegram(
        json!([
            msg(1, 42, "one"),
            msg(2, 43, "two"),
            msg(3, 42, "three"),
            msg(4, 43, "four")
        ]),
        vec![],
        0,
    )
    .await;
    let client = daemon_with_telegram_chats(&dir, &base, "en", &[42, 43]).await;
    let store = CrewStore::new(&dir);
    let tasks = wait_for("four finished tasks", || {
        let t = store.read_tasks(&id, usize::MAX);
        (t.len() == 4
            && t.iter()
                .all(|t| t.state == crate::crew::store::TaskState::Done))
        .then_some(t)
    })
    .await;
    let by = |prompt: &str| {
        tasks
            .iter()
            .find(|t| t.prompt == prompt)
            .unwrap()
            .id
            .clone()
    };
    let (one, two, three, four) = (by("one"), by("two"), by("three"), by("four"));
    let resumed = |task: &str| {
        std::fs::read_to_string(fake.join(format!("resume-{task}-1")))
            .ok()
            .filter(|s| !s.is_empty())
    };
    assert_eq!(resumed(&one), None);
    assert_eq!(resumed(&two), None, "chat 43 has none of chat 42's");
    // `-1`: each task ran once.
    let runs = || {
        let mut files: Vec<_> = std::fs::read_dir(&fake)
            .unwrap()
            .flatten()
            .filter(|f| f.file_name().to_string_lossy().starts_with("args-"))
            .map(|f| (f.file_name(), std::fs::read_to_string(f.path()).unwrap()))
            .collect();
        files.sort();
        format!("{tasks:#?}\n{files:#?}")
    };
    assert_eq!(resumed(&three), Some(format!("sess-{one}-1")), "{}", runs());
    assert_eq!(resumed(&four), Some(format!("sess-{two}-1")), "{}", runs());
    client.call("shutdown", json!({})).await.ok();
}

// A message that arrives while hostd still starts: the services the last hostd left running are being stopped, and recovery runs
// only after that. The task it makes is this hostd's own, so recovery must not take it for one a restart interrupted: it ran
// twice, the second time in a new session.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_arrives_before_recovery_runs_once() {
    use super::attachments::{daemon_with_telegram_chats, fake_telegram, wait_for};
    use crate::crew::devenv::TEST_ATLAS;
    let _lock = lock_agent_bin().await;
    let tmp = tempfile::tempdir().unwrap();
    let (dir, work, fake) = (
        tmp.path().join("hostd"),
        tmp.path().join("work"),
        tmp.path().join("fake"),
    );
    std::fs::create_dir_all(&work).unwrap();
    std::fs::create_dir_all(&fake).unwrap();
    let engine = fake_claude(&fake);
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(Some((
        "claude".into(),
        engine.to_string_lossy().into_owned(),
    )));
    // `atlas down` of the services left behind lasts until the test says so.
    let (stopping, stopped) = (fake.join("stopping"), fake.join("stopped"));
    let atlas = fake_agent(
        &fake,
        "atlas",
        &format!(
            "touch '{}'\nwhile [ ! -f '{}' ]; do sleep 0.05; done",
            stopping.display(),
            stopped.display()
        ),
    );
    TEST_ATLAS.set(Some(atlas.to_string_lossy().into_owned()));

    let first = daemon(&dir).await;
    let id = first
        .call(
            "crewmate_create",
            json!({"name": "Pat", "role": "r", "agent": "claude", "mode": "ask",
                   "engine": {"kind": "claude"}, "workdir": work}),
        )
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    first.call("shutdown", json!({})).await.ok();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let record = dir.join("crew").join(&id).join("devenv/task-old.json");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(
        &record,
        json!({"crewmate_id": id, "task_id": "task-old", "work": work, "services": ["redis"],
               "gate": null, "offset": 100, "used": true, "gate_run": null})
        .to_string(),
    )
    .unwrap();

    // The turn lasts until recovery has run.
    let hold = fake.join("hold");
    std::fs::write(&hold, "").unwrap();
    let message =
        json!([{"update_id": 1, "message": {"message_id": 1, "chat": {"id": 42}, "text": "one"}}]);
    let (base, _paths, _sent) = fake_telegram(message, vec![], 0).await;
    let client = daemon_with_telegram_chats(&dir, &base, "en", &[42]).await;
    let hub = hub_of(&dir).await;
    let store = CrewStore::new(&dir);
    wait_for("the services being stopped", || {
        stopping.exists().then_some(())
    })
    .await;
    let task = wait_for("the task of the message", || {
        store.read_tasks(&id, usize::MAX).pop().map(|t| t.id)
    })
    .await;
    // Long enough for a turn to start, were one allowed to.
    for _ in 0..20 {
        if fake.join(format!("started-{task}")).exists() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    std::fs::write(&stopped, "").unwrap();
    wait_for("the end of the stop", || (!record.exists()).then_some(())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    std::fs::remove_file(&hold).unwrap();

    wait_for("the task done and nothing running", || {
        let done = store.task(&id, &task)?.state == crate::crew::store::TaskState::Done;
        (done && hub.crew.runners.running_tasks(&id).is_empty()).then_some(())
    })
    .await;
    let runs = std::fs::read_to_string(fake.join(format!("n-{task}"))).unwrap();
    assert_eq!(runs.trim(), "1", "the engine ran the task more than once");
    assert_eq!(store.task(&id, &task).unwrap().restarts, 0);
    client.call("shutdown", json!({})).await.ok();
    TEST_ATLAS.set(None);
    crate::crew::engine::TEST_ENGINE_PROGRAM.set(None);
}
