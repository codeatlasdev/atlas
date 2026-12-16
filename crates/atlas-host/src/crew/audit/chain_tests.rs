//! The hash chain of the audit (R14, #711): what the writer leaves on disk and what the verifier makes of it, through
//! the real `Audit`: rotation, archives, restarts, concurrent writers, an older hostd's lines, a cut tail, pins and
//! the signed export. The pure rules are tested in `atlas_core::audit_chain`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use atlas_core::audit_chain::{self as ac, Pin, PinStatus, Status};
use serde_json::{Value, json};

use super::export::ExportOpts;
use super::tests::{Fx, fx};
use super::*;

fn log_path(f: &Fx, id: &str) -> PathBuf {
    f.store.crewmate_dir(id).join("audit.jsonl")
}

/// A crewmate the store lists (the audit's `logs` and the export read the store's list).
fn enroll(f: &Fx, id: &str, name: &str) {
    let json = json!({"id": id, "name": name, "role": "r", "agent": "claude", "mode": "ask", "created_at": 1});
    std::fs::write(
        f.store.crewmate_dir(id).join("crewmate.json"),
        json.to_string(),
    )
    .unwrap();
}

fn write_n(a: &Audit, who: Option<&str>, n: usize) {
    for i in 0..n {
        a.record(
            who,
            if i % 7 == 0 {
                "approval_decision"
            } else {
                "tool_call"
            },
            json!({"n": i, "tool_input": {"command": format!("echo {i}")}}),
        );
    }
}

fn lines(p: &Path) -> Vec<String> {
    std::fs::read_to_string(p)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

/// A small audit that rotates and archives: 2 KiB files, 3 kept.
fn small(f: &Fx) -> Audit {
    Audit::with_limits(&f.base, 2048, 3)
}

#[test]
fn every_line_names_the_hash_of_the_one_before_across_rotation_archives_and_restart() {
    let f = fx();
    let a = small(&f);
    write_n(&a, Some("c1"), 150);
    a.flush_archives();
    drop(a);
    // A new process: the chain is rebuilt from the files.
    let a = small(&f);
    write_n(&a, Some("c1"), 150);
    a.flush_archives();
    let p = log_path(&f, "c1");
    assert!(
        std::fs::read_dir(p.parent().unwrap()).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".gz")),
        "the test must cross an archive"
    );
    let r = a.verify(&p, true);
    assert_eq!(r.status, Status::Ok, "{r:?}");
    assert_eq!(
        (r.lines, r.first_seq, r.last_seq),
        (300, Some(1), Some(300))
    );
    assert!(r.complete_from_start);
    // The live file alone starts mid-chain and says so, and verifies too.
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Ok);
    assert!(!r.complete_from_start);
}

/// Flip one byte of line `seq` in whichever file holds it (live, rotated or a gzip archive).
fn edit_line(f: &Fx, seq: u64, a: &Audit) {
    let p = log_path(f, "c1");
    let dir = p.parent().unwrap();
    let needle = format!("\"seq\":{seq},");
    for e in std::fs::read_dir(dir).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if !name.starts_with("audit.jsonl") {
            continue;
        }
        let gz = name.ends_with(".gz");
        let text = if gz {
            use std::io::Read;
            let mut s = String::new();
            flate2::read::GzDecoder::new(std::fs::File::open(&path).unwrap())
                .read_to_string(&mut s)
                .unwrap();
            s
        } else {
            std::fs::read_to_string(&path).unwrap()
        };
        if !text.contains(&needle) {
            continue;
        }
        let edited: Vec<String> = text
            .lines()
            .map(|l| {
                if l.contains(&needle) {
                    l.replacen("echo", "ech0", 1)
                } else {
                    l.to_string()
                }
            })
            .collect();
        let body = format!("{}\n", edited.join("\n"));
        if gz {
            use std::io::Write;
            let mut w = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            w.write_all(body.as_bytes()).unwrap();
            std::fs::write(&path, w.finish().unwrap()).unwrap();
        } else {
            std::fs::write(&path, body).unwrap();
        }
        let _ = a;
        return;
    }
    panic!("no file holds seq {seq}");
}

// Acceptance (issue #711): editing one line breaks verification at that line, wherever the line is kept.
#[test]
fn editing_one_line_breaks_verification_at_that_line_in_a_live_a_rotated_and_an_archived_file() {
    // The oldest lines are in archives, the middle in rotated files, the newest in the live one.
    for seq in [3u64, 140, 299] {
        let f = fx();
        let a = small(&f);
        write_n(&a, Some("c1"), 300);
        a.flush_archives();
        let p = log_path(&f, "c1");
        assert_eq!(a.verify(&p, true).status, Status::Ok);
        edit_line(&f, seq, &a);
        let r = a.verify(&p, true);
        assert_eq!(r.status, Status::Broken, "seq {seq}: {r:?}");
        assert_eq!(
            r.breaks
                .iter()
                .map(|b| (b.seq, b.successor))
                .collect::<Vec<_>>(),
            vec![(seq, Some(seq + 1))],
            "exactly the pair at the edited line"
        );
        assert_eq!(r.breaks[0].reason, "changed");
    }
}

#[test]
fn deleting_inserting_or_swapping_lines_is_found() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 20);
    let p = log_path(&f, "c1");
    let orig = lines(&p);
    let put = |ls: &[String]| std::fs::write(&p, format!("{}\n", ls.join("\n"))).unwrap();
    let mut v = orig.clone();
    v.remove(9);
    put(&v);
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Broken);
    assert_eq!(
        (r.breaks[0].seq, r.breaks[0].missing.clone()),
        (9, vec![10])
    );
    let mut v = orig.clone();
    v.insert(5, orig[4].clone());
    put(&v);
    assert_eq!(a.verify(&p, false).breaks[0].reason, "inserted");
    let mut v = orig.clone();
    v.swap(7, 8);
    put(&v);
    assert_eq!(a.verify(&p, false).status, Status::Broken);
}

#[test]
fn a_crash_mid_line_is_a_torn_fragment_not_a_break_and_the_chain_goes_on_after_it() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 5);
    let p = log_path(&f, "c1");
    // A write that died halfway: no newline.
    use std::io::Write;
    std::fs::OpenOptions::new()
        .append(true)
        .open(&p)
        .unwrap()
        .write_all(br#"{"ts":1,"kind":"tool_call","crewmate_id":"c1","se"#)
        .unwrap();
    drop(a);
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 3);
    let r = a.verify(&p, false);
    assert_eq!((r.status, r.torn, r.lines), (Status::Ok, 1, 8), "{r:?}");
    // Garbage where a whole line was is not a crash: it is a break.
    let mut v = lines(&p);
    v[2] = "garbage".into();
    std::fs::write(&p, format!("{}\n", v.join("\n"))).unwrap();
    assert_eq!(a.verify(&p, false).status, Status::Broken);
}

