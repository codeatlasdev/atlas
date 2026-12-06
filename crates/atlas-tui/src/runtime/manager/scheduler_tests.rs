//! Scheduler behavior: dependency gating, restarts, start timeouts, selection.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::mpsc;

use super::ServiceManager;
use super::types::ManagerEvent;
use crate::config::{DependsOn, ProjectConfig, RestartPolicy, ServiceDef};
use crate::runtime::service::ServiceState;

fn svc(cmd: &str) -> ServiceDef {
    ServiceDef {
        command: Some(crate::runtime::process::test_sh(cmd)),
        ..Default::default()
    }
}

fn deps(pairs: &[(&str, &str)]) -> Option<DependsOn> {
    let yaml: String = pairs.iter().map(|(n, c)| format!("{n}: {c}\n")).collect();
    Some(serde_norway::from_str(&yaml).unwrap())
}

fn manager(
    dir: &tempfile::TempDir,
    services: Vec<(&str, ServiceDef)>,
) -> (ServiceManager, mpsc::UnboundedReceiver<ManagerEvent>) {
    let config = ProjectConfig {
        name: "t".into(),
        services: services
            .into_iter()
            .map(|(n, d)| (n.to_string(), d))
            .collect::<HashMap<_, _>>(),
        ..Default::default()
    };
    let (tx, rx) = mpsc::unbounded_channel();
    (
        ServiceManager::new(PathBuf::from(dir.path()), &config, tx),
        rx,
    )
}

/// Apply the pending watcher/log events, like the headless loop does between ticks.
fn apply_events(m: &mut ServiceManager, rx: &mut mpsc::UnboundedReceiver<ManagerEvent>) {
    while let Ok(ev) = rx.try_recv() {
        match ev {
            ManagerEvent::StateChanged { name, state } => m.update_state(&name, state),
            ManagerEvent::LogReady { name } => m.mark_log_ready(&name),
            _ => {}
        }
    }
}

