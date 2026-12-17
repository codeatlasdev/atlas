//! Issue #202: a crew server's data leaves as one versioned archive and comes back into an empty (or
//! non-empty) store. These tests use real stores and the real tar.gz bytes, never a mock.

use super::archive::{
    self, FORMAT_GROUPS, FORMAT_ORG, FORMAT_SECRETS, FORMAT_VERSION, ImportError, MANIFEST,
    Manifest, is_exported, plan_ids, remap_crewmate,
};
use super::groups::Group;
use super::org::OrgChange;
use super::*;

fn crewmate(id: &str, name: &str) -> Crewmate {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": name, "role": "reviews PRs", "agent": "claude", "approval": "ask",
        "created_at": 7,
        "triggers": [
            {"id": "t-sched", "kind": {"type": "schedule", "cron": "0 9 * * *"}, "enabled": true, "prompt": "daily"},
            {"id": "t-hook", "kind": {"type": "webhook", "token": "s3cret-hook"}, "enabled": true, "prompt": "hook"},
        ],
    }))
    .unwrap()
}

fn chained(id: &str, name: &str, after: &str) -> Crewmate {
    let mut c = crewmate(id, name);
    c.triggers = vec![Trigger {
        id: "t-chain".into(),
        kind: TriggerKind::Crewmate {
            from_crewmate: after.into(),
            on: "done".into(),
        },
        enabled: true,
        prompt: "after {{event}}".into(),
        last_fired: Some(5),
        tz: None,
        next_fire: None,
        session: None,
        gate: Default::default(),
    }];
    c
}

/// A store with two crewmates and everything a server accumulates, including files that must
/// never travel.
fn populated() -> (tempfile::TempDir, CrewStore) {
    let t = tempfile::tempdir().unwrap();
    let s = CrewStore::new(t.path());
    s.save_crewmate(&crewmate("aaa", "Aria")).unwrap();
    s.save_crewmate(&chained("bbb", "Bo", "aaa")).unwrap();
    for id in ["aaa", "bbb"] {
        s.write_memory(id, &format!("memory of {id}")).unwrap();
        let mut task = Task::new("chat", format!("prompt of {id}"));
        task.state = TaskState::Done;
        task.result = Some("ok".into());
        s.append_task(id, &task).unwrap();
        s.append_usage(
            id,
            "claude",
            9,
            &UsageRecord {
                cost_usd: Some(0.5),
                ..Default::default()
            },
        )
        .unwrap();
        s.set_secret(id, "API_KEY", "hunter2").unwrap();
        s.save_session(
            id,
            &CrewmateSession {
                session_id: Some("sess".into()),
                session_file: None,
                created_at: 1,
                fork: false,
            },
        )
        .unwrap();
        std::fs::create_dir_all(s.crewmate_dir(id).join("work/.git")).unwrap();
        std::fs::write(s.crewmate_dir(id).join("work/src.rs"), "fn main(){}").unwrap();
        std::fs::write(s.crewmate_dir(id).join("t-gh_seen.jsonl"), "{}\n").unwrap();
    }
    s.save_crew_settings(&CrewSettings {
        short_replies: false,
        short_replies_model: Some("m".into()),
        paused: true,
        ..Default::default()
    })
    .unwrap();
    (t, s)
}

fn export_bytes(s: &CrewStore, ids: &[String], with_secrets: bool) -> Vec<u8> {
    let mut out = Vec::new();
    archive::export(s, ids, &[], with_secrets, &mut out).unwrap();
    out
}

fn entry_names(bytes: &[u8]) -> Vec<String> {
    let mut a = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    a.entries()
        .unwrap()
        .map(|e| e.unwrap().path().unwrap().to_string_lossy().into_owned())
        .collect()
}

// Round trip: export from a populated store, import into an empty one: crewmates, memory and task
// history are equal, usage and the crew settings come along.
#[test]
fn an_archive_round_trips_crewmates_memory_tasks_and_usage_into_an_empty_store() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());

    let report = archive::import(&dst, &bytes[..], false).unwrap();

    assert_eq!(report.imported.len(), 2);
    for id in ["aaa", "bbb"] {
        let (a, b) = (
            src.load_crewmate(id).unwrap(),
            dst.load_crewmate(id).unwrap(),
        );
        assert_eq!(a.name, b.name);
        assert_eq!(a.role, b.role);
        assert_eq!(a.created_at, b.created_at);
        assert_eq!(src.read_memory(id), dst.read_memory(id));
        let (ta, tb) = (src.read_tasks(id, 99), dst.read_tasks(id, 99));
        assert_eq!(ta.len(), 1);
        assert_eq!(
            serde_json::to_value(&ta).unwrap(),
            serde_json::to_value(&tb).unwrap(),
            "task history is equal"
        );
        assert_eq!(src.read_usage(Some(id), 0), dst.read_usage(Some(id), 0));
    }
    let s = dst.load_crew_settings();
    assert!(!s.short_replies);
    assert_eq!(s.short_replies_model.as_deref(), Some("m"));
    assert!(
        !s.paused,
        "a restored crew never starts paused by the source's kill switch"
    );
}

