//! Port isolation between two worktrees of one repository on one machine (the open question of the crew design, W4,
//! #695): does a service started through Atlas from each worktree get a port of its own?
//!
//! The answer, with the real binary and a real listener in each worktree:
//!
//! * a service with a **fixed** `port` takes the same number in both worktrees, so the second one cannot bind it: it
//!   fails. Atlas does not move it by itself;
//! * `ATLAS_PORT_OFFSET` (what the desktop gives each worktree) moves every fixed port of that worktree's run: both
//!   run, side by side;
//! * `port: auto` gives each checkout its own lease: both run with no offset at all.
//!
//! A crew server therefore gives every task worktree its own offset (`crew::devenv`), and a repository that wants
//! none of that writes `port: auto`.

// The services are python listeners and the runner is a Unix daemon.
#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use atlas_core::scaling::HANG;
use serde_json::Value;

mod common;
use common::{WEB_SERVER, libc_kill, output_within, reserve_port, wait_for_with};

const BIN: &str = env!("CARGO_BIN_EXE_atlas");

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// One repository with an `atlas.yaml` whose `server` is a python listener on `port`, and two worktrees of it.
struct Repo {
    _tmp: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
}

impl Repo {
    fn new(port: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("main");
        std::fs::create_dir_all(&main).unwrap();
        std::fs::write(
            main.join("atlas.yaml"),
            format!(
                "name: ports\nproxy: false\nservices:\n  server:\n    command: python3 web.py ${{self.port}}\n    port: {port}\n"
            ),
        )
        .unwrap();
        std::fs::write(main.join("web.py"), WEB_SERVER).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        git(&main, &["add", "-A"]);
        git(&main, &["commit", "-q", "-m", "base"]);
        let (a, b) = (tmp.path().join("wt-a"), tmp.path().join("wt-b"));
        git(
            &main,
            &["worktree", "add", "-q", "-b", "a", a.to_str().unwrap()],
        );
        git(
            &main,
            &["worktree", "add", "-q", "-b", "b", b.to_str().unwrap()],
        );
        Self { _tmp: tmp, a, b }
    }
}

/// A detached runner for `dir`, stopped (with its services) when dropped.
struct Runner(PathBuf);

