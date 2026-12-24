//! `atlas report`: a private report to CodeAtlas, without a GitHub account. Nothing leaves before the person has
//! seen exactly what would (`--dry-run` shows the same thing). Core: `atlas_core::report`.
//!
//! Exit codes: 0 sent, already sent, dry run or cancelled at the question; 1 not sent (the report is kept as a
//! file) or the deletion did not get through; 2 usage.

use std::io::{IsTerminal, Write};
use std::path::Path;

use anyhow::{Result, anyhow, bail};
use atlas_core::outbound::{Outbound, Refusal, now};
use atlas_core::report::{self, Draft, Outcome, PARTS, Part, Report};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::json;

use super::AtlasCommand;

/// A crash older than this is not what the person is reporting now.
const RECENT_CRASH_S: u64 = 7 * 24 * 3600;

#[derive(Debug, Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct ReportArgs {
    #[command(subcommand)]
    command: Option<ReportCommand>,
    /// What happened, in one sentence
    #[arg(long, value_name = "TEXT")]
    note: Option<String>,
    /// Leave these parts out: error, environment, stack, app_log, stderr_log, host_log, activity
    #[arg(long, value_delimiter = ',', value_parser = PARTS, value_name = "PART")]
    without: Vec<String>,
    /// Show what would be sent and stop
    #[arg(long)]
    dry_run: bool,
    /// Send without asking (required when there is no terminal to ask on)
    #[arg(long)]
    yes: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Subcommand)]
enum ReportCommand {
    /// Delete a report this machine sent
    Delete {
        number: u64,
        /// Say what would be deleted and stop
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
}

/// `--dry-run --json`. A struct, so the report keeps the field order it is sent in.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DryRun<'a> {
    dry_run: bool,
    available: bool,
    report: &'a Report,
}

/// The last crash of this machine when it is recent, the environment and the log tails.
fn gather(home: &Path) -> Draft {
    let d = atlas_host::bundle::gather(
        home,
        &atlas_core::crash::crash_dir(),
        atlas_host::bundle::Versions::from_info("", Some(env!("CARGO_PKG_VERSION").into()), None),
        std::env::current_exe().ok(),
        &atlas_core::probe::Runtime::default(),
        Vec::new(),
    );
    let mut parts = vec![
        (
            "environment",
            atlas_host::bundle::machine_lines(&d).join("\n"),
        ),
        ("app_log", d.app_log),
        ("stderr_log", d.stderr_log),
        ("host_log", d.hostd_log),
    ];
    let crash = latest_crash(&atlas_core::crash::crash_dir());
    let mut draft = Draft {
        kind: "manual".into(),
        ..Default::default()
    };
    if let Some(c) = crash {
        draft.kind = "crash".into();
        draft.fingerprint = c.fingerprint;
        parts.push(("error", c.error));
        parts.push(("stack", c.stack));
    }
    draft.parts = parts
        .into_iter()
        .map(|(id, text)| Part {
            id: id.into(),
            text,
        })
        .collect();
    draft
}

struct Crash {
    fingerprint: Option<String>,
    error: String,
    stack: String,
}