/// Drive the same loop headless does: apply watcher/log events and tick `check_health` until `done`.
/// It waits for a real event (a child exiting, a line printed), so the only ceiling is the hang detector.
async fn drive(
    m: &mut ServiceManager,
    rx: &mut mpsc::UnboundedReceiver<ManagerEvent>,
    mut done: impl FnMut(&ServiceManager) -> bool,
) {
    let deadline = tokio::time::Instant::now() + atlas_core::scaling::HANG;
    while tokio::time::Instant::now() < deadline {
        apply_events(m, rx);
        m.check_health().await;
        if done(m) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The same loop for a fixed `secs`: a quiet window in which something must NOT happen. A slow machine only
/// makes the window quieter, so it cannot fail the check that follows.
async fn drive_for(
    m: &mut ServiceManager,
    rx: &mut mpsc::UnboundedReceiver<ManagerEvent>,
    secs: u64,
) {
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    while tokio::time::Instant::now() < end {
        apply_events(m, rx);
        m.check_health().await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn names(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn dependent_waits_for_oneshot_to_complete_then_spawns() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(
        &dir,
        vec![
            ("migrate", svc("sleep 1")),
            (
                "api",
                ServiceDef {
                    depends_on: deps(&[("migrate", "completed_successfully")]),
                    ..svc("sleep 30")
                },
            ),
        ],
    );
    m.start_app_services(&names(&["migrate", "api"])).await;
    assert_eq!(m.get_state("api"), Some(ServiceState::Stopped), "gated");
    assert_eq!(
        m.service_note("api").as_deref(),
        Some("waiting for migrate (completed_successfully)")
    );

    drive(&mut m, &mut rx, |m| {
        m.get_state("api") == Some(ServiceState::Running)
    })
    .await;
    assert!(m.completed_ok("migrate"), "implied one-shot completed");
    assert_eq!(m.get_state("migrate"), Some(ServiceState::Stopped));
    assert_eq!(m.get_state("api"), Some(ServiceState::Running));
    m.stop_all().await;
}

#[tokio::test]
async fn failed_dependency_fails_dependents_transitively_with_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(
        &dir,
        vec![
            ("bad", svc("exit 3")),
            (
                "mid",
                ServiceDef {
                    depends_on: deps(&[("bad", "completed_successfully")]),
                    ..svc("sleep 30")
                },
            ),
            (
                "leaf",
                ServiceDef {
                    depends_on: deps(&[("mid", "healthy")]),
                    ..svc("sleep 30")
                },
            ),
        ],
    );
    m.start_app_services(&names(&["bad", "mid", "leaf"])).await;
    drive(&mut m, &mut rx, |m| {
        m.get_state("leaf") == Some(ServiceState::Failed)
    })
    .await;
    assert_eq!(m.get_state("bad"), Some(ServiceState::Failed));
    assert_eq!(m.get_state("mid"), Some(ServiceState::Failed));
    assert_eq!(m.get_state("leaf"), Some(ServiceState::Failed));
    assert_eq!(
        m.fail_reason("mid").as_deref(),
        Some("dependency bad failed")
    );
    assert_eq!(
        m.fail_reason("leaf").as_deref(),
        Some("dependency mid failed")
    );
    assert!(!m.scheduling_pending(), "nothing may wait forever");
    m.stop_all().await;
}

/// `api` and a `web` that waits for `api`'s ready line; `api` runs `api_cmd`.
fn log_ready_pair(
    dir: &tempfile::TempDir,
    api_cmd: &str,
) -> (ServiceManager, mpsc::UnboundedReceiver<ManagerEvent>) {
    manager(
        dir,
        vec![
            (
                "api",
                ServiceDef {
                    ready_log: Some("listening on \\d+".into()),
                    // No port/health: only the log can make it ready.
                    ..svc(api_cmd)
                },
            ),
            (
                "web",
                ServiceDef {
                    depends_on: deps(&[("api", "log_ready")]),
                    ..svc("sleep 30")
                },
            ),
        ],
    )
}

// Flake (Windows CI, 2026-11-15, `Some(Starting)` vs `Some(Stopped)`): this used to print the ready line
// after `sleep 1` and check "not started yet" 300 ms later, a race on a slow runner where starting the
// services took the rest of that second. Each half is now deterministic: a dependency that never prints
// the line keeps `web` stopped however long the loop runs, and one that prints it starts `web`.
#[tokio::test]
async fn log_ready_never_starts_a_dependent_on_liveness_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = log_ready_pair(&dir, "sleep 30");
    m.start_app_services(&names(&["api", "web"])).await;
    // The same loop headless runs (events + health ticks), for a full second: api is alive and silent.
    drive_for(&mut m, &mut rx, 1).await;
    assert_eq!(m.get_state("web"), Some(ServiceState::Stopped));
    m.stop_all().await;
}

#[tokio::test]
async fn log_ready_gates_on_matching_line_and_marks_dependency_running() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = log_ready_pair(&dir, "echo listening on 80; sleep 30");
    m.start_app_services(&names(&["api", "web"])).await;
    drive(&mut m, &mut rx, |m| {
        m.get_state("web") == Some(ServiceState::Running)
    })
    .await;
    assert_eq!(m.get_state("api"), Some(ServiceState::Running));
    assert_eq!(m.get_state("web"), Some(ServiceState::Running));
    m.stop_all().await;
}

#[tokio::test]
async fn on_failure_restarts_then_gives_up_and_never_double_spawns() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("spawns");
    let (mut m, mut rx) = manager(
        &dir,
        vec![(
            "crashy",
            ServiceDef {
                restart: RestartPolicy::OnFailure,
                max_restarts: Some(2),
                ..svc(&format!("echo x >> {}; exit 1", log.display()))
            },
        )],
    );
    m.start_app_services(&names(&["crashy"])).await;
    drive(&mut m, &mut rx, |m| {
        m.fail_reason("crashy")
            .is_some_and(|r| r.contains("gave up"))
    })
    .await;
    assert_eq!(m.get_state("crashy"), Some(ServiceState::Failed));
    assert_eq!(
        m.fail_reason("crashy").as_deref(),
        Some("gave up after 2 restarts")
    );
    // Keep ticking: a gave-up service must stay down.
    drive_for(&mut m, &mut rx, 2).await;
    let spawns = std::fs::read_to_string(&log).unwrap().lines().count();
    assert_eq!(spawns, 3, "1 initial + exactly 2 restarts");
    m.stop_all().await;
}

