//! The agent tree of a pane: the root agent and every subagent it started, however deep,
//! each with what it is doing now, for the phone's navigation.
//!
//! omp keeps a subagent's transcript under its parent's session dir (`<s>.jsonl` →
//! `<s>/<A>.jsonl`, and `<s>/<A>/<A>.<B>.jsonl` for a child of `A`), its final report in
//! `<A>.md` and a `.<A>.jsonl.lock.os` file while its writer lives. The parent's transcript
//! says how it ended: a `custom_message` `async-result` carrying
//! `<task-result id=".." status="..">` (and `details.jobs[]`). Claude Code keeps its
//! subagents flat in `<sid>/subagents/agent-<id>.jsonl` with a `.meta.json` beside each.
//! Codex has none.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::State;
use super::reader::{Budget, Entry, GLANCE, Readers, Stat};
use super::summary::{Facts, Kids, Progress};

/// A transcript that changed this recently, without a lock file to say otherwise, is alive.
const RUNNING_WINDOW_MS: u64 = 60_000;
pub(super) const TASK_CHARS: usize = 300;
pub(super) const NOW_CHARS: usize = 160;
const REPORT_CHARS: usize = 600;
/// Rows of a node's own recent activity.
pub(super) const RECENT_ROWS: usize = 8;

/// `[A-Za-z0-9_-]`, non-empty: one segment of a dotted subagent id.
fn segment_ok(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// The directory holding a session's subagents: `<s>.jsonl` → `<s>/`.
fn session_dir(session_file: &str) -> &Path {
    Path::new(session_file.strip_suffix(".jsonl").unwrap_or(session_file))
}

/// The transcript of subagent `id` of `session_file`. omp ids are dotted (`A`, `A.B`):
/// every segment is validated, so an id never names a path; `A.B` lives in `<dir>/A/`.
/// Claude's are `agent-<id>` stems under `<dir>/subagents/`.
pub fn subagent_file(session_file: &str, id: &str) -> Result<String, String> {
    let dir = session_dir(session_file);
    let segs: Vec<&str> = id.split('.').collect();
    if !segs.iter().all(|s| segment_ok(s)) {
        return Err("bad subagent name".into());
    }
    let mut holder = dir.to_path_buf();
    for i in 0..segs.len() - 1 {
        holder.push(segs[..=i].join("."));
    }
    let mut candidates = vec![holder.join(format!("{id}.jsonl"))];
    if segs.len() == 1 && id.starts_with("agent-") {
        candidates.push(dir.join("subagents").join(format!("{id}.jsonl")));
    }
    candidates
        .into_iter()
        // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
        .find(|f| f.is_file())
        // Forward slashes on every OS (`atlas_core::paths::normalize`): the path goes to the phone as a stored path.
        .map(|f| {
            atlas_core::paths::normalize(&f)
                .to_string_lossy()
                .into_owned()
        })
        .ok_or_else(|| "no such subagent".into())
}

/// `s` cut to `max` chars, with `…` when cut.
pub(super) fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn epoch_ms(t: SystemTime) -> Option<u64> {
    Some(t.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// `(id, status, duration)` of each `<task-result id=".." … status=".." duration="..">`.
pub fn task_results(content: &str) -> Vec<(String, String, Option<String>)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!("{name}=\"");
        let from = tag.find(&format!(" {key}"))? + 1 + key.len();
        let to = tag[from..].find('"')?;
        Some(tag[from..from + to].to_string())
    };
    content
        .split("<task-result")
        .skip(1)
        .filter_map(|rest| {
            let tag = &rest[..rest.find('>')?];
            Some((
                attr(tag, "id")?,
                attr(tag, "status")?,
                attr(tag, "duration"),
            ))
        })
        .collect()
}

/// A subagent's status from the files, before its parent's verdict: completed once its
/// report exists (omp writes it last; the `.lock.os` file lingers after the writer ends,
/// seen on disk 2026-10-25, so it never overrides a report); running while the lock is
/// there or it wrote in the last minute; else how its last turn stopped.
fn status_from_files(
    modified: Option<SystemTime>,
    reported: bool,
    locked: bool,
    is_claude: bool,
    stop: Option<&str>,
) -> &'static str {
    if !is_claude && reported {
        return "completed";
    }
    let fresh = modified.is_some_and(|t| {
        SystemTime::now()
            .duration_since(t)
            .is_ok_and(|d| (d.as_millis() as u64) < RUNNING_WINDOW_MS)
    });
    if fresh || locked {
        return "running";
    }
    match stop {
        Some("error") => "failed",
        Some("aborted") => "aborted",
        // A Claude subagent has no report file; its last turn ending is its end.
        Some("end_turn" | "stop") if is_claude => "completed",
        _ => "pending",
    }
}

