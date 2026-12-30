//! `atlas crew` — manage Atlas Crew servers (Linux machines that run crewmates).
//! (`atlas bot …` is the pre-rename name: a hidden alias, kept for scripts.)
//!
//! Subcommands:
//! - `install`   turn a Linux server into a crew server
//! - `update`    bring a crew server's atlas to a release, rolling back if hostd does not come back
//! - `uninstall` remove the crew service (offers an export first; never silent about the data)
//! - `export`    back up crewmates, memory, tasks and automations as one archive; `import` restores it
//! - `status`    show systemd and hostd status
//! - `logs`      stream journalctl output
//! - `pause`     stop every crewmate's work and hold the queues; `resume` starts them again
//! - `login`     open an interactive agent sign-in session as the crew user
//! - `resources` show or change CPU, disk and heavy-job limits, and what a crewmate used
//! - `prs`       the ready pull requests of the crew, merging them, and watching one until it merges
//! - `agui`      the tokens of the AG-UI endpoint, an app's (end users) included
//! - `members`   the people of a server and their roles (owner, operator, viewer)
//! - `first-mate` show or choose the crewmate that takes the messages that name no crewmate
//! - `task`      unblock a task whose tool keeps being refused, or send its message again
//! - `invite`    invite a person with a link; `invites` lists, renews and revokes the pending ones
//! - `voice`     install the speech engine behind dictation (whisper.cpp, pinned and verified)
//! - `dry-run`   rehearse a policy, trigger or budget change on a recorded task; `replays`, `record` and `eval` go with it
//! - `toolchain` install the Rust toolchain a repository pins, once, for every crewmate (`sync`, `status`)
//! - `pair`      pair a phone directly with a crew server (QR + code, no desktop or Mac needed)
//! - `audit`     verify the hash chain of a server's audit, export it signed, show its signing key
//!
//! `layout` has the names on the server and the migration of one installed as "Atlas Bot".

mod agui;
mod apt;
mod audit;
mod binary;
mod browsers;
mod create;
mod dry_run;
mod first_mate;
mod helpers;
pub mod install;
#[cfg(all(test, unix))]
mod install_tests;
mod invites;
mod isolation;
mod layout;
mod members;
mod pair;
mod plan;
mod privileged;
mod prs;
mod resources;
mod secrets;
#[cfg(all(test, unix))]
mod server_sim;
mod task;
mod toolchain;
mod transfer;
mod units;
mod update;
mod voice;

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use atlas_i18n::t;
use clap::{Args, Subcommand};

use super::AtlasCommand;
use atlas_deploy::remote::Remote;
use install::host_from_target;

#[derive(Debug, Args)]
pub struct CrewArgs {
    #[command(subcommand)]
    pub command: CrewCommands,
}

#[derive(Debug, Subcommand)]
pub enum CrewCommands {
    /// Where a crewmate can live: this computer, your other computers and your crew servers
    Places(create::PlacesArgs),
    /// Create a crewmate on a place of `atlas crew places` (this computer needs nothing set up)
    Create(Box<create::CreateArgs>),
    /// Turn a Linux x86_64 or aarch64 server into a crew server (installs atlas hostd as a service)
    Install(install::InstallArgs),
    /// Update atlas on a crew server (keeps the previous binary, rolls back if hostd does not come back)
    Update(update::UpdateArgs),
    /// Remove the crew service, user and binary from a server
    Uninstall(UninstallArgs),
    /// Back up a server's crewmates (memory, tasks, automations, usage) as one archive file
    Export(ExportArgs),
    /// Restore an archive made by `atlas crew export` into a server
    Import(ImportArgs),
    /// Show the crew service status on a server
    Status(StatusArgs),
    /// Show the external MCP servers and tool grants of a server, and what one crewmate has
    Capabilities(CapabilitiesArgs),
    /// Stream the crew service logs from a server
    Logs(LogsArgs),
    /// Pause every crewmate on a server: running tasks are cancelled, queues are held, automations skip
    Pause(PauseArgs),
    /// Resume the crewmates on a server after a pause
    Resume(PauseArgs),
    /// Print what the crew of a server did in a window as one JSON object, from what hostd recorded (no figure it does not hold)
    Value(ValueArgs),
    /// Open an interactive agent sign-in session as the crew user on a server
    Login(LoginArgs),
    /// Pair a phone with a crew server: prints a QR code and a code; the phone then reaches the server directly
    Pair(pair::PairArgs),
    /// Give a crewmate its own containers (rootless Docker in its own network), or take them away
    Containers(ContainersArgs),
    /// Install or check the browser behind the crewmates' `capture` tool
    Browsers(browsers::BrowsersArgs),
    /// Show or change the CPU, disk and heavy-job limits of a server, a group or a crewmate, and what a crewmate used
    Resources(Box<resources::ResourcesArgs>),
    /// Pull requests of a crew server: list the ready ones, merge them, watch one until it merges
    Prs(Box<prs::PrsArgs>),
    /// The tokens of a crew server's AG-UI endpoint: list, mint (for an app's end users too), revoke
    Agui(Box<agui::AguiArgs>),
    /// The people of a crew server and their roles: list, add, change, remove, give a paired device to one
    Members(Box<members::MembersArgs>),
    /// Show or choose the first mate of a crew server: the crewmate that takes the messages that name no crewmate
    #[command(name = "first-mate")]
    FirstMate(Box<first_mate::FirstMateArgs>),
    /// Answer a task from a terminal: unblock a tool that keeps being refused, or send its message again
    Task(Box<task::TaskArgs>),
    /// Invite a person to a crew server: prints a link, a code and the id of the invite (single use, 24 h by default)
    Invite(Box<invites::InviteArgs>),
    /// List the pending invites of a crew server, or take one back or give it a new link
    Invites(Box<invites::InvitesArgs>),
    /// Install or check dictation's speech engine (pinned whisper.cpp built on the server, and its model)
    Voice(voice::VoiceArgs),
    /// List, revoke, restore or move the secrets of a crew server (names and state, never a value)
    Secrets(Box<secrets::SecretsArgs>),
    /// A secret as a lease for one operation, from inside a crewmate's task: `get` and `exec`
    #[command(hide = true)]
    Secret(Box<secrets::SecretArgs>),
    /// Tamper evidence for a server's audit: verify its hash chain, export it signed, show its signing key
    Audit(audit::AuditArgs),
    /// Rehearse a policy, trigger or budget change on a recorded task: what hostd would decide, no token spent, nothing touched
    #[command(name = "dry-run")]
    DryRun(dry_run::DryRunArgs),
    /// List the recordings of a crewmate's turns (the replays `dry-run` takes)
    Replays(dry_run::ReplaysArgs),
    /// Turn the recording of a crewmate's turns on or off
    Record(dry_run::RecordArgs),
    /// Run the scenario suite (the RFC's acceptance scenarios A to H) and score each
    Eval(dry_run::EvalArgs),
    /// Install the Rust toolchain a project pins into the server's shared home, once for every crewmate, or check it
    Toolchain(toolchain::ToolchainArgs),
    /// The git credential helper of a crewmate: asks hostd for an installation token of the GitHub App
    #[command(hide = true, name = "git-credential")]
    GitCredential(GitCredentialArgs),
    /// Run an external MCP server with a clean environment: what hostd renders for a crewmate's engine, never run by hand
    #[command(hide = true, name = "mcp-exec")]
    McpExec(McpExecArgs),
    /// Start an MCP server that needs a secret only for the start that serves the turn: what hostd renders, never run by hand
    #[command(hide = true, name = "mcp-gate")]
    McpGate(McpExecArgs),
    /// The gate in front of a headless engine's tool calls: asks hostd before each one (codex runs it as a hook)
    #[command(hide = true)]
    Gate(GateArgs),
}

