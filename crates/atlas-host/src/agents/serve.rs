//! What `agent_history`, `agent_tree` and `agents_overview` answer (cap `agent_sessions`), over the shared readers
//! ([`super::reader`]): revisions, deltas, the reply cap, the `agent_session` push, and how many are worked on at
//! once. Everything here but [`answer`] and the ticker blocks, and runs on the blocking pool.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use atlas_core::progress::Coded;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::history;
use super::reader::{Budget, Entry, Readers, Stat};
use super::timeline::Timeline;
use super::tree::{self, Depth, Tree, Walk};
use super::{AgentHub, AgentStatus, State, place};
use crate::protocol::{Failure, HostCmd};
use crate::server::Hub;

/// No reply of these commands is larger.
pub const REPLY_BYTES: usize = 512 << 10;
/// Of it, what the subagents of a history may take.
const SUBAGENT_BYTES: usize = 192 << 10;
/// What of the end of a transcript is shown while the rest is still being read.
const TAIL_BYTES: u64 = 2 << 20;
/// Sessions read at once, and calls that may wait for their turn.
const AT_ONCE: usize = 2;
const WAITING: usize = 32;
/// A session asked for this recently is watched and its changes pushed, this often at most.
const WATCHED: Duration = Duration::from_secs(60);
const TICK: Duration = Duration::from_millis(500);

pub const SESSION_MISSING: &str = "agent.session_missing";
pub const SESSION_UNREADABLE: &str = "agent.session_unreadable";
pub const BUSY: &str = "agent.busy";

/// The readers of the hub and who is waiting on them.
pub struct Sessions {
    pub readers: Readers,
    gate: Semaphore,
    waiting: AtomicUsize,
    watches: Mutex<HashMap<Key, Watch>>,
    ticking: AtomicBool,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            readers: Readers::default(),
            gate: Semaphore::new(AT_ONCE),
            waiting: AtomicUsize::new(0),
            watches: Mutex::default(),
            ticking: AtomicBool::new(false),
        }
    }
}

/// A pane and, for a subagent's own conversation, its id.
type Key = (String, Option<String>);
/// A watched session with the revisions last seen of its history and its tree.
type Seen = (Key, Option<String>, Option<String>);

/// A session some client asked for: who, and the revision last seen of its history and its tree.
struct Watch {
    asked: Instant,
    conns: HashSet<u64>,
    history: Option<String>,
    tree: Option<String>,
}

fn coded(code: &'static str, pane: &str, sub: Option<&str>, message: impl Into<String>) -> Failure {
    let mut args = json!({"pane": pane});
    if let Some(sub) = sub {
        args["sub"] = json!(sub);
    }
    Coded::new(code, args, message).into()
}

/// The samples `protocol`'s golden test makes of every code here.
#[cfg(test)]
pub(crate) fn samples() -> Vec<Coded> {
    [
        coded(SESSION_MISSING, "p1", None, "no session for pane"),
        coded(SESSION_UNREADABLE, "p1", None, "s.jsonl: permission denied"),
        coded(
            BUSY,
            "p1",
            None,
            "too many sessions are being read: ask again",
        ),
    ]
    .into_iter()
    .filter_map(|f| match f {
        Failure::Coded(c) => Some(c),
        Failure::Text(_) => None,
    })
    .collect()
}

/// The pane's status and the session file hostd recorded for it: a client never names a path.
fn session_of(agents: &AgentHub, pane: &str) -> Result<(AgentStatus, PathBuf), Failure> {
    let st = agents
        .status_of(pane)
        .ok_or_else(|| coded(SESSION_MISSING, pane, None, "unknown agent pane"))?;
    let file = st
        .session_file
        .clone()
        .ok_or_else(|| coded(SESSION_MISSING, pane, None, "no session for pane"))?;
    Ok((st, file.into()))
}

fn io_failure(pane: &str, sub: Option<&str>, path: &Path, e: &std::io::Error) -> Failure {
    let code = if e.kind() == std::io::ErrorKind::NotFound {
        SESSION_MISSING
    } else {
        SESSION_UNREADABLE
    };
    coded(code, pane, sub, format!("{}: {e}", path.display()))
}

