//! `atlas crew audit verify|export|key`: the tamper evidence of a crew server's audit (R14, #711).
//!
//! The work on a server is `atlas hostd --audit-tool` (one JSON request on stdin, the answer on stdout) run as the crew
//! user over ssh, over the files hostd uses, so it works with hostd stopped. Verifying a file is offline and needs no
//! server: `atlas crew audit verify --file report.atlas-audit --key <public key>`.
//!
//! This machine **pins** what it has seen of a server (`~/.atlas/crew-audit-pins.json`: the server's key fingerprint and
//! the head of each log, `seq` and hash). The next verification checks that the server's log still holds that line
//! with that hash, which is what finds a cut tail or a log re-chained by someone who held the crew user. Exit codes:
//! `0` intact, `1` a chain broke or a pinned line changed, `3` no break but lines an older Atlas wrote are not
//! chained, `4` a signature does not verify or its key is not trusted, `2` usage.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use atlas_core::audit_chain::{self as ac, ExportReport, Pin, Status};
use atlas_core::sshsig;
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::layout::{INSTALL_DIR, WHICH_USER};
use super::{SshPort, transfer};
use crate::commands::AtlasCommand;
use crate::commands::deploy::remote::shq;

mod accept;
mod export;
mod judge;
mod pinned;
mod pins;
mod remote;
mod report;
#[cfg(test)]
mod test_server;

#[cfg(test)]
use accept::accept_flow;
use export::print_export;
use judge::{Judged, judge_answer};
use pinned::{Checked, check_pins, head_of};
#[cfg(test)]
use pinned::{Decided, decide_pin};
use pins::{
    BATCH, BehindRec, Contradiction, MAX_ACCEPTED_LINES, MAX_CONTRADICTED, MAX_DELETIONS, PinRec,
    ServerPins, load_pins, now, pin_path, save_pins, valid_id,
};
use remote::{ask, tool_script};
use report::{exit_for, pin_exit, pin_sentence, print_report};
#[cfg(test)]
use test_server::{
    Hostd, clone_parts, fixture, ids, judged, long_chain, planted, proof_fixture, scope, statuses,
    sync, tamper_pinned_line,
};
mod verify;

#[derive(Debug, Args)]
pub struct AuditArgs {
    #[command(subcommand)]
    pub command: AuditCommands,
}

#[derive(Debug, Subcommand)]
pub enum AuditCommands {
    /// Check the hash chain of a server's audit logs (or of an export file with --file) and the heads this machine pinned
    Verify(VerifyArgs),
    /// Write a signed, offline-verifiable export of a server's audit as one file
    Export(AuditExportArgs),
    /// Show the public key a server signs its audit with (the line `ssh-keygen -Y verify` needs), or rotate it
    Key(KeyArgs),
    /// Accept a server's changed audit history (or key) as the new baseline of this machine, and record it on the server
    Accept(AcceptArgs),
}

#[derive(Debug, Args)]
pub struct Selection {
    /// Only this crewmate's log (repeat for several)
    #[arg(long = "crewmate", value_name = "ID")]
    pub crewmates: Vec<String>,
    /// Include the crew-wide log (default: every log, unless a selection is given)
    #[arg(long)]
    pub crew: bool,
    /// Include the log of what paired phones commanded
    #[arg(long)]
    pub mobile: bool,
    /// Include the compressed archives of older lines (they are skipped by default)
    #[arg(long)]
    pub archives: bool,
}

impl Selection {
    /// `(crewmates, crew, mobile)` of the request: nothing selected is everything.
    fn scope(&self) -> (Option<Vec<String>>, bool, bool) {
        if self.crewmates.is_empty() && !self.crew && !self.mobile {
            return (None, true, true);
        }
        // `Some(empty)` is no crewmate at all (only `--crew` or `--mobile`).
        (Some(self.crewmates.clone()), self.crew, self.mobile)
    }
}

#[derive(Debug, Args)]
pub struct VerifyArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname); omit with --file
    pub ssh_target: Option<String>,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Verify this export file instead of a server: offline, any OS
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with = "ssh_target",
        required_unless_present = "ssh_target"
    )]
    pub file: Option<PathBuf>,
    /// With --file: the server's public key to trust (an `ssh-ed25519 AAAA…` line, a file holding it, or its `SHA256:…` fingerprint)
    #[arg(long, value_name = "KEY", requires = "file")]
    pub key: Option<String>,
    #[command(flatten)]
    pub select: Selection,
    /// Do not remember the heads this run saw (the pins are only ever checked)
    #[arg(long)]
    pub no_pin: bool,
    /// Print the report as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct AuditExportArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// File to write (default: atlas-audit-<host>-<date>.atlas-audit here). Never overwritten
    #[arg(short, long, value_name = "FILE")]
    pub output: Option<PathBuf>,
    #[command(flatten)]
    pub select: Selection,
    /// Only lines at or after this time (unix seconds)
    #[arg(long)]
    pub since: Option<u64>,
    /// Only lines at or before this time (unix seconds)
    #[arg(long)]
    pub until: Option<u64>,
    /// With --with-content: only this task's lines carry their content, the rest stay an envelope
    #[arg(long, value_name = "ID", requires = "with_content")]
    pub task: Option<String>,
    /// Carry the lines' content (after a second check against the secrets that exist now); the default is an envelope
    #[arg(long)]
    pub with_content: bool,
    /// Also sign with your own key (a private key file, or the public key of one in ssh-agent): ssh-keygen runs here
    #[arg(long, value_name = "KEY")]
    pub countersign: Option<PathBuf>,
    /// Print what was written as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct KeyArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print the one line `ssh-keygen -Y verify` needs (`allowed_signers`)
    #[arg(long)]
    pub allowed_signers: bool,
    /// Make a new key current: the old one keeps its public half and loses its secret half
    #[arg(long)]
    pub rotate: bool,
    /// Print the key as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct AcceptArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Only this log (`crew`, `mobile` or `crewmate:<id>`; repeat for several); default every one that changed
    #[arg(long = "log", value_name = "LOG")]
    pub logs: Vec<String>,
    /// Do not ask: accept what is listed
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Print what was accepted as JSON
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for AuditArgs {
    async fn run(self) -> Result<()> {
        match self.command {
            AuditCommands::Verify(a) => a.run().await,
            AuditCommands::Export(a) => a.run().await,
            AuditCommands::Key(a) => a.run().await,
            AuditCommands::Accept(a) => a.run().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_selected_is_every_log_and_a_selection_is_only_what_was_named() {
        assert_eq!(scope(&[]), (None, true, true));
        assert_eq!(scope(&["--crew"]), (Some(vec![]), true, false));
        assert_eq!(scope(&["--mobile"]), (Some(vec![]), false, true));
        assert_eq!(
            scope(&["--crewmate", "a", "--crewmate", "b"]),
            (Some(vec!["a".into(), "b".into()]), false, false)
        );
    }
}
