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
tunnel: { ssh_host: h, local_port: 15432, remote_host: localhost, remote_port: 5432 }
services:
  db: { port: 15999, critical: true }
  quiet: { port: 15998, hide_logs: false }
  web: { command: sleep 30 }
";

fn app_of(yaml: &str) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    // A service that stays up in the platform's own shell.
    let yaml = yaml.replace("sleep 30", &crate::runtime::process::test_sh("sleep 30"));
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

#[test]
fn shift_l_copies_what_the_filters_show() {
    let (_dir, mut app) = app_of(STACK);
    log(&mut app, "web", "GET /health 200");
    log(&mut app, "web", "ERROR payment failed");
    app.logs.search_mode = SearchMode::Filter;
    app.logs.log_search_input = "payment".into();
    app.update(Message::CopyLogs);
    let text = copied(&mut app).unwrap();
    assert!(
        text.contains("payment failed") && !text.contains("/health"),
        "{text}"
    );

    app.logs.log_search_input.clear();
    app.logs.level_filter = LevelFilter::Error;
    app.update(Message::CopyLogs);
    let text = copied(&mut app).unwrap();
    assert!(
        text.contains("payment failed") && !text.contains("/health"),
        "{text}"
    );
}

#[test]
fn a_failed_copy_does_not_say_it_copied() {
    let (_dir, mut app) = app_of(STACK);
    let success = atlas_i18n::t!("tui_runtime_app_toast_logs_copied");
    app.update(Message::ClipboardResult {
        success: success.clone(),
        error: Some("xclip: not found".into()),
    });
    assert_ne!(app.toast.unwrap().0, success);
}

#[test]
fn issues_show_the_line_without_color_codes() {
    let (_dir, mut app) = app_of(STACK);
    if let Ok(mut last) = app.manager.services["db"].last_log.lock() {
        *last = "\x1b[31mconnection refused\x1b[0m".into();
    }
    app.manager.update_state("db", ServiceState::Failed);
    let shown = screen(&app, 160, 40);
    assert!(
        shown.contains("connection refused") && !shown.contains("[31m"),
        "{shown}"
    );
}

#[test]
fn the_screen_says_dependencies_are_installing() {
    let (_dir, mut app) = app_of(STACK);
    app.deps_pending = true;
    let shown = screen(&app, 140, 40);
    assert!(shown.contains(".logs/setup.log"), "{shown}");
}

#[test]
fn the_splash_fits_a_narrow_terminal() {
    let (_dir, mut app) = app_of(STACK);
    app.splash_done = false;
    let shown = screen(&app, 60, 20);
    assert!(shown.contains("codeatlas"), "{shown}");
}

#[test]
fn a_long_toast_is_wrapped_not_cut() {
    let (_dir, mut app) = app_of(STACK);
    app.toast = Some((
        "the tunnel could not be opened because the key was refused by the server".into(),
        ToastVariant::Error,
        std::time::Instant::now() - Duration::from_secs(1),
    ));
    let shown = screen(&app, 100, 30);
    for word in ["tunnel", "because", "refused", "server"] {
        assert!(shown.contains(word), "{word}: {shown}");
    }
}

#[test]
fn a_service_with_no_command_has_a_tab_only_once_it_failed() {
    let (_dir, mut app) = app_of(STACK);
    assert!(!app.tabs.contains(&"db".to_string()), "{:?}", app.tabs);
    assert!(
        app.tabs.contains(&"quiet".to_string()),
        "an explicit hide_logs: false wins"
    );
    app.manager.update_state("db", ServiceState::Failed);
    app.update(Message::Tick);
    assert!(
        app.tabs.contains(&"db".to_string()),
        "the reason is readable"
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

#[tokio::test]
async fn quit_shows_progress_and_stops_a_running_action() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("action.pid");
    // Relative `action.pid` (an action runs in the project's folder) and block scalars: no path and
    // no quoting goes through YAML. Unix's service ignores TERM, so there is a grace to count down.
    let (service, action) = if cfg!(windows) {
        (
            crate::runtime::process::test_sh("sleep 30"),
            r#"powershell -NoProfile -Command "Set-Content -Path action.pid -Value $PID; Start-Sleep 30""#,
        )
    } else {
        (
            "trap '' TERM; sleep 30".to_string(),
            "echo $$ > action.pid; sleep 30",
        )
    };
    let yaml = format!(
        "name: t\nservices:\n  web:\n    command: |-\n      {service}\nactions:\n  - key: x\n    label: job\n    command: |-\n      {action}\n"
    );
    std::fs::write(dir.path().join("atlas.yaml"), yaml).unwrap();
    let cfg = crate::config::load(dir.path()).unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let manager = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    let (keys, events) = EventHandler::test_channel();
    let mut app = App::new(cfg, manager, rx, events, false);
    app.splash_done = true;
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();

    let written = pid_file.clone();
    tokio::spawn(async move {
        let key = |c, m| Event::Key(KeyEvent::new(KeyCode::Char(c), m));
        tokio::time::sleep(Duration::from_millis(500)).await;
        let _ = keys.send(key('x', KeyModifiers::NONE));
        while std::fs::read_to_string(&written).map_or(true, |s| s.trim().is_empty()) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = keys.send(key('c', KeyModifiers::CONTROL));
        std::future::pending::<()>().await;
        drop(keys);
    });

    tokio::time::timeout(atlas_core::scaling::HANG, app.run(&mut terminal))
        .await
        .expect("quit hung")
        .unwrap();
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let alive = atlas_core::sys::pid_alive(pid);
    if alive {
        atlas_core::sys::force_kill(pid);
    }
    assert!(!alive, "the action survived quit");
    let shown = text_of(terminal.backend());
    assert!(shown.contains("Stopping"), "no progress was drawn: {shown}");
}
