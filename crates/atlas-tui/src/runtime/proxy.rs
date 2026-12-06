//! The runner's side of the local proxy (#874): start it when the project serves something, publish the project's
//! names, take them back on exit. One runner per checkout (the singleton lock), so the runner's pid owns the routes.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use atlas_core::proxy::{Route, Routes};
use atlas_i18n::t;

use crate::config::ProjectConfig;

/// Set once this process published routes: only then does a reload publish again (a test process that reloads
/// while a developer's proxy runs must not put its routes on it).
static PUBLISHING: AtomicBool = AtomicBool::new(false);

/// Held for the whole run: its routes are withdrawn when it drops.
pub struct Published {
    owner: u32,
}

impl Published {
    /// Start the proxy when needed and publish `cfg`'s names; the URLs in `cfg` then go through the proxy. `None`:
    /// the project opted out, serves nothing, or this process is not the `atlas` binary (a test binary or the desktop
    /// shell must never launch `<exe> proxy run`). A proxy that cannot start is reported and the run goes on with
    /// plain ports.
    pub fn start(cfg: &mut ProjectConfig, root: &Path) -> Option<Self> {
        if !cfg.proxy_enabled() || !cfg.services.values().any(|s| s.port.is_some()) {
            return None;
        }
        let exe = std::env::current_exe().ok()?;
        if exe.file_stem().and_then(|s| s.to_str()) != Some("atlas") {
            return None;
        }
        match atlas_core::proxy::ensure_running(&exe, &atlas_core::proxy::dir()) {
            Ok(state) => cfg.proxy_state = Some(state),
            Err(e) => {
                eprintln!(
                    "{}",
                    t!("tui_runtime_proxy_unavailable", error = e.to_string())
                );
                return None;
            }
        }
        PUBLISHING.store(true, Ordering::SeqCst);
        publish(cfg, root);
        Some(Published {
            owner: std::process::id(),
        })
    }
}

/// Make `cfg`'s names this runner's whole set again (`atlas_reload`). No-op unless [`Published::start`] published.
pub fn republish(cfg: &ProjectConfig, root: &Path) {
    if PUBLISHING.load(Ordering::SeqCst) && cfg.proxy_enabled() {
        publish(cfg, root);
    }
}

fn publish(cfg: &ProjectConfig, root: &Path) {
    let owner = std::process::id();
    match Routes::machine().publish(owner, routes(cfg, root, owner)) {
        Ok(conflicts) => {
            for c in conflicts {
                eprintln!(
                    "{}",
                    t!(
                        "tui_runtime_proxy_conflict",
                        hostname = c.hostname,
                        root = c.held_by.root.display().to_string(),
                        pid = c.held_by.owner
                    )
                );
            }
        }
        Err(e) => eprintln!(
            "{}",
            t!("tui_runtime_proxy_unavailable", error = e.to_string())
        ),
    }
}

impl Drop for Published {
    fn drop(&mut self) {
        let _ = Routes::machine().withdraw(self.owner);
    }
}

/// One route per enabled service with a port.
pub fn routes(cfg: &ProjectConfig, root: &Path, owner: u32) -> Vec<Route> {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let scope = cfg.address_scope();
    let mut out: Vec<Route> = cfg
        .services
        .iter()
        .filter(|(_, s)| s.is_enabled())
        .filter_map(|(name, s)| {
            Some(Route {
                hostname: scope.hostname(name),
                port: s.port?,
                root: root.clone(),
                service: name.clone(),
                owner,
            })
        })
        .collect();
    out.sort_by(|a, b| a.hostname.cmp(&b.hostname));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_enabled_service_with_a_port_is_routed_at_its_hostname() {
        let cfg: ProjectConfig = serde_norway::from_str(
            "name: shop\nprimary: web\nservices:\n  web: { command: w, port: 3000 }\n  api: { command: a, port: 3001 }\n  worker: { command: k }\n  old: { command: o, port: 3002, enabled: false }\n",
        )
        .unwrap();
        let got: Vec<(String, u16, String)> = routes(&cfg, Path::new("/shop"), 7)
            .into_iter()
            .map(|r| (r.hostname, r.port, r.service))
            .collect();
        assert_eq!(
            got,
            [
                ("api.shop.localhost".to_string(), 3001, "api".to_string()),
                ("shop.localhost".to_string(), 3000, "web".to_string()),
            ]
        );
    }

    #[test]
    fn a_project_that_opts_out_or_a_run_with_atlas_proxy_0_publishes_nothing() {
        let mut off: ProjectConfig = serde_norway::from_str(
            "name: shop\nproxy: false\nservices:\n  web: { command: w, port: 3000 }\n",
        )
        .unwrap();
        assert!(Published::start(&mut off, Path::new("/shop")).is_none());
        assert_eq!(off.proxy_state, None);
        // A test binary is not `atlas`: it never launches a proxy even when the project wants one.
        let mut on: ProjectConfig =
            serde_norway::from_str("name: shop\nservices:\n  web: { command: w, port: 3000 }\n")
                .unwrap();
        assert!(Published::start(&mut on, Path::new("/shop")).is_none());
    }
}
