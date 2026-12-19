//! The other end of the gateway: a program that pairs with a hostd over iroh and then talks to it like a phone does.
//! Atlas Desktop uses it to reach a crew server with no SSH and no shell: the server sees a paired device, and its
//! scopes (and nothing else) decide every command (`mobile::required_scope`).
//!
//! The identity is a key of this computer (`mobile::load_or_create_key`), the pairing is the one a phone makes (a
//! link or a node id plus the six digits: [`PairLink`]), and the connection is a [`HostClient`] over the same NDJSON
//! stream (`HostClient::over`). A revoked device is told so twice: the live connection is closed with
//! [`REVOKED`], and a later connect is answered `not paired` ([`DialKind::Removed`]).

use std::net::SocketAddr;
use std::time::Duration;

use iroh::endpoint::{Connection, ConnectionError};
use iroh::{Endpoint, EndpointAddr, PublicKey, RelayUrl, SecretKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::ALPN;
use crate::HostClient;

/// How long to wait for the server to accept a connection: an offline server or an unreachable relay must end as
/// "can't reach", not hang.
const CONNECT_DEADLINE: Duration = Duration::from_secs(15);

/// The close code hostd gives a device it revoked (`Mobile::revoke`).
pub const REVOKED: u32 = 1;

/// What a failed dial means, as far as a screen needs to tell apart.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DialKind {
    /// The text is not a pairing link, or the code or server id is malformed.
    BadLink,
    /// The server did not answer: offline, asleep, or no relay and no address that works.
    Unreachable,
    /// The server answered the code with "bad code": a mistyped one (five wrong tries cancel it).
    BadCode,
    /// The code is past its two minutes, or none is in progress (it was used, replaced or cancelled).
    CodeExpired,
    /// This device was paired and has been revoked: the server no longer knows it.
    Removed,
    /// The server took the pairing but is a computer's hostd, not a crew server (no `crew` in its `info.caps`). Set by
    /// the caller that knows what it wanted; [`Dialer`] itself pairs with any hostd.
    NotCrew,
    Other,
}

/// A failed dial: `kind` for the screen, `detail` what the transport or the server said (kept under "Details").
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct DialError {
    pub kind: DialKind,
    pub detail: String,
}

impl DialError {
    pub fn new(kind: DialKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for DialError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.detail)
    }
}

impl std::error::Error for DialError {}

/// Where a crew server is, as a registry keeps it: its node id, the direct addresses the pairing link carried and
/// its relay. All of it is public information; the secret is this computer's key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Target {
    pub node: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
}

impl Target {
    fn endpoint_addr(&self) -> Result<EndpointAddr, DialError> {
        let id: PublicKey = self.node.parse().map_err(|_| bad_node(&self.node))?;
        let mut addr = EndpointAddr::new(id);
        for a in &self.addrs {
            if let Ok(a) = a.parse::<SocketAddr>() {
                addr = addr.with_ip_addr(a);
            }
        }
        if let Some(Ok(r)) = self.relay.as_deref().map(str::parse::<RelayUrl>) {
            addr = addr.with_relay_url(r);
        }
        Ok(addr)
    }
}

fn bad_node(node: &str) -> DialError {
    DialError::new(
        DialKind::BadLink,
        format!("{node:?} is not a server id (64 characters, 0-9 and a-f)"),
    )
}

/// What a person pastes to join a server: the link `atlas crew pair` and a phone's pairing card show
/// (`atlas-mobile://pair?node=…&code=…&name=…[&addr=…][&relay=…]`, `mobile::pair_url`), or a server id and the six
/// digits typed apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairLink {
    pub target: Target,
    pub code: String,
    /// The server's own name for itself (`hostname`), absent when typed by hand.
    pub name: Option<String>,
}

