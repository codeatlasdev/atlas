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

use atlas_core::clock::Clock;

use atlas_core::progress::Coded;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::sync::Semaphore;

use super::history;
use super::reader::{Budget, Entry, GLANCE, Readers, Stat};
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
/// What the overview may read on its own thread, over all the agents of one request: it waits for no first read.
const GLANCE_BYTES: u64 = 256 << 10;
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
    clock: Clock,
}

impl Default for Sessions {
    fn default() -> Self {
        Self::with_clock(Clock::default())
    }
}

impl Sessions {
    pub fn with_clock(clock: Clock) -> Self {
        Self {
            readers: Readers::with_clock(clock.clone()),
            gate: Semaphore::new(AT_ONCE),
            waiting: AtomicUsize::new(0),
            watches: Mutex::default(),
            ticking: AtomicBool::new(false),
            clock,
        }
    }
}

/// A pane and, for a subagent's own conversation, its id.
type Key = (String, Option<String>);

/// A session some client asked for.
struct Watch {
    asked: Instant,
    conns: HashMap<u64, Seen>,
}

/// The revisions one connection has of a session's history and tree: its own, so that what one client just read
/// is still pushed to another.
#[derive(Clone, Default)]
struct Seen {
    history: Option<String>,
    tree: Option<String>,
}

impl AgentHub {
    /// A hub whose session readers tell time by `clock` (tests drive it by hand).
    pub(crate) fn with_clock(clock: atlas_core::clock::Clock) -> Self {
        Self {
            sessions: Sessions::with_clock(clock),
            ..Self::default()
        }
    }

