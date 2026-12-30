//! `atlas dev proxy`: the machine-wide reverse proxy that serves every running service at its name
//! (`http://api.shop.localhost`). `atlas dev` starts it on demand; these commands run, inspect and stop it.

use anyhow::{Context, Result};
use atlas_core::proxy::{self, Routes, State};
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use clap::Subcommand;

use super::AtlasCommand;

/// `ATLAS_PROXY_PORT`: listen on this port only, instead of 80 and then the fallback.
const PORT_ENV: &str = "ATLAS_PROXY_PORT";
/// Seconds without any live route before the proxy exits on its own (`ATLAS_PROXY_IDLE_SECS` overrides): a proxy no
/// run uses never lingers; the next `atlas` run starts it again.
const IDLE_SECS: u64 = 60;
const IDLE_ENV: &str = "ATLAS_PROXY_IDLE_SECS";
/// `ATLAS_PROXY_TLS_PORT`: answer https on this port only, instead of 443 and then [`TLS_FALLBACK_PORT`].
const TLS_PORT_ENV: &str = "ATLAS_PROXY_TLS_PORT";
/// `ATLAS_PROXY_TLS=0`: no https at all.
const TLS_ENV: &str = "ATLAS_PROXY_TLS";
/// The https port when 443 is taken or needs privileges (next to the http fallback 7980).
const TLS_FALLBACK_PORT: u16 = 7943;
/// `ATLAS_PROXY_LAN_ADDRESS`: the address `--lan` announces, instead of the default route's interface (a machine on
/// several networks).
const LAN_ADDRESS_ENV: &str = "ATLAS_PROXY_LAN_ADDRESS";
/// `ATLAS_MDNS_BIN`: the mDNS publisher to run instead of `dns-sd` (macOS) or `avahi-publish` (Linux), same arguments.
const MDNS_BIN_ENV: &str = "ATLAS_MDNS_BIN";
/// `ATLAS_PROXY_TRUST_BIN`: run this program with the CA's path instead of the platform's trust steps (tests; a
/// machine with its own trust tooling).
const TRUST_BIN_ENV: &str = "ATLAS_PROXY_TRUST_BIN";

#[derive(Debug, Subcommand)]
pub enum ProxyCommands {
    /// Start the proxy in the background when it is not running (atlas dev does this on its own)
    Start {
        #[arg(long)]
        json: bool,
        /// Also serve devices on this network: listen on every interface and announce each name as NAME.local (mDNS)
        #[arg(long)]
        lan: bool,
    },
    /// Whether the proxy runs, on which port, and every name it serves
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Stop the proxy
    Stop,
    /// Make this system trust the proxy's local CA, so its URLs become https (asks for your password)
    Trust {
        /// Print the commands it would run and change nothing
        #[arg(long)]
        print: bool,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Serve NAME.localhost from PORT on this machine, outside any project (a tool started by hand); prints its URL
    Alias {
        /// A hostname label: lowercase letters, digits and dashes
        name: String,
        /// The port the backend listens on
        #[arg(required_unless_present = "remove")]
        port: Option<u16>,
        /// Remove the alias instead
        #[arg(long, conflicts_with = "port")]
        remove: bool,
        /// Print JSON (name, hostname, url, port)
        #[arg(long)]
        json: bool,
    },
    /// Run the proxy in the foreground (what `start` launches)
    #[command(hide = true)]
    Run {
        #[arg(long)]
        lan: bool,
    },
}

impl AtlasCommand for ProxyCommands {
    async fn run(self) -> Result<()> {
        let dir = proxy::dir();
        match self {
            Self::Start { json, lan } => {
                let exe = std::env::current_exe()?;
                if lan && proxy::running(&dir).is_some_and(|s| s.lan.is_none()) {
                    // The running proxy listens on loopback only: serving the network takes a new one.
                    eprintln!("{}", t!("cmd_misc_proxy_lan_restart"));
                    proxy::stop(&dir)?;
                }
                let s = proxy::ensure_running_with(&exe, &dir, lan)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&status_json(Some(&s))?)?);
                } else {
                    let running = t!(
                        "cmd_misc_proxy_running",
                        port = i64::from(s.port),
                        pid = s.pid
                    );
                    println!("{}", Out::stdout().said(Mark::Done, &running));
                    if let Some(address) = &s.lan {
                        let lan = t!("cmd_misc_proxy_lan_on", address = address.as_str());
                        println!("    {lan}");
                    }
                }
            }
            Self::Status { json } => {
                let s = proxy::running(&dir);
                if json {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&status_json(s.as_ref())?)?
                    );
                    return Ok(());
                }
                let out = Out::stdout();
                let Some(s) = s else {
                    let none = t!("cmd_misc_proxy_not_running");
                    println!("{}", out.told(Mark::Off, None, &none));
                    return Ok(());
                };
                let running = t!(
                    "cmd_misc_proxy_running",
                    port = i64::from(s.port),
                    pid = s.pid
                );
                println!("{}", out.said(Mark::Live, &out.strong(&running)));
                for r in Routes::machine().live()? {
                    let url = out.accent(&s.url(&r.hostname));
                    if r.owner == proxy::ALIAS_OWNER {
                        // i18n-ignore: `alias` is the command that added it (`atlas dev proxy alias`)
                        println!("    {url}  {}", out.dim("(alias)"));
                    } else {
                        println!("    {url}  {}", out.dim(&atlas_look::tilde(&r.root)));
                    }
                    if let Some(u) = s.lan_url(&r.hostname) {
                        println!("    {u}");
                    }
                }
            }
            Self::Stop => match proxy::stop(&dir)? {
                Some(s) => {
                    let stopped = t!("cmd_misc_proxy_stopped", pid = s.pid);
                    println!("{}", Out::stdout().said(Mark::Done, &stopped));
                }
                None => println!("{}", t!("cmd_misc_proxy_not_running")),
            },
            Self::Alias {
                name,
                port,
                remove,
                json,
            } => alias(&dir, &name, port, remove, json)?,
            Self::Trust { print, json } => trust(&dir, print, json)?,
            Self::Run { lan } => run_foreground(&dir, lan).await?,
        }
        Ok(())
    }
}

