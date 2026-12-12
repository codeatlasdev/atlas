//! Durable claims: a key taken once, on disk before the work it stands for starts.
//!
//! The one implementation behind every "this already happened": a GitHub delivery id (`github-deliveries.jsonl`
//! of the App's webhook), a webhook trigger's delivery id, a GitHub event id or a commit's `ci_passed` key
//! (`<trigger>_seen.jsonl`), and any `key` of an [`Event`](super::triggers::gate::Event) the gate claims for a
//! trigger. A claim is one line in a file; [`Claims::claim`] says `true` the first time and `false` after, also
//! after a restart, because the file is the memory. A crash after the claim can lose the work it stood for, never
//! repeat it.
//!
//! The file is bounded: past [`MAX_BYTES`] it is cut back to its newest half, so a key older than a few thousand
//! claims is forgotten. Everything here goes through one lock ([`LOCK`]): a lookup and the append that follows it
//! are one step, so two copies of one event that arrive together are claimed by exactly one of them. The lock is
//! held only around hostd's own short file work, never across an await.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use super::store::jsonl;

/// The file is cut back to its newest half once it passes this (a few thousand keys).
pub(crate) const MAX_BYTES: u64 = 256 * 1024;

static LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// The claims kept in one file.
pub(crate) struct Claims {
    path: PathBuf,
    max_bytes: u64,
}

impl Claims {
    pub(crate) fn at(path: PathBuf) -> Self {
        Self::capped(path, MAX_BYTES)
    }

    /// [`Claims::at`] with another size cap (small in tests, where every claim is an fsync).
    pub(crate) fn capped(path: PathBuf, max_bytes: u64) -> Self {
        Self { path, max_bytes }
    }

    /// `<crewmate dir>/<trigger id>_seen.jsonl`: what one trigger has seen.
    pub(crate) fn of_trigger(
        store: &super::store::CrewStore,
        crewmate_id: &str,
        trigger_id: &str,
    ) -> Self {
        Self::at(
            store
                .crewmate_dir(crewmate_id)
                .join(format!("{trigger_id}_seen.jsonl")),
        )
    }

    /// Whether the file exists: a trigger whose file does not is new, and takes the baseline of what is there.
    pub(crate) fn exists(&self) -> bool {
        // tree-access: hostd's own file in the crewmate's folder of the crew store, never its working tree
        self.path.exists()
    }

    pub(crate) fn keys(&self) -> HashSet<String> {
        let _held = LOCK.lock();
        self.load()
    }

    /// Take `key`: `Ok(true)` the first time, `Ok(false)` for a repeat. The key is on disk (flushed) before this
    /// returns `true`; a file that cannot be written is an error, and the key is not taken.
    pub(crate) fn claim(&self, key: &str) -> io::Result<bool> {
        let _held = LOCK.lock();
        if self.load().contains(key) {
            return Ok(false);
        }
        self.append(&[key])?;
        Ok(true)
    }

    /// Take every key of `keys` at once, taken or not: a baseline (what is there already is history) or an event that
    /// was looked at and decided against. The file is created even for no keys.
    pub(crate) fn take_all(&self, keys: &[&str]) -> io::Result<()> {
        let _held = LOCK.lock();
        self.append(keys)
    }

    fn load(&self) -> HashSet<String> {
        jsonl::read_lines(&self.path)
            .into_iter()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect()
    }

    /// Append `keys` and flush them to disk. A torn final line is ended first (#293), and the file is cut back to its
    /// newest keys once it passes the cap.
    fn append(&self, keys: &[&str]) -> io::Result<()> {
        // Created even for no keys: an empty feed's baseline is the file existing.
        jsonl::append_lines(&self.path, keys, true)?;
        let _ = jsonl::trim_to_tail(&self.path, self.max_bytes, self.max_bytes / 2, None);
        Ok(())
    }
}

/// The file a webhook trigger's delivery ids were kept in before they were claims per trigger: one per crewmate.
const LEGACY_WEBHOOK_LOG: &str = "webhook-deliveries.jsonl";

/// Fold the old per-crewmate webhook delivery ids into the claims of each of its webhook triggers, once, and remove the
/// old file: a delivery accepted before the upgrade is still a replay after it. A file that cannot be folded in stays.
pub(crate) fn absorb_legacy_webhook_log(
    store: &super::store::CrewStore,
    crewmate: &super::store::Crewmate,
) {
    let path = store.crewmate_dir(&crewmate.id).join(LEGACY_WEBHOOK_LOG);
    // tree-access: hostd's own file in the crewmate's folder of the crew store, never its working tree
    if !path.exists() {
        return;
    }
    let ids: Vec<String> = jsonl::read_lines(&path)
        .into_iter()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    let keys: Vec<&str> = ids.iter().map(String::as_str).collect();
    for t in crewmate
        .triggers
        .iter()
        .filter(|t| matches!(t.kind, super::store::TriggerKind::Webhook { .. }))
    {
        if Claims::of_trigger(store, &crewmate.id, &t.id)
            .take_all(&keys)
            .is_err()
        {
            return;
        }
    }
    // tree-access: hostd's own file in the crewmate's folder of the crew store, never its working tree
    let _ = std::fs::remove_file(&path);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_key_is_taken_once_and_remembered_across_a_restart() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("claims.jsonl");
        let log = Claims::at(p.clone());
        assert!(log.claim("d-1").unwrap());
        assert!(!log.claim("d-1").unwrap(), "a repeat");
        assert!(log.claim("d-2").unwrap());
        // A new process reads the file.
        let again = Claims::at(p);
        assert!(!again.claim("d-1").unwrap());
        assert!(!again.claim("d-2").unwrap());
        assert!(again.claim("d-3").unwrap());
    }

    // #293: a bad byte stopped the reader there, so every later key was "new" again and its event fired.
    #[test]
    fn the_file_survives_invalid_utf8_and_a_torn_tail() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("trig_seen.jsonl");
        let log = Claims::at(p.clone());
        log.take_all(&["100"]).unwrap();
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(&[0xff, 0xfe, b'\n']).unwrap();
        f.write_all(b"200\n300").unwrap();
        drop(f);
        log.take_all(&["400"]).unwrap();
        let keys = log.keys();
        for id in ["100", "200", "300", "400"] {
            assert!(keys.contains(id), "{id} lost: {keys:?}");
        }
    }

    #[test]
    fn an_empty_batch_still_creates_the_file() {
        let t = tempfile::tempdir().unwrap();
        let log = Claims::at(t.path().join("trig_seen.jsonl"));
        assert!(!log.exists());
        log.take_all(&[]).unwrap();
        assert!(log.exists());
        assert!(log.keys().is_empty());
    }

    // The file is bounded: past the cap the oldest keys are forgotten, the newest are kept.
    #[test]
    fn the_file_is_capped_and_keeps_the_newest_keys() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("trig_seen.jsonl");
        // Each claim fsyncs, which costs milliseconds on a Windows runner: a small cap, crossed a few times over.
        let max = 400u64;
        let log = Claims::capped(p.clone(), max);
        let total = 70;
        for n in 0..total {
            assert!(log.claim(&format!("id-{n:06}")).unwrap());
        }
        assert!(log.claim("id-000000").unwrap(), "the oldest is forgotten");
        assert!(
            !log.claim(&format!("id-{:06}", total - 1)).unwrap(),
            "the newest is kept"
        );
        let len = std::fs::metadata(&p).unwrap().len();
        // 10 bytes a key: the 71 written would be 710 without the trim.
        assert!(len <= max + 10, "the file grew to {len}");
    }
}
