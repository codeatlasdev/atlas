//! The computers of one person: this one and the others it can reach, each a hostd with an id (its iroh node key) and a
//! name. SSH and iroh are routes to a computer, never kinds of one: two routes to one id are one row.
//!
//! `<dir>/computers.json` keeps what this hostd can reach. Who may come in here is the other list, the paired devices of
//! `mobile/devices.json` (kind `own`): one list of access, one Revoke. A person adds, names and removes computers; an
//! agent cannot ([`command`]).

pub mod link;
pub mod ssh;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use atlas_core::progress::{Coded, Failure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::mobile::dial::{DialKind, Dialer, PairLink, Target};
use crate::mobile::short_code;
use crate::mobile::{plain, system_name, tail};
use crate::server::Hub;

/// No computer here has that name or id.
pub const UNKNOWN: &str = "computer.unknown";
/// More than one computer has that name.
pub const AMBIGUOUS: &str = "computer.ambiguous";
/// The computer did not answer by any route.
pub const UNREACHABLE: &str = "computer.unreachable";
/// The computer no longer lets this one in (its owner removed it there).
pub const REMOVED: &str = "computer.removed";
/// Only a person, at this computer, may do this.
pub const NEEDS_PERSON: &str = "computer.needs_person";
/// The pasted text is not a computer's pairing link, or names this computer.
pub const BAD_LINK: &str = "computer.bad_link";
/// The code is wrong, used or past its time.
pub const BAD_CODE: &str = "computer.bad_code";
/// The short code found nothing.
pub const CODE_UNKNOWN: &str = "computer.code_unknown";
/// The short code could not be looked up: no internet here.
pub const OFFLINE: &str = "computer.offline";
/// Nobody on the other computer said yes.
pub const NOT_CONFIRMED: &str = "computer.not_confirmed";
/// The other side runs an Atlas that knows nothing of computers.
pub const OUTDATED: &str = "computer.outdated";
/// SSH did not get there; `why` has ssh's or the script's own words.
pub const SSH: &str = "computer.ssh";

fn coded(code: &'static str, args: Value, message: String) -> Coded {
    Coded::new(code, args, message)
}

pub(crate) fn unknown(computer: &str) -> Coded {
    coded(
        UNKNOWN,
        json!({"computer": computer}),
        format!("there is no computer {computer} here"),
    )
}

pub(crate) fn unreachable(name: &str, why: &str) -> Coded {
    coded(
        UNREACHABLE,
        json!({"name": name, "why": why}),
        format!("no route to {name} answered: {why}"),
    )
}

pub(crate) fn removed(name: &str) -> Coded {
    coded(
        REMOVED,
        json!({"name": name}),
        format!("{name} no longer lets this computer in"),
    )
}

pub(crate) fn needs_person() -> Coded {
    coded(
        NEEDS_PERSON,
        json!({}),
        "only a person at this computer may do this".into(),
    )
}

/// One computer this one can reach.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Computer {
    /// Its iroh node key.
    pub id: String,
    /// The name it gives itself.
    pub name: String,
    /// The name the person gave it here, over its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    /// The SSH target (`user@host`, or an alias of `~/.ssh/config`): the second route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen: Option<u64>,
    /// `macos`, `linux` or `windows`, as it last said.
    #[serde(default)]
    pub os: String,
    /// Its Atlas, as it last said.
    #[serde(default)]
    pub atlas: String,
    /// It refused this computer's key: no route is tried until a person adds it again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
}

impl Computer {
    pub fn shown(&self) -> &str {
        self.local_name.as_deref().unwrap_or(&self.name)
    }

