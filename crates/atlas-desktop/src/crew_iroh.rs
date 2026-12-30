//! Crew servers joined over iroh: no ssh, no shell. This desktop pairs with the server's own hostd the way a phone
//! does (`atlas_host::mobile::dial`), keeps its key, and is a paired device there: hostd decides every command by the
//! device's scopes, and the owner can revoke it at any time.
//!
//! One keeper task per server keeps it connected (backoff 2 s to 60 s) and hands each connection to the host hub like
//! an ssh tunnel's, so every `host_call` routed to `iroh:<node id>` reaches it. When the server says the device was
//! removed, the entry leaves the registry for good and the webview is told (`crew://removed`); a lost connection is
//! only retried. `crew://device {host, device}` carries the scopes the server holds for this device, re-read every
//! half minute (the owner may change them).
//!
//! The core ([`Core`]) knows no Tauri runtime: what reaches the app (serving a client, the two events) is a [`Ports`]
//! the app fills in, so the end-to-end test drives the same code with a real hostd.

use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use atlas_host::HostClient;
use atlas_host::mobile::dial::{
    DialError, DialKind, Dialer, Ended, InviteLink, Joining, Link, PairLink, Target,
};
use atlas_host::mobile::short_code::{self, Found};
use atlas_i18n::t;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager};

use crate::crew::{self, CrewServer, Transport};
use crate::host::HostHub;

/// How often a connected server is asked for this device's record (the owner may have changed its scopes).
const DEVICE_POLL: Duration = Duration::from_secs(30);

/// How long the end of a connection is waited for after its stream ended: the close frame follows the stream.
const ENDED_WAIT: Duration = Duration::from_secs(2);

type Serve =
    Box<dyn Fn(String, HostClient) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;
/// What the app is told about a server: its routing key, then a device record or a name.
type Notify<T> = Box<dyn Fn(&str, &T) + Send + Sync>;

/// What the keeper reaches the app through.
pub(crate) struct Ports {
    pub hub: Arc<HostHub>,
    /// Pump a connected client's pushes into the app until it disconnects (`host::serve_client`).
    pub serve: Serve,
    /// This device's record on a server changed (`crew://device`).
    pub device: Notify<Value>,
    /// A server removed this device (`crew://removed`).
    pub removed: Notify<String>,
}

/// A server this device was removed from, kept until the webview has told the person (it may not have been listening).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Removed {
    pub host: String,
    pub name: String,
}

/// What joining a server answers.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Joined {
    /// The routing key (`iroh:<node id>`, or `ssh:<host>` when this server was already here over ssh).
    pub key: String,
    pub name: String,
    /// The server was already in the list: nothing was paired.
    pub already: bool,
}

/// What joining with an invite answers: the server's entry and its welcome (`null` when the server was already here).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct InviteJoined {
    #[serde(flatten)]
    pub joined: Joined,
    pub welcome: Value,
}

pub(crate) struct Core {
    dialer: tokio::sync::OnceCell<Arc<Dialer>>,
    /// Where the key is kept (`~/.atlas/desktop`).
    key_dir: PathBuf,
    registry: PathBuf,
    ports: Ports,
    keepers: Mutex<HashMap<String, tauri::async_runtime::JoinHandle<()>>>,
    devices: Mutex<HashMap<String, Value>>,
    removed: Mutex<Vec<Removed>>,
}

fn other(detail: impl Into<String>) -> DialError {
    DialError::new(DialKind::Other, detail)
}

/// The words a failed (re)connect leaves for the next call to the server: the sentence, then the transport's own text.
fn unreachable_text(e: &DialError) -> String {
    t!("native_crew_iroh_unreachable", detail = e.detail.as_str())
}

impl Core {
    pub(crate) fn new(key_dir: PathBuf, registry: PathBuf, ports: Ports) -> Arc<Self> {
        Arc::new(Self {
            dialer: tokio::sync::OnceCell::new(),
            key_dir,
            registry,
            ports,
            keepers: Mutex::default(),
            devices: Mutex::default(),
            removed: Mutex::default(),
        })
    }

