//! Atlas Mobile gateway: phones reach this hostd over iroh (QUIC dialed by public key,
//! direct when possible, n0 public relays otherwise; end-to-end encrypted either way).
//! No account: a phone is trusted once it presents a one-time pairing code shown by the
//! desktop, and from then on by its iroh key alone.
//!
//! Files under `<dir>/mobile/` (dir 0700, files 0600): `key` (this host's secret key),
//! `devices.json` (paired phones, scopes, revocation), `audit.log` (one JSON line per
//! non-read request from a phone).
//!
//! Wire: one bidirectional stream per connection carrying the same NDJSON as the unix
//! socket (`{"id","cmd","args"}` → `{"id","ok","data"|"error"}`, pushes have `ev`). An
//! unpaired phone may only send `{"id":1,"cmd":"pair","args":{"code","name"}}`.
//!
//! The endpoint binds only once a phone is paired or a pairing starts: a hostd nobody
//! pairs never touches the network. `ServeOpts::no_mobile_relay` (`ATLAS_MOBILE_RELAY=0`
//! for `atlas hostd`) turns relays and address lookup off (LAN, tests). `ServeOpts::mobile_loopback`
//! (`ATLAS_MOBILE_LOOPBACK=1`) binds loopback only: tests, so a Mac's firewall never asks about them.

mod addrs;
mod chats;
pub mod dial;
mod gateway;
mod link;
pub(crate) use link::computer_url;
pub use link::pair_url;
pub(crate) mod own;
mod sends;
mod session;
pub(crate) mod shell;
pub mod short_code;
// Unix like the daemon's other end-to-end tests: they spawn `sh` and `cat` in ptys.
#[cfg(all(test, unix))]
mod dial_tests;
#[cfg(all(test, unix))]
mod ended_tests;
#[cfg(all(test, unix))]
mod invite_tests;
#[cfg(all(test, unix))]
mod one_agent_tests;
#[cfg(all(test, unix))]
mod push_tests;
#[cfg(all(test, unix))]
mod reconnect_tests;
#[cfg(all(test, unix))]
pub(crate) mod tests;
#[cfg(all(test, unix))]
mod update_tests;

pub(crate) use gateway::{loopback_only, start};
pub(crate) use own::{plain, system_name, tail};
pub(crate) use session::at_once;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iroh::endpoint::Connection;
use iroh::{Endpoint, SecretKey};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::paths;
use crate::protocol::HostCmd;
use crate::server::Hub;

pub const ALPN: &[u8] = b"atlas-mobile/1";
const CODE_TTL: Duration = Duration::from_secs(120);
const MAX_BAD_CODES: u32 = 5;

/// What a paired phone may do. Every mobile request needs exactly one.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Projects, services, logs, agent state, terminal list.
    Read,
    /// Restart/start/stop services, run actions, send a prompt to an idle agent.
    Act,
    /// Answer agent permission prompts.
    Approve,
    /// Watch a terminal.
    TermRead,
    /// Type into a terminal.
    TermWrite,
}

/// How much of `audit.log` (its end) the Settings list and activity read.
const AUDIT_TAIL: u64 = 512 * 1024;
const MAX_ACTIVITY: usize = 200;

