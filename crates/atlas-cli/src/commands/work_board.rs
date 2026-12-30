//! `atlas work hold`, `release`, `claim` and `known`: the thin caller of `atlas_work::board`.

use std::path::Path;

use anyhow::Result;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use atlas_work::board::{self, By, Refused};
use atlas_work::worktrees::repo::Caller;
use clap::Subcommand;
use serde_json::{Value, json};

use super::{AtlasCommand, say};

/// Lines of claims and known failures that `status` shows without `--all`; a hold is always shown.
const SHOWN: usize = 3;

fn lasts(text: &str) -> Result<u64, String> {
    board::seconds(text).ok_or_else(|| "use a number and m, h or d, as in 90m, 2h or 1d".into())
}

#[derive(Debug, Subcommand)]
pub enum BoardCommands {
    /// Stop every landing of this repository, on every computer, until it ends or is released
    Hold {
        /// Why, for whoever is refused
        why: String,
        /// How long, as 90m, 2h or 1d; an agent holds 2h at most
        #[arg(long = "for", default_value = "2h", value_parser = lasts)]
        lasts: u64,
        #[arg(long)]
        json: bool,
    },
    /// Release your holds (a person: every hold), or a claim or known failure by its name
    Release {
        /// The claimed path or the known check or test
        what: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Say where you work: others see it in `status` and as they start, nothing is blocked
    Claim {
        /// Folders, files or globs
        #[arg(required = true)]
        paths: Vec<String>,
        /// What you are doing there
        #[arg(long)]
        why: Option<String>,
        /// How long, as 90m, 2h or 1d
        #[arg(long = "for", default_value = "1d", value_parser = lasts)]
        lasts: u64,
        #[arg(long)]
        json: bool,
    },
    /// Record a known failure of a check or test: `check` and `land` say so beside it, it still fails
    Known {
        /// A check id of `affected.checks`, or the name of a test
        check: String,
        why: String,
        #[arg(long)]
        issue: Option<u64>,
        /// How long, as 90m, 2h or 1d
        #[arg(long = "for", default_value = "30d", value_parser = lasts)]
        lasts: u64,
        #[arg(long)]
        json: bool,
    },
}

/// What was done, for a person and for a program.
struct Done {
    said: String,
    next: Option<(&'static str, String)>,
    json: Value,
}

impl BoardCommands {
    fn json(&self) -> bool {
        match *self {
            Self::Hold { json, .. }
            | Self::Release { json, .. }
            | Self::Claim { json, .. }
            | Self::Known { json, .. } => json,
        }
    }
}

impl AtlasCommand for BoardCommands {
    async fn run(self) -> Result<()> {
        let json = self.json();
        run(self, json)
    }
}

fn run(command: BoardCommands, json: bool) -> Result<()> {
    let cwd = std::env::current_dir()?;
    match apply(&cwd, command) {
        Ok(done) if json => println!("{}", serde_json::to_string_pretty(&done.json)?),
        Ok(done) => {
            let out = Out::stdout();
            println!("{}", out.line(Mark::Done, &done.said));
            if let Some((command, why)) = done.next {
                println!("{}", out.next(command, &why));
            }
        }
        Err(refused) => {
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "ok": false,
                        "code": refused.code,
                        "message": refused.message,
                        "next": refused.next,
                    }))?
                );
            } else {
                let out = Out::stderr();
                eprintln!("{}", out.line(Mark::Failed, &sentence(&refused)));
                if let Some(next) = &refused.next {
                    eprintln!("{}", out.next(&say::command(next), ""));
                }
            }
            std::process::exit(1);
        }
    }
    Ok(())
}

fn sentence(r: &Refused) -> String {
    // The core's message is `<what>: <what git said>`; the catalog says the first part.
    let detail = r
        .message
        .split_once(": ")
        .map_or(r.message.as_str(), |(_, said)| said);
    match r.code {
        "board.hold_too_long" => t!("cmd_work_board_hold_too_long"),
        "board.not_yours" => t!("cmd_work_board_not_yours"),
        "board.unreachable" => t!("cmd_work_board_unreachable", detail = detail),
        "board.refused" => t!("cmd_work_board_refused", detail = detail),
        _ => t!("cmd_work_board_failed", detail = detail),
    }
}

