//! Input to a program that does not read it, over a real connection to a real hostd (#1573).

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::client::HostClient;
use crate::mobile::tests::daemon;

/// What a test waits for an answer that must not wait on any program.
const PROMPT: Duration = Duration::from_secs(1);

/// A terminal running `script`, once it has printed `ready`.
async fn open(c: &HostClient, script: &str) -> String {
    let r = c
        .call(
            "pty_create",
            json!({"cwd": std::env::temp_dir(), "argv": ["sh", "-c", script]}),
        )
        .await
        .unwrap();
    let pty = r["pty"].as_str().unwrap().to_string();
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        while !c.call("pty_read", json!({"pty": pty})).await.unwrap()["text"]
            .as_str()
            .is_some_and(|t| t.contains("ready"))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the program never started");
    pty
}

fn input(pty: &str, bytes: &[u8]) -> Value {
    json!({"pty": pty, "data": B64.encode(bytes)})
}

async fn prompt(c: &HostClient, cmd: &str, args: Value) -> Value {
    tokio::time::timeout(PROMPT, c.call(cmd, args))
        .await
        .unwrap_or_else(|_| panic!("{cmd} waited behind a program that does not read"))
        .unwrap()
}

/// More than a terminal's input buffer holds.
const FLOOD: usize = 256 << 10;

// The request loop wrote to the pty itself, so one program that did not read stopped every later request of the
// app's one connection: the keys of other panes, the chat, every panel.
#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_does_not_read_holds_up_nothing_else_on_the_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let stuck = open(&c, "stty raw -echo; echo ready; sleep 8").await;
    let other = open(&c, "echo ready; cat").await;
    prompt(&c, "pty_write", input(&stuck, &vec![b'x'; FLOOD])).await;
    prompt(&c, "pty_write", input(&other, b"typed\r")).await;
    prompt(&c, "info", json!({})).await;
    prompt(
        &c,
        "pty_resize",
        json!({"pty": stuck, "cols": 90, "rows": 20}),
    )
    .await;
    prompt(&c, "pty_signal", json!({"pty": stuck, "signal": "INT"})).await;
    prompt(&c, "pty_kill", json!({"pty": other})).await;
    // The program ends with its terminal, not with the suite.
    prompt(&c, "pty_kill", json!({"pty": stuck})).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paste_waits_whole_and_in_order_for_the_program_to_read_it() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let got = tmp.path().join("got");
    let pasted: String = (0..40_000).map(|i| format!("{i:07} ")).collect();
    let script = format!(
        "stty raw -echo; echo ready; sleep 1; head -c {} > '{}'; sleep 30",
        pasted.len(),
        got.display()
    );
    let pty = open(&c, &script).await;
    for piece in pasted.as_bytes().chunks(100_000) {
        prompt(&c, "pty_write", input(&pty, piece)).await;
    }
    tokio::time::timeout(atlas_core::scaling::HANG, async {
        while std::fs::metadata(&got).map_or(0, |m| m.len()) < pasted.len() as u64 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the paste never arrived");
    assert!(
        std::fs::read_to_string(&got).unwrap() == pasted,
        "cut or reordered"
    );
    c.call("pty_kill", json!({"pty": pty})).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn input_past_the_limit_is_refused_whole_with_a_code_and_the_terminal_still_closes() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let pty = open(&c, "stty raw -echo; echo ready; sleep 30").await;
    // One request line holds 1 MiB at most: the queue fills in pieces, as a paste from the desktop does.
    let piece = vec![b'x'; 500_000];
    let mut refused = None;
    for _ in 0..20 {
        if let Err(e) = c.call("pty_write", input(&pty, &piece)).await {
            refused = Some(e);
            break;
        }
    }
    let e = refused.expect("10 MiB queued and nothing was refused");
    let coded = e.downcast_ref::<atlas_core::progress::Coded>();
    assert_eq!(coded.map(|c| c.code), Some("pty.input_full"), "{e:#}");
    // What still fits is taken.
    c.call("pty_write", input(&pty, b"y")).await.unwrap();
    tokio::time::timeout(
        atlas_core::scaling::HANG,
        c.call("pty_kill", json!({"pty": pty})),
    )
    .await
    .expect("closing waited for the writer")
    .unwrap();
}

/// Flood `script`, press Ctrl-C once the writer is stuck, and say how the terminal ended within `wait`.
async fn ctrl_c(script: &str, wait: Duration) -> Option<i64> {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let pty = open(&c, script).await;
    let mut events = c.events();
    c.call("pty_attach", json!({"pty": pty, "output": false}))
        .await
        .unwrap();
    prompt(&c, "pty_write", input(&pty, &vec![b'x'; FLOOD])).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    prompt(&c, "pty_write", input(&pty, b"\x03")).await;
    let code = tokio::time::timeout(wait, async {
        loop {
            let ev = events.recv().await.unwrap();
            if ev["ev"] == "pty_exit" {
                return ev["code"].as_i64();
            }
        }
    })
    .await
    .ok()
    .flatten();
    let _ = c.call("pty_kill", json!({"pty": pty})).await;
    code
}

// A terminal that takes signals from its keys: Ctrl-C must not wait behind what the program has not read.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_interrupts_a_stuck_program_that_takes_signals_from_its_keys() {
    let script = "stty -icanon -echo; trap 'exit 42' INT; echo ready; sleep 30";
    assert_eq!(ctrl_c(script, atlas_core::scaling::HANG).await, Some(42));
}

// In raw mode Ctrl-C is a key like any other: signalling would end an agent that is only busy.
#[tokio::test(flavor = "multi_thread")]
async fn ctrl_c_stays_a_key_for_a_program_in_raw_mode() {
    let script = "stty raw -echo; trap 'exit 42' INT; echo ready; sleep 30";
    assert_eq!(ctrl_c(script, Duration::from_secs(1)).await, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn input_that_waits_is_said_and_unsaid_once_the_program_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let go = tmp.path().join("go");
    let script = format!(
        "stty raw -echo; echo ready; while [ ! -e '{}' ]; do sleep 0.1; done; cat >/dev/null",
        go.display()
    );
    let pty = open(&c, &script).await;
    let mut events = c.events();
    c.call("pty_attach", json!({"pty": pty, "output": false}))
        .await
        .unwrap();
    prompt(&c, "pty_write", input(&pty, &vec![b'x'; FLOOD])).await;
    let mut waiting = async |expected: bool| {
        tokio::time::timeout(atlas_core::scaling::HANG, async {
            loop {
                let ev = events.recv().await.unwrap();
                if ev["ev"] == "pty_input" {
                    assert_eq!(ev["waiting"], expected, "{}", *ev);
                    return;
                }
            }
        })
        .await
        .expect("never said");
    };
    waiting(true).await;
    std::fs::write(&go, "").unwrap();
    waiting(false).await;
    c.call("pty_kill", json!({"pty": pty})).await.unwrap();
}
