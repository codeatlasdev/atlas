//! Crew server registry: `~/.atlas/desktop/crew-servers.json`.
//!
//! Crew servers are remote machines running `atlas hostd` under the `atlas-crew` systemd unit
//! (installed via `atlas crew install`). They are also persisted in `settings.sshHosts` so the
//! existing `remote::keep` reconnection loop handles them automatically on startup.

use atlas_core::sys::CommandExt as _;
use std::path::PathBuf;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt as _, BufReader};

use crate::crew_ssh::ConnectError;
use atlas_i18n::{t, t_in};

/// The SSH address the user installed a crew server with (`ubuntu@host`, plus the port when it is not 22, plus the
/// private key FILE they picked for it, when they did).
///
/// This is an address, like a `Host` entry in `~/.ssh/config`: never a password or the contents of a key (the key
/// is a path to a file of this computer; the account and sudo passwords go to the CLI once and are not kept). The
/// crew service user in [`CrewServer::host`] cannot `sudo`, and `atlas crew browsers install|status` need an
/// account that can, so Settings reads it from here instead of asking every time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminAddress {
    pub target: String,
    /// Absent for the default port 22.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The private key file picked with "Choose another key" (`ssh -i`); absent when ssh finds the key by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
}

impl AdminAddress {
    /// The port 22 and "no port" are the same address, and an empty key path is no key: keep one spelling in the file.
    fn normalized(self) -> Self {
        Self {
            port: self.port.filter(|&p| p != 22),
            identity: self.identity.filter(|i| !i.is_empty()),
            ..self
        }
    }
}

/// How this desktop reaches a crew server.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    /// The owner's install and admin path: `ssh` to the crew user, a tunnel to its hostd.
    #[default]
    Ssh,
    /// A paired device of the server (`atlas_host::mobile::dial`): no ssh, no shell, scopes decide every command.
    Iroh,
}

impl Transport {
    fn is_ssh(&self) -> bool {
        *self == Self::Ssh
    }
}

/// An entry in the crew-servers registry.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CrewServer {
    /// SSH target, e.g. `atlas-crew@server` (a server installed as "Atlas Bot" is `atlas-bot@server`).
    pub host: String,
    /// Human-readable label shown in the sidebar.
    pub name: String,
    /// The ssh port of the server; absent for the default 22 and for servers added before the field existed
    /// (a port from `~/.ssh/config` still applies to those).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The picked private key file the server is reached with (every ssh call of the desktop and of the relay);
    /// absent when ssh finds the key by itself. Follows the admin address, like the port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// The admin address the server was installed with. Absent for servers added before this field existed
    /// (and for servers added by hand, until the user types one in Settings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminAddress>,
    /// `ssh` (absent in the file: every server added before this field) or `iroh`. An iroh entry's `host` is the
    /// server's node id, and the desktop reaches it with this computer's own key (`crew_iroh.rs`).
    #[serde(default, skip_serializing_if = "Transport::is_ssh")]
    pub transport: Transport,
    /// The server's hostd node id, learned when a phone invite was made for an ssh entry. It is how one server that
    /// is reached both ways stays one entry (`iroh` below).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Where an iroh connection finds the server: its node id, the addresses and the relay of the pairing link.
    /// Present on an iroh entry; on an ssh entry only when this computer also joined it that way (the owner's
    /// second path: ssh stays the one that is used).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iroh: Option<atlas_host::mobile::dial::Target>,
}

impl CrewServer {
    /// The key the webview and the host hub know it by: `ssh:<host>` or `iroh:<node id>`.
    pub fn key(&self) -> String {
        host_key(self.transport, &self.host)
    }

    /// The server's node id, when known.
    pub fn node_id(&self) -> Option<&str> {
        self.iroh
            .as_ref()
            .map(|t| t.node.as_str())
            .or(self.node.as_deref())
    }
}

/// `ssh:<host>` or `iroh:<node id>`: the routing key of a crew server in the host hub and the webview.
pub fn host_key(transport: Transport, host: &str) -> String {
    match transport {
        Transport::Ssh => format!("ssh:{host}"),
        Transport::Iroh => format!("iroh:{host}"),
    }
}

/// `Some(reason)` when `host_key` is a server this computer reaches over iroh: what needs ssh (install, update,
/// browsers, an engine's sign-in terminal) is the owner's, and the reason names that.
pub fn ssh_only(host_key: &str) -> Result<(), String> {
    ssh_only_in(&load(), host_key)
}

fn ssh_only_in(hosts: &[CrewServer], host_key: &str) -> Result<(), String> {
    let Some(node) = host_key.strip_prefix("iroh:") else {
        return Ok(());
    };
    let name = hosts
        .iter()
        .find(|h| h.transport == Transport::Iroh && h.host == node)
        .map_or(node, |h| h.name.as_str());
    Err(t!("native_crew_owner_only", server = name))
}

pub(crate) fn path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".atlas/desktop/crew-servers.json")
}

pub fn load() -> Vec<CrewServer> {
    load_from(&path())
}

/// [`load`] of the registry at `file`.
pub(crate) fn load_at(file: &std::path::Path) -> Vec<CrewServer> {
    load_from(file)
}

/// The registry after joining the server `target` names over iroh, as `name`. A server already in it (by node id,
/// over ssh or iroh) is returned as it is.
pub(crate) fn with_iroh(
    hosts: &mut Vec<CrewServer>,
    target: atlas_host::mobile::dial::Target,
    name: String,
) -> CrewServer {
    if let Some(e) = hosts
        .iter()
        .find(|h| h.node_id() == Some(target.node.as_str()))
    {
        return e.clone();
    }
    let entry = CrewServer {
        host: target.node.clone(),
        name,
        port: None,
        identity: None,
        admin: None,
        transport: Transport::Iroh,
        node: None,
        iroh: Some(target),
    };
    hosts.push(entry.clone());
    entry
}

/// The registered servers. A file that cannot be parsed is set aside (`crew-servers.json.corrupt-<unix_ms>`, logged)
/// and reads as no servers: the next "add a server" used to overwrite it, taking the only copy of every server's
/// name, port and key path with it.
fn load_from(p: &std::path::Path) -> Vec<CrewServer> {
    use atlas_host::paths::{Loaded, read_json_or_aside};
    match read_json_or_aside(p) {
        Ok(Loaded::Ok(hosts)) => hosts,
        Ok(Loaded::Missing | Loaded::Corrupt(_)) => vec![],
        Err(e) => {
            // i18n-ignore: log
            eprintln!("atlas: cannot read {}: {e}", p.display());
            vec![]
        }
    }
}

fn save(hosts: &[CrewServer]) -> Result<(), String> {
    save_to(&path(), hosts)
}

/// Atomic (temp file, flush, rename): a crash or a full disk mid-save leaves the previous registry, not half of one.
fn save_to(p: &std::path::Path, hosts: &[CrewServer]) -> Result<(), String> {
    let data = serde_json::to_string_pretty(hosts).map_err(|e| e.to_string())?;
    crate::registry::write_atomic(p, &data)
}

/// The registry after registering `host`. An entry that exists keeps its name; a given `admin` replaces its admin
/// address (a re-install with another account) and `None` leaves what is there. `true` when the host is new.
fn with_server(
    hosts: &mut Vec<CrewServer>,
    host: &str,
    name: String,
    admin: Option<AdminAddress>,
) -> (CrewServer, bool) {
    let admin = admin.map(AdminAddress::normalized);
    // The crew user is reached over the sshd the install ran against: that port is the server's.
    let port = admin.as_ref().and_then(|a| a.port);
    let identity = admin.as_ref().and_then(|a| a.identity.clone());
    if let Some(e) = hosts.iter_mut().find(|h| h.host == host) {
        if admin.is_some() {
            e.admin = admin;
            e.port = port;
            e.identity = identity;
        }
        return (e.clone(), false);
    }
    let entry = CrewServer {
        host: host.to_string(),
        name,
        port,
        identity,
        admin,
        transport: Transport::Ssh,
        node: None,
        iroh: None,
    };
    hosts.push(entry.clone());
    (entry, true)
}

/// How to ssh to the crew server `host` (a registry host, or an `ssh:`-prefixed hostd key): its
/// registered port and picked key, or the defaults. The one place the desktop turns a server into an ssh address.
pub fn server_ssh(host: &str) -> atlas_core::ssh::SshTarget {
    server_ssh_in(&load(), host)
}