// The writer numbers, chains and writes under one lock: the file order is the chain order. Before R14 the write
// happened after the lock was released, so two threads could land on disk against their `seq`.
#[test]
fn concurrent_writers_leave_one_unbroken_chain_over_rotations() {
    let f = fx();
    let a = Arc::new(small(&f));
    let threads: Vec<_> = (0..16)
        .map(|t| {
            let a = a.clone();
            std::thread::spawn(move || write_n(&a, Some("c1"), 50 + t))
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
    a.flush_archives();
    let total: usize = (0..16).map(|t| 50 + t).sum();
    let r = a.verify(&log_path(&f, "c1"), true);
    assert_eq!(r.status, Status::Ok, "{r:?}");
    assert_eq!(r.lines as usize, total);
    assert_eq!(r.last_seq, Some(total as u64));
}

// A live upgrade: the old daemon and its successor each have an `Audit` on the same directory for a moment. The chain
// stays valid: the second adopts what the first wrote, and the file lock orders two that write at once.
#[test]
fn two_audits_on_one_log_keep_one_chain_alternating_and_racing() {
    let f = fx();
    let (a, b) = (Arc::new(Audit::new(&f.base)), Arc::new(Audit::new(&f.base)));
    for i in 0..10 {
        let w = if i % 2 == 0 { &a } else { &b };
        w.record(Some("c1"), "tool_call", json!({"n": i}));
    }
    let threads: Vec<_> = [a.clone(), b.clone()]
        .into_iter()
        .map(|w| std::thread::spawn(move || write_n(&w, Some("c1"), 100)))
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
    let r = a.verify(&log_path(&f, "c1"), false);
    assert_eq!(r.status, Status::Ok, "{r:?}");
    assert_eq!(r.lines, 210);
    assert!(r.segments.iter().all(|s| s.kind == "chained"));
}

#[test]
fn a_failed_write_leaves_no_hole_in_seq_and_no_hash_nobody_wrote() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 2);
    let p = log_path(&f, "c1");
    let aside = p.with_extension("aside");
    std::fs::rename(&p, &aside).unwrap();
    std::fs::create_dir(&p).unwrap(); // the path cannot be opened as a file
    assert!(a.try_record(Some("c1"), "tool_call", json!({})).is_err());
    std::fs::remove_dir(&p).unwrap();
    std::fs::rename(&aside, &p).unwrap();
    write_n(&a, Some("c1"), 2);
    let r = a.verify(&p, false);
    assert_eq!(
        (r.status, r.lines, r.last_seq),
        (Status::Ok, 5, Some(5)), // 2 + the `audit_write_failed` line that says one write was lost + 2
        "{r:?}"
    );
}

/// What the writer of the version before R14 did: `{..., "seq": n}` and no `prev_hash`.
fn old_hostd_append(p: &Path, crewmate: &str, from: u64, n: u64) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(p)
        .unwrap();
    for seq in from..from + n {
        writeln!(
            file,
            "{}",
            json!({"ts": 1, "kind": "tool_call", "crewmate_id": crewmate, "tool_input": {"command": "ls"}, "seq": seq})
        )
        .unwrap();
    }
}

// An older hostd appends to a chained file: verification says where the chain stops, then the next hostd seals it.
#[test]
fn lines_an_older_hostd_appended_are_a_named_segment_and_the_next_hostd_seals_them() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 20);
    drop(a);
    let p = log_path(&f, "c1");
    old_hostd_append(&p, "c1", 21, 5);
    let a = Audit::new(&f.base);
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Partial, "{r:?}");
    let seg = r.segments.last().unwrap();
    assert_eq!(
        (seg.kind.as_str(), seg.from_seq, seg.to_seq, seg.sealed_by),
        ("unchained", 21, 25, None)
    );
    // The next hostd's first line is the marker, then its own.
    write_n(&a, Some("c1"), 2);
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Ok, "{r:?}");
    let ls = lines(&p);
    let marker: Value = serde_json::from_str(&ls[25]).unwrap();
    assert_eq!(marker["kind"], "audit_chain_resumed");
    assert_eq!(marker["sealed"]["lines"], 5);
    assert_eq!(
        r.segments
            .iter()
            .find(|s| s.kind == "unchained")
            .unwrap()
            .sealed_by,
        Some(26)
    );
    // Editing a sealed line of the older hostd is found: the seal no longer matches.
    let mut v = ls.clone();
    v[22] = v[22].replacen("ls", "rm", 1);
    std::fs::write(&p, format!("{}\n", v.join("\n"))).unwrap();
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Broken);
    assert!(
        r.breaks
            .iter()
            .any(|b| b.reason == "sealed_mismatch" && b.seq == 21),
        "{r:?}"
    );
}

#[test]
fn a_log_written_before_the_chain_existed_is_sealed_by_audit_chain_started() {
    let f = fx();
    let p = log_path(&f, "c1");
    old_hostd_append(&p, "c1", 1, 8);
    let a = Audit::new(&f.base);
    a.record(Some("c1"), "tool_call", json!({}));
    let ls = lines(&p);
    let m: Value = serde_json::from_str(&ls[8]).unwrap();
    assert_eq!(m["kind"], "audit_chain_started");
    let r = a.verify(&p, false);
    assert_eq!((r.status, r.lines), (Status::Ok, 10), "{r:?}");
    assert!(r.complete_from_start);
}

#[test]
fn a_foreign_append_or_a_cut_while_hostd_runs_is_marked_on_the_next_write() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 6);
    let p = log_path(&f, "c1");
    old_hostd_append(&p, "c1", 7, 2);
    a.record(Some("c1"), "tool_call", json!({}));
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Ok, "{r:?}");
    assert_eq!(
        serde_json::from_str::<Value>(&lines(&p)[8]).unwrap()["reason"],
        "unchained_tail"
    );
    // The tail is cut: the next line says the log is shorter than hostd left it, and the cut shows as a break.
    let cut: Vec<String> = lines(&p).into_iter().take(5).collect();
    std::fs::write(&p, format!("{}\n", cut.join("\n"))).unwrap();
    a.record(Some("c1"), "tool_call", json!({}));
    let ls = lines(&p);
    let m: Value = serde_json::from_str(ls.last().unwrap()).unwrap();
    let marker: Value = serde_json::from_str(&ls[5]).unwrap();
    assert_eq!(marker["reason"], "shorter");
    assert_eq!(marker["expected_seq"], 10);
    assert_eq!(m["kind"], "tool_call");
    assert_eq!(a.verify(&p, false).status, Status::Broken);
}