    /// Two routes to one computer make one: what `new` says replaces the old, what it does not say stays.
    fn fold(&mut self, new: Computer) {
        self.name = new.name;
        if !new.addrs.is_empty() {
            self.addrs = new.addrs;
        }
        self.relay = new.relay.or(self.relay.take());
        self.ssh = new.ssh.or(self.ssh.take());
        if !new.os.is_empty() {
            self.os = new.os;
        }
        if !new.atlas.is_empty() {
            self.atlas = new.atlas;
        }
        self.last_seen = new.last_seen.or(self.last_seen);
        self.removed = new.removed;
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    /// This computer's name, when a person chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(default)]
    computers: Vec<Computer>,
}

/// One computer as a screen or `machine ls` shows it (`computers_list` of the app).
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: String,
    pub name: String,
    /// The computer that answers.
    pub here: bool,
    pub os: String,
    /// `live`, `connecting`, `away` or `update_needed`.
    pub link: &'static str,
    /// `direct`, `relay` or `ssh`, only when live.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<&'static str>,
    /// Away since (ms).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// Only when something is wrong: `removed`, `unreachable` or `outdated`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
    /// Agents working there.
    pub agents: u32,
    /// Agent CLIs installed there (whether they are signed in is not known).
    pub engines: Vec<String>,
    pub atlas: String,
    /// The SSH address it also answers to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ssh: Option<String>,
}

/// A computer that may come into this one.
#[derive(Debug, Clone, Serialize)]
pub struct Access {
    pub id: String,
    pub name: String,
    /// Let in at (ms).
    pub since: u64,
    /// Last connection (ms); 0 when it never connected.
    pub last_seen: u64,
}

/// The commands of the computers.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
pub enum Cmd {
    /// The computers of this person (cap `computers`, `crate::computers`): `{self, computers, access}`. `probe`: try
    /// every computer, not only the ones with a route open. The other `computer_*` commands are a person's at this
    /// computer: refused (`computer.needs_person`) to an agent, a phone and another computer.
    ComputerList {
        #[serde(default)]
        probe: bool,
    },
    /// The code another computer pastes to get full access here, one use and short: `{code, expires_at}` (ms). Who
    /// pastes it waits for `computer_confirm` (push `computer_request {request, name, os}`).
    ComputerShare {},
    ComputerShareCancel {},
    ComputerConfirm {
        request: String,
        allow: bool,
    },
    /// Add the computer `target` names: the code it shows, or `user@host` (Atlas is put there over SSH). Pushes
    /// `computer_progress {target, step, done}` while it runs.
    ComputerAdd {
        target: String,
    },
    /// Let the computer `node` in: what `computer_add` over SSH asks the other hostd.
    ComputerAllow {
        node: String,
        name: String,
    },
    ComputerRename {
        #[serde(default)]
        computer: Option<String>,
        name: String,
    },
    ComputerRemove {
        computer: String,
    },
    /// Take away a computer's access to this one and cut its connections.
    ComputerRevoke {
        computer: String,
    },
    /// Close the routes to a computer and try again.
    ComputerRetry {
        computer: String,
    },
    /// First and only command on a connection: after its reply the connection IS a connection to `computer`'s hostd
    /// (no hello), with every command and `pty_attach_raw`.
    ComputerTunnel {
        computer: String,
    },
    /// The folders inside `path` (the home folder when absent), to pick a project there: `{path, remote, folders}`.
    FolderList {
        #[serde(default)]
        path: Option<String>,
    },
}

/// What a hostd keeps about computers.
pub struct Computers {
    path: PathBuf,
    file: Mutex<File>,
    pub(crate) links: link::Links,
    /// The agent CLIs found on `PATH`, and when.
    engines: Mutex<Option<(std::time::Instant, Vec<String>)>>,
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn clean_name(name: &str) -> String {
    plain(name, 64)
}

impl Computers {
    pub fn load(dir: &Path) -> Self {
        let path = dir.join("computers.json");
        let file = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self {
            path,
            file: Mutex::new(file),
            links: link::Links::new(dir),
            engines: Default::default(),
        }
    }

    /// Change the file and save it; nothing changes in memory when the save fails.
    fn edit<T>(&self, f: impl FnOnce(&mut File) -> T) -> Result<T, Coded> {
        let mut file = self.file.lock();
        let mut next = File {
            name: file.name.clone(),
            computers: file.computers.clone(),
        };
        let out = f(&mut next);
        serde_json::to_string_pretty(&next)
            .map_err(std::io::Error::other)
            .and_then(|t| crate::paths::write_private(&self.path, t.as_bytes()))
            .map_err(|e| {
                coded(
                    "fs.write_failed",
                    json!({}),
                    format!("saving computers.json: {e}"),
                )
            })?;
        *file = next;
        Ok(out)
    }

