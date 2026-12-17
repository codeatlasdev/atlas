//! How a turn that FAILS ends, for claude and codex: through the real engine module, fed what the real CLI printed.
//!
//! Fixtures (`testdata/`): `claude-error-*.jsonl` are claude 2.1.340 `-p --output-format stream-json --verbose` runs against
//! a stand-in Anthropic API (`ANTHROPIC_BASE_URL`, a dummy key) that answers every request with one HTTP error (401, 400
//! with a credit-balance body, 429, 529), or with no API at all (`not-logged-in`: an empty `CLAUDE_CONFIG_DIR`;
//! `model-not-found`: `--model not-a-real-model-xyz`; `bad-resume`: `--resume` of a session that does not exist).
//! `codex-error-*.jsonl` are codex-cli 0.177.1 `exec --json` against a stand-in model endpoint answering 401, a 429
//! `usage_limit_reached` body and a 500, the text in them codex's own wording of each. The hand-made fixture is marked.

use std::collections::BTreeMap;

use super::super::codes;
use super::super::{
    Exec, TEST_ENGINE_PROGRAM, ToolEvent, TurnCancel, TurnCtx, run_turn, split_code,
};
use crate::crew::store::{CrewmateSession, EngineConfig};

const CLAUDE_AUTH: &str = include_str!("../testdata/claude-error-auth.jsonl");
const CLAUDE_BILLING: &str = include_str!("../testdata/claude-error-billing.jsonl");
const CLAUDE_RATE: &str = include_str!("../testdata/claude-error-ratelimit.jsonl");
const CLAUDE_OVERLOADED: &str = include_str!("../testdata/claude-error-overloaded.jsonl");
const CLAUDE_NO_MODEL: &str = include_str!("../testdata/claude-error-model-not-found.jsonl");
const CLAUDE_LOGGED_OUT: &str = include_str!("../testdata/claude-error-not-logged-in.jsonl");
const CLAUDE_BAD_RESUME: &str = include_str!("../testdata/claude-error-bad-resume.jsonl");
const CODEX_UNAUTH: &str = include_str!("../testdata/codex-error-unauth.jsonl");
const CODEX_USAGE: &str = include_str!("../testdata/codex-error-usage.jsonl");
const CODEX_SERVER: &str = include_str!("../testdata/codex-error-server.jsonl");
const CODEX_BAD_RESUME: &str = include_str!("../testdata/codex-error-bad-resume.txt");

/// [INFERENCE] Not recorded: the `system/api_retry` of a run waiting for a plan's usage limit to reset (Claude Code
/// 2.1.348+ with `CLAUDE_CODE_RETRY_WATCHDOG`), built from the documented fields (code.claude.com/docs/en/headless,
/// "Handle API retries"); the installed claude is 2.1.340, which does not print `usage_limit`.
const CLAUDE_USAGE_WAIT: &str = concat!(
    r#"{"type":"system","subtype":"init","session_id":"s-limit","mcp_servers":[],"model":"claude-opus-5-5"}"#,
    "\n",
    r#"{"type":"system","subtype":"api_retry","attempt":1,"max_retries":10,"retry_delay_ms":60000,"error_status":429,"error":"rate_limit","usage_limit":{"resets_at":1797416400,"rate_limit_type":"five_hour"},"session_id":"s-limit","uuid":"u1"}"#,
    "\n",
    r#"{"type":"result","subtype":"success","is_error":true,"api_error_status":429,"terminal_reason":"api_error","result":"You've hit your session limit · resets 2pm","session_id":"s-limit"}"#,
    "\n",
);

struct Outcome {
    result: Result<super::super::TurnResult, String>,
    /// `note: …` and `retry: why attempt/max in <ms> resets=<unix|->` as the sink heard them.
    events: Vec<String>,
}

