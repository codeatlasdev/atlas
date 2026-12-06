//! `atlas share <service>` (#882): a public URL to one service of this checkout through a cloudflared quick tunnel (no
//! account), for webhooks, a phone off the network or a reviewer. It runs until Ctrl-C, `--stop`, or the run that serves
//! the service's name stops; `--detach` keeps it in the background. See `atlas_tui::share`.

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use atlas_core::util::expand_tilde;
use atlas_i18n::t;
use atlas_tui::share::{self, Share};
use clap::Args;

use super::AtlasCommand;

/// How long cloudflared has to print the public URL.
const URL_WAIT: Duration = Duration::from_secs(45);
/// How often an open share checks that the run still serves the name.
const ROUTE_CHECK: Duration = Duration::from_secs(2);

#[derive(Debug, Args)]
pub struct ShareArgs {
    /// The service, as named in atlas.yaml
    pub service: String,
    /// Share through a Cloudflare quick tunnel (the default provider)
    #[arg(long)]
    pub cloudflare: bool,
    /// Print JSON (service, url, provider, pid)
    #[arg(long)]
    pub json: bool,
    /// Keep the share open in the background and return once its URL is known
    #[arg(long, conflicts_with = "stop")]
    pub detach: bool,
    /// Close the service's open share
    #[arg(long)]
    pub stop: bool,
    #[arg(short, long, default_value = ".")]
    pub dir: String,
}

impl AtlasCommand for ShareArgs {
    async fn run(self) -> Result<()> {
        let dir = PathBuf::from(expand_tilde(&self.dir));
        let root = atlas_tui::config::find_root(&dir).unwrap_or(dir);
        if self.stop {
            return stop(&root, &self.service);
        }
        if let Some(open) = share::live(&root)
            .into_iter()
            .find(|s| s.service == self.service)
        {
            print(&open, self.json)?;
            return Ok(());
        }
        let (hostname, proxy_port) = served(&root, &self.service)?;
        if self.detach {
            return detach(&root, &self.service, self.json);
        }
        foreground(&root, &self.service, &hostname, proxy_port, self.json).await
    }
}

fn print(s: &Share, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(s)?);
    } else {
        println!("{}", s.url);
    }
    Ok(())
}

/// The service's hostname and the proxy's http port, when a run serves the name through the proxy now: the tunnel goes
/// to the proxy, so a service nobody runs has nothing to share.
fn served(root: &Path, service: &str) -> Result<(String, u16)> {
    let addr = match atlas_tui::status::service_url(root, service) {
        Ok(a) => a,
        Err(atlas_tui::status::UrlError::Unknown { known }) => {
            anyhow::bail!(t!(
                "cmd_misc_url_unknown",
                service = service,
                known = known.join(", ")
            ))
        }
        Err(atlas_tui::status::UrlError::Config(e)) => anyhow::bail!(e),
    };
    let proxy = atlas_core::proxy::running(&atlas_core::proxy::dir());
    let hostname = addr.hostname.unwrap_or_default();
    let live = atlas_core::proxy::Routes::machine()
        .live()
        .is_ok_and(|r| r.iter().any(|r| r.hostname == hostname));
    match proxy {
        Some(p) if live => Ok((hostname, p.port)),
        _ => anyhow::bail!(t!("cmd_misc_share_not_served", service = service)),
    }
}

fn stop(root: &Path, service: &str) -> Result<()> {
    let Some(open) = share::live(root).into_iter().find(|s| s.service == service) else {
        anyhow::bail!(t!("cmd_misc_share_none", service = service));
    };
    atlas_core::sys::terminate(open.pid);
    share::forget(root, service, open.pid)?;
    Ok(())
}

/// `--detach`: this command again, in the background, its output in `.logs/share-<service>.log`; returns once the
/// share is recorded.
fn detach(root: &Path, service: &str, json: bool) -> Result<()> {
    let log_dir = atlas_tui::runtime::log_dir(root);
    atlas_tui::runtime::ensure_log_dir(&log_dir)?;
    let log_path = log_dir.join(format!("share-{service}.log"));
    let log = std::fs::File::create(&log_path)?;
    let mut cmd = std::process::Command::new(std::env::current_exe()?);
    cmd.args(["share", service, "--dir"])
        .arg(root)
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    atlas_core::sys::CommandExt::no_window(&mut cmd);
    atlas_core::sys::spawn_detached(&mut cmd)?;
    let deadline = std::time::Instant::now() + URL_WAIT + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if let Some(open) = share::live(root).into_iter().find(|s| s.service == service) {
            return print(&open, json);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    anyhow::bail!(t!(
        "cmd_misc_share_no_url",
        service = service,
        log = log_path.display().to_string()
    ))
}

async fn foreground(
    root: &Path,
    service: &str,
    hostname: &str,
    proxy_port: u16,
    json: bool,
) -> Result<()> {
    let (bin, args) = share::cloudflared(proxy_port, hostname);
    let mut cmd = std::process::Command::new(&bin);
    // hostd and Atlas Desktop run this through `atlas_share` without a console: cloudflared must not open one.
    atlas_core::sys::CommandExt::no_window(&mut cmd);
    let mut child = match cmd
        .args(&args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            anyhow::bail!(t!("cmd_misc_share_no_cloudflared"))
        }
        Err(e) => return Err(e.into()),
    };
    // cloudflared prints its banner (and the URL) on stderr; read both pipes until the URL shows up.
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(pipe).lines().map_while(Result::ok) {
                if let Some(url) = share::url_in(&line) {
                    let _ = tx.send(url);
                }
            }
        });
    }
    let Ok(url) = rx.recv_timeout(URL_WAIT) else {
        let _ = child.kill();
        anyhow::bail!(t!("cmd_misc_share_cloudflared_silent"));
    };
    let open = Share {
        service: service.to_string(),
        url,
        provider: share::PROVIDER.into(),
        pid: std::process::id(),
    };
    share::record(root, &open)?;
    print(&open, json)?;
    // Open until Ctrl-C, `--stop` (SIGTERM to this process), cloudflared ending, or the run no longer serving the name.
    let still_served = || {
        atlas_core::proxy::Routes::machine()
            .live()
            .is_ok_and(|r| r.iter().any(|r| r.hostname == hostname))
    };
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = terminated() => break,
            () = tokio::time::sleep(ROUTE_CHECK) => {
                if !matches!(child.try_wait(), Ok(None)) || !still_served() {
                    break;
                }
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    share::forget(root, service, open.pid)?;
    Ok(())
}

/// SIGTERM (what `--stop` sends). Windows ends the process without a signal, so only Ctrl-C and the checks apply.
async fn terminated() {
    #[cfg(unix)]
    {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
            return;
        }
    }
    std::future::pending::<()>().await;
}
