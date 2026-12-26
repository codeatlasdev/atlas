//! Recent non-session action runs, replayed to clients that attach later.

use std::collections::VecDeque;

use serde_json::{Value, json};

use crate::runtime::clock;

/// Action runs remembered for a newly attached client.
pub(in crate::runner) const ACTION_RUNS: usize = 10;
/// Output lines kept per remembered action run.
pub(in crate::runner) const ACTION_TAIL_LINES: usize = 500;
/// And the bytes they may hold: a line may be 16 KiB, which the line cap alone let grow to 8 MB per run.
const ACTION_TAIL_BYTES: usize = 1024 * 1024;

/// One execution of a non-session action, as replayed to new clients.
pub(super) struct ActionRun {
    pub(super) label: String,
    start: u64,
    /// `None` while running, else whether it exited 0.
    pub(super) done: Option<(u64, bool)>,
    tail: VecDeque<String>,
    bytes: usize,
    skipped: u64,
}

impl ActionRun {
    pub(super) fn new(label: &str) -> Self {
        Self {
            label: label.to_string(),
            start: clock::now_ms(),
            done: None,
            tail: VecDeque::new(),
            bytes: 0,
            skipped: 0,
        }
    }

    pub(super) fn push(&mut self, line: &str) {
        self.bytes += line.len();
        self.tail.push_back(line.to_string());
        // The newest line stays, however long.
        while self.tail.len() > 1
            && (self.tail.len() > ACTION_TAIL_LINES || self.bytes > ACTION_TAIL_BYTES)
        {
            if let Some(old) = self.tail.pop_front() {
                self.bytes -= old.len();
                self.skipped += 1;
            }
        }
    }

    pub(super) fn json(&self) -> Value {
        let (status, end) = match self.done {
            None => ("running", Value::Null),
            Some((t, true)) => ("ok", t.into()),
            Some((t, false)) => ("failed", t.into()),
        };
        json!({
            "label": self.label, "start": self.start, "end": end, "status": status,
            "lines": self.tail, "skipped": self.skipped,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tail was capped by lines only, so 500 lines of 16 KiB held 8 MB per run, 80 MB for the runs remembered.
    #[test]
    fn long_action_lines_are_bounded_by_bytes_and_the_newest_stay() {
        let mut run = ActionRun::new("Big");
        let body = "x".repeat(16 * 1024);
        for i in 0..400 {
            run.push(&format!("{i} {body}"));
        }
        let json = run.json();
        let lines = json["lines"].as_array().unwrap();
        let held: usize = lines.iter().map(|l| l.as_str().unwrap().len()).sum();
        assert!(held <= 1024 * 1024, "{held} bytes kept");
        assert!(lines.last().unwrap().as_str().unwrap().starts_with("399 "));
        assert_eq!(json["skipped"], 400 - lines.len());
    }
}