fn server_ssh_in(hosts: &[CrewServer], host: &str) -> atlas_core::ssh::SshTarget {
    let host = host.strip_prefix("ssh:").unwrap_or(host);
    let entry = hosts.iter().find(|h| h.host == host);
    atlas_core::ssh::SshTarget::new(host, entry.and_then(|h| h.port))
        .with_identity(entry.and_then(|h| h.identity.clone()))
}

/// List all registered crew servers.
#[tauri::command]
pub fn crew_servers_list() -> Vec<CrewServer> {
    load()
}

/// Register a crew server and connect to it immediately.
///
/// The `host` is an SSH target (`user@hostname` or a `~/.ssh/config` alias). It is added
/// to `settings.sshHosts` so `remote::keep` reconnects it on every startup. When the
/// host is already registered, its name is kept; `admin` (the address the install ran
/// against) is stored when given.
#[tauri::command]
pub fn crew_servers_add(
    app: AppHandle,
    host: String,
    name: String,
    admin: Option<AdminAddress>,
) -> Result<CrewServer, String> {
    let _one = REGISTRY_LOCK.lock();
    let mut hosts = load();
    let (entry, is_new) = with_server(&mut hosts, &host, name, admin);
    if is_new {
        // Persist in sshHosts so remote::keep reconnects on startup.
        crate::remote::ssh_add(app, host)?;
    }
    save(&hosts)?;
    Ok(entry)
}

/// Store (or with `None` forget) the admin address of a registered crew server. Same file and write path as the
/// registry itself.
#[tauri::command]
pub fn crew_servers_set_admin(host: String, admin: Option<AdminAddress>) -> Result<(), String> {
    let _one = REGISTRY_LOCK.lock();
    let mut hosts = load();
    set_admin(&mut hosts, &host, admin)?;
    save(&hosts)
}

fn set_admin(
    hosts: &mut [CrewServer],
    host: &str,
    admin: Option<AdminAddress>,
) -> Result<(), String> {
    let e = hosts
        .iter_mut()
        .find(|h| h.host == host)
        .ok_or_else(|| t!("native_crew_not_registered", host = host))?;
    e.admin = admin.map(AdminAddress::normalized);
    e.port = e.admin.as_ref().and_then(|a| a.port);
    e.identity = e.admin.as_ref().and_then(|a| a.identity.clone());
    Ok(())
}

/// Serializes every read-modify-write of the registry: the webview's commands and the iroh keepers (a removal by the
/// server) both write it.
static REGISTRY_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Change the registry at `file` under the lock, saving only when `f` succeeds.
pub(crate) fn edit_at<R>(
    file: &std::path::Path,
    f: impl FnOnce(&mut Vec<CrewServer>) -> Result<R, String>,
) -> Result<R, String> {
    let _one = REGISTRY_LOCK.lock();
    let mut hosts = load_from(file);
    let r = f(&mut hosts)?;
    save_to(file, &hosts)?;
    Ok(r)
}

/// Remove a crew server from the registry and disconnect it. `host` is the registry host: an ssh target, or the node
/// id of an iroh server.
#[tauri::command]
pub fn crew_servers_remove(app: AppHandle, host: String) -> Result<(), String> {
    let gone = edit_at(&path(), |hosts| {
        let gone = hosts.iter().find(|h| h.host == host).cloned();
        hosts.retain(|h| h.host != host);
        Ok(gone)
    })?;
    match gone {
        Some(e) if e.transport == Transport::Iroh => {
            crate::crew_iroh::forget(&app, &e.host);
            Ok(())
        }
        _ => crate::remote::ssh_remove(app, host),
    }
}

/// Record the node id of the ssh server `host` (`mobile_pair_start` says it). When this computer also joined that
/// server over iroh, the two entries are one server: the ssh entry keeps the iroh link and the iroh entry goes.
/// Returns the key of the entry that went, for the webview to drop.
#[tauri::command]
pub fn crew_servers_set_node(
    app: AppHandle,
    host: String,
    node: String,
) -> Result<Option<String>, String> {
    let dropped = edit_at(&path(), |hosts| merge_node(hosts, &host, &node))?;
    if let Some(d) = &dropped {
        crate::crew_iroh::forget(&app, d.host.as_str());
    }
    Ok(dropped.map(|d| d.key()))
}

fn merge_node(
    hosts: &mut Vec<CrewServer>,
    host: &str,
    node: &str,
) -> Result<Option<CrewServer>, String> {
    if !hosts
        .iter()
        .any(|h| h.host == host && h.transport == Transport::Ssh)
    {
        return Err(t!("native_crew_not_registered", host = host));
    }
    let twin = hosts
        .iter()
        .position(|h| h.transport == Transport::Iroh && h.node_id() == Some(node));
    let dropped = twin.map(|i| hosts.remove(i));
    if let Some(e) = hosts
        .iter_mut()
        .find(|h| h.host == host && h.transport == Transport::Ssh)
    {
        e.node = Some(node.to_string());
        if let Some(d) = &dropped {
            e.iroh = d.iroh.clone();
        }
    }
    Ok(dropped)
}

#[derive(Debug, Clone, Serialize)]
pub struct CrewInstallLine {
    pub line: String,
    pub is_err: bool,
}

/// argv of `atlas crew install <target> --yes [--sudo-password-stdin] [--port N] [--identity KEY] [--browsers]`. A
/// password is read from stdin by the CLI, never from argv; port 22 is the CLI's default and is left out; the
/// identity is the PATH of a private key file the user picked, never its contents.
fn install_argv(
    target: &str,
    port: Option<u16>,
    with_password: bool,
    browsers: bool,
    identity: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "install", target, "--yes"]
        .map(String::from)
        .into();
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    if browsers {
        a.push("--browsers".into());
    }
    a
}

/// argv of `atlas crew update <target> [--rollback] [--sudo-password-stdin] [--port N] [--identity KEY]`. No
/// `--version`: the update brings the server to this app's own `atlas`, which is the version the row compares with.
fn update_argv(
    target: &str,
    port: Option<u16>,
    with_password: bool,
    rollback: bool,
    identity: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "update", target].map(String::from).into();
    if rollback {
        a.push("--rollback".into());
    }
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    a
}

/// argv of `atlas crew browsers <verb> <target> [--sudo-password-stdin] [--port N] [--identity KEY]`.
fn browsers_argv(
    verb: &str,
    target: &str,
    port: Option<u16>,
    with_password: bool,
    identity: Option<&str>,
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "browsers", verb, target].map(String::from).into();
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    a
}

/// argv of `atlas crew toolchain sync <target> --channel C [--component X]… [--target T]… [--sudo-password-stdin] [--port N]
/// [--identity KEY]`: the names are hostd's (`crew_toolchain_status`), and the CLI checks them again.
fn toolchain_sync_argv(
    target: &str,
    port: Option<u16>,
    with_password: bool,
    identity: Option<&str>,
    channel: &str,
    components: &[String],
    targets: &[String],
) -> Vec<String> {
    let mut a: Vec<String> = ["crew", "toolchain", "sync", target, "--channel", channel]
        .map(String::from)
        .into();
    for c in components {
        a.extend(["--component".into(), c.clone()]);
    }
    for t in targets {
        a.extend(["--target".into(), t.clone()]);
    }
    if with_password {
        a.push("--sudo-password-stdin".into());
    }
    push_port(&mut a, port);
    push_identity(&mut a, identity);
    a
}

fn push_port(a: &mut Vec<String>, port: Option<u16>) {
    if let Some(p) = port.filter(|&p| p != 22) {
        a.extend(["--port".into(), p.to_string()]);
    }
}

fn push_identity(a: &mut Vec<String>, identity: Option<&str>) {
    if let Some(i) = identity.filter(|i| !i.is_empty()) {
        a.extend(["--identity".into(), i.to_string()]);
    }
}

/// The `atlas` child for `argv`, with the user's shell environment and no colour.
async fn atlas_command(argv: &[String], stdin: Stdio) -> Result<tokio::process::Command, String> {
    let bin = crate::cmds::atlas_bin()?;
    let mut cmd = tokio::process::Command::new(bin);
    cmd.no_window()
        .envs(crate::shell_env::vars_async().await)
        .env("NO_COLOR", "1")
        .args(argv)
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(cmd)
}