impl PairLink {
    /// The link of `mobile::pair_url`. Surrounding spaces and a trailing newline are what a paste brings.
    pub fn parse(input: &str) -> Result<Self, DialError> {
        let input = input.trim();
        let url = url::Url::parse(input).map_err(|_| {
            DialError::new(
                DialKind::BadLink,
                "not a pairing link (it starts with atlas-mobile://pair)",
            )
        })?;
        if url.scheme() != "atlas-mobile" || url.host_str() != Some("pair") {
            return Err(DialError::new(
                DialKind::BadLink,
                "not a pairing link (it starts with atlas-mobile://pair)",
            ));
        }
        let (mut node, mut code, mut name, mut relay) = (None, None, None, None);
        let mut addrs = Vec::new();
        for (k, v) in url.query_pairs() {
            match &*k {
                "node" => node = Some(v.into_owned()),
                "code" => code = Some(v.into_owned()),
                "name" => name = Some(v.into_owned()).filter(|n| !n.is_empty()),
                "addr" => addrs.push(v.into_owned()),
                "relay" => relay = Some(v.into_owned()),
                _ => {}
            }
        }
        let node =
            node.ok_or_else(|| DialError::new(DialKind::BadLink, "the link has no server id"))?;
        let code = code.ok_or_else(|| DialError::new(DialKind::BadLink, "the link has no code"))?;
        let mut link = Self::from_code(&node, &code)?;
        link.target.addrs = addrs;
        link.target.relay = relay;
        link.name = name;
        Ok(link)
    }

    /// A server id and a code typed apart: the server is found by its id alone (its relay and address lookup).
    pub fn from_code(node: &str, code: &str) -> Result<Self, DialError> {
        let node = node.trim().to_ascii_lowercase();
        node.parse::<PublicKey>().map_err(|_| bad_node(&node))?;
        let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
        if code.len() != 6 || !code.chars().all(|c| c.is_ascii_digit()) {
            return Err(DialError::new(DialKind::BadLink, "the code is six digits"));
        }
        Ok(Self {
            target: Target {
                node,
                addrs: Vec::new(),
                relay: None,
            },
            code,
            name: None,
        })
    }
}

/// This computer's side: its key and whether it may use n0's relays (off: the addresses of the link only, for tests
/// and for a LAN with no internet).
pub struct Dialer {
    key: SecretKey,
    relay: bool,
    loopback: bool,
    deadline: Duration,
    endpoint: tokio::sync::OnceCell<Endpoint>,
}

impl Dialer {
    pub fn new(key: SecretKey) -> Self {
        Self {
            key,
            relay: true,
            loopback: false,
            deadline: CONNECT_DEADLINE,
            endpoint: tokio::sync::OnceCell::new(),
        }
    }

    /// The dialer whose key lives in `dir/mobile/key`, created on first use: this computer's identity for every server
    /// it joins (the same file layout as hostd's own key, `mobile::load_or_create_key`).
    ///
    /// `ATLAS_MOBILE_RELAY=0` and `ATLAS_MOBILE_LOOPBACK=1` mean here what they mean for hostd's gateway (no relays,
    /// loopback only): a test run or an agent instance that pairs with a hostd of the same machine opens no port a
    /// firewall would ask about.
    pub fn for_dir(dir: &std::path::Path) -> std::io::Result<Self> {
        let mut d = Self::new(super::load_or_create_key(dir)?);
        d.relay = std::env::var("ATLAS_MOBILE_RELAY").as_deref() != Ok("0");
        d.loopback = std::env::var("ATLAS_MOBILE_LOOPBACK").is_ok_and(|v| v == "1");
        Ok(d)
    }

    /// A dialer with a key made now and kept nowhere, relays off, loopback only: a test of a program that dials a hostd
    /// of the same machine.
    #[doc(hidden)]
    pub fn throwaway() -> Self {
        Self::new(SecretKey::generate()).offline()
    }

    /// Relays off and loopback only: a test that dials a hostd of the same machine.
    pub(crate) fn offline(mut self) -> Self {
        self.relay = false;
        self.loopback = true;
        self
    }

    /// A shorter wait for a server that does not answer: a test of the "can't reach" path.
    #[cfg(all(test, unix))]
    pub(crate) fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    pub fn node_id(&self) -> String {
        self.key.public().to_string()
    }

    /// The endpoint, bound on first use and kept for every server this computer joins.
    async fn endpoint(&self) -> Result<&Endpoint, DialError> {
        self.endpoint
            .get_or_try_init(|| async {
                let builder = if self.relay {
                    Endpoint::builder(iroh::endpoint::presets::N0)
                } else {
                    Endpoint::builder(iroh::endpoint::presets::Minimal)
                }
                .secret_key(self.key.clone());
                let builder = if self.loopback {
                    super::loopback_only(builder).map_err(|e| DialError::new(DialKind::Other, e))?
                } else {
                    builder
                };
                builder
                    .bind()
                    .await
                    .map_err(|e| DialError::new(DialKind::Other, format!("iroh: {e}")))
            })
            .await
    }