/// The last lines of a transcript, for the first reply while the whole of it is being read.
fn tail(path: &Path, len: u64) -> std::io::Result<Timeline> {
    // tree-access: omp's session file of an agent the owner runs (a crewmate's hook cannot name one: hook_auth::scrub)
    let mut file = std::fs::File::open(path)?;
    let from = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(from))?;
    let mut lines = BufReader::new(file);
    let mut line = Vec::new();
    if from > 0 {
        lines.read_until(b'\n', &mut line)?;
    }
    let mut t = Timeline::default();
    loop {
        line.clear();
        if lines.read_until(b'\n', &mut line)? == 0 {
            return Ok(t);
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&line) {
            t.add(&v, 0);
        }
    }
}

/// The items `[want.., before)`, read again from the mark before them.
fn older(path: &Path, mark: (usize, u64), before: usize) -> std::io::Result<Timeline> {
    // tree-access: omp's session file of an agent the owner runs (a crewmate's hook cannot name one: hook_auth::scrub)
    let mut file = std::fs::File::open(path)?;
    file.seek(SeekFrom::Start(mark.1))?;
    let mut lines = BufReader::new(file);
    let mut line = Vec::new();
    let mut t = Timeline::at(mark.0);
    // A little past `before`, for the results of the last calls.
    while t.total() < before + 50 {
        line.clear();
        if lines.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if let Ok(v) = serde_json::from_slice::<Value>(&line) {
            t.add(&v, 0);
        }
    }
    Ok(t)
}

/// Bytes `item` adds to a reply: itself and, for what older phones read, its copy in `messages`.
fn reply_bytes(item: &Value) -> usize {
    let whole = item.to_string().len() + 1;
    match item["kind"].as_str() {
        // The copy is the item with other keys: never longer.
        Some("user" | "assistant") => 2 * whole,
        _ => whole,
    }
}

/// The newest of `items` that fit in `room`, oldest first; a single item larger than all of it is cut.
fn fit<'a>(
    items: impl DoubleEndedIterator<Item = &'a Value>,
    limit: usize,
    room: usize,
) -> Vec<Value> {
    let mut used = 0;
    let mut out: Vec<Value> = Vec::new();
    for item in items.rev().take(limit) {
        let n = reply_bytes(item);
        if used + n > room {
            if out.is_empty() {
                let mut one = item.clone();
                // Escaping can make a byte six: a sixteenth of the room per string always fits.
                for key in ["text", "output", "detail", "intent"] {
                    if let Some(s) = one[key].as_str()
                        && s.len() > room / 16
                    {
                        let cut = (0..=room / 16).rev().find(|&i| s.is_char_boundary(i));
                        one[key] = json!(format!("{}…", &s[..cut.unwrap_or(0)]));
                    }
                }
                out.push(one);
            }
            break;
        }
        used += n;
        out.push(item.clone());
    }
    out.reverse();
    out
}

/// The root's direct subagents and a stamp of them.
fn direct(sessions: &Sessions, st: &AgentStatus, file: &Path) -> Tree {
    Walk::new(&sessions.readers, Budget::default(), Depth::Direct)
        .session(file, &st.agent, st.state, None)
}

fn subagents(tree: &Tree) -> Value {
    let mut list = tree::direct_children(&tree.render());
    let mut size: usize = list.iter().map(|s| s.to_string().len()).sum();
    for s in list.iter_mut().rev() {
        if size <= SUBAGENT_BYTES {
            break;
        }
        size -= s["report"].as_str().map_or(0, str::len);
        s["report"] = Value::Null;
    }
    list.truncate(SUBAGENT_BYTES / 128);
    Value::Array(list)
}

/// A history to answer about: its reader, the revision it is at, and the subagents of the root's.
struct Current {
    path: PathBuf,
    stat: Stat,
    entry: Arc<Mutex<Entry>>,
    reading: bool,
    subs: Option<Tree>,
    subs_stamp: u64,
}

impl Current {
    fn rev(&self) -> String {
        if self.reading {
            return String::new();
        }
        let e = self.entry.lock();
        let version = e.timeline.as_ref().map_or(0, |t| t.version);
        format!("{:x}.{version}.{:x}", e.epoch, self.subs_stamp)
    }
}