/// `atlas dev proxy alias` (#881): add, move or remove `<name>.localhost` → `port`, and start the proxy so the URL works now.
fn alias(
    dir: &std::path::Path,
    name: &str,
    port: Option<u16>,
    remove: bool,
    json: bool,
) -> Result<()> {
    let routes = Routes::machine();
    if remove {
        if !routes.unalias(name)? {
            anyhow::bail!(t!("cmd_misc_proxy_alias_unknown", name = name));
        }
        return Ok(());
    }
    let Some(port) = port else {
        unreachable!("clap requires PORT unless --remove");
    };
    let route = match routes.alias(name, port)? {
        Ok(r) => r,
        Err(proxy::AliasError::Name) => {
            anyhow::bail!(t!("cmd_misc_proxy_alias_bad_name", name = name))
        }
        Err(proxy::AliasError::Held(held)) => anyhow::bail!(t!(
            "cmd_misc_proxy_alias_held",
            hostname = held.hostname,
            root = held.root.display().to_string()
        )),
    };
    let state = proxy::ensure_running(&std::env::current_exe()?, dir)?;
    let url = state.url(&route.hostname);
    if json {
        let out = serde_json::json!({ "name": name, "hostname": route.hostname, "url": url, "port": port });
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{url}");
    }
    Ok(())
}

/// The `--json` of `start` and `status`: stable English keys for programs.
fn status_json(s: Option<&State>) -> Result<serde_json::Value> {
    let Some(s) = s else {
        return Ok(serde_json::json!({ "running": false }));
    };
    let routes: Vec<_> = Routes::machine()
        .live()?
        .into_iter()
        .map(|r| {
            serde_json::json!({
                "hostname": r.hostname, "url": s.url(&r.hostname), "lan_url": s.lan_url(&r.hostname),
                "service": r.service,
                "root": r.root, "port": r.port, "on_request": r.on_request,
                "alias": r.owner == proxy::ALIAS_OWNER,
            })
        })
        .collect();
    Ok(
        serde_json::json!({ "running": true, "pid": s.pid, "port": s.port, "lan": s.lan, "routes": routes }),
    )
}

