//! The run record (`Task::run`, #684) in the real task log: it is written and read back, a task without one is
//! written exactly as before, and the runner's copy of a task never takes back what a hook route recorded on it.

use super::run::{Budget, RunParent};
use super::*;

fn store() -> (tempfile::TempDir, CrewStore) {
    let t = tempfile::tempdir().unwrap();
    let s = CrewStore::new(t.path());
    (t, s)
}

fn full_run() -> Run {
    Run {
        parent: Some(RunParent {
            crewmate: "reviewer".into(),
            task: "t-parent".into(),
        }),
        depth: 2,
        taint: Some(Taint::no_auto("github")),
        waiting_on: Some(WaitingOn::approval("a1b2c3")),
        budget: Some(Budget {
            tokens: Some(50_000),
            wall_minutes: Some(30),
            usd: Some(1.5),
        }),
        inherited: None,
        account: Some(crate::crew::store::TaskAccount {
            id: "acc-1".into(),
            label: "Work Claude".into(),
        }),
    }
}

fn as_a_fresh_process(base: &Path) {
    if let Some(logs) = tasklog::LOGS.lock().as_mut() {
        logs.retain(|path, _| !path.starts_with(base));
    }
}

#[test]
fn a_run_record_is_read_back_equal_after_a_restart() {
    let (t, s) = store();
    let mut a = Task::new("test", "a");
    a.run = full_run();
    let plain = Task::new("test", "b");
    s.append_task("c", &a).unwrap();
    s.append_task("c", &plain).unwrap();
    as_a_fresh_process(t.path());

    let got = CrewStore::new(t.path());
    assert_eq!(got.task("c", &a.id).unwrap().run, full_run());
    assert!(got.task("c", &plain.id).unwrap().run.is_empty());
}

// A log an older hostd wrote has no `run`: reading and rewriting a task of it writes the same bytes, so a rollback
// finds the log as it left it. The line is what hostd wrote before `run` existed (key order of the serializer).
#[test]
fn a_task_without_a_run_record_is_written_byte_for_byte_as_before() {
    let (_t, s) = store();
    let old = r#"{"id":"t1","ts":1700000000,"source":"test","prompt":"p","state":"queued","summarized":false,"spoken":""}"#;
    std::fs::create_dir_all(s.crewmate_dir("c")).unwrap();
    std::fs::write(s.tasks_path("c"), format!("{old}\n")).unwrap();

    s.update_task("c", "t1", |t| {
        t.title = Some("T".into());
        Ok(())
    })
    .unwrap();
    s.update_task("c", "t1", |t| {
        t.title = None;
        Ok(())
    })
    .unwrap();

    let log = std::fs::read_to_string(s.tasks_path("c")).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 3, "{log}");
    assert_eq!(lines[2], old, "rewritten differently: {log}");
    assert!(!log.contains("\"run\""), "{log}");
}

// What a hook route records (the open question or held approval) is on the stored task; the runner's copy, made
// before it, says nothing of it. Its next write keeps it while the task lives and drops it when the task ends: a
// finished task waits on nothing (a cancel ends the task while its prompt is still held).
#[test]
fn the_runners_copy_keeps_what_the_task_waits_on_until_it_ends() {
    let (_t, s) = store();
    let mut copy = Task::new("test", "p");
    copy.state = TaskState::Running;
    s.append_runner_state("c", &copy).unwrap();
    s.update_task("c", &copy.id, |t| {
        t.run.waiting_on = Some(WaitingOn::input("q1"));
        Ok(())
    })
    .unwrap();

    copy.title = Some("working".into());
    s.append_runner_state("c", &copy).unwrap();
    assert_eq!(
        s.task("c", &copy.id).unwrap().run.waiting_on,
        Some(WaitingOn::input("q1"))
    );

    copy.state = TaskState::Cancelled;
    s.append_runner_state("c", &copy).unwrap();
    assert_eq!(s.task("c", &copy.id).unwrap().run.waiting_on, None);
}

// The rest of the record is the creator's: the runner's copy (made from the same task) does not lose a taint or a
// parent by being written.
#[test]
fn the_runners_copy_writes_the_lineage_it_was_made_with() {
    let (_t, s) = store();
    let mut copy = Task::new("test", "p");
    copy.run = Run {
        waiting_on: None,
        ..full_run()
    };
    s.append_task("c", &copy).unwrap();
    copy.state = TaskState::Running;
    s.append_runner_state("c", &copy).unwrap();
    assert_eq!(s.task("c", &copy.id).unwrap().run, copy.run);
}

#[test]
fn a_derived_record_is_one_level_deeper_with_the_same_taint_and_nothing_else_of_the_parent() {
    let mut parent = Task::new("trigger", "p");
    parent.run = full_run();
    let child = Run::derived_from("reviewer", &parent);
    assert_eq!(child.depth, 3);
    assert_eq!(child.taint, Some(Taint::no_auto("github")));
    assert_eq!(
        child.parent,
        Some(RunParent {
            crewmate: "reviewer".into(),
            task: parent.id.clone()
        })
    );
    assert_eq!((child.waiting_on, child.budget), (None, None));

    // A task stored before the record existed is tainted by its `no_auto` mark.
    let mut old = Task::new("trigger", "p");
    old.no_auto = true;
    assert!(Run::derived_from("x", &old).taint.is_some());
    assert_eq!(Run::derived_from("x", &Task::new("t", "p")).taint, None);
}
