//! Durable approvals (#1093) for the engines behind hostd's gate, codex (a `PreToolUse` hook) and opencode (a plugin): a held
//! call ends the run, nothing runs while it waits, and the engine's own `resume` continues the session after the answer.
//! Same shape as `durable_approvals`, with fakes that behave as the real engines do where it matters (measured, E3 and E4 of
//! `docs/architecture/crew-autonomous-organizations/durable-approvals.md`): the session id is the first thing printed, the
//! hook or plugin can only deny a call (the engine is not ended by it, so the fake sits there until hostd kills it), and
//! `resume` is `exec resume <id>` / `run --session <id>`. The real binaries run the same flow in `engine_gate_real`.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::durable_approvals::{Rig, Setup, alive, rig_setup};
use super::fixture::{hub_of, wait_task_state};

/// Shared by both fakes: the work they do once the engine's argv is read (`SID` is the session `resume` named, `last` the
/// prompt) and what the hook or plugin posts. `KIND` is the engine, `FIRST` and `EVENT` print the session and the end.
const BODY: &str = r#"mkdir -p "$LOG"
echo "$$|$SID|$(pwd)" >> "$LOG/runs"
echo "$last" > "$LOG/prompt-$(wc -l < "$LOG/runs" | tr -d ' ')"
# The engine's first event names its session (a turn that never prints it cannot be resumed).
[ -f "$LOG/nosession" ] || printf '%s\n' "$FIRST"
case "$last" in *"was denied"*) printf '%s\n' "$END"; exit 0;; esac
cmd="echo r15 >> README.md"
# The call the owner is asked about, and (`swap`) a different one the resumed engine makes instead.
if [ -f "$LOG/rm" ]; then
  touch a.txt
  [ -f "$LOG/swap" ] && touch b.txt
  cmd="rm a.txt"
  [ -n "$SID" ] && [ -f "$LOG/swap" ] && cmd="rm b.txt"
fi
# The hook and the plugin name the session the call is of (opencode's plugin gets it with every call, codex's hook too).
HSID='"session_id":"'${SID:-$FIRSTSID}'",'
[ -f "$LOG/nohooksession" ] && HSID=""
r=$(curl -s -X POST -H "x-atlas-hook-token: $ATLAS_HOOK_TOKEN" \
  -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"turn\":\"$ATLAS_TURN_SECRET\",\"payload\":{\"tool_name\":\"$TOOL\",${HSID}\"tool_input\":{\"command\":\"$cmd\"}}}" \
  "http://127.0.0.1:$ATLAS_HOOK_PORT/hook/$KIND/decision")
case "$r" in
  # The hook or plugin was told no; the engine is not ended by that, so it waits for the kill hostd owes it.
  *'"suspended":true'*) sleep 600;;
  *'"decision":"allow"'*) eval "$cmd"; printf '%s\n' "$END";;
  *) echo "unexpected: $r" >&2; exit 3;;
esac
"#;

/// `codex exec [resume <id>] --json --output-last-message <file> ... <prompt>`.
fn codex() -> String {
    format!(
        r#"LOG=LOGDIR
KIND=codex; TOOL=Bash
last=""; SID=""; prev=""; out=""
for a in "$@"; do
  [ "$prev" = resume ] && SID="$a"
  [ "$prev" = "--output-last-message" ] && out="$a"
  prev="$a"; last="$a"
done
FIRSTSID=th-1
FIRST='{{"type":"thread.started","thread_id":"'${{SID:-th-1}}'"}}'
END='{{"type":"turn.completed","usage":{{"input_tokens":3,"output_tokens":1}}}}'
{BODY}
[ -n "$out" ] && echo "codex done" > "$out"
"#
    )
}

/// `opencode run --format json --standalone [--session <id>] <prompt>`.
fn opencode() -> String {
    format!(
        r#"LOG=LOGDIR
KIND=opencode; TOOL=shell
last=""; SID=""; prev=""
for a in "$@"; do
  [ "$prev" = "--session" ] && SID="$a"
  prev="$a"; last="$a"
done
FIRSTSID=ses-1
FIRST='{{"type":"step_start","sessionID":"'${{SID:-ses-1}}'","part":{{"type":"step-start"}}}}'
END='{{"type":"text","sessionID":"'${{SID:-ses-1}}'","part":{{"text":"opencode done"}}}}'
{BODY}
"#
    )
}

struct Engine {
    kind: &'static str,
    /// The session the fake prints on a first run.
    session: &'static str,
    script: String,
}

fn engines() -> [Engine; 2] {
    [
        Engine {
            kind: "codex",
            session: "th-1",
            script: codex(),
        },
        Engine {
            kind: "opencode",
            session: "ses-1",
            script: opencode(),
        },
    ]
}

