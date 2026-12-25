//! A client of a real hostd is told when memory pressure starts and when it is over (#1463).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use atlas_core::machine::recorder::Probe;
use atlas_core::sys::PressureLevel;
use atlas_host::HostClient;
use atlas_host::server::{ServeOpts, serve_with};

#[tokio::test]
async fn a_client_is_told_the_start_and_the_end_of_an_episode() {
    let tmp = tempfile::tempdir().unwrap();
    let (dir, registry) = (tmp.path().join("hostd"), tmp.path().join("registry"));
    std::fs::create_dir_all(&registry).unwrap();
    // One update check on file, so the daemon does not go to the network for one.
    let followed = atlas_core::channel::effective(
        std::env::var(atlas_core::channel::ENV).ok().as_deref(),
        atlas_core::channel::Channel::default(),
    );
    std::fs::write(
        registry.join(atlas_core::update_cache::FILE),
        serde_json::json!({"last_checked": 1_700_000_000u64, "available_version": null, "channel": followed})
            .to_string(),
    )
    .unwrap();

    // Calm until the client listens, then one critical sample and calm minutes after it.
    let go = Arc::new(AtomicBool::new(false));
    let (beats, pressed, listening) = (AtomicU64::new(0), AtomicBool::new(false), go.clone());
    let start = atlas_core::heavy::now_ms();
    let probe = Probe {
        every: Duration::from_millis(20),
        read: Arc::new(move || {
            let at = start + beats.fetch_add(1, Ordering::SeqCst) * 60_000;
            let first = listening.load(Ordering::SeqCst) && !pressed.swap(true, Ordering::SeqCst);
            let level = if first {
                PressureLevel::Critical
            } else {
                PressureLevel::Ok
            };
            (at, Some(level))
        }),
    };
    let opts = ServeOpts {
        registry: Some(registry),
        probe,
        ..Default::default()
    };
    let served = dir.clone();
    tokio::spawn(async move { serve_with(&served, opts).await });
    let client = loop {
        if let Ok(c) = HostClient::connect_dir(&dir, "test").await {
            break c;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let mut events = client.events();
    go.store(true, Ordering::SeqCst);

    let mut states = Vec::new();
    // A ceiling that only catches a hang.
    tokio::time::timeout(Duration::from_secs(60), async {
        while states.len() < 2 {
            let ev = events.recv().await.unwrap();
            if ev["ev"] == "machine_pressure" {
                states.push(ev["state"].as_str().unwrap().to_string());
                if ev["state"] == "started" {
                    assert!(ev["cause"]["mem"].as_u64().is_some(), "{ev}");
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(states, ["started", "over"]);
}