fn norm_status(s: &str) -> &'static str {
    match s {
        "completed" | "done" | "success" => "completed",
        "failed" | "error" => "failed",
        "aborted" | "cancelled" | "canceled" => "aborted",
        _ => "running",
    }
}

fn duration_ms(s: &str) -> Option<u64> {
    if let Ok(ms) = s.parse::<u64>() {
        return Some(ms);
    }
    // omp renders `27m20s`, `1h2m`, `45s`.
    let mut total = 0f64;
    let mut num = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
            continue;
        }
        let n: f64 = num.parse().ok()?;
        num.clear();
        total += match c {
            'h' => n * 3_600_000.0,
            'm' => n * 60_000.0,
            's' => n * 1000.0,
            _ => return None,
        };
    }
    num.is_empty().then_some(total as u64)
}

/// A node as the phone reads it.
#[allow(clippy::too_many_arguments)]
fn node(
    id: &str,
    parent: Option<&str>,
    name: Option<String>,
    agent: Option<String>,
    status: &str,
    task: Option<String>,
    f: &Facts,
    duration: Option<u64>,
    report: Option<String>,
    updated_at: Option<u64>,
) -> Value {
    json!({
        "id": id, "parent": parent, "name": name, "agent": agent, "model": f.model,
        "status": status, "task": task.map(|t| clip(&t, TASK_CHARS)),
        "duration_ms": duration, "tokens": f.tokens, "cost": f.cost,
        "tool_count": f.tools, "now": f.now, "report": report, "updated_at": updated_at,
        "agent_type": if parent.is_some() { agent.clone() } else { None }, "thinking": f.thinking,
        "requests": f.requests, "active_ms": f.active_ms,
        "context_tokens": f.context_tokens, "context_window": f.context_window,
        "recent": f.recent,
    })
}

/// Root status from the pane's state: the agent works, or it does not.
fn root_status(state: State) -> &'static str {
    match state {
        State::Working | State::Blocked | State::Waiting => "running",
        State::Done => "completed",
        State::Idle => "idle",
    }
}

/// `{nodes: [Node]}` for the pane: the root (`id: ""`) first, then its subagents depth
/// first. `title` is the session title, `agent` the registry id (`omp`, `claude`, `codex`).
/// The root's direct subagents as `agent_history.subagents` (`{name, state: running|done,
/// updated_at, report}`): the same verdict as [`build`], never a second guess.
pub fn direct_children(tree: &Value) -> Vec<Value> {
    tree["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["parent"] == "")
        .map(|n| {
            let state = match n["status"].as_str() {
                Some("running" | "pending") => "running",
                _ => "done",
            };
            json!({"name": n["id"], "state": state, "updated_at": n["updated_at"], "report": n["report"]})
        })
        .collect()
}

pub fn build(session_file: &str, agent: &str, state: State, title: Option<String>) -> Value {
    let readers = Readers::default();
    let mut walk = Walk::new(&readers, Budget::all(), Depth::All);
    walk.session(Path::new(session_file), agent, state, title)
        .render()
}

/// How far down a walk reads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Depth {
    /// The root's direct subagents.
    Direct,
    All,
    /// Every subagent, from its files and whatever was already read of it: nothing of a subagent is read.
    Listed,
}

/// One pass over the files of a session.
pub(crate) struct Walk<'a> {
    readers: &'a Readers,
    budget: Budget,
    depth: Depth,
    /// Some transcript is still being read: figures and verdicts are incomplete.
    reading: bool,
}

/// One node before it is drawn.
struct Plan {
    id: String,
    parent: String,
    /// Claude's `.meta.json`.
    meta: Option<PathBuf>,
    report: Option<PathBuf>,
    name: String,
    agent: Option<String>,
    task: Option<String>,
    status: &'static str,
    duration: Option<u64>,
    updated: Option<u64>,
    entry: Option<Arc<Mutex<Entry>>>,
    progress: Progress,
}