    /// A core that dials with `dialer` (tests: loopback, no relay).
    #[cfg(test)]
    pub(crate) fn with_dialer(self: Arc<Self>, dialer: Dialer) -> Arc<Self> {
        let _ = self.dialer.set(Arc::new(dialer));
        self
    }

    async fn dialer(&self) -> Result<&Arc<Dialer>, DialError> {
        self.dialer
            .get_or_try_init(|| async {
                Dialer::for_dir(&self.key_dir)
                    .map(Arc::new)
                    .map_err(|e| other(format!("{}: {e}", self.key_dir.display())))
            })
            .await
    }

    fn entry(&self, node: &str) -> Option<CrewServer> {
        crew::load_at(&self.registry)
            .into_iter()
            .find(|h| h.transport == Transport::Iroh && h.host == node)
    }

    /// The server `node` when it is already in the list (over ssh or iroh): nothing is paired for it.
    fn already(&self, node: &str) -> Option<Joined> {
        crew::load_at(&self.registry)
            .into_iter()
            .find(|h| h.node_id() == Some(node))
            .map(|e| Joined {
                key: e.key(),
                name: e.name,
                already: true,
            })
    }

    /// Join the server `link` names: pair, record it, connect. A server already in the list (over ssh or iroh) is
    /// returned as it is and nothing is paired, so the code stays good.
    pub(crate) async fn join(
        self: &Arc<Self>,
        link: PairLink,
        device_name: &str,
        name: Option<String>,
    ) -> Result<Joined, DialError> {
        if let Some(j) = self.already(&link.target.node) {
            return Ok(j);
        }
        let dialer = self.dialer().await?;
        let l = dialer.pair(&link, device_name).await?;
        self.adopt(link.target, link.name, name, l).await
    }

    /// What the join sheet shows before anyone joins (`invite_preview`), or `{already: {key, name}}` when this computer
    /// is on that server already: the invite is not asked, and stays good.
    pub(crate) async fn invite_preview(&self, link: &InviteLink) -> Result<Value, DialError> {
        if let Some(j) = self.already(&link.target.node) {
            return Ok(json!({"already": {"key": j.key, "name": j.name}}));
        }
        self.dialer().await?.invite_preview(link).await
    }

    /// Join with an invite: the server makes a member of the person and pairs this computer's key as their device. The
    /// server's welcome (`member`, `note`, what the role can and cannot do) comes back with the entry.
    pub(crate) async fn join_invite(
        self: &Arc<Self>,
        link: InviteLink,
        joining: &Joining<'_>,
        name: Option<String>,
    ) -> Result<InviteJoined, DialError> {
        if let Some(j) = self.already(&link.target.node) {
            return Ok(InviteJoined {
                joined: j,
                welcome: Value::Null,
            });
        }
        let dialer = self.dialer().await?;
        let (l, mut reply) = dialer.invite_redeem(&link, joining).await?;
        reply["device"] = Value::Null;
        let joined = self.adopt(link.target, link.name, name, l).await?;
        Ok(InviteJoined {
            joined,
            welcome: reply,
        })
    }