/// `atlas crew mcp-exec [--env NAME=VALUE]... -- <command> [args]...`: the engine starts this, and this starts the
/// server with the environment rebuilt from `PATH`, `HOME` and the like plus the `--env` pairs (`atlas_host::crew::mcp_exec`).
#[derive(Debug, Args)]
pub struct McpExecArgs {
    #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
    pub args: Vec<String>,
}

impl McpExecArgs {
    /// A leading `--` separates this program's own arguments from the command.
    fn dashless(&self) -> &[String] {
        match self.args.split_first() {
            Some((d, rest)) if d == "--" => rest,
            _ => &self.args,
        }
    }
}

impl AtlasCommand for McpExecArgs {
    async fn run(self) -> Result<()> {
        let code = atlas_host::crew::mcp_exec::run(self.dashless()).map_err(anyhow::Error::msg)?;
        std::process::exit(code)
    }
}

/// `atlas crew gate <engine>`: a hook command of an engine that cannot ask by itself. The event is on stdin; the exit
/// code is for the engine (2 blocks the call). Run by the engine, never by a person.
#[derive(Debug, Args)]
pub struct GateArgs {
    /// The engine whose hook this is (`codex`)
    pub engine: String,
}

impl AtlasCommand for GateArgs {
    async fn run(self) -> Result<()> {
        std::process::exit(atlas_host::crew::gate_cli::run(&self.engine))
    }
}

/// `atlas crew git-credential <get|store|erase>`: git's credential helper protocol (stdin and stdout are git's).
/// Run by git itself from the crewmate's environment, never by a person.
#[derive(Debug, Args)]
pub struct GitCredentialArgs {
    /// What git asks: `get` answers, `store` and `erase` do nothing (no credential is kept here)
    pub op: String,
}

impl AtlasCommand for GitCredentialArgs {
    async fn run(self) -> Result<()> {
        Ok(atlas_host::crew::git_credential::run(&self.op)?)
    }
}

