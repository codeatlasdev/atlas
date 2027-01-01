//! The computer's half of `my_work`: this hostd holds the connection to each crew server it has a way to (SSH, or the
//! server added as one of the person's computers), so that it works with the window closed; says there what its agents
//! do in that server's projects, and carries the messages both ways. It only dials out. The other half is
//! [`super::far`].
//!
//! It calls every [`BUSY`] while a crewmate of the server works in a project an agent here works in and something runs or
//! a message is on its way, else every [`IDLE`] (60 calls an hour), and at once when an agent here starts, ends or sends.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use atlas_core::heavy::now_ms;
use atlas_core::repo::keys_of;
use serde_json::{Value, json};

use crate::HostClient;

use super::directory::{self, Row};
use super::far::{self, Answer, Carried, Entry, Mate, Receipt, Work};
use super::send::{Sender, put};
use super::store::{Party, State, Store};
use super::{Put, crewmates, end};
use crate::server::Hub;

const BUSY: Duration = Duration::from_secs(5);
const IDLE: Duration = Duration::from_secs(60);
/// A computer that is no crew server, or whose Atlas has no `my_work`, is asked again this much later.
const NOT_A_SERVER: Duration = Duration::from_secs(600);
/// Events this close together make one call.
const SETTLE: Duration = Duration::from_millis(300);

/// How long until the next call.
fn pause(mates: bool, running: bool) -> Duration {
    if mates && running { BUSY } else { IDLE }
}

const PREFIX: &str = "server:";

/// What this hostd last heard of one crew server.
#[derive(Clone, Default)]
pub(super) struct Known {
    name: String,
    /// The projects its crewmates and groups work in: nothing else is said to it.
    projects: Vec<String>,
    mates: Vec<Mate>,
    up: bool,
    /// When it is called again; `None`: now.
    next: Option<Instant>,
    /// The connection to a server that is one of the person's computers (an SSH one is [`crate::crew::relay`]'s).
    client: Option<HostClient>,
    /// Why it is told nothing: `members`, `older`, `unreachable` or `no_crewmate`.
    why: Option<&'static str>,
    /// What came from it and was not taken, to be said once.
    refused: Vec<Receipt>,
}

fn prefix(host: &str) -> String {
    format!("{PREFIX}{host}:")
}

/// The id space of the messages that came from `host`.
fn came_from(host: &str) -> String {
    format!("srv:{host}:")
}

fn row(host: &str, server: &str, m: &Mate, up: bool) -> Row {
    Row {
        name: format!("{}@{}", m.name, far::suffix(server)),
        key: format!("{}{}", prefix(host), m.id),
        engine: m.engine.clone(),
        worktree: String::new(),
        cwd: String::new(),
        state: match m.state.as_str() {
            _ if !up => "off",
            "idle" => "idle",
            "working" => "working",
            "waiting" => "waiting",
            "paused" => "paused",
            _ => "unknown",
        },
        now: m.title.clone(),
        needs: None,
        level: m.level,
        pane: None,
        pty: None,
        conversation: None,
        draft: false,
        crewmate: Some(m.id.clone()),
        title: m.title.clone(),
        since: 0,
        far: Some(Box::new(directory::Far {
            computer: server.to_string(),
            keys: m.projects.clone(),
            files: Vec::new(),
            off_since: None,
        })),
    }
}

/// The crewmates of the servers, as entries of this computer's directory.
pub(super) fn rows(hub: &Hub) -> Vec<Row> {
    hub.mail
        .servers
        .lock()
        .iter()
        .flat_map(|(host, k)| k.mates.iter().map(|m| row(host, &k.name, m, k.up)))
        .collect()
}

/// The servers there is a way to, as `(id, name)`: those of the crew registry reached over SSH, then the person's
/// computers (only those that turn out to be crew servers are told anything).
fn targets(hub: &Hub) -> Vec<(String, String)> {
    let mut out = hub.crew_relay.ssh_servers();
    for c in hub.computers.all() {
        if !c.removed && !out.iter().any(|(id, _)| *id == c.id) {
            out.push((c.id.clone(), c.shown().to_string()));
        }
    }
    out
}