    /// The name of this computer: the person's, else its host name.
    pub fn own_name(&self) -> String {
        self.file.lock().name.clone().unwrap_or_else(|| {
            let h = crate::server::hostname();
            let h = h.strip_suffix(".local").unwrap_or(&h);
            if h.is_empty() { "computer" } else { h }.to_string()
        })
    }

    fn engines(&self) -> Vec<String> {
        let mut g = self.engines.lock();
        match &*g {
            Some((at, list)) if at.elapsed() < Duration::from_secs(60) => list.clone(),
            _ => {
                let list: Vec<String> = atlas_core::agents::all()
                    .iter()
                    .filter(|a| atlas_core::login_env::which(&a.bin).is_some())
                    .map(|a| a.id.clone())
                    .collect();
                *g = Some((std::time::Instant::now(), list.clone()));
                list
            }
        }
    }

    /// Add a computer, or fold a second route into the one already there.
    pub(crate) fn upsert(&self, new: Computer) -> Result<Computer, Coded> {
        self.edit(|f| match f.computers.iter_mut().find(|c| c.id == new.id) {
            Some(c) => {
                c.fold(new);
                c.clone()
            }
            None => {
                f.computers.push(new.clone());
                new
            }
        })
    }

    /// What a connection learned about a computer. A failed save is only a stale row.
    pub(crate) fn note(&self, id: &str, f: impl FnOnce(&mut Computer)) {
        let _ = self.edit(|file| {
            if let Some(c) = file.computers.iter_mut().find(|c| c.id == id) {
                f(c);
            }
        });
    }

    /// The computer a person names: its id, the name shown, or the start of its id (6 characters at least). Never
    /// this computer, and never a guess between two.
    pub fn resolve(&self, what: &str) -> Result<Computer, Coded> {
        let file = self.file.lock();
        if let Some(c) = file.computers.iter().find(|c| c.id == what) {
            return Ok(c.clone());
        }
        let named: Vec<&Computer> = file
            .computers
            .iter()
            .filter(|c| c.shown().eq_ignore_ascii_case(what))
            .collect();
        let found = if named.is_empty() && what.len() >= 6 {
            file.computers
                .iter()
                .filter(|c| c.id.starts_with(what))
                .collect()
        } else {
            named
        };
        match found.as_slice() {
            [one] => Ok((*one).clone()),
            [] => Err(unknown(what)),
            _ => Err(coded(
                AMBIGUOUS,
                json!({"computer": what}),
                format!("more than one computer is called {what}: use its id"),
            )),
        }
    }