impl AtlasCommand for CrewArgs {
    async fn run(self) -> Result<()> {
        match self.command {
            CrewCommands::Places(a) => a.run().await,
            CrewCommands::Create(a) => a.run().await,
            CrewCommands::Install(a) => a.run().await,
            CrewCommands::Update(a) => a.run().await,
            CrewCommands::Uninstall(a) => a.run().await,
            CrewCommands::Export(a) => a.run().await,
            CrewCommands::Import(a) => a.run().await,
            CrewCommands::Status(a) => a.run().await,
            CrewCommands::Capabilities(a) => a.run().await,
            CrewCommands::Logs(a) => a.run().await,
            CrewCommands::Pause(a) => a.run(true).await,
            CrewCommands::Resume(a) => a.run(false).await,
            CrewCommands::Value(a) => a.run().await,
            CrewCommands::Login(a) => a.run().await,
            CrewCommands::Pair(a) => a.run().await,
            CrewCommands::Containers(a) => a.run().await,
            CrewCommands::Browsers(a) => a.run().await,
            CrewCommands::Resources(a) => a.run().await,
            CrewCommands::Prs(a) => a.run().await,
            CrewCommands::Agui(a) => a.run().await,
            CrewCommands::Members(a) => a.run().await,
            CrewCommands::FirstMate(a) => a.run().await,
            CrewCommands::Task(a) => a.run().await,
            CrewCommands::Invite(a) => a.run().await,
            CrewCommands::Invites(a) => a.run().await,
            CrewCommands::Voice(a) => a.run().await,
            CrewCommands::Audit(a) => a.run().await,
            CrewCommands::DryRun(a) => a.run().await,
            CrewCommands::Replays(a) => a.run().await,
            CrewCommands::Record(a) => a.run().await,
            CrewCommands::Eval(a) => a.run().await,
            CrewCommands::Toolchain(a) => a.run().await,
            CrewCommands::GitCredential(a) => a.run().await,
            CrewCommands::McpExec(a) => a.run().await,
            CrewCommands::McpGate(a) => {
                let code =
                    atlas_host::crew::mcp_gate::run(a.dashless()).map_err(anyhow::Error::msg)?;
                std::process::exit(code)
            }
            CrewCommands::Secrets(a) => a.run().await,
            CrewCommands::Secret(a) => a.run().await,
            CrewCommands::Gate(a) => a.run().await,
        }
    }
}

// ── uninstall ─────────────────────────────────────────────────────────────────

/// The port every crew command reaches its server on, flattened into each command's arguments.
#[derive(Debug, Clone, Copy, Args)]
pub struct SshPort {
    /// SSH port (default 22). Used when the server listens on a non-standard port.
    #[arg(long, default_value_t = 22)]
    pub port: u16,
}

impl SshPort {
    /// The crew server `target` over ssh: the one constructor every command here uses, so the port
    /// and the agents' `PATH` apply to all of them (issue #355).
    fn remote(self, target: &str) -> Remote {
        Remote::crew(target, self.port)
    }
}

#[derive(Debug, Args)]
pub struct UninstallArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Delete without asking (for scripts). The data is still listed before and after, and is gone
    #[arg(short, long)]
    pub yes: bool,
}

impl AtlasCommand for UninstallArgs {
    async fn run(self) -> Result<()> {
        let r = self.ssh.remote(&self.ssh_target);
        // What will be deleted is always printed first, whatever the flags.
        let inv = match r.exec(&transfer::inventory_script()).await {
            Ok(o) if o.code == 255 => bail!(
                "{}",
                t!(
                    "cmd_crew_ssh_unreachable",
                    target = self.ssh_target.as_str(),
                    reason = o.stderr.trim()
                )
            ),
            Ok(o) => transfer::parse_inventory(&o.stdout),
            Err(e) => return Err(e),
        };
        eprint!("{}", transfer::uninstall_notice(&self.ssh_target, &inv));
        let interactive = std::io::stdin().is_terminal() && std::io::stderr().is_terminal();
        match transfer::flow(self.yes, interactive) {
            transfer::Flow::Refuse => bail!(
                "{}",
                t!(
                    "cmd_crew_uninstall_needs_decision",
                    target = self.ssh_target.as_str()
                )
            ),
            transfer::Flow::Ask => {
                if inv.home.is_some()
                    && inv.crewmates > 0
                    && ask_yes_no(&format!("{} ", t!("cmd_crew_ask_export")), true)?
                {
                    // A failed export stops the uninstall: never delete after a backup that did not happen.
                    ExportArgs::for_uninstall(&self.ssh_target, self.ssh)
                        .run()
                        .await?;
                }
                eprint!(
                    "{} ",
                    t!(
                        "cmd_crew_type_server_name",
                        name = transfer::server_name(&self.ssh_target)
                    )
                );
                if !transfer::confirms_server_name(&self.ssh_target, &read_line()?) {
                    eprintln!("{}", t!("cmd_crew_name_mismatch"));
                    return Ok(());
                }
            }
            transfer::Flow::Unattended => {}
        }
        // userdel refuses while the crew user has processes (the desktop's SSH sessions). Report it instead of
        // killing them: a `pkill -KILL -u <user>` / `loginctl terminate-user` here coincided with the test server's
        // sshd going down, so uninstall never kills processes on someone's server.
        // Crewmate users and the helpers first: `KillMode=process` leaves their agents running when
        // a service stops, so this kills them itself, before the crew user (their group member) goes.
        let o = r.exec(&isolation::uninstall_script()).await?;
        if o.code != 0 {
            bail!(
                "{}",
                t!("cmd_crew_remove_users_failed", reason = o.stderr.trim())
            );
        }
        let o = r.exec(&layout::uninstall_script()).await?;
        if o.code != 0 {
            bail!(
                "{}",
                t!("cmd_crew_uninstall_failed", reason = o.stderr.trim())
            );
        }
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            t!("cmd_crew_server_removed", target = self.ssh_target.as_str())
        );
        println!("{}", transfer::gone_notice(&self.ssh_target, &inv));
        Ok(())
    }
}

fn read_line() -> Result<String> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}

/// A yes/no question on stderr; an empty answer is `default`. `y`/`yes`, and `s`/`sim` for the pt-BR `[S/n]`.
fn ask_yes_no(question: &str, default: bool) -> Result<bool> {
    eprint!("{question}");
    std::io::stderr().flush().ok();
    Ok(match read_line()?.trim().to_lowercase().as_str() {
        "" => default,
        a => matches!(a, "y" | "yes" | "s" | "sim"),
    })
}

