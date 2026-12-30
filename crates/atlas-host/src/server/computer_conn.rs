//! What hostd does for the connections of computers: a stream another computer of this person opened here
//! (`mobile::own`) is served as the local socket is, and a local client is carried on to another computer.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use atlas_core::progress::Failure;
use serde_json::{Value, json};

use crate::computers::link::{self, Stream};
use crate::pty::Out;
use crate::server::Hub;

/// One stream of another computer of this person: everything the local socket does, with no hello needed (the
/// connection's key says who it is).
pub(crate) async fn stream<R, W>(
    hub: Arc<Hub>,
    node: String,
    lines: R,
    tx: Out,
    writer: tokio::task::JoinHandle<W>,
) where
    R: tokio::io::AsyncBufRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let conn_id = hub.next_conn.fetch_add(1, Ordering::Relaxed);
    hub.set_origin(conn_id, format!("computer:{node}"));
    // Known to the mail from the start: what it may do to another agent is checked as a local client's is.
    hub.mail.connected(conn_id, None, "");
    hub.subscribers.lock().insert(conn_id, tx.clone());
    crate::server::conn(hub, conn_id, Some(node), lines, tx, writer).await;
}

/// A line of such a stream before it is read as a request. `None`: the computer lost its access, end the stream;
/// `Some(true)`: answered here.
pub(crate) fn incoming(hub: &Hub, node: &str, conn_id: u64, line: &str, tx: &Out) -> Option<bool> {
    // Re-checked per request, like a phone's scopes.
    if !hub.mobile.is_own(node) {
        return None;
    }
    let Ok(raw) = serde_json::from_str::<Value>(line) else {
        return Some(false);
    };
    // The other computer says what kind of client this stream is of: an agent stays one here.
    if let Some(hello) = raw.get("hello") {
        name_client(hub, conn_id, hello["client"].as_str().unwrap_or_default());
        let mut data = hub.info();
        data["reach"] = hub.mobile.reach();
        let _ = tx.force(json!({"ok": true, "data": data}).to_string());
        return Some(true);
    }
    let id = raw["id"].as_u64().unwrap_or(0);
    let dev = hub.mobile.device(node)?;
    Some(crate::mobile::at_once(&raw, &dev, id, tx))
}

/// `computer_tunnel`: the stream to `to` a local client's connection becomes. Only a client of this computer goes on
/// to another: never a phone, a crewmate or a computer passing through. `busy`: the connection already holds
/// something of this hostd.
pub(crate) async fn dial(hub: &Hub, conn_id: u64, to: &str, busy: bool) -> Result<Stream, Failure> {
    let who = hub.chat.origin(conn_id, hub.origin_of(conn_id));
    let who = match who.as_str() {
        "desktop" => "computer",
        w if w.starts_with("agent:") => "agent:computer",
        _ => return Err(crate::computers::needs_person().into()),
    };
    if busy {
        return Err("computer_tunnel needs a fresh connection"
            .to_string()
            .into());
    }
    link::open(hub, to, who).await.map_err(Failure::from)
}

/// An atlas process a crewmate's agent runs names itself `crewmate:<id>` and any other agent's `agent:<client>`
/// (`HostClient`, from its environment). A name only lowers what the connection may do.
pub(crate) fn name_client(hub: &Hub, conn_id: u64, client_name: &str) {
    if let Some(id) = client_name.strip_prefix("crewmate:") {
        hub.set_origin(conn_id, format!("crewmate:{id}"));
    }
    if client_name.starts_with("agent:") {
        hub.chat.name_agent(conn_id);
    }
    hub.mail.named(conn_id, client_name);
}