    /// An open stream to `target`, before any request.
    async fn open(&self, target: &Target) -> Result<Link, DialError> {
        let ep = self.endpoint().await?;
        let addr = target.endpoint_addr()?;
        let conn = tokio::time::timeout(self.deadline, ep.connect(addr, ALPN))
            .await
            .map_err(|_| {
                DialError::new(
                    DialKind::Unreachable,
                    format!("no answer within {}s", self.deadline.as_secs()),
                )
            })?
            .map_err(|e| DialError::new(DialKind::Unreachable, e.to_string()))?;
        let (send, recv) = conn
            .open_bi()
            .await
            .map_err(|e| DialError::new(DialKind::Unreachable, e.to_string()))?;
        Ok(Link {
            client: HostClient::over(recv, send),
            conn,
            _ep: ep.clone(),
            info: Value::Null,
            device: None,
        })
    }

    /// Pair with the server `link` names, as a desktop (`kind: desktop`): the server keeps this key as a device with
    /// every scope a phone gets. `name` is how the owner sees this device in the list of paired devices.
    pub async fn pair(&self, link: &PairLink, name: &str) -> Result<Link, DialError> {
        let mut l = self.open(&link.target).await?;
        let reply = l
            .client
            .call(
                "pair",
                json!({"code": link.code, "name": name, "kind": "desktop"}),
            )
            .await
            .map_err(|e| refusal(&e))?;
        l.device = Some(reply["device"].clone()).filter(|d| !d.is_null());
        l.info = l
            .client
            .call("info", json!({}))
            .await
            .map_err(|e| refusal(&e))?;
        Ok(l)
    }

    /// Reconnect to a server this key is paired with. A revoked key is answered `not paired`: [`DialKind::Removed`].
    pub async fn connect(&self, target: &Target) -> Result<Link, DialError> {
        let mut l = self.open(target).await?;
        l.info = l
            .client
            .call("info", json!({}))
            .await
            .map_err(|e| refusal(&e))?;
        l.device = l.read_device().await;
        Ok(l)
    }
}

/// What a failed request of a dial means. hostd's own words are matched (`mobile::Mobile::pair`, `session::run`).
fn refusal(e: &anyhow::Error) -> DialError {
    let text = format!("{e:#}");
    let kind = match text.as_str() {
        "bad code" => DialKind::BadCode,
        "code expired" | "no pairing in progress" => DialKind::CodeExpired,
        "not paired" => DialKind::Removed,
        _ if e.downcast_ref::<crate::client::Unanswered>().is_some() => DialKind::Unreachable,
        _ if e
            .downcast_ref::<atlas_core::progress::Coded>()
            .is_some_and(|c| {
                c.code == crate::client::DISCONNECTED || c.code == crate::client::CLOSED
            }) =>
        {
            DialKind::Unreachable
        }
        _ => DialKind::Other,
    };
    DialError::new(kind, text)
}

/// How a live link ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The owner revoked this device (or removed its member): not a network failure, and retrying cannot help.
    Removed,
    /// The connection was lost: the network, the server restarting, an idle timeout.
    Lost(String),
}

/// A paired, connected device: the client to call hostd with, and what the server said when it opened.
pub struct Link {
    pub client: HostClient,
    conn: Connection,
    _ep: Endpoint,
    /// hostd's `info`: version, `proto`, `caps`, `hostname`.
    pub info: Value,
    /// This device's record as the server holds it: `scopes`, `name`, `kind`, `paired_at`. `None` when the server did
    /// not say.
    pub device: Option<Value>,
}

impl Link {
    /// Resolves when the connection ends, and says whether the server removed this device.
    pub async fn ended(&self) -> Ended {
        match self.conn.closed().await {
            ConnectionError::ApplicationClosed(c)
                if c.error_code.into_inner() == u64::from(REVOKED) =>
            {
                Ended::Removed
            }
            e => Ended::Lost(e.to_string()),
        }
    }

    /// This device's record again (the owner may have changed its scopes since the link opened): an already paired
    /// device that sends `pair` is answered with its record, whatever the code (`session::run`).
    pub async fn read_device(&self) -> Option<Value> {
        let r = self
            .client
            .call("pair", json!({"code": "", "name": ""}))
            .await
            .ok()?;
        Some(r["device"].clone()).filter(|d| !d.is_null())
    }
}

/// The scopes a device record names, in the order the record lists them.
pub fn scopes_of(device: &Value) -> Vec<String> {
    device["scopes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_string))
        .collect()
}
