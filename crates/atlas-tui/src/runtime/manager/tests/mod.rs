use std::time::Duration;

use super::actions::{ActionGuard, Workplace, end_action, run_action_streaming};
use super::graph::resolve_order;
use super::*;
use crate::config::{ProjectConfig, ServiceDef};
use crate::runtime::logs::LogStream;
use crate::runtime::service::ServiceState;

mod action_runs;
pub(crate) mod docker_down;
mod infra_start;
#[cfg(unix)]
mod login_path;
mod offloop;
mod port_conflict;
mod session_env;
mod start_stop;
mod web_ready;

fn test_config() -> ProjectConfig {
    let mut services = HashMap::new();
    services.insert(
        "db".to_string(),
        ServiceDef {
            open_key: None,
            env: Default::default(),
            command: Some("docker compose up postgres".to_string()),
            dir: None,
            port: Some(5432),
            health: None,
            critical: Some(true),
            depends_on: None,
            enabled: None,
            hide_logs: None,
            lock_file: None,
            open_url: None,
            critical_help: None,
            ..Default::default()
        },
    );
    services.insert(
        "api".to_string(),
        ServiceDef {
            open_key: None,
            env: Default::default(),
            command: Some("cargo run --bin api".to_string()),
            dir: None,
            port: Some(3000),
            health: Some("http://localhost:3000/health".to_string()),
            critical: Some(true),
            depends_on: Some(crate::config::DependsOn::List(vec!["db".to_string()])),
            enabled: None,
            hide_logs: None,
            lock_file: None,
            open_url: None,
            critical_help: None,
            ..Default::default()
        },
    );
    services.insert(
        "web".to_string(),
        ServiceDef {
            open_key: None,
            env: Default::default(),
            command: Some("bun run dev".to_string()),
            dir: None,
            port: Some(5173),
            health: None,
            critical: None,
            depends_on: Some(crate::config::DependsOn::List(vec!["api".to_string()])),
            enabled: None,
            hide_logs: None,
            lock_file: None,
            open_url: None,
            critical_help: None,
            ..Default::default()
        },
    );

    ProjectConfig {
        name: "test-project".to_string(),
        services,
        ..Default::default()
    }
}

fn one_service_cfg(command: &str, port: Option<u16>) -> ProjectConfig {
    let mut services = HashMap::new();
    services.insert(
        "svc".to_string(),
        ServiceDef {
            open_key: None,
            env: Default::default(),
            command: Some(crate::runtime::process::test_sh(command)),
            dir: None,
            port,
            health: None,
            critical: None,
            depends_on: None,
            enabled: None,
            hide_logs: None,
            lock_file: None,
            open_url: None,
            critical_help: None,
            ..Default::default()
        },
    );
    ProjectConfig {
        name: "t".to_string(),
        services,
        ..Default::default()
    }
}

fn yaml_cfg(yaml: &str) -> ProjectConfig {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("atlas.yaml"), yaml).unwrap();
    crate::config::load(dir.path()).unwrap()
}

