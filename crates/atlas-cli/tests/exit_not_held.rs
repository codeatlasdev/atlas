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

/// The command exits while the check may be writing the update cache, and nothing it leaves is half written or in the way of
/// the command's own output. The stub `curl` fails after a delay that sweeps across the command's own run time, so the
/// check's write (`failed_for`, through a temp file and a rename) lands before, during and after the exit across the
/// iterations; every time the cache is absent or complete JSON, no temp sibling stays behind a finished write, and stdout
/// is the command's JSON alone with nothing on stderr (`--json` is parsed by scripts).
#[test]
fn a_command_that_exits_during_the_check_leaves_a_whole_cache_and_clean_output() {
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let curl = bin.join("curl");
    let delay_file = tmp.path().join("delay");
    std::fs::write(
        &curl,
        format!(
            "#!/bin/sh\nsleep \"$(cat '{}')\"\necho 'curl: (28) stub' >&2\nexit 28\n",
            delay_file.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let mut wrote = 0;
    for i in 0..40 {
        std::fs::write(&delay_file, format!("0.{:03}", i * 2)).unwrap();
        let home = tmp.path().join(format!("home{i}"));
        std::fs::create_dir_all(&home).unwrap();
        let out = output_within(
            Command::new(BIN)
                .args(["config", "explain", "--json"])
                .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
                .env("HOME", &home)
                .env("PATH", &path)
                .env("ATLAS_LANG", "en")
                .stdin(Stdio::null()),
            &format!("atlas config explain --json, round {i}"),
            Duration::from_secs(20),
        );
        assert!(out.status.success(), "round {i}: {:?}", out.status);
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "round {i}: stdout is not the command's JSON ({e}): {}",
                String::from_utf8_lossy(&out.stdout)
            )
        });
        assert!(
            out.stderr.is_empty(),
            "round {i}: stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let dir = home.join(".atlas");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue; // the exit came before the check wrote anything
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(e.path()).unwrap();
            assert!(
                name == ".update_check",
                "round {i}: {name} stayed behind in ~/.atlas (a temp file of a write cut off by the exit?): {text:?}"
            );
            serde_json::from_str::<serde_json::Value>(&text).unwrap_or_else(|e| {
                panic!("round {i}: the update cache is half written ({e}): {text:?}")
            });
            wrote += 1;
        }
    }
    // Not a vacuous pass: the sweep must have caught the check finishing at least once, else the delays are too short or too
    // long for this machine and the test proves nothing.
    assert!(
        wrote > 0,
        "no round reached the check's write: the sweep does not cover the exit"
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
