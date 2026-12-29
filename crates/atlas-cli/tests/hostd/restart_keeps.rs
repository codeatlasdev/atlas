//! #1573: what a person was doing survives a hostd that is killed, replaced or restarts itself, or is said to be lost.

use std::time::Duration;

use atlas_host::{HostClient, paths};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::common::*;
use crate::keeper::{Sandbox, alive, create, entry, kill9, list, pids};

async fn listed(c: &HostClient, pty: &str) -> Value {
    entry(&list(c).await, pty).clone()
}

async fn gone(c: &HostClient, pty: &str) -> bool {
    !list(c).await.iter().any(|e| e["pty"] == pty)
}

async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while !done().await {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{what}"));
}

async fn write(c: &HostClient, pty: &str, data: &[u8]) {
    c.call("pty_write", json!({"pty": pty, "data": B64.encode(data)}))
        .await
        .unwrap();
}

/// A program that never reads what is typed.
async fn deaf(sb: &Sandbox, c: &HostClient) -> String {
    let pty = create(
        c,
        sb.dir(),
        &["/bin/sh", "-c", "stty raw -echo; echo up; sleep 600"],
    )
    .await;
    until("the program", async || {
        crate::keeper::scrollback(sb.dir(), &pty).contains("up")
    })
    .await;
    pty
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_close_still_happens_when_the_terminal_is_taken_back_late() {
    let sb = Sandbox::new();
    // One take slower than hostd waits for any answer: the terminal arrives after the start.
    sb.keeper(&[("ATLAS_TEST_KEEPER_TAKE_MS", "2500:1")]).await;
    let (mut d, c) = sb.start().await;
    let pty = deaf(&sb, &c).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await[0];
    c.call("pty_close", json!({"pty": pty, "hold_ms": 8000}))
        .await
        .unwrap();
    kill9(d.0.id());
    d.0.wait().unwrap();
    let (_d2, c2) = sb.start().await;
    assert!(sb.check()["keeper"]["missing"].as_u64().unwrap() > 0);
    until("the close that was held", async || gone(&c2, &pty).await).await;
    until("the program's end", async || !alive(pid)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_the_keeper_saw_is_in_the_exit_record() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let pty = deaf(&sb, &c).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await[0];
    let _ = std::process::Command::new("kill")
        .args(["-HUP", &pid.to_string()])
        .status();
    until("the end", async || {
        !listed(&c, &pty).await["exited"].is_null()
    })
    .await;
    let exited = listed(&c, &pty).await["exited"].clone();
    assert_eq!(exited["by"], "signal", "{exited}");
}

/// Input waits on a program that does not read, `replace` ends that hostd, and the next one says so until the person
/// types again.
async fn said_lost(
    replace: impl AsyncFnOnce(
        &Sandbox,
        crate::common::Daemon,
        HostClient,
    ) -> (crate::common::Daemon, HostClient),
) {
    let sb = Sandbox::new();
    let (d, c) = sb.start().await;
    let stuck = deaf(&sb, &c).await;
    let fine = deaf(&sb, &c).await;
    write(&c, &stuck, &vec![b'x'; 512 << 10]).await;
    write(&c, &fine, b"k").await;
    // One program that does not read holds neither hostd nor the keeper.
    create(&c, sb.dir(), &["/bin/sh", "-c", "sleep 60"]).await;
    assert!(atlas_host::keeper::Keeper::at(sb.dir()).hello().is_ok());
    assert!(listed(&c, &stuck).await["input_lost"].is_null());

    let (_d, c) = replace(&sb, d, c).await;
    until("the terminals", async || list(&c).await.len() == 3).await;
    assert_eq!(listed(&c, &stuck).await["input_lost"], true);
    // Short input a program has not read is in its terminal's buffer, not lost.
    assert!(listed(&c, &fine).await["input_lost"].is_null());
    write(&c, &stuck, b"y").await;
    assert!(listed(&c, &stuck).await["input_lost"].is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn input_waiting_when_hostd_is_killed_is_said_to_be_lost() {
    said_lost(async |sb, mut d, _| {
        kill9(d.0.id());
        d.0.wait().unwrap();
        sb.start().await
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn input_waiting_when_hostd_is_upgraded_is_said_to_be_lost() {
    said_lost(async |sb, d, c| {
        c.call("upgrade", json!({"exe": BIN})).await.unwrap();
        let old = d.0.id();
        let mut d = d;
        d.0.wait().unwrap();
        until("the successor", async || {
            atlas_host::client::live_hostd_pid(sb.dir()).is_some_and(|p| p != old)
        })
        .await;
        (d, connect_when_up(sb.dir()).await)
    })
    .await;
}

const STALL: [(&str, &str); 2] = [
    ("ATLAS_HOSTD_BREAK", "stall_file"),
    ("ATLAS_HOSTD_STALL_MS", "500"),
];

fn log(sb: &Sandbox) -> String {
    std::fs::read_to_string(paths::log(sb.dir())).unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_hostd_under_the_supervisor_restarts_and_keeps_every_terminal() {
    let sb = Sandbox::new();
    let _supervisor = sb.run(&["hostd", "--supervise"], &STALL);
    let c = connect_when_up(sb.dir()).await;
    let first = atlas_host::client::live_hostd_pid(sb.dir()).unwrap();
    let pty = deaf(&sb, &c).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await[0];
    std::fs::write(sb.dir().join("stall-now"), "").unwrap();
    until("another hostd", async || {
        atlas_host::client::live_hostd_pid(sb.dir()).is_some_and(|p| p != first)
    })
    .await;
    let c = connect_when_up(sb.dir()).await;
    until("the terminal", async || !gone(&c, &pty).await).await;
    assert!(listed(&c, &pty).await["exited"].is_null());
    assert!(alive(pid), "the program ended with the hostd");
    assert!(log(&sb).contains("restarting"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_hostd_that_nothing_would_restart_is_left_running() {
    let sb = Sandbox::new();
    let mut d = sb.run(&["hostd"], &STALL);
    drop(connect_when_up(sb.dir()).await);
    std::fs::write(sb.dir().join("stall-now"), "").unwrap();
    until("its verdict", async || log(&sb).contains("left running")).await;
    assert!(d.0.try_wait().unwrap().is_none());
}

// The successor of a live upgrade is not the supervisor's child; the supervisor still watches it.
#[tokio::test(flavor = "multi_thread")]
async fn a_hostd_that_came_by_an_upgrade_still_restarts_itself() {
    let sb = Sandbox::new();
    let _supervisor = sb.run(&["hostd", "--supervise"], &STALL);
    let c = connect_when_up(sb.dir()).await;
    let pty = deaf(&sb, &c).await;
    let pid = pids(&sb, &c, std::slice::from_ref(&pty)).await[0];
    let first = atlas_host::client::live_hostd_pid(sb.dir()).unwrap();
    c.call("upgrade", json!({"exe": BIN})).await.unwrap();
    let another = |old: u32| atlas_host::client::live_hostd_pid(sb.dir()).filter(|p| *p != old);
    // The old one leaves a moment after its successor serves; until then it too would see `stall-now`.
    until("the successor", async || {
        another(first).is_some() && !alive(first)
    })
    .await;
    let second = another(first).unwrap();
    drop(connect_when_up(sb.dir()).await);
    std::fs::write(sb.dir().join("stall-now"), "").unwrap();
    until("the restart", async || another(second).is_some()).await;
    let c = connect_when_up(sb.dir()).await;
    until("the terminal", async || !gone(&c, &pty).await).await;
    assert!(listed(&c, &pty).await["exited"].is_null());
    assert!(alive(pid), "the program ended with a hostd");
}