fn current(
    sessions: &Sessions,
    agents: &AgentHub,
    pane: &str,
    sub: Option<&str>,
) -> Result<Current, Failure> {
    let (st, file) = session_of(agents, pane)?;
    let path: PathBuf = match sub {
        Some(name) => tree::subagent_file(&file.to_string_lossy(), name)
            .map_err(|e| coded(SESSION_MISSING, pane, sub, e))?
            .into(),
        None => file.clone(),
    };
    // tree-access: omp's session file of an agent the owner runs (a crewmate's hook cannot name one: hook_auth::scrub)
    let stat = Stat::of(&std::fs::metadata(&path).map_err(|e| io_failure(pane, sub, &path, &e))?);
    let (entry, reading) = sessions
        .readers
        .refresh(&path, stat, true, &mut Budget::default())
        .map_err(|e| io_failure(pane, sub, &path, &e))?;
    let subs = sub.is_none().then(|| direct(sessions, &st, &file));
    let subs_stamp = subs.as_ref().map_or(0, Tree::stamp_of_children);
    Ok(Current {
        path,
        stat,
        entry,
        reading,
        subs,
        subs_stamp,
    })
}

/// `epoch.version.subagents` of a revision this hostd wrote.
fn parse_rev(rev: &str) -> Option<(u64, u64, u64)> {
    let mut p = rev.split('.');
    let out = (
        u64::from_str_radix(p.next()?, 16).ok()?,
        p.next()?.parse().ok()?,
        u64::from_str_radix(p.next()?, 16).ok()?,
    );
    p.next().is_none().then_some(out)
}

/// The `limit` items before item `before`, from memory or read again from the file.
fn range_reply(
    path: &Path,
    timeline: &Timeline,
    before: usize,
    limit: usize,
    room: usize,
) -> std::io::Result<Value> {
    let want = before.saturating_sub(limit);
    let replay;
    let from = if want >= timeline.since(0).0 {
        timeline
    } else {
        replay = older(path, timeline.mark_before(want), before)?;
        &replay
    };
    let (first, kept) = from.since(want);
    let kept: Vec<&Value> = kept.take(before.saturating_sub(first)).collect();
    let items = fit(kept.into_iter(), limit, room);
    let start = before - items.len();
    Ok(
        json!({"messages": history::messages(&items), "items": items,
              "truncated": start > 0, "start": start}),
    )
}

#[allow(clippy::too_many_arguments)]
fn history_reply(
    sessions: &Sessions,
    agents: &AgentHub,
    pane: &str,
    sub: Option<&str>,
    limit: usize,
    rev: Option<&str>,
    before: Option<usize>,
) -> Result<Value, Failure> {
    let cur = current(sessions, agents, pane, sub)?;
    let now = cur.rev();
    let limit = limit.min(1000);
    // Drawn before the entry is locked: the root's subagents lock it too.
    let seen = rev.and_then(parse_rev);
    let subs = (before.is_none() && seen.is_none_or(|(_, _, s)| s != cur.subs_stamp))
        .then(|| cur.subs.as_ref().map(subagents))
        .flatten();
    let room = REPLY_BYTES - 4096 - subs.as_ref().map_or(0, |s| s.to_string().len());

    let preview;
    let entry = cur.entry.lock();
    let timeline = if cur.reading {
        preview =
            tail(&cur.path, cur.stat.len).map_err(|e| io_failure(pane, sub, &cur.path, &e))?;
        &preview
    } else if let Some(t) = &entry.timeline {
        t
    } else {
        return Err(coded(
            BUSY,
            pane,
            sub,
            "the session is being read: ask again",
        ));
    };
    // Nothing new: said before anything of the transcript is looked at.
    if let Some((epoch, version, stamp)) = seen.filter(|_| !cur.reading && before.is_none())
        && (epoch, version, stamp) == (entry.epoch, timeline.version, cur.subs_stamp)
    {
        return Ok(json!({"unchanged": true, "rev": now}));
    }
    let title = timeline.title.clone().or_else(|| {
        if cur.reading {
            history::title(&cur.path.to_string_lossy())
        } else {
            entry.head_title.clone()
        }
    });
    let total = timeline.total();

    if let Some(before) = before.filter(|_| !cur.reading) {
        let mut v = range_reply(&cur.path, timeline, before.min(total), limit, room)
            .map_err(|e| io_failure(pane, sub, &cur.path, &e))?;
        v["title"] = json!(title);
        v["rev"] = json!(now);
        v["total"] = json!(total);
        return Ok(v);
    }

    // Only what changed, when the client's revision is still known.
    if let Some((_, version, _)) = seen.filter(|s| !cur.reading && s.0 == entry.epoch)
        && let Some(from) = timeline.changed_since(version)
        && from >= timeline.since(0).0
    {
        let (from, changed) = timeline.since(from);
        let changed: Vec<&Value> = changed.collect();
        if changed.iter().map(|i| reply_bytes(i)).sum::<usize>() <= room {
            let mut v = json!({"rev": now, "from": from, "items": changed, "total": total});
            if let Some(t) = title {
                v["title"] = json!(t);
            }
            if let Some(s) = subs {
                v["subagents"] = s;
            }
            return Ok(v);
        }
    }

    let (_, kept) = timeline.since(0);
    let items = fit(kept, limit, room);
    let start = total - items.len();
    let mut v = json!({"messages": history::messages(&items), "items": items, "title": title,
                       "truncated": start > 0, "rev": now, "total": total, "start": start});
    if cur.reading {
        v["reading"] = json!(true);
        v["truncated"] = json!(true);
    }
    if let Some(s) = subs.or_else(|| cur.subs.as_ref().map(subagents)) {
        v["subagents"] = s;
    }
    Ok(v)
}

