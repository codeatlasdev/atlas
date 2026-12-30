//! 2026-12-30: the window server was killed while the person was away. macOS opened a new login by itself and to the
//! person it was a locked screen, but hostd, the terminals and the agents went on in the login that was over: no window,
//! no SSH, no signing, for hours. hostd now moves into the new login by itself, with every terminal open.
//!
//! `ATLAS_TEST_LOGIN` says for a process and all it starts whether its login is over (`atlas_core::sys::login_ended`).

use std::time::Duration;

use atlas_host::client::live_hostd_pid;
use serde_json::json;

use crate::common::*;
use crate::keeper::{Sandbox, alive, create, echoes, keeper_pid, pids};

const OVER: (&str, &str) = ("ATLAS_TEST_LOGIN", "over");
const OPEN: (&str, &str) = ("ATLAS_TEST_LOGIN", "open");
/// How often hostd looks at its login; the real minute would make the tests wait.
const SOON: (&str, &str) = ("ATLAS_HOSTD_DISK_MS", "100");

const ECHO: &[&str] = &["sh", "-c", "while read l; do echo got:$l; done"];

/// A hostd of a login that is over with one terminal: its client, the terminal, the program's pid and hostd's.
async fn stranded(sb: &Sandbox, more: &[(&str, &str)]) -> (Daemon, String, u32, u32) {
    let d = sb.run(&["hostd"], &[&[OVER], more].concat());
    let c = connect_when_up(sb.dir()).await;
    let pty = create(&c, sb.dir(), ECHO).await;
    echoes(&c, sb.dir(), &pty, "before").await;
    let pid = pids(sb, &c, std::slice::from_ref(&pty)).await[0];
    let first = live_hostd_pid(sb.dir()).unwrap();
    (d, pty, pid, first)
}

