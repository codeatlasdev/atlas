//! How much of a terminal's history a view was given before.

use std::time::Duration;

use tokio::sync::mpsc;

use super::tests::{shell_req, until_exited};
use super::{RAW_QUEUE, Session};

/// A view answers what a program asks of its terminal. One that attaches later must answer only what no view was given
/// before: the rest was answered, and the answer would be typed into whatever runs now.
#[tokio::test(flavor = "multi_thread")]
async fn a_raw_attach_says_how_much_of_the_history_was_given_to_a_view_before() {
    let dir = tempfile::tempdir().unwrap();
    let script = "for n in 1 2 3; do echo line$n; while [ ! -e go$n ]; do sleep 0.01; done; done";
    let mut req = shell_req(script);
    req.cwd = dir.path().to_string_lossy().into_owned();
    let s = Session::spawn(req, dir.path()).unwrap();
    let printed = |text: &'static str| {
        let s = s.clone();
        async move {
            let ring = || String::from_utf8_lossy(&s.buf.lock().ring_bytes()).into_owned();
            tokio::time::timeout(atlas_core::scaling::HANG, async {
                while !ring().ends_with(text) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("{text:?} never printed: {:?}", ring()));
        }
    };
    let attach = |conn| {
        let (tx, rx) = mpsc::channel(RAW_QUEUE);
        let info = s.attach_raw(conn, tx, true);
        (
            info["replay"].as_u64().unwrap(),
            info["seen"].as_u64().unwrap(),
            rx,
        )
    };
    let line = "line1\r\n".len() as u64;

    printed("line1\r\n").await;
    let (replay, seen, mut rx) = attach(1);
    assert_eq!((replay, seen), (line, 0), "printed before any view");
    rx.recv().await.unwrap();

    std::fs::write(dir.path().join("go1"), "").unwrap();
    printed("line2\r\n").await;
    s.detach(1);
    std::fs::write(dir.path().join("go2"), "").unwrap();
    printed("line3\r\n").await;
    let (replay, seen, _rx) = attach(2);
    assert_eq!((replay, seen), (3 * line, 2 * line), "the third had none");
    let (replay, seen, _rx) = attach(3);
    assert_eq!((replay, seen), (3 * line, 3 * line));
    std::fs::write(dir.path().join("go3"), "").unwrap();
    until_exited(&s).await;
}
