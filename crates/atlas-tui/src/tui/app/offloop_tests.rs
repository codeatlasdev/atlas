//! Nothing slow is awaited on the UI loop: a probe that never answers, a device listing.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::config::{ProjectConfig, ServiceDef};
use crate::event::{Event, EventHandler};
use crate::runtime::manager::ServiceManager;

/// Answers the first request with 200 and then never answers again; counts the connections.
async fn answers_once() -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&seen);
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((mut sock, _)) = listener.accept().await {
            if count.fetch_add(1, Ordering::SeqCst) == 0 {
                let mut buf = [0u8; 1024];
                let _ = sock.read(&mut buf).await;
                let _ = sock
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .await;
            } else {
                held.push(sock);
            }
        }
    });
    (port, seen)
}

/// Regression (P0079, "the TUI freezes now and then"): the loop awaited the health probes, so a
/// service that stopped answering held every key and frame for the whole probe timeout.
#[tokio::test]
async fn the_loop_handles_keys_and_draws_while_a_probe_never_answers() {
    let (port, seen) = answers_once().await;
    let dir = tempfile::tempdir().unwrap();
    let cfg = ProjectConfig {
        name: "t".into(),
        services: HashMap::from([(
            "svc".to_string(),
            ServiceDef {
                command: Some(crate::runtime::process::test_sh("sleep 30")),
                health: Some(format!("http://127.0.0.1:{port}/")),
                health_timeout: Some(3600),
                ..Default::default()
            },
        )]),
        ..Default::default()
    };
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let manager = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    let (keys, events) = EventHandler::test_channel();
    let mut app = App::new(cfg, manager, rx, events, false);
    app.splash_done = true;
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();

    let ticks = keys.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if ticks.send(Event::Tick).is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        // Past the watcher's own probe: the loop's health check is now inside a probe too.
        while seen.load(Ordering::SeqCst) < 3 {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let key = |c, m| Event::Key(KeyEvent::new(KeyCode::Char(c), m));
        let _ = keys.send(key('?', KeyModifiers::NONE));
        tokio::time::sleep(Duration::from_millis(300)).await;
        let _ = keys.send(key('c', KeyModifiers::CONTROL));
    });

    tokio::time::timeout(atlas_core::scaling::HANG, app.run(&mut terminal))
        .await
        .expect("the loop stopped handling keys while a probe was out")
        .unwrap();
    assert!(
        app.layer == Layer::Help,
        "the key pressed during the hung probe was handled"
    );
    let screen: String = terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|c| c.symbol())
        .collect();
    assert!(
        screen.contains(&atlas_i18n::t!("tui_runtime_views_help_title")),
        "and a frame with its effect was drawn: {screen}"
    );
}

/// The picker opens at once and shows "detecting"; the listing arrives later as an event.
#[tokio::test]
async fn detecting_devices_does_not_hold_the_loop() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = ProjectConfig::default();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let manager = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    let (_, events) = EventHandler::test_channel();
    let mut app = App::new(cfg, manager, rx, events, false);
    app.update(Message::ShowDevicePicker {
        action_key: 'i',
        platform: crate::config::SessionPlatform::Android,
    });
    app.execute_effects().await;
    assert!(
        matches!(
            app.layer,
            Layer::DevicePicker {
                detecting: true,
                ..
            }
        ),
        "the listing was awaited on the loop"
    );
    let event = tokio::time::timeout(atlas_core::scaling::HANG, app.manager_rx.recv())
        .await
        .expect("the listing never came back")
        .unwrap();
    app.apply_manager_event(event);
    assert!(matches!(
        app.layer,
        Layer::DevicePicker {
            detecting: false,
            ..
        }
    ));
}
