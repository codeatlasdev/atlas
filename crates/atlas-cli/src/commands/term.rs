//! `atlas term`: the terminals of hostd, through the desktop app when it is open.

use std::time::Duration;

use anyhow::{Result, anyhow};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::AtlasCommand;
use super::hostd::term_host;
use super::term_list::{self, full_id};
use super::term_refusal::{refuse_loss, send_desktop, send_hostd};
use super::term_wait::wait;

impl TermCommands {
    /// The terminal typed, when it is not a whole id and has to be looked up.
    fn short_id(&mut self) -> Option<&mut String> {
        match self {
            TermCommands::Read { pty, .. }
            | TermCommands::Send { pty, .. }
            | TermCommands::Kill { pty, .. }
            | TermCommands::Wait { pty, .. } => (pty.len() < 36).then_some(pty),
            TermCommands::Ls | TermCommands::Back(_) | TermCommands::Run(_) => None,
        }
    }
}

fn ids(list: &Value) -> Vec<&str> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["pty"].as_str())
        .collect()
}

#[derive(Debug, Clone, Subcommand)]
pub enum TermCommands {
    /// List terminals
    Ls,
    /// Print the last lines of a terminal (ANSI stripped)
    Read {
        pty: String,
        #[arg(long, default_value_t = 200)]
        lines: u32,
    },
    /// Type text into a terminal
    Send {
        pty: String,
        text: String,
        /// Press Enter after the text
        #[arg(long)]
        enter: bool,
    },
    #[command(flatten)]
    Back(super::term_return::Back),
    /// Run a command from the terminal host, here: it works also when macOS ended the login of this terminal
    Run(super::term_run::Run),
    /// Stop a terminal (TERM, then KILL after 3 s) and drop its scrollback
    Kill {
        pty: String,
        /// End it also when that loses work: a program, an agent's helpers or background commands
        #[arg(long)]
        force: bool,
    },
    /// Block until a terminal exits or goes idle
    Wait {
        pty: String,
        #[arg(long = "for", value_parser = ["exit", "idle"], default_value = "exit")]
        until: String,
        /// Give up after this many seconds (exit code 2)
        #[arg(long)]
        timeout: Option<u64>,
    },
}

#[derive(Debug, Args)]
pub struct TermArgs {
    #[command(subcommand)]
    pub command: TermCommands,
    /// Machine-readable output
    #[arg(long, global = true)]
    pub json: bool,
    #[command(flatten)]
    pub on: super::computers::OnArg,
}

