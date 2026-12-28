//! One incremental reader per session file, shared by every client and by `agent_tree`, `agent_history` and
//! `agents_overview` (#1567): it keeps the byte offset it reached and folds only what is new into a small
//! [`Summary`] (figures, verdicts, todos) and, for a transcript somebody reads as a conversation, a bounded
//! [`Timeline`]. No raw line outlives its parse.
//!
//! A read of up to [`SYNC_BYTES`] happens on the calling (blocking) thread; more than that goes to one background
//! thread, and the reply says `"reading": true` meanwhile. A file that shrank, was replaced or rewrote what was
//! already read is read again from the start.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use parking_lot::Mutex;
use serde_json::Value;

use super::history::{self, Timeline};
use super::tree::Summary;

/// The most one request reads on its own thread; a longer backlog is the background thread's.
pub const SYNC_BYTES: u64 = 8 << 20;
/// What the background thread reads before it lets go of a file's lock.
const CHUNK: u64 = 1 << 20;
/// A line past this is skipped: omp's longest (a tool result with a picture) is a few MB.
const MAX_LINE: usize = 32 << 20;
/// How much of what was read is compared again to see that a file grew rather than was rewritten.
const CHECK: usize = 64;
/// An entry nobody asked about for this long is released.
const IDLE: Duration = Duration::from_secs(600);

/// A new number for every transcript read from its start, unique across restarts of hostd.
pub(crate) fn epoch() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let base = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64);
    base.wrapping_add(NEXT.fetch_add(1, Ordering::Relaxed))
}

/// What of a file's metadata says whether it changed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stat {
    pub len: u64,
    pub modified: Option<SystemTime>,
    /// Creation time: a file written anew and renamed over the old one has another.
    born: Option<SystemTime>,
}

impl Stat {
    pub fn of(m: &std::fs::Metadata) -> Self {
        Self {
            len: m.len(),
            modified: m.modified().ok(),
            born: m.created().ok(),
        }
    }
}

/// Everything known of one transcript.
#[derive(Default)]
pub struct Entry {
    /// What the file looked like when it was last read to its end.
    stat: Option<Stat>,
    offset: u64,
    /// The last bytes before `offset`.
    seen: Vec<u8>,
    /// Changes whenever the file is read again from its start.
    pub epoch: u64,
    pub sum: Summary,
    /// The conversation: kept for the files somebody reads as one.
    pub timeline: Option<Timeline>,
    /// The title omp keeps (and rewrites in place) at the head of the file.
    pub head_title: Option<String>,
    /// Bytes read from the transcript since this entry exists (tests: an unchanged poll reads none).
    pub read: u64,
}

impl Entry {
    fn restart(&mut self, timeline: bool) {
        *self = Self {
            epoch: epoch(),
            timeline: timeline.then(Timeline::default),
            read: self.read,
            ..Self::default()
        };
    }

    /// Read to its end at least once.
    pub(crate) fn is_read(&self) -> bool {
        self.stat.is_some()
    }

    /// Changes with every byte read.
    pub(crate) fn stamp(&self) -> (u64, u64) {
        (self.epoch, self.offset)
    }

    /// Bytes still to read of a file that looks like `now`; `None` when nothing changed.
    fn backlog(&self, now: Stat) -> Option<u64> {
        if self.stat == Some(now) {
            return None;
        }
        Some(if now.len < self.offset {
            now.len
        } else {
            now.len - self.offset
        })
    }