/// Hold the proxy lock for life, bind (80, then the fallback, or `ATLAS_PROXY_PORT`), publish the state, serve.
/// A second `run` while one holds the lock exits at once: the running one already serves. `lan`: every interface, and
/// an mDNS publisher per name while it is served.
async fn run_foreground(dir: &std::path::Path, lan: bool) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("proxy.lock"))?;
    if !atlas_core::sys::try_lock(&lock)? {
        return Ok(());
    }
    let ports = match std::env::var(PORT_ENV) {
        Ok(v) => vec![
            v.trim()
                .parse::<u16>()
                .with_context(|| format!("{PORT_ENV}={v}"))?,
        ],
        Err(_) => vec![80, atlas_proxy::FALLBACK_PORT],
    };
    let lan_address = if lan { Some(lan_address()?) } else { None };
    let tried: Vec<String> = ports.iter().map(u16::to_string).collect();
    let bound = if lan {
        atlas_proxy::bind_lan(&ports)
    } else {
        atlas_proxy::bind(&ports)
    };
    let (listeners, port) =
        bound.with_context(|| t!("cmd_misc_proxy_bind_failed", ports = tried.join(", ")))?;
    // HTTPS (#875): a missing CA or no free port leaves the proxy on http, said in its log, never a failed start.
    let (tls_listeners, tls) = match https(dir) {
        Ok(Some((listeners, tls))) => (listeners, Some(tls)),
        Ok(None) => (Vec::new(), None),
        Err(e) => {
            eprintln!("atlas dev proxy: no https: {e}"); // i18n-ignore: log line in proxy.log
            (Vec::new(), None)
        }
    };
    let state = State {
        pid: std::process::id(),
        port,
        tls_port: tls.as_ref().map(|t| t.port),
        lan: lan_address.clone(),
        ..State::default()
    };
    proxy::write_state(dir, &state)?;
    // i18n-ignore: log line in proxy.log
    eprintln!(
        "atlas dev proxy: pid {} listening on port {port} (https: {:?})",
        state.pid, state.tls_port
    );
    let idle = std::env::var(IDLE_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(IDLE_SECS);
    let served = atlas_proxy::serve(
        listeners,
        tls_listeners,
        Routes::machine(),
        port,
        atlas_proxy::Settings {
            idle: Some(std::time::Duration::from_secs(idle)),
            start: Some(std::sync::Arc::new(|root, service| {
                Box::pin(start_on_request(root, service))
            })),
            tls,
            lan,
            ..atlas_proxy::Settings::default()
        },
    );
    let publisher = lan_address.map(|a| tokio::spawn(publish_lan_names(a, port)));
    let result = tokio::select! {
        r = served => r.map_err(anyhow::Error::from),
        _ = tokio::signal::ctrl_c() => Ok(()),
        () = super::terminated() => Ok(()),
    };
    // Dropping the publisher task drops its children, which kills them (`kill_on_drop`): no name outlives the proxy.
    if let Some(p) = publisher {
        p.abort();
        let _ = p.await;
    }
    let _ = std::fs::remove_file(dir.join("state.json"));
    drop(lock);
    result
}

/// The IPv4 address `--lan` announces: `ATLAS_PROXY_LAN_ADDRESS`, else the default route's interface.
fn lan_address() -> Result<String> {
    if let Ok(a) = std::env::var(LAN_ADDRESS_ENV) {
        let a = a.trim();
        return match a.parse::<std::net::Ipv4Addr>() {
            Ok(_) => Ok(a.to_string()),
            Err(_) => anyhow::bail!(t!(
                "cmd_misc_proxy_bad_lan_address",
                env = LAN_ADDRESS_ENV,
                value = a
            )),
        };
    }
    atlas_tui::runtime::dev_host::lan_ipv4_blocking()
        .ok_or_else(|| anyhow::anyhow!(t!("cmd_misc_proxy_no_lan_address", env = LAN_ADDRESS_ENV)))
}