#[tokio::test]
async fn on_failure_leaves_clean_exit_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(
        &dir,
        vec![(
            "task",
            ServiceDef {
                restart: RestartPolicy::OnFailure,
                ..svc("exit 0")
            },
        )],
    );
    m.start_app_services(&names(&["task"])).await;
    drive(&mut m, &mut rx, |m| {
        m.get_state("task") == Some(ServiceState::Stopped)
    })
    .await;
    assert_eq!(m.get_state("task"), Some(ServiceState::Stopped));
    assert!(m.completed_ok("task"));
    assert!(!m.scheduling_pending());
    m.stop_all().await;
}

#[tokio::test]
async fn restart_no_keeps_legacy_failed_on_exit() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(&dir, vec![("svc", svc("exit 1"))]);
    m.start_app_services(&names(&["svc"])).await;
    drive(&mut m, &mut rx, |m| {
        m.get_state("svc") == Some(ServiceState::Failed)
    })
    .await;
    assert_eq!(m.get_state("svc"), Some(ServiceState::Failed));
    assert!(!m.scheduling_pending());
}

#[tokio::test]
async fn stop_and_quit_cancel_scheduled_restart() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("spawns");
    let (mut m, mut rx) = manager(
        &dir,
        vec![(
            "crashy",
            ServiceDef {
                restart: RestartPolicy::Always,
                max_restarts: Some(0),
                ..svc(&format!("echo x >> {}; exit 1", log.display()))
            },
        )],
    );
    m.start_app_services(&names(&["crashy"])).await;
    drive(&mut m, &mut rx, |m| m.scheduling_pending()).await;
    assert!(m.scheduling_pending(), "restart should be scheduled");

    m.stop_service("crashy").await;
    assert!(!m.scheduling_pending(), "user stop cancels the restart");
    let before = std::fs::read_to_string(&log).unwrap().lines().count();
    drive_for(&mut m, &mut rx, 3).await;
    let after = std::fs::read_to_string(&log).unwrap().lines().count();
    assert_eq!(before, after, "no respawn after a user stop");
    assert_eq!(m.get_state("crashy"), Some(ServiceState::Stopped));

    // And quit: restart again, then stop_all mid-backoff.
    m.restart_service("crashy").await;
    drive(&mut m, &mut rx, |m| m.scheduling_pending()).await;
    m.stop_all().await;
    assert!(!m.scheduling_pending(), "stop_all cancels pending restarts");
}

/// A port-less service whose readiness is its `ready_log`, running `cmd`.
fn ready_log_service(
    dir: &tempfile::TempDir,
    cmd: &str,
) -> (ServiceManager, mpsc::UnboundedReceiver<ManagerEvent>) {
    manager(
        dir,
        vec![(
            "slow",
            ServiceDef {
                ready_log: Some("Server ready".into()),
                ..svc(cmd)
            },
        )],
    )
}

// Audit #1: a `ready_log` service with no port must stay Starting while the child is alive but silent, and turn
// Running only on the match. Flake (Windows CI, 2026-11-15, `Some(Running)` vs `Some(Starting)`): this used to
// print the line after `sleep 3` and check "still Starting" 2 s into the loop, a race when starting the service
// took over a second on the runner. Each half is deterministic now (same fix as #391).
#[tokio::test]
async fn ready_log_service_stays_starting_while_the_line_never_comes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = ready_log_service(&dir, "echo compiling; sleep 30");
    m.start_app_services(&names(&["slow"])).await;
    // Several health ticks across > MIN_UPTIME while the log never matches.
    drive_for(&mut m, &mut rx, 2).await;
    assert_eq!(
        m.get_state("slow"),
        Some(ServiceState::Starting),
        "alive child must not promote a ready_log service"
    );
    assert_eq!(
        m.service_note("slow")
            .as_deref()
            .map(|n| n.starts_with("waiting for ready_log (")),
        Some(true),
        "{:?}",
        m.service_note("slow")
    );
    m.stop_all().await;
}

#[tokio::test]
async fn ready_log_service_turns_running_on_the_matching_line() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = ready_log_service(&dir, "echo compiling; echo Server ready; sleep 30");
    m.start_app_services(&names(&["slow"])).await;
    drive(&mut m, &mut rx, |m| {
        m.get_state("slow") == Some(ServiceState::Running)
    })
    .await;
    assert_eq!(m.get_state("slow"), Some(ServiceState::Running));
    assert_eq!(m.start_wait("slow"), None);
    assert!(m.uptime_secs("slow").is_some());
    m.stop_all().await;
}

