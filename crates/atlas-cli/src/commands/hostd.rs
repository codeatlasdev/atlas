//! `atlas hostd` (the execution daemon behind Atlas Desktop) and `atlas term`
//! (inspect/drive its terminals from a shell or an agent).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use atlas_host::{HostClient, paths};
use atlas_i18n::t;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use clap::{Args, Subcommand};
use serde_json::{Value, json};

use super::AtlasCommand;
use super::hostd_reconcile::{
    check_report, interactive, parse_choice, reconcile_host, restart_host, snapshot,
};

/// The commands `--crew-call` runs: the limits of a crew server (`atlas crew resources`), its people (`atlas crew members`,
/// `atlas crew invites`), the tokens of its AG-UI endpoint (`atlas crew agui`), who has a chat open and its first mate
/// (`atlas crew first-mate`), the plan windows `atlas crew status` prints, and `atlas crew task`.
pub const CREW_CALLS: [&str; 28] = [
    "crew_plan_usage",
    "crew_task_unblock",
    "crewmate_notify_again",
    "crew_agui_get",
    "crew_agui_token_create",
    "crew_agui_token_revoke",
    "crewmate_list",
    "crewmate_set_first_mate",
    "crew_resources_get",
    "crew_resources_set",
    "crewmate_resources",
    "crewmate_limits_set",
    "group_update",
    "group_list",
    "member_list",
    "member_add",
    "member_set",
    "member_remove",
    "member_assign",
    "crew_telegram_link",
    "crew_presence",
    "crew_prs_ready",
    "crew_prs_merge",
    "crewmate_pr_watch",
    "invite_create",
    "invite_list",
    "invite_revoke",
    "invite_renew",
];

