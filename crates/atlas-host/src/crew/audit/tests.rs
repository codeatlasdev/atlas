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

/// Write `n` lines to crewmate `who`'s log from a thread of its own and say how long the slowest one took.
fn slowest_append(a: &std::sync::Arc<Audit>, who: &str, n: usize) -> std::time::Duration {
    let (a, who) = (a.clone(), who.to_string());
    std::thread::spawn(move || {
        let mut worst = std::time::Duration::ZERO;
        for i in 0..n {
            let t = std::time::Instant::now();
            a.record(
                Some(&who),
                "tool_call",
                json!({"n": i, "pad": "p".repeat(100)}),
            );
            worst = worst.max(t.elapsed());
        }
        worst
    })
    .join()
    .unwrap()
}

/// A log whose archive thread is blocked (2.5 s before it compresses), with a rotated file waiting for it.
fn log_with_a_blocked_archive(f: &Fx) -> std::sync::Arc<Audit> {
    let a = std::sync::Arc::new(Audit::with_limits(&f.base, 2 * 1024, 2));
    a.set_archive_delay(std::time::Duration::from_millis(2500));
    // c1 rotates until a file waits for its blocked archive (this priming itself is not what is measured).
    slowest_append(&a, "c1", 60);
    let names = listing(&f.store.crewmate_dir("c1"));
    assert!(
        names.iter().any(|n| n.ends_with(".archiving")),
        "a file of c1 waits for its archive: {names:?}"
    );
    a
}

fn nothing_is_lost(a: &Audit, f: &Fx, who: &str) {
    let mut seqs: Vec<u64> = a
        .read(Some(who), &all())
        .iter()
        .map(|e| e["seq"].as_u64().unwrap())
        .collect();
    seqs.sort_unstable();
    assert!(seqs.windows(2).all(|w| w[1] == w[0] + 1), "{who}: {seqs:?}");
    let _ = f;
}

// A rotation never waits for an archive under the writer's lock. Writers of a log (approval lines included, each one
// fsynced) must not queue behind a slow gzip. The bound of one pending file per log is kept by skipping a rotation,
// not by waiting: the live file runs over its size for a moment and the next record tries again.
#[test]
fn an_append_never_waits_for_its_own_logs_archive() {
    let f = fx();
    let a = log_with_a_blocked_archive(&f);
    let same = slowest_append(&a, "c1", 80);
    assert!(
        same < std::time::Duration::from_millis(800),
        "an append to c1 waited {same:?} for c1's own archive"
    );
    a.flush_archives();
    nothing_is_lost(&a, &f, "c1");
}

