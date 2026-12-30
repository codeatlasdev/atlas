//! `atlas work check`: the thin caller of `atlas_work::check`. A person reads lines, a program reads `--json`.

use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Live, Mark, Out};
use atlas_work::check::{self, Outcome, Queue, Report, Request, Status};
use clap::Args;

use super::AtlasCommand;
use super::say;

/// Running checks with a line of their own; the rest are counted.
const RUNNING_SHOWN: usize = 6;
/// The last lines of a failed check's output that matter.
const TAIL_SHOWN: usize = 12;

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Run every declared check, whatever changed
    #[arg(long)]
    pub all: bool,
    /// Commit or branch the change is measured from (default: origin/main, main or master)
    #[arg(long)]
    pub base: Option<String>,
    /// Run only these check ids (never proves the tree)
    #[arg(long, value_delimiter = ',')]
    pub only: Vec<String>,
    /// Repeat only what did not pass on this same tree
    #[arg(long)]
    pub resume: bool,
    /// Say which checks would run and why; run nothing
    #[arg(long)]
    pub dry_run: bool,
    /// Print one JSON document at the end; progress goes to stderr
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for CheckArgs {
    async fn run(self) -> Result<()> {
        let root = atlas_core::project_root::resolve(&std::env::current_dir()?);
        let json = self.json;
        // Under `--json` the progress goes to stderr, where the living lines are.
        let out = if json { Out::stderr() } else { Out::stdout() };
        let board = Mutex::new(Board {
            live: Live::stderr(),
            running: Vec::new(),
        });
        let on_start = |id: &str| {
            let mut board = lock(&board);
            board.running.push((id.to_string(), Instant::now()));
            board.draw();
        };
        // A whole block per call: checks end on their own threads.
        let on_done = |o: &Outcome| {
            let mut board = lock(&board);
            board.running.retain(|(id, _)| *id != o.id);
            if let Some(text) = describe(out, o, json) {
                board.live.clear();
                if json {
                    eprintln!("{text}");
                } else {
                    println!("{text}");
                }
            }
            board.draw();
        };
        let request = Request {
            root: &root,
            base: self.base.as_deref(),
            all: self.all,
            only: &self.only,
            resume: self.resume,
            dry_run: self.dry_run,
            // Not `CI`, which coding agents set in their shells.
            ci: std::env::var("GITHUB_ACTIONS").is_ok_and(|v| v == "true"),
            light_until: None,
            queue: Queue::machine(),
            on_start: &on_start,
            on_done: &on_done,
        };
        let report = std::thread::scope(|s| {
            let (stop, stopped) = mpsc::channel::<()>();
            // The seconds of the living lines go on while nothing starts or ends.
            s.spawn({
                let board = &board;
                move || {
                    while stopped.recv_timeout(Duration::from_secs(1))
                        == Err(mpsc::RecvTimeoutError::Timeout)
                    {
                        lock(board).draw();
                    }
                }
            });
            let report = check::check(&request);
            drop(stop);
            report
        });
        lock(&board).live.clear();
        if json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            print!("{}", summary(out, &report, &self));
        }
        if !report.ok {
            std::process::exit(1);
        }
        Ok(())
    }
}

/// What is running now, under what already ended.
struct Board {
    live: Live,
    running: Vec<(String, Instant)>,
}

impl Board {
    fn draw(&mut self) {
        if !self.live.on() {
            return;
        }
        let out = Out::stderr();
        let width = self
            .running
            .iter()
            .take(RUNNING_SHOWN)
            .map(|(id, _)| atlas_look::cells(id))
            .max()
            .unwrap_or(0);
        let mut lines: Vec<String> = self
            .running
            .iter()
            .take(RUNNING_SHOWN)
            .map(|(id, since)| {
                let age = out.dim(&format!("{} s", since.elapsed().as_secs()));
                format!("  {} {id:width$}   {age}", out.mark(Mark::Live))
            })
            .collect();
        if self.running.len() > RUNNING_SHOWN {
            let more = self.running.len() - RUNNING_SHOWN;
            lines.push(format!("    {}", out.dim(&format!("+{more}"))));
        }
        self.live.draw(&lines);
    }
}

fn lock(board: &Mutex<Board>) -> MutexGuard<'_, Board> {
    board.lock().unwrap_or_else(|e| e.into_inner())
}

/// `known since …`, beside a failure that is on the board of the repository.
pub(super) fn known(k: &check::Known) -> String {
    let issue = k.issue.map(|n| format!(" (#{n})")).unwrap_or_default();
    t!(
        "cmd_work_board_known_beside",
        since = k.since.as_str(),
        by = super::work_board::who(&k.by),
        why = format!("{}{issue}", k.why)
    )
}

