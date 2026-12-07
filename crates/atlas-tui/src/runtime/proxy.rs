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

/// Make `cfg`'s names this runner's whole set again (`atlas_reload`), and point its URLs at the proxy that runs now.
/// No-op unless [`Published::start`] published.
pub fn republish(cfg: &mut ProjectConfig, root: &Path) {
    if PUBLISHING.load(Ordering::SeqCst) && cfg.proxy_enabled() {
        cfg.proxy_state = atlas_core::proxy::running(&atlas_core::proxy::dir());
        publish(cfg, root);
    }
}

/// For a reader of a run it does not own (the attached TUI, MCP): URLs go through the proxy when it runs and serves
/// this checkout's names right now.
pub fn adopt(cfg: &mut ProjectConfig, root: &Path) {
    if !cfg.proxy_enabled() {
        return;
    }
    let Some(state) = atlas_core::proxy::running(&atlas_core::proxy::dir()) else {
        return;
    };
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    if Routes::machine()
        .live()
        .is_ok_and(|routes| routes.iter().any(|r| r.root == root))
    {
        cfg.proxy_state = Some(state);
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

/// The variable Node and Bun read extra trusted roots from.
pub const NODE_CA_ENV: &str = "NODE_EXTRA_CA_CERTS";

/// The local CA's certificate when the proxy made one (#875): what services get as `NODE_EXTRA_CA_CERTS`.
pub fn node_ca() -> Option<std::path::PathBuf> {
    Some(atlas_core::proxy::ca_cert_path(&atlas_core::proxy::dir())).filter(|p| p.is_file())
}

/// One route per enabled service with a port, and one per `routes:` entry.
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
                on_request: s.starts_on_request(),
            })
        })
        .collect();
    out.extend(cfg.routes.iter().map(|(name, port)| Route {
        hostname: scope.hostname(name),
        port: *port,
        root: root.clone(),
        service: name.clone(),
        owner,
        on_request: false,
    }));
    out.sort_by(|a, b| a.hostname.cmp(&b.hostname));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_enabled_service_with_a_port_is_routed_at_its_hostname() {
        let cfg: ProjectConfig = serde_norway::from_str(
            "name: shop\nprimary: web\nservices:\n  web: { command: w, port: 3000 }\n  api: { command: a, port: 3001, autostart: on_request }\n  worker: { command: k }\n  old: { command: o, port: 3002, enabled: false }\nroutes:\n  mailpit: 8025\n",
        )
        .unwrap();
        let got: Vec<(String, u16, String, bool)> = routes(&cfg, Path::new("/shop"), 7)
            .into_iter()
            .map(|r| (r.hostname, r.port, r.service, r.on_request))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "api.shop.localhost".to_string(),
                    3001,
                    "api".to_string(),
                    true
                ),
                (
                    "mailpit.shop.localhost".to_string(),
                    8025,
                    "mailpit".to_string(),
                    false
                ),
                ("shop.localhost".to_string(), 3000, "web".to_string(), false),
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

    // A proxy that runs for another project serves none of this one's names: URLs must stay on the ports until this
    // checkout's names are live (the TUI owner path once showed proxied URLs that answered 404).
    #[test]
    fn a_reader_adopts_the_proxy_only_for_a_checkout_whose_names_are_live() {
        let home = tempfile::TempDir::new().unwrap();
        unsafe { std::env::set_var("HOME", home.path()) };
        let (shop, other) = (home.path().join("shop"), home.path().join("other"));
        std::fs::create_dir_all(&shop).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            shop.join("atlas.yaml"),
            "name: shop\nservices:\n  web: { command: w, port: 3000 }\n",
        )
        .unwrap();
        std::fs::write(
            other.join("atlas.yaml"),
            "name: other\nservices:\n  web: { command: w, port: 3001 }\n",
        )
        .unwrap();
        let dir = atlas_core::proxy::dir();
        std::fs::create_dir_all(&dir).unwrap();
        let state = atlas_core::proxy::State {
            pid: std::process::id(),
            port: 7980,
            ..Default::default()
        };
        atlas_core::proxy::write_state(&dir, &state).unwrap();
        Routes::machine()
            .publish(
                std::process::id(),
                routes(&crate::config::load(&shop).unwrap(), &shop, 0),
            )
            .unwrap();

        let mut cfg = crate::config::load(&other).unwrap();
        assert_eq!(
            cfg.proxy_state, None,
            "the loader never points URLs at a proxy"
        );
        adopt(&mut cfg, &other);
        assert_eq!(cfg.proxy_state, None, "other's names are not on the proxy");
        assert_eq!(
            cfg.address("web").unwrap().url.as_deref(),
            Some("http://localhost:3001")
        );

        let mut cfg = crate::config::load(&shop).unwrap();
        adopt(&mut cfg, &shop);
        assert_eq!(cfg.proxy_state, Some(state));
        assert_eq!(
            cfg.address("web").unwrap().url.as_deref(),
            Some("http://shop.localhost:7980")
        );
    }
}
