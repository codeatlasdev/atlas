//! A test that has to change this process's environment (`PATH`, a proxy) runs in a process of its own.
//!
//! `cargo test` runs every test of a crate as a thread of one process, so a `PATH` that puts a fake `git` first is
//! seen by every other test that spawns `git` meanwhile (nextest gives each test its own process, which is why CI
//! never showed it, #1183). Locking the writers against each other does not help: the readers do not take the lock.
//! The test calls [`in_own_process`] as its first statement and returns when it answers `true`: the test binary has
//! then run this very test alone, in a child, and checked that it passed.

use std::process::Command;

const MARK: &str = "ATLAS_TEST_OWN_PROCESS";

/// `false` in the child that runs the test body; in any other process, runs the calling test in a child and returns `true`.
pub fn in_own_process() -> bool {
    let name = std::thread::current()
        .name()
        .expect("a test runs on a thread named after it")
        .to_owned();
    // The child, or a runner that gives every test a process of its own (nextest).
    if std::env::var(MARK).as_deref() == Ok(name.as_str()) || std::env::var_os("NEXTEST").is_some()
    {
        return false;
    }
    let out = Command::new(std::env::current_exe().unwrap())
        .args([&name, "--exact", "--nocapture"])
        .env(MARK, &name)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{name} in its own process:\n{said}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    true
}

#[cfg(test)]
mod tests {
    // The process that ran a test that sets `PATH` has the `PATH` it had before, whatever the other tests are doing.
    #[test]
    fn a_test_that_sets_path_does_not_set_it_for_the_process_that_ran_it() {
        let before = std::env::var_os("PATH");
        let alone = !super::in_own_process();
        if alone {
            // SAFETY: this process runs this one test.
            unsafe { std::env::set_var("PATH", "/nowhere") };
        }
        let expected = if alone {
            Some("/nowhere".into())
        } else {
            before
        };
        assert_eq!(std::env::var_os("PATH"), expected);
    }
}