/// What is said about a check as it ends: nothing for one that passed within its budget, unless `every`.
fn describe(out: Out, o: &Outcome, every: bool) -> Option<String> {
    let id = out.strong(&o.id);
    let dim = |text: String| out.dim(&text);
    let text = match o.status {
        Status::Passed if o.code == Some("check.over_budget") => {
            let budget = say::took(o.budget.unwrap_or_default() as f64);
            let said = t!(
                "cmd_check_over_budget",
                time = say::took(o.seconds),
                budget = budget
            );
            let mut text = out.line(Mark::Needs, &format!("{id}   {}", dim(said)));
            for slow in &o.slowest {
                text.push_str(&format!(
                    "\n    {}",
                    dim(format!("{}  {}", say::took(slow.seconds), slow.name))
                ));
            }
            text
        }
        Status::Passed => {
            if !every {
                return None;
            }
            out.line(Mark::Done, &format!("{id}   {}", dim(say::took(o.seconds))))
        }
        Status::Resumed => {
            if !every {
                return None;
            }
            out.line(
                Mark::Done,
                &format!("{id}   {}", dim(t!("cmd_check_resumed"))),
            )
        }
        Status::Failed => {
            let said = t!(
                "cmd_check_failed",
                exit = o.exit.unwrap_or(1).to_string(),
                time = say::took(o.seconds)
            );
            let mut text = out.line(Mark::Failed, &format!("{id}   {}", dim(said)));
            for line in tail(o.tail.as_deref().unwrap_or_default()) {
                text.push_str("\n    ");
                text.push_str(line);
            }
            if let Some(found) = &o.known {
                text.push_str(&format!("\n    {}", dim(known(found))));
            }
            if let Some(log) = &o.log {
                let said = t!("cmd_check_log", path = say::path(log));
                text.push_str(&format!("\n    {}", dim(said)));
            }
            text
        }
        Status::CannotRun => {
            let said = t!(
                "cmd_check_cannot_run",
                reason = o.message.as_deref().unwrap_or_default()
            );
            let mut text = out.said(Mark::Needs, &format!("{id}   {}", dim(said)));
            if let Some(setup) = &o.next {
                text.push('\n');
                text.push_str(&out.next(&say::command(setup), ""));
            }
            text
        }
        Status::Planned => out.line(Mark::Off, &format!("{id}   {}", dim(reached_by(&o.why)))),
    };
    Some(text)
}

/// Why a check would run, short: the first changed file that reaches it (each reason reads `glob ← file (+n more)`).
fn reached_by(why: &[String]) -> String {
    let first = why.first().map_or("", String::as_str);
    first
        .split_once(" ← ")
        .map_or(first, |(_, file)| file)
        .to_string()
}

/// The last lines that say something.
fn tail(text: &str) -> impl Iterator<Item = &str> {
    let lines = || text.lines().filter(|l| !l.trim().is_empty());
    lines().skip(lines().count().saturating_sub(TAIL_SHOWN))
}

/// The command that repeats only what did not pass, with the scope of this run.
fn resume(args: &CheckArgs) -> String {
    let mut command = String::from("atlas work check --resume");
    if let Some(base) = &args.base {
        command.push_str(&format!(" --base {}", atlas_core::heavy::sh_quote(base)));
    }
    if args.all {
        command.push_str(" --all");
    }
    command
}

/// The verdict of the run, after what was said as each check ended.
fn summary(out: Out, r: &Report, args: &CheckArgs) -> String {
    let message = r.message.as_deref().unwrap_or_default();
    let mut lines = Vec::new();
    let took = out.dim(&say::took(r.seconds));
    let next = |lines: &mut Vec<String>, command: &str| {
        lines.push(out.next(&say::command(command), ""));
    };
    match r.code {
        Some("check.not_declared") => {
            lines.push(out.line(Mark::Failed, &t!("cmd_check_not_declared")));
            lines.push(String::new());
            lines.push(r.example.clone().unwrap_or_default().trim_end().to_string());
        }
        Some("check.tree_changed") => {
            lines.push(out.said(Mark::Failed, &t!("cmd_check_tree_changed")));
            next(&mut lines, "atlas work check");
        }
        Some("check.failed" | "check.cannot_run") => {
            let not_passed = r
                .checks
                .iter()
                .filter(|c| matches!(c.status, Status::Failed | Status::CannotRun))
                .count();
            let said = t!(
                "cmd_check_summary_failed",
                n = not_passed,
                total = r.checks.len()
            );
            lines.push(out.line(Mark::Failed, &format!("{said}   {took}")));
            if r.code == Some("check.failed") {
                next(&mut lines, &resume(args));
            }
        }
        Some(_) => {
            lines.push(out.said(Mark::Failed, message));
            if let Some(command) = &r.next {
                next(&mut lines, command);
            }
        }
        None if args.dry_run => {
            lines.extend(r.checks.iter().filter_map(|o| describe(out, o, true)));
            if r.checks.is_empty() {
                lines.push(out.line(Mark::Done, &t!("cmd_check_nothing")));
            }
        }
        None if r.checks.is_empty() && !r.proved => {
            lines.push(out.line(Mark::Done, &t!("cmd_check_nothing")));
        }
        None => {
            let n = r.checks.len();
            let said = if r.proved {
                t!("cmd_check_proved", n = n)
            } else {
                t!("cmd_check_not_proved", n = n)
            };
            let mark = if r.proved { Mark::Done } else { Mark::Needs };
            lines.push(out.line(mark, &format!("{said}   {took}")));
        }
    }
    if let Some(detail) = &r.board_unread {
        let said = t!("cmd_work_board_unread", detail = detail.as_str());
        lines.push(out.line(Mark::Off, &out.dim(&said)));
    }
    lines.push(String::new());
    lines.join("\n")
}
