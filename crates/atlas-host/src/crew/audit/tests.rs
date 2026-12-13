//! The audit log's own contract: what is written, what never is (secrets), that it stays bounded,
//! and that it survives a restart. Issue #201.

use serde_json::{Value, json};

use super::*;
use crate::crew::store::CrewStore;

pub(super) struct Fx {
    _t: tempfile::TempDir,
    pub(super) base: std::path::PathBuf,
    pub(super) store: CrewStore,
}

pub(super) fn fx() -> Fx {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().to_path_buf();
    let store = CrewStore::new(&base);
    // The audit writes under crewmates the crew has, and never makes one's folder.
    for id in ["c0", "c1", "c2", "c3"] {
        std::fs::create_dir_all(store.crewmate_dir(id)).unwrap();
    }
    Fx { _t: t, base, store }
}

pub(super) fn all() -> Query {
    Query {
        since: None,
        limit: 1000,
        kind: None,
    }
}

// A tool call is audited with its FULL input (the task step keeps 80 characters of it).
#[test]
fn a_tool_call_keeps_its_full_tool_name_and_input() {
    let f = fx();
    let a = Audit::new(&f.base);
    let cmd = format!("echo {}", "x".repeat(500));
    a.record(
        Some("c1"),
        "tool_call",
        json!({"task_id": "t1", "tool_name": "mcp__github__create_issue", "tool_input": {"command": cmd}}),
    );
    let got = a.read(Some("c1"), &all());
    assert_eq!(got.len(), 1);
    assert_eq!(got[0]["kind"], "tool_call");
    assert_eq!(got[0]["crewmate_id"], "c1");
    assert_eq!(got[0]["tool_name"], "mcp__github__create_issue");
    assert_eq!(
        got[0]["tool_input"]["command"], cmd,
        "not cut at 80 characters"
    );
    assert!(got[0]["ts"].as_u64().unwrap() > 0);
}

// Q1 of the review of #1153: a tool input too large for the agent hub's event arrives as a marker; the audit keeps it as it
// is, so the record names the size and the digest of what the call carried, and `result_digest` of a marker output is the
// digest of the whole output.
#[test]
fn a_tool_call_of_a_marker_input_is_recorded_with_its_size_and_digest() {
    let f = fx();
    let a = Audit::new(&f.base);
    let sha = "ab".repeat(32);
    let marker = json!({"truncated": true, "bytes": 5_000_000, "sha256": sha});
    a.record(
        Some("c1"),
        "tool_call",
        json!({"task_id": "t1", "tool_name": "Write", "tool_input": marker}),
    );
    let got = a.read(Some("c1"), &all());
    assert_eq!(got[0]["tool_input"], marker);
    assert_eq!(super::output_digest(&marker).as_deref(), Some(sha.as_str()));
}

// A secret the crewmate holds (or the hook token) never reaches the file, wherever it sits in the input.
#[test]
fn secret_values_and_the_hook_token_are_redacted_by_name() {
    let f = fx();
    f.store
        .set_secret("c1", "GITHUB_TOKEN", "ghp_supersecretvalue123")
        .unwrap();
    f.store
        .set_secret("c1", "STRIPE_KEY", "sk_live_abcdef987654")
        .unwrap();
    let a = Audit::new(&f.base);
    // The token is the one hostd wrote to the hook endpoint file for this run.
    crate::paths::write_private(
        &crate::paths::hook_endpoint(&f.base),
        b"ATLAS_HOOK_PORT=1234\nATLAS_HOOK_TOKEN=hooktoken0123456789abcdef\n",
    )
    .unwrap();
    a.record(
        Some("c1"),
        "tool_call",
        json!({
            "tool_name": "Bash",
            "tool_input": {
                "command": "curl -H 'Authorization: ghp_supersecretvalue123' https://x?k=sk_live_abcdef987654",
                "nested": ["hooktoken0123456789abcdef", {"k": "ghp_supersecretvalue123"}],
            },
        }),
    );
    let raw = std::fs::read_to_string(f.store.crewmate_dir("c1").join("audit.jsonl")).unwrap();
    for s in [
        "ghp_supersecretvalue123",
        "sk_live_abcdef987654",
        "hooktoken0123456789abcdef",
    ] {
        assert!(!raw.contains(s), "{s} leaked into the audit file: {raw}");
    }
    let e = &a.read(Some("c1"), &all())[0];
    assert!(
        e["tool_input"]["command"]
            .as_str()
            .unwrap()
            .contains("[secret:GITHUB_TOKEN]")
    );
    assert!(
        e["tool_input"]["command"]
            .as_str()
            .unwrap()
            .contains("[secret:STRIPE_KEY]")
    );
    assert_eq!(e["tool_input"]["nested"][0], "[secret:hook_token]");
}

// Issue #200: an isolated crewmate holds a hook token of its own, and the agent sees it in its
// environment, so a tool input can contain it. It is redacted like the global one.
#[test]
fn a_crewmates_own_hook_token_is_redacted_from_its_audit_file() {
    let f = fx();
    let c = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
    let token = f.store.ensure_hook_token(c).unwrap();
    let a = Audit::new(&f.base);
    a.record(
        Some(c),
        "tool_call",
        json!({"tool_input": {"command": format!("env | grep {token}")}}),
    );
    let raw = std::fs::read_to_string(f.store.crewmate_dir(c).join("audit.jsonl")).unwrap();
    assert!(!raw.contains(&token), "token leaked: {raw}");
    assert!(raw.contains("[secret:hook_token]"), "{raw}");
}

// A secret set AFTER the audit was created is still redacted: the values are read per write, not cached.
#[test]
fn a_secret_set_later_is_redacted_too() {
    let f = fx();
    let a = Audit::new(&f.base);
    f.store
        .set_secret("c1", "LATE", "late-secret-value-1")
        .unwrap();
    a.record(
        Some("c1"),
        "tool_call",
        json!({"tool_input": {"c": "late-secret-value-1"}}),
    );
    let raw = std::fs::read_to_string(f.store.crewmate_dir("c1").join("audit.jsonl")).unwrap();
    assert!(!raw.contains("late-secret-value-1"));
    assert!(raw.contains("[secret:LATE]"));
}

// Too short to be a secret (an empty value or "1" would blank every digit of the log).
#[test]
fn tiny_secret_values_do_not_mangle_the_log() {
    let f = fx();
    f.store.set_secret("c1", "FLAG", "1").unwrap();
    f.store.set_secret("c1", "SHORT", "ab").unwrap();
    let a = Audit::new(&f.base);
    a.record(
        Some("c1"),
        "tool_call",
        json!({"tool_input": {"n": "build 1 of 12"}}),
    );
    assert_eq!(
        a.read(Some("c1"), &all())[0]["tool_input"]["n"],
        "build 1 of 12"
    );
}

#[test]
fn a_very_long_input_is_capped_with_a_marker() {
    let f = fx();
    let a = Audit::new(&f.base);
    let big = "y".repeat(100 * 1024);
    a.record(
        Some("c1"),
        "tool_call",
        json!({"tool_name": "Write", "tool_input": {"content": big}}),
    );
    let e = &a.read(Some("c1"), &all())[0];
    let s = e["tool_input"]["content"].as_str().unwrap();
    assert!(s.len() < 9 * 1024, "capped, was {}", s.len());
    assert!(
        s.contains("truncated"),
        "marker says so: {}",
        &s[s.len().saturating_sub(80)..]
    );
    assert!(s.contains("102400"), "marker says how much there was");
}