    /// A paired link: check it is a crew server, record it in the registry, hand its client to the hub and keep it
    /// connected.
    async fn adopt(
        self: &Arc<Self>,
        target: Target,
        link_name: Option<String>,
        name: Option<String>,
        l: Link,
    ) -> Result<Joined, DialError> {
        let node = target.node.clone();
        // A computer's hostd takes a pairing like a crew server's: it is no crew.
        if !l.info["caps"]
            .as_array()
            .is_some_and(|c| c.iter().any(|c| c == "crew"))
        {
            return Err(DialError::new(
                DialKind::NotCrew,
                l.info["hostname"].as_str().unwrap_or_default(),
            ));
        }
        let name = name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .or(link_name)
            .or_else(|| l.info["hostname"].as_str().map(str::to_string))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| t!("native_crew_iroh_default_name"));
        let entry = crew::edit_at(&self.registry, |hosts| {
            Ok(crew::with_iroh(hosts, target.clone(), name))
        })
        .map_err(other)?;
        let key = entry.key();
        // The first read after joining finds the client.
        self.ports.hub.set(&key, Some(l.client.clone())).await;
        self.keep(node, Some(l));
        Ok(Joined {
            key,
            name: entry.name,
            already: false,
        })
    }

    /// Start a keeper for every iroh server of the registry (app start).
    pub(crate) fn start_all(self: &Arc<Self>) {
        for e in crew::load_at(&self.registry) {
            if e.transport == Transport::Iroh {
                self.keep(e.host, None);
            }
        }
    }

    /// Stop keeping `node` connected (the server left the list).
    pub(crate) fn forget(&self, node: &str) {
        if let Some(h) = self.keepers.lock().remove(node) {
            h.abort();
        }
        self.devices
            .lock()
            .remove(&crew::host_key(Transport::Iroh, node));
    }

    fn keep(self: &Arc<Self>, node: String, first: Option<Link>) {
        let core = self.clone();
        let n = node.clone();
        let handle = tauri::async_runtime::spawn(async move { core.run(n, first).await });
        if let Some(old) = self.keepers.lock().insert(node, handle) {
            old.abort();
        }
    }

    fn set_device(&self, key: &str, device: Value) {
        let changed = self
            .devices
            .lock()
            .insert(key.to_string(), device.clone())
            .as_ref()
            != Some(&device);
        if changed {
            (self.ports.device)(key, &device);
        }
    }

    /// The server removed this device: the entry leaves the registry, the connection goes, the person is told.
    fn left(&self, node: &str, name: &str) {
        let key = crew::host_key(Transport::Iroh, node);
        let _ = crew::edit_at(&self.registry, |hosts| {
            hosts.retain(|h| !(h.transport == Transport::Iroh && h.host == node));
            Ok(())
        });
        self.keepers.lock().remove(node);
        self.devices.lock().remove(&key);
        self.removed.lock().push(Removed {
            host: key.clone(),
            name: name.to_string(),
        });
        (self.ports.removed)(&key, &name.to_string());
    }

    async fn run(self: Arc<Self>, node: String, mut first: Option<Link>) {
        let key = crew::host_key(Transport::Iroh, &node);
        let mut backoff = Duration::from_secs(2);
        loop {
            let Some(entry) = self.entry(&node) else {
                return;
            };
            let Some(target) = entry.iroh.clone() else {
                return;
            };
            self.ports.hub.remote_connecting(&key);
            let link = match first.take() {
                Some(l) => Ok(l),
                None => match self.dialer().await {
                    Ok(d) => d.connect(&target).await,
                    Err(e) => Err(e),
                },
            };
            match link {
                Ok(link) => {
                    backoff = Duration::from_secs(2);
                    if let Some(d) = link.device.clone() {
                        self.set_device(&key, d);
                    }
                    let serve = (self.ports.serve)(key.clone(), link.client.clone());
                    let watch = async {
                        loop {
                            tokio::time::sleep(DEVICE_POLL).await;
                            if let Some(d) = link.read_device().await {
                                self.set_device(&key, d);
                            }
                        }
                    };
                    tokio::select! {
                        () = serve => {}
                        () = watch => {}
                    }
                    self.ports.hub.set(&key, None).await;
                    let ended = tokio::time::timeout(ENDED_WAIT, link.ended())
                        .await
                        .unwrap_or_else(|_| Ended::Lost("the stream ended".into()));
                    match ended {
                        Ended::Removed => return self.left(&node, &entry.name),
                        Ended::Lost(why) => {
                            let e = DialError::new(DialKind::Unreachable, why);
                            self.ports.hub.set_remote_error(&key, &unreachable_text(&e));
                        }
                    }
                }
                Err(e) if e.kind == DialKind::Removed => return self.left(&node, &entry.name),
                Err(e) => self.ports.hub.set_remote_error(&key, &unreachable_text(&e)),
            }
            tokio::time::sleep(backoff).await;
            backoff = (backoff * 2).min(Duration::from_secs(60));
        }
    }
}

/// The name this device gives itself on the server, which is how the owner tells it from the phones: `Atlas Desktop
/// on <computer>`. It is a record on the server, in no language of this app.
fn device_name() -> String {
    // i18n-ignore: the name of this device in the owner's list, a record on the server.
    match atlas_core::sys::hostname().filter(|h| !h.is_empty()) {
        Some(h) => format!("Atlas Desktop on {h}"),
        None => "Atlas Desktop".to_string(),
    }
}

