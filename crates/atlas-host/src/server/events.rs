//! Agent events on their way to the clients.

use serde_json::Value;

use super::Hub;

/// Every agent event goes to every client, until hostd ends.
pub(super) async fn relay_agent_events(
    mut rx: tokio::sync::broadcast::Receiver<Value>,
    hub: std::sync::Weak<Hub>,
) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        let mut ev = match rx.recv().await {
            Ok(x) => x,
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        let Some(hub) = hub.upgrade() else { return };
        if matches!(ev["ev"].as_str(), Some("agent_status" | "agent_session"))
            && ev["pane_key"].as_str().is_some_and(|p| hub.hides_pane(p))
        {
            continue;
        }
        // A call a person answered says who, so a card that stays on another desktop or phone reads
        // "Answered by Ana · 14:02" (the same record a second tap is refused with, `crew.card.answered`).
        if ev["ev"] == "agent_approval_done"
            && ev["source"] == "person"
            && let Some(a) = ev["req"]
                .as_str()
                .and_then(|req| crate::crew::routing::approval_answered(&hub, None, req))
        {
            ev["answered_by"] = serde_json::to_value(&a).unwrap_or_default();
        }
        hub.broadcast(ev.to_string());
    }
}