// ── export / import ───────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// File to write (default: atlas-crew-<host>-<date>.tar.gz here). Never overwritten
    #[arg(short, long, value_name = "FILE")]
    pub output: Option<PathBuf>,
    /// Only this crewmate id (repeat for several); default every crewmate
    #[arg(long = "crewmate", value_name = "ID")]
    pub crewmates: Vec<String>,
    /// Only the crew group with this id and its members (repeat for several); with `--crewmate` too, those
    /// crewmates come along. Default: every crewmate and every group
    #[arg(long = "group", value_name = "ID")]
    pub groups: Vec<String>,
    /// Include per-crewmate secrets and webhook tokens (the file is then written 0600: guard it)
    #[arg(long)]
    pub with_secrets: bool,
}

impl ExportArgs {
    /// The export an interactive uninstall offers: everything, secrets included only when asked there.
    fn for_uninstall(target: &str, ssh: SshPort) -> Self {
        let with_secrets =
            ask_yes_no(&format!("{} ", t!("cmd_crew_ask_secrets")), false).unwrap_or(false);
        Self {
            ssh_target: target.to_string(),
            ssh,
            output: None,
            crewmates: vec![],
            groups: vec![],
            with_secrets,
        }
    }
}

impl AtlasCommand for ExportArgs {
    async fn run(self) -> Result<()> {
        let dest = self.output.clone().unwrap_or_else(|| {
            PathBuf::from(transfer::default_export_name(
                &self.ssh_target,
                std::time::SystemTime::now(),
            ))
        });
        transfer::check_output_free(&dest)?;
        let (code, stderr) = self
            .ssh
            .remote(&self.ssh_target)
            .exec_to_file(
                &transfer::export_script(&self.crewmates, &self.groups, self.with_secrets),
                &dest,
            )
            .await?;
        if code != 0 {
            bail!(transfer::explain_failure(
                &self.ssh_target,
                "export",
                code,
                &stderr
            ));
        }
        // Read it back: an archive that does not open is not a backup.
        let m =
            atlas_host::crew::archive::read_manifest(std::fs::File::open(&dest)?).map_err(|e| {
                anyhow::anyhow!(
                    "{}",
                    t!(
                        "cmd_crew_export_unreadable",
                        target = self.ssh_target.as_str(),
                        reason = e.to_string(),
                        path = dest.display().to_string()
                    )
                )
            })?;
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            t!(
                "cmd_crew_exported",
                count = m.crewmates.len(),
                target = self.ssh_target.as_str(),
                path = dest.display().to_string()
            )
        );
        for c in &m.crewmates {
            println!("    {} ({})", c.name, c.id);
        }
        for g in &m.groups {
            println!(
                "    {}",
                t!("cmd_crew_export_group", name = &g.name, id = &g.id)
            );
        }
        if m.secrets {
            println!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Needs),
                t!("cmd_crew_export_secrets")
            );
        } else {
            println!("  {}", t!("cmd_crew_export_no_secrets"));
        }
        println!("  {}", t!("cmd_crew_export_not_included"));
        Ok(())
    }
}

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Archive made by `atlas crew export`
    pub file: PathBuf,
    /// A crewmate whose id already exists gets a new id instead of refusing the import
    #[arg(long)]
    pub rename: bool,
}

impl AtlasCommand for ImportArgs {
    async fn run(self) -> Result<()> {
        // Checked here first, so a wrong file or format fails before anything is sent.
        let m = atlas_host::crew::archive::read_manifest(
            std::fs::File::open(&self.file).with_context(|| {
                t!(
                    "cmd_install_open_failed",
                    path = self.file.display().to_string()
                )
            })?,
        )?;
        let file = self.file.display().to_string();
        if m.secrets {
            eprintln!(
                "{}",
                t!(
                    "cmd_crew_import_summary_secrets",
                    file = file,
                    count = m.crewmates.len(),
                    version = m.atlas_version.as_str()
                )
            );
        } else {
            eprintln!(
                "{}",
                t!(
                    "cmd_crew_import_summary",
                    file = file,
                    count = m.crewmates.len(),
                    version = m.atlas_version.as_str()
                )
            );
        }
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec_with_file(&transfer::import_script(self.rename), &self.file)
            .await?;
        if o.code != 0 {
            bail!(transfer::explain_failure(
                &self.ssh_target,
                "import",
                o.code,
                &o.stderr
            ));
        }
        print!("{}", o.stdout);
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            t!("cmd_crew_imported", target = self.ssh_target.as_str())
        );
        Ok(())
    }
}

// ── capabilities ──────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct CapabilitiesArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Only what this crewmate has: its grants and which scope decided each tool
    #[arg(long, value_name = "ID")]
    pub crewmate: Option<String>,
    /// Print the registry as hostd's own `capability_list` reply
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for CapabilitiesArgs {
    async fn run(self) -> Result<()> {
        let r = self.ssh.remote(&self.ssh_target);
        // Read from the files as the crew user, so it works with hostd stopped.
        let of = self
            .crewmate
            .as_deref()
            .map(|id| format!(" --capabilities-of {}", atlas_core::heavy::sh_quote(id)))
            .unwrap_or_default();
        let o = r
            .exec(&format!(
                "u=$({}); sudo -u \"$u\" {}/atlas hostd --crew-capabilities{of} --dir \"/var/lib/$u/.atlas\"",
                layout::WHICH_USER,
                layout::INSTALL_DIR
            ))
            .await?;
        if o.code != 0 {
            anyhow::bail!("{}", o.stderr.trim());
        }
        if self.json {
            print!("{}", o.stdout);
            return Ok(());
        }
        let v: serde_json::Value = serde_json::from_str(&o.stdout)?;
        println!("{}", capabilities_text(&v));
        Ok(())
    }
}