/// For `atlas agent crew`: each server and why it is not told, if it is not. `no_link`: joined by invite, whose key
/// is the app's, so this hostd has no way to it
/// until the person adds it as one of their computers.
pub(super) fn servers(hub: &Hub, store: &Store, keys: &[String]) -> Value {
    let ssh = hub.crew_relay.ssh_servers();
    let invited: Vec<(String, String)> = crate::crew::relay::registered(&hub.crew_relay.registry)
        .into_iter()
        .filter_map(|(key, name)| Some((key.strip_prefix("iroh:")?.to_string(), name)))
        .collect();
    let known = hub.mail.servers.lock();
    let targets = targets(hub);
    let mut list = Vec::new();
    for (id, name) in &targets {
        let k = known.get(id);
        // A computer that is no crew server is not one of these.
        let crew = ssh.iter().any(|(h, _)| h == id) || invited.iter().any(|(h, _)| h == id);
        if !crew && k.is_none_or(|k| k.why == Some("older")) {
            continue;
        }
        let off = keys
            .iter()
            .any(|key| store.crew_hidden.contains(key) || store.off_at(id, key));
        let why = if off {
            Some("off")
        } else {
            k.map_or(Some("unreachable"), |k| k.why)
        };
        list.push(json!({"server": id, "name": name, "on": !off, "why": why}));
    }
    for (node, name) in invited {
        if !targets.iter().any(|(id, _)| *id == node) {
            list.push(json!({"server": node, "name": name, "on": false, "why": "no_link"}));
        }
    }
    Value::Array(list)
}

/// An agent of this computer that works in a project with a key, and those keys.
type Local = (Row, Vec<String>);

fn locals(hub: &Hub) -> Vec<Local> {
    hub.mail.with(hub, |store| {
        directory::rows(hub, store, None)
            .into_iter()
            .filter(|r| r.crewmate.is_none() && r.far.is_none())
            .filter_map(|r| {
                let keys = keys_of(r.cwd.as_ref());
                let off = keys.iter().any(|k| store.crew_hidden.contains(k));
                (!keys.is_empty() && !off).then_some((r, keys))
            })
            .collect()
    })
}

/// A title is the agent's own words: a folder of this computer in it has the person's user name.
fn scrub(text: &str) -> String {
    match dirs::home_dir() {
        Some(home) => text.replace(&*home.to_string_lossy(), "~"),
        None => text.to_string(),
    }
}

fn computer(hub: &Hub) -> far::Computer {
    far::Computer {
        id: if hub.mobile.usable() {
            hub.mobile.node_id()
        } else {
            crate::server::hostname()
        },
        name: hub.computers.own_name(),
    }
}

/// What is said to `host` now, and the keys of the rows it is told of.
fn work(hub: &Hub, host: &str, known: &Known, locals: &[Local]) -> (Work, Vec<String>) {
    let shown: Vec<(&Row, Vec<String>)> = hub.mail.with(hub, |store| {
        locals
            .iter()
            .filter(|(_, keys)| !keys.iter().any(|k| store.off_at(host, k)))
            .filter_map(|(r, keys)| {
                let keys: Vec<String> = keys
                    .iter()
                    .filter(|k| known.projects.contains(k))
                    .cloned()
                    .collect();
                (!keys.is_empty()).then_some((r, keys))
            })
            .collect()
    });
    let sees = shown.iter().map(|(r, _)| r.key.clone()).collect();
    let agents = shown
        .into_iter()
        .filter_map(|(r, projects)| {
            let mut e: Entry = serde_json::from_value(crewmates::view(r, "", true)).ok()?;
            e.title = scrub(&e.title);
            e.projects = projects;
            Some(e)
        })
        .collect();
    let prefix = prefix(host);
    let from = came_from(host);
    let (mail, mut receipts) = hub.mail.with(hub, |store| {
        let now = now_ms();
        let mail = store
            .messages
            .values()
            .filter(|m| m.state == State::Waiting && m.expires_at > now)
            .filter(|m| !store.quiet || m.from.is_person())
            .filter_map(|m| {
                let to = m.to.key.as_deref()?.strip_prefix(&prefix)?;
                Some(Carried {
                    id: m.id.clone(),
                    from: m.from.name.clone(),
                    mate: if to == super::PERSON { "" } else { to }.into(),
                    to: String::new(),
                    text: m.text.clone(),
                    ask: m.kind == super::Kind::Ask,
                    reply_to: far::their_id(store, m.reply_to.as_deref(), &from),
                    read_only: m.read_only,
                })
            })
            .collect();
        (mail, far::receipts(store, &from))
    });
    receipts.extend(known.refused.iter().cloned());
    let work = Work {
        computer: computer(hub),
        agents,
        mail,
        receipts,
    };
    (work, sees)
}

