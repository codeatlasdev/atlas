//! `receipts.jsonl`: what makes a mutating crew command safe to send twice (#682).
//!
//! A client that lost the reply resends the command with the same `command_id`. The first time, the command
//! acts and one line is appended here: `{id, kind, result, at}`: the command id, the command's name and the id
//! of what it made or touched (the task, the question, the request). Never the prompt, the answer or any other
//! text of the command. A repeat finds the line and answers with that result without acting again, also after
//! hostd restarted, because the file is the memory.
//!
//! - One lock ([`ONCE`]) is held from the lookup to the append, so two copies of one command that arrive
//!   together run the first and answer the second with its result. It is taken only by a command that carries
//!   an id, and only around hostd's own short file work, never across an await.
//! - A command that fails leaves no line: the retry is a new attempt.
//! - Bounded: lines older than [`KEEP_S`] are dropped and at most [`KEEP_MAX`] stay, whenever one is added.
//! - The file is its own file, not a field of `crewmate.json` (a rolled-back hostd rewrites that and drops
//!   what it does not know).

use serde::{Deserialize, Serialize};

use super::{CrewStore, jsonl, now_s};
use crate::paths;

/// The file in a crewmate's directory.
const FILE: &str = "receipts.jsonl";

/// How long a receipt answers a repeat: 7 days.
pub(crate) const KEEP_S: u64 = 7 * 24 * 3600;

/// The most receipts a crewmate keeps (the newest); a phone that taps faster than this loses nothing it needs.
pub(crate) const KEEP_MAX: usize = 2000;

/// The longest `command_id` taken.
const MAX_ID_CHARS: usize = 128;

/// Held from the receipt lookup to the receipt append of a command with an id (see the module docs).
static ONCE: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Receipt {
    id: String,
    kind: String,
    result: String,
    at: u64,
}

/// What [`CrewStore::once`] did.
pub(crate) enum Done<T> {
    /// The command acted now: what it returned.
    Acted(T),
    /// The same command had acted before: the result id it recorded.
    Repeat(String),
}

/// A `command_id` is a client's own token: bounded, one line of printable text.
fn check_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS || id.chars().any(char::is_control) {
        return Err(format!(
            "command_id must be 1 to {MAX_ID_CHARS} printable characters"
        ));
    }
    Ok(())
}

#[cfg(test)]
type TestHook = (std::path::PathBuf, std::sync::Arc<dyn Fn() + Send + Sync>);

/// What happens between a command acting and its receipt being recorded, by hostd directory (a test's handover there).
#[cfg(test)]
pub(crate) static TEST_BEFORE_RECEIPT: parking_lot::Mutex<Vec<TestHook>> =
    parking_lot::Mutex::new(Vec::new());

impl CrewStore {
    /// Run `act` once per `command_id` of crewmate `crewmate_id`. `act` returns what the command answers and the
    /// id of its result (what a repeat gets back as [`Done::Repeat`]). Without a `command_id` it just acts.
    /// A `command_id` already used by another `kind` is an error, whichever came first.
    pub(crate) fn once<T, E: From<String>>(
        &self,
        crewmate_id: &str,
        command_id: Option<&str>,
        kind: &str,
        act: impl FnOnce() -> Result<(T, String), E>,
    ) -> Result<Done<T>, E> {
        let Some(command_id) = command_id else {
            return act().map(|(v, _)| Done::Acted(v));
        };
        check_id(command_id)?;
        let _one = ONCE.lock();
        let path = self.crewmate_dir(crewmate_id).join(FILE);
        let now = now_s();
        let mut kept = fresh(&path, now);
        if let Some(r) = kept.iter().find(|r| r.id == command_id) {
            if r.kind != kind {
                return Err(format!("command_id {command_id} was used by another command").into());
            }
            return Ok(Done::Repeat(r.result.clone()));
        }
        let (value, result) = act()?;
        #[cfg(test)]
        {
            let hook = TEST_BEFORE_RECEIPT
                .lock()
                .iter()
                .find(|(d, _)| path.starts_with(d))
                .map(|(_, f)| f.clone());
            if let Some(hook) = hook {
                hook();
            }
        }
        // A hostd that handed over writes nothing (`CrewStore::freeze`): a receipt for a write it dropped would make the
        // successor take the command as done.
        if self.is_frozen() {
            return Ok(Done::Acted(value));
        }
        let line = Receipt {
            id: command_id.to_string(),
            kind: kind.to_string(),
            result,
            at: now,
        };
        // The command has acted: failing to remember it must not turn its success into an error.
        if let Err(e) = self.record(&path, crewmate_id, &mut kept, line) {
            // i18n-ignore: log
            eprintln!("atlas crew: cannot record the receipt of {kind} {command_id}: {e}");
        }
        Ok(Done::Acted(value))
    }