// Secrets are opt-in: not in the bytes, not on the target, and a webhook token (a credential in
// crewmate.json) goes too, its automation arriving disabled.
#[test]
fn secrets_are_excluded_by_default() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], false);

    let names = entry_names(&bytes);
    assert!(
        !names.iter().any(|n| n.ends_with("secrets.json")),
        "{names:?}"
    );
    let raw = String::from_utf8_lossy(&bytes).to_string();
    assert!(!raw.contains("hunter2"));

    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    assert!(!dst.secrets_path("aaa").exists());
    let hook = dst
        .load_crewmate("aaa")
        .unwrap()
        .triggers
        .into_iter()
        .find(|t| t.id == "t-hook")
        .unwrap();
    assert!(!hook.enabled, "a webhook without its token cannot fire");
    assert!(matches!(hook.kind, TriggerKind::Webhook { token, .. } if token.is_empty()));
    // Only the webhook was touched.
    let sched = dst
        .load_crewmate("aaa")
        .unwrap()
        .triggers
        .into_iter()
        .find(|t| t.id == "t-sched")
        .unwrap();
    assert!(sched.enabled);
}

#[test]
fn with_secrets_the_secrets_and_webhook_tokens_travel_and_the_manifest_says_so() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], true);
    assert!(
        entry_names(&bytes)
            .iter()
            .any(|n| n == "crew/aaa/secrets.json")
    );
    assert!(archive::read_manifest(&bytes[..]).unwrap().secrets);

    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    assert_eq!(dst.secret_env("aaa").get("API_KEY").unwrap(), "hunter2");
    let hook = dst
        .load_crewmate("aaa")
        .unwrap()
        .triggers
        .into_iter()
        .find(|t| t.id == "t-hook")
        .unwrap();
    assert!(hook.enabled);
    assert!(matches!(hook.kind, TriggerKind::Webhook { token, .. } if token == "s3cret-hook"));
}

// Never in an archive: the work/ checkout, agent session pointers, per-machine GitHub dedupe
// files, anything unknown. (Agent sign-in files live outside the crew dir and are never read.)
#[test]
fn only_the_allowed_files_are_exported() {
    let (_t, src) = populated();
    let names = entry_names(&export_bytes(&src, &[], true));
    for n in &names {
        assert!(
            n == MANIFEST
                || n == "crew.json"
                || [
                    "crewmate.json",
                    "memory.md",
                    "tasks.jsonl",
                    "usage.jsonl",
                    "secrets.json",
                    "secret-meta.json"
                ]
                .iter()
                .any(|f| n.ends_with(&format!("/{f}")))
                || n.contains("/usage-") && n.ends_with(".jsonl.gz"),
            "unexpected entry {n}"
        );
    }
    assert!(!names.iter().any(|n| n.contains("work")));
    assert!(!names.iter().any(|n| n.contains("session")));
    assert!(!names.iter().any(|n| n.contains("_seen")));
    assert_eq!(names[0], MANIFEST, "the manifest comes first");
}

#[test]
fn is_exported_decides_by_file_name_alone() {
    assert!(is_exported("crewmate.json", false));
    assert!(is_exported("bot.json", false), "a pre-rename definition");
    assert!(is_exported("memory.md", false));
    assert!(is_exported("tasks.jsonl", false));
    assert!(is_exported("usage.jsonl", false));
    assert!(
        is_exported("usage-2026-11-14.jsonl.gz", false),
        "rotated usage keeps its history"
    );
    for no in [
        "usage-.jsonl.gz",
        "usage-2026-11-14.jsonl",
        "usage-2026-11-14.jsonl.gz.bak",
        "usage-../x.jsonl.gz",
        "usage-2026-1-4.jsonl.gz",
        "usage-2026-13-45.jsonl.gz",
        "usage-2026-11-14.jsonl.gz/x",
    ] {
        assert!(!is_exported(no, true), "{no}");
    }
    assert!(!is_exported("secrets.json", false));
    assert!(is_exported("secrets.json", true));
    for no in ["session.json", "work", "x_seen.jsonl", "auth.json", ".env"] {
        assert!(!is_exported(no, true), "{no}");
    }
}

#[test]
fn a_selection_exports_only_those_crewmates() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &["bbb".to_string()], false);
    let m = archive::read_manifest(&bytes[..]).unwrap();
    assert_eq!(
        m.crewmates
            .iter()
            .map(|c| c.id.as_str())
            .collect::<Vec<_>>(),
        ["bbb"]
    );
    assert!(
        !entry_names(&bytes)
            .iter()
            .any(|n| n.starts_with("crew/aaa"))
    );
}

#[test]
fn exporting_an_unknown_crewmate_is_an_error_not_an_empty_archive() {
    let (_t, src) = populated();
    let mut out = Vec::new();
    let e = archive::export(&src, &["nope".to_string()], &[], false, &mut out).unwrap_err();
    assert!(e.to_string().contains("nope"), "{e}");
}

#[test]
fn the_manifest_records_version_format_crewmates_and_time() {
    let (_t, src) = populated();
    let m = archive::read_manifest(&export_bytes(&src, &[], false)[..]).unwrap();
    assert_eq!(m.format, FORMAT_VERSION);
    assert_eq!(m.atlas_version, env!("CARGO_PKG_VERSION"));
    assert!(m.created_at > 0);
    assert!(!m.secrets);
    let mut ids: Vec<_> = m
        .crewmates
        .iter()
        .map(|c| (c.id.as_str(), c.name.as_str()))
        .collect();
    ids.sort();
    assert_eq!(ids, [("aaa", "Aria"), ("bbb", "Bo")]);
}

// A format this version does not know is refused whole, before anything is written.
#[test]
fn an_unknown_format_version_is_refused_and_nothing_is_written() {
    let (_t, src) = populated();
    let good = export_bytes(&src, &[], false);
    let future = rewrite_manifest(&good, |m| m.format = FORMAT_SECRETS + 1);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());

    let e = archive::import(&dst, &future[..], false).unwrap_err();

    assert!(
        matches!(e, ImportError::UnsupportedFormat(v) if v == FORMAT_SECRETS + 1),
        "{e}"
    );
    assert!(dst.list_crewmates().is_empty());
    assert!(
        !t2.path().join("crew").exists()
            || std::fs::read_dir(t2.path().join("crew"))
                .unwrap()
                .next()
                .is_none()
    );
}

