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

/// `atlas config explain --json` in `home` with `path` first on PATH: the command the update-check tests run. Returns
/// its stdout JSON after asserting it succeeded with a clean stderr (`--json` is parsed by scripts).
fn explain(home: &std::path::Path, path: &str, what: &str) -> serde_json::Value {
    let out = output_within(
        Command::new(BIN)
            .args(["config", "explain", "--json"])
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .env("HOME", home)
            .env("PATH", path)
            .env("ATLAS_LANG", "en")
            .stdin(Stdio::null()),
        what,
        Duration::from_secs(20),
    );
    assert!(out.status.success(), "{what}: {:?}", out.status);
    assert!(
        out.stderr.is_empty(),
        "{what}: stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{what}: stdout is not the command's JSON ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

/// A `curl` that never answers (it sleeps, and says its pid in `pid_file`): the check starts and cannot write anything.
fn silent_curl(bin: &std::path::Path, pid_file: &std::path::Path) -> String {
    std::fs::create_dir_all(bin).unwrap();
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
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

/// The files of `home/.atlas` that are not the cache: what a write cut off by an exit leaves.
fn atlas_dir_files(home: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(home.join(".atlas")) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

fn is_cut_off_write(name: &str) -> bool {
    name.starts_with(".update_check.tmp-")
}

/// The command exits while the check may be writing the update cache, and nothing it leaves is half written or in the way of
/// the command's own output. The stub `curl` fails after a delay that sweeps across the command's own run time, so the
/// check's write (`failed_for`, through a temp file and a rename) lands before, during and after the exit across the
/// iterations (where each lands depends on the machine's load, so no round is asserted to have caught the write: the
/// whole-file case is `save_cache_leaves_no_temp_file_and_roundtrips`, the cut-off one
/// `a_write_cut_off_before_its_rename_leaves_a_temp_that_the_sweep_removes`). Every time the cache is absent or complete
/// JSON, the only other thing in `~/.atlas` is the temp file of a write the exit cut off, stdout is the command's JSON
/// alone with nothing on stderr, and the NEXT command (whose check cannot write: its `curl` never answers) leaves no such
/// temp file behind.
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
    let silent_pid = tmp.path().join("silent.pid");
    let silent_path = silent_curl(&tmp.path().join("silent"), &silent_pid);

    for i in 0..40 {
        std::fs::write(&delay_file, format!("0.{:03}", i * 2)).unwrap();
        let home = tmp.path().join(format!("home{i}"));
        std::fs::create_dir_all(&home).unwrap();
        explain(
            &home,
            &path,
            &format!("atlas config explain --json, round {i}"),
        );
        for name in atlas_dir_files(&home) {
            if name == ".update_check" {
                let text = std::fs::read_to_string(home.join(".atlas").join(&name)).unwrap();
                serde_json::from_str::<serde_json::Value>(&text).unwrap_or_else(|e| {
                    panic!("round {i}: the update cache is half written ({e}): {text:?}")
                });
            } else {
                assert!(
                    is_cut_off_write(&name),
                    "round {i}: {name} stayed behind in ~/.atlas"
                );
            }
        }
        // The next command: whatever the exit cut off is not left to pile up.
        explain(&home, &silent_path, &format!("the next command, round {i}"));
        if let Some(pid) = std::fs::read_to_string(&silent_pid)
            .ok()
            .and_then(|t| t.trim().parse::<i32>().ok())
        {
            unsafe { libc_kill(pid, 9) };
        }
        let left: Vec<_> = atlas_dir_files(&home)
            .into_iter()
            .filter(|n| is_cut_off_write(n))
            .collect();
        assert!(
            left.is_empty(),
            "round {i}: {left:?} stayed behind in ~/.atlas after the next command"
        );
    }
}

/// What a kill, a crash or an `exit` between the creation of the cache's temp file and its rename leaves, planted exactly:
/// the temp file of a writer whose process is gone, half written. The next command removes it and nothing else: the whole
/// cache is as it was (so no check ran or wrote), a temp file of a writer that is still running (the test's own process)
/// stays, and the command's output is its JSON alone.
#[test]
fn the_next_command_removes_the_temp_file_of_a_write_that_was_cut_off() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let dir = home.join(".atlas");
    std::fs::create_dir_all(&dir).unwrap();
    // A process that has ended (reaped), so its pid is not running.
    let mut gone = Command::new("true").spawn().unwrap();
    let dead = gone.id();
    gone.wait().unwrap();
    // A failed check a moment ago: the cache is not stale, so this command's check does not run or write.
    let cache = format!(
        r#"{{"last_checked":0,"failed_at":{}}}"#,
        atlas_core::update_cache::now_secs()
    );
    std::fs::write(dir.join(".update_check"), &cache).unwrap();
    let orphan = dir.join(format!(".update_check.tmp-{dead}-0"));
    std::fs::write(&orphan, &cache[..cache.len() / 2]).unwrap();
    let running = dir.join(format!(".update_check.tmp-{}-0", std::process::id()));
    std::fs::write(&running, "{").unwrap();

    explain(
        &home,
        &std::env::var("PATH").unwrap_or_default(),
        "the next command",
    );

    assert!(
        !orphan.exists(),
        "the temp file of a writer that is gone stayed behind"
    );
    assert!(
        running.exists(),
        "the temp file of a writer that is still running was removed"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(".update_check")).unwrap(),
        cache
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