// The cap never splits a UTF-8 character.
#[test]
fn the_cap_cuts_on_a_character_boundary() {
    let f = fx();
    let a = Audit::new(&f.base);
    a.record(
        Some("c1"),
        "tool_call",
        json!({"tool_input": {"t": "é".repeat(20_000)}}),
    );
    assert_eq!(a.read(Some("c1"), &all()).len(), 1, "valid UTF-8 JSON line");
}

// Never unbounded: a full file rotates, only N files are kept, the newest entries survive.
#[test]
fn rotation_bounds_the_total_size_and_keeps_the_newest() {
    let f = fx();
    let a = Audit::with_limits(&f.base, 4 * 1024, 3);
    for i in 0..400 {
        a.record(
            Some("c1"),
            "tool_call",
            json!({"tool_name": "T", "n": i, "pad": "p".repeat(100)}),
        );
        // A rotation is skipped while the log's previous archive still runs (the file grows a little past its
        // size, which is fine in production). The size bound is tested without that timing: the archive is done
        // before the next line.
        a.flush_archives();
    }
    // The archive thread may still be compressing the last rotated file: wait for it, then count by name, never by a
    // timing. What a query reads is bounded by `keep`; the directory listing is in the message for the next failure.
    a.flush_archives();
    let dir = f.store.crewmate_dir("c1");
    let names = listing(&dir);
    let files: Vec<_> = names
        .iter()
        .filter(|n| is_live(n))
        .map(|n| std::fs::metadata(dir.join(n)).unwrap())
        .collect();
    assert!(
        files.len() <= 3,
        "keeps at most 3 files, has {}: {names:?}",
        files.len()
    );
    let total: u64 = files.iter().map(|m| m.len()).sum();
    assert!(total <= 3 * 4 * 1024 + 1024, "bounded, is {total}");
    let got = a.read(Some("c1"), &all());
    assert_eq!(got[0]["n"], 399, "newest first, and the newest survived");
    assert!(got.len() < 400, "the oldest were dropped");
}

// What rotates out is archived, never deleted (#683): each rotation's oldest file becomes its own gzip next to the
// log, named for its first entry, written whole or not at all; the live files and the archives together still hold
// every entry, once each. A torn or missing archive costs only itself.
#[test]
fn the_oldest_rotated_file_is_archived_one_file_per_rotation() {
    use std::io::Read;
    let f = fx();
    let a = Audit::with_limits(&f.base, 4 * 1024, 3);
    // A slow archiver, as on a busy CI machine.
    a.set_archive_delay(std::time::Duration::from_millis(5));
    for i in 0..400 {
        a.record(
            Some("c1"),
            "tool_call",
            json!({"tool_name": "T", "n": i, "pad": "p".repeat(100)}),
        );
        // A rotation is skipped while the log's previous archive still runs (see `rotate`), so how many archives a
        // burst makes depends on timing. One archive per rotation holds when each archive is done before the next
        // record, which is what this test checks, as `rotation_bounds_the_total_size_and_keeps_the_newest` does.
        a.flush_archives();
    }
    let dir = f.store.crewmate_dir("c1");
    let names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .collect();
    let mut archives: Vec<&String> = names.iter().filter(|n| n.ends_with(".gz")).collect();
    archives.sort_by_key(|n| n.split('.').nth(2).and_then(|s| s.parse::<u64>().ok()));
    assert!(archives.len() > 1, "one archive per rotation: {names:?}");
    assert_eq!(
        archives[0], "audit.jsonl.1.gz",
        "named for its first entry: {names:?}"
    );
    assert!(
        names
            .iter()
            .all(|n| !n.ends_with(".tmp") && !n.ends_with(".archiving")),
        "nothing half-written is left: {names:?}"
    );
    let mut seqs = vec![];
    for n in &archives {
        let mut text = String::new();
        flate2::read::MultiGzDecoder::new(std::fs::File::open(dir.join(n)).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        let in_file: Vec<u64> = text
            .lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["seq"]
                    .as_u64()
                    .unwrap()
            })
            .collect();
        assert_eq!(
            n.as_str(),
            format!("audit.jsonl.{}.gz", in_file[0]),
            "the name is the first entry's seq"
        );
        seqs.extend(in_file);
    }
    // The live files carry the rest: together they have all 400, once each.
    seqs.extend(
        a.read(Some("c1"), &all())
            .iter()
            .map(|e| e["seq"].as_u64().unwrap()),
    );
    seqs.sort_unstable();
    assert_eq!(seqs, (1..=400).collect::<Vec<u64>>());
}

// The archives are bounded too: past the cap the oldest go and the newest stay.
#[test]
fn only_the_newest_archives_are_kept() {
    let f = fx();
    let a = Audit::with_limits(&f.base, 2 * 1024, 2).with_archive_cap(3);
    // A rotation while the previous archive still runs is skipped (`rotate`, by design), so with a slow archiver (a
    // Windows runner) a burst makes fewer archives than the cap (#1077). Waiting for each archive makes every rotation
    // happen; the delay keeps the archiver slow, so the test holds whatever the machine.
    a.set_archive_delay(std::time::Duration::from_millis(20));
    for i in 0..600 {
        a.record(
            Some("c1"),
            "tool_call",
            json!({"n": i, "pad": "p".repeat(100)}),
        );
        a.flush_archives();
    }
    let mut firsts: Vec<u64> = std::fs::read_dir(f.store.crewmate_dir("c1"))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".gz"))
        .map(|n| n.split('.').nth(2).unwrap().parse().unwrap())
        .collect();
    firsts.sort_unstable();
    assert_eq!(firsts.len(), 3, "{firsts:?}");
    let live = a.read(Some("c1"), &all());
    let oldest_live = live.last().unwrap()["seq"].as_u64().unwrap();
    assert!(
        firsts.iter().all(|f| *f < oldest_live) && firsts[0] > 1,
        "the newest archives stay, the oldest went: {firsts:?} live from {oldest_live}"
    );
}

// An archive that cannot be written never stops the audit (a full disk, a file nobody can read): the failure is
// logged and the line is still appended, approval decisions included.
#[cfg(unix)]
#[test]
fn a_failing_archive_does_not_stop_the_audit() {
    use std::os::unix::fs::PermissionsExt;
    let f = fx();
    let a = Audit::with_limits(&f.base, 2 * 1024, 2);
    let dir = f.store.crewmate_dir("c1");
    for i in 0..40 {
        a.record(
            Some("c1"),
            "tool_call",
            json!({"n": i, "pad": "p".repeat(100)}),
        );
    }
    // The file that is archived next cannot be read.
    let next = dir.join("audit.jsonl.1");
    assert!(next.exists());
    std::fs::set_permissions(&next, std::fs::Permissions::from_mode(0o000)).unwrap();
    for i in 40..200 {
        a.record(
            Some("c1"),
            "approval_decision",
            json!({"n": i, "pad": "p".repeat(100)}),
        );
    }
    a.flush_archives();
    let newest = a.read(Some("c1"), &Query { limit: 1, ..all() });
    assert_eq!(
        newest[0]["n"], 199,
        "every line after the failure was appended: {newest:?}"
    );
    assert_eq!(newest[0]["seq"], 200);
}

