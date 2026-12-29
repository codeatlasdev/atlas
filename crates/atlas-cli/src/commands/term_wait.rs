//! `atlas term wait` against hostd: until a terminal exits, or has printed nothing for a moment.

use std::time::Duration;

use anyhow::{Result, anyhow};
use atlas_host::HostClient;
use atlas_i18n::t;
use serde_json::{Value, json};

/// Quiet period after which a terminal counts as idle.
const IDLE_QUIET: Duration = Duration::from_secs(2);

pub(super) async fn wait(c: &HostClient, pty: &str, idle: bool) -> Result<Value> {
    let mut ev = c.events();
    let info = c
        .call("pty_attach", json!({"pty": pty, "replay": false}))
        .await?;
    if let Some(code) = info["exited"].as_object() {
        return Ok(json!({"state": "exit", "code": code.get("code")}));
    }
    loop {
        let next = if idle {
            match tokio::time::timeout(IDLE_QUIET, ev.recv()).await {
                Ok(r) => r,
                Err(_) => return Ok(json!({"state": "idle"})),
            }
        } else {
            ev.recv().await
        };
        let Ok(e) = next else {
            return Err(anyhow!(t!("cmd_hostd_disconnected")));
        };
        if e["pty"] != pty && e["ev"] != "disconnected" {
            continue;
        }
        match e["ev"].as_str() {
            Some("pty_exit") => return Ok(json!({"state": "exit", "code": e["code"]})),
            Some("disconnected") => return Err(anyhow!(t!("cmd_hostd_disconnected"))),
            _ => {}
        }
    }
}
