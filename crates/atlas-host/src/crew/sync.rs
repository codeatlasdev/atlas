//! A cursor over what a crew server tells its clients, and `crew_sync` (R12 of the crew roadmap, #709): a client that
//! was away asks "what changed after my cursor" and gets nothing, the changed objects, or an instruction to read
//! everything the way it always did.
//!
//! * **One counter per server, one revision per object.** `rev` grows by one for every change hostd announces: a task, a
//!   crewmate (its row of `crewmate_list`: state, last task, a held call), a group, the pause switch. The number is taken
//!   where a client is told ([`Hub::broadcast`](crate::server::Hub::broadcast)), so what a client must read again is
//!   exactly what was pushed, including the changes that live in memory (a held call, a crewmate's status) and no file.
//! * **Kept in memory, under an epoch.** `epoch` is made when hostd starts. A cursor is `"<epoch>.<rev>"`, opaque to
//!   clients. The log holds the newest [`RING`] distinct changed objects (an object that changed again has one entry,
//!   at its newest number): a cursor from another epoch (a restart) or from before the oldest entry kept is a
//!   `snapshot`, which is what a client did before this existed. Nothing is written to disk, so a hostd that is rolled
//!   back has nothing of it to drop.
//! * **The cursor is read before the data.** A change that races a read is delivered twice, never lost: objects replace
//!   by id, and a copy whose `rev` is not newer than the held one is ignored.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::handlers::crewmates::crewmate_json;
use crate::server::Hub;

/// How many distinct changed objects the log keeps.
pub(crate) const RING: usize = 8192;
/// How many changed objects one `crew_sync` page names, unless the client asks for fewer.
const DEFAULT_PAGE: usize = 200;
const MAX_PAGE: usize = 500;
/// How many tasks one page carries whole.
const MAX_TASKS: usize = 100;
/// A page stops growing at about this many bytes.
const PAGE_BYTES: usize = 256 * 1024;
/// How many of the newest tasks of a watched crewmate come whole when a task was made and the push did not name it.
const NEWEST: usize = 5;
/// How many crewmates' tasks a client may ask to have carried whole.
const MAX_WATCH: usize = 8;

/// What changed.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Key {
    /// `(crewmate, task)`.
    Task(String, String),
    /// Some task of this crewmate changed and the push did not say which.
    Tasks(String),
    /// A crewmate's row of `crewmate_list`.
    Crewmate(String),
    Group(String),
    /// The kill switch, the policy: what is not an object of its own.
    Crew,
}

struct Inner {
    rev: u64,
    by_key: HashMap<Key, u64>,
    by_rev: BTreeMap<u64, Key>,
    /// The newest number an entry was dropped at: a cursor below it cannot be answered with a delta.
    floor: u64,
}

pub(crate) struct SyncLog {
    epoch: String,
    /// How many entries it keeps.
    cap: usize,
    inner: Mutex<Inner>,
}

impl Default for SyncLog {
    fn default() -> Self {
        Self::new(RING)
    }
}