// The owner's machine remembers heads. A tail cut while hostd was stopped, and a log re-chained after an edit, are
// both found against a pin, which the chain alone cannot do.
#[test]
fn a_pinned_head_catches_a_cut_tail_and_a_rewritten_chain() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 30);
    let p = log_path(&f, "c1");
    let head = a.head(&p).unwrap();
    let pin = Pin {
        log: "crewmate:c1".into(),
        seq: head.seq,
        hash: head.hash.clone(),
    };
    assert_eq!(a.pin_status(&p, &pin), PinStatus::Ok);
    write_n(&a, Some("c1"), 5);
    assert_eq!(
        a.pin_status(&p, &pin),
        PinStatus::Ok,
        "growth is not a change"
    );
    let orig = lines(&p);
    // Cut the tail (hostd stopped, so no marker): the chain verifies, the pin does not.
    std::fs::write(&p, format!("{}\n", orig[..20].join("\n"))).unwrap();
    assert_eq!(a.verify(&p, false).status, Status::Ok);
    assert_eq!(a.pin_status(&p, &pin), PinStatus::Shorter);
    // Rewrite line 10 and re-chain everything after it: the chain verifies, the pin does not.
    let mut prev = ac::hash_line(&orig[8]);
    let mut v: Vec<String> = orig[..9].to_vec();
    for l in &orig[9..] {
        let mut e: Value = serde_json::from_str(l).unwrap();
        if e["seq"] == 10 {
            e["tool_input"] = json!({"command": "nothing happened"});
        }
        e["prev_hash"] = prev.clone().into();
        let line = e.to_string();
        prev = ac::hash_line(&line);
        v.push(line);
    }
    std::fs::write(&p, format!("{}\n", v.join("\n"))).unwrap();
    assert_eq!(
        a.verify(&p, false).status,
        Status::Ok,
        "a full re-chain is invisible to the chain"
    );
    assert_eq!(a.pin_status(&p, &pin), PinStatus::Changed);
    // A pin older than anything kept is not a failure.
    let old = Pin {
        log: "crewmate:c1".into(),
        seq: 0,
        hash: "0".repeat(64),
    };
    assert_eq!(a.pin_status(&p, &old), PinStatus::AgedOut);
    // A log with no line at all: it ends before the pin (`no_log` is for a log id the server does not know).
    assert_eq!(a.pin_status(&log_path(&f, "c2"), &old), PinStatus::Shorter);
}