/// Run one turn of `kind` whose CLI prints `stream`, then `then` (`exit 1`, `sleep 600`), with `session` to resume.
async fn turn(kind: &str, stream: &str, then: &str, session: CrewmateSession) -> Outcome {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("stream");
    std::fs::write(&file, stream).unwrap();
    let bin = tmp.path().join(format!("fake-{kind}"));
    std::fs::write(
        &bin,
        format!("#!/bin/sh\ncat \"{}\"\n{then}\n", file.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _lock = crate::crew::runner::TEST_BIN_LOCK
        .get_or_init(|| tokio::sync::Mutex::new(()))
        .lock()
        .await;
    TEST_ENGINE_PROGRAM.set(Some((kind.into(), bin.to_string_lossy().into_owned())));
    let events = parking_lot::Mutex::new(Vec::<String>::new());
    let sink = |ev: ToolEvent<'_>| match ev {
        ToolEvent::Note(n) => events.lock().push(format!("note: {n}")),
        ToolEvent::Retrying {
            why,
            attempt,
            max,
            delay_ms,
            resets_at,
        } => events.lock().push(format!(
            "retry: {why} {attempt}/{max} in {delay_ms} resets={}",
            resets_at.map_or("-".into(), |r| r.to_string())
        )),
        _ => {}
    };
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let engine = EngineConfig {
        kind: kind.into(),
        provider: None,
        base_url: None,
        model: None,
        settings: Default::default(),
    };
    let result = run_turn(TurnCtx {
        engine: &engine,
        session,
        prompt: "go",
        crewmate_dir: &tmp.path().join("crewmate"),
        crewmate_id: "c1",
        hook_port: 4711,
        hook_token: "t",
        pane_key: "crew:c1:t1",
        gate_nonce: "",
        extra_env: &BTreeMap::new(),
        work_dir: work.to_str().unwrap(),
        tools: Some(&sink),
        text: None,
        cancel: &TurnCancel::new(),
        exec: &Exec::local(),
        mcp: &[],
        health: None,
        agui_dir: None,
        standing: "",
    })
    .await;
    TEST_ENGINE_PROGRAM.set(None);
    Outcome {
        result,
        events: events.into_inner(),
    }
}

fn failed(o: &Outcome) -> (Option<&'static str>, &str) {
    split_code(o.result.as_ref().err().expect("the turn must fail"))
}

fn resuming() -> CrewmateSession {
    CrewmateSession {
        session_id: Some("11111111-1111-4111-8111-111111111111".into()),
        session_file: None,
        created_at: 1,
        fork: false,
    }
}

fn first_lines(stream: &str, n: usize) -> String {
    stream.lines().take(n).map(|l| format!("{l}\n")).collect()
}

// Before: a claude turn that failed on its sign-in waited out every retry (up to ten, each longer than the last), then
// reported "claude: agent error: Invalid API key" with no code. The first `api_retry` of an authentication error is the
// answer: the process here prints it and then hangs for 600 s, so the turn only ends if hostd ends it at once.
#[tokio::test]
async fn claude_ends_at_the_first_retry_of_an_authentication_error_and_does_not_wait_it_out() {
    let stream = first_lines(CLAUDE_AUTH, 2);
    assert!(
        stream.contains("api_retry"),
        "the fixture's second line is the first retry"
    );
    let o = turn("claude", &stream, "sleep 600", CrewmateSession::default()).await;
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::NEEDS_SIGNIN), "{msg}");
    assert!(msg.starts_with("claude:"), "{msg}");
}

// The retries' own line names no provider text, so the error says what the line did: the status and what to do.
#[tokio::test]
async fn claude_authentication_failure_names_the_status_and_what_to_do() {
    let o = turn("claude", CLAUDE_AUTH, "exit 1", CrewmateSession::default()).await;
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::NEEDS_SIGNIN));
    assert!(msg.contains("HTTP 401") && msg.contains("sign in"), "{msg}");
}

#[tokio::test]
async fn claude_with_no_credentials_needs_a_sign_in() {
    let o = turn(
        "claude",
        CLAUDE_LOGGED_OUT,
        "exit 1",
        CrewmateSession::default(),
    )
    .await;
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::NEEDS_SIGNIN), "{msg}");
    assert!(msg.contains("Not logged in"), "{msg}");
}

#[tokio::test]
async fn claude_credit_balance_is_a_billing_failure() {
    let o = turn(
        "claude",
        CLAUDE_BILLING,
        "exit 1",
        CrewmateSession::default(),
    )
    .await;
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::BILLING), "{msg}");
    assert!(msg.contains("Credit balance"), "{msg}");
}