/// A session's tree, gathered but not yet drawn, with the stamp that says whether drawing it again would give the
/// same thing.
pub(crate) struct Tree {
    agent: String,
    pub(crate) title: Option<String>,
    root_status: &'static str,
    root_updated: Option<u64>,
    root: Option<Arc<Mutex<Entry>>>,
    subs: Vec<Plan>,
    pub reading: bool,
    /// Why the root transcript could not be read.
    pub(crate) error: Option<std::io::Error>,
}

impl<'a> Walk<'a> {
    pub(crate) fn new(readers: &'a Readers, budget: Budget, depth: Depth) -> Self {
        Self {
            readers,
            budget,
            depth,
            reading: false,
        }
    }

    fn read(
        &mut self,
        file: &Path,
        stat: Stat,
        timeline: bool,
    ) -> std::io::Result<Arc<Mutex<Entry>>> {
        let (entry, reading) = self.readers.refresh(
            file,
            stat,
            timeline,
            &mut self.budget,
            self.depth != Depth::Listed,
        )?;
        self.reading |= reading;
        Ok(entry)
    }

    /// What `take` says of an entry; a listing does not wait for one that is being read.
    fn look<T: Default>(&self, entry: &Mutex<Entry>, take: impl FnOnce(&Entry) -> T) -> T {
        let locked = if self.depth == Depth::Listed {
            entry.try_lock_for(GLANCE)
        } else {
            Some(entry.lock())
        };
        locked.map(|e| take(&e)).unwrap_or_default()
    }

    /// What may still be read on this thread.
    pub(crate) fn left(&self) -> u64 {
        self.budget.0
    }

    /// The root transcript and every subagent under it.
    pub(crate) fn session(
        &mut self,
        file: &Path,
        agent: &str,
        state: State,
        title: Option<String>,
    ) -> Tree {
        // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
        let meta = std::fs::metadata(file);
        let stat = meta.as_ref().ok().map(Stat::of);
        let mut error = meta.err();
        let root = stat.and_then(|s| match self.read(file, s, true) {
            Ok(entry) => Some(entry),
            Err(e) => {
                error = Some(e);
                None
            }
        });
        let kids = root
            .as_ref()
            .map(|e| self.look(e, |e| e.sum.kids.clone()))
            .unwrap_or_default();
        let dir = session_dir(file.to_str().unwrap_or_default()).to_path_buf();
        let mut subs = Vec::new();
        match agent {
            "omp" => self.omp_children(&dir, "", &kids, &mut subs),
            "claude" => self.claude_children(&dir, &mut subs),
            _ => {}
        }
        Tree {
            agent: agent.to_string(),
            title,
            root_status: root_status(state),
            root_updated: stat.and_then(|s| s.modified).and_then(epoch_ms),
            root,
            subs,
            reading: self.reading,
            error,
        }
    }

    /// The entry of a subagent's transcript: read, or in a listing only what is already known.
    fn child(&mut self, file: &Path, stat: Stat) -> Option<Arc<Mutex<Entry>>> {
        if self.depth == Depth::Listed {
            return self.readers.peek(file);
        }
        self.read(file, stat, false).ok()
    }

    /// The subagents of one directory, on disk or only announced: `(on disk, its figures, id)`, newest first.
    fn child_ids(
        &self,
        listing: &Listing,
        parent_id: &str,
        parent: &Kids,
    ) -> Vec<(bool, Option<Stat>, String)> {
        // A listing only counts: how one that reported or has a verdict ended does not depend on its file.
        let settled = |stem: &str| {
            let short = stem.rsplit('.').next().unwrap_or(stem);
            listing.reports.contains(stem)
                || parent.finished.contains_key(short)
                || parent.finished.contains_key(stem)
        };
        let mut ids: Vec<(bool, Option<Stat>, String)> = listing
            .transcripts
            .iter()
            .filter_map(|(stem, file)| {
                if self.depth == Depth::Listed && settled(stem) {
                    return Some((true, None, stem.clone()));
                }
                let stat = stat_of(file)?;
                Some((true, Some(stat), stem.clone()))
            })
            .collect();
        // Spawn order is unknown on disk; newest transcript first reads best on a phone.
        ids.sort_by(|a, b| {
            let at = |s: &Option<Stat>| s.and_then(|s| s.modified).and_then(epoch_ms);
            at(&b.1).cmp(&at(&a.1)).then_with(|| a.2.cmp(&b.2))
        });
        // Subagents announced by a `task` call whose transcript is not on disk yet.
        for (name, _, _) in &parent.assigned {
            let full = if parent_id.is_empty() {
                name.clone()
            } else {
                format!("{parent_id}.{name}")
            };
            if !ids.iter().any(|(_, _, s)| *s == full) && segment_ok(name) {
                ids.push((false, None, full));
            }
        }
        ids
    }