/// Secret names, comma separated: the definition lists them as strings, a crewmate's view as `{name, available}`.
fn names(list: &serde_json::Value) -> String {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().or_else(|| x["name"].as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The registry as lines a person reads. The state words are machine words (`granted`, `revoked`, ...): the same ones
/// `--json` carries, so nobody has to translate one to find the other.
fn capabilities_text(v: &serde_json::Value) -> String {
    let mut out = vec![];
    let servers = v["servers"].as_array().cloned().unwrap_or_default();
    out.push(t!("cmd_crew_caps_servers", count = servers.len()));
    for s in &servers {
        let name = s["name"].as_str().unwrap_or_default();
        match s["error"].as_str() {
            Some(e) => out.push(format!("  {name}: {e}")),
            None => out.push(format!(
                "  {name}  {}  {}",
                s["label"].as_str().unwrap_or_default(),
                s["command"].as_str().unwrap_or_default()
            )),
        }
        let needs = names(&s["secrets"]);
        if !needs.is_empty() {
            out.push(format!(
                "    {}",
                t!("cmd_crew_caps_needs", secrets = needs)
            ));
        }
    }
    if let Some(eff) = v.get("effective") {
        out.push(t!(
            "cmd_crew_caps_crewmate",
            engine = eff["engine"].as_str().unwrap_or_default()
        ));
        for t in eff["tools"].as_array().into_iter().flatten() {
            if t["granted"] == true {
                continue;
            }
            out.push(format!(
                "  {}  {}  {}",
                t["name"].as_str().unwrap_or_default(),
                t["code"].as_str().unwrap_or_default(),
                t["scope"].as_str().unwrap_or_default()
            ));
        }
        for s in eff["servers"].as_array().into_iter().flatten() {
            out.push(format!(
                "  {}  {}  {}",
                s["name"].as_str().unwrap_or_default(),
                if s["granted"] == true {
                    "granted"
                } else {
                    "off"
                },
                s["code"].as_str().unwrap_or_default()
            ));
            let missing = names(&serde_json::Value::Array(
                s["secrets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|x| x["available"] == false)
                    .map(|x| x["name"].clone())
                    .collect(),
            ));
            if !missing.is_empty() {
                out.push(format!(
                    "    {}",
                    t!("cmd_crew_caps_missing", secrets = missing)
                ));
            }
        }
    }
    for e in v["errors"].as_array().into_iter().flatten() {
        out.push(t!(
            "cmd_crew_caps_error",
            file = e["file"].as_str().unwrap_or_default(),
            error = e["error"].as_str().unwrap_or_default()
        ));
    }
    out.join("\n")
}

// ── status ────────────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct StatusArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Private key to sign in with (`ssh -i`), instead of the ones ssh finds by itself. Atlas Desktop passes the key
    /// picked in "Add a crew server".
    #[arg(long)]
    pub identity: Option<std::path::PathBuf>,
    /// Print the status as one JSON object (service, hostd, versions, helpers, and the commands that fix what is behind)
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for StatusArgs {
    async fn run(self) -> Result<()> {
        let r = self
            .ssh
            .remote(&self.ssh_target)
            .with_identity(self.identity.clone());

        // systemd status
        let o = r.exec(&layout::status_script()).await?;
        let service = o.stdout;
        let service_err = o.stderr;

        // hostd status (as the crew user; non-fatal if not reachable). The data dir is the user's home.
        let o2 = r
            .exec(&format!(
                "u=$({}); sudo -u \"$u\" {}/atlas hostd --status --dir \"/var/lib/$u/.atlas\" 2>&1 || true",
                layout::WHICH_USER,
                layout::INSTALL_DIR
            ))
            .await?;
        let hostd_out = o2.stdout.trim();
        // The server's atlas against this CLI's: the cue to run `atlas crew update`.
        let server = binary::version_from_status(hostd_out);
        // The helpers against hostd: the cue to run `atlas crew install` again.
        let report = r.exec(&helpers::script()).await?.stdout;
        let mut helpers = helpers::parse(&report);
        // The helpers' unit files against this atlas's: a current binary under an older unit still fails closed (the cue to
        // run `atlas crew update`).
        let found = units::parse(&r.exec(&units::probe_script()).await?.stdout);
        helpers::with_units(&mut helpers, found.as_ref());
        let binding = helpers::binding(&helpers, &report);
        let write_sandbox = helpers::write_sandbox(&helpers);
        let fix = helpers::fix_command(&self.ssh_target, self.ssh.port);
        let update = helpers::update_command(&self.ssh_target, self.ssh.port);
        let stale_unit = units::any_stale(found.as_ref());
        // Whether every crewmate has a Linux user of its own (the spawn helper answers): without one they share the crew
        // user, and a process of one can read another's environment (`/proc/<pid>/environ`).
        let separate_users = helpers::separate_users(&helpers);
        // codex without a sealed home (`CODEX_HOME` of hostd's): the helper that makes it is older than hostd.
        let hostd_json = serde_json::from_str::<serde_json::Value>(hostd_out).ok();
        let unsealed = helpers::unsealed(hostd_json.as_ref());
        // How much of each engine plan is used; `None` from a server whose hostd does not say (older, or not running).
        let plans = plan::readings(
            &r.exec(&resources::script(
                "crew_plan_usage",
                &serde_json::json!({}),
            ))
            .await?
            .stdout,
        );

        if self.json {
            let cli = env!("CARGO_PKG_VERSION");
            let behind = helpers
                .iter()
                .any(|h| helpers::state(h, server.as_deref()) == helpers::State::Behind);
            let mut fixes = vec![];
            if behind || !unsealed.is_empty() {
                fixes.push(fix);
            }
            if stale_unit {
                fixes.push(update);
            }
            let report = serde_json::json!({
                "target": self.ssh_target,
                "service": {
                    "active": service.lines().next().unwrap_or_default().trim(),
                    "output": service,
                },
                "hostd": hostd_json,
                "atlas": {
                    "server": server,
                    "cli": cli,
                    "freshness": match binary::freshness(server.as_deref(), cli) {
                        binary::Freshness::Current => "current",
                        binary::Freshness::Behind => "behind",
                        binary::Freshness::Ahead => "ahead",
                        binary::Freshness::Unknown => "unknown",
                    },
                },
                "helpers": helpers::json(&helpers, server.as_deref()),
                // `false`: the crewmates share one Linux user; `null`: the server did not say.
                "isolation": {"separate_users": separate_users},
                // Whether a hook call is bound to its task (#951), and the Yama setting that limits it.
                "hook_binding": binding,
                // Whether a task with a worktree of its own can write only that worktree (#1004).
                "write_sandbox": write_sandbox,
                // The crewmates whose codex has no sealed home: their tasks that are not the owner's wait for the opt-in.
                "engine_unsealed": &unsealed,
                // The plan windows of every engine account (`crew_plan_usage`); `null`: the server did not say.
                "plan_usage": &plans,
                // What to run to bring what is behind up to date; empty when nothing is.
                "fix": fixes,
            });
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }

        if !service_err.is_empty() {
            eprint!("{service_err}");
        }
        let mut lines = vec![binary::version_line(
            server.as_deref(),
            env!("CARGO_PKG_VERSION"),
        )];
        lines.extend(helpers::lines(&helpers, server.as_deref(), &fix, &update));
        let shared = (separate_users == Some(false))
            .then(|| t!("cmd_crew_shared_user", command = fix.as_str()));
        let needs = [
            shared,
            helpers::binding_line(&binding),
            helpers::write_sandbox_line(&write_sandbox, separate_users),
            helpers::unsealed_line(&unsealed, &fix),
        ];
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let plan = plan::lines(plans.as_deref().unwrap_or_default(), now);
        print_status(
            &self.ssh_target,
            &service,
            hostd_out,
            &lines,
            needs.iter().flatten(),
        );
        for line in plan {
            println!("  {line}");
        }
        Ok(())
    }
}

/// `atlas crew status` for a person: the service, what hostd says, then what is behind or missing.
fn print_status<'a>(
    target: &str,
    service: &str,
    hostd: &str,
    lines: &[String],
    needs: impl Iterator<Item = &'a String>,
) {
    let out = atlas_look::Out::stdout();
    let mark = if service.lines().next().map(str::trim) == Some("active") {
        atlas_look::Mark::Live
    } else {
        atlas_look::Mark::Failed
    };
    println!("{}", out.said(mark, &out.strong(target)));
    for line in service.lines() {
        println!("    {}", out.dim(line));
    }
    if !hostd.is_empty() {
        // i18n-ignore: a label that is the program's own name
        println!("\n  hostd:");
        for line in hostd.lines() {
            println!("    {line}");
        }
    }
    println!();
    for line in lines {
        println!("  {line}");
    }
    for line in needs {
        println!("{}", out.said(atlas_look::Mark::Needs, line));
    }
}

// ── pause / resume ────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct PauseArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
}

impl PauseArgs {
    async fn run(self, pause: bool) -> Result<()> {
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec(&layout::pause_script(pause))
            .await?;
        if o.code != 0 {
            let why = if o.stderr.trim().is_empty() {
                o.stdout.trim()
            } else {
                o.stderr.trim()
            };
            let target = self.ssh_target.as_str();
            bail!(
                "{}",
                if pause {
                    t!("cmd_crew_pause_failed", target = target, reason = why)
                } else {
                    t!("cmd_crew_resume_failed", target = target, reason = why)
                }
            );
        }
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            if pause {
                t!("cmd_crew_paused", target = self.ssh_target.as_str())
            } else {
                t!("cmd_crew_resumed", target = self.ssh_target.as_str())
            }
        );
        Ok(())
    }
}