#[test]
fn an_append_never_waits_for_another_crewmates_archive() {
    let f = fx();
    let a = log_with_a_blocked_archive(&f);
    // c2's own rotations (and its own archive thread) while c1's archive is still blocked.
    let other = slowest_append(&a, "c2", 120);
    assert!(
        other < std::time::Duration::from_millis(800),
        "an append to c2 waited {other:?} for c1's archive"
    );
    a.flush_archives();
    nothing_is_lost(&a, &f, "c2");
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

// THROWAWAY (issue #1136): per-append latency distribution, for Windows CI. Reverted before the final push.
static REPORT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn measure_out(line: &str) {
    eprintln!("AUDITMEASURE {line}");
    REPORT.lock().unwrap().push(line.to_string());
}

fn pct(v: &mut [std::time::Duration]) -> String {
    v.sort();
    let at = |q: f64| v[((v.len() as f64 - 1.0) * q) as usize].as_micros();
    format!(
        "n={} p50={}us p90={}us p99={}us max={}us",
        v.len(),
        at(0.5),
        at(0.9),
        at(0.99),
        v[v.len() - 1].as_micros()
    )
}

fn every_append(a: &std::sync::Arc<Audit>, who: &str, n: usize) -> Vec<std::time::Duration> {
    let mut out = vec![];
    for i in 0..n {
        let t = std::time::Instant::now();
        a.record(
            Some(who),
            "tool_call",
            json!({"n": i, "pad": "p".repeat(100)}),
        );
        out.push(t.elapsed());
    }
    out
}

#[test]
fn zz_measure_audit_latency() {
    use std::sync::atomic::Ordering::SeqCst;
    let host = std::env::var("COMPUTERNAME").unwrap_or_default();
    let label = std::env::var("AUDIT_MEASURE_LABEL").unwrap_or_else(|_| "nextest".into());
    measure_out(&format!(
        "--- start label={label} os={} host={host} cpus={:?}",
        std::env::consts::OS,
        std::thread::available_parallelism()
    ));
    // A: c2 while c1's archive is blocked (the failing test's shape).
    let mut all_a = vec![];
    for rep in 0..8 {
        let f = fx();
        let a = log_with_a_blocked_archive(&f);
        let mut v = every_append(&a, "c2", 120);
        measure_out(&format!("A(c2 while c1 blocked) rep{rep} {}", pct(&mut v)));
        all_a.extend(v);
        a.flush_archives();
    }
    measure_out(&format!("A total {}", pct(&mut all_a)));
    // B: c2 alone, no blocked archive, same 2 KiB rotation.
    let mut all_b = vec![];
    for rep in 0..6 {
        let f = fx();
        let a = std::sync::Arc::new(Audit::with_limits(&f.base, 2 * 1024, 2));
        a.set_archive_delay(std::time::Duration::from_millis(100));
        let mut v = every_append(&a, "c2", 120);
        if rep < 2 {
            measure_out(&format!("B(c2 alone) rep{rep} {}", pct(&mut v)));
        }
        all_b.extend(v);
        a.flush_archives();
    }
    measure_out(&format!("B total {}", pct(&mut all_b)));
    // C: the file lock alone: a new handle each time, right after the previous one closed.
    let f = fx();
    let p = f.store.crewmate_dir("c2").join(FILE);
    let mut retried = 0;
    let mut lat = vec![];
    for _ in 0..3000 {
        let t = std::time::Instant::now();
        let (g, locked) = lock_log(&p);
        let d = t.elapsed();
        if d > std::time::Duration::from_micros(1500) {
            retried += 1;
        }
        if !locked {
            measure_out("C lock not obtained");
        }
        lat.push(d);
        drop(g);
    }
    measure_out(&format!(
        "C lock_log x3000 slower_than_1.5ms={retried} {}",
        pct(&mut lat)
    ));
    // D: one create/stat/rename/remove on this disk, no audit code.
    let d = f.store.crewmate_dir("c3");
    let mut lat = vec![];
    for _ in 0..500 {
        let t = std::time::Instant::now();
        let q = d.join("x.1");
        std::fs::write(d.join("x"), b"hello\n").unwrap();
        let _ = std::fs::metadata(d.join("x"));
        std::fs::rename(d.join("x"), &q).unwrap();
        std::fs::remove_file(&q).unwrap();
        lat.push(t.elapsed());
    }
    measure_out(&format!(
        "D write+stat+rename+remove x500 {}",
        pct(&mut lat)
    ));
    // E: normal runs of the failing test's shape, archives released: does an archive error ever happen on its own?
    let before = ARCHIVE_ERRORS.load(SeqCst);
    for _ in 0..15 {
        let f = fx();
        let a = std::sync::Arc::new(Audit::with_limits(&f.base, 2 * 1024, 2));
        a.set_archive_delay(std::time::Duration::from_millis(150));
        every_append(&a, "c1", 60);
        every_append(&a, "c2", 120);
        a.flush_archives();
    }
    measure_out(&format!(
        "E 15 runs, archives released: archive errors = {}",
        ARCHIVE_ERRORS.load(SeqCst) - before
    ));
    // F: the folder goes away while an archive is blocked (a test that panics before flush_archives).
    let before = ARCHIVE_ERRORS.load(SeqCst);
    for _ in 0..5 {
        let f = fx();
        let a = log_with_a_blocked_archive_ms(&f, 400);
        drop(f);
        std::thread::sleep(std::time::Duration::from_millis(900));
        drop(a);
    }
    measure_out(&format!(
        "F 5 runs, folder removed while the archive was blocked: archive errors = {}",
        ARCHIVE_ERRORS.load(SeqCst) - before
    ));
    let report = REPORT.lock().unwrap().join("\n");
    panic!("AUDITREPORT (a deliberate failure to put the numbers in the log)\n{report}");
}

fn log_with_a_blocked_archive_ms(f: &Fx, ms: u64) -> std::sync::Arc<Audit> {
    let a = std::sync::Arc::new(Audit::with_limits(&f.base, 2 * 1024, 2));
    a.set_archive_delay(std::time::Duration::from_millis(ms));
    every_append(&a, "c1", 60);
    a
}

// THROWAWAY experiment G (issue #1136): the archive thread wakes while the test's folder is being deleted (what a
// failed assertion leaves: the temp dir goes, the archive thread of the log that was blocked wakes up).
#[test]
fn zz_teardown_race() {
    use std::sync::atomic::Ordering::SeqCst;
    let before = ARCHIVE_ERRORS.load(SeqCst);
    for i in 0..150u64 {
        let f = fx();
        let a = std::sync::Arc::new(Audit::with_limits(&f.base, 2 * 1024, 2));
        a.set_archive_delay(std::time::Duration::from_millis(i % 75));
        let dir = f.store.crewmate_dir("c1");
        let mut n = 0;
        while !listing(&dir).iter().any(|x| x.ends_with(".archiving")) {
            every_append(&a, "c1", 1);
            n += 1;
            assert!(n < 400);
        }
        // a few more files in the folder, as a real test leaves
        every_append(&a, "c2", 30);
        drop(f); // teardown: the folder is deleted while the archive thread sleeps/wakes
        std::thread::sleep(std::time::Duration::from_millis(120));
        drop(a);
    }
    let errs = ARCHIVE_ERRORS.load(SeqCst) - before;
    panic!("AUDITMEASURE G 150 teardown races: archive errors = {errs}");
}
