//! `POST /crew/<id>/secret` of the hook server: one read of a secret for one operation of one of the crewmate's tasks.
//! Open to the crewmate's own hook token only (`agents::hook_auth`), from a task pane (`super::issue` checks it).

use std::sync::Arc;

use serde_json::{Value, json};

use super::{Via, issue_for_server};
use crate::server::Hub;
use atlas_core::progress::Coded;

/// The HTTP status and JSON body of a refusal: `{"error", "code", "args"}`.
pub(crate) fn refusal(c: &Coded) -> (&'static str, String) {
    let status = match c.code {
        super::UNKNOWN => "404 Not Found",
        super::REVOKED => "410 Gone",
        super::DENIED | super::PRINT_NOT_ALLOWED => "403 Forbidden",
        super::NO_TASK => "422 Unprocessable Entity",
        super::PAUSED => "423 Locked",
        super::UNAVAILABLE => "502 Bad Gateway",
        _ => "500 Internal Server Error",
    };
    (
        status,
        json!({"error": c.message, "code": c.code, "args": c.args}).to_string(),
    )
}

/// `{pane_key, name, via: "get"|"exec", server?}` (`server`: the MCP server an `exec` starts, [`super::issue_for_server`]) → `200 {"name", "value", "lease": {"id", "expires_at"}}` or a coded refusal.
pub(crate) async fn reply(hub: &Arc<Hub>, crewmate_id: &str, v: &Value) -> (&'static str, String) {
    let bad = |why: &str| {
        (
            "422 Unprocessable Entity",
            json!({"error": why, "code": "hostd.invalid_argument"}).to_string(),
        )
    };
    let (Some(pane_key), Some(name), Some(via)) = (
        v["pane_key"].as_str(),
        v["name"]
            .as_str()
            .filter(|n| !n.is_empty() && n.len() <= 256),
        v["via"].as_str().and_then(Via::parse),
    ) else {
        return bad("secret: needs pane_key, a name and via get or exec");
    };
    let server = v["server"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 64);
    match issue_for_server(hub, crewmate_id, pane_key, name, via, server).await {
        Ok(i) => (
            "200 OK",
            json!({"name": name, "value": i.value, "lease": {"id": i.lease, "expires_at": i.expires_at}})
                .to_string(),
        ),
        Err(c) => refusal(&c),
    }
}

/// `POST /crew/<id>/secrets`: the secrets this crewmate may use, with how each is delivered. Names, never values.
pub(crate) fn list(hub: &Arc<Hub>, crewmate_id: &str, v: &Value) -> (&'static str, String) {
    if let Err(c) = super::live_task(hub, crewmate_id, v["pane_key"].as_str().unwrap_or_default()) {
        return refusal(&c);
    }
    let secrets: Vec<Value> = hub
        .crew
        .store
        .visible_secrets(crewmate_id)
        .into_iter()
        .map(|s| {
            let mut v = json!({"name": s.name, "delivery": s.delivery.as_str(), "allow_print": s.allow_print});
            if let Some(d) = s.description {
                v["description"] = json!(d);
            }
            v
        })
        .collect();
    ("200 OK", json!({"secrets": secrets}).to_string())
}
