//! The order `atlas crew browsers|voice install` runs its steps in, seen by a fake `ssh` first on PATH that keeps
//! every script and stdin it is given: a download is verified before anything unpacks or builds it, and the npm
//! lockfile is on the server before `npm ci` reads it.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

/// Call `n` leaves its argv in `calls/n.sh` and its stdin in `calls/n.in`. `answers` is the body of a `case` over
/// the argv; a call it does not match exits 0 and prints nothing.
fn run(args: &[&str], answers: &str) -> (bool, Vec<(String, String)>) {
    let tmp = tempfile::tempdir().unwrap();
    let dir: &Path = tmp.path();
    let calls = dir.join("calls");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(&calls).unwrap();
    let ssh = dir.join("bin/ssh");
    std::fs::write(
        &ssh,
        format!(
            "#!/bin/sh\nn=$(ls '{c}' | grep -c '\\.sh$')\nprintf '%s' \"$*\" > '{c}'/$n.sh\ncat > '{c}'/$n.in\n\
             case \"$*\" in\n{answers}\nesac\nexit 0\n",
            c = calls.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_atlas"))
        .args(args)
        .env(
            "PATH",
            format!(
                "{}:{}",
                dir.join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            ),
        )
        .env("HOME", dir)
        .env("NO_COLOR", "1")
        .output()
        .unwrap();
    let read = |i: usize, ext: &str| std::fs::read_to_string(calls.join(format!("{i}.{ext}"))).ok();
    let seen = (0..)
        .map_while(|i| Some((read(i, "sh")?, read(i, "in").unwrap_or_default())))
        .collect();
    (out.status.success(), seen)
}

/// The position of the first call that satisfies `is`.
fn at(calls: &[(String, String)], what: &str, is: impl Fn(&str, &str) -> bool) -> usize {
    calls
        .iter()
        .position(|(script, stdin)| is(script, stdin))
        .unwrap_or_else(|| panic!("no call for {what} in {calls:#?}"))
}

#[test]
fn browsers_install_writes_the_lockfile_before_npm_ci() {
    let (ok, calls) = run(
        &["crew", "browsers", "install", "atlas-crew@srv"],
        "*--dry-run*) echo 'All system dependencies are installed.';;",
    );
    assert!(ok, "{calls:#?}");
    let lock = at(&calls, "the lockfile", |_, stdin| {
        stdin.contains("\"lockfileVersion\"")
    });
    let ci = at(&calls, "npm ci", |script, _| script.contains("npm\" ci "));
    assert!(lock < ci, "lockfile at call {lock}, npm ci at call {ci}");
}

const NOT_BUILT: &str = "*'whisper-cli\" --version'*) exit 1;;";

fn is_fetch(script: &str, _: &str) -> bool {
    script.contains("curl ") && script.contains("$d/src")
}

fn is_build(script: &str, _: &str) -> bool {
    script.contains("cmake --build")
}

#[test]
fn voice_install_checks_tools_installs_them_then_fetches_then_builds() {
    let (ok, calls) = run(
        &["crew", "voice", "install", "atlas-crew@srv"],
        &format!("*'command -v apt-get'*) printf 'apt: yes\\nmissing: cmake\\n';;\n{NOT_BUILT}"),
    );
    assert!(ok, "{calls:#?}");
    let tools = at(&calls, "the tools check", |s, _| {
        s.contains("command -v apt-get")
    });
    let apt = at(&calls, "apt-get install", |s, _| {
        s.contains("apt-get install")
    });
    let fetch = at(&calls, "the source download", is_fetch);
    let build = at(&calls, "the build", is_build);
    assert!(
        tools < apt && apt < fetch && fetch < build,
        "tools {tools}, apt {apt}, fetch {fetch}, build {build}"
    );
}

#[test]
fn voice_install_does_not_build_what_failed_its_checksum() {
    let (ok, calls) = run(
        &["crew", "voice", "install", "atlas-crew@srv"],
        &format!("{NOT_BUILT}\n*curl*'$d/src'*) echo 'x.tar.gz: FAILED' >&2; exit 1;;"),
    );
    assert!(!ok);
    at(&calls, "the source download", is_fetch);
    assert!(
        !calls.iter().any(|(s, i)| is_build(s, i)),
        "built after a failed download: {calls:#?}"
    );
}
