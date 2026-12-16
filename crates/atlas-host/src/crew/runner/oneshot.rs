//! One question to an engine's CLI, one answer: no tools, no session, a cheap model. The reply summarizer (`summary`)
//! and the recruiting conversation (`crew::recruit`) both ask this way.

use std::collections::BTreeMap;
use std::time::Duration;

#[cfg(test)]
use super::testing::TEST_SUMMARIZER_BIN;
use crate::crew::engine::launch::{self, Cmd};
use crate::crew::engine::{Exec, TurnCancel};

/// The model a one-shot uses when nothing names one.
pub(crate) fn cheap_model(engine_kind: &str) -> &'static str {
    match engine_kind {
        "claude" => "claude-haiku-4-5",
        // omp's own `smol` role, which its settings point at a model it has: a model name of ours is in no catalog but
        // the one it was written for, and every summary of any other omp ended in `Model "..." not found` (#1060).
        _ => "pi/smol",
    }
}

/// Why a one-shot gave no answer.
#[derive(Debug, PartialEq)]
pub(crate) enum Failed {
    /// No way to ask this engine this way (only `claude` and `omp` are driven).
    Unsupported,
    /// It could not answer: it did not start, took too long, exited with an error.
    Error(String),
}

/// Who is asked, with what, and where it runs.
pub(crate) struct OneShot<'a> {
    pub engine_kind: &'a str,
    pub model: &'a str,
    pub agent_env: &'a BTreeMap<String, String>,
    /// Where omp's overlay file goes (the crewmate's directory, or any directory hostd may write).
    pub crewmate_dir: &'a std::path::Path,
    pub exec: &'a Exec,
    pub work_dir: &'a str,
}

impl OneShot<'_> {
    /// The engine's answer to `prompt` (omp's assistant text, claude's stdout), untrimmed. Dropping the call at
    /// `timeout` ends the process tree (the turn executor's guards).
    pub(crate) async fn ask(&self, prompt: &str, timeout: Duration) -> Result<String, Failed> {
        let engine_kind = self.engine_kind;
        // Copied out first: the lock guard must not live across the await below.
        #[cfg(test)]
        let program = TEST_SUMMARIZER_BIN.lock().clone();
        #[cfg(not(test))]
        let program: Option<String> = None;
        let program = program.as_deref().unwrap_or(engine_kind);

        let mut cmd = match engine_kind {
            "omp" => {
                let mut c = Cmd::new(program, self.work_dir);
                // A one-shot: no tools, LSP, extensions, skills, rules or context files to load, no session to keep, no
                // title to ask a model for, and no thinking (a rewrite took 19 to 31 s with it on). `--mode json` makes
                // stdout events: the answer is the assistant's text in them, so nothing the CLI says on stderr
                // ("Working...") reaches it, also where the helper merges the two (#1060).
                c.args(
                    [
                        "-p",
                        prompt,
                        "--mode",
                        "json",
                        "--model",
                        self.model,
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
                .args(crate::crew::engine::omp::overlay_args(self.crewmate_dir));
                c
            }
            "claude" => {
                let mut c = Cmd::new(program, self.work_dir);
                c.args(
                    [
                        "-p",
                        prompt,
                        "--model",
                        self.model,
                        "--output-format",
                        "text",
                    ]
                    .map(String::from),
                );
                c
            }
            _ => return Err(Failed::Unsupported),
        };
        cmd.envs(self.agent_env);
        let out = match tokio::time::timeout(
            timeout,
            launch::output(self.exec, cmd, &TurnCancel::new(), engine_kind),
        )
        .await
        {
            Ok(Ok(out)) => out,
            Ok(Err(e)) => return Err(Failed::Error(e)),
            Err(_) => {
                return Err(Failed::Error(format!(
                    "{engine_kind} took over {}s",
                    timeout.as_secs()
                )));
            }
        };
        if !out.success() {
            let said = out.error_text().trim();
            return Err(Failed::Error(format!(
                "{engine_kind} exited with {}{}{said}",
                out.code.map_or("a signal".to_string(), |c| c.to_string()),
                if said.is_empty() { "" } else { ": " },
            )));
        }
        Ok(match engine_kind {
            "omp" => crate::crew::engine::omp::print_reply(&out.stdout).unwrap_or_default(),
            _ => out.stdout,
        })
    }
}