async fn rig_for(e: &Engine, approvals: Value) -> Rig {
    rig_setup(
        approvals,
        Setup {
            engine: e.kind,
            script: e.script.clone().into(),
            ..Setup::default()
        },
    )
    .await
}

/// The prompt the `n`th run of the fake was given.
fn prompt_of(rig: &Rig, n: usize) -> String {
    std::fs::read_to_string(rig.log.join(format!("prompt-{n}"))).unwrap_or_default()
}

// Acceptance of #1093: a call answered a day later resumes the task and no live process waits during the hold, for each engine.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_of_a_gated_engine_answered_a_day_later_resumes_its_session_and_nothing_runs_meanwhile()
 {
    for e in engines() {
        let rig = rig_for(&e, json!({"suspend_after_s": 0})).await;
        let started = Instant::now();
        let a = rig.send("TASK-A").await;
        let card = rig.suspended(&a, None).await;

        // Nothing waits: the engine was killed at once (it cannot end its own turn), not after the 10 s a claude is given.
        assert!(
            started.elapsed() < crate::crew::runner::suspend::GRACE,
            "{}: the turn was not ended at once",
            e.kind
        );
        let runs = rig.runs();
        assert_eq!(runs.len(), 1, "{}: {runs:?}", e.kind);
        assert!(
            !alive(&runs[0][0]),
            "{}: the engine is still running",
            e.kind
        );
        // The pin is hostd's own (a client never gets it): read where it resumes from.
        let stored = rig.stored(&a);
        assert_eq!(stored["action"]["session"]["engine"], e.kind, "{stored}");
        assert_eq!(stored["action"]["session"]["id"], e.session, "{stored}");
        assert!(card["action"].get("session").is_none(), "{card}");
        assert_eq!(rig.pending().await["suspended"], true, "{}", e.kind);

        // A day later the owner allows it: the same session continues, the call runs once, no restart is counted.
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
        assert_eq!(done["restarts"], Value::Null, "{}: {done}", e.kind);
        let runs = rig.runs();
        assert_eq!(runs.len(), 2, "{}: {runs:?}", e.kind);
        assert_eq!(
            runs[1][1], e.session,
            "{}: resumed the pin: {runs:?}",
            e.kind
        );
        let readme =
            std::fs::read_to_string(std::path::Path::new(&runs[1][2]).join("README.md")).unwrap();
        assert_eq!(readme.matches("r15").count(), 1, "{}: {readme}", e.kind);
        assert!(
            prompt_of(&rig, 2).contains("the owner allowed it"),
            "{}: {}",
            e.kind,
            prompt_of(&rig, 2)
        );
        let decided = rig.audit("approval_decision").await;
        let d = decided
            .iter()
            .find(|d| d["suspended"] == true)
            .unwrap_or_else(|| panic!("{}: the answer is audited: {decided:?}", e.kind));
        assert_eq!(d["decision"], "allow", "{d}");
        assert!(d["wait_ms"].as_u64().unwrap() >= 24 * 3600 * 1000, "{d}");
        assert_eq!(rig.audit("approval_suspended").await.len(), 1, "{}", e.kind);
        assert_eq!(rig.audit("approval_resumed").await.len(), 1, "{}", e.kind);
        assert_eq!(
            rig.audit("approval_ticket_used").await.len(),
            1,
            "{}",
            e.kind
        );
        rig.finish().await;
    }
}

// A deny resumes the session too: the call does not run and the agent is told it was denied.
#[tokio::test(flavor = "multi_thread")]
async fn a_denied_call_of_a_gated_engine_resumes_the_session_without_running_the_call() {
    for e in engines() {
        let rig = rig_for(&e, json!({"suspend_after_s": 0})).await;
        let a = rig.send("TASK-A").await;
        rig.suspended(&a, None).await;
        rig.answer(false).await;
        wait_task_state(
            &rig.client,
            &rig.crewmate,
            &a,
            "done",
            atlas_core::scaling::HANG,
        )
        .await;
        let runs = rig.runs();
        assert_eq!(runs.len(), 2, "{}: {runs:?}", e.kind);
        assert_eq!(runs[1][1], e.session, "{}: {runs:?}", e.kind);
        assert!(prompt_of(&rig, 2).contains("was denied"), "{}", e.kind);
        let readme =
            std::fs::read_to_string(std::path::Path::new(&runs[1][2]).join("README.md")).unwrap();
        assert!(
            !readme.contains("r15"),
            "{}: the denied call ran: {readme}",
            e.kind
        );
        rig.finish().await;
    }
}