/// The computer a short code (`K7QF2-M9XTP`) finds; `None`: `input` is something else.
async fn by_short_code(
    core: &Core,
    input: &str,
) -> Result<Option<(Target, String, Found)>, DialError> {
    let Some(code) = short_code::normalize(input) else {
        return Ok(None);
    };
    let found = core.dialer().await?.find(&code).await?;
    let target = Target {
        node: found.node.clone(),
        addrs: found.addrs.clone(),
        relay: found.relay.clone(),
    };
    Ok(Some((target, code, found)))
}

fn wrong_kind() -> DialError {
    DialError::new(DialKind::BadLink, "that code is for something else")
}

/// The invite a short code, a link or a code with its server id names.
async fn invite_link(
    core: &Core,
    input: &str,
    node: Option<&str>,
) -> Result<InviteLink, DialError> {
    match by_short_code(core, input).await? {
        Some((target, token, found)) if found.kind == "invite" => Ok(InviteLink {
            target,
            token,
            name: Some(found.name),
        }),
        Some(_) => Err(wrong_kind()),
        None => parse_invite(input, node),
    }
}

/// What the short code `input` is for, so the screen knows what to ask next: `pair` or `invite`.
#[tauri::command]
pub async fn crew_code_kind(
    core: tauri::State<'_, Arc<Core>>,
    input: String,
) -> Result<String, DialError> {
    match by_short_code(core.inner(), &input).await? {
        Some((_, _, found)) if found.kind == "pair" || found.kind == "invite" => Ok(found.kind),
        Some(_) => Err(wrong_kind()),
        None => Err(DialError::new(
            DialKind::BadLink,
            "a code is ten letters and digits, like K7QF2-M9XTP",
        )),
    }
}

/// What a person pasted: the pairing link, or the six digits (with the server's id typed apart).
fn parse_input(input: &str, node: Option<&str>) -> Result<PairLink, DialError> {
    if input.contains("://") {
        return PairLink::parse(input);
    }
    match node.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => PairLink::from_code(n, input),
        None => Err(DialError::new(
            DialKind::BadLink,
            "a code alone does not say which server: paste the whole link, or give the server id too",
        )),
    }
}

/// Join a crew server with the link `atlas crew pair` shows, or its six digits and its id.
#[tauri::command]
pub async fn crew_servers_join(
    core: tauri::State<'_, Arc<Core>>,
    input: String,
    node: Option<String>,
    name: Option<String>,
) -> Result<Joined, DialError> {
    let link = match by_short_code(core.inner(), &input).await? {
        Some((target, code, found)) if found.kind == "pair" => PairLink {
            target,
            code,
            name: Some(found.name),
        },
        Some(_) => return Err(wrong_kind()),
        None => parse_input(&input, node.as_deref())?,
    };
    core.inner().join(link, &device_name(), name).await
}

/// What a person opened or pasted to join with an invite: the link (`atlas://crew/join?...` or the join page's address), or
/// the code with the server's id typed apart.
fn parse_invite(input: &str, node: Option<&str>) -> Result<InviteLink, DialError> {
    let t = input.trim();
    if t.contains("://") || t.contains("invite=") {
        return InviteLink::parse(t);
    }
    match node.map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => InviteLink::from_code(n, t),
        None => Err(DialError::new(
            DialKind::BadLink,
            "a code alone does not say which server: paste the whole link, or give the server id too",
        )),
    }
}

/// The join sheet's first look: the server, the owner, the role and what it can do, from `invite_preview`, or
/// `{already: {key, name}}` when this computer is on that server.
#[tauri::command]
pub async fn crew_invite_preview(
    core: tauri::State<'_, Arc<Core>>,
    input: String,
    node: Option<String>,
) -> Result<Value, DialError> {
    let link = invite_link(core.inner(), &input, node.as_deref()).await?;
    core.inner().invite_preview(&link).await
}

