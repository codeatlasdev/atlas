//! `atlas check`: the thin caller of `atlas_work::check`. A person reads lines, a program reads `--json`.

use anyhow::Result;
use atlas_i18n::t;
use atlas_work::check::{self, Outcome, Queue, Report, Request, Status};
use clap::Args;

use super::AtlasCommand;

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
        // A whole block per call: checks end on their own threads.
        let on_done = move |o: &Outcome| {
            let text = describe(o);
            if json {
                eprintln!("{text}");
            } else {
                println!("{text}");
            }
        };
        let report = check::check(&Request {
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
            on_done: &on_done,
        });
        if json {
            println!("{}", serde_json::to_string_pretty(&report)?);
        } else {
            summary(&report, self.dry_run);
        }
        if !report.ok {
            std::process::exit(1);
        }
        Ok(())
    }
}

fn time(seconds: f64) -> String {
    format!("{seconds:.1}s")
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

fn describe(o: &Outcome) -> String {
    let id = o.id.as_str();
    let mut text = match o.status {
        Status::Passed if o.code == Some("check.over_budget") => t!(
            "cmd_check_over_budget",
            id = id,
            time = time(o.seconds),
            budget = time(o.budget.unwrap_or_default() as f64)
        ),
        Status::Passed if o.waited >= 0.1 => t!(
            "cmd_check_passed_waited",
            id = id,
            time = time(o.seconds),
            waited = time(o.waited)
        ),
        Status::Passed => t!("cmd_check_passed", id = id, time = time(o.seconds)),
        Status::Resumed => {
            let by = o.proved_by.as_ref();
            t!(
                "cmd_check_resumed",
                id = id,
                by = by.map_or("", |b| b.by.as_str()),
                at = by.map_or("", |b| b.at.as_str())
            )
        }
        Status::Failed => t!(
            "cmd_check_failed",
            id = id,
            exit = o.exit.unwrap_or(1).to_string(),
            time = time(o.seconds)
        ),
        Status::CannotRun => t!(
            "cmd_check_cannot_run",
            id = id,
            reason = o.message.as_deref().unwrap_or_default()
        ),
        Status::Planned => return format!("{id}: {}", o.why.join(", ")),
    };
    for slow in &o.slowest {
        text.push_str(&format!("\n  {} {}", time(slow.seconds), slow.name));
    }
    if let Some(found) = &o.known {
        text.push('\n');
        text.push_str(&known(found));
    }
    if o.status == Status::Failed {
        if let Some(tail) = &o.tail {
            text.push('\n');
            text.push_str(tail);
        }
        text.push('\n');
        text.push_str(&t!("cmd_check_rerun", command = o.rerun.as_str()));
        if let Some(log) = &o.log {
            text.push('\n');
            text.push_str(&t!("cmd_check_log", path = log.as_str()));
        }
    }
    if let (Status::CannotRun, Some(setup)) = (o.status, &o.next) {
        text.push('\n');
        text.push_str(&t!("cmd_check_setup", command = setup.as_str()));
    }
    text
}

fn summary(r: &Report, dry_run: bool) {
    let message = r.message.as_deref().unwrap_or_default();
    match r.code {
        Some("check.not_declared") => {
            println!("{}", t!("cmd_check_not_declared"));
            print!("\n{}", r.example.as_deref().unwrap_or_default());
            return;
        }
        Some("check.tree_changed") => println!("{}", t!("cmd_check_tree_changed")),
        // What the check lines above already said.
        Some("check.failed" | "check.cannot_run") => {}
        Some(_) => println!("{}", t!("cmd_check_refused", reason = message)),
        None => {}
    }
    if let Some(detail) = &r.board_unread {
        println!("{}", t!("cmd_work_board_unread", detail = detail.as_str()));
    }
    if !r.ok {
        return;
    }
    if dry_run {
        r.checks.iter().for_each(|o| println!("{}", describe(o)));
    }
    if r.checks.is_empty() {
        println!("{}", t!("cmd_check_nothing"));
    }
    if r.proved {
        let tree = r.tree.as_deref().unwrap_or_default();
        println!(
            "{}",
            t!("cmd_check_proved", tree = tree.get(..8).unwrap_or(tree))
        );
    } else if !dry_run && !r.checks.is_empty() {
        println!("{}", t!("cmd_check_not_proved"));
    }
}