#[test]
fn the_phone_log_is_numbered_chained_and_written_one_line_at_a_time() {
    let f = fx();
    let a = Arc::new(Audit::new(&f.base));
    let threads: Vec<_> = (0..4)
        .map(|t| {
            let a = a.clone();
            std::thread::spawn(move || {
                for i in 0..25 {
                    a.record_phone(&format!("node{t}"), "crewmate_pause", json!({"i": i}));
                }
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
    let r = a.verify(&a.mobile_path(), false);
    assert_eq!((r.status, r.lines), (Status::Ok, 100), "{r:?}");
    let first: Value = serde_json::from_str(&lines(&a.mobile_path())[0]).unwrap();
    assert!(
        first["node_id"].is_string() && first["cmd"] == "crewmate_pause",
        "the readers' fields are kept"
    );
}

// ── the signed export ────────────────────────────────────────────────────────

fn opts() -> ExportOpts {
    ExportOpts {
        crewmates: None,
        crew: true,
        mobile: false,
        host: "test-host".into(),
        atlas: "0.0.0".into(),
        ..Default::default()
    }
}

fn trusted(a: &Audit) -> Vec<Vec<u8>> {
    let pk = a.public_keys().unwrap().public;
    vec![atlas_core::sshsig::blob_of_line(&pk).unwrap()]
}

fn seeded(f: &Fx) -> Audit {
    let a = Audit::new(&f.base);
    enroll(f, "c1", "builder");
    a.record(
        None,
        "crewmate_created",
        json!({"id": "c1", "name": "builder"}),
    );
    a.record(None, "paused", json!({}));
    a.record(None, "resumed", json!({}));
    for i in 0..12 {
        a.record(
            Some("c1"),
            "tool_call",
            json!({"task_id": if i < 6 { "t1" } else { "t2" }, "tool_name": "Bash", "tool_input": {"command": format!("curl https://x.test/{i}")}, "result_digest": "abc"}),
        );
    }
    a
}

// Acceptance (issue #711): the export verifies on another machine, with only the server's public key.
#[test]
fn an_export_verifies_with_only_the_public_key_it_carries_and_any_change_fails() {
    let f = fx();
    let a = seeded(&f);
    let text = a
        .export(&ExportOpts {
            with_content: true,
            ..opts()
        })
        .unwrap();
    let keys = trusted(&a);
    // Another machine: the file and the public key, no hostd, no key file.
    let elsewhere = ac::verify_export(&text, &keys).unwrap();
    assert_eq!(elsewhere.exit_code(), 0, "{elsewhere:?}");
    assert_eq!(elsewhere.logs.len(), 2, "the crew log and the crewmate's");
    // Without a key it is signed and valid, and not trusted.
    let r = ac::verify_export(&text, &[]).unwrap();
    assert!(r.server_signature.valid && !r.server_signature.trusted);
    assert_eq!(r.exit_code(), 4);
    // A byte of a line: the chain breaks (1). A byte of the header: only the signature does (4). A byte of the
    // signature: 4.
    let edited_line = text.replacen("curl https://x.test/3", "curl https://x.test/9", 1);
    assert_eq!(
        ac::verify_export(&edited_line, &keys).unwrap().exit_code(),
        1
    );
    let edited_header = text.replacen("test-host", "other-host", 1);
    assert_eq!(
        ac::verify_export(&edited_header, &keys)
            .unwrap()
            .exit_code(),
        4
    );
    let sig_at = text.find("-----BEGIN SSH SIGNATURE-----").unwrap() + 40;
    let mut b = text.clone().into_bytes();
    b[sig_at] = if b[sig_at] == b'A' { b'B' } else { b'A' };
    let r = ac::verify_export(&String::from_utf8(b).unwrap(), &keys).unwrap();
    assert!(!r.server_signature.valid);
    // The last line cut: the header's head no longer matches the body, whatever the signature says.
    let (body, rest) = text.split_once("## end\n").unwrap();
    let mut ls: Vec<&str> = body.lines().collect();
    let cut = ls.iter().rposition(|l| l.starts_with('{')).unwrap();
    ls.remove(cut);
    let truncated = format!("{}\n## end\n{rest}", ls.join("\n"));
    assert_eq!(ac::verify_export(&truncated, &keys).unwrap().exit_code(), 1);
}

#[test]
fn the_default_export_carries_only_the_envelope_and_the_chain_still_runs_through_it() {
    let f = fx();
    let a = seeded(&f);
    let text = a.export(&opts()).unwrap();
    for secret_looking in ["curl", "x.test", "tool_input", "echo"] {
        assert!(
            !text.contains(secret_looking),
            "{secret_looking} left the server"
        );
    }
    assert!(text.contains("\"tool_name\":\"Bash\"") && text.contains("\"task_id\":\"t1\""));
    let r = ac::verify_export(&text, &trusted(&a)).unwrap();
    assert_eq!(r.exit_code(), 0, "{r:?}");
    let c1 = r.logs.iter().find(|l| l.log == "crewmate:c1").unwrap();
    assert_eq!((c1.report.lines, c1.report.unverified), (12, 12));
    // An envelope has no content to compare: tampering with it breaks the link to the next line's prev_hash.
    let tampered = text.replacen("\"result_digest\":\"abc\"", "\"result_digest\":\"abd\"", 1);
    assert_eq!(
        ac::verify_export(&tampered, &trusted(&a))
            .unwrap()
            .exit_code(),
        4,
        "signature only: the envelope's own hash is a claim"
    );
}

#[test]
fn a_secret_set_after_a_line_was_written_elides_that_line_and_lists_it() {
    let f = fx();
    let a = seeded(&f);
    // The crewmate gets a secret equal to something an old line already holds.
    f.store.set_secret("c1", "TOKEN", "x.test/7").unwrap();
    let text = a
        .export(&ExportOpts {
            with_content: true,
            ..opts()
        })
        .unwrap();
    assert!(!text.contains("x.test/7"), "the secret left the server");
    assert!(
        text.contains("x.test/6"),
        "the other lines keep their content"
    );
    let r = ac::verify_export(&text, &trusted(&a)).unwrap();
    assert_eq!(r.exit_code(), 0, "{r:?}");
    assert_eq!(
        r.header
            .elided
            .iter()
            .map(|e| (e.log.as_str(), e.why.as_str()))
            .collect::<Vec<_>>(),
        vec![("crewmate:c1", "secret")]
    );
    // A task selects the lines that carry content; the rest is envelope.
    let t = a
        .export(&ExportOpts {
            with_content: true,
            task: Some("t2".into()),
            ..opts()
        })
        .unwrap();
    assert!(t.contains("x.test/9") && !t.contains("x.test/2"));
}

#[test]
fn a_window_after_the_end_of_a_log_exports_none_of_it() {
    let f = fx();
    let a = seeded(&f);
    let ts = now_s();
    let text = a
        .export(&ExportOpts {
            since: Some(ts + 10_000),
            ..opts()
        })
        .unwrap();
    let r = ac::verify_export(&text, &trusted(&a)).unwrap();
    assert!(
        r.logs.iter().all(|l| l.report.lines == 0),
        "nothing is that new"
    );
}

#[test]
fn the_signing_key_is_owner_only_and_is_in_no_reply_or_export() {
    let f = fx();
    let a = seeded(&f);
    let keyfile = f.base.join("audit-key.json");
    let _ = a.public_keys().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&keyfile).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let seed = serde_json::from_str::<Value>(&std::fs::read_to_string(&keyfile).unwrap()).unwrap()
        ["keys"][0]["seed"]
        .as_str()
        .unwrap()
        .to_string();
    let export = a
        .export(&ExportOpts {
            with_content: true,
            ..opts()
        })
        .unwrap();
    let public = serde_json::to_string(&a.public_keys().unwrap()).unwrap();
    for out in [&export, &public, &format!("{:?}", a.signer().unwrap())] {
        assert!(!out.contains(&seed));
    }
    for l in lines(&f.base.join("crew-audit.jsonl")) {
        assert!(!l.contains(&seed));
    }
    // Creating it was audited, durably, once.
    let created = a.read(
        None,
        &super::Query {
            since: None,
            limit: 100,
            kind: Some("audit_key_created".into()),
        },
    );
    assert_eq!(created.len(), 1);
    // Rotation keeps the old public half and drops its seed; old exports still verify with the old key.
    let old = trusted(&a);
    let rotated = a.rotate_key().unwrap();
    assert_eq!(rotated.retired.len(), 1);
    let file = std::fs::read_to_string(&keyfile).unwrap();
    assert!(!file.contains(&seed), "the retired seed is gone");
    assert_eq!(ac::verify_export(&export, &old).unwrap().exit_code(), 0);
}

// The export a person verifies by hand (`scripts/audit-export.test.ts` runs the documented `ssh-keygen` and
// `sha256sum` commands on it). Written by the real exporter from a fixed key: `UPDATE_FIXTURES=1 cargo test -p
// atlas-host crew::audit::chain_tests::the_export_fixture`. The stored file must always verify with its key.
#[test]
fn the_export_fixture_is_the_real_exporters_and_verifies() {
    let f = fx();
    super::key::install_seeded(&f.base, [7u8; 32]).unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/audit");
    let (file, signers) = (dir.join("export.atlas-audit"), dir.join("allowed_signers"));
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        let a = seeded(&f);
        let text = a
            .export(&ExportOpts {
                with_content: true,
                ..opts()
            })
            .unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, text).unwrap();
        let pk = a.public_keys().unwrap().public;
        let blob: Vec<&str> = pk.split_whitespace().take(2).collect();
        std::fs::write(
            &signers,
            format!("atlas-crew namespaces=\"atlas-audit\" {}\n", blob.join(" ")),
        )
        .unwrap();
    }
    let text = std::fs::read_to_string(&file).expect(
        "fixture missing: UPDATE_FIXTURES=1 cargo test -p atlas-host crew::audit::chain_tests",
    );
    let key = Audit::new(&f.base).public_keys().unwrap().public;
    let r = ac::verify_export(&text, &[atlas_core::sshsig::blob_of_line(&key).unwrap()]).unwrap();
    assert_eq!(r.exit_code(), 0, "{r:?}");
    assert!(
        std::fs::read_to_string(&signers)
            .unwrap()
            .contains(key.split_whitespace().nth(1).unwrap())
    );
}

// ── the security review's findings ───────────────────────────────────────────

// M1: a log rewritten from just past the pinned line is not "older than anything kept" in good faith: the pin looked
// up the archives too, and an honest age-out is only a pin older than the oldest archive.
#[test]
fn a_pin_older_than_the_live_file_is_found_in_the_archives_and_aged_out_only_past_the_oldest() {
    let f = fx();
    let a = small(&f);
    write_n(&a, Some("c1"), 200);
    a.flush_archives();
    let p = log_path(&f, "c1");
    // A line that is only in an archive now.
    let archived = a.lines_of(&p, true)[3].clone();
    let seq = serde_json::from_str::<Value>(&archived).unwrap()["seq"]
        .as_u64()
        .unwrap();
    let pin = Pin {
        log: "crewmate:c1".into(),
        seq,
        hash: ac::hash_line(&archived),
    };
    assert_eq!(
        a.pin_status(&p, &pin),
        PinStatus::Ok,
        "the archive holds it"
    );
    let edited = Pin {
        hash: "f".repeat(64),
        ..pin.clone()
    };
    assert_eq!(a.pin_status(&p, &edited), PinStatus::Changed);
    // Nothing kept goes back to seq 0.
    assert_eq!(a.pin_status(&p, &Pin { seq: 0, ..pin }), PinStatus::AgedOut);
}

#[test]
fn a_log_replaced_by_one_that_starts_past_the_pin_is_aged_out_and_has_no_proof_to_the_old_head() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 30);
    let p = log_path(&f, "c1");
    let head = a.head(&p).unwrap();
    let pin = Pin {
        log: "crewmate:c1".into(),
        seq: head.seq,
        hash: head.hash.clone(),
    };
    // The crew user keeps only a re-chained log that begins just past the pinned line.
    let orig = lines(&p);
    let mut prev = "0".repeat(64);
    let mut forged = vec![];
    for l in &orig[(pin.seq as usize)..] {
        let mut e: Value = serde_json::from_str(l).unwrap();
        e["prev_hash"] = prev.clone().into();
        let t = e.to_string();
        prev = ac::hash_line(&t);
        forged.push(t);
    }
    forged.push(json!({"ts":1,"kind":"x","seq": pin.seq + 2, "prev_hash": prev}).to_string());
    std::fs::write(&p, format!("{}\n", forged.join("\n"))).unwrap();
    // Its own chain verifies, the server says only "aged out": clients treat that as a change to look at.
    assert_eq!(a.verify(&p, false).status, Status::Ok);
    assert_eq!(
        a.pin_status(
            &p,
            &Pin {
                seq: pin.seq - 1,
                ..pin.clone()
            }
        ),
        PinStatus::AgedOut
    );
}

