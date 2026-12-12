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
r=$(curl -s -X POST -H "x-atlas-hook-token: $ATLAS_HOOK_TOKEN" \
  -d "{\"pane_key\":\"$ATLAS_PANE_KEY\",\"turn\":\"$ATLAS_TURN_SECRET\",\"payload\":{\"tool_name\":\"$TOOL\",\"tool_input\":{\"command\":\"$cmd\"}}}" \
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
        assert_eq!(card["action"]["session"]["engine"], e.kind, "{card}");
        assert_eq!(card["action"]["session"]["id"], e.session, "{card}");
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

// An engine killed before it printed its session has nothing to continue: the task ends by name, it does not start a new
// conversation that never saw the call.
#[tokio::test(flavor = "multi_thread")]
async fn a_cut_turn_that_never_printed_its_session_ends_the_task_by_name() {
    for e in engines() {
        let rig = rig_for(&e, json!({"suspend_after_s": 0})).await;
        std::fs::create_dir_all(&rig.log).unwrap();
        std::fs::write(rig.log.join("nosession"), "").unwrap();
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
