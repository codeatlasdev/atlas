//! #1568, the faults an independent review found: each of these ended or hid running work.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use atlas_host::{HostClient, paths};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::common::*;
use crate::keeper::{
    Sandbox, alive, create, echoes, entry, keeper_pid, kill9, list, pids, scrollback,
};

/// Ask for the list until every terminal of `ptys` is back with its pid; none may ever read as ended meanwhile.
async fn all_back(sb: &Sandbox, c: &HostClient, ptys: &[String], before: &[u32]) {
    for _ in 0..400 {
        let l = list(c).await;
        for p in l
            .iter()
            .filter(|p| ptys.iter().any(|x| p["pty"] == x.as_str()))
        {
            assert!(
                p["exited"].is_null(),
                "a running program reads as ended: {p}"
            );
        }
        if ptys
            .iter()
            .all(|x| l.iter().any(|p| p["pty"] == x.as_str()))
        {
            assert_eq!(pids(sb, c, ptys).await, before);
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("not all came back: {:?}", list(c).await);
}

async fn cats(c: &HostClient, dir: &Path, n: usize) -> Vec<String> {
    let mut ptys = Vec::new();
    for _ in 0..n {
        ptys.push(create(c, dir, &["cat"]).await);
    }
    ptys
}

fn held(dir: &Path) -> u32 {
    atlas_host::keeper::Keeper::at(dir)
        .hello()
        .map_or(0, |h| h.held)
}

// Review 1: hostd stopped after 2 s, or after one slow answer, and showed the rest as ended for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_slow_to_take_back_is_never_shown_as_ended_and_arrives() {
    // Each take slow (the deadline passes), then one take slower than hostd waits for any answer.
    for fault in ["700", "2500:1"] {
        let sb = Sandbox::new();
        sb.keeper(&[("ATLAS_TEST_KEEPER_TAKE_MS", fault)]).await;
        let (mut d, c) = sb.start().await;
        let ptys = cats(&c, sb.dir(), 5).await;
        let before = pids(&sb, &c, &ptys).await;
        kill9(d.0.id());
        d.0.wait().unwrap();
        let (_d2, c2) = sb.start().await;
        if fault == "700" {
            let check = sb.check();
            assert!(check["keeper"]["missing"].as_u64().unwrap() > 0, "{check}");
        }
        all_back(&sb, &c2, &ptys, &before).await;
        wait_for("none missing", || sb.check()["keeper"]["missing"] == 0).await;
        echoes(&c2, sb.dir(), &ptys[4], "arrived").await;
    }
}

// Review 2: a record that a full disk never wrote, or that does not read, meant SIGKILL.
#[tokio::test(flavor = "multi_thread")]
async fn a_missing_or_unreadable_record_never_ends_a_program() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    let record = |p: &str| paths::scrollback_dir(sb.dir()).join(format!("{p}.json"));
    std::fs::remove_file(record(&ptys[0])).unwrap();
    std::fs::write(record(&ptys[1]), "{ from another version").unwrap();
    let (_d2, c2) = sb.start().await;
    all_back(&sb, &c2, &ptys, &before).await;
    for p in &ptys {
        echoes(&c2, sb.dir(), p, "kept").await;
    }
}

/// `atlas doctor --hygiene --fix` over the registry of the sandbox.
fn doctor_fix(sb: &Sandbox) {
    let o = Command::new(BIN)
        .args(["doctor", "--hygiene", "--fix", "--json"])
        .current_dir(sb.dir())
        .env("HOME", sb.dir().join("home"))
        .env(paths::DIR_ENV, sb.dir())
        .env_remove("ATLAS_HYGIENE_DIR")
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");
}

/// The pid the registry names as the holder of terminal `pty`.
fn owner(dir: &Path, pty: &str) -> Option<u32> {
    let v: Value =
        serde_json::from_slice(&std::fs::read(dir.join("hygiene/registry.json")).ok()?).ok()?;
    let root = v["roots"]
        .as_array()?
        .iter()
        .find(|r| r["session"] == pty)?;
    Some(root["owner"]["pid"].as_u64()? as u32)
}