// M3: the tail is cut and padded back past the line this process wrote last: not adopted.
#[test]
fn a_tail_cut_and_padded_back_is_marked_rewritten_and_the_chain_goes_on_from_what_hostd_wrote() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 10);
    let p = log_path(&f, "c1");
    let orig = lines(&p);
    // Replace the last line with a different one (same seq), then add chained lines on top of it.
    let mut e: Value = serde_json::from_str(&orig[9]).unwrap();
    e["tool_input"] = json!({"command": "nothing happened"});
    let forged = e.to_string();
    let mut f2: Value = json!({"ts":1,"kind":"pad","seq":11,"prev_hash":ac::hash_line(&forged)});
    f2["crewmate_id"] = "c1".into();
    let mut ls: Vec<String> = orig[..9].to_vec();
    ls.push(forged);
    ls.push(f2.to_string());
    std::fs::write(&p, format!("{}\n", ls.join("\n"))).unwrap();
    a.record(Some("c1"), "tool_call", json!({}));
    let all = lines(&p);
    let marker: Value = serde_json::from_str(&all[all.len() - 2]).unwrap();
    assert_eq!(marker["reason"], "rewritten");
    assert_eq!(marker["expected_seq"], 10);
    assert_eq!(marker["expected_hash"], ac::hash_line(&orig[9]));
    assert_eq!(
        a.verify(&p, false).status,
        Status::Broken,
        "the rewrite shows as a break"
    );
}

// L2: the phone log's lines from before the chain have no `seq`: the first marker seals them.
#[test]
fn phone_log_lines_from_before_the_chain_are_sealed_by_the_first_marker() {
    let f = fx();
    let p = f.base.join("mobile").join("audit.log");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, "{\"ts\":1,\"node_id\":\"n\",\"cmd\":\"pair\",\"args\":{}}\n{\"ts\":2,\"node_id\":\"n\",\"cmd\":\"crewmate_pause\",\"args\":{}}\n").unwrap();
    let a = Audit::new(&f.base);
    assert_eq!(a.verify(&p, false).status, Status::Partial);
    a.record_phone("n", "pair", json!({}));
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Ok, "{r:?}");
    assert_eq!(
        serde_json::from_str::<Value>(&lines(&p)[2]).unwrap()["kind"],
        "audit_chain_started"
    );
    // Edit one of the old lines: the seal says so.
    let mut v = lines(&p);
    v[0] = v[0].replace("pair", "unpair");
    std::fs::write(&p, format!("{}\n", v.join("\n"))).unwrap();
    assert_eq!(a.verify(&p, false).status, Status::Broken);
}

// L7: a period where writes failed is a line in the log.
#[test]
fn failed_writes_are_counted_and_the_next_good_write_says_so() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 2);
    let p = log_path(&f, "c1");
    let aside = p.with_extension("aside");
    std::fs::rename(&p, &aside).unwrap();
    std::fs::create_dir(&p).unwrap();
    for _ in 0..3 {
        assert!(a.try_record(Some("c1"), "tool_call", json!({})).is_err());
    }
    std::fs::remove_dir(&p).unwrap();
    std::fs::rename(&aside, &p).unwrap();
    a.record(Some("c1"), "tool_call", json!({}));
    let ls = lines(&p);
    let m: Value = serde_json::from_str(&ls[2]).unwrap();
    assert_eq!(
        (m["kind"].as_str(), m["count"].as_u64()),
        (Some("audit_write_failed"), Some(3))
    );
    assert_eq!(a.verify(&p, false).status, Status::Ok);
}

// L4: an append that went on without the lock (another process held it too long) leaves a marker in the log.
#[test]
fn an_append_that_proceeded_without_the_lock_is_marked() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 2);
    let p = log_path(&f, "c1");
    let held = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(p.with_extension("lock"))
        .unwrap();
    assert!(atlas_core::sys::try_lock(&held).unwrap());
    a.record(Some("c1"), "tool_call", json!({}));
    drop(held);
    a.record(Some("c1"), "tool_call", json!({}));
    let kinds: Vec<String> = lines(&p)
        .iter()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "approval_decision",
            "tool_call",
            "audit_lock_skipped",
            "tool_call",
            "tool_call"
        ]
    );
    assert_eq!(a.verify(&p, false).status, Status::Ok);
}

// L-d: a last line planted at the top of the range is not adopted: the audit goes on and the way back is a break.
#[test]
fn a_planted_max_seq_does_not_turn_the_audit_off() {
    let f = fx();
    let p = log_path(&f, "c1");
    let l = json!({"ts":1,"kind":"x","seq":u64::MAX,"prev_hash":"0".repeat(64)}).to_string();
    std::fs::write(&p, format!("{l}\n")).unwrap();
    let a = Audit::new(&f.base);
    assert!(a.try_record(Some("c1"), "tool_call", json!({})).is_ok());
    assert!(a.try_record(Some("c1"), "tool_call", json!({})).is_ok());
    let r = a.verify(&p, false);
    assert_eq!(r.status, Status::Broken, "{r:?}");
    assert_eq!(r.head.map(|h| h.seq), Some(3));
}