// The audit lock is not held across the write: approval lines are fsynced, and N of them at once (omp asks for
// every tool call) must not queue behind one another's disk flush, for one crewmate's log or for several.
// Proven by overlap, not by time: the write hook holds each writer until all 8 are inside it at once. A writer
// that waited for another's write would never see 8 inside, and the wait gives up (the guard is a hang stopper, not
// a speed bound: when the writes overlap nobody waits for it).
#[test]
fn concurrent_approval_lines_do_not_queue_behind_each_others_write() {
    use std::sync::{Arc, Condvar, Mutex as StdMutex};
    use std::time::Duration;
    const WRITERS: usize = 8;
    for logs in [1usize, 4] {
        let f = fx();
        let a = Arc::new(Audit::new(&f.base));
        // (writers inside the hook now, the most that were inside at once)
        let inside = Arc::new((StdMutex::new((0usize, 0usize)), Condvar::new()));
        let hook_state = inside.clone();
        a.set_write_hook(move || {
            let (m, cv) = &*hook_state;
            let mut g = m.lock().unwrap();
            g.0 += 1;
            g.1 = g.1.max(g.0);
            cv.notify_all();
            let (mut g, _) = cv
                .wait_timeout_while(g, Duration::from_secs(10), |g| g.1 < WRITERS)
                .unwrap();
            g.0 -= 1;
        });
        let threads: Vec<_> = (0..WRITERS)
            .map(|i| {
                let a = a.clone();
                std::thread::spawn(move || {
                    a.record(
                        Some(&format!("c{}", i % logs)),
                        "approval_decision",
                        json!({"n": i}),
                    )
                })
            })
            .collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
        let peak = inside.0.lock().unwrap().1;
        assert_eq!(
            peak, WRITERS,
            "{logs} log(s): only {peak} of {WRITERS} writes were in progress at once: they queued"
        );
        // Every line is whole, and each log's numbering is gapless and unique.
        for c in 0..logs {
            let mut seqs: Vec<u64> = a
                .read(Some(&format!("c{c}")), &all())
                .iter()
                .map(|e| e["seq"].as_u64().unwrap())
                .collect();
            seqs.sort_unstable();
            assert_eq!(
                seqs,
                (1..=(WRITERS / logs) as u64).collect::<Vec<_>>(),
                "c{c}"
            );
        }
    }
}

/// The files of crewmate `c1`'s log directory, sorted, for a message that says which ones.
fn listing(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("audit.jsonl"))
        .collect();
    names.sort();
    names
}

/// `audit.jsonl` and `audit.jsonl.<n>`: what a query reads. Anything else of the log that is not a finished
/// `.gz` is on its way to the archive (`.archiving`, `.tmp`).
fn is_live(name: &str) -> bool {
    name == "audit.jsonl"
        || name
            .strip_prefix("audit.jsonl.")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

// Rotated files wait for the archive thread under their own name. However slow it is, they do not pile up: at most
// one waits (and its temporary copy), because a rotation that finds the previous one unfinished waits for it. The
// disk the audit takes is bounded by `keep` files plus that one, not by how fast the log rotates.
#[test]
fn files_waiting_for_the_archive_never_pile_up_behind_a_slow_archiver() {
    let f = fx();
    let a = Audit::with_limits(&f.base, 2 * 1024, 3);
    a.set_archive_delay(std::time::Duration::from_millis(40));
    let dir = f.store.crewmate_dir("c1");
    let mut worst: Vec<String> = vec![];
    for i in 0..300 {
        a.record(
            Some("c1"),
            "tool_call",
            json!({"n": i, "pad": "p".repeat(100)}),
        );
        let names = listing(&dir);
        let live = names.iter().filter(|n| is_live(n)).count();
        let bound = names
            .iter()
            .filter(|n| !is_live(n) && !n.ends_with(".gz"))
            .count();
        assert!(live <= 3, "live files past keep: {names:?}");
        if bound
            > worst
                .iter()
                .filter(|n| !is_live(n) && !n.ends_with(".gz"))
                .count()
        {
            worst = names;
        }
    }
    a.flush_archives();
    let waiting = worst
        .iter()
        .filter(|n| !is_live(n) && !n.ends_with(".gz"))
        .count();
    assert!(
        waiting <= 2,
        "{waiting} files were waiting for the archive at once (one source and its temporary copy at most): {worst:?}"
    );
    // Once the archive has caught up, only the live files and finished archives are left.
    let done = listing(&dir);
    assert!(
        done.iter().all(|n| is_live(n) || n.ends_with(".gz")),
        "{done:?}"
    );
}

/// Archive threads held back until the test lets them go: a disk that does not answer, for exactly as long as the
/// test needs, with no clock in it. Dropping it (a failed assertion included) lets them go and waits for them, so no
/// archive thread outlives the folder it works in.
struct HeldArchives {
    audit: std::sync::Arc<Audit>,
    open: std::sync::Arc<(parking_lot::Mutex<bool>, parking_lot::Condvar)>,
}

impl HeldArchives {
    fn new(f: &Fx) -> Self {
        // A cap no test reaches: the archives of a log are all kept, so that what is missing is a loss.
        let audit =
            std::sync::Arc::new(Audit::with_limits(&f.base, 2 * 1024, 2).with_archive_cap(10_000));
        let open =
            std::sync::Arc::new((parking_lot::Mutex::new(false), parking_lot::Condvar::new()));
        let gate = open.clone();
        audit.set_archive_hook(move || {
            let mut released = gate.0.lock();
            while !*released {
                gate.1.wait(&mut released);
            }
        });
        Self { audit, open }
    }

    /// Let the archives go and wait until they are done.
    fn release(&self) {
        *self.open.0.lock() = true;
        self.open.1.notify_all();
        self.audit.flush_archives();
    }
}

impl Drop for HeldArchives {
    fn drop(&mut self) {
        self.release();
    }
}

fn record_n(a: &Audit, who: &str, from: usize, to: usize) {
    for i in from..to {
        a.record(
            Some(who),
            "tool_call",
            json!({"n": i, "pad": "p".repeat(100)}),
        );
    }
}

/// `record_n` on a thread of its own that must end while the archives are still held: an append that waited for an
/// archive would wait for the test, which lets them go only after, so it fails here instead of hanging. No budget:
/// how long an append takes on a busy disk is not what is asked.
fn records_while_held(held: &HeldArchives, who: &str, from: usize, to: usize) {
    let (tx, rx) = std::sync::mpsc::channel();
    let (a, id) = (held.audit.clone(), who.to_string());
    let writer = std::thread::spawn(move || {
        record_n(&a, &id, from, to);
        let _ = tx.send(());
    });
    let ended = rx.recv_timeout(std::time::Duration::from_secs(30)).is_ok();
    if !ended {
        // Let the archives go and wait for the writer, so it is not still writing when the folder is deleted.
        held.release();
    }
    writer.join().unwrap();
    assert!(
        ended,
        "the appends to {who} did not end while an archive was held back: they waited for it"
    );
}

/// c1 has been rotated until a file waits for its held archive.
fn held_archive_of_c1(f: &Fx) -> HeldArchives {
    let held = HeldArchives::new(f);
    let dir = f.store.crewmate_dir("c1");
    let mut n = 0;
    while !listing(&dir).iter().any(|f| f.ends_with(".archiving")) {
        assert!(n < 400, "no rotation set a file aside: {:?}", listing(&dir));
        record_n(&held.audit, "c1", n, n + 1);
        n += 1;
    }
    held
}

/// Every `seq` of `kind` that the files of crewmate `who` hold, live, rotated, waiting and archived, in file order
/// (`.gz` decompressed): what a verifier walking the whole chain would read.
fn seqs_on_disk(f: &Fx, who: &str, kind: &str) -> Vec<u64> {
    use std::io::Read;
    let dir = f.store.crewmate_dir(who);
    let mut out = vec![];
    for name in listing(&dir) {
        let bytes = std::fs::read(dir.join(&name)).unwrap();
        let text = if name.ends_with(".gz") {
            let mut t = String::new();
            flate2::read::GzDecoder::new(&bytes[..])
                .read_to_string(&mut t)
                .unwrap();
            t
        } else {
            String::from_utf8(bytes).unwrap()
        };
        out.extend(
            text.lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .filter(|v| v["kind"] == kind)
                .filter_map(|v| v["seq"].as_u64()),
        );
    }
    out.sort_unstable();
    out
}

/// The `count` tool calls recorded are on disk once each, whatever the files are called (the lines a log adds about
/// itself, `audit_rotation_failed` among them, take numbers too, so these are not a run from 1).
fn every_seq_survives(f: &Fx, who: &str, count: usize) {
    let seqs = seqs_on_disk(f, who, "tool_call");
    assert_eq!(
        seqs.len(),
        count,
        "{who}: a segment of the chain is lost: {seqs:?} in {:?}",
        listing(&f.store.crewmate_dir(who))
    );
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "{who}: a segment of the chain is twice on disk: {seqs:?} in {:?}",
        listing(&f.store.crewmate_dir(who))
    );
}

