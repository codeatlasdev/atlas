//! The routes to a computer. `computer_tunnel` turns a local connection into one stream on the other computer, which
//! serves it as it serves its own socket: every request, its pushes, and `pty_attach_raw`. Each tunnel is a QUIC
//! stream of its own, so the flow control of a terminal that prints a lot never holds another one back.
//!
//! The direct route (iroh) is tried first and SSH second. A computer that refused this one's key is tried by neither.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atlas_core::progress::Coded;
use iroh::endpoint::{Connection, ConnectionError};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

use super::{Computer, View, removed, ssh, unreachable};
use crate::mobile::ALPN;
use crate::mobile::dial::REVOKED;
use crate::protocol;
use crate::server::Hub;

/// A dial with a second route behind it gives up sooner than one with none.
const DIRECT_FIRST: Duration = Duration::from_secs(5);
const DIRECT_ONLY: Duration = Duration::from_secs(15);
/// The other computer's answer to the hello of a stream.
const HELLO: Duration = Duration::from_secs(10);

/// What is open to other computers.
pub struct Links {
    pub(crate) dir: PathBuf,
    conns: Mutex<HashMap<String, Connection>>,
    tunnels: Mutex<HashMap<String, Arc<ssh::Tunnel>>>,
    /// How each computer was last found.
    seen: Mutex<HashMap<String, Seen>>,
}

/// The last try to reach a computer.
#[derive(Clone, Default, PartialEq)]
struct Seen {
    /// `live`, `connecting`, `away` or `update_needed`; empty: never tried.
    link: &'static str,
    route: Option<&'static str>,
    since: Option<u64>,
    why: Option<&'static str>,
    agents: u32,
    engines: Vec<String>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map_or(0, |d| d.as_millis() as u64)
}

impl Links {
    pub(crate) fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            conns: Default::default(),
            tunnels: Default::default(),
            seen: Default::default(),
        }
    }

    /// `c` as a screen shows it.
    pub(crate) fn view(&self, c: Computer) -> View {
        let open = self.open(&c.id);
        let mut all = self.seen.lock();
        let seen = all.entry(c.id.clone()).or_default();
        // It was live and its route is gone: away from now.
        if seen.link == "live" && !open {
            *seen = Seen {
                link: "away",
                since: Some(now_ms()),
                why: Some("unreachable"),
                ..seen.clone()
            };
            seen.route = None;
        }
        let seen = seen.clone();
        View {
            name: c.shown().to_string(),
            here: false,
            os: c.os,
            link: match seen.link {
                "" => "away",
                l => l,
            },
            route: seen.route,
            since: seen.since,
            why: if c.removed { Some("removed") } else { seen.why },
            agents: if seen.link == "live" { seen.agents } else { 0 },
            engines: seen.engines,
            atlas: c.atlas,
            ssh: c.ssh,
            id: c.id,
        }
    }

    /// A route to `id` is up.
    pub(crate) fn open(&self, id: &str) -> bool {
        self.conns
            .lock()
            .get(id)
            .is_some_and(|c| c.close_reason().is_none())
            || self.tunnels.lock().contains_key(id)
    }

    /// Close every route to `id`.
    pub(crate) fn forget(&self, id: &str) {
        if let Some(c) = self.conns.lock().remove(id) {
            c.close(0u32.into(), b"bye");
        }
        self.tunnels.lock().remove(id);
        self.seen.lock().remove(id);
    }

    pub(crate) fn keep_tunnel(&self, id: &str, tunnel: ssh::Tunnel) {
        self.tunnels.lock().insert(id.to_string(), Arc::new(tunnel));
    }
}

/// The endpoint other computers are dialled from: the gateway's own, so this computer has one key and one identity.
pub(crate) async fn endpoint(hub: &Hub) -> Result<Endpoint, Coded> {
    hub.mobile
        .ensure_endpoint()
        .await
        .map_err(|e| unreachable("", &e))?;
    hub.mobile
        .endpoint()
        .ok_or_else(|| unreachable("", "the network endpoint is closing"))
}

type Reader = Box<dyn AsyncBufRead + Unpin + Send>;
type Writer = Box<dyn AsyncWrite + Unpin + Send>;

/// One stream on another computer, past its hello.
pub(crate) struct Stream {
    reader: Reader,
    writer: Writer,
    /// The other computer's `info`, with the `route` that carried it.
    info: Value,
}

impl Stream {
    /// This stream as a client of the other computer's hostd, and its `info`.
    pub(crate) fn client(self) -> (crate::HostClient, Value) {
        (crate::HostClient::over(self.reader, self.writer), self.info)
    }
}

/// Why a route failed: the other computer refused us (no other route is tried), or it was not reached.
enum Lost {
    Refused,
    Unreached(String),
}