    /// Read up to about `budget` bytes of what is new. `true` once the file is read to its end.
    fn advance(&mut self, path: &Path, now: Stat, budget: u64) -> std::io::Result<bool> {
        if self.stat == Some(now) {
            return Ok(true);
        }
        // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
        let mut file = std::fs::File::open(path)?;
        let replaced = self.stat.is_some_and(|s| s.born != now.born);
        if replaced || now.len < self.offset || !self.still_there(&mut file)? {
            self.restart(self.timeline.is_some());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut lines = BufReader::with_capacity(64 << 10, file);
        let mut line = Vec::new();
        let start = self.offset;
        let done = loop {
            if self.offset - start >= budget {
                break false;
            }
            line.clear();
            let n = (&mut lines)
                .take(MAX_LINE as u64)
                .read_until(b'\n', &mut line)?;
            if n == 0 {
                break true;
            }
            self.read += n as u64;
            let ended = line.last() == Some(&b'\n');
            if !ended && n == MAX_LINE {
                // Longer than any real line: stream past it.
                let mut skipped = n as u64;
                loop {
                    line.clear();
                    let m = (&mut lines).take(64 << 10).read_until(b'\n', &mut line)?;
                    skipped += m as u64;
                    if m == 0 || line.last() == Some(&b'\n') {
                        break;
                    }
                }
                self.offset += skipped;
                self.seen.clear();
                continue;
            }
            match serde_json::from_slice::<Value>(&line) {
                Ok(v) => {
                    self.sum.add(&v);
                    if let Some(t) = &mut self.timeline {
                        t.add(&v, self.offset);
                    }
                }
                // The writer is in the middle of this line: leave it for the next read.
                Err(_) if !ended => break true,
                Err(_) => {}
            }
            self.offset += n as u64;
            self.seen
                .extend_from_slice(&line[n.saturating_sub(CHECK)..]);
            let cut = self.seen.len().saturating_sub(CHECK);
            self.seen.drain(..cut);
        };
        if let Some(t) = &mut self.timeline {
            t.commit();
        }
        if done {
            self.stat = Some(now);
            // omp rewrites the title line where it is: the offset never passes over it again.
            let head = path.to_str().and_then(history::title);
            if let (Some(t), Some(new), Some(old)) = (&mut self.timeline, &head, &self.head_title)
                && new != old
            {
                t.retitle(new);
            }
            self.head_title = head;
        }
        Ok(done)
    }

    /// Whether what was read last is still where it was read.
    fn still_there(&mut self, file: &mut std::fs::File) -> std::io::Result<bool> {
        if self.seen.is_empty() {
            return Ok(true);
        }
        let mut now = [0; CHECK];
        let want = self.seen.len();
        file.seek(SeekFrom::Start(self.offset - want as u64))?;
        file.read_exact(&mut now[..want])?;
        Ok(now[..want] == self.seen[..])
    }
}

/// What one request may still read on its own thread.
pub struct Budget(pub u64);

impl Default for Budget {
    fn default() -> Self {
        Self(SYNC_BYTES)
    }
}

impl Budget {
    /// Read everything, however long: callers with no one waiting on a reply.
    pub fn all() -> Self {
        Self(u64::MAX)
    }
}

struct Slot {
    entry: Arc<Mutex<Entry>>,
    used: Instant,
}

#[derive(Default)]
struct Files {
    open: HashMap<PathBuf, Slot>,
    swept: Option<Instant>,
}

/// The readers of one hostd.
#[derive(Clone, Default)]
pub struct Readers(Arc<Inner>);

#[derive(Default)]
struct Inner {
    files: Mutex<Files>,
    queue: Mutex<VecDeque<(PathBuf, Arc<Mutex<Entry>>)>>,
    working: AtomicBool,
}

impl Readers {
    fn entry(&self, path: &Path) -> Arc<Mutex<Entry>> {
        let mut files = self.0.files.lock();
        let now = Instant::now();
        if files.swept.is_none_or(|at| now - at > IDLE / 4) {
            files.swept = Some(now);
            files.open.retain(|_, s| now - s.used < IDLE);
        }
        if let Some(s) = files.open.get_mut(path) {
            s.used = now;
            return s.entry.clone();
        }
        let entry = Arc::new(Mutex::new(Entry {
            epoch: epoch(),
            ..Entry::default()
        }));
        files.open.insert(
            path.to_path_buf(),
            Slot {
                entry: entry.clone(),
                used: now,
            },
        );
        entry
    }

    /// What is already known of `path`, without reading anything.
    pub fn peek(&self, path: &Path) -> Option<Arc<Mutex<Entry>>> {
        let mut files = self.0.files.lock();
        let s = files.open.get_mut(path)?;
        s.used = Instant::now();
        Some(s.entry.clone())
    }

    /// The reader of `path`, brought up to date with what `now` says of the file, and whether it still has a backlog
    /// (then the background thread has it). `timeline` also keeps its conversation.
    pub fn refresh(
        &self,
        path: &Path,
        now: Stat,
        timeline: bool,
        budget: &mut Budget,
    ) -> std::io::Result<(Arc<Mutex<Entry>>, bool)> {
        let entry = self.entry(path);
        let reading = {
            let mut e = entry.lock();
            if timeline && e.timeline.is_none() {
                if e.offset == 0 {
                    e.timeline = Some(Timeline::default());
                } else {
                    e.restart(true);
                }
            }
            match e.backlog(now) {
                None => false,
                Some(n) if n <= budget.0 => {
                    budget.0 -= n;
                    !e.advance(path, now, u64::MAX)?
                }
                Some(_) => true,
            }
        };
        if reading {
            self.enqueue(path, &entry);
        }
        Ok((entry, reading))
    }

    fn enqueue(&self, path: &Path, entry: &Arc<Mutex<Entry>>) {
        let mut queue = self.0.queue.lock();
        if !queue.iter().any(|(p, _)| p == path) {
            queue.push_back((path.to_path_buf(), entry.clone()));
        }
        if !self.0.working.swap(true, Ordering::SeqCst) {
            let inner = self.0.clone();
            let spawned = std::thread::Builder::new()
                .name("session-reader".into())
                .spawn(move || work(&inner));
            if spawned.is_err() {
                self.0.working.store(false, Ordering::SeqCst);
            }
        }
    }
}

/// The background thread: one file at a time, its lock free between chunks, gone when the queue is empty.
fn work(inner: &Inner) {
    loop {
        let (path, entry) = {
            let queue = inner.queue.lock();
            match queue.front() {
                Some((p, e)) => (p.clone(), e.clone()),
                None => {
                    inner.working.store(false, Ordering::SeqCst);
                    return;
                }
            }
        };
        loop {
            // tree-access: omp's session files of the user's own agents (a crewmate's hook cannot name a session file: hook_auth::scrub)
            let Ok(meta) = std::fs::metadata(&path) else {
                break;
            };
            let done = entry.lock().advance(&path, Stat::of(&meta), CHUNK);
            if !matches!(done, Ok(false)) {
                break;
            }
            std::thread::yield_now();
        }
        inner.queue.lock().pop_front();
    }
}
