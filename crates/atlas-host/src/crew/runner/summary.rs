//! Short replies: a long reply is rewritten by a cheap model (`omp`/`claude` one-shot) into a few
//! lines, when the crew and the crewmate allow it. The full text stays on the task as `reply_full`.

use std::collections::BTreeMap;

use super::action::visible_reply;
#[cfg(test)]
use super::testing::TEST_SUMMARIZER_BIN;
use crate::crew::Crewmate;
use crate::crew::engine::launch::{self, Cmd};
use crate::crew::engine::{Exec, TurnCancel};
use crate::server::Hub;

fn default_cheap_model(engine_kind: &str) -> &'static str {
    match engine_kind {
        "claude" => "claude-haiku-4-5",
        // omp's own `smol` role, which its settings point at a model it has: a model name of ours is in no catalog but
        // the one it was written for, and every summary of any other omp ended in `Model "..." not found` (#1060).
        _ => "pi/smol",
    }
}

/// What the last summary of each engine came to, for `crew_settings_get` (`summarizer`): a summarizer that fails
/// (a model its engine does not have, a sign-in gone) used to show only as the full reply being sent, in a log line.
#[derive(Default)]
pub(crate) struct Health(parking_lot::Mutex<BTreeMap<String, Seen>>);

struct Seen {
    model: String,
    /// Why it failed; `None` when the engine answered.
    error: Option<String>,
    at: u64,
}

impl Health {
    fn record(&self, engine: &str, model: &str, error: Option<&str>) {
        let seen = Seen {
            model: model.to_string(),
            error: error.map(|e| e.chars().take(300).collect()),
            at: crate::crew::now_s(),
        };
        self.0.lock().insert(engine.to_string(), seen);
    }

    /// `{<engine>: {model, ok, error?, at}}`, the engines that summarized since hostd started.
    pub(crate) fn report(&self) -> serde_json::Value {
        let all = self.0.lock();
        let mut out = serde_json::Map::new();
        for (engine, s) in all.iter() {
            let mut one =
                serde_json::json!({"model": s.model, "ok": s.error.is_none(), "at": s.at});
            if let Some(e) = &s.error {
                one["error"] = serde_json::json!(e);
            }
            out.insert(engine.clone(), one);
        }
        serde_json::Value::Object(out)
    }
}

/// `Ok(summary)` when the engine rewrote `text` shorter, `Ok(None)` when it answered and the rewrite is no help (empty or
/// longer: the full reply is sent), `Err(why)` when it could not answer.
async fn summarize(
    text: &str,
    engine_kind: &str,
    model: &str,
    agent_env: &BTreeMap<String, String>,
    crewmate_dir: &std::path::Path,
    exec: &Exec,
    work_dir: &str,
) -> Result<Option<String>, String> {
    const TIMEOUT: tokio::time::Duration = tokio::time::Duration::from_secs(25);
    let system = "Same language as the reply. \
        Keep every file path, command, number, error and every question or decision asked of the user. \
        Say what was done, what changed, what is left, what the user must do. \
        No new facts, no preamble, no emojis. At most 6 short lines or bullets.";
    let prompt = format!("{system}\n\n---\n{text}");

    // Copied out first: the lock guard must not live across the await below.
    #[cfg(test)]
    let program = TEST_SUMMARIZER_BIN.lock().clone();
    #[cfg(not(test))]
    let program: Option<String> = None;
    let program = program.as_deref().unwrap_or(engine_kind);

    let mut cmd = match engine_kind {
        "omp" => {
            let mut c = Cmd::new(program, work_dir);
            // A one-shot rewrite: no tools, LSP, extensions, skills, rules or context files to load, no session to keep, no
            // title to ask a model for, and no thinking (a rewrite took 19 to 31 s with it on). `--mode json` makes stdout
            // events: the summary is the assistant's text in them, so nothing the CLI says on stderr ("Working...") reaches it,
            // also where the helper merges the two (#1060).
            c.args(
                [
                    "-p",
                    &prompt,
                    "--mode",
                    "json",
                    "--model",
                    model,
                    "--thinking",
                    "off",
                    "--no-session",
                    "--no-title",
                    "--no-tools",
                    "--no-lsp",
                    "--no-extensions",
                    "--no-skills",
                    "--no-rules",
                    "--no-context-files",
                ]
                .map(String::from),
            )
            .args(crate::crew::engine::omp::overlay_args(crewmate_dir));
            c
        }
        "claude" => {
            let mut c = Cmd::new(program, work_dir);
            c.args(["-p", &prompt, "--model", model, "--output-format", "text"].map(String::from));
            c
        }
        _ => return Ok(None),
    };
    cmd.envs(agent_env);
    // Dropping the call at the deadline ends the process tree (the turn executor's guards).
    let out = match tokio::time::timeout(
        TIMEOUT,
        launch::output(exec, cmd, &TurnCancel::new(), engine_kind),
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => return Err(e),
        Err(_) => {
            return Err(format!("{engine_kind} took over {}s", TIMEOUT.as_secs()));
        }
    };
    if !out.success() {
        let said = out.error_text().trim();
        return Err(format!(
            "{engine_kind} exited with {}{}{said}",
            out.code.map_or("a signal".to_string(), |c| c.to_string()),
            if said.is_empty() { "" } else { ": " },
        ));
    }
    let answer = match engine_kind {
        "omp" => crate::crew::engine::omp::print_reply(&out.stdout).unwrap_or_default(),
        _ => out.stdout,
    };
    Ok(shorter(&answer, text))
}

