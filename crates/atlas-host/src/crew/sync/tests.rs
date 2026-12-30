//! The revision log and what reads the keys of a push (`crew::sync`); `crew_sync` through a real hostd is in
//! `crew::tests::stream_sync`.

use super::*;
use crate::crew::events;

fn task(c: &str, t: &str) -> Key {
    Key::Task(c.into(), t.into())
}

#[test]
fn an_object_that_changed_again_has_one_entry_at_its_newest_number() {
    let log = SyncLog::new(100);
    let a = log.note([task("c", "t1")]);
    let b = log.note([task("c", "t2")]);
    let c = log.note([task("c", "t1")]);
    assert!(a < b && b < c);
    let (page, more) = log.after(0, 10);
    assert_eq!(page, vec![(b, task("c", "t2")), (c, task("c", "t1"))]);
    assert!(!more);
}

#[test]
fn a_cursor_older_than_what_the_ring_kept_is_a_snapshot_and_the_edge_is_not() {
    let log = SyncLog::new(3);
    for i in 0..5 {
        log.note([Key::Task("c".into(), format!("t{i}"))]);
    }
    // 5 changes, 3 kept: the oldest two were dropped, the newest dropped one is number 2.
    let epoch = log.epoch.clone();
    assert_eq!(log.parse(Some(&format!("{epoch}.1"))), Err("floor"));
    assert_eq!(log.parse(Some(&format!("{epoch}.2"))), Ok(2));
    assert_eq!(log.parse(Some(&format!("{epoch}.5"))), Ok(5));
    // Ahead of the log: not from this run of it.
    assert_eq!(log.parse(Some(&format!("{epoch}.6"))), Err("epoch"));
    assert_eq!(log.parse(Some("deadbeef.2")), Err("epoch"));
    assert_eq!(log.parse(Some("garbage")), Err("first"));
    assert_eq!(log.parse(None), Err("first"));
}

#[test]
fn after_forget_no_older_cursor_is_good_and_dropping_old_entries_does_not_bring_one_back() {
    let log = SyncLog::new(2);
    log.note([Key::Crew, Key::Group("a".into())]);
    let old = log.cursor();
    log.forget();
    assert_eq!(log.parse(Some(&old)), Err("floor"));
    let now = log.cursor();
    log.note([Key::Group("b".into())]);
    assert!(log.parse(Some(&now)).is_ok());
    assert_eq!(log.parse(Some(&old)), Err("floor"));
}

#[test]
fn every_restart_is_another_epoch() {
    let (a, b) = (SyncLog::new(10), SyncLog::new(10));
    assert_ne!(a.epoch, b.epoch);
    a.note([Key::Crew]);
    assert_eq!(b.parse(Some(&a.cursor())), Err("epoch"));
}

#[test]
fn a_page_is_the_oldest_changes_and_says_there_are_more() {
    let log = SyncLog::new(100);
    for i in 0..5 {
        log.note([Key::Crewmate(format!("c{i}"))]);
    }
    let (page, more) = log.after(1, 2);
    assert_eq!(
        page.iter().map(|(r, _)| *r).collect::<Vec<_>>(),
        [2, 3],
        "after the cursor, oldest first"
    );
    assert!(more);
    assert!(!log.after(3, 2).1);
}

/// What the keys of a push are read from is what the builders write: a rename of a key would otherwise silently stop
/// numbering a kind of change.
#[test]
fn the_keys_of_a_push_are_read_from_what_the_builders_write() {
    let t = crate::crew::Task::new("t", "p");
    assert_eq!(
        keys_of(&events::task("c1", Some(&t))),
        [
            Key::Task("c1".into(), t.id.clone()),
            Key::Crewmate("c1".into())
        ]
    );
    assert_eq!(
        keys_of(&events::task("c1", None)),
        [Key::Tasks("c1".into()), Key::Crewmate("c1".into())]
    );
    assert_eq!(
        keys_of(&events::crewmate_updated("c1")),
        [Key::Crewmate("c1".into())]
    );
    assert_eq!(
        keys_of(&events::group_changed("g1")),
        [Key::Group("g1".into())]
    );
    assert_eq!(keys_of(&events::crew_paused(true)), [Key::Crew]);
    assert_eq!(
        keys_of(&events::approval_unanswered("c1", "t1", "Bash")),
        [Key::Crewmate("c1".into())]
    );
    // A held call is part of the crewmate's row.
    for ev in ["agent_approval", "agent_approval_done"] {
        let line = serde_json::json!({"ev": ev, "pane_key": "crew:c1:t1", "req": "r"}).to_string();
        assert_eq!(keys_of(&line), [Key::Crewmate("c1".into())], "{ev}");
    }
    // A terminal's prompt is no crewmate's.
    let plain = serde_json::json!({"ev": "agent_approval", "pane_key": "pty-3"}).to_string();
    assert!(keys_of(&plain).is_empty());
    // Pushes that are no change of a listed object.
    assert!(keys_of(&events::attention(2)).is_empty());
    assert!(keys_of(r#"{"ev":"pty_output","pty":"p","data":"x"}"#).is_empty());
    // A prompt that quotes the pattern is escaped in the JSON, so it never matches.
    let quoting = crate::crew::Task::new("t", r#"{"ev":"crew_paused"}"#);
    let line = serde_json::json!({"ev": "agent_status", "note": quoting.prompt}).to_string();
    assert!(keys_of(&line).is_empty());
}

#[test]
fn a_number_is_added_to_a_push_without_changing_what_else_it_says() {
    let t = crate::crew::Task::new("t", "p");
    for line in [
        events::task("c1", Some(&t)),
        events::crew_paused(false),
        "{}".to_string(),
    ] {
        let numbered = with_rev(&line, 41);
        let mut want: Value = serde_json::from_str(&line).unwrap();
        want["rev"] = json!(41);
        assert_eq!(serde_json::from_str::<Value>(&numbered).unwrap(), want);
    }
}

#[test]
fn the_slim_push_keeps_what_a_notification_needs_and_the_number() {
    let mut t = crate::crew::Task::new("t", "a very long prompt ".repeat(50).as_str());
    t.state = crate::crew::store::TaskState::Failed;
    t.error = Some("boom".into());
    t.steps = (0..30)
        .map(|i| crate::crew::store::Step {
            ts: 1,
            text: format!("Bash step {i}"),
            group: None,
        })
        .collect();
    let slim: Value = serde_json::from_str(&events::task_slim("c1", &t, 7)).unwrap();
    assert_eq!(slim["rev"], 7);
    assert_eq!(slim["slim"], true);
    assert_eq!(slim["task"]["id"], t.id);
    assert_eq!(slim["task"]["state"], "failed");
    assert_eq!(slim["task"]["error"], "boom");
    assert!(slim["task"].get("prompt").is_none() && slim["task"].get("steps").is_none());
    assert!(
        events::task_slim("c1", &t, 7).len() * 10 < events::task("c1", Some(&t)).len(),
        "the point of it"
    );
}