/// Audit #2: a crash-looping port-less service never turns Running and never
/// satisfies a `healthy` dependent.
#[tokio::test]
async fn portless_crash_loop_never_runs_and_does_not_unblock_healthy_dep() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(
        &dir,
        vec![
            (
                "worker",
                ServiceDef {
                    restart: RestartPolicy::OnFailure,
                    max_restarts: Some(2),
                    ..svc("sleep 1; exit 2")
                },
            ),
            (
                "dependent",
                ServiceDef {
                    depends_on: deps(&[("worker", "healthy")]),
                    ..svc("sleep 30")
                },
            ),
        ],
    );
    // A window no load can reach: a child that lived past the default 2 s on a loaded machine
    // (the release gate) was rightly Running, which made this test flaky.
    m.min_uptime = Duration::from_secs(3600);
    m.start_app_services(&names(&["worker", "dependent"])).await;
    let mut ever_running = false;
    drive(&mut m, &mut rx, |m| {
        ever_running |= m.get_state("worker") == Some(ServiceState::Running);
        m.fail_reason("worker")
            .is_some_and(|r| r.contains("gave up"))
    })
    .await;
    assert!(!ever_running, "crash loop must never flash Running");
    assert_eq!(m.get_state("worker"), Some(ServiceState::Failed));
    assert_eq!(m.exit_code("worker"), Some(2));
    assert_eq!(m.restart_count("worker"), 2);
    // Dependent was never spawned on a false "healthy": it fails with the dep.
    drive(&mut m, &mut rx, |m| {
        m.get_state("dependent") == Some(ServiceState::Failed)
    })
    .await;
    assert_eq!(m.get_state("dependent"), Some(ServiceState::Failed));
    assert_eq!(
        m.fail_reason("dependent").as_deref(),
        Some("dependency worker failed")
    );
    m.stop_all().await;
}

/// Race seen under the parallel gate: the no-probe watcher sends Running after
/// MIN_UPTIME without looking at the child, so a child that already exited but
/// was not reaped yet by check_health flashed Running.
#[tokio::test]
async fn late_running_event_for_an_exited_child_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, _rx) = manager(&dir, vec![("worker", svc("exit 2"))]);
    m.start_app_services(&names(&["worker"])).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    m.update_state("worker", ServiceState::Running);
    assert_ne!(m.get_state("worker"), Some(ServiceState::Running));
    m.stop_all().await;
}

/// The class of the race above: a watcher of the PREVIOUS spawn (its MIN_UPTIME timer started
/// before a restart) delivers Running while the new child is alive but has only just started.
/// Running for a no-probe service is accepted only after MIN_UPTIME of the current spawn.
#[tokio::test]
async fn late_running_event_for_a_fresh_respawn_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, _rx) = manager(&dir, vec![("worker", svc("sleep 30"))]);
    m.start_app_services(&names(&["worker"])).await;
    // The spawn is "just now", whatever the machine's load made start_app_services cost.
    m.services.get_mut("worker").unwrap().sched.spawned_at = Some(std::time::Instant::now());
    m.update_state("worker", ServiceState::Running);
    assert_ne!(m.get_state("worker"), Some(ServiceState::Running));
    // Once the current spawn is older than MIN_UPTIME, the same event is accepted.
    m.services.get_mut("worker").unwrap().sched.spawned_at =
        Some(std::time::Instant::now() - super::types::MIN_UPTIME);
    m.update_state("worker", ServiceState::Running);
    assert_eq!(m.get_state("worker"), Some(ServiceState::Running));
    m.stop_all().await;
}

/// A port-less service that stays alive past MIN_UPTIME does turn Running.
#[tokio::test]
async fn portless_service_runs_after_min_uptime() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(&dir, vec![("idle", svc("sleep 30"))]);
    // Not green before the window ends, however long the spawn took on this machine...
    m.min_uptime = Duration::from_secs(3600);
    m.start_app_services(&names(&["idle"])).await;
    m.check_health().await;
    assert_eq!(
        m.get_state("idle"),
        Some(ServiceState::Starting),
        "not green inside the window"
    );
    // ...and green once it ends (a short window keeps the test fast).
    m.min_uptime = Duration::from_millis(200);
    drive(&mut m, &mut rx, |m| {
        m.get_state("idle") == Some(ServiceState::Running)
    })
    .await;
    assert_eq!(m.get_state("idle"), Some(ServiceState::Running));
    assert_eq!(m.exit_code("idle"), None);
    m.stop_all().await;
}