pub const ALL_SCOPES: [Scope; 5] = [
    Scope::Read,
    Scope::Act,
    Scope::Approve,
    Scope::TermRead,
    Scope::TermWrite,
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Device {
    pub node_id: String,
    pub name: String,
    pub paired_at: u64,
    pub scopes: Vec<Scope>,
    #[serde(default)]
    pub revoked: bool,
    /// When the phone last connected or disconnected (unix seconds); absent until it first connects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<u64>,
    /// The member of a crew server this device belongs to (`crew::members`, #1254). Absent: the owner's, as every device
    /// paired before members existed. It stays on a revoked device, so what the device did is still named in the audit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// What the device is when it is not a phone: `desktop` (an Atlas Desktop paired over iroh, `dial`). Absent for a
    /// phone, so an existing `devices.json` and a phone's record are exactly what they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// The kinds of device a `pair` request may name (`Device::kind`); anything else is a phone.
pub const DEVICE_KINDS: [&str; 1] = ["desktop"];

/// The kind of another computer of this person: everything the local socket may do. Never named by a request: it comes
/// from a code a person made for it ([`Mobile::pair_start_own`]) or from [`Mobile::enroll_own`].
pub const OWN: &str = "own";

/// `device.forbidden` (`args: {scope}`): the device's scopes do not include the one the request needs. `error` is
/// `forbidden: <scope>`, as it always was.
pub const FORBIDDEN: &str = "device.forbidden";

/// The refusal of a request that needs `scope` from a device that does not hold it.
pub fn forbidden(scope: Scope) -> atlas_core::progress::Coded {
    let name = serde_json::to_value(scope)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    atlas_core::progress::Coded::new(
        FORBIDDEN,
        json!({"scope": name}),
        format!("forbidden: {name}"),
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Invite {
    pub url: String,
    pub name: String,
    pub created_at: u64,
}

struct PairCode {
    /// The short code that stands for this one, with its own end, once its record is published.
    short: Option<own::Short>,
    /// Grants [`OWN`].
    own: bool,
    code: String,
    expires: std::time::Instant,
    wrong: own::Tries,
}

pub struct Mobile {
    dir: PathBuf,
    key: SecretKey,
    devices: Mutex<Vec<Device>>,
    pair: Mutex<Option<PairCode>>,
    /// Live connections per phone, closed on revoke.
    live: Mutex<HashMap<String, Vec<Connection>>>,
    endpoint: Mutex<Option<Endpoint>>,
    /// The computers that typed a code and wait for the person here to say yes (`own::pair`), by request id.
    asking: Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>,
    /// Where short codes are looked up, and the ones that stand for an invite.
    pub(crate) codes: own::Codes,
    /// Serializes binding, so two pairing requests bind one endpoint.
    binding: tokio::sync::Mutex<()>,
    /// Use n0's public relays (off: direct addresses only, for tests and local runs).
    relay: bool,
    /// Bind loopback only (tests): the default listens on every interface, which makes the macOS
    /// firewall ask "accept incoming network connections?" for each new test binary.
    loopback: bool,
    /// The daemon, for the sessions the endpoint accepts (set once it exists).
    hub: std::sync::OnceLock<std::sync::Weak<Hub>>,
    /// Pending mobile invites (url, name, created_at); pruned on expiry.
    invites: Mutex<Vec<Invite>>,
    /// Writes `audit.log` (what a phone commanded) through the audit writer: numbered, hash-chained and bounded like
    /// the crew logs (R14).
    audit_log: std::sync::OnceLock<Arc<crate::crew::audit::Audit>>,
    /// The phone sends already typed, by `command_id`.
    sends: Arc<sends::Sends>,
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn mobile_dir(dir: &Path) -> PathBuf {
    dir.join("mobile")
}

/// This host's iroh identity, created on first use.
pub fn load_or_create_key(dir: &Path) -> std::io::Result<SecretKey> {
    let d = mobile_dir(dir);
    std::fs::create_dir_all(&d)?;
    // Windows: the folder keeps the per-user ACL of `~/.atlas` (the profile is private).
    #[cfg(unix)]
    std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let p = d.join("key");
    match std::fs::read(&p) {
        // A key that is there but unreadable is an error, never a silent new identity:
        // every paired phone dials this node id.
        Ok(b) => {
            let bytes = <[u8; 32]>::try_from(b.as_slice()).map_err(|_| {
                std::io::Error::other(format!(
                    "{}: not a 32-byte key; remove it to re-pair every phone",
                    p.display()
                ))
            })?;
            return Ok(SecretKey::from_bytes(&bytes));
        }
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        Err(_) => {}
    }
    let mut bytes = [0u8; 32];
    atlas_core::sys::random_bytes(&mut bytes)?;
    paths::write_private(&p, &bytes)?;
    Ok(SecretKey::from_bytes(&bytes))
}

impl Mobile {
    pub fn load(dir: &Path, relay: bool) -> std::io::Result<Self> {
        let key = load_or_create_key(dir)?;
        let devices = std::fs::read_to_string(mobile_dir(dir).join("devices.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let invites = std::fs::read_to_string(mobile_dir(dir).join("invites.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Ok(Self {
            dir: dir.to_path_buf(),
            key,
            devices: Mutex::new(devices),
            pair: Mutex::new(None),
            asking: Default::default(),
            codes: own::Codes::new(short_code::Rendezvous::from_env(relay)),
            live: Mutex::new(HashMap::new()),
            endpoint: Mutex::new(None),
            binding: tokio::sync::Mutex::new(()),
            relay,
            loopback: false,
            hub: std::sync::OnceLock::new(),
            invites: Mutex::new(invites),
            audit_log: std::sync::OnceLock::new(),
            sends: Arc::new(sends::Sends::load(mobile_dir(dir).join("sends.json"))),
        })
    }

    /// The phone link of a hostd that could not load it (`crate::care`): no paired phone, a key nobody knows, nothing
    /// written. It is never started.
    pub(crate) fn off(dir: &Path) -> std::io::Result<Self> {
        let mut bytes = [0u8; 32];
        atlas_core::sys::random_bytes(&mut bytes)?;
        Ok(Self {
            dir: dir.to_path_buf(),
            key: SecretKey::from_bytes(&bytes),
            devices: Default::default(),
            pair: Mutex::new(None),
            asking: Default::default(),
            codes: Default::default(),
            live: Default::default(),
            endpoint: Mutex::new(None),
            binding: Default::default(),
            relay: false,
            loopback: true,
            hub: Default::default(),
            invites: Default::default(),
            audit_log: Default::default(),
            sends: Arc::new(sends::Sends::load(mobile_dir(dir).join("sends.json"))),
        })
    }

    /// Bind loopback only (see [`loopback_only`]).
    pub fn loopback_only(mut self, on: bool) -> Self {
        self.loopback = on;
        self
    }

    /// Not the stand-in of a phone link that could not load ([`Self::off`]).
    pub(crate) fn usable(&self) -> bool {
        mobile_dir(&self.dir)
            .join("key")
            .metadata()
            .is_ok_and(|m| m.len() == 32)
    }

    pub fn node_id(&self) -> String {
        self.key.public().to_string()
    }

    fn save(&self, devices: &[Device]) -> Result<(), String> {
        let text = serde_json::to_string_pretty(devices).map_err(|e| e.to_string())?;
        let file = mobile_dir(&self.dir).join("devices.json");
        // The good copy `crate::care::state` falls back to follows every save: an older one would let a removed
        // phone back in.
        paths::write_private(&file.with_extension("json.good"), text.as_bytes())
            .and_then(|()| paths::write_private(&file, text.as_bytes()))
            .map_err(|e| e.to_string())
    }

    /// A paired, non-revoked phone.
    pub fn device(&self, node_id: &str) -> Option<Device> {
        self.devices
            .lock()
            .iter()
            .find(|d| d.node_id == node_id && !d.revoked)
            .cloned()
    }

    /// New one-time code (replaces any previous one, and with it the pending invites made for that one:
    /// their link would fail with "bad code").
    /// Fails rather than hand out a guessable code when the system has no randomness.
    pub fn pair_start(&self) -> Result<Value, String> {
        self.new_code(false)
    }

    fn new_code(&self, own: bool) -> Result<Value, String> {
        let mut n = [0u8; 4];
        atlas_core::sys::random_bytes(&mut n).map_err(|e| format!("random: {e}"))?;
        let code = format!("{:06}", u32::from_le_bytes(n) % 1_000_000);
        let ttl = if own { short_code::TTL } else { CODE_TTL };
        let replaced = self.pair.lock().replace(PairCode {
            short: None,
            own,
            code: code.clone(),
            expires: std::time::Instant::now() + ttl,
            wrong: Default::default(),
        });
        {
            let mut invites = self.invites.lock();
            if !invites.is_empty() {
                invites.clear();
                self.save_invites(&invites);
            }
        }
        let mut reach = self.reach();
        reach["code"] = json!(code);
        reach["expires_in_s"] = json!(ttl.as_secs());
        self.codes.retract(replaced.and_then(|p| p.short));
        Ok(reach)
    }

    /// Where a device finds this host: `{node_id, addrs, relay_url, hostname}`. What a pairing link and an invite link
    /// carry; the addresses are the endpoint's as of now (empty until it is bound).
    pub fn reach(&self) -> Value {
        let addr = self.endpoint.lock().as_ref().map(|e| e.addr());
        // A loopback-only gateway is reached on this machine alone: any other address the endpoint
        // learns would replace the loopback ones in `publishable` and leave nothing that answers.
        let direct: Vec<std::net::SocketAddr> = addr
            .iter()
            .flat_map(|a| a.ip_addrs().copied())
            .filter(|a| !self.loopback || a.ip().is_loopback())
            .collect();
        let published: Vec<String> = addrs::publishable(&direct, &addrs::local_interfaces())
            .iter()
            .map(|a| a.to_string())
            .collect();
        let relay = addr
            .as_ref()
            .and_then(|a| a.relay_urls().next().map(|u| u.to_string()));
        json!({
            "node_id": self.node_id(),
            "addrs": published,
            "relay_url": relay,
            "hostname": crate::server::hostname(),
        })
    }

    /// Check a code from an unpaired phone or desktop; on success it is paired with every scope.
    pub fn pair(
        &self,
        node_id: &str,
        code: &str,
        name: &str,
        kind: Option<&str>,
    ) -> Result<Device, String> {
        self.redeem(node_id, code, false)?;
        self.enroll(node_id, name, kind, None, ALL_SCOPES.to_vec())
    }

    /// Withdraw the code made for a computer, and say no to whoever typed it and waits.
    pub(crate) fn cancel_share(&self) {
        let mut g = self.pair.lock();
        if g.as_ref().is_some_and(|p| p.own) {
            self.codes.retract(g.take().and_then(|p| p.short));
        }
        drop(g);
        self.asking.lock().clear();
    }

    /// The person's answer to a computer that typed the code. False: nobody is waiting under `request`.
    pub(crate) fn answer_pairing(&self, request: &str, allow: bool) -> bool {
        self.asking
            .lock()
            .remove(request)
            .is_some_and(|tx| tx.send(allow).is_ok())
    }

    /// Trust `node_id` from now on: a device with `scopes`, the member's when `member` is named. Trusted only once it is on
    /// disk: a phone told "failed" must not be paired. A device already on record for this key is replaced (a revoked one
    /// paired again is a new device).
    pub(crate) fn enroll(
        &self,
        node_id: &str,
        name: &str,
        kind: Option<&str>,
        member: Option<String>,
        scopes: Vec<Scope>,
    ) -> Result<Device, String> {
        let mut dev = Self::record(node_id, name, member, scopes);
        dev.kind = kind
            .filter(|k| DEVICE_KINDS.contains(k))
            .map(str::to_string);
        self.put(dev)
    }

    pub fn devices(&self) -> Vec<Device> {
        self.devices.lock().clone()
    }

    /// Phones that may still connect (not revoked): what keeps an otherwise idle daemon up.
    pub fn paired_count(&self) -> usize {
        self.devices.lock().iter().filter(|d| !d.revoked).count()
    }

    fn cut(&self, node_id: &str) {
        for c in self.live.lock().remove(node_id).unwrap_or_default() {
            c.close(dial::REVOKED.into(), b"revoked");
        }
    }

    /// Close the connections of a device that is still trusted: it dials again and reads everything anew.
    pub(crate) fn redial(&self, node_id: &str) {
        for c in self.live.lock().remove(node_id).unwrap_or_default() {
            c.close(0u32.into(), b"changed");
        }
    }

    /// Takes effect at once, even when saving fails (the error is still returned): taking
    /// trust away must never wait on the disk.
    pub fn revoke(&self, node_id: &str) -> Result<(), String> {
        let saved = {
            let mut all = self.devices.lock();
            let d = all
                .iter_mut()
                .find(|d| d.node_id == node_id)
                .ok_or("unknown device")?;
            d.revoked = true;
            self.save(&all)
        };
        self.cut(node_id);
        saved
    }

    /// What the device `node_id` is when it is not a phone (`Device::kind`: `desktop`).
    pub fn kind_of(&self, node_id: &str) -> Option<String> {
        self.devices
            .lock()
            .iter()
            .find(|d| d.node_id == node_id)
            .and_then(|d| d.kind.clone())
    }

    /// The member `node_id` belongs to, revoked or not; `None` for the owner's own devices and for a node never paired.
    pub fn member_of(&self, node_id: &str) -> Option<String> {
        self.devices
            .lock()
            .iter()
            .find(|d| d.node_id == node_id)
            .and_then(|d| d.member.clone())
    }

    /// Give the paired device `node_id` to `member` (`None`: the owner) with exactly `scopes`. Applies at once and reports a
    /// failed save, like [`set_scopes`](Self::set_scopes): a request of the device is decided by what is in memory.
    pub fn assign(
        &self,
        node_id: &str,
        member: Option<String>,
        scopes: Vec<Scope>,
    ) -> Result<(), String> {
        let (saved, was_own) = {
            let mut all = self.devices.lock();
            let d = all
                .iter_mut()
                .find(|d| d.node_id == node_id && !d.revoked)
                .ok_or("unknown device")?;
            // A member's device is never one of the owner's computers.
            let was_own = member.is_some() && d.kind.as_deref() == Some(OWN);
            if was_own {
                d.kind = None;
            }
            d.member = member;
            d.scopes = scopes;
            (self.save(&all), was_own)
        };
        if was_own {
            self.cut(node_id);
        }
        saved
    }

    /// Like [`revoke`](Self::revoke), applies at once and reports a failed save. Choosing scopes for a computer makes
    /// it a device that has those scopes and no more: its open connections are cut.
    pub fn set_scopes(&self, node_id: &str, scopes: Vec<Scope>) -> Result<(), String> {
        let (saved, was_own) = {
            let mut all = self.devices.lock();
            let d = all
                .iter_mut()
                .find(|d| d.node_id == node_id)
                .ok_or("unknown device")?;
            let was_own = d.kind.as_deref() == Some(OWN);
            if was_own {
                d.kind = None;
            }
            d.scopes = scopes;
            (self.save(&all), was_own)
        };
        if was_own {
            self.cut(node_id);
        }
        saved
    }

    /// Append one line to `audit.log`. What a person typed or sent is logged as its size only, at any depth
    /// (a relayed `crew_call` carries the real command's arguments inside `args`): `pty_write` data, a
    /// prompt, a commit message, a PR title or body, and `value`, which is a secret the phone provided.
    pub fn audit(&self, node_id: &str, cmd: &str, args: &Value) {
        let mut args = args.clone();
        redact(&mut args);
        self.audit_log
            .get_or_init(|| Arc::new(crate::crew::audit::Audit::new(&self.dir)))
            .record_phone(node_id, cmd, args);
    }

    /// Write the phone log through the crew's own `Audit` (one lock for the log, so a reader and a rotation never race).
    pub(crate) fn share_audit(&self, audit: Arc<crate::crew::audit::Audit>) {
        let _ = self.audit_log.set(audit);
    }

    /// Rename a phone (the name it sent when pairing is the same for every Atlas Mobile).
    pub fn rename(&self, node_id: &str, name: &str) -> Result<(), String> {
        let name: String = name.trim().chars().take(64).collect();
        if name.is_empty() {
            return Err("name is empty".into());
        }
        let mut all = self.devices.lock();
        let d = all
            .iter_mut()
            .find(|d| d.node_id == node_id && !d.revoked)
            .ok_or("unknown device")?;
        d.name = name;
        self.save(&all)
    }

    fn save_invites(&self, invites: &[Invite]) {
        if let Ok(text) = serde_json::to_string_pretty(invites) {
            let _ =
                paths::write_private(&mobile_dir(&self.dir).join("invites.json"), text.as_bytes());
        }
    }

    /// Desktop-only: store a pending invite and push it to connected phones.
    pub(crate) fn mobile_invite(&self, url: String, name: String, hub: &crate::server::Hub) {
        let now = now_s();
        let ttl = CODE_TTL.as_secs();
        let mut invites = self.invites.lock();
        invites.retain(|i| now.saturating_sub(i.created_at) < ttl);
        invites.push(Invite {
            url: url.clone(),
            name: name.clone(),
            created_at: now,
        });
        self.save_invites(&invites);
        drop(invites);
        hub.broadcast(json!({"ev": "computer_invite", "url": url, "name": name}).to_string());
    }

    /// Phone-facing: return non-expired pending invites (pruning as a side-effect).
    pub fn mobile_invites(&self) -> Vec<Invite> {
        let now = now_s();
        let ttl = CODE_TTL.as_secs();
        let mut invites = self.invites.lock();
        invites.retain(|i| now.saturating_sub(i.created_at) < ttl);
        let out = invites.clone();
        self.save_invites(&invites);
        out
    }

    /// Phone-facing: remove a specific invite by url.
    pub fn mobile_invite_dismiss(&self, url: &str) {
        let mut invites = self.invites.lock();
        invites.retain(|i| i.url != url);
        self.save_invites(&invites);
    }
}

/// Replace what a person typed or sent, at any depth, with its size: `data` is base64 (bytes), the rest chars.
fn redact(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                match (k.as_str(), &*x) {
                    ("data", Value::String(d)) => *x = json!(format!("<{} bytes base64>", d.len())),
                    (
                        "text" | "message" | "title" | "body" | "value" | "instructions" | "task"
                        | "question",
                        Value::String(t),
                    ) => {
                        *x = json!(format!("<{} chars>", t.chars().count()));
                    }
                    _ => redact(x),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(redact),
        _ => {}
    }
}

/// The scope a push needs to reach a phone; `None` = never sent to one (the desktop's
/// editor and file watching).
///
/// Crew-server events are delegated to [`crate::crew::events::crew_event_scope`], which is an
/// exhaustive match on [`crate::crew::events::CrewEvent`]: a new crew event variant without a
/// scope decision fails to compile.
pub fn push_scope(ev: &str) -> Option<Scope> {
    // Crew-server events: exhaustive enum match so a missing arm is a compile error.
    if let Some(variant) = crate::crew::events::CrewEvent::from_name(ev) {
        return crate::crew::events::crew_event_scope(variant);
    }
    Some(match ev {
        "pty_output" | "pty_replay" | "pty_title" | "pty_activity" | "pty_exit" | "pty_dropped"
        | "pty_input" => Scope::TermRead,
        // The prompt carries the tool input (a shell command, a file path).
        "agent_approval" | "agent_approval_done" => Scope::Approve,
        "agent_status" | "agent_session" => Scope::Read,
        // The thread of a chat. What an approval would run is left out for a phone without `approve` (`chats`).
        "chat_run" | "chat_text" | "chat_peek" | "chat_aside" => Scope::Read,
        "atlas_update" | "folders_changed" | "channel_changed" => Scope::Read,
        // Says only that something changed: a crew that was off is back, so read again.
        "hostd_health" => Scope::Read,
        "computer_invite" => Scope::Read,
        _ => return None,
    })
}

/// [`push_scope`] of a whole push line. A `crew_event` (a crew server's push relayed by
/// `crate::crew`) needs what the event inside it needs, and never a terminal's.
pub fn line_scope(line: &str) -> Option<Scope> {
    #[derive(serde::Deserialize)]
    struct Ev<'a> {
        #[serde(borrow)]
        ev: std::borrow::Cow<'a, str>,
        // Only a `crew_event` wraps a push in it; `crew_run` has an `event` of its own (a typed run event).
        #[serde(default)]
        event: Option<Inner>,
    }
    #[derive(serde::Deserialize)]
    struct Inner {
        #[serde(default)]
        ev: String,
    }
    let e = serde_json::from_str::<Ev>(line).ok()?;
    if e.ev != "crew_event" {
        return push_scope(&e.ev);
    }
    match push_scope(&e.event?.ev)? {
        Scope::TermRead | Scope::TermWrite => None,
        s => Some(s),
    }
}

/// Whether a mode named on the wire is Bypass.
fn is_bypass(mode: Option<&str>) -> bool {
    mode.is_some_and(|m| crate::crew::store::Mode::parse(m) == Ok(crate::crew::store::Mode::Bypass))
}

/// [`required_scope`] for a request this hostd answers itself. A phone sends the settings it shows with every save: one that is
/// already so is not a change, and needs what the rest of the save needs.
pub(crate) fn scope_here(hub: &Hub, cmd: &HostCmd) -> Result<Scope, &'static str> {
    let scope = required_scope(cmd)?;
    if let HostCmd::Chat(chat) = cmd {
        return Ok(chats::scope_here(hub, chat, scope));
    }
    if let HostCmd::CrewSettingsSet {
        default_approval,
        allow_bypass,
        ..
    } = cmd
        && scope == Scope::Approve
    {
        let now = hub.crew.store.load_crew_settings();
        let allows = *allow_bypass == Some(true) && !now.allow_bypass;
        let starts = is_bypass(default_approval.as_deref())
            && now.default_approval != crate::crew::store::Mode::Bypass;
        if !allows && !starts {
            return Ok(Scope::Act);
        }
    }
    Ok(scope)
}

/// The scope a mobile request needs; `Err` = never available from a phone.
pub fn required_scope(cmd: &HostCmd) -> Result<Scope, &'static str> {
    use HostCmd as C;
    Ok(match cmd {
        C::PtyList {}
        | C::RunningList {}
        | C::PtyInfo { .. }
        | C::AgentStatusAll {}
        | C::AgentIntegrations {}
        | C::AgentTree { .. }
        | C::AgentHistory { .. }
        | C::AgentsOverview { .. } => Scope::Read,
        C::Chat(chat) => chats::scope(chat)?,
        C::Folder(crate::folders::Cmd::ProjectFolderList { .. }) => Scope::Read,
        C::Folder(_) => Scope::Act,
        C::Channel(
            crate::channels::Cmd::ChannelList { .. } | crate::channels::Cmd::ChannelGet { .. },
        ) => Scope::Read,
        C::Channel(_) => Scope::Act,
        // As `chat_file_put`.
        C::PaneFilePut { .. } => Scope::Act,
        C::ProjectList {} | C::ProjectDetail { .. } | C::ProjectLogs { .. } | C::Info {} => {
            Scope::Read
        }
        C::WorktreeList { .. } => Scope::Read,
        C::AtlasUpdateCheck {} => Scope::Read,
        // Replaces the binary on the computer and restarts the terminal host: a change, not a read.
        C::AtlasUpdate {} => Scope::Act,
        C::ProjectService { .. }
        | C::ProjectAction { .. }
        | C::AgentSend { .. }
        | C::AgentInterrupt { .. }
        | C::AgentLaunch { .. }
        // A new shell is a process on the computer: `act`, and typing into it still needs `term_write`
        // (and the phone's Face ID gate). It takes registry ids, never a path (`pty_create` stays refused).
        | C::PtyOpen { .. }
        | C::WorktreeCreate { .. }
        | C::WorktreeRemove { .. } => Scope::Act,
        C::GitStatus { .. } | C::GitDiff { .. } => Scope::Read,
        C::GitStage { .. }
        | C::GitUnstage { .. }
        | C::GitCommit { .. }
        | C::GitCommitMessage { .. }
        | C::GitPush { .. }
        | C::GitPrCreate { .. } => Scope::Act,
        // Answering by voice is answering: the same grant, and hostd still refuses what needs a tap.
        C::AgentApprove { .. } | C::AgentApproveVoice { .. } | C::AgentApprovalInput { .. } => {
            Scope::Approve
        }
        // pty_read returns the scrollback text: reading a terminal, not listing it.
        C::PtyAttach { .. }
        | C::PtyDetach { .. }
        | C::PtyRead { .. }
        // The command lines of what runs in it.
        | C::PtyRunning { .. } => Scope::TermRead,
        // Bringing a lost terminal back starts a shell, and resuming types into it.
        C::PtyWrite { .. } | C::PtySignal { .. } | C::PtyReturn { .. } | C::PtyResume { .. } => {
            Scope::TermWrite
        }
        C::PtyResumeWith { .. } => return Err("only a program inside the terminal registers it"),
        C::CrewmateList {}
        | C::CrewmateTasks { .. }
        // The attention list names a held call by request id and tool, never what it is for; the run events of a task
        // are what `crewmate_task` carries, and `push_wants` only chooses which pushes this connection gets (#696).
        | C::CrewAttention {}
        | C::CrewPrsReady {}
        | C::CrewRunSince { .. }
        | C::CrewTextSince { .. }
        | C::CrewSync { .. }
        // Where a crewmate's AG-UI agent is, and how its last run went; never the credential.
        | C::CrewAguiEngineGet { .. }
        // The endpoint's address and its tokens by name and prefix: never a secret or a hash.
        | C::CrewAguiGet {}
        | C::PushWants { .. }
        | C::CrewmateMemory { .. }
        // The bytes of an image sent with a task: reading what the thread shows.
        | C::CrewmateAttachment { .. } => Scope::Read,
        // Uploading the pieces of an image only ever feeds the `crewmate_task` that names it.
        C::CrewmateTask { .. }
        | C::CrewSend { .. }
        | C::CrewmateAttachmentPut { .. }
        | C::CrewmateCancel { .. }
        | C::CrewAttentionDismiss { .. }
        | C::CrewTaskUnblock { .. }
        | C::CrewmateNotifyAgain { .. } => Scope::Act,
        // Switching the permission mode is what answering a prompt amounts to (a phone that may allow a call may
        // allow the next ones): it needs the same grant. The phone's own connection names it in the audit.
        C::CrewmateSetApproval { .. } => Scope::Approve,
        // Organization memory (#699): the records are what crewmates are told, so changing them is `act`; reading them
        // (their text, who wrote them, the policy) is `read`, like a crewmate's own memory.
        C::KnowledgeList { .. } => Scope::Read,
        C::KnowledgeAdd { .. }
        | C::KnowledgeUpdate { .. }
        | C::KnowledgeDecide { .. }
        | C::KnowledgePolicySet { .. } => Scope::Act,
        // Groups carry the rules their members work under (#805 to #807): changing them is `act`, reading them `read`.
        C::GroupList {}
        | C::GroupInstructions { .. }
        | C::GroupSecrets { .. }
        | C::CrewmateSecrets { .. } => Scope::Read,
        // Revoking is the safe direction, from a pocket when a repository leaks; restoring and moving a secret to the
        // environment are the owner's, at the computer.
        C::CrewSecretRevoke { .. } => Scope::Act,
        C::CrewSecretRestore { .. } | C::CrewSecretModeSet { .. } => {
            return Err("not available on mobile");
        }
        // The phone may tighten, never loosen: a secret moved into every member's environment, or one an agent may print,
        // is the owner's choice at the computer.
        C::GroupSecretSet {
            mode, allow_print, ..
        } => {
            if mode.as_deref() == Some("env") || *allow_print == Some(true) {
                return Err("not available on mobile");
            }
            Scope::Act
        }
        C::GroupCreate { .. }
        | C::GroupUpdate { .. }
        | C::GroupDelete { .. }
        | C::GroupPause { .. }
        | C::GroupResume { .. }
        | C::CrewmateSetGroup { .. }
        | C::CrewmateSetFirstMate { .. }
        // A group secret is typed on the phone after Face ID like the secret a card asks for; its value never
        // leaves the request (the phone's audit keeps its length, hostd's keeps the name).
        | C::GroupInstructionsSet { .. }
        | C::GroupSecretDelete { .. }
        | C::CrewmateLimitsSet { .. }
        | C::CrewResourcesSet { .. }
        // Teams and a crewmate's place (#698): the same grant as the groups they live in.
        | C::TeamCreate { .. }
        | C::TeamUpdate { .. }
        | C::TeamDelete { .. }
        | C::CrewmateOrgSet { .. } => Scope::Act,
        // A policy write: the owner's, from the computer.
        C::CrewmateOrgAllowDelegation { .. } => return Err("not available on mobile"),
        // Bypass is what answering a prompt amounts to and more: whatever sets it needs `approve`, not only `act`.
        C::GroupDefaultsSet { defaults, .. } => {
            if defaults.mode == Some(crate::crew::store::Mode::Bypass) {
                Scope::Approve
            } else {
                Scope::Act
            }
        }
        C::CrewmateCreate { approval, mode, .. } => {
            if is_bypass(mode.as_deref().or(approval.as_deref())) {
                Scope::Approve
            } else {
                Scope::Act
            }
        }
        C::CrewmateUpdate { approval, .. } => {
            if is_bypass(approval.as_deref()) {
                Scope::Approve
            } else {
                Scope::Act
            }
        }
        C::CrewmateDelete { .. }
        | C::CrewmatePause { .. }
        | C::CrewmateResume { .. }
        | C::CrewmateArchive { .. }
        | C::CrewmateMemorySet { .. }
        | C::CrewmateMemoryArchive { .. }
        | C::CrewmateRoutineSet { .. } => Scope::Act,
        C::PushRegister { .. } | C::PushUnregister { .. } => Scope::Read,
        C::CrewTelegramSet { .. } | C::CrewTelegramLink { .. } | C::CrewTelegramStatus {} => {
            return Err("not available on mobile");
        }
        // The phone recognises speech on the phone and never sends audio to hostd; it only reads whether voice is on
        // and the replacement table. Switching voice is the owner's, from the desktop.
        C::CrewVoiceStatus {} => Scope::Read,
        C::CrewVoiceSet { .. } | C::CrewmateVoicePut { .. } | C::CrewmateTranscribe { .. } => {
            return Err("not available on mobile");
        }
        // What the shared toolchain holds and lacks is read on a phone; installing it is the owner's, from a computer
        // (`atlas crew toolchain sync`, which also records it).
        C::CrewToolchainStatus {} => Scope::Read,
        C::CrewToolchainRecord { .. } => return Err("not available on mobile"),
        C::CrewmateTriggersSet { .. } | C::CrewmateTriggerRun { .. } => Scope::Act,
        C::CrewmatePrWatch { .. } => Scope::Act,
        // A merge is at least the answer to a held call (`default.pr-merge`).
        C::CrewPrsMerge { .. } => Scope::Approve,
        C::CrewmateAnswer { .. } => Scope::Act,
        C::CrewmateUsage { .. } | C::CrewmateAudit { .. } | C::CrewAudit { .. } => Scope::Read,
        // The chain, its signed heads and the server's public audit key: read-only, no value of any secret is in them.
        C::CrewAuditVerify { .. } | C::CrewAuditHead { .. } | C::CrewAuditKey {} => Scope::Read,
        // Accepting a changed history writes one audit line saying who did: `act`, never `read`.
        C::CrewAuditAccept { .. } => Scope::Act,
        C::EngineLimits {} => Scope::Read,
        C::CrewmateSecretSet { .. } => return Err("not available on mobile"),
        C::MobileInvite { .. } => return Err("not available on mobile"),
        C::MobileInvites {} => Scope::Read,
        C::MobileInviteDismiss { .. } => Scope::Act,
        // The crew server's GitHub App is the owner's to set up: its key never leaves the server, and a phone
        // neither creates nor removes it (nor reads which repositories it reaches).
        C::CrewGithubAppManifest { .. }
        | C::CrewGithubAppConvert { .. }
        | C::CrewGithubAppStatus {}
        | C::CrewGithubAppRemove {} => return Err("not available on mobile"),
        C::CrewGithubStatus {} | C::CrewGithubLoginPoll {} => Scope::Read,
        C::CrewGithubLoginStart { .. } | C::CrewGithubLoginCancel {} | C::CrewGithubLogout {} => Scope::Act,
        C::CrewmateActionAnswer { .. }
        | C::CrewmateActionAnswerVoice { .. }
        | C::CrewGithubConnectResume {} => Scope::Act,
        // "Raise for today" is the card's answer without the card: the same grant a card answer needs. Setting the
        // limits is the owner's, on the computer (`crew_policy_set`).
        C::CrewmateBudgetRaise { .. } => Scope::Act,
        C::CrewPause {} | C::CrewResume {} => Scope::Act,
        C::CrewSettingsGet {} | C::CrewResourcesGet {} | C::CrewmateResources { .. } => Scope::Read,
        // Where a crewmate's prompts go is the owner's to choose, on the computer: a phone could send a task's text and
        // a thread's history to any address (#706).
        C::CrewAguiEngineSet { .. } | C::CrewAguiSet { .. } | C::CrewAguiTokenCreate { .. } => {
            return Err("not available on mobile");
        }
        // A phone that lost its owner's trust in a client can cut the client off: revoking only ever narrows.
        C::CrewAguiTokenRevoke { .. } => Scope::Act,
        // Rules are read on a phone and written on the owner's computer: a phone that could write policy could lift
        // what the owner put on a crewmate (#681).
        C::CrewPolicyGet { .. } => Scope::Read,
        // The result of a rehearsal and the list of recordings: nothing a `crewmate_audit` read does not show. Recording itself
        // is the owner's choice at their own computer.
        C::CrewDryRun { .. } | C::CrewReplays { .. } => Scope::Read,
        C::CrewmateRecordingSet { .. } => return Err("not available on mobile"),
        C::CrewPolicySet { .. } => return Err("not available on mobile"),
        // The registry of external MCP servers (#704): a phone reads it, and grants or revokes at one crewmate's scope.
        // A server definition names a command that runs as a crewmate with the owner's secrets, and a grant at the crew,
        // a project or a team reaches every crewmate under it: both are the owner's, on the computer.
        C::CapabilityList { .. } => Scope::Read,
        C::CrewmateCapabilitySet { .. } => Scope::Act,
        C::CapabilitySet { .. } | C::CapabilityServerSet { .. } | C::CapabilityServerDelete { .. } => {
            return Err("not available on mobile");
        }
        // Counts, names and URLs of what the crew did; no tool input, prompt or reply (#701). Changing where a digest goes
        // is the owner's, at the computer.
        C::CrewValue { .. } | C::CrewDigestGet {} | C::CrewDigestList { .. } => Scope::Read,
        C::CrewDigestSet { .. } => return Err("not available on mobile"),
        // The crew's default mode, and the switch that allows Bypass, are what answering a prompt amounts to.
        C::CrewSettingsSet {
            default_approval,
            allow_bypass,
            ..
        } => {
            if is_bypass(default_approval.as_deref()) || *allow_bypass == Some(true) {
                Scope::Approve
            } else {
                Scope::Act
            }
        }
        // Reading a status runs the engine's own status command; the sign-in terminal starts a login: Act (and
        // the phone's Face ID gate). Both are for the crew server itself: through a Mac's relay a terminal
        // cannot be attached (`CrewCall` below), so the phone pairs with the crew server for this.
        C::CrewEngineStatus { .. } | C::CrewPlanUsage { .. } => Scope::Read,
        C::CrewEngineLogin { .. } | C::CrewEngineAccountAdd { .. } | C::CrewEngineAccountRemove { .. } => Scope::Act,
        // A model call on the crew server's engine, spoken as the crewmate being recruited: it changes nothing, but it
        // spends the owner's subscription.
        C::CrewRecruitTurn { .. } => Scope::Act,
        C::CrewServers {} => Scope::Read,
        // The people of a crew server are read on the owner's phone and changed at the computer: a phone that could add a
        // member could hand out the reach it has (#1254). Leaving and giving back a device of one's own only narrow (#1314):
        // hostd checks the device is the caller's.
        // The one that gives a project a person, `member_project_set`, is refused with the rest that change who is in.
        C::MemberList {} | C::MemberLeave {} | C::MemberDeviceRevoke { .. } => Scope::Read,
        // Where a person has the chat open: it changes nothing but who sees whom.
        C::CrewPresenceSet { .. } | C::CrewPresence {} => Scope::Read,
        // What a person hears is theirs to read and set from their own phone, a viewer's included: it changes nothing but who is told.
        C::MemberPrefs {} | C::MemberPrefsSet { .. } => Scope::Read,
        // The owner's phone invites through its share sheet (#1313); `members` is still the owner's ability, so a member's
        // device with `act` is refused by the role, not by this scope.
        C::InviteCreate { .. } | C::InviteList {} | C::InviteRenew { .. } | C::InviteRevoke { .. } => {
            Scope::Act
        }
        // What the relayed command needs here. Terminals stay out: their output streams to the
        // relaying connection, not to one phone.
        C::CrewCall { cmd, args, .. } => {
            let inner = HostCmd::crew_inner(cmd, args).map_err(|_| "bad crew request")?;
            // A sign-in or a new shell is a terminal on the crew server: relayed, the phone could never attach to
            // it (a Mac's relay holds that connection). Pair the phone with the crew server itself.
            if matches!(
                inner,
                C::CrewCall { .. }
                    | C::CrewServers {}
                    | C::CrewEngineLogin { .. }
                    | C::PtyOpen { .. }
                    // Announced and audited by who asked: through the relay that is the Mac, so a phone
                    // updates a crew server from its own pairing with it.
                    | C::AtlasUpdate {}
            ) {
                return Err("not available on mobile");
            }
            match required_scope(&inner)? {
                Scope::TermRead | Scope::TermWrite => return Err("not available on mobile"),
                s => s,
            }
        }
        _ => return Err("not available on mobile"),
    })
}

impl Mobile {
    /// The sockets the endpoint is bound to (empty until it is).
    #[cfg(all(test, unix))]
    pub(crate) fn endpoint_sockets(&self) -> Vec<std::net::SocketAddr> {
        self.endpoint
            .lock()
            .as_ref()
            .map(|e| e.bound_sockets())
            .unwrap_or_default()
    }

    /// A connected phone may answer permission prompts (scopes as they are now).
    pub fn can_approve(&self) -> bool {
        let live = self.live.lock();
        self.devices.lock().iter().any(|d| {
            !d.revoked && d.scopes.contains(&Scope::Approve) && live.contains_key(&d.node_id)
        })
    }

    /// Node IDs of phones currently connected (at least one live stream).
    pub fn live_node_ids(&self) -> Vec<String> {
        self.live.lock().keys().cloned().collect()
    }

    fn track(&self, node: &str, c: &Connection) {
        self.live
            .lock()
            .entry(node.to_string())
            .or_default()
            .push(c.clone());
        self.touch(node);
    }

    fn untrack(&self, node: &str, c: &Connection) {
        {
            let mut l = self.live.lock();
            if let Some(v) = l.get_mut(node) {
                v.retain(|x| x.stable_id() != c.stable_id());
                if v.is_empty() {
                    l.remove(node);
                }
            }
        }
        self.touch(node);
    }

    /// A device seen at `at`, for a test that needs a last-active time it cannot wait for (the members tests are unix-only).
    #[cfg(all(test, unix))]
    pub(crate) fn mark_seen(&self, node: &str, at: u64) {
        let mut all = self.devices.lock();
        if let Some(d) = all.iter_mut().find(|d| d.node_id == node) {
            d.last_seen = Some(at);
        }
    }

    /// Remember that the phone was here now (a connection opened or closed). Informational: a failed save is
    /// logged, never a reason to refuse the phone.
    pub(crate) fn touch(&self, node: &str) {
        let mut all = self.devices.lock();
        if let Some(d) = all.iter_mut().find(|d| d.node_id == node && !d.revoked) {
            d.last_seen = Some(now_s());
            if let Err(e) = self.save(&all) {
                // i18n-ignore: log
                eprintln!("hostd: mobile: saving last seen: {e}");
            }
        }
    }

    /// The paired phones as Settings shows them: every `Device` field plus `connected` (a stream is open
    /// now) and `last_seen`: when the phone last connected or disconnected, or acted (`audit.log`) if later.
    pub fn devices_view(&self) -> Vec<Value> {
        let audit = self.audit_tail();
        let live = self.live_node_ids();
        self.devices()
            .into_iter()
            .map(|d| {
                let acted = audit
                    .iter()
                    .filter(|e| e["node_id"] == d.node_id.as_str())
                    .filter_map(|e| e["ts"].as_u64())
                    .max();
                let seen = d.last_seen.max(acted);
                let mut v = json!(d);
                v["connected"] = json!(!d.revoked && live.contains(&d.node_id));
                if let Some(s) = seen {
                    v["last_seen"] = json!(s);
                }
                v
            })
            .collect()
    }

    /// What a phone did, newest first: `{ts, cmd, args}` from `audit.log` (typed text is only a length there).
    pub fn activity(&self, node_id: &str, limit: usize) -> Vec<Value> {
        self.audit_tail()
            .into_iter()
            .rev()
            .filter(|e| e["node_id"] == node_id)
            .take(limit.min(MAX_ACTIVITY))
            .map(|e| json!({"ts": e["ts"], "cmd": e["cmd"], "args": e["args"]}))
            .collect()
    }

    /// The last [`AUDIT_TAIL`] bytes of `audit.log`, parsed (a cut first line and unreadable lines are skipped).
    fn audit_tail(&self) -> Vec<Value> {
        use std::io::{Read, Seek, SeekFrom};
        let Ok(mut f) = std::fs::File::open(mobile_dir(&self.dir).join("audit.log")) else {
            return Vec::new();
        };
        let cut = f
            .metadata()
            .map(|m| m.len())
            .unwrap_or(0)
            .saturating_sub(AUDIT_TAIL);
        let mut buf = Vec::new();
        if f.seek(SeekFrom::Start(cut)).is_err() || f.read_to_end(&mut buf).is_err() {
            return Vec::new();
        }
        let text = String::from_utf8_lossy(&buf);
        let mut lines = text.lines();
        if cut > 0 {
            lines.next();
        }
        lines
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .collect()
    }

    /// This endpoint's dialable address (tests, `mobile_pair_start`).
    pub fn endpoint(&self) -> Option<Endpoint> {
        self.endpoint.lock().clone()
    }
}