impl AtlasCommand for TermArgs {
    async fn run(self) -> Result<()> {
        // These speak to hostd itself, also with the app open.
        let there = self.on.client(self.json).await;
        if matches!(self.command, TermCommands::Back(_) | TermCommands::Run(_)) && there.is_some() {
            return Err(anyhow!(t!("cmd_hostd_term_not_on")));
        }
        match &self.command {
            TermCommands::Back(back) => return back.run(self.json).await,
            TermCommands::Run(run) => return run.run(self.json).await,
            _ => {}
        }
        let c = match there {
            Some(c) => c,
            // The app routes to SSH hosts and knows agent state.
            None if super::wt::desktop_running() => return self.via_desktop(),
            None => term_host().await?,
        };
        let out = |v: &Value, human: &dyn Fn(&Value)| {
            if self.json {
                println!("{v}");
            } else {
                human(v);
            }
        };
        let mut command = self.command.clone();
        if let Some(pty) = command.short_id() {
            let v = c.call("pty_list", json!({})).await?;
            *pty = full_id(pty, &ids(&v["ptys"]))?;
        }
        match &command {
            TermCommands::Ls => {
                let v = c.call("pty_list", json!({})).await?;
                out(&v["ptys"], &|ptys| {
                    let rows = term_list::from_host(ptys);
                    print!("{}", term_list::render(atlas_look::Out::stdout(), &rows));
                });
            }
            TermCommands::Read { pty, lines } => {
                let v = c
                    .call("pty_read", json!({"pty": pty, "lines": lines}))
                    .await?;
                out(&v, &|v| println!("{}", v["text"].as_str().unwrap_or("")));
            }
            TermCommands::Send { pty, text, enter } => {
                let mut s = text.clone();
                if *enter {
                    s.push('\r');
                }
                send_hostd(&c, pty, s, self.json).await?;
                out(&json!({}), &|_| {});
            }
            TermCommands::Back(_) | TermCommands::Run(_) => unreachable!(),
            TermCommands::Kill { pty, force } => {
                if !*force {
                    // An unknown terminal fails here, before anything is judged.
                    c.call("pty_info", json!({"pty": pty})).await?;
                    let running = c.call("pty_running", json!({"pty": pty})).await;
                    refuse_loss(pty, running.ok().as_ref(), self.json);
                }
                c.call("pty_kill", json!({"pty": pty})).await?;
                out(&json!({}), &|_| {});
            }
            TermCommands::Wait {
                pty,
                until,
                timeout,
            } => {
                let fut = wait(&c, pty, until == "idle");
                let res = match timeout {
                    Some(s) => tokio::time::timeout(Duration::from_secs(*s), fut)
                        .await
                        .ok(),
                    None => Some(fut.await),
                };
                match res {
                    Some(r) => {
                        let v = r?;
                        out(&v, &|v| println!("{}", v["state"].as_str().unwrap_or("")));
                    }
                    None => {
                        // i18n-ignore: `timeout` is a state word of the terminal protocol, like the `idle` and `exit` lines on stdout; scripts and agents match it.
                        out(&json!({"state": "timeout"}), &|_| eprintln!("timeout"));
                        std::process::exit(2);
                    }
                }
            }
        }
        Ok(())
    }
}

impl TermArgs {
    fn via_desktop(self) -> Result<()> {
        use super::wt::call;
        let t = Duration::from_secs(15);
        let print = |v: &Value, human: &dyn Fn(&Value)| {
            if self.json {
                println!("{v}");
            } else {
                human(v);
            }
        };
        let mut command = self.command.clone();
        if let Some(pty) = command.short_id() {
            let v = call("terminal_list", json!({}), t)?;
            *pty = full_id(pty, &ids(&v))?;
        }
        match &command {
            TermCommands::Ls => {
                let v = call("terminal_list", json!({}), t)?;
                if self.json {
                    println!("{v}");
                } else {
                    let worktrees = call("worktree_list", json!({ "archived": true }), t)?;
                    let rows = term_list::from_app(&v, &worktrees);
                    print!("{}", term_list::render(atlas_look::Out::stdout(), &rows));
                }
            }
            TermCommands::Read { pty, lines } => {
                let v = call("terminal_read", json!({"pty": pty, "lines": lines}), t)?;
                print(&v, &|v| println!("{}", v["text"].as_str().unwrap_or("")));
            }
            TermCommands::Send { pty, text, enter } => {
                send_desktop(pty, text, *enter, self.json)?;
                print(&json!({}), &|_| {});
            }
            TermCommands::Back(_) | TermCommands::Run(_) => unreachable!(),
            TermCommands::Kill { pty, force } => {
                if !*force {
                    let running = call("terminal_running", json!({"pty": pty}), t)?;
                    refuse_loss(pty, Some(&running), self.json);
                }
                call("terminal_kill", json!({"pty": pty}), t)?;
                print(&json!({}), &|_| {});
            }
            TermCommands::Wait {
                pty,
                until,
                timeout,
            } => {
                let secs = timeout.unwrap_or(600);
                let v = call(
                    "terminal_wait",
                    json!({"pty": pty, "for": until, "timeout_s": secs}),
                    Duration::from_secs(secs + 10),
                );
                match v {
                    Ok(v) => print(&v, &|v| println!("{}", v["state"].as_str().unwrap_or(""))),
                    Err(e) if e.to_string().contains("timeout") => {
                        // i18n-ignore: `timeout` is a state word of the terminal protocol, like the `idle` and `exit` lines on stdout; scripts and agents match it.
                        print(&json!({"state": "timeout"}), &|_| eprintln!("timeout"));
                        std::process::exit(2);
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }
}