/// Run `atlas <argv>`, streaming each output line as `crew://install-line`. When `sudo_password` is given it is
/// piped to the child's stdin (the argv carries `--sudo-password-stdin`), never placed on argv. On failure the
/// error says what kind of failure it was, its last line, and the CLI's own `hint:` when it wrote one.
async fn run_streamed(
    app: AppHandle,
    argv: Vec<String>,
    sudo_password: Option<String>,
    what: &str,
) -> Result<(), ConnectError> {
    let stdin = if sudo_password.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = atlas_command(&argv, stdin)
        .await
        .map_err(ConnectError::other)?
        .spawn()
        .map_err(|e| {
            ConnectError::other(t!("native_updates_cannot_run_atlas", error = e.to_string()))
        })?;
    // Pipe the sudo password to stdin, then drop it, closing the pipe so the child can proceed.
    if let Some(pw) = sudo_password
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(format!("{pw}\n").as_bytes()).await;
    }
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let (out_lines, err_lines) = tokio::join!(
        pump_install(stdout, app.clone(), false),
        pump_install(stderr, app.clone(), true),
    );
    let st = child.wait().await.map_err(|e| {
        ConnectError::other(t!(
            "native_crew_wait_failed",
            program = "atlas",
            error = e.to_string()
        ))
    })?;
    if st.success() {
        return Ok(());
    }
    let lines = if err_lines.is_empty() {
        out_lines
    } else {
        err_lines
    };
    if lines.is_empty() {
        return Err(ConnectError::other(t!(
            "native_crew_command_failed",
            command = what,
            status = st.to_string()
        )));
    }
    Err(ConnectError::from_lines(&lines))
}

/// Run `atlas crew install <target> --yes`, streaming each output line as
/// `crew://install-line` to the frontend. Returns the error message on failure.
/// When `sudo_password` is provided the install runs with `--sudo-password-stdin`;
/// the password is piped to the child's stdin and never placed on argv. `browsers` adds
/// `--browsers` (Playwright's chromium and webkit for the `capture` tool); `identity` is the private key file
/// the user picked (`--identity`), absent when ssh finds the key by itself.
#[tauri::command]
pub async fn crew_server_install(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    browsers: Option<bool>,
    identity: Option<String>,
) -> Result<(), ConnectError> {
    let argv = install_argv(
        &target,
        port,
        sudo_password.is_some(),
        browsers.unwrap_or(false),
        identity.as_deref(),
    );
    run_streamed(app, argv, sudo_password, "atlas crew install").await
}

/// `atlas crew update <target>`, streaming each line as `crew://install-line` like the install. `rollback` restores
/// the binary the last update kept. `target` is the admin address (the account that can `sudo`); the password goes
/// to the CLI's stdin, never argv.
#[tauri::command]
pub async fn crew_server_update(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
    rollback: Option<bool>,
) -> Result<(), ConnectError> {
    let argv = update_argv(
        &target,
        port,
        sudo_password.is_some(),
        rollback.unwrap_or(false),
        identity.as_deref(),
    );
    run_streamed(app, argv, sudo_password, "atlas crew update").await
}

/// What `atlas crew browsers status` found: `ready` when nothing is missing, else one `problems` line per
/// missing piece, as the CLI wrote them (`node: Node 18.19.1 found, need >= 20 …`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct CrewBrowsersStatus {
    pub ready: bool,
    pub problems: Vec<String>,
}

/// Read `atlas crew browsers status` output: exit 0 is ready, exit 1 lists the missing pieces on stdout (each
/// prefixed `✗ `, colour already off); anything else (ssh refused, sudo asks for a password) is the error.
fn parse_browsers_status(
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> Result<CrewBrowsersStatus, String> {
    let lines = |s: &str| -> Vec<String> {
        s.lines()
            .map(|l| l.trim().trim_start_matches('✗').trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    };
    match code {
        Some(0) => Ok(CrewBrowsersStatus {
            ready: true,
            problems: vec![],
        }),
        Some(1) if !lines(stdout).is_empty() => Ok(CrewBrowsersStatus {
            ready: false,
            problems: lines(stdout),
        }),
        _ => {
            let why = lines(stderr)
                .pop()
                .or_else(|| lines(stdout).pop())
                .unwrap_or_else(|| t!("native_crew_browsers_status_failed"));
            Err(why)
        }
    }
}

/// `atlas crew browsers status <target>`: needs the admin SSH target (the one that can `sudo`), not the crew
/// service user.
#[tauri::command]
pub async fn crew_browsers_status(
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
) -> Result<CrewBrowsersStatus, String> {
    let argv = browsers_argv(
        "status",
        &target,
        port,
        sudo_password.is_some(),
        identity.as_deref(),
    );
    let stdin = if sudo_password.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = atlas_command(&argv, stdin)
        .await?
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| t!("native_updates_cannot_run_atlas", error = e.to_string()))?;
    if let Some(pw) = sudo_password
        && let Some(mut stdin) = child.stdin.take()
    {
        let _ = stdin.write_all(format!("{pw}\n").as_bytes()).await;
    }
    // A server that never answers must not leave the row on "Checking…".
    let out = tokio::time::timeout(
        std::time::Duration::from_secs(120),
        child.wait_with_output(),
    )
    .await
    .map_err(|_| t!("native_remote_no_answer", target = &target, seconds = 120))?
    .map_err(|e| {
        t!(
            "native_crew_wait_failed",
            program = "atlas",
            error = e.to_string()
        )
    })?;
    parse_browsers_status(
        out.status.code(),
        &atlas_tui::runtime::text::strip_ansi(&String::from_utf8_lossy(&out.stdout)),
        &atlas_tui::runtime::text::strip_ansi(&String::from_utf8_lossy(&out.stderr)),
    )
}

/// `atlas crew browsers install <target>`, streaming each line as `crew://install-line` like the server install.
#[tauri::command]
pub async fn crew_browsers_install(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
) -> Result<(), String> {
    let argv = browsers_argv(
        "install",
        &target,
        port,
        sudo_password.is_some(),
        identity.as_deref(),
    );
    run_streamed(app, argv, sudo_password, "atlas crew browsers install")
        .await
        .map_err(|e| e.detail)
}

/// `atlas crew toolchain sync <target> --channel …`, streaming each line as `crew://install-line` like the browsers' install.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn crew_toolchain_sync(
    app: AppHandle,
    target: String,
    port: Option<u16>,
    sudo_password: Option<String>,
    identity: Option<String>,
    channel: String,
    components: Vec<String>,
    targets: Vec<String>,
) -> Result<(), String> {
    let argv = toolchain_sync_argv(
        &target,
        port,
        sudo_password.is_some(),
        identity.as_deref(),
        &channel,
        &components,
        &targets,
    );
    run_streamed(app, argv, sudo_password, "atlas crew toolchain sync")
        .await
        .map_err(|e| e.detail)
}

/// Lines of a failed run kept to read its error from: the error and its `caused by:` chain are at the end.
const KEPT_LINES: usize = 80;

/// Emit each line of `rd` as `crew://install-line`; the last [`KEPT_LINES`] non-empty ones are returned.
async fn pump_install<R: tokio::io::AsyncRead + Unpin>(
    rd: R,
    app: AppHandle,
    is_err: bool,
) -> Vec<String> {
    let mut lines = BufReader::new(rd).lines();
    let mut kept = std::collections::VecDeque::new();
    while let Ok(Some(l)) = lines.next_line().await {
        let clean = atlas_tui::runtime::text::strip_ansi(&l);
        if !clean.trim().is_empty() {
            if kept.len() == KEPT_LINES {
                kept.pop_front();
            }
            kept.push_back(clean.clone());
        }
        let _ = app.emit(
            "crew://install-line",
            CrewInstallLine {
                line: clean,
                is_err,
            },
        );
    }
    kept.into()
}

// ─── SSH key helpers ─────────────────────────────────────────────────────────

/// The servers in the user's `~/.ssh/config`, each resolved by `ssh -G` (effective user, host name, port, key), for
/// the picker of "Add a crew server". Never an error: no file, an unreadable one or no `ssh` is an empty list and the
/// free-text field stays. Runs off the main thread: it spawns up to eight `ssh -G` at a time, each bounded to 5 s.
#[tauri::command]
pub async fn ssh_hosts_list() -> Vec<atlas_core::ssh_config::SshHost> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    tokio::task::spawn_blocking(move || atlas_core::ssh_config::list_hosts(&home))
        .await
        .unwrap_or_default()
}

