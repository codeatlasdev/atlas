//! A phone and a hostd that goes away: proof of life, the goodbye, the ports it comes back on and a send repeated.

use std::time::Duration;

use serde_json::json;

use super::tests::{hook, paired};

/// A phone that heard nothing for a moment asks `ping`, whatever it may otherwise do.
#[tokio::test]
async fn a_paired_phone_is_answered_a_ping() {
    let tmp = tempfile::tempdir().unwrap();
    let (c, mut phone, _) = paired(tmp.path()).await;
    let r = phone.call("ping", json!({})).await.unwrap();
    assert_eq!(r["ok"], true, "{r}");
    c.call("shutdown", json!({})).await.ok();
}

/// The reply to a send was lost with the link: the phone gives the words back, and sends them again with the same
/// `command_id` on its next connection. They are typed once, also when hostd was replaced in between.
// Multi-thread: `hook` blocks on std TCP while the daemon's hook server serves it.
#[tokio::test(flavor = "multi_thread")]
async fn a_send_repeated_with_its_command_id_is_typed_once() {
    let tmp = tempfile::tempdir().unwrap();
    let (c, mut phone, _) = paired(tmp.path()).await;
    hook(tmp.path(), json!({"event": "agent_start"}));
    hook(tmp.path(), json!({"event": "agent_end"}));
    let pty = c
        .call(
            "pty_create",
            json!({"cwd": tmp.path(), "argv": ["cat"], "scope": {"pane_key": "p1"}}),
        )
        .await
        .unwrap()["pty"]
        .as_str()
        .unwrap()
        .to_string();
    let send = |text: &str, id: &str| json!({"pane": "p1", "text": text, "command_id": id});
    for _ in 0..2 {
        let r = phone
            .call("agent_send", send("hello-agent", "a"))
            .await
            .unwrap();
        assert_eq!(r["ok"], true, "{r}");
    }
    // A new action is a new send.
    let r = phone
        .call("agent_send", send("second-words", "b"))
        .await
        .unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let mut text = String::new();
    for _ in 0..1200 {
        text = c
            .call("pty_read", json!({"pty": pty, "lines": 20}))
            .await
            .unwrap()["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if text.matches("second-words").count() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Echoed by the tty, then printed by `cat`: twice is once typed.
    assert_eq!(text.matches("hello-agent").count(), 2, "{text:?}");
    let kept = std::fs::read_to_string(tmp.path().join("mobile/sends.json")).unwrap();
    assert!(kept.contains(" a\""), "a successor must know them: {kept}");
    c.call("pty_kill", json!({"pty": pty})).await.unwrap();
    c.call("shutdown", json!({})).await.ok();
}

/// A hostd that stops says so: the phone learns it at once instead of after QUIC's idle timeout.
#[tokio::test]
async fn a_hostd_that_stops_closes_its_phones() {
    let tmp = tempfile::tempdir().unwrap();
    let (c, phone, _) = paired(tmp.path()).await;
    c.call("shutdown", json!({})).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), phone.conn.closed())
        .await
        .expect("the phone was told the computer is going");
}

/// A phone still holding its dead connection sends a new dial to the old address (iroh keeps the selected path of a
/// computer), and its pairing hints name it too: a restarted hostd must be where it was.
#[tokio::test]
async fn a_restarted_hostd_listens_on_the_port_it_had() {
    let tmp = tempfile::tempdir().unwrap();
    let start = || async {
        let m = std::sync::Arc::new(
            super::Mobile::load(tmp.path(), false)
                .unwrap()
                .loopback_only(true),
        );
        m.ensure_endpoint().await.unwrap();
        m
    };
    let ports = |m: &super::Mobile| {
        let mut p: Vec<_> = m.endpoint_sockets().iter().map(|a| a.port()).collect();
        p.sort_unstable();
        p
    };
    // Another program may be given one of the two ports while nobody has them, and then hostd rightly takes others: a run of
    // the whole suite opens thousands. A hostd that does not go back to its ports has others every time.
    let mut runs = vec![];
    let (second, had) = loop {
        let first = start().await;
        let had = ports(&first);
        first.close().await;
        let second = start().await;
        runs.push((had.clone(), ports(&second)));
        if ports(&second) == had {
            break (second, had);
        }
        assert!(runs.len() < 5, "never the ports it had: {runs:?}");
        second.close().await;
    };
    // Taken (a second daemon on the folder, another program): any other, never no gateway.
    let third = start().await;
    assert_ne!(ports(&third), had);
    drop(second);
}

/// The one before may hold its port for a moment after it stopped (its connections drain). A hostd that took another
/// port at once was lost to a computer that knows only the old address: "no route to … answered".
#[tokio::test]
async fn a_restarted_hostd_waits_for_its_port_to_be_let_go() {
    let tmp = tempfile::tempdir().unwrap();
    let mobile = || {
        let m = super::Mobile::load(tmp.path(), false).unwrap();
        std::sync::Arc::new(m.loopback_only(true))
    };
    let port = |m: &super::Mobile| {
        let sockets = m.endpoint_sockets();
        sockets.iter().find(|a| a.is_ipv4()).unwrap().port()
    };
    // Another program may be given the port in between, as in the test above.
    let mut runs = vec![];
    while runs.len() < 5 {
        let first = mobile();
        first.ensure_endpoint().await.unwrap();
        let had = port(&first);
        first.close().await;
        let Ok(held) = std::net::UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, had)) else {
            continue;
        };
        let let_go = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            drop(held);
        });
        let second = mobile();
        second.ensure_endpoint().await.unwrap();
        let_go.await.unwrap();
        let now = port(&second);
        second.close().await;
        if now == had {
            return;
        }
        runs.push((had, now));
    }
    panic!("never the port it had: {runs:?}");
}