/// The whole tree of a pane with the root's title, gathered.
fn gather(sessions: &Sessions, agents: &AgentHub, pane: &str) -> Result<Tree, Failure> {
    let (st, file) = session_of(agents, pane)?;
    let mut tree = Walk::new(&sessions.readers, Budget::default(), Depth::All)
        .session(&file, &st.agent, st.state, None);
    let kept = sessions.readers.peek(&file).and_then(|e| {
        let e = e.lock();
        e.is_read().then(|| e.head_title.clone())
    });
    tree.title = kept.unwrap_or_else(|| history::title(&file.to_string_lossy()));
    Ok(tree)
}

/// Cut what a tree too large for one reply says of finished agents, then of all of them.
fn shrink(v: &mut Value) {
    let size = |v: &Value| v.to_string().len();
    for everyone in [false, true] {
        for key in ["recent", "report", "task"] {
            if size(v) <= REPLY_BYTES - 256 {
                return;
            }
            for n in v["nodes"].as_array_mut().into_iter().flatten().skip(1) {
                if everyone || n["status"] != "running" {
                    n[key] = if key == "recent" {
                        json!([])
                    } else {
                        Value::Null
                    };
                }
            }
        }
    }
    if let Some(nodes) = v["nodes"].as_array_mut() {
        nodes.truncate(600);
        v["truncated"] = json!(true);
    }
}

fn tree_reply(
    sessions: &Sessions,
    agents: &AgentHub,
    pane: &str,
    rev: Option<&str>,
) -> Result<Value, Failure> {
    let tree = gather(sessions, agents, pane)?;
    let now = format!("{:x}", tree.stamp());
    if rev == Some(now.as_str()) && !tree.reading {
        return Ok(json!({"unchanged": true, "rev": now}));
    }
    let mut v = tree.render();
    shrink(&mut v);
    v["rev"] = json!(now);
    if tree.reading {
        v["reading"] = json!(true);
    }
    Ok(v)
}

impl AgentHub {
    /// What the agent of `pane` last said, unless its session ended or its program exited.
    pub(crate) fn live_status(&self, pane: &str) -> Option<AgentStatus> {
        if self.ended.lock().contains(pane) {
            return None;
        }
        self.status_of(pane)
    }

    /// The helpers of `st`'s session that still run. `None`: its files were not all read, so nothing can be said.
    pub(crate) fn helpers_running(&self, st: &AgentStatus) -> Option<usize> {
        let Some(file) = st.session_file.as_deref() else {
            return Some(0);
        };
        let tree = Walk::new(&self.sessions.readers, Budget::default(), Depth::Listed).session(
            Path::new(file),
            &st.agent,
            st.state,
            None,
        );
        (!tree.reading).then(|| tree.counts()[0])
    }
}

/// The repository (its main checkout's folder) and, in a linked worktree, the worktree's folder.
fn place_of(dir: &str) -> (Option<String>, Option<String>) {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let dir = Path::new(dir);
    let Some(root) = place::checkout(dir) else {
        return (name(dir), None);
    };
    match place::main_checkout(&root) {
        Some(main) if main != root => (name(&main), name(&root)),
        _ => (name(&root), None),
    }
}

