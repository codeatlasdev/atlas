//! The rules the loop's order used to guarantee, now that stops and probes run off it.

use tokio::sync::mpsc::UnboundedReceiver;

use super::super::offloop::Finished;
use super::*;

async fn running(dir: &tempfile::TempDir) -> (ServiceManager, UnboundedReceiver<ManagerEvent>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let cfg = one_service_cfg("sleep 30", None);
    let mut m = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    m.set_off_loop();
    m.start_app_services(&["svc".to_string()]).await;
    (m, rx)
}

/// The next result from off the loop.
async fn finished(rx: &mut UnboundedReceiver<ManagerEvent>) -> Finished {
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            match rx.recv().await {
                Some(ManagerEvent::Offloop(f)) => return f,
                Some(_) => {}
                None => panic!("channel closed"),
            }
        }
    })
    .await
    .expect("nothing came back")
}

fn pid(m: &ServiceManager) -> Option<u32> {
    m.services["svc"].status.pid
}

#[tokio::test]
async fn a_second_restart_does_not_overlap_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = running(&dir).await;
    let first = pid(&m).unwrap();
    m.restart_service("svc").await;
    m.restart_service("svc").await;
    assert_eq!(m.settle(finished(&mut rx).await).await.restarted, 1);
    let second = pid(&m).unwrap();
    assert_ne!(first, second);
    assert_eq!(
        m.kills.iter().filter(|k| k.has_changed().is_ok()).count(),
        0,
        "one kill"
    );
    m.stop_all().await;
}

#[tokio::test]
async fn a_stop_during_a_restart_wins() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = running(&dir).await;
    m.restart_service("svc").await;
    m.stop_service_disabled("svc").await;
    let settled = m.settle(finished(&mut rx).await).await;
    assert_eq!((settled.restarted, settled.stopped.len()), (0, 1));
    assert_eq!(m.get_state("svc"), Some(ServiceState::Disabled));
    assert_eq!(pid(&m), None);
}

#[tokio::test]
async fn a_probe_of_an_earlier_spawn_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = running(&dir).await;
    let stale = Finished::Probed {
        name: "svc".to_string(),
        epoch: m.services["svc"].epoch,
        had_child: true,
        healthy: false,
        ready: None,
    };
    m.restart_service("svc").await;
    let done = finished(&mut rx).await;
    m.settle(done).await;
    m.settle(stale).await;
    assert_eq!(m.get_state("svc"), Some(ServiceState::Starting));
    m.stop_all().await;
}

/// Quit while a restart is in flight: the old processes are gone when it returns, and nothing
/// starts afterwards, even when the kill's result is applied late.
#[tokio::test]
async fn quit_waits_for_the_kill_and_nothing_starts_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = running(&dir).await;
    let first = pid(&m).unwrap();
    m.restart_service("svc").await;
    m.stop_all().await;
    assert!(
        !atlas_core::sys::pid_alive(first),
        "quit returned before the process was gone"
    );
    let settled = m.settle(finished(&mut rx).await).await;
    assert_eq!(settled.restarted, 0);
    assert_eq!(pid(&m), None);
}

// ── the orders the old loop gave for free ────────────────────────────────────────────────────────

#[cfg(unix)]
fn manager_of(
    dir: &tempfile::TempDir,
    yaml: &str,
) -> (ServiceManager, UnboundedReceiver<ManagerEvent>) {
    let cfg = yaml_cfg(yaml);
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut m = ServiceManager::new(dir.path().to_path_buf(), &cfg, tx);
    m.set_off_loop();
    (m, rx)
}

#[cfg(unix)]
const PAUSING: &str = "
name: t
services:
  svc: { command: sleep 30 }
actions:
  - { key: x, label: job, command: echo done, pause_services: [svc] }
  - { key: u, label: live, command: sleep 30, session: true, pause_services: [svc] }
";

#[cfg(unix)]
/// Apply what comes back until `done`, as the dashboard does.
async fn pump(
    m: &mut ServiceManager,
    rx: &mut UnboundedReceiver<ManagerEvent>,
    mut done: impl FnMut(&ServiceManager, &ManagerEvent) -> bool,
) -> Vec<ManagerEvent> {
    let mut seen = Vec::new();
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let event = rx.recv().await.expect("channel closed");
            seen.push(event.clone());
            match event.clone() {
                ManagerEvent::Offloop(f) => {
                    m.settle(f).await;
                }
                ManagerEvent::ActionCompleted { resume, .. } => {
                    for name in resume {
                        m.restart_service(&name).await;
                    }
                }
                _ => {}
            }
            if done(m, &event) {
                break;
            }
        }
    })
    .await
    .expect("never happened");
    seen
}

#[cfg(unix)]
#[tokio::test]
async fn a_pausing_action_runs_after_the_kill_and_the_service_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager_of(&dir, PAUSING);
    m.start_app_services(&["svc".to_string()]).await;
    let first = pid(&m).unwrap();
    m.run_action('x').await.unwrap();
    let seen = pump(&mut m, &mut rx, |m, _| pid(m).is_some_and(|p| p != first)).await;
    let killed = seen
        .iter()
        .position(|e| matches!(e, ManagerEvent::Offloop(Finished::Killed(_))))
        .unwrap();
    let ran = seen
        .iter()
        .position(|e| matches!(e, ManagerEvent::ActionCompleted { ok: true, .. }))
        .unwrap();
    assert!(killed < ran, "the command ran before the service was down");
    m.stop_all().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_session_stopped_while_preparing_never_spawns_and_gives_the_services_back() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager_of(&dir, PAUSING);
    m.start_app_services(&["svc".to_string()]).await;
    let first = pid(&m).unwrap();
    m.run_session('u').await.unwrap();
    assert!(m.session_active("live"));
    m.stop_session("live").await;
    let seen = pump(&mut m, &mut rx, |m, _| pid(m).is_some_and(|p| p != first)).await;
    assert!(m.sessions.is_empty());
    assert!(
        !seen
            .iter()
            .any(|e| matches!(e, ManagerEvent::SessionStarted { .. }))
    );
    m.stop_all().await;
}

#[cfg(unix)]
#[tokio::test]
async fn quit_while_a_session_prepares_leaves_no_process() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = manager_of(&dir, PAUSING);
    m.start_app_services(&["svc".to_string()]).await;
    let first = pid(&m).unwrap();
    m.run_session('u').await.unwrap();
    m.begin_quit().await;
    m.stop_all().await;
    assert!(!atlas_core::sys::pid_alive(first));
    // What the preparation sends back afterwards starts nothing.
    while let Ok(Some(event)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
        if let ManagerEvent::Offloop(f) = event {
            m.settle(f).await;
        }
    }
    assert!(m.sessions.is_empty() && pid(&m).is_none());
}

#[tokio::test]
async fn a_start_pressed_while_stopping_ends_running_once() {
    let dir = tempfile::tempdir().unwrap();
    let (mut m, mut rx) = running(&dir).await;
    m.stop_service_disabled("svc").await;
    m.start_service("svc").await;
    // `status.pid` keeps the old pid until the kill settles (`.pids` needs it); the child is what
    // was taken, and a start that did not wait would have put a new one there.
    assert!(
        m.services["svc"].child.is_none(),
        "nothing starts before the old one is gone"
    );
    assert_eq!(m.settle(finished(&mut rx).await).await.restarted, 1);
    assert!(pid(&m).is_some());
    m.stop_all().await;
}
