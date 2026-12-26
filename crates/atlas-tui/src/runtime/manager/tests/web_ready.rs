//! A service with a web address and no `health:` is Running only once something came back on its port, and a port
//! held by a sibling service never counts as this service's own.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::Sender;

use super::*;

fn cfg(services: &[(&str, ServiceDef)]) -> ProjectConfig {
    let mut c = test_config();
    c.services = services
        .iter()
        .map(|(n, d)| ((*n).to_string(), d.clone()))
        .collect();
    c
}

fn service(command: &str, port: u16, web: bool) -> ServiceDef {
    ServiceDef {
        command: Some(crate::runtime::process::test_sh(command)),
        port: Some(port),
        open_url: web.then(|| format!("http://localhost:{port}")),
        start_timeout: Some(1),
        ..Default::default()
    }
}

/// A server on a port of this process that accepts every connection and, after `delay`, writes `reply`.
/// `None` never answers and keeps the connection open: the endless loading.
fn server(reply: Option<&'static [u8]>, delay: Duration) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (held, _keep): (Sender<std::net::TcpStream>, _) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _keep = _keep;
        for conn in l.incoming() {
            let Ok(mut conn) = conn else { break };
            let held = held.clone();
            std::thread::spawn(move || match reply {
                Some(reply) => {
                    std::thread::sleep(delay);
                    let _ = conn.read(&mut [0u8; 64]);
                    let _ = conn.write_all(reply);
                }
                None => {
                    let _ = held.send(conn);
                }
            });
        }
    });
    port
}

/// Whether `name` is told Running within `within`.
async fn turns_running(
    mgr: &mut ServiceManager,
    rx: &mut mpsc::UnboundedReceiver<ManagerEvent>,
    name: &str,
    within: Duration,
) -> bool {
    let until = tokio::time::Instant::now() + within;
    while tokio::time::Instant::now() < until {
        while let Ok(event) = rx.try_recv() {
            if let ManagerEvent::StateChanged { name: n, state } = event
                && n == name
            {
                mgr.update_state(&n, state.clone());
                if state == ServiceState::Running {
                    return true;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        mgr.check_health().await;
    }
    false
}

async fn start(
    port: u16,
    web: bool,
) -> (
    ServiceManager,
    mpsc::UnboundedReceiver<ManagerEvent>,
    tempfile::TempDir,
) {
    let dir = tempfile::TempDir::new().unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let config = cfg(&[("web", service("sleep 30", port, web))]);
    let mut mgr = ServiceManager::new(dir.path().to_path_buf(), &config, tx);
    mgr.start_service("web").await;
    (mgr, rx, dir)
}

/// Incident (P0009): the card said running and the page loaded for ever.
#[tokio::test]
async fn a_web_server_that_accepts_and_never_answers_stays_starting_and_says_why() {
    let (mut mgr, mut rx, _dir) = start(server(None, Duration::ZERO), true).await;
    assert!(!turns_running(&mut mgr, &mut rx, "web", Duration::from_secs(3)).await);
    assert_eq!(
        mgr.get_state("web"),
        Some(ServiceState::Starting),
        "past start_timeout it still waits"
    );
    let note = mgr.service_note("web").unwrap_or_default();
    assert!(note.contains("has not answered"), "{note}");
    mgr.stop_all().await;
}

/// A first compile: the answer comes late, and any status counts.
#[tokio::test]
async fn a_web_server_that_answers_late_with_an_error_status_turns_running() {
    let port = server(
        Some(b"HTTP/1.1 500 Internal Server Error\r\n\r\n"),
        Duration::from_secs(3),
    );
    let (mut mgr, mut rx, _dir) = start(port, true).await;
    assert!(turns_running(&mut mgr, &mut rx, "web", Duration::from_secs(12)).await);
    mgr.stop_all().await;
}

/// A database or gRPC port has no web address: a connection is all it is asked for.
#[tokio::test]
async fn a_port_with_no_web_address_turns_running_on_a_connection_alone() {
    let (mut mgr, mut rx, _dir) = start(server(None, Duration::ZERO), false).await;
    assert!(turns_running(&mut mgr, &mut rx, "web", Duration::from_secs(5)).await);
    mgr.stop_all().await;
}

/// `web` took `admin`'s port (its own was busy): `admin` must not turn Running on it, before or after its start
/// timeout, and says who holds the port.
#[cfg(unix)]
#[tokio::test]
async fn a_port_taken_by_a_sibling_service_is_that_sibling_s_and_is_said_so() {
    let free = || {
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let (admin_port, web_port) = (free(), free());
    let take = format!(
        "ATLAS_TEST_PORT_HOLDER={admin_port} exec '{}' --exact runtime::manager::tests::port_conflict::port_holder_helper --nocapture",
        std::env::current_exe().unwrap().display()
    );
    let dir = tempfile::TempDir::new().unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let config = cfg(&[
        ("admin", service("sleep 30", admin_port, false)),
        ("web", service(&take, web_port, false)),
    ]);
    let mut mgr = ServiceManager::new(dir.path().to_path_buf(), &config, tx);
    mgr.start_service("admin").await;
    mgr.start_service("web").await;

    assert!(!turns_running(&mut mgr, &mut rx, "admin", Duration::from_secs(4)).await);
    assert_ne!(mgr.get_state("admin"), Some(ServiceState::Running));
    let note = mgr.service_note("admin").unwrap_or_default();
    assert!(note.contains("service `web`"), "{note}");
    assert!(
        mgr.port_conflict("web").is_none(),
        "the conflict is told on the service whose port it is"
    );
    mgr.stop_all().await;
}