/// Every live agent of this computer, from the root transcript of each and the files of its subagents.
fn overview_reply(sessions: &Sessions, agents: &AgentHub, rev: Option<&str>) -> Value {
    let approvals: HashSet<String> = agents
        .pending_approvals()
        .iter()
        .filter_map(|a| a["pane_key"].as_str().map(str::to_string))
        .collect();
    let mut panes: Vec<(String, AgentStatus)> = agents.live();
    panes.sort_by(|a, b| a.0.cmp(&b.0));
    let list: Vec<Value> = panes
        .into_iter()
        .map(|(pane, st)| {
            let dir = st.work_dir.as_deref().or(st.cwd.as_deref());
            let (project, worktree) = dir.map_or((None, None), place_of);
            let needs = if approvals.contains(&pane) || st.state == State::Blocked {
                Some("approval")
            } else {
                (st.state == State::Waiting).then_some("question")
            };
            let mut a = json!({
                "pane": pane, "agent": st.agent, "title": st.title, "project": project,
                "worktree": worktree, "state": st.state, "since_ms": st.state_started_at,
                "model": st.model, "now": null,
                "last": st.last_message.as_deref().map(|m| {
                    m.trim().chars().take(200).collect::<String>()
                }),
                "needs": needs, "subs": {"running": 0, "waiting": 0, "done": 0, "failed": 0},
            });
            let Some(file) = st.session_file.as_deref() else {
                return a;
            };
            let tree = Walk::new(&sessions.readers, Budget::default(), Depth::Listed).session(
                Path::new(file),
                &st.agent,
                st.state,
                None,
            );
            let [running, waiting, done, failed] = tree.counts();
            a["subs"] =
                json!({"running": running, "waiting": waiting, "done": done, "failed": failed});
            if tree.reading {
                a["reading"] = json!(true);
            }
            if let Some(e) = sessions.readers.peek(Path::new(file)) {
                let e = e.lock();
                let h = e.sum.headline();
                if a["title"].is_null() {
                    a["title"] = json!(e.head_title);
                }
                if let Some(m) = h.model {
                    a["model"] = json!(m);
                }
                if st.state == State::Working {
                    a["now"] = json!(h.now);
                }
                if !tree.reading {
                    a["figures"] =
                        json!({"cost": h.cost, "tokens": h.tokens, "active_ms": h.active_ms});
                }
            }
            a
        })
        .collect();
    let mut h = DefaultHasher::new();
    Value::Array(list.clone()).to_string().hash(&mut h);
    let now = format!("{:x}", h.finish());
    if rev == Some(now.as_str()) {
        return json!({"unchanged": true, "rev": now});
    }
    let mut v = json!({"rev": now, "agents": list});
    let mut over = v.to_string().len().saturating_sub(REPLY_BYTES);
    // Hundreds of agents: their last words go first.
    for a in v["agents"].as_array_mut().into_iter().flatten() {
        if over == 0 {
            break;
        }
        over = over.saturating_sub(a["last"].as_str().map_or(0, str::len));
        a["last"] = Value::Null;
    }
    v
}

/// Answer one of the three commands for connection `conn`, off the runtime, a few at a time. `gone` says the client
/// left while the call waited for its turn: it is then not worked on.
pub(crate) async fn answer(
    hub: &Arc<Hub>,
    cmd: HostCmd,
    conn: u64,
    gone: impl Fn() -> bool,
) -> Result<Value, Failure> {
    let sessions = &hub.agents.sessions;
    let pane = match &cmd {
        HostCmd::AgentTree { pane, .. } | HostCmd::AgentHistory { pane, .. } => pane.clone(),
        _ => String::new(),
    };
    if sessions.waiting.fetch_add(1, Ordering::SeqCst) >= WAITING {
        sessions.waiting.fetch_sub(1, Ordering::SeqCst);
        return Err(coded(
            BUSY,
            &pane,
            None,
            "too many sessions are being read: ask again",
        ));
    }
    let permit = sessions.gate.acquire().await;
    sessions.waiting.fetch_sub(1, Ordering::SeqCst);
    let _permit = permit.map_err(|e| Failure::from(e.to_string()))?;
    if gone() {
        return Err("the client left".into());
    }
    let agents = hub.agents.clone();
    let done = tokio::task::spawn_blocking(move || {
        let sessions = &agents.sessions;
        match &cmd {
            HostCmd::AgentTree { pane, rev } => {
                let v = tree_reply(sessions, &agents, pane, rev.as_deref());
                (v, rev.as_ref().map(|_| (pane.clone(), None, true)))
            }
            HostCmd::AgentHistory {
                pane,
                limit,
                sub,
                rev,
                before,
            } => {
                let sub = sub.as_deref();
                let v = history_reply(
                    sessions,
                    &agents,
                    pane,
                    sub,
                    *limit,
                    rev.as_deref(),
                    *before,
                );
                let watch = rev.as_ref().filter(|_| before.is_none());
                (
                    v,
                    watch.map(|_| (pane.clone(), sub.map(str::to_string), false)),
                )
            }
            HostCmd::AgentsOverview { rev } => {
                (Ok(overview_reply(sessions, &agents, rev.as_deref())), None)
            }
            _ => (Err("not a session command".into()), None),
        }
    })
    .await
    .map_err(|e| Failure::from(e.to_string()))?;
    let (reply, watch) = done;
    if let (Ok(v), Some((pane, sub, tree))) = (&reply, watch) {
        let rev = v["rev"].as_str().unwrap_or_default().to_string();
        watched(hub, conn, (pane, sub), tree, rev);
    }
    reply
}

