//! The append-only audit of what crewmates do and who decided what (issue #201): every tool call
//! the agent reports (full name and input), every approval asked and how it ended, task lifecycle,
//! configuration changes, pause/resume, crewmate create/delete.
//!
//! One writer ([`Audit::record`]) behind one lock, one JSON object per line:
//! `{seq, ts, kind, crewmate_id?, ...fields}`.
//!
//! - A crewmate's entries go to `<crew dir>/<id>/audit.jsonl`; crew-wide ones (create/delete,
//!   pause/resume) to `<base>/crew-audit.jsonl`, which survives a crewmate's deletion.
//! - Redaction runs on every write: the values of the crewmate's secrets and the hook token (both read
//!   at write time, so a secret set a minute ago is covered) become `[secret:NAME]`; a string over
//!   [`MAX_STRING`] is cut with a marker saying how much was dropped.
//! - Bounded: a file over `max_bytes` rotates to `audit.jsonl.1` …, keeping `keep` files in all. The oldest one
//!   is not deleted: a thread compresses it into a gzip of its own, `audit.jsonl.<first seq>.gz`, written under a
//!   temporary name and renamed (a crash leaves a whole archive or none, and a bad one costs only itself). The
//!   newest [`ARCHIVES_KEPT`] archives are kept. At most one rotated file waits for its archive (and its temporary
//!   copy) per log: a rotation that finds the previous archive of its log unfinished is skipped (the live file runs
//!   over its size for a moment, the next record tries again), so the files on disk are `keep` live ones, that one,
//!   and the archives, and no writer ever waits for an archive, its own log's or another's.
//!   Both invariants hold together: at most one file per log is pending archive, and nothing waits under the writer's
//!   lock (a rotation is skipped while that log's archive is still running, never waited for). A failing archive is logged and retried at the next rotation; it
//!   never stops the audit. Queries read the live files; the archives are for `zcat`.
//! - Durable: approval lines (`approval_*`), secret lines (`secret_*`) and policy changes are flushed to disk before `record` returns, with no
//!   lock held: one lock per log numbers the lines and rotates, the write and the fsync happen after it is released
//!   (`O_APPEND` keeps each line whole), so approvals of different tasks do not queue behind each other's disk.
//! - Owner-only (0600): it holds tool inputs.
//!
//! The recorders live where the facts are: [`observe`] watches the agent hub for tool calls and
//! approvals, the runner records task lifecycle, the handlers record changes.

mod changes;
mod observe;
mod redact;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Map, Value};

pub(crate) use changes::{digest, output_digest};
pub(crate) use observe::observe;

use super::store::{CrewStore, jsonl, now_s};

/// File name of a crewmate's log (and of the rotated `audit.jsonl.1` …).
const FILE: &str = "audit.jsonl";
/// The crew-wide log, next to the crewmate directories (never inside `crew/`, whose children are crewmates).
const CREW_FILE: &str = "crew-audit.jsonl";
/// A file rotates once it holds this much.
const MAX_BYTES: u64 = 1024 * 1024;
/// Files kept per log (the live one and the rotated ones): about 5 MiB at most.
const KEEP: usize = 5;
/// Archives kept per log (each is one rotated file, compressed): about 100 MiB of log, a tenth of that on disk.
pub(crate) const ARCHIVES_KEPT: usize = 100;
/// The longest string stored (bytes); a longer one is cut and says so.
pub(crate) const MAX_STRING: usize = 8 * 1024;
/// How many entries `crewmate_audit` returns when the client gives no limit.
pub(crate) fn default_limit() -> usize {
    200
}

/// Which entries to read (`crewmate_audit` / `crew_audit`).
#[derive(Debug, Clone)]
pub(crate) struct Query {
    /// Only entries at or after this time (unix seconds).
    pub since: Option<u64>,
    /// Newest first, at most this many.
    pub limit: usize,
    /// Only this `kind`.
    pub kind: Option<String>,
}

/// A value the scrub covers for a while.
struct Minted {
    crewmate: String,
    name: String,
    value: String,
    until: u64,
}

/// What one log keeps under its lock.
#[derive(Default)]
struct LogState {
    /// The last sequence number written (unknown until first needed).
    seq: Option<u64>,
    /// The thread compressing the file this log last set aside: at most one per log.
    archive: Option<std::thread::JoinHandle<()>>,
}

