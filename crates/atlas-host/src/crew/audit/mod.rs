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
//!   never stops the audit. A file that cannot be moved (Windows refuses a rename while another program holds the
//!   file open) skips the rotation the same way, logged once: nothing is deleted or overwritten to make room, so a
//!   segment of the chain is never lost to a rotation. Queries read the live files; the archives are for `zcat`.
//! - Durable: approval lines (`approval_*`), secret lines (`secret_*`) and policy changes are flushed to disk before `record` returns, with no
//!   lock held: one lock per log numbers the lines and rotates, the write and the fsync happen after it is released
//!   (`O_APPEND` keeps each line whole), so approvals of different tasks do not queue behind each other's disk.
//! - Owner-only (0600): it holds tool inputs.
//!
//! The recorders live where the facts are: [`observe`] watches the agent hub for tool calls and
//! approvals, the runner records task lifecycle, the handlers record changes.

mod accept;
mod chain;
#[cfg(test)]
mod chain_tests;
mod changes;
mod export;
mod key;
mod observe;
mod redact;
#[cfg(test)]
mod tests;
pub mod tool;
mod verify;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Map, Value};

pub(crate) use accept::Refused;
pub(crate) use changes::{digest, output_digest};
#[cfg(all(test, unix))]
pub(crate) use export::head_payload;
pub(crate) use observe::observe;
pub(crate) use verify::LogInfo;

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

#[cfg(test)]
type RenameFault = Option<Arc<dyn Fn(&Path, &Path) -> std::io::Result<()> + Send + Sync>>;

/// What one log keeps under its lock.
#[derive(Default)]
struct LogState {
    /// Where the chain stands, as this process last wrote it (unknown until the log is first written).
    cursor: Option<chain::Cursor>,
    /// Writes that failed since the last one that worked: `(count, first ts, last ts)`.
    failures: Option<(u64, u64, u64)>,
    /// Appends made without the cross-process lock since the last line that says so.
    lock_misses: u64,
    /// The thread compressing the file this log last set aside: at most one per log.
    archive: Option<std::thread::JoinHandle<()>>,
    /// Rotations that could not move a file, since the last one that worked (`audit_rotation_failed`).
    rotation_failures: Option<RotationFailures>,
}

/// A streak of failed rotations: said on stderr when it starts, in the chain at its first record and again when a
/// rotation works (with the final count), so a log that keeps growing past its size has its reason in the log itself.
struct RotationFailures {
    count: u64,
    first_ts: u64,
    last_ts: u64,
    /// The file the last failed step could not move.
    file: String,
    /// A line in the chain already says so.
    reported: bool,
    /// A rotation has worked since: the next record says how it ended, then the streak is forgotten.
    recovered: bool,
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
    /// Test seam: runs in every record at the point the flush happens (after the log's lock is released), standing
    /// in for a slow disk: a test blocks in it to see which writers are inside at once.
    #[cfg(test)]
    write_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Test seam: runs first in every archive thread, standing in for a slow disk or a busy machine; a test blocks in
    /// it to hold an archive back for as long as it likes.
    #[cfg(test)]
    archive_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Test seam: asked before every rename of a rotation, `(from, to)`; an `Err` is the rename failing with it (a
    /// file another program holds open, which Windows refuses to move), and the file is not touched.
    #[cfg(test)]
    rename_fault: Mutex<RenameFault>,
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
            archive_hook: Mutex::new(None),
            #[cfg(test)]
            rename_fault: Mutex::new(None),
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
        let mut v = redact::secrets_of(&self.store, crewmate, minted);
        v.extend(redact::agent_env_secrets(&self.base));
        // The API keys of the engine accounts (`engine_accounts`): no crewmate may see one in what it or the audit holds.
        v.extend(crate::crew::engine_accounts::key_secrets(&self.base));
        v.sort_by_key(|(_, val)| std::cmp::Reverse(val.len()));
        v
    }

