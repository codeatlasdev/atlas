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
    /// Too many wrong tries: the record goes back and the person here is told.
    fn end_pairing(&self, ended: Option<super::PairCode>) {
        let Some(code) = ended else { return };
        let kind = if code.own { "computer" } else { "pair" };
        self.codes.retract(code.short);
        if let Some(hub) = self.hub.get().and_then(std::sync::Weak::upgrade) {
            hub.broadcast(
                json!({"ev": "pairing_ended", "kind": kind, "reason": "tries"}).to_string(),
            );
        }
    }

    pub(super) fn redeem(&self, node: &str, code: &str, own: bool) -> Result<(), String> {
        let mut g = self.pair.lock();
        let Some(p) = g.as_mut() else {
            return Err("no pairing in progress".into());
        };
        let now = std::time::Instant::now();
        let short_alive = p.short.as_ref().is_some_and(|s| s.end >= now);
        if p.expires < now && (!short_alive || p.code == code) {
            if !short_alive {
                self.codes.retract(g.take().and_then(|p| p.short));
            }
            return Err("code expired".into());
        }
        if p.wrong.blocked(node) {
            return Err("bad code".into());
        }
        let right = (p.expires >= now && p.code == code)
            || p.short.as_ref().is_some_and(|s| {
                s.end >= now && short_code::normalize(code).as_deref() == Some(s.code.as_str())
            });
        if !right || p.own != own {
            if p.wrong.count(node) {
                let ended = g.take();
                drop(g);
                self.end_pairing(ended);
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
            name: plain(name, 64),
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

/// A published code: what it takes to take its record back.
pub(crate) struct Short {
    pub(super) code: String,
    /// The hour its keys were derived for.
    hour: u64,
    pub(super) end: std::time::Instant,
}

/// Wrong invite codes one node may try in [`TRIES_WINDOW`], and all nodes together (a node key costs nothing).
const NODE_TRIES: u32 = 10;
const ALL_TRIES: u32 = 60;
const TRIES_WINDOW: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Invitations {
    /// Code to (invite id, its token, the code).
    by_code: std::collections::HashMap<String, (String, String, Short)>,
    /// Wrong codes: (how many, since when), by connecting node and in all.
    wrong: std::collections::HashMap<String, (u32, std::time::Instant)>,
    all_wrong: Option<(u32, std::time::Instant)>,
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
    pub(crate) fn retract(&self, short: Option<Short>) {
        let Some(Short { code, hour, .. }) = short else {
            return;
        };
        let at = self.rendezvous();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                if let Ok(keys) = short_code::derived(code, hour).await {
                    // Failing leaves a record that dies by its own date.
                    let _ = at.publish(&keys, None).await;
                }
            });
        }
    }
}

impl Mobile {
    /// A new code with its record published; `None` when there is nowhere to publish it (no relays, no internet).
    async fn publish_code(&self, kind: &str) -> Option<Short> {
        let at = self.codes.rendezvous();
        if !at.on() {
            return None;
        }
        let code = short_code::generate().ok()?;
        let hour = short_code::hour_of(short_code::now_s());
        let keys = short_code::derived(code.clone(), hour).await.ok()?;
        let found = Found::of(&self.reach(), kind);
        at.publish(&keys, Some(&found)).await.ok()?;
        let end = std::time::Instant::now() + short_code::TTL;
        Some(Short { code, hour, end })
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
        let Some(short) = self.publish_code(kind).await else {
            return;
        };
        let mut g = self.pair.lock();
        // The code may have been replaced while the record was made.
        let Some(p) = g.as_mut().filter(|p| start["code"] == p.code.as_str()) else {
            // The record is out already: it goes back.
            self.codes.retract(Some(short));
            return;
        };
        start["short_code"] = short_code::shown(&short.code).into();
        start["short_expires_in_s"] = short_code::TTL.as_secs().into();
        p.short = Some(short);
    }

    /// The same for the crew invite `id` whose secret is `token`; an earlier code of that invite dies.
    pub(crate) async fn add_invite_code(&self, reply: &mut Value, id: &str, token: &str) {
        let Some(short) = self.publish_code("invite").await else {
            return;
        };
        reply["short_code"] = short_code::shown(&short.code).into();
        reply["short_expires_in_s"] = short_code::TTL.as_secs().into();
        let old: Vec<_> = {
            let mut g = self.codes.invites.lock();
            let now = std::time::Instant::now();
            let old = g
                .by_code
                .extract_if(|_, v| v.0 == id || v.2.end < now)
                .map(|(_, v)| v.2)
                .collect();
            g.by_code.insert(
                short.code.clone(),
                (id.to_string(), token.to_string(), short),
            );
            old
        };
        old.into_iter().for_each(|o| self.codes.retract(Some(o)));
    }