pub(crate) struct Audit {
    store: CrewStore,
    base: PathBuf,
    max_bytes: u64,
    keep: usize,
    archives_kept: usize,
    /// One lock per log path, holding its state ([`LogState`]): numbering and rotation happen under it, the write
    /// does not. `read` takes it too, so it never sees a rotation half done. Nothing under it ever waits for a
    /// thread or for another log.
    logs: Mutex<HashMap<PathBuf, Arc<Mutex<LogState>>>>,
    /// The digest of each crewmate's `memory.md` as hostd last saw it (`changes`).
    memory_seen: Mutex<HashMap<String, String>>,
    /// Values hostd minted for a crewmate (an installation token) and leases it handed out, kept in memory only, each
    /// until a margin after its lease ends: what the scrub covers besides the secrets on disk (`crew::secrets`).
    minted: Mutex<Vec<Minted>>,
    /// Seconds added to the clock of the scrub and of the leases: always 0, but for a test that lets a lease expire.
    pub(crate) skew: Arc<std::sync::atomic::AtomicU64>,
    /// Test seam: runs in every record at the point the write happens (after the log's lock is released, before the
    /// file is touched), standing in for a slow disk: a test blocks in it to see which writers are inside at once.
    #[cfg(test)]
    write_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Test seam: how long the archive thread takes before it starts (a slow disk or a busy machine), in ms.
    #[cfg(test)]
    archive_delay_ms: Arc<std::sync::atomic::AtomicU64>,
}

impl Audit {
    pub(crate) fn new(base: &Path) -> Self {
        Self::with_limits(base, MAX_BYTES, KEEP)
    }