// ─── per-agent ship helpers ───────────────────────────────────────────────────

/// Per-agent installation and authentication status on a crew server.
#[derive(Debug, Clone, Serialize)]
pub struct AgentShipStatus {
    pub installed: bool,
    pub signed_in: bool,
}

/// Check whether an agent is installed and signed in on a crew server.
/// `host_key` is the full key, e.g. `"ssh:atlas-crew@136.148.72.141"`.
/// The SSH target is derived by stripping the `"ssh:"` prefix.
#[tauri::command]
pub async fn crew_agent_check(
    host_key: String,
    agent_id: String,
) -> Result<AgentShipStatus, String> {
    ssh_only(&host_key)?;
    let target = server_ssh(&host_key);
    crate::remote::valid_alias(&target.target)?;
    let script =
        check_script(&agent_id).ok_or_else(|| t!("native_crew_unknown_agent", id = &agent_id))?;
    let ssh = tokio::process::Command::new("ssh")
        .no_window()
        .args(target.exec_argv(&script))
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    // A check that never answers must not leave the row on "Checking…": give up and say so.
    let out = tokio::time::timeout(std::time::Duration::from_secs(45), ssh)
        .await
        .map_err(|_| {
            t!(
                "native_remote_no_answer",
                target = &target.target,
                seconds = 45
            )
        })?
        .map_err(|e| {
            t!(
                "native_remote_spawn_failed",
                program = "ssh",
                error = e.to_string()
            )
        })?;
    if !out.status.success() && out.stdout.is_empty() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut parts = stdout.trim().splitn(2, '\t');
    let installed = parts.next().unwrap_or("0") == "1";
    let signed_in = parts.next().unwrap_or("0") == "1";
    Ok(AgentShipStatus {
        installed,
        signed_in,
    })
}

/// Install an agent on a crew server, streaming each line as `crew://install-line` event.
/// `host_key` is the full key, e.g. `"ssh:atlas-crew@136.148.72.141"`.
#[tauri::command]
pub async fn crew_agent_install(
    app: AppHandle,
    host_key: String,
    agent_id: String,
) -> Result<(), String> {
    ssh_only(&host_key)?;
    let target = server_ssh(&host_key);
    crate::remote::valid_alias(&target.target)?;
    let script =
        install_script(&agent_id).ok_or_else(|| t!("native_crew_no_installer", id = &agent_id))?;
    let full_cmd = install_command(&script);
    let mut child = tokio::process::Command::new("ssh")
        .no_window()
        .args(target.exec_argv(&full_cmd))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| {
            t!(
                "native_remote_spawn_failed",
                program = "ssh",
                error = e.to_string()
            )
        })?;
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let app2 = app.clone();
    tokio::spawn(pump_install(stdout, app2, false));
    tokio::spawn(pump_install(stderr, app.clone(), true));
    let status = child.wait().await.map_err(|e| {
        t!(
            "native_crew_wait_failed",
            program = "ssh",
            error = e.to_string()
        )
    })?;
    if !status.success() {
        return Err(t!(
            "native_crew_agent_install_failed",
            id = &agent_id,
            code = status.code().unwrap_or(-1)
        ));
    }
    Ok(())
}

/// Shell script that checks install+auth for `agent_id`. Returns tab-separated "0/1\t0/1\n".
fn check_script(agent_id: &str) -> Option<String> {
    let bin = atlas_core::agents::get(agent_id)?.bin.as_str();
    // How each CLI says it is signed in (the same status commands hostd's `engine_login::ENGINES` runs).
    let auth_check = match agent_id {
        "omp" => r#"omp auth export 2>/dev/null | grep -q '"providerType"' && signed_in=1 || true"#,
        "claude" => r#"claude auth status >/dev/null 2>&1 && signed_in=1 || true"#,
        "codex" => r#"codex login status >/dev/null 2>&1 && signed_in=1 || true"#,
        "opencode" => {
            r#"_oc=$(opencode auth list 2>/dev/null); [ -n "$_oc" ] && ! echo "$_oc" | grep -q '0 credentials' && signed_in=1 || true"#
        }
        _ => return None,
    };
    Some(format!(
        concat!(
            // The agents' `PATH` is exported by the ssh helper (`SshTarget::exec_argv`).
            r#"bin=0; command -v {bin} >/dev/null 2>&1 && bin=1; "#,
            r#"signed_in=0; "#,
            r#"if [ "$bin" = "1" ]; then {auth_check}; "#,
            r#"  ef="$HOME/.atlas/agent-env/{id}.env"; "#,
            r#"  [ "$signed_in" = "0" ] && [ -f "$ef" ] && grep -qE '^[A-Z_]+=.' "$ef" 2>/dev/null && signed_in=1 || true; "#,
            r#"fi; "#,
            r#"printf '%s\t%s\n' "$bin" "$signed_in""#
        ),
        bin = bin,
        auth_check = auth_check,
        id = agent_id,
    ))
}

/// The remote command of an agent install: `script` in an interactive-login shell, so `~/.bashrc` and installers
/// that source it work.
fn install_command(script: &str) -> String {
    format!("bash -lc {}", atlas_core::ssh::shq(script))
}

/// The agent's own installer, then `atlas setup <agent> --apply`: without Atlas's hooks the agent never reports
/// "done" to hostd, so every crewmate task sat on "Working" until the 2 h timeout.
fn install_script(agent_id: &str) -> Option<String> {
    let def = atlas_core::agents::get(agent_id)?;
    // A crewmate's omp runs in a pane nobody watches: its first-run wizard ("↑/↓ select · ⏎ confirm") waited
    // for a key forever and the task sat on "Working". Mark the wizard done for atlas-bot only (never on the
    // user's Mac, where the wizard is omp's real onboarding).
    const OMP_WIZARD_DONE: &str = r#"mkdir -p "$HOME/.omp/agent" && f="$HOME/.omp/agent/config.yml" && touch "$f" && chmod 600 "$f" && { grep -q '^setupVersion:' "$f" || echo 'setupVersion: 2' >> "$f"; }"#;
    let (install, setup) = (
        if def.id == "omp" {
            format!("{} && {OMP_WIZARD_DONE}", def.install)
        } else {
            def.install.clone()
        },
        def.setup.as_str(),
    );
    // The installer may have created new dirs: export the agents' PATH again before `atlas setup`.
    Some(format!(
        "{install} && {} && atlas setup {setup} --apply </dev/null",
        atlas_core::ssh::PATH_EXPORT
    ))
}

/// The `ssh -t` argv of an engine's sign-in terminal on crew server `host_key`: its registered port
/// and the agents' `PATH`, the same helper every other ssh call here goes through. The page opens
/// the pty with it, so the sign-in cannot reach a server another way than the check does.
#[tauri::command]
pub fn crew_signin_argv(host_key: String, command: String) -> Result<Vec<String>, String> {
    ssh_only(&host_key)?;
    let t = server_ssh(&host_key);
    crate::remote::valid_alias(&t.target)?;
    Ok(t.terminal_argv(&command))
}

// ─── provider probe ──────────────────────────────────────────────────────────

/// Call `<base_url>/models` from the desktop to test a custom gateway.
///
/// Uses `curl` so no new Rust dep is needed and the request goes from the
/// desktop process, bypassing the webview CSP.  The API key is passed in the
/// Authorization header and never written to stdout, stderr, or argv (we build
/// the header value as a Rust `String` and pass it directly as an arg; it
/// briefly appears in the process arg list on the local Mac, which is
/// acceptable for a desktop-only connection-test command).
///
/// Returns the list of model IDs on success, or an error string describing the
/// HTTP status / connection failure.
#[tauri::command]
pub async fn provider_probe(base_url: String, api_key: String) -> Result<Vec<String>, String> {
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let auth = format!("Authorization: Bearer {api_key}");

    let out = tokio::process::Command::new("curl")
        .no_window()
        .args(["-sf", "-m", "15", "-H", &auth, "-w", "\n%{http_code}", &url])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .await
        .map_err(|e| {
            t!(
                "native_remote_spawn_failed",
                program = "curl",
                error = e.to_string()
            )
        })?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);

    // curl appends `\n<status_code>` via `-w "\n%{http_code}"`.
    let (body, status_str) = stdout.rsplit_once('\n').unwrap_or(("", stdout.as_ref()));
    let status: u16 = status_str.trim().parse().unwrap_or(0);

    if status == 0 {
        // curl itself failed (DNS, TLS, timeout …).
        let detail = stderr.trim();
        return Err(probe_failure(if detail.is_empty() {
            ProbeFailure::Unreachable(&url)
        } else {
            ProbeFailure::Connection(detail)
        }));
    }
    if status == 401 || status == 403 {
        return Err(probe_failure(ProbeFailure::KeyRefused(status)));
    }
    if status != 200 {
        return Err(probe_failure(ProbeFailure::Status(status)));
    }

    // Parse model list.  Supports the OpenAI { data: [{id}] } shape and the
    // Anthropic { models: [{id}] } shape.
    let val: serde_json::Value =
        serde_json::from_str(body.trim()).map_err(|_| probe_failure(ProbeFailure::NotJson))?;

    let ids: Vec<String> = if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        arr.iter()
            .filter_map(|m| m.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .collect()
    } else if let Some(arr) = val.get("models").and_then(|v| v.as_array()) {
        arr.iter()
            .filter_map(|m| m.get("id").and_then(|v| v.as_str()).map(str::to_string))
            .collect()
    } else {
        vec![]
    };

    Ok(ids)
}