// Review 3: the keeper died while the registry could not be written, the records still named it, and the sweep
// ended every terminal.
#[tokio::test(flavor = "multi_thread")]
async fn no_sweep_ends_a_terminal_while_the_registry_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 3).await;
    let before = pids(&sb, &c, &ptys).await;
    let hygiene = sb.dir().join("hygiene");
    wait_for("the records", || {
        ptys.iter().all(|p| owner(sb.dir(), p).is_some())
    })
    .await;
    // A held lock and a folder that takes no new file (a full disk).
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .open(hygiene.join("registry.lock"))
        .unwrap();
    wait_for("the lock", || atlas_core::sys::try_lock(&lock).unwrap()).await;
    let mode = |m| std::fs::set_permissions(&hygiene, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o500);
    let first = keeper_pid(sb.dir()).unwrap();
    kill9(first);
    for _ in 0..600 {
        if keeper_pid(sb.dir()).is_some_and(|k| k != first) && held(sb.dir()) == 3 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Past the sweep's own wait for the lock and its grace.
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(before.iter().all(|&p| alive(p)), "a sweep ended a terminal");
    assert_eq!(held(sb.dir()), 3, "another keeper holds them");
    mode(0o700);
    drop(lock);
    // The records catch up with who holds them.
    let now = keeper_pid(sb.dir());
    wait_for("the records to name the keeper", || {
        ptys.iter().all(|p| owner(sb.dir(), p) == now)
    })
    .await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    doctor_fix(&sb);
    assert!(before.iter().all(|&p| alive(p)), "doctor ended a terminal");
}

// Review 4: a parked terminal stayed registered to hostd, so with hostd away any sweep ended it.
#[tokio::test(flavor = "multi_thread")]
async fn a_parked_terminal_survives_a_sweep_while_hostd_is_away() {
    let sb = Sandbox::new();
    // As after an app update on macOS: the keeper starts nothing, hostd starts and parks.
    let mut d = sb.run(&["hostd"], &[("ATLAS_TEST_KEEPER_STALE", "1")]);
    let c = connect_when_up(sb.dir()).await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    wait_for("the keeper to own them", || {
        held(sb.dir()) == 2
            && ptys
                .iter()
                .all(|p| owner(sb.dir(), p) == keeper_pid(sb.dir()))
    })
    .await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    doctor_fix(&sb);
    assert!(
        before.iter().all(|&p| alive(p)),
        "doctor ended a parked terminal"
    );
}

// Review 5: a spawn the keeper was slow to answer left a terminal that was never held.
#[tokio::test(flavor = "multi_thread")]
async fn a_slow_spawn_still_ends_up_held_and_runs_once() {
    let sb = Sandbox::new();
    sb.keeper(&[("ATLAS_TEST_KEEPER_SPAWN_MS", "3000:1")]).await;
    let (mut d, c) = sb.start().await;
    let marks = sb.dir().join("started");
    let script = format!("echo $$ >> '{}'; exec cat", marks.display());
    let pty = create(&c, sb.dir(), &["sh", "-c", &script]).await;
    let before = pids(&sb, &c, std::slice::from_ref(&pty)).await;
    wait_for("the keeper to hold it", || held(sb.dir()) == 1).await;
    // Past the slow spawn: what it started late, if anything, is gone.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let running: Vec<u32> = std::fs::read_to_string(&marks)
        .unwrap()
        .lines()
        .filter_map(|l| l.parse().ok())
        .filter(|&p| alive(p))
        .collect();
    assert_eq!(running, before);
    kill9(d.0.id());
    d.0.wait().unwrap();
    let (_d2, c2) = sb.start().await;
    assert_eq!(pids(&sb, &c2, std::slice::from_ref(&pty)).await, before);
}

// Review 6: one client that never read its answers held every other for hours.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_never_reads_does_not_freeze_the_keeper() {
    use std::io::Write;
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    cats(&c, sb.dir(), 10).await;
    let mut deaf =
        std::os::unix::net::UnixStream::connect(atlas_host::keeper::socket(sb.dir())).unwrap();
    let list = [3, 0, 0, 0, 1, 0, 4].repeat(2000);
    deaf.write_all(&list).unwrap();
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    tokio::time::sleep(Duration::from_millis(100)).await;
    for _ in 0..5 {
        let t = Instant::now();
        k.hello().unwrap();
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "{:?}",
            t.elapsed()
        );
    }
}

// Review 7: the keeper left, hanging up every program, when its socket file was removed.
#[tokio::test(flavor = "multi_thread")]
async fn a_keeper_whose_socket_is_removed_keeps_its_programs_and_listens_again() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    let keeper = keeper_pid(sb.dir()).unwrap();
    kill9(d.0.id());
    d.0.wait().unwrap();
    std::fs::remove_file(atlas_host::keeper::socket(sb.dir())).unwrap();
    wait_for("it to listen again", || {
        atlas_host::keeper::Keeper::at(sb.dir())
            .hello()
            .is_ok_and(|h| h.pid == keeper && h.held == 2)
    })
    .await;
    assert!(before.iter().all(|&p| alive(p)));
    let (_d2, c2) = sb.start().await;
    all_back(&sb, &c2, &ptys, &before).await;
}

