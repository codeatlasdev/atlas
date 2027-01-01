//! The messages between agents (`atlas agent`) for the app: thin calls over hostd's `mail_*` commands, the same the
//! CLI and MCP use. hostd knows this connection is the app's, so what is sent here is the person's. Each change of a
//! message arrives as `host://event` with `{event: "agent_mail", mail}`.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::host::{HostFail, HostHub};

type Hub<'a> = tauri::State<'a, Arc<HostHub>>;

/// The live agents of this computer: `{name, engine, worktree, state, now, tab, computer}`.
#[tauri::command]
pub async fn agent_names(hub: Hub<'_>) -> Result<Value, HostFail> {
    let mut v = hub.call_coded("agents", json!({})).await?;
    Ok(v["agents"].take())
}

/// Messages, newest last, 100 at most; `who`: of one agent; `before`: older than this time (ms). Reading the list is
/// what says an answer to the person was delivered; `seen`: the ids of those that were on screen, which are read.
#[tauri::command]
pub async fn agent_mail(
    hub: Hub<'_>,
    who: Option<String>,
    before: Option<u64>,
    seen: Option<Vec<String>>,
) -> Result<Value, HostFail> {
    for id in seen.into_iter().flatten() {
        hub.call_coded("mail_state", json!({"id": id, "take": true}))
            .await?;
    }
    let args = json!({"who": who, "before": before});
    let mut v = hub.call_coded("mail_list", args).await?;
    Ok(v["messages"].take())
}

#[tauri::command]
pub async fn agent_mail_send(hub: Hub<'_>, to: String, text: String) -> Result<Value, HostFail> {
    let args = json!({"message": {"to": to, "text": text}});
    let mut v = hub.call_coded("mail_put", args).await?;
    Ok(v["mail"].take())
}

#[tauri::command]
pub async fn agent_quiet(hub: Hub<'_>) -> Result<bool, HostFail> {
    let v = hub.call_coded("mail_quiet", json!({})).await?;
    Ok(v["quiet"] == true)
}

#[tauri::command]
pub async fn agent_quiet_set(hub: Hub<'_>, on: bool) -> Result<(), HostFail> {
    hub.call_coded("mail_quiet", json!({ "on": on })).await?;
    Ok(())
}