// A rotation never waits for an archive under the writer's lock. Writers of a log (approval lines included, each one
// fsynced) must not queue behind a slow gzip. The bound of one pending file per log is kept by skipping a rotation,
// not by waiting: the live file runs over its size for a moment and the next record tries again. While the archive is
// held, many rotations are skipped; once it is let go, every entry is on disk exactly once.
#[test]
fn an_append_never_waits_for_its_own_logs_archive_and_no_entry_is_lost() {
    let f = fx();
    let held = held_archive_of_c1(&f);
    let primed = seqs_on_disk(&f, "c1", "tool_call").len();
    records_while_held(&held, "c1", primed, primed + 300);
    held.release();
    // The rotations after the release go on as before.
    record_n(&held.audit, "c1", primed + 300, primed + 400);
    held.release();
    every_seq_survives(&f, "c1", primed + 400);
}

// Issue #1136: an append to c2 waited 826 ms on the Windows runner for c1's archive, which is held back here until c2
// is done. Nothing is shared between two logs (not a lock, not a thread), and the proof is that c2 finishes at all.
#[test]
fn an_append_never_waits_for_another_crewmates_archive() {
    let f = fx();
    let held = held_archive_of_c1(&f);
    let primed = seqs_on_disk(&f, "c1", "tool_call").len();
    records_while_held(&held, "c2", 0, 200);
    held.release();
    every_seq_survives(&f, "c1", primed);
    every_seq_survives(&f, "c2", 200);
}

// A rename the rotation asks for can fail (on Windows a file another program holds open cannot be moved). The rotation
// must then leave every file where it is: it used to delete the oldest file it could not set aside, and to rename the
// live file over a `.1` whose shift had failed, and either way a segment of the chain was gone. The fault is injected
// at each step of the rotation in turn; the audit goes on writing to the live file (which runs over its size for a
// moment), every record retries, and once the fault is gone the rotation happens once.
#[test]
fn a_rotation_whose_rename_fails_keeps_every_segment_and_is_retried_until_it_works() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    // (what cannot be moved, how many files the log keeps, which file the refused rename moves)
    type Refused = fn(&str) -> bool;
    let faults: [(&str, usize, Refused); 3] = [
        ("the oldest, to its archive name", 2, |from| {
            from == "audit.jsonl.1"
        }),
        ("a rotated file one place on", 3, |from| {
            from == "audit.jsonl.1"
        }),
        ("the live file", 2, |from| from == "audit.jsonl"),
    ];
    for (what, keep, refused) in faults {
        let f = fx();
        let a = std::sync::Arc::new(
            Audit::with_limits(&f.base, 2 * 1024, keep).with_archive_cap(10_000),
        );
        let dir = f.store.crewmate_dir("c1");
        let live = dir.join("audit.jsonl");
        // Until the log holds `keep` files, each rotation done before the next record.
        let mut n = 0;
        while !listing(&dir).contains(&format!("audit.jsonl.{}", keep - 1)) {
            assert!(n < 400, "{what}: no rotation: {:?}", listing(&dir));
            record_n(&a, "c1", n, n + 1);
            n += 1;
            a.flush_archives();
        }
        let attempts = std::sync::Arc::new(AtomicUsize::new(0));
        let counted = attempts.clone();
        a.set_rename_fault(move |from, _| {
            if refused(from.file_name().and_then(|n| n.to_str()).unwrap_or("")) {
                counted.fetch_add(1, SeqCst);
                return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
            }
            Ok(())
        });
        // The live file is over its size now: every record tries the rotation again, and fails again.
        let first = attempts.load(SeqCst);
        while attempts.load(SeqCst) < first + 3 {
            assert!(
                n < 400,
                "{what}: the rotation was not retried: {:?}",
                listing(&dir)
            );
            record_n(&a, "c1", n, n + 1);
            n += 1;
            a.flush_archives();
        }
        assert!(
            std::fs::metadata(&live).unwrap().len() > 2 * 1024,
            "{what}: the live file did not keep growing"
        );
        // Nothing lost or twice, whatever the files are called, and the chain reads unbroken.
        every_seq_survives(&f, "c1", n);
        let report = a.verify(&live, true);
        assert_eq!(
            report.status,
            atlas_core::audit_chain::Status::Ok,
            "{what}: {report:?}"
        );
        assert!(report.lines as usize >= n, "{what}: {report:?}");
        let segments = listing(&dir).len();
        // The fault is gone: the next record rotates, once.
        a.clear_rename_fault();
        record_n(&a, "c1", n, n + 1);
        n += 1;
        a.flush_archives();
        assert_eq!(
            listing(&dir).len(),
            segments + 1,
            "{what}: {:?}",
            listing(&dir)
        );
        assert!(
            std::fs::metadata(&live).unwrap().len() < 2 * 1024,
            "{what}: the live file was not rotated"
        );
        record_n(&a, "c1", n, n + 5);
        n += 5;
        a.flush_archives();
        every_seq_survives(&f, "c1", n);
        let report = a.verify(&live, true);
        assert_eq!(
            report.status,
            atlas_core::audit_chain::Status::Ok,
            "{what}: {report:?}"
        );
    }
}

