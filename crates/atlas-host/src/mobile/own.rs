//! Another computer of this person on the gateway: paired with a code and a yes, then served as the local socket is,
//! one connection for each QUIC stream. Revoking closes the connection, and with it every stream.

use std::sync::Arc;
use std::time::Duration;

use iroh::SecretKey;
use iroh::endpoint::Connection;
use serde_json::{Value, json};
use tokio::io::BufReader;

use super::dial::NOT_CONFIRMED;
use super::short_code::{self, Found, Rendezvous};
use super::{ALL_SCOPES, Device, MAX_BAD_CODES, Mobile, OWN, Scope, now_s};
use crate::protocol::{self, Failure};
use crate::server::Hub;

impl Mobile {
    /// [`pair_start`](Self::pair_start) for another computer of this person: who redeems it gets full access.
    pub(crate) fn pair_start_own(&self) -> Result<Value, String> {
        self.new_code(true)
    }

    /// Spend the code: it must be the one shown, in time, and made for this kind of device (`own`: another computer).
    /// What a code grants was decided here when it was made, never by who redeems it.
    pub(super) fn redeem(&self, code: &str, own: bool) -> Result<(), String> {
        let mut g = self.pair.lock();
        let Some(p) = g.as_mut() else {
            return Err("no pairing in progress".into());
        };
        let now = std::time::Instant::now();
        let short_alive = p.short.as_ref().is_some_and(|(_, end)| *end >= now);
        if p.expires < now && (!short_alive || p.code == code) {
            if !short_alive {
                self.codes.retract(g.take().and_then(|p| p.short));
            }
            return Err("code expired".into());
        }
        let right = (p.expires >= now && p.code == code)
            || p.short.as_ref().is_some_and(|(s, end)| {
                *end >= now && short_code::normalize(code).as_deref() == Some(s.as_str())
            });
        if !right || p.own != own {
            p.bad += 1;
            if p.bad >= MAX_BAD_CODES {
                self.codes.retract(g.take().and_then(|p| p.short));
            }
            return Err("bad code".into());
        }
        self.codes.retract(g.take().and_then(|p| p.short));
        Ok(())
    }

    /// Trust `node_id` as another computer of this person.
    pub(crate) fn enroll_own(&self, node_id: &str, name: &str) -> Result<Device, String> {
        let mut dev = Self::record(node_id, name, None, ALL_SCOPES.to_vec());
        dev.kind = Some(OWN.into());
        self.put(dev)
    }

    pub(super) fn record(
        node_id: &str,
        name: &str,
        member: Option<String>,
        scopes: Vec<Scope>,
    ) -> Device {
        Device {
            node_id: node_id.to_string(),
            name: name.chars().take(64).collect(),
            paired_at: now_s(),
            scopes,
            revoked: false,
            last_seen: None,
            member,
            kind: None,
        }
    }

    pub(super) fn put(&self, dev: Device) -> Result<Device, String> {
        let mut all = self.devices.lock();
        let mut next: Vec<Device> = all
            .iter()
            .filter(|d| d.node_id != dev.node_id)
            .cloned()
            .collect();
        next.push(dev.clone());
        self.save(&next)?;
        *all = next;
        Ok(dev)
    }

    /// The other computers that may come in.
    pub(crate) fn own_devices(&self) -> Vec<Device> {
        let mut all = self.devices();
        all.retain(|d| !d.revoked && d.kind.as_deref() == Some(OWN));
        all
    }

    /// Whether `node_id` is, right now, another computer of this person.
    pub(crate) fn is_own(&self, node_id: &str) -> bool {
        self.device(node_id)
            .is_some_and(|d| d.kind.as_deref() == Some(OWN) && d.member.is_none())
    }

    /// The one computer let in under `name` (or with that id).
    pub(crate) fn own_device_named(&self, name: &str) -> Option<String> {
        let mut found = self
            .own_devices()
            .into_iter()
            .filter(|d| d.node_id == name || d.name.eq_ignore_ascii_case(name));
        let one = found.next()?;
        found.next().is_none().then_some(one.node_id)
    }

