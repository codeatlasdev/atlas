//! `atlas crew task unblock|notify <ssh-target> <crewmate-id> <task-id>`: the owner's two answers to a task from a
//! terminal or a script. It asks the running hostd through its client (`atlas hostd --crew-call`), as the crew user, the
//! commands the apps send (`crew_task_unblock`, `crewmate_notify_again`). `--json` prints hostd's reply untouched.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::SshPort;
use super::resources::script;
use crate::commands::AtlasCommand;

#[derive(Debug, Args)]
pub struct TaskArgs {
    #[command(subcommand)]
    pub command: TaskCommand,
}

#[derive(Debug, Args)]
pub struct Which {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    /// The id of the crewmate the task is of
    pub crewmate: String,
    /// The id of the task
    pub task: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Print hostd's reply as JSON
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Subcommand)]
pub enum TaskCommand {
    /// Answer a task whose tool keeps being refused: you fixed what it needs (or, with --skip, it goes on without)
    Unblock {
        #[command(flatten)]
        which: Which,
        /// Go on without the tool instead of trying again
        #[arg(long)]
        skip: bool,
    },
    /// Send the message about an ended or waiting task again
    Notify {
        #[command(flatten)]
        which: Which,
    },
}

impl TaskCommand {
    /// The hostd command and its arguments, and the task they are about.
    fn call(&self) -> (&'static str, Value, &Which) {
        match self {
            TaskCommand::Unblock { which, skip } => (
                "crew_task_unblock",
                json!({"id": which.crewmate, "task": which.task, "skip": skip}),
                which,
            ),
            TaskCommand::Notify { which } => (
                "crewmate_notify_again",
                json!({"id": which.crewmate, "task": which.task}),
                which,
            ),
        }
    }
}

impl AtlasCommand for TaskArgs {
    async fn run(self) -> Result<()> {
        let (cmd, args, which) = self.command.call();
        let o = which
            .ssh
            .remote(&which.ssh_target)
            .exec(&script(cmd, &args))
            .await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            bail!(
                "{}",
                t!(
                    "cmd_crew_task_failed",
                    target = which.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        let reply: Value = serde_json::from_str(o.stdout.trim())
            .with_context(|| t!("cmd_crew_task_bad_reply", reply = o.stdout.trim()))?;
        if which.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
        } else if matches!(self.command, TaskCommand::Notify { .. }) {
            println!("{}", t!("cmd_crew_task_sent"));
        } else {
            println!("{}", t!("cmd_crew_task_unblocked"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: TaskCommand,
    }

    // What the verbs ask of hostd: the wire names and arguments it parses.
    #[test]
    fn each_verb_sends_its_hostd_command() {
        let sent = |args: &[&str]| {
            let cli = Cli::parse_from([&["task"], args].concat());
            let (cmd, args, _) = cli.command.call();
            (cmd, args)
        };
        assert_eq!(
            sent(&["unblock", "u@h", "c1", "t1", "--skip"]),
            (
                "crew_task_unblock",
                json!({"id": "c1", "task": "t1", "skip": true})
            )
        );
        assert_eq!(
            sent(&["notify", "u@h", "c1", "t1"]),
            ("crewmate_notify_again", json!({"id": "c1", "task": "t1"}))
        );
    }
}