#[derive(Debug, Args)]
pub struct HostdArgs {
    /// Base dir for socket/token/scrollback (default ~/.atlas, or $ATLAS_HOSTD_DIR)
    #[arg(long)]
    pub dir: Option<PathBuf>,
    /// Ask the running daemon to stop (kills its terminals)
    #[arg(long, conflicts_with = "status")]
    pub stop: bool,
    /// Print the running daemon's info and exit (1 when not running)
    #[arg(long)]
    pub status: bool,
    /// Start as the successor of the running daemon, receiving its terminals from this
    /// handoff socket (used by `upgrade`; not meant to be run by hand)
    #[arg(long, value_name = "SOCK", hide = true, conflicts_with_all = ["crew_containers", "stop", "status", "upgrade"])]
    pub takeover: Option<PathBuf>,
    /// With `--takeover`: this successor was started by the OS service, so it takes over itself
    #[arg(long, hide = true, requires = "takeover")]
    pub supervised: bool,
    /// The OS service's own process: keep one hostd running (launchd or systemd runs this)
    #[arg(long, hide = true, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab"])]
    pub supervise: bool,
    /// Let the OS run the terminal host (LaunchAgent on macOS, systemd user unit on Linux), moving the running one
    /// into it without ending a terminal. Ending Atlas Desktop then never ends your terminals
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "lab"])]
    pub install_service: bool,
    /// Remove that registration; a running terminal host and its terminals stay
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "lab", "install_service"])]
    pub remove_service: bool,
    /// Replace the running daemon with this binary, keeping every terminal alive
    #[arg(long, conflicts_with_all = ["stop", "status"])]
    pub upgrade: bool,
    /// Report whether the running daemon is current (exit 0 current, 3 stale, 1 not running)
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "reconcile", "restart"])]
    pub check: bool,
    /// With `--check`: the answer as JSON (stable keys), who runs the terminal host included
    #[arg(long, requires = "check")]
    pub json: bool,
    /// Bring the running daemon to this binary's version: live handoff when it can, a silent
    /// restart when no terminal runs, otherwise ask (never ends a terminal without consent)
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "restart"])]
    pub reconcile: bool,
    /// What `--reconcile` does when terminals would be lost and you are not asked
    #[arg(long, value_parser = ["ask", "idle", "later"], default_value = "ask", requires = "reconcile")]
    pub choice: String,
    /// Restart the daemon now, ending its terminals, and verify the new one
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade"])]
    pub restart: bool,
    /// Pause every crewmate: running tasks are cancelled, queues are held (`atlas crew pause` runs this on a server)
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_resume", "mobile_pair"])]
    pub crew_pause: bool,
    /// Resume the crewmates after `--crew-pause`
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "mobile_pair"])]
    pub crew_resume: bool,
    /// Tell the running hostd's clients that this binary is about to replace it (`atlas crew update`, before the restart).
    #[arg(long, value_name = "BY", hide = true, conflicts_with_all = ["stop", "status", "upgrade"])]
    pub announce_upgrade: Option<String>,
    /// Issue a pairing invite for a phone (code, addresses, relay) and print it as one JSON object; waits for the
    /// relay address so the link works off the LAN (`atlas crew pair` runs this on a crew server)
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "crew_export", "crew_import"])]
    pub mobile_pair: bool,
    /// Write the crew archive (a .tar.gz of crewmates, memory, tasks, automations, usage) to stdout, reading the
    /// files directly (no daemon needed). `atlas crew export` runs this on the server
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "crew_import"])]
    pub crew_export: bool,
    /// Read a crew archive from stdin into this dir (`atlas crew import` runs this on the server)
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "crew_export"])]
    pub crew_import: bool,
    /// With `--crew-export`: only these crewmate ids (repeat); default every crewmate
    #[arg(long = "crewmate", value_name = "ID", requires = "crew_export")]
    pub crewmates: Vec<String>,
    /// With `--crew-export`: only these crew group ids (repeat) with their members; default every crewmate and
    /// every group
    #[arg(long = "group", value_name = "ID", requires = "crew_export")]
    pub groups: Vec<String>,
    /// With `--crew-export`: include secrets and webhook tokens
    #[arg(long, requires = "crew_export")]
    pub with_secrets: bool,
    /// With `--crew-import`: give crewmates whose id exists new ids instead of refusing
    #[arg(long, requires = "crew_import")]
    pub rename: bool,
    /// Print the registry of MCP servers and tool grants as JSON, reading the files directly (no daemon needed): what
    /// `atlas crew capabilities` runs on the server. With `--capabilities-of`, what that crewmate has
    #[arg(long, hide = true, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "mobile_pair", "crew_export", "crew_import"])]
    pub crew_capabilities: bool,
    /// With `--crew-capabilities`: the crewmate's id
    #[arg(long, value_name = "ID", hide = true, requires = "crew_capabilities")]
    pub capabilities_of: Option<String>,
    /// Print what the crew did in a window as one JSON object (the value report: tasks, what needs you, work, spend,
    /// elapsed; a figure the records do not hold is left out, never 0). Asks the running daemon, else reads the files
    /// (`atlas crew value` runs this on a crew server)
    #[arg(long, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "mobile_pair", "crew_export", "crew_import", "audit_tool"])]
    pub crew_value: bool,
    /// With `--crew-value`: how far back the window starts: `90m`, `24h`, `7d`, or a unix time
    #[arg(
        long,
        value_name = "SPAN",
        default_value = "24h",
        requires = "crew_value"
    )]
    pub since: String,
    /// With `--crew-value`: when the window ends, a unix time (default now)
    #[arg(long, value_name = "UNIX", requires = "crew_value")]
    pub until: Option<u64>,
    /// With `--crew-value`: `crew` (default), `group:<id>` or `crewmate:<id>`
    #[arg(
        long,
        value_name = "SCOPE",
        default_value = "crew",
        requires = "crew_value"
    )]
    pub scope: String,
    /// With `--crew-value`: do not ask GitHub what became of the pull requests the tasks opened
    #[arg(long, requires = "crew_value")]
    pub no_lookup: bool,
    /// Run one audit request (JSON on stdin) over the files of this dir and print the answer: `atlas crew audit verify|export|key`
    /// run this on a crew server as the crew user (the daemon need not run)
    #[arg(long, hide = true, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "mobile_pair", "crew_export", "crew_import"])]
    pub audit_tool: bool,
    /// Sign this engine in as a crewmate, through the running hostd's helper (`atlas crew login --crewmate` runs this on
    /// a crew server over `ssh -t`): the same request the phone sends, the terminal carried to this one
    #[arg(long, value_name = "ENGINE", hide = true, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "mobile_pair", "crew_export", "crew_import"])]
    pub crew_login: Option<String>,
    /// With `--crew-login`: the crewmate's id
    #[arg(long, value_name = "ID", hide = true, requires = "crew_login")]
    pub login_as: Option<String>,
    /// With `--crew-login`: the label of the engine account to work on (added when new, then signed in)
    #[arg(long, value_name = "LABEL", hide = true, requires = "crew_login")]
    pub account: Option<String>,
    /// With `--account`: add an API key account, the key read from stdin
    #[arg(
        long,
        hide = true,
        requires = "account",
        conflicts_with = "account_remove"
    )]
    pub account_key_stdin: bool,
    /// With `--account`: sign the account out and forget it
    #[arg(long, hide = true, requires = "account")]
    pub account_remove: bool,
    /// Run one of the crew's limit commands on the running daemon and print its reply as JSON (`atlas crew resources`
    /// runs this on a crew server); only the commands of [`CREW_CALLS`]
    #[arg(long, value_name = "CMD", hide = true, conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "mobile_pair", "crew_export", "crew_import", "crew_login"])]
    pub crew_call: Option<String>,
    /// With `--crew-call`: the command's arguments, one JSON object
    #[arg(long, value_name = "JSON", hide = true, requires = "crew_call")]
    pub crew_args: Option<String>,
    /// List, revoke, restore or move the secrets of a crew and print the reply as JSON (`atlas crew secrets` runs this
    /// on a crew server)
    #[arg(long, value_name = "ACTION", hide = true, value_parser = ["list", "revoke", "restore", "mode"], conflicts_with_all = ["stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "mobile_pair", "crew_export", "crew_import", "crew_login", "crew_toolchain_record", "crew_containers"])]
    pub crew_secrets: Option<String>,
    /// With `--crew-secrets`: whose secrets, `crewmate:<id>` or `group:<id>` (`list` without it lists every owner's)
    #[arg(long, value_name = "OWNER", hide = true, requires = "crew_secrets")]
    pub secret_owner: Option<String>,
    /// With `--crew-secrets`: the secret's name
    #[arg(long, value_name = "NAME", hide = true, requires = "crew_secrets")]
    pub secret_name: Option<String>,
    /// With `--crew-secrets mode`: `lease` or `env`
    #[arg(long, value_name = "MODE", hide = true, requires = "crew_secrets", value_parser = ["lease", "env"])]
    pub secret_mode: Option<String>,
    /// With `--crew-secrets mode`: every secret of the owner
    #[arg(long, hide = true, requires = "crew_secrets")]
    pub secret_all: bool,
    /// Turn a crewmate's containers on or off through the running hostd and print the crewmate's `limits` as one JSON line
    /// (`atlas crew containers` runs this on a crew server): `--crew-containers <CREWMATE> <on|off>`, the crewmate by id or name
    #[arg(long, num_args = 2, value_names = ["CREWMATE", "STATE"], hide = true)]
    pub crew_containers: Option<Vec<String>>,
    /// Tell the running daemon what `atlas crew toolchain sync` installed (`{"channel","components","targets"}`), for its
    /// audit: `atlas crew toolchain sync` runs this on a server after it installs
    #[arg(long, value_name = "JSON", hide = true, conflicts_with_all = ["crew_containers", "stop", "status", "upgrade", "check", "reconcile", "restart", "takeover", "lab", "crew_pause", "crew_resume", "mobile_pair", "crew_export", "crew_import", "crew_login", "crew_secrets"])]
    pub crew_toolchain_record: Option<String>,
    /// Lab lane: run a SHADOW hostd that follows your real one (read-only) so a branch can be
    /// validated, with its own pairing and a Lab phone app, without touching your installation. Its
    /// files live in `<main dir>/lab` (override with --dir); combine with --stop/--status to manage it
    #[arg(long, conflicts_with_all = ["takeover", "upgrade", "check", "reconcile", "restart"])]
    pub lab: bool,
}