    /// What `invite_preview` and `invite_redeem` of `node` were given: the invite's secret when it is the short code of
    /// one, else the words as they came. Too many wrong ones make `node`, or everybody, wait a minute; no invite and no
    /// code is cancelled by it.
    pub(crate) fn invite_secret(&self, node: &str, typed: &str) -> String {
        let Some(code) = short_code::normalize(typed) else {
            return typed.to_string();
        };
        let mut g = self.codes.invites.lock();
        let now = std::time::Instant::now();
        let who = node;
        g.wrong
            .retain(|_, (_, since)| since.elapsed() < TRIES_WINDOW);
        g.all_wrong = g
            .all_wrong
            .filter(|(_, since)| since.elapsed() < TRIES_WINDOW);
        if g.wrong.get(who).is_some_and(|(n, _)| *n >= NODE_TRIES)
            || g.all_wrong.is_some_and(|(n, _)| n >= ALL_TRIES)
        {
            return typed.to_string();
        }
        if let Some(v) = g.by_code.get(&code).filter(|v| v.2.end >= now) {
            return v.1.clone();
        }
        g.wrong.entry(who.to_string()).or_insert((0, now)).0 += 1;
        g.all_wrong.get_or_insert((0, now)).0 += 1;
        typed.to_string()
    }

    /// The invite was redeemed: its short code is spent.
    pub(crate) fn spend_invite_code(&self, typed: &str) {
        let Some(code) = short_code::normalize(typed) else {
            return;
        };
        let spent = self.codes.invites.lock().by_code.remove(&code);
        self.codes.retract(spent.map(|v| v.2));
    }
}

/// Text another computer chose, as it may be shown: no control characters (a terminal reads them as orders), none that
/// turn or hide text, and no more than `max` characters.
pub(crate) fn plain(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

/// The system another computer says it runs, when it is one Atlas knows; else empty.
pub(crate) fn system_name(os: &str) -> &'static str {
    ["macos", "linux", "windows"]
        .into_iter()
        .find(|k| *k == os)
        .unwrap_or_default()
}

/// The end of a node id: both screens of a pairing show it, so that a person can compare them.
pub(crate) fn tail(node: &str) -> &str {
    &node[node.len().saturating_sub(6)..]
}

/// Wrong tries of one pairing code. A node is refused from its fifth; the code ends at [`CODE_TRIES`] from all nodes
/// together, since a node key costs nothing and nobody may try without end. The person makes a new one.
#[derive(Default)]
pub(super) struct Tries {
    by_node: std::collections::HashMap<String, u32>,
    all: u32,
}

/// Wrong tries, from every node, that end a pairing code.
const CODE_TRIES: u32 = 20;

impl Tries {
    fn blocked(&self, node: &str) -> bool {
        self.by_node.get(node).is_some_and(|n| *n >= MAX_BAD_CODES)
    }

    /// Count a wrong try; true when the code is over.
    fn count(&mut self, node: &str) -> bool {
        *self.by_node.entry(node.to_string()).or_default() += 1;
        self.all += 1;
        self.all >= CODE_TRIES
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
    m.redeem(node, args["code"].as_str().unwrap_or_default(), true)?;
    // Whoever holds the code wrote these: only plain words reach the question.
    let name = plain(args["name"].as_str().unwrap_or("computer"), 64);
    let mut id = [0u8; 8];
    atlas_core::sys::random_bytes(&mut id).map_err(|e| format!("random: {e}"))?;
    let request = format!("{:016x}", u64::from_le_bytes(id));
    let (tx, rx) = tokio::sync::oneshot::channel();
    m.asking.lock().insert(request.clone(), tx);
    hub.broadcast(
        json!({"ev": "computer_request", "request": request, "name": name,
               "os": system_name(args["os"].as_str().unwrap_or_default()), "tail": tail(node)})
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

#[cfg(test)]
mod tries {
    use super::*;

    /// Regression: five wrong codes from anybody cancelled every invite's short code.
    #[test]
    fn a_node_that_guesses_waits_and_touches_nobody_elses_invite() {
        let tmp = tempfile::tempdir().unwrap();
        let m = Mobile::load(tmp.path(), false).unwrap();
        let short = Short {
            code: "K7QF2M9XTP".into(),
            hour: 0,
            end: std::time::Instant::now() + short_code::TTL,
        };
        m.codes
            .invites
            .lock()
            .by_code
            .insert(short.code.clone(), ("i-1".into(), "SECRET".into(), short));
        for _ in 0..11 {
            assert_eq!(m.invite_secret("guesser", "ABCDE-FGHJK"), "ABCDE-FGHJK");
        }
        assert_eq!(m.invite_secret("guesser", "K7QF2-M9XTP"), "K7QF2-M9XTP");
        assert_eq!(m.invite_secret("friend", "k7qf2 m9xtp"), "SECRET");
    }
}
