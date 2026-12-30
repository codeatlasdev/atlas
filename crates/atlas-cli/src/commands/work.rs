//! `atlas work`: the life of a change, from who is doing what to removing the worktree once it landed.

use anyhow::Result;
use clap::Subcommand;

use super::AtlasCommand;

#[derive(Debug, Subcommand)]
pub enum WorkCommands {
    /// Every worktree and open pull request of this repository: who holds it, what is only on this disk, who else
    /// changes the same files, and one next command (`atlas dev status` is the running stack)
    Status(super::status::StatusArgs),

    /// What a change affects: the answer of the MCP tool `atlas_affected`
    Affected(super::affected::AffectedArgs),

    /// Run a command through the machine-wide queue of heavy jobs (`atlas work run --heavy -- cargo test`)
    /// and/or the task cache (`atlas work run --cache -- cargo test`)
    Run(super::heavy::RunArgs),

    /// Run what the change reaches and prove the exact tree (`affected.checks` of atlas.yaml)
    Check(super::check::CheckArgs),

    /// Land branches or pull requests on the base, one at a time, proven (`land:` of atlas.yaml)
    Land(super::land::LandArgs),

    #[command(flatten)]
    Board(super::work_board::BoardCommands),

    #[command(flatten)]
    Tree(super::wt::WtCommands),
}

impl AtlasCommand for WorkCommands {
    async fn run(self) -> Result<()> {
        match self {
            Self::Status(args) => args.run().await,
            Self::Affected(args) => args.run().await,
            Self::Run(args) => args.run().await,
            Self::Check(args) => args.run().await,
            Self::Land(args) => args.run().await,
            Self::Board(command) => command.run().await,
            Self::Tree(command) => command.run().await,
        }
    }
}