/// Put what `host` carried for the agents here; what was not taken comes back.
fn take_mail(
    hub: &Hub,
    host: &str,
    server: &str,
    mates: &[Mate],
    sees: &[String],
    mail: Vec<Carried>,
) -> Vec<Receipt> {
    let from = came_from(host);
    let mut refused = Vec::new();
    for c in mail {
        let sender = if c.mate.is_empty() {
            Sender::Far(
                Party {
                    name: format!("{}@{}", super::PERSON, far::suffix(server)),
                    key: Some(format!("{}{}", prefix(host), super::PERSON)),
                },
                sees.to_vec(),
            )
        } else {
            // What it may do without asking is what the server said of it; unknown is the least.
            let mate = mates.iter().find(|m| m.id == c.mate).cloned();
            let mate = mate.unwrap_or_else(|| Mate {
                id: c.mate.clone(),
                name: c.from.clone(),
                ..Default::default()
            });
            Sender::Crewmate(Box::new(row(host, server, &mate, true)), sees.to_vec())
        };
        let message = Put {
            to: c.reply_to.is_none().then(|| c.to.clone()),
            text: c.text,
            ask: c.ask,
            // An answer to what was asked is taken as a crewmate's answer here is.
            read_only: c.reply_to.is_some(),
            reply_to: c.reply_to,
            client_id: Some(format!("{from}{}", c.id)),
            ..Default::default()
        };
        if let Err(e) = put(hub, sender, message) {
            let why = far::reason_of(&e);
            // Passes: it is tried again.
            if why != "quiet" {
                refused.push(Receipt {
                    id: c.id,
                    state: "refused".into(),
                    why: Some(why),
                });
            }
        }
    }
    refused
}

/// Keep what `host` answered. A project it wants that it was not told of is told at once.
#[allow(clippy::too_many_arguments)]
fn heard(
    hub: &Hub,
    host: &str,
    server: &str,
    projects: Vec<String>,
    mates: Vec<Mate>,
    why: Option<&'static str>,
    refused: Vec<Receipt>,
    next: Instant,
) {
    let mut servers = hub.mail.servers.lock();
    let k = servers.entry(host.to_string()).or_default();
    let changed = k.projects != projects;
    k.name = server.to_string();
    k.projects = projects;
    k.mates = mates;
    k.up = true;
    k.why = why;
    k.refused = refused;
    k.next = Some(next);
    drop(servers);
    if changed {
        hub.mail.wake.notify_one();
    }
}

fn took(hub: &Hub, host: &str, server: &str, sees: &[String], locals: &[Local], answer: Answer) {
    let mine: Vec<&String> = locals.iter().flat_map(|(_, keys)| keys).collect();
    // Only the crewmates of a project an agent here works in are listed.
    let mut mates = answer.crewmates;
    mates.retain(|m| m.projects.iter().any(|p| mine.contains(&p)));
    let why = match answer.why.as_deref() {
        Some("members") => Some("members"),
        _ if mates.is_empty() => Some("no_crewmate"),
        _ => None,
    };
    let prefix = prefix(host);
    let projects = answer.projects;
    if !answer.accepting {
        let next = Instant::now() + IDLE;
        heard(hub, host, server, projects, mates, why, Vec::new(), next);
        // Nothing waits for a server that would show it to others.
        hub.mail.with(hub, |store| {
            let waiting: Vec<String> = store
                .messages
                .values()
                .filter(|m| m.state == State::Waiting)
                .filter(|m| m.to.key.as_deref().is_some_and(|k| k.starts_with(&prefix)))
                .map(|m| m.id.clone())
                .collect();
            for id in waiting {
                end(hub, store, &id, State::Refused, Some("members"));
            }
        });
        return;
    }
    let refused = take_mail(hub, host, server, &mates, sees, answer.mail);
    hub.mail.with(hub, |store| {
        far::apply(hub, store, &prefix, &answer.receipts);
    });
    let busy = running(hub, host, &mates, locals);
    let next = Instant::now() + pause(!mates.is_empty(), busy);
    heard(hub, host, server, projects, mates, why, refused, next);
}

/// `host` was not told this round.
fn missed(hub: &Hub, host: &str, server: &str, why: &'static str, again: Duration) {
    let mut servers = hub.mail.servers.lock();
    let k = servers.entry(host.to_string()).or_default();
    k.name = server.to_string();
    k.up = false;
    k.why = Some(why);
    k.next = Some(Instant::now() + again);
    if why == "older" {
        k.mates.clear();
        k.projects.clear();
    }
}

/// The connection to `host`: `Ok(None)` when what answers there takes no `my_work`.
async fn link(hub: &Arc<Hub>, host: &str, ssh: bool) -> Result<Option<HostClient>, ()> {
    if ssh {
        return hub.crew_relay.link(host, far::CAP).await;
    }
    let kept = hub
        .mail
        .servers
        .lock()
        .get(host)
        .and_then(|k| k.client.clone());
    if let Some(client) = kept
        && tokio::time::timeout(Duration::ZERO, client.closed())
            .await
            .is_err()
    {
        return Ok(Some(client));
    }
    let stream = crate::computers::link::open(hub, host, "computer")
        .await
        .map_err(drop)?;
    let (client, info) = stream.client();
    if !crate::upgrade::caps_of(&info).contains(&far::CAP) {
        return Ok(None);
    }
    hub.mail
        .servers
        .lock()
        .entry(host.to_string())
        .or_default()
        .client = Some(client.clone());
    Ok(Some(client))
}

