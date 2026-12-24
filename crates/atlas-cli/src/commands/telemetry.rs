//! `atlas telemetry status|show|on|off`: the optional weekly usage signal (`atlas_core::usage`). `show` prints the
//! exact message. Every subcommand takes `--json`; `on` and `off` are idempotent and take `--dry-run`.
//!
//! Exit codes: 0 done; 1 turned off but the server has not confirmed the deletion (tried again later).

use anyhow::Result;
use atlas_core::outbound::{Outbound, now};
use atlas_core::usage;
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::json;

use super::AtlasCommand;

#[derive(Debug, Args)]
pub struct TelemetryArgs {
    #[command(subcommand)]
    command: TelemetryCommand,
}

#[derive(Debug, Subcommand)]
enum TelemetryCommand {
    /// Whether the signal is on
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Print exactly what would be sent
    Show {
        #[arg(long)]
        json: bool,
    },
    /// Turn the weekly signal on
    On(Switch),
    /// Turn it off and delete what was sent
    Off(Switch),
}

#[derive(Debug, Args)]
struct Switch {
    /// Say what would change and stop
    #[arg(long)]
    dry_run: bool,
    #[arg(long)]
    json: bool,
}

/// Send this week's message, if the signal is on, without making the command wait for it.
pub fn send_in_background() {
    std::thread::spawn(|| {
        usage::send_if_due(&atlas_host::paths::base(), &Outbound::current(), now());
    });
}

impl AtlasCommand for TelemetryArgs {
    async fn run(self) -> Result<()> {
        let home = atlas_host::paths::base();
        let out = Outbound::current();
        match self.command {
            TelemetryCommand::Status { json } => {
                let s = usage::load(&home);
                if json {
                    let v = json!({
                        "enabled": s.enabled,
                        "available": out.available(),
                        "sent": s.last_week.is_some(),
                        "deletionPending": s.pending_delete.is_some(),
                    });
                    println!("{v}");
                } else {
                    println!(
                        "{}",
                        if s.enabled {
                            t!("cmd_report_usage_on")
                        } else {
                            t!("cmd_report_usage_off")
                        }
                    );
                    if !out.available() {
                        println!("{}", t!("cmd_report_usage_unavailable"));
                    }
                    if s.pending_delete.is_some() {
                        println!("{}", t!("cmd_report_usage_delete_pending"));
                    }
                }
            }
            TelemetryCommand::Show { json } => {
                let signal = usage::signal(&home, &usage::load(&home));
                if json {
                    // Byte for byte the message `send_if_due` sends.
                    println!("{}", serde_json::to_string(&signal)?);
                } else {
                    println!("{}", t!("cmd_report_usage_show_head"));
                    println!("{}", serde_json::to_string_pretty(&signal)?);
                }
            }
            TelemetryCommand::On(switch) => set(&home, &out, true, switch)?,
            TelemetryCommand::Off(switch) => set(&home, &out, false, switch)?,
        }
        Ok(())
    }
}

fn set(home: &std::path::Path, out: &Outbound, on: bool, switch: Switch) -> Result<()> {
    let before = usage::load(home);
    let changed = before.enabled != on;
    let pending = if switch.dry_run {
        false
    } else {
        usage::set(home, out, on)?.is_err()
    };
    if switch.json {
        let v = json!({
            "enabled": if switch.dry_run { before.enabled } else { on },
            "changed": changed && !switch.dry_run,
            "wouldChange": changed,
            "dryRun": switch.dry_run,
            "available": out.available(),
            "deletionPending": pending,
        });
        println!("{v}");
    } else {
        let text = match (switch.dry_run, on) {
            (true, true) => t!("cmd_report_usage_would_on"),
            (true, false) => t!("cmd_report_usage_would_off"),
            (false, true) => t!("cmd_report_usage_on"),
            (false, false) => t!("cmd_report_usage_off"),
        };
        println!("{text}");
        if on && !out.available() {
            println!("{}", t!("cmd_report_usage_unavailable"));
        }
        if pending {
            eprintln!("{}", t!("cmd_report_usage_delete_pending"));
        }
    }
    if pending {
        std::process::exit(1);
    }
    Ok(())
}