impl Runner {
    fn start(dir: &Path, offset: Option<u16>) -> Self {
        let mut cmd = Command::new(BIN);
        cmd.args(["dev", "--detach", "--dir", dir.to_str().unwrap()])
            .env("ATLAS_LANG", "en")
            .env_remove("ATLAS_PORT_OFFSET")
            .stdin(Stdio::null());
        if let Some(n) = offset {
            cmd.env("ATLAS_PORT_OFFSET", n.to_string());
        }
        let out = output_within(
            &mut cmd,
            &format!("atlas dev --detach in {}", dir.display()),
            HANG,
        );
        assert!(
            out.status.success(),
            "atlas dev --detach: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        Self(dir.to_path_buf())
    }

    /// `(state, port)` of `server` in the runner's status file.
    fn server(&self) -> Option<(String, Option<u16>)> {
        let text = std::fs::read_to_string(self.0.join(".logs/.tui-status.json")).ok()?;
        let v: Value = serde_json::from_str(&text).ok()?;
        let s = v["services"]["server"].as_object()?;
        Some((
            s["state"].as_str()?.to_string(),
            s["port"].as_u64().map(|p| p as u16),
        ))
    }

    /// The state `server` settles in: `running` or `failed`.
    fn settled(&self) -> (String, Option<u16>) {
        wait_for_with(
            &format!("the server of {} to run or fail", self.0.display()),
            HANG,
            || {
                self.server()
                    .filter(|(s, _)| matches!(s.as_str(), "running" | "failed"))
            },
            || std::fs::read_to_string(self.0.join(".logs/server.log")).unwrap_or_default(),
        )
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = Command::new(BIN)
            .env("ATLAS_LANG", "en")
            .args(["down", "--dir", self.0.to_str().unwrap()])
            .output();
        if let Ok(t) = std::fs::read_to_string(self.0.join(".logs/.tui-status.json"))
            && let Some(pid) = serde_json::from_str::<Value>(&t)
                .ok()
                .and_then(|v| v["pid"].as_i64())
        {
            unsafe { libc_kill(pid as i32, 9) };
        }
    }
}

#[test]
fn a_fixed_port_collides_between_two_worktrees_until_the_second_has_an_offset() {
    require_python!();
    let lease = reserve_port();
    let port = lease.port();
    let repo = Repo::new(&port.to_string());
    drop(lease);

    // The first worktree's server takes the port.
    let first = Runner::start(&repo.a, None);
    assert_eq!(first.settled(), ("running".into(), Some(port)));

    // The same file in the second worktree names the same port: nothing moves it, and the listener cannot bind.
    let second = Runner::start(&repo.b, None);
    let (state, got) = second.settled();
    assert_eq!(
        (state.as_str(), got),
        ("failed", Some(port)),
        "two worktrees of one repository share a fixed port: the second one must collide"
    );
    drop(second);

    // With the offset the desktop gives a worktree, the second one runs next to the first.
    let third = Runner::start(&repo.b, Some(100));
    assert_eq!(third.settled(), ("running".into(), Some(port + 100)));
    assert_eq!(first.settled(), ("running".into(), Some(port)));
    let get = |p: u16| {
        std::net::TcpStream::connect_timeout(
            &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
            Duration::from_secs(2),
        )
        .is_ok()
    };
    assert!(get(port) && get(port + 100), "both listeners accept");
}

/// An agent in an Atlas worktree terminal runs `atlas` without `ATLAS_PORT_OFFSET`: the offset the registry holds for
/// that checkout still applies, or its stack collides with the main checkout's.
#[test]
fn a_registered_worktree_runs_on_its_offset_without_the_variable() {
    require_python!();
    let home = tempfile::tempdir().unwrap();
    let lease = reserve_port();
    let port = lease.port();
    let repo = Repo::new(&port.to_string());
    drop(lease);
    let registry = home.path().join(".atlas/desktop");
    std::fs::create_dir_all(&registry).unwrap();
    std::fs::write(
        registry.join("projects.json"),
        serde_json::json!([{"id": "b", "root": repo.b, "added": "2026-01-01T00:00:00Z", "port_offset": 100}])
            .to_string(),
    )
    .unwrap();
    let out = output_within(
        Command::new(BIN)
            .args(["dev", "--detach", "--dir", repo.b.to_str().unwrap()])
            .env("HOME", home.path())
            .env("ATLAS_LANG", "en")
            .env_remove("ATLAS_PORT_OFFSET")
            .stdin(Stdio::null()),
        "atlas dev --detach in the registered worktree",
        HANG,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let runner = Runner(repo.b.clone());
    assert_eq!(runner.settled(), ("running".into(), Some(port + 100)));
}

#[test]
fn port_auto_gives_each_worktree_a_port_of_its_own_with_no_offset() {
    require_python!();
    // A lease table of this test only: the machine's `~/.atlas/ports` is shared.
    let home = tempfile::tempdir().unwrap();
    let repo = Repo::new("auto");
    let start = |dir: &Path| {
        let out = output_within(
            Command::new(BIN)
                .args(["dev", "--detach", "--dir", dir.to_str().unwrap()])
                .env("HOME", home.path())
                .env("ATLAS_LANG", "en")
                .env_remove("ATLAS_PORT_OFFSET")
                .stdin(Stdio::null()),
            &format!("atlas dev --detach in {}", dir.display()),
            HANG,
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Runner(dir.to_path_buf())
    };
    let (a, b) = (start(&repo.a), start(&repo.b));
    let (sa, pa) = a.settled();
    let (sb, pb) = b.settled();
    assert_eq!((sa.as_str(), sb.as_str()), ("running", "running"));
    assert!(pa.is_some() && pb.is_some() && pa != pb, "{pa:?} {pb:?}");
}