    /// The children of `parent_id` (`""` = root), whose transcripts sit in `holder`; recurses
    /// into each child's own directory.
    fn omp_children(&mut self, holder: &Path, parent_id: &str, parent: &Kids, out: &mut Vec<Plan>) {
        let listing = Listing::of(holder, |stem| {
            // A child of `A` is `A.B`, one segment more than its parent.
            let want = if parent_id.is_empty() {
                stem.split('.').count() == 1
            } else {
                stem.strip_prefix(parent_id)
                    .and_then(|r| r.strip_prefix('.'))
                    .is_some_and(|r| !r.contains('.'))
            };
            want && !stem.starts_with('_') && stem.split('.').all(segment_ok)
        });
        let ids = self.child_ids(&listing, parent_id, parent);
        let tasks: HashMap<&str, (&str, Option<&str>)> = parent
            .assigned
            .iter()
            .map(|(n, t, a)| (n.as_str(), (t.as_str(), a.as_deref())))
            .collect();
        for (on_disk, stat, id) in ids {
            let short = id.rsplit('.').next().unwrap_or(&id).to_string();
            let file = holder.join(format!("{id}.jsonl"));
            let entry = stat.and_then(|s| self.child(&file, s));
            let (stop, first_user, own_agent, started, kids) = entry
                .as_ref()
                .map(|e| {
                    self.look(e, |e| {
                        let s = &e.sum;
                        (
                            s.facts.stop.clone(),
                            s.facts.first_user.clone(),
                            s.facts.agent.clone(),
                            s.started.clone(),
                            s.kids.clone(),
                        )
                    })
                })
                .unwrap_or_default();
            let (task, agent) = tasks.get(short.as_str()).copied().unzip();
            let task = task
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .or(first_user);
            let reported = listing.reports.contains(&id);
            let verdict = parent
                .finished
                .get(&short)
                .or_else(|| parent.finished.get(&id));
            let (status, mut duration) = match verdict {
                Some((s, d)) => (norm_status(s), d.as_deref().and_then(duration_ms)),
                None if !on_disk => ("pending", None),
                None => (
                    status_from_files(
                        stat.and_then(|s| s.modified),
                        reported,
                        listing.locks.contains(&id),
                        false,
                        stop.as_deref(),
                    ),
                    None,
                ),
            };
            let updated = stat.and_then(|s| s.modified).and_then(epoch_ms);
            // Without the parent's figure, how long the transcript has been written to.
            if duration.is_none() {
                duration = started.and_then(|start: String| elapsed_ms(&start, updated));
            }
            out.push(Plan {
                id: id.clone(),
                parent: parent_id.to_string(),
                meta: None,
                report: reported.then(|| holder.join(format!("{id}.md"))),
                progress: parent.progress.get(&short).cloned().unwrap_or_default(),
                name: short,
                agent: agent.flatten().map(str::to_string).or(own_agent),
                task,
                status,
                duration,
                updated,
                entry,
            });
            // Its own children, in `<holder>/<id>/`.
            if self.depth != Depth::Direct
                && (listing.dirs.contains(&id) || !kids.assigned.is_empty())
            {
                self.omp_children(&holder.join(&id), &id, &kids, out);
            }
        }
    }

