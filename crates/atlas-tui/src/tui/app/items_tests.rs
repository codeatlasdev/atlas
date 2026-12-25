//! One test per thing he reported about the dashboard.

use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;

use super::*;
use crate::event::{Event, EventHandler};
use crate::runtime::logs::LogStream;
use crate::runtime::manager::ServiceManager;
use crate::runtime::service::ServiceState;

const STACK: &str = "
name: t
tunnel: { ssh_host: h, local_port: 15432, remote_port: 5432 }
services:
  db: { port: 15999, critical: true }
  quiet: { port: 15998, hide_logs: false }
  web: { command: sleep 30 }
";

fn app_of(yaml: &str) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("atlas.yaml"), yaml).unwrap();
    let cfg = crate::config::load(dir.path()).unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let manager = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    let (_, events) = EventHandler::test_channel();
    let mut app = App::new(cfg, manager, rx, events, false);
    app.splash_done = true;
    (dir, app)
}

fn screen(app: &App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|f| app.view(f)).unwrap();
    text_of(terminal.backend())
}

/// The buffer as text with every run of blanks collapsed, so wrapped sentences still match.
fn text_of(backend: &TestBackend) -> String {
    let area = backend.buffer().area;
    let text: String = backend
        .buffer()
        .content
        .chunks(area.width as usize)
        .map(|row| row.iter().map(|c| c.symbol()).collect::<String>() + " ")
        .collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn log(app: &mut App, name: &str, line: &str) {
    app.update(Message::LogLineFrom {
        name: name.into(),
        line: line.into(),
        stream: LogStream::Stdout,
    });
}

fn copied(app: &mut App) -> Option<String> {
    app.effects.drain(..).find_map(|e| match e {
        Effect::CopyToClipboard { text, .. } => Some(text),
        _ => None,
    })
}

#[test]
fn r_on_a_tab_atlas_does_not_run_claims_no_restart() {
    let (_dir, mut app) = app_of(STACK);
    app.tabs.push("db".into());
    for tab in ["db", "quiet", crate::runtime::tunnel::LOG_NAME] {
        app.effects.clear();
        app.toast = None;
        app.update(Message::RestartService(tab.into()));
        assert!(app.effects.is_empty(), "{tab}: nothing can restart it");
        let toast = app.toast.as_ref().expect("it says why").0.clone();
        assert_ne!(
            toast,
            atlas_i18n::t!("tui_runtime_app_toast_restarting", name = tab),
            "{tab}"
        );
    }
    app.update(Message::RestartService("web".into()));
    assert!(
        !app.effects.is_empty(),
        "a service with a command still restarts"
    );
}

#[tokio::test]
async fn a_service_being_restarted_says_so() {
    let (_dir, mut app) = app_of(STACK);
    app.manager.set_off_loop();
    app.manager.start_app_services(&["web".to_string()]).await;
    app.manager.restart_service("web").await;
    let shown = screen(&app, 160, 40);
    assert!(shown.contains("restarting"), "{shown}");
    app.manager.stop_all().await;
}