/// Join with an invite. `name` is the person's display name, `github` an optional login.
#[tauri::command]
pub async fn crew_invite_join(
    core: tauri::State<'_, Arc<Core>>,
    input: String,
    node: Option<String>,
    name: String,
    github: Option<String>,
) -> Result<InviteJoined, DialError> {
    let link = invite_link(core.inner(), &input, node.as_deref()).await?;
    let device = device_name();
    let joining = Joining {
        name: name.trim(),
        github: github.as_deref(),
        device: &device,
    };
    core.inner().join_invite(link, &joining, None).await
}

/// The record the server holds for this device (`scopes`, `name`, `kind`), or `null` before the first connect.
#[tauri::command]
pub fn crew_servers_device(core: tauri::State<'_, Arc<Core>>, host: String) -> Option<Value> {
    core.devices.lock().get(&host).cloned()
}

/// The servers this device was removed from since the app last asked (a removal while the app was closed or the
/// webview not yet listening is not lost).
#[tauri::command]
pub fn crew_servers_take_removed(core: tauri::State<'_, Arc<Core>>) -> Vec<Removed> {
    std::mem::take(&mut *core.removed.lock())
}

/// The server `node` left the list: stop keeping it connected.
pub fn forget(app: &AppHandle, node: &str) {
    if let Some(core) = app.try_state::<Arc<Core>>() {
        core.forget(node);
    }
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let key = crew::host_key(Transport::Iroh, node);
    tauri::async_runtime::spawn(async move { hub.set(&key, None).await });
}