impl SyncLog {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            epoch: format!("{:x}", super::run_events::next_generation()),
            cap,
            inner: Mutex::new(Inner {
                rev: 0,
                by_key: HashMap::new(),
                by_rev: BTreeMap::new(),
                floor: 0,
            }),
        }
    }

    /// Record that `keys` changed; the newest number taken.
    pub(crate) fn note(&self, keys: impl IntoIterator<Item = Key>) -> u64 {
        let cap = self.cap;
        let mut g = self.inner.lock();
        for key in keys {
            g.rev += 1;
            let rev = g.rev;
            if let Some(old) = g.by_key.insert(key.clone(), rev) {
                g.by_rev.remove(&old);
            }
            g.by_rev.insert(rev, key);
            while g.by_rev.len() > cap {
                if let Some((dropped, key)) = g.by_rev.pop_first() {
                    g.by_key.remove(&key);
                    g.floor = g.floor.max(dropped);
                }
            }
        }
        g.rev
    }

    /// No cursor given out so far is answered with a delta any more: what somebody may see changed, which is no change of
    /// an object, so whoever comes back reads everything again.
    pub(crate) fn forget(&self) {
        let mut g = self.inner.lock();
        g.rev += 1;
        g.floor = g.rev;
    }

    /// The cursor of now.
    #[cfg(test)]
    pub(crate) fn cursor(&self) -> String {
        self.cursor_at(self.inner.lock().rev)
    }

    fn cursor_at(&self, rev: u64) -> String {
        format!("{}.{rev}", self.epoch)
    }

    /// The keys that changed after `since`, oldest first, at most `limit`: and whether there are more.
    fn after(&self, since: u64, limit: usize) -> (Vec<(u64, Key)>, bool) {
        let g = self.inner.lock();
        let mut it = g.by_rev.range(since + 1..).map(|(r, k)| (*r, k.clone()));
        let page: Vec<_> = it.by_ref().take(limit).collect();
        (page, it.next().is_some())
    }

    /// Whether `cursor` can be answered with a delta, and from which number; else why not.
    fn parse(&self, cursor: Option<&str>) -> Result<u64, &'static str> {
        let Some(c) = cursor else { return Err("first") };
        let Some((epoch, rev)) = c.split_once('.') else {
            return Err("first");
        };
        let g = self.inner.lock();
        match rev.parse::<u64>() {
            Ok(rev) if epoch == self.epoch && rev > g.rev => Err("epoch"),
            Ok(rev) if epoch == self.epoch && rev < g.floor => Err("floor"),
            Ok(rev) if epoch == self.epoch => Ok(rev),
            _ if epoch == self.epoch => Err("first"),
            _ => Err("epoch"),
        }
    }
}

/// The keys a crew push line changed, read from its text: the one place a crew line is parsed for the log. `None` for
/// a line that is no change of what a client lists. A substring test first, so every other push costs one `contains`.
pub(crate) fn keys_of(line: &str) -> Vec<Key> {
    const EVENTS: [&str; 6] = [
        r#""ev":"crewmate_task""#,
        r#""ev":"crewmate_updated""#,
        r#""ev":"group_changed""#,
        r#""ev":"crew_paused""#,
        r#""ev":"crewmate_approval_unanswered""#,
        r#""ev":"agent_approval"#,
    ];
    if !EVENTS.iter().any(|p| line.contains(p)) {
        return vec![];
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return vec![];
    };
    let s = |k: &str| v[k].as_str().map(str::to_string);
    match v["ev"].as_str() {
        Some("crewmate_task") => {
            let Some(c) = s("crewmate_id") else {
                return vec![];
            };
            match v["task"]["id"].as_str() {
                Some(t) => vec![Key::Task(c.clone(), t.to_string()), Key::Crewmate(c)],
                None => vec![Key::Tasks(c.clone()), Key::Crewmate(c)],
            }
        }
        Some("crewmate_updated") => s("crewmate_id").map(Key::Crewmate).into_iter().collect(),
        Some("group_changed") => s("group_id").map(Key::Group).into_iter().collect(),
        Some("crew_paused") => vec![Key::Crew],
        Some("crewmate_approval_unanswered") => {
            s("crewmate_id").map(Key::Crewmate).into_iter().collect()
        }
        // A held call (and its answer) is part of the crewmate's row: `pending_approval`, `waiting_task`.
        Some("agent_approval" | "agent_approval_done") => s("pane_key")
            .and_then(|pk| {
                let mut it = pk.split(':');
                (it.next() == Some("crew")).then(|| it.next().map(str::to_string))?
            })
            .map(Key::Crewmate)
            .into_iter()
            .collect(),
        _ => vec![],
    }
}

