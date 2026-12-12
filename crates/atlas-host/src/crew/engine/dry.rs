//! The engine of a dry run (R11, #708): a turn answered from a recorded stream, with no process.
//!
//! A [`Replay`] is what an engine's CLI printed for one turn. [`Exec::dry_run`](super::Exec::dry_run) hands it to
//! the engine's own module through the same two calls a live turn makes ([`launch::output_lines`](super::launch)
//! and [`launch::rpc`](super::launch)): the module's parser reads the recorded lines exactly as it reads a live
//! process's, so its tool calls reach the runner's tool sink and its usage and reply are parsed by the same code. Every
//! other way to start a process through an [`Exec`](super::Exec) (the gate, a probe, a one-shot summary) is refused
//! there: a dry run never starts one.

use std::collections::BTreeMap;

use serde_json::Value;

use super::LineSink;
use super::launch::{Cmd, Output};

/// Which engine module parses a recorded stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Body {
    /// `claude -p --output-format stream-json --verbose`.
    Claude,
    /// `codex exec --json`.
    Codex,
    /// `opencode run --format json`.
    Opencode,
    /// `omp --mode rpc`.
    Omp,
}

impl Body {
    pub fn name(self) -> &'static str {
        match self {
            Body::Claude => "claude-stream",
            Body::Codex => "codex-exec",
            Body::Opencode => "opencode-json",
            Body::Omp => "omp-rpc",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "claude-stream" => Body::Claude,
            "codex-exec" => Body::Codex,
            "opencode-json" => Body::Opencode,
            "omp-rpc" => Body::Omp,
            _ => return None,
        })
    }

    /// The engine kind whose module parses this body.
    pub fn kind(self) -> &'static str {
        match self {
            Body::Claude => "claude",
            Body::Codex => "codex",
            Body::Opencode => "opencode",
            Body::Omp => "omp",
        }
    }
}

/// One recorded turn.
#[derive(Debug, Clone)]
pub struct Replay {
    pub body: Body,
    /// What the engine printed, one event per line.
    pub stdout: String,
    /// Side files the engine's reply travels in, by name (`last_message`: codex's `--output-last-message`).
    pub files: BTreeMap<String, String>,
}

impl Replay {
    /// The process's end, played: `on_line` hears every line of the stream and the output keeps the lines it keeps (as a
    /// live run does), the files a CLI would have written are written where its arguments name them, and the exit is a
    /// success.
    pub(super) fn play(&self, cmd: &Cmd, on_line: Option<&mut LineSink<'_>>) -> Output {
        let stdout = match on_line {
            Some(f) => {
                let mut kept = String::with_capacity(self.stdout.len());
                for line in self.stdout.lines().filter(|l| f(l)) {
                    kept.push_str(line);
                    kept.push('\n');
                }
                kept
            }
            None => self.stdout.clone(),
        };
        if self.body == Body::Codex
            && let Some(at) = cmd.args.iter().position(|a| a == "--output-last-message")
            && let Some(path) = cmd.args.get(at + 1)
            && let Some(text) = self.last_message()
        {
            // tree-access: the path is the scratch hub's own (a dry run's crewmate directory), never a crewmate's tree
            let _ = std::fs::write(path, text);
        }
        Output {
            code: Some(0),
            stdout,
            stderr: String::new(),
            oom: None,
        }
    }

    /// The reply codex writes to its `--output-last-message` file: the recorded file, else the last agent message of
    /// the stream.
    fn last_message(&self) -> Option<String> {
        if let Some(t) = self.files.get("last_message") {
            return Some(t.clone());
        }
        self.stdout
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["type"] == "item.completed" && v["item"]["type"] == "agent_message")
            .filter_map(|v| v["item"]["text"].as_str().map(str::to_string))
            .next_back()
    }
}