/// Write the hello, read the answer.
async fn greet(mut reader: Reader, mut writer: Writer, hello: String) -> Result<Stream, Lost> {
    let lost = |e: std::io::Error| Lost::Unreached(e.to_string());
    writer
        .write_all(format!("{hello}\n").as_bytes())
        .await
        .map_err(lost)?;
    let answer = async {
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).await.map_err(lost)? == 0 {
                return Err(Lost::Unreached("the connection closed".into()));
            }
            let v: Value =
                serde_json::from_str(&line).map_err(|e| Lost::Unreached(e.to_string()))?;
            // A broadcast can get there first.
            if v.get("ev").is_none() {
                return Ok(v);
            }
        }
    };
    let v = tokio::time::timeout(HELLO, answer)
        .await
        .map_err(|_| Lost::Unreached(format!("no answer within {}s", HELLO.as_secs())))??;
    if v["ok"] != true {
        return Err(match v["error"].as_str() {
            Some("not paired") => Lost::Refused,
            other => Lost::Unreached(other.unwrap_or("refused").to_string()),
        });
    }
    Ok(Stream {
        reader,
        writer,
        info: v["data"].clone(),
    })
}

fn address(c: &Computer) -> Option<EndpointAddr> {
    let id: PublicKey = c.id.parse().ok()?;
    let mut addr = EndpointAddr::new(id);
    for a in c.addrs.iter().filter_map(|a| a.parse().ok()) {
        addr = addr.with_ip_addr(a);
    }
    if let Some(Ok(r)) = c.relay.as_deref().map(str::parse::<RelayUrl>) {
        addr = addr.with_relay_url(r);
    }
    Some(addr)
}

fn revoked(conn: &Connection) -> bool {
    matches!(
        conn.close_reason(),
        Some(ConnectionError::ApplicationClosed(c)) if c.error_code.into_inner() == u64::from(REVOKED)
    )
}

async fn direct(hub: &Hub, c: &Computer, who: &str) -> Result<Stream, Lost> {
    let hello = || protocol::hello_line("", who);
    let cached = hub.computers.links.conns.lock().get(&c.id).cloned();
    if let Some(conn) = cached {
        if revoked(&conn) {
            return Err(Lost::Refused);
        }
        if conn.close_reason().is_none()
            && let Ok((send, recv)) = conn.open_bi().await
        {
            match greet(Box::new(BufReader::new(recv)), Box::new(send), hello()).await {
                Ok(s) => return Ok(s),
                Err(Lost::Refused) => return Err(Lost::Refused),
                // A link that looked alive and is not: dial again.
                Err(Lost::Unreached(_)) => {}
            }
        }
        hub.computers.links.conns.lock().remove(&c.id);
    }
    let addr = address(c).ok_or_else(|| Lost::Unreached("not a computer id".into()))?;
    let ep = endpoint(hub)
        .await
        .map_err(|e| Lost::Unreached(e.message))?;
    let deadline = if c.ssh.is_some() {
        DIRECT_FIRST
    } else {
        DIRECT_ONLY
    };
    let conn = tokio::time::timeout(deadline, ep.connect(addr, ALPN))
        .await
        .map_err(|_| Lost::Unreached(format!("no answer within {}s", deadline.as_secs())))?
        .map_err(|e| Lost::Unreached(e.to_string()))?;
    let (send, recv) = conn
        .open_bi()
        .await
        .map_err(|e| Lost::Unreached(e.to_string()))?;
    let stream = greet(Box::new(BufReader::new(recv)), Box::new(send), hello()).await;
    match &stream {
        Ok(_) => {
            hub.computers.links.conns.lock().insert(c.id.clone(), conn);
        }
        Err(_) if revoked(&conn) => return Err(Lost::Refused),
        Err(_) => {}
    }
    stream
}

async fn by_ssh(hub: &Hub, c: &Computer, target: &str, who: &str) -> Result<Stream, String> {
    let cached = hub.computers.links.tunnels.lock().get(&c.id).cloned();
    let tunnel = match cached {
        Some(t) if t.alive() => t,
        _ => {
            let t = ssh::Target::parse(target).map_err(|e| e.message)?;
            let t = Arc::new(
                ssh::Tunnel::open(&t, &hub.computers.links.dir, &|_, _| {})
                    .await
                    .map_err(|e| e.message)?,
            );
            hub.computers
                .links
                .tunnels
                .lock()
                .insert(c.id.clone(), t.clone());
            t
        }
    };
    let (r, w) = tunnel.stream().await?;
    let stream = greet(
        Box::new(BufReader::new(r)),
        Box::new(w),
        protocol::hello_line(tunnel.token(), who),
    )
    .await
    .map_err(|e| match e {
        Lost::Refused => "refused".into(),
        Lost::Unreached(why) => why,
    })?;
    // The alias may name another machine now: never talk to a computer that was not the one asked for.
    if stream.info["computer"]["id"] != c.id.as_str() {
        hub.computers.links.tunnels.lock().remove(&c.id);
        return Err(format!("{target} is not this computer anymore"));
    }
    Ok(stream)
}