#[test]
fn a_file_that_is_not_an_archive_or_has_no_manifest_is_refused() {
    let t = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t.path());
    assert!(matches!(
        archive::import(&dst, &b"not gzip at all"[..], false),
        Err(ImportError::Unreadable(_))
    ));
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    let mut h = tar::Header::new_gnu();
    h.set_size(0);
    h.set_cksum();
    b.append_data(&mut h, "crew/x/crewmate.json", &b""[..])
        .unwrap();
    let no_manifest = b.into_inner().unwrap().finish().unwrap();
    assert!(matches!(
        archive::import(&dst, &no_manifest[..], false),
        Err(ImportError::NoManifest)
    ));
}

// An id that already exists is never overwritten silently.
#[test]
fn a_colliding_id_is_refused_without_rename_and_the_store_is_untouched() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    dst.save_crewmate(&crewmate("aaa", "Already here")).unwrap();
    dst.write_memory("aaa", "mine").unwrap();

    let e = archive::import(&dst, &bytes[..], false).unwrap_err();

    assert!(
        matches!(&e, ImportError::Collision(ids) if ids == &["aaa".to_string()]),
        "{e}"
    );
    assert_eq!(dst.load_crewmate("aaa").unwrap().name, "Already here");
    assert_eq!(dst.read_memory("aaa"), "mine");
    assert!(
        dst.load_crewmate("bbb").is_err(),
        "nothing of the archive was written"
    );
}

// With --rename the colliding crewmates get new ids, and a chain trigger that pointed at one of
// them follows it; everything else is untouched.
#[test]
fn rename_gives_new_ids_and_remaps_chain_triggers_to_them() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    dst.save_crewmate(&crewmate("aaa", "Already here")).unwrap();

    let report = archive::import(&dst, &bytes[..], true).unwrap();

    let new_a = report.imported.iter().find(|i| i.old_id == "aaa").unwrap();
    assert_ne!(new_a.new_id, "aaa");
    assert_eq!(
        dst.load_crewmate("aaa").unwrap().name,
        "Already here",
        "the original is untouched"
    );
    assert_eq!(dst.load_crewmate(&new_a.new_id).unwrap().id, new_a.new_id);
    assert_eq!(dst.read_memory(&new_a.new_id), "memory of aaa");
    // bbb did not collide: it keeps its id, and its chain follows aaa's new id.
    let b = report.imported.iter().find(|i| i.old_id == "bbb").unwrap();
    assert_eq!(b.new_id, "bbb");
    let chain = &dst.load_crewmate("bbb").unwrap().triggers[0];
    assert!(
        matches!(&chain.kind, TriggerKind::Crewmate { from_crewmate, .. } if from_crewmate == &new_a.new_id),
        "{:?}",
        chain.kind
    );
    assert_eq!(chain.last_fired, None, "a copy has not fired anything yet");
}

#[test]
fn rename_without_a_collision_changes_no_id() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    let report = archive::import(&dst, &bytes[..], true).unwrap();
    assert!(report.imported.iter().all(|i| i.old_id == i.new_id));
}

#[test]
fn plan_ids_keeps_free_ids_and_replaces_taken_ones_with_fresh_unique_ids() {
    let incoming = ["a".to_string(), "b".to_string()];
    let taken = |id: &str| id == "a";
    let mut n = 0;
    let map = plan_ids(&incoming, taken, true, || {
        n += 1;
        // The generator hands back "a" once (taken) and "b" (also incoming): both must be skipped.
        ["a", "b", "fresh"][n - 1].to_string()
    })
    .unwrap();
    assert_eq!(map["a"], "fresh");
    assert_eq!(map["b"], "b");

    let e = plan_ids(&incoming, taken, false, || unreachable!()).unwrap_err();
    assert!(matches!(e, ImportError::Collision(ids) if ids == ["a"]));
}