/// Item 3, and #838: a port that never opens shows `waiting for :PORT (Ns)`; when `start_timeout`
/// ends the wait the service is `failed` (once, with a CriticalAlert when `critical`) and the note
/// says what to check. The old behavior left it `starting` with a note that kept counting.
#[tokio::test]
async fn start_timeout_fails_a_port_wait_with_a_hint_and_alerts_critical_once() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(
        &dir,
        vec![(
            "badport",
            ServiceDef {
                port: Some(1),
                critical: Some(true),
                start_timeout: Some(3600),
                ..svc("sleep 30")
            },
        )],
    );
    m.start_app_services(&names(&["badport"])).await;
    // Virtual time: the timeout is an hour at first and the wait is moved by hand, so how long the spawn or a tick
    // took on this machine decides nothing (a 1 s timeout raced a loaded runner: the first tick could
    // already be past it and never show the "waiting" note).
    let started = std::time::Instant::now();
    m.services.get_mut("badport").unwrap().sched.starting_since = Some(started);
    m.check_health().await;
    let saw_waiting = m
        .service_note("badport")
        .is_some_and(|n| n.starts_with("waiting for :1 ("));
    let alerts = |rx: &mut mpsc::UnboundedReceiver<ManagerEvent>| {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter(|e| matches!(e, ManagerEvent::CriticalAlert { service, .. } if service == "badport"))
            .count()
    };
    assert_eq!(alerts(&mut rx), 0, "nothing fires inside the window");
    assert_eq!(m.get_state("badport"), Some(ServiceState::Starting));
    // The window ends: a 1 s timeout, 2 s into the wait.
    let sched = &mut m.services.get_mut("badport").unwrap().sched;
    sched.start_timeout = 1;
    sched.starting_since = Some(started - Duration::from_secs(2));
    m.check_health().await;
    assert!(saw_waiting, "sidebar note must show the wait");
    assert_eq!(alerts(&mut rx), 1);
    assert_eq!(
        m.get_state("badport"),
        Some(ServiceState::Failed),
        "the wait ends in a failure, not an ever-growing note"
    );
    let note = m.service_note("badport").unwrap();
    assert!(
        note.starts_with(
            "start timeout: nothing accepted connections on :1 (127.0.0.1 or ::1) within 1s"
        ) && note.contains("raise start_timeout"),
        "{note}"
    );
    assert_eq!(
        m.fail_reason("badport").as_deref(),
        Some(note.as_str()),
        "CI/MCP carry the same reason"
    );
    // No second firing.
    m.check_health().await;
    assert_eq!(alerts(&mut rx), 0);
    assert_eq!(m.get_state("badport"), Some(ServiceState::Failed));
    m.stop_all().await;
}

/// The timeout fails the wait, it does not kill the process: a server that was only slow recovers to
/// Running when its port opens, and the stale failure reason goes.
#[tokio::test]
async fn a_service_failed_by_start_timeout_recovers_when_its_port_opens() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener); // closed for now
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(
        &dir,
        vec![(
            "slow",
            ServiceDef {
                port: Some(port),
                start_timeout: Some(1),
                ..svc("sleep 30")
            },
        )],
    );
    m.start_app_services(&names(&["slow"])).await;
    m.services.get_mut("slow").unwrap().sched.starting_since =
        Some(std::time::Instant::now() - Duration::from_secs(5));
    m.check_health().await;
    assert_eq!(m.get_state("slow"), Some(ServiceState::Failed));
    assert!(
        m.services.get("slow").unwrap().child.is_some(),
        "still running"
    );

    let _open = tokio::net::TcpListener::bind(("127.0.0.1", port)).await;
    drive(&mut m, &mut rx, |m| {
        m.get_state("slow") == Some(ServiceState::Running)
    })
    .await;
    assert_eq!(m.get_state("slow"), Some(ServiceState::Running));
    assert_eq!(
        m.fail_reason("slow"),
        None,
        "no stale reason on a Running service"
    );
    m.stop_all().await;
}