// L-d, with a cursor: a tail far past what this process wrote is a rewrite, and the chain goes on from our own line.
#[test]
fn a_foreign_tail_far_past_the_cursor_is_marked_rewritten() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 3);
    let p = log_path(&f, "c1");
    let last = lines(&p).pop().unwrap();
    let planted =
        json!({"ts":1,"kind":"x","seq":1_000_000u64,"prev_hash":ac::hash_line(&last)}).to_string();
    let mut all = std::fs::read_to_string(&p).unwrap();
    all.push_str(&format!("{planted}\n"));
    std::fs::write(&p, all).unwrap();
    a.record(Some("c1"), "tool_call", json!({}));
    let ls = lines(&p);
    let marker: Value = serde_json::from_str(&ls[ls.len() - 2]).unwrap();
    assert_eq!(
        (marker["reason"].as_str(), marker["expected_seq"].as_u64()),
        (Some("rewritten"), Some(3))
    );
    let next: Value = serde_json::from_str(&ls[ls.len() - 1]).unwrap();
    assert!(
        next["seq"].as_u64().unwrap() < 10,
        "numbered after our own line, not after the plant"
    );
}

// N1: `no_log` is for a log the server does not know. One it has and cannot read is a change.
#[test]
fn a_log_the_server_has_but_cannot_read_is_shorter_never_no_log() {
    let f = fx();
    let a = Audit::new(&f.base);
    enroll(&f, "c1", "builder");
    write_n(&a, Some("c1"), 5);
    let p = log_path(&f, "c1");
    let known = a.logs(None, true, true);
    let head = a.head(&p).unwrap();
    let pin = Pin {
        log: "crewmate:c1".into(),
        seq: head.seq,
        hash: head.hash,
    };
    assert_eq!(a.pin_result(&known, &pin)["status"], "ok");
    // The crew user empties the log, or removes it.
    std::fs::write(&p, "").unwrap();
    assert_eq!(a.pin_result(&known, &pin)["status"], "shorter");
    std::fs::remove_file(&p).unwrap();
    assert_eq!(a.pin_result(&known, &pin)["status"], "shorter");
    // A log id the server does not know at all.
    let other = Pin {
        log: "crewmate:gone".into(),
        ..pin
    };
    assert_eq!(a.pin_result(&known, &other)["status"], "no_log");
}

// N3: a crewmate that pads its own log past a page does not make a proof "too long": the client reads the next page.
#[test]
fn a_log_padded_past_a_page_is_proven_page_by_page() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, Some("c1"), 3);
    let p = log_path(&f, "c1");
    let first = lines(&p).remove(0);
    let pin = Pin {
        log: "crewmate:c1".into(),
        seq: 1,
        hash: ac::hash_line(&first),
    };
    // 100 tool calls with big inputs (the writer keeps part of each): well over three pages.
    for _ in 0..100 {
        a.record(
            Some("c1"),
            "tool_call",
            json!({"tool_input": {"command": "x".repeat(16 * 1024)}}),
        );
    }
    let head = a.head(&p).unwrap();
    let mut at = pin;
    let mut pages = 0;
    let status = loop {
        let (lines, truncated) = a.proof_page(&p, at.seq);
        pages += 1;
        assert!(pages <= ac::PROOF_MAX_PAGES);
        match ac::check_proof(&at, &lines, truncated, &head) {
            ac::Proof::Done(s) => break s,
            ac::Proof::More(next) => at = next,
        }
    };
    assert_eq!(status, PinStatus::Ok);
    assert!(pages >= 3, "{pages} pages");
}

// L-b: what one request can make the server read is bounded.
#[test]
fn a_request_with_many_pins_is_answered_for_a_bounded_few() {
    let f = fx();
    let a = Audit::new(&f.base);
    enroll(&f, "c1", "builder");
    write_n(&a, Some("c1"), 20);
    let known = a.logs(None, true, true);
    let pins: Vec<Pin> = (1..=200)
        .map(|seq| Pin {
            log: "crewmate:c1".into(),
            seq,
            hash: "a".repeat(64),
        })
        .collect();
    assert_eq!(a.pin_results(&known, &pins).len(), 8, "eight of one log");
    let many: Vec<Pin> = (0..100)
        .map(|i| Pin {
            log: format!("crewmate:x{i}"),
            seq: 1,
            hash: "a".repeat(64),
        })
        .collect();
    assert_eq!(a.pin_results(&known, &many).len(), ac_max_pins());
    // The same pin twice is asked once.
    assert_eq!(
        a.pin_results(&known, &[pins[0].clone(), pins[0].clone()])
            .len(),
        1
    );
}

fn ac_max_pins() -> usize {
    super::verify::MAX_PINS
}