/// Why a gateway test failed, before it is worded.
enum ProbeFailure<'a> {
    /// curl failed without a message.
    Unreachable(&'a str),
    /// curl failed with one (DNS, TLS, timeout), kept as it is.
    Connection(&'a str),
    /// 401 or 403.
    KeyRefused(u16),
    /// Any other status than 200.
    Status(u16),
    NotJson,
}

fn probe_failure(f: ProbeFailure<'_>) -> String {
    probe_failure_in(atlas_i18n::lang(), f)
}

fn probe_failure_in(lang: &str, f: ProbeFailure<'_>) -> String {
    match f {
        ProbeFailure::Unreachable(url) => t_in!(lang, "native_crew_probe_unreachable", url = url),
        ProbeFailure::Connection(detail) => {
            t_in!(lang, "native_crew_probe_connection", detail = detail)
        }
        ProbeFailure::KeyRefused(status) => {
            t_in!(
                lang,
                "native_crew_probe_key_refused",
                status = u32::from(status)
            )
        }
        ProbeFailure::Status(status) => {
            t_in!(lang, "native_crew_probe_status", status = u32::from(status))
        }
        ProbeFailure::NotJson => t_in!(lang, "native_crew_probe_not_json"),
    }
}

// ─── tests ────────────────────────────────────────────────────────────────────

/// Compares `live` with `testdata/crew/<name>`, the folder of the crew contract fixtures every client reads (written by
/// `atlas-host`'s crew tests and by these); with `UPDATE_FIXTURES=1` the file is written first.
#[cfg(test)]
pub(crate) fn contract_fixture(name: &str, live: &serde_json::Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/crew")
        .join(name);
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, serde_json::to_string_pretty(live).unwrap() + "\n").unwrap();
    }
    let committed: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("{name} missing: run with UPDATE_FIXTURES=1")),
    )
    .unwrap();
    assert_eq!(
        &committed, live,
        "{name} is stale: re-run with UPDATE_FIXTURES=1"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admin(target: &str, port: Option<u16>) -> Option<AdminAddress> {
        Some(AdminAddress {
            target: target.into(),
            port,
            identity: None,
        })
    }

    /// `crew-servers.json` exactly as the desktop wrote it before `admin` existed: the old two-field struct,
    /// serialized the way `save` always did. `UPDATE_FIXTURES=1` rewrites it.
    fn pre_admin_registry() -> std::path::PathBuf {
        #[derive(Serialize)]
        struct Before {
            host: String,
            name: String,
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/fixtures/crew-servers-before-admin.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            let old = [
                Before {
                    host: "atlas-crew@10.0.0.5".into(),
                    name: "Ship".into(),
                },
                Before {
                    host: "atlas-bot@legacy.example.com".into(),
                    name: "Old Atlas Bot server".into(),
                },
            ];
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, serde_json::to_string_pretty(&old).unwrap()).unwrap();
        }
        path
    }

    // Servers added before `admin` existed keep loading, keep their names, and have no admin address (Settings
    // asks once). Nothing is rewritten by loading.
    #[test]
    fn a_registry_from_before_admin_loads_and_has_no_admin() {
        let hosts = load_from(&pre_admin_registry());
        assert_eq!(
            hosts.len(),
            2,
            "the old file must load, not fall back to empty"
        );
        assert_eq!(hosts[0].host, "atlas-crew@10.0.0.5");
        assert_eq!(hosts[1].name, "Old Atlas Bot server");
        assert!(hosts.iter().all(|h| h.admin.is_none()));
    }

    // The install records the address the user typed, on the real registry serializer: `admin` is
    // `{target, port?}`, port 22 is spelled as none, and the file holds nothing else about the install.
    #[test]
    fn adding_a_server_records_the_admin_address_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let mut hosts = load_from(&file);
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", Some(2222)),
        );
        with_server(
            &mut hosts,
            "atlas-crew@b",
            "b".into(),
            admin("ubuntu@b", Some(22)),
        );
        with_server(&mut hosts, "atlas-crew@c", "c".into(), None);
        save_to(&file, &hosts).unwrap();

        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            written,
            serde_json::json!([
                {"host": "atlas-crew@srv", "name": "srv", "port": 2222, "admin": {"target": "ubuntu@srv", "port": 2222}},
                {"host": "atlas-crew@b", "name": "b", "admin": {"target": "ubuntu@b"}},
                {"host": "atlas-crew@c", "name": "c"},
            ])
        );
        assert_eq!(load_from(&file), hosts, "what was written loads back");
    }

    // A re-install against another account replaces the address; adding again without one leaves it.
    #[test]
    fn registering_a_known_server_updates_admin_only_when_given() {
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", None),
        );
        let (e, is_new) = with_server(&mut hosts, "atlas-crew@srv", "other".into(), None);
        assert!(!is_new);
        assert_eq!(e.admin, admin("ubuntu@srv", None));
        assert_eq!(e.name, "srv", "an existing entry keeps its name");
        let (e, _) = with_server(
            &mut hosts,
            "atlas-crew@srv",
            "x".into(),
            admin("root@srv", Some(2200)),
        );
        assert_eq!(e.admin, admin("root@srv", Some(2200)));
        assert_eq!(hosts.len(), 1);
    }

    // Editing the address in Settings persists through the same file; clearing it removes the key; an unknown
    // server is an error, never a silent no-op.
    #[test]
    fn set_admin_edits_one_entry_and_refuses_an_unknown_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let mut hosts = load_from(&pre_admin_registry());
        set_admin(
            &mut hosts,
            "atlas-crew@10.0.0.5",
            admin("ubuntu@10.0.0.5", Some(2222)),
        )
        .unwrap();
        save_to(&file, &hosts).unwrap();
        let back = load_from(&file);
        assert_eq!(back[0].admin, admin("ubuntu@10.0.0.5", Some(2222)));
        assert_eq!(back[1].admin, None, "the other server is untouched");

        let mut hosts = back;
        set_admin(&mut hosts, "atlas-crew@10.0.0.5", None).unwrap();
        save_to(&file, &hosts).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("admin"));
        assert!(set_admin(&mut hosts, "atlas-crew@nope", None).is_err());
    }

    // The file holds an address, never a credential: whatever the install was given besides the address (the sudo
    // password goes to the CLI's stdin) cannot reach it, and `AdminAddress` has no field that could carry one.
    #[test]
    fn the_registry_file_never_holds_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let secret = "s3cret-sudo-password";
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", Some(2222)),
        );
        // The install command takes the password as an argument of its own; the registry call never sees it.
        let argv = install_argv("ubuntu@srv", Some(2222), true, true, None);
        assert!(argv.iter().all(|a| !a.contains(secret)));
        save_to(&file, &hosts).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains(secret));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        // A set: serde_json orders keys by insertion only with its `preserve_order` feature, which feature
        // unification turns on in some builds and not others (CI on Linux and Windows read the other order).
        let mut keys: Vec<&String> = v[0]["admin"].as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["port", "target"],
            "an address has a target and a port, nothing else"
        );
    }

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    // The opt-in must reach the CLI: `--browsers` only when asked, next to `--yes`, with the sudo password
    // flag and the port exactly as before (22 is the CLI's default and stays off argv).
    #[test]
    fn install_passes_browsers_only_when_the_user_opted_in() {
        assert_eq!(
            install_argv("ubuntu@srv", None, false, false, None),
            argv(&["crew", "install", "ubuntu@srv", "--yes"])
        );
        assert_eq!(
            install_argv("ubuntu@srv", Some(22), false, true, None),
            argv(&["crew", "install", "ubuntu@srv", "--yes", "--browsers"])
        );
        assert_eq!(
            install_argv("ubuntu@srv", Some(2222), true, true, None),
            argv(&[
                "crew",
                "install",
                "ubuntu@srv",
                "--yes",
                "--sudo-password-stdin",
                "--port",
                "2222",
                "--browsers"
            ])
        );
    }

    // The desktop's update is the CLI's own `crew update`: the password flag only when one was typed, rollback only
    // when asked, the key by path, port 22 left out.
    #[test]
    fn update_sends_the_flags_the_cli_parses_and_never_a_password() {
        assert_eq!(
            update_argv("ubuntu@srv", None, false, false, None),
            argv(&["crew", "update", "ubuntu@srv"])
        );
        let a = update_argv("ubuntu@srv", Some(2222), true, true, Some("/k/id work"));
        assert_eq!(
            a,
            argv(&[
                "crew",
                "update",
                "ubuntu@srv",
                "--rollback",
                "--sudo-password-stdin",
                "--port",
                "2222",
                "--identity",
                "/k/id work"
            ])
        );
        assert!(
            !update_argv("ubuntu@srv", Some(22), false, false, Some(""))
                .contains(&"--identity".into())
        );
        assert!(
            !update_argv("ubuntu@srv", Some(22), false, false, None).contains(&"--port".into())
        );
    }

    // What the toolchain row sends is a command the CLI parses: every name of the pin is its own flag, the password
    // goes through stdin, never argv.
    #[test]
    fn toolchain_sync_names_every_part_of_the_pin_and_keeps_the_password_off_argv() {
        let a = toolchain_sync_argv(
            "ubuntu@srv",
            Some(2222),
            true,
            Some("/k/id"),
            "1.100.0",
            &["rustfmt".into(), "clippy".into()],
            &["aarch64-apple-darwin".into()],
        );
        assert_eq!(
            a,
            argv(&[
                "crew",
                "toolchain",
                "sync",
                "ubuntu@srv",
                "--channel",
                "1.100.0",
                "--component",
                "rustfmt",
                "--component",
                "clippy",
                "--target",
                "aarch64-apple-darwin",
                "--sudo-password-stdin",
                "--port",
                "2222",
                "--identity",
                "/k/id",
            ])
        );
        assert_eq!(
            toolchain_sync_argv("u@h", None, false, None, "stable", &[], &[]),
            argv(&["crew", "toolchain", "sync", "u@h", "--channel", "stable"])
        );
    }

    #[test]
    fn browsers_commands_target_the_admin_ssh_address_with_port_and_password_flags() {
        assert_eq!(
            browsers_argv("status", "ubuntu@srv", None, false, None),
            argv(&["crew", "browsers", "status", "ubuntu@srv"])
        );
        assert_eq!(
            browsers_argv("install", "ubuntu@srv", Some(2222), true, None),
            argv(&[
                "crew",
                "browsers",
                "install",
                "ubuntu@srv",
                "--sudo-password-stdin",
                "--port",
                "2222"
            ])
        );
        // The password is never an argument.
        let a = browsers_argv("install", "ubuntu@srv", None, true, None);
        assert!(a.iter().all(|s| !s.contains("secret")));
    }

    /// What `atlas crew browsers status` printed, as the CLI's own test wrote it (`UPDATE_FIXTURES=1` there).
    fn cli_fixture(name: &str) -> String {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../atlas-cli/src/commands/crew/fixtures")
            .join(name);
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }

    // Incident class: the screen reads the CLI's printed text. The real output for a host whose capture runtime has
    // nothing installed lists each missing piece; the real output for a ready host says ready.
    #[test]
    fn status_reads_the_real_cli_output() {
        let missing =
            atlas_tui::runtime::text::strip_ansi(&cli_fixture("browsers-status-missing.txt"));
        let s = parse_browsers_status(Some(1), &missing, "").unwrap();
        assert!(!s.ready);
        assert!(
            s.problems[0].starts_with("node: Node.js v"),
            "{:?}",
            s.problems
        );
        assert!(
            s.problems
                .iter()
                .any(|p| p.starts_with("browsers: webkit missing"))
        );
        assert!(
            s.problems
                .iter()
                .all(|p| !p.contains('✗') && !p.contains('\x1b'))
        );

        let ready = atlas_tui::runtime::text::strip_ansi(&cli_fixture("browsers-status-ready.txt"));
        assert_eq!(
            parse_browsers_status(Some(0), &ready, "").unwrap(),
            CrewBrowsersStatus {
                ready: true,
                problems: vec![]
            }
        );

        // Contract with the screen: `testdata/crew/crew_browsers_status.json` is what
        // `crew_browsers_status` really serializes; `browsers.test.ts` feeds it to the frontend's own reader.
        // `UPDATE_FIXTURES=1` regenerates it.
        let fresh = serde_json::json!({
            "missing": s,
            "ready": parse_browsers_status(Some(0), &ready, "").unwrap(),
        });
        contract_fixture("crew_browsers_status.json", &fresh);
    }

    // A failure that is not "pieces missing" is an error with the reason, never an empty "missing" list.
    #[test]
    fn status_failures_are_errors_not_empty_lists() {
        let e = parse_browsers_status(Some(1), "", "Error: cannot reach ubuntu@srv: refused\n")
            .unwrap_err();
        assert_eq!(e, "Error: cannot reach ubuntu@srv: refused");
        assert!(parse_browsers_status(None, "", "").is_err());
    }

    fn roundtrip(hosts: &[CrewServer]) {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let data = serde_json::to_string_pretty(hosts).unwrap();
        std::fs::write(tmp.path(), data).unwrap();
        let back: Vec<CrewServer> =
            serde_json::from_str(&std::fs::read_to_string(tmp.path()).unwrap()).unwrap();
        assert_eq!(hosts, back.as_slice());
    }

    #[test]
    fn empty_list_roundtrips() {
        roundtrip(&[]);
    }

    #[test]
    fn entries_roundtrip() {
        roundtrip(&[
            CrewServer {
                host: "atlas-bot@server".into(),
                name: "My Server".into(),
                port: None,
                identity: None,
                admin: None,
                ..Default::default()
            },
            CrewServer {
                host: "atlas-bot@192.168.1.5".into(),
                name: "Local VM".into(),
                port: Some(2222),
                identity: Some("/home/me/.ssh/id_work".into()),
                admin: Some(AdminAddress {
                    target: "ubuntu@192.168.1.5".into(),
                    port: Some(2222),
                    identity: Some("/home/me/.ssh/id_work".into()),
                }),
                ..Default::default()
            },
        ]);
    }

    // Issue #355: the registry kept no port, so check, install, sign-in and the relay all dialled 22. A server
    // registered with an admin address on 2222 is reached on 2222 by every ssh call, and 22 is no port.
    #[test]
    fn a_registered_port_reaches_the_ssh_address_of_every_call() {
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", Some(2222)),
        );
        with_server(
            &mut hosts,
            "atlas-crew@plain",
            "plain".into(),
            admin("ubuntu@plain", Some(22)),
        );
        with_server(&mut hosts, "atlas-crew@hand", "hand".into(), None);
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@srv").port, Some(2222));
        assert_eq!(
            server_ssh_in(&hosts, "ssh:atlas-crew@srv").port,
            Some(2222),
            "a hostd key is a registry host with a prefix"
        );
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@plain").port, None);
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@hand").port, None);
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@unknown").port, None);
        // Re-installing against the default port clears a stale one.
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", None),
        );
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@srv").port, None);
    }

    // A registry written before `port` existed keeps loading (the pre-admin fixture has neither field), and a
    // file with a port reads back the same value, written only when it is not the default.
    #[test]
    fn the_port_is_optional_in_the_file_and_never_written_for_22() {
        let old: Vec<CrewServer> = serde_json::from_str(
            r#"[{"host":"atlas-crew@a","name":"A","admin":{"target":"u@a","port":2222}}]"#,
        )
        .unwrap();
        assert_eq!(
            old[0].port, None,
            "an old entry has no port until it is re-registered"
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@b",
            "b".into(),
            admin("u@b", Some(2200)),
        );
        with_server(
            &mut hosts,
            "atlas-crew@c",
            "c".into(),
            admin("u@c", Some(22)),
        );
        save_to(&file, &hosts).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v[0]["port"], 2200);
        assert!(v[1].get("port").is_none(), "{v}");
        assert_eq!(load_from(&file), hosts);
    }

    // The engine check, the agent install and the sign-in terminal are one ssh helper: each has the port before
    // the target and the agents' PATH in the remote command (audit #5: sign-in had neither).
    #[test]
    fn check_install_and_signin_share_the_port_and_the_agents_path() {
        let t = atlas_core::ssh::SshTarget::new("atlas-crew@srv", Some(2222));
        let check = t.exec_argv(&check_script("claude").unwrap());
        let install = t.exec_argv(&install_command(&install_script("claude").unwrap()));
        let signin = t.terminal_argv("claude");
        for (what, a) in [
            ("check", &check),
            ("install", &install),
            ("signin", &signin),
        ] {
            let p = a
                .iter()
                .position(|x| x == "-p")
                .unwrap_or_else(|| panic!("{what}: no -p {a:?}"));
            assert_eq!(a[p + 1], "2222", "{what}");
            assert!(
                p < a.iter().position(|x| x == "atlas-crew@srv").unwrap(),
                "{what}"
            );
            let cmd = a.last().unwrap();
            for d in [".local/bin", ".bun/bin", ".npm-global/bin"] {
                assert!(cmd.contains(d), "{what}: {d} missing from {cmd}");
            }
        }
        assert!(signin.contains(&"-t".to_string()));
    }

    #[test]
    fn check_script_covers_all_agents() {
        for id in atlas_core::agents::all().iter().map(|a| a.id.as_str()) {
            let s = check_script(id).unwrap_or_else(|| panic!("{id}: no check script"));
            assert!(s.contains(id), "{id}: missing bin name in script");
            let full = atlas_core::ssh::with_path(&s);
            assert!(full.contains(".bun/bin"), "{id}: missing .bun/bin in PATH");
            assert!(
                full.contains(".local/bin"),
                "{id}: missing .local/bin in PATH"
            );
        }
        assert!(check_script("unknown").is_none());
    }

    // The sign-in argv the page opens its pty with is the helper's, for a registered port, and refuses an
    // address ssh could read as an option.
    #[test]
    fn the_signin_terminal_argv_comes_from_the_registry() {
        let hosts = [CrewServer {
            host: "atlas-crew@srv".into(),
            name: "srv".into(),
            port: Some(2222),
            identity: None,
            admin: None,
            ..Default::default()
        }];
        let t = server_ssh_in(&hosts, "ssh:atlas-crew@srv");
        let a = t.terminal_argv("codex");
        assert_eq!(a[0], "ssh");
        assert!(a.contains(&"-t".to_string()));
        assert!(a.windows(2).any(|w| w[0] == "-p" && w[1] == "2222"));
        assert!(
            server_ssh_in(&hosts, "ssh:-oProxyCommand=x")
                .valid()
                .is_err()
        );
    }

    // Incident: omp installed on a ship without Atlas's hooks never reported "done", so the crewmate's task showed
    // "Working · 62m" until the 2 h timeout. Every engine install must wire the hooks, with the setup name the
    // CLI actually accepts (claude's is `claude-code`), and only after the agent itself installed.
    #[test]
    fn every_engine_install_wires_atlas_hooks_after_installing() {
        for (id, setup) in atlas_core::agents::all()
            .iter()
            .map(|a| (a.id.as_str(), a.setup.as_str()))
        {
            let s = install_script(id).unwrap_or_else(|| panic!("{id}: no installer"));
            let at = s
                .find(&format!("atlas setup {setup} --apply"))
                .unwrap_or_else(|| panic!("{id}: no hooks"));
            assert!(
                s[..at].contains("&&"),
                "{id}: hooks must run only after a successful install"
            );
        }
        assert!(install_script("unknown").is_none());
    }

    // Incident: a fresh omp on the ship stopped at its first-run wizard and every task hung on "Working".
    // Runs the real omp install script (installer stubbed) in a scratch HOME: the wizard must be marked done,
    // once, in a file only atlas-bot can read, keeping anything already in it.
    #[cfg(unix)]
    #[test]
    fn omp_install_marks_the_first_run_wizard_done_once() {
        let home = tempfile::tempdir().unwrap();
        let cfg = home.path().join(".omp/agent/config.yml");
        std::fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        std::fs::write(&cfg, "theme: dark\n").unwrap();
        let script = install_script("omp").unwrap();
        let prep = script
            .split(" && export PATH=")
            .next()
            .unwrap()
            .replace("curl -fsSL https://omp.sh/install | sh", "true");
        for _ in 0..2 {
            let ok = std::process::Command::new("sh")
                .arg("-c")
                .arg(&prep)
                .env("HOME", home.path())
                .status()
                .unwrap()
                .success();
            assert!(ok);
        }
        let text = std::fs::read_to_string(&cfg).unwrap();
        assert_eq!(text, "theme: dark\nsetupVersion: 2\n");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&cfg).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    // #517: the key picked in "Add a crew server" is passed to the CLI by PATH, for the install and for the
    // browsers commands, and an empty path means "no key picked".
    #[test]
    fn a_picked_key_reaches_the_cli_by_path_and_an_empty_one_is_no_key() {
        let k = Some(r"C:\Users\me\.ssh\id work");
        let i = install_argv("ubuntu@srv", None, true, false, k);
        let p = i.iter().position(|a| a == "--identity").unwrap();
        assert_eq!(i[p + 1], r"C:\Users\me\.ssh\id work");
        let b = browsers_argv("status", "ubuntu@srv", Some(2222), false, k);
        assert!(
            b.windows(2)
                .any(|w| w[0] == "--identity" && w[1] == r"C:\Users\me\.ssh\id work")
        );
        for none in [None, Some("")] {
            assert!(
                !install_argv("ubuntu@srv", None, false, false, none)
                    .contains(&"--identity".to_string())
            );
            assert!(
                !browsers_argv("install", "ubuntu@srv", None, false, none)
                    .contains(&"--identity".to_string())
            );
        }
    }

    // #517: a server installed with a picked key keeps it: the registry holds it next to the port, and every ssh
    // address built from the registry (the tunnel, check, install of an engine, sign-in) carries `-i`; the
    // reconnect after a restart would otherwise offer the wrong key and fail. A server without one is unchanged.
    #[test]
    fn a_picked_key_is_kept_with_the_server_and_reaches_every_ssh_call() {
        let key = "/home/me/.ssh/id_work";
        let mut hosts = vec![];
        let picked = Some(AdminAddress {
            target: "ubuntu@srv".into(),
            port: Some(2222),
            identity: Some(key.into()),
        });
        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), picked);
        with_server(
            &mut hosts,
            "atlas-crew@other",
            "other".into(),
            admin("ubuntu@other", None),
        );

        let t = server_ssh_in(&hosts, "ssh:atlas-crew@srv");
        assert_eq!(t.identity.as_deref(), Some(std::path::Path::new(key)));
        for a in [
            t.terminal_argv("codex"),
            t.exec_argv("true"),
            t.tunnel_argv("/a:/b"),
        ] {
            assert!(a.windows(2).any(|w| w[0] == "-i" && w[1] == key), "{a:?}");
        }
        assert_eq!(server_ssh_in(&hosts, "ssh:atlas-crew@other").identity, None);

        // The file: the key is there for the first server, absent for the second, and reads back the same.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        save_to(&file, &hosts).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v[0]["identity"], key);
        assert_eq!(v[0]["admin"]["identity"], key);
        assert!(v[1].get("identity").is_none() && v[1]["admin"].get("identity").is_none());
        assert_eq!(load_from(&file), hosts);

        // Editing the admin address in Settings keeps or drops the key with it, and an empty path is no key.
        set_admin(&mut hosts, "atlas-crew@srv", admin("ubuntu@srv", None)).unwrap();
        assert_eq!(hosts[0].identity, None);
        let blank = Some(AdminAddress {
            target: "ubuntu@srv".into(),
            port: None,
            identity: Some(String::new()),
        });
        set_admin(&mut hosts, "atlas-crew@srv", blank).unwrap();
        assert_eq!(hosts[0].identity, None);
    }

    // Same class as the workspace that bricked the app: a registry that does not parse must not be overwritten by
    // the next save (the old `std::fs::write` was also not atomic, which is how a file gets half-written).
    #[test]
    fn an_unreadable_registry_is_set_aside_and_a_later_save_does_not_lose_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("desktop/crew-servers.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let broken = br#"[{"host":"atlas-crew@srv","name":"Sr"#;
        std::fs::write(&file, broken).unwrap();
        let mut hosts = load_from(&file);
        assert!(hosts.is_empty());
        let aside: Vec<_> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains("crew-servers.json.corrupt-"))
            .collect();
        assert_eq!(aside.len(), 1, "the bytes are kept beside the original");
        assert_eq!(std::fs::read(&aside[0]).unwrap(), broken);
        with_server(&mut hosts, "atlas-crew@new", "New".into(), None);
        save_to(&file, &hosts).unwrap();
        assert_eq!(load_from(&file), hosts);
        assert_eq!(
            std::fs::read(&aside[0]).unwrap(),
            broken,
            "a save never touches the kept copy"
        );
    }

    #[test]
    fn saving_the_registry_leaves_no_temp_file_and_creates_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fresh/desktop/crew-servers.json");
        let mut hosts = vec![];
        with_server(&mut hosts, "atlas-crew@srv", "Srv".into(), None);
        save_to(&file, &hosts).unwrap();
        let names: Vec<_> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["crew-servers.json"]);
    }
}