// ── value report ──────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct ValueArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// How far back the window starts: `90m`, `24h`, `7d`, or a unix time
    #[arg(long, value_name = "SPAN", default_value = "24h")]
    pub since: String,
    /// When the window ends, a unix time (default now)
    #[arg(long, value_name = "UNIX")]
    pub until: Option<u64>,
    /// `crew` (default), `group:<id>` or `crewmate:<id>`
    #[arg(long, value_name = "SCOPE", default_value = "crew")]
    pub scope: String,
    /// Do not ask GitHub what became of the pull requests the tasks opened
    #[arg(long)]
    pub no_lookup: bool,
}

impl ValueArgs {
    async fn run(self) -> Result<()> {
        // Both reach a shell on the server: only the characters a span and a scope are made of.
        for (name, v) in [("--since", &self.since), ("--scope", &self.scope)] {
            let ok = !v.is_empty()
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_'));
            if !ok {
                bail!("{}", t!("cmd_crew_value_bad_arg", name = name));
            }
        }
        let o = self
            .ssh
            .remote(&self.ssh_target)
            .exec(&layout::value_script(
                &self.since,
                self.until,
                &self.scope,
                self.no_lookup,
            ))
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
                    "cmd_crew_value_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        // The report is the output: one JSON object, never translated.
        println!("{}", o.stdout.trim_end());
        Ok(())
    }
}