#[test]
fn remap_rewrites_only_chain_triggers_that_point_at_a_remapped_id() {
    let mut c = chained("bbb", "Bo", "aaa");
    c.triggers.push(Trigger {
        id: "t-other".into(),
        kind: TriggerKind::Crewmate {
            from_crewmate: "elsewhere".into(),
            on: "failed".into(),
        },
        enabled: true,
        prompt: "p".into(),
        last_fired: None,
        tz: None,
        next_fire: None,
        session: None,
        gate: Default::default(),
    });
    let map = std::collections::HashMap::from([
        ("aaa".to_string(), "zzz".to_string()),
        ("bbb".to_string(), "yyy".to_string()),
    ]);

    remap_crewmate(&mut c, &map, true);

    assert_eq!(c.id, "yyy");
    let froms: Vec<_> = c
        .triggers
        .iter()
        .map(|t| match &t.kind {
            TriggerKind::Crewmate { from_crewmate, .. } => from_crewmate.clone(),
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(froms, ["zzz", "elsewhere"]);
}

// An archive entry must never write outside the crewmate's own directory.
#[test]
fn hostile_entry_paths_are_refused() {
    let (_t, src) = populated();
    let good = export_bytes(&src, &[], false);
    for bad in [
        "crew/aaa/../../evil",
        "/etc/passwd",
        "crew/../x/memory.md",
        "crew/aaa/sub/memory.md",
    ] {
        let evil = with_extra_entry(&good, bad);
        let t2 = tempfile::tempdir().unwrap();
        let dst = CrewStore::new(t2.path());
        let e = archive::import(&dst, &evil[..], false).unwrap_err();
        assert!(matches!(e, ImportError::BadEntry(_)), "{bad}: {e}");
        assert!(dst.list_crewmates().is_empty(), "{bad}");
    }
}

// A crewmate id from the archive is also a directory name: refuse separators and dots.
#[test]
fn a_manifest_id_that_is_not_a_plain_name_is_refused() {
    let (_t, src) = populated();
    let good = export_bytes(&src, &[], false);
    let bad = rewrite_manifest(&good, |m| m.crewmates[0].id = "../x".into());
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    assert!(matches!(
        archive::import(&dst, &bad[..], false),
        Err(ImportError::BadEntry(_))
    ));
}

// A pre-rename server's definition (bot.json, from_bot) exports and imports in the new shape.
#[test]
fn a_pre_rename_server_exports_its_crewmates_in_the_new_shape() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("bots/old");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("bot.json"),
        serde_json::json!({
            "id": "old", "name": "Jorge", "role": "r", "agent": "claude", "approval": "auto",
            "triggers": [{"id": "t1", "kind": {"type": "bot", "from_bot": "other", "on": "done"}, "enabled": true, "prompt": "p"}],
            "created_at": 1,
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(dir.join("memory.md"), "old memory").unwrap();
    let src = CrewStore::new(t.path());
    let bytes = export_bytes(&src, &[], false);

    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();

    assert!(dst.crewmate_dir("old").join("crewmate.json").exists());
    assert_eq!(dst.read_memory("old"), "old memory");
}

// An import restores crew.json only on a crew that has none: a running server's settings (and
// its kill switch) are never replaced by an archive's.
#[test]
fn an_import_never_replaces_the_settings_of_a_crew_that_has_some() {
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    dst.save_crew_settings(&CrewSettings {
        short_replies: true,
        short_replies_model: None,
        paused: true,
        ..Default::default()
    })
    .unwrap();

    archive::import(&dst, &bytes[..], false).unwrap();

    let s = dst.load_crew_settings();
    assert!(s.short_replies && s.paused, "{s:?}");
}

#[cfg(unix)]
#[test]
fn imported_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let (_t, src) = populated();
    let bytes = export_bytes(&src, &[], true);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    for f in ["secrets.json", "crewmate.json", "memory.md"] {
        let mode = std::fs::metadata(dst.crewmate_dir("aaa").join(f))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{f} is {mode:o}");
    }
}

// ── helpers that edit a real archive ──────────────────────────────────────────

fn read_all(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read;
    let mut a = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    a.entries()
        .unwrap()
        .map(|e| {
            let mut e = e.unwrap();
            let p = e.path().unwrap().to_string_lossy().into_owned();
            let mut v = Vec::new();
            e.read_to_end(&mut v).unwrap();
            (p, v)
        })
        .collect()
}

fn build(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::default(),
    ));
    for (p, data) in entries {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        // `append_data` refuses `..` and absolute paths; write the raw name like a hostile tar would.
        let name = h.as_old_mut().name.as_mut();
        name.fill(0);
        name[..p.len()].copy_from_slice(p.as_bytes());
        h.set_cksum();
        b.append(&h, &data[..]).unwrap();
    }
    b.into_inner().unwrap().finish().unwrap()
}

fn rewrite_manifest(bytes: &[u8], f: impl FnOnce(&mut Manifest)) -> Vec<u8> {
    let mut entries = read_all(bytes);
    let mut m: Manifest = serde_json::from_slice(&entries[0].1).unwrap();
    f(&mut m);
    entries[0].1 = serde_json::to_vec(&m).unwrap();
    build(&entries)
}

fn with_extra_entry(bytes: &[u8], path: &str) -> Vec<u8> {
    let mut entries = read_all(bytes);
    entries.push((path.to_string(), b"x".to_vec()));
    build(&entries)
}

// #295: usage history older than the live file leaves in the archive as its rotated gzips and comes back:
// a backup keeps the totals, not only the newest part.
#[test]
fn rotated_usage_survives_an_export_and_import() {
    let t = tempfile::tempdir().unwrap();
    let mut src = CrewStore::new(t.path());
    src.usage_max = 2 * 1024;
    src.save_crewmate(&crewmate("aaa", "Aria")).unwrap();
    for d in 0..3u64 {
        for n in 0..60u64 {
            src.append_usage(
                "aaa",
                "claude",
                1_700_000_000 + d * 86_400 + n,
                &UsageRecord {
                    input_tokens: Some(n + 1),
                    ..Default::default()
                },
            )
            .unwrap();
        }
    }
    let rotated_names: Vec<String> = std::fs::read_dir(src.crewmate_dir("aaa"))
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("usage-"))
        .collect();
    assert!(!rotated_names.is_empty(), "fixture: usage rotated");
    let want = src.read_usage(Some("aaa"), 0);
    assert_eq!(want.len(), 180);

    let bytes = export_bytes(&src, &[], false);
    let names = entry_names(&bytes);
    for r in &rotated_names {
        assert!(
            names.contains(&format!("crew/aaa/{r}")),
            "{r} missing from {names:?}"
        );
    }

    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    assert_eq!(
        dst.read_usage(Some("aaa"), 0),
        want,
        "history and totals arrive whole"
    );
}