/// Wait (bounded) until a service's child has exited. Fixed sleeps raced slow process startup
/// (`cmd /d /s /c` on Windows CI saw `Starting` after 300 ms, run 39356068863). tokio caches the
/// exit status, so `check_health`'s own `try_wait` still sees it afterward.
pub(super) async fn until_child_exited(m: &mut ServiceManager, name: &str) {
    let deadline = std::time::Instant::now() + atlas_core::scaling::HANG;
    while std::time::Instant::now() < deadline {
        let running = m
            .services
            .get_mut(name)
            .and_then(|s| s.child.as_mut())
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !running {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("{name}: child still running after the hang ceiling");
}

// #871: `port_env` hands the port to a server that does not read `PORT` (Laravel's `SERVER_PORT`), and `PORT` stays.
#[tokio::test]
async fn port_env_reaches_the_process_next_to_port() {
    let dir = tempfile::TempDir::new().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cfg = one_service_cfg("echo PORTS=$PORT/$SERVER_PORT; sleep 30", Some(24555));
    cfg.services.get_mut("svc").unwrap().port_env = Some("SERVER_PORT".into());
    let mut mgr = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    mgr.start_service("svc").await;
    let line = tokio::time::timeout(atlas_core::scaling::HANG, async {
        while let Some(ev) = rx.recv().await {
            if let ManagerEvent::LogLine { line, .. } = ev
                && line.starts_with("PORTS=")
            {
                return line;
            }
        }
        String::new()
    })
    .await
    .unwrap_or_default();
    mgr.stop_service("svc").await;
    assert_eq!(line, "PORTS=24555/24555");
}

// #875: once the proxy has a CA, every service gets it as `NODE_EXTRA_CA_CERTS`, so a Node server's `fetch` of an https
// Atlas URL trusts it; a value the service's own `env:` sets wins.
#[tokio::test]
async fn services_get_the_proxys_ca_as_node_extra_ca_certs_unless_they_set_one() {
    let home = tempfile::TempDir::new().unwrap();
    unsafe { std::env::set_var("HOME", home.path()) };
    let ca = atlas_core::proxy::ca_cert_path(&atlas_core::proxy::dir());
    std::fs::create_dir_all(ca.parent().unwrap()).unwrap();
    std::fs::write(&ca, "ca").unwrap();
    let seen = |own: Option<&str>| {
        let own = own.map(str::to_string);
        async move {
            let dir = tempfile::TempDir::new().unwrap();
            let (tx, mut rx) = mpsc::unbounded_channel();
            let mut cfg = one_service_cfg("echo CA=$NODE_EXTRA_CA_CERTS; sleep 30", None);
            if let Some(v) = own {
                cfg.services
                    .get_mut("svc")
                    .unwrap()
                    .env
                    .insert("NODE_EXTRA_CA_CERTS".into(), v);
            }
            let mut mgr = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
            mgr.start_service("svc").await;
            let line = tokio::time::timeout(atlas_core::scaling::HANG, async {
                while let Some(ev) = rx.recv().await {
                    if let ManagerEvent::LogLine { line, .. } = ev
                        && line.starts_with("CA=")
                    {
                        return line;
                    }
                }
                String::new()
            })
            .await
            .unwrap_or_default();
            mgr.stop_service("svc").await;
            line
        }
    };
    assert_eq!(seen(None).await, format!("CA={}", ca.display()));
    assert_eq!(seen(Some("/mine.pem")).await, "CA=/mine.pem");
}

// #876: an agent reads where a service answers from the status file, `atlas_status`, `atlas_url` and `--status`, all
// from the run's own addresses: the name through the proxy when this run serves it, else `localhost:<port>`.
#[tokio::test]
async fn every_agent_surface_carries_the_url_the_run_serves() {
    let dir = tempfile::TempDir::new().unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let mut cfg = one_service_cfg("sleep 30", Some(24611));
    cfg.name = "shop".into();
    cfg.proxy_state = Some(atlas_core::proxy::State {
        pid: std::process::id(),
        port: 7980,
        ..Default::default()
    });
    let mut mgr = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    mgr.start_service("svc").await;
    mgr.check_health().await;

    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".logs/.tui-status.json")).unwrap(),
    )
    .unwrap();
    let want = "http://shop.localhost:7980";
    assert_eq!(file["services"]["svc"]["url"], want);
    assert_eq!(file["services"]["svc"]["hostname"], "shop.localhost");

    let call = |tool: &'static str, args: serde_json::Value| {
        let root = dir.path().to_path_buf();
        async move {
            let out = crate::mcp::tools::call(&root, tool, &args).await.unwrap();
            serde_json::from_str::<serde_json::Value>(&out).unwrap()
        }
    };
    assert_eq!(
        call("atlas_status", serde_json::json!({})).await["services"][0]["url"],
        want
    );
    let one = call("atlas_url", serde_json::json!({"service": "svc"})).await;
    assert_eq!(
        (one["url"].as_str(), one["port"].as_u64()),
        (Some(want), Some(24611))
    );
    assert!(
        crate::status::live_status(dir.path())
            .unwrap()
            .contains(&format!("  ↳ {want}\n"))
    );
    mgr.stop_service("svc").await;

    // No proxy: the URL is the port, and `--status` adds no line (its bytes stay as before).
    let plain_dir = tempfile::TempDir::new().unwrap();
    let (tx, _rx) = mpsc::unbounded_channel();
    let mut plain = ServiceManager::new(
        plain_dir.path().to_path_buf(),
        &one_service_cfg("sleep 30", Some(24612)),
        tx,
    );
    plain.start_service("svc").await;
    plain.check_health().await;
    let row = &crate::status::live_snapshot(plain_dir.path())
        .unwrap()
        .services[0];
    assert_eq!(row.url.as_deref(), Some("http://localhost:24612"));
    assert!(
        !crate::status::live_status(plain_dir.path())
            .unwrap()
            .contains("↳ http")
    );
    plain.stop_service("svc").await;
}