/// Keep how `id` was found, and tell the screens when that changed what they show.
fn found(hub: &Hub, id: &str, next: impl FnOnce(&Seen) -> Seen) {
    let changed = {
        let mut all = hub.computers.links.seen.lock();
        let seen = all.entry(id.to_string()).or_default();
        let new = next(seen);
        let changed = (new.link, new.why, new.route) != (seen.link, seen.why, seen.route);
        *seen = new;
        changed
    };
    if changed {
        super::changed(hub);
    }
}

fn away(hub: &Hub, id: &str, link: &'static str, why: &'static str) {
    found(hub, id, |was| Seen {
        link,
        route: None,
        since: was.since.filter(|_| was.link == link).or(Some(now_ms())),
        why: Some(why),
        ..was.clone()
    });
}

/// Which way an iroh connection goes now.
fn path_of(hub: &Hub, id: &str) -> &'static str {
    let relay = hub
        .computers
        .links
        .conns
        .lock()
        .get(id)
        .is_some_and(|c| c.paths().iter().any(|p| p.is_selected() && p.is_relay()));
    if relay { "relay" } else { "direct" }
}

/// A stream to the computer named `what`, saying it is `who` (the client name of the local connection, so that an
/// agent stays an agent over there).
pub(crate) async fn open(hub: &Hub, what: &str, who: &str) -> Result<Stream, Coded> {
    let c = hub.computers.resolve(what)?;
    if c.removed {
        away(hub, &c.id, "away", "removed");
        return Err(removed(c.shown()));
    }
    if !hub.computers.links.open(&c.id) {
        found(hub, &c.id, |was| Seen {
            link: "connecting",
            ..was.clone()
        });
    }
    let (mut stream, ssh_route) = match direct(hub, &c, who).await {
        Ok(s) => (s, false),
        Err(Lost::Refused) => {
            hub.computers.note(&c.id, |c| c.removed = true);
            hub.computers.links.forget(&c.id);
            away(hub, &c.id, "away", "removed");
            return Err(removed(c.shown()));
        }
        Err(Lost::Unreached(why)) => match &c.ssh {
            Some(target) => match by_ssh(hub, &c, target, who).await {
                Ok(s) => (s, true),
                Err(e) => {
                    away(hub, &c.id, "away", "unreachable");
                    return Err(unreachable(c.shown(), &format!("{why}; ssh: {e}")));
                }
            },
            None => {
                away(hub, &c.id, "away", "unreachable");
                return Err(unreachable(c.shown(), &why));
            }
        },
    };
    let info = &stream.info;
    if info["computer"]["id"].is_null() {
        away(hub, &c.id, "update_needed", "outdated");
        return Err(Coded::new(
            super::OUTDATED,
            json!({"name": c.shown()}),
            format!("Atlas on {} is too old: update it", c.shown()),
        ));
    }
    hub.computers.note(&c.id, |c| {
        c.last_seen = Some(now_ms() / 1000);
        if let Some(n) = info["computer"]["name"].as_str() {
            c.name = crate::mobile::plain(n, 64);
        }
        if let Some(os) = info["computer"]["os"].as_str() {
            c.os = crate::mobile::system_name(os).into();
        }
        if let Some(v) = info["version"].as_str() {
            c.atlas = crate::mobile::plain(v, 32);
        }
        if let Ok(addrs) = serde_json::from_value::<Vec<String>>(info["reach"]["addrs"].clone())
            && !addrs.is_empty()
        {
            c.addrs = addrs;
        }
    });
    let route = if ssh_route {
        "ssh"
    } else {
        path_of(hub, &c.id)
    };
    let agents = info["computer"]["agents"].as_u64().unwrap_or(0) as u32;
    let engines: Vec<String> =
        serde_json::from_value(info["computer"]["engines"].clone()).unwrap_or_default();
    found(hub, &c.id, |_| Seen {
        link: "live",
        route: Some(route),
        since: None,
        why: None,
        agents,
        engines,
    });
    stream.info["route"] = json!(route);
    Ok(stream)
}

/// Answer the request `id` with the other computer's `info`, then carry bytes both ways until either side ends.
pub(crate) async fn pipe<R, W>(
    mut remote: Stream,
    id: u64,
    tx: crate::pty::Out,
    writer: tokio::task::JoinHandle<W>,
    mut lines: R,
) where
    R: tokio::io::AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send,
{
    let _ = tx.force(protocol::reply(id, Ok(std::mem::take(&mut remote.info))));
    drop(tx);
    let Ok(mut w) = writer.await else { return };
    tokio::select! {
        _ = tokio::io::copy(&mut lines, &mut remote.writer) => {}
        _ = tokio::io::copy(&mut remote.reader, &mut w) => {}
    }
    let _ = remote.writer.shutdown().await;
    let _ = w.shutdown().await;
}