fn apply(cwd: &Path, command: BoardCommands) -> Result<Done, Box<Refused>> {
    let mut by = By::of(cwd, &Caller::from_env(|k| std::env::var(k).ok()));
    by.private = board::is_private(cwd);
    let until = |e: &board::Entry| board::date(e.until.unwrap_or_default());
    let one = |said, next, e: board::Entry| Done {
        said,
        next,
        json: json!({"ok": true, "entry": e}),
    };
    Ok(match command {
        BoardCommands::Hold { why, lasts, .. } => {
            let e = board::hold(cwd, &by, &why, lasts)?;
            let next = ("atlas work release", t!("cmd_work_board_release_next"));
            one(
                t!("cmd_work_board_hold_done", until = until(&e)),
                Some(next),
                e,
            )
        }
        BoardCommands::Claim {
            paths, why, lasts, ..
        } => {
            let paths: Vec<String> = paths.iter().map(|p| board::repo_path(cwd, p)).collect();
            let e = board::claim(cwd, &by, &paths, why.as_deref().unwrap_or_default(), lasts)?;
            let said = t!(
                "cmd_work_board_claim_done",
                paths = e.paths.join(", "),
                until = until(&e)
            );
            one(said, None, e)
        }
        BoardCommands::Known {
            check,
            why,
            issue,
            lasts,
            ..
        } => {
            let e = board::known(cwd, &by, &check, &why, issue, lasts)?;
            let said = t!(
                "cmd_work_board_known_done",
                check = check,
                until = until(&e)
            );
            one(said, None, e)
        }
        BoardCommands::Release { what, .. } => {
            // A claim is stored from the top of the repository, a known failure by its name.
            let mut gone = board::release(cwd, &by, what.as_deref())?;
            if gone.is_empty()
                && let Some(what) = &what
            {
                gone = board::release(cwd, &by, Some(&board::repo_path(cwd, what)))?;
            }
            let named: Vec<String> = gone
                .iter()
                .map(|e| match &e.check {
                    Some(check) => check.clone(),
                    None if e.paths.is_empty() => e.why.clone(),
                    None => e.paths.join(", "),
                })
                .collect();
            Done {
                said: if gone.is_empty() {
                    t!("cmd_work_board_nothing")
                } else {
                    t!("cmd_work_board_released", what = named.join("; "))
                },
                next: None,
                json: json!({"ok": true, "released": gone}),
            }
        }
    })
}

/// Who wrote an entry, in the reader's language. A public repository's board names no computer.
pub(super) fn who(by: &By) -> String {
    let (name, computer) = (by.name.as_str(), by.computer.as_str());
    match (by.agent, computer.is_empty()) {
        (true, false) => t!("cmd_work_board_who_agent", name = name, computer = computer),
        (false, false) => t!(
            "cmd_work_board_who_person",
            name = name,
            computer = computer
        ),
        (true, true) => t!("cmd_work_board_who_agent_of", name = name),
        (false, true) => name.to_string(),
    }
}

/// The lines of `status` for what is on the board: holds first, then claims and known failures, cut unless `every`.
pub fn lines(out: Out, entries: &[board::Entry], every: bool) -> Vec<String> {
    let mut entries: Vec<&board::Entry> = entries.iter().collect();
    entries.sort_by_key(|e| e.kind != board::HOLD);
    let holds = entries.iter().filter(|e| e.kind == board::HOLD).count();
    let mut said: Vec<String> = entries
        .iter()
        .filter_map(|e| {
            let until = board::date(e.until.unwrap_or_default());
            let (mark, text) = match e.kind.as_str() {
                board::HOLD => (
                    Mark::Failed,
                    t!(
                        "cmd_work_board_held",
                        until = until,
                        who = who(&e.by),
                        why = e.why.as_str()
                    ),
                ),
                board::CLAIM => (
                    Mark::Needs,
                    t!(
                        "cmd_work_board_claimed",
                        who = who(&e.by),
                        until = until,
                        paths = e.paths.join(", ")
                    ),
                ),
                board::KNOWN => (
                    Mark::Needs,
                    t!(
                        "cmd_work_board_known",
                        check = e.check.as_deref().unwrap_or_default(),
                        since = board::date(e.at),
                        why = e.why.as_str()
                    ),
                ),
                _ => return None,
            };
            Some(out.line(mark, &text))
        })
        .collect();
    let shown = holds + SHOWN;
    if !every && said.len() > shown {
        let hidden = said.len() - shown;
        said.truncate(shown);
        let more = out.dim(&t!("cmd_status_more_rows", n = hidden));
        said.push(format!(
            "    {more}   {}",
            out.accent("atlas work status --all")
        ));
    }
    said
}
