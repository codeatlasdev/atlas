//! An agent that left its terminal: what a phone or the desktop may still do with it.

use serde_json::json;

use super::tests::{daemon, hook};

/// An agent left its terminal and the shell stayed: what a phone sends would be run there as a command.
#[tokio::test(flavor = "multi_thread")]
async fn agent_send_types_nothing_into_the_shell_an_agent_left() {
    let tmp = tempfile::tempdir().unwrap();
    let c = daemon(tmp.path()).await;
    let pty = c
        .call(
            "pty_create",
            json!({"cwd": tmp.path(), "argv": ["sh"], "scope": {"pane_key": "p1"}}),
        )
        .await
        .unwrap()["pty"]
        .clone();
    let send = || {
        c.call(
            "agent_send",
            json!({"pane": "p1", "text": "touch ran-by-the-shell"}),
        )
    };
    let refused = async || {
        assert_eq!(
            send().await.unwrap_err().to_string(),
            "that agent has ended"
        );
    };
    // It said it ended.
    hook(tmp.path(), json!({"event": "agent_end"}));
    hook(tmp.path(), json!({"event": "session_shutdown"}));
    refused().await;
    // It was killed and said nothing: the terminal is back at its prompt.
    hook(tmp.path(), json!({"event": "agent_start"}));
    hook(tmp.path(), json!({"event": "agent_end"}));
    refused().await;
    let screen = c
        .call("pty_read", json!({"pty": pty, "lines": 10}))
        .await
        .unwrap();
    assert!(
        !screen["text"]
            .as_str()
            .unwrap_or_default()
            .contains("touch"),
        "{screen}"
    );
    c.call("pty_kill", json!({"pty": pty})).await.ok();
    c.call("shutdown", json!({})).await.ok();
}
