//! Public shares (#882): `atlas share <service>` opens a public URL to one service through a tunnel provider, for a
//! webhook, a phone off the network or a reviewer. The tunnel points at the local proxy with the service's name as the
//! `Host`, so the dev server sees the name it already accepts (`web.shop.localhost`) and nothing restarts.
//!
//! A share is a process: the CLI that opened it (in the foreground, or detached with `--detach`) keeps the provider
//! running and records itself in `<checkout>/.logs/.shares.json`, read by `atlas_status`. It ends with Ctrl-C,
//! `atlas share <service> --stop`, or when no run serves the service's name any more.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The provider binary, `cloudflared` unless `ATLAS_CLOUDFLARED_BIN` names another (tests, a pinned install).
pub const CLOUDFLARED_ENV: &str = "ATLAS_CLOUDFLARED_BIN";
pub const PROVIDER: &str = "cloudflare";

/// One open share.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Share {
    pub service: String,
    pub url: String,
    pub provider: String,
    /// The `atlas share` process that holds it open.
    pub pid: u32,
}

fn path(root: &Path) -> PathBuf {
    crate::runtime::log_dir(root).join(".shares.json")
}

fn read(root: &Path) -> BTreeMap<String, Share> {
    std::fs::read(path(root))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The shares of the checkout at `root` whose process still runs, by service name.
pub fn live(root: &Path) -> Vec<Share> {
    read(root)
        .into_values()
        .filter(|s| atlas_core::sys::pid_alive(s.pid))
        .collect()
}

/// Record `share` as open (replacing an older one of the same service).
pub fn record(root: &Path, share: &Share) -> std::io::Result<()> {
    let mut all = read(root);
    all.insert(share.service.clone(), share.clone());
    write(root, &all)
}

/// Forget `service`'s share when `pid` is the one that recorded it (a newer share of the service stays).
pub fn forget(root: &Path, service: &str, pid: u32) -> std::io::Result<()> {
    let mut all = read(root);
    if all.get(service).is_some_and(|s| s.pid == pid) {
        all.remove(service);
        write(root, &all)?;
    }
    Ok(())
}

fn write(root: &Path, all: &BTreeMap<String, Share>) -> std::io::Result<()> {
    let data = serde_json::to_vec_pretty(all).map_err(std::io::Error::other)?;
    crate::runtime::ensure_log_dir(&crate::runtime::log_dir(root))?;
    atlas_core::fs::write_atomic(&path(root), &data, atlas_core::fs::Mode::Default)
}

/// `cloudflared tunnel` to the proxy's http port, rewriting `Host` to the service's name (a quick tunnel: no account).
pub fn cloudflared(proxy_port: u16, hostname: &str) -> (String, Vec<String>) {
    let bin = std::env::var(CLOUDFLARED_ENV).unwrap_or_else(|_| "cloudflared".into());
    let args = [
        "tunnel",
        "--no-autoupdate",
        "--url",
        &format!("http://127.0.0.1:{proxy_port}"),
        "--http-host-header",
        hostname,
    ]
    .map(str::to_string)
    .to_vec();
    (bin, args)
}

/// The public URL in one line of cloudflared's output (`https://<words>.trycloudflare.com`).
pub fn url_in(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let rest = &line[start..];
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, ':' | '/' | '.' | '-')))
        .unwrap_or(rest.len());
    let url = &rest[..end];
    let host = url.strip_prefix("https://")?;
    (host.ends_with(".trycloudflare.com") && host.len() > ".trycloudflare.com".len())
        .then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_url_is_read_from_cloudflareds_banner_and_nothing_else_counts() {
        assert_eq!(
            url_in("2026-12-06T10:00:00Z INF |  https://quiet-river-1a2b.trycloudflare.com                 |").as_deref(),
            Some("https://quiet-river-1a2b.trycloudflare.com")
        );
        assert_eq!(
            url_in("INF Visit https://www.cloudflare.com/website-terms/ for terms"),
            None
        );
        assert_eq!(url_in("https://.trycloudflare.com"), None);
        assert_eq!(url_in("no url here"), None);
    }

    #[test]
    fn only_shares_whose_process_runs_are_live_and_a_newer_share_is_not_forgotten() {
        let root = tempfile::TempDir::new().unwrap();
        let mine = Share {
            service: "web".into(),
            url: "https://a.trycloudflare.com".into(),
            provider: PROVIDER.into(),
            pid: std::process::id(),
        };
        let dead = Share {
            service: "api".into(),
            pid: u32::MAX - 1,
            ..mine.clone()
        };
        record(root.path(), &mine).unwrap();
        record(root.path(), &dead).unwrap();
        assert_eq!(live(root.path()), std::slice::from_ref(&mine));
        forget(root.path(), "web", 1).unwrap();
        assert_eq!(
            live(root.path()),
            std::slice::from_ref(&mine),
            "another process's forget leaves it"
        );
        forget(root.path(), "web", mine.pid).unwrap();
        assert!(live(root.path()).is_empty());
    }
}