/// Remember that `conn` asked for a session, and start the ticker if it is not running.
fn watched(hub: &Arc<Hub>, conn: u64, key: Key, tree: bool, rev: String) {
    let sessions = &hub.agents.sessions;
    {
        let mut watches = sessions.watches.lock();
        let w = watches.entry(key).or_insert_with(|| Watch {
            asked: Instant::now(),
            conns: HashSet::new(),
            history: None,
            tree: None,
        });
        w.asked = Instant::now();
        w.conns.insert(conn);
        *(if tree { &mut w.tree } else { &mut w.history }) = Some(rev);
    }
    if !sessions.ticking.swap(true, Ordering::SeqCst) {
        tokio::spawn(tick(Arc::downgrade(hub)));
    }
}

/// Push `agent_session` for each watched session that changed; ends when nothing is watched.
async fn tick(hub: std::sync::Weak<Hub>) {
    loop {
        tokio::time::sleep(TICK).await;
        let Some(hub) = hub.upgrade() else { return };
        let sessions = &hub.agents.sessions;
        let watched: Vec<Seen> = {
            let live = hub.subscribers.lock();
            let mut watches = sessions.watches.lock();
            watches.retain(|_, w| {
                w.conns.retain(|c| live.contains_key(c));
                w.asked.elapsed() < WATCHED && !w.conns.is_empty()
            });
            if watches.is_empty() {
                sessions.ticking.store(false, Ordering::SeqCst);
                return;
            }
            watches
                .iter()
                .map(|(k, w)| (k.clone(), w.history.clone(), w.tree.clone()))
                .collect()
        };
        let agents = hub.agents.clone();
        let changed = tokio::task::spawn_blocking(move || {
            let sessions = &agents.sessions;
            let mut changed = Vec::new();
            for (key, history, tree) in watched {
                let (pane, sub) = (&key.0, key.1.as_deref());
                let history_now = history.as_ref().and_then(|seen| {
                    let now = current(sessions, &agents, pane, sub).ok()?.rev();
                    (!now.is_empty() && &now != seen).then_some(now)
                });
                let tree_now = tree.as_ref().and_then(|seen| {
                    let now = format!("{:x}", gather(sessions, &agents, pane).ok()?.stamp());
                    (&now != seen).then_some(now)
                });
                if history_now.is_some() || tree_now.is_some() {
                    changed.push((key, history_now, tree_now));
                }
            }
            changed
        })
        .await
        .unwrap_or_default();
        for (key, history, tree) in changed {
            let conns = {
                let mut watches = sessions.watches.lock();
                let Some(w) = watches.get_mut(&key) else {
                    continue;
                };
                if history.is_some() {
                    w.history.clone_from(&history);
                }
                if tree.is_some() {
                    w.tree.clone_from(&tree);
                }
                w.conns.clone()
            };
            let mut ev = json!({"ev": "agent_session", "pane": key.0, "rev": history.or(tree)});
            if let Some(sub) = &key.1 {
                ev["sub"] = json!(sub);
            }
            let line = ev.to_string();
            let live = hub.subscribers.lock();
            for c in conns {
                if let Some(out) = live.get(&c) {
                    let _ = out.send(line.clone());
                }
            }
        }
    }
}