// ── logs ──────────────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct LogsArgs {
    /// SSH target for the host (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Follow new log entries (like journalctl -f)
    #[arg(short, long)]
    pub follow: bool,
}

impl AtlasCommand for LogsArgs {
    async fn run(self) -> Result<()> {
        let r = self.ssh.remote(&self.ssh_target);
        let code = r.stream(&layout::logs_script(self.follow)).await?;
        if code != 0 {
            std::process::exit(code);
        }
        Ok(())
    }
}

// ── containers ────────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct ContainersArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// The crewmate, by id or name
    pub crewmate: String,
    /// `on` gives it containers (its own rootless Docker, started when a task needs it and stopped when idle); `off` takes them away
    #[arg(value_parser = ["on", "off"])]
    pub state: String,
    /// Print the result as one JSON object (what Atlas Desktop reads) instead of a sentence
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for ContainersArgs {
    async fn run(self) -> Result<()> {
        let on = self.state == "on";
        let script = layout::containers_script(&self.crewmate, on)
            .with_context(|| t!("cmd_crew_containers_bad_name"))?;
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
                    "cmd_crew_containers_failed",
                    target = self.ssh_target.as_str(),
                    reason = why
                )
            );
        }
        let line = o
            .stdout
            .lines()
            .rev()
            .find(|l| l.trim_start().starts_with('{'));
        if self.json {
            println!("{}", line.unwrap_or("{}"));
            return Ok(());
        }
        let name = line
            .and_then(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .and_then(|v| v["name"].as_str().map(str::to_string))
            .unwrap_or_else(|| self.crewmate.clone());
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            if on {
                t!(
                    "cmd_crew_containers_on",
                    crewmate = name.as_str(),
                    target = self.ssh_target.as_str()
                )
            } else {
                t!(
                    "cmd_crew_containers_off",
                    crewmate = name.as_str(),
                    target = self.ssh_target.as_str()
                )
            }
        );
        Ok(())
    }
}

// ── login ─────────────────────────────────────────────────────────────────────

#[derive(Debug, Args)]
pub struct LoginArgs {
    /// SSH target for the crew server (e.g. user@hostname or hostname)
    pub ssh_target: String,
    #[command(flatten)]
    pub ssh: SshPort,
    /// Agent to sign in: omp, claude, codex, opencode
    pub agent: String,
    /// Sign in as this crewmate's own Linux user (its id). On a server where crewmates run as their
    /// own users each one has its own sign-in: this is the way to give it one
    #[arg(long, value_name = "ID")]
    pub crewmate: Option<String>,
    /// Work on the engine account with this label (claude and codex take several): it is added when it is new, then signed
    /// in. Each crewmate is given the accounts it may use in its settings
    #[arg(long, value_name = "LABEL")]
    pub account: Option<String>,
    /// With --account: add an API key account instead; the key is read from standard input, never an argument
    #[arg(long, requires = "account", conflicts_with = "remove")]
    pub api_key_stdin: bool,
    /// With --account: sign the account out and forget it
    #[arg(long, requires = "account")]
    pub remove: bool,
}

impl AtlasCommand for LoginArgs {
    async fn run(self) -> Result<()> {
        let def = atlas_core::agents::get(&self.agent).with_context(|| {
            let ids: Vec<&str> = atlas_core::agents::all()
                .iter()
                .map(|a| a.id.as_str())
                .collect();
            t!(
                "cmd_crew_unknown_agent",
                agent = self.agent.as_str(),
                supported = ids.join(", ")
            )
        })?;
        let bin = def.bin.as_str();
        if let Some(label) = &self.account {
            return self.login_account(label);
        }
        if let Some(id) = &self.crewmate {
            return self.login_as_crewmate(id);
        }
        let host = host_from_target(&self.ssh_target).to_owned();
        // The crew user differs on a server installed as "Atlas Bot": ask the host which one it has.
        let user = self
            .ssh
            .remote(&self.ssh_target)
            .exec(layout::WHICH_USER)
            .await
            .ok()
            .filter(|o| o.code == 0)
            .map(|o| o.stdout.trim().to_owned())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| atlas_core::crew::USER.to_owned());

        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Live),
            t!("cmd_crew_login_install_first", agent = self.agent.as_str())
        );
        println!("    {}", def.install);
        println!();

        // The same ssh helper as every other crew call: the port, and the agents' PATH (a bare
        // `ssh host claude` runs in a shell that does not have ~/.local/bin).
        let crew = atlas_core::ssh::SshTarget::new(format!("{user}@{host}"), Some(self.ssh.port));
        let argv = crew.terminal_argv(bin);
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Live),
            t!("cmd_crew_login_opening", command = argv.join(" "))
        );
        let status = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .status()
            .with_context(|| t!("cmd_crew_ssh_launch_failed"))?;

        if !status.success() {
            std::process::exit(status.code().unwrap_or(1));
        }
        Ok(())
    }
}

