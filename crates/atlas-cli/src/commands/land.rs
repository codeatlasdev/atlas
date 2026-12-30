//! `atlas land`: the thin caller of `atlas_work::land`. A person reads lines, a program reads `--json`.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use atlas_i18n::t;
use atlas_work::check::{Queue, Status as CheckStatus};
use atlas_work::land::{self, Change, Event, Report, Request, Status};
use clap::Args;

use super::AtlasCommand;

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
                print_list(&queue);
            }
            if !queue.ok {
                std::process::exit(1);
            }
            return Ok(());
        }
        let json = self.json;
        let say = move |text: String| {
            if json {
                eprintln!("{text}");
            } else {
                println!("{text}");
            }
        };
        let on_event = move |e: Event| say(describe(&e));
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
        if json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            summary(&report);
        }
        if !report.ok {
            std::process::exit(1);
        }
        Ok(())
    }
}

fn describe(e: &Event) -> String {
    match e {
        Event::Waiting { holder } => t!("cmd_land_waiting", holder = *holder),
        Event::Merging { branch, base } => t!("cmd_land_merging", branch = *branch, base = *base),
        Event::Checking { branch } => t!("cmd_land_checking", branch = *branch),
        Event::Checked(o) => match o.status {
            CheckStatus::Passed | CheckStatus::Resumed | CheckStatus::Planned => {
                t!("cmd_land_check_passed", id = o.id.as_str())
            }
            _ => {
                let mut text = t!(
                    "cmd_land_check_failed",
                    id = o.id.as_str(),
                    log = o.log.as_deref().unwrap_or_default()
                );
                if let Some(known) = &o.known {
                    text.push('\n');
                    text.push_str(&super::check::known(known));
                }
                if let Some(tail) = &o.tail {
                    text.push('\n');
                    text.push_str(tail);
                }
                text
            }
        },
        Event::AwaitingChecks { branch, names } => t!(
            "cmd_land_awaiting",
            branch = *branch,
            names = names.join(", ")
        ),
        Event::Restarting { branch, why } => {
            t!("cmd_land_restarting", branch = *branch, why = *why)
        }
    }
}

fn line(c: &Change) -> String {
    let branch = c.branch.as_str();
    let mut text = match c.status {
        Status::Landed => t!("cmd_land_landed", branch = branch),
        Status::AlreadyLanded => t!("cmd_land_already", branch = branch),
        Status::Ready => t!("cmd_land_ready", branch = branch),
        Status::Planned => t!(
            "cmd_land_planned",
            branch = branch,
            plan = c.message.as_deref().unwrap_or_default()
        ),
        Status::Stopped => t!(
            "cmd_land_stopped",
            branch = branch,
            reason = c.message.as_deref().unwrap_or_default()
        ),
    };
    if !c.edits_checks.is_empty() {
        text.push('\n');
        text.push_str(&t!(
            "cmd_land_edits_checks",
            files = c.edits_checks.join(", ")
        ));
    }
    match c.code {
        Some("land.no_grant") => {
            text.push('\n');
            text.push_str(&t!("cmd_land_no_grant"));
        }
        Some("land.edits_checks") => {
            text.push('\n');
            text.push_str(&t!("cmd_land_checks_held"));
        }
        _ => {}
    }
    for f in &c.flaky {
        text.push('\n');
        text.push_str(&t!(
            "cmd_land_flaky",
            id = f.id.as_str(),
            failed = f.failed_log.as_str(),
            passed = f.passed_log.as_str()
        ));
    }
    if let Some(next) = &c.next {
        text.push('\n');
        text.push_str(&t!("cmd_land_next", command = next.as_str()));
    }
    text
}

fn summary(r: &Report) {
    if r.changes.is_empty() {
        // Refused before any change was looked at.
        println!(
            "{}",
            t!(
                "cmd_land_refused",
                reason = r.message.as_deref().unwrap_or_default()
            )
        );
        if let Some(next) = &r.next {
            println!("{}", t!("cmd_land_next", command = next.as_str()));
        }
    }
    r.changes.iter().for_each(|c| println!("{}", line(c)));
}

fn print_list(q: &land::Listing) {
    if let Some(message) = &q.message {
        println!("{}", t!("cmd_land_refused", reason = message.as_str()));
        return;
    }
    if let Some(holder) = &q.holder {
        println!("{}", t!("cmd_land_holder", holder = holder.as_str()));
    }
    if q.waiting.is_empty() {
        println!("{}", t!("cmd_land_nothing"));
    }
    for w in &q.waiting {
        let why = match w.why {
            "conflict" => t!("cmd_land_why_conflict", files = w.files.join(", ")),
            "dirty" => t!("cmd_land_why_dirty"),
            "draft" => t!("cmd_land_why_draft"),
            "behind" => t!("cmd_land_why_behind", count = w.behind),
            "proven" => t!("cmd_land_why_proven"),
            _ => t!("cmd_land_why_unproven"),
        };
        let pr = w.pr.map_or_else(String::new, |n| format!(" #{n}"));
        println!("{}{pr}: {why}", w.branch);
    }
}