// Review 8: an older keeper was replaced before its terminals were taken: a new image that failed closed them all.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_keeper_that_cannot_start_costs_no_terminal() {
    let sb = Sandbox::new();
    sb.keeper(&[
        ("ATLAS_TEST_KEEPER_REVISION", "0"),
        ("ATLAS_TEST_KEEPER_RESUME_FAILS", "1"),
    ])
    .await;
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    let argv = [String::from("cat")];
    let env: Vec<_> = std::env::vars_os().collect();
    let mut before = Vec::new();
    for id in ["one", "two"] {
        let started = k
            .spawn(&atlas_host::keeper::Spawn {
                id,
                argv: &argv,
                cwd: sb.dir().to_str().unwrap(),
                env: &env,
                cols: 80,
                rows: 24,
                umask: 0o022,
                pipes: false,
            })
            .unwrap();
        before.push(sb.keep(started.pid.into()));
    }
    let ptys = vec![String::from("one"), String::from("two")];
    let (_d, c) = sb.start().await;
    all_back(&sb, &c, &ptys, &before).await;
    wait_for("another keeper to hold them", || held(sb.dir()) == 2).await;
    assert!(before.iter().all(|&p| alive(p)));
}

// Review 9: a keeper left from before an app update was dropped with the last words and exit codes unread.
#[tokio::test(flavor = "multi_thread")]
async fn an_old_keeper_is_left_only_after_its_last_words_are_read() {
    let sb = Sandbox::new();
    let (mut d, c) = sb.start().await;
    let go = sb.dir().join("go");
    let script = format!(
        "echo up; while [ ! -e '{}' ]; do sleep 0.01; done; exit 7",
        go.display()
    );
    let pty = create(&c, sb.dir(), &["sh", "-c", &script]).await;
    pids(&sb, &c, std::slice::from_ref(&pty)).await;
    wait_for("up", || scrollback(sb.dir(), &pty).contains("up")).await;
    kill9(d.0.id());
    d.0.wait().unwrap();
    std::fs::write(&go, "").unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let _d2 = sb.run(&["hostd"], &[("ATLAS_TEST_KEEPER_STALE", "1")]);
    let c2 = connect_when_up(sb.dir()).await;
    wait_exited(&c2, &pty).await;
    assert_eq!(
        entry(&list(&c2).await, &pty)["exited"],
        json!({"code": 7, "by": "exit"})
    );
    assert!(scrollback(sb.dir(), &pty).contains("up"));
}

// A hung keeper must not stall a connection: what a client signals is signalled and the next requests are answered.
#[tokio::test(flavor = "multi_thread")]
async fn a_hung_keeper_never_stalls_a_signal() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let ptys = cats(&c, sb.dir(), 2).await;
    let before = pids(&sb, &c, &ptys).await;
    let keeper = keeper_pid(sb.dir()).unwrap().to_string();
    let send = |s: &str| {
        assert!(
            Command::new("kill")
                .args([s, &keeper])
                .status()
                .unwrap()
                .success()
        )
    };
    send("-STOP");
    let t = Instant::now();
    c.call("pty_signal", json!({"pty": ptys[0], "signal": "INT"}))
        .await
        .unwrap();
    c.call("pty_list", json!({})).await.unwrap();
    let took = t.elapsed();
    send("-CONT");
    assert!(took < Duration::from_millis(1000), "{took:?}");
    wait_exited(&c, &ptys[0]).await;
    assert!(alive(before[1]));
}

// Who ended a terminal is known from the signal; the keeper is the parent, so it has to say it.
#[tokio::test(flavor = "multi_thread")]
async fn the_keeper_says_which_signal_ended_a_program() {
    let sb = Sandbox::new();
    let (_d, c) = sb.start().await;
    let pty = create(&c, sb.dir(), &["sh", "-c", "read l; kill -TERM $$"]).await;
    let k = atlas_host::keeper::Keeper::at(sb.dir());
    let waiting = {
        let (k, pty) = (k.clone(), pty.clone());
        std::thread::spawn(move || k.wait_end(&pty))
    };
    c.call("pty_write", json!({"pty": pty, "data": B64.encode("\n")}))
        .await
        .unwrap();
    assert_eq!(waiting.join().unwrap().unwrap(), (Some(1), Some(15)));
}
