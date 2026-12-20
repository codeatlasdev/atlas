//! A short command ends when its work is done, whatever the background update check is doing (#1341).
//!
//! Every command but the long-lived and machine-to-machine ones starts a check of the newest release in the background
//! (`curl` to GitHub). It ran as a blocking task of the command's own runtime, and a runtime waits for its blocking
//! tasks when `main` returns: `atlas version` on a machine with a slow or throttled GitHub took as long as the check
//! (`curl` retries each request three times, 30 s each). A test run starts thousands of these with an empty HOME (an
//! update cache that is always stale), so under load the commands the integration tests wait on hung until nextest's
//! 180 s: `setup` and `worktree_ports`, none of which prints an assertion.
//!
//! The check is a `curl` that never answers here (a stub first on PATH that sleeps), so the test needs no network and no
//! sleeping of its own: the command either returns while the stub still sleeps, or it does not.

// The stub is a sh script.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod common;
use common::{libc_kill, output_within};

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

/// How long the stub `curl` sleeps: far past what a command that does not wait for it takes, far short of nextest's 180 s.
const CURL_SLEEPS: u64 = 40;

#[test]
fn a_command_does_not_wait_for_the_background_update_check() {
    let tmp = tempfile::tempdir().unwrap();
    let (home, bin) = (tmp.path().join("home"), tmp.path().join("bin"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let pid_file = tmp.path().join("curl.pid");
    let curl = bin.join("curl");
    std::fs::write(
        &curl,
        format!(
            "#!/bin/sh\necho $$ > '{}'\nexec sleep {CURL_SLEEPS}\n",
            pid_file.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let started = Instant::now();
    let out = Command::new(BIN)
        .arg("version")
        .env("HOME", &home)
        .env("PATH", path)
        .env("ATLAS_LANG", "en")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let took = started.elapsed();

    // Whatever the stub did, it does not outlive the test.
    if let Some(pid) = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|t| t.trim().parse::<i32>().ok())
    {
        unsafe { libc_kill(pid, 9) };
    }
    assert!(
        out.status.success(),
        "atlas version: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        took < Duration::from_secs(CURL_SLEEPS / 2),
        "atlas version took {took:?}: it waited for the update check, whose curl sleeps {CURL_SLEEPS} s"
    );
}

/// The next hang says where it stands: a command that does not end is killed at the bound and the failure names the step,
/// the pid and the command line that was still running (the integration tests wrap every `atlas` they wait on in this).
#[test]
#[should_panic(expected = "the step that hangs: still running after 1s")]
fn a_command_that_does_not_end_fails_naming_the_step() {
    output_within(
        Command::new("sleep").arg("30"),
        "the step that hangs",
        Duration::from_secs(1),
    );
}