/// `ready_log` and health-only waits fail with their own hint, never the port's.
#[tokio::test]
async fn start_timeout_names_what_a_log_or_health_wait_was_waiting_for() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, _rx) = manager(
        &dir,
        vec![
            (
                "logwait",
                ServiceDef {
                    ready_log: Some("never printed".into()),
                    start_timeout: Some(1),
                    ..svc("sleep 30")
                },
            ),
            (
                "healthwait",
                ServiceDef {
                    health: Some("http://127.0.0.1:1/health".into()),
                    start_timeout: Some(1),
                    ..svc("sleep 30")
                },
            ),
        ],
    );
    m.start_app_services(&names(&["logwait", "healthwait"]))
        .await;
    for n in ["logwait", "healthwait"] {
        m.services.get_mut(n).unwrap().sched.starting_since =
            Some(std::time::Instant::now() - Duration::from_secs(5));
    }
    m.check_health().await;
    let log = m.service_note("logwait").unwrap();
    assert!(
        log.starts_with("start timeout: no output line matched ready_log within 1s"),
        "{log}"
    );
    let health = m.service_note("healthwait").unwrap();
    assert!(
        health.starts_with(
            "start timeout: http://127.0.0.1:1/health did not answer 2xx/3xx within 1s"
        ),
        "{health}"
    );
    assert_eq!(m.get_state("logwait"), Some(ServiceState::Failed));
    assert_eq!(m.get_state("healthwait"), Some(ServiceState::Failed));
    m.stop_all().await;
}

/// Item 6: `autostart: false` is excluded from boot's app list and starts on demand.
#[tokio::test]
async fn autostart_false_is_not_booted_but_starts_on_demand() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(
        &dir,
        vec![
            ("api", svc("sleep 30")),
            (
                "lazy",
                ServiceDef {
                    autostart: Some(crate::config::Autostart::No),
                    ..svc("sleep 30")
                },
            ),
        ],
    );
    m.start_all().await;
    let app_names = loop {
        match rx.recv().await {
            Some(ManagerEvent::InfraReady { app_names }) => break app_names,
            Some(_) => {}
            None => panic!("no InfraReady"),
        }
    };
    assert_eq!(app_names, vec!["api".to_string()]);
    assert!(m.is_manual_start("lazy"));
    m.start_app_services(&app_names).await;
    assert_eq!(m.get_state("lazy"), Some(ServiceState::Stopped));
    m.restart_service("lazy").await;
    assert_eq!(m.get_state("lazy"), Some(ServiceState::Starting));
    m.stop_all().await;
}

fn manager_selected(
    dir: &tempfile::TempDir,
    services: Vec<(&str, ServiceDef)>,
    select: &[&str],
    no_deps: bool,
) -> (ServiceManager, mpsc::UnboundedReceiver<ManagerEvent>) {
    let config = ProjectConfig {
        name: "t".into(),
        services: services
            .into_iter()
            .map(|(n, d)| (n.to_string(), d))
            .collect::<HashMap<_, _>>(),
        ..Default::default()
    };
    let req = crate::config::SelectionRequest {
        services: select.iter().map(|s| s.to_string()).collect(),
        profiles: vec![],
        no_deps,
    };
    let selection = crate::config::resolve_selection(&config, &req).unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    (
        ServiceManager::with_selection(PathBuf::from(dir.path()), &config, tx, &selection),
        rx,
    )
}

/// `atlas dev web`: web + its dependency chain boot; the rest stay `off`
/// (Disabled), are marked in the status file and start by hand.
#[tokio::test]
async fn deselected_services_are_off_marked_and_startable_by_hand() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager_selected(
        &dir,
        vec![
            ("db", svc("sleep 30")),
            (
                "api",
                ServiceDef {
                    depends_on: deps(&[("db", "started")]),
                    ..svc("sleep 30")
                },
            ),
            (
                "web",
                ServiceDef {
                    depends_on: deps(&[("api", "started")]),
                    ..svc("sleep 30")
                },
            ),
            ("worker", svc("sleep 30")),
        ],
        &["web"],
        false,
    );
    assert_eq!(m.get_state("worker"), Some(ServiceState::Disabled));
    assert!(m.is_deselected("worker") && !m.is_deselected("web"));
    m.start_all().await;
    let app_names = loop {
        match rx.recv().await {
            Some(ManagerEvent::InfraReady { app_names }) => break app_names,
            Some(_) => {}
            None => panic!("no InfraReady"),
        }
    };
    assert_eq!(app_names, names(&["db", "api", "web"]), "dependency order");
    m.start_app_services(&app_names).await;
    drive(&mut m, &mut rx, |m| {
        ["db", "api", "web"]
            .iter()
            .all(|n| m.get_state(n) == Some(ServiceState::Running))
    })
    .await;
    assert_eq!(m.get_state("worker"), Some(ServiceState::Disabled));
    assert!(m.services["worker"].child.is_none(), "never spawned");

    m.write_status_file();
    let v: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".logs/.tui-status.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(v["services"]["worker"]["state"], "disabled");
    assert_eq!(v["services"]["worker"]["deselected"], true);
    assert_eq!(v["services"]["web"]["deselected"], false);

    // Startable by hand (menu / palette / atlas_start_service): joins the run.
    m.restart_service("worker").await;
    assert_eq!(m.get_state("worker"), Some(ServiceState::Starting));
    assert!(!m.is_deselected("worker"));
    m.stop_all().await;
}