// #873: a service finds its peers through references and injected variables, from the run's own addresses.
#[tokio::test]
async fn references_and_peer_urls_reach_the_process() {
    let dir = tempfile::TempDir::new().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let yaml = format!(
        "name: shop\nservices:\n  api:\n    command: 'sleep 30'\n    port: 24701\n  web:\n    command: '{}'\n    port: 24702\n    env:\n      API: '${{api.internal_url}}'\n",
        crate::runtime::process::test_sh(
            "echo REFS=${api.url}/$API/${self.port}/$ATLAS_URL_API/$ATLAS_URL; sleep 30"
        )
    );
    let cfg: ProjectConfig = serde_norway::from_str(&yaml).unwrap();
    let mut mgr = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    mgr.start_service("web").await;
    let line = tokio::time::timeout(atlas_core::scaling::HANG, async {
        while let Some(ev) = rx.recv().await {
            if let ManagerEvent::LogLine { line, .. } = ev
                && line.starts_with("REFS=")
            {
                return line;
            }
        }
        String::new()
    })
    .await
    .unwrap_or_default();
    mgr.stop_service("web").await;
    assert_eq!(
        line,
        "REFS=http://localhost:24701/http://127.0.0.1:24701/24702/http://localhost:24701/http://localhost:24702"
    );
}

// #872: a `port: auto` service whose server ignores PORT is started with the port as flags; a fixed port is not.
#[cfg(unix)]
#[tokio::test]
async fn a_port_auto_vite_gets_the_port_as_flags_and_a_fixed_port_one_does_not() {
    use std::os::unix::fs::PermissionsExt;
    let bin = tempfile::TempDir::new().unwrap();
    let vite = bin.path().join("vite");
    std::fs::write(&vite, "#!/bin/sh\necho ARGS=\"$*\"\nsleep 30\n").unwrap();
    std::fs::set_permissions(&vite, std::fs::Permissions::from_mode(0o755)).unwrap();
    let first_args = |auto: bool| {
        let vite = vite.display().to_string();
        async move {
            let dir = tempfile::TempDir::new().unwrap();
            let (tx, mut rx) = mpsc::unbounded_channel();
            let mut cfg = one_service_cfg("", Some(24801));
            cfg.services.get_mut("svc").unwrap().command = Some(vite);
            if auto {
                cfg.auto_ports.insert("svc".into());
            }
            let mut mgr = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
            mgr.start_service("svc").await;
            let line = tokio::time::timeout(atlas_core::scaling::HANG, async {
                while let Some(ev) = rx.recv().await {
                    if let ManagerEvent::LogLine { line, .. } = ev
                        && line.starts_with("ARGS=")
                    {
                        return line;
                    }
                }
                String::new()
            })
            .await
            .unwrap_or_default();
            mgr.stop_service("svc").await;
            line
        }
    };
    assert_eq!(
        first_args(true).await,
        "ARGS=--port 24801 --strictPort --host 127.0.0.1"
    );
    assert_eq!(first_args(false).await, "ARGS=");
}