/// Manage the core and connect every iroh server of the registry (app start, after the host hub exists).
pub fn start(app: &AppHandle) {
    let hub = app.state::<Arc<HostHub>>().inner().clone();
    let (a1, a2, a3) = (app.clone(), app.clone(), app.clone());
    let dir = dirs::home_dir().unwrap_or_default().join(".atlas/desktop");
    let core = Core::new(
        dir,
        crew::path(),
        Ports {
            hub,
            serve: Box::new(move |key, c| {
                let app = a1.clone();
                Box::pin(async move { crate::host::serve_client(&app, &key, c).await })
            }),
            device: Box::new(move |key, device| {
                let _ = a2.emit("crew://device", json!({"host": key, "device": device}));
            }),
            removed: Box::new(move |key, name| {
                let _ = a3.emit("crew://removed", json!({"host": key, "name": name}));
            }),
        },
    );
    app.manage(core.clone());
    core.start_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_host::server::ServeOpts;
    use std::time::Instant;

    struct Rig {
        _tmp: tempfile::TempDir,
        owner: HostClient,
        core: Arc<Core>,
        hub: Arc<HostHub>,
        registry: PathBuf,
        removed: tokio::sync::mpsc::UnboundedReceiver<(String, String)>,
    }

    /// A real crew-server hostd on loopback and the desktop's core with a real dialer; only the app (events, the
    /// push pump) is a stand-in: the pump registers the client in the hub, as `host::serve_client` does.
    async fn rig() -> Rig {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("hostd");
        let registry_home = tmp.path().join("registry");
        std::fs::create_dir_all(&registry_home).unwrap();
        let (d, opts) = (
            dir.clone(),
            ServeOpts {
                no_mobile_relay: true,
                mobile_loopback: true,
                crew_host: true,
                registry: Some(registry_home),
                ..Default::default()
            },
        );
        tokio::spawn(async move { atlas_host::server::serve_with(&d, opts).await });
        let owner = loop {
            if let Ok(c) = HostClient::connect_dir(&dir, "test").await {
                break c;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        let hub = Arc::new(HostHub::default());
        let (tx, removed) = tokio::sync::mpsc::unbounded_channel();
        let pump_hub = hub.clone();
        let registry = tmp.path().join("desktop/crew-servers.json");
        let core = Core::new(
            tmp.path().join("desktop"),
            registry.clone(),
            Ports {
                hub: hub.clone(),
                serve: Box::new(move |key, c| {
                    let hub = pump_hub.clone();
                    Box::pin(async move {
                        hub.set(&key, Some(c.clone())).await;
                        c.closed().await;
                    })
                }),
                device: Box::new(|_, _| {}),
                removed: Box::new(move |key, name| {
                    let _ = tx.send((key.to_string(), name.to_string()));
                }),
            },
        )
        .with_dialer(Dialer::throwaway());
        Rig {
            _tmp: tmp,
            owner,
            core,
            hub,
            registry,
            removed,
        }
    }

    /// `mobile_pair_start` once the endpoint has bound, as the link `atlas crew pair` prints.
    async fn invite(owner: &HostClient) -> PairLink {
        for _ in 0..1200 {
            let v = owner.call("mobile_pair_start", json!({})).await.unwrap();
            if v["addrs"].as_array().is_some_and(|a| !a.is_empty()) {
                return PairLink::parse(&atlas_host::mobile::pair_url(&v).unwrap()).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the pairing endpoint did not bind");
    }

    async fn device_node(owner: &HostClient) -> String {
        owner.call("mobile_devices", json!({})).await.unwrap()["devices"][0]["node_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Pair, call, refused by scope, revoke: the whole journey of a member's desktop, through the desktop's own
    /// registry, host hub and keeper against a real hostd.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_desktop_joins_calls_is_refused_by_scope_and_is_removed_within_two_seconds() {
        let mut r = rig().await;
        let link = invite(&r.owner).await;
        let node = link.target.node.clone();

        let joined = r
            .core
            .join(link.clone(), "Atlas Desktop on test", Some("Ship".into()))
            .await
            .unwrap();
        assert_eq!(joined.key, format!("iroh:{node}"));
        assert!(!joined.already);

        // Recorded as an iroh server, with what it takes to find it again; an ssh entry's file is untouched.
        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(&r.registry).unwrap()).unwrap();
        assert_eq!(file[0]["transport"], "iroh");
        assert_eq!(file[0]["host"], node.as_str());
        assert_eq!(file[0]["name"], "Ship");
        assert_eq!(file[0]["iroh"]["node"], node.as_str());

        // The crewmate list, through the hub's routing key like every call of the app.
        let list = r
            .hub
            .call_coded("crewmate_list", json!({"host": joined.key}))
            .await
            .unwrap();
        assert!(list["crewmates"].is_array(), "{list}");

        // Joining it again (or with a fresh code) pairs nothing: one server, one entry.
        let again = r.core.join(link.clone(), "x", None).await.unwrap();
        assert!(again.already && again.key == joined.key);
        assert_eq!(crew::load_at(&r.registry).len(), 1);

        // The owner narrows the device to view only: hostd refuses a change with the scope's name.
        let dev = device_node(&r.owner).await;
        r.owner
            .call(
                "mobile_set_scopes",
                json!({"node_id": dev, "scopes": ["read"]}),
            )
            .await
            .unwrap();
        let denied = r
            .hub
            .call_coded(
                "crewmate_create",
                json!({"host": joined.key, "name": "n", "role": "r", "agent": "claude"}),
            )
            .await
            .unwrap_err();
        let wire = serde_json::to_value(&denied).unwrap();
        assert_eq!(wire["code"], "device.forbidden", "{wire}");
        assert_eq!(wire["args"]["scope"], "act");
        // Reading still works.
        r.hub
            .call_coded("crewmate_list", json!({"host": joined.key}))
            .await
            .unwrap();

        // The owner revokes: within two seconds the server leaves the registry, the device is told it was removed
        // (not that the network failed), and the next request is refused.
        let started = Instant::now();
        r.owner
            .call("mobile_revoke", json!({"node_id": dev}))
            .await
            .unwrap();
        let (key, name) = tokio::time::timeout(Duration::from_secs(2), r.removed.recv())
            .await
            .expect("the desktop learns it was removed within 2 s")
            .unwrap();
        assert_eq!((key.as_str(), name.as_str()), (joined.key.as_str(), "Ship"));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(
            crew::load_at(&r.registry).is_empty(),
            "a removed server does not come back at startup"
        );
        assert!(
            r.hub
                .call_coded("crewmate_list", json!({"host": joined.key}))
                .await
                .is_err()
        );
        assert_eq!(
            r.core.removed.lock().len(),
            1,
            "kept for the webview that was not listening"
        );
    }

    /// `invite_create` once the endpoint publishes an address, as the link the owner shares.
    async fn owner_invite(owner: &HostClient, args: Value) -> (InviteLink, String) {
        let mut v = owner.call("invite_create", args).await.unwrap();
        for _ in 0..1200 {
            if v["link"].as_str().is_some_and(|l| l.contains("addr")) {
                let id = v["invite"]["id"].as_str().unwrap().to_string();
                return (InviteLink::parse(v["link"].as_str().unwrap()).unwrap(), id);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            let id = v["invite"]["id"].as_str().unwrap().to_string();
            v = owner.call("invite_renew", json!({"id": id})).await.unwrap();
        }
        panic!("the gateway published no address");
    }

    /// A second desktop joins from a link with no SSH and no pairing code: it previews, redeems, appears in People with
    /// the invited role, reads the crew through its own registry and hub, and is told "already" the second time.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_desktop_joins_with_an_invite_over_iroh_and_the_server_is_then_already_here() {
        let r = rig().await;
        let (link, _) = owner_invite(
            &r.owner,
            json!({"role": "operator", "name": "Luan", "note": "Welcome aboard"}),
        )
        .await;
        let node = link.target.node.clone();

        let preview = r.core.invite_preview(&link).await.unwrap();
        assert_eq!(preview["role"], "operator", "{preview}");
        assert_eq!(preview["note"], "Welcome aboard");
        assert!(
            crew::load_at(&r.registry).is_empty(),
            "a preview joins nothing"
        );

        let joining = Joining {
            name: "Luan",
            github: None,
            device: "Atlas Desktop on luan-mac",
        };
        let got = r
            .core
            .join_invite(link.clone(), &joining, Some("Ship".into()))
            .await
            .unwrap();
        assert_eq!(got.joined.key, format!("iroh:{node}"));
        assert!(!got.joined.already);
        assert_eq!(got.welcome["member"]["role"], "operator", "{}", got.welcome);
        assert_eq!(got.welcome["note"], "Welcome aboard");
        assert_eq!(
            got.welcome["device"],
            Value::Null,
            "no device record leaves the core"
        );

        let file: Value =
            serde_json::from_str(&std::fs::read_to_string(&r.registry).unwrap()).unwrap();
        assert_eq!(file[0]["transport"], "iroh");
        assert_eq!(file[0]["name"], "Ship");
        let list = r
            .hub
            .call_coded("crewmate_list", json!({"host": got.joined.key}))
            .await
            .unwrap();
        assert!(list["crewmates"].is_array(), "{list}");
        let members = r.owner.call("member_list", json!({})).await.unwrap();
        let luan = members["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "Luan")
            .expect("Luan is in People");
        assert_eq!(luan["role"], "operator");

        // On the server already: the sheet is told, and the invite (already spent) is not asked again.
        let again = r.core.invite_preview(&link).await.unwrap();
        assert_eq!(again["already"]["key"], got.joined.key.as_str(), "{again}");
        let twice = r.core.join_invite(link, &joining, None).await.unwrap();
        assert!(twice.joined.already && twice.welcome.is_null());
        assert_eq!(crew::load_at(&r.registry).len(), 1);
    }

    /// An invite refused by the server arrives as a kind the sheet words (expired, used, revoked) with the owner's name.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_revoked_invite_is_refused_with_its_reason_and_adds_no_server() {
        let r = rig().await;
        let (revoked, id) = owner_invite(&r.owner, json!({"role": "viewer"})).await;
        r.owner
            .call("invite_revoke", json!({"id": id}))
            .await
            .unwrap();
        let e = r.core.invite_preview(&revoked).await.unwrap_err();
        assert_eq!(e.kind, DialKind::InviteRevoked, "{e}");
        assert!(crew::load_at(&r.registry).is_empty());
    }

    /// A paste that is not a pairing link, and a code with no server, are said apart before anything is dialled.
    #[test]
    fn a_code_alone_does_not_name_a_server() {
        assert_eq!(
            parse_input("012345", None).unwrap_err().kind,
            DialKind::BadLink
        );
        assert_eq!(
            parse_input("hello", Some("x")).unwrap_err().kind,
            DialKind::BadLink
        );
        let node = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";
        let l = parse_input("012 345", Some(node)).unwrap();
        assert_eq!((l.target.node.as_str(), l.code.as_str()), (node, "012345"));
    }
}