    /// Claude Code's subagents: flat, `agent-<id>.jsonl` with a `.meta.json` (`description`).
    fn claude_children(&mut self, dir: &Path, out: &mut Vec<Plan>) {
        let holder = dir.join("subagents");
        let listing = Listing::of(&holder, |stem| {
            stem.starts_with("agent-") && segment_ok(stem)
        });
        let mut found: Vec<(String, Stat)> = listing
            .transcripts
            .iter()
            .filter_map(|(stem, file)| Some((stem.clone(), stat_of(file)?)))
            .collect();
        found.sort_by(|a, b| {
            let at = |s: &Stat| s.modified.and_then(epoch_ms);
            at(&b.1).cmp(&at(&a.1)).then_with(|| a.0.cmp(&b.0))
        });
        for (id, stat) in found {
            let entry = self.child(&holder.join(format!("{id}.jsonl")), stat);
            let (stop, first_user) = entry
                .as_ref()
                .map(|e| {
                    self.look(e, |e| {
                        (e.sum.facts.stop.clone(), e.sum.facts.first_user.clone())
                    })
                })
                .unwrap_or_default();
            out.push(Plan {
                meta: Some(holder.join(format!("{id}.meta.json"))),
                report: None,
                parent: String::new(),
                name: String::new(),
                agent: None,
                task: first_user,
                status: status_from_files(
                    stat.modified,
                    false,
                    listing.locks.contains(&id),
                    true,
                    stop.as_deref(),
                ),
                duration: None,
                updated: stat.modified.and_then(epoch_ms),
                entry,
                progress: Progress::default(),
                id,
            });
        }
    }
}

/// What one directory of a session holds, from a single listing.
#[derive(Default)]
struct Listing {
    // tree-access: entries of the session files of the owner's own agents (a crewmate's hook cannot name one: hook_auth::scrub)
    transcripts: Vec<(String, std::fs::DirEntry)>,
    /// Ids with a final report (`<id>.md`), with a writer's lock, and with children of their own.
    reports: HashSet<String>,
    locks: HashSet<String>,
    dirs: HashSet<String>,
}

impl Listing {
    fn of(dir: &Path, wanted: impl Fn(&str) -> bool) -> Self {
        let mut l = Self::default();
        // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(file) = e.file_name().into_string() else {
                continue;
            };
            if let Some(stem) = file.strip_suffix(".jsonl") {
                if !stem.starts_with('.') && wanted(stem) {
                    l.transcripts.push((stem.to_string(), e));
                }
            } else if let Some(stem) = file.strip_suffix(".md") {
                l.reports.insert(stem.to_string());
            } else if let Some(id) = file
                .strip_prefix('.')
                .and_then(|f| f.strip_suffix(".jsonl.lock.os"))
            {
                l.locks.insert(id.to_string());
            // tree-access: an entry of the session files of the owner's own agents (a crewmate's hook cannot name one: hook_auth::scrub)
            } else if e
                .file_type()
                // tree-access: a folder of those sessions, or the owner's own link to one
                .is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir()))
            {
                l.dirs.insert(file);
            }
        }
        l
    }
}

// tree-access: an entry of the session files of the owner's own agents (a crewmate's hook cannot name one: hook_auth::scrub)
fn stat_of(entry: &std::fs::DirEntry) -> Option<Stat> {
    // tree-access: an entry of the session files of the owner's own agents (a crewmate's hook cannot name one: hook_auth::scrub)
    let meta = if entry.file_type().ok()?.is_symlink() {
        // tree-access: the target of such an entry: the owner's own link
        std::fs::metadata(entry.path())
    } else {
        // tree-access: an entry of the session files of the owner's own agents (a crewmate's hook cannot name one: hook_auth::scrub)
        entry.metadata()
    };
    Some(Stat::of(&meta.ok()?))
}