/// The errors the page shows: the sentence is the catalog's in the language asked for, and what another tool
/// said (curl, ssh, the OS) stays as it was, at the end.
#[cfg(test)]
mod error_tests {
    use super::{ProbeFailure, probe_failure_in, set_admin};
    use atlas_i18n::t_in;

    const LANGS: [&str; 2] = ["en", "pt-BR"];

    #[test]
    fn an_unknown_server_is_named_in_the_error_of_every_language() {
        let mut hosts: Vec<super::CrewServer> = Vec::new();
        let err = set_admin(&mut hosts, "atlas-crew@nope", None).unwrap_err();
        assert!(err.contains("atlas-crew@nope"), "{err}");
        for lang in LANGS {
            let text = t_in!(lang, "native_crew_not_registered", host = "atlas-crew@nope");
            assert!(text.contains("atlas-crew@nope"), "{lang}: {text}");
        }
        assert_ne!(
            t_in!("en", "native_crew_not_registered", host = "h"),
            t_in!("pt-BR", "native_crew_not_registered", host = "h")
        );
    }

    #[test]
    fn a_refused_key_reports_the_status_and_not_the_word_invalid() {
        for lang in LANGS {
            for status in [401, 403] {
                let text = probe_failure_in(lang, ProbeFailure::KeyRefused(status));
                assert!(text.contains(&status.to_string()), "{lang}: {text}");
            }
        }
        let en = probe_failure_in("en", ProbeFailure::KeyRefused(401));
        assert!(!en.to_lowercase().contains("invalid"), "{en}");
    }

