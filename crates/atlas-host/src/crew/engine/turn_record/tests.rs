//! What a restart signals, and what it must not: a record left by a killed hostd can name a number that is another
//! program's by now.

use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::*;

const MATE: &str = "mate";

struct Rig {
    tmp: tempfile::TempDir,
    store: CrewStore,
    started: Vec<u32>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        for &pid in &self.started {
            atlas_core::sys::signal_pid(pid, atlas_core::sys::SIGKILL);
        }
    }
}

fn alive(pid: u32) -> bool {
    atlas_core::sys::pid_alive(pid)
}

/// Whether `pid` is gone within a second: a signalled process takes a moment to be reaped.
fn gone(pid: u32) -> bool {
    let until = Instant::now() + Duration::from_secs(1);
    while alive(pid) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    !alive(pid)
}

impl Rig {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let store = CrewStore::new(&tmp.path().join("store"));
        for d in ["tree", "elsewhere"] {
            std::fs::create_dir_all(tmp.path().join(d)).unwrap();
        }
        Self {
            tmp,
            store,
            started: vec![],
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().canonicalize().unwrap().join(name)
    }

    fn records(&self) -> PathBuf {
        let d = dir(&self.store, MATE);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn note(&self, name: &str, boot: &str, start: u64, tree: &Path) {
        let body = format!("{boot}\n{start}\n{}", tree.display());
        std::fs::write(self.records().join(name), body).unwrap();
    }

    /// A group whose leader has ended and whose one member goes on in `cwd`: `(leader, member)`.
    fn orphans(&mut self, cwd: &str) -> (u32, u32) {
        let child = Command::new("sh")
            .args(["-c", "sleep 30 >/dev/null 2>&1 & echo $!"])
            .current_dir(self.path(cwd))
            .process_group(0)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let leader = child.id();
        let out = child.wait_with_output().unwrap();
        let member = String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        self.started.push(member);
        (leader, member)
    }

    /// A process that leads its own group and runs on, in `cwd`.
    fn leader(&mut self, cwd: &str) -> u32 {
        let child = Command::new("sleep")
            .arg("30")
            .current_dir(self.path(cwd))
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = child.id();
        // Reaped as soon as it ends, so that `alive` tells the truth.
        std::thread::spawn(move || {
            let mut child = child;
            let _ = child.wait();
        });
        self.started.push(pid);
        pid
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

#[test]
fn a_group_whose_leader_left_is_not_signalled_when_it_is_somebody_elses() {
    let mut rig = Rig::new();
    let (leader, stranger) = rig.orphans("elsewhere");
    rig.note(
        &format!("t1.{leader}"),
        &atlas_core::sys::boot_id(),
        now() - 60,
        &rig.path("tree"),
    );
    end_all(&rig.store, MATE, &Default::default());
    assert!(!gone(stranger), "a stranger's process was ended");
}

#[test]
fn what_a_turn_left_in_its_tree_ends_when_its_leader_is_gone() {
    let mut rig = Rig::new();
    let since = now() - CLOCK_SLACK;
    let (leader, member) = rig.orphans("tree");
    rig.note(
        &format!("t1.{leader}"),
        &atlas_core::sys::boot_id(),
        since,
        &rig.path("tree"),
    );
    end_all(&rig.store, MATE, &Default::default());
    assert!(gone(member), "what the turn left runs on");
}

#[test]
fn a_record_of_another_boot_signals_nothing_and_goes() {
    for boot in ["another-boot", ""] {
        let mut rig = Rig::new();
        let pid = rig.leader("tree");
        let start = atlas_core::procs::start_time(pid).unwrap();
        let name = format!("t1.{pid}");
        rig.note(&name, boot, start, &rig.path("tree"));
        end_all(&rig.store, MATE, &Default::default());
        assert!(!gone(pid), "signalled on a record of boot {boot:?}");
        assert!(!rig.records().join(name).exists());
    }
}

#[test]
fn links_and_names_that_are_no_record_are_left_alone() {
    let mut rig = Rig::new();
    let pid = rig.leader("tree");
    let start = atlas_core::procs::start_time(pid).unwrap();
    let boot = atlas_core::sys::boot_id();
    rig.note("real", &boot, start, &rig.path("tree"));
    let linked = rig.records().join(format!("t1.{pid}"));
    std::os::unix::fs::symlink(rig.records().join("real"), &linked).unwrap();
    rig.note("t1.notanumber", &boot, start, &rig.path("tree"));
    rig.note("t1.0", &boot, start, &rig.path("tree"));
    assert_eq!(end_all(&rig.store, MATE, &Default::default()), vec![]);
    assert!(!gone(pid), "a link was followed");
    for name in ["real", "t1.notanumber", "t1.0"] {
        assert!(rig.records().join(name).exists(), "{name}");
    }
}

#[test]
fn an_intent_holds_its_task_only_when_a_process_of_that_turn_is_found() {
    let mut rig = Rig::new();
    let boot = atlas_core::sys::boot_id();
    let since = now() - CLOCK_SLACK;
    rig.note("quiet.starting", &boot, since, &rig.path("tree"));
    assert_eq!(end_all(&rig.store, MATE, &Default::default()), vec![]);
    let pid = rig.leader("tree");
    rig.note("t1.starting", &boot, since, &rig.path("tree"));
    assert_eq!(
        end_all(&rig.store, MATE, &Default::default()),
        vec![Held {
            task_id: "t1".into(),
            pids: vec![pid]
        }]
    );
    assert!(
        !gone(pid),
        "an engine that was only guessed is not signalled"
    );
}

// Linux cuts a start time to the second: at any moment of one, an engine started after its intent is found by it.
#[test]
fn an_engine_is_never_older_than_its_intent() {
    let mut rig = Rig::new();
    let tree = rig.path("tree");
    for i in 0..10 {
        let task = format!("t{i}");
        let path = intent(&rig.records(), &task, &tree).unwrap();
        let pid = rig.leader("tree");
        let note = std::fs::read_to_string(&path).unwrap();
        let since: u64 = note.lines().nth(1).unwrap().parse().unwrap();
        let start = atlas_core::procs::start_time(pid).unwrap();
        assert!(start >= since, "started at {start}, intent says {since}");
        std::thread::sleep(Duration::from_millis(110));
    }
}