impl LoginArgs {
    /// An engine account's sign-in, key or removal: ssh to the server as the person's admin user, where the crew user's hostd
    /// is asked (`atlas hostd --crew-login --account`, the requests the phone sends). A key goes in over the ssh
    /// connection's standard input and nowhere else.
    fn login_account(&self, label: &str) -> Result<()> {
        let op = if self.remove {
            layout::AccountOp::Remove
        } else if self.api_key_stdin {
            layout::AccountOp::ApiKey
        } else {
            layout::AccountOp::Login
        };
        let script = layout::account_script(&self.agent, self.crewmate.as_deref(), label, op)
            .with_context(|| t!("cmd_crew_bad_account", agent = self.agent.as_str()))?;
        let ssh = atlas_core::ssh::SshTarget::new(self.ssh_target.clone(), Some(self.ssh.port));
        // A key is piped: no terminal, and ssh reads it from this command's stdin. Everything else is a terminal.
        let argv = if op == layout::AccountOp::ApiKey {
            let mut a = vec!["ssh".to_string()];
            a.extend(ssh.exec_argv(&script));
            a
        } else {
            ssh.terminal_argv(&script)
        };
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Live),
            t!(
                "cmd_crew_login_opening_account",
                account = label,
                command = format!(
                    "ssh {} (atlas hostd --crew-login {})",
                    self.ssh_target, self.agent
                )
            )
        );
        let status = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .status()
            .with_context(|| t!("cmd_crew_ssh_launch_failed"))?;
        if !status.success() {
            std::process::exit(status.code().unwrap_or(1));
        }
        Ok(())
    }

    /// The crewmate's own sign-in: ssh to the server as the person's admin user (the crew user is not in sudoers),
    /// where the crew user's hostd is asked for the engine's login terminal, the request the phone sends
    /// (`crew_engine_login`). The helper starts it as the crewmate under the confinement of its agents; this
    /// command only carries the terminal (`atlas hostd --crew-login`).
    fn login_as_crewmate(&self, id: &str) -> Result<()> {
        let script = layout::login_script(&self.agent, id).with_context(|| {
            t!(
                "cmd_crew_bad_crewmate_id",
                id = id,
                agent = self.agent.as_str()
            )
        })?;
        // The same ssh helper as every other crew call: the port, and the quoting of the script.
        let argv = atlas_core::ssh::SshTarget::new(self.ssh_target.clone(), Some(self.ssh.port))
            .terminal_argv(&script);
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Live),
            t!(
                "cmd_crew_login_opening_crewmate",
                id = id,
                command = format!(
                    "ssh -t {} (atlas hostd --crew-login {})",
                    self.ssh_target, self.agent
                )
            )
        );
        let status = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .status()
            .with_context(|| t!("cmd_crew_ssh_launch_failed"))?;
        if !status.success() {
            std::process::exit(status.code().unwrap_or(1));
        }
        Ok(())
    }
}

#[cfg(test)]
mod capabilities_tests {
    use super::capabilities_text;
    use serde_json::json;

    #[test]
    fn the_text_lists_servers_what_is_off_and_the_files_that_cannot_be_read() {
        let v = json!({
            "servers": [{"name": "docs", "label": "Docs", "command": "npx"}, {"name": "bad", "error": "not json"}],
            "errors": [{"file": "servers/bad", "error": "not json"}],
            "effective": {
                "engine": "claude",
                "tools": [
                    {"name": "capture", "granted": false, "code": "revoked", "scope": "crew"},
                    {"name": "locate", "granted": true}
                ],
                "servers": [{"name": "docs", "granted": true}]
            }
        });
        let text = capabilities_text(&v);
        assert!(
            !text.contains("secrets"),
            "a server with none lists none: {text}"
        );
        assert!(text.contains("docs  Docs  npx"), "{text}");
        assert!(text.contains("bad: not json"), "{text}");
        assert!(text.contains("capture  revoked  crew"), "{text}");
        assert!(
            !text.contains("locate"),
            "a tool that is on is not listed: {text}"
        );
        assert!(text.contains("docs  granted"), "{text}");
        assert!(text.contains("servers/bad"), "{text}");
    }

    // #991: `--json` carries a server's secrets and which one a crewmate cannot use; the table says the same, names only.
    #[test]
    fn the_text_names_the_secrets_a_server_needs_and_the_one_the_crewmate_cannot_use() {
        let v = json!({
            "servers": [{"name": "linear", "label": "Linear", "command": "npx", "secrets": ["LINEAR_API_KEY", "TEAM_KEY"]}],
            "effective": {
                "engine": "claude",
                "tools": [],
                "servers": [{"name": "linear", "granted": true, "code": "secret",
                             "secrets": [{"name": "LINEAR_API_KEY", "available": true},
                                         {"name": "TEAM_KEY", "available": false}]}]
            }
        });
        let text = capabilities_text(&v);
        assert!(text.contains("LINEAR_API_KEY, TEAM_KEY"), "{text}");
        assert!(
            text.contains("this crewmate cannot use: TEAM_KEY"),
            "{text}"
        );
        assert!(
            !text.contains("cannot use: LINEAR_API_KEY"),
            "an available secret is not listed as missing: {text}"
        );
    }
}
