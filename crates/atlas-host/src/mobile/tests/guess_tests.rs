//! Somebody guessing a pairing code.

use super::*;

/// Regression: five wrong codes from anybody cancelled the code of whoever was pairing.
#[tokio::test]
async fn a_node_that_guesses_is_refused_and_cancels_nobody_elses_code() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let info = pair_start(&c).await;
    let guesser = iroh::SecretKey::generate();
    for _ in 0..5 {
        let mut p = Phone::dial_as(&info, guesser.clone()).await;
        let r = p
            .call("pair", json!({"code": "000000x", "name": "n"}))
            .await
            .unwrap();
        assert_eq!(r["error"], "bad code");
    }
    // Even the right code is refused to it now.
    let mut p = Phone::dial_as(&info, guesser).await;
    let right = json!({"code": info["code"], "name": "n"});
    let r = p.call("pair", right.clone()).await.unwrap();
    assert_eq!(r["error"], "bad code");
    let mut p = Phone::dial(&info).await;
    let r = p.call("pair", right).await.unwrap();
    assert_eq!(r["ok"], true, "{r}");
    c.call("shutdown", json!({})).await.ok();
}

/// A node key costs nothing: the code ends after twenty wrong tries from anybody, and the person is told.
#[tokio::test]
async fn fresh_nodes_cannot_guess_without_end() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let info = pair_start(&c).await;
    let mut pushes = c.events();
    for _ in 0..20 {
        let mut p = Phone::dial(&info).await;
        let r = p
            .call("pair", json!({"code": "000000x", "name": "n"}))
            .await
            .unwrap();
        assert_eq!(r["error"], "bad code");
    }
    let mut p = Phone::dial(&info).await;
    let r = p
        .call("pair", json!({"code": info["code"], "name": "n"}))
        .await
        .unwrap();
    assert_eq!(r["error"], "no pairing in progress");
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        loop {
            let ev = pushes.recv().await.unwrap();
            if ev["ev"] == "pairing_ended" {
                assert_eq!(
                    (ev["kind"].as_str(), ev["reason"].as_str()),
                    (Some("pair"), Some("tries"))
                );
                break;
            }
        }
    })
    .await
    .expect("the person is told");
    c.call("shutdown", json!({})).await.ok();
}