// A step of the shift that fails leaves a hole in the row of rotated files. The retry fills the hole (the files below
// it move up) and archives nothing: it used to set the oldest file aside again at every retry, one more segment out of
// the readable files each time.
#[test]
fn a_shift_that_failed_midway_is_finished_by_the_next_record_and_archives_only_one_segment() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let f = fx();
    let a = Audit::with_limits(&f.base, 2 * 1024, 5).with_archive_cap(10_000);
    let dir = f.store.crewmate_dir("c1");
    let gz = || listing(&dir).iter().filter(|n| n.ends_with(".gz")).count();
    // Until the row `.1` … `.4` is full, each archive done before the next record.
    let mut n = 0;
    while !listing(&dir).contains(&"audit.jsonl.4".to_string()) {
        assert!(n < 1000, "the row never filled: {:?}", listing(&dir));
        record_n(&a, "c1", n, n + 1);
        n += 1;
        a.flush_archives();
    }
    let archived = gz();
    // The next rotation sets `.4` aside, moves `.3` and `.2` up, and is refused `.1` → `.2`, once.
    let refused = std::sync::Arc::new(AtomicBool::new(false));
    let seen = refused.clone();
    a.set_rename_fault(move |from, _| {
        if from.ends_with("audit.jsonl.1") && !seen.swap(true, SeqCst) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        Ok(())
    });
    while !refused.load(SeqCst) {
        assert!(n < 1000, "no rotation: {:?}", listing(&dir));
        record_n(&a, "c1", n, n + 1);
        n += 1;
    }
    a.flush_archives();
    assert_eq!(gz(), archived + 1, "{:?}", listing(&dir));
    // The next record finishes the rotation: `.1` moves into the hole, the live file after it. Nothing is archived.
    record_n(&a, "c1", n, n + 1);
    n += 1;
    a.flush_archives();
    let names = listing(&dir);
    for kept in [
        "audit.jsonl",
        "audit.jsonl.1",
        "audit.jsonl.2",
        "audit.jsonl.3",
        "audit.jsonl.4",
    ] {
        assert!(
            names.contains(&kept.to_string()),
            "{kept} is gone: {names:?}"
        );
    }
    assert_eq!(
        gz(),
        archived + 1,
        "a retry archived another segment: {names:?}"
    );
    assert!(
        !names.iter().any(|n| n.ends_with(".archiving")),
        "{names:?}"
    );
    every_seq_survives(&f, "c1", n);
    let report = a.verify(&dir.join("audit.jsonl"), true);
    assert_eq!(
        report.status,
        atlas_core::audit_chain::Status::Ok,
        "{report:?}"
    );
}

// A rotation that cannot move a file says so in the chain (`audit_rotation_failed`), like a write that failed does:
// at the first record after it failed, and once more, with the final count, after a rotation has worked again.
#[test]
fn a_log_that_cannot_rotate_says_so_in_the_chain_when_it_starts_and_when_it_ends() {
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    let f = fx();
    let a = Audit::with_limits(&f.base, 2 * 1024, 2).with_archive_cap(10_000);
    let dir = f.store.crewmate_dir("c1");
    let mut n = 0;
    while !listing(&dir).contains(&"audit.jsonl.1".to_string()) {
        assert!(n < 400);
        record_n(&a, "c1", n, n + 1);
        n += 1;
        a.flush_archives();
    }
    let attempts = std::sync::Arc::new(AtomicUsize::new(0));
    let counted = attempts.clone();
    a.set_rename_fault(move |from, _| {
        if from.ends_with("audit.jsonl.1") {
            counted.fetch_add(1, SeqCst);
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        Ok(())
    });
    // Read from every file of the log, the archives too: the markers rotate out of what a query reads.
    let log = dir.join("audit.jsonl");
    let markers = |a: &Audit| -> Vec<Value> {
        a.lines_of(&log, true)
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["kind"] == "audit_rotation_failed")
            .collect()
    };
    while attempts.load(SeqCst) < 6 {
        assert!(n < 400);
        record_n(&a, "c1", n, n + 1);
        n += 1;
    }
    let said = markers(&a);
    assert_eq!(said.len(), 1, "said once while it goes on: {said:?}");
    assert_eq!(said[0]["file"], "audit.jsonl.1");
    assert!(said[0]["count"].as_u64().unwrap() >= 1);
    assert!(said[0]["first_ts"].as_u64() <= said[0]["last_ts"].as_u64());
    a.clear_rename_fault();
    // A rotation works, then the record after it says how the streak ended.
    for _ in 0..3 {
        record_n(&a, "c1", n, n + 1);
        n += 1;
        a.flush_archives();
    }
    let said = markers(&a);
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(
        said[1]["count"].as_u64(),
        Some(attempts.load(SeqCst) as u64)
    );
    // And nothing more once it is over.
    record_n(&a, "c1", n, n + 40);
    a.flush_archives();
    assert_eq!(markers(&a).len(), 2);
    let report = a.verify(&dir.join("audit.jsonl"), true);
    assert_eq!(
        report.status,
        atlas_core::audit_chain::Status::Ok,
        "{report:?}"
    );
}

// The first `seq` of a file is its content, not a number to trust: the last number there is must not make the search
// for a free name run off its end (a panic under the log's lock, in a record).
#[test]
fn a_file_whose_first_seq_is_the_largest_number_still_gets_a_free_name() {
    let f = fx();
    let log = f.store.crewmate_dir("c1").join("audit.jsonl");
    let taken = pending_name(&log, u64::MAX);
    assert!(
        taken
            .to_string_lossy()
            .ends_with(&format!(".{}.archiving", u64::MAX))
    );
    std::fs::write(&taken, "x").unwrap();
    let next = pending_name(&log, u64::MAX);
    assert!(!next.exists() && next != taken, "{next:?}");
}

// Archives are pruned by age, not by number: a number is a segment's first `seq`, so a segment of a chain that began
// again from 1 has a low one though it is the newest. The age is the `ts` of the segment's first line, inside the
// archive and so in the chain: a file's modification time is not (a backup restore, a copy or a `touch` resets it, and
// the newest segment would go first). The time only stands in for a first line that cannot be read. A file still
// waiting for its archive is never pruned, whatever its number.
#[test]
fn archives_are_pruned_oldest_first_by_their_own_ts_and_a_waiting_file_is_never_pruned() {
    use std::io::Write;
    let f = fx();
    let dir = f.store.crewmate_dir("c1");
    let log = dir.join("audit.jsonl");
    let t0 = 1_700_000_000u64;
    let at = |secs: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let touch = |name: &str, secs: u64| {
        std::fs::File::options()
            .write(true)
            .open(dir.join(name))
            .unwrap()
            .set_modified(at(secs))
            .unwrap();
    };
    // A segment whose first line has `ts` t0 + age; its file was last touched at `touched` (a restore sets them all).
    let gz = |name: &str, seq: u64, age: u64, touched: u64| {
        let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
        writeln!(
            e,
            "{{\"seq\":{seq},\"ts\":{},\"kind\":\"tool_call\"}}",
            t0 + age
        )
        .unwrap();
        writeln!(
            e,
            "{{\"seq\":{},\"ts\":{},\"kind\":\"tool_call\"}}",
            seq + 1,
            t0 + age + 1
        )
        .unwrap();
        std::fs::write(dir.join(name), e.finish().unwrap()).unwrap();
        touch(name, touched);
    };
    // Three archives of one chain, the oldest first, then a segment of a chain that began again from 1 (the newest).
    // Every file was touched in the reverse order of its age, as a restore from a backup does.
    gz("audit.jsonl.100.gz", 100, 1, t0 + 50);
    gz("audit.jsonl.200.gz", 200, 2, t0 + 40);
    gz("audit.jsonl.300.gz", 300, 3, t0 + 30);
    gz("audit.jsonl.1.gz", 1, 4, t0 + 20);
    // One whose first line cannot be read: its modification time stands in (the oldest here).
    std::fs::write(dir.join("audit.jsonl.50.gz"), b"not a gzip").unwrap();
    touch("audit.jsonl.50.gz", t0 - 100);
    // A file waiting for its archive that cannot be read (a folder in its place) stays waiting, and so stays.
    std::fs::create_dir(dir.join("audit.jsonl.2.archiving")).unwrap();
    archive_pending(&log, 3);
    assert_eq!(
        listing(&dir),
        [
            "audit.jsonl.1.gz",
            "audit.jsonl.2.archiving",
            "audit.jsonl.200.gz",
            "audit.jsonl.300.gz"
        ],
        "the two oldest go (the unreadable one by its time, the first of the chain by its ts), the newest stays \
         whatever its number and its file's time, a waiting file stays"
    );
}

