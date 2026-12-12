//! `atlas crew secret get|exec` (what an agent runs: a lease of one secret for one operation, `atlas_host::crew::secrets`)
//! and `atlas crew secrets <ssh-target> …` (what the owner runs: list, revoke, restore, move; the same requests the desktop
//! and the phone send, through `atlas hostd --crew-secrets` on the server). No command here prints a value except `get`,
//! which hostd refuses unless the owner allowed printing that secret.

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::Value;

use super::{AtlasCommand, SshPort, layout};

// ── the agent's ───────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct SecretArgs {
    #[command(subcommand)]
    pub command: SecretCommands,
}

#[derive(Debug, Subcommand)]
pub enum SecretCommands {
    /// Print a secret the owner allowed to be printed (otherwise use `exec`)
    Get {
        /// The secret's name
        name: String,
        /// Print `{name, value, lease}` as JSON
        #[arg(long)]
        json: bool,
    },
    /// Run a command with leased secrets in its environment only: `exec --env NPM_TOKEN=NPM_TOKEN -- npm publish`
    Exec {
        /// `VAR=NAME`: the secret NAME as the variable VAR of the command (a bare NAME is NAME=NAME); repeat
        #[arg(long = "env", value_name = "VAR=NAME")]
        env: Vec<String>,
        /// The external MCP server this command starts: another start of it by the same task shortly after shares the lease
        #[arg(long, value_name = "SERVER")]
        server: Option<String>,
        /// Secrets to give the command under their own names
        #[arg(value_name = "NAME")]
        names: Vec<String>,
        /// The command and its arguments, after `--`
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
}

impl AtlasCommand for SecretArgs {
    async fn run(self) -> Result<()> {
        use atlas_host::crew::secrets::agent;
        let env = |k: &str| std::env::var(k).ok();
        let code = match self.command {
            SecretCommands::Get { name, json } => agent::get(
                &name,
                json,
                std::io::stdout().lock(),
                std::io::stderr().lock(),
                env,
            ),
            SecretCommands::Exec {
                env: vars,
                server,
                names,
                command,
            } => {
                let mut pairs = Vec::new();
                for v in vars.iter().chain(names.iter()) {
                    match agent::parse_var(v) {
                        Some(p) => pairs.push(p),
                        None => bail!("{}", t!("cmd_crew_secrets_bad_var", value = v.as_str())),
                    }
                }
                agent::exec(
                    &pairs,
                    server.as_deref(),
                    &command,
                    std::io::stderr().lock(),
                    env,
                )
            }
        };
        if code != 0 {
            std::process::exit(code);
        }
        Ok(())
    }
}

// ── the owner's ───────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct SecretsArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    #[command(subcommand)]
    pub action: SecretsAction,
    /// Print hostd's reply as JSON
    #[arg(long, global = true)]
    pub json: bool,
}

/// Whose secrets: one crewmate's own or a group's.
#[derive(Debug, Args, Clone)]
pub struct Who {
    /// A crewmate's id
    #[arg(long, conflicts_with = "group")]
    pub crewmate: Option<String>,
    /// A group's id
    #[arg(long)]
    pub group: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum SecretsAction {
    /// List the secrets (names and state, never a value); every owner's when none is named
    List {
        #[command(flatten)]
        who: Who,
    },
    /// Refuse every later read of a secret and end its leases; the value stays for `restore`
    Revoke {
        /// The secret's name
        name: String,
        #[command(flatten)]
        who: Who,
    },
    /// Undo a revoke
    Restore {
        /// The secret's name
        name: String,
        #[command(flatten)]
        who: Who,
    },
    /// Move a secret between `lease` (read one operation at a time) and `env` (in the agent's environment)
    Mode {
        /// The secret's name (or `--all`)
        name: Option<String>,
        /// Every secret of the owner
        #[arg(long)]
        all: bool,
        /// `lease` or `env`
        #[arg(long, value_parser = ["lease", "env"])]
        to: String,
        #[command(flatten)]
        who: Who,
    },
}

/// An id or a name that is safe in the shell script: what hostd's own ids and environment variable names are made of.
fn plain(s: &str, what: &str) -> Result<()> {
    if !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        Ok(())
    } else {
        bail!(
            "{}",
            t!("cmd_crew_secrets_bad_name", what = what, value = s)
        )
    }
}