    pub(crate) fn all(&self) -> Vec<Computer> {
        self.file.lock().computers.clone()
    }
}

/// Tell the screens to read the computers again.
pub(crate) fn changed(hub: &Hub) {
    hub.broadcast(json!({"ev": "computers_changed"}).to_string());
}

fn working(hub: &Hub) -> u32 {
    hub.agents
        .all()
        .values()
        .filter(|a| matches!(a.state, crate::agents::State::Working))
        .count() as u32
}

/// `info.computer`: this computer's id, name, system, working agents and installed engines.
pub(crate) fn identity(hub: &Hub) -> Value {
    json!({
        "id": hub.mobile.node_id(),
        "name": hub.computers.own_name(),
        "os": std::env::consts::OS,
        "agents": working(hub),
        "engines": hub.computers.engines(),
    })
}

fn here(hub: &Hub) -> View {
    View {
        id: hub.mobile.node_id(),
        name: hub.computers.own_name(),
        here: true,
        os: std::env::consts::OS.into(),
        link: "live",
        route: None,
        since: None,
        why: None,
        agents: working(hub),
        engines: hub.computers.engines(),
        atlas: env!("CARGO_PKG_VERSION").into(),
        ssh: None,
    }
}

fn access(hub: &Hub) -> Vec<Access> {
    hub.mobile
        .own_devices()
        .into_iter()
        .map(|d| Access {
            id: d.node_id,
            name: d.name,
            since: d.paired_at * 1000,
            last_seen: d.last_seen.unwrap_or(0) * 1000,
        })
        .collect()
}

/// `computer_list`: this computer first, then those it can reach by name, and who may come in here.
async fn list(hub: &Arc<Hub>, probe: bool) -> Value {
    let mut tried = tokio::task::JoinSet::new();
    for c in hub.computers.all() {
        if !c.removed && (probe || hub.computers.links.open(&c.id)) {
            let hub = hub.clone();
            tried.spawn(async move {
                // What it says of itself and whether it answered are kept; the stream is not needed.
                let _ = link::open(&hub, &c.id, "computer").await;
            });
        }
    }
    tried.join_all().await;
    let mut known = hub.computers.all();
    known.sort_by_key(|c| c.shown().to_lowercase());
    let mut computers = vec![here(hub)];
    computers.extend(known.into_iter().map(|c| hub.computers.links.view(c)));
    json!({"self": identity(hub), "computers": computers, "access": access(hub)})
}

/// Whether the connection is a person at this computer: the app or their CLI, never an agent, a crewmate, a phone or
/// another computer.
pub(crate) fn person(hub: &Hub, conn_id: u64) -> bool {
    hub.chat.origin(conn_id, hub.origin_of(conn_id)) == "desktop"
}

/// The `computer_*` commands that answer (`computer_tunnel` takes its connection over, in `server`).
pub(crate) async fn command(hub: &Arc<Hub>, cmd: Cmd, conn_id: u64) -> Result<Value, Failure> {
    match &cmd {
        Cmd::ComputerList { probe } => return Ok(list(hub, *probe).await),
        Cmd::FolderList { path } => return folders(path.as_deref()).map_err(Failure::from),
        _ => {}
    }
    if !person(hub, conn_id) {
        return Err(needs_person().into());
    }
    let res = match cmd {
        Cmd::ComputerShare {} => share(hub).await,
        Cmd::ComputerShareCancel {} => {
            hub.mobile.cancel_share();
            Ok(json!({}))
        }
        Cmd::ComputerConfirm { request, allow } => {
            if hub.mobile.answer_pairing(&request, allow) {
                Ok(json!({}))
            } else {
                Err(coded(
                    BAD_CODE,
                    json!({"why": "expired"}),
                    "nobody is waiting for that answer anymore".into(),
                ))
            }
        }
        Cmd::ComputerAdd { target } => add(hub, conn_id, target.trim()).await,
        Cmd::ComputerAllow { node, name } => allow(hub, &node, &name).await,
        Cmd::ComputerRename { computer, name } => rename(hub, computer.as_deref(), &name),
        Cmd::ComputerRemove { computer } => remove(hub, &computer),
        Cmd::ComputerRevoke { computer } => revoke(hub, &computer),
        Cmd::ComputerRetry { computer } => retry(hub, &computer).await,
        _ => return Err("not a computer command".to_string().into()),
    };
    if res.is_ok() {
        changed(hub);
    }
    res.map_err(Failure::from)
}

fn failed(e: String) -> Coded {
    coded(UNREACHABLE, json!({"name": "", "why": e}), e.clone())
}

/// The gateway up, with its addresses: the endpoint learns them a moment after it binds.
async fn reachable(hub: &Hub) -> Result<(), Coded> {
    hub.mobile.ensure_endpoint().await.map_err(failed)?;
    for _ in 0..50 {
        if hub.mobile.reach()["addrs"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// Make the code another computer of this person pastes: one use, two minutes, and useless without a yes here.
async fn share(hub: &Hub) -> Result<Value, Coded> {
    reachable(hub).await?;
    let mut start = hub.mobile.pair_start_own().map_err(failed)?;
    start["hostname"] = hub.computers.own_name().into();
    hub.mobile.add_short_code(&mut start, "computer").await;
    let code = crate::mobile::computer_url(&start).map_err(failed)?;
    let expires = now_s() + start["expires_in_s"].as_u64().unwrap_or(0);
    let mut reply = json!({"code": code, "expires_at": expires * 1000});
    if start["short_code"].is_string() {
        reply["short_code"] = start["short_code"].take();
    }
    Ok(reply)
}

fn dial_error(e: crate::mobile::dial::DialError) -> Coded {
    let code = match e.kind {
        DialKind::BadLink => BAD_LINK,
        DialKind::BadCode | DialKind::CodeExpired => BAD_CODE,
        DialKind::Removed => REMOVED,
        DialKind::NotConfirmed => NOT_CONFIRMED,
        DialKind::CodeUnknown => CODE_UNKNOWN,
        DialKind::Offline => OFFLINE,
        _ => UNREACHABLE,
    };
    let why = e.detail;
    coded(code, json!({"why": why, "name": ""}), why.clone())
}

/// `computer_add`: a code another computer shows, or `user@host`.
async fn add(hub: &Arc<Hub>, conn_id: u64, target: &str) -> Result<Value, Coded> {
    let asked = hub.subscribers.lock().get(&conn_id).cloned();
    let step = |step: &'static str, done: bool| {
        if let Some(tx) = &asked {
            let _ = tx.send(
                json!({"ev": "computer_progress", "target": target, "step": step, "done": done,
                       "tail": tail(&hub.mobile.node_id())})
                .to_string(),
            );
        }
    };
    let id = if target.starts_with("atlas-computer://") || target.starts_with("atlas-mobile://") {
        let link = PairLink::parse_computer(target).map_err(dial_error)?;
        add_code(hub, link, &step).await?
    } else {
        match by_short_code(hub, target).await? {
            Some(link) => add_code(hub, link, &step).await?,
            None => add_ssh(hub, target, &step).await?,
        }
    };
    // The row as the list shows it, with a route open.
    let _ = link::open(hub, &id, "computer").await;
    let c = hub.computers.resolve(&id)?;
    serde_json::to_value(hub.computers.links.view(c)).map_err(|e| failed(e.to_string()))
}

/// The link a short code stands for. `None`: `target` is no code but an ssh host. `K7QF2-M9XTP` or capitals are always a
/// code; ten lower case letters that find nothing may be the name of a host.
async fn by_short_code(hub: &Hub, target: &str) -> Result<Option<PairLink>, Coded> {
    let Some(code) = short_code::normalize(target) else {
        return Ok(None);
    };
    let meant = target.contains('-') || target.chars().any(|c| c.is_ascii_uppercase());
    let found = match hub.mobile.codes.rendezvous().find(&code).await {
        Ok(found) => found,
        Err(m) if meant => return Err(dial_error(crate::mobile::dial::miss(m))),
        Err(_) => return Ok(None),
    };
    if found.kind != "computer" {
        return Err(coded(
            BAD_LINK,
            json!({"why": found.kind}),
            "that code is not from `atlas machine share`".into(),
        ));
    }
    Ok(Some(PairLink {
        target: Target {
            node: found.node,
            addrs: found.addrs,
            relay: found.relay,
        },
        code,
        name: Some(found.name),
    }))
}

type Step<'a> = &'a (dyn Fn(&'static str, bool) + Send + Sync);

fn this_computer() -> Coded {
    coded(
        BAD_LINK,
        json!({"why": "self"}),
        "that is this computer".into(),
    )
}

/// Pair with the computer whose code `link` is (a person there made it, and says yes) and keep it.
async fn add_code(hub: &Arc<Hub>, link: PairLink, step: Step<'_>) -> Result<String, Coded> {
    if link.target.node == hub.mobile.node_id() {
        return Err(this_computer());
    }
    step("reach", false);
    let dialer = Dialer::on(hub.mobile.secret(), link::endpoint(hub).await?);
    step("reach", true);
    step("pair", false);
    let linked = dialer
        .pair_computer(
            &link,
            &hub.computers.own_name(),
            crate::mobile::own::CONFIRM_WITHIN + Duration::from_secs(15),
        )
        .await
        .map_err(dial_error)?;
    step("pair", true);
    let info = &linked.info;
    if info["computer"]["id"] != link.target.node.as_str() {
        return Err(coded(
            OUTDATED,
            json!({"name": link.name.clone().unwrap_or_default()}),
            "the other computer runs an Atlas that knows no computers: update it".into(),
        ));
    }
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let c = hub.computers.upsert(Computer {
        id: link.target.node,
        name: clean_name(&text(&info["computer"]["name"])),
        os: system_name(&text(&info["computer"]["os"])).into(),
        atlas: plain(&text(&info["version"]), 32),
        addrs: link.target.addrs,
        relay: link.target.relay,
        last_seen: Some(now_s()),
        ..Default::default()
    })?;
    hub.computers.links.forget(&c.id);
    Ok(c.id)
}

/// Over SSH: put Atlas on `target` if it is not there, have it let this computer in, and keep both routes. The person
/// holds a shell there already, which is as much as they are given.
async fn add_ssh(hub: &Arc<Hub>, target: &str, step: Step<'_>) -> Result<String, Coded> {
    let remote = ssh::Target::parse(target)?;
    let tunnel = ssh::Tunnel::open(&remote, &hub.computers.links.dir, step).await?;
    let c = tunnel.client().await?;
    step("pair", false);
    let theirs = c
        .call(
            "computer_allow",
            json!({"node": hub.mobile.node_id(), "name": hub.computers.own_name()}),
        )
        .await
        .map_err(|e| {
            coded(
                OUTDATED,
                json!({"name": target, "why": format!("{e:#}")}),
                format!("Atlas on {target} could not add this computer: {e:#}"),
            )
        })?;
    step("pair", true);
    let id = theirs["id"].as_str().unwrap_or_default().to_string();
    if id.is_empty() || id == hub.mobile.node_id() {
        return Err(this_computer());
    }
    let text = |k: &str| theirs[k].as_str().unwrap_or_default().to_string();
    let saved = hub.computers.upsert(Computer {
        id,
        name: clean_name(&text("name")),
        os: system_name(&text("os")).into(),
        atlas: plain(&text("atlas"), 32),
        addrs: serde_json::from_value(theirs["addrs"].clone()).unwrap_or_default(),
        relay: theirs["relay_url"].as_str().map(str::to_string),
        ssh: Some(target.to_string()),
        last_seen: Some(now_s()),
        ..Default::default()
    })?;
    hub.computers.links.forget(&saved.id);
    hub.computers.links.keep_tunnel(&saved.id, tunnel);
    Ok(saved.id)
}

/// Let the computer `node` in: the receiving half of [`add_ssh`], run over that SSH tunnel.
async fn allow(hub: &Hub, node: &str, name: &str) -> Result<Value, Coded> {
    if node.parse::<iroh::PublicKey>().is_err() || node == hub.mobile.node_id() {
        return Err(coded(
            BAD_LINK,
            json!({"why": node}),
            "not another computer's id".into(),
        ));
    }
    reachable(hub).await?;
    hub.mobile
        .enroll_own(node, &clean_name(name))
        .map_err(failed)?;
    let mut reach = hub.mobile.reach();
    reach["id"] = hub.mobile.node_id().into();
    reach["name"] = hub.computers.own_name().into();
    reach["os"] = std::env::consts::OS.into();
    reach["atlas"] = env!("CARGO_PKG_VERSION").into();
    Ok(reach)
}

fn rename(hub: &Hub, computer: Option<&str>, name: &str) -> Result<Value, Coded> {
    let name = clean_name(name);
    if name.is_empty() {
        return Err(coded(
            "invalid_argument",
            json!({"field": "name"}),
            "name is empty".into(),
        ));
    }
    let own = hub.mobile.node_id();
    let id = match computer {
        None => own.clone(),
        Some(c) if c == own || c.eq_ignore_ascii_case(&hub.computers.own_name()) => own.clone(),
        Some(c) => match hub.computers.resolve(c) {
            Ok(c) => c.id,
            // One that only reaches this computer has no row here: its device record holds the name.
            Err(e) => hub.mobile.own_device_named(c).ok_or(e)?,
        },
    };
    if id == own {
        hub.computers.edit(|f| f.name = Some(name.clone()))?;
    } else {
        hub.computers.edit(|f| {
            if let Some(c) = f.computers.iter_mut().find(|c| c.id == id) {
                c.local_name = Some(name.clone());
            }
        })?;
        // The list of who has access shows the same name.
        if hub.mobile.is_own(&id) {
            let _ = hub.mobile.rename(&id, &name);
        }
    }
    Ok(json!({"id": id, "name": name}))
}

/// The id of the computer `what` names, of those this one reaches or lets in.
fn known(hub: &Hub, what: &str) -> Result<String, Coded> {
    match hub.computers.resolve(what) {
        Ok(c) => Ok(c.id),
        Err(e) => hub.mobile.own_device_named(what).ok_or(e),
    }
}

/// Stop reaching a computer. Its access here is a separate thing ([`revoke`]).
fn remove(hub: &Hub, computer: &str) -> Result<Value, Coded> {
    let id = known(hub, computer)?;
    hub.computers.edit(|f| f.computers.retain(|c| c.id != id))?;
    hub.computers.links.forget(&id);
    Ok(json!({"id": id}))
}

/// Take a computer's access away, which cuts its live connections at once.
fn revoke(hub: &Hub, computer: &str) -> Result<Value, Coded> {
    let id = known(hub, computer)?;
    let had_access = hub.mobile.is_own(&id);
    if had_access {
        hub.mobile
            .revoke(&id)
            .map_err(|e| coded("fs.write_failed", json!({}), format!("revoking: {e}")))?;
    }
    Ok(json!({"id": id, "had_access": had_access}))
}

/// Drop the routes, forget a refusal, and dial again.
async fn retry(hub: &Arc<Hub>, computer: &str) -> Result<Value, Coded> {
    let c = hub.computers.resolve(computer)?;
    hub.computers.links.forget(&c.id);
    hub.computers.note(&c.id, |c| c.removed = false);
    link::open(hub, &c.id, "computer").await?;
    Ok(json!({"id": c.id}))
}

/// `folder_list`: the folders inside `path`, and the public origin of `path` itself.
fn folders(path: Option<&str>) -> Result<Value, String> {
    use atlas_work::worktrees::origin;
    let dir = match path.filter(|p| !p.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => dirs::home_dir().ok_or("this computer has no home folder")?,
    };
    let shown = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .filter(|(name, _)| !name.starts_with('.'))
        .collect();
    found.sort_by_cached_key(|(name, _)| name.to_lowercase());
    found.truncate(1000);
    let folders: Vec<Value> = found
        .iter()
        .map(|(name, p)| json!({"path": shown(p), "name": name, "git": p.join(".git").exists()}))
        .collect();
    let remote = origin::git_remote(&dir).and_then(|u| atlas_core::repo::key(&u));
    Ok(json!({"path": shown(&dir), "remote": remote, "folders": folders}))
}

/// One of each coded failure, for the contract fixture of reply codes.
#[cfg(test)]
pub(crate) fn samples() -> Vec<Coded> {
    vec![
        unknown("linux"),
        coded(AMBIGUOUS, json!({"computer": "linux"}), "two".into()),
        unreachable("linux", "no answer within 15s"),
        removed("linux"),
        needs_person(),
        coded(
            BAD_LINK,
            json!({"why": "self"}),
            "that is this computer".into(),
        ),
        coded(BAD_CODE, json!({"why": "bad code"}), "bad code".into()),
        coded(
            NOT_CONFIRMED,
            json!({"why": "not confirmed"}),
            "not confirmed".into(),
        ),
        coded(
            CODE_UNKNOWN,
            json!({}),
            "no computer shows that code".into(),
        ),
        coded(OFFLINE, json!({}), "no internet".into()),
        coded(OUTDATED, json!({"name": "linux"}), "update it".into()),
        coded(
            SSH,
            json!({"why": "Permission denied (publickey)."}),
            "ssh".into(),
        ),
    ]
}

#[cfg(all(test, unix))]
mod two_computers;

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(id: &str, name: &str) -> Computer {
        Computer {
            id: id.into(),
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn two_routes_to_one_id_are_one_computer_and_a_name_never_guesses() {
        let tmp = tempfile::tempdir().unwrap();
        let all = Computers::load(tmp.path());
        all.upsert(Computer {
            addrs: vec!["10.0.0.2:1".into()],
            ..computer("aaaaaaaa11", "linux")
        })
        .unwrap();
        all.upsert(Computer {
            ssh: Some("me@box".into()),
            ..computer("aaaaaaaa11", "linux")
        })
        .unwrap();
        all.upsert(computer("bbbbbbbb22", "Linux")).unwrap();
        let back = Computers::load(tmp.path());
        assert_eq!(back.all().len(), 2);
        let one = back.resolve("aaaaaaaa11").unwrap();
        assert_eq!((one.addrs.len(), one.ssh.as_deref()), (1, Some("me@box")));
        assert_eq!(back.resolve("LINUX").unwrap_err().code, AMBIGUOUS);
        assert_eq!(back.resolve("bbbbbb").unwrap().id, "bbbbbbbb22");
        assert_eq!(back.resolve("bbb").unwrap_err().code, UNKNOWN);
        assert_eq!(back.resolve("mac").unwrap_err().code, UNKNOWN);
    }
}
