//! `atlas work land`: the thin caller of `atlas_work::land`. A person reads lines, a program reads `--json`.

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Busy, Live, Mark, Out};
use atlas_work::check::{Queue, Status as CheckStatus};
use atlas_work::land::{self, Change, Event, Report, Request, Status};
use clap::Args;

use super::AtlasCommand;
use super::say;

/// How often GitHub and the turn are asked again, and how long GitHub's checks may take.
const POLL: Duration = Duration::from_secs(15);
const PATIENCE: Duration = Duration::from_secs(45 * 60);

#[derive(Debug, Args)]
pub struct LandArgs {
    /// Branches or pull request numbers, landed in order (default: the current branch)
    pub changes: Vec<String>,
    /// Say what would happen; change nothing
    #[arg(long)]
    pub dry_run: bool,
    /// What waits to land, and why
    #[arg(long, conflicts_with_all = ["changes", "dry_run"])]
    pub list: bool,
    /// Print one JSON document at the end; progress goes to stderr
    #[arg(long)]
    pub json: bool,
}

/// Where worktrees go, as the desktop and hostd decide it.
fn parent_of(cwd: &Path) -> std::path::PathBuf {
    let settings = std::fs::read_to_string(
        atlas_core::paths::atlas_home()
            .join("desktop")
            .join("settings.json"),
    )
    .ok()
    .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    .and_then(|v| v.as_object().cloned())
    .unwrap_or_default();
    // The main checkout names the folder, whichever worktree the caller stands in.
    let main = std::process::Command::new("git")
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .current_dir(cwd)
        .output()
        .ok()
        .map(|o| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
        .and_then(|common| common.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| cwd.to_path_buf());
    atlas_work::worktrees::local::parent_for(&settings, &main)
}

impl AtlasCommand for LandArgs {
    async fn run(self) -> Result<()> {
        let cwd = std::env::current_dir()?;
        if self.list {
            let queue = land::list(&cwd, &[]).await;
            if self.json {
                println!("{}", serde_json::to_string_pretty(&queue)?);
            } else {
                print!("{}", listing(Out::stdout(), &queue));
            }
            if !queue.ok {
                std::process::exit(1);
            }
            return Ok(());
        }
        let json = self.json;
        // Under `--json` the progress goes to stderr.
        let out = if json { Out::stderr() } else { Out::stdout() };
        // On a terminal the step is one living line; anywhere else each step is printed once.
        let live = Live::stderr().on();
        let now = Mutex::new((String::new(), None::<Busy>));
        let on_event = |e: Event| {
            let mut now = now.lock().unwrap_or_else(|e| e.into_inner());
            let text = match &e {
                Event::Checked(o) => match failed_check(out, o) {
                    Some(text) => text,
                    None => return,
                },
                _ => {
                    let step = step(&e);
                    if now.0 == step {
                        return;
                    }
                    now.0.clone_from(&step);
                    if live {
                        now.1 = None;
                        now.1 = Some(atlas_look::busy(step));
                        return;
                    }
                    out.said(Mark::Live, &step)
                }
            };
            // The living line goes before anything that stays.
            now.1 = None;
            now.0.clear();
            if json {
                eprintln!("{text}");
            } else {
                println!("{text}");
            }
        };
        let report = land::land(&Request {
            cwd: &cwd,
            changes: &self.changes,
            dry_run: self.dry_run,
            parent: parent_of(&cwd),
            caller: &std::env::vars_os()
                .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
                .collect(),
            env: &[],
            queue: Queue::machine(),
            poll: POLL,
            patience: PATIENCE,
            on_event: &on_event,
        });
        now.lock().unwrap_or_else(|e| e.into_inner()).1 = None;
        if json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            print!("{}", summary(Out::stdout(), &report));
        }
        if !report.ok {
            std::process::exit(1);
        }
        Ok(())
    }
}

/// What the landing is doing now.
fn step(e: &Event) -> String {
    match e {
        Event::Waiting { holder } => t!("cmd_land_waiting", holder = *holder),
        Event::Merging { branch, base } => t!("cmd_land_merging", branch = *branch, base = *base),
        Event::Checking { branch } => t!("cmd_land_checking", branch = *branch),
        Event::AwaitingChecks { branch, names } => t!(
            "cmd_land_awaiting",
            branch = *branch,
            names = names.join(", ")
        ),
        Event::Restarting { branch, why } => {
            t!("cmd_land_restarting", branch = *branch, why = *why)
        }
        // Said by `failed_check`, when it did not pass.
        Event::Checked(_) => String::new(),
    }
}