/// One mDNS publisher per `.local` name of a live route, for as long as the route lives: a name a run stops serving
/// is withdrawn within a second, and a publisher that died is started again.
async fn publish_lan_names(address: String, port: u16) {
    let mut running: std::collections::HashMap<String, tokio::process::Child> =
        std::collections::HashMap::new();
    let mut reported = false;
    loop {
        // A name two routes flatten to is not announced: the proxy refuses it (409 `ambiguous_name`).
        let mut counts: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        for r in Routes::machine().live().unwrap_or_default() {
            if let Some(n) = proxy::lan_name(&r.hostname) {
                *counts.entry(n).or_default() += 1;
            }
        }
        let want: std::collections::BTreeSet<String> = counts
            .into_iter()
            .filter_map(|(n, c)| (c == 1).then_some(n))
            .collect();
        // Dropping a child kills it.
        running.retain(|name, child| want.contains(name) && matches!(child.try_wait(), Ok(None)));
        for name in want {
            if running.contains_key(&name) {
                continue;
            }
            let Some((bin, args)) = mdns_command(&name, &address, port) else {
                if !reported {
                    // i18n-ignore: log line in proxy.log
                    eprintln!(
                        "atlas dev proxy: no mDNS publisher on this system: devices reach http://{address}:{port} by address only"
                    );
                    reported = true;
                }
                break;
            };
            let mut cmd = tokio::process::Command::new(&bin);
            atlas_core::sys::CommandExt::no_window(&mut cmd)
                .args(&args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .kill_on_drop(true);
            match cmd.spawn() {
                Ok(child) => {
                    eprintln!("atlas dev proxy: announcing {name} at {address}"); // i18n-ignore: log line in proxy.log
                    running.insert(name, child);
                }
                Err(e) if !reported => {
                    // i18n-ignore: log line in proxy.log
                    eprintln!(
                        "atlas dev proxy: cannot run {bin} ({e}): .local names are not announced"
                    );
                    reported = true;
                }
                Err(_) => {}
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

/// The publisher of one name: `dns-sd -P` on macOS (an `_http._tcp` service plus the address record), `avahi-publish
/// -a -R` on Linux (the address record), with `ATLAS_MDNS_BIN` replacing the program. `None` elsewhere.
fn mdns_command(name: &str, address: &str, port: u16) -> Option<(String, Vec<String>)> {
    let mac = cfg!(target_os = "macos");
    let bin = std::env::var(MDNS_BIN_ENV).ok().or_else(|| {
        if mac {
            Some("dns-sd".into())
        } else if cfg!(target_os = "linux") {
            Some("avahi-publish".into())
        } else {
            None
        }
    })?;
    let args: Vec<String> = if mac {
        let instance = name.trim_end_matches(".local");
        let port = port.to_string();
        ["-P", instance, "_http._tcp", "local", &port, name, address]
            .map(str::to_string)
            .to_vec()
    } else {
        ["-a", "-R", name, address].map(str::to_string).to_vec()
    };
    Some((bin, args))
}

/// The CA (made on first use) and the https listeners: 443 when the system lets a normal user bind it on loopback,
/// else 7943, or `ATLAS_PROXY_TLS_PORT`. `None` with `ATLAS_PROXY_TLS=0`.
fn https(dir: &std::path::Path) -> Result<Option<(Vec<std::net::TcpListener>, atlas_proxy::Tls)>> {
    if std::env::var(TLS_ENV).is_ok_and(|v| v.trim() == "0") {
        return Ok(None);
    }
    let ports = match std::env::var(TLS_PORT_ENV) {
        Ok(v) => vec![
            v.trim()
                .parse::<u16>()
                .with_context(|| format!("{TLS_PORT_ENV}={v}"))?,
        ],
        Err(_) => vec![443, TLS_FALLBACK_PORT],
    };
    let ca = atlas_proxy::tls::Ca::load_or_create(dir)?;
    let (listeners, port) = atlas_proxy::bind(&ports)?;
    let config =
        atlas_proxy::tls::server_config(std::sync::Arc::new(atlas_proxy::tls::Resolver::new(ca)));
    Ok(Some((
        listeners,
        atlas_proxy::Tls {
            config,
            port,
            dir: dir.to_path_buf(),
        },
    )))
}

/// The commands that make this system trust the CA at `ca`, in order. Each needs a person: `sudo` asks for a password,
/// Windows shows a confirmation.
fn trust_steps(ca: &std::path::Path) -> Vec<Vec<String>> {
    let ca = ca.display().to_string();
    let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
    if let Ok(bin) = std::env::var(TRUST_BIN_ENV) {
        return vec![vec![bin, ca]];
    }
    if cfg!(target_os = "macos") {
        return vec![s(&[
            "sudo",
            "security",
            "add-trusted-cert",
            "-d",
            "-r",
            "trustRoot",
            "-k",
            "/Library/Keychains/System.keychain",
            &ca,
        ])];
    }
    if cfg!(windows) {
        // The user's root store: no administrator needed, Windows asks to confirm.
        return vec![s(&["certutil", "-user", "-addstore", "Root", &ca])];
    }
    let mut steps = Vec::new();
    if std::path::Path::new("/usr/sbin/update-ca-certificates").exists() {
        steps.push(s(&[
            "sudo",
            "install",
            "-m",
            "0644",
            &ca,
            "/usr/local/share/ca-certificates/atlas-proxy.crt",
        ]));
        steps.push(s(&["sudo", "update-ca-certificates"]));
    } else if std::path::Path::new("/usr/bin/update-ca-trust").exists() {
        steps.push(s(&[
            "sudo",
            "install",
            "-m",
            "0644",
            &ca,
            "/etc/pki/ca-trust/source/anchors/atlas-proxy.pem",
        ]));
        steps.push(s(&["sudo", "update-ca-trust"]));
    }
    // Chrome and Firefox on Linux read the user's NSS database, not the system bundle.
    if let Some(home) = dirs::home_dir().filter(|h| h.join(".pki/nssdb").is_dir()) {
        let db = format!("sql:{}", home.join(".pki/nssdb").display());
        steps.push(s(&[
            "certutil",
            "-d",
            &db,
            "-A",
            "-t",
            "C,,",
            "-n",
            "Atlas local CA",
            "-i",
            &ca,
        ]));
    }
    steps
}

/// `atlas dev proxy trust` (#875): install the CA in the system's trust store, the one step that needs a person (a
/// password, a confirmation), then record it so URLs become https. Without a terminal (an agent) it changes nothing and
/// says what the person must run.
fn trust(dir: &std::path::Path, print: bool, json: bool) -> Result<()> {
    let ca = proxy::ca_cert_path(dir);
    if !ca.is_file() {
        atlas_proxy::tls::Ca::load_or_create(dir)?;
    }
    let steps = trust_steps(&ca);
    if print {
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({ "ca": ca, "steps": steps }))?
            );
        } else {
            for step in &steps {
                println!("{}", step.join(" "));
            }
        }
        return Ok(());
    }
    if std::env::var_os(TRUST_BIN_ENV).is_none()
        && !std::io::IsTerminal::is_terminal(&std::io::stdin())
    {
        let out = serde_json::json!({ "needs": "trust", "command": "atlas dev proxy trust", "ca": ca, "steps": steps });
        println!("{}", serde_json::to_string_pretty(&out)?);
        std::process::exit(2);
    }
    if steps.is_empty() {
        anyhow::bail!(t!(
            "cmd_misc_proxy_trust_unsupported",
            ca = ca.display().to_string()
        ));
    }
    for step in &steps {
        let status = std::process::Command::new(&step[0])
            .args(&step[1..])
            .status();
        if !status.as_ref().is_ok_and(std::process::ExitStatus::success) {
            anyhow::bail!(t!("cmd_misc_proxy_trust_failed", command = step.join(" ")));
        }
    }
    proxy::mark_trusted(dir)?;
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({ "trusted": true, "ca": ca }))?
        );
    } else {
        let trusted = t!("cmd_misc_proxy_trusted");
        println!("{}", Out::stdout().said(Mark::Done, &trusted));
    }
    Ok(())
}

/// `autostart: on_request` (#877): the proxy asks the checkout's run to start the service, as the developer would from
/// the TUI. The request that asked waits for it.
async fn start_on_request(root: std::path::PathBuf, service: String) -> Result<(), String> {
    let reply = atlas_tui::control::call(
        &root,
        "start_service",
        serde_json::json!({ "service": service }),
    )
    .await?;
    if reply.ok {
        Ok(())
    } else {
        Err(reply.error.unwrap_or_default())
    }
}