async fn tell(hub: &Arc<Hub>, host: String, server: String, ssh: bool, locals: Arc<Vec<Local>>) {
    let client = match link(hub, &host, ssh).await {
        Ok(Some(client)) => client,
        Ok(None) => {
            let again = if ssh { IDLE } else { NOT_A_SERVER };
            return missed(hub, &host, &server, "older", again);
        }
        // Nothing was sent: asking again costs nothing over SSH, and a dial for a computer.
        Err(()) => {
            let again = if ssh { BUSY } else { IDLE };
            return missed(hub, &host, &server, "unreachable", again);
        }
    };
    let known = hub
        .mail
        .servers
        .lock()
        .get(&host)
        .cloned()
        .unwrap_or_default();
    let (shared, h, l) = (hub.clone(), host.clone(), locals.clone());
    let Ok((work, sees)) = tokio::task::spawn_blocking(move || work(&shared, &h, &known, &l)).await
    else {
        return;
    };
    let answer = match client.call("my_work", json!(work)).await {
        Ok(v) => serde_json::from_value::<Answer>(v).ok(),
        Err(_) => None,
    };
    let Some(answer) = answer else {
        return missed(hub, &host, &server, "unreachable", IDLE);
    };
    let shared = hub.clone();
    let _ =
        tokio::task::spawn_blocking(move || took(&shared, &host, &server, &sees, &locals, answer))
            .await;
}

/// Whether something runs here or there, or a message is on its way to or from `host`.
fn running(hub: &Hub, host: &str, mates: &[Mate], locals: &[Local]) -> bool {
    let runs = |state: &str| matches!(state, "working" | "waiting");
    if locals.iter().any(|(r, _)| runs(r.state)) || mates.iter().any(|m| runs(&m.state)) {
        return true;
    }
    let prefix = prefix(host);
    let ours = |p: &Party| p.key.as_deref().is_some_and(|k| k.starts_with(&prefix));
    hub.mail.with(hub, |store| {
        store
            .messages
            .values()
            .any(|m| m.open() && (ours(&m.from) || ours(&m.to)))
    })
}

/// Tell each server when it is due, or at once when something happened here.
pub(super) async fn run(hub: Weak<Hub>) {
    let Some(wake) = hub.upgrade().map(|h| h.mail.wake.clone()) else {
        return;
    };
    loop {
        let now = tokio::select! {
            () = tokio::time::sleep(BUSY / 5) => false,
            () = wake.notified() => {
                tokio::time::sleep(SETTLE).await;
                true
            }
        };
        let Some(hub) = hub.upgrade() else { return };
        // A hostd that takes over or hands over says nothing: one of the two owns the mail.
        if hub.chat.held()
            || hub.lab.is_some()
            || hub.handing.load(std::sync::atomic::Ordering::SeqCst)
        {
            continue;
        }
        let ssh = hub.crew_relay.ssh_servers();
        let mut due = targets(&hub);
        {
            let mut known = hub.mail.servers.lock();
            known.retain(|host, _| due.iter().any(|(h, _)| h == host));
            let at = Instant::now();
            due.retain(|(host, _)| {
                known.get(host).is_none_or(|k| {
                    // An event is no reason to dial a computer that is no server.
                    let early = now && k.why != Some("older");
                    early || k.next.is_none_or(|next| next <= at)
                })
            });
        }
        if due.is_empty() {
            continue;
        }
        let shared = hub.clone();
        let Ok(locals) = tokio::task::spawn_blocking(move || locals(&shared)).await else {
            continue;
        };
        let locals = Arc::new(locals);
        let mut set = tokio::task::JoinSet::new();
        for (host, server) in due {
            let (hub, locals) = (hub.clone(), locals.clone());
            let ssh = ssh.iter().any(|(h, _)| *h == host);
            set.spawn(async move { tell(&hub, host, server, ssh, locals).await });
        }
        set.join_all().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // What a computer with nothing running costs a server: 60 calls an hour.
    #[test]
    fn an_idle_computer_calls_once_a_minute() {
        for (mates, running) in [(false, false), (false, true), (true, false)] {
            assert_eq!(pause(mates, running), Duration::from_secs(60));
        }
        assert_eq!(pause(true, true), Duration::from_secs(5));
    }
}
