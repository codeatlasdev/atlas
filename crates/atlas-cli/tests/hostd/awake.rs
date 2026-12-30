//! 2026-12-30: a Mac left alone locks, and then goes to sleep for being idle: every agent stopped with it. While one works
//! hostd keeps the computer awake; the screen still turns off and locks.

use std::time::Duration;

use atlas_host::client::live_hostd_pid;
use serde_json::json;

use crate::common::*;
use crate::keeper::Sandbox;

/// The `caffeinate` that watches this hostd, if there is one.
fn awake(hostd: u32) -> bool {
    let ps = std::process::Command::new("ps")
        .args(["-axo", "command="])
        .output()
        .unwrap();
    let mine = format!("/usr/bin/caffeinate -i -w {hostd}");
    String::from_utf8_lossy(&ps.stdout)
        .lines()
        .any(|l| l.trim() == mine)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_computer_stays_awake_while_an_agent_works_and_not_after() {
    let sb = Sandbox::new();
    let mut d = sb.run(&["hostd"], &[("ATLAS_HOSTD_DISK_MS", "200")]);
    let c = connect_when_up(sb.dir()).await;
    let pane = json!({"cwd": sb.dir(), "argv": ["cat"], "scope": {"pane_key": "p1"}});
    c.call("pty_create", pane).await.unwrap();
    let hostd = live_hostd_pid(sb.dir()).unwrap();
    let says = |event: &str| {
        let payload = json!({"event": event, "session_id": "one", "prompt": "go"});
        let body = json!({"pane_key": "p1", "payload": payload});
        post_hook(sb.dir(), "claude", &body, None);
    };
    says("session_start");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!awake(hostd), "an idle agent keeps the computer awake");
    says("user_prompt_submit");
    wait_for("the computer to be kept awake", || awake(hostd)).await;
    says("stop");
    wait_for("the computer to be let go", || !awake(hostd)).await;
    // A hostd that is killed at work leaves nothing that keeps the computer awake for ever.
    says("user_prompt_submit");
    wait_for("the computer to be kept awake again", || awake(hostd)).await;
    d.0.kill().unwrap();
    d.0.wait().unwrap();
    wait_for("nothing to outlive hostd", || !awake(hostd)).await;
}