/// The next hostd has the terminal, in a login that goes on, and what it starts is not started in the old one.
async fn moved(sb: &Sandbox, old: &mut Daemon, pty: &str, pid: u32, first: u32) {
    wait_for("the next hostd", || {
        live_hostd_pid(sb.dir()).is_some_and(|p| p != first) && old.0.try_wait().unwrap().is_some()
    })
    .await;
    let c = connect_when_up(sb.dir()).await;
    assert!(alive(pid), "the program ended with the move");
    assert_eq!(pids(sb, &c, &[pty.to_string()]).await, [pid]);
    echoes(&c, sb.dir(), pty, "after").await;
    let info = c.call("info", json!({})).await.unwrap();
    assert!(info["login_ended"].is_null(), "{info}");
    let keeper = keeper_pid(sb.dir()).expect("the old keeper still holds the old program");
    let new = create(&c, sb.dir(), &["cat"]).await;
    let new = pids(sb, &c, &[new]).await[0];
    let ps = std::process::Command::new("ps")
        .args(["-o", "ppid=", "-p", &new.to_string()])
        .output()
        .unwrap();
    let parent: u32 = String::from_utf8_lossy(&ps.stdout).trim().parse().unwrap();
    assert_ne!(
        parent, keeper,
        "a new terminal was started in the login that is over"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hostd_whose_login_is_over_moves_under_the_supervisor_of_the_new_one() {
    let sb = Sandbox::new();
    let (mut d, pty, pid, first) = stranded(&sb, &[SOON]).await;
    // launchd starts the job again in the new login.
    let _supervisor = sb.run(&["hostd", "--supervise"], &[OPEN]);
    moved(&sb, &mut d, &pty, pid, first).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn where_the_service_does_not_run_hostd_the_next_atlas_brings_it_over() {
    let sb = Sandbox::new();
    // It has not looked at its login yet (it does so every minute): the app opens within seconds of the new login.
    let (mut d, pty, pid, first) = stranded(&sb, &[]).await;
    // Any command of the new login that talks to hostd; the app does the same when it connects.
    let ls = std::process::Command::new(BIN)
        .args(["term", "ls"])
        .envs(write_home(sb.dir()))
        .env(atlas_host::paths::DIR_ENV, sb.dir())
        .envs([OPEN])
        .output()
        .unwrap();
    assert!(ls.status.success(), "{ls:?}");
    moved(&sb, &mut d, &pty, pid, first).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_nobody_in_a_new_login_hostd_goes_on_where_it_is() {
    let sb = Sandbox::new();
    let (_d, pty, pid, first) = stranded(&sb, &[SOON]).await;
    // A supervisor that lives on in the old login is no way out of it.
    let _supervisor = sb.run(&["hostd", "--supervise"], &[OVER]);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(live_hostd_pid(sb.dir()), Some(first));
    let c = connect_when_up(sb.dir()).await;
    assert_eq!(pids(&sb, &c, std::slice::from_ref(&pty)).await, [pid]);
    echoes(&c, sb.dir(), &pty, "after").await;
    let log = std::fs::read_to_string(atlas_host::paths::log(sb.dir())).unwrap();
    let tries = log.matches("moving into the new login").count();
    assert!(tries <= 1, "tried {tries} times in 4 s:\n{log}");
}

/// What stays in the login that is over is said, and a shell at rest is not left there: it opens again in the same
/// folder, under the same screen, with nobody asking.
#[tokio::test(flavor = "multi_thread")]
async fn a_shell_at_rest_opens_again_in_the_new_login_and_a_program_is_only_marked() {
    let sb = Sandbox::new();
    let mut d = sb.run(&["hostd"], &[OVER, SOON]);
    let c = connect_when_up(sb.dir()).await;
    let work = sb.dir().join("work");
    std::fs::create_dir(&work).unwrap();
    let shell = create(&c, sb.dir(), &["/bin/sh", "-i"]).await;
    echoes(&c, sb.dir(), &shell, "cd work; echo here-$((40+2))").await;
    wait_for("the shell's answer", || {
        crate::keeper::scrollback(sb.dir(), &shell).contains("here-42")
    })
    .await;
    let program = create(&c, sb.dir(), ECHO).await;
    let both = [shell.clone(), program.clone()];
    let before = pids(&sb, &c, &both).await;
    let first = live_hostd_pid(sb.dir()).unwrap();
    let _supervisor = sb.run(&["hostd", "--supervise"], &[OPEN]);
    wait_for("the next hostd", || {
        live_hostd_pid(sb.dir()).is_some_and(|p| p != first) && d.0.try_wait().unwrap().is_some()
    })
    .await;
    let c = connect_when_up(sb.dir()).await;
    let mut now = Vec::new();
    for _ in 0..200 {
        now = crate::keeper::list(&c).await;
        let e = crate::keeper::entry(&now, &shell);
        if e["pid"] != before[0] && e["exited"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let of = |pty: &str| crate::keeper::entry(&now, pty).clone();
    assert_ne!(of(&shell)["pid"], before[0], "{:?}", of(&shell));
    assert!(of(&shell)["login_over"].is_null() && of(&shell)["returned"].is_null());
    assert!(!alive(before[0]), "the old shell is still there");
    echoes(&c, sb.dir(), &shell, "pwd").await;
    wait_for("the same folder", || {
        let screen = crate::keeper::scrollback(sb.dir(), &shell);
        screen.contains("here-42") && screen.trim_end().contains("/work\r\n")
    })
    .await;
    assert_eq!(
        of(&program)["pid"],
        before[1],
        "a program is never ended by this"
    );
    assert_eq!(of(&program)["login_over"], true);
}

/// An agent goes on in the terminal it has: it hears once that its login is over, and what it cannot do any more it does
/// through hostd.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_left_behind_is_told_once_and_runs_a_command_in_the_new_login() {
    let sb = Sandbox::new();
    let mut d = sb.run(&["hostd"], &[OVER, SOON]);
    let c = connect_when_up(sb.dir()).await;
    let args = json!({"cwd": sb.dir(), "argv": ECHO, "scope": {"pane_key": "p1"}});
    c.call("pty_create", args).await.unwrap();
    let first = live_hostd_pid(sb.dir()).unwrap();
    let atlas = |args: &[&str]| {
        std::process::Command::new(BIN)
            .args(args)
            .current_dir(sb.dir())
            .envs(write_home(sb.dir()))
            .env(atlas_host::paths::DIR_ENV, sb.dir())
            .env("ATLAS_LANG", "en")
            .env("SSH_AUTH_SOCK", "/the/old/login")
            .env("MINE", "kept")
            .envs([OVER])
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let left = |args: &[&str]| atlas(&[&["term", "run"], args].concat());
    // An app instance for an agent needs a window, so it is hostd that runs the command.
    let instance = || atlas(&["app", "--agent", "--restart", "--name", "nobody"]);
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    // hostd is in the old login too: the command would fail there as it does here, so it is not run.
    let early = left(&["--", "touch", "early"]);
    assert_eq!(early.status.code(), Some(1), "{early:?}");
    assert!(!sb.dir().join("early").exists());
    let no_way = "still in the login";
    assert!(text(&early.stderr).contains(no_way), "{early:?}");
    assert!(text(&instance().stderr).contains(no_way));

    let _supervisor = sb.run(&["hostd", "--supervise"], &[OPEN]);
    wait_for("the next hostd", || {
        live_hostd_pid(sb.dir()).is_some_and(|p| p != first) && d.0.try_wait().unwrap().is_some()
    })
    .await;
    let _c = connect_when_up(sb.dir()).await;
    let says = "echo \"[$SSH_AUTH_SOCK] $MINE $ATLAS_TEST_LOGIN $(pwd -P)\"; echo why >&2; exit 7";
    let ran = left(&["--", "sh", "-c", says]);
    let here = std::fs::canonicalize(sb.dir()).unwrap();
    let out = text(&ran.stdout);
    assert_eq!(ran.status.code(), Some(7), "{ran:?}");
    assert!(!out.contains("/the/old/login"), "{out}");
    assert!(
        out.trim_end()
            .ends_with(&format!("kept open {}", here.display())),
        "{out}"
    );
    assert_eq!(text(&ran.stderr), "why\n");
    let there = instance();
    let said = text(&there.stderr);
    assert!(
        said.contains("nobody") && !said.contains(no_way),
        "{there:?}"
    );
    let late = left(&["--timeout", "1", "--json", "--", "sleep", "30"]);
    assert_eq!(late.status.code(), Some(124), "{late:?}");
    let late: serde_json::Value = serde_json::from_slice(&late.stdout).unwrap();
    assert_eq!(late["timed_out"], true);

    let hook = |event: &str, session: &str| {
        let payload = json!({"event": event, "session_id": session});
        post_hook(
            sb.dir(),
            "claude",
            &json!({"pane_key": "p1", "payload": payload}),
            None,
        )
    };
    let told = |answer: &str| answer.contains("atlas term run -- ");
    assert!(!told(&hook("stop", "one")), "the turn would go on for it");
    assert!(told(&hook("post_tool_use", "one")));
    assert!(!told(&hook("post_tool_use", "one")), "said twice");
    assert!(
        told(&hook("session_start", "two")),
        "a new session does not know"
    );
}