    /// This host's iroh key, to dial another computer as this one.
    pub(crate) fn secret(&self) -> SecretKey {
        self.key.clone()
    }
}

/// Where short codes are looked up, and the ones that stand for a crew invite.
#[derive(Default)]
pub(crate) struct Codes {
    pub(crate) rendezvous: parking_lot::RwLock<Rendezvous>,
    invites: parking_lot::Mutex<Invitations>,
}

#[derive(Default)]
struct Invitations {
    /// Code to (invite id, its token, when the code ends).
    by_code: std::collections::HashMap<String, (String, String, std::time::Instant)>,
    /// Wrong short codes in a row.
    bad: u32,
}

impl Codes {
    pub(crate) fn new(rendezvous: Rendezvous) -> Self {
        Self {
            rendezvous: parking_lot::RwLock::new(rendezvous),
            invites: Default::default(),
        }
    }

    pub(crate) fn rendezvous(&self) -> Rendezvous {
        self.rendezvous.read().clone()
    }

    /// Take back the record of a code that is used, replaced or cancelled.
    pub(crate) fn retract(&self, short: Option<(String, std::time::Instant)>) {
        let Some((code, _)) = short else { return };
        let at = self.rendezvous();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Ok(keys) = short_code::derived(code).await {
                    // Failing leaves a record that dies by its own date.
                    let _ = at.publish(&keys, None).await;
                }
            });
        }
    }
}

impl Mobile {
    /// A new code with its record published; `None` when there is nowhere to publish it (no relays, no internet).
    async fn publish_code(&self, kind: &str) -> Option<String> {
        let at = self.codes.rendezvous();
        if !at.on() {
            return None;
        }
        let code = short_code::generate().ok()?;
        let keys = short_code::derived(code.clone()).await.ok()?;
        let found = Found::of(&self.reach(), kind);
        at.publish(&keys, Some(&found)).await.ok()?;
        Some(code)
    }

    /// `mobile_pair_start`: the gateway up, a new six-digit code and, where it can be published, its short code.
    pub(crate) async fn pair_offer(self: &std::sync::Arc<Self>) -> Result<Value, String> {
        self.ensure_endpoint().await?;
        let mut start = self.pair_start()?;
        self.add_short_code(&mut start, "pair").await;
        Ok(start)
    }

    /// Add `short_code` and `short_expires_in_s` to the reply of a pairing code (`start`), of kind `pair` or `computer`.
    pub(crate) async fn add_short_code(&self, start: &mut Value, kind: &str) {
        let Some(code) = self.publish_code(kind).await else {
            return;
        };
        let attached = {
            let mut g = self.pair.lock();
            // The code may have been replaced while the record was made.
            match g.as_mut().filter(|p| start["code"] == p.code.as_str()) {
                Some(p) => {
                    let end = std::time::Instant::now() + short_code::TTL;
                    p.short = Some((code.clone(), end));
                    true
                }
                None => false,
            }
        };
        if attached {
            start["short_code"] = short_code::shown(&code).into();
            start["short_expires_in_s"] = short_code::TTL.as_secs().into();
        }
    }

    /// The same for the crew invite `id` whose secret is `token`; an earlier code of that invite dies.
    pub(crate) async fn add_invite_code(&self, reply: &mut Value, id: &str, token: &str) {
        let Some(code) = self.publish_code("invite").await else {
            return;
        };
        let end = std::time::Instant::now() + short_code::TTL;
        let old: Vec<_> = {
            let mut g = self.codes.invites.lock();
            let old = g
                .by_code
                .extract_if(|_, v| v.0 == id || v.2 < std::time::Instant::now())
                .map(|(code, v)| (code, v.2))
                .collect();
            g.by_code
                .insert(code.clone(), (id.to_string(), token.to_string(), end));
            old
        };
        old.into_iter().for_each(|o| self.codes.retract(Some(o)));
        reply["short_code"] = short_code::shown(&code).into();
        reply["short_expires_in_s"] = short_code::TTL.as_secs().into();
    }