    /// The values [`Audit::secrets`] holds, for what hides them by itself (a held turn's journal).
    pub(crate) fn secret_values(&self, crewmate: &str) -> Vec<String> {
        self.secrets(crewmate).into_iter().map(|(_, v)| v).collect()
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

    /// The `(name, value)` pairs the audit replaces for `crewmate`: what text written piece by piece has to keep out of
    /// every piece (`crew::stream`).
    pub(crate) fn secret_pairs(&self, crewmate: &str) -> Vec<(String, String)> {
        redact::guarded(self.secrets(crewmate), &redact::hook_token(&self.base))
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
        self.set_archive_hook(move || std::thread::sleep(d));
    }

    /// Hold every archive thread started from now on in `hook` before it archives.
    #[cfg(test)]
    pub(crate) fn set_archive_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.archive_hook.lock() = Some(Arc::new(hook));
    }

    #[cfg(test)]
    pub(crate) fn set_rename_fault(
        &self,
        fault: impl Fn(&Path, &Path) -> std::io::Result<()> + Send + Sync + 'static,
    ) {
        *self.rename_fault.lock() = Some(Arc::new(fault));
    }

    #[cfg(test)]
    pub(crate) fn clear_rename_fault(&self) {
        *self.rename_fault.lock() = None;
    }