    pub(crate) fn with_limits(base: &Path, max_bytes: u64, keep: usize) -> Self {
        Self {
            store: CrewStore::new(base),
            base: base.to_path_buf(),
            max_bytes,
            keep: keep.max(1),
            archives_kept: ARCHIVES_KEPT,
            logs: Mutex::new(HashMap::new()),
            memory_seen: Mutex::new(HashMap::new()),
            minted: Mutex::new(Vec::new()),
            skew: Arc::default(),
            #[cfg(test)]
            write_hook: Mutex::new(None),
            #[cfg(test)]
            archive_delay_ms: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// Unix seconds as the scrub and the leases read them.
    pub(crate) fn now(&self) -> u64 {
        now_s() + self.skew.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Cover `value` (a token hostd minted, a leased secret) in every output of the crewmate until `until`.
    pub(crate) fn note_minted(&self, crewmate: &str, name: &str, value: &str, until: u64) {
        if value.is_empty() {
            return;
        }
        let now = self.now();
        let mut m = self.minted.lock();
        m.retain(|x| x.until > now);
        if let Some(x) = m
            .iter_mut()
            .find(|x| x.crewmate == crewmate && x.value == value)
        {
            x.until = x.until.max(until);
            return;
        }
        m.push(Minted {
            crewmate: crewmate.to_string(),
            name: name.to_string(),
            value: value.to_string(),
            until,
        });
    }

    /// Every `(name, value)` the crewmate's outputs must not carry now: its secrets, the values minted for it, and
    /// the hook token of its own.
    fn secrets(&self, crewmate: &str) -> Vec<(String, String)> {
        let now = self.now();
        let minted: Vec<(String, String)> = self
            .minted
            .lock()
            .iter()
            .filter(|x| x.crewmate == crewmate && x.until > now)
            .map(|x| (x.name.clone(), x.value.clone()))
            .collect();
        redact::secrets_of(&self.store, crewmate, minted)
    }

    /// [`Audit::record`] that says whether the line is on disk: for what must not happen without a record (a secret
    /// read). The line is flushed before this returns.
    pub(crate) fn record_checked(
        &self,
        crewmate: Option<&str>,
        kind: &str,
        fields: Value,
    ) -> std::io::Result<()> {
        self.try_record(crewmate, kind, fields)
    }

    /// `text` with the crewmate's secrets and the hook token replaced, **not cut**: what one agent writes for another
    /// (`crew::delegation`, a chain trigger's `{{result}}`). Exact values only: a secret split, encoded or paraphrased
    /// passes, and so does anything that is not in the crewmate's `secrets.json`.
    pub(crate) fn scrubbed_full(&self, crewmate: &str, text: &str) -> String {
        let secrets = self.secrets(crewmate);
        redact::replace_secrets(text, &secrets, &redact::hook_token(&self.base))
    }

    /// `text` with the hook token replaced, **not cut**: what the owner wrote for the crew to read (organization memory
    /// records). The owner's text has no crewmate's secrets to hold back, and a token pasted into it is still a token.
    pub(crate) fn scrubbed_owner(&self, text: &str) -> String {
        redact::replace_secrets(text, &[], &redact::hook_token(&self.base))
    }

    /// `text` as the audit would store it: the crewmate's secrets and the hook token replaced, capped.
    pub(crate) fn scrubbed(&self, crewmate: &str, text: &str) -> String {
        let mut v = Value::String(text.to_string());
        let secrets = self.secrets(crewmate);
        redact::scrub(&mut v, &secrets, &redact::hook_token(&self.base));
        match v {
            Value::String(s) => s,
            _ => String::new(),
        }
    }

    /// How many archives a log keeps (the newest); a test makes it small.
    #[cfg(test)]
    pub(crate) fn with_archive_cap(mut self, cap: usize) -> Self {
        self.archives_kept = cap;
        self
    }

    /// Wait for the archives being written, of every log (a test that counts the files). Never called by the audit
    /// itself: a writer does not wait for an archive.
    #[cfg(test)]
    pub(crate) fn flush_archives(&self) {
        let logs: Vec<_> = self.logs.lock().values().cloned().collect();
        for log in logs {
            let handle = log.lock().archive.take();
            if let Some(h) = handle {
                let _ = h.join();
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn set_archive_delay(&self, d: std::time::Duration) {
        self.archive_delay_ms
            .store(d.as_millis() as u64, std::sync::atomic::Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn set_write_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.write_hook.lock() = Some(Arc::new(hook));
    }

    /// The lock of the log at `path`.
    fn log(&self, path: &Path) -> Arc<Mutex<LogState>> {
        self.logs
            .lock()
            .entry(path.to_path_buf())
            .or_default()
            .clone()
    }

    fn path(&self, crewmate: Option<&str>) -> PathBuf {
        match crewmate {
            Some(id) => self.store.crewmate_dir(id).join(FILE),
            None => self.base.join(CREW_FILE),
        }
    }

    /// Append one entry. `fields` is a JSON object merged into the entry; anything else is ignored.
    /// A failure is logged (`atlas crew logs`), never raised: the audit must not stop the work it
    /// records, but it must not fail silently either.
    pub(crate) fn record(&self, crewmate: Option<&str>, kind: &str, fields: Value) {
        if let Err(e) = self.try_record(crewmate, kind, fields) {
            // The id is the agent's word when it came from a pane key: shown escaped and capped.
            let who = crewmate.map_or("the crew".to_string(), |id| {
                format!("{:?}", id.chars().take(64).collect::<String>())
            });
            // i18n-ignore: log
            eprintln!("atlas crew: audit: cannot record {kind} for {who}: {e}");
        }
    }

    fn try_record(&self, crewmate: Option<&str>, kind: &str, fields: Value) -> std::io::Result<()> {
        // The audit never makes a crewmate's folder: an id that is not one of this crew's crewmates (the pane key
        // that named it is untrusted) has no entry, and no memory of one is kept either.
        if let Some(id) = crewmate
            && !(crate::crew::store::groups::valid_id(id) && self.store.crewmate_dir(id).is_dir())
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "not a crewmate of this crew",
            ));
        }
        let path = self.path(crewmate);
        let mut entry = Map::new();
        entry.insert("ts".into(), now_s().into());
        entry.insert("kind".into(), kind.into());
        if let Some(id) = crewmate {
            entry.insert("crewmate_id".into(), id.into());
        }
        if let Value::Object(f) = fields {
            entry.extend(f);
        }
        let mut entry = Value::Object(entry);
        let secrets = crewmate.map(|id| self.secrets(id)).unwrap_or_default();
        redact::scrub(&mut entry, &secrets, &redact::hook_token(&self.base));

        let log = self.log(&path);
        let line = {
            let mut state = log.lock();
            let seq = match state.seq {
                Some(n) => n + 1,
                None => last_seq(&path, self.keep) + 1,
            };
            state.seq = Some(seq);
            entry["seq"] = seq.into();
            let line = entry.to_string();
            // A crewmate's folder is never made here (checked above): a line for one deleted since fails to open
            // instead of bringing the folder back with only an audit in it.
            if crewmate.is_none()
                && let Some(d) = path.parent()
            {
                std::fs::create_dir_all(d)?;
            }
            if std::fs::metadata(&path).is_ok_and(|m| m.len() + line.len() as u64 > self.max_bytes)
            {
                self.rotate(&path, &mut state);
            }
            line
        };
        // What decides who may do what is on disk before the decision takes effect: written and flushed with no
        // lock held.
        let durable = kind.starts_with("approval_")
            || kind.starts_with("secret_")
            || entry["field"] == "policy";
        #[cfg(test)]
        {
            let hook = self.write_hook.lock().clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        jsonl::append_line(&path, &line, durable).map(|_| ())
    }

    /// `audit.jsonl` → `.1` → `.2` …; the oldest of the `keep` files is handed to a thread that archives it. A step
    /// that fails is logged and the rotation goes on: the audit must not stop because a file would not move.
    /// Called with the log's lock held, so it never waits: when the previous archive of this log is still running
    /// there is no room to set another file aside (at most one waits, so a burst cannot pile them up), and the
    /// rotation is skipped. The live file runs over `max_bytes` for a moment and the next record tries again.
    fn rotate(&self, path: &Path, state: &mut LogState) {
        let nth = |n: usize| {
            let mut s = path.as_os_str().to_owned();
            s.push(format!(".{n}"));
            PathBuf::from(s)
        };
        let oldest = if self.keep > 1 {
            nth(self.keep - 1)
        } else {
            path.to_path_buf()
        };
        let mut archive = false;
        if oldest.exists() {
            if state.archive.as_ref().is_some_and(|h| !h.is_finished()) {
                return;
            }
            // A finished thread: nothing to wait for.
            if let Some(h) = state.archive.take() {
                let _ = h.join();
            }
            archive = true;
            // Under a name nothing else touches, so the shift below cannot overwrite it while it is compressed.
            let pending = pending_name(path, first_seq(&oldest));
            if let Err(e) = std::fs::rename(&oldest, &pending) {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: audit: cannot set {} aside to archive: {e}",
                    oldest.display()
                );
                let _ = std::fs::remove_file(&oldest);
            }
        }
        for n in (1..self.keep.saturating_sub(1)).rev() {
            if nth(n).exists()
                && let Err(e) = std::fs::rename(nth(n), nth(n + 1))
            {
                // i18n-ignore: log
                eprintln!("atlas crew: audit: cannot rotate {}: {e}", nth(n).display());
            }
        }
        if self.keep > 1
            && let Err(e) = std::fs::rename(path, nth(1))
        {
            // i18n-ignore: log
            eprintln!("atlas crew: audit: cannot rotate {}: {e}", path.display());
        }
        if !archive {
            return;
        }
        let (log, cap) = (path.to_path_buf(), self.archives_kept);
        #[cfg(test)]
        let delay = self.archive_delay_ms.clone();
        state.archive = Some(std::thread::spawn(move || {
            #[cfg(test)]
            std::thread::sleep(std::time::Duration::from_millis(
                delay.load(std::sync::atomic::Ordering::Relaxed),
            ));
            archive_pending(&log, cap);
        }));
    }

    /// Entries matching `q`, newest first. A line that does not parse (a torn write) is skipped.
    pub(crate) fn read(&self, crewmate: Option<&str>, q: &Query) -> Vec<Value> {
        let path = self.path(crewmate);
        let log = self.log(&path);
        let _writer = log.lock(); // not mid-rotation
        let mut out: Vec<Value> = vec![];
        for p in files_newest_first(&path, self.keep) {
            let Ok(f) = std::fs::File::open(&p) else {
                continue;
            };
            let mut file_entries: Vec<Value> = jsonl::lines(std::io::BufReader::new(f))
                .filter_map(|l| serde_json::from_str::<Value>(&l.text).ok())
                .filter(|e| entry_matches(e, q))
                .collect();
            file_entries.reverse();
            out.extend(file_entries);
            if out.len() >= q.limit {
                break;
            }
        }
        out.truncate(q.limit);
        out
    }
}

/// `<log>.<first seq>.archiving`: a rotated file waiting to be compressed.
fn pending_name(log: &Path, first_seq: u64) -> PathBuf {
    let mut s = log.as_os_str().to_owned();
    s.push(format!(".{first_seq}.archiving"));
    PathBuf::from(s)
}

/// The `seq` of the first line of `file` (0 when it has none).
fn first_seq(file: &Path) -> u64 {
    let Ok(f) = std::fs::File::open(file) else {
        return 0;
    };
    jsonl::lines(std::io::BufReader::new(f))
        .find_map(|l| serde_json::from_str::<Value>(&l.text).ok()?["seq"].as_u64())
        .unwrap_or(0)
}

/// Where a file of a log's archive is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Archive {
    /// `<log>.<n>.gz`: compressed.
    Done,
    /// `<log>.<n>.archiving`: a rotated file waiting to be compressed.
    Waiting,
    /// `<log>.<n>.tmp`: an archive a crash left half written.
    Torn,
}

/// The files of `log`'s archive, `(first seq, path, state)`, oldest first.
fn archive_files(log: &Path) -> Vec<(u64, PathBuf, Archive)> {
    let (Some(dir), Some(name)) = (log.parent(), log.file_name().and_then(|n| n.to_str())) else {
        return vec![];
    };
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![];
    };
    let mut out: Vec<(u64, PathBuf, Archive)> = rd
        .filter_map(|e| {
            let file = e.ok()?.file_name().into_string().ok()?;
            let rest = file.strip_prefix(name)?.strip_prefix('.')?;
            let (n, kind) = rest.split_once('.')?;
            let state = match kind {
                "gz" => Archive::Done,
                "archiving" => Archive::Waiting,
                "tmp" => Archive::Torn,
                _ => return None,
            };
            Some((n.parse().ok()?, dir.join(&file), state))
        })
        .collect();
    out.sort();
    out
}

/// Compress every rotated file of `log` that waits, then keep the newest `cap` archives. Each archive is written
/// under a temporary name, flushed and renamed, then its source goes: a crash leaves a whole archive or none, and a
/// file that fails stays for the next rotation to try again (and is logged).
fn archive_pending(log: &Path, cap: usize) {
    for (_, file, state) in archive_files(log) {
        match state {
            Archive::Done => continue,
            // Only one archiver runs at a time, so a temporary file nobody is writing is a crash's.
            Archive::Torn => {
                let _ = std::fs::remove_file(&file);
                continue;
            }
            Archive::Waiting => {}
        }
        if let Err(e) = archive_one(&file) {
            // i18n-ignore: log
            eprintln!("atlas crew: audit: cannot archive {}: {e}", file.display());
        }
    }
    let all = archive_files(log);
    for (_, file, _) in all.iter().take(all.len().saturating_sub(cap)) {
        let _ = std::fs::remove_file(file);
    }
}

fn archive_one(file: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let target = file.with_extension("gz");
    if target.exists() {
        // Archived already (a crash between the rename and the removal): the copy is all that is left to drop.
        return std::fs::remove_file(file);
    }
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&std::fs::read(file)?)?;
    let member = gz.finish()?;
    let tmp = file.with_extension("tmp");
    let mut f = atlas_core::sys::owner_only(
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true),
    )
    .open(&tmp)?;
    f.write_all(&member)?;
    f.sync_data()?;
    drop(f);
    std::fs::rename(&tmp, &target)?;
    std::fs::remove_file(file)
}

fn entry_matches(e: &Value, q: &Query) -> bool {
    q.since.is_none_or(|s| e["ts"].as_u64().unwrap_or(0) >= s)
        && q.kind.as_deref().is_none_or(|k| e["kind"] == k)
}

/// The live file first, then `.1`, `.2` … (newest to oldest).
fn files_newest_first(path: &Path, keep: usize) -> Vec<PathBuf> {
    let mut v = vec![path.to_path_buf()];
    for n in 1..keep {
        let mut s = path.as_os_str().to_owned();
        s.push(format!(".{n}"));
        v.push(PathBuf::from(s));
    }
    v
}

/// The highest `seq` on disk (0 when there is none): numbering continues after a restart.
fn last_seq(path: &Path, keep: usize) -> u64 {
    for p in files_newest_first(path, keep) {
        let Ok(f) = std::fs::File::open(&p) else {
            continue;
        };
        let last = jsonl::lines(std::io::BufReader::new(f))
            .filter_map(|l| serde_json::from_str::<Value>(&l.text).ok()?["seq"].as_u64())
            .last();
        if let Some(n) = last {
            return n;
        }
    }
    0
}