    #[test]
    fn another_status_is_reported_with_its_number() {
        for lang in LANGS {
            let text = probe_failure_in(lang, ProbeFailure::Status(502));
            assert!(text.contains("502"), "{lang}: {text}");
            assert_ne!(text, probe_failure_in(lang, ProbeFailure::KeyRefused(502)));
        }
    }

    #[test]
    fn a_connection_error_keeps_curls_own_words_at_the_end() {
        let curl = "curl: (6) Could not resolve host: llm.example";
        for lang in LANGS {
            let text = probe_failure_in(lang, ProbeFailure::Connection(curl));
            assert!(text.ends_with(curl), "{lang}: {text}");
        }
    }

    #[test]
    fn an_unreachable_gateway_names_the_address_it_called() {
        let url = "https://llm.example/v1/models";
        for lang in LANGS {
            let text = probe_failure_in(lang, ProbeFailure::Unreachable(url));
            assert!(text.contains(url), "{lang}: {text}");
        }
    }

    #[test]
    fn a_failed_command_names_the_command_and_its_status() {
        for lang in LANGS {
            let text = t_in!(
                lang,
                "native_crew_command_failed",
                command = "atlas crew install",
                status = "exit status: 3"
            );
            assert!(text.contains("atlas crew install"), "{lang}: {text}");
            assert!(text.contains("exit status: 3"), "{lang}: {text}");
        }
    }