    /// Append `line`, or rewrite the file when it holds lines past their time or more than [`KEEP_MAX`].
    fn record(
        &self,
        path: &std::path::Path,
        crewmate_id: &str,
        kept: &mut Vec<Receipt>,
        line: Receipt,
    ) -> std::io::Result<()> {
        self.writable_dir(crewmate_id)?;
        let text = serde_json::to_string(&line).map_err(std::io::Error::other)?;
        let on_disk = jsonl::read_lines(path).len();
        if on_disk < KEEP_MAX && on_disk == kept.len() {
            jsonl::append_line(path, &text, true)?;
            return Ok(());
        }
        kept.push(line);
        let from = kept.len().saturating_sub(KEEP_MAX);
        let mut out = String::new();
        for r in &kept[from..] {
            out.push_str(&serde_json::to_string(r).map_err(std::io::Error::other)?);
            out.push('\n');
        }
        paths::write_private(path, out.as_bytes())
    }
}

/// The receipts of `path` that still answer a repeat at `now`, oldest first. A line that is not a receipt
/// (a torn one) is skipped.
fn fresh(path: &std::path::Path, now: u64) -> Vec<Receipt> {
    jsonl::read_lines(path)
        .iter()
        .filter_map(|l| serde_json::from_str::<Receipt>(l).ok())
        .filter(|r| now.saturating_sub(r.at) < KEEP_S)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn store() -> (tempfile::TempDir, CrewStore) {
        let t = tempfile::tempdir().unwrap();
        let s = CrewStore::new(t.path());
        (t, s)
    }

    fn acts(
        s: &CrewStore,
        id: Option<&str>,
        kind: &str,
        n: &AtomicUsize,
    ) -> Result<Done<usize>, String> {
        s.once("c", id, kind, || {
            Ok((n.fetch_add(1, Ordering::SeqCst) + 1, "result-1".to_string()))
        })
    }

    // A repeat gets the recorded result and the command does not act again, also in a store that was built
    // anew over the same directory (what a hostd restart is).
    #[test]
    fn a_repeat_answers_with_the_first_result_and_does_not_act() {
        let (t, s) = store();
        let n = AtomicUsize::new(0);
        assert!(matches!(
            acts(&s, Some("k1"), "crewmate_task", &n),
            Ok(Done::Acted(1))
        ));
        let again = CrewStore::new(t.path());
        match acts(&again, Some("k1"), "crewmate_task", &n) {
            Ok(Done::Repeat(r)) => assert_eq!(r, "result-1"),
            _ => panic!("the repeat acted or failed"),
        }
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn no_id_always_acts_and_a_new_id_acts() {
        let (_t, s) = store();
        let n = AtomicUsize::new(0);
        acts(&s, None, "crewmate_task", &n).unwrap();
        acts(&s, None, "crewmate_task", &n).unwrap();
        acts(&s, Some("a"), "crewmate_task", &n).unwrap();
        acts(&s, Some("b"), "crewmate_task", &n).unwrap();
        assert_eq!(n.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_failed_command_leaves_no_receipt_so_the_retry_acts() {
        let (_t, s) = store();
        let failed: Result<Done<()>, String> = s.once("c", Some("k"), "crewmate_cancel", || {
            Err("not found".to_string())
        });
        assert!(failed.is_err());
        let n = AtomicUsize::new(0);
        assert!(matches!(
            acts(&s, Some("k"), "crewmate_cancel", &n),
            Ok(Done::Acted(1))
        ));
    }

    #[test]
    fn an_id_used_by_another_kind_is_refused() {
        let (_t, s) = store();
        let n = AtomicUsize::new(0);
        acts(&s, Some("k"), "crewmate_task", &n).unwrap();
        assert!(acts(&s, Some("k"), "crewmate_cancel", &n).is_err());
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_command_id_must_be_one_short_printable_line() {
        let (_t, s) = store();
        let n = AtomicUsize::new(0);
        for bad in ["", "a\nb", &"x".repeat(MAX_ID_CHARS + 1)] {
            assert!(acts(&s, Some(bad), "crewmate_task", &n).is_err(), "{bad:?}");
        }
        assert!(acts(&s, Some(&"x".repeat(MAX_ID_CHARS)), "crewmate_task", &n).is_ok());
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    // Two copies that arrive together: one acts, the other waits for its receipt.
    #[test]
    fn two_concurrent_copies_act_once() {
        let (_t, s) = store();
        let n = AtomicUsize::new(0);
        std::thread::scope(|sc| {
            for _ in 0..8 {
                sc.spawn(|| {
                    s.once::<(), String>("c", Some("k"), "crewmate_task", || {
                        n.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(std::time::Duration::from_millis(30));
                        Ok(((), "r".to_string()))
                    })
                    .unwrap();
                });
            }
        });
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    // After 7 days the id is free again, and the file does not keep the old line.
    #[test]
    fn a_receipt_older_than_seven_days_is_forgotten_and_dropped() {
        let (_t, s) = store();
        let path = s.crewmate_dir("c").join(FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = now_s() - KEEP_S - 10;
        std::fs::write(
            &path,
            format!(
                "{{\"id\":\"old\",\"kind\":\"crewmate_task\",\"result\":\"t0\",\"at\":{old}}}\n"
            ),
        )
        .unwrap();
        let n = AtomicUsize::new(0);
        assert!(matches!(
            acts(&s, Some("old"), "crewmate_task", &n),
            Ok(Done::Acted(1))
        ));
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(raw.lines().count(), 1, "{raw}");
        assert!(!raw.contains("t0"), "{raw}");
    }

    #[test]
    fn the_file_keeps_only_the_newest_receipts() {
        let (_t, s) = store();
        let path = s.crewmate_dir("c").join(FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let now = now_s();
        let full: String = (0..KEEP_MAX)
            .map(|i| {
                format!(
                    "{{\"id\":\"k{i}\",\"kind\":\"crewmate_task\",\"result\":\"t\",\"at\":{now}}}\n"
                )
            })
            .collect();
        std::fs::write(&path, full).unwrap();
        let n = AtomicUsize::new(0);
        for i in KEEP_MAX..KEEP_MAX + 5 {
            acts(&s, Some(&format!("k{i}")), "crewmate_task", &n).unwrap();
        }
        let raw = std::fs::read_to_string(&path).unwrap();
        assert_eq!(raw.lines().count(), KEEP_MAX);
        assert!(!raw.contains("\"k0\""));
        assert!(raw.contains(&format!("\"k{}\"", KEEP_MAX + 4)));
    }

    // A torn last line (a crash mid-append) costs that one receipt, never the others.
    #[test]
    fn a_torn_line_does_not_hide_the_receipts_before_it() {
        let (_t, s) = store();
        let n = AtomicUsize::new(0);
        acts(&s, Some("k"), "crewmate_task", &n).unwrap();
        let path = s.crewmate_dir("c").join(FILE);
        let mut raw = std::fs::read_to_string(&path).unwrap();
        raw.push_str("{\"id\":\"half\",\"ki");
        std::fs::write(&path, raw).unwrap();
        assert!(matches!(
            acts(&s, Some("k"), "crewmate_task", &n),
            Ok(Done::Repeat(_))
        ));
        assert!(matches!(
            acts(&s, Some("new"), "crewmate_task", &n),
            Ok(Done::Acted(2))
        ));
    }
}