/// The first `max` bytes of a small file beside a transcript.
fn head_of(path: &Path, max: u64) -> Option<String> {
    let mut buf = Vec::new();
    // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
    crate::fs::open_regular(path)
        .ok()?
        .take(max)
        .read_to_end(&mut buf)
        .ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

impl Tree {
    /// Changes whenever [`render`](Self::render) would give something else.
    pub(crate) fn stamp(&self) -> u64 {
        let mut h = DefaultHasher::new();
        let read = |e: &Option<Arc<Mutex<Entry>>>| e.as_ref().map(|e| e.lock().stamp());
        (
            self.root_status,
            &self.title,
            self.root_updated,
            read(&self.root),
            self.reading,
        )
            .hash(&mut h);
        for p in &self.subs {
            (
                &p.id,
                &p.parent,
                p.status,
                p.updated,
                p.duration,
                p.report.is_some(),
                read(&p.entry),
            )
                .hash(&mut h);
        }
        h.finish()
    }

    /// What of the subagents a history shows: who, how each is, and since when.
    pub(crate) fn stamp_of_children(&self) -> u64 {
        let mut h = DefaultHasher::new();
        for p in &self.subs {
            (&p.id, p.status, p.updated, p.report.is_some()).hash(&mut h);
        }
        h.finish()
    }

    /// `[running, waiting, done, failed]` among the subagents.
    pub(crate) fn counts(&self) -> [usize; 4] {
        let mut n = [0; 4];
        for p in &self.subs {
            n[match p.status {
                "running" => 0,
                "completed" => 2,
                "failed" | "aborted" => 3,
                _ => 1,
            }] += 1;
        }
        n
    }

    /// The subagents alone. Takes no lock of the root's entry, which a caller may hold.
    pub(crate) fn render_subagents(&self) -> Value {
        json!({"nodes": self.subs.iter().map(Plan::render).collect::<Vec<_>>()})
    }

    /// `{nodes: [...]}`, root first.
    pub(crate) fn render(&self) -> Value {
        let root_facts = self.root.as_ref().map(|e| e.lock().sum.facts());
        let mut rf = root_facts.unwrap_or_default();
        if self.root_status != "running" {
            rf.now = None;
        }
        let mut root = node(
            "",
            None,
            self.title.clone(),
            Some(self.agent.clone()),
            self.root_status,
            None,
            &rf,
            None,
            None,
            self.root_updated,
        );
        root["todos"] = self
            .root
            .as_ref()
            .filter(|_| self.agent == "omp")
            .and_then(|e| e.lock().sum.todos.clone())
            .unwrap_or(Value::Null);
        let mut nodes = vec![root];
        nodes.extend(self.subs.iter().map(Plan::render));
        json!({"nodes": nodes})
    }
}

impl Plan {
    fn render(&self) -> Value {
        let mut f = self
            .entry
            .as_ref()
            .map(|e| e.lock().sum.facts())
            .unwrap_or_default();
        // Omp's own figures, when the parent kept them, beat what the transcript implies.
        f.context_window = self.progress.context_window.or(f.context_window);
        f.context_tokens = self.progress.context_tokens.or(f.context_tokens);
        if f.thinking.is_none() {
            f.thinking.clone_from(&self.progress.thinking);
        }
        let report = self
            .report
            .as_ref()
            .and_then(|p| head_of(p, 4 * REPORT_CHARS as u64 + 256))
            .map(|r| clip(r.trim(), REPORT_CHARS));
        let meta: Value = self
            .meta
            .as_ref()
            .and_then(|p| head_of(p, 64 << 10))
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        let claude = self.meta.is_some();
        let (name, agent) = if claude {
            (
                meta["description"].as_str().map(str::to_string),
                meta["agentType"].as_str().map(str::to_string),
            )
        } else {
            (Some(self.name.clone()), self.agent.clone())
        };
        let task = meta["description"]
            .as_str()
            .map(str::to_string)
            .or_else(|| self.task.clone());
        let mut n = node(
            &self.id,
            Some(&self.parent),
            name,
            agent,
            self.status,
            task,
            &f,
            self.duration,
            report,
            self.updated,
        );
        if self.status != "running" {
            n["now"] = Value::Null;
        }
        n
    }
}

/// Milliseconds from an RFC 3339 `start` to `end_ms` (epoch ms).
fn elapsed_ms(start: &str, end_ms: Option<u64>) -> Option<u64> {
    let start = parse_rfc3339_ms(start)?;
    end_ms?.checked_sub(start)
}

/// `2026-10-25T19:27:48.388Z` → epoch ms (UTC only: omp writes nothing else).
pub(super) fn parse_rfc3339_ms(s: &str) -> Option<u64> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut t = hms.split(':').map(|p| p.parse::<i64>().ok());
    let (h, mi, sec) = (t.next()??, t.next()??, t.next()??);
    let ms: i64 = format!("{frac:0<3}")[..3].parse().ok()?;
    // Days since 1970-01-01 (Howard Hinnant's civil-from-days, inverted).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000 + ms).ok()
}

#[cfg(test)]
#[path = "tree_tests.rs"]
mod tests;