#[tokio::test]
async fn claude_unknown_model_says_the_model_is_unavailable() {
    let o = turn(
        "claude",
        CLAUDE_NO_MODEL,
        "exit 1",
        CrewmateSession::default(),
    )
    .await;
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::MODEL_UNAVAILABLE), "{msg}");
    assert!(msg.contains("not-a-real-model-xyz"), "{msg}");
}

#[tokio::test]
async fn claude_rate_limit_is_told_as_retries_and_ends_as_rate_limited() {
    let o = turn("claude", CLAUDE_RATE, "exit 1", CrewmateSession::default()).await;
    assert_eq!(
        o.events,
        [
            "retry: rate_limit 1/2 in 1135 resets=-",
            "retry: rate_limit 2/2 in 1188 resets=-"
        ]
    );
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::RATE_LIMITED), "{msg}");
}

#[tokio::test]
async fn claude_overload_is_told_as_retries_and_ends_as_a_provider_error() {
    let o = turn(
        "claude",
        CLAUDE_OVERLOADED,
        "exit 1",
        CrewmateSession::default(),
    )
    .await;
    assert_eq!(o.events.len(), 2, "{:?}", o.events);
    assert!(
        o.events[0].starts_with("retry: overloaded 1/2"),
        "{:?}",
        o.events
    );
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::PROVIDER_ERROR), "{msg}");
    assert!(msg.contains("529"), "{msg}");
}

// [INFERENCE] fixture (see `CLAUDE_USAGE_WAIT`): a run waiting for a plan limit says when it resets, and ends as a usage limit.
#[tokio::test]
async fn claude_waiting_for_a_usage_limit_says_when_it_resets() {
    let o = turn(
        "claude",
        CLAUDE_USAGE_WAIT,
        "exit 1",
        CrewmateSession::default(),
    )
    .await;
    assert_eq!(
        o.events,
        ["retry: usage_limit 1/10 in 60000 resets=1797416400"]
    );
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::USAGE_LIMIT), "{msg}");
    assert!(msg.contains("session limit"), "{msg}");
}

#[tokio::test]
async fn claude_cannot_find_the_session_it_was_asked_to_resume() {
    let o = turn("claude", CLAUDE_BAD_RESUME, "exit 1", resuming()).await;
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::SESSION_LOST), "{msg}");
    assert!(msg.contains("No conversation found"), "{msg}");
}

// Before: `codex: exited 1: <the whole JSONL>`. The error is the `turn.failed` event's message, with its code.
#[tokio::test]
async fn codex_failures_are_read_from_the_stream_not_from_the_exit_code() {
    for (stream, code, words) in [
        (CODEX_UNAUTH, codes::NEEDS_SIGNIN, "401 Unauthorized"),
        (CODEX_USAGE, codes::USAGE_LIMIT, "hit your usage limit"),
        (CODEX_SERVER, codes::PROVIDER_ERROR, "high demand"),
    ] {
        let o = turn("codex", stream, "exit 1", CrewmateSession::default()).await;
        let (got, msg) = failed(&o);
        assert_eq!(got, Some(code), "{msg}");
        assert!(msg.contains(words), "{msg}");
        assert!(
            !msg.contains("thread.started") && !msg.contains("exited 1"),
            "no raw stream or exit code in {msg}"
        );
    }
}

#[tokio::test]
async fn codex_cannot_find_the_thread_it_was_asked_to_resume() {
    let o = turn("codex", CODEX_BAD_RESUME, "exit 1", resuming()).await;
    let (code, msg) = failed(&o);
    assert_eq!(code, Some(codes::SESSION_LOST), "{msg}");
}

// A codex that exits non-zero with nothing in its stream keeps the old, honest text.
#[tokio::test]
async fn codex_exit_with_no_event_keeps_the_exit_text() {
    let o = turn("codex", "boom\n", "exit 3", CrewmateSession::default()).await;
    let (code, msg) = failed(&o);
    assert_eq!(code, None);
    assert!(msg.contains("exited 3") && msg.contains("boom"), "{msg}");
}