    /// What `invite_preview` and `invite_redeem` were given: the invite's secret when it is the short code of one, else
    /// the words as they came. Five wrong short codes in a row drop them all.
    pub(crate) fn invite_secret(&self, typed: &str) -> String {
        let Some(code) = short_code::normalize(typed) else {
            return typed.to_string();
        };
        let mut g = self.codes.invites.lock();
        let found = g
            .by_code
            .get(&code)
            .filter(|v| v.2 >= std::time::Instant::now())
            .map(|v| v.1.clone());
        match found {
            Some(token) => {
                g.bad = 0;
                token
            }
            None => {
                g.bad += 1;
                if g.bad >= MAX_BAD_CODES {
                    g.bad = 0;
                    let all: Vec<_> = g.by_code.drain().map(|(c, v)| (c, v.2)).collect();
                    drop(g);
                    all.into_iter().for_each(|o| self.codes.retract(Some(o)));
                }
                typed.to_string()
            }
        }
    }

    /// The invite was redeemed: its short code is spent.
    pub(crate) fn spend_invite_code(&self, typed: &str) {
        let Some(code) = short_code::normalize(typed) else {
            return;
        };
        let spent = self.codes.invites.lock().by_code.remove(&code);
        self.codes.retract(spent.map(|v| (code, v.2)));
    }
}

/// How long the person has to say yes.
pub(crate) const CONFIRM_WITHIN: Duration = Duration::from_secs(120);

/// A computer typed the code: ask the person here, and trust it only on a yes. It gets full access, so the code alone
/// is worth nothing.
pub(super) async fn pair(
    hub: &Hub,
    conn: &Connection,
    node: &str,
    args: &Value,
) -> Result<Value, Failure> {
    let m = &hub.mobile;
    m.redeem(args["code"].as_str().unwrap_or_default(), true)?;
    let name: String = args["name"]
        .as_str()
        .unwrap_or("computer")
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let mut id = [0u8; 8];
    atlas_core::sys::random_bytes(&mut id).map_err(|e| format!("random: {e}"))?;
    let request = format!("{:016x}", u64::from_le_bytes(id));
    let (tx, rx) = tokio::sync::oneshot::channel();
    m.asking.lock().insert(request.clone(), tx);
    hub.broadcast(
        json!({"ev": "computer_request", "request": request, "name": name,
               "os": args["os"].as_str().unwrap_or_default()})
        .to_string(),
    );
    let yes = tokio::select! {
        answer = rx => answer.unwrap_or(false),
        () = tokio::time::sleep(CONFIRM_WITHIN) => false,
        // It gave up: a later yes must not let it in.
        _ = conn.closed() => false,
    };
    m.asking.lock().remove(&request);
    if !yes {
        return Err(NOT_CONFIRMED.to_string().into());
    }
    let device = m.enroll_own(node, &name)?;
    hub.broadcast(json!({"ev": "computers_changed"}).to_string());
    Ok(json!({"device": device}))
}

/// Serve every stream of a computer: the first one is open already.
pub(super) async fn run(
    hub: &Arc<Hub>,
    conn: &Connection,
    node: &str,
    lines: BufReader<iroh::endpoint::RecvStream>,
    tx: crate::pty::Out,
    writer: tokio::task::JoinHandle<iroh::endpoint::SendStream>,
) {
    let mut streams = tokio::task::JoinSet::new();
    streams.spawn(crate::server::computer_conn::stream(
        hub.clone(),
        node.to_string(),
        lines,
        tx,
        writer,
    ));
    while let Ok((send, recv)) = conn.accept_bi().await {
        let (tx, rx) = crate::pty::out_channel();
        let writer = tokio::spawn(protocol::write_lines(rx, send));
        streams.spawn(crate::server::computer_conn::stream(
            hub.clone(),
            node.to_string(),
            BufReader::new(recv),
            tx,
            writer,
        ));
    }
    while streams.join_next().await.is_some() {}
    hub.mobile.untrack(node, conn);
    conn.close(0u32.into(), b"bye");
}