// #295: an import entry shaped like a rotated usage file but not named like one is refused, and a refused
// archive writes nothing.
#[test]
fn an_import_entry_with_a_bad_rotated_usage_name_is_refused() {
    let (_t, src) = populated();
    let good = export_bytes(&src, &[], false);
    for bad in [
        "crew/aaa/usage-evil.jsonl.gz",
        "crew/aaa/usage-2026-11-14.jsonl.gz.sh",
        "crew/aaa/usage-..-x.jsonl.gz",
        "crew/aaa/usage-2026-11-14/x.jsonl.gz",
        "crew/aaa/usage-.jsonl.gz",
    ] {
        let evil = with_extra_entry(&good, bad);
        let t2 = tempfile::tempdir().unwrap();
        let dst = CrewStore::new(t2.path());
        let e = archive::import(&dst, &evil[..], false).unwrap_err();
        assert!(matches!(e, ImportError::BadEntry(_)), "{bad}: {e}");
        assert!(dst.list_crewmates().is_empty(), "{bad}");
    }
}

// ── crew groups (#804): a group moves with its members ───────────────────────

/// `populated()` plus a third crewmate and two groups: Alpha (aaa, bbb; one repository) and Beta (ccc).
fn grouped() -> (tempfile::TempDir, CrewStore, Group, Group) {
    let (t, s) = populated();
    s.save_crewmate(&crewmate("ccc", "Cy")).unwrap();
    s.set_secret("ccc", "API_KEY", "hunter2").unwrap();
    let alpha = s
        .create_group("Alpha", &["https://github.com/acme/alpha".to_string()])
        .unwrap();
    let beta = s.create_group("Beta", &[]).unwrap();
    s.assign_group("aaa", Some(&alpha.id)).unwrap();
    s.assign_group("bbb", Some(&alpha.id)).unwrap();
    s.assign_group("ccc", Some(&beta.id)).unwrap();
    (t, s, alpha, beta)
}

fn export_groups(s: &CrewStore, ids: &[&str], groups: &[&str], secrets: bool) -> Vec<u8> {
    let strings = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let mut out = Vec::new();
    archive::export(s, &strings(ids), &strings(groups), secrets, &mut out).unwrap();
    out
}

fn members_of(s: &CrewStore, group: &str) -> Vec<String> {
    s.group_members().remove(group).unwrap_or_default()
}

// Acceptance (#804): a group exported from server A and imported on server B has the same members and the
// same group, and no secret unless the export asked for secrets.
#[test]
fn a_group_exported_from_one_server_arrives_on_another_with_its_members_and_no_secret() {
    let (_t, src, alpha, _beta) = grouped();
    let bytes = export_groups(&src, &[], &[&alpha.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());

    let m = archive::read_manifest(&bytes[..]).unwrap();
    assert_eq!(m.format, FORMAT_GROUPS);
    assert_eq!(
        m.groups,
        [archive::ManifestGroup {
            id: alpha.id.clone(),
            name: "Alpha".into()
        }]
    );
    let report = archive::import(&dst, &bytes[..], false).unwrap();

    assert_eq!(report.groups.len(), 1);
    assert_eq!(report.groups[0].new_id, alpha.id);
    assert_eq!(dst.load_group(&alpha.id).unwrap(), alpha, "the same group");
    assert_eq!(members_of(&dst, &alpha.id), ["aaa", "bbb"]);
    assert_eq!(dst.group_of("aaa").as_deref(), Some(alpha.id.as_str()));
    let ids: Vec<_> = dst.list_crewmates().into_iter().map(|c| c.id).collect();
    assert!(
        !ids.contains(&"ccc".to_string()),
        "a member of another group stays behind"
    );
    // No secret anywhere in what travelled: not as a file, not in any entry's bytes.
    for (path, data) in read_all(&bytes) {
        let text = String::from_utf8_lossy(&data);
        assert!(!path.ends_with("secrets.json"), "{path}");
        assert!(
            !text.contains("hunter2") && !text.contains("s3cret-hook"),
            "{path}"
        );
    }
    assert!(dst.secret_env("aaa").is_empty());

    // Asked for: the member's own secrets come along, still no key in the group file.
    let with = export_groups(&src, &[], &[&alpha.id], true);
    let secrets: Vec<_> = read_all(&with)
        .into_iter()
        .filter(|(p, _)| p.ends_with("secrets.json"))
        .collect();
    assert_eq!(secrets.len(), 2);
    let group_file = read_all(&with)
        .into_iter()
        .find(|(p, _)| p.starts_with("groups/"))
        .unwrap();
    assert!(!String::from_utf8_lossy(&group_file.1).contains("hunter2"));
}

#[test]
fn a_whole_server_export_carries_every_group_and_a_selection_of_crewmates_carries_none() {
    let (_t, src, alpha, beta) = grouped();
    let all = entry_names(&export_groups(&src, &[], &[], false));
    for want in [
        format!("groups/{}.json", alpha.id),
        format!("groups/{}.json", beta.id),
        "crew/aaa/group.json".to_string(),
        "crew/ccc/group.json".to_string(),
    ] {
        assert!(all.contains(&want), "{want} in {all:?}");
    }

    let picked = export_groups(&src, &["aaa"], &[], false);
    let names = entry_names(&picked);
    assert!(
        !names
            .iter()
            .any(|n| n.starts_with("groups/") || n.ends_with("group.json")),
        "{names:?}"
    );
    let m = archive::read_manifest(&picked[..]).unwrap();
    assert_eq!(
        m.format, FORMAT_VERSION,
        "no group inside: every atlas that reads archives reads it"
    );
    assert!(m.groups.is_empty());
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &picked[..], false).unwrap();
    assert_eq!(dst.group_of("aaa"), None, "it lands in the default group");
    assert!(dst.list_groups().is_empty());
}