/// A pairing invite from the running daemon. The endpoint binds in the background on the first request and its
/// home relay is chosen a moment later, so ask again (each ask is a fresh code, only the last is returned)
/// until the invite carries the relay a phone off this network needs, for at most [`RELAY_WAIT`]; a daemon
/// without relays (`ATLAS_MOBILE_RELAY=0`) answers with its direct addresses once that time is up. An
/// invite with neither is an error: nothing could dial it.
async fn pair_invite(c: &HostClient) -> Result<Value> {
    const RELAY_WAIT: Duration = Duration::from_secs(8);
    let t0 = std::time::Instant::now();
    loop {
        let v = c.call("mobile_pair_start", json!({})).await?;
        let relay = v["relay_url"].as_str().is_some();
        let direct = v["addrs"].as_array().is_some_and(|a| !a.is_empty());
        if relay || (direct && t0.elapsed() >= RELAY_WAIT) {
            return Ok(v);
        }
        if t0.elapsed() >= RELAY_WAIT * 2 {
            return Err(anyhow!(t!("cmd_hostd_pair_no_address")));
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// The error of every command that needs the daemon in `dir` and finds none.
pub(crate) fn not_running(dir: &std::path::Path) -> anyhow::Error {
    anyhow!(t!(
        "cmd_hostd_not_running_in",
        dir = dir.display().to_string()
    ))
}

/// The OS service of the hostd in `dir`, run by this binary.
fn service_for(dir: &std::path::Path) -> Result<atlas_host::service::Service> {
    atlas_host::service::hostd::for_dir(dir, &std::env::current_exe()?)
        .ok_or_else(|| anyhow!(t!("cmd_hostd_service_not_here")))
}

fn service_error(e: atlas_host::service::Problem) -> anyhow::Error {
    use atlas_host::service::Problem;
    match e {
        Problem::Disabled => anyhow!(t!("cmd_hostd_service_disabled")),
        Problem::Failed(why) => anyhow!(t!("cmd_hostd_service_failed", error = why)),
    }
}

/// `--install-service`: register, start, and hand a hostd that runs outside the service over to one inside it.
async fn install_service(dir: &std::path::Path) -> Result<()> {
    let svc = service_for(dir)?;
    std::fs::create_dir_all(dir)?;
    let running = snapshot(dir).await;
    atlas_host::service::hostd::register(&svc, dir).map_err(service_error)?;
    let inside = |info: &Value| info["pid"].as_u64().is_some_and(|p| svc.contains(p as u32));
    if let Some((c, before)) = &running
        && !inside(&before.info)
    {
        c.call(
            "upgrade",
            json!({"exe": std::env::current_exe()?.to_string_lossy()}),
        )
        .await?;
    }
    for _ in 0..200 {
        if let Some((_, now)) = snapshot(dir).await
            && inside(&now.info)
        {
            println!(
                "{}",
                t!("cmd_hostd_service_installed", manager = svc.manager.name())
            );
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(anyhow!(t!(
        "cmd_hostd_service_not_moved",
        log = paths::log(dir).display().to_string()
    )))
}

/// `--check --json`: the same exit codes as `--check`.
async fn check_json(dir: &std::path::Path, bundled: &str) -> Result<()> {
    let snap = snapshot(dir).await.map(|(_, s)| s);
    let pid = snap.as_ref().and_then(|s| s.info["pid"].as_u64());
    let current = snap
        .as_ref()
        .is_some_and(|s| atlas_host::upgrade::skew_reason(&s.info, bundled).is_none());
    let service =
        atlas_host::service::hostd::report(dir, &std::env::current_exe()?, pid.map(|p| p as u32));
    println!(
        "{}",
        json!({
            "running": snap.is_some(),
            "current": current,
            "version": snap.as_ref().map(|s| s.info["version"].clone()),
            "bundled": bundled,
            "pid": pid,
            "live_ptys": snap.as_ref().map(super::hostd_reconcile::Snapshot::live),
            "service": service,
        })
    );
    match (snap.is_some(), current) {
        (false, _) => std::process::exit(1),
        (true, false) => std::process::exit(3),
        (true, true) => Ok(()),
    }
}

/// The hostd of `atlas term`: the running one, else the one the OS service starts (after a login with the app never
/// opened, it may have left for having nothing to do).
async fn term_host() -> Result<HostClient> {
    let dir = paths::base();
    if let Ok(c) = HostClient::connect_dir(&dir, "cli").await {
        return Ok(c);
    }
    let exe = std::env::current_exe()?;
    if atlas_host::service::hostd::for_dir(&dir, &exe).is_some_and(|s| s.installed()) {
        return atlas_host::client::ensure_in(&dir, &exe, "cli").await;
    }
    Err(anyhow!(t!("cmd_hostd_not_running_desktop")))
}

/// The lab's own directory under the main hostd dir, unless `--dir` names one.
fn lab_dir(main: &std::path::Path, explicit: Option<PathBuf>) -> PathBuf {
    explicit.unwrap_or_else(|| main.join(atlas_host::lab::DIR_NAME))
}

impl HostdArgs {
    fn is_service_command(&self) -> bool {
        self.supervise || self.install_service || self.remove_service || self.json
    }

    /// `--supervise`, `--install-service`, `--remove-service` and `--check --json`.
    async fn service_command(&self, dir: &std::path::Path) -> Result<()> {
        if self.supervise {
            return atlas_host::service::hostd::supervise(dir, &std::env::current_exe()?).await;
        }
        if self.install_service {
            return install_service(dir).await;
        }
        if self.remove_service {
            service_for(dir)?.remove().map_err(service_error)?;
            println!("{}", t!("cmd_hostd_service_removed"));
            return Ok(());
        }
        check_json(dir, env!("CARGO_PKG_VERSION")).await
    }
}

impl AtlasCommand for HostdArgs {
    async fn run(self) -> Result<()> {
        let explicit_dir = self.dir.is_some();
        let main_dir = paths::base();
        // `--lab`: this command's dir is the lab's (`<main>/lab`); the main one is `$ATLAS_HOSTD_DIR`/`~/.atlas`.
        let dir = if self.lab {
            lab_dir(&main_dir, self.dir.clone())
        } else {
            self.dir.clone().unwrap_or(main_dir.clone())
        };
        // `ATLAS_MOBILE_RELAY=0`: Atlas Mobile on direct addresses only (LAN, tests).
        let no_mobile_relay = std::env::var("ATLAS_MOBILE_RELAY").is_ok_and(|v| v == "0");
        // `ATLAS_MOBILE_LOOPBACK=1`: Atlas Mobile listens on loopback only (tests; no firewall prompt on a Mac).
        let mobile_loopback = std::env::var("ATLAS_MOBILE_LOOPBACK").is_ok_and(|v| v == "1");
        let crew_host = std::env::var("ATLAS_CREW_HOST").as_deref() == Ok("1");
        let (isolation, isolation_fault) = atlas_host::server::detect_isolation(crew_host);
        if self.is_service_command() {
            return self.service_command(&dir).await;
        }
        if let Some(sock) = self.takeover {
            // An old hostd started this process to replace it. Where hostd belongs to the OS service, the successor
            // is started there and this process only forwards the hand-over.
            #[cfg(unix)]
            if !self.supervised && atlas_host::service::hostd::relay(&dir, &sock).await {
                return Ok(());
            }
            return atlas_host::server::serve_with(
                &dir,
                atlas_host::server::ServeOpts {
                    takeover: Some(sock),
                    lab: None,
                    no_mobile_relay,
                    mobile_loopback,
                    crew_host,
                    isolation,
                    isolation_fault,
                    registry: Some(atlas_host::server::desktop_registry()),
                    ..Default::default()
                },
            )
            .await;
        }
        let bundled = env!("CARGO_PKG_VERSION");
        let hint = if explicit_dir {
            format!(" --dir {}", dir.display())
        } else {
            String::new()
        };
        if self.check {
            return match snapshot(&dir).await {
                None => {
                    println!(
                        "{}",
                        t!(
                            "cmd_hostd_check_not_running",
                            dir = dir.display().to_string()
                        )
                    );
                    std::process::exit(1);
                }
                Some((_, s)) => match check_report(&s, bundled, &hint) {
                    None => {
                        println!("{}", t!("cmd_hostd_current", version = bundled));
                        Ok(())
                    }
                    Some(r) => {
                        println!("{r}");
                        std::process::exit(3);
                    }
                },
            };
        }
        if self.reconcile {
            reconcile_host(&dir, bundled, parse_choice(&self.choice), interactive()).await?;
            return Ok(());
        }
        if self.restart {
            restart_host(&dir, bundled).await?;
            return Ok(());
        }
        if self.crew_capabilities {
            let v = atlas_host::crew::capabilities_json(&dir, self.capabilities_of)?;
            println!("{}", serde_json::to_string_pretty(&v)?);
            return Ok(());
        }
        if self.crew_value {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let since = atlas_host::crew::since_from(&self.since, now).map_err(|e| anyhow!(e))?;
            let until = self.until.unwrap_or(now);
            let report = match HostClient::connect_dir(&dir, "cli").await {
                Ok(c) => {
                    let (kind, id) = match self.scope.split_once(':') {
                        Some((k, i)) => (k, Some(i)),
                        None => (self.scope.as_str(), None),
                    };
                    c.call(
                        "crew_value",
                        json!({"since": since, "until": until, "scope": kind, "id": id, "lookup": !self.no_lookup}),
                    )
                    .await?
                }
                Err(_) => atlas_host::crew::value_from_files(&dir, since, until, &self.scope)
                    .map_err(|e| anyhow!(e))?,
            };
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        if self.crew_export {
            let mut out = std::io::stdout().lock();
            let m = atlas_host::crew::export_archive(
                &dir,
                &self.crewmates,
                &self.groups,
                self.with_secrets,
                &mut out,
            )?;
            // Stdout is the archive: the summary goes to stderr.
            eprintln!("{}", t!("cmd_hostd_exported", count = m.crewmates.len()));
            return Ok(());
        }
        if self.audit_tool {
            let mut request = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin().lock(), &mut request)?;
            print!("{}", atlas_host::crew::audit_tool::run(&dir, &request)?);
            return Ok(());
        }
        if self.crew_import {
            let r = atlas_host::crew::import_archive(&dir, std::io::stdin().lock(), self.rename)?;
            for i in &r.imported {
                let line = if i.old_id != i.new_id {
                    t!(
                        "cmd_hostd_imported_renamed",
                        name = &i.name,
                        new_id = &i.new_id,
                        old_id = &i.old_id
                    )
                } else {
                    t!("cmd_hostd_imported", name = &i.name, new_id = &i.new_id)
                };
                println!("{line}");
            }
            for g in &r.groups {
                let line = if g.old_id != g.new_id {
                    t!(
                        "cmd_hostd_imported_group_renamed",
                        name = &g.name,
                        new_id = &g.new_id,
                        old_id = &g.old_id
                    )
                } else if g.old_name != g.name {
                    t!(
                        "cmd_hostd_imported_group_renamed_name",
                        name = &g.name,
                        new_id = &g.new_id,
                        old_name = &g.old_name
                    )
                } else {
                    t!(
                        "cmd_hostd_imported_group",
                        name = &g.name,
                        new_id = &g.new_id
                    )
                };
                println!("{line}");
            }
            for team in r.teams.iter().filter(|t| t.had_policy) {
                println!(
                    "{}",
                    t!(
                        "cmd_hostd_imported_team_policy",
                        name = &team.name,
                        new_id = &team.new_id
                    )
                );
            }
            return Ok(());
        }
        if let Some(engine) = &self.crew_login {
            // Signing in as the crew user is the plain `ssh` login; here it is a crewmate's, or an account's.
            if self.login_as.is_none() && self.account.is_none() {
                // i18n-ignore: a hidden flag that `atlas crew login` fills, never typed by a person
                return Err(anyhow!("--crew-login needs --login-as or --account"));
            }
            let account = self.account.as_deref().map(|label| {
                if self.account_remove {
                    super::hostd_login::Account::Remove(label)
                } else if self.account_key_stdin {
                    super::hostd_login::Account::ApiKey(label)
                } else {
                    super::hostd_login::Account::Login(label)
                }
            });
            let code =
                super::hostd_login::run(&dir, engine, self.login_as.as_deref(), account).await?;
            if code != 0 {
                std::process::exit(code);
            }
            return Ok(());
        }
        if let Some(cmd) = &self.crew_call {
            if !CREW_CALLS.contains(&cmd.as_str()) {
                // i18n-ignore: a hidden flag that `atlas crew resources` fills, never typed by a person
                return Err(anyhow!("--crew-call: {cmd} is not a command this runs"));
            }
            let args: Value = match &self.crew_args {
                Some(a) => serde_json::from_str(a)?,
                None => json!({}),
            };
            let c = HostClient::connect_dir(&dir, "cli")
                .await
                .map_err(|_| not_running(&dir))?;
            println!("{}", c.call(cmd, args).await?);
            return Ok(());
        }
        if let Some(action) = &self.crew_secrets {
            return super::hostd_secrets::run(
                &dir,
                action,
                self.secret_owner.as_deref(),
                self.secret_name.as_deref(),
                self.secret_mode.as_deref(),
                self.secret_all,
            )
            .await;
        }
        if let Some(args) = &self.crew_containers {
            let c = HostClient::connect_dir(&dir, "cli")
                .await
                .map_err(|_| not_running(&dir))?;
            let on = match args[1].as_str() {
                "on" => true,
                "off" => false,
                // i18n-ignore: hidden machine interface, read by `atlas crew containers`
                other => bail!("containers: {other:?} is not on or off"),
            };
            let list = c.call("crewmate_list", json!({})).await?;
            let all = list["crewmates"].as_array().or_else(|| list.as_array());
            let found: Vec<&Value> = all
                .into_iter()
                .flatten()
                .filter(|m| {
                    m["id"] == args[0]
                        || m["name"]
                            .as_str()
                            .is_some_and(|n| n.eq_ignore_ascii_case(&args[0]))
                })
                .collect();
            let [one] = found.as_slice() else {
                // i18n-ignore: hidden machine interface, read by `atlas crew containers`
                bail!(
                    "containers: {} crewmates match {:?} (use the id)",
                    found.len(),
                    args[0]
                );
            };
            let id = one["id"].as_str().unwrap_or_default().to_string();
            let reply = c
                .call("crewmate_limits_set", json!({"id": id, "containers": on}))
                .await?;
            println!(
                "{}",
                json!({"id": id, "name": one["name"], "containers": on, "limits": reply["limits"]})
            );
            return Ok(());
        }
        if self.mobile_pair {
            let c = HostClient::connect_dir(&dir, "cli")
                .await
                .map_err(|_| not_running(&dir))?;
            println!("{}", pair_invite(&c).await?);
            return Ok(());
        }
        if let Some(record) = &self.crew_toolchain_record {
            let args: Value = serde_json::from_str(record)?;
            let c = HostClient::connect_dir(&dir, "cli")
                .await
                .map_err(|_| not_running(&dir))?;
            c.call("crew_toolchain_record", args).await?;
            return Ok(());
        }
        if self.crew_pause || self.crew_resume {
            let c = HostClient::connect_dir(&dir, "cli")
                .await
                .map_err(|_| not_running(&dir))?;
            c.call(
                if self.crew_pause {
                    "crew_pause"
                } else {
                    "crew_resume"
                },
                json!({}),
            )
            .await?;
            println!(
                "{}",
                if self.crew_pause {
                    t!("cmd_hostd_crew_paused")
                } else {
                    t!("cmd_hostd_crew_resumed")
                }
            );
            return Ok(());
        }
        if let Some(by) = self.announce_upgrade {
            let c = HostClient::connect_dir(&dir, "cli")
                .await
                .map_err(|_| not_running(&dir))?;
            c.call(
                "upgrade_announce",
                json!({"to": env!("CARGO_PKG_VERSION"), "by": by}),
            )
            .await?;
            return Ok(());
        }
        if self.stop || self.status || self.upgrade {
            let c = HostClient::connect_dir(&dir, "cli")
                .await
                .map_err(|_| not_running(&dir))?;
            if self.stop {
                c.call("shutdown", json!({})).await?;
                println!("{}", t!("cmd_hostd_stopped"));
            } else if self.upgrade {
                let exe = std::env::current_exe()?;
                let r = c
                    .call("upgrade", json!({"exe": exe.to_string_lossy()}))
                    .await?;
                println!(
                    "{}",
                    t!(
                        "cmd_hostd_upgraded_kept",
                        count = r["handed_off"].as_u64().unwrap_or(0)
                    )
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&c.call("info", json!({})).await?)?
                );
            }
            return Ok(());
        }
        atlas_host::server::serve_with(
            &dir,
            atlas_host::server::ServeOpts {
                takeover: None,
                no_mobile_relay,
                mobile_loopback,
                crew_host,
                isolation,
                isolation_fault,
                lab: self.lab.then_some(main_dir),
                registry: Some(atlas_host::server::desktop_registry()),
                ..Default::default()
            },
        )
        .await
    }
}

#[derive(Debug, Subcommand)]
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
}

/// Quiet period after which a terminal counts as idle.
const IDLE_QUIET: Duration = Duration::from_secs(2);

impl AtlasCommand for TermArgs {
    async fn run(self) -> Result<()> {
        // With the app open, go through it: it routes to SSH hosts and knows agent state.
        if super::wt::desktop_running() {
            return self.via_desktop();
        }
        let c = term_host().await?;
        let out = |v: &Value, human: &dyn Fn(&Value)| {
            if self.json {
                println!("{v}");
            } else {
                human(v);
            }
        };
        match &self.command {
            TermCommands::Ls => {
                let v = c.call("pty_list", json!({})).await?;
                out(&v["ptys"], &|ptys| {
                    for p in ptys.as_array().into_iter().flatten() {
                        let state = match &p["exited"] {
                            Value::Null => "running".to_string(),
                            e => format!("exited {}", e["code"]),
                        };
                        let argv: Vec<&str> = p["argv"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect();
                        println!(
                            "{}  {:<10}  {}  {}  {}",
                            p["pty"].as_str().unwrap_or(""),
                            state,
                            p["cwd"].as_str().unwrap_or(""),
                            argv.join(" "),
                            p["title"].as_str().unwrap_or("")
                        );
                    }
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
                c.call("pty_write", json!({"pty": pty, "data": B64.encode(s)}))
                    .await?;
                out(&json!({}), &|_| {});
            }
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
        match &self.command {
            TermCommands::Ls => {
                let v = call("terminal_list", json!({}), t)?;
                print(&v, &|v| {
                    for x in v.as_array().into_iter().flatten() {
                        println!(
                            "{}  {:8}  {}  {}",
                            x["pty"].as_str().unwrap_or(""),
                            x["state"].as_str().unwrap_or("-"),
                            x["worktree"].as_str().unwrap_or(""),
                            x["label"].as_str().unwrap_or("")
                        );
                    }
                });
            }
            TermCommands::Read { pty, lines } => {
                let v = call("terminal_read", json!({"pty": pty, "lines": lines}), t)?;
                print(&v, &|v| println!("{}", v["text"].as_str().unwrap_or("")));
            }
            TermCommands::Send { pty, text, enter } => {
                call(
                    "terminal_send",
                    json!({"pty": pty, "text": text, "enter": enter}),
                    t,
                )?;
                print(&json!({}), &|_| {});
            }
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

/// The refusal of `term kill` when ending `pty` would lose work (`pty_running`; no answer is no permission).
fn refusal(pty: &str, running: Option<&Value>) -> Option<Value> {
    let r = running.filter(|r| r["loses"].is_boolean());
    if r.is_some_and(|r| r["loses"] == false) {
        return None;
    }
    let known = r.is_some_and(|r| r["known"] == true);
    let mut args = r.cloned().unwrap_or_else(|| json!({}));
    args["pty"] = json!(pty);
    let code = if known {
        "term.would_lose"
    } else {
        "term.unknown_loss"
    };
    let message = "not closed: ending this terminal would lose work; --force ends it anyway";
    Some(json!({"code": code, "args": args, "message": message}))
}

/// Exit with [`refusal`] when there is one.
fn refuse_loss(pty: &str, running: Option<&Value>, json_output: bool) {
    let Some(no) = refusal(pty, running) else {
        return;
    };
    if json_output {
        println!("{no}");
    } else {
        let a = &no["args"];
        let line = if no["code"] == "term.would_lose" {
            t!(
                "cmd_hostd_term_would_lose",
                name = a["name"].as_str().unwrap_or(pty),
                helpers = a["helpers"].as_u64().unwrap_or(0),
                commands = a["command_count"].as_u64().unwrap_or(0)
            )
        } else {
            t!("cmd_hostd_term_unknown_loss", pty = pty)
        };
        eprintln!("{line}");
        for command in a["commands"].as_array().into_iter().flatten() {
            eprintln!("  {}", command.as_str().unwrap_or_default());
        }
    }
    std::process::exit(3);
}

#[cfg(test)]
mod refusal_tests {
    use super::*;

    #[test]
    fn a_terminal_with_helpers_is_refused_with_a_code_and_one_that_loses_nothing_is_not() {
        let busy = json!({"loses": true, "known": true, "name": "omp", "helpers": 6, "command_count": 1});
        let no = refusal("abc", Some(&busy)).unwrap();
        assert_eq!(no["code"], "term.would_lose");
        assert_eq!((no["args"]["pty"].as_str(), no["args"]["helpers"].as_u64()), (Some("abc"), Some(6)));
        assert!(refusal("abc", Some(&json!({"loses": false, "known": true}))).is_none());
        // A hostd that cannot say is not a hostd saying nothing runs.
        assert_eq!(refusal("abc", None).unwrap()["code"], "term.unknown_loss");
    }
}

async fn wait(c: &HostClient, pty: &str, idle: bool) -> Result<Value> {
    let mut ev = c.events();
    let info = c
        .call("pty_attach", json!({"pty": pty, "replay": false}))
        .await?;
    if let Some(code) = info["exited"].as_object() {
        return Ok(json!({"state": "exit", "code": code.get("code")}));
    }
    loop {
        let next = if idle {
            match tokio::time::timeout(IDLE_QUIET, ev.recv()).await {
                Ok(r) => r,
                Err(_) => return Ok(json!({"state": "idle"})),
            }
        } else {
            ev.recv().await
        };
        let Ok(e) = next else {
            return Err(anyhow!(t!("cmd_hostd_disconnected")));
        };
        if e["pty"] != pty && e["ev"] != "disconnected" {
            continue;
        }
        match e["ev"].as_str() {
            Some("pty_exit") => return Ok(json!({"state": "exit", "code": e["code"]})),
            Some("disconnected") => return Err(anyhow!(t!("cmd_hostd_disconnected"))),
            _ => {}
        }
    }
}
