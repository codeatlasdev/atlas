//! An agent that left its terminal: what a phone or the desktop may still do with it.

use serde_json::json;

use super::tests::{daemon, hook, post_hook};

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
    // Every list says it ended.
    let all = c.call("agent_status_all", json!({})).await.unwrap();
    assert_eq!(all["panes"]["p1"]["ended"], true, "{all}");
    // And a pane that has no terminal any more is not a row.
    let gone = json!({"agent": "claude", "pane_key": "gone", "payload": {"event": "session_end"}});
    let dir = tmp.path().to_path_buf();
    tokio::task::spawn_blocking(move || post_hook(&dir, "/hook/claude", gone))
        .await
        .unwrap();
    let all = c.call("agent_status_all", json!({})).await.unwrap();
    assert!(all["panes"].get("gone").is_none(), "{all}");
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
    c.call("shutdown", json!({})).await.ok();
}
