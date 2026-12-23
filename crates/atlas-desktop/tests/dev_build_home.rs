//! Incident (#1439 walk, 2026-12-23): a debug build relaunched with an empty environment opened the user's real
//! `~/.atlas` beside his installed app, showed a window and a tray icon, and rewrote his registry and workspace.
//! A build that is not installed must refuse before it opens a window or writes a file.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Every file under `dir` with its bytes.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.insert(path.clone(), Vec::new());
            files.extend(snapshot(&path));
        } else {
            files.insert(path.clone(), std::fs::read(&path).unwrap_or_default());
        }
    }
    files
}

/// The app under test. Should the refusal ever break, it must still reach neither the screen nor anything outside the
/// temp directory: on macOS a sandbox denies the window server and every other write; on Linux an empty environment
/// names no display.
fn app() -> Command {
    let exe = env!("CARGO_BIN_EXE_atlas-desktop");
    if !cfg!(target_os = "macos") {
        return Command::new(exe);
    }
    let profile = r#"(version 1)(allow default)
        (deny mach-lookup (global-name-prefix "com.apple.windowserver"))
        (deny file-write*)(allow file-write* (subpath "/private/var/folders") (literal "/dev/null"))"#;
    let mut c = Command::new("/usr/bin/sandbox-exec");
    c.args(["-p", profile, exe]);
    c
}

#[test]
fn a_build_from_the_checkout_refuses_a_home_it_was_not_given_and_touches_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let data = home.join(".atlas/desktop");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("projects.json"),
        r#"[{"id":"gone","root":"/nowhere/at/all","pinned":false,"added":"2026-01-01T00:00:00Z","port_offset":0}]"#,
    )
    .unwrap();
    std::fs::write(data.join("workspace.json"), r#"{"worktrees":[]}"#).unwrap();
    let before = snapshot(&home);

    let errors = tmp.path().join("stderr");
    let mut child = app()
        .env_clear()
        .env("HOME", &home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&errors).unwrap())
        .spawn()
        .unwrap();
    // A hang detector: an app that started would run until killed.
    let give_up = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() > give_up {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let said = std::fs::read_to_string(&errors).unwrap();
    assert!(
        said.contains("bun run desktop:agent") && said.contains("ATLAS_ALLOW_HOME"),
        "it did not refuse with the way out: {said}"
    );
    assert_eq!(status.and_then(|s| s.code()), Some(3), "{said}");
    assert_eq!(snapshot(&home), before);
}