    /// The rename of a rotation step.
    fn mv(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        #[cfg(test)]
        {
            let fault = self.rename_fault.lock().clone();
            if let Some(fault) = fault {
                fault(from, to)?;
            }
        }
        std::fs::rename(from, to)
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

    pub(crate) fn path(&self, crewmate: Option<&str>) -> PathBuf {
        match crewmate {
            Some(id) => self.store.crewmate_dir(id).join(FILE),
            None => self.base.join(CREW_FILE),
        }
    }

    /// The phone commands' log, `<hostd dir>/mobile/audit.log`.
    pub(crate) fn mobile_path(&self) -> PathBuf {
        self.base.join("mobile").join("audit.log")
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
        let secrets = match crewmate {
            Some(id) => self.secrets(id),
            None => {
                let mut v = redact::agent_env_secrets(&self.base);
                v.extend(crate::crew::engine_accounts::key_secrets(&self.base));
                v
            }
        };
        redact::scrub(&mut entry, &secrets, &redact::hook_token(&self.base));
        // What decides who may do what is on disk before the decision takes effect.
        let durable = kind.starts_with("approval_")
            || kind.starts_with("secret_")
            || kind.starts_with("audit_key_")
            || kind.starts_with("audit_history_")
            || entry["field"] == "policy";
        self.append(&path, entry, durable, crewmate.is_none())
    }

    /// What a paired phone commanded (`mobile/audit.log`): the same chain and bounds as the crew logs. The caller
    /// has already cut what a person typed down to its size.
    pub(crate) fn record_phone(&self, node_id: &str, cmd: &str, args: Value) {
        let entry =
            serde_json::json!({"ts": now_s(), "node_id": node_id, "cmd": cmd, "args": args});
        if let Err(e) = self.append(&self.mobile_path(), entry, false, true) {
            // i18n-ignore: log
            eprintln!("atlas crew: audit: cannot record a phone command: {e}");
        }
    }

    /// Number, chain, rotate and write `entry` (a JSON object), then flush it when `durable`.
    ///
    /// Under the log's lock (and the file lock beside it): the log's end is checked against what this process wrote
    /// last, the line gets its `seq` and the `prev_hash` of the line before it, the log rotates if it is full and the
    /// line is written. So the order on disk is the order of the chain. The flush, which can take a disk's time, is
    /// after the locks, on the file that was written. The cursor moves only once the write succeeded: a failed write
    /// leaves no hole in `seq` and no hash nobody wrote.
    fn append(
        &self,
        path: &Path,
        entry: Value,
        durable: bool,
        make_dir: bool,
    ) -> std::io::Result<()> {
        let log = self.log(path);
        let file = {
            let mut state = log.lock();
            // A crewmate's folder is never made here (`try_record` checked it): a line for one deleted since fails to
            // open instead of bringing the folder back with only an audit in it.
            if make_dir && let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            let (_file_lock, locked) = lock_log(path);
            if !locked {
                // Another process holds the log (or the lock file cannot be had): write anyway, say so loudly, and
                // leave a line in the log itself (`audit_lock_skipped`), so a false alarm in verify has its reason.
                state.lock_misses += 1;
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: audit: wrote {} without its file lock ({} times)",
                    path.display(),
                    state.lock_misses
                );
            }
            let len = std::fs::metadata(path).map_or(0, |m| m.len());
            let mut markers: Vec<(&str, Value)> = vec![];
            let (mut seq, mut hash) = match &state.cursor {
                Some(c) if c.len == len => (c.seq, c.hash.clone()),
                prior => {
                    let tail = chain::read_tail(path, self.keep);
                    match prior {
                        // The log ends earlier than this process left it: its tail was cut while hostd ran.
                        Some(p) if tail.seq < p.seq => {
                            markers.push(chain::shorter_marker(p, tail.seq));
                            (p.seq, p.hash.clone())
                        }
                        // It is as long as before or longer, but the line this process wrote last is not the line
                        // that is there now: the tail was rewritten (cut and padded back, or replaced). The chain
                        // goes on from what this process wrote, so the rewrite shows as a break.
                        Some(p)
                            if chain::hash_at(path, self.keep, p.seq).as_deref()
                                != Some(p.hash.as_str()) =>
                        {
                            markers.push(chain::rewritten_marker(p, tail.seq));
                            (p.seq, p.hash.clone())
                        }
                        // Lines nobody chained (an older hostd's, or by hand): seal them.
                        _ if !tail.chained => {
                            markers.push(chain::marker(&tail));
                            (tail.seq, tail.hash)
                        }
                        // A last line whose number no writer could have reached since this process wrote (a line planted
                        // at the top of the range turns the audit off for good if it is adopted): not adopted, the chain
                        // goes on from what this process wrote.
                        Some(p) if tail.seq > p.seq.saturating_add(MAX_FOREIGN_LINES) => {
                            markers.push(chain::rewritten_marker(p, tail.seq));
                            (p.seq, p.hash.clone())
                        }
                        // The same with nothing of this process's to go on from: start again, the way back in the
                        // numbers is a break the verifier shows.
                        None if tail.seq > MAX_PLAUSIBLE_SEQ => {
                            markers.push(chain::implausible_marker(&tail));
                            (0, tail.hash)
                        }
                        // Empty, ours, or another chained writer's (the successor of a live upgrade): go on after it.
                        _ => (tail.seq, tail.hash),
                    }
                }
            };
            if state.lock_misses > 0 {
                markers.push((
                    "audit_lock_skipped",
                    serde_json::json!({"count": state.lock_misses}),
                ));
            }
            let mut rotation_reported = false;
            if let Some(r) = &state.rotation_failures
                && (!r.reported || r.recovered)
            {
                markers.push((
                    "audit_rotation_failed",
                    serde_json::json!({"count": r.count, "first_ts": r.first_ts, "last_ts": r.last_ts, "file": r.file}),
                ));
                rotation_reported = true;
            }
            if let Some((count, first_ts, last_ts)) = state.failures {
                markers.push((
                    "audit_write_failed",
                    serde_json::json!({"count": count, "first_ts": first_ts, "last_ts": last_ts}),
                ));
            }
            // A tail planted at the top of the range cannot be numbered after: that is an error, never a wrap.
            if seq.checked_add(markers.len() as u64 + 1).is_none() {
                return Err(std::io::Error::other("the audit sequence number overflows"));
            }
            let crewmate_id = entry.get("crewmate_id").cloned();
            let mut lines: Vec<String> = vec![];
            let mut number = |mut e: Value| {
                seq += 1;
                e["seq"] = seq.into();
                e["prev_hash"] = hash.clone().into();
                let line = e.to_string();
                hash = atlas_core::audit_chain::hash_line(&line);
                lines.push(line);
            };
            for (kind, fields) in markers {
                let mut m = serde_json::json!({"ts": now_s(), "kind": kind});
                if let Some(id) = &crewmate_id {
                    m["crewmate_id"] = id.clone();
                }
                if let (Some(obj), Value::Object(f)) = (m.as_object_mut(), fields) {
                    obj.extend(f);
                }
                number(m);
            }
            number(entry);
            let added: u64 = lines.iter().map(|l| l.len() as u64 + 1).sum();
            if std::fs::metadata(path).is_ok_and(|m| m.len() + added > self.max_bytes) {
                self.rotate(path, &mut state);
            }
            let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
            let (file, new_len) = match jsonl::append_lines_unsynced(path, &refs) {
                Ok(w) => w,
                Err(e) => {
                    // The log is not kept: count it, and say so in the log on the next write that works.
                    let t = now_s();
                    let f = state.failures.get_or_insert((0, t, t));
                    f.0 += 1;
                    f.2 = t;
                    return Err(e);
                }
            };
            state.failures = None;
            state.lock_misses = 0;
            if rotation_reported {
                state.rotation_failures = match state.rotation_failures.take() {
                    Some(r) if r.recovered => None,
                    Some(r) => Some(RotationFailures {
                        reported: true,
                        ..r
                    }),
                    None => None,
                };
            }
            state.cursor = Some(chain::Cursor {
                seq,
                hash,
                len: new_len,
            });
            file
        };
        #[cfg(test)]
        {
            let hook = self.write_hook.lock().clone();
            if let Some(hook) = hook {
                hook();
            }
        }
        if durable {
            file.sync_data()?;
        }
        Ok(())
    }