// An engine killed before it printed its session, whose gate did not name it either, has nothing to continue: the task ends by
// name, it does not start a new conversation that never saw the call.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_turn_that_never_printed_its_session_ends_the_task_by_name() {
    for e in engines() {
        let rig = rig_for(&e, json!({"suspend_after_s": 0})).await;
        std::fs::create_dir_all(&rig.log).unwrap();
        std::fs::write(rig.log.join("nosession"), "").unwrap();
        std::fs::write(rig.log.join("nohooksession"), "").unwrap();
        let a = rig.send("TASK-A").await;
        let t = wait_task_state(
            &rig.client,
            &rig.crewmate,
            &a,
            "failed",
            Duration::from_secs(60),
        )
        .await;
        assert_eq!(
            t["error_code"], "crew.approval.session_gone",
            "{}: {t}",
            e.kind
        );
        assert_eq!(rig.runs().len(), 1, "{}: it was not run again", e.kind);
        rig.finish().await;
    }
}

// hostd can cut the turn at the hold before the engine's first event reached it (opencode prints it a moment after it starts the
// call, and on a loaded machine the plugin's request can come first: #1139). The session the gate names with the call is the one
// the call is of, so the run still parks and resumes it: the owner's answer is not lost.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_turn_whose_session_the_gate_named_is_parked_and_resumed() {
    for e in engines() {
        let rig = rig_for(&e, json!({"suspend_after_s": 0})).await;
        std::fs::create_dir_all(&rig.log).unwrap();
        std::fs::write(rig.log.join("nosession"), "").unwrap();
        let a = rig.send("TASK-A").await;
        rig.suspended(&a, None).await;
        let stored = rig.stored(&a);
        assert_eq!(stored["action"]["session"]["id"], e.session, "{stored}");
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
        assert_eq!(runs.len(), 2, "{}: {runs:?}", e.kind);
        assert_eq!(runs[1][1], e.session, "{}: {runs:?}", e.kind);
        rig.finish().await;
    }
}

/// What the held call and the call of the resumed turn did to `a.txt` and `b.txt` of the work tree the first run used.
fn exists(rig: &Rig, f: &str) -> bool {
    std::path::Path::new(&rig.runs()[0][2]).join(f).exists()
}

// The owner's answer is about the call that was shown (`rm a.txt`). An engine that resumes and makes another (`rm b.txt`) does
// not get it: the new call is held again, the answer is audited as unused, and neither file is removed. For the engines behind
// the gate the call is the one hostd's hook or plugin was asked about, whose fingerprint is what the tripwire compares.
#[tokio::test(flavor = "multi_thread")]
async fn the_answer_to_a_gated_engines_call_does_not_cover_a_different_call_after_the_resume() {
    for e in engines() {
        let rig = rig_for(&e, json!({"suspend_after_s": 0})).await;
        std::fs::create_dir_all(&rig.log).unwrap();
        std::fs::write(rig.log.join("rm"), "").unwrap();
        std::fs::write(rig.log.join("swap"), "").unwrap();
        let a = rig.send("TASK-A").await;
        let first = rig.suspended(&a, None).await;
        assert_eq!(
            first["action"]["tool_input"]["command"], "rm a.txt",
            "{first}"
        );
        let req = first["action"]["req"].as_str().unwrap().to_string();
        rig.answer(true).await;

        let second = rig.suspended(&a, Some(&req)).await;
        assert_eq!(
            second["action"]["tool_input"]["command"], "rm b.txt",
            "{}: the different call is a new question: {second}",
            e.kind
        );
        assert!(
            exists(&rig, "a.txt") && exists(&rig, "b.txt"),
            "{}: a call ran on the old answer",
            e.kind
        );
        assert_eq!(
            rig.audit("approval_ticket_used").await.len(),
            0,
            "{}",
            e.kind
        );
        let unused = rig.audit("approval_ticket_unused").await;
        assert_eq!(unused.len(), 1, "{}: {unused:?}", e.kind);
        assert_eq!(unused[0]["req"], req, "{}: {unused:?}", e.kind);
        rig.finish().await;
    }
}