/// The summary when it is really shorter than `text`; otherwise `None` (the full reply is sent: a "summary" that is empty or
/// longer helps nobody).
fn shorter(answer: &str, text: &str) -> Option<String> {
    let summary = answer.trim();
    (!summary.is_empty() && summary.len() < text.len()).then(|| summary.to_string())
}

pub(super) async fn maybe_summarize(
    hub: &Hub,
    crewmate: &Crewmate,
    task_id: &str,
    outcome: Result<String, String>,
    agent_env: &BTreeMap<String, String>,
) -> (Result<String, String>, Option<String>, bool) {
    const THRESHOLD: usize = 600;
    let text = match &outcome {
        Ok(t) => t.clone(),
        Err(_) => return (outcome, None, false),
    };
    let visible = visible_reply(&text);
    if visible.len() <= THRESHOLD {
        return (outcome, None, false);
    }
    let crew = hub.crew.store.load_crew_settings();
    if !crew.short_replies {
        return (outcome, None, false);
    }
    if crewmate.short_replies == Some(false) {
        return (outcome, None, false);
    }
    let engine_kind = crewmate
        .engine
        .as_ref()
        .map(|e| e.kind.as_str())
        .unwrap_or(&crewmate.agent);
    let model = crew
        .short_replies_model
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_cheap_model(engine_kind));
    let ctx = super::isolation::Ctx::of(hub, &crewmate.id);
    let runtime = ctx.runtime_dir(hub, &crewmate.id);
    let summary = summarize(
        &visible,
        engine_kind,
        model,
        agent_env,
        &runtime,
        &ctx.exec(),
        &ctx.work_dir(hub, &crewmate.id, task_id),
    )
    .await;
    // Every failure is logged and kept for `crew_settings_get`: a silent fallback hid for days that every summary timed out.
    if let Err(e) = &summary {
        // i18n-ignore: log
        eprintln!("atlas crew: summary: {e}");
    }
    hub.crew.summaries.record(
        engine_kind,
        model,
        summary.as_ref().err().map(String::as_str),
    );
    match summary {
        Ok(Some(summary)) => (Ok(summary), Some(visible), true),
        _ => (outcome, None, false),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::testing::TEST_BIN_LOCK;
    use super::super::testing::set_test_summarizer_bin;
    use super::*;

    type Env = BTreeMap<String, String>;

    // Helper: write a shell script to a tempdir/bin/<name> and return its path.
    fn script(dir: &std::path::Path, name: &str, body: &str) -> String {
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_string_lossy().into_owned()
    }

    /// What `omp -p --mode json` prints for an answer: the CLI's stderr line (the helper merges it into stdout) and the
    /// events, of which only `agent_end` carries the answer.
    fn omp_answer(text: &str) -> String {
        format!(
            "printf 'Working...\\n'\nprintf '%s\\n' '{{\"type\":\"agent_start\"}}'\nprintf '%s\\n' '{{\"type\":\"agent_end\",\"messages\":[{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"q\"}}]}},{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}]}}'"
        )
    }

    // Runs `summarize` of `engine` on `fake` as the summarizer binary, locally.
    async fn run(engine: &str, fake: &str, text: &str) -> Result<Option<String>, String> {
        let _guard = TEST_BIN_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        set_test_summarizer_bin(Some(fake));
        let crewmate_dir = tempfile::tempdir().unwrap();
        let result = summarize(
            text,
            engine,
            "model",
            &Env::default(),
            crewmate_dir.path(),
            &Exec::local(),
            "/tmp",
        )
        .await;
        set_test_summarizer_bin(None);
        result
    }

    // summarize() fails, and says why, when the summarizer binary exits non-zero.
    #[tokio::test]
    async fn summarizer_failure_is_an_error_that_says_what_the_engine_printed() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            dir.path(),
            "fail-sum",
            "echo 'Model \"x\" not found'; exit 1",
        );
        let err = run("claude", &bin, "some long text").await.unwrap_err();
        assert!(
            err.contains("exited with 1") && err.contains("Model \"x\" not found"),
            "{err}"
        );
    }

    // summarize() returns nothing when the summarizer output is longer than the input.
    #[tokio::test]
    async fn summarizer_longer_output_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            dir.path(),
            "long-sum",
            "printf 'this is much longer than hi'",
        );
        assert_eq!(run("claude", &bin, "hi").await, Ok(None));
    }

    // summarize() passes rules + original text as the prompt argument of the binary.
    #[tokio::test]
    async fn summarizer_prompt_contains_rules_and_original() {
        let dir = tempfile::tempdir().unwrap();
        let out_file = dir.path().join("prompt.txt");
        let out_path = out_file.to_string_lossy().into_owned();
        let bin = script(
            dir.path(),
            "record-sum",
            &format!("printf '%s\\n' \"$@\" > {out_path}\nprintf 'ok'"),
        );
        let original = "A".repeat(700);
        assert_eq!(run("claude", &bin, &original).await, Ok(Some("ok".into())));
        let prompt = std::fs::read_to_string(&out_file).unwrap();
        assert!(
            prompt.contains("No new facts, no preamble, no emojis"),
            "prompt must contain the summarizer rules"
        );
        assert!(
            prompt.contains(&original),
            "prompt must contain the original text"
        );
    }

    // summarize() returns the summary for a successful binary and shorter output.
    #[tokio::test]
    async fn summarize_succeeds_with_shorter_output() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(dir.path(), "ok-sum", "printf 'short'");
        let long_text = "word ".repeat(200); // much longer than "short"
        assert_eq!(
            run("claude", &bin, &long_text).await,
            Ok(Some("short".into()))
        );
    }

    // Incident (#1060): the omp one-shot ran with thinking on, a session saved, a title asked for and a nonexistent model, and
    // its stderr ended in the summary. The flags it is started with, and that only the assistant's text is the summary.
    #[tokio::test]
    async fn the_omp_one_shot_runs_without_thinking_a_session_or_tools_and_keeps_stderr_out_of_the_summary()
     {
        let dir = tempfile::tempdir().unwrap();
        let args = dir.path().join("args.txt");
        let bin = script(
            dir.path(),
            "omp",
            &format!(
                "printf '%s\\n' \"$@\" > {}\n{}",
                args.display(),
                omp_answer("Done: 2 files.")
            ),
        );
        let long_text = "word ".repeat(200);
        assert_eq!(
            run("omp", &bin, &long_text).await,
            Ok(Some("Done: 2 files.".into()))
        );
        let args: Vec<String> = std::fs::read_to_string(&args)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        let after = |flag: &str| {
            let i = args
                .iter()
                .position(|a| a == flag)
                .unwrap_or_else(|| panic!("{flag} in {args:?}"));
            args[i + 1].clone()
        };
        assert_eq!(after("--thinking"), "off");
        assert_eq!(after("--mode"), "json");
        assert_eq!(after("--model"), "model");
        for flag in [
            "--no-session",
            "--no-title",
            "--no-tools",
            "--no-context-files",
        ] {
            assert!(args.iter().any(|a| a == flag), "{flag} in {args:?}");
        }
    }

    // The default model of an omp summary is its own `smol` role: one that is in every omp's catalog, unlike a model name of ours.
    #[test]
    fn the_default_omp_summarizer_is_the_engines_smol_role() {
        assert_eq!(default_cheap_model("omp"), "pi/smol");
        assert_eq!(default_cheap_model("claude"), "claude-haiku-4-5");
    }

    /// Runs the ignored test `name` of this module in a child of the test binary whose stdin is a pipe that never ends, like the
    /// stdin of hostd under a service manager or a terminal: what the test does must not wait for it. A test that reads the
    /// stdin it inherited would depend on what the runner's stdin is; this makes it the same everywhere.
    fn in_a_child_with_an_open_stdin(name: &str) {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                &format!("crew::runner::summary::tests::{name}"),
                "--exact",
                "--ignored",
                "--nocapture",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The write end stays open until the child is done: its stdin has no end.
        let _open = child.stdin.take();
        let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        let status = child.wait().unwrap();
        let (mut o, mut e) = (String::new(), String::new());
        out.read_to_string(&mut o).unwrap();
        err.read_to_string(&mut e).unwrap();
        assert!(status.success(), "{name} failed:\n{o}\n{e}");
    }

    // Incident (#1060): `omp -p` reads its stdin to the end before it answers. Started with the stdin hostd has (here an open
    // pipe: a terminal or a pipe never ends), the summary timed out at 25 s every time.
    #[test]
    fn a_summary_does_not_wait_for_the_stdin_of_hostd() {
        in_a_child_with_an_open_stdin("reads_stdin_to_the_end");
    }

    // The body of the test above, run in its child: a fake omp that reads stdin to the end before it answers.
    #[tokio::test]
    #[ignore = "run by a_summary_does_not_wait_for_the_stdin_of_hostd, with a stdin that never ends"]
    async fn reads_stdin_to_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            dir.path(),
            "omp",
            &format!("cat > /dev/null\n{}", omp_answer("short")),
        );
        let long_text = "word ".repeat(200);
        let started = std::time::Instant::now();
        assert_eq!(run("omp", &bin, &long_text).await, Ok(Some("short".into())));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    // The same on the REAL omp (the version `engines-real.yml` pins) with the model of the default summarizer: it answers
    // within the timeout though its stdin never ends, and its summary is the answer alone, not what it prints on stderr.
    // Skips where omp or `node` (the fake API) is absent; `engines-real.yml` treats a skip as a failure.
    #[test]
    fn the_real_omp_one_shot_answers_though_the_stdin_of_hostd_never_ends() {
        for bin in ["omp", "node"] {
            if !crate::crew::engine::tests::claude_settings_tests::installed(bin) {
                // i18n-ignore: test log
                eprintln!("SKIP: {bin} is not installed");
                return;
            }
        }
        in_a_child_with_an_open_stdin("real_omp_one_shot");
    }

    #[tokio::test]
    #[ignore = "run by the_real_omp_one_shot_answers_though_the_stdin_of_hostd_never_ends, with a stdin that never ends"]
    async fn real_omp_one_shot() {
        use crate::crew::engine::tests::claude_settings_tests::FakeApi;
        let tmp = tempfile::tempdir().unwrap();
        // Whatever the model is asked, it answers "done" (a request with no tools to call).
        let api = FakeApi::start(tmp.path(), &serde_json::json!([]));
        let (home, crewmate_dir, work) = (
            tmp.path().join("home"),
            tmp.path().join("crewmate"),
            tmp.path().join("work"),
        );
        for d in [&home, &crewmate_dir, &work] {
            std::fs::create_dir_all(d).unwrap();
        }
        let env = Env::from([
            ("HOME".to_string(), home.to_string_lossy().into_owned()),
            ("ANTHROPIC_API_KEY".into(), "sk-ant-not-a-real-key".into()),
            ("ANTHROPIC_BASE_URL".into(), api.url.clone()),
        ]);
        let long_text = "word ".repeat(200);
        let started = std::time::Instant::now();
        let result = summarize(
            &long_text,
            "omp",
            default_cheap_model("omp"),
            &env,
            &crewmate_dir,
            &Exec::local(),
            work.to_str().unwrap(),
        )
        .await;
        assert_eq!(
            result,
            Ok(Some("done".into())),
            "after {:?}",
            started.elapsed()
        );
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    // The same for a crewmate of its own Linux user: through the spawn helper stdin is a socket, whose end hostd closes, and the
    // engine's stderr is merged into stdout.
    #[tokio::test]
    async fn an_isolated_one_shot_that_reads_stdin_to_the_end_answers_and_its_stderr_stays_out_of_the_summary()
     {
        let rig = crate::crew::spawn::testing::rig();
        rig.engine("omp", &format!("cat > /dev/null\n{}", omp_answer("short")));
        let exec = Exec::isolated(rig.client.clone(), crate::crew::spawn::testing::USER.into());
        let crewmate_dir = tempfile::tempdir().unwrap();
        let long_text = "word ".repeat(200);
        let _guard = TEST_BIN_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        let result = summarize(
            &long_text,
            "omp",
            "model",
            &Env::default(),
            crewmate_dir.path(),
            &exec,
            rig.work().to_str().unwrap(),
        )
        .await;
        assert_eq!(result, Ok(Some("short".into())));
    }

    #[test]
    fn health_keeps_the_last_outcome_of_each_engine() {
        let h = Health::default();
        assert_eq!(h.report(), serde_json::json!({}));
        h.record("omp", "m", Some("omp exited with 1: Model \"m\" not found"));
        h.record("claude", "c", None);
        let r = h.report();
        assert_eq!(r["omp"]["ok"], false);
        assert_eq!(
            r["omp"]["error"],
            "omp exited with 1: Model \"m\" not found"
        );
        assert_eq!(r["claude"]["ok"], true);
        assert!(r["claude"].get("error").is_none(), "{r}");
        h.record("omp", "pi/smol", None);
        assert_eq!(h.report()["omp"]["ok"], true);
    }
}