    /// Where the log at `path` stands: its last line's `seq` and hash, `None` when it has no numbered line. Read from
    /// disk under the log's lock, so it is what a reader of the files would find.
    pub(crate) fn head(&self, path: &Path) -> Option<atlas_core::audit_chain::Head> {
        let log = self.log(path);
        let state = log.lock();
        let _file = lock_log(path);
        // What this process wrote last, when the file is as long as it left it: no read at all.
        if let Some(c) = &state.cursor
            && std::fs::metadata(path).is_ok_and(|m| m.len() == c.len)
        {
            return Some(atlas_core::audit_chain::Head {
                seq: c.seq,
                hash: c.hash.clone(),
            });
        }
        let t = chain::read_tail(path, self.keep);
        (!t.empty).then_some(atlas_core::audit_chain::Head {
            seq: t.seq,
            hash: t.hash,
        })
    }

    /// `audit.jsonl` → `.1` → `.2` …; the oldest of the `keep` files is handed to a thread that archives it. A step
    /// that fails is logged once and the rotation stops there, with every file where it is: nothing is deleted or
    /// renamed over to make room, and the audit goes on writing to the live file, which the next record rotates.
    /// Called with the log's lock held, so it never waits: when the previous archive of this log is still running
    /// there is no room to set another file aside (at most one waits, so a burst cannot pile them up), and the
    /// rotation is skipped. The live file runs over `max_bytes` for a moment and the next record tries again.
    fn rotate(&self, path: &Path, state: &mut LogState) {
        let nth = |n: usize| {
            let mut s = path.as_os_str().to_owned();
            s.push(format!(".{n}"));
            PathBuf::from(s)
        };
        // The first free place in the row `.1` … `.{keep-1}`: the files shift up to it and nothing else moves, so a
        // retry after a failed step fills the hole the failure left instead of sending one more file to the archive.
        // No free place: the oldest file is set aside to be archived, which frees the last one.
        let mut archive = false;
        let hole = match (1..self.keep).find(|&n| !nth(n).exists()) {
            Some(n) => n,
            None => {
                let oldest = if self.keep > 1 {
                    nth(self.keep - 1)
                } else {
                    path.to_path_buf()
                };
                if state.archive.as_ref().is_some_and(|h| !h.is_finished()) {
                    return;
                }
                // A finished thread: nothing to wait for.
                if let Some(h) = state.archive.take() {
                    let _ = h.join();
                }
                // Under a name nothing else touches, so the shift below cannot overwrite it while it is compressed.
                // A file that will not move stays where it is (it holds entries nothing else has): the rotation is
                // skipped and the next record tries again.
                let pending = pending_name(path, first_seq(&oldest));
                if let Err(e) = self.mv(&oldest, &pending) {
                    note_rotation_failed(state, &oldest, &e);
                    return;
                }
                archive = true;
                self.keep.saturating_sub(1)
            }
        };
        // Each step moves a file onto the name the step before freed, so one that fails leaves every file where it
        // was (the next record starts the shift again) instead of letting a later step overwrite what is there.
        let shifted = (1..hole)
            .rev()
            .try_for_each(|n| self.mv(&nth(n), &nth(n + 1)).map_err(|e| (nth(n), e)))
            .and_then(|()| {
                if self.keep > 1 {
                    self.mv(path, &nth(1)).map_err(|e| (path.to_path_buf(), e))
                } else {
                    Ok(())
                }
            });
        match shifted {
            Ok(()) => {
                if let Some(r) = &mut state.rotation_failures {
                    r.recovered = true;
                }
            }
            Err((file, e)) => note_rotation_failed(state, &file, &e),
        }
        if !archive {
            return;
        }
        let (log, cap) = (path.to_path_buf(), self.archives_kept);
        #[cfg(test)]
        let hook = self.archive_hook.lock().clone();
        state.archive = Some(std::thread::spawn(move || {
            #[cfg(test)]
            if let Some(hook) = hook {
                hook();
            }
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

    /// `(seq, ts)` of the oldest entry the readable files of this log still hold, `None` for a log with no entry. With
    /// `seq` above 1 older entries existed and were archived or dropped: a count over a window that starts before `ts`
    /// is missing what they held.
    pub(crate) fn oldest(&self, crewmate: Option<&str>) -> Option<(u64, u64)> {
        let path = self.path(crewmate);
        let log = self.log(&path);
        let _writer = log.lock(); // not mid-rotation
        files_newest_first(&path, self.keep)
            .into_iter()
            .rev()
            .find_map(|p| {
                let f = std::fs::File::open(p).ok()?;
                jsonl::lines(std::io::BufReader::new(f)).find_map(|l| {
                    let v: Value = serde_json::from_str(&l.text).ok()?;
                    Some((v["seq"].as_u64()?, v["ts"].as_u64()?))
                })
            })
    }
}

/// Say once that a rotation could not move `file` (and that nothing was deleted for it).
fn note_rotation_failed(state: &mut LogState, file: &Path, e: &std::io::Error) {
    let now = now_s();
    let name = file
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    match &mut state.rotation_failures {
        // The streak goes on (one that worked in between is said when the streak ends for good).
        Some(r) => {
            r.count += 1;
            r.last_ts = now;
            r.file = name;
            r.recovered = false;
        }
        None => {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: audit: cannot rotate {} (it stays, and the next record tries again): {e}",
                file.display()
            );
            state.rotation_failures = Some(RotationFailures {
                count: 1,
                first_ts: now,
                last_ts: now,
                file: name,
                reported: false,
                recovered: false,
            });
        }
    }
}

/// `<log>.<first seq>.archiving`: a rotated file waiting to be compressed. The number is the first `seq` of the file
/// unless a file of the archive already has it (a chain that started again from 1, or a file without a numbered line,
/// which is 0): the next free number then, so the name never replaces one segment with another (a rename over an
/// existing file replaces it on every platform, and an archive whose `.gz` exists is dropped as already done).
fn pending_name(log: &Path, first_seq: u64) -> PathBuf {
    let named = |n: u64, kind: &str| {
        let mut s = log.as_os_str().to_owned();
        s.push(format!(".{n}.{kind}"));
        PathBuf::from(s)
    };
    // Upward from `first_seq`, then below it: a file whose first `seq` is the last number there is (its content is
    // not to be trusted) still finds a name.
    let n = (first_seq..=u64::MAX)
        .chain(0..first_seq)
        .find(|&n| {
            ["archiving", "gz", "tmp"]
                .iter()
                .all(|k| std::fs::symlink_metadata(named(n, k)).is_err())
        })
        .unwrap_or(first_seq);
    named(n, "archiving")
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

/// `audit.archive-lock` beside `audit.jsonl` (as `audit.lock` is the writers'): held by whoever archives `log`. Two
/// hostd processes hold the same log for a moment in a live upgrade (Unix), and each has an archive thread: without it
/// one deletes the other's temporary file as a crash's. Not a name `archive_files` lists.
fn lock_archive(log: &Path) -> Option<std::fs::File> {
    let name = log.with_extension("archive-lock");
    let f = atlas_core::sys::owner_only(
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true),
    )
    .open(name)
    .ok()?;
    atlas_core::sys::try_lock(&f).ok()?.then_some(f)
}

/// Compress every rotated file of `log` that waits, then keep the newest `cap` archives (by the `ts` of their first
/// line). Each archive is written under a temporary name, flushed and renamed, then its source goes: a crash leaves
/// a whole archive or none, and a file that fails stays for the next rotation to try again (and is logged). Another
/// process archiving the same log at the moment (see [`lock_archive`]) is not waited for: its pass is the one that
/// runs, and what it missed waits for the next rotation.
fn archive_pending(log: &Path, cap: usize) {
    let Some(_archiver) = lock_archive(log) else {
        return;
    };
    for (_, file, state) in archive_files(log) {
        match state {
            Archive::Done => continue,
            // The lock makes this archiver the only one, so a temporary file nobody is writing is a crash's.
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
    // The oldest archives go, by the `ts` of each one's first line (then its number): that is in the chain, where a
    // file's modification time is not (a backup restore, a copy or a `touch` resets it, and the newest segment would
    // go first), and a number is a segment's first `seq`, which is low for the newest segment of a chain that began
    // again. A file still waiting for its archive holds entries nothing else has and is never dropped.
    let mut done: Vec<(u64, u64, PathBuf)> = archive_files(log)
        .into_iter()
        .filter(|(_, _, state)| *state == Archive::Done)
        .map(|(n, file, _)| (archive_age(&file), n, file))
        .collect();
    done.sort();
    // A clock that went back (a dead battery, a restored snapshot) gives the newest segment of a chain that goes on a
    // `ts` below every other archive's, and by `ts` alone it would go in the pass that wrote it. The archive with the
    // highest number is the newest segment of a chain that goes on, so it is never pruned.
    if let Some(newest) = (0..done.len()).max_by_key(|&i| done[i].1) {
        done.remove(newest);
        for (_, _, file) in done.iter().take((done.len() + 1).saturating_sub(cap)) {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The age of the archive `file`, in unix seconds: the `ts` of its first line, which only the first block of the
/// gzip has to be read for. When that line cannot be read (a torn archive, a first line without a `ts`) the file's
/// modification time stands in, which is the weaker signal and is only a fallback.
fn archive_age(file: &Path) -> u64 {
    use std::io::{BufRead, Read};
    let first_ts = || -> Option<u64> {
        let gz = flate2::read::GzDecoder::new(std::fs::File::open(file).ok()?);
        // A first line is far under this (a line is capped, and a file is rotated at [`MAX_BYTES`]); stopping at it
        // keeps a damaged archive from being read whole.
        let mut lines = std::io::BufReader::new(gz.take(MAX_BYTES));
        let mut line = String::new();
        lines.read_line(&mut line).ok()?;
        serde_json::from_str::<Value>(&line).ok()?["ts"].as_u64()
    };
    first_ts().unwrap_or_else(|| {
        std::fs::metadata(file)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs())
    })
}

fn archive_one(file: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let target = file.with_extension("gz");
    if target.exists() {
        // Archived already (a crash between the rename and the removal): the copy is all that is left to drop.
        return std::fs::remove_file(file);
    }
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::copy(&mut std::fs::File::open(file)?, &mut gz)?;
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

/// The most lines another writer can have appended to a log since this process wrote its last (the successor of a live
/// upgrade, for a moment): a tail further on than this is not a writer's.
const MAX_FOREIGN_LINES: u64 = 4096;
/// A line number no log reaches (and no client reads back: JavaScript's last safe integer).
const MAX_PLAUSIBLE_SEQ: u64 = (1 << 53) - 1;

/// The live file's lock, held while a log is numbered, rotated and written: `<log>.lock` beside it (`audit.lock`; a
/// name no archive or rotated file can have). It orders two hostd processes that hold the same log for a moment, the
/// old daemon and its successor in a live upgrade: the second waits (at most a second) instead of numbering the same
/// line. A lock that cannot be had is not an error: the length check of `append` then finds the foreign line.
fn lock_log(path: &Path) -> (Option<std::fs::File>, bool) {
    let Ok(f) = atlas_core::sys::owner_only(
        std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true),
    )
    .open(path.with_extension("lock")) else {
        return (None, false);
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
    loop {
        match atlas_core::sys::try_lock(&f) {
            Ok(true) => return (Some(f), true),
            Ok(false) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            _ => return (Some(f), false),
        }
    }
}