// The same call after the resume uses the ticket, once, and runs: the answer is the one use of it.
#[tokio::test(flavor = "multi_thread")]
async fn the_answer_to_a_gated_engines_call_covers_the_same_call_once() {
    for e in engines() {
        let rig = rig_for(&e, json!({"suspend_after_s": 0})).await;
        std::fs::create_dir_all(&rig.log).unwrap();
        std::fs::write(rig.log.join("rm"), "").unwrap();
        let a = rig.send("TASK-A").await;
        rig.suspended(&a, None).await;
        rig.answer(true).await;
        wait_task_state(
            &rig.client,
            &rig.crewmate,
            &a,
            "done",
            atlas_core::scaling::HANG,
        )
        .await;
        assert!(
            !exists(&rig, "a.txt"),
            "{}: the allowed call did not run",
            e.kind
        );
        assert_eq!(
            rig.audit("approval_ticket_used").await.len(),
            1,
            "{}",
            e.kind
        );
        assert_eq!(
            rig.audit("approval_ticket_unused").await.len(),
            0,
            "{}",
            e.kind
        );
        assert_eq!(
            rig.audit("approval_suspended").await.len(),
            1,
            "{}: asked once",
            e.kind
        );
        rig.finish().await;
    }
}

// An isolated crewmate (its engine started by the spawn helper, in the sealed codex home / opencode config directory hostd
// renders) suspends and resumes the same way: the helper's session is ended at the hold, nothing runs meanwhile, and the
// resume goes through the helper with the pinned session.
#[tokio::test(flavor = "multi_thread")]
async fn an_isolated_crewmate_of_a_gated_engine_resumes_after_a_day() {
    use crate::crew::spawn::testing::rig;
    for e in engines() {
        let _bin_lock = super::fixture::lock_agent_bin().await;
        crate::crew::engine::set_test_engine_bin(None);
        let r = rig();
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("log");
        // The helper pins the engine's PATH to the rig's directory alone.
        let script = format!(
            "PATH=/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin:$PATH\n{}",
            e.script.replace("LOGDIR", &log.to_string_lossy())
        );
        r.engine(e.kind, &script);
        let hostd = tmp.path().join("hostd");
        let client = super::fixture::daemon_with(&hostd, Some(r.setup())).await;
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
                json!({"name": "Iso", "role": "r", "agent": e.kind, "approval": "ask",
                       "engine": {"kind": e.kind}}),
            )
            .await
            .unwrap();
        let id = v["id"].as_str().unwrap().to_string();
        let t = client
            .call(
                "crewmate_task",
                json!({"id": id, "prompt": "TASK-A", "source": "test"}),
            )
            .await
            .unwrap();
        let a = t["task"]["id"].as_str().unwrap().to_string();
        let started = std::time::Instant::now();
        let _card = loop {
            let t = super::slot_limits::task_of(&client, &id, &a).await;
            if t["state"] == "waiting_action" && t["action"]["kind"] == "approval" {
                break t;
            }
            assert!(
                started.elapsed() < atlas_core::scaling::HANG,
                "{}: the isolated task never suspended: {t}",
                e.kind
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let stored = crate::crew::store::CrewStore::new(&hostd)
            .task(&id, &a)
            .map(|t| serde_json::to_value(t).unwrap())
            .unwrap();
        assert_eq!(stored["action"]["session"]["id"], e.session, "{stored}");
        let runs: Vec<Vec<String>> = std::fs::read_to_string(log.join("runs"))
            .unwrap()
            .lines()
            .map(|l| l.split('|').map(str::to_string).collect())
            .collect();
        assert_eq!(runs.len(), 1, "{}: {runs:?}", e.kind);
        // The helper ends the session's group when the turn's future is dropped, without waiting for it: the engine is gone
        // within moments of the card, never later.
        for _ in 0..100 {
            if !alive(&runs[0][0]) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(
            !alive(&runs[0][0]),
            "{}: the engine is still running",
            e.kind
        );

        hub_of(&hostd).await.crew.approvals.skew_clock(24 * 3600);
        let st = client.call("agent_status_all", json!({})).await.unwrap();
        let p = st["pending_approvals"][0].clone();
        client
            .call(
                "agent_approve",
                json!({"pane": p["pane_key"], "req": p["req"], "allow": true,
                       "action_hash": p["action_hash"]}),
            )
            .await
            .unwrap();
        wait_task_state(&client, &id, &a, "done", atlas_core::scaling::HANG).await;
        let runs: Vec<String> = std::fs::read_to_string(log.join("runs"))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(runs.len(), 2, "{}: {runs:?}", e.kind);
        assert!(
            runs[1].split('|').nth(1) == Some(e.session),
            "{}: {runs:?}",
            e.kind
        );
        let work = std::path::PathBuf::from(r.setup().root)
            .join(
                crate::crew::spawn::validate::user_for(&id)
                    .unwrap()
                    .trim_start_matches("atlas-cm-"),
            )
            .join("work");
        let readme = std::fs::read_to_string(work.join("README.md")).unwrap_or_default();
        assert_eq!(readme.matches("r15").count(), 1, "{}: {readme}", e.kind);
        client.call("shutdown", json!({})).await.ok();
    }
}