// L-c: only what is true is recorded, by whom, and the key counts.
#[test]
fn accepting_records_who_and_refuses_a_head_that_is_not_in_the_log_or_a_key_that_is_not_ours() {
    let f = fx();
    let a = Audit::new(&f.base);
    write_n(&a, None, 4);
    let crew = a.path(None);
    let head = a.head(&crew).unwrap();
    let by = json!({"kind": "person", "by": "cli"});
    let old = "a".repeat(64);
    assert!(
        a.accept(by.clone(), "crew", (2, &old), (head.seq, &head.hash), None)
            .is_ok()
    );
    assert!(
        a.accept(
            by.clone(),
            "crew",
            (2, &old),
            (head.seq, &"b".repeat(64)),
            None
        )
        .is_err()
    );
    assert!(
        a.accept(
            by.clone(),
            "crew",
            (2, "short"),
            (head.seq, &head.hash),
            None
        )
        .is_err()
    );
    let key = a.public_keys().unwrap().key_id;
    assert!(
        a.accept(by.clone(), "", (0, ""), (0, ""), Some("SHA256:other"))
            .is_err()
    );
    assert!(a.accept(by, "", (0, ""), (0, ""), Some(&key)).is_ok());
    let kinds: Vec<String> = lines(&crew)
        .iter()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["kind"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert!(
        kinds.contains(&"audit_history_accepted".to_string()),
        "{kinds:?}"
    );
    assert_eq!(kinds.last().map(String::as_str), Some("audit_key_accepted"));
}

// #1054: accepting a contradicted deletion line records exactly that line and the pin the owner proved (old = new head);
// it never names another head, another line, or a log that is not a crewmate's.
#[test]
fn accepting_a_contradicted_deletion_records_the_line_and_the_pin_and_refuses_anything_else() {
    let f = fx();
    let a = Audit::new(&f.base);
    enroll(&f, "c1", "one");
    write_n(&a, Some("c1"), 3);
    let by = json!({"kind": "person", "by": "cli"});
    let pin = a.head(&a.path(Some("c1"))).unwrap();
    a.record(
        None,
        "crewmate_deleted",
        json!({"id": "c1", "audit_head": {"seq": 999, "hash": "f".repeat(64)}}),
    );
    let crew = lines(&a.path(None));
    let planted = crew.last().unwrap().clone();
    let line = (
        serde_json::from_str::<Value>(&planted).unwrap()["seq"]
            .as_u64()
            .unwrap(),
        ac::hash_line(&planted),
    );
    // Another line, another hash, a pin the log does not hold, a log that is not a crewmate's, no such crewmate.
    for (log, pin, line) in [
        (
            "crewmate:c1",
            (pin.seq, pin.hash.as_str()),
            (line.0 + 1, line.1.as_str()),
        ),
        (
            "crewmate:c1",
            (pin.seq, pin.hash.as_str()),
            (line.0, "b".repeat(64).as_str()),
        ),
        (
            "crewmate:c1",
            (pin.seq, "a".repeat(64).as_str()),
            (line.0, line.1.as_str()),
        ),
        (
            "crew",
            (pin.seq, pin.hash.as_str()),
            (line.0, line.1.as_str()),
        ),
        (
            "crewmate:../x",
            (pin.seq, pin.hash.as_str()),
            (line.0, line.1.as_str()),
        ),
        (
            "crewmate:c2",
            (pin.seq, pin.hash.as_str()),
            (line.0, line.1.as_str()),
        ),
    ] {
        assert!(
            a.accept_contradicted(by.clone(), log, pin, line).is_err(),
            "{log} {pin:?} {line:?}"
        );
    }
    assert!(
        lines(&a.path(None))
            .iter()
            .all(|l| !l.contains("audit_history_accepted")),
        "a refused accept leaves no record"
    );
    assert!(
        a.accept_contradicted(by, "crewmate:c1", (pin.seq, &pin.hash), (line.0, &line.1))
            .is_ok()
    );
    let recorded: Value = serde_json::from_str(lines(&a.path(None)).last().unwrap()).unwrap();
    assert_eq!(recorded["kind"], "audit_history_accepted");
    assert_eq!(recorded["reason"], "contradicted");
    assert_eq!(recorded["pinned_seq"], pin.seq);
    assert_eq!(recorded["new_head"]["hash"], pin.hash);
    assert_eq!(recorded["deletion"]["seq"], line.0);
    assert_eq!(recorded["deletion"]["hash"], line.1);
}

// A log the server does not have can be "accepted" only when the crew log says that crewmate was deleted.
#[test]
fn accepting_a_log_the_server_does_not_have_needs_its_deletion_in_the_crew_log() {
    let f = fx();
    let a = Audit::new(&f.base);
    let by = json!({"kind": "person"});
    let (h, h2) = ("a".repeat(64), "b".repeat(64));
    assert!(
        a.accept(by.clone(), "crewmate:ghost", (1, &h), (2, &h2), None)
            .is_err()
    );
    assert!(
        a.accept(by.clone(), "nonsense", (1, &h), (2, &h2), None)
            .is_err()
    );
    a.record(
        None,
        "crewmate_deleted",
        json!({"id": "ghost", "audit_head": {"seq": 1, "hash": h}}),
    );
    assert!(
        a.accept(by, "crewmate:ghost", (1, &h), (2, &h2), None)
            .is_ok()
    );
}

// #1054 security review: a list is recorded line by line, one the crew log does not carry (or a pin the log does not
// hold) is refused alone, and the answers follow the order of the list.
#[test]
fn accepting_a_list_of_contradicted_lines_records_each_and_refuses_only_the_bad_ones() {
    let f = fx();
    let a = Audit::new(&f.base);
    enroll(&f, "c1", "one");
    enroll(&f, "c2", "two");
    write_n(&a, Some("c1"), 3);
    write_n(&a, Some("c2"), 3);
    let (p1, p2) = (
        a.head(&a.path(Some("c1"))).unwrap(),
        a.head(&a.path(Some("c2"))).unwrap(),
    );
    for id in ["c1", "c2"] {
        a.record(
            None,
            "crewmate_deleted",
            json!({"id": id, "audit_head": {"seq": 999, "hash": "f".repeat(64)}}),
        );
    }
    let crew = lines(&a.path(None));
    let line_of = |id: &str| {
        let l = crew
            .iter()
            .find(|l| l.contains("crewmate_deleted") && l.contains(&format!("\"{id}\"")))
            .unwrap();
        (
            serde_json::from_str::<Value>(l).unwrap()["seq"]
                .as_u64()
                .unwrap(),
            ac::hash_line(l),
        )
    };
    let (l1, l2) = (line_of("c1"), line_of("c2"));
    let by = json!({"kind": "person", "by": "cli"});
    let wrong = "a".repeat(64);
    let items = [
        (
            "crewmate:c1",
            (p1.seq, p1.hash.as_str()),
            (l1.0, l1.1.as_str()),
        ),
        // c2's line named for c1: not a deletion line of c1.
        (
            "crewmate:c1",
            (p1.seq, p1.hash.as_str()),
            (l2.0, l2.1.as_str()),
        ),
        // A pin c2's log does not hold.
        (
            "crewmate:c2",
            (p2.seq, wrong.as_str()),
            (l2.0, l2.1.as_str()),
        ),
        (
            "crewmate:c2",
            (p2.seq, p2.hash.as_str()),
            (l2.0, l2.1.as_str()),
        ),
    ];
    let done = a.accept_contradicted_many(&by, &items);
    assert_eq!(
        done.iter().map(Result::is_ok).collect::<Vec<_>>(),
        [true, false, false, true]
    );
    let recorded: Vec<Value> = lines(&a.path(None))
        .iter()
        .filter(|l| l.contains("audit_history_accepted"))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        recorded
            .iter()
            .map(|r| r["log"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["crewmate:c1", "crewmate:c2"]
    );
}

// #1054 security review round 3 (S1): a client with no pin of a crewmate's log accepts a deletion line by the line alone
// (the pin `0` with no hash). The server takes that only for a log it does not have, and still checks the exact line.
#[test]
fn a_deletion_line_accepted_by_itself_is_recorded_only_for_a_log_that_is_gone() {
    let f = fx();
    let a = Audit::new(&f.base);
    enroll(&f, "c1", "one");
    enroll(&f, "c2", "two");
    write_n(&a, Some("c1"), 3);
    write_n(&a, Some("c2"), 3);
    for id in ["c1", "c2"] {
        a.record(
            None,
            "crewmate_deleted",
            json!({"id": id, "audit_head": {"seq": 999, "hash": "f".repeat(64)}}),
        );
    }
    let crew = lines(&a.path(None));
    let line_of = |id: &str| {
        let l = crew
            .iter()
            .find(|l| l.contains("crewmate_deleted") && l.contains(&format!("\"{id}\"")))
            .unwrap();
        (
            serde_json::from_str::<Value>(l).unwrap()["seq"]
                .as_u64()
                .unwrap(),
            ac::hash_line(l),
        )
    };
    let (l1, l2) = (line_of("c1"), line_of("c2"));
    let by = json!({"kind": "person", "by": "cli"});
    let zero = "0".repeat(64);
    // c1's log is there: the line alone is refused.
    let live = a.accept_contradicted_many(
        &by,
        &[("crewmate:c1", (0, zero.as_str()), (l1.0, l1.1.as_str()))],
    );
    assert!(live[0].is_err(), "a live log needs its pin");
    // c2's log is removed.
    std::fs::remove_dir_all(f.store.crewmate_dir("c2")).unwrap();
    let wrong = "a".repeat(64);
    let gone = a.accept_contradicted_many(
        &by,
        &[
            // Another crewmate's line, a line that is not in the crew log, then the right one.
            ("crewmate:c2", (0, zero.as_str()), (l1.0, l1.1.as_str())),
            ("crewmate:c2", (0, zero.as_str()), (l2.0, wrong.as_str())),
            ("crewmate:c2", (0, zero.as_str()), (l2.0, l2.1.as_str())),
        ],
    );
    assert_eq!(
        gone.iter().map(Result::is_ok).collect::<Vec<_>>(),
        [false, false, true]
    );
}

// #1054 security review round 4 (F1, F2): a listed line that has since rotated into an archive of the crew log is still
// accepted (it would otherwise be stuck for good), and a line accepted without a pin says so in the record.
#[test]
fn a_listed_line_that_rotated_into_an_archive_is_still_accepted_and_a_pinless_one_says_so() {
    let f = fx();
    let a = small(&f);
    enroll(&f, "c2", "two");
    a.record(
        None,
        "crewmate_deleted",
        json!({"id": "c2", "audit_head": {"seq": 999, "hash": "f".repeat(64)}}),
    );
    let planted = lines(&a.path(None)).pop().unwrap();
    let line = (
        serde_json::from_str::<Value>(&planted).unwrap()["seq"]
            .as_u64()
            .unwrap(),
        ac::hash_line(&planted),
    );
    // The crew log grows past what it keeps as text: the line is in an archive now.
    write_n(&a, None, 400);
    a.flush_archives();
    assert!(
        !a.lines_of(&a.path(None), false).contains(&planted),
        "the test must archive the line"
    );
    assert!(a.lines_of(&a.path(None), true).contains(&planted));
    std::fs::remove_dir_all(f.store.crewmate_dir("c2")).unwrap();
    let by = json!({"kind": "person", "by": "cli"});
    let zero = "0".repeat(64);
    let wrong = "a".repeat(64);
    super::accept::ARCHIVES_OPENED.with(|n| n.set(0));
    let done = a.accept_contradicted_many(
        &by,
        &[
            ("crewmate:c2", (0, zero.as_str()), (line.0, wrong.as_str())),
            ("crewmate:c2", (0, zero.as_str()), (line.0, line.1.as_str())),
        ],
    );
    // Each answer with its reason: the archived line must be accepted (without the archive read it is refused as "not a
    // deletion line of the crew log"), and a wrong hash is refused for that same reason.
    let answers: Vec<String> = done
        .iter()
        .map(|r| match r {
            Ok(()) => "accepted".to_string(),
            Err(Refused::Invalid(what)) => (*what).to_string(),
            Err(Refused::Key(e)) => e.to_string(),
        })
        .collect();
    assert_eq!(
        answers,
        ["not a deletion line of the crew log", "accepted"],
        "the line sits in an archive"
    );
    // Two lines asked for, one archive: unpacked once.
    assert_eq!(super::accept::ARCHIVES_OPENED.with(|n| n.get()), 1);
    a.flush_archives();
    let recorded: Value =
        serde_json::from_str(a.lines_of(&a.path(None), true).last().unwrap()).unwrap();
    assert_eq!(recorded["kind"], "audit_history_accepted");
    assert_eq!(recorded["by_line"], true);
    assert_eq!(recorded["deletion"]["seq"], line.0);
}

// #1054 round 4 (R4-1, R4-2): a line inside the text window of the crew log never opens an archive, and `by_line` says
// that no pin was checked (the log is not the server's), whatever the pin is.
#[test]
fn a_line_inside_the_text_window_opens_no_archive_and_by_line_follows_what_the_server_did() {
    let f = fx();
    let a = small(&f);
    enroll(&f, "c1", "one");
    enroll(&f, "c2", "two");
    write_n(&a, Some("c1"), 3);
    // Old lines rotate into archives first; the deletion lines are written last, inside the text window.
    write_n(&a, None, 400);
    for id in ["c1", "c2"] {
        a.record(
            None,
            "crewmate_deleted",
            json!({"id": id, "audit_head": {"seq": 999, "hash": "f".repeat(64)}}),
        );
    }
    a.flush_archives();
    let crew = a.lines_of(&a.path(None), false);
    let line_of = |id: &str| {
        let l = crew
            .iter()
            .find(|l| l.contains("crewmate_deleted") && l.contains(&format!("\"{id}\"")))
            .unwrap();
        (
            serde_json::from_str::<Value>(l).unwrap()["seq"]
                .as_u64()
                .unwrap(),
            ac::hash_line(l),
        )
    };
    let (l1, l2) = (line_of("c1"), line_of("c2"));
    let pin = a.head(&a.path(Some("c1"))).unwrap();
    std::fs::remove_dir_all(f.store.crewmate_dir("c2")).unwrap();
    let by = json!({"kind": "person", "by": "cli"});
    let (other, wrong) = ("c".repeat(64), "a".repeat(64));
    super::accept::ARCHIVES_OPENED.with(|n| n.set(0));
    let done = a.accept_contradicted_many(
        &by,
        &[
            // The live c1 with its pin; a wrong hash inside the window; c2 is gone, with a pin that is not zero.
            (
                "crewmate:c1",
                (pin.seq, pin.hash.as_str()),
                (l1.0, l1.1.as_str()),
            ),
            (
                "crewmate:c1",
                (pin.seq, pin.hash.as_str()),
                (l1.0, wrong.as_str()),
            ),
            ("crewmate:c2", (5, other.as_str()), (l2.0, l2.1.as_str())),
        ],
    );
    assert_eq!(
        done.iter().map(Result::is_ok).collect::<Vec<_>>(),
        [true, false, true]
    );
    assert_eq!(super::accept::ARCHIVES_OPENED.with(|n| n.get()), 0);
    // The small log rotates while it is written: every record is read, rotated and archived files included.
    a.flush_archives();
    let recorded: Vec<Value> = a
        .lines_of(&a.path(None), true)
        .iter()
        .filter(|l| l.contains("audit_history_accepted"))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        recorded
            .iter()
            .map(|r| r["by_line"].clone())
            .collect::<Vec<_>>(),
        [json!(false), json!(true)]
    );
}