fn owner(who: &Who) -> Result<Option<String>> {
    Ok(match (&who.crewmate, &who.group) {
        (Some(id), None) => {
            plain(id, "crewmate id")?;
            Some(format!("crewmate:{id}"))
        }
        (None, Some(id)) => {
            plain(id, "group id")?;
            Some(format!("group:{id}"))
        }
        _ => None,
    })
}

impl AtlasCommand for SecretsArgs {
    async fn run(self) -> Result<()> {
        let (action, who, name, mode, all) = match &self.action {
            SecretsAction::List { who } => ("list", who, None, None, false),
            SecretsAction::Revoke { name, who } => {
                ("revoke", who, Some(name.as_str()), None, false)
            }
            SecretsAction::Restore { name, who } => {
                ("restore", who, Some(name.as_str()), None, false)
            }
            SecretsAction::Mode { name, all, to, who } => {
                ("mode", who, name.as_deref(), Some(to.as_str()), *all)
            }
        };
        let owner = owner(who)?;
        if action != "list" && owner.is_none() {
            bail!("{}", t!("cmd_crew_secrets_need_owner"));
        }
        if let Some(n) = name {
            plain(n, "secret name")?;
        }
        if action == "mode" && name.is_none() && !all {
            bail!("{}", t!("cmd_crew_secrets_need_name"));
        }
        let script = layout::secrets_script(action, owner.as_deref(), name, mode, all);
        let o = self.ssh.remote(&self.ssh_target).exec(&script).await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            bail!(
                "{}",
                t!(
                    "cmd_crew_secrets_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        let reply: Value = serde_json::from_str(o.stdout.trim())
            .with_context(|| t!("cmd_crew_secrets_bad_reply", reply = o.stdout.trim()))?;
        if self.json {
            println!("{}", serde_json::to_string_pretty(&reply)?);
            return Ok(());
        }
        print_human(action, name, &reply);
        Ok(())
    }
}

/// One owner's secrets as lines for a person.
fn rows(secrets: &Value) -> Vec<String> {
    secrets
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let mode = if s["mode"] == "env" {
                t!("cmd_crew_secrets_mode_env")
            } else {
                t!("cmd_crew_secrets_mode_lease")
            };
            let mut flags = Vec::new();
            if s["revoked"] == true {
                flags.push(t!("cmd_crew_secrets_flag_revoked").to_string());
            }
            if s["allow_print"] == true {
                flags.push(t!("cmd_crew_secrets_flag_may_print").to_string());
            }
            let flags = if flags.is_empty() {
                String::new()
            } else {
                format!(" [{}]", flags.join(", "))
            };
            let what = s["description"].as_str().unwrap_or_default();
            format!(
                "  {}  {}{}{}",
                s["name"].as_str().unwrap_or_default(),
                mode,
                flags,
                if what.is_empty() {
                    String::new()
                } else {
                    format!("  {what}")
                }
            )
        })
        .collect()
}

fn print_human(action: &str, name: Option<&str>, reply: &Value) {
    match action {
        "list" => {
            let owners: Vec<Value> = match reply["owners"].as_array() {
                Some(o) => o.clone(),
                None => vec![reply.clone()],
            };
            let mut any = false;
            for o in &owners {
                let lines = rows(&o["secrets"]);
                if lines.is_empty() {
                    continue;
                }
                any = true;
                if o["scope"].is_string() {
                    let (id, n) = (
                        o["id"].as_str().unwrap_or_default(),
                        o["name"].as_str().unwrap_or_default(),
                    );
                    println!(
                        "{}",
                        if o["scope"] == "group" {
                            t!("cmd_crew_secrets_group", name = n, id = id)
                        } else {
                            t!("cmd_crew_secrets_crewmate", name = n, id = id)
                        }
                    );
                }
                for l in lines {
                    println!("{l}");
                }
            }
            if !any {
                println!("{}", t!("cmd_crew_secrets_none"));
            }
        }
        "revoke" => println!(
            "\x1b[32m✓\x1b[0m {}",
            t!("cmd_crew_secrets_revoked", name = name.unwrap_or_default())
        ),
        "restore" => println!(
            "\x1b[32m✓\x1b[0m {}",
            t!("cmd_crew_secrets_restored", name = name.unwrap_or_default())
        ),
        _ => println!(
            "\x1b[32m✓\x1b[0m {}",
            t!(
                "cmd_crew_secrets_moved",
                count = reply["moved"].as_array().map_or(0, Vec::len)
            )
        ),
    }
}