/// A check of the merged result that did not pass: its last lines and its log.
fn failed_check(out: Out, o: &atlas_work::check::Outcome) -> Option<String> {
    if matches!(
        o.status,
        CheckStatus::Passed | CheckStatus::Resumed | CheckStatus::Planned
    ) {
        return None;
    }
    let mut text = out.line(Mark::Failed, &out.strong(&o.id));
    let tail = o.tail.as_deref().unwrap_or_default();
    let lines = || tail.lines().filter(|l| !l.trim().is_empty());
    for line in lines().skip(lines().count().saturating_sub(12)) {
        text.push_str("\n    ");
        text.push_str(line);
    }
    if let Some(found) = &o.known {
        text.push_str(&format!("\n    {}", out.dim(&super::check::known(found))));
    }
    if let Some(log) = &o.log {
        let said = t!("cmd_check_log", path = say::path(log));
        text.push_str(&format!("\n    {}", out.dim(&said)));
    }
    Some(text)
}

/// What became of one change, in at most three lines: the verdict, what to know about it, what to type.
fn change(out: Out, c: &Change) -> String {
    let reason = c.message.as_deref().unwrap_or_default();
    let (mark, said) = match c.status {
        Status::Landed => (Mark::Done, t!("cmd_land_landed")),
        Status::AlreadyLanded => (Mark::Done, t!("cmd_land_already")),
        Status::Ready => (Mark::Done, t!("cmd_land_ready")),
        Status::Planned => (Mark::Off, reason.to_string()),
        Status::Stopped => (Mark::Failed, reason.to_string()),
    };
    let pr =
        c.pr.map_or_else(String::new, |n| format!("  {}", out.dim(&format!("#{n}"))));
    let mut text = out.said(mark, &format!("{}{pr}   {said}", out.strong(&c.branch)));
    let mut notes = Vec::new();
    if !c.edits_checks.is_empty() {
        notes.push(t!(
            "cmd_land_edits_checks",
            files = c.edits_checks.join(", ")
        ));
    }
    match c.code {
        Some("land.no_grant") => notes.push(t!("cmd_land_no_grant")),
        Some("land.edits_checks") => notes.push(t!("cmd_land_checks_held")),
        _ => {}
    }
    for f in &c.flaky {
        notes.push(t!(
            "cmd_land_flaky",
            id = f.id.as_str(),
            failed = say::path(&f.failed_log)
        ));
    }
    if !notes.is_empty() {
        text.push_str(&format!("\n    {}", out.dim(&notes.join(" · "))));
    }
    if let Some(next) = &c.next {
        text.push('\n');
        text.push_str(&out.next(&say::command(next), ""));
    }
    text
}

fn summary(out: Out, r: &Report) -> String {
    let mut lines: Vec<String> = r.changes.iter().map(|c| change(out, c)).collect();
    if r.changes.is_empty() {
        // Refused before any change was looked at.
        let reason = r.message.as_deref().unwrap_or_default();
        lines.push(out.said(Mark::Failed, reason));
        if let Some(next) = &r.next {
            lines.push(out.next(&say::command(next), ""));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

/// Who lands now, then what waits and why, and the command for the first that is ready.
fn listing(out: Out, q: &land::Listing) -> String {
    let mut lines = Vec::new();
    if let Some(message) = &q.message {
        lines.push(out.said(Mark::Failed, message));
        if let Some(next) = &q.next {
            lines.push(out.next(&say::command(next), ""));
        }
    } else {
        if let Some(holder) = &q.holder {
            lines.push(out.line(Mark::Live, &t!("cmd_land_holder", holder = holder.as_str())));
        }
        if q.waiting.is_empty() {
            lines.push(out.line(Mark::Done, &t!("cmd_land_nothing")));
        }
        let rows: Vec<[String; 2]> = q
            .waiting
            .iter()
            .map(|w| {
                let (mark, why) = match w.why {
                    "conflict" => (
                        Mark::Failed,
                        t!("cmd_land_why_conflict", files = w.files.join(", ")),
                    ),
                    "dirty" => (Mark::Needs, t!("cmd_land_why_dirty")),
                    "draft" => (Mark::Off, t!("cmd_land_why_draft")),
                    "behind" => (Mark::Off, t!("cmd_land_why_behind", count = w.behind)),
                    "proven" => (Mark::Done, t!("cmd_land_why_proven")),
                    _ => (Mark::Off, t!("cmd_land_why_unproven")),
                };
                let pr =
                    w.pr.map_or_else(String::new, |n| format!("  {}", out.dim(&format!("#{n}"))));
                let name = say::cut(&w.branch, out.width / 2);
                [format!("{} {name}{pr}", out.mark(mark)), out.dim(&why)]
            })
            .collect();
        lines.extend(out.columns(2, &rows));
        if let Some(w) = q.waiting.iter().find(|w| w.why == "proven") {
            let command = format!("atlas work land {}", atlas_core::heavy::sh_quote(&w.branch));
            lines.push(out.next(&command, ""));
        }
    }
    lines.push(String::new());
    lines.join("\n")
}