/// The newest crash report of the last week. Its arguments are not read: they are not sent.
fn latest_crash(dir: &Path) -> Option<Crash> {
    let (at, path) = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let at = atlas_core::crash::report_time(e.file_name().to_str()?)?;
            Some((at, e.path()))
        })
        .max_by_key(|(at, _)| *at)?;
    if now().saturating_sub(at / 1000) > RECENT_CRASH_S {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let fingerprint = atlas_core::crash_fingerprint::of_report(&text, None);
    let field = |name: &str| {
        text.lines().find_map(|l| {
            let v = l.strip_prefix(name)?.strip_prefix(" = ")?;
            Some(v.trim_matches('"').to_string())
        })
    };
    let error = [field("msg").or_else(|| field("signal")), field("location")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n");
    let stack = text
        .split_once("backtrace = '''\n")
        .and_then(|(_, rest)| rest.split_once("\n'''"))
        .map(|(b, _)| b.to_string())
        .or_else(|| field("frames"))
        .unwrap_or_default();
    Some(Crash {
        fingerprint,
        error: if error.is_empty() {
            "crash".into()
        } else {
            error
        },
        stack,
    })
}

/// Everything the message holds, as text.
fn preview(r: &Report) -> String {
    let mut out = vec![
        t!("cmd_report_preview_head"),
        format!(
            "kind: {}  fingerprint: {}  atlas {} ({})  {} {}",
            r.kind, r.fingerprint, r.version, r.channel, r.os, r.arch
        ),
    ];
    if !r.note.is_empty() {
        out.push(format!("note: {}", r.note));
    }
    for p in &r.parts {
        out.push(format!("\n--- {} ---\n{}", p.id, p.text));
    }
    out.push(String::new());
    out.push(t!("cmd_report_preview_key"));
    out.join("\n")
}

fn why_text(why: &Refusal) -> String {
    match why {
        Refusal::Disabled => t!("cmd_report_why_disabled"),
        Refusal::Offline => t!("cmd_report_why_offline"),
        Refusal::Refused(status) => t!("cmd_report_why_refused", status = status.to_string()),
    }
}

impl AtlasCommand for ReportArgs {
    async fn run(self) -> Result<()> {
        let home = atlas_host::paths::base();
        if let Some(ReportCommand::Delete {
            number,
            dry_run,
            json,
        }) = self.command
        {
            return delete(&home, number, dry_run, json);
        }
        let mut draft = tokio::task::spawn_blocking({
            let home = home.clone();
            move || gather(&home)
        })
        .await?;
        draft.note = self.note.unwrap_or_default();
        draft.parts.retain(|p| !self.without.contains(&p.id));
        // Without a crash or a sentence there is nothing that says what went wrong.
        if draft.note.trim().is_empty() && !draft.parts.iter().any(|p| p.id == "error") {
            bail!(t!("cmd_report_note_needed"));
        }
        let report = report::build(&draft).map_err(|e| anyhow!(e))?;
        let out = Outbound::current();
        if self.dry_run {
            if self.json {
                let v = DryRun {
                    dry_run: true,
                    available: out.available(),
                    report: &report,
                };
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!("{}", preview(&report));
            }
            return Ok(());
        }
        if !self.yes {
            if self.json || !std::io::stdin().is_terminal() {
                eprintln!("{}", t!("cmd_report_yes_needed"));
                std::process::exit(2);
            }
            println!("{}", preview(&report));
            // i18n-ignore: the answer keys are fixed, the question is the message
            print!("{} [y/N] ", t!("cmd_report_ask"));
            std::io::stdout().flush()?;
            let mut answer = String::new();
            std::io::stdin().read_line(&mut answer)?;
            if !matches!(answer.trim(), "y" | "Y" | "s" | "S") {
                println!("{}", t!("cmd_report_cancelled"));
                return Ok(());
            }
        }
        let outcome = report::send(&home, &out, &report, now())?;
        let (value, text) = match &outcome {
            Outcome::Sent { number } => (
                json!({ "status": "sent", "number": number }),
                t!("cmd_report_sent", number = *number),
            ),
            Outcome::Already { number } => (
                json!({ "status": "already_sent", "number": number }),
                t!("cmd_report_already", number = *number),
            ),
            Outcome::NotSent { why, saved } => {
                let mut v = json!({ "status": "not_sent", "reason": why.code(), "file": saved });
                if let Refusal::Refused(status) = why {
                    v["httpStatus"] = json!(status);
                }
                let text = t!(
                    "cmd_report_not_sent",
                    why = why_text(why),
                    file = saved.display().to_string()
                );
                (v, text)
            }
        };
        if self.json {
            println!("{value}");
        } else {
            println!("{text}");
        }
        if matches!(outcome, Outcome::NotSent { .. }) {
            std::process::exit(1);
        }
        Ok(())
    }
}

fn delete(home: &Path, number: u64, dry_run: bool, as_json: bool) -> Result<()> {
    let known = report::ledger(home, now())
        .values()
        .any(|s| s.number == Some(number));
    if !known {
        bail!(t!("cmd_report_delete_unknown", number = number));
    }
    if dry_run {
        if as_json {
            println!("{}", json!({ "dryRun": true, "number": number }));
        } else {
            println!("{}", t!("cmd_report_delete_would", number = number));
        }
        return Ok(());
    }
    match report::delete(home, &Outbound::current(), number, now())? {
        Ok(_) => {
            if as_json {
                println!("{}", json!({ "status": "deleted", "number": number }));
            } else {
                println!("{}", t!("cmd_report_deleted", number = number));
            }
        }
        Err(why) => {
            if as_json {
                println!(
                    "{}",
                    json!({ "status": "not_deleted", "reason": why.code() })
                );
            } else {
                eprintln!("{}", t!("cmd_report_delete_failed", why = why_text(&why)));
            }
            std::process::exit(1);
        }
    }
    Ok(())
}