    #[test]
    fn an_agent_error_names_the_agent_id() {
        for lang in LANGS {
            for key in ["native_crew_unknown_agent", "native_crew_no_installer"] {
                let mut args = atlas_i18n::Args::new();
                args.set("id", "nope");
                let text = atlas_i18n::translate(lang, key, Some(&args));
                assert!(text.contains("nope"), "{lang} {key}: {text}");
            }
        }
    }
}

#[cfg(test)]
mod iroh_tests {
    use super::*;
    use atlas_host::mobile::dial::Target;

    const NODE: &str = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";

    fn target() -> Target {
        Target {
            node: NODE.into(),
            addrs: vec!["192.168.68.50:4433".into()],
            relay: Some("https://relay.example/".into()),
        }
    }

    // An ssh server's entry is what it was: the new fields are absent from the file (an older Atlas reads it back).
    // An iroh entry carries its transport and where to find the server, and nothing else.
    #[test]
    fn an_ssh_entry_is_unchanged_in_the_file_and_an_iroh_entry_says_how_to_find_the_server() {
        let mut hosts = vec![];
        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), None);
        with_iroh(&mut hosts, target(), "Ship".into());
        let v = serde_json::to_value(&hosts).unwrap();
        assert_eq!(
            v[0],
            serde_json::json!({"host": "atlas-crew@srv", "name": "srv"})
        );
        assert_eq!(
            v[1],
            serde_json::json!({
                "host": NODE, "name": "Ship", "transport": "iroh",
                "iroh": {"node": NODE, "addrs": ["192.168.68.50:4433"], "relay": "https://relay.example/"},
            })
        );
        let back: Vec<CrewServer> = serde_json::from_value(v).unwrap();
        assert_eq!(back, hosts);
        assert_eq!(back[0].key(), "ssh:atlas-crew@srv");
        assert_eq!(back[1].key(), format!("iroh:{NODE}"));
    }

    // The same server reached both ways is one entry: joining a server that is here (by node id, whichever way) adds
    // nothing; learning the node id of an ssh entry that has an iroh twin folds the twin into it.
    #[test]
    fn one_server_reached_both_ways_is_one_entry() {
        let mut hosts = vec![];
        with_iroh(&mut hosts, target(), "Ship".into());
        let again = with_iroh(&mut hosts, target(), "other name".into());
        assert_eq!((hosts.len(), again.name.as_str()), (1, "Ship"));

        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), None);
        let dropped = merge_node(&mut hosts, "atlas-crew@srv", NODE)
            .unwrap()
            .unwrap();
        assert_eq!(dropped.key(), format!("iroh:{NODE}"));
        assert_eq!(hosts.len(), 1);
        assert_eq!(
            hosts[0].transport,
            Transport::Ssh,
            "ssh stays the one that is used"
        );
        assert_eq!(hosts[0].node_id(), Some(NODE));
        assert_eq!(
            hosts[0].iroh.as_ref().unwrap().relay.as_deref(),
            Some("https://relay.example/")
        );
        // The node id of a server with no twin is only recorded; an unknown server is an error.
        with_server(&mut hosts, "atlas-crew@other", "o".into(), None);
        assert!(
            merge_node(&mut hosts, "atlas-crew@other", "ff")
                .unwrap()
                .is_none()
        );
        assert!(merge_node(&mut hosts, "atlas-crew@nope", "ff").is_err());
    }

    // Install, update, browsers and the engine sign-in run over ssh: on a joined server they are the owner's, and the
    // refusal names the server, never an ssh error.
    #[test]
    fn ssh_only_actions_are_refused_on_a_joined_server_naming_it_and_the_owner() {
        let mut hosts = vec![];
        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), None);
        with_iroh(&mut hosts, target(), "Ship".into());
        assert!(ssh_only_in(&hosts, "ssh:atlas-crew@srv").is_ok());
        let why = ssh_only_in(&hosts, &format!("iroh:{NODE}")).unwrap_err();
        assert!(why.contains("Ship") && why.contains("owner"), "{why}");
        assert!(!why.to_lowercase().contains("ssh: "), "{why}");
    }
}