#[test]
fn a_group_and_a_crewmate_outside_it_travel_together_and_the_outsider_stays_in_the_default_group() {
    let (_t, src, alpha, _beta) = grouped();
    let bytes = export_groups(&src, &["ccc"], &[&alpha.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    assert_eq!(members_of(&dst, &alpha.id), ["aaa", "bbb"]);
    assert_eq!(dst.group_of("ccc"), None);
    assert!(dst.load_crewmate("ccc").is_ok());
}

#[test]
fn an_empty_group_exports_and_imports_and_an_unknown_group_is_an_error() {
    let (_t, src, _alpha, _beta) = grouped();
    let empty = src.create_group("Empty", &[]).unwrap();
    let bytes = export_groups(&src, &[], &[&empty.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    let report = archive::import(&dst, &bytes[..], false).unwrap();
    assert!(report.imported.is_empty());
    assert_eq!(dst.load_group(&empty.id).unwrap().name, "Empty");

    let mut out = Vec::new();
    let e = archive::export(&src, &[], &["nope".to_string()], false, &mut out).unwrap_err();
    assert!(e.to_string().contains("nope"), "{e}");
}

// The same `rename` rule as crewmates: a group id or name that is taken refuses the import, with nothing written.
#[test]
fn a_group_that_is_already_there_refuses_the_import_and_rename_gives_it_a_new_id_and_name() {
    let (_t, src, alpha, _beta) = grouped();
    let bytes = export_groups(&src, &[], &[&alpha.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();

    // Crewmates collide too: it is `--rename` that moves everything to new ids.
    let again = archive::import(&dst, &bytes[..], true).unwrap();

    assert_eq!(again.groups.len(), 1);
    let (old, new) = (&again.groups[0].old_id, &again.groups[0].new_id);
    assert_eq!(old, &alpha.id);
    assert_ne!(new, &alpha.id);
    assert_eq!(again.groups[0].name, "Alpha (2)");
    assert_eq!(dst.load_group(new).unwrap().name, "Alpha (2)");
    assert_eq!(dst.load_group(new).unwrap().projects, alpha.projects);
    assert_eq!(
        members_of(&dst, &alpha.id),
        ["aaa", "bbb"],
        "the first copy is untouched"
    );
    let renamed: Vec<_> = again.imported.iter().map(|i| i.new_id.clone()).collect();
    assert_eq!(renamed.len(), 2);
    assert_eq!(members_of(&dst, new), {
        let mut r = renamed.clone();
        r.sort();
        r
    });
}

#[test]
fn a_group_whose_name_is_taken_by_another_group_is_refused_without_rename_and_nothing_is_written() {
    let (_t, src, alpha, _beta) = grouped();
    let bytes = export_groups(&src, &[], &[&alpha.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    let other = dst.create_group("ALPHA", &[]).unwrap();

    let e = archive::import(&dst, &bytes[..], false).unwrap_err();

    assert!(
        matches!(&e, ImportError::GroupCollision(n) if n == &["Alpha"]),
        "{e}"
    );
    assert!(e.to_string().contains("--rename"), "{e}");
    assert!(
        dst.list_crewmates().is_empty(),
        "no crewmate was written either"
    );
    assert_eq!(dst.list_groups(), std::slice::from_ref(&other));

    let report = archive::import(&dst, &bytes[..], true).unwrap();
    assert_eq!(report.groups[0].name, "Alpha (2)");
    assert_eq!(
        report.groups[0].new_id, alpha.id,
        "its id was free: it stays"
    );
    assert_eq!(dst.list_groups().len(), 2);
    assert_eq!(members_of(&dst, &other.id), Vec::<String>::new());
}

// What an archive may not do: a group the manifest does not list, one in a format that has none, a bad
// name, a membership that is not JSON. Each refuses the whole import before a byte is written.
#[test]
fn a_hostile_or_corrupt_group_in_an_archive_refuses_the_whole_import() {
    let (_t, src, alpha, _beta) = grouped();
    let good = export_groups(&src, &[], &[&alpha.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    let nothing_written = |why: &str| {
        assert!(dst.list_crewmates().is_empty(), "{why}");
        assert!(dst.list_groups().is_empty(), "{why}");
        assert!(!t2.path().join("groups").exists(), "{why}");
    };

    let extra = with_extra_entry(&good, "groups/other.json");
    let e = archive::import(&dst, &extra[..], false).unwrap_err();
    assert!(matches!(e, ImportError::BadEntry(_)), "{e}");
    nothing_written("a group the manifest does not list");

    let v1 = rewrite_manifest(&good, |m| m.format = FORMAT_VERSION);
    let e = archive::import(&dst, &v1[..], false).unwrap_err();
    assert!(matches!(e, ImportError::BadEntry(_)), "{e}");
    nothing_written("groups in format 1");

    for bad in [
        "groups/../x.json",
        "groups/a/b.json",
        "groups/x.txt",
        "groups/.json",
        "groups/ü.json",
    ] {
        let evil = with_extra_entry(&good, bad);
        let e = archive::import(&dst, &evil[..], false).unwrap_err();
        assert!(matches!(e, ImportError::BadEntry(_)), "{bad}: {e}");
        nothing_written(bad);
    }

    let mut entries = read_all(&good);
    for (path, data) in &mut entries {
        if path.starts_with("groups/") {
            let mut g: serde_json::Value = serde_json::from_slice(data).unwrap();
            g["name"] = "x".repeat(41).into();
            *data = serde_json::to_vec(&g).unwrap();
        }
    }
    let e = archive::import(&dst, &build(&entries)[..], false).unwrap_err();
    assert!(matches!(e, ImportError::BadEntry(_)), "{e}");
    nothing_written("a name over the limit");

    let mut entries = read_all(&good);
    for (path, data) in &mut entries {
        if path == "crew/aaa/group.json" {
            *data = b"{not json".to_vec();
        }
    }
    let e = archive::import(&dst, &build(&entries)[..], false).unwrap_err();
    assert!(matches!(e, ImportError::Unreadable(_)), "{e}");
    nothing_written("a membership that is not JSON");

    let mut entries = read_all(&good);
    for (path, data) in &mut entries {
        if path.starts_with("groups/") {
            let mut g: serde_json::Value = serde_json::from_slice(data).unwrap();
            g["projects"] = serde_json::json!(["http://not-https.example/x"]);
            *data = serde_json::to_vec(&g).unwrap();
        }
    }
    let e = archive::import(&dst, &build(&entries)[..], false).unwrap_err();
    assert!(matches!(e, ImportError::BadEntry(_)), "{e}");
    nothing_written("a repository that is not an https URL");
}

#[test]
fn a_membership_that_names_a_group_the_archive_does_not_carry_is_the_default_group() {
    let (_t, src, alpha, _beta) = grouped();
    let good = export_groups(&src, &[], &[&alpha.id], false);
    let mut entries = read_all(&good);
    for (path, data) in &mut entries {
        if path == "crew/aaa/group.json" {
            *data = br#"{"group":"somewhere-else"}"#.to_vec();
        }
    }
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &build(&entries)[..], false).unwrap();
    assert_eq!(dst.group_of("aaa"), None);
    assert_eq!(dst.group_of("bbb").as_deref(), Some(alpha.id.as_str()));
    assert!(!t2.path().join("crew/aaa/group.json").exists());
}

// The membership file is the one the store reads, written 0600 like the rest, and the group file keeps the
// keys a later item adds.
#[test]
fn an_imported_group_keeps_keys_it_does_not_know_and_its_files_are_private() {
    let (_t, src, alpha, _beta) = grouped();
    let path = src.groups_dir().join(format!("{}.json", alpha.id));
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["from_the_future"] = serde_json::json!({"x": 1});
    // Limits are sized to the server that holds the group: the archive's are not carried over (#807).
    v["max_agents"] = 2.into();
    v["agent_memory_max"] = (2u64 << 30).into();
    std::fs::write(&path, serde_json::to_vec(&v).unwrap()).unwrap();
    let bytes = export_groups(&src, &[], &[&alpha.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    let imported = dst.load_group(&alpha.id).unwrap();
    assert_eq!(
        imported.extra["from_the_future"],
        serde_json::json!({"x": 1})
    );
    assert_eq!(imported.max_agents, None);
    assert_eq!(imported.agent_memory_max, None);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for rel in [
            format!("groups/{}.json", alpha.id),
            "crew/aaa/group.json".to_string(),
        ] {
            let mode = std::fs::metadata(t2.path().join(&rel))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "{rel}");
        }
    }
}

#[test]
fn is_exported_lets_the_membership_file_in() {
    assert!(is_exported("group.json", false));
}

// ── organization (#698): teams, charters and edges move with their group ─────

/// `grouped()` with a team in Alpha, `bbb` in it reporting to `aaa`, a charter on `aaa`, and a policy file for the team.
fn organized() -> (tempfile::TempDir, CrewStore, Group, String) {
    let (t, s, alpha, _beta) = grouped();
    let team = s
        .create_team(&alpha.id, "Builders", Some("Build."))
        .unwrap();
    s.set_org(
        "aaa",
        OrgChange {
            charter: Some(Some(super::org::Charter {
                mission: Some("Lead.".into()),
                owns: vec!["apps/**".into()],
                ..Default::default()
            })),
            ..Default::default()
        },
    )
    .unwrap();
    s.set_org(
        "bbb",
        OrgChange {
            team: Some(Some(team.id.clone())),
            reports_to: Some(Some("aaa".into())),
            ..Default::default()
        },
    )
    .unwrap();
    let policy = t.path().join("crew/policy/teams");
    std::fs::create_dir_all(&policy).unwrap();
    std::fs::write(
        policy.join(format!("{}.json", team.id)),
        r#"{"version":1,"rules":[]}"#,
    )
    .unwrap();
    (t, s, alpha, team.id)
}

#[test]
fn a_group_with_teams_charters_and_edges_arrives_whole_and_without_the_team_policy() {
    let (_t, src, alpha, team) = organized();
    let bytes = export_groups(&src, &[], &[&alpha.id], false);
    assert_eq!(
        archive::read_manifest(&bytes[..]).unwrap().format,
        FORMAT_ORG
    );
    let names = entry_names(&bytes);
    for want in [
        format!("groups/{}/teams/{team}.json", alpha.id),
        "crew/aaa/org.json".to_string(),
        "crew/bbb/org.json".to_string(),
    ] {
        assert!(names.contains(&want), "{want} in {names:?}");
    }
    assert!(
        !names.iter().any(|n| n.contains("policy")),
        "a team's policy is the new server's owner's to set: {names:?}"
    );

    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    let report = archive::import(&dst, &bytes[..], false).unwrap();
    assert_eq!(report.teams.len(), 1);
    assert!(
        report.teams[0].had_policy,
        "the team had a policy file where it was exported: the import says its members arrive without it"
    );
    assert_eq!(dst.team_of("bbb").as_deref(), Some(team.as_str()));
    assert_eq!(dst.org_of("bbb"), src.org_of("bbb"));
    assert_eq!(dst.org_of("aaa"), src.org_of("aaa"));
    assert_eq!(dst.org_of("bbb").reports_to.as_deref(), Some("aaa"));
    assert_eq!(dst.list_teams(&alpha.id), src.list_teams(&alpha.id));
    assert!(!t2.path().join("crew/policy").exists());
}

// A team with no policy file says so too: only the teams that had rules are reported as having lost them.
#[test]
fn a_team_that_had_no_policy_is_not_reported_as_having_lost_one() {
    let (t, src, alpha, team) = organized();
    std::fs::remove_file(t.path().join(format!("crew/policy/teams/{team}.json"))).unwrap();
    let bytes = export_groups(&src, &[], &[&alpha.id], false);
    let t2 = tempfile::tempdir().unwrap();
    let report = archive::import(&CrewStore::new(t2.path()), &bytes[..], false).unwrap();
    assert_eq!(report.teams.len(), 1);
    assert!(!report.teams[0].had_policy);
}

// Keys an archive carries that this version does not know are not stored: an archive is no way to write what a later hostd
// will read as its own.
#[test]
fn unknown_keys_of_an_archive_are_not_stored() {
    let org = super::org::OrgFile::from_archive(
        br#"{"team":"t","charter":{"mission":"m","capabilities":["root"]},"lead":"x"}"#,
    )
    .unwrap();
    let again = serde_json::to_value(&org).unwrap();
    assert_eq!(
        again,
        serde_json::json!({"team": "t", "charter": {"mission": "m"}})
    );
    let team = super::org::Team::from_archive(
        br#"{"id":"t","name":"Builders","created_at":1,"lead":"c1"}"#,
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&team).unwrap(),
        serde_json::json!({"id": "t", "name": "Builders", "created_at": 1})
    );
}

// With `--rename` every id changes: the crewmates, the group and the team. Edges and the team follow, so the graph is the
// same graph under other names.
#[test]
fn rename_remaps_teams_and_edges_and_the_graph_is_the_same() {
    let (_t, src, alpha, team) = organized();
    let bytes = export_groups(&src, &[], &[&alpha.id], false);
    // The target already has those ids (the same archive imported before).
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    let report = archive::import(&dst, &bytes[..], true).unwrap();

    let new = |old: &str| {
        report
            .imported
            .iter()
            .find(|i| i.old_id == old)
            .unwrap()
            .new_id
            .clone()
    };
    let (a2, b2) = (new("aaa"), new("bbb"));
    assert_ne!(a2, "aaa");
    let team2 = report.teams[0].new_id.clone();
    assert_ne!(team2, team);
    assert_eq!(dst.team_of(&b2), Some(team2.clone()));
    assert_eq!(dst.org_of(&b2).reports_to, Some(a2.clone()));
    assert_eq!(dst.manager_chain(&b2), std::slice::from_ref(&a2));
    assert_eq!(
        dst.org_of(&a2).charter,
        src.org_of("aaa").charter,
        "the charter moves as it was"
    );
    // The first copy is not touched by the second.
    assert_eq!(dst.org_of("bbb").reports_to.as_deref(), Some("aaa"));
    assert_eq!(dst.team_of("bbb").as_deref(), Some(team.as_str()));
}

// A manager the archive does not carry names nothing on the new server: the edge is dropped, the charter stays.
#[test]
fn an_edge_to_a_crewmate_outside_the_archive_is_dropped_on_import() {
    let (_t, src, alpha, _team) = organized();
    let bytes = export_groups(&src, &["bbb"], &[], false);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    archive::import(&dst, &bytes[..], false).unwrap();
    assert!(
        dst.org_of("bbb").is_empty(),
        "no team (its group stayed), no manager"
    );
    let _ = alpha;
}

// Nothing in the archive means the older formats: an archive with no team or org file is still format 1 or 2 and imports
// on an older atlas; one with any is refused by it ("update atlas") instead of losing them.
#[test]
fn only_an_archive_with_an_organization_is_format_3_and_format_3_needs_the_files_it_says() {
    let (_t, src, alpha, _beta) = grouped();
    let plain = export_groups(&src, &[], &[&alpha.id], false);
    assert_eq!(
        archive::read_manifest(&plain[..]).unwrap().format,
        FORMAT_GROUPS
    );
    let (_t, src) = populated();
    assert_eq!(
        archive::read_manifest(&export_bytes(&src, &[], false)[..])
            .unwrap()
            .format,
        FORMAT_VERSION
    );
    // A team in a format 2 archive is not one an exporter wrote.
    let (_t, org, alpha, team) = organized();
    let bytes = export_groups(&org, &[], &[&alpha.id], false);
    let lying = rewrite_manifest(&bytes, |m| m.format = FORMAT_GROUPS);
    let t2 = tempfile::tempdir().unwrap();
    let dst = CrewStore::new(t2.path());
    assert!(matches!(
        archive::import(&dst, &lying[..], false),
        Err(ImportError::BadEntry(_))
    ));
    assert!(dst.list_crewmates().is_empty(), "nothing was written");
    // An unreadable team file refuses the whole import before a byte is written.
    let mut entries = read_all(&bytes);
    for (p, data) in &mut entries {
        if p.ends_with(&format!("teams/{team}.json")) {
            *data = b"{ nope".to_vec();
        }
    }
    let broken = build(&entries);
    assert!(matches!(
        archive::import(&dst, &broken[..], false),
        Err(ImportError::Unreadable(_))
    ));
    assert!(dst.list_crewmates().is_empty() && dst.list_groups().is_empty());
}
