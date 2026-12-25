use super::*;
use crate::machine::why::{self, Sample};
use PressureLevel::{Critical, Ok as Calm, Warn};

const T: u64 = 1_800_000_000_000;

/// Feeds one sample every 10 s, as the recorder's beat does, and returns `(second, change)` for each change.
fn run(episode: &mut Episode, levels: &[(u64, PressureLevel)]) -> Vec<(u64, Change)> {
    let mut at = 0;
    let mut changes = Vec::new();
    for &(secs, level) in levels {
        for _ in 0..secs / 10 {
            if let Some(c) = episode.observe(T + at * 1000, Some(level)) {
                changes.push((at, c));
            }
            at += 10;
        }
    }
    changes
}

#[test]
fn an_episode_with_ups_and_downs_starts_once_and_ends_once() {
    let changes = run(
        &mut Episode::default(),
        &[
            (50, Warn),
            (10, Calm), // the first stretch was too short
            (70, Warn),
            (100, Calm), // not two calm minutes yet
            (10, Critical),
            (110, Calm),
            (10, Warn),
            (200, Calm),
        ],
    );
    assert_eq!(changes, [(120, Change::Started), (480, Change::Over)]);
}

#[test]
fn critical_starts_at_once_and_an_unreadable_level_counts_for_neither_side() {
    let mut e = Episode::default();
    assert_eq!(e.observe(T, Some(Critical)), Some(Change::Started));
    assert_eq!(e.observe(T + 10_000, Some(Calm)), None);
    for i in 2..20 {
        assert_eq!(e.observe(T + i * 10_000, None), None);
    }
    // The calm minutes start again after the unknown ones.
    assert_eq!(e.observe(T + 200_000, Some(Calm)), None);
}

#[test]
fn time_the_computer_slept_is_neither_pressure_nor_calm() {
    let mut e = Episode::default();
    assert_eq!(e.observe(T, Some(Warn)), None);
    assert_eq!(e.observe(T + 3_600_000, Some(Warn)), None);
    let mut e = Episode::resumed();
    assert_eq!(e.observe(T, Some(Calm)), None);
    assert_eq!(e.observe(T + 3_600_000, Some(Calm)), None);
    assert!(e.on());
}

// The notification names what `atlas machine why` names first for the same processes.
#[test]
fn the_cause_is_the_first_group_of_why_for_the_same_snapshot() {
    let process = |pid, name: &str, mem| Sample {
        pid,
        name: name.into(),
        command: name.into(),
        mem,
        ..Sample::default()
    };
    let samples = [process(10, "small", 1 << 20), process(20, "huge", 8 << 30)];
    let (_, groups) = why::groups(&samples, &[], &[], &[]);
    let shown = why::fold(groups.clone(), 20);
    let cause = Cause::of(&groups).unwrap();
    assert_eq!(cause.name, shown[0].name);
    assert_eq!(cause.name, "huge");
    assert_eq!((cause.mem, cause.session), (shown[0].mem, None));
    assert_eq!(Cause::of(&[]), None);
}

// Regenerate with `UPDATE_FIXTURES=1`: the desktop's tests read these lines.
#[test]
fn the_event_lines_are_what_the_desktop_reads() {
    let cause = Cause {
        name: "omp".into(),
        project: Some("shop".into()),
        session: Some("s1".into()),
        mem: 3 << 30,
    };
    let lines = [Event::Started { cause: Some(cause) }, Event::Over]
        .map(|e| serde_json::from_str::<serde_json::Value>(&e.line()).unwrap());
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/desktop/src/lib/__fixtures__/machine_pressure.json"
    );
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        // Tab-indented, as `bun fmt --check src` wants the committed file.
        let mut buf = Vec::new();
        let tabs = serde_json::ser::PrettyFormatter::with_indent(b"\t");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, tabs);
        serde::Serialize::serialize(&lines, &mut ser).unwrap();
        std::fs::write(path, String::from_utf8(buf).unwrap() + "\n").unwrap();
    }
    // As values: the order of the keys depends on which crates are built together (serde_json's `preserve_order`).
    let committed: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(committed, lines, "stale fixture: UPDATE_FIXTURES=1");
}

#[test]
fn the_current_episode_is_read_until_its_daemon_stops_writing_it() {
    let d = tempfile::tempdir().unwrap();
    assert_eq!(Current::read(d.path(), T), None);
    let current = Current {
        since: T,
        beat: T,
        cause: None,
    };
    current.write(d.path()).unwrap();
    assert_eq!(Current::read(d.path(), T + STALE_MS), Some(current));
    assert_eq!(Current::read(d.path(), T + STALE_MS + 1), None);
    Current::clear(d.path()).unwrap();
    Current::clear(d.path()).unwrap();
    assert_eq!(Current::read(d.path(), T), None);
}