/// `line` with `"rev":n` as its first key: valid JSON without parsing it.
pub(crate) fn with_rev(line: &str, rev: u64) -> String {
    match line.strip_prefix('{') {
        Some(rest) if rest.starts_with('}') => format!("{{\"rev\":{rev}{rest}"),
        Some(rest) => format!("{{\"rev\":{rev},{rest}"),
        None => line.to_string(),
    }
}

/// `CrewSync`: what changed after `since` (the `cursor` of an earlier answer), for a client that was away. `watch` names
/// up to [`MAX_WATCH`] crewmates whose changed tasks come whole.
pub(crate) fn read(
    hub: &Hub,
    since: Option<&str>,
    watch: &[String],
    limit: Option<usize>,
) -> Result<Value, String> {
    let log = &hub.crew.sync;
    // Before the data: a change that races the read is delivered again, never lost.
    let head = log.inner.lock().rev;
    let from = match log.parse(since) {
        Ok(rev) => rev,
        Err(reason) => {
            return Ok(json!({
                "state": "snapshot",
                "reason": reason,
                "cursor": log.cursor_at(head),
            }));
        }
    };
    if from >= head {
        return Ok(json!({ "state": "unchanged", "cursor": log.cursor_at(from) }));
    }
    let limit = limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    let watched: BTreeSet<&str> = watch.iter().take(MAX_WATCH).map(String::as_str).collect();
    let (keys, more) = log.after(from, limit);

    let mut crewmates: BTreeSet<String> = BTreeSet::new();
    let mut tasks: BTreeSet<(String, String)> = BTreeSet::new();
    let mut changed: BTreeSet<String> = BTreeSet::new();
    let mut newest: BTreeSet<String> = BTreeSet::new();
    let mut groups: BTreeSet<String> = BTreeSet::new();
    let mut crew = false;
    let mut last = from;
    let mut bytes = 0;
    let mut cut = false;
    for (rev, key) in &keys {
        let size = match key {
            Key::Crewmate(_) => 1200,
            Key::Task(..) => 4000,
            _ => 100,
        };
        if bytes + size > PAGE_BYTES && last > from {
            cut = true;
            break;
        }
        bytes += size;
        match key {
            Key::Crewmate(c) => {
                crewmates.insert(c.clone());
            }
            Key::Task(c, t) if watched.contains(c.as_str()) && tasks.len() < MAX_TASKS => {
                tasks.insert((c.clone(), t.clone()));
            }
            // A task was made or queued and the push did not name it: it is among the newest, which a watched crewmate
            // gets whole.
            Key::Tasks(c) if watched.contains(c.as_str()) => {
                newest.insert(c.clone());
            }
            Key::Task(c, _) | Key::Tasks(c) => {
                changed.insert(c.clone());
            }
            Key::Group(g) => {
                groups.insert(g.clone());
            }
            Key::Crew => crew = true,
        }
        last = *rev;
    }

    for c in &newest {
        for t in hub.crew.store.read_tasks(c, NEWEST) {
            if tasks.len() < MAX_TASKS {
                tasks.insert((c.clone(), t.id));
            }
        }
    }
    let mut rows = vec![];
    let mut removed = vec![];
    for id in &crewmates {
        match hub.crew.store.load_crewmate(id) {
            Ok(b) => rows.push(crewmate_json(hub, b)),
            Err(_) => removed.push(id.clone()),
        }
    }
    let mut whole = vec![];
    for (c, t) in &tasks {
        if let Some(task) = hub.crew.store.task(c, t) {
            whole.push(json!({ "crewmate_id": c, "task": task.to_client() }));
        } else {
            changed.insert(c.clone());
        }
    }
    let mut out = json!({
        "state": "delta",
        "cursor": log.cursor_at(last),
        "crewmates": rows,
        "removed": removed,
        "tasks": whole,
        "tasks_changed": changed,
        "groups": groups,
        "more": more || cut,
    });
    if crew {
        out["crew"] = json!({ "paused": hub.crew.is_paused() });
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
