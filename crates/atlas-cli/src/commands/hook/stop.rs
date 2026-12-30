//! The stop gate and the failed-service notice: read what the harness sent, ask `atlas_work::stop`, answer in the
//! harness's words. A failure here lets the agent stop.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use atlas_work::check::Queue;
use atlas_work::stop::{self, Answer, Turn};
use serde_json::{Value, json};

use super::Harness;

/// What the light checks of one stop may take in all. The registered hook timeout is above it.
pub const BUDGET: Duration = Duration::from_secs(20);

fn text<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key)?.as_str().filter(|s| !s.is_empty())
}

/// The session starts: the tree of now is what a later stop compares with.
pub(super) fn begin(input: &Value, cwd: &Path) {
    if let Some(session) = text(input, "session_id") {
        let _ = catch_unwind(AssertUnwindSafe(|| stop::begin(cwd, session)));
    }
}

/// `Stop` (Claude Code, Codex) and `session_stop` (omp). Codex and Claude Code take `decision: block` to continue;
/// `systemMessage` is said without continuing.
pub(super) fn answer(harness: Harness, input: &Value, cwd: &Path) -> Option<String> {
    let session = text(input, "session_id")?;
    // omp names its session file apart; the others give the transcript.
    let transcript = text(
        input,
        if harness == Harness::Omp {
            "session_file"
        } else {
            "transcript_path"
        },
    )
    .map(PathBuf::from);
    let answer = catch_unwind(AssertUnwindSafe(|| {
        stop::stop(Turn {
            cwd,
            session,
            continued: input.get("stop_hook_active") == Some(&Value::Bool(true)),
            transcript: transcript.as_deref(),
            until: Instant::now() + BUDGET,
            queue: Queue::machine(),
        })
    }))
    .ok()?;
    match answer {
        Answer::Silent => None,
        Answer::SendBack(reason) => Some(json!({ "decision": "block", "reason": reason })),
        Answer::Notice(line) => Some(json!({ "systemMessage": line })),
    }
    .map(|v| v.to_string())
}

/// After a tool: a service of `atlas dev` that failed since the last word about it. Read from the status file alone.
pub(super) fn service_notice(harness: Harness, input: &Value, cwd: &Path) -> Option<String> {
    let root = atlas_config::find_root(cwd)?;
    let snapshot = atlas_tui::status::live_snapshot(&root).ok()?;
    let failed: Vec<&str> = snapshot
        .services
        .iter()
        .filter(|s| s.state == "failed" && !s.off)
        .map(|s| s.name.as_str())
        .collect();
    let session = text(input, "session_id")?;
    let notice = stop::service_notice(&atlas_tui::runtime::log_dir(&root), session, &failed)?;
    Some(
        match harness {
            Harness::Omp => json!({ "additionalContext": notice }),
            _ => json!({
                "hookSpecificOutput": {
                    "hookEventName": "PostToolUse",
                    "additionalContext": notice,
                }
            }),
        }
        .to_string(),
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::commands::hook::{Event, respond};

    const CHECKS: &str = "affected:\n  checks:\n    - { id: lint, run: 'test ! -f broken || { echo broken is here; exit 1; }', match: ['**'] }\n";

    fn git(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@codeatlas.com.br"])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn repo() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("atlas.yaml"), CHECKS).unwrap();
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["add", "-A"]);
        git(&root, &["commit", "-qm", "base"]);
        (tmp, root)
    }

    /// A payload as the harness sends it (`testdata/stop/`), with this repository's paths.
    fn payload(fixture: &str, root: &Path, transcript: &Path) -> Value {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../testdata/stop")
            .join(fixture);
        let text = std::fs::read_to_string(file)
            .unwrap()
            .replace("{cwd}", &root.to_string_lossy())
            .replace("{transcript}", &transcript.to_string_lossy());
        serde_json::from_str(&text).unwrap()
    }

    fn hook(harness: Harness, event: Event, input: &Value) -> Option<Value> {
        respond(harness, event, &input.to_string()).map(|s| serde_json::from_str(&s).unwrap())
    }

    #[test]
    fn each_harness_payload_is_sent_back_on_a_failure_and_let_go_when_it_passes() {
        for (harness, fixture) in [
            (Harness::ClaudeCode, "claude-stop.json"),
            (Harness::Codex, "codex-stop.json"),
            (Harness::Omp, "omp-session-stop.json"),
        ] {
            let (tmp, root) = repo();
            let transcript = tmp.path().join("transcript.jsonl");
            let mut input = payload(fixture, &root, &transcript);
            hook(harness, Event::SessionStart, &input);
            assert_eq!(
                hook(harness, Event::Stop, &input),
                None,
                "{fixture}: no edit"
            );

            std::fs::write(root.join("broken"), "1").unwrap();
            let out = hook(harness, Event::Stop, &input).expect(fixture);
            assert_eq!(out["decision"], "block", "{fixture}");
            let reason = out["reason"].as_str().unwrap();
            assert!(reason.contains("broken is here"), "{reason}");

            std::fs::write(
                &transcript,
                serde_json::json!({ "content": reason }).to_string(),
            )
            .unwrap();
            input["stop_hook_active"] = Value::Bool(true);
            std::fs::write(root.join("more"), "1").unwrap();
            let again = hook(harness, Event::Stop, &input).expect(fixture);
            assert!(
                again["reason"].as_str().unwrap().contains("round 2 of 2"),
                "{again}"
            );
            std::fs::remove_file(root.join("broken")).unwrap();
            assert_eq!(
                hook(harness, Event::Stop, &input),
                None,
                "{fixture}: passes"
            );
        }
    }

    #[test]
    fn a_failed_service_is_one_line_at_the_next_tool_result() {
        let (tmp, root) = repo();
        let logs = root.join(".logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("api.log"), "Error: boom\n").unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        // Our own pid is alive, so the status file counts as a live run.
        std::fs::write(
            logs.join(".tui-status.json"),
            serde_json::json!({"pid": std::process::id(), "updated_at": now, "services": {"api": {"state": "failed"}}})
                .to_string(),
        )
        .unwrap();
        let input = payload("claude-post-tool-use.json", &root, &tmp.path().join("t"));
        let out = hook(Harness::ClaudeCode, Event::PostToolUse, &input).unwrap();
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PostToolUse");
        assert!(
            out["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .unwrap()
                .contains("Last error: Error: boom")
        );
        assert_eq!(hook(Harness::ClaudeCode, Event::PostToolUse, &input), None);
    }
}
