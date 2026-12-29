//! A paired phone and a hostd that is killed.

use super::*;

/// The hostd of the measure below, in a process of its own so that it can be killed.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "the child of measure_a_phone_after_kill_9"]
async fn child_hostd() {
    let Some(dir) = std::env::var_os("ATLAS_TEST_PHONE_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let opts = crate::server::ServeOpts {
        no_mobile_relay: true,
        mobile_loopback: true,
        ..Default::default()
    };
    crate::server::serve_with(&dir, opts).await.unwrap();
}

struct OwnProcess(std::process::Child);
impl Drop for OwnProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn hostd_process(dir: &Path) -> (OwnProcess, HostClient) {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "mobile::tests::kill::child_hostd",
            "--ignored",
            "--nocapture",
        ])
        .env("ATLAS_TEST_PHONE_DIR", dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let child = OwnProcess(child);
    for _ in 0..600 {
        if let Ok(c) = HostClient::connect_dir(dir, "test").await {
            return (child, c);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("hostd did not start");
}

/// #1574: how long a phone takes to notice that hostd was killed, and to be answered again by the next one.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measure, not a check"]
async fn measure_a_phone_after_kill_9() {
    let tmp = tempfile::tempdir().unwrap();
    let key = iroh::SecretKey::generate();
    let (first, c) = hostd_process(tmp.path()).await;
    let info = pair_start(&c).await;
    let mut phone = Phone::dial_as(&info, key.clone()).await;
    phone
        .call("pair", json!({"code": info["code"], "name": "iPhone"}))
        .await
        .unwrap();
    let killed = std::time::Instant::now();
    drop(first);
    let (_second, c) = hostd_process(tmp.path()).await;
    let serving = killed.elapsed();
    let noticed = tokio::time::timeout(Duration::from_secs(90), phone.conn.closed())
        .await
        .map(|_| killed.elapsed());
    let info = pair_start(&c).await;
    let dialing = std::time::Instant::now();
    let mut again = Phone::dial_as(&info, key).await;
    let r = again.call("info", json!({})).await;
    println!(
        "phone-after-kill: hostd serving again {} ms; the old connection noticed {noticed:?}; a new dial answered in {} ms: {}",
        serving.as_millis(),
        dialing.elapsed().as_millis(),
        r.is_some_and(|r| r["ok"] == true)
    );
}
