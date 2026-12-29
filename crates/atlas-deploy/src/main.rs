//! `atlas-deploy`: `atlas deploy` alone, for CI machines. Same commands, flags, `--json` output and exit codes; no
//! hostd, Crew, terminal UI, proxy or skills (`tests/deps.rs`).

use atlas_deploy::DeployArgs;
use atlas_i18n::chrome;
use clap::Parser;

#[derive(Parser)]
#[command(
    name = "atlas-deploy",
    about = "Ship a release to a server: atomic swap, health-gated restarts, auto-rollback",
    version
)]
struct Cli {
    #[command(flatten)]
    args: DeployArgs,
}

#[tokio::main]
async fn main() {
    atlas_core::crash::install_panic_hook();
    atlas_deploy::set_command("atlas-deploy");
    let cli =
        Cli::try_parse().unwrap_or_else(|e| chrome::exit_clap(e, atlas_core::lang::resolve()));
    // Like `atlas`: `atlas-deploy status | head` ends quietly.
    atlas_core::sys::default_sigpipe();
    if let Err(e) = cli.args.run().await {
        chrome::report(&e);
        std::process::exit(1);
    }
}
