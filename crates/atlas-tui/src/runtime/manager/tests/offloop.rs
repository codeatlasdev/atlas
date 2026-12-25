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
