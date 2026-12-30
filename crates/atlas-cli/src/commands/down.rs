use std::time::Duration;

use anyhow::Result;
use atlas_core::util::expand_tilde;
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use atlas_tui::runner::DownOutcome;
use clap::Args;

use super::AtlasCommand;

/// How long `atlas dev stop` waits for the services to stop.
const WAIT: Duration = Duration::from_secs(15);

#[derive(Debug, Args)]
pub struct DownArgs {
    #[arg(short, long, default_value = ".")]
    pub dir: String,
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for DownArgs {
    async fn run(self) -> Result<()> {
        let root = std::path::PathBuf::from(expand_tilde(&self.dir));
        let outcome = atlas_tui::runner::down(&root, WAIT)
            .await
            .map_err(|e| anyhow::anyhow!(e))?;
        if self.json {
            let (ok, state, pid) = match outcome {
                DownOutcome::NotRunning => (true, "not_running", None),
                DownOutcome::Stopped { pid } => (true, "stopped", Some(pid)),
                DownOutcome::Timeout { pid } => (false, "still_stopping", Some(pid)),
            };
            println!(
                "{}",
                serde_json::json!({"ok": ok, "state": state, "pid": pid})
            );
            if !ok {
                std::process::exit(1);
            }
            return Ok(());
        }
        match outcome {
            DownOutcome::NotRunning => {
                let none = t!("cmd_misc_down_not_running");
                println!("{}", Out::stdout().said(Mark::Off, &none));
            }
            DownOutcome::Stopped { pid } => {
                let stopped = t!("cmd_misc_down_stopped", pid = pid);
                println!("{}", Out::stdout().said(Mark::Done, &stopped));
            }
            DownOutcome::Timeout { pid } => {
                let late = t!("cmd_misc_down_timeout", pid = pid, secs = WAIT.as_secs());
                eprintln!("{}", Out::stderr().said(Mark::Failed, &late));
                std::process::exit(1);
            }
        }
        Ok(())
    }
}