// An archive does not take a name another segment has. The first `seq` of a file names it, and two files can have
// the same one: a chain that started again from 1 (its tail was planted or cut), or a file with no numbered line (0).
// A rename over a waiting file replaces it, and a waiting file whose `.gz` exists is dropped as already archived:
// either way a whole segment of an audit that is checked end to end would be gone.
#[test]
fn a_segment_never_takes_the_name_of_one_that_is_archived_or_waiting() {
    use std::io::Write;
    for squatter in ["archiving", "gz"] {
        let f = fx();
        let a = Audit::with_limits(&f.base, 2 * 1024, 2).with_archive_cap(10_000);
        let dir = f.store.crewmate_dir("c1");
        let mut n = 0;
        while !listing(&dir).contains(&"audit.jsonl.1".to_string()) {
            record_n(&a, "c1", n, n + 1);
            n += 1;
        }
        // The older segment of the other chain, under the name the next one is about to be given.
        let older = "{\"seq\":1,\"ts\":1,\"kind\":\"older_chain\"}\n";
        let at = dir.join(format!("audit.jsonl.1.{squatter}"));
        if squatter == "gz" {
            let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
            gz.write_all(older.as_bytes()).unwrap();
            std::fs::write(&at, gz.finish().unwrap()).unwrap();
        } else {
            std::fs::write(&at, older).unwrap();
        }
        // The rotation that sets `.1` aside (its first seq is 1, the squatter's name): after it `.1` is another file.
        let first_of_rotated = || {
            let text = std::fs::read_to_string(dir.join("audit.jsonl.1")).unwrap();
            let line: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
            line["seq"].as_u64().unwrap()
        };
        while first_of_rotated() == 1 {
            assert!(n < 400, "no rotation set `.1` aside: {:?}", listing(&dir));
            record_n(&a, "c1", n, n + 1);
            n += 1;
            a.flush_archives();
        }
        record_n(&a, "c1", n, n + 40);
        a.flush_archives();
        assert_eq!(
            seqs_on_disk(&f, "c1", "older_chain"),
            [1],
            "the other chain's segment ({squatter}) was replaced: {:?}",
            listing(&dir)
        );
        every_seq_survives(&f, "c1", n + 40);
    }
}

// Entries are on disk when written: a new Audit (a restarted hostd) reads them, and numbering continues.
#[test]
fn entries_survive_a_restart_and_sequence_numbers_continue() {
    let f = fx();
    Audit::new(&f.base).record(Some("c1"), "task_queued", json!({"task_id": "t1"}));
    let a2 = Audit::new(&f.base);
    a2.record(Some("c1"), "task_started", json!({"task_id": "t1"}));
    let got = a2.read(Some("c1"), &all());
    assert_eq!(got.len(), 2);
    assert_eq!(got[0]["kind"], "task_started");
    assert!(
        got[0]["seq"].as_u64() > got[1]["seq"].as_u64(),
        "seq keeps growing: {got:?}"
    );
}