/// `--no-deps`: the dependency is off and never gates the selected service.
#[tokio::test]
async fn no_deps_leaves_dependency_off_and_does_not_gate() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager_selected(
        &dir,
        vec![
            ("db", svc("sleep 30")),
            (
                "api",
                ServiceDef {
                    depends_on: deps(&[("db", "healthy")]),
                    ..svc("sleep 30")
                },
            ),
        ],
        &["api"],
        true,
    );
    assert_eq!(m.get_state("db"), Some(ServiceState::Disabled));
    m.start_app_services(&names(&["api"])).await;
    assert_eq!(m.get_state("api"), Some(ServiceState::Starting));
    drive(&mut m, &mut rx, |m| {
        m.get_state("api") == Some(ServiceState::Running)
    })
    .await;
    assert_eq!(m.get_state("api"), Some(ServiceState::Running));
    assert_eq!(m.get_state("db"), Some(ServiceState::Disabled));
    m.stop_all().await;
}

/// Item 5: exit code, restart count and uptime land in the status file.
#[tokio::test]
async fn status_file_carries_exit_code_restarts_and_uptime() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager(&dir, vec![("boom", svc("exit 7")), ("ok", svc("sleep 30"))]);
    m.start_app_services(&names(&["boom", "ok"])).await;
    drive(&mut m, &mut rx, |m| {
        m.get_state("boom") == Some(ServiceState::Failed)
            && m.get_state("ok") == Some(ServiceState::Running)
    })
    .await;
    m.write_status_file();
    let v: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join(".logs/.tui-status.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(v["services"]["boom"]["exit_code"], 7);
    assert!(v["services"]["boom"]["uptime_s"].is_null());
    assert!(v["services"]["ok"]["exit_code"].is_null());
    assert!(v["services"]["ok"]["uptime_s"].as_u64().is_some());
    assert!(v["services"]["ok"]["started_at"].as_u64().is_some());
    assert_eq!(v["services"]["ok"]["restarts"], 0);
    m.stop_all().await;
}

/// `atlas dev lab` with `lab: { autostart: false }` booted nothing: naming a service on the command line
/// is the manual start `autostart: false` waits for (found developing Atlas with its own atlas.yaml,
/// PR #106). A lazy service only pulled in as a dependency still waits to be started by hand.
#[tokio::test]
async fn a_service_named_on_the_command_line_boots_despite_autostart_false() {
    let dir = tempfile::tempdir().unwrap();
    let lazy = |cmd: &str| ServiceDef {
        autostart: Some(crate::config::Autostart::No),
        ..svc(cmd)
    };
    let (mut m, mut rx) = manager_selected(
        &dir,
        vec![
            ("lab", lazy("sleep 30")),
            ("dep", lazy("sleep 30")),
            (
                "web",
                ServiceDef {
                    depends_on: deps(&[("dep", "started")]),
                    ..lazy("sleep 30")
                },
            ),
            ("other", lazy("sleep 30")),
        ],
        &["lab", "web"],
        false,
    );
    m.start_all().await;
    let app_names = loop {
        match rx.recv().await {
            Some(ManagerEvent::InfraReady { app_names }) => break app_names,
            Some(_) => {}
            None => panic!("no InfraReady"),
        }
    };
    let mut booted = app_names.clone();
    booted.sort();
    assert_eq!(
        booted,
        names(&["lab", "web"]),
        "named services boot, the lazy dependency does not"
    );
    assert!(m.is_manual_start("dep") && !m.is_manual_start("lab"));
    m.stop_all().await;
}
