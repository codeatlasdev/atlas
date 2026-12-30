//! `atlas term resume-with` and `atlas term return` (#1569). Both speak to hostd itself, never through the
//! desktop app: they work with it closed. (`return`, not `restore`: hostd's `pty_restore` undoes a close.)

use anyhow::{Result, anyhow};
use atlas_host::{HostClient, paths};
use atlas_i18n::t;
use clap::Subcommand;
use serde_json::{Value, json};

#[derive(Debug, Clone, Subcommand)]
pub enum Back {
    /// Say how this terminal continues after a reboot, from a program inside it (`-- <command>`)
    ResumeWith {
        /// Drop the command instead
        #[arg(long, conflicts_with = "argv")]
        clear: bool,
        /// The command; it is stored, never run by itself
        #[arg(last = true, required_unless_present = "clear")]
        argv: Vec<String>,
    },
    /// Bring back the terminals a reboot or a crash lost; without PTY or --all, only say what would happen
    Return {
        pty: Vec<String>,
        /// Every lost terminal: a new shell for each, and the commands they registered run
        #[arg(long)]
        all: bool,
        /// Change nothing
        #[arg(long)]
        dry_run: bool,
    },
}

impl Back {
    pub(crate) async fn run(&self, json_out: bool) -> Result<()> {
        match self {
            Back::ResumeWith { argv, .. } => {
                resume_with(argv).await?;
                if json_out {
                    println!("{}", json!({}));
                }
                Ok(())
            }
            Back::Return { pty, all, dry_run } => bring_back(pty, *all, *dry_run, json_out).await,
        }
    }
}

/// Store the command that continues the terminal this process runs in; empty drops it.
pub(crate) async fn resume_with(argv: &[String]) -> Result<()> {
    let pty = std::env::var("ATLAS_PTY_ID")
        .ok()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| anyhow!(t!("cmd_hostd_resume_outside")))?;
    let c = HostClient::connect_dir(&paths::base(), "cli").await?;
    c.call("pty_resume_with", json!({"pty": pty, "argv": argv}))
        .await?;
    Ok(())
}

/// Bring back lost terminals (`ids`, or all of them), and run the commands they registered. With no ids and no
/// `all`, or with `dry_run`, only says what that would do.
async fn bring_back(ids: &[String], all: bool, dry_run: bool, json_out: bool) -> Result<()> {
    let dir = paths::base();
    let c = match HostClient::connect_dir(&dir, "cli").await {
        Ok(c) => c,
        // After a reboot nothing may be running yet.
        Err(_) => atlas_host::client::ensure_in(&dir, &std::env::current_exe()?, "cli").await?,
    };
    let list = c.call("pty_list", json!({})).await?;
    let lost: Vec<&Value> = list["ptys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| !p["returned"].is_null())
        .filter(|p| ids.is_empty() || ids.iter().any(|i| p["pty"] == i.as_str()))
        .collect();
    if let Some(missing) = ids
        .iter()
        .find(|i| !lost.iter().any(|p| p["pty"] == i.as_str()))
    {
        return Err(anyhow!(t!(
            "cmd_hostd_return_not_lost",
            pty = missing.as_str()
        )));
    }
    let dry_run = dry_run || (ids.is_empty() && !all);
    let mut done = Vec::new();
    let mut failed = false;
    for p in &lost {
        let pty = p["pty"].as_str().unwrap_or("");
        let back = &p["returned"];
        let mut row = json!({
            "pty": pty,
            "cwd": back["cwd"],
            "title": p["title"],
            "restored": back["restored"],
            "command": back["command"],
        });
        if !dry_run {
            let act = async || -> Result<()> {
                if back["restored"] != true {
                    c.call("pty_return", json!({"pty": pty})).await?;
                }
                if back["command"]["kind"] == "resume" {
                    c.call("pty_resume", json!({"pty": pty})).await?;
                } else {
                    c.call("pty_resume", json!({"pty": pty, "dismiss": true}))
                        .await?;
                }
                Ok(())
            };
            match act().await {
                Ok(()) => row["restored"] = json!(true),
                Err(e) => {
                    failed = true;
                    row["error"] = json!(e.to_string());
                }
            }
        }
        done.push(row);
    }
    if json_out {
        println!("{}", json!({"dry_run": dry_run, "terminals": done}));
    } else if done.is_empty() {
        println!("{}", t!("cmd_hostd_return_none"));
    } else {
        for row in &done {
            let line = row["command"]["line"].as_str().unwrap_or("");
            let what = match row["command"]["kind"].as_str() {
                Some("resume") => t!("cmd_hostd_return_resume", command = line),
                Some("typed") => t!("cmd_hostd_return_typed", command = line),
                _ => t!("cmd_hostd_return_shell"),
            };
            println!(
                "{}  {}  {what}",
                row["pty"].as_str().unwrap_or(""),
                row["cwd"].as_str().unwrap_or("")
            );
            if let Some(e) = row["error"].as_str() {
                eprintln!("  {e}");
            }
        }
    }
    if failed {
        std::process::exit(1);
    }
    Ok(())
}
