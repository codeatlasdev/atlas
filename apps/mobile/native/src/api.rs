//! iroh P2P transport API exposed to Flutter via flutter_rust_bridge.
//!
//! Bindings: `lib/src/rust/` (regenerate with `flutter_rust_bridge_codegen generate`).

use anyhow::{Context, Result};
use iroh::endpoint::{presets, Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayUrl, SecretKey, TransportAddr};
use std::str::FromStr;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::Mutex;

/// An iroh endpoint (phone side).  Opaque handle owned by Flutter.
pub struct NativeEndpoint {
    inner: Arc<Endpoint>,
}

/// An open bidirectional QUIC stream to the Mac.  Opaque handle owned by Flutter.
pub struct NativeConn {
    send: Arc<Mutex<SendStream>>,
    recv: Arc<Mutex<BufReader<RecvStream>>>,
    /// Kept alive so we can send a graceful CONNECTION_CLOSE on [close_conn].
    conn: iroh::endpoint::Connection,
}

/// Open a new iroh endpoint using the supplied 32-byte secret key (hex-encoded).
///
/// The secret key is the phone's identity, stored once in secure storage
/// and reused across reconnections.
pub async fn open(secret_key_hex: String) -> Result<NativeEndpoint> {
    let raw = hex::decode(&secret_key_hex).context("secret_key_hex must be valid hex")?;
    let arr: [u8; 32] = raw
        .try_into()
        .map_err(|_| anyhow::anyhow!("secret key must be exactly 32 bytes"))?;
    let secret_key = SecretKey::from_bytes(&arr);

    let endpoint = Endpoint::builder(presets::N0)
        .secret_key(secret_key)
        .alpns(vec![b"atlas-mobile/1".to_vec()])
        .bind()
        .await
        .context("failed to bind iroh endpoint")?;

    Ok(NativeEndpoint {
        inner: Arc::new(endpoint),
    })
}

/// Connect to a Mac's iroh endpoint and open one bidirectional stream.
///
/// `node_id`  – the Mac's EndpointId (from the QR `node` parameter).
/// `addrs`    – optional direct IP:port hints.
/// `relay`    – optional relay URL hint.
/// ALPN used: `atlas-mobile/1`.
pub async fn connect(
    ep: &NativeEndpoint,
    node_id: String,
    addrs: Vec<String>,
    relay: Option<String>,
) -> Result<NativeConn> {
    let id = EndpointId::from_str(&node_id).context("invalid node_id")?;

    let mut transport_addrs: Vec<TransportAddr> = Vec::new();
    for a in &addrs {
        let sa: std::net::SocketAddr = a.parse().with_context(|| format!("invalid addr: {a}"))?;
        transport_addrs.push(TransportAddr::Ip(sa));
    }
    if let Some(r) = relay {
        let ru: RelayUrl = r.parse().context("invalid relay URL")?;
        transport_addrs.push(TransportAddr::Relay(ru));
    }

    let addr = EndpointAddr::from_parts(id, transport_addrs);
    let conn: Connection = ep
        .inner
        .connect(addr, b"atlas-mobile/1")
        .await
        .context("connect failed")?;

    let (send, recv) = conn.open_bi().await.context("open_bi failed")?;

    Ok(NativeConn {
        send: Arc::new(Mutex::new(send)),
        recv: Arc::new(Mutex::new(BufReader::new(recv))),
        conn,
    })
}

/// Send one NDJSON line to the Mac (appends '\n').
pub async fn send_line(conn: &NativeConn, line: String) -> Result<()> {
    let mut send = conn.send.lock().await;
    send.write_all(line.as_bytes()).await?;
    send.write_all(b"\n").await?;
    Ok(())
}

/// Read the next line from the Mac.  Returns `None` on stream close.
pub async fn read_line(conn: &NativeConn) -> Result<Option<String>> {
    let mut recv = conn.recv.lock().await;
    let mut line = String::new();
    let n = recv.read_line(&mut line).await?;
    if n == 0 {
        return Ok(None);
    }
    // strip trailing newline
    if line.ends_with('\n') {
        line.pop();
    }
    if line.ends_with('\r') {
        line.pop();
    }
    Ok(Some(line))
}

/// Close the connection gracefully: sends QUIC CONNECTION_CLOSE so hostd
/// learns immediately (no 55 s idle timeout). The endpoint stays: it is the
/// app's one, and the next dial uses it.
pub async fn close_conn(conn: &NativeConn) -> Result<()> {
    conn.conn.close(0u32.into(), b"bye");
    Ok(())
}

/// The phone's network may have changed (the app is back from the background):
/// rebind and probe the paths now.
pub async fn network_change(ep: &NativeEndpoint) {
    ep.inner.network_change().await;
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every reconnect used to build a new endpoint, and closing a connection closed
    // the endpoint with it: discovery and relay started from zero each time.
    #[tokio::test]
    async fn closing_a_connection_leaves_the_endpoint_able_to_dial_again() {
        let server = Endpoint::builder(presets::Minimal)
            .alpns(vec![b"atlas-mobile/1".to_vec()])
            .bind()
            .await
            .unwrap();
        let port = server.bound_sockets()[0].port();
        let accepting = server.clone();
        tokio::spawn(async move {
            while let Some(incoming) = accepting.accept().await {
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        conn.closed().await;
                    }
                });
            }
        });
        let ep = open("07".repeat(32)).await.unwrap();
        let dial = || {
            connect(
                &ep,
                server.id().to_string(),
                vec![format!("127.0.0.1:{port}")],
                None,
            )
        };
        let first = dial().await.unwrap();
        close_conn(&first).await.unwrap();
        let second = dial().await.expect("the same endpoint dials again");
        close_conn(&second).await.unwrap();
    }
}
