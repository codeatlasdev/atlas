//! `atlas-desktop --supervise-hostd`: the executable launchd runs to keep hostd, so that terminals keep what macOS
//! allowed Atlas. It must run the `atlas` it is given and leave with it, and never start the app. A debug build that
//! did reach the app here would refuse this home (exit 3) before any window.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[test]
fn the_app_executable_only_supervises_when_launchd_asks_it_to() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("h");
    std::fs::create_dir(&dir).unwrap();
    // A hostd that serves for a moment and leaves cleanly: its pid file comes and goes.
    let cli = tmp.path().join("atlas");
    let script = "#!/bin/sh\necho \"$@\" > \"$3/args\"\necho $$ > \"$3/hostd.pid\"\nsleep 1\nrm \"$3/hostd.pid\"\n";
    std::fs::write(&cli, script).unwrap();
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut app = Command::new(env!("CARGO_BIN_EXE_atlas-desktop"))
        .arg("--supervise-hostd")
        .arg(&cli)
        .arg("--dir")
        .arg(&dir)
        .env("HOME", tmp.path())
        .env("ATLAS_HOSTD_DIR", &dir)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let started = Instant::now();
    let status = loop {
        if let Some(status) = app.try_wait().unwrap() {
            break status;
        }
        if started.elapsed() > Duration::from_secs(60) {
            let _ = app.kill();
            panic!("still running after its hostd left");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(status.success(), "{status}");
    let args = std::fs::read_to_string(dir.join("args")).unwrap();
    assert_eq!(args.trim(), format!("hostd --dir {}", dir.display()));
}