#[test]
fn read_filters_by_kind_since_and_limit_newest_first() {
    let f = fx();
    let a = Audit::new(&f.base);
    for i in 0..5 {
        a.record(Some("c1"), "tool_call", json!({"n": i}));
    }
    a.record(Some("c1"), "task_finished", json!({"state": "done"}));
    let tools = a.read(
        Some("c1"),
        &Query {
            since: None,
            limit: 3,
            kind: Some("tool_call".into()),
        },
    );
    assert_eq!(
        tools
            .iter()
            .map(|e| e["n"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![4, 3, 2]
    );
    let fin = a.read(
        Some("c1"),
        &Query {
            since: None,
            limit: 10,
            kind: Some("task_finished".into()),
        },
    );
    assert_eq!(fin.len(), 1);
    let future = a.read(
        Some("c1"),
        &Query {
            since: Some(u64::MAX),
            limit: 10,
            kind: None,
        },
    );
    assert!(future.is_empty());
}

// One crewmate's log never shows in another's, and the crew-level log is separate.
#[test]
fn logs_are_per_crewmate_and_the_crew_level_one_is_separate() {
    let f = fx();
    let a = Audit::new(&f.base);
    a.record(Some("c1"), "tool_call", json!({}));
    a.record(Some("c2"), "tool_call", json!({}));
    a.record(None, "crewmate_created", json!({"id": "c1"}));
    assert_eq!(a.read(Some("c1"), &all()).len(), 1);
    assert_eq!(a.read(Some("c2"), &all()).len(), 1);
    let crew = a.read(None, &all());
    assert_eq!(crew.len(), 1);
    assert_eq!(crew[0]["kind"], "crewmate_created");
    assert!(crew[0].get("crewmate_id").is_none());
}

// A torn or hand-edited line does not hide the others.
#[test]
fn an_unreadable_line_is_skipped_not_fatal() {
    let f = fx();
    let a = Audit::new(&f.base);
    a.record(Some("c1"), "tool_call", json!({"n": 1}));
    let p = f.store.crewmate_dir("c1").join("audit.jsonl");
    let mut s = std::fs::read_to_string(&p).unwrap();
    s.push_str("{\"kind\":\"tool_ca\n");
    std::fs::write(&p, s).unwrap();
    a.record(Some("c1"), "tool_call", json!({"n": 2}));
    let got: Vec<Value> = a.read(Some("c1"), &all());
    assert_eq!(got.len(), 2);
}

// #293: a torn final line (no newline) glued the next entry onto it, and a line that is not UTF-8 stopped
// every reader (`read` and the `seq` restart scan) at that line.
#[test]
fn a_torn_tail_and_invalid_utf8_cost_one_entry_each() {
    use std::io::Write;
    let f = fx();
    let a = Audit::new(&f.base);
    a.record(Some("c1"), "tool_call", json!({"n": 1}));
    let p = f.store.crewmate_dir("c1").join("audit.jsonl");
    let mut file = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    file.write_all(b"\xff\xfe not utf8\n").unwrap();
    file.write_all(b"{\"kind\":\"tool_ca").unwrap(); // torn: no newline
    drop(file);
    a.record(Some("c1"), "tool_call", json!({"n": 2}));
    a.record(Some("c1"), "tool_call", json!({"n": 3}));

    let got: Vec<Value> = a.read(Some("c1"), &all());
    let ns: Vec<u64> = got.iter().map(|e| e["n"].as_u64().unwrap()).collect();
    assert_eq!(ns, vec![3, 2, 1], "newest first, nothing hidden");
    // After a restart the sequence continues past the last valid entry, not from the bad line.
    let again = Audit::new(&f.base);
    again.record(Some("c1"), "tool_call", json!({"n": 4}));
    let seqs: Vec<u64> = again
        .read(Some("c1"), &all())
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    assert_eq!(seqs, vec![4, 3, 2, 1]);
}

// The file holds tool inputs and approvals: owner-only like secrets.json.
#[cfg(unix)]
#[test]
fn the_audit_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let f = fx();
    Audit::new(&f.base).record(Some("c1"), "tool_call", json!({}));
    let m = std::fs::metadata(f.store.crewmate_dir("c1").join("audit.jsonl")).unwrap();
    assert_eq!(
        m.permissions().mode() & 0o077,
        0,
        "mode {:o}",
        m.permissions().mode()
    );
}

// A pane key is the agent's own word: an audit line for a crewmate the crew does not have, or whose id is a path,
// makes no folder and leaves nothing behind.
#[test]
fn the_audit_never_makes_a_folder_for_an_unknown_crewmate() {
    let f = fx();
    let a = Audit::new(&f.base);
    for id in ["nosuchcrewmate", "../escape", "a/b", ""] {
        a.record(Some(id), "tool_call", json!({"task_id": "t1"}));
    }
    let made: Vec<_> = std::fs::read_dir(f.base.join("crew"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(
        made.len(),
        4,
        "only the crewmates the fixture has: {made:?}"
    );
    assert!(!f.base.join("escape").exists());
}

// Memory is traced to the task that changed it, across a restart of hostd: what hostd last saw is on disk, so a
// task that was running when it restarted is compared with the memory as it was before the restart.
#[test]
fn a_memory_change_made_before_a_restart_is_still_traced_to_its_task() {
    let f = fx();
    f.store.write_memory("c1", "- v1\n").unwrap();
    let before = Audit::new(&f.base);
    before.memory_baseline("c1");
    // The agent writes what it learned; hostd restarts before the task ends.
    f.store.write_memory("c1", "- v1\n- poisoned\n").unwrap();
    drop(before);
    let after = Audit::new(&f.base);
    after.memory_after_task("c1", "t1", &["t1".to_string()]);
    let lines = after.read(
        Some("c1"),
        &Query {
            kind: Some("memory_changed".into()),
            ..all()
        },
    );
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["task_id"], "t1");
    assert!(lines[0].get("unattributed").is_none(), "{lines:?}");
    // Compared again, nothing changed: no second line.
    after.memory_after_task("c1", "t1", &["t1".to_string()]);
    assert_eq!(
        after
            .read(
                Some("c1"),
                &Query {
                    kind: Some("memory_changed".into()),
                    ..all()
                }
            )
            .len(),
        1
    );
}

// Nothing is known of the memory (a crewmate from before the digest, a task that never started here): a memory that
// has content is recorded against the task as unattributed, never silently adopted as the baseline.
#[test]
fn a_memory_with_no_known_baseline_is_recorded_as_unattributed() {
    let f = fx();
    f.store.write_memory("c1", "- old note\n").unwrap();
    let a = Audit::new(&f.base);
    a.memory_after_task("c1", "t1", &["t1".to_string()]);
    let lines = a.read(
        Some("c1"),
        &Query {
            kind: Some("memory_changed".into()),
            ..all()
        },
    );
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(
        (
            lines[0]["task_id"].as_str(),
            lines[0]["unattributed"].as_bool()
        ),
        (Some("t1"), Some(true))
    );
    // An empty memory has nothing to attribute.
    f.store.write_memory("c2", "").unwrap();
    a.memory_after_task("c2", "t9", &["t9".to_string()]);
    assert!(a.read(Some("c2"), &all()).is_empty());
}

// Tasks of one crewmate run side by side (#802): the change may be any of them, so the line names them all.
#[test]
fn a_memory_change_with_tasks_side_by_side_names_every_running_task() {
    let f = fx();
    f.store.write_memory("c1", "- v1\n").unwrap();
    let a = Audit::new(&f.base);
    a.memory_baseline("c1");
    f.store.write_memory("c1", "- v1\n- v2\n").unwrap();
    a.memory_after_task("c1", "t1", &["t1".to_string(), "t2".to_string()]);
    let lines = a.read(
        Some("c1"),
        &Query {
            kind: Some("memory_changed".into()),
            ..all()
        },
    );
    assert_eq!(lines[0]["task_id"], "t1", "{lines:?}");
    assert_eq!(lines[0]["task_ids"], json!(["t1", "t2"]), "{lines:?}");
}

// A provider key the owner put in an agent's env file (`agent-env/<agent>.env`) reaches every engine of every crewmate:
// text that leaves hostd (an AG-UI stream, the audit) must not carry it either.
#[test]
fn a_provider_key_of_the_agent_env_files_is_scrubbed_too() {
    let f = fx();
    std::fs::create_dir_all(f.base.join("agent-env")).unwrap();
    std::fs::write(
        f.base.join("agent-env/omp.env"),
        "# comment\nOPENROUTER_API_KEY=\"sk-or-1234567890abcdef\"\nSHORT=ab\nMODEL=claude-opus-latest\nBASE_URL=https://openrouter.ai/api/v1\nOPENAI_APIKEY=oa-9999999999999999\nGH_PAT=ghp_1111111111111111\nPATH=/usr/local/bin:/usr/bin\nDB_PASSWORD=pw-777777777777\nGIT_AUTHOR_NAME=Ada-Lovelace-Long\nBYPASS_X=bypass-value-12\nKEYBOARD_X=keyboard-value-1\nNGROK_AUTHTOKEN=ngrok-tok-4444444\nDJANGO_SECRETKEY=django-sk-5555555\nOAUTH_CLIENTSECRET=oauth-cs-66666666\nSLACK_WEBHOOK_URL=https://hooks.slack.test/services/T000/B000/XXXXXXXX\nDATABASE_URL=postgres://dbuser:dbpass-81@db.internal:5432/appdb\nPLAIN_URL=https://plain.example.test/path\n",
    )
    .unwrap();
    let a = Audit::new(&f.base);
    let said = "the key is sk-or-1234567890abcdef, and ab stays; model claude-opus-latest at https://openrouter.ai/api/v1; oa-9999999999999999 and ghp_1111111111111111 on /usr/local/bin:/usr/bin; pw-777777777777; Ada-Lovelace-Long, bypass-value-12, keyboard-value-1; ngrok-tok-4444444 django-sk-5555555 oauth-cs-66666666 https://hooks.slack.test/services/T000/B000/XXXXXXXX postgres://dbuser:dbpass-81@db.internal:5432/appdb https://plain.example.test/path";
    for out in [a.scrubbed("c0", said), a.scrubbed_full("c0", said)] {
        assert!(!out.contains("sk-or-1234567890abcdef"), "{out}");
        assert!(
            out.contains("[secret:OPENROUTER_API_KEY]") && out.contains("ab stays"),
            "{out}"
        );
        // Names that say key, token, secret, pass, credential or auth in any spelling are secrets (OPENAI_APIKEY, a PAT).
        assert!(
            !out.contains("oa-9999999999999999") && !out.contains("ghp_1111111111111111"),
            "{out}"
        );
        // Names are read as whole words: a DB_PASSWORD is a secret, a GIT_AUTHOR_NAME, a BYPASS_X and a KEYBOARD_X are not.
        assert!(!out.contains("pw-777777777777"), "{out}");
        assert!(
            out.contains("Ada-Lovelace-Long")
                && out.contains("bypass-value-12")
                && out.contains("keyboard-value-1"),
            "{out}"
        );
        // A word that ends in key, token or secret is one too, and a webhook address is a credential.
        assert!(
            !out.contains("ngrok-tok-4444444")
                && !out.contains("django-sk-5555555")
                && !out.contains("oauth-cs-66666666")
                && !out.contains("hooks.slack.test"),
            "{out}"
        );
        // A URL hides only its user and password: the host and the database stay readable.
        assert!(
            !out.contains("dbuser")
                && !out.contains("dbpass-81")
                && out.contains("@db.internal:5432/appdb"),
            "{out}"
        );
        assert!(out.contains("https://plain.example.test/path"), "{out}");
        // Only what is named like a secret is one: a model name, a base URL and a PATH are configuration.
        assert!(
            out.contains("claude-opus-latest")
                && out.contains("https://openrouter.ai/api/v1")
                && out.contains("/usr/local/bin:/usr/bin"),
            "{out}"
        );
    }
}

/// A rotated file of `log` named `.<n>.archiving` whose entries start at `ts`, one line each.
fn waiting_file(dir: &std::path::Path, n: u64, ts: u64) {
    let line =
        |seq: u64, ts: u64| format!("{{\"seq\":{seq},\"ts\":{ts},\"kind\":\"tool_call\"}}\n");
    std::fs::write(
        dir.join(format!("audit.jsonl.{n}.archiving")),
        line(n, ts) + &line(n + 1, ts + 1),
    )
    .unwrap();
}

// A clock set far back (a dead battery, a snapshot restored without time sync) gives the segment that continues the
// chain a first `ts` below every other archive's. By `ts` alone it would go in the pass that wrote it, once the cap is
// reached. The archive with the highest number is never pruned: the oldest by `ts` goes instead.
#[test]
fn a_segment_written_after_the_clock_went_back_survives_the_pass_that_wrote_it() {
    let f = fx();
    let dir = f.store.crewmate_dir("c1");
    let log = dir.join("audit.jsonl");
    let t0 = 1_700_000_000u64;
    for (n, ts) in [(1, t0), (101, t0 + 100), (201, t0 + 200)] {
        waiting_file(&dir, n, ts);
    }
    archive_pending(&log, 3);
    assert_eq!(
        listing(&dir),
        [
            "audit.jsonl.1.gz",
            "audit.jsonl.101.gz",
            "audit.jsonl.201.gz"
        ]
    );
    // The clock went back a year: the next segment (number 301) is the newest of the chain and the oldest by `ts`.
    waiting_file(&dir, 301, t0 - 365 * 86_400);
    archive_pending(&log, 3);
    assert_eq!(
        listing(&dir),
        [
            "audit.jsonl.101.gz",
            "audit.jsonl.201.gz",
            "audit.jsonl.301.gz"
        ],
        "the new segment stays, the oldest by ts goes"
    );
    // The clock is still back: the next segment (401) is the newest, and the one before it (301, the lowest ts and no
    // longer the highest number) is the one pruned, not 401.
    waiting_file(&dir, 401, t0 - 365 * 86_400 + 60);
    archive_pending(&log, 3);
    assert_eq!(
        listing(&dir),
        [
            "audit.jsonl.101.gz",
            "audit.jsonl.201.gz",
            "audit.jsonl.401.gz"
        ]
    );
}

/// `log`'s archive lock, held as another process's archiver holds it.
fn hold_archive_lock(log: &std::path::Path) -> std::fs::File {
    let f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(log.with_extension("archive-lock"))
        .unwrap();
    assert!(atlas_core::sys::try_lock(&f).unwrap());
    f
}

// A live upgrade (Unix) has two hostd processes archiving one log for a moment. The temporary file of the one that is
// writing is not a crash's leftover: the other must not delete it, nor archive the file the first is archiving.
#[test]
fn an_archiver_leaves_the_temporary_file_of_another_one_that_is_writing() {
    let f = fx();
    let dir = f.store.crewmate_dir("c1");
    let log = dir.join("audit.jsonl");
    waiting_file(&dir, 1, 1_700_000_000);
    std::fs::write(dir.join("audit.jsonl.1.tmp"), b"half").unwrap();
    let other = hold_archive_lock(&log);
    archive_pending(&log, 10);
    assert_eq!(
        listing(&dir),
        ["audit.jsonl.1.archiving", "audit.jsonl.1.tmp"],
        "the other archiver's files are untouched while it holds the lock"
    );
    // It is gone (finished or crashed: the lock goes with the process): what it left is a crash's and is cleaned.
    drop(other);
    archive_pending(&log, 10);
    assert_eq!(listing(&dir), ["audit.jsonl.1.gz"]);
}

// Two archiver threads on one log with many files waiting: every file is archived whole, none is lost to the other's
// cleanup, and none is left torn.
#[test]
fn two_archivers_on_one_log_lose_no_segment() {
    use std::io::Read;
    let f = fx();
    let dir = f.store.crewmate_dir("c1");
    let log = dir.join("audit.jsonl");
    for n in 0..40u64 {
        waiting_file(&dir, 1 + n * 10, 1_700_000_000 + n);
    }
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let (log, barrier) = (log.clone(), barrier.clone());
            std::thread::spawn(move || {
                barrier.wait();
                archive_pending(&log, 1000);
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    // What the pass that lost the lock left is done by the next one, as a rotation does.
    archive_pending(&log, 1000);
    let names = listing(&dir);
    assert!(
        names.iter().all(|n| n.ends_with(".gz")),
        "nothing waiting or torn is left: {names:?}"
    );
    for n in 0..40u64 {
        let mut text = String::new();
        flate2::read::MultiGzDecoder::new(
            std::fs::File::open(dir.join(format!("audit.jsonl.{}.gz", 1 + n * 10))).unwrap(),
        )
        .read_to_string(&mut text)
        .unwrap();
        assert_eq!(text.lines().count(), 2, "segment {n} is whole");
    }
}

// The age of an archive is its first line's `ts` for any first line a rotated file can have (the file is rotated at
// 1 MiB), not only the first 64 KiB of one: a longer line would fall back to the file's time, which a restore resets.
#[test]
fn an_archive_whose_first_line_is_long_is_still_aged_by_its_ts() {
    use std::io::Write;
    let f = fx();
    let path = f.store.crewmate_dir("c1").join("audit.jsonl.1.gz");
    let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::default());
    writeln!(
        e,
        "{{\"seq\":1,\"ts\":1700000000,\"pad\":\"{}\"}}",
        "p".repeat(512 * 1024)
    )
    .unwrap();
    std::fs::write(&path, e.finish().unwrap()).unwrap();
    assert_eq!(archive_age(&path), 1_700_000_000);
}