    /// The panes whose agent still runs: neither its session ended nor its program exited.
    pub(crate) fn live(&self) -> Vec<(String, AgentStatus)> {
        self.panes
            .lock()
            .iter()
            .filter(|(_, st)| !st.ended)
            .map(|(pane, st)| (pane.clone(), st.clone()))
            .collect()
    }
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
    let mut file = crate::fs::open_regular(path)?;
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
    let mut file = crate::fs::open_regular(path)?;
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
    let mut list = tree::direct_children(&tree.render_subagents());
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
        .refresh(&path, stat, true, &mut Budget::default(), true)
        .map_err(|e| io_failure(pane, sub, &path, &e))?;
    // Gone while it was read: what was read is not the session any more.
    // tree-access: the session files of the owner's own agents (a crewmate's hook cannot name one: hook_auth::scrub)
    std::fs::metadata(&path).map_err(|e| io_failure(pane, sub, &path, &e))?;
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
    // Gone while it was read counts too.
    // tree-access: the session files of the owner's own agents (a crewmate's hook cannot name one: hook_auth::scrub)
    let gone = std::fs::metadata(&file).err();
    if let Some(e) = tree.error.take().or(gone) {
        return Err(io_failure(pane, None, &file, &e));
    }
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
    // Still too large: a finished agent keeps who it is and how it ended, so none goes missing.
    if size(v) <= REPLY_BYTES - 256 {
        return;
    }
    for n in v["nodes"].as_array_mut().into_iter().flatten().skip(1) {
        if n["status"] != "running"
            && let Some(n) = n.as_object_mut()
        {
            n.retain(|k, _| {
                matches!(
                    k.as_str(),
                    "id" | "parent" | "name" | "status" | "updated_at"
                )
            });
        }
    }
    if size(v) <= REPLY_BYTES - 256 {
        return;
    }
    if let Some(nodes) = v["nodes"].as_array_mut() {
        nodes.truncate(3000);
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
        self.status_of(pane).filter(|st| !st.ended)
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

/// The id of the overview row of the session `key` (`pane:<pane>:<engine>` or `chat:<conversation>`).
pub(crate) fn row_id(key: &str) -> &str {
    match key.strip_prefix("pane:") {
        Some(rest) => rest.rsplit_once(':').map_or(rest, |(pane, _)| pane),
        None => key,
    }
}

/// The repository (its main checkout's folder) and, in a linked worktree, the worktree's folder.
pub(crate) fn place_of(dir: &str) -> (Option<String>, Option<String>) {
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
fn overview_reply(
    sessions: &Sessions,
    agents: &AgentHub,
    rev: Option<&str>,
    crew_server: bool,
) -> Value {
    let approvals: HashSet<String> = agents
        .pending_approvals()
        .iter()
        .filter_map(|a| a["pane_key"].as_str().map(str::to_string))
        .collect();
    let mut panes: Vec<(String, AgentStatus)> = agents.live();
    // `Hub::hides_pane`: on a person's own computer a crewmate is not one of their agents.
    panes.retain(|(pane, _)| crew_server || !crate::crew::pane::is_crewmate_pane(pane));
    panes.sort_by(|a, b| a.0.cmp(&b.0));
    let mut left = GLANCE_BYTES;
    // Agents of one folder ask git's files once.
    let mut places: HashMap<String, (Option<String>, Option<String>)> = HashMap::new();
    let list: Vec<Value> = panes
        .into_iter()
        .map(|(pane, st)| {
            let dir = st.work_dir.as_deref().or(st.cwd.as_deref());
            let (project, worktree) = dir.map_or((None, None), |d| {
                places
                    .entry(d.to_string())
                    .or_insert_with(|| place_of(d))
                    .clone()
            });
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
            let mut walk = Walk::new(&sessions.readers, Budget(left), Depth::Listed);
            let tree = walk.session(Path::new(file), &st.agent, st.state, None);
            left = walk.left();
            let [running, waiting, done, failed] = tree.counts();
            a["subs"] =
                json!({"running": running, "waiting": waiting, "done": done, "failed": failed});
            if tree.reading {
                a["reading"] = json!(true);
            }
            let entry = sessions.readers.peek(Path::new(file));
            if let Some(e) = entry.as_ref().and_then(|e| e.try_lock_for(GLANCE)) {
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

/// One of the [`AT_ONCE`] turns to read, unless too many already wait for one.
async fn turn<'a>(
    sessions: &'a Sessions,
    pane: &str,
) -> Result<tokio::sync::SemaphorePermit<'a>, Failure> {
    if sessions.waiting.fetch_add(1, Ordering::SeqCst) >= WAITING {
        sessions.waiting.fetch_sub(1, Ordering::SeqCst);
        return Err(coded(
            BUSY,
            pane,
            None,
            "too many sessions are being read: ask again",
        ));
    }
    let permit = sessions.gate.acquire().await;
    sessions.waiting.fetch_sub(1, Ordering::SeqCst);
    permit.map_err(|e| Failure::from(e.to_string()))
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
    // The overview reads nothing big and takes no turn: it answers while others read.
    let _turn = match cmd {
        HostCmd::AgentsOverview { .. } => None,
        _ => Some(turn(sessions, &pane).await?),
    };
    if gone() {
        return Err("the client left".into());
    }
    let agents = hub.agents.clone();
    let crew_server = hub.crew_host;
    let shared = hub.clone();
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
            HostCmd::AgentsOverview { rev, chats } => {
                let rev = rev.as_deref();
                let v = if *chats {
                    let terminals = overview_reply(sessions, &agents, None, crew_server);
                    crate::channels::merge(
                        &shared,
                        crate::chat::overview::merge(&shared, terminals, rev),
                    )
                } else {
                    overview_reply(sessions, &agents, rev, crew_server)
                };
                (Ok(v), None)
            }
            _ => (Err("not a session command".into()), None),
        }
    })
    .await
    .map_err(|e| Failure::from(e.to_string()))?;
    if let Some(release) = sessions.readers.release_idle() {
        tokio::spawn(release);
    }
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
        let now = sessions.clock.now();
        let w = watches.entry(key).or_insert_with(|| Watch {
            asked: now,
            conns: HashMap::new(),
        });
        w.asked = now;
        let seen = w.conns.entry(conn).or_default();
        *(if tree {
            &mut seen.tree
        } else {
            &mut seen.history
        }) = Some(rev);
    }
    if !sessions.ticking.swap(true, Ordering::SeqCst) {
        tokio::spawn(tick(Arc::downgrade(hub)));
    }
}

/// The watched sessions, without what left or was not asked about lately; `None` when nothing is left.
fn watching(hub: &Hub) -> Option<Vec<(Key, bool, bool)>> {
    let sessions = &hub.agents.sessions;
    let now = sessions.clock.now();
    let live = hub.subscribers.lock();
    let mut watches = sessions.watches.lock();
    watches.retain(|_, w| {
        w.conns.retain(|c, _| live.contains_key(c));
        now.saturating_duration_since(w.asked) < WATCHED && !w.conns.is_empty()
    });
    if watches.is_empty() {
        sessions.ticking.store(false, Ordering::SeqCst);
        return None;
    }
    let wanted = |w: &Watch, of: fn(&Seen) -> bool| w.conns.values().any(of);
    Some(
        watches
            .iter()
            .map(|(k, w)| {
                (
                    k.clone(),
                    wanted(w, |s| s.history.is_some()),
                    wanted(w, |s| s.tree.is_some()),
                )
            })
            .collect(),
    )
}

/// Tell each connection watching `key` what it has not seen. A connection too full to take the push keeps its old
/// revision, so the next tick tries again: the last change is never the one lost.
fn push(hub: &Hub, key: &Key, history: Option<&String>, tree: Option<&String>) {
    let live = hub.subscribers.lock();
    let mut watches = hub.agents.sessions.watches.lock();
    let Some(w) = watches.get_mut(key) else {
        return;
    };
    let news = |seen: &Option<String>, now: Option<&String>| {
        now.filter(|now| seen.as_ref().is_some_and(|s| s != *now))
            .cloned()
    };
    for (conn, seen) in &mut w.conns {
        let (h, t) = (news(&seen.history, history), news(&seen.tree, tree));
        let Some(rev) = h.as_ref().or(t.as_ref()) else {
            continue;
        };
        let mut ev = json!({"ev": "agent_session", "pane": key.0, "rev": rev});
        if let Some(sub) = &key.1 {
            ev["sub"] = json!(sub);
        }
        if live
            .get(conn)
            .is_some_and(|out| out.send(ev.to_string()).is_ok())
        {
            seen.history = h.or(seen.history.take());
            seen.tree = t.or(seen.tree.take());
        }
    }
}

/// Push `agent_session` for each watched session that changed, at most once each [`TICK`]; ends when nothing is
/// watched.
async fn tick(hub: std::sync::Weak<Hub>) {
    loop {
        let Some(clock) = hub.upgrade().map(|h| h.agents.sessions.clock.clone()) else {
            return;
        };
        clock.sleep(TICK).await;
        let Some(hub) = hub.upgrade() else { return };
        let Some(watched) = watching(&hub) else {
            return;
        };
        let agents = hub.agents.clone();
        let now = tokio::task::spawn_blocking(move || {
            let sessions = &agents.sessions;
            watched
                .into_iter()
                .map(|(key, history, tree)| {
                    let (pane, sub) = (&key.0, key.1.as_deref());
                    let history = history
                        .then(|| current(sessions, &agents, pane, sub).ok())
                        .flatten()
                        .map(|c| c.rev())
                        .filter(|rev| !rev.is_empty());
                    let tree = tree
                        .then(|| gather(sessions, &agents, pane).ok())
                        .flatten()
                        .map(|t| format!("{:x}", t.stamp()));
                    (key, history, tree)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        for (key, history, tree) in now {
            push(&hub, &key, history.as_ref(), tree.as_ref());
        }
    }
}
