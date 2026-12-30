//! A hold taken in another clone stops the landing here.

use super::*;
use crate::board::{self, By};

fn other_clone(w: &World) -> PathBuf {
    let t = w.tmp.path();
    sh(t, &["clone", "-q", "origin.git", "other"]);
    t.join("other")
}

#[test]
fn a_hold_in_one_clone_refuses_land_in_the_other_until_released() {
    let w = world("merge", "true\n");
    w.pr(1, "a", &[("a.txt", "x")]);
    let other = other_clone(&w);
    let ana = By {
        computer: "linux".into(),
        name: "ana".into(),
        private: true,
        ..By::default()
    };
    board::hold(&other, &ana, "main is red", 3600).unwrap();

    for dry_run in [true, false] {
        let r = w.land_with(&["a"], &[], dry_run);
        assert_eq!(r.code, Some("land.held"), "{r:?}");
        let said = r.message.unwrap();
        assert!(said.starts_with("ana on linux holds the repository until 2"));
        assert!(said.ends_with(": main is red"), "{said}");
    }
    assert!(!w.on_main("a.txt"));

    board::release(&other, &ana, None).unwrap();
    assert!(w.land(&["a"]).ok);
    assert!(w.on_main("a.txt"));
}

#[test]
fn a_hold_taken_while_the_checks_run_counts_and_a_broken_board_refuses() {
    let w = world("merge", "cp $T/held $T/origin.git/refs/atlas/board\n");
    w.pr(1, "a", &[("a.txt", "x")]);
    let other = other_clone(&w);
    let ana = By::default();
    board::hold(&other, &ana, "late", 3600).unwrap();
    // Put aside, and brought back by the check: the board appears after the landing started.
    let ref_file = w.tmp.path().join("origin.git/refs/atlas/board");
    std::fs::rename(&ref_file, w.tmp.path().join("held")).unwrap();
    let r = w.land(&["a"]);
    assert_eq!(r.code, Some("land.held"), "{r:?}");
    assert!(!w.on_main("a.txt"));

    // A board nobody can read is not an empty one.
    std::fs::write(other.join("junk"), "{").unwrap();
    let blob = sh(&other, &["hash-object", "-w", "junk"]);
    let out = Command::new("sh")
        .current_dir(&other)
        .args([
            "-c",
            &format!(
                "git push -qf origin $(printf '100644 blob {blob}\\tboard.json\\n' | git mktree | xargs git -c user.name=t -c user.email=t@t commit-tree -m x):refs/atlas/board"
            ),
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(w.land(&["a"]).code, Some("land.board_unreadable"));
}
